// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q711 (P5.37): object buy observations from the pinned money module and the
// pinned BuySell module. The row names these C# sites; every case here drives
// the pin's own packet handler on a real scene with two real client circuits,
// then records the group and part state, the inventory and asset service
// state and what each client was left holding.
//
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (8651 the registration table entry, 11460 HandleObjectBuy,
//      3406 SendBlueBoxMessage, 1167 SendInstantMessage,
//      1159 ImprovedInstantMessageHeader, 3232 SendAgentAlertMessage,
//      2432 SendInventoryFolderDetails, 2497 CreateFolderDataBlock,
//      2512 CreateItemDataBlock, 2601 CreateInventoryDescendentsPacket,
//      2861 SendInventoryItemCreateUpdate, 12895 OutPacket)
//   Source/OpenSim.Region.OptionalModules/World/MoneyModule/SampleMoneyModule.cs
//     (799-862 ObjectBuy, 615-627 LocateSceneClientIn, 303 the OnObjectBuy
//      subscription, 248-284 ReadConfigAndPopulate)
//   Source/OpenSim.Region.CoreModules/World/Objects/BuySell/BuySellModule.cs
//     (52 AddRegion, 63 RegionLoaded, 107-278 BuyObject with the three sale
//      types)
//   Source/OpenSim.Region.CoreModules/Avatar/Dialog/DialogModule.cs
//     (84-91 SendAlertToUser over SendAgentAlertMessage)
//   Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs
//     (143-165 Initialise, 684-694 PropagatePermissions and BypassPermissions)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (3918-3945 SetOwner, 410 TriggerOwnerOrGroupChanged, 2033 UUID, 2907
//      AddPart)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.Inventory.cs
//     (274-289 the invalidate pair, 333 EffectiveOwnerPerms, 477
//      ApplyNextOwnerPermissions)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (1381 ParentGroup, 3399 ScheduleFullUpdate, 4235 SetParent, 5645
//      ApplyNextOwnerPermissions)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs
//     (234 ChangeInventoryOwner, 1032-1108 AddInventoryItem, 1820
//      ApplyNextOwnerPermissions, 1909 GetInventoryList)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (596-670 AddInventoryItem, 1650 CreateAsset, 1950
//      CreateAgentInventoryItemFromTask, 2028 RemoveNonCopyTaskItemFromPrim,
//      2236 MoveTaskInventoryItems, 2335 SendInventoryUpdate)
//   Source/OpenSim.Framework/PermissionsUtil.cs (67-110 the three folds),
//     InventoryItemBase.cs (391 the wall-clock creation-date initial),
//     TaskInventoryItem.cs (40-43 the general mask initial and the wall-clock
//     creation date) and GridInstantMessage.cs (105-112 the eight-argument
//     constructor with its wall-clock timestamp)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs (912 the
//     three-argument SendUDPPacket, 1077 SendPacketFinal, 1803 the circuit's
//     LLUDPClient over the incoming buffer's endpoint) and OpenSimUDPBase.cs
//     (149 GetNewUDPBuffer over the client's remote endpoint, 343 SyncSend)
//   libopenmetaverse OpenMetaverse/_Packets_.cs (16899 ObjectBuyPacket:
//     id 102, Low frequency, reliable, zerocoded, NeedValidateIDs),
//     InventoryDescendentsPacket (278, Low, reliable, zerocoded)
//   libopenmetaverse OpenMetaverse/Helpers.cs (443 InventoryCRC),
//     InventoryManager.cs (88-113 InventoryItemFlags) and
//     OpenMetaverse.Types/Enums.cs (120 FolderType)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//
// The handler is registered doasync (LLClientView 8651), and ProcessInPacket
// would queue it on a job engine the test harness never starts, so each case
// invokes the private static HandleObjectBuy through reflection with a real
// decoded packet: the handler, the money module event, the module's gates,
// the BuySell module, the dialog module and the two service stubs are all the
// pin's own code up to the storage boundary.
//
// The money module is driven the way the money oracle drives it: Initialise
// reads the resolved section — EconomyModule None turns m_enabled off exactly
// as the disabled AddRegion does — and the registration AddRegion's enabled
// branch makes, the m_scenes entry and the 303 OnObjectBuy subscription, is
// seeded on the two clients, because AddRegion also registers the currency
// endpoints on MainServer, which this harness does not run, and its
// OnNewClient also queries the funds service, which the stubs do not stand in
// for. LocateSceneClientIn then walks the seeded m_scenes exactly as it walks
// the region's.
//
// The inventory and asset services are in-memory stubs registered as the
// scene's IInventoryService and IAssetService. They stand in for the storage
// boundary only: AddItem and AddFolder keep what they are given and answer
// true, as XInventoryService does for a fresh row (its AddItem performs no
// folder-existence check and its AddFolder refuses only an id the store
// already carries; the new folder's type is None, which skips the
// system-folder check entirely); GetRootFolder, GetFolderContent and GetFolder
// answer the seeded and added rows. Everything the buy path reads or writes
// runs as the pin's own code.
//
// The blue boxes travel a different road from the alerts: SendInstantMessage
// builds a buffer over the circuit client's remote endpoint and the
// three-argument SendUDPPacket sends it straight out (LLUDPServer 912 ->
// 1077 -> OpenSimUDPBase 343 SyncSend), past the queue the test server
// captures. The harness therefore injects a bound socket as the server's
// m_udpSocket — the field StartInbound would have created — and binds a
// listener to each circuit's endpoint, where the datagrams land.
//
// What the recording holds, per case:
//   before  every part's ownership, masks, sale fields, click action, crc,
//           update word, flags and task items, and every group's changed
//           flag, so the fixture says what changed.
//   scene   the same after the operation, plus the services: the stored
//           assets with the xml digest and its representative literals, the
//           folders added and the items added, with every field the packet
//           builders read.
//   wire    what each of the two clients was left holding: the queued
//           object-properties replies and entity updates in dequeue order
//           with their multiplicity, the packets the OutPacket path recorded
//           (agent alerts, the create-update reply, the inventory
//           descendents batches) with their decoded fields and categories,
//           and the datagrams the instant-message path sent straight to the
//           socket (the blue boxes), decoded from their bytes.
//   threw   the exception type and message when the pin throws. The TB217
//           cases throw NullReferenceException; the field keeps the shape
//           uniform.
//
// Determinism: random uuids (asset ids, the copied item, the contents
// folder) are recorded as tokens in first-seen order, so equal ids stay
// equal and the fixture stays comparable; the wall clock (the instant
// message timestamp, the two creation dates) is recorded as a marker. The
// xml is deterministic: every uuid it carries is a fixture uuid.
//
// The operation is not pumped, unlike the link oracle: the buy schedules
// full updates as flags, so the queues and packets recorded after it are
// exactly what the operation left. Determinism comes from the same quiet
// harness: ClientStackHelpers.AddUdpServer never calls Start() and
// SceneHelpers.SetupScene never starts the heartbeat.

using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.CoreModules.Avatar.Dialog;
using OpenSim.Region.CoreModules.World.Objects.BuySell;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.OptionalModules.World.MoneyModule;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;
using Mask = OpenSim.Framework.PermissionMask;

namespace Ferroan.ObjectBuyOracle;

/// <summary>
/// Observations of LLClientView.HandleObjectBuy, SampleMoneyModule.ObjectBuy
/// and BuySellModule.BuyObject at the pinned revision.
/// </summary>
public static class Program
{
    static readonly UUID RegionId = new("71110000-0000-4000-8000-000000000002");
    static readonly UUID OwnerId = new("71110000-0000-4000-8000-0000000000aa");
    static readonly UUID OwnerSession = new("71110000-0000-4000-8000-0000000000bb");
    static readonly UUID StrangerId = new("71110000-0000-4000-8000-0000000000ca");
    static readonly UUID StrangerSession = new("71110000-0000-4000-8000-0000000000cb");

    /// <summary>The group a deeded fixture part belongs to and is owned by.</summary>
    static readonly UUID DeedId = new("71110000-0000-4000-8000-0000000000d1");

    /// <summary>The packet's CategoryID: where a copy buy's item is asked to land.</summary>
    static readonly UUID CategoryFolder = new("71110000-0000-4000-8000-0000000000f1");

    /// <summary>The seeded inventory roots and the one existing folder.</summary>
    static readonly UUID RootFolderOwner = new("71110000-0000-4000-8000-0000000000f2");
    static readonly UUID RootFolderStranger = new("71110000-0000-4000-8000-0000000000f3");
    static readonly UUID ObjectsFolder = new("71110000-0000-4000-8000-0000000000f4");

    /// <summary>Fixture ownership dates every part and task item starts with.</summary>
    static readonly UUID FixtureCreator = new("71110000-0000-4000-8000-0000000000c1");
    static readonly UUID FixtureLastOwner = new("71110000-0000-4000-8000-000000000011");
    static readonly UUID FixtureRezzer = new("71110000-0000-4000-8000-000000000022");
    static readonly DateTime FixtureRezzed = new(2024, 1, 2, 3, 4, 5, DateTimeKind.Utc);
    const int FixtureCreationDate = 1700000000;
    const uint FixtureItemCreationDate = 1600000000;

    /// <summary>
    /// The local-id counter before the first admitted part. Scene.cs takes it
    /// from Random.Shared; the fixture records the ids it produces.
    /// </summary>
    const int LocalIdBase = 742_000;

    /// <summary>
    /// The circuit endpoints. Each carries a bound loopback listener, because
    /// the instant-message datagrams the blue boxes send go straight to the
    /// socket at the circuit's remote endpoint.
    /// </summary>
    const int OwnerPort = 47111;
    const int StrangerPort = 47112;

    /// <summary>`FULL_MASK_PERMISSIONS_GENERAL` (TaskInventoryItem.cs 40).</summary>
    const uint FullGeneral = 2147483647;

    const uint AllAndExport = (uint)Mask.AllAndExport;
    const uint MoveTransfer = (uint)(Mask.Move | Mask.Transfer);
    const uint MoveModify = (uint)(Mask.Move | Mask.Modify);
    const uint MoveTransferCopy = (uint)(Mask.Move | Mask.Transfer | Mask.Copy);

    /// <summary>The five overwrite bits the contents fold clears beside the
    /// slam bit it sets (`ObjectOverwriteBase` .. `ObjectOverwriteNextOwner`,
    /// libopenmetaverse `InventoryManager.cs` 99–107).</summary>
    const uint OverwriteBits = 0x001F_0000;

    /// <summary>`ObjectHasMultipleItems` (0x200000): the neighbour bit the
    /// fold's clear must spare.</summary>
    const uint MultipleItemsBit = 0x0020_0000;

    /// <summary>The task-item and folder asset types the fixtures use.</summary>
    const int AssetObject = 6;
    const int AssetLSLText = 10;
    const int InvObject = 6;
    const int InvLSL = 10;

    static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    public static int Main(string[] args)
    {
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine(
                "usage: ObjectBuyOracle generate|verify <fixtures/object-buy> --revision <sha>");
            return 2;
        }
        string revision = Revision(args);
        string directory = Path.GetFullPath(args[1]);
        Directory.CreateDirectory(directory);
        // The test scene's service connectors load plugin dlls by bare name,
        // which LoadFrom resolves from the working directory: this one.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        // The circuit handler runs through FireAndForget; the regression mode
        // invokes it on this thread, so a presence exists when the circuit
        // call returns and nothing races the recording. The pin's own scene
        // tests set the same mode for the same reason.
        var previousFire = Util.FireAndForgetMethod;
        Util.FireAndForgetMethod = FireAndForgetMethod.RegressionTest;
        try
        {
            return Run(args, directory, revision);
        }
        finally
        {
            Util.FireAndForgetMethod = previousFire;
        }
    }

    static int Run(string[] args, string directory, string revision)
    {
        JsonArray cases = Observe();
        string text = cases.ToJsonString(Json) + "\n";
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))).ToLowerInvariant();
        string casesPath = Path.Combine(directory, "cases.json");
        string digestPath = Path.Combine(directory, "digest.txt");
        if (args[0] == "generate")
        {
            File.WriteAllText(casesPath, text);
            File.WriteAllText(digestPath, digest + "\n");
            File.WriteAllText(Path.Combine(directory, "revision.txt"), revision + "\n");
            Console.WriteLine($"object-buy: {cases.Count} cases, digest {digest}");
            return 0;
        }
        string stored = File.ReadAllText(casesPath);
        string storedDigest = File.ReadAllText(digestPath).Trim();
        if (stored != text || storedDigest != digest)
        {
            Console.Error.WriteLine("object-buy: fixture does not match this revision");
            return 1;
        }
        string storedRevision = File.Exists(Path.Combine(directory, "revision.txt"))
            ? File.ReadAllText(Path.Combine(directory, "revision.txt")).Trim()
            : "";
        if (storedRevision != revision)
        {
            Console.Error.WriteLine("object-buy: revision.txt does not match");
            return 1;
        }
        Console.WriteLine($"object-buy: {cases.Count} cases match");
        return 0;
    }

    static string Revision(string[] args)
    {
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (args[i] == "--revision")
                return args[i + 1];
        }
        return "";
    }

    // ---------------------------------------------------------------- cases

    static JsonArray Observe()
    {
        var cases = new JsonArray();

        // ---- the money module's own gates (SampleMoneyModule 799-812) --------

        // A price other than zero never reaches the scene.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("price-nonzero-refused", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 5))))));

        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("price-negative-refused", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, -3))))));

        // SellEnabled false refuses, and the blue box itself is dropped for a
        // child agent (SendBlueBoxMessage 3408).
        cases.Add(Case(WSellDisabled(G("a", P("a-root", 120, sale: 1))),
            Op("sell-disabled-refused", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        // The sell gate (803-808) runs before the price gate (809-813): a
        // priced block in a sell-disabled module still records the sell
        // refusal, never the price one.
        cases.Add(Case(WSellDisabled(G("a", P("a-root", 120, sale: 1))),
            Op("sell-disabled-and-priced", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 7))))));

        cases.Add(Case(WSellDisabled(G("a", P("a-root", 120, sale: 1))),
            Op("child-agent-bluebox-dropped", "buy", ("agent", S("owner")),
                ("child", Bool(true)), ("blocks", Arr(Block("a-root", 1, 0))))));

        // A module named elsewhere registered nothing: the handler's null
        // event returns before anything else (LLClientView 11461-11462).
        cases.Add(Case(WModuleDisabled(G("a", P("a-root", 120, sale: 1))),
            Op("module-disabled-silent", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        // ---- TB217: the throw before the not-found alert ---------------------

        // An agent who is not a live root: LocateSceneClientIn returns null and
        // line 826 uses the scene with no check.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("child-presence-throws", "buy", ("agent", S("owner")),
                ("child", Bool(true)), ("blocks", Arr(Block("a-root", 1, 0))))));

        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("deleted-presence-throws", "buy", ("agent", S("owner")),
                ("deleted_presence", Bool(true)), ("blocks", Arr(Block("a-root", 1, 0))))));

        // A local id the scene does not hold: the part is null and line 827
        // reads part.IsRoot before the null check at 830.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("missing-local-id-throws", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block(D(999999), 1, 0))))));

        // ---- the module's part checks (SampleMoneyModule 826-859) ------------

        // A non-root part is silently ignored.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1), P("a-child", 126))),
            Op("child-part-silent", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-child", 1, 0))))));

        // A deleted group: the scene graph's part lookup drops a part whose
        // group is deleted (SceneGraph.cs 1279), so the handler's part is null
        // and the throw stands — the module's not-found alert for a deleted
        // group is unreachable through this path, as the fixture records.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("deleted-group-throws", "buy", ("agent", S("owner")),
                ("deleted_group", S("a")), ("blocks", Arr(Block("a-root", 1, 0))))));

        cases.Add(Case(W(G("a", P("a-root", 120, sale: 0))),
            Op("not-for-sale-alert", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 0, 0))))));

        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1, price: 777))),
            Op("price-mismatch-alert", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("type-mismatch-alert", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 2, 0))))));

        // One packet, every block: the handler invokes the event once per
        // block (11466-11473), so a refused block never stops the next. The
        // first block's part carries a price, so its refusal is the price
        // mismatch; the second buys.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1, price: 777)),
                         G("b", P("b-root", 132, sale: 1))),
            Op("two-blocks-one-packet", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 0), Block("b-root", 1, 0))))));

        // The money gates' refusals are per block too: the module's return
        // (803-813) answers that block's invocation only and the handler's
        // foreach goes on, so a priced block's blue box never stops the next
        // block's buy, and a sell-disabled region answers one box per block,
        // not one per packet.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("priced-block-refuses-next-buys", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 5), Block("a-root", 1, 0))))));

        cases.Add(Case(WSellDisabled(G("a", P("a-root", 120, sale: 1)),
                         G("b", P("b-root", 132, sale: 1))),
            Op("sell-disabled-two-blocks-two-boxes", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 0), Block("b-root", 1, 0))))));

        // ---- the passing original buy (BuySellModule 118-160) ----------------

        // A stranger buys the owner's object: the transfer runs with a new
        // owner, so SetOwner folds the masks, the propagate branch re-owns
        // every task item, and the root's sale data resets.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1,
                               items: new[] { T("card-a", MoveTransferCopy) }))),
            Op("original-buy-stranger-transfers", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        // The original branch's propagate loop runs per part, while the sale
        // reset and both full-update schedules stay on the root: a child
        // carrying task items records the split. SetOwner's per-part stamp
        // moves the child's owner and last owner with the root's,
        // ChangeInventoryOwner takes the child's seller-owned item's
        // last-owner stamp and move while its stranger-owned item moves
        // without one, and both parts' masks fold; the child's sale fields
        // stay as they were while the root's reset, and the root alone
        // carries a scheduling word.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1),
                               P("a-child", 126, items: new[]
                                 { T("card-c", MoveTransferCopy),
                                   T("card-d", MoveTransferCopy, owner: "stranger") }))),
            Op("original-buy-child-follows", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        // The deeded object: GroupID equals OwnerID, so SetOwner keeps the
        // last owner, and the personal owner takes the object.
        cases.Add(Case(W(G("a", P("a-root", 120, owner: "deed", sale: 1))),
            Op("original-buy-deeded", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        // The owner buys their own object: the old owner equals the new, so
        // SetOwner's fold stays off, yet the last owner still moves to the
        // current owner because the part's group differs from it. The sale
        // reset and the reply still run.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 1))),
            Op("original-buy-same-owner", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        // No Transfer in the effective owner perms: the dialog refusal, and
        // nothing else changes.
        var untransferable = P("a-root", 120, sale: 1);
        untransferable.BaseMask = untransferable.OwnerMask = MoveModify;
        cases.Add(Case(W(G("a", untransferable)),
            Op("original-buy-no-transfer-refused", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        // The propagate switch off: the parts still change owner, but the task
        // items keep the seller.
        cases.Add(Case(WNoPropagate(G("a", P("a-root", 120, sale: 1,
                                          items: new[] { T("card-a", MoveTransferCopy) }))),
            Op("propagate-off-items-keep-owner", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 1, 0))))));

        // ---- the passing copy buy (BuySellModule 162-238) --------------------

        // The copy serializes with the root's sale data reset, so the stored
        // xml carries (0, 10, 0) while the object keeps (2, 0) and the click
        // action; the buyer gets the item in the packet's category folder.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 2, click: 2,
                               items: new[] { T("card-a", MoveTransferCopy) }))),
            Op("copy-buy-copies", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 2, 0))))));

        // The copy serializes the whole group (184) into the one asset and
        // creates the one item (200-227): the child's task item rides inside
        // the xml and never becomes an inventory item of its own, and the
        // item's per-owner masks read the ROOT part — its next-owner mask
        // (217, 223), its everyone (224) and its group (225) — while the fold
        // itself (213) aggregates every part. A child carrying different
        // masks therefore moves the fold and nothing else.
        var multiChild = P("a-child", 126, items: new[] { T("card-b", MoveTransferCopy) });
        multiChild.NextOwnerMask = FullGeneral;
        multiChild.EveryoneMask = FullGeneral;
        multiChild.GroupMask = (uint)Mask.Move;
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 2, click: 2,
                               items: new[] { T("card-a", MoveTransferCopy) }),
                           multiChild)),
            Op("copy-buy-multi-part-single-item", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 2, 0))))));

        // Transfer but no Copy: the copy sale's second gate.
        var copyless = P("a-root", 120, sale: 2);
        copyless.BaseMask = copyless.OwnerMask = MoveTransfer;
        cases.Add(Case(W(G("a", copyless)),
            Op("copy-buy-no-copy-mask-refused", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 2, 0))))));

        // The copy sale's first gate: the part's sale type must match the
        // block first (the module's type check runs before BuyObject), so the
        // untransferable part carries sale type 2 here.
        var untransferableCopy = P("a-root", 120, sale: 2);
        untransferableCopy.BaseMask = untransferableCopy.OwnerMask = MoveModify;
        cases.Add(Case(W(G("a", untransferableCopy)),
            Op("copy-buy-no-transfer-refused", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 2, 0))))));

        // ---- the contents buy (BuySellModule 240-270) ------------------------

        // A stranger buys the contents: every task item passes the Transfer
        // check, the move creates the folder and copies the items with the
        // folded permissions, and the non-copy items leave the prim. The
        // first item's stored flags carry the five overwrite bits beside
        // ObjectHasMultipleItems, so the fold's flag work rides recorded
        // stored flags: its moved item comes back with the slam bit and the
        // neighbour bit and the five cleared (Scene.Inventory.cs
        // 2009–2010), while the two clean items pin the slam bit alone.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 3, items: new[]
                {
                    T("card-a", MoveTransferCopy, flags: OverwriteBits | MultipleItemsBit),
                    T("object-b", MoveTransfer, type: AssetObject),
                    T("script-a", MoveTransfer, type: AssetLSLText, inv: InvLSL),
                }))),
            Op("contents-buy-stranger-moves", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 3, 0))))));

        // The owner buys their own contents: the copy branch takes the
        // direct-permissions path, no fold and no slam flag.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 3, items: new[]
                {
                    T("card-a", MoveTransferCopy),
                }))),
            Op("contents-buy-owner-takes", "buy", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 3, 0))))));

        // The contents move lists the root part's own inventory (243): a
        // child's items never enter the list, so the child's locked item
        // neither refuses the buy — the gate (247-256) sees only the root's
        // list — nor moves: the child keeps it while the root's card moves.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 3,
                               items: new[] { T("card-a", MoveTransfer) }),
                           P("a-child", 126, items: new[]
                               { T("locked-child",
                                  (uint)(Mask.Move | Mask.Modify), type: AssetObject) }))),
            Op("contents-buy-child-items-stay", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 3, 0))))));

        // One item without Transfer refuses the whole buy, with no folder.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 3, items: new[]
                {
                    T("card-a", MoveTransferCopy),
                    T("locked-b", (uint)(Mask.Move | Mask.Modify), type: AssetObject),
                }))),
            Op("contents-buy-refused-no-transfer-item", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 3, 0))))));

        // An empty contents: the move never runs and nothing is recorded.
        cases.Add(Case(W(G("a", P("a-root", 120, sale: 3))),
            Op("contents-buy-empty-tasks", "buy", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 3, 0))))));

        // ---- the descendents CRC the contents reply carries ---------------

        // The moved items' creation dates are the wall clock, so the
        // descendents packet's recorded item CRCs ride as markers. These
        // probes pin the real-argument `Helpers.InventoryCRC` the way the
        // take oracle pinned the create-update call site's: deterministic
        // arguments, recorded sums, one term set per probe.
        cases.Add(CrcProbes());

        return cases;
    }

    /// <summary>
    /// `Helpers.InventoryCRC` (OpenMetaverse `Helpers.cs` 443–475) with the
    /// arguments `CreateItemDataBlock` passes (LLClientView 2539–2548): the
    /// sixteen-argument overload the contents reply's item blocks carry. Each
    /// probe moves one term off zero, so the recorded sum pins the term set:
    /// the sale type's multiplier, the two sign-extended type bytes, the
    /// creation date and sale price as unsigned words, the five mask and
    /// flags terms, and the six uuid sums.
    /// </summary>
    static JsonObject CrcProbes()
    {
        var probes = new JsonArray();

        void Probe(string name, int date, byte saleType, sbyte invType, sbyte type,
            UUID asset, UUID group, int price, UUID owner, UUID creator, UUID item,
            UUID folder, uint everyone, uint flags, uint next, uint groupMask, uint ownerMask)
        {
            uint crc = Helpers.InventoryCRC(date, saleType, invType, type, asset, group,
                price, owner, creator, item, folder, everyone, flags, next, groupMask, ownerMask);
            probes.Add(new JsonObject
            {
                ["name"] = name,
                ["args"] = new JsonObject
                {
                    ["creation_date"] = date,
                    ["sale_type"] = saleType,
                    ["inv_type"] = invType,
                    ["type"] = type,
                    ["asset_id"] = asset.ToString(),
                    ["group_id"] = group.ToString(),
                    ["sale_price"] = price,
                    ["owner_id"] = owner.ToString(),
                    ["creator_id"] = creator.ToString(),
                    ["item_id"] = item.ToString(),
                    ["folder_id"] = folder.ToString(),
                    ["everyone_mask"] = everyone,
                    ["flags"] = flags,
                    ["next_owner_mask"] = next,
                    ["group_mask"] = groupMask,
                    ["owner_mask"] = ownerMask,
                },
                ["crc"] = crc,
            });
        }

        Probe("all-zero", 0, 0, 0, 0, UUID.Zero, UUID.Zero, 0,
            UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero, 0, 0, 0, 0, 0);
        Probe("sale-type-1", 0, 1, 0, 0, UUID.Zero, UUID.Zero, 0,
            UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero, 0, 0, 0, 0, 0);
        Probe("sale-type-3", 0, 3, 0, 0, UUID.Zero, UUID.Zero, 0,
            UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero, 0, 0, 0, 0, 0);
        Probe("inv-type-minus", 0, 0, -1, 0, UUID.Zero, UUID.Zero, 0,
            UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero, 0, 0, 0, 0, 0);
        Probe("type-minus", 0, 0, 0, -1, UUID.Zero, UUID.Zero, 0,
            UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero, 0, 0, 0, 0, 0);
        Probe("creation-date-minus", -1, 0, 0, 0, UUID.Zero, UUID.Zero, 0,
            UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero, 0, 0, 0, 0, 0);
        Probe("sale-price-minus", 0, 0, 0, 0, UUID.Zero, UUID.Zero, -1,
            UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero, 0, 0, 0, 0, 0);
        Probe("masks", 0, 0, 0, 0, UUID.Zero, UUID.Zero, 0,
            UUID.Zero, UUID.Zero, UUID.Zero, UUID.Zero,
            0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444, 0x5555_5555);
        Probe("ids", 1600_000_000, 2, 6, 10,
            FixtureUuid(0x601), FixtureUuid(0x602), 777,
            FixtureUuid(0x603), FixtureUuid(0x604), FixtureUuid(0x605), FixtureUuid(0x606),
            0x7fff_ffff, 0x0020_00ff, 0x7fff_ffff, 0x7fff_ffff, 0x7fff_ffff);

        return new JsonObject
        {
            ["name"] = "inventory-crc-probes",
            ["op"] = "crc",
            ["probes"] = probes,
        };
    }

    // ------------------------------------------------------------ case shell

    /// <summary>
    /// One case: a fresh world from the setup, the operation from the input,
    /// and the recording around it. The world description comes from the
    /// immutable spec and the uuids the world assigned while building.
    /// </summary>
    static JsonObject Case(WorldSetup setup, JsonObject input)
    {
        using var world = new World(setup);
        var description = DescribeWorld(setup, world);
        var row = world.Record(input);
        row["world"] = description;
        return row;
    }

    static JsonObject Op(string name, string op, params (string Key, JsonNode Value)[] fields)
    {
        var o = new JsonObject { ["name"] = name, ["op"] = op };
        foreach (var (key, value) in fields)
            o[key] = value;
        return o;
    }

    static JsonNode S(string value) => JsonValue.Create(value);
    static JsonNode D(double value) => JsonValue.Create(value);
    static JsonNode Bool(bool value) => JsonValue.Create(value);

    static JsonObject Block(JsonNode local, int saleType, int salePrice) => new()
    {
        ["local"] = local,
        // Doubles at creation: System.Text.Json reads back the CLR type it
        // was given, and the run reads these with GetValue<double>.
        ["type"] = JsonValue.Create((double)saleType),
        ["price"] = JsonValue.Create((double)salePrice),
    };

    static JsonNode Arr(params JsonNode[] items)
    {
        var array = new JsonArray();
        foreach (var item in items)
            array.Add(item);
        return array;
    }

    static WorldSetup W(params GroupSpec[] groups) => new() { Groups = groups.ToList() };

    static WorldSetup WSellDisabled(params GroupSpec[] groups)
    {
        var setup = W(groups);
        setup.Money = MoneyVariant.SellDisabled;
        return setup;
    }

    static WorldSetup WModuleDisabled(params GroupSpec[] groups)
    {
        var setup = W(groups);
        setup.Money = MoneyVariant.ModuleDisabled;
        return setup;
    }

    static WorldSetup WNoPropagate(params GroupSpec[] groups)
    {
        var setup = W(groups);
        setup.NoPropagate = true;
        return setup;
    }

    static GroupSpec G(string name, params PartSpec[] parts) => new(name, parts);

    static PartSpec P(string name, float x, string owner = "owner",
        byte sale = 0, int price = 0, byte click = 0, TaskItemSpec[] items = null) => new()
    {
        Name = name,
        X = x,
        Owner = owner,
        SaleType = sale,
        SalePrice = price,
        ClickAction = click,
        Items = items?.ToList() ?? new List<TaskItemSpec>(),
    };

    /// <summary>One task inventory item the fixture part starts with.</summary>
    static TaskItemSpec T(string name, uint current,
        int type = AssetObject, int inv = InvObject,
        uint flags = 0, uint? next = null, uint? everyone = null,
        uint? group = null, uint? baseMask = null, string owner = null) => new()
    {
        Name = name,
        Type = type,
        InvType = inv,
        Flags = flags,
        Base = baseMask ?? FullGeneral,
        Current = current,
        Next = next ?? FullGeneral,
        Everyone = everyone ?? FullGeneral,
        Group = group ?? FullGeneral,
        Owner = owner,
    };

    static JsonObject DescribeWorld(WorldSetup setup, World world)
    {
        var groups = new JsonArray();
        foreach (var group in setup.Groups)
        {
            var parts = new JsonArray();
            foreach (var part in group.Parts)
            {
                var row = new JsonObject
                {
                    ["name"] = part.Name,
                    ["uuid"] = world.Part(part.Name).UUID.ToString(),
                    ["position"] = Arr(D(part.X), D(part.Y), D(part.Z)),
                    ["owner"] = part.Owner,
                    ["base_mask"] = part.BaseMask,
                    ["owner_mask"] = part.OwnerMask,
                    ["group_mask"] = part.GroupMask,
                    ["everyone_mask"] = part.EveryoneMask,
                    ["next_owner_mask"] = part.NextOwnerMask,
                    ["click_action"] = part.ClickAction,
                    // The buy world carries no mesh, animations, rotation or
                    // linkset data; the flags keep the world description the
                    // shape the replay's part builder reads.
                    ["mesh"] = false,
                    ["animations"] = false,
                    ["sale_type"] = part.SaleType,
                    ["sale_price"] = part.SalePrice,
                    ["items"] = DescribeItems(part.Items),
                };
                UUID? groupId = part.Group ?? (part.Owner == "deed" ? DeedId : null);
                if (groupId is { } gid)
                    row["group_id"] = gid.ToString();
                parts.Add(row);
            }
            groups.Add(new JsonObject { ["name"] = group.Name, ["parts"] = parts });
        }
        return new JsonObject
        {
            ["agents"] = new JsonObject
            {
                ["owner"] = OwnerId.ToString(),
                ["stranger"] = StrangerId.ToString(),
                ["deed"] = DeedId.ToString(),
                ["region"] = RegionId.ToString(),
            },
            ["creator"] = FixtureCreator.ToString(),
            ["last_owner"] = FixtureLastOwner.ToString(),
            ["rezzer"] = FixtureRezzer.ToString(),
            ["rezzed"] = FixtureRezzed.ToString("O"),
            ["creation_date"] = FixtureCreationDate,
            ["local_id_base"] = LocalIdBase,
            // AttachToScene stamps every part with the scene's region handle
            // (SceneObjectGroup.cs 2381), and the copy branch's asset xml
            // carries it (SceneObjectSerializer.cs 1672), so the world
            // records the handle the replay serializes with.
            ["region_handle"] = world.Scene.RegionInfo.RegionHandle,
            ["category_folder"] = CategoryFolder.ToString(),
            ["root_folder_owner"] = RootFolderOwner.ToString(),
            ["root_folder_stranger"] = RootFolderStranger.ToString(),
            ["objects_folder"] = ObjectsFolder.ToString(),
            ["money"] = setup.Money.ToString(),
            ["propagate"] = !setup.NoPropagate,
            ["groups"] = groups,
        };
    }

    static JsonArray DescribeItems(List<TaskItemSpec> items)
    {
        var array = new JsonArray();
        foreach (var item in items)
        {
            array.Add(new JsonObject
            {
                ["name"] = item.Name,
                ["uuid"] = item.ItemUuid.ToString(),
                ["asset_id"] = item.ItemAssetId.ToString(),
                ["type"] = item.Type,
                ["inv_type"] = item.InvType,
                ["flags"] = item.Flags,
                ["base"] = item.Base,
                ["current"] = item.Current,
                ["next"] = item.Next,
                ["everyone"] = item.Everyone,
                ["group"] = item.Group,
                ["owner"] = item.Owner ?? "owner",
                ["creation_date"] = FixtureItemCreationDate,
            });
        }
        return array;
    }

    // ---------------------------------------------------------------- world

    sealed class PartSpec
    {
        public string Name = "";
        public float X, Y = 64f, Z = 25f;
        public string Owner = "owner";
        public UUID? Group;
        public uint BaseMask = AllAndExport;
        public uint OwnerMask = AllAndExport;
        public uint GroupMask = 0;
        public uint EveryoneMask = 0;
        public uint NextOwnerMask = MoveTransfer;
        public byte SaleType;
        public int SalePrice;
        public byte ClickAction;
        public List<TaskItemSpec> Items = new();
    }

    sealed class TaskItemSpec
    {
        public string Name = "";
        public int Type = AssetObject;
        public int InvType = InvObject;
        public uint Flags;
        public uint Base = FullGeneral;
        public uint Current = FullGeneral;
        public uint Next = FullGeneral;
        public uint Everyone = FullGeneral;
        public uint Group = FullGeneral;
        public string Owner;
        /// <summary>Assigned while the world builds, so the description and
        /// the recording agree on the item's uuid and asset id.</summary>
        public UUID ItemUuid;
        public UUID ItemAssetId;
    }

    sealed class GroupSpec
    {
        public string Name;
        public List<PartSpec> Parts = new();

        public GroupSpec(string name, params PartSpec[] parts)
        {
            Name = name;
            Parts.AddRange(parts);
        }
    }

    enum MoneyVariant
    {
        /// <summary>The shipped region: the module registers and selling is on.</summary>
        Shipped,
        /// <summary>`[Economy] SellEnabled = false`: the module registers, the buy refuses.</summary>
        SellDisabled,
        /// <summary>`[Economy] EconomyModule = None`: m_enabled off, no subscription.</summary>
        ModuleDisabled,
    }

    sealed class WorldSetup
    {
        public List<GroupSpec> Groups = new();
        public MoneyVariant Money = MoneyVariant.Shipped;
        public bool NoPropagate = false;
    }

    /// <summary>
    /// One region, two viewers, the fixture groups, the real permissions,
    /// dialog and BuySell modules, the real money module with its registration
    /// seeded, and the two storage stubs. The modules register before the
    /// circuits so the BuySell client subscription lands through
    /// EventManager.OnNewClient, and the groups go in before the circuits so
    /// joining queues nothing of their own. The update words, queues, packet
    /// lists and listener datagrams are cleared once the clients exist, so a
    /// case records only its own operation.
    /// </summary>
    sealed class World : IDisposable
    {
        public Scene Scene { get; }
        public LLClientView OwnerClient { get; }
        public LLClientView StrangerClient { get; }

        readonly TestLLUDPServer ownerServer;
        readonly TestLLUDPServer strangerServer;
        readonly UdpClient ownerListener;
        readonly UdpClient strangerListener;
        readonly Socket ownerSocket;
        readonly Socket strangerSocket;
        readonly InventoryServiceStub inventory = new();
        readonly AssetServiceStub assets = new();
        readonly Dictionary<string, SceneObjectPart> partNames = new(StringComparer.Ordinal);
        readonly Dictionary<SceneObjectPart, string> ownedParts = new();
        readonly Dictionary<SceneObjectGroup, string> groupNames = new();
        readonly HashSet<UUID> fixtureUuids = new();
        uint circuit = 742200;
        int stored;
        int itemCounter;
        int tokenCounter;
        readonly Dictionary<string, string> tokens = new(StringComparer.Ordinal);

        public World(WorldSetup setup)
        {
            var helpers = new SceneHelpers();
            Scene = helpers.SetupScene("BuyFixture", RegionId, 1000, 1000);
            SeedIdentifiers(Scene);

            // The parcel every operation stands on. TestLandChannel answers
            // "no land"; a buy never rez, but the presence path stays quiet
            // over a parcel owned by the fixture agent, as in the sale fixture.
            var land = new LandData
            {
                OwnerID = OwnerId,
                GroupID = UUID.Zero,
                IsGroupOwned = false,
            };
            var parcel = InputProxy.For<ILandObject>((m, _) => m switch
            {
                "get_LandData" => land,
                _ => null,
            });
            Scene.LandChannel = InputProxy.For<ILandChannel>((m, _) => m switch
            {
                "GetLandObject" or "GetLandObjectClippedXY" => parcel,
                _ => null,
            });

            // The buy path reads no group powers: SetOwner takes the buyer's
            // active group from the client (BuySellModule 133), which the
            // shell leaves at Zero. The proxy keeps a stray membership query
            // from failing the fixture the way an absent module would not.
            Scene.RegisterModuleInterface<IGroupsModule>(InputProxy.For<IGroupsModule>((m, a) => null));

            var perms = new DefaultPermissionsModule();
            perms.Initialise(setup.NoPropagate
                ? Config("[Permissions]\npropagate_permissions = false\n")
                : new IniConfigSource());
            perms.AddRegion(Scene);
            if (Scene.RequestModuleInterface<IPermissionsModule>() is not DefaultPermissionsModule)
                throw new InvalidOperationException("DefaultPermissionsModule did not register");

            // The dialog module the BuySell refusals alert through. Its
            // RegionLoaded adds two console commands, which the harness never
            // runs; the registration is what BuySellModule.RegionLoaded reads.
            var dialog = new DialogModule();
            dialog.Initialise(new IniConfigSource());
            dialog.AddRegion(Scene);
            dialog.RegionLoaded(Scene);

            var buySell = new BuySellModule();
            buySell.Initialise(new IniConfigSource());
            buySell.AddRegion(Scene);
            // Unlike the sale fixture, the buy refusals alert through the
            // dialog module, so RegionLoaded runs now that the dialog module
            // is registered (BuySellModule 63-66).
            buySell.RegionLoaded(Scene);
            if (Scene.RequestModuleInterface<IBuySellModule>() is not BuySellModule)
                throw new InvalidOperationException("BuySellModule did not register");

            // The storage boundary: the scene's lazy service properties find
            // the stubs, and each buyer's inventory starts with its seeded
            // root, the owner's root carrying the one existing folder. The
            // harness's local service connectors win the first registration
            // (SceneBase.RegisterModuleInterface keeps the first module for
            // an interface), so the stubs go in as the fields the lazy
            // InventoryService and AssetService properties cache into (Scene.cs
            // 335, 337) instead. The inventory service's own row has its own
            // oracle.
            inventory.SeedRoot(OwnerId, RootFolderOwner);
            inventory.SeedRoot(StrangerId, RootFolderStranger);
            inventory.SeedFolder(new InventoryFolderBase(
                ObjectsFolder, "Objects", OwnerId, (short)FolderType.Object, RootFolderOwner, 1));
            // The fixed ids the services and the packet carry, so the tokens
            // mark only the genuinely random ones.
            foreach (UUID fixture in new[] { DeedId, CategoryFolder, RootFolderOwner, RootFolderStranger, ObjectsFolder })
                fixtureUuids.Add(fixture);
            SetMember(Scene, "m_InventoryService", inventory);
            SetMember(Scene, "m_AssetService", assets);

            foreach (var spec in setup.Groups)
                Add(spec);

            // The listeners bind before the circuits: SyncSend swallows
            // SocketExceptions, so an unbound port would drop the blue boxes
            // silently instead of failing the fixture.
            ownerListener = new UdpClient(new IPEndPoint(IPAddress.Loopback, OwnerPort));
            strangerListener = new UdpClient(new IPEndPoint(IPAddress.Loopback, StrangerPort));
            ownerServer = ClientStackHelpers.AddUdpServer(Scene);
            strangerServer = ClientStackHelpers.AddUdpServer(Scene);
            // StartInbound would create the server's socket; the harness never
            // starts it, and SyncSend needs one. A loopback-bound socket is
            // all SendTo asks of it (money-oracle precedent).
            ownerSocket = BoundSocket();
            strangerSocket = BoundSocket();
            SetMember(ownerServer, "m_udpSocket", ownerSocket);
            SetMember(strangerServer, "m_udpSocket", strangerSocket);
            OwnerClient = Client(OwnerId, OwnerSession, OwnerPort, ownerServer);
            StrangerClient = Client(StrangerId, StrangerSession, StrangerPort, strangerServer);

            // The money module: Initialise reads the section — EconomyModule
            // None turns m_enabled off exactly as the disabled registration
            // does — and the registration's enabled branch is seeded on the
            // two clients: the m_scenes entry LocateSceneClientIn walks and
            // the 303 subscription. The branch also registers the currency
            // endpoints on MainServer and queries the funds service, which
            // this harness does not run and the stubs do not stand in for.
            var money = new SampleMoneyModule();
            money.Initialise(setup.Money switch
            {
                MoneyVariant.Shipped => Config("[Economy]\n"),
                MoneyVariant.SellDisabled => Config("[Economy]\nSellEnabled = false\n"),
                MoneyVariant.ModuleDisabled => Config("[Economy]\nEconomyModule = None\n"),
                _ => throw new InvalidOperationException("unknown money variant"),
            });
            bool enabled = (bool)Get(money, "m_enabled");
            bool registered = setup.Money != MoneyVariant.ModuleDisabled;
            if (enabled != registered)
                throw new InvalidOperationException(
                    $"the module's enabled flag ({enabled}) disagrees with the variant ({registered})");
            if (registered)
                SeedMoney(money);

            // Warm the effective-permissions caches. The first aggregation of a
            // group (AggregatePerms, SceneObjectGroup.Inventory.cs) schedules a
            // full update on the group root; if that happened inside a case, the
            // case's own permission gate would schedule it and the recording
            // would no longer show only what the operation did.
            foreach (var group in Scene.GetSceneObjectGroups())
            {
                _ = group.EffectiveOwnerPerms;
                _ = group.EffectiveEveryOnePerms;
            }

            // Admission stamps every group changed (the recording would show
            // the stamp whatever the operation did), so the flag clears here
            // and a case records only the operation's own stamp.
            foreach (var group in Scene.GetSceneObjectGroups())
            {
                group.HasGroupChanged = false;
                foreach (var part in group.Parts)
                    part.ClearUpdateSchedule();
            }
            ClearWire();
        }

        public void Dispose()
        {
            ownerListener.Dispose();
            strangerListener.Dispose();
            ownerSocket.Dispose();
            strangerSocket.Dispose();
        }

        static Socket BoundSocket()
        {
            Socket socket = new(AddressFamily.InterNetwork, SocketType.Dgram, ProtocolType.Udp);
            socket.Bind(new IPEndPoint(IPAddress.Loopback, 0));
            return socket;
        }

        /// <summary>The subscription OnNewClient makes at 302-305 for a
        /// connected client: the module's ObjectBuy joins the view's event.</summary>
        void SeedMoney(SampleMoneyModule money)
        {
            // AddRegion's enabled branch keys the scene by its RegionInfo's
            // handle (153-160); the shell's world locations are zero, so the
            // handle is zero, and LocateSceneClientIn never reads the key
            // back — it walks the values.
            var scenes = (Dictionary<ulong, Scene>)Get(money, "m_scenes");
            scenes[0] = Scene;
            MethodInfo handler = typeof(SampleMoneyModule).GetMethod(
                "ObjectBuy", BindingFlags.Instance | BindingFlags.Public);
            if (handler is null)
                throw new InvalidOperationException("SampleMoneyModule.ObjectBuy was not found");
            foreach (LLClientView client in new[] { OwnerClient, StrangerClient })
            {
                client.OnObjectBuy += (ObjectBuy)Delegate.CreateDelegate(
                    typeof(ObjectBuy), money, handler);
            }
        }

        static IniConfigSource Config(string text) => new(new StringReader(text));

        public SceneObjectPart Part(string name) => partNames[name];

        SceneObjectGroup GroupByName(string name)
        {
            foreach (var (group, groupName) in groupNames)
                if (groupName == name)
                    return group;
            throw new InvalidOperationException("the fixture names no group " + name);
        }

        void Add(GroupSpec spec)
        {
            List<SceneObjectPart> built = new();
            // AddPart does not derive an offset from where a part stands, so a
            // fixture child carries the world delta from its root as its
            // offset.
            var root = spec.Parts[0];
            for (int i = 0; i < spec.Parts.Count; i++)
            {
                var ps = spec.Parts[i];
                var part = NewPart(ps);
                if (i > 0)
                    part.setOffsetPosition(new Vector3(ps.X - root.X, ps.Y - root.Y, ps.Z - root.Z));
                built.Add(part);
                partNames[ps.Name] = part;
                ownedParts[part] = ps.Name;
            }
            var group = new SceneObjectGroup(built[0]);
            for (int i = 1; i < built.Count; i++)
                group.AddPart(built[i]);
            // The task items go in after the group exists: AddInventoryItem
            // reads ParentGroup (SceneObjectPartInventory 1105), and the
            // group constructor may not carry the root's parent yet.
            for (int i = 0; i < built.Count; i++)
            {
                built[i].SetParent(group);
                foreach (var ts in spec.Parts[i].Items)
                    built[i].Inventory.AddInventoryItem(BuildItem(ts, built[i]), true);
            }
            if (!Scene.AddNewSceneObject(group, true))
                throw new InvalidOperationException("the scene refused group " + spec.Name);
            groupNames[group] = spec.Name;
        }

        SceneObjectPart NewPart(PartSpec ps)
        {
            var shape = PrimitiveBaseShape.CreateBox();
            shape.TextureEntry = null;
            var part = new SceneObjectPart(
                ResolveOwner(ps.Owner),
                shape,
                new Vector3(ps.X, ps.Y, ps.Z),
                Quaternion.Identity,
                Vector3.Zero)
            {
                UUID = FixtureUuid(0x300 + stored),
                Name = ps.Name,
                CreationDate = FixtureCreationDate,
                PseudoCRC = 7420 + stored,
            };
            stored++;
            fixtureUuids.Add(part.UUID);
            part.BaseMask = ps.BaseMask;
            part.OwnerMask = ps.OwnerMask;
            part.GroupMask = ps.GroupMask;
            part.EveryoneMask = ps.EveryoneMask;
            part.NextOwnerMask = ps.NextOwnerMask;
            part.LastOwnerID = FixtureLastOwner;
            part.RezzerID = FixtureRezzer;
            part.Rezzed = FixtureRezzed;
            part.CreatorID = FixtureCreator;
            part.ClickAction = ps.ClickAction;
            if (ps.Owner == "deed")
                part.GroupID = DeedId;
            if (ps.Group is { } groupId)
                part.GroupID = groupId;
            part.ObjectSaleType = ps.SaleType;
            part.SalePrice = ps.SalePrice;
            return part;
        }

        TaskInventoryItem BuildItem(TaskItemSpec ts, SceneObjectPart part)
        {
            int index = itemCounter++;
            ts.ItemUuid = FixtureUuid(0x400 + index);
            ts.ItemAssetId = FixtureUuid(0x500 + index);
            fixtureUuids.Add(ts.ItemUuid);
            fixtureUuids.Add(ts.ItemAssetId);
            return new TaskInventoryItem
            {
                ItemID = ts.ItemUuid,
                Name = ts.Name,
                Description = "",
                Type = ts.Type,
                InvType = ts.InvType,
                Flags = ts.Flags,
                BasePermissions = ts.Base,
                CurrentPermissions = ts.Current,
                NextPermissions = ts.Next,
                EveryonePermissions = ts.Everyone,
                GroupPermissions = ts.Group,
                OwnerID = ts.Owner is { } who ? ResolveOwner(who) : part.OwnerID,
                LastOwnerID = FixtureLastOwner,
                AssetID = ts.ItemAssetId,
                CreatorID = FixtureCreator,
                CreatorData = "",
                CreationDate = FixtureItemCreationDate,
                ExperienceID = UUID.Zero,
            };
        }

        static UUID ResolveOwner(string owner) => owner switch
        {
            "owner" => OwnerId,
            "stranger" => StrangerId,
            "deed" => DeedId,
            _ => throw new InvalidOperationException("unknown owner " + owner),
        };

        /// <summary>
        /// ClientStackHelpers.AddChildClient with a distinct remote endpoint
        /// per viewer, because the UDP server keys a client by that endpoint.
        /// The endpoint carries a bound loopback listener: the instant-message
        /// datagrams the blue boxes send go straight to the socket, and the
        /// listener is where the recording reads them.
        /// </summary>
        LLClientView Client(UUID agent, UUID session, int port, TestLLUDPServer server)
        {
            var endpoint = new IPEndPoint(IPAddress.Loopback, port);
            var code = ++circuit;
            var packet = new UseCircuitCodePacket
            {
                CircuitCode = new UseCircuitCodePacket.CircuitCodeBlock
                {
                    Code = code,
                    ID = agent,
                    SessionID = session,
                },
            };
            var bytes = packet.ToBytes();
            var buffer = new UDPPacketBuffer(endpoint);
            buffer.DataLength = bytes.Length;
            Buffer.BlockCopy(bytes, 0, buffer.Data, 0, bytes.Length);
            var data = new AgentCircuitData { AgentID = agent, SessionID = session };
            Scene.AuthenticateHandler.AddNewCircuit(code, data);
            server.PacketReceived(buffer);
            var presence = Scene.GetScenePresence(agent);
            if (presence is null)
                throw new InvalidOperationException("the circuit created no presence for " + agent);
            if (presence.ControllingClient is not LLClientView client)
                throw new InvalidOperationException(
                    "the child circuit has no LLClientView; presence "
                    + presence.UUID
                    + " holds "
                    + (presence.ControllingClient?.GetType().FullName ?? "null"));
            // ScenePresence defaults to the child agent (SceneGraph.cs 733),
            // and the harness never runs the login flow that promotes a
            // viewer to the region's root. The buy gates read the child flag
            // — LocateSceneClientIn (615–627) and SendBlueBoxMessage (3408) —
            // so the case sets it false, as the pin's own characterization
            // test does. The child case's input sets it true again.
            presence.IsChildAgent = false;
            client.IsActive = true;
            return client;
        }

        // ---------------------------------------------------------- recording

        public JsonObject Record(JsonObject input)
        {
            var before = Snapshot();
            string threw = null;
            string detail = null;
            try
            {
                RunOp(input);
            }
            catch (Exception e)
            {
                // The reflection invoke wraps the pin's throw; the fixture
                // records the pin's own exception type and message.
                var inner = e is TargetInvocationException tie && tie.InnerException is { } cause
                    ? cause
                    : e;
                threw = inner.GetType().Name;
                detail = inner.Message;
            }
            var row = new JsonObject
            {
                ["name"] = input["name"]?.GetValue<string>(),
                ["input"] = (JsonObject)input.DeepClone(),
                ["threw"] = threw,
            };
            if (detail is not null)
                row["detail"] = detail;
            row["before"] = before;
            row["scene"] = RecordScene();
            // No pump: a buy schedules full updates as flags, so the queues
            // below are what the operation itself left, and HasGroupChanged
            // stays as the operation set it.
            row["wire"] = RecordWire();
            return row;
        }

        public void RunOp(JsonObject input)
        {
            switch (input["op"].GetValue<string>())
            {
                case "buy":
                    RunBuy(input);
                    break;
                default:
                    throw new InvalidOperationException("unknown op " + input["op"]);
            }
        }

        /// <summary>
        /// The case's presence and group state, then the packet through the
        /// pin's own handler. The child and deleted flags land on the presence
        /// and the deleted flag on the group, exactly as the pin's own
        /// lifecycle would leave them, and LocateSceneClientIn and the
        /// not-found check then read them.
        /// </summary>
        void RunBuy(JsonObject input)
        {
            UUID agentId = Agent(input);
            LLClientView client = (LLClientView)ClientFor(agentId);

            if (input["child"] is { } child && child.GetValue<bool>())
            {
                ScenePresence presence = Scene.GetScenePresence(agentId);
                if (presence is null)
                    throw new InvalidOperationException("no presence for the acting agent");
                presence.IsChildAgent = true;
            }
            if (input["deleted_presence"] is { } deleted && deleted.GetValue<bool>())
            {
                ScenePresence presence = Scene.GetScenePresence(agentId);
                if (presence is null)
                    throw new InvalidOperationException("no presence for the acting agent");
                SetMember(presence, "<IsDeleted>k__BackingField", true);
            }
            if (input["deleted_group"] is { } dg)
            {
                SceneObjectGroup group = GroupByName(dg.GetValue<string>());
                SetMember(group, "<IsDeleted>k__BackingField", true);
            }

            UUID session = agentId == OwnerId ? OwnerSession : StrangerSession;
            var packet = new ObjectBuyPacket
            {
                AgentData =
                {
                    AgentID = agentId,
                    SessionID = session,
                    GroupID = UUID.Zero,
                    CategoryID = input["category"] is { } category
                        && category.GetValue<string>() == "zero"
                            ? UUID.Zero
                            : CategoryFolder,
                },
            };
            var blocks = new List<ObjectBuyPacket.ObjectDataBlock>();
            foreach (var node in input["blocks"].AsArray())
            {
                blocks.Add(new ObjectBuyPacket.ObjectDataBlock
                {
                    ObjectLocalID = Local(node["local"]),
                    SaleType = (byte)node["type"].GetValue<double>(),
                    SalePrice = (int)node["price"].GetValue<double>(),
                });
            }
            packet.ObjectData = blocks.ToArray();

            // HandleObjectBuy is registered doasync (LLClientView 8651) and
            // ProcessInPacket would queue it on a job engine the harness never
            // starts, so the case invokes the private static handler itself.
            // The handler, the money module event, the gates, the BuySell
            // module, the dialog module and the service stubs are the pin's own
            // code.
            var handler = typeof(LLClientView).GetMethod(
                "HandleObjectBuy", BindingFlags.NonPublic | BindingFlags.Static);
            if (handler is null)
                throw new InvalidOperationException("LLClientView.HandleObjectBuy is missing");
            handler.Invoke(null, new object[] { client, packet });
        }

        UUID Agent(JsonObject input) => (input["agent"]?.GetValue<string>() ?? "owner") switch
        {
            "owner" => OwnerId,
            "stranger" => StrangerId,
            _ => throw new InvalidOperationException("unknown agent"),
        };

        IClientAPI ClientFor(UUID agent) => agent == OwnerId ? OwnerClient : StrangerClient;

        uint Local(JsonNode node) =>
            node is JsonValue value && value.TryGetValue<string>(out var name)
                ? partNames.TryGetValue(name, out var part)
                    ? part.LocalId
                    : throw new InvalidOperationException("the fixture names no part " + name)
                : (uint)node.GetValue<double>();

        // ------------------------------------------------------- the snapshot

        JsonObject Snapshot()
        {
            var list = Scene.GetSceneObjectGroups().ToList();
            list.Sort((x, y) => x.LocalId.CompareTo(y.LocalId));
            var groups = new JsonArray();
            foreach (var group in list)
            {
                var members = new JsonArray();
                foreach (var part in group.PartsInLinkOrder)
                    members.Add(RecordPart(part));
                groups.Add(new JsonObject
                {
                    ["name"] = groupNames.TryGetValue(group, out var name) ? name : null,
                    ["uuid"] = group.UUID.ToString(),
                    ["local"] = group.LocalId,
                    ["changed"] = group.HasGroupChanged,
                    ["members"] = members,
                });
            }
            return new JsonObject { ["groups"] = groups };
        }

        JsonObject RecordScene()
        {
            var row = Snapshot();
            row["services"] = RecordServices();
            return row;
        }

        /// <summary>
        /// The part's uuid as the fixture records it. A buy never generates a
        /// part; every part uuid is a fixture uuid, and a label keeps the
        /// shape the sale fixture uses for the ids the services drew.
        /// </summary>
        string UuidLabel(UUID uuid, uint localId) =>
            fixtureUuids.Contains(uuid) ? uuid.ToString() : "gen:" + localId.ToString();

        JsonObject RecordPart(SceneObjectPart part) => new()
        {
            ["name"] = ownedParts.TryGetValue(part, out var name) ? name : null,
            ["uuid"] = UuidLabel(part.UUID, part.LocalId),
            ["local"] = part.LocalId,
            ["owner"] = part.OwnerID.ToString(),
            ["group_id"] = part.GroupID.ToString(),
            ["last_owner"] = part.LastOwnerID.ToString(),
            ["base_mask"] = part.BaseMask,
            ["owner_mask"] = part.OwnerMask,
            ["group_mask"] = part.GroupMask,
            ["everyone_mask"] = part.EveryoneMask,
            ["next_owner_mask"] = part.NextOwnerMask,
            ["sale_type"] = part.ObjectSaleType,
            ["sale_price"] = part.SalePrice,
            ["click_action"] = part.ClickAction,
            // The word and the flags are the pin's internal scheduling state;
            // the crc steps with every schedule, so all three are recorded and
            // the replay compares them.
            ["word"] = (uint)part.UpdateFlag,
            ["flags"] = (uint)part.Flags,
            ["crc"] = part.PseudoCRC,
            ["items"] = RecordItems(part),
        };

        /// <summary>The task items in the order the module's own walk sees
        /// them: GetInventoryList, then each item by id.</summary>
        JsonArray RecordItems(SceneObjectPart part)
        {
            var array = new JsonArray();
            foreach (UUID itemId in part.Inventory.GetInventoryList())
            {
                var item = part.Inventory.GetInventoryItem(itemId);
                if (item is null)
                    continue;
                array.Add(new JsonObject
                {
                    ["item_id"] = item.ItemID.ToString(),
                    ["name"] = item.Name,
                    ["description"] = item.Description,
                    ["type"] = item.Type,
                    ["inv_type"] = item.InvType,
                    ["flags"] = item.Flags,
                    ["base"] = item.BasePermissions,
                    ["current"] = item.CurrentPermissions,
                    ["next"] = item.NextPermissions,
                    ["everyone"] = item.EveryonePermissions,
                    ["group"] = item.GroupPermissions,
                    ["owner"] = item.OwnerID.ToString(),
                    ["last_owner"] = item.LastOwnerID.ToString(),
                    ["group_id"] = item.GroupID.ToString(),
                    ["asset_id"] = item.AssetID.ToString(),
                    ["creator_id"] = item.CreatorID.ToString(),
                    ["creator_data"] = item.CreatorData,
                    ["creation_date"] = item.CreationDate,
                    ["experience_id"] = item.ExperienceID.ToString(),
                });
            }
            return array;
        }

        /// <summary>
        /// The storage boundary after the operation: the assets the scene
        /// stored, the folders and items the inventory service took, each with
        /// the fields the packet builders and the replay read. The random ids
        /// ride as tokens in first-seen order, and the two wall-clock dates as
        /// markers.
        /// </summary>
        JsonObject RecordServices()
        {
            var storedAssets = new JsonArray();
            foreach (var asset in assets.Stored)
            {
                storedAssets.Add(new JsonObject
                {
                    ["id"] = Token(asset.FullID),
                    ["name"] = asset.Name,
                    ["description"] = asset.Description,
                    ["type"] = asset.Type,
                    ["creator"] = asset.CreatorID,
                    ["data_len"] = asset.Data.Length,
                    ["data_sha256"] = Convert.ToHexString(
                        SHA256.HashData(asset.Data)).ToLowerInvariant(),
                    ["xml"] = XmlExtracts(asset.Data),
                });
            }
            var folders = new JsonArray();
            foreach (var folder in inventory.FoldersAdded)
            {
                folders.Add(new JsonObject
                {
                    ["id"] = Token(folder.ID),
                    ["name"] = folder.Name,
                    ["owner"] = folder.Owner.ToString(),
                    ["type"] = folder.Type,
                    ["parent"] = Token(folder.ParentID),
                    ["version"] = folder.Version,
                });
            }
            var items = new JsonArray();
            foreach (var item in inventory.ItemsAdded)
            {
                items.Add(new JsonObject
                {
                    ["id"] = Token(item.ID),
                    ["asset_id"] = Token(item.AssetID),
                    ["folder"] = Token(item.Folder),
                    ["name"] = item.Name,
                    ["description"] = item.Description,
                    ["asset_type"] = item.AssetType,
                    ["inv_type"] = item.InvType,
                    ["base"] = item.BasePermissions,
                    ["current"] = item.CurrentPermissions,
                    ["next"] = item.NextPermissions,
                    ["everyone"] = item.EveryOnePermissions,
                    ["group"] = item.GroupPermissions,
                    ["flags"] = item.Flags,
                    ["creator_id"] = item.CreatorId,
                    ["creator_data"] = item.CreatorData,
                    ["owner"] = item.Owner.ToString(),
                    ["group_id"] = item.GroupID.ToString(),
                    ["group_owned"] = item.GroupOwned,
                    ["sale_price"] = item.SalePrice,
                    ["sale_type"] = item.SaleType,
                    ["creation_date"] = Wall(),
                    ["experience_id"] = item.ExperienceID.ToString(),
                });
            }
            return new JsonObject
            {
                ["assets"] = storedAssets,
                ["folders"] = folders,
                ["items"] = items,
            };
        }

        /// <summary>
        /// The xml's representative literals: the root part's sale fields, its
        /// owner and the shape counts. The digest above carries the whole
        /// document; these are the fields the copy's sale reset writes.
        /// </summary>
        static JsonObject XmlExtracts(byte[] data)
        {
            string text = Encoding.UTF8.GetString(data);
            return new JsonObject
            {
                ["sale_price"] = First(text, @"<SalePrice>(-?\d+)</SalePrice>"),
                ["sale_type"] = First(text, @"<ObjectSaleType>(\d+)</ObjectSaleType>"),
                ["click_action"] = First(text, @"<ClickAction>(\d+)</ClickAction>"),
                ["owner"] = First(text, @"<OwnerID>\s*(?:<UUID>\s*)?([0-9a-fA-F-]{36})"),
                ["last_owner"] = First(text, @"<LastOwnerID>\s*(?:<UUID>\s*)?([0-9a-fA-F-]{36})"),
                ["parts"] = Count(text, "<SceneObjectPart"),
                ["items"] = Count(text, "<TaskInventoryItem"),
            };
        }

        static string First(string text, string pattern)
        {
            Match match = Regex.Match(text, pattern);
            return match.Success ? match.Groups[1].Value : null;
        }

        static int Count(string text, string needle)
        {
            int count = 0;
            int index = 0;
            while ((index = text.IndexOf(needle, index, StringComparison.Ordinal)) >= 0)
            {
                count++;
                index += needle.Length;
            }
            return count;
        }

        /// <summary>The wall clock as the fixture records it.</summary>
        static JsonObject Wall() => new() { ["wall"] = true };

        /// <summary>A random uuid as a first-seen-order token, so equal ids
        /// stay equal and the fixture stays comparable. The zero uuid — the
        /// null blocks the descendents packets carry — keeps its own label.</summary>
        string Token(UUID uuid)
        {
            if (uuid.IsZero())
                return "zero";
            if (fixtureUuids.Contains(uuid))
                return uuid.ToString();
            string key = uuid.ToString();
            if (tokens.TryGetValue(key, out string known))
                return known;
            string token = "r" + tokenCounter++.ToString();
            tokens[key] = token;
            return token;
        }

        // ----------------------------------------------------------- the wire

        JsonObject RecordWire()
        {
            var clients = new JsonArray();
            clients.Add(ClientWire("owner", OwnerClient, ownerServer, ownerListener));
            clients.Add(ClientWire("stranger", StrangerClient, strangerServer, strangerListener));
            return new JsonObject { ["clients"] = clients };
        }

        JsonObject ClientWire(string who, LLClientView client, TestLLUDPServer server, UdpClient listener)
        {
            var packets = new JsonArray();
            for (int i = 0; i < server.PacketsSent.Count; i++)
            {
                packets.Add(RecordPacket(server.PacketsSent[i], server.CategoriesSent[i]));
            }
            server.PacketsSent.Clear();
            server.CategoriesSent.Clear();
            var sent = new JsonArray();
            foreach (byte[] datagram in DrainListener(listener))
                sent.Add(DecodeDatagram(datagram));
            return new JsonObject
            {
                ["who"] = who,
                ["props"] = DrainQueue(client, "m_entityProps", true),
                ["updates"] = DrainQueue(client, "m_entityUpdates", false),
                ["packets"] = packets,
                ["datagrams"] = sent,
            };
        }

        void ClearWire()
        {
            DrainQueue(OwnerClient, "m_entityProps", true);
            DrainQueue(OwnerClient, "m_entityUpdates", false);
            DrainQueue(StrangerClient, "m_entityProps", true);
            DrainQueue(StrangerClient, "m_entityUpdates", false);
            ownerServer.PacketsSent.Clear();
            ownerServer.CategoriesSent.Clear();
            strangerServer.PacketsSent.Clear();
            strangerServer.CategoriesSent.Clear();
            DrainListener(ownerListener);
            DrainListener(strangerListener);
        }

        /// <summary>Reads the listener until it stays quiet for a moment: the
        /// instant-message datagrams travel straight to the socket, so they
        /// land here and nowhere else. SyncSend is synchronous, so by the time
        /// the operation returns every datagram is already queued.</summary>
        List<byte[]> DrainListener(UdpClient listener)
        {
            var datagrams = new List<byte[]>();
            listener.Client.ReceiveTimeout = 50;
            while (true)
            {
                try
                {
                    IPEndPoint from = new(IPAddress.Any, 0);
                    byte[] datum = listener.Receive(ref from);
                    datagrams.Add(datum);
                }
                catch (SocketException)
                {
                    return datagrams;
                }
            }
        }

        /// <summary>
        /// The queue in dequeue order, with the multiplicity: a part queued
        /// twice records twice. The sale replay compares the order the blocks
        /// ran in, so this one does not sort.
        /// </summary>
        static JsonArray DrainQueue(LLClientView client, string field, bool props)
        {
            var queue = typeof(LLClientView)
                    .GetField(field, BindingFlags.Instance | BindingFlags.NonPublic)
                    ?.GetValue(client) as PriorityQueue
                ?? throw new InvalidOperationException("LLClientView." + field + " is missing");
            var array = new JsonArray();
            while (queue.TryDequeue(out EntityUpdate update))
            {
                if (update?.Entity is null)
                    continue;
                array.Add(new JsonObject
                {
                    ["local"] = update.Entity.LocalId,
                    ["flags"] = props ? (uint)update.PropsFlags : (uint)update.Flags,
                });
            }
            return array;
        }

        JsonObject RecordPacket(Packet packet, ThrottleOutPacketType category)
        {
            switch (packet)
            {
                case AgentAlertMessagePacket alert:
                    return new JsonObject
                    {
                        ["kind"] = "agent_alert",
                        ["category"] = category.ToString(),
                        ["message"] = DecodeMessage(alert.AlertData.Message),
                        ["modal"] = alert.AlertData.Modal,
                        ["agent"] = alert.AgentData.AgentID.ToString(),
                    };
                case UpdateCreateInventoryItemPacket create:
                    return new JsonObject
                    {
                        ["kind"] = "create_update",
                        ["category"] = category.ToString(),
                        ["agent"] = create.AgentData.AgentID.ToString(),
                        ["sim_approved"] = create.AgentData.SimApproved,
                        ["transaction_id"] = create.AgentData.TransactionID.ToString(),
                        ["item"] = RecordCreateItem(create.InventoryData[0]),
                    };
                case InventoryDescendentsPacket descendents:
                    return new JsonObject
                    {
                        ["kind"] = "descendents",
                        ["category"] = category.ToString(),
                        ["agent"] = descendents.AgentData.AgentID.ToString(),
                        ["folder"] = Token(descendents.AgentData.FolderID),
                        ["owner"] = descendents.AgentData.OwnerID.ToString(),
                        ["version"] = descendents.AgentData.Version,
                        ["descendents"] = descendents.AgentData.Descendents,
                        ["folder_data"] = RecordFolderBlocks(descendents.FolderData),
                        ["item_data"] = RecordItemBlocks(descendents.ItemData),
                    };
                default:
                    return new JsonObject
                    {
                        ["kind"] = packet.Type.ToString(),
                        ["category"] = category.ToString(),
                    };
            }
        }

        JsonObject RecordCreateItem(UpdateCreateInventoryItemPacket.InventoryDataBlock block) => new()
        {
            ["item_id"] = Token(block.ItemID),
            ["folder"] = Token(block.FolderID),
            ["callback_id"] = block.CallbackID,
            ["creator"] = block.CreatorID.ToString(),
            ["owner"] = block.OwnerID.ToString(),
            ["group_id"] = block.GroupID.ToString(),
            ["base_mask"] = block.BaseMask,
            ["owner_mask"] = block.OwnerMask,
            ["group_mask"] = block.GroupMask,
            ["everyone_mask"] = block.EveryoneMask,
            ["next_owner_mask"] = block.NextOwnerMask,
            ["group_owned"] = block.GroupOwned,
            ["asset_id"] = Token(block.AssetID),
            ["type"] = block.Type,
            ["inv_type"] = block.InvType,
            ["flags"] = block.Flags,
            ["sale_type"] = block.SaleType,
            ["sale_price"] = block.SalePrice,
            ["name"] = DecodeMessage(block.Name),
            ["description"] = DecodeMessage(block.Description),
            ["creation_date"] = Wall(),
            // The call site's fixed constants keep the formula deterministic,
            // but the random item and asset ids feed the sum, so the value is
            // not storable (the take oracle's top-level crc section pins the
            // same call site); the replay re-computes it.
            ["crc"] = new JsonObject { ["random_ids"] = true },
        };

        JsonArray RecordFolderBlocks(InventoryDescendentsPacket.FolderDataBlock[] blocks)
        {
            var array = new JsonArray();
            if (blocks is null)
                return array;
            foreach (var block in blocks)
            {
                if (block is null)
                {
                    array.Add(null);
                    continue;
                }
                array.Add(new JsonObject
                {
                    ["folder_id"] = Token(block.FolderID),
                    ["parent_id"] = Token(block.ParentID),
                    ["type"] = block.Type,
                    ["name"] = DecodeMessage(block.Name),
                });
            }
            return array;
        }

        /// <summary>
        /// The shape <c>AddNullItemBlockToDescendentsPacket</c> (2567–2598)
        /// writes for an empty item list: every field zero except <c>Type</c>
        /// −1, and no CRC — "No need to add CRC". A block in that shape records
        /// its wire values exactly; a real block's creation date is the wall
        /// clock and its CRC carries it, so those two ride as markers.
        /// </summary>
        static bool IsNullItemBlock(InventoryDescendentsPacket.ItemDataBlock block) =>
            block.ItemID == UUID.Zero
            && block.FolderID == UUID.Zero
            && block.CreatorID == UUID.Zero
            && block.OwnerID == UUID.Zero
            && block.GroupID == UUID.Zero
            && block.AssetID == UUID.Zero
            && block.BaseMask == 0
            && block.OwnerMask == 0
            && block.GroupMask == 0
            && block.EveryoneMask == 0
            && block.NextOwnerMask == 0
            && !block.GroupOwned
            && block.Type == -1
            && block.InvType == 0
            && block.Flags == 0
            && block.SaleType == 0
            && block.SalePrice == 0
            && block.CreationDate == 0
            && block.CRC == 0
            && block.Name.Length == 0
            && block.Description.Length == 0;

        JsonArray RecordItemBlocks(InventoryDescendentsPacket.ItemDataBlock[] blocks)
        {
            var array = new JsonArray();
            if (blocks is null)
                return array;
            foreach (var block in blocks)
            {
                if (block is null)
                {
                    array.Add(null);
                    continue;
                }
                if (IsNullItemBlock(block))
                {
                    // The null block: the wire values, with the CRC the pin
                    // never computes.
                    array.Add(new JsonObject
                    {
                        ["item_id"] = block.ItemID.ToString(),
                        ["folder_id"] = block.FolderID.ToString(),
                        ["creator"] = block.CreatorID.ToString(),
                        ["owner"] = block.OwnerID.ToString(),
                        ["group_id"] = block.GroupID.ToString(),
                        ["base_mask"] = block.BaseMask,
                        ["owner_mask"] = block.OwnerMask,
                        ["group_mask"] = block.GroupMask,
                        ["everyone_mask"] = block.EveryoneMask,
                        ["next_owner_mask"] = block.NextOwnerMask,
                        ["group_owned"] = block.GroupOwned,
                        ["asset_id"] = block.AssetID.ToString(),
                        ["type"] = block.Type,
                        ["inv_type"] = block.InvType,
                        ["flags"] = block.Flags,
                        ["sale_type"] = block.SaleType,
                        ["sale_price"] = block.SalePrice,
                        ["name"] = DecodeMessage(block.Name),
                        ["description"] = DecodeMessage(block.Description),
                        ["creation_date"] = block.CreationDate,
                        ["crc"] = block.CRC,
                        ["null_block"] = true,
                    });
                    continue;
                }
                array.Add(new JsonObject
                {
                    ["item_id"] = Token(block.ItemID),
                    ["folder_id"] = Token(block.FolderID),
                    ["creator"] = block.CreatorID.ToString(),
                    ["owner"] = block.OwnerID.ToString(),
                    ["group_id"] = block.GroupID.ToString(),
                    ["base_mask"] = block.BaseMask,
                    ["owner_mask"] = block.OwnerMask,
                    ["group_mask"] = block.GroupMask,
                    ["everyone_mask"] = block.EveryoneMask,
                    ["next_owner_mask"] = block.NextOwnerMask,
                    ["group_owned"] = block.GroupOwned,
                    ["asset_id"] = Token(block.AssetID),
                    ["type"] = block.Type,
                    ["inv_type"] = block.InvType,
                    ["flags"] = block.Flags,
                    ["sale_type"] = block.SaleType,
                    ["sale_price"] = block.SalePrice,
                    ["name"] = DecodeMessage(block.Name),
                    ["description"] = DecodeMessage(block.Description),
                    ["creation_date"] = Wall(),
                    // The moved items' creation dates are the wall clock, and
                    // this block's CRC carries the real creation date, so the
                    // sum rides as a marker; the probes case pins the
                    // real-argument formula with deterministic arguments.
                    ["crc"] = Wall(),
                });
            }
            return array;
        }

        /// <summary>
        /// A datagram that went straight to the socket. The instant message
        /// (id 254, the blue box) decodes field by field; anything else
        /// records its id and length. The sequence number is the server's
        /// counter at send time and rides as a marker.
        /// </summary>
        static JsonObject DecodeDatagram(byte[] data)
        {
            ushort id = HeaderId(data);
            if (id == 254)
                return DecodeInstantMessage(data);
            return new JsonObject
            {
                ["kind"] = "buffer",
                ["id"] = id,
                ["flags"] = data.Length > 0 ? data[0] : 0,
                ["len"] = data.Length,
            };
        }

        static ushort HeaderId(byte[] data)
        {
            // Low frequency: ff ff then the big-endian id (the header the
            // instant message carries is built at LLClientView 1159).
            if (data.Length >= 10 && data[6] == 0xff && data[7] == 0xff)
                return (ushort)((data[8] << 8) + data[9]);
            if (data.Length >= 8 && data[6] == 0xff)
                return data[7];
            return data.Length >= 6 ? data[5] : (ushort)0;
        }

        /// <summary>
        /// The improved instant message `SendInstantMessage` builds by hand
        /// (LLClientView 1167-1250): the ten-byte header, then the agent ids,
        /// the dialog and session fields, the wall-clock timestamp and the
        /// three length-prefixed texts. The little-endian u32s are
        /// `UIntToBytesSafepos` (UtilsConversions.cs 1458, the raw memory
        /// write).
        /// </summary>
        static JsonObject DecodeInstantMessage(byte[] data)
        {
            int pos = 10;
            UUID from = ReadUuid(data, ref pos);
            UUID session = ReadUuid(data, ref pos);
            byte fromGroup = data[pos++];
            UUID to = ReadUuid(data, ref pos);
            uint estate = ReadUIntLe(data, ref pos);
            UUID region = ReadUuid(data, ref pos);
            float[] position = [ReadSingleLe(data, ref pos), ReadSingleLe(data, ref pos), ReadSingleLe(data, ref pos)];
            byte offline = data[pos++];
            byte dialog = data[pos++];
            UUID imSession = ReadUuid(data, ref pos);
            ReadUIntLe(data, ref pos); // the wall-clock timestamp
            int nameLen = data[pos++];
            string fromName = Encoding.UTF8.GetString(data, pos, nameLen);
            pos += nameLen;
            int messageLen = ReadUInt16Le(data, ref pos);
            string message = Encoding.UTF8.GetString(data, pos, messageLen);
            pos += messageLen;
            int bucketLen = ReadUInt16Le(data, ref pos);
            pos += bucketLen;
            return new JsonObject
            {
                ["kind"] = "instant_message",
                ["flags"] = data[0],
                ["seq"] = new JsonObject { ["seq"] = true },
                ["from"] = from.ToString(),
                ["session"] = session.ToString(),
                ["from_group"] = fromGroup != 0,
                ["to"] = to.ToString(),
                ["estate"] = estate,
                ["region"] = region.ToString(),
                ["position"] = new JsonArray { D(position[0]), D(position[1]), D(position[2]) },
                ["offline"] = offline,
                ["dialog"] = dialog,
                ["im_session"] = imSession.ToString(),
                ["timestamp"] = Wall(),
                ["from_name"] = fromName,
                ["message"] = message,
                ["bucket_len"] = bucketLen,
                ["total_len"] = data.Length,
            };
        }

        static UUID ReadUuid(byte[] data, ref int pos)
        {
            var uuid = new UUID(data, pos);
            pos += 16;
            return uuid;
        }

        static uint ReadUIntLe(byte[] data, ref int pos)
        {
            uint value = (uint)(data[pos] | (data[pos + 1] << 8) | (data[pos + 2] << 16) | (data[pos + 3] << 24));
            pos += 4;
            return value;
        }

        static ushort ReadUInt16Le(byte[] data, ref int pos)
        {
            ushort value = (ushort)(data[pos] | (data[pos + 1] << 8));
            pos += 2;
            return value;
        }

        static float ReadSingleLe(byte[] data, ref int pos)
        {
            float value = BitConverter.ToSingle(data, pos);
            pos += 4;
            return value;
        }

        static string DecodeMessage(byte[] bytes)
        {
            int end = 0;
            while (end < bytes.Length && bytes[end] != 0)
                end++;
            return Encoding.UTF8.GetString(bytes, 0, end);
        }
    }

    // ------------------------------------------------------------- utilities

    /// <summary>A fixture uuid from the low word the fixture assigns.</summary>
    static UUID FixtureUuid(long low) =>
        new("71110000-0000-4000-8000-" + low.ToString("x12"));

    /// <summary>`Scene.cs` seeds the counter from Random.Shared.</summary>
    static void SeedIdentifiers(Scene scene)
    {
        var field = typeof(SceneBase).GetField(
            "m_lastAllocatedLocalId",
            BindingFlags.Instance | BindingFlags.NonPublic);
        if (field == null)
            throw new InvalidOperationException("SceneBase.m_lastAllocatedLocalId is missing");
        field.SetValue(scene, LocalIdBase);
    }

    static object Get(object target, string name)
    {
        for (Type type = target.GetType(); type is not null; type = type.BaseType)
        {
            FieldInfo field = type.GetField(
                name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly);
            if (field != null)
                return field.GetValue(target);
        }
        throw new InvalidOperationException(name + " was not found");
    }

    /// <summary>
    /// Sets a field or an auto-property's backing field by name, walking the
    /// base types: the deleted flag is EntityBase's, the server socket is
    /// OpenSimUDPBase's.
    /// </summary>
    static void SetMember(object target, string name, object value)
    {
        for (Type type = target.GetType(); type is not null; type = type.BaseType)
        {
            FieldInfo field = type.GetField(
                name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly);
            if (field != null)
            {
                field.SetValue(target, value);
                return;
            }
        }
        for (Type type = target.GetType(); type is not null; type = type.BaseType)
        {
            PropertyInfo property = type.GetProperty(
                name, BindingFlags.Instance | BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.DeclaredOnly);
            if (property?.GetSetMethod(true) != null)
            {
                property.SetValue(target, value);
                return;
            }
        }
        throw new InvalidOperationException(name + " was not found on " + target.GetType().FullName);
    }
}

/// <summary>
/// The inventory boundary as in-memory rows. AddItem and AddFolder keep what
/// they are given and answer true, as XInventoryService does for a fresh row:
/// its AddItem performs no folder-existence check, and its AddFolder refuses
/// only an id the store already carries (the new folder's type is None, which
/// skips the system-folder check entirely). GetRootFolder, GetFolderContent
/// and GetFolder answer the seeded and added rows; the content listing keeps
/// insertion order, as the dictionary-backed store does. Everything else the
/// interface declares the buy path never reaches, and throws.
/// </summary>
sealed class InventoryServiceStub : IInventoryService
{
    public readonly List<InventoryFolderBase> FoldersAdded = new();
    public readonly List<InventoryItemBase> ItemsAdded = new();

    readonly Dictionary<UUID, InventoryFolderBase> folders = new();
    readonly Dictionary<UUID, InventoryItemBase> items = new();
    readonly Dictionary<UUID, UUID> roots = new();

    public void SeedRoot(UUID owner, UUID rootId)
    {
        var root = new InventoryFolderBase(
            rootId, InventoryFolderBase.ROOT_FOLDER_NAME, owner, (short)FolderType.Root, UUID.Zero, 1);
        folders[rootId] = root;
        roots[owner] = rootId;
    }

    public void SeedFolder(InventoryFolderBase folder) => folders[folder.ID] = folder;

    public bool AddFolder(InventoryFolderBase folder)
    {
        if (folders.ContainsKey(folder.ID))
            return false;
        folders[folder.ID] = folder;
        FoldersAdded.Add(folder);
        return true;
    }

    public bool AddItem(InventoryItemBase item)
    {
        items[item.ID] = item;
        ItemsAdded.Add(item);
        return true;
    }

    public InventoryFolderBase GetRootFolder(UUID userID) =>
        roots.TryGetValue(userID, out UUID rootId) ? folders.GetValueOrDefault(rootId) : null;

    public InventoryFolderBase GetFolder(UUID userID, UUID folderID) =>
        folders.GetValueOrDefault(folderID);

    public InventoryFolderBase GetFolderForType(UUID userID, FolderType type)
    {
        UUID root = roots.TryGetValue(userID, out UUID r) ? r : UUID.Zero;
        foreach (InventoryFolderBase folder in folders.Values)
            if (folder.ParentID == root && folder.Type == (short)type)
                return folder;
        return null;
    }

    public InventoryCollection GetFolderContent(UUID userID, UUID folderID)
    {
        var under = new List<InventoryFolderBase>();
        var inside = new List<InventoryItemBase>();
        foreach (InventoryFolderBase folder in folders.Values)
            if (folder.ParentID == folderID)
                under.Add(folder);
        foreach (InventoryItemBase item in items.Values)
            if (item.Folder == folderID)
                inside.Add(item);
        return new InventoryCollection
        {
            Folders = under,
            Items = inside,
            OwnerID = userID,
            FolderID = folderID,
            Version = folders.TryGetValue(folderID, out InventoryFolderBase found) ? found.Version : 0,
            Descendents = under.Count + inside.Count,
        };
    }

    public InventoryItemBase GetItem(UUID userID, UUID itemID) =>
        items.GetValueOrDefault(itemID);

    public bool CreateUserInventory(UUID user) => throw NotReached(nameof(CreateUserInventory));
    public List<InventoryFolderBase> GetInventorySkeleton(UUID userId) => throw NotReached(nameof(GetInventorySkeleton));
    public InventoryCollection[] GetMultipleFoldersContent(UUID userID, UUID[] folderIDs) => throw NotReached(nameof(GetMultipleFoldersContent));
    public List<InventoryItemBase> GetFolderItems(UUID userID, UUID folderID) => throw NotReached(nameof(GetFolderItems));
    public bool UpdateFolder(InventoryFolderBase folder) => throw NotReached(nameof(UpdateFolder));
    public bool MoveFolder(InventoryFolderBase folder) => throw NotReached(nameof(MoveFolder));
    public bool DeleteFolders(UUID userID, List<UUID> folderIDs) => throw NotReached(nameof(DeleteFolders));
    public bool DeleteFolders(UUID userID, List<UUID> folderIDs, bool onlyIfTrash) => throw NotReached(nameof(DeleteFolders));
    public bool PurgeFolder(InventoryFolderBase folder) => throw NotReached(nameof(PurgeFolder));
    public bool UpdateItem(InventoryItemBase item) => throw NotReached(nameof(UpdateItem));
    public bool MoveItems(UUID ownerID, List<InventoryItemBase> moved) => throw NotReached(nameof(MoveItems));
    public bool DeleteItems(UUID userID, List<UUID> itemIDs) => throw NotReached(nameof(DeleteItems));
    public InventoryItemBase[] GetMultipleItems(UUID userID, UUID[] ids) => throw NotReached(nameof(GetMultipleItems));
    public bool HasInventoryForUser(UUID userID) => throw NotReached(nameof(HasInventoryForUser));
    public List<InventoryItemBase> GetActiveGestures(UUID userId) => throw NotReached(nameof(GetActiveGestures));
    public int GetAssetPermissions(UUID userID, UUID assetID) => throw NotReached(nameof(GetAssetPermissions));

    static NotSupportedException NotReached(string member) =>
        new("the buy path does not reach IInventoryService." + member);
}

/// <summary>
/// The asset boundary as an in-memory store: Store keeps the asset whole and
/// answers its id, as the remote store does for a fresh row; Get answers what
/// was stored. The buy path stores one xml asset and never reads it back.
/// </summary>
sealed class AssetServiceStub : IAssetService
{
    public readonly List<AssetBase> Stored = new();

    readonly Dictionary<string, AssetBase> byId = new(StringComparer.Ordinal);

    public string Store(AssetBase asset)
    {
        Stored.Add(asset);
        byId[asset.FullID.ToString()] = asset;
        return asset.FullID.ToString();
    }

    public AssetBase Get(string id) => byId.GetValueOrDefault(id);

    public AssetBase Get(string id, string foreignAssetService, bool storeOnLocalGrid) => Get(id);

    public AssetMetadata GetMetadata(string id) => throw NotReached(nameof(GetMetadata));
    public byte[] GetData(string id) => throw NotReached(nameof(GetData));
    public AssetBase GetCached(string id) => throw NotReached(nameof(GetCached));
    public bool Get(string id, object sender, AssetRetrieved handler) => throw NotReached(nameof(Get));
    public void Get(string id, string foreignAssetService, bool storeOnLocalGrid, SimpleAssetRetrieved callBack) => throw NotReached(nameof(Get));
    public bool[] AssetsExist(string[] ids) => throw NotReached(nameof(AssetsExist));
    public bool UpdateContent(string id, byte[] data) => throw NotReached(nameof(UpdateContent));
    public bool Delete(string id) => throw NotReached(nameof(Delete));

    static NotSupportedException NotReached(string member) =>
        new("the buy path does not reach IAssetService." + member);
}

// Only service and viewer inputs are supplied. Unknown calls answer null so a
// stray query cannot fail the fixture; the land methods above are the ones the
// presence path reaches.
public class InputProxy : DispatchProxy
{
    Func<string, object[], object> read;

    public static T For<T>(Func<string, object[], object> read) where T : class
    {
        T proxy = Create<T, InputProxy>();
        ((InputProxy)(object)proxy).read = read;
        return proxy;
    }

    protected override object Invoke(MethodInfo method, object[] args) => read(method.Name, args);
}
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Reflection;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenCaps;
using OpenSim.Region.CoreModules.Avatar.Inventory.Transfer;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;
using Mask = OpenSim.Framework.PermissionMask;

namespace Ferroan.GiveOracle;

/// <summary>
/// Observes what the pinned <c>InventoryTransferModule</c> does with an
/// <c>InventoryOffered</c> instant message whose recipient is in the region
/// (Q625, P5.32): the refusal alerts, the copy <c>Scene.GiveInventoryItem</c>
/// writes and the masks it propagates, the deletion of a no-copy source, the
/// bulk inventory update the recipient's viewer is sent, and the rewritten
/// instant message.
///
/// The module, the scene, <c>GiveInventoryItem</c>, <c>AddInventoryItem</c>,
/// the instant-message construction, the event queue and its element builder
/// are the pinned ones. The inventory service, the message transfer module,
/// the two viewers and the presence's account lookup are recording fakes; an
/// unstubbed method fails the run.
///
/// A case with <see cref="Case.Present"/> registers a real
/// <c>ScenePresence</c> for the recipient through the scene graph's own
/// creation method, so <c>scene.GetScenePresence</c> answers it and the
/// module's local branch runs: its viewer collects
/// <c>SendBulkUpdateInventory</c> and <c>SendInstantMessage</c>. A case
/// without one takes the module's off-region branch, and the
/// <c>IMessageTransferModule</c> fake records the same
/// <c>GridInstantMessage</c> the local branch would have handed the viewer.
///
/// The copy id and the bulk update's transaction id are <c>UUID.Random()</c>,
/// so the recorded element, bucket and session carry the placeholders
/// <c>«id»</c>, <c>«transaction»</c> and <c>«crc»</c> where those values sit;
/// the <c>uuid</c> block pins the byte layout they are built from with fixed
/// inputs.
/// </summary>
static class Program
{
    static readonly UUID Sender = new("00000000-0000-4000-8000-000000000001");
    static readonly UUID Recipient = new("00000000-0000-4000-8000-000000000002");
    static readonly UUID Other = new("00000000-0000-4000-8000-000000000003");
    static readonly UUID Creator = new("00000000-0000-4000-8000-000000000004");
    static readonly UUID SourceItem = new("00000000-0000-4000-8000-000000000040");
    static readonly UUID SourceAsset = new("00000000-0000-4000-8000-000000000041");
    static readonly UUID ObjectFolder = new("00000000-0000-4000-8000-000000000010");
    static readonly UUID RootFolder = new("00000000-0000-4000-8000-000000000012");
    static readonly UUID RegionId = new("00000000-0000-4000-8000-000000000060");
    static readonly UUID FixedId = new("00000000-0000-4000-8000-000000000077");
    static readonly Vector3 Position = new(120, 130, 25);
    const uint FullPerm = (uint)Mask.AllEffective;
    const uint NoCopy = (uint)(Mask.Move | Mask.Modify | Mask.Transfer | Mask.Export);
    const uint EstateId = 4242;
    const int FixedDate = 1_700_000_000;

    /// <summary>One offer: the packet's bucket and the inventory behind it.</summary>
    record Case(
        string Name,
        bool Present = true,
        bool SelfRecipient = false,
        bool Propagate = true,
        bool Bypass = false,
        byte BucketType = (byte)AssetType.Object,
        int BucketLength = 17,
        bool ZeroItemId = false,
        int ItemType = (int)AssetType.Object,
        int ItemInvType = (int)InventoryType.Object,
        uint ItemCurrent = FullPerm,
        uint ItemBase = FullPerm,
        uint ItemNext = (uint)(Mask.Move | Mask.Transfer),
        uint ItemEveryone = 0,
        uint ItemGroup = 0,
        uint ItemFlags = 0,
        bool OwnedByOther = false,
        bool MissingItem = false,
        bool NoFolderForType = false,
        bool NoRootFolder = false,
        bool AddItemFails = false,
        string ItemName = "Given Item",
        string ItemDescription = "a description",
        int SalePrice = 0,
        byte SaleType = 0);

    static readonly Case[] Cases =
    [
        // The plain give: a copyable object to a recipient in the region.
        new("given-plain"),
        // A no-copy source is removed after the copy is stored, and kept when
        // the transfer permission is missing or permissions are bypassed.
        new("given-no-copy") { ItemCurrent = NoCopy },
        new("given-no-copy-bypass", Bypass: true) { ItemCurrent = NoCopy | (uint)Mask.Transfer },
        new("given-no-transfer-bypass", Bypass: true) { ItemCurrent = NoCopy },
        new("given-no-transfer") { ItemCurrent = NoCopy & ~(uint)Mask.Transfer },
        // The refusals of GiveInventoryItem and of the module's own guards.
        new("given-missing-item") { MissingItem = true },
        new("given-link") { ItemType = (int)AssetType.Link },
        // 1226 compares the item's own int against the enum's with no cast of
        // the item's value, so a type outside AssetType's -2..59 is copied and
        // not refused. 280 has 24 in its low byte, which is what narrowing the
        // int to a sbyte before comparing would have refused; the element's Type
        // at 501 and the folder type at 1401 still carry the cast.
        new("given-out-of-range-type") { ItemType = 280 },
        // 255 is outside AssetType's -2..59 like 280, but its low byte has the
        // high bit set, so narrowing the service's unvalidated int to a sbyte
        // before the element writes it gives -1 and not 24. 280's low byte is
        // 24, which is why it cannot show the difference between the two
        // narrowings. A port that wrote the element's Type unsigned still
        // answers 24 for 280 and differs only here, where the signed narrowing
        // gives -1 and the unsigned one gives 255. A port that skipped the cast
        // altogether differs at both, writing 280 for 280 as well, and the
        // pre-existing given-out-of-range-type already kills that one; this
        // case is what the unsigned mutant is measured against.
        // The comment over integer_element used to claim a negative was
        // unreachable on this path; this case is what makes that claim checkable.
        new("given-negative-type") { ItemType = 255 },
        new("given-owner-mismatch") { OwnedByOther = true },
        new("given-zero-item-id") { ZeroItemId = true },
        new("given-no-folder") { NoFolderForType = true, NoRootFolder = true },
        new("bucket-short") { BucketLength = 16 },
        new("bucket-empty") { BucketLength = 0 },
        new("bucket-link") { BucketType = (byte)AssetType.Link },
        new("bucket-link-folder") { BucketType = (byte)AssetType.LinkFolder },
        // The next-owner masks of 1270-1396: folded, legacy, locked, no
        // propagation, a give to oneself, and a non-object inventory type.
        new("masks-folded")
        {
            ItemBase = FullPerm | (uint)(Mask.FoldedCopy | Mask.FoldedTransfer),
            ItemNext = (uint)(Mask.Move | Mask.Copy | Mask.Transfer),
            ItemEveryone = (uint)Mask.Copy,
        },
        // 1339 reads the folded bits off `CurrentPermissions`, so `masks-folded`
        // above — folded bits on `ItemBase` — never enters the branch at 1340.
        // These two put them on an object's `ItemCurrent`: one with `Modify`, so
        // `isRootMod` holds at 1344 and 1356-1360 puts the mod back on both
        // masks, and one without, so it does not. Both carry `Modify` in
        // `ItemNext` as well, because 1364's `ownerPerms &= nextPerms` and 1365's
        // base one would otherwise clear the bit the restore at 1358-1359 just
        // set and the sub-branch would be unobservable in either direction.
        new("masks-folded-current")
        {
            ItemCurrent = FullPerm | (uint)(Mask.FoldedCopy | Mask.FoldedTransfer),
            ItemNext = (uint)(Mask.Move | Mask.Copy | Mask.Transfer | Mask.Modify),
            ItemEveryone = (uint)Mask.Copy,
        },
        new("masks-folded-current-no-mod")
        {
            ItemCurrent = (FullPerm & ~(uint)Mask.Modify)
                          | (uint)(Mask.FoldedCopy | Mask.FoldedTransfer),
            ItemNext = (uint)(Mask.Move | Mask.Copy | Mask.Transfer | Mask.Modify),
            ItemEveryone = (uint)Mask.Copy,
        },
        new("masks-legacy") { ItemNext = (uint)(Mask.Move | Mask.Modify) },
        new("masks-locked") { ItemNext = 0, ItemEveryone = (uint)Mask.Copy, ItemGroup = (uint)Mask.Move },
        new("masks-no-propagate") { Propagate = false },
        new("masks-self") { SelfRecipient = true },
        new("masks-notecard") { ItemType = (int)AssetType.Notecard, ItemInvType = (int)InventoryType.Notecard },
        new("masks-overwrite-flags") { ItemFlags = (uint)InventoryItemFlags.ObjectOverwriteEveryone },
        // The five overwrite options and the flags beside them. 1376 clears
        // exactly ObjectOverwriteBase..NextOwner (0x1f0000); a mask one bit
        // wider also drops ObjectHasMultipleItems (0x200000), which this case
        // sets alongside ObjectOverwriteBase so the recording tells the two
        // apart. The element's own Flags field then masks the slam bit out
        // (503) and keeps bit 21, so both halves are observable.
        new("masks-flag-keep")
        {
            ItemFlags = (uint)(InventoryItemFlags.ObjectHasMultipleItems
                | InventoryItemFlags.ObjectOverwriteBase),
        },
        // The folder the copy lands in, the failed store, and the sale fields.
        new("folder-by-root") { NoFolderForType = true },
        new("folder-add-fails") { AddItemFails = true },
        // The failed store over a no-copy source: the pin discards
        // `AddInventoryItem`'s answer (Scene.Inventory.cs 1431) and removes the
        // source anyway (1433-1440), so the sender's item is deleted, the
        // recipient holds no copy, and the bulk update and the offer still name
        // an id that was never stored. TB325 records it; this case is the
        // recording's evidence for it.
        new("folder-add-fails-no-copy") { AddItemFails = true, ItemCurrent = NoCopy },
        new("given-sale") { SalePrice = 75, SaleType = 2 },
        // The recipient outside the region: the off-region branch.
        new("recipient-absent") { Present = false },
        // The text the bulk update's osUTF8 holders cut (477-478): 255 bytes
        // of UTF-8 on a character boundary, and no terminator.
        new("given-long-name") { ItemName = new string('n', 300), ItemDescription = new string('d', 300) },
        new("given-wide-name")
        {
            ItemName = string.Concat(Enumerable.Repeat("é", 200)),
            ItemDescription = string.Concat(Enumerable.Repeat("￿", 200)),
        },
        // A cut that lands inside a character, with a narrower one after the
        // character that does not fit. Stopping at the first character that
        // does not fit leaves 254 bytes (127 two-byte characters); carrying on
        // to find one that does fit leaves 255. The recording says which the
        // holder does, and the name's length alone cannot: a uniform-width name
        // of either width lands on the boundary.
        new("given-mixed-name")
        {
            ItemName = string.Concat(Enumerable.Repeat("é", 127))
                + "￿"
                + new string('a', 200),
        },
        // The element's text is escaped by the encoder, not appended raw: this
        // case carries the markup characters and says which ones the writer
        // replaces.
        new("given-xml-text") { ItemName = "a & b <c> \"d\"", ItemDescription = "e && f" },
        // The rest of the writer's table: the apostrophe, the three whitespace
        // characters XML recognises, a control character and a CDATA end.
        new("given-escape-text")
        {
            ItemName = "a'b\tc\nd\re\u0001f]]>g",
            ItemDescription = "h'i",
        },
    ];

    /// <summary>The run's start in unix seconds, for the creation date check.</summary>
    static readonly int Now = (int)DateTimeOffset.UtcNow.ToUnixTimeSeconds();

    static int Main(string[] args)
    {
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: GiveOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        string path = Path.GetFullPath(Path.Combine(args[1], "cases.json"));
        Directory.SetCurrentDirectory(AppContext.BaseDirectory); // ScenePresenceAnimator loads data/avataranimations.xml.
        var rows = Cases.Select(input => new { input, expected = Observe(input) }).ToArray();
        var options = new JsonSerializerOptions { WriteIndented = true, PropertyNamingPolicy = JsonNamingPolicy.CamelCase };
        string json = JsonSerializer.Serialize(
                new
                {
                    revision = args[3],
                    // The pin's own field initialiser, read off a default
                    // EstateSettings and not off a case: every case sets
                    // ParentEstateID to EstateId before the run, so nothing
                    // else in this recording observes the value a stock
                    // region's outgoing instant message carries. The
                    // parameterless constructor is empty and the field's only
                    // other assignment is its property setter, so this is
                    // EstateSettings.cs 80's initialiser and not a derived one.
                    defaultParentEstateId = new EstateSettings().ParentEstateID,
                    enums = Enums(),
                    uuid = UuidBytes(),
                    crc = Crc(),
                    text = TextFieldCuts(),
                    fieldToString = FieldToStringCuts(),
                    bytesToString = BytesToStringCuts(),
                    cases = rows,
                },
                options)
            .ReplaceLineEndings("\n") + "\n";
        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else
        {
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"give: missing fixture {path}");
                return 1;
            }
            string stored = File.ReadAllText(path).ReplaceLineEndings("\n");
            if (stored != json)
            {
                try
                {
                    using var observation = JsonDocument.Parse(json);
                    using var fixture = JsonDocument.Parse(stored);
                    string field = Difference(observation.RootElement, fixture.RootElement, "fixture");
                    Console.Error.WriteLine($"give: fixture differs at {field ?? "formatting or property order"}");
                }
                catch (JsonException error)
                {
                    Console.Error.WriteLine($"give: invalid fixture JSON at line {error.LineNumber}, byte {error.BytePositionInLine}");
                }
                return 1;
            }
        }
        Console.WriteLine($"give: {rows.Length} cases {args[0]} passed");
        return 0;
    }

    static string Difference(JsonElement observed, JsonElement stored, string path)
    {
        if (observed.ValueKind != stored.ValueKind) return path;
        if (observed.ValueKind == JsonValueKind.Object)
        {
            foreach (var field in observed.EnumerateObject())
            {
                string key = $"{path}.{field.Name}";
                if (!stored.TryGetProperty(field.Name, out var value)) return key;
                if (Difference(field.Value, value, key) is { } difference) return difference;
            }
            foreach (var field in stored.EnumerateObject())
                if (!observed.TryGetProperty(field.Name, out _)) return $"{path}.{field.Name} (extra)";
            return null;
        }
        if (path == "fixture.cases")
        {
            int index = 0;
            foreach (var row in observed.EnumerateArray())
            {
                string name = row.GetProperty("input").GetProperty("name").GetString();
                string key = $"case {name}";
                if (index >= stored.GetArrayLength()) return $"{key} (missing)";
                if (Difference(row, stored[index++], key) is { } difference) return difference;
            }
            return index == stored.GetArrayLength() ? null : $"fixture.cases[{index}] (extra)";
        }
        return JsonElement.DeepEquals(observed, stored) ? null : path;
    }

    sealed class FixtureScene(RegionInfo info, IConfigSource config) : Scene(info)
    {
        protected override IConfigSource GetConfig() => config;
    }

    /// <summary>What one offer produced, and the fakes it ran against.</summary>
    sealed class Rig
    {
        public List<string> Calls { get; } = [];
        public List<string> AgentAlerts { get; } = [];
        public List<string> Alerts { get; } = [];
        public List<InventoryItemBase> Added { get; } = [];
        public List<string> Deleted { get; } = [];
        public List<InventoryItemBase> BulkUpdates { get; } = [];
        public List<GridInstantMessage> RecipientMessages { get; } = [];
        public List<GridInstantMessage> Transferred { get; } = [];
        public List<string> Elements { get; } = [];
        public Scene Scene { get; set; }
        public EventQueueGetModule Events { get; set; }
        public Queue<byte[]> Queue { get; set; }
        public Delegate InstantMessage { get; set; }
    }

    static object Observe(Case c)
    {
        var config = new IniConfigSource();
        var info = new RegionInfo { RegionName = "Fixture" };
        info.RegionSettings.RegionUUID = RegionId;
        info.EstateSettings.ParentEstateID = EstateId;
        var scene = new FixtureScene(info, config);
        scene.Permissions.OnPropagatePermissions += () => c.Propagate;
        scene.Permissions.OnBypassPermissions += () => c.Bypass;

        var rig = new Rig { Scene = scene };
        var items = new Dictionary<UUID, InventoryItemBase>();
        if (!c.MissingItem)
        {
            var item = new InventoryItemBase(SourceItem, c.OwnedByOther ? Other : Sender)
            {
                AssetID = SourceAsset,
                AssetType = c.ItemType,
                InvType = c.ItemInvType,
                Folder = ObjectFolder,
                Name = c.ItemName,
                Description = c.ItemDescription,
                CurrentPermissions = c.ItemCurrent,
                BasePermissions = c.ItemBase,
                NextPermissions = c.ItemNext,
                EveryOnePermissions = c.ItemEveryone,
                GroupPermissions = c.ItemGroup,
                Flags = c.ItemFlags,
                SaleType = c.SaleType,
                SalePrice = c.SalePrice,
                CreatorId = Creator.ToString(),
                CreationDate = FixedDate,
                GroupID = UUID.Zero,
                GroupOwned = false,
            };
            items[item.ID] = item;
        }

        // The pin's GetItem looks an item up by inventory id alone
        // (XInventoryService.cs 755-763), so the owner mismatch of
        // Scene.Inventory.cs 1232 is reachable through it.
        scene.RegisterModuleInterface<IInventoryService>(InputProxy.For<IInventoryService>((m, a) => m switch
        {
            "GetItem" => GetItem(rig, items, (UUID)a[1]),
            "AddItem" => AddItem(rig, items, c, (InventoryItemBase)a[0]),
            "DeleteItems" => DeleteItems(rig, (UUID)a[0], (List<UUID>)a[1]),
            "GetFolderForType" => FolderForType(rig, c, (UUID)a[0], (FolderType)a[1]),
            "GetRootFolder" => RootFolderCall(rig, c, (UUID)a[0]),
            "GetFolder" => null,
            _ => Unexpected(rig, m),
        }));
        scene.RegisterModuleInterface<IUserAccountService>(InputProxy.For<IUserAccountService>((m, a) => m switch
        {
            "GetUserAccount" => null,
            _ => Unexpected(rig, m),
        }));
        scene.RegisterModuleInterface<IMessageTransferModule>(InputProxy.For<IMessageTransferModule>((m, a) => m switch
        {
            "SendInstantMessage" => Transfer(rig, (GridInstantMessage)a[0], (MessageResultNotification)a[1]),
            _ => Unexpected(rig, m),
        }));
        rig.Events = new EventQueueGetModule();
        rig.Queue = NewQueue(rig);

        UUID recipientId = c.SelfRecipient ? Sender : Recipient;
        var sender = Client(rig, Sender, "Fixture Sender", "Fixture");
        IClientAPI recipientClient = sender;
        if (c.Present)
        {
            recipientClient = c.SelfRecipient ? sender : Client(rig, recipientId, "Fixture Recipient", "Fixture");
            AddPresence(scene, recipientClient);
        }

        var module = new InventoryTransferModule();
        module.Initialise(config);
        module.AddRegion(scene);
        module.RegionLoaded(scene);

        // AddRegion subscribed OnNewClient, and OnNewClient subscribes the
        // module to the client's instant-message event (125-129).
        Invoke(module, "OnNewClient", sender);
        if (rig.InstantMessage is null)
            throw new InvalidOperationException("the module did not subscribe OnInstantMessage");

        var im = new GridInstantMessage(
            scene, Sender, "Fixture Sender", recipientId,
            (byte)InstantMessageDialog.InventoryOffered, false, "here you go", UUID.Zero,
            false, Position, Bucket(c), true);
        rig.InstantMessage.DynamicInvoke(sender, im);

        return new
        {
            calls = rig.Calls.ToArray(),
            agentAlerts = rig.AgentAlerts.ToArray(),
            alerts = rig.Alerts.ToArray(),
            added = rig.Added.Select(i => DescribeItem(rig, i)).ToArray(),
            deleted = rig.Deleted.ToArray(),
            bulkUpdates = rig.BulkUpdates.Select(i => DescribeItem(rig, i)).ToArray(),
            recipientMessages = rig.RecipientMessages.Select(m => DescribeMessage(rig, m)).ToArray(),
            transferred = rig.Transferred.Select(m => DescribeMessage(rig, m)).ToArray(),
            elements = rig.Elements.ToArray(),
        };
    }

    /// <summary>The packet's binary bucket: the asset type byte and the item id.</summary>
    static byte[] Bucket(Case c)
    {
        var bucket = new byte[Math.Max(c.BucketLength, 0)];
        if (bucket.Length == 0) return bucket;
        bucket[0] = c.BucketType;
        if (bucket.Length < 17) return bucket;
        (c.ZeroItemId ? UUID.Zero : SourceItem).ToBytes(bucket, 1);
        return bucket;
    }

    static IClientAPI Client(Rig rig, UUID agent, string name, string first) =>
        InputProxy.For<IClientAPI>((m, a) =>
        {
            switch (m)
            {
                case "get_AgentId": return agent;
                case "get_Name": return name;
                case "get_FirstName": return first;
                case "get_LastName": return "Resident";
                case "get_Scene": return rig.Scene;
                case "get_StartFar": return 80f;
                case "get_StartPos": return Position;
                case "get_IsActive": return true;
                case "get_IsDeleted": return false;
                case "SendAgentAlertMessage": return Note(rig.AgentAlerts, rig.Calls, "agentAlert", (string)a[0]);
                case "SendAlertMessage": return Note(rig.Alerts, rig.Calls, "alert", (string)a[0]);
                case "SendBulkUpdateInventory": return BulkUpdate(rig, (InventoryNodeBase)a[0], agent);
                case "SendInstantMessage": return RecipientMessage(rig, (GridInstantMessage)a[0]);
                case "SendRemoveInventoryItems":
                    rig.Calls.Add("removeInventoryItems");
                    return null;
                case "RefreshGroupMembership": return null;
                case "add_OnInstantMessage":
                    rig.InstantMessage = (Delegate)a[0];
                    return null;
                case "remove_OnInstantMessage": return null;
                default:
                    // A presence subscribes to many client events; those are
                    // wiring, not observations, and carry no value here.
                    if (m.StartsWith("add_", StringComparison.Ordinal) || m.StartsWith("remove_", StringComparison.Ordinal))
                        return null;
                    return Unexpected(rig, m);
            }
        });

    static InventoryItemBase GetItem(Rig rig, Dictionary<UUID, InventoryItemBase> items, UUID id)
    {
        rig.Calls.Add("getItem");
        return items.TryGetValue(id, out var item) ? item : null;
    }

    static bool AddItem(Rig rig, Dictionary<UUID, InventoryItemBase> items, Case c, InventoryItemBase item)
    {
        rig.Calls.Add("addItem");
        rig.Added.Add(item);
        if (c.AddItemFails) return false;
        items[item.ID] = item;
        return true;
    }

    static bool DeleteItems(Rig rig, UUID principal, List<UUID> ids)
    {
        rig.Calls.Add("deleteItems");
        rig.Deleted.AddRange(ids.Select(id => $"{principal}:{id}"));
        return true;
    }

    static InventoryFolderBase FolderForType(Rig rig, Case c, UUID principal, FolderType type)
    {
        rig.Calls.Add($"folderForType:{(int)type}");
        if (c.NoFolderForType) return null;
        return new InventoryFolderBase(ObjectFolder, "objects", principal, UUID.Zero);
    }

    static InventoryFolderBase RootFolderCall(Rig rig, Case c, UUID principal)
    {
        rig.Calls.Add("rootFolder");
        if (c.NoRootFolder) return null;
        return new InventoryFolderBase(RootFolder, "root", principal, UUID.Zero);
    }

    static object Transfer(Rig rig, GridInstantMessage im, MessageResultNotification result)
    {
        rig.Calls.Add("transferSend");
        rig.Transferred.Add(im);
        result(true);
        return null;
    }

    static object BulkUpdate(Rig rig, InventoryNodeBase node, UUID agent)
    {
        rig.Calls.Add("bulkUpdate");
        if (node is InventoryItemBase item)
        {
            rig.BulkUpdates.Add(item);
            // LLClientView.SendBulkUpdateInventoryItem (2855-2859) hands the
            // item to the event queue with the viewer's own agent id and no
            // transaction id, which the queue then replaces with a random one.
            rig.Events.SendBulkUpdateInventoryItem(item, agent, null);
            while (rig.Queue.Count > 0)
            {
                var raw = rig.Queue.Dequeue();
                rig.Elements.Add(Placehold(rig, raw));
                ObserveElementCrc(raw, item);
            }
        }
        else if (node is InventoryFolderBase)
        {
            rig.Calls.Add("bulkUpdateFolder");
        }
        return null;
    }

    static object RecipientMessage(Rig rig, GridInstantMessage im)
    {
        rig.Calls.Add("recipientMessage");
        rig.RecipientMessages.Add(im);
        return null;
    }

    /// <summary>
    /// One queue for the recipient, so the pin's own <c>Enqueue</c> stores the
    /// element instead of logging that the agent has no queue.
    /// </summary>
    static Queue<byte[]> NewQueue(Rig rig)
    {
        var field = typeof(EventQueueGetModule).GetField("queues", BindingFlags.Instance | BindingFlags.NonPublic);
        var queues = (System.Collections.IDictionary)field.GetValue(rig.Events);
        var queue = new Queue<byte[]>();
        queues[Recipient] = queue;
        queues[Sender] = queue;
        return queue;
    }

    /// <summary>
    /// A real presence for the recipient, through the scene graph's own
    /// creation method, so <c>scene.GetScenePresence</c> answers it.
    /// </summary>
    static void AddPresence(Scene scene, IClientAPI client)
    {
        var graphField = typeof(Scene).GetField("m_sceneGraph", BindingFlags.Instance | BindingFlags.NonPublic);
        var graph = graphField.GetValue(scene);
        var method = graph.GetType().GetMethod(
            "CreateAndAddChildScenePresence",
            BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public);
        if (method is null) throw new InvalidOperationException("the scene graph has no presence creation");
        var presence = method.Invoke(graph, [client, new AvatarAppearance(), PresenceType.User]);
        if (presence is null) throw new InvalidOperationException("the scene graph made no presence");
        // Nothing is added to `rig.Calls` here. This runs during the case's
        // setup, before `new InventoryTransferModule()` at 364, so an entry
        // would be the rig's own scaffolding and would sit ahead of every call
        // the module makes: a reader could not tell the module's order from the
        // rig's. The case records `present` instead, and the module's own
        // `scene.GetScenePresence` (167) is what the installed presence answers.
    }

    static void Invoke(object target, string method, params object[] args)
    {
        var found = target.GetType().GetMethod(method, BindingFlags.Instance | BindingFlags.NonPublic | BindingFlags.Public);
        if (found is null) throw new InvalidOperationException($"no method {method}");
        found.Invoke(target, args);
    }

    static object Note(List<string> list, List<string> calls, string call, string text)
    {
        calls.Add(call);
        list.Add(text);
        return null;
    }

    /// <summary>
    /// The three values <c>UUID.Random()</c> chose, replaced so two runs record
    /// the same text: the copy id, the bulk update's transaction id and the
    /// CRC computed over that id.
    /// </summary>
    static string Placehold(Rig rig, byte[] bytes)
    {
        string text = Encoding.UTF8.GetString(bytes);
        foreach (var item in rig.Added)
            text = text.Replace(item.ID.ToString(), "«id»");
        text = Regex.Replace(text, "(<key>TransactionID</key><uuid>)[0-9a-fA-F-]{36}(</uuid>)", "$1«transaction»$2");
        // The CRC is computed over the copy id, and the creation date is the
        // second the item was built, so neither survives a second run.
        text = Regex.Replace(text, "(<key>CRC</key><binary>)[^<]*(</binary>)", "$1«crc»$2");
        text = Regex.Replace(text, "(<key>CRC</key><integer>)[0-9]+(</integer>)", "$1«crc»$2");
        text = Regex.Replace(text, "(<key>CreationDate</key><integer>)[0-9]+(</integer>)", "$1«date»$2");
        return text;
    }

    static object DescribeItem(Rig rig, InventoryItemBase item) => new
    {
        idGenerated = item.ID != SourceItem && item.ID.Guid.Version == 4,
        assetId = item.AssetID.ToString(),
        folder = item.Folder.ToString(),
        owner = item.Owner.ToString(),
        name = item.Name,
        description = item.Description,
        assetType = item.AssetType,
        invType = item.InvType,
        creatorId = item.CreatorId,
        creatorData = item.CreatorData,
        currentPermissions = item.CurrentPermissions,
        basePermissions = item.BasePermissions,
        nextPermissions = item.NextPermissions,
        everyOnePermissions = item.EveryOnePermissions,
        groupPermissions = item.GroupPermissions,
        flags = item.Flags,
        groupId = item.GroupID.ToString(),
        groupOwned = item.GroupOwned,
        saleType = (int)item.SaleType,
        salePrice = item.SalePrice,
        // InventoryItemBase stamps its own creation date, so the copy does
        // not carry the source's; two runs differ by the second they ran in.
        creationDateIsNow = Math.Abs(item.CreationDate - Now) <= 5,
        creationDateFromSource = item.CreationDate == FixedDate,
        experienceId = item.ExperienceID.ToString(),
    };

    static object DescribeMessage(Rig rig, GridInstantMessage im)
    {
        string bucket = im.binaryBucket is null ? "" : Convert.ToHexString(im.binaryBucket);
        string session = new UUID(im.imSessionID).ToString();
        foreach (var item in rig.Added)
        {
            session = session.Replace(item.ID.ToString(), "«id»");
            bucket = bucket.Replace(
                item.ID.ToString().Replace("-", "").ToUpperInvariant(), "«id-hex»");
        }
        return new
        {
            fromAgentId = new UUID(im.fromAgentID).ToString(),
            fromAgentName = im.fromAgentName,
            toAgentId = new UUID(im.toAgentID).ToString(),
            dialog = (int)im.dialog,
            fromGroup = im.fromGroup,
            message = im.message,
            sessionId = session,
            offline = (int)im.offline,
            position = new[] { im.Position.X, im.Position.Y, im.Position.Z },
            binaryBucket = bucket,
            bucketLength = im.binaryBucket?.Length ?? 0,
            parentEstateId = im.ParentEstateID,
            regionId = new UUID(im.RegionID).ToString(),
            timestampSet = im.timestamp != 0,
        };
    }

    static object Unexpected(Rig rig, string method)
    {
        rig.Calls.Add("unexpected:" + method);
        throw new InvalidOperationException("unexpected fixture input: " + method);
    }

    /// <summary>The enum values the row's constants come from, read from the pin.</summary>
    static object Enums() => new
    {
        dialog = new
        {
            inventoryOffered = (byte)InstantMessageDialog.InventoryOffered,
            inventoryAccepted = (byte)InstantMessageDialog.InventoryAccepted,
            inventoryDeclined = (byte)InstantMessageDialog.InventoryDeclined,
            taskInventoryOffered = (byte)InstantMessageDialog.TaskInventoryOffered,
            messageFromAgent = (byte)InstantMessageDialog.MessageFromAgent,
            messageFromObject = (byte)InstantMessageDialog.MessageFromObject,
        },
        assetType = Named<AssetType>(),
        folderType = Named<FolderType>(),
        inventoryType = Named<InventoryType>(),
        permissionMask = Named<Mask>(),
        inventoryItemFlags = Named<InventoryItemFlags>(),
        // What each enum is declared over, and the assembly that declares it.
        // The recorded values cannot answer that: a negative member rules out an
        // unsigned type but not `sbyte` against `short` against `int`, and
        // `plan_offer` narrows the bucket's byte with `as i8` because
        // `InventoryTransferModule.cs` 163 casts it to `AssetType`.
        underlying = new
        {
            dialog = Underlying<InstantMessageDialog>(),
            assetType = Underlying<AssetType>(),
            folderType = Underlying<FolderType>(),
            inventoryType = Underlying<InventoryType>(),
            permissionMask = Underlying<Mask>(),
            inventoryItemFlags = Underlying<InventoryItemFlags>(),
        },
    };

    /// <summary>
    /// <c>Enum.GetUnderlyingType</c> over <typeparamref name="T"/>, with the
    /// assembly and the version that declare it. <c>AssetType</c> is declared in
    /// <c>OpenMetaverse.Types</c> and not in <c>OpenMetaverse</c>, so a reader
    /// who looks in the wrong one of the two finds no enum at all.
    /// </summary>
    static object Underlying<T>() where T : struct, Enum
    {
        var type = typeof(T);
        var name = type.Assembly.GetName();
        return new
        {
            type = Enum.GetUnderlyingType(type).Name,
            assembly = name.Name,
            version = name.Version?.ToString(),
        };
    }

    static object Named<T>() where T : struct, Enum
    {
        var map = new Dictionary<string, string>();
        foreach (var name in Enum.GetNames<T>())
        {
            var value = Enum.Parse<T>(name);
            var number = System.Convert.ToInt64(System.Convert.ChangeType(value, Enum.GetUnderlyingType(typeof(T))));
            map[name] = number.ToString();
        }
        return map;
    }

    /// <summary>
    /// <c>Helpers.InventoryCRC</c> over a fixed item id, at the mask each of
    /// the two pin call sites declares. They pass the same sixteen arguments
    /// in the same order — <c>EventQueueGetHandlers.cs</c> 505-512 and
    /// <c>LLClientView.cs</c> 2908-2915 — but the same-named
    /// <c>FULL_MASK_PERMISSIONS</c> is <c>(uint)0x7fffffff</c> (eight hex F)
    /// in <c>SendInventoryItemCreateUpdate</c>, <c>LLClientView.cs</c> 2869,
    /// and <c>(uint)0x7ffffff</c> (seven) in <c>SendBulkUpdateInventoryItem</c>,
    /// <c>EventQueueGetHandlers.cs</c> 468. The library adds all four to its
    /// running sum, so the two elements carry CRCs differing by
    /// <c>0x20000000</c> and the recording carries both: <c>value</c> is the
    /// create-update one and <c>bulk</c> the one the give element must carry.
    /// The bytes are the encoder's own, big-endian as the masks above are.
    /// </summary>
    /// <summary>
    /// <c>FULL_MASK_PERMISSIONS</c> as <c>SendBulkUpdateInventoryItem</c> declares
    /// it (<c>EventQueueGetHandlers.cs</c> 468), seven hex F. Class-level because
    /// <c>ObserveElementCrc</c> below checks an element the pin wrote against it,
    /// and not only <c>Crc</c>'s own call.
    /// </summary>
    const uint BulkFullMask = 0x07ffffff;

    /// <summary>The three counters <c>ObserveElementCrc</c> accumulates while the
    /// cases run, and the block <c>Crc</c> writes them into. <c>Main</c> observes
    /// every case before it serialises, so they are complete by then.</summary>
    static int ElementCrcElements;
    static int ElementCrcMatched;
    static readonly List<string> ElementCrcMismatched = [];

    static object Crc()
    {
        const uint Full = 0x7fffffff;
        const uint BulkFull = BulkFullMask;
        static uint Sum(uint mask) => Helpers.InventoryCRC(
            1000, 0, (sbyte)InventoryType.Object, (sbyte)AssetType.Object, SourceAsset,
            UUID.Zero, 100, Recipient, Creator, FixedId, ObjectFolder,
            mask, 1, mask, mask, mask);
        uint value = Sum(Full);
        uint bulk = Sum(BulkFull);
        return new
        {
            value,
            bytes = Convert.ToHexString(CrcBytes.ToBigEndianBytes(value)),
            base64 = Convert.ToBase64String(CrcBytes.ToBigEndianBytes(value)),
            bulk = new
            {
                value = bulk,
                bytes = Convert.ToHexString(CrcBytes.ToBigEndianBytes(bulk)),
                base64 = Convert.ToBase64String(CrcBytes.ToBigEndianBytes(bulk)),
            },
            element = new
            {
                mask = $"0x{BulkFullMask:x8}",
                elements = ElementCrcElements,
                matched = ElementCrcMatched,
                mismatched = ElementCrcMismatched,
            },
        };
    }

    /// <summary>
    /// The <c>CRC</c> the pin's own <c>EventQueueGetModule.SendBulkUpdateInventoryItem</c>
    /// wrote into the element, observed before <c>Placehold</c> strips it. The
    /// element in <c>rig.Elements</c> is that method's own output — the rig hands
    /// it a real <c>EventQueueGetModule</c> and a real <c>Queue&lt;byte[]&gt;</c> in
    /// its private <c>queues</c> field — and its <c>CRC</c> is the one field no
    /// recorded case carries, because it is computed over the copy id the run drew.
    /// Checking it here against <c>Helpers.InventoryCRC</c> over the item's own six
    /// ids at <c>BulkFullMask</c> is what ties <c>EventQueueGetHandlers.cs</c> 468's
    /// value to an element the pin actually wrote, and not only to a call this file
    /// makes: a call site passing the item's own masks, or a mask of eight hex F,
    /// would leave <c>matched</c> below <c>elements</c> and name the case.
    /// </summary>
    static void ObserveElementCrc(byte[] raw, InventoryItemBase item)
    {
        ElementCrcElements++;
        string text = Encoding.UTF8.GetString(raw);
        var match = Regex.Match(text, "<key>CRC</key><(binary|integer)>([^<]*)</\\1>");
        if (!match.Success)
        {
            ElementCrcMismatched.Add("the element carries no CRC");
            return;
        }
        uint written = match.Groups[1].Value == "binary"
            ? BigEndian(Convert.FromBase64String(match.Groups[2].Value))
            : uint.Parse(match.Groups[2].Value);
        uint expected = Helpers.InventoryCRC(
            1000, 0, (sbyte)item.InvType, (sbyte)item.AssetType, item.AssetID,
            item.GroupID, 100, item.Owner, item.CreatorIdAsUuid, item.ID, item.Folder,
            BulkFullMask, 1, BulkFullMask, BulkFullMask, BulkFullMask);
        if (written == expected)
        {
            ElementCrcMatched++;
        }
        else
        {
            ElementCrcMismatched.Add(
                $"{item.ID}: the pin wrote {written}, the bulk mask gives {expected}");
        }
    }

    /// <summary>The four big-endian bytes the encoder writes a <c>uint</c> as.</summary>
    static uint BigEndian(byte[] bytes)
    {
        uint value = 0;
        foreach (byte b in bytes) value = (value << 8) | b;
        return value;
    }

    /// <summary>
    /// The two <c>UUID</c> byte conversions the bucket reads and writes, with
    /// fixed inputs: the copy id's bytes at offset 1, and the parse back.
    /// </summary>
    static object UuidBytes()
    {
        var bucket = new byte[17];
        bucket[0] = (byte)AssetType.Object;
        FixedId.ToBytes(bucket, 1);
        var round = new UUID(bucket, 1);
        var zero = new byte[17];
        UUID.Zero.ToBytes(zero, 1);
        return new
        {
            write = Convert.ToHexString(bucket),
            writeLength = bucket.Length,
            parse = round.ToString(),
            parseRoundTrip = round == FixedId,
            zeroWrite = Convert.ToHexString(zero),
            zeroParse = new UUID(zero, 1).ToString(),
        };
    }

    /// <summary><c>LLClientView.cs</c> 1206's destination for the sender name.</summary>
    const int NameMax = 255;

    /// <summary><c>LLClientView.cs</c> 1211's destination for the message.</summary>
    const int MessageMax = 1024;

    /// <summary>
    /// The two text fields the rewritten message carries, cut by the pin's own
    /// <c>Util.osUTF8Getbytes</c> at the parameters <c>LLClientView.cs</c> 1206
    /// and 1211 pass. Both call sites take the position overload (<c>Util.cs</c>
    /// 2974), which the plain overload at 2958 reaches with <c>pos</c> 0, and
    /// the position shifts where in the destination buffer the field lands and
    /// not what it holds, so the bytes recorded here are the ones the packet
    /// carries after the two length prefixes at 1207 and 1219-1220.
    ///
    /// <c>crates/ferroan-scene/src/inventory_transfer.rs</c>'s <c>text_field</c>
    /// is the port, and its test compares against this block rather than
    /// against literals written beside the function. The name field is at most
    /// 255 bytes and is recorded whole; the message field is at most 1,024 and
    /// in every recorded case is a run of one or two bytes, so it is recorded
    /// as a digest beside its length, which is what carries the cut.
    /// </summary>
    static object TextFieldCuts()
    {
        string[] inputs =
        [
            // The pair the fixture's own cases record, so the recording covers
            // the values this row actually sends.
            "Fixture Sender",
            "here you go",
            // Empty, a lone NUL, an embedded NUL that is not the end of the
            // text, and a field whose last byte is already one.
            "",
            "\0",
            "ab\0cd",
            "ab\0",
            // Past the name field's destination and inside the message field's.
            new string('a', 300),
            // The name field's character boundary: 253 ASCII bytes leave one of
            // the 254 the cut allows, so the two-byte character does not fit
            // and ends it.
            new string('a', 253) + "é",
            // A wide character cut mid-field, where the boundary lands on an
            // odd byte count.
            new string('é', 200),
            // Past the message field's destination, and the same boundary one
            // level up.
            new string('a', 1025),
            new string('a', 1023) + "é",
        ];

        static (int Length, byte[] Bytes) Cut(string text, int max)
        {
            var buffer = new byte[max];
            int length = Util.osUTF8Getbytes(text, buffer, max, true);
            if (length < 0 || length > max)
            {
                throw new InvalidOperationException(
                    $"osUTF8Getbytes returned {length} for a destination of {max}");
            }
            return (length, buffer.AsSpan(0, length).ToArray());
        }

        return new
        {
            name = new
            {
                max = NameMax,
                fields = inputs.Select(text =>
                {
                    var (length, bytes) = Cut(text, NameMax);
                    return (object)new { text, length, hex = Convert.ToHexString(bytes) };
                }).ToArray(),
            },
            message = new
            {
                max = MessageMax,
                fields = inputs.Select(text =>
                {
                    var (length, bytes) = Cut(text, MessageMax);
                    return (object)new
                    {
                        text,
                        length,
                        sha256 = Convert.ToHexString(
                            System.Security.Cryptography.SHA256.HashData(bytes)),
                    };
                }).ToArray(),
            },
        };
    }

    /// <summary>
    /// What the pin's own <c>Util.FieldToString</c> returns for the byte arrays
    /// a viewer's <c>FromAgentName</c> field can carry (Q625): the printable
    /// branch decodes all but the last byte and cuts at the first NUL, CR or LF
    /// (<c>CleanString</c>, <c>Util.cs</c> 2323-2331), and any other byte —
    /// every non-ASCII UTF-8 name among them — makes the whole field a hex dump
    /// (<c>Util.cs</c> 1680-1740), rows of sixteen separated by the host's
    /// newline. <c>LLClientView.cs</c> 9132 reads the give packet's name through
    /// it and 1206 writes the result back, so the recipient's packet carries
    /// what this records. The one-argument overload (1659-1661) passes an empty
    /// field name, so no line carries a prefix.
    ///
    /// <c>crates/ferroan-protocol/src/lib.rs</c>'s <c>field_to_string</c> is the
    /// port, and
    /// <c>the_recorded_field_to_string_is_the_pinned_decoder</c> in
    /// <c>crates/ferroan-scene/src/inventory_transfer.rs</c> compares it against
    /// this block rather than against literals written beside the function. The
    /// dump's row separator is <c>Environment.NewLine</c> in the pin and the
    /// host's in the port, so the comparison folds CRLF to LF on both sides:
    /// this recording is the Linux pin's.
    /// </summary>
    static object FieldToStringCuts()
    {
        string[] inputs =
        [
            // The pair the fixture's own cases record, so the recording covers
            // the values this row actually sends.
            "Fixture Sender\0",
            // The three inputs the review of Q625 named: a non-ASCII name, an
            // embedded LF, and an unterminated name whose last byte goes.
            "Zoë Resident\0",
            "Giver\nX\0",
            "Giver",
            // The printable branch's other edges: empty, a lone NUL, an
            // embedded NUL that is not the end, a CR cut, and a tab kept.
            "",
            "\0",
            "ab\0cd\0",
            "a\rb",
            "tab\there",
            // The dump's ASCII column stops below `~`, which the printability
            // test keeps: 0x7E renders as a dot inside the dump.
            "a~bé",
            // A field past one row runs to several, which is what pins the
            // separator.
            new string('é', 20),
        ];

        return new
        {
            fields = inputs.Select(text => (object)new
            {
                text,
                output = Util.FieldToString(Encoding.UTF8.GetBytes(text)),
            }).ToArray(),
        };
    }

    /// <summary>
    /// What the pin's own <c>OpenMetaverse.Utils.BytesToString</c> returns for
    /// the ten inputs the give packet's message field can carry (Q625). It drops
    /// exactly one trailing NUL, keeps every embedded and leading one, and
    /// decodes the rest as UTF-8 lossily, so an invalid byte becomes U+FFFD
    /// rather than a refusal or a truncation. <c>LLClientView.cs</c> 9133 reads
    /// the message through it, beside the name at 9132 which goes through
    /// <c>Util.FieldToString</c>, and <c>crates/ferroan-client</c>'s
    /// <c>message_str</c> is the port, compared against this block by
    /// <c>the_offer_message_takes_the_pins_bytes_to_string</c>.
    ///
    /// The output is recorded as UTF-8 hex and not as a string, unlike the
    /// <c>fieldToString</c> block above: that block's non-ASCII inputs take the
    /// pin's hex-dump branch and so return ASCII, while this decode returns
    /// U+FFFD for an invalid byte and keeps a NUL, and
    /// <c>fixtures/give/cases.json</c> is pure ASCII. The input is recorded as
    /// hex too, because one of the ten is not valid UTF-8 and cannot be written
    /// as a JSON string at all.
    /// </summary>
    static object BytesToStringCuts()
    {
        // The same ten the circuit test drives through the real packet path, in
        // the same order, so a hex match is a one-to-one correspondence.
        (string Label, byte[] Bytes)[] inputs =
        [
            // No trailing NUL: the field is the text.
            ("plain", "plain"u8.ToArray()),
            // Empty, and a lone NUL: that one NUL is the terminator, so both
            // decode to the empty string.
            ("empty", []),
            ("lone-nul", [0]),
            // An embedded NUL is kept, and with no trailing one nothing drops.
            ("embedded-nul", "ab\0cd"u8.ToArray()),
            // The fixture's own message: embedded NUL kept, one trailing NUL drops.
            ("fixture-message", "here\0you go\0"u8.ToArray()),
            // TWO trailing NULs: the pin drops exactly one and the other stays,
            // which is what separates that from dropping all of them.
            ("two-trailing-nuls", "here\0you go\0\0"u8.ToArray()),
            ("trailing-nul", "trailing\0"u8.ToArray()),
            // A leading NUL is just an embedded one: kept, the trailing one drops.
            ("leading-nul", "\0lead\0"u8.ToArray()),
            // 0xFF is not valid UTF-8, so the decode is lossy.
            ("invalid-utf8", new byte[] { (byte)'a', 0xFF, (byte)'b', 0 }),
            // A multi-byte character survives the decode and the NUL still drops.
            ("two-byte-utf8", "é\0"u8.ToArray()),
        ];

        return new
        {
            fields = inputs.Select(i => (object)new
            {
                label = i.Label,
                hex = Convert.ToHexString(i.Bytes),
                output = Convert.ToHexString(
                    Encoding.UTF8.GetBytes(OpenMetaverse.Utils.BytesToString(i.Bytes))),
            }).ToArray(),
        };
    }
}

static class CrcBytes
{
    /// <summary>The four big-endian bytes the LLSD XML encoder writes a uint as.</summary>
    public static byte[] ToBigEndianBytes(this uint value) =>
    [
        (byte)(value >> 24), (byte)(value >> 16), (byte)(value >> 8), (byte)value,
    ];
}

/// <summary>Only service, viewer and account inputs are supplied. Unknown calls fail the run.</summary>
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

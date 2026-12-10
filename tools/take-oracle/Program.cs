// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Reflection;
using System.Text;
using System.Text.Json;
using System.Text.Json.Serialization;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.Framework.InventoryAccess;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Region.Framework.Scenes.Serialization;
using OpenSim.Services.Interfaces;
using Mask = OpenSim.Framework.PermissionMask;

namespace Ferroan.TakeOracle;

/// <summary>
/// Observes what the pinned <c>BasicInventoryAccessModule</c> writes for the
/// Take, TakeCopy and Delete-with-trash admissions of Q212 and Q213: the
/// asset fields and XML, the inventory item fields, the folder lookups, the
/// item permissions <c>AddPermissions</c> computes, the owner bundling, the
/// creator zeroing, the sale fields, the next-owner-mask narrowing the copy
/// keeps on the group, and the <c>UpdateCreateInventoryItem</c> replies. The
/// delete cases pin the delete side of Q213: the item belongs to the object
/// owner (or the last owner of a group-owned object), the folder is that
/// owner's Trash or Lost and Found, the packet's destination does not pick the
/// folder while every lookup answers, and the reply reaches the deleter only
/// when the deleter owns the item. The folder fake always answers, so no case
/// reaches the 813–818 Trash repeat or the 869–871 destination fallback;
/// <c>docs/found/Q213.md</c> records that gap and the <c>take_drive.rs</c>
/// tests that pin the tail instead.
/// The services are fakes that record; the module, the scene and the
/// serializers are the pinned ones, and the propagate decision is wired to
/// the configured value the permissions module would hand the scene.
///
/// The groups never enter the scene graph: the copy path reads part fields,
/// narrows the next-owner mask, serializes and writes through the services.
/// A group outside the graph keeps <c>LocalId</c> and <c>RegionHandle</c> at
/// zero and every scene touch null-safe, so the recorded XML carries no
/// wall-clock or random value beyond the aliased ids.
/// </summary>
static class Program
{
    static readonly UUID Taker = new("00000000-0000-4000-8000-000000000001");
    static readonly UUID Other = new("00000000-0000-4000-8000-000000000002");
    static readonly UUID CreatorA = new("00000000-0000-4000-8000-000000000003");
    static readonly UUID CreatorB = new("00000000-0000-4000-8000-000000000004");
    static readonly UUID ObjectsFolderId = new("00000000-0000-4000-8000-000000000010");
    static readonly UUID LostAndFoundFolderId = new("00000000-0000-4000-8000-000000000011");
    static readonly UUID RootFolderId = new("00000000-0000-4000-8000-000000000012");
    static readonly UUID TrashFolderId = new("00000000-0000-4000-8000-000000000013");
    static readonly UUID ExplicitFolderId = new("00000000-0000-4000-8000-000000000030");
    static readonly UUID TaskItemId = new("00000000-0000-4000-8000-000000000020");
    static readonly UUID GroupId = new("00000000-0000-4000-8000-000000000040");
    static readonly Vector3 Position = new(128, 130, 22);
    static readonly int FixedDate = 1_700_000_000;

    /// <summary>
    /// The configuration the observed behavior reads: the inventory module's
    /// coalescing key and the propagate decision the permissions module would
    /// hand to the scene (<c>bypass ? false : m_propagate</c>, with
    /// serverside object permissions on in every case, so the configured
    /// value). The permissions oracle pins the module's own wiring.
    /// </summary>
    record Settings(bool propagate_permissions = true, bool coalesce_multiple_objects_to_inventory = true)
    {
        public IConfigSource Config()
        {
            var config = new IniConfigSource();
            config.AddConfig("Modules").Set("InventoryAccessModule", "BasicInventoryAccessModule");
            config.AddConfig("Inventory")
                .Set("CoalesceMultipleObjectsToInventory", coalesce_multiple_objects_to_inventory ? "true" : "false");
            return config;
        }
    }

    record Case(
        string Name,
        bool Take = false,
        bool Delete = false,
        bool GroupOwned = false,
        bool TakerOwns = false,
        bool ExplicitFolder = false,
        int GroupCount = 1,
        bool SplitOwners = false,
        bool CreatorsDiffer = false,
        bool Sale = false,
        bool TaskItem = false,
        bool AddItemFails = false,
        uint EveryoneMask = 0,
        uint NextOwnerMask = (uint)(Mask.Move | Mask.Transfer))
    {
        [JsonIgnore]
        public Settings Settings { get; init; } = new();
    }

    static readonly Case[] Cases =
    [
        // The action and the taker's relation to the object.
        new("takecopy-own-default", TakerOwns: true),
        new("takecopy-other-propagate"),
        new("takecopy-other-no-propagate") { Settings = new(propagate_permissions: false) },
        new("take-own-zero-folder", Take: true, TakerOwns: true),
        new("take-other-zero-folder", Take: true),
        new("take-explicit-folder", Take: true, ExplicitFolder: true),
        new("takecopy-explicit-ignored", ExplicitFolder: true),
        // The masks that fold into the item permissions.
        new("takecopy-everyone-restricted") { EveryoneMask = (uint)Mask.Copy },
        new("takecopy-task-item-fold") { TaskItem = true },
        new("takecopy-next-owner-narrowed")
        {
            NextOwnerMask = (uint)(Mask.Move | Mask.Transfer | Mask.Export | Mask.FoldedMask),
        },
        // The bundle rules: same owner coalesces and drops the sale, differing
        // creators zero the item creator, differing owners split, the config
        // key splits, and a single group keeps its sale.
        new("coalesce-same-owner") { GroupCount = 2, Sale = true },
        new("coalesce-creators-differ") { GroupCount = 2, CreatorsDiffer = true },
        new("coalesce-different-owners") { GroupCount = 2, SplitOwners = true },
        new("no-coalesce-config")
        {
            GroupCount = 2,
            Settings = new(coalesce_multiple_objects_to_inventory: false),
        },
        new("sale-single-group") { Sale = true },
        // The inventory service refuses the first add: the scene falls back to
        // the type folder and re-adds, and the item no longer rides the
        // viewer's destination.
        new("take-explicit-folder-add-fails") { Take = true, ExplicitFolder = true, AddItemFails = true },
        // The delete side (Q213, P2.8d2): a delete with trash copies through
        // the same path, but the item belongs to the object owner, the folder
        // is that owner's Trash or Lost and Found, and a group-owned object
        // goes to its last owner — which for these cases is the deleter, so
        // the delete passes the client to AddPermissions and the propagate arm
        // fires on the group id. The packet's destination rides the call, but
        // every folder fake answers here, so the 794–806 branch wins and
        // "delete-explicit-folder-ignored" pins it against the 869–871
        // fallback; the 813–818 repeat needs a lookup that finds nothing.
        new("delete-own-trash", Delete: true, TakerOwns: true),
        new("delete-other-lost-and-found", Delete: true),
        new("delete-explicit-folder-ignored", Delete: true, TakerOwns: true, ExplicitFolder: true),
        new("delete-group-owned-last-owner", Delete: true, GroupOwned: true),
    ];

    static int Main(string[] args)
    {
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: TakeOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        string path = Path.GetFullPath(Path.Combine(args[1], "cases.json"));
        Directory.SetCurrentDirectory(AppContext.BaseDirectory); // ScenePresenceAnimator loads data/avataranimations.xml.
        var rows = Cases
            .Select((input, ci) => new { input, settings = input.Settings, expected = Observe(input, ci) })
            .ToArray();
        var options = new JsonSerializerOptions { WriteIndented = true, PropertyNamingPolicy = JsonNamingPolicy.CamelCase };
        string json = JsonSerializer.Serialize(
            new { revision = args[3], crc = DescribeCrc(), cases = rows }, options).ReplaceLineEndings("\n") + "\n";
        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else
        {
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"take: missing fixture {path}");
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
                    Console.Error.WriteLine($"take: fixture differs at {field ?? "formatting or property order"}");
                }
                catch (JsonException error)
                {
                    Console.Error.WriteLine($"take: invalid fixture JSON at line {error.LineNumber}, byte {error.BytePositionInLine}");
                }
                return 1;
            }
        }
        Console.WriteLine($"take: {rows.Length} cases {args[0]} passed");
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

    // The lightweight scene constructor provides a real event manager and
    // permission event dispatcher, as in the permissions oracle.
    sealed class FixtureScene(RegionInfo info, IConfigSource config) : Scene(info)
    {
        protected override IConfigSource GetConfig() => config;
    }

    sealed class Recording
    {
        public List<string> Calls { get; } = [];
        public List<AssetBase> Assets { get; } = [];
        public List<InventoryItemBase> Added { get; } = [];
        public List<(InventoryItemBase Item, uint CallbackId)> CreateUpdates { get; } = [];
        public List<int> FolderLookups { get; } = [];
        public bool AddItemFails { get; init; }
        public int AddItemSeen { get; set; }
        /// The principal every folder lookup must ride: `CreateItemForObject`'s
        /// userID (733–764) — the taker for a take or a take-copy, the object
        /// owner or last owner for a delete. A lookup for another principal
        /// fails the run.
        public UUID ExpectedPrincipal { get; init; }
    }

    static object Observe(Case c, int caseIndex)
    {
        var config = c.Settings.Config();
        var info = new RegionInfo { RegionName = "Fixture" };
        var scene = new FixtureScene(info, config);
        // The permissions module hands the scene this value: with serverside
        // object permissions on, as in every case, the module returns its
        // configured propagate_permissions. The permissions oracle pins the
        // module's own wiring; the copy path only reads the scene's answer.
        bool propagate = c.Settings.propagate_permissions;
        scene.Permissions.OnPropagatePermissions += () => propagate;

        // The admitted groups, before the copy. Every group carries a pinned
        // UUID so the recorded XML is stable across runs. A group-owned object
        // (`CreateItemForObject` 749–752) is owned by the group and goes to
        // its last owner, which for the delete cases is the taker — the
        // deleter.
        UUID owner = c.GroupOwned ? GroupId : c.TakerOwns ? Taker : Other;
        // `CreateItemForObject`'s userID (733–764): the taker for a take or a
        // take-copy; for a delete the object owner, or the last owner when the
        // object is group-owned. Every folder lookup rides this principal.
        UUID expectedPrincipal = c.Delete ? (c.GroupOwned ? Taker : owner) : Taker;
        var recording = new Recording
        {
            AddItemFails = c.AddItemFails,
            ExpectedPrincipal = expectedPrincipal,
        };
        scene.RegisterModuleInterface<IAssetService>(InputProxy.For<IAssetService>((m, a) =>
            m == "Store" ? RecordAsset(recording, (AssetBase)a[0]) : throw Unexpected(m)));
        scene.RegisterModuleInterface<IInventoryService>(InputProxy.For<IInventoryService>((m, a) =>
            m switch
            {
                "AddItem" => RecordAddItem(recording, (InventoryItemBase)a[0]),
                "GetFolderForType" => RecordFolderLookup(recording, (UUID)a[0], (FolderType)a[1]),
                "GetRootFolder" => RecordRootLookup(recording, (UUID)a[0]),
                _ => throw Unexpected(m),
            }));

        var client = InputProxy.For<IClientAPI>((m, a) => m switch
        {
            "get_AgentId" => Taker,
            "SendInventoryItemCreateUpdate" =>
                RecordCreateUpdate(recording, (InventoryItemBase)a[0], (uint)a[1]),
            _ => throw Unexpected(m),
        });

        var groups = new List<SceneObjectGroup>();
        for (int index = 0; index < c.GroupCount; index++)
        {
            UUID groupOwner = c.SplitOwners && index == 1 ? Taker : owner;
            groups.Add(BuildGroup(c, groupOwner, index, caseIndex * 4 + index));
        }
        var sourceXml = groups.Select(group => SceneObjectSerializer.ToOriginalXmlFormat(group)).ToArray();

        var module = new BasicInventoryAccessModule();
        module.Initialise(config);
        module.AddRegion(scene);
        if (scene.RequestModuleInterface<IInventoryAccessModule>() != module)
            throw new InvalidOperationException("BasicInventoryAccessModule did not register");

        UUID folderID = c.ExplicitFolder ? ExplicitFolderId : UUID.Zero;
        var action = c.Delete
            ? DeRezAction.Delete
            : c.Take ? DeRezAction.Take : DeRezAction.TakeCopy;
        List<InventoryItemBase> copied = module.CopyToInventory(action, folderID, groups, client, false)
            ?? new List<InventoryItemBase>();

        return new
        {
            sourceXml,
            assets = recording.Assets.Select(DescribeAsset).ToArray(),
            items = copied.Select(item => DescribeItem(item, recording.Added.Contains(item))).ToArray(),
            calls = recording.Calls.ToArray(),
            folderLookups = recording.FolderLookups.ToArray(),
            nextOwnerMasks = groups.Select(group => group.RootPart.NextOwnerMask).ToArray(),
            fromFolderIds = groups.Select(group => group.FromFolderID.ToString()).ToArray(),
            createUpdates = recording.CreateUpdates
                .Select(entry => DescribeCreateUpdate(entry.Item, entry.CallbackId))
                .ToArray(),
            copiedCount = copied.Count,
        };
    }

    static SceneObjectGroup BuildGroup(Case c, UUID owner, int index, int uuidSeed)
    {
        var group = new SceneObjectGroup(owner, Position, PrimitiveBaseShape.CreateBox());
        group.UUID = new UUID($"00000000-0000-4000-8000-{uuidSeed:X4}00000001");
        var root = group.RootPart;
        root.GroupID = c.GroupOwned ? GroupId : UUID.Zero;
        if (c.GroupOwned)
        {
            // The part initialization set the last owner to the group id
            // (`SceneObjectPart.cs` 486); a transferred group-owned object
            // carries the last owner before the transfer, which for these
            // cases is the taker — the deleter.
            root.LastOwnerID = Taker;
        }
        root.Name = index == 0 ? "Box One" : "Box Two";
        root.Description = index == 0 ? "first" : "second";
        root.OwnerMask = (uint)Mask.AllEffective;
        root.BaseMask = (uint)Mask.AllEffective;
        root.NextOwnerMask = c.NextOwnerMask;
        root.GroupMask = 0;
        root.EveryoneMask = c.EveryoneMask;
        root.CreatorID = c.CreatorsDiffer && index == 1 ? CreatorB : CreatorA;
        root.CreatorData = index == 1 && c.CreatorsDiffer ? "https://second/creator;Name" : "https://first/creator;Name";
        root.CreationDate = FixedDate;
        root.Flags = PrimFlags.Phantom;
        if (c.Sale && index == 0)
        {
            root.ObjectSaleType = 1;
            root.SalePrice = 250;
        }
        if (c.TaskItem && index == 0)
        {
            root.Inventory.RestoreInventoryItems([new TaskInventoryItem
            {
                ItemID = TaskItemId,
                OwnerID = owner,
                InvType = (int)InventoryType.Notecard,
                CurrentPermissions = (uint)(Mask.Copy | Mask.Transfer),
                NextPermissions = 0,
                GroupPermissions = 0,
                EveryonePermissions = 0,
                CreationDate = (uint)FixedDate,
                Name = "note",
                // A prim's contents are attached to it: the pin's UUID setter
                // re-parents them (ResetObjectID) and the store keeps the prim
                // id on every item row.
                ParentID = group.UUID,
                ParentPartID = group.UUID,
            }]);
        }
        return group;
    }

    static string RecordAsset(Recording recording, AssetBase asset)
    {
        recording.Calls.Add("store");
        recording.Assets.Add(asset);
        return asset.FullID.ToString();
    }

    static bool RecordAddItem(Recording recording, InventoryItemBase item)
    {
        recording.Calls.Add("addItem");
        if (recording.AddItemFails && recording.AddItemSeen++ == 0)
            return false;
        recording.Added.Add(item);
        return true;
    }

    static InventoryFolderBase RecordFolderLookup(Recording recording, UUID principal, FolderType type)
    {
        if (principal != recording.ExpectedPrincipal)
            throw new InvalidOperationException("folder lookup for another principal");
        recording.Calls.Add("GetFolderForType");
        recording.FolderLookups.Add((int)type);
        UUID id = type switch
        {
            FolderType.Object => ObjectsFolderId,
            FolderType.LostAndFound => LostAndFoundFolderId,
            FolderType.Trash => TrashFolderId,
            _ => throw new InvalidOperationException($"unexpected folder type {type}"),
        };
        return new InventoryFolderBase(id, "fixture", principal, UUID.Zero);
    }

    static InventoryFolderBase RecordRootLookup(Recording recording, UUID principal)
    {
        if (principal != recording.ExpectedPrincipal)
            throw new InvalidOperationException("root lookup for another principal");
        recording.Calls.Add("GetRootFolder");
        recording.FolderLookups.Add(-1);
        return new InventoryFolderBase(RootFolderId, "root", principal, UUID.Zero);
    }

    static object RecordCreateUpdate(Recording recording, InventoryItemBase item, uint callbackId)
    {
        recording.Calls.Add("createUpdate");
        recording.CreateUpdates.Add((item, callbackId));
        return null;
    }

    static object DescribeAsset(AssetBase asset) => new
    {
        name = asset.Name,
        description = asset.Description,
        type = (int)asset.Type,
        creatorId = asset.CreatorID,
        xml = Encoding.UTF8.GetString(asset.Data),
        idRandom = asset.FullID.Guid.Version == 4,
    };

    static object DescribeItem(InventoryItemBase item, bool added) => new
    {
        folder = item.Folder.ToString(),
        owner = item.Owner.ToString(),
        invType = item.InvType,
        assetType = item.AssetType,
        name = item.Name,
        description = item.Description,
        basePermissions = item.BasePermissions,
        currentPermissions = item.CurrentPermissions,
        nextPermissions = item.NextPermissions,
        everyOnePermissions = item.EveryOnePermissions,
        groupPermissions = item.GroupPermissions,
        flags = item.Flags,
        creatorId = item.CreatorId,
        creatorData = item.CreatorData,
        saleType = item.SaleType,
        salePrice = item.SalePrice,
        idRandom = item.ID.Guid.Version == 4,
        assetIdRandom = item.AssetID.Guid.Version == 4,
        creationDateUnix = item.CreationDate > FixedDate,
        added,
    };

    /// <summary>
    /// The wire block `SendInventoryItemCreateUpdate` writes
    /// (`LLClientView.cs` 2879–2907) minus the two random ids, which the
    /// fixture aliases the way the item record does. The text fields are the
    /// `Util.StringToBytes256` bytes the wire carries, as hex. The CRC is not
    /// storable per case — the random ids feed it — so the top-level `crc`
    /// block pins the formula's two parts and the replay re-computes the sum.
    /// </summary>
    static object DescribeCreateUpdate(InventoryItemBase item, uint callbackId) => new
    {
        itemIdRandom = item.ID.Guid.Version == 4,
        assetIdRandom = item.AssetID.Guid.Version == 4,
        folder = item.Folder.ToString(),
        callbackId,
        creatorId = item.CreatorIdAsUuid.ToString(),
        ownerId = item.Owner.ToString(),
        groupId = item.GroupID.ToString(),
        groupOwned = item.GroupOwned,
        baseMask = item.BasePermissions,
        ownerMask = item.CurrentPermissions,
        groupMask = item.GroupPermissions,
        everyoneMask = item.EveryOnePermissions,
        nextOwnerMask = item.NextPermissions,
        assetType = (sbyte)item.AssetType,
        invType = (sbyte)item.InvType,
        flags = item.Flags & 0x2000ff,
        saleType = item.SaleType,
        salePrice = item.SalePrice,
        nameWire = Convert.ToHexString(Util.StringToBytes256(item.Name)).ToLowerInvariant(),
        descriptionWire = Convert.ToHexString(
            Util.StringToBytes256(item.Description)).ToLowerInvariant(),
        creationDateUnix = item.CreationDate > FixedDate,
    };

    /// <summary>
    /// The CRC pins: `Helpers.InventoryCRC` over all-zero ids with the call
    /// site's constants (`LLClientView.cs` 2869, 2909–2915: creation date
    /// 1000, sale type 0, sale price 100, flags 1, the full permission mask
    /// four times), the same sum with each of the call's six uuid arguments
    /// set to a distinct non-zero fixture uuid on its own, that sum with all
    /// six set at once, and the pinned library's own `UUID.CRC()` word sum for
    /// every fixture uuid a reply can carry. The pinned library has one
    /// sixteen-parameter overload and exactly six `UUID` parameters —
    /// `assetID`, `groupID`, `ownerID`, `creatorID`, `itemID`, `folderID`,
    /// with the sale price the `int` between `groupID` and `ownerID` — so the
    /// per-argument sums are what make a dropped, duplicated or mis-assigned
    /// uuid term fail the replay instead of adding zero at the all-zero pin.
    /// Ferroan's replay compares its port against all of them; addition is the
    /// only combination the wire CRC makes, and Ferroan's unit test pins the
    /// wrapping.
    /// </summary>
    static object DescribeCrc()
    {
        const uint full = 0x7fff_ffff;
        UUID zero = UUID.Zero;
        UUID[] ids =
        [
            zero,
            Taker,
            Other,
            CreatorA,
            CreatorB,
            ObjectsFolderId,
            LostAndFoundFolderId,
            TrashFolderId,
            RootFolderId,
            ExplicitFolderId,
            TaskItemId,
            GroupId,
        ];

        // `SendInventoryItemCreateUpdate`'s own call with only its six uuid
        // arguments varying. The other ten stay fixed in every sum below: the
        // call site's eight literals, and the two type bytes every recorded
        // item shares (Object).
        uint Crc(UUID assetID, UUID groupID, UUID ownerID, UUID creatorID,
                 UUID itemID, UUID folderID) => Helpers.InventoryCRC(
            1000,
            0,
            (sbyte)InventoryType.Object,
            (sbyte)AssetType.Object,
            assetID,
            groupID,
            100,
            ownerID,
            creatorID,
            itemID,
            folderID,
            full,
            1,
            full,
            full,
            full);

        return new
        {
            zeroIds = Crc(zero, zero, zero, zero, zero, zero),
            // One uuid argument at a time, each a distinct non-zero fixture
            // uuid, so the six terms cannot hide behind one another.
            byArgument = new[]
            {
                new { argument = "assetID", id = Taker.ToString(), crc = Crc(Taker, zero, zero, zero, zero, zero) },
                new { argument = "groupID", id = GroupId.ToString(), crc = Crc(zero, GroupId, zero, zero, zero, zero) },
                new { argument = "ownerID", id = Other.ToString(), crc = Crc(zero, zero, Other, zero, zero, zero) },
                new { argument = "creatorID", id = CreatorA.ToString(), crc = Crc(zero, zero, zero, CreatorA, zero, zero) },
                new { argument = "itemID", id = TaskItemId.ToString(), crc = Crc(zero, zero, zero, zero, TaskItemId, zero) },
                new { argument = "folderID", id = TrashFolderId.ToString(), crc = Crc(zero, zero, zero, zero, zero, TrashFolderId) },
            },
            allDistinct = Crc(Taker, GroupId, Other, CreatorA, TaskItemId, TrashFolderId),
            uuids = ids.Select(id => new { id = id.ToString(), crc = id.CRC() }).ToArray(),
        };
    }

    static Exception Unexpected(string method) => new InvalidOperationException("unexpected fixture input: " + method);
}

// Only service and viewer inputs are supplied. Unknown calls fail generation.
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
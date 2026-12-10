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

namespace Ferroan.RezOracle;

/// <summary>
/// Observes what the pinned <c>BasicInventoryAccessModule.RezObject</c> does
/// when an agent rezzes an object from its own inventory (Q73, the
/// <c>fromTaskID</c> zero path of <c>Scene.RezObject</c>): the placement, the
/// rez checks, the next-owner and slam masks, the renames, the sale fields,
/// the new ids, the selection and group, the alerts, the bulk inventory
/// update of a refused no-copy item and the deletion of a consumed one.
///
/// The "took" cases first run the pinned <c>CopyToInventory</c> (a Take) on
/// the same groups, so the item and asset the rez reads are the ones the C#
/// region wrote. The other cases build the item by hand to reach the mask
/// branches a take cannot produce. Every asset is recorded, so the Rust replay
/// reads the same bytes C# read.
///
/// The services, the viewer, the land channel and the library are recording
/// fakes; the module, the scene, the scene graph and the serializers are the
/// pinned ones. There is no physics scene, so placement takes the geometric
/// ray of <c>GetNewRezLocation</c>, as a region on <c>basicphysics</c> does.
/// </summary>
static class Program
{
    static readonly UUID Rezzer = new("00000000-0000-4000-8000-000000000001");
    static readonly UUID Other = new("00000000-0000-4000-8000-000000000002");
    static readonly UUID Creator = new("00000000-0000-4000-8000-000000000003");
    static readonly UUID RezGroup = new("00000000-0000-4000-8000-000000000005");
    static readonly UUID ObjectsFolderId = new("00000000-0000-4000-8000-000000000010");
    static readonly UUID LostAndFoundFolderId = new("00000000-0000-4000-8000-000000000011");
    static readonly UUID RootFolderId = new("00000000-0000-4000-8000-000000000012");
    static readonly UUID ItemFolderId = new("00000000-0000-4000-8000-000000000013");
    static readonly UUID HandItemId = new("00000000-0000-4000-8000-000000000040");
    static readonly UUID HandAssetId = new("00000000-0000-4000-8000-000000000041");
    static readonly UUID TookItemId = new("00000000-0000-4000-8000-000000000042");
    static readonly UUID TookAssetId = new("00000000-0000-4000-8000-000000000043");
    static readonly UUID TaskItemId = new("00000000-0000-4000-8000-000000000020");
    static readonly UUID TargetId = new("00000000-0000-4000-8000-0000000000aa");
    static readonly Vector3 SourcePosition = new(60, 70, 25);
    static readonly int FixedDate = 1_700_000_000;

    const uint FullPerm = (uint)Mask.AllEffective;
    const uint NoCopy = (uint)(Mask.Move | Mask.Modify | Mask.Transfer | Mask.Export);
    const uint ItemSlamPerm = (uint)InventoryItemFlags.ObjectSlamPerm;
    const uint ItemSlamSale = (uint)InventoryItemFlags.ObjectSlamSale;
    const uint ItemMultiple = (uint)InventoryItemFlags.ObjectHasMultipleItems;
    const uint ItemOverwrite = (uint)(InventoryItemFlags.ObjectOverwriteEveryone
        | InventoryItemFlags.ObjectOverwriteNextOwner | InventoryItemFlags.ObjectOverwriteGroup);

    /// <summary>The ray, the flags and the scene state one rez reads.</summary>
    record Rez(
        float[] RayStart,
        float[] RayEnd,
        bool RayEndIsIntersection = false,
        bool Target = false,
        bool RezSelected = false,
        bool Group = false,
        float WaterHeight = 20f,
        bool Propagate = true,
        bool Bypass = false,
        float? DenyAtOrAboveX = null);

    /// <summary>
    /// One case. <c>Took</c> takes the groups with the pinned module first;
    /// otherwise the item is the hand-built one below and the asset is the
    /// pinned serializer's output for the groups (the coalesced form for two).
    /// <c>Asset</c> replaces the asset: <c>missing</c>, <c>empty</c> or
    /// <c>corrupt</c>. <c>Item</c> is false when the inventory has no item.
    /// </summary>
    record Case(
        string Name,
        Rez Rez,
        bool Took = false,
        int GroupCount = 1,
        bool Linked = false,
        bool OwnedByOther = false,
        bool Rotated = false,
        bool TaskItem = false,
        bool Sale = false,
        byte State = 0,
        string ItemName = "Inventory Name",
        string ItemDescription = "inventory description",
        uint ItemCurrent = FullPerm,
        uint ItemBase = FullPerm,
        uint ItemNext = (uint)(Mask.Move | Mask.Transfer),
        uint ItemEveryone = 0,
        uint ItemGroup = 0,
        uint ItemFlags = 0,
        string Asset = null,
        bool Item = true,
        bool ZeroAsset = false);

    static readonly float[] Above = [128f, 130f, 40f];
    static readonly float[] Ground = [128f, 130f, 22f];
    static readonly Rez Plain = new(Above, Ground);

    static readonly Case[] Cases =
    [
        // What a C# region took comes back: one box, two coalesced boxes, and
        // a rotated non-cubic box whose bounding box lifts it.
        new("took-single", Plain, Took: true),
        new("took-coalesced", Plain, Took: true, GroupCount: 2),
        new("took-rotated", Plain, Took: true, Rotated: true),
        // The rezzer owns the object: renames, the sale slam, the overwrite
        // flags, and the link back to a copyable single item.
        new("own-overwrite-flags", Plain) { ItemEveryone = (uint)Mask.Copy, ItemGroup = (uint)Mask.Move, ItemNext = (uint)Mask.Transfer, ItemFlags = ItemOverwrite },
        new("own-slam-sale", Plain, Sale: true) { ItemFlags = ItemSlamSale },
        new("own-coalesced-names", Plain, GroupCount: 2) { ItemFlags = ItemMultiple },
        // Another owner's object, or a slam: the masks propagate.
        new("given-folded", Plain, OwnedByOther: true, Sale: true, TaskItem: true)
        {
            ItemBase = FullPerm | (uint)(Mask.FoldedCopy | Mask.FoldedTransfer),
            ItemNext = (uint)(Mask.Move | Mask.Copy | Mask.Transfer),
            ItemEveryone = (uint)Mask.Copy,
        },
        new("given-legacy", Plain, OwnedByOther: true, TaskItem: true) { ItemNext = (uint)(Mask.Move | Mask.Modify) },
        new("given-no-propagate", new Rez(Above, Ground, Propagate: false), OwnedByOther: true, Sale: true),
        new("own-slam-perm", Plain, Sale: true) { ItemFlags = ItemSlamPerm, ItemNext = (uint)Mask.Move },
        new("given-coalesced", Plain, GroupCount: 2, OwnedByOther: true) { ItemFlags = ItemMultiple, ItemNext = (uint)Mask.Move },
        // A no-copy item is consumed; bypass keeps it and links back anyway.
        new("no-copy-consumed", Plain) { ItemCurrent = NoCopy },
        new("no-copy-bypass", new Rez(Above, Ground, Bypass: true)) { ItemCurrent = NoCopy },
        new("took-no-copy", Plain, Took: true) { ItemCurrent = NoCopy },
        // Selection, the rez group and the attachment state a prim drops.
        new("selected-group-state", new Rez(Above, Ground, RezSelected: true, Group: true), State: 5),
        // Placement: on a target prim, through water, an intersection ray.
        new("target-hit", new Rez([128f, 128f, 40f], [128f, 128f, 22.5f], Target: true)),
        new("water-crossing", new Rez([100f, 100f, 30f], [100f, 100f, 10f])),
        new("ray-end-intersection", new Rez(Above, Ground, RayEndIsIntersection: true)),
        // Refusals: the whole rez, one member of a coalesced rez, a missing,
        // empty or zero asset id, a missing item.
        new("denied-no-copy", new Rez(Above, Ground, DenyAtOrAboveX: 0f)) { ItemCurrent = NoCopy },
        new("denied-member", new Rez(Above, Ground, DenyAtOrAboveX: 129f), GroupCount: 2) { ItemFlags = ItemMultiple, ItemCurrent = NoCopy },
        new("missing-asset", Plain) { Asset = "missing" },
        new("empty-asset", Plain) { Asset = "empty" },
        new("zero-asset", Plain) { ZeroAsset = true },
        new("missing-item", Plain) { Item = false },
        // An asset that does not parse rezzes nothing and still consumes a
        // no-copy item.
        new("corrupt-no-copy", Plain) { Asset = "corrupt", ItemCurrent = NoCopy },
        // A linked object. Ferroan's scene holds no runtime linkset yet.
        new("linked-single", Plain, Linked: true),
    ];

    static int Main(string[] args)
    {
        if (args.Length != 4 || args[0] is not ("generate" or "verify") || args[2] != "--revision"
            || args[3].Length != 40 || !args[3].All(Uri.IsHexDigit))
        {
            Console.Error.WriteLine("usage: RezOracle generate|verify <directory> --revision <40 hex>");
            return 2;
        }
        string path = Path.GetFullPath(Path.Combine(args[1], "cases.json"));
        Directory.SetCurrentDirectory(AppContext.BaseDirectory); // ScenePresenceAnimator loads data/avataranimations.xml.
        var rows = Cases.Select(input => new { input, expected = Observe(input) }).ToArray();
        var options = new JsonSerializerOptions { WriteIndented = true, PropertyNamingPolicy = JsonNamingPolicy.CamelCase };
        string json = JsonSerializer.Serialize(new { revision = args[3], assets = Assets, cases = rows }, options).ReplaceLineEndings("\n") + "\n";
        if (args[0] == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else
        {
            if (!File.Exists(path))
            {
                Console.Error.WriteLine($"rez: missing fixture {path}");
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
                    Console.Error.WriteLine($"rez: fixture differs at {field ?? "formatting or property order"}");
                }
                catch (JsonException error)
                {
                    Console.Error.WriteLine($"rez: invalid fixture JSON at line {error.LineNumber}, byte {error.BytePositionInLine}");
                }
                return 1;
            }
        }
        Console.WriteLine($"rez: {rows.Length} cases {args[0]} passed");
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

    sealed class Recording
    {
        public List<string> Calls { get; } = [];
        public List<AssetBase> Stored { get; } = [];
        public List<InventoryItemBase> Added { get; } = [];
        public List<string> Deleted { get; } = [];
        public List<string> Alerts { get; } = [];
        public List<string> AgentAlerts { get; } = [];
        public List<string> BulkUpdates { get; } = [];
        public List<object> RezChecks { get; } = [];
        public bool Rezzing { get; set; }
    }

    /// <summary>
    /// Every asset a rez read, once: its text without the NUL terminator
    /// <c>Utils.StringToBytes</c> adds, and whether that terminator was there.
    /// Cases name an asset by its key, the first 16 hex digits of its SHA-256.
    /// </summary>
    static readonly SortedDictionary<string, object> Assets = new(StringComparer.Ordinal);

    static string Keep(byte[] data)
    {
        string key = Convert.ToHexString(System.Security.Cryptography.SHA256.HashData(data))[..16].ToLowerInvariant();
        bool nul = data.Length > 0 && data[^1] == 0;
        string text = Encoding.UTF8.GetString(data, 0, nul ? data.Length - 1 : data.Length);
        Assets[key] = new { xml = text, nul };
        return key;
    }

    static object Observe(Case c)
    {
        var config = new IniConfigSource();
        config.AddConfig("Modules").Set("InventoryAccessModule", "BasicInventoryAccessModule");
        config.AddConfig("Inventory").Set("CoalesceMultipleObjectsToInventory", "true");
        var info = new RegionInfo { RegionName = "Fixture" };
        info.RegionSettings.WaterHeight = c.Rez.WaterHeight;
        var scene = new FixtureScene(info, config);
        // The permissions module's answers, with the configured values.
        bool propagate = c.Rez.Propagate;
        bool bypass = c.Rez.Bypass;
        scene.Permissions.OnPropagatePermissions += () => propagate;
        scene.Permissions.OnBypassPermissions += () => bypass;

        var recording = new Recording();
        scene.Permissions.OnRezObject += (count, owner, position) =>
        {
            bool allowed = c.Rez.DenyAtOrAboveX is not { } limit || position.X < limit;
            recording.RezChecks.Add(new { count, owner = owner.ToString(), position = V(position), allowed });
            return allowed;
        };

        var assets = new Dictionary<UUID, AssetBase>();
        var items = new Dictionary<UUID, InventoryItemBase>();
        scene.RegisterModuleInterface<IAssetService>(InputProxy.For<IAssetService>((m, a) => m switch
        {
            "Store" => StoreAsset(recording, assets, (AssetBase)a[0]),
            "Get" when a.Length == 1 => GetAsset(recording, assets, (string)a[0]),
            _ => throw Unexpected(m),
        }));
        scene.RegisterModuleInterface<IInventoryService>(InputProxy.For<IInventoryService>((m, a) => m switch
        {
            "AddItem" => AddItem(recording, items, (InventoryItemBase)a[0]),
            "GetFolderForType" => FolderForType((UUID)a[0], (FolderType)a[1]),
            "GetRootFolder" => new InventoryFolderBase(RootFolderId, "root", (UUID)a[0], UUID.Zero),
            "GetItem" => GetItem(recording, items, (UUID)a[0], (UUID)a[1]),
            "DeleteItems" => DeleteItems(recording, (UUID)a[0], (List<UUID>)a[1]),
            _ => throw Unexpected(m),
        }));
        scene.RegisterModuleInterface<ILibraryService>(InputProxy.For<ILibraryService>((m, a) => m switch
        {
            "GetItem" => LibraryItem(recording),
            _ => throw Unexpected(m),
        }));
        var parcel = InputProxy.For<ILandObject>((m, a) => m switch
        {
            "get_LandData" => new LandData { Name = "Fixture Parcel" },
            _ => throw Unexpected(m),
        });
        scene.LandChannel = InputProxy.For<ILandChannel>((m, a) => m switch
        {
            "GetLandObject" => parcel,
            _ => throw Unexpected(m),
        });

        var client = InputProxy.For<IClientAPI>((m, a) => m switch
        {
            "get_AgentId" => Rezzer,
            "get_Name" => "Fixture Rezzer",
            "get_IsActive" => true,
            "SendInventoryItemCreateUpdate" => null,
            "SendAlertMessage" => Note(recording.Alerts, recording.Calls, "alert", (string)a[0]),
            "SendAgentAlertMessage" => Note(recording.AgentAlerts, recording.Calls, "agentAlert", (string)a[0]),
            "SendBulkUpdateInventory" => Note(recording.BulkUpdates, recording.Calls, "bulkUpdate", ((InventoryNodeBase)a[0]).ID.ToString()),
            _ => throw Unexpected(m),
        });

        var module = new BasicInventoryAccessModule();
        module.Initialise(config);
        module.AddRegion(scene);
        if (scene.RequestModuleInterface<IInventoryAccessModule>() != module)
            throw new InvalidOperationException("BasicInventoryAccessModule did not register");

        if (c.Rez.Target)
        {
            // A 1 m box standing on the ground under the ray.
            var target = new SceneObjectGroup(Other, new Vector3(128, 128, 22), PrimitiveBaseShape.CreateBox());
            target.UUID = TargetId;
            target.RootPart.Scale = new Vector3(2, 2, 1);
            scene.AddNewSceneObject(target, false, false);
        }

        UUID owner = c.OwnedByOther ? Other : Rezzer;
        var groups = new List<SceneObjectGroup>();
        for (int index = 0; index < c.GroupCount; index++)
            groups.Add(BuildGroup(c, owner, index, index));

        UUID itemId;
        if (c.Took)
        {
            // The C# region takes the groups: the item and asset come from the
            // pinned copy path, as they would on a grid.
            var copied = module.CopyToInventory(DeRezAction.Take, UUID.Zero, groups, client, false);
            if (copied is null || copied.Count != 1)
                throw new InvalidOperationException("the take wrote no single item");
            var took = copied[0];
            // The take's item and asset ids are random; the fixture pins them
            // so a verify run reads the same record.
            if (!assets.Remove(took.AssetID, out var tookAsset))
                throw new InvalidOperationException("the take stored no asset");
            tookAsset.FullID = TookAssetId;
            assets[TookAssetId] = tookAsset;
            items.Remove(took.ID);
            took.ID = TookItemId;
            took.AssetID = TookAssetId;
            took.Folder = ItemFolderId;
            took.CurrentPermissions = took.CurrentPermissions & c.ItemCurrent;
            items[took.ID] = took;
            itemId = took.ID;
        }
        else
        {
            byte[] data = c.GroupCount > 1
                ? Utils.StringToBytes(CoalescedSceneObjectsSerializer.ToXml(new CoalescedSceneObjects(owner, groups.ToArray())))
                : Utils.StringToBytes(SceneObjectSerializer.ToOriginalXmlFormat(groups[0]));
            assets[HandAssetId] = new AssetBase(HandAssetId, "hand", (sbyte)AssetType.Object, owner.ToString()) { Data = data };
            var item = new InventoryItemBase(HandItemId, Rezzer)
            {
                // `assetID.IsZero()` (InventoryAccessModule.cs 950) answers
                // before the asset service is asked, so a zero asset rezzes
                // nothing and says nothing.
                AssetID = c.ZeroAsset ? UUID.Zero : HandAssetId,
                AssetType = (int)AssetType.Object,
                InvType = (int)InventoryType.Object,
                Folder = ItemFolderId,
                Name = c.ItemName,
                Description = c.ItemDescription,
                CurrentPermissions = c.ItemCurrent,
                BasePermissions = c.ItemBase,
                NextPermissions = c.ItemNext,
                EveryOnePermissions = c.ItemEveryone,
                GroupPermissions = c.ItemGroup,
                Flags = c.ItemFlags,
                SaleType = c.Sale ? (byte)2 : (byte)0,
                SalePrice = c.Sale ? 75 : 0,
                CreatorId = Creator.ToString(),
            };
            items[item.ID] = item;
            itemId = item.ID;
        }
        if (!c.Item)
            items.Remove(itemId);
        InventoryItemBase rezItem = items.TryGetValue(itemId, out var found) ? found : null;
        UUID assetId = rezItem?.AssetID ?? UUID.Zero;
        switch (c.Asset)
        {
            case "missing": assets.Remove(assetId); break;
            case "empty": assets[assetId].Data = []; break;
            case "corrupt": assets[assetId].Data = Utils.StringToBytes("<SceneObjectGroup><RootPart>"); break;
        }
        object itemRecord = rezItem is null ? null : DescribeItem(rezItem);
        string assetKey = assets.TryGetValue(assetId, out var asset) && asset.Data is not null
            ? Keep(asset.Data)
            : null;

        recording.Calls.Clear();
        recording.Rezzing = true;
        var added = new List<SceneObjectGroup>();
        scene.EventManager.OnObjectAddedToScene += g => added.Add(g);
        var sourceIds = groups.SelectMany(g => g.Parts).Select(p => p.UUID).ToHashSet();
        var sourceItemIds = groups.SelectMany(g => g.Parts).SelectMany(p => p.Inventory.GetInventoryItems()).Select(i => i.ItemID).ToHashSet();

        SceneObjectGroup returned = module.RezObject(
            client, itemId, c.Rez.Group ? RezGroup : UUID.Zero,
            new Vector3(c.Rez.RayEnd[0], c.Rez.RayEnd[1], c.Rez.RayEnd[2]),
            new Vector3(c.Rez.RayStart[0], c.Rez.RayStart[1], c.Rez.RayStart[2]),
            c.Rez.Target ? TargetId : UUID.Zero, 0, c.Rez.RayEndIsIntersection,
            c.Rez.RezSelected, true, UUID.Zero, false);

        return new
        {
            item = itemRecord,
            asset = assetKey,
            calls = recording.Calls.ToArray(),
            rezChecks = recording.RezChecks.ToArray(),
            alerts = recording.Alerts.ToArray(),
            agentAlerts = recording.AgentAlerts.ToArray(),
            bulkUpdates = recording.BulkUpdates.ToArray(),
            deleted = recording.Deleted.ToArray(),
            returnedLast = returned is not null && added.Count > 0 && returned == added[^1],
            groups = added.Select(g => DescribeGroup(g, sourceIds, sourceItemIds)).ToArray(),
        };
    }

    static SceneObjectGroup BuildGroup(Case c, UUID owner, int index, int uuidSeed)
    {
        var position = SourcePosition + new Vector3(index * 2.5f, index * 0.5f, index * 0.25f);
        var group = new SceneObjectGroup(owner, position, PrimitiveBaseShape.CreateBox());
        group.UUID = new UUID($"00000000-0000-4000-8000-{uuidSeed:X4}00000001");
        var root = group.RootPart;
        root.GroupID = UUID.Zero;
        root.Name = index == 0 ? "Box One" : "Box Two";
        root.Description = index == 0 ? "first" : "second";
        root.OwnerMask = FullPerm;
        root.BaseMask = FullPerm;
        root.NextOwnerMask = (uint)(Mask.Move | Mask.Transfer | Mask.Modify);
        root.GroupMask = (uint)Mask.Move;
        root.EveryoneMask = (uint)Mask.Move;
        root.CreatorID = Creator;
        root.CreationDate = FixedDate;
        root.LastOwnerID = Creator;
        root.Scale = index == 0 ? new Vector3(0.5f, 1f, 2f) : new Vector3(1f, 1f, 1f);
        root.Shape.State = c.State;
        if (c.Rotated)
            root.RotationOffset = Quaternion.CreateFromEulers(0f, 0.4f, 0.7853982f);
        if (c.Sale)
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
                LastOwnerID = Creator,
                InvType = (int)InventoryType.Notecard,
                Type = (int)AssetType.Notecard,
                BasePermissions = FullPerm,
                CurrentPermissions = FullPerm,
                NextPermissions = (uint)(Mask.Copy | Mask.Transfer),
                GroupPermissions = 0,
                EveryonePermissions = (uint)Mask.Copy | (uint)Mask.Modify,
                CreationDate = (uint)FixedDate,
                Name = "note",
                ParentID = group.UUID,
                ParentPartID = group.UUID,
            }]);
        }
        if (c.Linked)
        {
            var child = new SceneObjectPart(owner, PrimitiveBaseShape.CreateBox(), position, Quaternion.Identity, new Vector3(0, 0, 1.5f))
            {
                UUID = new UUID($"00000000-0000-4000-8000-{uuidSeed:X4}00000002"),
                Name = "Child",
                CreatorID = Creator,
                CreationDate = FixedDate,
                OwnerMask = FullPerm,
                BaseMask = FullPerm,
                NextOwnerMask = (uint)(Mask.Move | Mask.Transfer | Mask.Modify),
                Scale = new Vector3(0.5f, 0.5f, 0.5f),
            };
            group.AddPart(child);
            child.LinkNum = 2;
            root.LinkNum = 1;
        }
        return group;
    }

    static string StoreAsset(Recording recording, Dictionary<UUID, AssetBase> assets, AssetBase asset)
    {
        recording.Calls.Add("storeAsset");
        assets[asset.FullID] = asset;
        return asset.FullID.ToString();
    }

    static AssetBase GetAsset(Recording recording, Dictionary<UUID, AssetBase> assets, string id)
    {
        recording.Calls.Add("getAsset");
        return assets.TryGetValue(new UUID(id), out var asset) ? asset : null;
    }

    static bool AddItem(Recording recording, Dictionary<UUID, InventoryItemBase> items, InventoryItemBase item)
    {
        recording.Calls.Add("addItem");
        items[item.ID] = item;
        return true;
    }

    static InventoryItemBase GetItem(Recording recording, Dictionary<UUID, InventoryItemBase> items, UUID principal, UUID id)
    {
        if (principal != Rezzer) throw new InvalidOperationException("item lookup for another principal");
        recording.Calls.Add("getItem");
        return items.TryGetValue(id, out var item) ? item : null;
    }

    static object LibraryItem(Recording recording)
    {
        recording.Calls.Add("libraryItem");
        return null;
    }

    static bool DeleteItems(Recording recording, UUID principal, List<UUID> ids)
    {
        recording.Calls.Add("deleteItems");
        recording.Deleted.AddRange(ids.Select(id => $"{principal}:{id}"));
        return true;
    }

    static InventoryFolderBase FolderForType(UUID principal, FolderType type) => type switch
    {
        FolderType.Object => new InventoryFolderBase(ObjectsFolderId, "objects", principal, UUID.Zero),
        FolderType.LostAndFound => new InventoryFolderBase(LostAndFoundFolderId, "lost", principal, UUID.Zero),
        _ => throw new InvalidOperationException($"unexpected folder type {type}"),
    };

    static object Note(List<string> list, List<string> calls, string call, string text)
    {
        calls.Add(call);
        list.Add(text);
        return null;
    }

    static float[] V(Vector3 v) => [v.X, v.Y, v.Z];
    static float[] Q(Quaternion q) => [q.X, q.Y, q.Z, q.W];

    static object DescribeItem(InventoryItemBase item) => new
    {
        id = item.ID.ToString(),
        assetId = item.AssetID.ToString(),
        folder = item.Folder.ToString(),
        owner = item.Owner.ToString(),
        name = item.Name,
        description = item.Description,
        currentPermissions = item.CurrentPermissions,
        basePermissions = item.BasePermissions,
        nextPermissions = item.NextPermissions,
        everyOnePermissions = item.EveryOnePermissions,
        groupPermissions = item.GroupPermissions,
        flags = item.Flags,
        saleType = (int)item.SaleType,
        salePrice = item.SalePrice,
    };

    static object DescribeGroup(SceneObjectGroup g, HashSet<UUID> sourceIds, HashSet<UUID> sourceItemIds) => new
    {
        fromFolderId = g.FromFolderID.ToString(),
        fromItemId = g.FromItemID.ToString(),
        isSelected = g.IsSelected,
        isAttachment = g.IsAttachment,
        absolutePosition = V(g.AbsolutePosition),
        parts = g.Parts.OrderBy(p => p.LinkNum).Select(p => DescribePart(p, sourceIds, sourceItemIds)).ToArray(),
    };

    static object DescribePart(SceneObjectPart p, HashSet<UUID> sourceIds, HashSet<UUID> sourceItemIds) => new
    {
        uuidReset = !sourceIds.Contains(p.UUID) && p.UUID.Guid.Version == 4,
        linkNum = p.LinkNum,
        name = p.Name,
        description = p.Description,
        ownerId = p.OwnerID.ToString(),
        lastOwnerId = p.LastOwnerID.ToString(),
        rezzerId = p.RezzerID.ToString(),
        groupId = p.GroupID.ToString(),
        baseMask = p.BaseMask,
        ownerMask = p.OwnerMask,
        groupMask = p.GroupMask,
        everyoneMask = p.EveryoneMask,
        nextOwnerMask = p.NextOwnerMask,
        saleType = (int)p.ObjectSaleType,
        salePrice = p.SalePrice,
        fromUserInventoryItemId = p.FromUserInventoryItemID.ToString(),
        createSelected = p.CreateSelected,
        shapeState = (int)p.Shape.State,
        lastAttachPoint = (int)p.Shape.LastAttachPoint,
        attachedPos = V(p.AttachedPos),
        offsetPosition = V(p.OffsetPosition),
        rotation = Q(p.RotationOffset),
        scale = V(p.Scale),
        items = p.Inventory.GetInventoryItems().Select(i => new
        {
            idReset = !sourceItemIds.Contains(i.ItemID) && i.ItemID.Guid.Version == 4,
            parentIsPart = i.ParentID == p.UUID && i.ParentPartID == p.UUID,
            ownerId = i.OwnerID.ToString(),
            lastOwnerId = i.LastOwnerID.ToString(),
            groupId = i.GroupID.ToString(),
            currentPermissions = i.CurrentPermissions,
            basePermissions = i.BasePermissions,
            everyonePermissions = i.EveryonePermissions,
            nextPermissions = i.NextPermissions,
            groupPermissions = i.GroupPermissions,
        }).ToArray(),
    };

    static Exception Unexpected(string method) => new InvalidOperationException("unexpected fixture input: " + method);
}

// Only service, viewer and land inputs are supplied. Unknown calls fail generation.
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

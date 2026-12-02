// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Security.Cryptography;
using System.Text.Json;
using OpenMetaverse;
using OpenSim.Data.SQLite;
using OpenSim.Framework;
using OpenSim.Region.Framework.Scenes;

namespace Ferroan.PersistOracle;

static class Program
{
    static readonly UUID Region = new UUID("00000000-0000-0000-0000-000000000074");
    static readonly UUID Owner = new UUID("00000000-0000-0000-0000-000000000210");
    static readonly UUID RootId = new UUID("00000000-0000-0000-0000-0000000000a1");
    static readonly UUID ChildId = new UUID("00000000-0000-0000-0000-0000000000a2");
    static readonly UUID ItemId = new UUID("00000000-0000-0000-0000-0000000000b1");
    static readonly UUID AssetId = new UUID("00000000-0000-0000-0000-0000000000b2");
    static readonly UUID ParcelId = new UUID("00000000-0000-0000-0000-0000000000c1");
    static readonly UUID RootTexture = new UUID("00000000-0000-0000-0000-0000000000d2");
    static readonly UUID ChildTexture = new UUID("00000000-0000-0000-0000-0000000000d3");
    static readonly UUID SoundId = new UUID("00000000-0000-0000-0000-0000000000d1");
    const int ClaimDate = 1700000000;

    static int Main(string[] args)
    {
        try
        {
            if (args.Length < 2)
            {
                Usage();
                return 2;
            }
            switch (args[0])
            {
                case "schema" when args.Length == 2:
                    Schema(args[1]);
                    return 0;
                case "write" when args.Length == 2:
                    Write(args[1]);
                    return 0;
                case "read" when args.Length == 2:
                    Console.WriteLine(Read(args[1]));
                    return 0;
                case "remove" when args.Length == 2:
                    Remove(args[1]);
                    return 0;
                case "edit" when args.Length == 3 && long.TryParse(args[2], out long ticks):
                    Edit(args[1], ticks);
                    return 0;
                default:
                    Usage();
                    return 2;
            }
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(error);
            return 1;
        }
    }

    static string Connection(string path) => "Data Source=" + Path.GetFullPath(path) + ";Version=3;";

    static SQLiteSimulationData Open(string path, bool create)
    {
        string full = Path.GetFullPath(path);
        bool exists = File.Exists(full);
        if (create && exists)
            throw new IOException("persist oracle needs a fresh database");
        if (!create && !exists)
            throw new IOException("persist oracle needs an existing database");
        string directory = Path.GetDirectoryName(full);
        if (!string.IsNullOrEmpty(directory))
            Directory.CreateDirectory(directory);
        var store = new SQLiteSimulationData();
        store.Initialise(Connection(full));
        return store;
    }

    static void Schema(string path)
    {
        Open(path, true);
    }

    static void Write(string path)
    {
        SQLiteSimulationData store = Open(path, true);
        SceneObjectGroup group = SeedGroup();
        store.StoreObject(group, Region);
        SceneObjectPart child = null;
        foreach (SceneObjectPart part in group.Parts)
        {
            if (part.UUID == ChildId)
                child = part;
        }
        if (child == null)
            throw new InvalidDataException("seeded linkset has no child");
        var inventory = (SceneObjectPartInventory)child.Inventory;
        store.StorePrimInventory(child.UUID, inventory.GetInventoryItems());
        store.StoreLandObject(SeedParcel());
        Console.WriteLine(SnapshotText(store));
    }

    static void Usage()
    {
        Console.Error.WriteLine("usage: PersistOracle schema|write|read|remove <database>");
        Console.Error.WriteLine("usage: PersistOracle edit <database> <ticks>");
    }

    static void Edit(string path, long ticks)
    {
        SQLiteSimulationData store = Open(path, false);
        List<SceneObjectGroup> groups = store.LoadObjects(Region);
        if (groups.Count != 1)
            throw new InvalidDataException("edit needs the one seeded linkset");
        SceneObjectGroup group = groups[0];
        int rootCrc = 0;
        int childCrc = 0;
        foreach (SceneObjectPart part in group.Parts)
        {
            if (part.UUID == RootId)
                rootCrc = part.PseudoCRC;
            if (part.UUID == ChildId)
                childCrc = part.PseudoCRC;
        }
        if (rootCrc != 7401 || childCrc != 7402)
            throw new InvalidDataException("live crc is not the seeded revision");
        int stamped = unchecked((int)ticks);
        group.RootPart.Name = "edited root";
        foreach (SceneObjectPart part in group.Parts)
            part.PseudoCRC = stamped;
        store.StoreObject(group, Region);
        foreach (SceneObjectPart part in group.Parts)
        {
            var inventory = (SceneObjectPartInventory)part.Inventory;
            store.StorePrimInventory(part.UUID, inventory.GetInventoryItems());
        }
    }

    static void Remove(string path)
    {
        SQLiteSimulationData store = Open(path, false);
        store.RemoveObject(RootId, Region);
        Console.WriteLine(SnapshotText(store));
    }

    static string Read(string path)
    {
        return SnapshotText(Open(path, false));
    }

    static string SnapshotText(SQLiteSimulationData store)
    {
        List<SceneObjectGroup> groups = store.LoadObjects(Region);
        List<LandData> land = store.LoadLandObjects(Region);
        return JsonSerializer.Serialize(Snapshot(groups, land));
    }

    static SceneObjectGroup SeedGroup()
    {
        PrimitiveBaseShape box = PrimitiveBaseShape.Default;
        box.Textures = new Primitive.TextureEntry(RootTexture);
        var root = new SceneObjectPart(Owner, box, new Vector3(128, 128, 25), Quaternion.Identity, Vector3.Zero)
        {
            UUID = RootId,
            Name = "linked root",
            Description = "parent",
            Text = "seeded linkset",
            CreationDate = ClaimDate,
            PseudoCRC = 7401,
            Color = 0xd04080ff,
            ClickAction = (byte)ClickAction.Sit,
            Material = (byte)Material.Glass,
            Friction = 0.7f,
            Density = 1001f,
            GravityModifier = 1.25f,
            Restitution = 0.25f,
        };
        var group = new SceneObjectGroup(root);
        PrimitiveBaseShape childShape = PrimitiveBaseShape.Default;
        childShape.Textures = new Primitive.TextureEntry(ChildTexture);
        childShape.SetScale(0.75f);
        var child = new SceneObjectPart(
            Owner, childShape, new Vector3(128, 128, 25), Quaternion.Identity, new Vector3(1, 2, 0.5f))
        {
            UUID = ChildId,
            Name = "linked child",
            Description = "child part",
            CreationDate = ClaimDate,
            PseudoCRC = 7402,
            PhysicsShapeType = 2,
            Sound = SoundId,
            SoundFlags = 1,
            SoundGain = 0.25f,
        };
        group.AddPart(child);
        var item = new TaskInventoryItem
        {
            ItemID = ItemId,
            AssetID = AssetId,
            Name = "child-note",
            Description = "from the child",
            InvType = (int)InventoryType.Notecard,
            Type = (int)AssetType.Notecard,
            OwnerID = Owner,
            CreatorID = Owner,
            CreationDate = ClaimDate,
        };
        child.Inventory.AddInventoryItem(item, false);
        return group;
    }

    static FixtureLand SeedParcel()
    {
        var data = new LandData
        {
            GlobalID = ParcelId,
            LocalID = 1,
            OwnerID = Owner,
            ClaimDate = ClaimDate,
            Area = 65536,
            Bitmap = Enumerable.Repeat((byte)0xFF, 512).ToArray(),
        };
        return new FixtureLand(data, Region);
    }

    static object Snapshot(List<SceneObjectGroup> groups, List<LandData> land)
    {
        var objects = new List<object>();
        foreach (SceneObjectGroup group in groups.OrderBy(item => item.UUID.ToString(), StringComparer.Ordinal))
        {
            var parts = new List<SceneObjectPart>();
            foreach (SceneObjectPart part in group.Parts)
                parts.Add(part);
            parts.Sort((left, right) =>
            {
                int link = left.LinkNum.CompareTo(right.LinkNum);
                return link != 0
                    ? link
                    : string.CompareOrdinal(left.UUID.ToString(), right.UUID.ToString());
            });
            var encoded = new List<object>();
            foreach (SceneObjectPart part in parts)
                encoded.Add(Part(part));
            objects.Add(new { uuid = group.UUID.ToString(), parts = encoded });
        }
        var parcels = new List<object>();
        int access = 0;
        foreach (LandData parcel in land.OrderBy(item => item.GlobalID.ToString(), StringComparer.Ordinal))
        {
            access += parcel.ParcelAccessList == null ? 0 : parcel.ParcelAccessList.Count;
            parcels.Add(new
            {
                uuid = parcel.GlobalID.ToString(),
                local_id = parcel.LocalID,
                name = parcel.Name,
                area = parcel.Area,
                owner = parcel.OwnerID.ToString(),
                flags = parcel.Flags,
                claim = parcel.ClaimDate,
                bitmap_sha256 = Sha(parcel.Bitmap),
                group_owned = parcel.IsGroupOwned,
                landing = parcel.LandingType,
                status = (int)parcel.Status,
                category = (int)parcel.Category,
            });
        }
        return new { region = Region.ToString(), objects, land = parcels, access };
    }

    static object Part(SceneObjectPart prim)
    {
        var items = new List<object>();
        var inventory = (SceneObjectPartInventory)prim.Inventory;
        List<TaskInventoryItem> stored = inventory.GetInventoryItems();
        stored.Sort((left, right) => string.CompareOrdinal(left.Name, right.Name));
        foreach (TaskInventoryItem item in stored)
        {
            items.Add(new
            {
                id = item.ItemID.ToString(),
                name = item.Name,
                asset = item.AssetID.ToString(),
                inv = item.InvType,
                type = item.Type,
                description = item.Description ?? "",
                owner = item.OwnerID.ToString(),
            });
        }
        byte[] texture = prim.Shape.TextureEntry ?? Array.Empty<byte>();
        byte[] extra = prim.Shape.ExtraParams ?? Array.Empty<byte>();
        return new
        {
            uuid = prim.UUID.ToString(),
            link = prim.LinkNum,
            name = prim.Name,
            text = prim.Text,
            description = prim.Description,
            flags = (uint)prim.Flags,
            volume = prim.VolumeDetectActive,
            creator = prim.CreatorIdentification,
            owner = prim.OwnerID.ToString(),
            pos = Bits(prim.GroupPosition),
            off = Bits(prim.OffsetPosition),
            rot = Bits(prim.RotationOffset),
            scale = Bits(prim.Shape.Scale),
            pcode = prim.Shape.PCode,
            path_curve = prim.Shape.PathCurve,
            profile_curve = prim.Shape.ProfileCurve,
            click = prim.ClickAction,
            material = prim.Material,
            shape_type = prim.PhysicsShapeType,
            density_bits = BitConverter.SingleToInt32Bits(prim.Density),
            friction_bits = BitConverter.SingleToInt32Bits(prim.Friction),
            gravity_bits = BitConverter.SingleToInt32Bits(prim.GravityModifier),
            bounce_bits = BitConverter.SingleToInt32Bits(prim.Restitution),
            sound = prim.Sound.ToString(),
            gain_bits = BitConverter.SingleToInt32Bits((float)prim.SoundGain),
            color = prim.Color,
            pseudo = prim.PseudoCRC,
            texture_sha256 = Sha(texture),
            extra_sha256 = Sha(extra),
            items,
        };
    }

    static int[] Bits(Vector3 value) => new[]
    {
        BitConverter.SingleToInt32Bits(value.X),
        BitConverter.SingleToInt32Bits(value.Y),
        BitConverter.SingleToInt32Bits(value.Z),
    };

    static int[] Bits(Quaternion value) => new[]
    {
        BitConverter.SingleToInt32Bits(value.X),
        BitConverter.SingleToInt32Bits(value.Y),
        BitConverter.SingleToInt32Bits(value.Z),
        BitConverter.SingleToInt32Bits(value.W),
    };

    static string Sha(byte[] data)
    {
        if (data == null)
            data = Array.Empty<byte>();
        return Convert.ToHexString(SHA256.HashData(data)).ToLowerInvariant();
    }
}

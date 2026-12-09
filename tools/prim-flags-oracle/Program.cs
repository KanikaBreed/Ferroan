// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Services.Interfaces;
using OpenSim.Region.Framework.Scenes;
using Mask = OpenSim.Framework.PermissionMask;

namespace Ferroan.PrimFlagsOracle;

/// <summary>
/// Observations of flag, extra-physics and permission edits at the pinned revision.
/// </summary>
public static class Program
{
    static readonly UUID Owner = new("00000000-0000-0000-0000-000000000210");
    static readonly UUID Stranger = new("00000000-0000-0000-0000-000000000211");
    const int Creation = 1700000000;
    static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    public static int Main(string[] args)
    {
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine("usage: PrimFlagsOracle generate|verify <fixtures/prim-flags> --revision <sha>");
            return 2;
        }
        if ((int)InventoryType.Landmark != 3)
            throw new InvalidOperationException("InventoryType.Landmark is not 3");
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        string revision = Revision(args);
        string directory = args[1];
        Directory.CreateDirectory(directory);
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
            Console.WriteLine($"prim-flags: {cases.Count} cases, digest {digest}");
            return 0;
        }
        string stored = File.ReadAllText(casesPath);
        string storedDigest = File.ReadAllText(digestPath).Trim();
        if (stored != text || storedDigest != digest)
        {
            Console.Error.WriteLine("prim-flags: fixture does not match this revision");
            return 1;
        }
        string storedRevision = File.Exists(Path.Combine(directory, "revision.txt"))
            ? File.ReadAllText(Path.Combine(directory, "revision.txt")).Trim()
            : "";
        if (storedRevision != revision)
        {
            Console.Error.WriteLine("prim-flags: revision.txt does not match");
            return 1;
        }
        Console.WriteLine($"prim-flags: {cases.Count} cases match");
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

    static JsonArray Observe()
    {
        var cases = new JsonArray();
        cases.Add(Flags("physics-on", false, false, false, true, false, false, null, true));
        cases.Add(Flags("physics-off", true, false, false, false, false, false, null, true));
        cases.Add(Flags("temporary-on", false, false, false, false, true, false, null, true));
        cases.Add(Flags("phantom-on", false, false, false, false, false, true, null, true));
        cases.Add(Flags("unchanged", false, false, false, false, false, false, null, true));
        cases.Add(Flags("phantom-keeps-volume", false, true, false, false, false, true, null, true));
        cases.Add(Flags("phantom-clears-volume", false, true, true, false, false, false, null, true));
        cases.Add(Flags("extra-columns", false, false, false, false, false, false,
            new ExtraPhysicsData
            {
                PhysShapeType = PhysShapeType.convex,
                Density = 2f,
                Friction = 0.5f,
                Bounce = 0.2f,
                GravitationModifier = 2f,
            }, false));
        cases.Add(Flags("extra-out-of-range", false, false, false, false, false, false,
            new ExtraPhysicsData
            {
                PhysShapeType = PhysShapeType.prim,
                Density = 0f,
                Friction = 256f,
                Bounce = 1.5f,
                GravitationModifier = 29f,
            }, false));
        cases.Add(Flags("shape-invalid-is-flags", false, false, false, true, false, false,
            new ExtraPhysicsData { PhysShapeType = PhysShapeType.invalid }, true));
        cases.Add(RootNone());
        cases.Add(MeshRoot());
        cases.Add(ChildExtra());
        cases.Add(AttachedExtra("shape-only-attached", PhysShapeType.convex, null, null));
        cases.Add(AttachedExtra("density-friction-attached", PhysShapeType.prim, 2f, 0.5f));
        cases.Add(LinksetPhysics());
        cases.Add(Permissions("next-owner-modify", 16, 1, (uint)Mask.Modify, false, null, true));
        cases.Add(ClearCopy());
        cases.Add(Permissions("everyone-export-cleared", 8, 1, (uint)Mask.Export, false, null, false));
        cases.Add(ExportSticks());
        cases.Add(ExportForcesNext());
        cases.Add(Permissions("denied-stranger", 2, 0, (uint)Mask.Copy, true, null, true));
        cases.Add(Permissions("base-without-god", 1, 0, (uint)Mask.Export, false, null, false));
        cases.Add(GodBase());
        cases.Add(TighterChild());
        cases.Add(InventoryFold());
        cases.Add(AfterTransfer());
        cases.Add(Adjust("adjust-child-masks-change", false));
        cases.Add(Adjust("adjust-child-masks-stay", true));
        return cases;
    }

    static JsonObject Flags(
        string name, bool startPhysics, bool startVolume, bool startPhantom,
        bool physics, bool temporary, bool phantom, ExtraPhysicsData? extra, bool cache)
    {
        var (group, parts) = GroupOf(1);
        Prepare(parts[0], startPhysics, startPhantom, startVolume, 0);
        return FinishFlags(name, group, parts, parts[0].LocalId, physics, temporary, phantom, extra, cache, null);
    }

    static JsonObject RootNone()
    {
        var (group, parts) = GroupOf(1);
        Prepare(parts[0], false, false, false, 0);
        parts[0].PhysicsShapeType = (byte)PhysShapeType.convex;
        var extra = new ExtraPhysicsData
        {
            PhysShapeType = PhysShapeType.none,
            Density = parts[0].Density,
            Friction = parts[0].Friction,
            Bounce = parts[0].Restitution,
            GravitationModifier = parts[0].GravityModifier,
        };
        return FinishFlags("root-none-becomes-prim", group, parts, parts[0].LocalId, false, false, false, extra, false, null);
    }

    static JsonObject MeshRoot()
    {
        var (group, parts) = GroupOf(1);
        Prepare(parts[0], false, false, false, (byte)SculptType.Mesh);
        var extra = new ExtraPhysicsData
        {
            PhysShapeType = PhysShapeType.none,
            Density = parts[0].Density,
            Friction = parts[0].Friction,
            Bounce = parts[0].Restitution,
            GravitationModifier = parts[0].GravityModifier,
        };
        return FinishFlags("mesh-root-none-becomes-convex", group, parts, parts[0].LocalId, false, false, false, extra, false, null);
    }

    static JsonObject AttachedExtra(string name, PhysShapeType shape, float? density, float? friction)
    {
        var (scene, _) = ModuleScene();
        var (group, parts) = GroupOf(1);
        Prepare(parts[0], false, false, false, 0);
        Attach(group, scene);
        var extra = new ExtraPhysicsData
        {
            PhysShapeType = shape,
            Density = density ?? parts[0].Density,
            Friction = friction ?? parts[0].Friction,
            Bounce = parts[0].Restitution,
            GravitationModifier = parts[0].GravityModifier,
        };
        return FinishFlags(name, group, parts, parts[0].LocalId, false, false, false, extra, false, null);
    }

    static JsonObject ChildExtra()
    {
        var (group, parts) = GroupOf(2);
        Prepare(parts[0], false, false, false, 0);
        Prepare(parts[1], false, false, false, 0);
        var extra = new ExtraPhysicsData
        {
            PhysShapeType = PhysShapeType.none,
            Density = 3f,
            Friction = parts[1].Friction,
            Bounce = parts[1].Restitution,
            GravitationModifier = parts[1].GravityModifier,
        };
        return FinishFlags("child-extra-only", group, parts, parts[1].LocalId, false, false, false, extra, false, null);
    }

    static JsonObject LinksetPhysics()
    {
        var (group, parts) = GroupOf(2);
        Prepare(parts[0], false, false, false, 0);
        Prepare(parts[1], false, false, false, 0);
        return FinishFlags("linkset-physics", group, parts, parts[0].LocalId, true, false, false, null, true, null);
    }

    static JsonObject FinishFlags(
        string name, SceneObjectGroup group, List<SceneObjectPart> parts, uint localId,
        bool physics, bool temporary, bool phantom, ExtraPhysicsData? extra, bool cache, Scene scene)
    {
        JsonArray before = Snap(parts);
        bool attached = group.Scene != null;
        int[] crcBefore = parts.ConvertAll(part => part.PseudoCRC).ToArray();
        ApplyFlags(group, parts, localId, physics, temporary, phantom, extra);
        int[] crcAfter = parts.ConvertAll(part => part.PseudoCRC).ToArray();
        JsonArray after = Snap(parts);
        var edit = new JsonObject
        {
            ["kind"] = "flags",
            ["local_id"] = localId,
            ["physics"] = physics,
            ["temporary"] = temporary,
            ["phantom"] = phantom,
        };
        if (extra is ExtraPhysicsData data)
        {
            edit["extra"] = new JsonObject
            {
                ["shape_type"] = (byte)data.PhysShapeType,
                ["density_bits"] = Bits(data.Density),
                ["friction_bits"] = Bits(data.Friction),
                ["restitution_bits"] = Bits(data.Bounce),
                ["gravity_bits"] = Bits(data.GravitationModifier),
            };
        }
        else
            edit["extra"] = JsonNode.Parse("null");
        bool? seen = null;
        if (cache)
        {
            Backup(group);
            seen = group.IsViewerCachable;
        }
        uint? ownerFlags = null;
        uint? strangerFlags = null;
        if (scene is not null)
            (ownerFlags, strangerFlags) = Visible(scene, parts[0]);
        JsonObject row = Row(name, before, after, edit, seen, ownerFlags, strangerFlags);
        NoteCrc(row, crcBefore, crcAfter, attached);
        return row;
    }

    static void ApplyFlags(
        SceneObjectGroup group, List<SceneObjectPart> parts, uint localId,
        bool physics, bool temporary, bool phantom, ExtraPhysicsData? extra)
    {
        bool invalid = extra is null || extra.Value.PhysShapeType == PhysShapeType.invalid;
        if (invalid)
        {
            bool volume = phantom && group.RootPart.VolumeDetectActive;
            bool building = parts.Count > 1;
            foreach (SceneObjectPart part in parts)
                part.UpdatePrimFlags(physics, temporary, phantom, volume, building);
            return;
        }
        SceneObjectPart addressed = parts.Find(part => part.LocalId == localId);
        addressed.UpdateExtraPhysics(extra.Value);
    }

    static JsonObject Permissions(
        string name, byte field, byte set, uint mask, bool stranger,
        Action<List<SceneObjectPart>> prepare, bool recordFlags)
    {
        var (scene, _) = ModuleScene();
        var (group, parts) = GroupOf(1);
        Prepare(parts[0], false, false, false, 0);
        prepare?.Invoke(parts);
        Attach(group, scene);
        UUID agent = stranger ? Stranger : Owner;
        return FinishPermissions(name, scene, group, parts, field, set, mask, agent, recordFlags);
    }

    static JsonObject ClearCopy()
    {
        return Permissions("next-owner-clear-copy", 16, 0, (uint)Mask.Copy, false,
            parts => parts[0].NextOwnerMask = (uint)(Mask.Copy | Mask.Modify), false);
    }

    static JsonObject ExportSticks()
    {
        return Permissions("everyone-export-sticks", 8, 1, (uint)Mask.Export, false,
            parts => parts[0].NextOwnerMask = (uint)Mask.All, false);
    }

    static JsonObject ExportForcesNext()
    {
        return Permissions("everyone-export-forces-next-all", 16, 1, (uint)Mask.Export, false,
            parts => parts[0].EveryoneMask = (uint)Mask.Export, false);
    }

    static JsonObject GodBase()
    {
        var scene = GodScene();
        var (group, parts) = GroupOf(1);
        Prepare(parts[0], false, false, false, 0);
        AddItem(parts[0], "note", (int)InventoryType.Notecard, (uint)(Mask.All | Mask.Export),
            (uint)(Mask.All | Mask.Export));
        Attach(group, scene);
        return FinishPermissions("god-base", scene, group, parts, 1, 0, (uint)Mask.Export, Owner, false);
    }

    static JsonObject TighterChild()
    {
        var (scene, _) = ModuleScene();
        var (group, parts) = GroupOf(2);
        Prepare(parts[0], false, false, false, 0);
        Prepare(parts[1], false, false, false, 0);
        parts[1].BaseMask = (uint)Mask.All;
        Attach(group, scene);
        return FinishPermissions("child-tighter-base", scene, group, parts, 4, 1, 0, Owner, false);
    }

    /// <summary>
    /// `SceneObjectGroup.AdjustChildPrimPermissions(false)` (`SceneObjectGroup.cs`
    /// 5478–5503), the edit `DeRezObjects` runs on every admitted take candidate
    /// (`Scene.Inventory.cs` 2924). The root always steps once
    /// (`RootPart.ScheduleFullUpdate`); the child steps only when one of the
    /// four masks `ClonePermissions` (`SceneObjectPart.cs` 4883–4900) writes
    /// changes (`SendFullUpdateToAllClients`). `childAlreadyCloned` pre-sets the
    /// child's masks to what the clone writes, so the two cases tell a child
    /// that schedules on a mask change apart from one that always or never
    /// schedules.
    /// </summary>
    static JsonObject Adjust(string name, bool childAlreadyCloned)
    {
        var (scene, _) = ModuleScene();
        var (group, parts) = GroupOf(2);
        Prepare(parts[0], false, false, false, 0);
        Prepare(parts[1], false, false, false, 0);
        parts[0].BaseMask = (uint)(Mask.All | Mask.Export);
        parts[0].OwnerMask = (uint)(Mask.All | Mask.Export);
        parts[0].NextOwnerMask = (uint)(Mask.Copy | Mask.Transfer | Mask.Move);
        parts[0].EveryoneMask = (uint)(Mask.Copy | Mask.Export);
        parts[0].GroupMask = (uint)Mask.Modify;
        // The child's base lacks Export, so the clone drops that bit from the
        // root's masks wherever it lands.
        parts[1].BaseMask = (uint)Mask.All;
        if (childAlreadyCloned)
        {
            parts[1].OwnerMask = parts[0].OwnerMask & parts[1].BaseMask;
            parts[1].GroupMask = parts[0].GroupMask & parts[1].BaseMask;
            parts[1].EveryoneMask = parts[0].EveryoneMask & parts[1].BaseMask;
            parts[1].NextOwnerMask = parts[0].NextOwnerMask & parts[1].BaseMask;
        }
        else
        {
            parts[1].OwnerMask = 0;
            parts[1].GroupMask = 0;
            parts[1].EveryoneMask = 0;
            parts[1].NextOwnerMask = 0;
        }
        Attach(group, scene);
        JsonArray before = Snap(parts);
        bool attached = group.Scene != null;
        int[] crcBefore = parts.ConvertAll(part => part.PseudoCRC).ToArray();
        group.AdjustChildPrimPermissions(false);
        int[] crcAfter = parts.ConvertAll(part => part.PseudoCRC).ToArray();
        JsonArray after = Snap(parts);
        var edit = new JsonObject
        {
            ["kind"] = "adjust",
            ["local_id"] = parts[0].LocalId,
        };
        JsonObject row = Row(name, before, after, edit, null, null, null);
        NoteCrc(row, crcBefore, crcAfter, attached);
        return row;
    }

    static JsonObject AfterTransfer()
    {
        var (scene, _) = ModuleScene();
        var (group, parts) = GroupOf(2);
        Prepare(parts[0], false, false, false, 0);
        Prepare(parts[1], false, false, false, 0);
        parts[0].BaseMask = (uint)(Mask.All | Mask.Export);
        parts[0].OwnerMask = (uint)(Mask.All | Mask.Export);
        parts[0].NextOwnerMask = (uint)(Mask.Copy | Mask.Transfer | Mask.Move);
        parts[0].EveryoneMask = (uint)(Mask.Copy | Mask.Export);
        parts[0].GroupMask = (uint)Mask.Modify;
        parts[1].BaseMask = (uint)Mask.All;
        parts[1].OwnerMask = (uint)(Mask.Modify | Mask.Copy | Mask.Transfer | Mask.Move);
        parts[1].NextOwnerMask = (uint)(Mask.Transfer | Mask.Move);
        parts[1].EveryoneMask = (uint)Mask.Copy;
        parts[1].GroupMask = (uint)Mask.Copy;
        parts[0].Inventory.AddInventoryItem(new TaskInventoryItem
        {
            Name = "note",
            ItemID = UUID.Random(),
            InvType = (int)InventoryType.Notecard,
            Type = (int)AssetType.Notecard,
            CurrentPermissions = (uint)(Mask.All | Mask.Export),
            BasePermissions = (uint)(Mask.All | Mask.Export),
            NextPermissions = (uint)(Mask.Move | Mask.Transfer),
            EveryonePermissions = (uint)Mask.Copy,
            GroupPermissions = (uint)Mask.Modify,
            OwnerID = parts[0].OwnerID,
        }, false);
        Attach(group, scene);
        JsonArray before = Snap(parts);
        group.ApplyNextOwnerPermissions();
        JsonArray after = Snap(parts);
        var edit = new JsonObject
        {
            ["kind"] = "transfer",
            ["local_id"] = parts[0].LocalId,
        };
        var (ownerFlags, strangerFlags) = Visible(scene, parts[0]);
        return Row("next-owner-transfer", before, after, edit, null, ownerFlags, strangerFlags);
    }

    static JsonObject InventoryFold()
    {
        var (scene, _) = ModuleScene();
        var (group, parts) = GroupOf(1);
        Prepare(parts[0], false, false, false, 0);
        uint narrowed = (uint)Mask.AllEffective & ~(uint)Mask.Copy;
        AddItem(parts[0], "note", (int)InventoryType.Notecard, narrowed, (uint)Mask.AllEffective);
        AddItem(parts[0], "landmark", (int)InventoryType.Landmark, 0, 0);
        return FinishFlags("inventory-fold-skips-landmark", group, parts, parts[0].LocalId, false, false, false, null, false, scene);
    }

    static JsonObject FinishPermissions(
        string name, Scene scene, SceneObjectGroup group, List<SceneObjectPart> parts,
        byte field, byte set, uint mask, UUID agent, bool recordFlags)
    {
        JsonArray before = Snap(parts);
        bool attached = group.Scene != null;
        int[] crcBefore = parts.ConvertAll(part => part.PseudoCRC).ToArray();
        bool god = scene.Permissions.IsGod(agent);
        bool canChange = god || agent == group.OwnerID || scene.Permissions.CanEditObjectPermissions(group, agent);
        group.UpdatePermissions(agent, field, parts[0].LocalId, mask, set);
        int[] crcAfter = parts.ConvertAll(part => part.PseudoCRC).ToArray();
        JsonArray after = Snap(parts);
        var edit = new JsonObject
        {
            ["kind"] = "permissions",
            ["local_id"] = parts[0].LocalId,
            ["field"] = field,
            ["set"] = set,
            ["mask"] = mask,
            ["god"] = god,
            ["can_change"] = canChange,
        };
        uint? ownerFlags = null;
        uint? strangerFlags = null;
        if (recordFlags)
            (ownerFlags, strangerFlags) = Visible(scene, parts[0]);
        JsonObject row = Row(name, before, after, edit, null, ownerFlags, strangerFlags);
        NoteCrc(row, crcBefore, crcAfter, attached);
        return row;
    }

    /// The edit's own `PseudoCRC` steps. Later viewer-flag generation can
    /// schedule another update and is not part of this delta.
    static void NoteCrc(JsonObject row, int[] before, int[] after, bool attached)
    {
        if (!attached)
            return;
        var delta = new JsonArray();
        bool broadcast = false;
        for (int i = 0; i < before.Length; i++)
        {
            int step = after[i] - before[i];
            delta.Add(step);
            if (step != 0)
                broadcast = true;
        }
        row["crc_delta"] = delta;
        row["broadcast"] = broadcast;
    }

    static (uint, uint) Visible(Scene scene, SceneObjectPart part)
    {
        part.ParentGroup.InvalidateEffectivePerms();
        ScenePresence owner = Presence(scene, Owner);
        ScenePresence stranger = Presence(scene, Stranger);
        return (scene.Permissions.GenerateClientFlags(part, owner), scene.Permissions.GenerateClientFlags(part, stranger));
    }

    static JsonObject Row(
        string name, JsonArray before, JsonArray after, JsonObject edit, bool? cache, uint? ownerFlags, uint? strangerFlags)
    {
        var row = new JsonObject
        {
            ["name"] = name,
            ["before"] = before,
            ["after"] = after,
            ["edit"] = edit,
            ["stored"] = before.ToJsonString() != after.ToJsonString(),
        };
        if (cache is bool value)
            row["viewer_cachable"] = value;
        if (ownerFlags is uint flags)
        {
            row["owner_flags"] = flags;
            row["stranger_flags"] = strangerFlags ?? 0;
        }
        return row;
    }

    static (SceneObjectGroup, List<SceneObjectPart>) GroupOf(int count)
    {
        var group = new SceneObjectGroup(Owner, new Vector3(128, 128, 22), PrimitiveBaseShape.CreateBox());
        var parts = new List<SceneObjectPart> { group.RootPart };
        group.RootPart.LocalId = 10;
        for (int i = 1; i < count; i++)
        {
            var child = new SceneObjectPart(Owner, PrimitiveBaseShape.CreateBox(), new Vector3(128, 128, 22),
                Quaternion.Identity, Vector3.UnitX);
            child.LocalId = (uint)(10 + i);
            group.AddPart(child);
            parts.Add(child);
        }
        return (group, parts);
    }

    static void Prepare(SceneObjectPart part, bool physics, bool phantom, bool volume, byte sculpt)
    {
        part.CreationDate = Creation;
        PrimFlags flags = PrimFlags.None;
        if (physics)
            flags |= PrimFlags.Physics;
        if (phantom)
            flags |= PrimFlags.Phantom;
        part.Flags = flags;
        part.VolumeDetectActive = volume;
        if (sculpt != 0)
        {
            part.Shape.SculptEntry = true;
            part.Shape.SculptType = sculpt;
        }
    }

    static void AddItem(SceneObjectPart part, string name, int invType, uint current, uint baseMask)
    {
        part.Inventory.AddInventoryItem(new TaskInventoryItem
        {
            Name = name,
            ItemID = UUID.Random(),
            InvType = invType,
            Type = (int)AssetType.Notecard,
            CurrentPermissions = current,
            BasePermissions = baseMask,
            NextPermissions = (uint)(Mask.Move | Mask.Transfer),
            EveryonePermissions = 0,
            GroupPermissions = 0,
            OwnerID = part.OwnerID,
        }, false);
    }

    static JsonArray Snap(List<SceneObjectPart> parts)
    {
        var rows = new JsonArray();
        foreach (SceneObjectPart part in parts)
            rows.Add(SnapPart(part));
        return rows;
    }

    static JsonObject SnapPart(SceneObjectPart part)
    {
        var items = new JsonArray();
        foreach (TaskInventoryItem item in part.Inventory.GetInventoryItems().OrderBy(item => item.Name, StringComparer.Ordinal))
        {
            items.Add(new JsonObject
            {
                ["inv_type"] = item.InvType,
                ["current"] = item.CurrentPermissions,
                ["base"] = item.BasePermissions,
                ["next"] = item.NextPermissions,
                ["everyone"] = item.EveryonePermissions,
                ["group"] = item.GroupPermissions,
            });
        }
        return new JsonObject
        {
            ["local_id"] = part.LocalId,
            ["flags"] = (uint)part.Flags,
            ["volume_detect"] = part.VolumeDetectActive,
            ["physics_shape_type"] = part.PhysicsShapeType,
            ["density_bits"] = Bits(part.Density),
            ["friction_bits"] = Bits(part.Friction),
            ["restitution_bits"] = Bits(part.Restitution),
            ["gravity_bits"] = Bits(part.GravityModifier),
            ["base_mask"] = part.BaseMask,
            ["owner_mask"] = part.OwnerMask,
            ["group_mask"] = part.GroupMask,
            ["everyone_mask"] = part.EveryoneMask,
            ["next_owner_mask"] = part.NextOwnerMask,
            ["creation_date"] = part.CreationDate,
            ["sculpt_type"] = part.Shape.SculptType,
            ["items"] = items,
        };
    }

    static uint Bits(float value) => unchecked((uint)BitConverter.SingleToInt32Bits(value));

    static void Backup(SceneObjectGroup group)
    {
        typeof(SceneObjectGroup).GetProperty("Backup").GetSetMethod(true).Invoke(group, [true]);
    }

    static void Attach(SceneObjectGroup group, Scene scene)
    {
        typeof(EntityBase).GetField("m_scene", BindingFlags.Instance | BindingFlags.NonPublic).SetValue(group, scene);
    }

    static (FixtureScene, DefaultPermissionsModule) ModuleScene()
    {
        var config = new IniConfigSource();
        var startup = config.AddConfig("Startup");
        startup.Set("permissionmodules", "DefaultPermissionsModule");
        startup.Set("serverside_object_permissions", "true");
        var scene = new FixtureScene(new RegionInfo { RegionName = "Fixture" }, config);
        scene.RegisterModuleInterface<IUserAccountService>(InputProxy.For<IUserAccountService>((method, _) =>
            method == "GetUserAccount" ? null : throw new InvalidOperationException("unexpected account input: " + method)));
        var module = new DefaultPermissionsModule();
        module.Initialise(config);
        module.AddRegion(scene);
        return (scene, module);
    }

    static FixtureScene GodScene()
    {
        var config = new IniConfigSource();
        config.AddConfig("Startup");
        return new FixtureScene(new RegionInfo { RegionName = "Fixture" }, config);
    }

    static ScenePresence Presence(Scene scene, UUID agent)
    {
        ScenePresence presence = null;
        var client = InputProxy.For<IClientAPI>((method, args) => method switch
        {
            "get_AgentId" => agent,
            "get_SceneAgent" => presence,
            "get_FirstName" => "Fixture",
            "get_LastName" => "User",
            "get_StartPos" => new Vector3(128, 128, 22),
            "get_StartFar" => 128f,
            "RefreshGroupMembership" => null,
            "IsGroupMember" => false,
            "GetGroupPowers" => 0ul,
            _ when method.StartsWith("add_", StringComparison.Ordinal) => null,
            _ when method.StartsWith("set_", StringComparison.Ordinal) => null,
            _ => throw new InvalidOperationException("unexpected fixture input: " + method),
        });
        var add = typeof(SceneGraph).GetMethod("CreateAndAddChildScenePresence", BindingFlags.Instance | BindingFlags.NonPublic);
        presence = (ScenePresence)add.Invoke(scene.SceneGraph, [client, new AvatarAppearance(), PresenceType.User]);
        return presence;
    }

    sealed class FixtureScene(RegionInfo info, IConfigSource config) : Scene(info)
    {
        protected override IConfigSource GetConfig() => config;
    }
}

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

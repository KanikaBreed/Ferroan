// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q71 (P2.8c): link, unlink and duplicate observations from the pinned scene
// graph. The row names these C# sites; every case here drives the pin's own
// public entry points on a real scene with two real client circuits, then
// records the group and part state and what each client was queued.
//
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (3655-3745: DelinkObjects, LinkObjects, the duplicate tail)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//     (226 m_linksetCapacity, 3876 DuplicateObject)
//   Source/OpenSim.Region.Framework/Scenes/SceneGraph.cs
//     (1940 LinkObjects, 2023 DelinkObjects, 2188 DuplicateObject)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (3398 Copy, 4007 Update, 4047-4124 the group schedules, 4257 LinkToGroup,
//      4277 LinkPartsToGroup with the capacity gate at 4290, 4554 DelinkFromGroup)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (2083 ClearUpdateSchedule, 2747/2760 the world transforms, 3398-3437 the
//      part schedules with the client-count gate)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Permissions.cs
//     (251 CanRezObject, 426 CanDuplicateObject, 1049 CanLinkObject,
//      1063 CanDelinkObject)
//   Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs
//     (142 Initialise, 933 GetObjectPermissions, 1237 CanDuplicateObject,
//      1789 CanRezObject, 2235 CanLinkObject, 2250 CanDelinkObject)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (3186 SendAlertMessage, 6202 SendObjectPropertiesReply, 12895 OutPacket)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//
// The row cites Scene.DuplicateObject at 3778; at this pin it is at 3876.
//
// What the recording holds, per case:
//   before  every pre-existing part's crc, update word and flags, so the
//           fixture says what the operation changed.
//   scene   every group in the region after the operation, in link order, with
//           each part's identity, ownership, sale, relative and world
//           transforms, numbering, crc, word, flags, rezzed date and
//           linkset data.
//   wire    what each of the two clients was left holding after one pump of
//           the scene's update path: the queued entity updates (local id and
//           flags), the queued object-properties replies, and the packets the
//           OutPacket path recorded (alerts with their text, kills with their
//           local ids).
//   threw   the exception type and message when the pin throws.
//
// The pump is deterministic here because nothing runs in the background:
// ClientStackHelpers.AddUdpServer never calls Start(), so the outbound packet
// handler thread does not exist, and SceneHelpers.SetupScene never starts the
// scene heartbeat. SceneObjectGroup.Update() is therefore called by hand, once
// per group, after the state is recorded (the pump clears the update words).

using System.Net;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;
using Mask = OpenSim.Framework.PermissionMask;

namespace Ferroan.LinkOracle;

/// <summary>
/// Observations of Scene.LinkObjects, Scene.DelinkObjects and
/// Scene.DuplicateObject at the pinned revision.
/// </summary>
public static class Program
{
    static readonly UUID RegionId = new("71000000-0000-4000-8000-000000000002");
    static readonly UUID OwnerId = new("71000000-0000-4000-8000-0000000000aa");
    static readonly UUID OwnerSession = new("71000000-0000-4000-8000-0000000000bb");
    static readonly UUID StrangerId = new("71000000-0000-4000-8000-0000000000ca");
    static readonly UUID StrangerSession = new("71000000-0000-4000-8000-0000000000cb");

    /// <summary>The group a deeded fixture part belongs to and is owned by.</summary>
    static readonly UUID DeedId = new("71000000-0000-4000-8000-0000000000d1");

    /// <summary>A third agent and a group it owns, for the foreign-owner link case.</summary>
    static readonly UUID ThirdId = new("71000000-0000-4000-8000-0000000000da");
    static readonly UUID GroupG = new("71000000-0000-4000-8000-0000000000e1");

    /// <summary>Fixture ownership dates every part starts with.</summary>
    static readonly UUID FixtureLastOwner = new("71000000-0000-4000-8000-000000000011");
    static readonly UUID FixtureRezzer = new("71000000-0000-4000-8000-000000000022");
    static readonly DateTime FixtureRezzed = new(2024, 1, 2, 3, 4, 5, DateTimeKind.Utc);
    const int FixtureCreationDate = 1700000000;

    /// <summary>
    /// The local-id counter before the first admitted part. Scene.cs 870 takes
    /// it from Random.Shared; the fixture records the ids it produces.
    /// </summary>
    const int LocalIdBase = 740_000;

    const uint AllAndExport = (uint)Mask.AllAndExport;
    const uint MoveTransfer = (uint)(Mask.Move | Mask.Transfer);
    const uint MoveModify = (uint)(Mask.Move | Mask.Modify);

    /// <summary>
    /// One extra-params entry: the count byte, MeshFlagsEP (0x70), the five
    /// skipped bytes, then the four flag bytes. ReadInExtraParamsBytes parses
    /// this into MeshFlagEntry with _meshFlags 1.
    /// </summary>
    static readonly byte[] MeshExtra = { 1, 0x70, 0, 4, 0, 0, 0, 1, 0, 0, 0 };

    static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    public static int Main(string[] args)
    {
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine("usage: LinkOracle generate|verify <fixtures/link> --revision <sha>");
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
            Console.WriteLine($"link: {cases.Count} cases, digest {digest}");
            return 0;
        }
        string stored = File.ReadAllText(casesPath);
        string storedDigest = File.ReadAllText(digestPath).Trim();
        if (stored != text || storedDigest != digest)
        {
            Console.Error.WriteLine("link: fixture does not match this revision");
            return 1;
        }
        string storedRevision = File.Exists(Path.Combine(directory, "revision.txt"))
            ? File.ReadAllText(Path.Combine(directory, "revision.txt")).Trim()
            : "";
        if (storedRevision != revision)
        {
            Console.Error.WriteLine("link: revision.txt does not match");
            return 1;
        }
        Console.WriteLine($"link: {cases.Count} cases match");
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
        var z90 = new Quaternion(0f, 0f, (float)Math.Sin(Math.PI / 4), (float)Math.Cos(Math.PI / 4));

        // ---- link ----------------------------------------------------------

        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132))),
            Op("link-two-solos", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132), P("b-child", 138))),
            Op("link-into-existing-linkset", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-child", 126)),
                         G("b", P("b-root", 132), P("b-child", 138))),
            Op("link-two-linksets", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120, rot: z90)), G("b", P("b-root", 132))),
            Op("link-rotated-parent", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        // A deeded parent: the linking agent never holds Modify on a group it
        // does not own (the effective-everyone perms drop Modify), so the gate
        // refuses before the graph sees the request.
        cases.Add(Case(W(G("a", P("a-root", 120, owner: "deed")), G("b", P("b-root", 132))),
            Op("link-deeded-parent-no-permission", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        // The deeded group itself as the agent holds Modify on its own roots,
        // so the gate passes and SceneGraph.LinkObjects' deeded check
        // (OwnerID == GroupID) is the refuser: it returns before Monitor.Enter,
        // so nothing is scheduled at all.
        cases.Add(Case(W(G("a", P("a-root", 120, owner: "deed")), G("b", P("b-root", 132, owner: "deed"))),
            Op("link-deeded-parent-return", "link", ("agent", S("deed")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        // A child owned by a third agent whose group grants the linking agent
        // the object-manipulate power passes the gate; the merge loop skips it
        // on the owner mismatch, but the collection already cleared the sale
        // and the finally block still schedules the parent.
        var foreignChild = P("b-root", 132, owner: "third", sale: 2, price: 500);
        foreignChild.Group = GroupG;
        foreignChild.GroupMask = AllAndExport;
        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", foreignChild)),
            Op("link-foreign-owner-child-skipped", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132, owner: "stranger")),
                         G("c", P("c-root", 144))),
            Op("link-two-owners", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root", "c-root")))));

        var lockedChild = P("b-root", 132);
        lockedChild.OwnerMask = MoveTransfer;
        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", lockedChild)),
            Op("link-no-permission-child", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132))),
            Op("link-missing-child", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Arr(S("b-root"), D(999999))))));

        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132, sale: 2, price: 777))),
            Op("link-sale-reset", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("link-self", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("a-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132))),
            Op("link-duplicate-child", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root", "b-root")))));

        var capacity = W(G("a", P("a-root", 120), P("a-child", 126)),
                         G("b", P("b-root", 132, sale: 2, price: 300), P("b-child", 138)));
        capacity.LinksetCapacity = 3;
        cases.Add(Case(capacity,
            Op("link-capacity", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132), P("b-child", 138))),
            Op("link-absorbs-whole-linkset", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-child")))));

        var noteData = new LinksetData();
        noteData.AddOrUpdateLinksetDataKey("note", "hello", string.Empty);
        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132, linksetData: noteData))),
            Op("link-merges-linkset-data", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120, mesh: true, anim: true)),
                         G("b", P("b-root", 132, mesh: true))),
            Op("link-mesh-anim-word", "link", ("agent", S("owner")), ("parent", S("a-root")),
                ("children", Names("b-root")))));

        // ---- delink --------------------------------------------------------

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-first", 126), P("a-second", 132))),
            Op("delink-child", "delink", ("agent", S("owner")), ("locals", Names("a-second")))));

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-first", 126), P("a-second", 132))),
            Op("delink-first-child", "delink", ("agent", S("owner")), ("locals", Names("a-first")))));

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-first", 126), P("a-second", 132))),
            Op("delink-root-remainder-relinks", "delink", ("agent", S("owner")),
                ("locals", Names("a-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-first", 126))),
            Op("delink-root-single-remainder", "delink", ("agent", S("owner")),
                ("locals", Names("a-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-first", 126))),
            Op("delink-both-parts-one-call", "delink", ("agent", S("owner")),
                ("locals", Names("a-root", "a-first")))));

        cases.Add(Case(W(G("s", P("s-root", 120))),
            Op("delink-solo", "delink", ("agent", S("owner")), ("locals", Names("s-root")))));

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-first", 126), P("a-second", 132))),
            Op("delink-no-permission", "delink", ("agent", S("stranger")),
                ("locals", Names("a-second")))));

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-second", 126)),
                         G("b", P("b-root", 132), P("b-second", 138))),
            Op("delink-two-groups", "delink", ("agent", S("owner")),
                ("locals", Names("a-second", "b-second")))));

        // ---- duplicate -----------------------------------------------------

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("duplicate-own-solo", "duplicate", ("agent", S("owner")), ("local", S("a-root")),
                ("offset", Arr(D(3), D(0), D(0))), ("flags", D(0)), ("group", S("zero")))));

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-first", 126), P("a-second", 132))),
            Op("duplicate-linkset", "duplicate", ("agent", S("owner")), ("local", S("a-root")),
                ("offset", Arr(D(0), D(0), D(6))), ("flags", D(0)), ("group", S("zero")))));

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("duplicate-create-selected", "duplicate", ("agent", S("owner")), ("local", S("a-root")),
                ("offset", Arr(D(3), D(0), D(0))), ("flags", D((uint)PrimFlags.CreateSelected)),
                ("group", S("zero")))));

        var copyable = P("a-root", 120);
        copyable.EveryoneMask = AllAndExport;
        var rezLand = W(G("a", copyable));
        rezLand.LandCreateObjects = true;
        cases.Add(Case(rezLand,
            Op("duplicate-stranger-create-objects", "duplicate", ("agent", S("stranger")),
                ("local", S("a-root")), ("offset", Arr(D(3), D(0), D(0))), ("flags", D(0)),
                ("group", S("zero")))));

        var noRezLand = W(G("a", copyable));
        cases.Add(Case(noRezLand,
            Op("duplicate-stranger-no-rez", "duplicate", ("agent", S("stranger")),
                ("local", S("a-root")), ("offset", Arr(D(3), D(0), D(0))), ("flags", D(0)),
                ("group", S("zero")))));

        var noCopy = P("a-root", 120);
        noCopy.OwnerMask = MoveTransfer;
        cases.Add(Case(W(G("a", noCopy)),
            Op("duplicate-no-copy", "duplicate", ("agent", S("owner")), ("local", S("a-root")),
                ("offset", Arr(D(3), D(0), D(0))), ("flags", D(0)), ("group", S("zero")))));

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("duplicate-missing-prim", "duplicate", ("agent", S("owner")), ("local", D(999999)),
                ("offset", Arr(D(3), D(0), D(0))), ("flags", D(0)), ("group", S("zero")))));

        return cases;
    }

    // ------------------------------------------------------------ case shell

    /// <summary>
    /// One case: a fresh world from the setup, the operation from the input,
    /// and the recording around it. The world description comes first: the
    /// setup's LinksetData is the live part's store (World.Add shares the
    /// object), and the link merge moves the child's entries over and clears
    /// its store, so a description taken after the run would lose the preset.
    /// Every other field reads the immutable spec or the unmutated uuid.
    /// </summary>
    static JsonObject Case(WorldSetup setup, JsonObject input)
    {
        var world = new World(setup);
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

    static JsonNode Names(params string[] names)
    {
        var array = new JsonArray();
        foreach (var name in names)
            array.Add(name);
        return array;
    }

    static JsonNode Arr(params JsonNode[] items)
    {
        var array = new JsonArray();
        foreach (var item in items)
            array.Add(item);
        return array;
    }

    static WorldSetup W(params GroupSpec[] groups) => new() { Groups = groups.ToList() };
    static GroupSpec G(string name, params PartSpec[] parts) => new(name, parts);

    static PartSpec P(string name, float x, string owner = "owner", bool mesh = false,
        bool anim = false, byte sale = 0, int price = 0, Quaternion? rot = null,
        LinksetData linksetData = null) => new()
    {
        Name = name,
        X = x,
        Owner = owner,
        Mesh = mesh,
        Anim = anim,
        SaleType = sale,
        SalePrice = price,
        Rotation = rot,
        LinksetData = linksetData,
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
                    ["mesh"] = part.Mesh,
                    ["animations"] = part.Anim,
                    ["sale_type"] = part.SaleType,
                    ["sale_price"] = part.SalePrice,
                };
                if (part.Rotation is { } rotation)
                    row["rotation"] = Quat(rotation);
                UUID? groupId = part.Group ?? (part.Owner == "deed" ? DeedId : null);
                if (groupId is { } gid)
                    row["group_id"] = gid.ToString();
                if (part.LinksetData is not null)
                    row["linkset_data"] = EntriesOf(part.LinksetData);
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
                ["third"] = ThirdId.ToString(),
                ["group_g"] = GroupG.ToString(),
                ["region"] = RegionId.ToString(),
            },
            ["last_owner"] = FixtureLastOwner.ToString(),
            ["rezzer"] = FixtureRezzer.ToString(),
            ["rezzed"] = FixtureRezzed.ToString("O"),
            ["creation_date"] = FixtureCreationDate,
            ["land_create_objects"] = setup.LandCreateObjects,
            ["linkset_capacity"] = setup.LinksetCapacity,
            ["local_id_base"] = LocalIdBase,
            ["groups"] = groups,
        };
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
        public uint GroupMask;
        public uint EveryoneMask;
        public uint NextOwnerMask = MoveTransfer;
        public bool Mesh;
        public bool Anim;
        public byte SaleType;
        public int SalePrice;
        public Quaternion? Rotation;
        public LinksetData LinksetData;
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

    sealed class WorldSetup
    {
        public List<GroupSpec> Groups = new();
        public bool LandCreateObjects;
        public int LinksetCapacity;
    }

    /// <summary>
    /// One region, two viewers, the fixture groups and the real permissions
    /// module. The groups go in before the circuits so joining queues nothing
    /// of their own, and the update words, queues and packet lists are cleared
    /// once the clients exist, so a case records only its own operation.
    /// </summary>
    sealed class World
    {
        public Scene Scene { get; }
        public LLClientView OwnerClient { get; }
        public LLClientView StrangerClient { get; }

        readonly TestLLUDPServer ownerServer;
        readonly TestLLUDPServer strangerServer;
        readonly Dictionary<string, SceneObjectPart> partNames = new(StringComparer.Ordinal);
        readonly Dictionary<SceneObjectPart, string> ownedParts = new();
        readonly Dictionary<SceneObjectGroup, string> groupNames = new();
        readonly HashSet<UUID> fixtureUuids = new();
        uint circuit = 740200;
        int stored;

        public World(WorldSetup setup)
        {
            var helpers = new SceneHelpers();
            Scene = helpers.SetupScene("LinkFixture", RegionId, 1000, 1000);
            SeedIdentifiers(Scene);

            // The parcel every operation stands on. TestLandChannel answers
            // "no land", which fails CanRezObject for everyone, so the fixture
            // replaces it with one owned by the test owner and optionally
            // open for CreateObjects.
            var land = new LandData
            {
                OwnerID = OwnerId,
                GroupID = UUID.Zero,
                IsGroupOwned = false,
                Flags = setup.LandCreateObjects ? (uint)ParcelFlags.CreateObjects : 0u,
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

            // A foreign-owned child whose group grants the linking agent the
            // object-manipulate power reaches the group path of the permission
            // check, which asks for the membership.
            Scene.RegisterModuleInterface<IGroupsModule>(InputProxy.For<IGroupsModule>((m, a) =>
                m == "GetMembershipData" && (UUID)a[0] == GroupG && (UUID)a[1] == OwnerId
                    ? new GroupMembershipData { GroupPowers = (ulong)GroupPowers.ObjectManipulate }
                    : null));

            var module = new DefaultPermissionsModule();
            module.Initialise(new IniConfigSource());
            module.AddRegion(Scene);
            if (Scene.RequestModuleInterface<IPermissionsModule>() is not DefaultPermissionsModule)
                throw new InvalidOperationException("DefaultPermissionsModule did not register");

            if (setup.LinksetCapacity != 0)
                Scene.m_linksetCapacity = setup.LinksetCapacity;

            foreach (var spec in setup.Groups)
                Add(spec);

            ownerServer = ClientStackHelpers.AddUdpServer(Scene);
            strangerServer = ClientStackHelpers.AddUdpServer(Scene);
            OwnerClient = Client(OwnerId, OwnerSession, 39001, ownerServer);
            StrangerClient = Client(StrangerId, StrangerSession, 39002, strangerServer);

            // Warm the effective-permissions caches. The first aggregation of a
            // group (AggregatePerms, SceneObjectGroup.Inventory.cs) schedules a
            // full update on the group root; if that happened inside a case, the
            // case's own permission gate would schedule it and the recording
            // would no longer show only what the operation did.
            foreach (var group in Scene.GetSceneObjectGroups())
                _ = group.EffectiveEveryOnePerms;

            foreach (var group in Scene.GetSceneObjectGroups())
                foreach (var part in group.Parts)
                    part.ClearUpdateSchedule();
            ClearWire();
        }

        public SceneObjectPart Part(string name) => partNames[name];

        void Add(GroupSpec spec)
        {
            List<SceneObjectPart> built = new();
            // AddPart does not derive an offset from where a part stands, so a
            // fixture child carries the world delta from its root as its
            // offset. The delta is unrotated: no fixture root that has
            // children is rotated.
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
            if (!Scene.AddNewSceneObject(group, true))
                throw new InvalidOperationException("the scene refused group " + spec.Name);
            groupNames[group] = spec.Name;
        }

        SceneObjectPart NewPart(PartSpec ps)
        {
            var shape = PrimitiveBaseShape.CreateBox();
            shape.TextureEntry = null;
            if (ps.Mesh)
                shape.ExtraParams = MeshExtra;
            var part = new SceneObjectPart(
                ResolveOwner(ps.Owner),
                shape,
                new Vector3(ps.X, ps.Y, ps.Z),
                Quaternion.Identity,
                Vector3.Zero)
            {
                UUID = new UUID("71000000-0000-4000-8000-" + (0x300 + stored).ToString("x12")),
                Name = ps.Name,
                CreationDate = FixtureCreationDate,
                PseudoCRC = 7400 + stored,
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
            if (ps.Owner == "deed")
                part.GroupID = DeedId;
            if (ps.Group is { } groupID)
                part.GroupID = groupID;
            if (ps.SaleType != 0 || ps.SalePrice != 0)
            {
                part.ObjectSaleType = ps.SaleType;
                part.SalePrice = ps.SalePrice;
            }
            if (ps.Anim)
                part.Animations = new Dictionary<UUID, int>();
            if (ps.Rotation is { } rotation)
                part.setRotationOffset(rotation);
            if (ps.LinksetData is not null)
                part.LinksetData = ps.LinksetData;
            return part;
        }

        static UUID ResolveOwner(string owner) => owner switch
        {
            "owner" => OwnerId,
            "stranger" => StrangerId,
            "deed" => DeedId,
            "third" => ThirdId,
            _ => throw new InvalidOperationException("unknown owner " + owner),
        };

        /// <summary>
        /// ClientStackHelpers.AddChildClient with a distinct remote endpoint
        /// per viewer, because the UDP server keys a client by that endpoint.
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
                threw = e.GetType().Name;
                detail = e.Message;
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
            // The pump clears the update words, so the state above is the last
            // one the operation left behind.
            foreach (var group in Scene.GetSceneObjectGroups())
                group.Update();
            row["wire"] = RecordWire();
            return row;
        }

        public void RunOp(JsonObject input)
        {
            switch (input["op"].GetValue<string>())
            {
                case "link":
                    Scene.LinkObjects(Agent(input), Local(input["parent"]), Locals(input["children"]));
                    break;
                case "delink":
                    Scene.DelinkObjects(Locals(input["locals"]), ClientFor(Agent(input)));
                    break;
                case "duplicate":
                    Scene.DuplicateObject(
                        Local(input["local"]), Offset(input), Flags(input), Agent(input), GroupOf(input));
                    break;
                default:
                    throw new InvalidOperationException("unknown op " + input["op"]);
            }
        }

        UUID Agent(JsonObject input) => (input["agent"]?.GetValue<string>() ?? "owner") switch
        {
            "owner" => OwnerId,
            "stranger" => StrangerId,
            "deed" => DeedId,
            _ => throw new InvalidOperationException("unknown agent"),
        };

        IClientAPI ClientFor(UUID agent) => agent == OwnerId ? OwnerClient : StrangerClient;

        uint Local(JsonNode node) =>
            node is JsonValue value && value.TryGetValue<string>(out var name)
                ? partNames.TryGetValue(name, out var part)
                    ? part.LocalId
                    : throw new InvalidOperationException("the fixture names no part " + name)
                : (uint)node.GetValue<double>();

        List<uint> Locals(JsonNode node)
        {
            var locals = new List<uint>();
            foreach (var item in node.AsArray())
                locals.Add(Local(item));
            return locals;
        }

        static Vector3 Offset(JsonObject input)
        {
            var node = input["offset"];
            if (node is null)
                return Vector3.Zero;
            var array = node.AsArray();
            return new Vector3(
                (float)array[0].GetValue<double>(),
                (float)array[1].GetValue<double>(),
                (float)array[2].GetValue<double>());
        }

        static uint Flags(JsonObject input) =>
            input["flags"] is null ? 0u : (uint)input["flags"].GetValue<double>();

        static UUID GroupOf(JsonObject input) => input["group"]?.GetValue<string>() switch
        {
            null or "zero" => UUID.Zero,
            "deed" => DeedId,
            _ => throw new InvalidOperationException("unknown group"),
        };

        JsonObject Snapshot()
        {
            var rows = new List<(string Uuid, JsonObject Row)>();
            foreach (var group in Scene.GetSceneObjectGroups())
                foreach (var part in group.Parts)
                    rows.Add((part.UUID.ToString(), new JsonObject
                    {
                        ["name"] = ownedParts.TryGetValue(part, out var name) ? name : null,
                        ["uuid"] = UuidLabel(part.UUID, part.LocalId),
                        ["crc"] = part.PseudoCRC,
                        ["word"] = (uint)part.UpdateFlag,
                        ["flags"] = (uint)part.Flags,
                    }));
            rows.Sort((x, y) => string.CompareOrdinal(x.Uuid, y.Uuid));
            var array = new JsonArray();
            foreach (var (_, row) in rows)
                array.Add(row);
            return new JsonObject { ["parts"] = array };
        }

        JsonObject RecordScene()
        {
            var list = Scene.GetSceneObjectGroups().ToList();
            list.Sort((x, y) => string.CompareOrdinal(
                UuidLabel(x.UUID, x.LocalId), UuidLabel(y.UUID, y.LocalId)));
            var groups = new JsonArray();
            foreach (var group in list)
            {
                var members = new JsonArray();
                foreach (var part in group.PartsInLinkOrder)
                    members.Add(RecordPart(part));
                groups.Add(new JsonObject
                {
                    ["name"] = groupNames.TryGetValue(group, out var name) ? name : null,
                    ["uuid"] = UuidLabel(group.UUID, group.LocalId),
                    ["local"] = group.LocalId,
                    ["prims"] = group.PrimCount,
                    ["owner"] = group.OwnerID.ToString(),
                    ["group"] = group.GroupID.ToString(),
                    ["selected"] = group.IsSelected,
                    ["changed"] = group.HasGroupChanged,
                    ["position"] = Vec(group.RootPart.GroupPosition),
                    ["rotation"] = Quat(group.GroupRotation),
                    ["members"] = members,
                });
            }
            return new JsonObject { ["groups"] = groups };
        }

        /// <summary>
        /// The part's uuid as the fixture records it. A part the operation
        /// generated carries a uuid from UUID.Random(), which differs on every
        /// run, so the fixture records those by their local id instead:
        /// "gen:&lt;local&gt;". Local ids come from the seeded counter and
        /// reproduce, and a generated group's label matches its root part's,
        /// because a group's uuid is its root part's uuid.
        /// </summary>
        string UuidLabel(UUID uuid, uint localId) =>
            fixtureUuids.Contains(uuid) ? uuid.ToString() : "gen:" + localId.ToString();

        JsonObject RecordPart(SceneObjectPart part) => new()
        {
            ["name"] = ownedParts.TryGetValue(part, out var name) ? name : null,
            ["uuid"] = UuidLabel(part.UUID, part.LocalId),
            ["local"] = part.LocalId,
            ["parent"] = part.ParentID,
            ["link_num"] = part.LinkNum,
            ["owner"] = part.OwnerID.ToString(),
            ["last_owner"] = part.LastOwnerID.ToString(),
            ["rezzer"] = part.RezzerID.ToString(),
            ["group"] = part.GroupID.ToString(),
            ["base_mask"] = part.BaseMask,
            ["owner_mask"] = part.OwnerMask,
            ["group_mask"] = part.GroupMask,
            ["everyone_mask"] = part.EveryoneMask,
            ["next_owner_mask"] = part.NextOwnerMask,
            ["sale_type"] = part.ObjectSaleType,
            ["sale_price"] = part.SalePrice,
            ["offset"] = Vec(part.OffsetPosition),
            ["offset_rotation"] = Quat(part.RotationOffset),
            ["group_position"] = Vec(part.GroupPosition),
            ["absolute"] = Vec(part.GetWorldPosition()),
            ["absolute_rotation"] = Quat(part.GetWorldRotation()),
            // SceneObjectPart.cs 2475 seeds a copy's crc from the clock, so a
            // generated part's number cannot reproduce; its word below still
            // says what the operation scheduled on it.
            ["crc"] = fixtureUuids.Contains(part.UUID) ? part.PseudoCRC : "clock",
            ["word"] = (uint)part.UpdateFlag,
            ["flags"] = (uint)part.Flags,
            ["rezzed"] = Rezzed(part),
            ["creation_date"] = part.CreationDate,
            ["linkset_data"] = LinksetDataRecord(part),
        };

        static JsonNode LinksetDataRecord(SceneObjectPart part)
        {
            if (part.LinksetData is null)
                return null;
            return new JsonObject
            {
                ["bytes_used"] = part.LinksetData.BytesUsed,
                ["entries"] = Program.EntriesOf(part.LinksetData),
            };
        }

        JsonObject RecordWire()
        {
            var clients = new JsonArray();
            clients.Add(ClientWire("owner", OwnerClient, ownerServer));
            clients.Add(ClientWire("stranger", StrangerClient, strangerServer));
            return new JsonObject { ["clients"] = clients };
        }

        JsonObject ClientWire(string who, LLClientView client, TestLLUDPServer server)
        {
            var packets = new JsonArray();
            foreach (var packet in server.PacketsSent)
            {
                switch (packet)
                {
                    case AlertMessagePacket alert:
                        packets.Add(new JsonObject
                        {
                            ["kind"] = "alert",
                            ["message"] = DecodeMessage(alert.AlertData.Message),
                        });
                        break;
                    case KillObjectPacket kill:
                        foreach (var block in kill.ObjectData)
                            packets.Add(new JsonObject { ["kind"] = "kill", ["local"] = block.ID });
                        break;
                    default:
                        packets.Add(new JsonObject { ["kind"] = packet.Type.ToString() });
                        break;
                }
            }
            server.PacketsSent.Clear();
            server.CategoriesSent.Clear();
            return new JsonObject
            {
                ["who"] = who,
                ["updates"] = DrainQueue(client, "m_entityUpdates", false),
                ["props"] = DrainQueue(client, "m_entityProps", true),
                ["packets"] = packets,
            };
        }

        void ClearWire()
        {
            DrainQueue(OwnerClient, "m_entityUpdates", false);
            DrainQueue(OwnerClient, "m_entityProps", true);
            DrainQueue(StrangerClient, "m_entityUpdates", false);
            DrainQueue(StrangerClient, "m_entityProps", true);
            ownerServer.PacketsSent.Clear();
            ownerServer.CategoriesSent.Clear();
            strangerServer.PacketsSent.Clear();
            strangerServer.CategoriesSent.Clear();
        }

        static JsonArray DrainQueue(LLClientView client, string field, bool props)
        {
            var queue = typeof(LLClientView)
                    .GetField(field, BindingFlags.Instance | BindingFlags.NonPublic)
                    ?.GetValue(client) as PriorityQueue
                ?? throw new InvalidOperationException("LLClientView." + field + " is missing");
            var rows = new List<(uint Local, uint Flags)>();
            while (queue.TryDequeue(out EntityUpdate update))
            {
                if (update?.Entity is null)
                    continue;
                rows.Add((update.Entity.LocalId, props ? (uint)update.PropsFlags : (uint)update.Flags));
            }
            rows.Sort((x, y) => x.Local != y.Local ? x.Local.CompareTo(y.Local) : x.Flags.CompareTo(y.Flags));
            var array = new JsonArray();
            foreach (var (local, flags) in rows)
                array.Add(new JsonObject { ["local"] = local, ["flags"] = flags });
            return array;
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

    static JsonNode Vec(Vector3 v) => Arr(D(v.X), D(v.Y), D(v.Z));

    static JsonNode Quat(Quaternion q) => Arr(D(q.X), D(q.Y), D(q.Z), D(q.W));

    static JsonNode EntriesOf(LinksetData data)
    {
        var entries = new JsonArray();
        foreach (var entry in data.Data)
        {
            entries.Add(new JsonObject
            {
                ["key"] = entry.Key,
                ["value"] = entry.Value.Value,
                ["protected"] = entry.Value.IsProtected(),
            });
        }
        return entries;
    }

    /// <summary>
    /// The rezzed date: the fixture date when it is one, "clock" when the
    /// operation stamped UtcNow (a duplicate root), "unset" otherwise.
    /// </summary>
    static string Rezzed(SceneObjectPart part)
    {
        DateTime date = part.Rezzed;
        if (date == default)
            return "unset";
        if (Math.Abs((DateTime.UtcNow - date).TotalMinutes) < 10)
            return "clock";
        return date.ToString("O");
    }

    /// <summary>`Scene.cs` 870 seeds the counter from Random.Shared.</summary>
    static void SeedIdentifiers(Scene scene)
    {
        var field = typeof(SceneBase).GetField(
            "m_lastAllocatedLocalId",
            BindingFlags.Instance | BindingFlags.NonPublic);
        if (field == null)
            throw new InvalidOperationException("SceneBase.m_lastAllocatedLocalId is missing");
        field.SetValue(scene, LocalIdBase);
    }
}

// Only service and viewer inputs are supplied. Unknown calls answer null so a
// stray parcel query cannot fail the fixture; the land methods above are the
// ones the operations reach.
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
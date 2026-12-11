// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q710 (P5.37b): object sale info observations from the pinned scene graph.
// The row names these C# sites; every case here drives the pin's own packet
// handler on a real scene with two real client circuits, then records the
// group and part state and what each client was left holding.
//
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (8650 the registration table entry, 11443 HandleObjectSaleInfo,
//      3232 SendAgentAlertMessage, 421 IsGroupMember, 8465 SetGroupPowers,
//      8474 GetGroupPowers, 12895 OutPacket)
//   Source/OpenSim.Region.CoreModules/World/Objects/BuySell/BuySellModule.cs
//     (52 AddRegion with the OnNewClient hook, 74 SubscribeToClientEvents,
//      79-105 ObjectSaleInfo with the alert at 93)
//   Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs
//     (298 the OnSellObject subscription, 1925-1963 CanSellObject,
//      562 GroupMemberPowers over the client's power cache)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Permissions.cs
//     (365 the CanSellObject wrapper)
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs (126 IsGod)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs (319 IsAttachment)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.Inventory.cs
//     (333 EffectiveOwnerPerms)
//   libopenmetaverse OpenMetaverse/_Packets_.cs (17726 ObjectSaleInfoPacket:
//     id 106, Low frequency, reliable, zerocoded, NeedValidateIDs)
//   libopenmetaverse OpenMetaverse/GroupManager.cs (434 ObjectSetForSale
//     = 1UL << 39) and OpenMetaverse.Types/Enums.cs (258 SaleType:
//     Not 0, Original 1, Copy 2, Contents 3)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//
// The handler is registered doasync, and ProcessInPacket would queue it on a
// job engine the test harness never starts, so each case invokes the private
// static HandleObjectSaleInfo through reflection with a real decoded packet:
// the handler, the BuySellModule event, the permissions gate, the part write
// and the properties enqueue are all the pin's own code.
//
// What the recording holds, per case:
//   before  every part's crc, update word, flags and sale fields, and every
//           group's changed flag, so the fixture says what changed.
//   scene   every group after the operation with its HasGroupChanged flag and
//           each part's sale fields, word, flags and crc.
//   wire    what each of the two clients was left holding: the queued
//           object-properties replies and entity updates in dequeue order
//           with their multiplicity, and the packets the OutPacket path
//           recorded (agent alerts with their wire text, modal flag and agent
//           id).
//   threw   the exception type and message when the pin throws. No sale case
//           throws; the field keeps the shape uniform.
//
// The operation is not pumped, unlike the link oracle: a sale schedules
// nothing, so the queues and packets recorded after it are exactly what the
// operation left, and HasGroupChanged stays as the operation set it.
// Determinism comes from the same quiet harness: ClientStackHelpers.AddUdpServer
// never calls Start() and SceneHelpers.SetupScene never starts the heartbeat.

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
using OpenSim.Region.CoreModules.World.Objects.BuySell;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;
using Mask = OpenSim.Framework.PermissionMask;

namespace Ferroan.ObjectSaleOracle;

/// <summary>
/// Observations of LLClientView.HandleObjectSaleInfo and
/// BuySellModule.ObjectSaleInfo at the pinned revision.
/// </summary>
public static class Program
{
    static readonly UUID RegionId = new("71100000-0000-4000-8000-000000000002");
    static readonly UUID OwnerId = new("71100000-0000-4000-8000-0000000000aa");
    static readonly UUID OwnerSession = new("71100000-0000-4000-8000-0000000000bb");
    static readonly UUID StrangerId = new("71100000-0000-4000-8000-0000000000ca");
    static readonly UUID StrangerSession = new("71100000-0000-4000-8000-0000000000cb");

    /// <summary>The group a deeded fixture part belongs to and is owned by.</summary>
    static readonly UUID DeedId = new("71100000-0000-4000-8000-0000000000d1");

    /// <summary>A third agent and a group, for the owner-mismatch case.</summary>
    static readonly UUID ThirdId = new("71100000-0000-4000-8000-0000000000da");
    static readonly UUID GroupG = new("71100000-0000-4000-8000-0000000000e1");

    /// <summary>Fixture ownership dates every part starts with.</summary>
    static readonly UUID FixtureLastOwner = new("71100000-0000-4000-8000-000000000011");
    static readonly UUID FixtureRezzer = new("71100000-0000-4000-8000-000000000022");
    static readonly DateTime FixtureRezzed = new(2024, 1, 2, 3, 4, 5, DateTimeKind.Utc);
    const int FixtureCreationDate = 1700000000;

    /// <summary>
    /// The local-id counter before the first admitted part. Scene.cs takes it
    /// from Random.Shared; the fixture records the ids it produces.
    /// </summary>
    const int LocalIdBase = 741_000;

    const uint AllAndExport = (uint)Mask.AllAndExport;
    const uint MoveTransfer = (uint)(Mask.Move | Mask.Transfer);
    const uint MoveModify = (uint)(Mask.Move | Mask.Modify);

    static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    public static int Main(string[] args)
    {
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine(
                "usage: ObjectSaleOracle generate|verify <fixtures/object-sale> --revision <sha>");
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
            Console.WriteLine($"object-sale: {cases.Count} cases, digest {digest}");
            return 0;
        }
        string stored = File.ReadAllText(casesPath);
        string storedDigest = File.ReadAllText(digestPath).Trim();
        if (stored != text || storedDigest != digest)
        {
            Console.Error.WriteLine("object-sale: fixture does not match this revision");
            return 1;
        }
        string storedRevision = File.Exists(Path.Combine(directory, "revision.txt"))
            ? File.ReadAllText(Path.Combine(directory, "revision.txt")).Trim()
            : "";
        if (storedRevision != revision)
        {
            Console.Error.WriteLine("object-sale: revision.txt does not match");
            return 1;
        }
        Console.WriteLine($"object-sale: {cases.Count} cases match");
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

        // ---- the admitted sale ------------------------------------------------

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("owner-sells", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 100))))));

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("owner-sells-copy", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 2, 250))))));

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("owner-sells-contents", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 3, 0))))));

        // ---- the mask gates (CanSellObject 1925-1963) -------------------------

        // Transfer but no Copy: a copy sale is refused, every other type passes.
        var copyless = P("a-root", 120);
        copyless.BaseMask = copyless.OwnerMask = MoveTransfer;
        cases.Add(Case(W(G("a", copyless)),
            Op("copyless-copy-refused", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 2, 50))))));

        // The Copy mask gates the copy sale alone: the same masks admit the
        // original sale on the same object.
        cases.Add(Case(W(G("a", copyless)),
            Op("copyless-original-admitted", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 50))))));

        cases.Add(Case(W(G("a", P("a-root", 120, sale: 2, price: 777))),
            Op("preset-copy-sale-replaced", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 60))))));

        var untransferable = P("a-root", 120);
        untransferable.BaseMask = untransferable.OwnerMask = MoveModify;
        cases.Add(Case(W(G("a", untransferable)),
            Op("no-transfer-owner-refused", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 50))))));

        // ---- the root re-read (BuySellModule 97) -------------------------------

        cases.Add(Case(W(G("a", P("a-root", 120), P("a-child", 126))),
            Op("child-address-lies-on-root", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-child", 1, 100))))));

        // ---- one packet, every block (HandleObjectSaleInfo 11447 loop) --------

        cases.Add(Case(W(G("a", P("a-root", 120)), G("b", P("b-root", 132))),
            Op("two-blocks-one-packet", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 100), Block("b-root", 2, -5))))));

        cases.Add(Case(W(G("a", P("a-root", 120)),
                         G("b", P("b-root", 132, owner: "stranger")),
                         G("c", P("c-root", 144))),
            Op("refused-missing-and-admitted-in-order", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("b-root", 1, 7), Block("a-root", 1, 100),
                               Block(D(999999), 3, 0), Block("c-root", 2, -5))))));

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("missing-part-silent", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block(D(999999), 1, 5))))));

        // ---- the refusals (CanSellObject and the module's own guards) ---------

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("stranger-refused", "sale", ("agent", S("stranger")),
                ("blocks", Arr(Block("a-root", 1, 100))))));

        // A deeded group: the member needs GroupPowers.ObjectSetForSale.
        cases.Add(Case(W(G("a", P("a-root", 120, owner: "deed"))),
            Op("group-member-with-sale-power", "sale", ("agent", S("owner")),
                ("member", S("deed")), ("power", S("object_set_for_sale")),
                ("blocks", Arr(Block("a-root", 1, 10))))));

        cases.Add(Case(W(G("a", P("a-root", 120, owner: "deed"))),
            Op("group-member-without-sale-power", "sale", ("agent", S("owner")),
                ("member", S("deed")), ("power", S("object_manipulate")),
                ("blocks", Arr(Block("a-root", 1, 10))))));

        cases.Add(Case(W(G("a", P("a-root", 120, owner: "deed"))),
            Op("group-non-member", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, 10))))));

        // The powers do not reach an object whose owner is not the group.
        var mismatched = P("a-root", 120, owner: "third");
        mismatched.Group = GroupG;
        cases.Add(Case(W(G("a", mismatched)),
            Op("deeded-owner-mismatch", "sale", ("agent", S("owner")),
                ("member", S("group_g")), ("power", S("object_set_for_sale")),
                ("blocks", Arr(Block("a-root", 1, 10))))));

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("attachment-refused", "sale", ("agent", S("owner")),
                ("attach", S("a")), ("blocks", Arr(Block("a-root", 1, 100))))));

        // The attachment refusal runs before god, and god before the masks.
        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("god-attachment-refused", "sale", ("agent", S("owner")),
                ("god", Bool(true)), ("attach", S("a")),
                ("blocks", Arr(Block("a-root", 1, 100))))));

        cases.Add(Case(W(G("a", untransferable)),
            Op("god-sells-untransferable", "sale", ("agent", S("owner")),
                ("god", Bool(true)), ("blocks", Arr(Block("a-root", 1, 50))))));

        // ---- the values travel as they arrive (BuySellModule 99-100) ----------

        cases.Add(Case(W(G("a", P("a-root", 120, sale: 2, price: 777))),
            Op("clear-to-not-for-sale", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 0, 0))))));

        cases.Add(Case(W(G("a", P("a-root", 120))),
            Op("negative-price-stored-as-is", "sale", ("agent", S("owner")),
                ("blocks", Arr(Block("a-root", 1, -5))))));

        return cases;
    }

    // ------------------------------------------------------------ case shell

    /// <summary>
    /// One case: a fresh world from the setup, the operation from the input,
    /// and the recording around it. The world description comes first, read
    /// from the immutable spec and the unmutated uuid.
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
    static GroupSpec G(string name, params PartSpec[] parts) => new(name, parts);

    static PartSpec P(string name, float x, string owner = "owner",
        byte sale = 0, int price = 0) => new()
    {
        Name = name,
        X = x,
        Owner = owner,
        SaleType = sale,
        SalePrice = price,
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
                    // The sale world carries no mesh, animations, rotation or
                    // linkset data; the flags keep the world description the
                    // shape the replay's part builder reads.
                    ["mesh"] = false,
                    ["animations"] = false,
                    ["sale_type"] = part.SaleType,
                    ["sale_price"] = part.SalePrice,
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
                ["third"] = ThirdId.ToString(),
                ["group_g"] = GroupG.ToString(),
                ["region"] = RegionId.ToString(),
            },
            ["last_owner"] = FixtureLastOwner.ToString(),
            ["rezzer"] = FixtureRezzer.ToString(),
            ["rezzed"] = FixtureRezzed.ToString("O"),
            ["creation_date"] = FixtureCreationDate,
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
        public byte SaleType;
        public int SalePrice;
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
    }

    /// <summary>
    /// One region, two viewers, the fixture groups, the real permissions module
    /// and the real BuySell module. The modules register before the circuits so
    /// the BuySell handler subscribes through EventManager.OnNewClient, and the
    /// groups go in before the circuits so joining queues nothing of their own.
    /// The update words, queues and packet lists are cleared once the clients
    /// exist, so a case records only its own operation.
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
        uint circuit = 741200;
        int stored;

        public World(WorldSetup setup)
        {
            var helpers = new SceneHelpers();
            Scene = helpers.SetupScene("SaleFixture", RegionId, 1000, 1000);
            SeedIdentifiers(Scene);

            // The parcel every operation stands on. TestLandChannel answers
            // "no land"; a sale never rez, but the presence path stays quiet
            // over a parcel owned by the test agent, as in the link fixture.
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

            // The sale gate reads the client's own power cache, never the group
            // service; the proxy keeps a stray membership query from failing the
            // fixture the way an absent module would not.
            Scene.RegisterModuleInterface<IGroupsModule>(InputProxy.For<IGroupsModule>((m, a) => null));

            var module = new DefaultPermissionsModule();
            module.Initialise(new IniConfigSource());
            module.AddRegion(Scene);
            if (Scene.RequestModuleInterface<IPermissionsModule>() is not DefaultPermissionsModule)
                throw new InvalidOperationException("DefaultPermissionsModule did not register");

            // BuySellModule.AddRegion hooks EventManager.OnNewClient, so the
            // subscription lands on the clients created below, as in a region
            // startup. Its RegionLoaded only fetches the dialog module the sale
            // path never reads.
            var buySell = new BuySellModule();
            buySell.Initialise(new IniConfigSource());
            buySell.AddRegion(Scene);
            if (Scene.RequestModuleInterface<IBuySellModule>() is not BuySellModule)
                throw new InvalidOperationException("BuySellModule did not register");

            foreach (var spec in setup.Groups)
                Add(spec);

            ownerServer = ClientStackHelpers.AddUdpServer(Scene);
            strangerServer = ClientStackHelpers.AddUdpServer(Scene);
            OwnerClient = Client(OwnerId, OwnerSession, 39011, ownerServer);
            StrangerClient = Client(StrangerId, StrangerSession, 39012, strangerServer);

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
                UUID = new UUID("71100000-0000-4000-8000-" + (0x300 + stored).ToString("x12")),
                Name = ps.Name,
                CreationDate = FixtureCreationDate,
                PseudoCRC = 7410 + stored,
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
            part.ObjectSaleType = ps.SaleType;
            part.SalePrice = ps.SalePrice;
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
            // No pump: a sale schedules nothing, so the queues below are what
            // the operation itself left, and HasGroupChanged stays as the
            // operation set it.
            row["wire"] = RecordWire();
            return row;
        }

        public void RunOp(JsonObject input)
        {
            switch (input["op"].GetValue<string>())
            {
                case "sale":
                    RunSale(input);
                    break;
                default:
                    throw new InvalidOperationException("unknown op " + input["op"]);
            }
        }

        /// <summary>
        /// The case states CanSellObject reads, then the packet through the
        /// pin's own handler. The god flag lands on the presence, the group
        /// powers on the client's cache (LLClientView 8465), and the attachment
        /// flag on the group (SceneObjectGroup 319).
        /// </summary>
        void RunSale(JsonObject input)
        {
            UUID agentId = Agent(input);
            LLClientView client = (LLClientView)ClientFor(agentId);

            if (input["god"] is { } god && god.GetValue<bool>())
            {
                ScenePresence presence = Scene.GetScenePresence(agentId);
                if (presence is null)
                    throw new InvalidOperationException("no presence for the acting agent");
                presence.IsGod = true;
            }
            if (input["member"] is { } member)
            {
                UUID group = member.GetValue<string>() switch
                {
                    "deed" => DeedId,
                    "group_g" => GroupG,
                    _ => throw new InvalidOperationException("unknown group " + member.GetValue<string>()),
                };
                ulong powers = input["power"]?.GetValue<string>() switch
                {
                    "object_set_for_sale" => (ulong)GroupPowers.ObjectSetForSale,
                    "object_manipulate" => (ulong)GroupPowers.ObjectManipulate,
                    "none" => 0UL,
                    _ => throw new InvalidOperationException("unknown power"),
                };
                client.SetGroupPowers(new Dictionary<UUID, ulong> { { group, powers } });
            }
            if (input["attach"] is { } attach)
                GroupByName(attach.GetValue<string>()).IsAttachment = true;

            var packet = new ObjectSaleInfoPacket
            {
                AgentData =
                {
                    AgentID = agentId,
                    SessionID = agentId == OwnerId ? OwnerSession : StrangerSession,
                },
            };
            var blocks = new List<ObjectSaleInfoPacket.ObjectDataBlock>();
            foreach (var node in input["blocks"].AsArray())
            {
                blocks.Add(new ObjectSaleInfoPacket.ObjectDataBlock
                {
                    LocalID = Local(node["local"]),
                    SaleType = (byte)node["type"].GetValue<double>(),
                    SalePrice = (int)node["price"].GetValue<double>(),
                });
            }
            packet.ObjectData = blocks.ToArray();

            // HandleObjectSaleInfo is registered doasync (LLClientView 8650)
            // and ProcessInPacket would queue it on a job engine the harness
            // never starts, so the case invokes the private static handler
            // itself. The handler, the module event, the gate, the part write
            // and the properties enqueue are the pin's own code.
            var handler = typeof(LLClientView).GetMethod(
                "HandleObjectSaleInfo", BindingFlags.NonPublic | BindingFlags.Static);
            if (handler is null)
                throw new InvalidOperationException("LLClientView.HandleObjectSaleInfo is missing");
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
                        ["sale_type"] = part.ObjectSaleType,
                        ["sale_price"] = part.SalePrice,
                    }));
            rows.Sort((x, y) => string.CompareOrdinal(x.Uuid, y.Uuid));
            var array = new JsonArray();
            foreach (var (_, row) in rows)
                array.Add(row);
            var groups = new JsonArray();
            foreach (var group in Scene.GetSceneObjectGroups())
                groups.Add(new JsonObject
                {
                    ["name"] = groupNames.TryGetValue(group, out var name) ? name : null,
                    ["uuid"] = group.UUID.ToString(),
                    ["changed"] = group.HasGroupChanged,
                });
            return new JsonObject { ["parts"] = array, ["groups"] = groups };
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
                    ["changed"] = group.HasGroupChanged,
                    ["members"] = members,
                });
            }
            return new JsonObject { ["groups"] = groups };
        }

        /// <summary>
        /// The part's uuid as the fixture records it. A sale never generates a
        /// part, so every uuid here is a fixture uuid; the label keeps the
        /// shape the link fixture uses.
        /// </summary>
        string UuidLabel(UUID uuid, uint localId) =>
            fixtureUuids.Contains(uuid) ? uuid.ToString() : "gen:" + localId.ToString();

        JsonObject RecordPart(SceneObjectPart part) => new()
        {
            ["name"] = ownedParts.TryGetValue(part, out var name) ? name : null,
            ["uuid"] = UuidLabel(part.UUID, part.LocalId),
            ["local"] = part.LocalId,
            ["sale_type"] = part.ObjectSaleType,
            ["sale_price"] = part.SalePrice,
            // The word and the flags are the pin's internal scheduling state;
            // the sale path touches neither, and the fixture records them so a
            // future change that does shows up here.
            ["word"] = (uint)part.UpdateFlag,
            ["flags"] = (uint)part.Flags,
            ["crc"] = part.PseudoCRC,
        };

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
                    case AgentAlertMessagePacket alert:
                        packets.Add(new JsonObject
                        {
                            ["kind"] = "agent_alert",
                            ["message"] = DecodeMessage(alert.AlertData.Message),
                            ["modal"] = alert.AlertData.Modal,
                            ["agent"] = alert.AgentData.AgentID.ToString(),
                        });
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
                ["props"] = DrainQueue(client, "m_entityProps", true),
                ["updates"] = DrainQueue(client, "m_entityUpdates", false),
                ["packets"] = packets,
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
        }

        /// <summary>
        /// The queue in dequeue order, with the multiplicity: a part queued
        /// twice records twice. The link oracle sorts its rows; the sale
        /// replay compares the order the blocks ran in, so this one does not.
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

        static string DecodeMessage(byte[] bytes)
        {
            int end = 0;
            while (end < bytes.Length && bytes[end] != 0)
                end++;
            return Encoding.UTF8.GetString(bytes, 0, end);
        }
    }

    // ------------------------------------------------------------- utilities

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
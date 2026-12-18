// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Q617 (P5.14): estate manager delta observations from the pinned estate
// module, permissions gates and client-stack conversions. The row names
// these C# sites; every observation here runs the pin's own code.
//
// The delta cases run the pin's private HandleEstateAccessDeltaRequest
// (EstateManagementModule.cs 812-836) through its worker (ExecDeltaRequests,
// 838 onward) and the idle flush (866-907): the request queues, the worker
// gates and commits, and the flush sends what the pin sends — the alert at
// once (931, 1208, 1219) and the SendEstateList reply (886-889) with the
// live list at flush time. The client is a DispatchProxy recording
// IClientAPI; the estate data service is a DispatchProxy stub, because the
// flush's StoreEstateSettings (871) reaches Scene.EstateDataService, which
// throws "No IEstateDataService available." (Scene.cs 578-592) with nothing
// registered. The worker loop reads Scene.IsRunning; the test scene never
// starts its update loop, so the private field is set directly, and the
// completion signal is the module's own runnigDeltaExec flag (834, 901-906),
// polled after every case.
//
// Three worlds. An empty config is the permissions module's enforcement:
// `serverside_object_permissions` defaults true (PermissionsModule.cs 158),
// so the bypass flag Initialise assigns comes out false, as the Q616 gate
// rows already show. A `serverside_object_permissions=false` config is the
// bypass the field initialiser (81) names but Initialise replaces. The
// no-module world registers no permissions module at all, where
// Scene.Permissions finds no handler and answers true for everyone
// (Scene.Permissions.cs 867-880, 911-924, 926-938).
//
// The gate rows run Scene.Permissions.CanIssueEstateCommand — the same call
// the LLClientView case (11149, ownerCommand false, the silent drop) and the
// worker's owner-only gate (1206, ownerCommand true, the alert) make. The
// loop recheck (927-933) asks IsAdministrator and IsEstateManager, the same
// module handlers behind the outer gate, and cannot fail alone in any of the
// three modes (docs/found/Q617.md), so the rows record the two gate calls
// the pin actually makes at the delta's doors.
//
// The uuid260 and convert260 rows run the conversions the LLClientView case
// performs on the parameter fields (11150-11151: `Convert.ToInt16` and the
// `UUID(string)` constructor), and the param-bytes rows run the forms
// `SendEstateList` writes with: `Utils.StringToBytes` (6521, 6530-6553) and
// `UUID.GetBytes()` (6555-6560), on the assemblies the pin links
// (UtopiaSkye.OpenMetaverse 1.2.9).
//
// The estate-list and codex rows run the reply itself rather than its parts:
// the pin's own `LLClientView.SendEstateList` (6501-6567) on a real client
// view over a `TestLLUDPServer` that records what it is given to send — the
// harness the pin's own `EstateExperienceReplyTests.SendThroughClientView`
// builds, whose socket it never starts. The rows are the empty list, one id,
// the 63-id batch, the 64-id split and the 127-id three-batch loop on the
// manager code the flush passes (889), then the four codex bits and the two
// combinations that pick which of the four count blocks carries the id count.
// Each packet records the parameter blocks, the method bytes, the invoice,
// the agent, the throttle category and the reliable flag as the pin wrote
// them, so the reply's shape is measured on the pin's packet and not rebuilt
// here.
//
// generate writes fixtures/estate-delta/{cases.txt,digest.txt,revision.txt};
// verify recomputes and compares. The culture is pinned to en-US, as the
// region-write oracle pins it.

using System.Globalization;
using System.Net;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using Nini.Config;
using OpenMetaverse;
using OpenMetaverse.Packets;
using OpenSim.Framework;
using OpenSim.Region.ClientStack.LindenUDP;
using OpenSim.Region.CoreModules.World.Estate;
using OpenSim.Region.CoreModules.World.Permissions;
using OpenSim.Region.Framework.Interfaces;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Services.Interfaces;
using OpenSim.Tests.Common;

public static class Program
{
    static readonly UUID RegionId = UUID.Parse("00000000-0000-0000-0000-000000000074");
    static readonly UUID OwnerId = UUID.Parse("00000000-0000-0000-0000-00000000002a");
    static readonly UUID ManagerId = UUID.Parse("00000000-0000-0000-0000-00000000002b");
    static readonly UUID StrangerId = UUID.Parse("00000000-0000-0000-0000-00000000002c");
    static readonly UUID AddedId = UUID.Parse("00000000-0000-0000-0000-00000000002d");
    static readonly UUID InvoiceId = UUID.Parse("00000000-0000-0000-0000-000000000077");

    // The reply rows' client: the agent and the circuit session the pin's
    // SendEstateList writes into AgentData (6518-6519), the circuit code the
    // harness gives it, and the estate id the flush passes (889).
    static readonly UUID ReplyAgentId = UUID.Parse("00000000-0000-0000-0000-00000000002e");
    static readonly UUID ReplySessionId = UUID.Parse("00000000-0000-0000-0000-00000000002f");
    const uint ReplyCircuitCode = 742261;
    const uint ReplyEstateId = 120;
    // The seeded words the reply rows' ids come from, the spelling the
    // full-list cases seed their managers with (0x100 upward).
    const int ReplyIdSeed = 0x100;
    const int ReplyBitIdSeed = 0x200;

    public static int Main(string[] args)
    {
        CultureInfo.CurrentCulture = new CultureInfo("en-US");
        CultureInfo.CurrentUICulture = new CultureInfo("en-US");
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine(
                "usage: EstateDeltaOracle generate|verify <fixtures/estate-delta> --revision <sha>");
            return 2;
        }
        string action = args[0];
        string directory = Path.GetFullPath(args[1]);
        string revision = args.Length >= 4 && args[2] == "--revision" ? args[3] : "unknown";
        // The test scene's service connectors load plugin dlls by bare name,
        // which LoadFrom resolves from the working directory: this one. The
        // fixture path is absolute by then, so the switch is safe.
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);

        var cases = new List<string>
        {
            "# Q617 estate-delta oracle: the pinned estate module's manager delta,",
            "# the permissions gates, the client-stack conversions and the reply",
            "# bytes. en-US culture pinned.",
            $"# pin {revision}",
            $"# roles: owner={OwnerId} manager={ManagerId} stranger={StrangerId} added={AddedId} invoice={InvoiceId} zero={UUID.Zero} reply={ReplyAgentId} reply-session={ReplySessionId}",
            "# estate-list ids: `base=<12 hex digits>,count=<n>` names the n ids",
            "# 00000000-0000-0000-0000-<base plus i>, i from 0 - the seeded manager",
            "# words, so a row names a 127-id batch without writing 127 uuids.",
        };
        World enforce, bypass, nomodule;
        try
        {
            enforce = new World("enforce");
            bypass = new World("bypass");
            nomodule = new World("nomodule");
        }
        catch (Exception error)
        {
            Console.Error.WriteLine($"estate-delta: the fixture scene failed: {error}");
            return 1;
        }
        DeltaCases(cases, enforce, bypass, nomodule);
        GateCases(cases, enforce, bypass, nomodule);
        Convert260Cases(cases);
        Uuid260Cases(cases);
        ParamBytesCases(cases);
        EstateListCases(cases);

        string text = string.Join("\n", cases) + "\n";
        string digest = Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text)))
            .ToLowerInvariant();
        Directory.CreateDirectory(directory);
        string casesPath = Path.Combine(directory, "cases.txt");
        string digestPath = Path.Combine(directory, "digest.txt");
        if (action == "generate")
        {
            File.WriteAllText(casesPath, text, new UTF8Encoding(false));
            File.WriteAllText(digestPath, digest + "\n", new UTF8Encoding(false));
            File.WriteAllText(
                Path.Combine(directory, "revision.txt"), revision + "\n", new UTF8Encoding(false));
            Console.WriteLine($"estate-delta: {cases.Count} lines, digest {digest}");
            return 0;
        }
        if (!File.Exists(casesPath) || !File.Exists(digestPath))
        {
            Console.Error.WriteLine($"estate-delta: fixture missing under {directory}");
            return 1;
        }
        string stored = File.ReadAllText(casesPath);
        string storedDigest = File.ReadAllText(digestPath).Trim();
        if (!stored.Equals(text, StringComparison.Ordinal) || storedDigest != digest)
        {
            Console.Error.WriteLine($"estate-delta: fixture differs, expected {digest}");
            string[] expectedLines = text.Split('\n');
            string[] storedLines = stored.Split('\n');
            for (int index = 0; index < Math.Max(expectedLines.Length, storedLines.Length); index++)
            {
                string expectedLine = index < expectedLines.Length ? expectedLines[index] : "<missing>";
                string storedLine = index < storedLines.Length ? storedLines[index] : "<missing>";
                if (!string.Equals(expectedLine, storedLine, StringComparison.Ordinal))
                {
                    Console.Error.WriteLine($"  line {index + 1}:");
                    Console.Error.WriteLine($"    expected: {expectedLine}");
                    Console.Error.WriteLine($"    stored:   {storedLine}");
                    break;
                }
            }
            return 1;
        }
        Console.WriteLine($"estate-delta: {digest} verified");
        return 0;
    }

    /// One region, the real estate module under test and — for two of the
    /// three worlds — the real permissions module behind the gates. The
    /// estate module registers before any case runs; the scene's clients are
    /// none, so every send lands on the recording proxies the cases pass.
    sealed class World
    {
        public Scene Scene { get; }
        public EstateManagementModule Estate { get; }
        public List<string> Alerts { get; } = new();
        public List<string> Lists { get; } = new();
        public List<string> Stored { get; } = new();

        readonly FieldInfo mIsRunning;
        readonly FieldInfo runningDeltaExec;
        readonly MethodInfo handler;

        public World(string mode)
        {
            var helpers = new SceneHelpers();
            Scene = helpers.SetupScene("DeltaFixture", RegionId, 1000, 1000);
            Scene.RegionInfo.EstateSettings.EstateOwner = OwnerId;
            Scene.RegionInfo.EstateSettings.AddEstateManager(ManagerId);

            // The flush's StoreEstateSettings (871) reaches
            // Scene.EstateDataService, which throws with nothing registered.
            var service = RecorderProxy.For<IEstateDataService>((method, args) =>
            {
                switch (method.Name)
                {
                    case "StoreEstateSettings":
                        Stored.Add($"managers={IdList(((EstateSettings)args[0]).EstateManagers)}");
                        return null;
                    case "GetEstatesByOwner":
                        return new List<int>();
                    default:
                        return DefaultValue(method);
                }
            });
            Scene.RegisterModuleInterface<IEstateDataService>(service);

            if (mode != "nomodule")
            {
                var permissions = new DefaultPermissionsModule();
                permissions.Initialise(Config(mode));
                permissions.AddRegion(Scene);
                if (Scene.RequestModuleInterface<IPermissionsModule>() is not DefaultPermissionsModule)
                    throw new InvalidOperationException("DefaultPermissionsModule did not register");
            }

            var estate = new EstateManagementModule();
            estate.Initialise(new IniConfigSource());
            estate.AddRegion(Scene);
            if (Scene.RequestModuleInterface<IEstateModule>() is not EstateManagementModule)
                throw new InvalidOperationException("EstateManagementModule did not register");
            Estate = estate;

            // The worker loop reads Scene.IsRunning (859, 863); the test
            // scene never starts its update loop, so the field is set here.
            mIsRunning = typeof(Scene).GetField("m_isRunning", BindingFlags.NonPublic | BindingFlags.Instance)
                ?? throw new InvalidOperationException("Scene.m_isRunning is gone");
            mIsRunning.SetValue(Scene, true);
            handler = typeof(EstateManagementModule)
                .GetMethod("HandleEstateAccessDeltaRequest", BindingFlags.NonPublic | BindingFlags.Instance)
                ?? throw new InvalidOperationException("HandleEstateAccessDeltaRequest is gone");
            runningDeltaExec = typeof(EstateManagementModule)
                .GetField("runnigDeltaExec", BindingFlags.NonPublic | BindingFlags.Instance)
                ?? throw new InvalidOperationException("runnigDeltaExec is gone");
        }

        /// The permissions module's config: the empty source is enforcement
        /// (`serverside_object_permissions` defaults true, 158), the false
        /// value is the bypass the console reaches (483).
        static IniConfigSource Config(string mode)
        {
            var source = new IniConfigSource();
            if (mode == "bypass")
                source.AddConfig("Permissions").Set("serverside_object_permissions", "false");
            return source;
        }

        /// The recording client: the agent the worker's gates ask, the active
        /// flag the worker checks before it processes (911-912), and the two
        /// sends the manager delta's doors make — the alert (931, 1208, 1219)
        /// and the flush's list reply (889).
        public IClientAPI Client(UUID agent) => RecorderProxy.For<IClientAPI>((method, args) =>
        {
            switch (method.Name)
            {
                case "get_AgentId":
                    return agent;
                case "get_IsActive":
                    return true;
                case "SendAlertMessage":
                    Alerts.Add((string)args[0]);
                    return null;
                case "SendEstateList":
                    Lists.Add($"invoice={args[0]} code={args[1]} ids={IdList((UUID[])args[2])} estate={args[3]}");
                    return null;
                default:
                    return DefaultValue(method);
            }
        });

        /// One delta case: reset the estate and the recording, run the
        /// LLClientView case's outer gate (11149), call the pin's handler,
        /// and read the result after the worker's flush finished. The gate
        /// failure is the silent drop and never reaches the handler; so do
        /// the owner drop (816-817) and the refusals inside the worker
        /// (927-933, 1206-1210, 1214-1221), which the recording shows.
        public string RunDelta(string name, UUID actor, int bits, UUID user, int seed)
        {
            Scene.RegionInfo.EstateSettings.EstateManagers = new[] { ManagerId };
            for (int index = 0; index < seed; index++)
                Scene.RegionInfo.EstateSettings.AddEstateManager(Seeded(index));
            Alerts.Clear();
            Lists.Clear();
            Stored.Clear();

            if (!Scene.Permissions.CanIssueEstateCommand(actor, false))
                return "gate=false";

            var client = Client(actor);
            handler.Invoke(Estate, new object[] { client, InvoiceId, bits, user });

            // The worker flushes after its 500 ms idle TryTake (861) and
            // clears runnigDeltaExec on the way out (901-906). The flag is
            // set inside the handler call (828-835), so polling it is the
            // completion signal; a case that never queued (the owner drop, a
            // gate failure) finds it clear at once.
            var deadline = DateTime.UtcNow.AddSeconds(20);
            while ((bool)runningDeltaExec.GetValue(Estate) && DateTime.UtcNow < deadline)
                Thread.Sleep(10);
            if ((bool)runningDeltaExec.GetValue(Estate))
                throw new TimeoutException($"delta {name} never finished");

            return $"alerts=[{string.Join("|", Alerts)}] lists=[{string.Join("|", Lists)}] " +
                   $"stored=[{string.Join("|", Stored)}] " +
                   $"managers={IdList(Scene.RegionInfo.EstateSettings.EstateManagers)}";
        }
    }

    /// A real `LLClientView` over a `TestLLUDPServer` that records what it is
    /// given to send, built as the pin's own `EstateExperienceReplyTests`
    /// builds it: the server's socket is never started, `SendPacket` only
    /// records, and `CategoriesSent` lines up with `PacketsSent` by index. The
    /// agent and the session are the fixture's, so the recorded `AgentData` is
    /// deterministic; only `TransactionID` is the pin's `UUID.Random()` (6517),
    /// which no observation can pin and the Rust side leaves random too.
    sealed class ReplyClient
    {
        public TestLLUDPServer Server { get; }
        public LLClientView Client { get; }

        readonly List<EstateOwnerMessagePacket> packets = new();

        public ReplyClient()
        {
            var scene = new SceneHelpers().SetupScene("EstateListFixture", RegionId, 1000, 1000);
            Server = new TestLLUDPServer(
                IPAddress.Loopback, 0, 0, new IniConfigSource(), scene.AuthenticateHandler);
            var udpClient = new LLUDPClient(
                Server,
                Server.ThrottleRates,
                Server.Throttle,
                ReplyCircuitCode,
                ReplyAgentId,
                new IPEndPoint(IPAddress.Loopback, 999),
                0,
                0);
            Client = new LLClientView(
                scene,
                Server,
                udpClient,
                new AuthenticateResponse { Authorised = true, LoginInfo = new Login() },
                ReplyAgentId,
                ReplySessionId,
                ReplyCircuitCode);
        }

        /// One call: clear the recording, run the pin's method, and return the
        /// packets it handed the server in order. A send that is not an estate
        /// owner message fails the run rather than disappearing from it.
        public List<EstateOwnerMessagePacket> Send(UUID invoice, int code, UUID[] ids, uint estateId)
        {
            packets.Clear();
            Server.PacketsSent.Clear();
            Server.CategoriesSent.Clear();
            Client.SendEstateList(invoice, code, ids, estateId);
            packets.AddRange(Server.PacketsSent.OfType<EstateOwnerMessagePacket>());
            if (packets.Count != Server.PacketsSent.Count)
            {
                throw new InvalidOperationException(
                    $"SendEstateList handed the server {Server.PacketsSent.Count} packets, "
                    + $"{packets.Count} of them estate owner messages");
            }
            return packets;
        }

        /// The throttle category the packet at `index` went out on (6563).
        public ThrottleOutPacketType Category(int index) => Server.CategoriesSent[index];
    }

    /// The manager add and remove cases (bits 256 and 512, 1212-1261), the
    /// gates' drops, the full list (1214-1221) and the two conversions the
    /// case runs on the fields, in the three worlds.
    static void DeltaCases(List<string> cases, World enforce, World bypass, World nomodule)
    {
        (string World, World Run)[] worlds =
        {
            ("enforce", enforce), ("bypass", bypass), ("nomodule", nomodule),
        };
        foreach ((string world, World run) in worlds)
        {
            cases.Add($"delta {world} owner-adds-new actor=owner bits=256 user=added seed=0 -> {run.RunDelta("owner-adds-new", OwnerId, 256, AddedId, 0)}");
            cases.Add($"delta {world} owner-removes-manager actor=owner bits=512 user=manager seed=0 -> {run.RunDelta("owner-removes-manager", OwnerId, 512, ManagerId, 0)}");
            cases.Add($"delta {world} owner-adds-zero actor=owner bits=256 user=zero seed=0 -> {run.RunDelta("owner-adds-zero", OwnerId, 256, UUID.Zero, 0)}");
            cases.Add($"delta {world} owner-adds-duplicate actor=owner bits=256 user=manager seed=0 -> {run.RunDelta("owner-adds-duplicate", OwnerId, 256, ManagerId, 0)}");
            cases.Add($"delta {world} owner-removes-absent actor=owner bits=512 user=added seed=0 -> {run.RunDelta("owner-removes-absent", OwnerId, 512, AddedId, 0)}");
            cases.Add($"delta {world} owner-both-bits actor=owner bits=768 user=added seed=0 -> {run.RunDelta("owner-both-bits", OwnerId, 768, AddedId, 0)}");
            cases.Add($"delta {world} owner-both-bits-existing actor=owner bits=768 user=manager seed=0 -> {run.RunDelta("owner-both-bits-existing", OwnerId, 768, ManagerId, 0)}");
            cases.Add($"delta {world} owner-no-reply-bit actor=owner bits=1280 user=added seed=0 -> {run.RunDelta("owner-no-reply-bit", OwnerId, 1280, AddedId, 0)}");
            cases.Add($"delta {world} owner-targets-owner actor=owner bits=256 user=owner seed=0 -> {run.RunDelta("owner-targets-owner", OwnerId, 256, OwnerId, 0)}");
            cases.Add($"delta {world} full-list-adds actor=owner bits=256 user=added seed=19 -> {run.RunDelta("full-list-adds", OwnerId, 256, AddedId, 19)}");
            cases.Add($"delta {world} full-list-both-bits actor=owner bits=768 user=manager seed=19 -> {run.RunDelta("full-list-both-bits", OwnerId, 768, ManagerId, 19)}");
        }
        // The actor gates in every world. In the enforcing world the outer
        // gate (11149) drops the stranger and nil before the handler, and
        // the manager passes it but fails the owner-only gate (1206-1210).
        // In bypass the worker's recheck reaches IsGridAdministrator, which
        // returns the bypass value for anyone (641-643), so the stranger
        // commits; nil still dies at the recheck, because IsAdministrator
        // and IsEstateManager each reject the zero id before any bypass
        // (617-619, 674-676) — the divergence docs/found/Q617.md records.
        // The no-module world has no handler for either, and its defaults
        // answer true for everyone, nil included.
        foreach ((string world, World run) in worlds)
        {
            cases.Add($"delta {world} manager-adds actor=manager bits=256 user=added seed=0 -> {run.RunDelta("manager-adds", ManagerId, 256, AddedId, 0)}");
            cases.Add($"delta {world} manager-removes actor=manager bits=512 user=manager seed=0 -> {run.RunDelta("manager-removes", ManagerId, 512, ManagerId, 0)}");
            cases.Add($"delta {world} stranger-adds actor=stranger bits=256 user=added seed=0 -> {run.RunDelta("stranger-adds", StrangerId, 256, AddedId, 0)}");
            cases.Add($"delta {world} nil-adds actor=nil bits=256 user=added seed=0 -> {run.RunDelta("nil-adds", UUID.Zero, 256, AddedId, 0)}");
        }
    }

    /// The two gate calls at the delta's doors, in the three worlds: the
    /// outer gate (`LLClientView.cs` 11149, ownerCommand false) and the
    /// owner-only gate (`EstateManagementModule.cs` 1206, ownerCommand
    /// true). Each world's rows ask in the seeded estate state: the delta
    /// cases leave whatever list their last commit produced, the outer gate
    /// reads the manager list through IsEstateManager (CanIssueEstateCommand,
    /// PermissionsModule.cs 1548-1560), and the Rust replay rebuilds every
    /// gate from the seeded pair, so the reset makes the recording state
    /// what the replay reconstructs. The answers are the same either way
    /// today: the owner-only gate reads only IsEstateOwner, and the manager
    /// rows' membership does not change. The regenerated rows are
    /// byte-identical to the committed fixture.
    static void GateCases(List<string> cases, World enforce, World bypass, World nomodule)
    {
        (string World, World Run)[] worlds =
        {
            ("enforce", enforce), ("bypass", bypass), ("nomodule", nomodule),
        };
        (string Name, UUID Actor)[] actors =
        {
            ("owner", OwnerId), ("manager", ManagerId), ("stranger", StrangerId), ("nil", UUID.Zero),
        };
        foreach ((string world, World run) in worlds)
        {
            run.Scene.RegionInfo.EstateSettings.EstateOwner = OwnerId;
            run.Scene.RegionInfo.EstateSettings.EstateManagers = new[] { ManagerId };
            foreach ((string name, UUID actor) in actors)
            {
                bool outer = run.Scene.Permissions.CanIssueEstateCommand(actor, false);
                bool ownerOnly = run.Scene.Permissions.CanIssueEstateCommand(actor, true);
                cases.Add($"gate {world} {name} outer -> {outer}");
                cases.Add($"gate {world} {name} owner-only -> {ownerOnly}");
            }
        }
    }

    /// The case's parameter 1 (`LLClientView.cs` 11150): `Convert.ToInt16`
    /// on the field. The rows are the conversions the Rust side's i16 rule
    /// mirrors, the manager bits included.
    static void Convert260Cases(List<string> cases)
    {
        foreach (string text in new[]
        {
            "0", "256", "512", "768", "1024", "1280", "-1", "32767", "-32768",
            "32768", "40000", "abc", "", "256.5", " 256 ", "5-",
        })
        {
            string outcome;
            try
            {
                outcome = Convert.ToInt16(text).ToString(CultureInfo.InvariantCulture);
            }
            catch (Exception)
            {
                outcome = "throws";
            }
            cases.Add($"convert260 int16 '{text}' -> {outcome}");
        }
    }

    /// The case's parameter 2 (`LLClientView.cs` 11151): the `UUID(string)`
    /// constructor. Leading ASCII spaces skip, the hyphenated 36 and the
    /// flat 32 spellings build, a tail is ignored, and everything else
    /// throws — the spellings the Rust constructor table replays.
    static void Uuid260Cases(List<string> cases)
    {
        (string Label, string Text)[] rows =
        {
            ("hyphenated", "00000000-0000-0000-0000-00000000002b"),
            ("flat", "0000000000000000000000000000002b"),
            ("leading-spaces", "  00000000-0000-0000-0000-00000000002b"),
            ("tail-ignored", "00000000-0000-0000-0000-00000000002bextra"),
            ("empty", ""),
            ("short-hyphenated", "00000000-0000-0000-0000-00000000002"),
            ("interior-space", "00000000 0000-0000-0000-00000000002b"),
            ("tab", "00000000-0000-0000-0000\t00000000002b"),
            ("braces", "{00000000-0000-0000-0000-00000000002b}"),
            ("urn", "urn:uuid:00000000-0000-0000-0000-00000000002b"),
            // The NUL prefix, spelled without an escape: C#'s `\0` reading
            // beside the digits that follow is exactly the corruption the
            // flat spelling must not carry.
            ("leading-nul", ((char)0).ToString() + "0000000000000000000000000000002b"),
            ("misplaced-dash", "000000000000-0000-0000-0000-00000000002b"),
            ("thirty-three-flat", "0000000000000000000000000000002b3"),
        };
        foreach ((string label, string text) in rows)
        {
            string outcome;
            try
            {
                outcome = new UUID(text).ToString();
            }
            catch (Exception)
            {
                outcome = "throws";
            }
            cases.Add($"uuid260 {label} '{Escape(text)}' -> {outcome}");
        }
    }

    /// The reply's bytes (`LLClientView.SendEstateList`): `Utils.StringToBytes`
    /// on the texts the method and the count parameters carry (6521,
    /// 6530-6553) — the one-argument form appends one NUL terminator to the
    /// non-empty text and leaves the empty field empty, the rule the probe
    /// measured on the assembly and these rows record — and `UUID.GetBytes()`
    /// (6555-6560), the raw 16 bytes the id blocks carry, on the fixed ids
    /// and the shapes the Rust builder's byte order claim rests on.
    static void ParamBytesCases(List<string> cases)
    {
        foreach (string text in new[] { "", "setaccess", "0", "8", "120", "63", "1024", "-1" })
            cases.Add($"param-bytes string '{text}' -> {Convert.ToHexString(Utils.StringToBytes(text))}");
        foreach (string text in new[]
        {
            "00000000-0000-0000-0000-00000000002a",
            "00000000-0000-0000-0000-00000000002b",
            "0000000000000000000000000000002d",
            "ffffffff-ffff-ffff-ffff-ffffffffffff",
            "00000000-0000-0000-0000-000000000000",
            "0e57a7e0-0000-4000-8000-000000000001",
        })
            cases.Add($"param-bytes uuid '{text}' -> {Convert.ToHexString(new UUID(text).GetBytes())}");
    }

    /// The reply's own shape, run on the pin's method rather than rebuilt
    /// from its parts: the four codex values the flush passes (881, 889, 894)
    /// read off the assembly, then the five list shapes on the manager code
    /// and the four bits with the two combinations. Each row is one
    /// `SendEstateList` call and the packets the pin handed the server for it.
    static void EstateListCases(List<string> cases)
    {
        int allow = (int)Constants.EstateAccessCodex.AllowedAccess;
        int groups = (int)Constants.EstateAccessCodex.AllowedGroups;
        int bans = (int)Constants.EstateAccessCodex.EstateBans;
        int managers = (int)Constants.EstateAccessCodex.EstateManagers;
        foreach ((string name, int code) in new[]
        {
            ("AllowedAccess", allow),
            ("AllowedGroups", groups),
            ("EstateBans", bans),
            ("EstateManagers", managers),
        })
        {
            cases.Add($"codex {name} -> {code}");
        }

        var reply = new ReplyClient();
        // The shapes: the empty list the `do` runs once for (6507-6564), one
        // id, the 63 the batch takes whole, the 64 that splits into 63 and 1,
        // and the 127 that runs the loop three times.
        foreach ((string shape, int count) in new[]
        {
            ("empty", 0),
            ("one", 1),
            ("batch63", 63),
            ("split64", 64),
            ("loop127", 127),
        })
        {
            EstateListRows(cases, reply, shape, managers, ReplyIdSeed, count);
        }
        // The bits: which of the four count blocks carries the id count and
        // which three carry "0" (6533-6553), on their own and in the two
        // combinations a reply can carry more than one of.
        foreach ((string shape, int code) in new[]
        {
            ("allow-bit", allow),
            ("groups-bit", groups),
            ("bans-bit", bans),
            ("managers-bit", managers),
            ("allow-and-managers", allow | managers),
            ("all-four-bits", allow | groups | bans | managers),
        })
        {
            EstateListRows(cases, reply, shape, code, ReplyBitIdSeed, 1);
        }
    }

    /// One shape: seed the ids from the word the row names, run the pin's
    /// method, and record the row's inputs and every packet it produced. The
    /// packet's fields are the ones the Rust reply builder writes — the agent
    /// and the echoed invoice, the method bytes, the throttle category and the
    /// reliable flag the circuit copies — and the parameter blocks in order,
    /// as hex, the six-block header first and the id blocks after it.
    static void EstateListRows(
        List<string> cases,
        ReplyClient reply,
        string shape,
        int code,
        int seed,
        int count)
    {
        var ids = new UUID[count];
        for (int index = 0; index < count; index++)
            ids[index] = UUID.Parse($"00000000-0000-0000-0000-{(seed + index):x12}");
        List<EstateOwnerMessagePacket> packets = reply.Send(InvoiceId, code, ids, ReplyEstateId);
        cases.Add(
            $"estate-list {shape} code={code} estate={ReplyEstateId} " +
            $"ids=base={seed:x12},count={count} -> packets={packets.Count}");
        for (int index = 0; index < packets.Count; index++)
        {
            EstateOwnerMessagePacket packet = packets[index];
            cases.Add(
                $"estate-list {shape} packet={index} agent={packet.AgentData.AgentID} " +
                $"invoice={packet.MethodData.Invoice} " +
                $"method={Convert.ToHexString(packet.MethodData.Method)} " +
                $"category={reply.Category(index)} reliable={packet.Header.Reliable} " +
                $"blocks={packet.ParamList.Length} " +
                $"params={string.Join(",", packet.ParamList.Select(block => Convert.ToHexString(block.Parameter)))}");
        }
    }

    /// A seeded manager id for the full-list cases: the fixed ids never
    /// collide with the seeds (0x100..0x112 in the low word).
    static UUID Seeded(int index) => UUID.Parse($"00000000-0000-0000-0000-{(0x100 + index):x12}");

    static string IdList(UUID[] ids) => string.Join(",", ids.Select(id => id.ToString()));

    static object DefaultValue(MethodInfo method) =>
        method.ReturnType.IsValueType ? Activator.CreateInstance(method.ReturnType) : null;

    /// The fixture stays line-oriented and printable: the escapes are the
    /// ones the Rust side's rows carry as literals.
    static string Escape(string text)
    {
        var builder = new StringBuilder();
        foreach (char c in text)
        {
            switch (c)
            {
                case '\\': builder.Append("\\\\"); break;
                case '\'': builder.Append("\\'"); break;
                case (char)0: builder.Append("\\0"); break;
                case '\t': builder.Append("\\t"); break;
                default:
                    if (c < ' ' || c == '\x7f')
                        builder.Append($"\\x{(int)c:x2}");
                    else
                        builder.Append(c);
                    break;
            }
        }
        return builder.ToString();
    }
}

/// The DispatchProxy shape the other oracles' recorders carry: one handler
/// per proxy, the method's own `MethodInfo` so the default branch can answer
/// value types.
public class RecorderProxy : DispatchProxy
{
    public Func<MethodInfo, object[], object> Handler;

    public static T For<T>(Func<MethodInfo, object[], object> handler) where T : class
    {
        T proxy = Create<T, RecorderProxy>();
        ((RecorderProxy)(object)proxy).Handler = handler;
        return proxy;
    }

    protected override object Invoke(MethodInfo method, object[] args) => Handler(method, args);
}
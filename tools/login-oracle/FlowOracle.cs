// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using System.Collections;
using System.Globalization;
using System.IO.Compression;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Services.Connectors.Simulation;
using OpenSim.Services.Interfaces;
using OpenSim.Services.LLLoginService;

// The same alias LLLoginService.cs carries at its line 40: OpenMetaverse has a
// GridRegion of its own and the service's grid recorder answers the interface's.
using GridRegion = OpenSim.Services.Interfaces.GridRegion;

/// <summary>
/// The login service's own flow, recorded from the pinned C# (Q36b, P1.13b).
///
/// <c>fixtures/login</c> proves what the handler and the reply serializer
/// answer; nothing there constructs <c>LLLoginService</c>, so nothing there
/// proves what the service decides. This mode constructs the pin's real
/// service from a <c>[LoginService]</c> shaped config and records three things
/// per case: what the constructor read (startup, <c>LLLoginService.cs</c>
/// 103-297), what the admission answered and in what order it called its
/// services (376-522), and what the catch at 691-696 does when the admission
/// throws.
///
/// The constructor's plugin loads go through <c>ServerUtils.LoadPlugin</c>
/// (<c>ServerUtils.cs</c> 186-292), which takes the config's value as a path
/// handed to <c>Assembly.LoadFrom</c> and answers <c>null</c> — after logging
/// — when nothing public in that assembly implements the interface. The two
/// required keys are checked for <em>length</em> only (237-238), so a config
/// naming a path that holds no plugin lets the constructor finish with nulls,
/// and the services the admission and the continuation read are then
/// installed as <c>DispatchProxy</c> recorders, the shape
/// <c>tools/creator-name-oracle</c>, <c>tools/parcel-props-oracle</c> and
/// <c>tools/oar-parcels-oracle</c> use. Setting the pin's protected fields by
/// reflection departs from the way Robust builds the service and
/// <c>docs/found/Q36b.md</c> records it.
///
/// Q36d added the launch: the admission cases' simulation recorder stands in
/// for the region at the interface, and the launch cases hand the
/// constructor the pin's real <c>SimulationServiceConnector</c> (275,
/// 982-983) so the launch speaks its wire to a loopback sink the case
/// scripts, and record the requests from the wire.
///
/// <c>RegisterCommands</c> (289-293) dereferences <c>MainConsole.Instance</c>,
/// a null static until something sets it (<c>MainConsole.cs</c> 30-39), so a
/// recording console goes in before every construction and the static
/// <c>Initialized</c> flag (53) is cleared, because the pin registers its
/// commands once per process.
///
/// The god-kill's <c>grid_instant_message</c> and the <c>MessageUrl</c>
/// welcome download are real HTTP sends, so both land on a loopback listener
/// this tool runs and the request the pin wrote is recorded from the wire
/// rather than from the service's fields.
/// </summary>
static class FlowOracle
{
    /// <summary>The fixed caller address the recordings carry.</summary>
    const string CallerAddress = "192.0.2.10";

    /// <summary>The agent the account recorder answers for.</summary>
    static readonly UUID AgentId = new("00000000-0000-4000-8000-0000000000aa");

    /// <summary>The scope the account recorder answers for.</summary>
    static readonly UUID ScopeId = new("00000000-0000-4000-8000-0000000000bb");

    /// <summary>The region the grid recorder answers for.</summary>
    static readonly UUID RegionId = new("00000000-0000-4000-8000-0000000000cc");

    /// <summary>The token the authentication recorder answers.</summary>
    static readonly UUID Token = new("00000000-0000-4000-8000-0000000000dd");

    /// <summary>The principal the authentication recorder reports.</summary>
    static readonly UUID RealId = new("00000000-0000-4000-8000-0000000000ee");

    /// <summary>The other scope the mismatch and the unscoped cases use.</summary>
    static readonly UUID OtherScope = new("00000000-0000-4000-8000-0000000000ff");

    /// <summary>The services god agent's principal, <c>Constants.cs</c> 88.</summary>
    static readonly UUID GodAgentId = new("6571e388-6218-4574-87db-f9379718315e");

    // The region ids the Q36c destination cases answer with. Each is distinct
    // so a decision that carried the wrong row — the home where the last was
    // meant, the fallback where the online was — differs from the recording
    // and not merely from another case's output.
    /// <summary>The record's home region, answered by <c>HomeRegionID</c>.</summary>
    static readonly UUID HomeRegionId = new("00000000-0000-4000-8000-0000000000c1");

    /// <summary>The first default region, <c>GetDefaultRegions</c>'s answer.</summary>
    static readonly UUID DefaultRegionId = new("00000000-0000-4000-8000-0000000000c2");

    /// <summary>The first fallback region, <c>GetFallbackRegions</c>'s answer.</summary>
    static readonly UUID FallbackRegionId = new("00000000-0000-4000-8000-0000000000c3");

    /// <summary>The first online region, <c>GetOnlineRegions</c>'s answer.</summary>
    static readonly UUID OnlineRegionId = new("00000000-0000-4000-8000-0000000000c4");

    /// <summary>The region the <c>uri:</c> form names, <c>GetRegionByName</c>'s answer.</summary>
    static readonly UUID NamedRegionId = new("00000000-0000-4000-8000-0000000000c5");

    /// <summary>The one folder the populated skeleton answers.</summary>
    static readonly UUID FolderId = new("00000000-0000-4000-8000-000000000010");

    /// <summary>
    /// The avatar's body item and asset, the two rows the launch failure case
    /// installs on the avatar stub. The pin's own
    /// <c>AvatarData.ToAvatarAppearance</c> converts them
    /// (IAvatarService.cs 297-301), and the backfill gives the skin, hair and
    /// eyes the <c>DefaultWearables</c> entries (428-452).
    /// </summary>
    static readonly UUID AvatarItemId = new("00000000-0000-4000-8000-0000000000d1");
    static readonly UUID AvatarAssetId = new("00000000-0000-4000-8000-0000000000d2");

    /// <summary>The region name the <c>uri:</c> cases carry.</summary>
    const string NamedRegionName = "Recorded Region";

    /// <summary>
    /// The one wall-clock member the god-kill body carries. The pin writes
    /// <c>(uint)Util.UnixTimeSinceEpoch()</c> there (<c>LLLoginService.cs</c>
    /// 1259 through <c>InstantMessageServiceConnector.cs</c> 92) and
    /// <c>Util.UnixTimeSinceEpoch</c> reads <c>DateTime.UtcNow</c>
    /// (<c>Util.cs</c> 1143-1147), so the oracle checks the captured value
    /// against its own clock and substitutes this, the way
    /// <c>fixtures/login</c> fixes <c>seconds_since_epoch</c>.
    /// </summary>
    const string FixedTimestamp = "1796000000";

    /// <summary>How far the captured timestamp may sit from the oracle's clock.</summary>
    const int TimestampWindowSeconds = 600;

    /// <summary>
    /// The <c>[Messaging] MessageKey</c> the escaping case posts, carrying
    /// every character the writer's rule turns on: a carriage return, a line
    /// feed, a tab, the controls XML 1.0 forbids in content that the rule
    /// escapes (vertical tab, form feed, NUL), DEL, a no-break space and the
    /// three characters the entities stand for. The letters fix each
    /// character's position, so a writer that escapes one the pin leaves raw,
    /// or leaves raw one the pin escapes, or spells a reference in another
    /// case, differs from this capture and not merely from another case's
    /// output.
    /// </summary>
    static string ControlMessageKey() => string.Concat(
        'A', (char)13, 'B', (char)10, 'C', (char)9, 'D', (char)11, 'E', (char)12,
        'F', (char)0, 'G', (char)127, 'H', (char)0xA0, 'I', '&', 'J', '<', 'K', '>', 'L');

    /// <summary>
    /// How many characters of the stored welcome message the startup recording
    /// carries. The oversized-download case holds 1 MiB + 1 there and the
    /// fixture stays small, so a longer message is recorded by its byte length,
    /// its digest and its first and last 24 characters, with this prefix.
    /// </summary>
    const int WelcomeTextChars = 256;

    /// <summary>
    /// The protected fields the constructor's reads land in, read back after
    /// every startup case, in the pin's declaration order
    /// (<c>LLLoginService.cs</c> 73-96).
    /// </summary>
    // m_WelcomeMessage is not in this list: the oversized-download case holds
    // a megabyte in it, so it is recorded by its own block below — its byte
    // length, its digest and its first 256 characters — and not in full.
    static readonly string[] StartupFields =
    [
        "m_RequireInventory",
        "m_MinLoginLevel",
        "m_GatekeeperURL",
        "m_AllowRemoteSetLoginLevel",
        "m_MapTileURL",
        "m_ProfileURL",
        "m_OpenIDURL",
        "m_SearchURL",
        "m_AgentAppearanceServiceURL",
        "m_Currency",
        "m_ClassifiedFee",
        "m_MaxAgentGroups",
        "m_DestinationGuide",
        "m_AvatarPicker",
        "m_DeniedMacs",
        "m_DeniedID0s",
        "m_MessageUrl",
        "m_DSTZone",
        "m_allowDuplicatePresences",
        "m_messageKey",
        "m_allowLoginFallbackToAnyRegion",
    ];

    /// <summary>The two compiled client patterns, reported as present or null.</summary>
    static readonly string[] PatternFields = ["m_AllowedClientsRegex", "m_DeniedClientsRegex"];

    /// <summary>
    /// The plugin slots the startup recording reports as loaded or null, in the
    /// pin's constructor order (241-287).
    /// </summary>
    static readonly string[] PluginSlots =
    [
        "m_UserAccountService",
        "m_GridUserService",
        "m_AuthenticationService",
        "m_InventoryService",
        "m_GridService",
        "m_PresenceService",
        "m_AvatarService",
        "m_FriendsService",
        "m_RemoteSimulationService",
        "m_UserAgentService",
        "m_HGInventoryService",
        "m_LibraryService",
        "m_LocalSimulationService",
        "m_GatekeeperConnector",
    ];

    public static int Run(string[] args)
    {
        var writing = args[0] == "flow-generate";
        var fixtures = "";
        var revision = "";
        for (var i = 0; i < args.Length; i++)
        {
            if (args[i] == "--revision" && i + 1 < args.Length)
                revision = args[++i];
            else if (!args[i].StartsWith("--", StringComparison.Ordinal))
                fixtures = args[i];
        }
        if (fixtures.Length == 0 || revision.Length == 0)
        {
            Console.Error.WriteLine("usage: LoginOracle flow-generate|flow-verify <dir> --revision <sha>");
            return 2;
        }

        // BaseHttpServer.HandleRequest sets the en-US culture before it
        // dispatches and every ToString() in the pin follows it. The default
        // culture is set as well because the HttpClient's send runs on a
        // thread-pool thread.
        Culture.SetCurrentCulture();
        Culture.SetDefaultCurrentCulture();
        Console.WriteLine("login flow: oracle runtime " + Environment.Version);

        var outputs = new SortedDictionary<string, byte[]>(StringComparer.Ordinal);
        try
        {
            StartupCases(revision, outputs);
            AdmissionCases(revision, outputs);
            DestinationCases(revision, outputs);
            LaunchCases(revision, outputs);
        }
        finally
        {
            Loopback.StopAll();
        }

        Directory.CreateDirectory(fixtures);
        var failed = false;
        foreach (var (name, bytes) in outputs)
        {
            var path = Path.Combine(fixtures, name);
            if (writing)
            {
                File.WriteAllBytes(path, bytes);
                Console.WriteLine($"login flow: wrote {path}");
            }
            else if (!File.Exists(path) || !File.ReadAllBytes(path).AsSpan().SequenceEqual(bytes))
            {
                Console.Error.WriteLine($"login flow: {name} does not match the pinned C#");
                failed = true;
            }
        }
        if (!writing)
        {
            // A stale file in the directory would be read by the Rust side and
            // compared against nothing, so the directory must hold exactly what
            // this mode produces.
            var found = Directory.EnumerateFiles(fixtures).Select(Path.GetFileName).ToList();
            foreach (var stray in found.Except(outputs.Keys, StringComparer.Ordinal))
                Console.Error.WriteLine($"login flow: stray {stray} in {fixtures}");
            if (found.Count != outputs.Count)
                failed = true;
        }
        return failed ? 1 : 0;
    }

    // ------------------------------------------------------------------
    // startup
    // ------------------------------------------------------------------

    static void StartupCases(string revision, SortedDictionary<string, byte[]> outputs)
    {
        var rows = new List<string>();
        foreach (var (id, rule, build) in StartupDefinitions())
        {
            var (json, notes) = RunStartup(id, rule, build);
            rows.Add(json);
            foreach (var note in notes)
                Console.WriteLine($"login flow: startup {id}: {note}");
        }
        outputs["startup.json"] = Encoding.UTF8.GetBytes(Document(revision, "startup", rows));
        outputs["manifest.txt"] = Encoding.UTF8.GetBytes(Manifest(revision));
    }

    /// <summary>
    /// Each case as the ini text it hands the constructor. The text is what the
    /// fixture records, so the recording carries the config the pin read and
    /// not a transcription of it.
    /// </summary>
    static IEnumerable<(string Id, string Rule, Action<Ini> Build)> StartupDefinitions()
    {
        yield return ("defaults", "the two required keys and nothing else",
            ini => ini.Required());

        yield return ("every-key", "every key the constructor reads, away from its default",
            ini => ini.Required()
                .Set("WelcomeMessage", "Configured welcome")
                .Set("RequireInventory", "false")
                .Set("AllowRemoteSetLoginLevel", "true")
                .Set("MinLoginLevel", "137")
                .Set("MapTileURL", "http://192.0.2.20/tiles")
                .Set("ProfileServerURL", "http://192.0.2.21/profile")
                .Set("OpenIDServerURL", "http://192.0.2.22/openid")
                .Set("SearchURL", "http://192.0.2.23/search")
                .Set("AgentAppearanceServiceURL", "http://192.0.2.24/appearance")
                .Set("Currency", "USD")
                .Set("ClassifiedFee", "L$12")
                .Set("DestinationGuide", "http://192.0.2.25/guide")
                .Set("AvatarPicker", "http://192.0.2.26/picker")
                .Set("AllowLoginFallbackToAnyRegion", "false")
                .Set("AllowedClients", "firestorm")
                .Set("DeniedClients", "eternal")
                .Set("DeniedMacs", "aa:bb")
                .Set("DeniedID0s", "id0-x")
                .Set("DSTZone", "Europe/London")
                .Section("Groups", "MaxAgentGroups", "17")
                .Section("PresenceService", "AllowDuplicatePresences", "true")
                .Section("Messaging", "MessageKey", "grid-key")
                );

        yield return ("access-control-section", "the four access-control texts in [AccessControl] alone",
            ini => ini.Required()
                .Section("AccessControl", "AllowedClients", "firestorm")
                .Set("DeniedClients", "eternal")
                .Set("DeniedMacs", "aa:bb")
                .Set("DeniedID0s", "id0-x")
                );

        yield return ("access-control-both", "both sections hold the key: the later one wins",
            ini => ini.Required()
                .Section("AccessControl", "DeniedMacs", "from-access-control")
                .Set("DeniedMacs", "from-login-service")
                .Section("AccessControl", "DeniedID0s", "id0-ac")
                );

        yield return ("access-control-later-empty", "the later section holds the key with an empty value",
            ini => ini.Required()
                .Section("AccessControl", "DeniedMacs", "from-access-control")
                .Set("DeniedMacs", "")
                );

        yield return ("trailing-slash", "the two normalised URLs, one padded and one already slashed",
            ini => ini.Required()
                .Set("MapTileURL", "  http://192.0.2.30/tiles  ")
                .Set("AgentAppearanceServiceURL", "http://192.0.2.31/appearance/")
                );

        yield return ("appearance-blank", "a whitespace-only appearance URL is emptied, a tile URL is left alone",
            ini => ini.Required()
                .Set("AgentAppearanceServiceURL", "   ")
                .Set("MapTileURL", "   ")
                );

        // No MessageUrl, so nothing downloads and the configured text is what
        // 193 replaces: the ini carries the two characters, Nini keeps them as
        // two characters (the measurement the manifest records for the message
        // key) and the constructor's replacement at 193 turns them into a
        // newline. This is the case that says so from the pin rather than from
        // the port.
        yield return ("configured-welcome", "no MessageUrl, so the configured text answers and 193 replaces its two-character escape",
            ini => ini.Required()
                .Set("WelcomeMessage", "a\\nb")
                );

        yield return ("welcome-downloaded", "the download answers text carrying the two-character escape",
            ini => ini.Required()
                .Set("WelcomeMessage", "Configured welcome")
                .Set("MessageUrl", ini.Welcome("greeting.txt", "Hello\\nWorld\\n"))
                );

        yield return ("welcome-download-failed", "the download cannot connect",
            ini => ini.Required()
                .Set("WelcomeMessage", "Configured welcome")
                .Set("MessageUrl", ini.DeadUrl("greeting.txt"))
                );

        yield return ("welcome-download-empty", "the download answers an empty body",
            ini => ini.Required()
                .Set("WelcomeMessage", "Configured welcome")
                .Set("MessageUrl", ini.Welcome("empty.txt", ""))
                );

        yield return ("welcome-download-oversized", "the download answers a body past Ferroan's login.welcome-bytes bound",
            ini => ini.Required()
                .Set("WelcomeMessage", "Configured welcome")
                .Set("MessageUrl", ini.Welcome("big.txt", OversizedBody()))
                );

        yield return ("groups-presence-messaging", "the three trailing sections",
            ini => ini.Required()
                .Section("Groups", "MaxAgentGroups", "17")
                .Section("PresenceService", "AllowDuplicatePresences", "true")
                .Section("Messaging", "MessageKey", "grid-key")
                );

        yield return ("gatekeeper-sections", "GatekeeperURI in all three sections the pin walks",
            ini => ini.Required()
                .Section("Startup", "GatekeeperURI", "http://192.0.2.40/startup/")
                .Section("Hypergrid", "GatekeeperURI", "http://192.0.2.41/hypergrid/")
                .Set("GatekeeperURI", "http://192.0.2.42/login/")
                );

        yield return ("bad-client-regex", "both client patterns fail to compile",
            ini => ini.Required()
                .Set("AllowedClients", "[unclosed")
                .Set("DeniedClients", "[unclosed")
                );

        yield return ("no-section", "no [LoginService] section at all",
            ini => ini.Section("Elsewhere", "Key", "value"));

        yield return ("missing-service-specs", "the section exists but the account service key is empty",
            ini => ini.Section("LoginService", "AuthenticationService", PluginPath())
                .Set("WelcomeMessage", "Configured welcome")
                );

        // 236-238 is the last read the constructor makes, after GetInt at 123
        // and after the download at 174-193, so a config carrying another
        // faulty read throws that one and not the missing-specifications
        // exception. This is the case that says which one wins.
        yield return ("missing-service-specs-with-a-bad-level",
            "no account service, and a MinLoginLevel Int32.Parse refuses",
            ini => ini.Section("LoginService", "AuthenticationService", PluginPath())
                .Set("MinLoginLevel", "not-a-number")
                .Set("WelcomeMessage", "Configured welcome")
                );

        // The download at 174-193 is not the constructor's last side effect
        // before the throw at 236-238 either: [Groups] MaxAgentGroups reads at
        // 198-201, [PresenceService] AllowDuplicatePresences at 209-213 and
        // [Messaging] MessageKey at 233-235 all come after it, so a config
        // carrying a faulty one of those makes the GET before it refuses. The
        // thrown text alone cannot show that — a constructor that throws stores
        // no welcome field — so `downloads` carries the listener's count.
        yield return ("bad-groups-after-the-download",
            "a [Groups] MaxAgentGroups Int32.Parse refuses, after the download ran",
            ini => ini.Required()
                .Set("MessageUrl", ini.Welcome("greeting.txt", "Hello\\nWorld\\n"))
                .Section("Groups", "MaxAgentGroups", "not-a-number")
                );
    }

    static (string Json, List<string> Notes) RunStartup(string id, string rule, Action<Ini> build)
    {
        var notes = new List<string>();
        var ini = new Ini();
        build(ini);
        // The constructor is handed the text as assembled and the recording
        // carries the masked one: a masked port is a URL that does not resolve
        // and a masked path is a plugin that is not there.
        var raw = ini.Raw();
        var text = ini.Build();

        string thrown = null;
        object service = null;
        // The construction writes one ini per case into the OS temp directory,
        // the way the admission path's Rig does, so this mode keeps its own list
        // and removes it whether the constructor answered or threw. Passing a
        // throwaway list left seventeen files behind per run, and every generate
        // and every verify is a run.
        var temps = new List<string>();
        try
        {
            // No startup case carries a value the ini format cannot hold, so
            // the file is the whole of its config.
            service = Construct(raw, temps, null, []);
        }
        catch (Exception e)
        {
            thrown = Describe(e);
            notes.Add("threw " + thrown);
        }
        finally
        {
            RemoveTemps(temps);
        }

        var builder = new StringBuilder();
        builder.Append("    {\n");
        builder.Append("      \"id\": ").Append(JsonString(id)).Append(",\n");
        builder.Append("      \"rule\": ").Append(JsonString(rule)).Append(",\n");
        builder.Append("      \"config\": ").Append(JsonString(text)).Append(",\n");
        // How many requests the case's own listeners answered. The download at
        // 174-193 is the constructor's one side effect that leaves the process,
        // and a case whose constructor throws stores no field to show it in, so
        // the count is recorded for every case and not only for the four that
        // download: it is what says a GET ran before a later read refused.
        builder.Append("      \"downloads\": ")
            .Append(ini.Drain().Count.ToString(CultureInfo.InvariantCulture)).Append(",\n");
        if (thrown is not null)
        {
            builder.Append("      \"threw\": ").Append(JsonString(thrown)).Append("\n");
        }
        else
        {
            builder.Append("      \"fields\": {\n");
            var lines = new List<string>();
            foreach (var name in StartupFields)
            {
                // Masked on the way out as well as in the config text: the
                // field carries what the pin stored, and for m_MessageUrl that
                // is the listener's real URL.
                var value = Field(service, name);
                lines.Add("        " + JsonString(name) + ": "
                    + JsonValue(value is string stored ? MaskPort(stored) : value));
            }
            foreach (var name in PatternFields)
                lines.Add("        " + JsonString(name) + ": "
                    + JsonString(Field(service, name) is null ? "null" : "Regex"));
            foreach (var name in PluginSlots)
                lines.Add("        " + JsonString(name) + ": " + JsonString(Slot(Field(service, name))));
            builder.Append(string.Join(",\n", lines)).Append("\n      },\n");

            var message = Text(service, "m_WelcomeMessage");
            var cut = message.Length > WelcomeTextChars;
            builder.Append("      \"welcome_bytes\": ")
                .Append(Encoding.UTF8.GetByteCount(message).ToString(CultureInfo.InvariantCulture)).Append(",\n");
            builder.Append("      \"welcome_sha256\": ").Append(JsonString(Sha256(message))).Append(",\n");
            builder.Append("      \"welcome_head\": ").Append(JsonString(Head(message))).Append(",\n");
            builder.Append("      \"welcome_tail\": ").Append(JsonString(Tail(message))).Append(",\n");
            builder.Append("      \"welcome_text\": ")
                .Append(JsonString(cut ? message[..WelcomeTextChars] : message)).Append(",\n");
            builder.Append("      \"welcome_truncated\": ").Append(cut ? "true" : "false").Append("\n");
        }
        builder.Append("    }");
        return (builder.ToString(), notes);
    }

    // ------------------------------------------------------------------
    // admission
    // ------------------------------------------------------------------

    static void AdmissionCases(string revision, SortedDictionary<string, byte[]> outputs)
    {
        var rows = new List<string>();
        var bodies = new SortedDictionary<string, byte[]>(StringComparer.Ordinal);
        var raws = new List<RawCall>();
        foreach (var (id, rule, build) in AdmissionDefinitions())
            rows.Add(RunAdmission(id, rule, build, bodies, raws));
        outputs["admission.json"] = Encoding.UTF8.GetBytes(Document(revision, "admission", rows));
        outputs["god-kill.json"] = Encoding.UTF8.GetBytes(GodKillDocument(revision, raws));
        foreach (var (name, bytes) in bodies)
            outputs[name] = bytes;
    }

    static void DestinationCases(string revision, SortedDictionary<string, byte[]> outputs)
    {
        var rows = new List<string>();
        foreach (var (id, rule, build) in DestinationDefinitions())
        {
            using var rig = new Rig();
            build(rig);
            rows.Add(rig.RunDestination(id, rule));
        }
        outputs["destination.json"] = Encoding.UTF8.GetBytes(Document(revision, "destination", rows));
    }

    // ------------------------------------------------------------------
    // the launch wire (Q36d)
    // ------------------------------------------------------------------

    static void LaunchCases(string revision, SortedDictionary<string, byte[]> outputs)
    {
        var rows = new List<string>();
        foreach (var (id, rule, build) in LaunchDefinitions())
        {
            using var rig = new Rig();
            build(rig);
            rows.Add(rig.RunLaunch(id, rule));
        }
        outputs["launch.json"] = Encoding.UTF8.GetBytes(Document(revision, "launch", rows));
    }

    /// <summary>
    /// The three launch cases: the failure the create's answer scripts, the
    /// retry order through the grid's fallback list, and the uri
    /// start-location's parsed position riding both vector members at an
    /// exponent past the fixed band. All drive the pin's real
    /// <c>LLLoginService</c> over the pin's real connector to the failure
    /// path at 645-651 — the success path past 654 is the reply's row
    /// (P1.13f) — so what the recording carries is the launch's requests, in
    /// the order and the shapes 326 and 132 send them, and the reply the
    /// failure path answers with the launch's own reason.
    /// </summary>
    static IEnumerable<(string Id, string Rule, Action<Rig> Build)> LaunchDefinitions()
    {
        // The access question's success, the create's member failure and the
        // bare `false` that earns the uncompressed retry (139-164).
        const string Answered = "{\"success\": true, \"reason\": \"\"}";
        const string Refused = "{\"success\": false, \"reason\": \"no access\"}";
        const string Bare = "false";

        yield return ("launch-failure-wire",
            "the create's member failure is the attempt's, and the failure reply carries its reason",
            rig =>
            {
                var (sink, _) = rig.WireSim(
                    new WireAnswer(200, "application/json", Answered),
                    new WireAnswer(200, "application/json", Refused));
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(false);
                rig.InventoryPopulated();
                rig.PresenceAgents(0);
                rig.PresenceLogin(true);
                rig.WithAvatar(
                    ("Serial", "42"),
                    ("AvatarHeight", "1.85"),
                    ("BodyItem", AvatarItemId.ToString()),
                    ("BodyAsset", AvatarAssetId.ToString()));
                rig.Start = "home";
                rig.HomeAt(sink);
            });

        yield return ("launch-retry-order",
            "the bare false earns the uncompressed retry, and the fallback relaunch carries ViaRegionID at the same circuit",
            rig =>
            {
                // The primary attempt's question, its compressed create's bare
                // `false`, the uncompressed retry's bare `false` (162-165's
                // `error`), then the relaunch's question and its two bare
                // `false`s — the walk ends refusing, so the reply carries the
                // last attempt's reason.
                var (sink, _) = rig.WireSim(
                    new WireAnswer(200, "application/json", Answered),
                    new WireAnswer(200, "application/json", Bare),
                    new WireAnswer(200, "application/json", Bare),
                    new WireAnswer(200, "application/json", Answered),
                    new WireAnswer(200, "application/json", Bare),
                    new WireAnswer(200, "application/json", Bare));
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(false);
                rig.InventoryPopulated();
                rig.PresenceAgents(0);
                rig.PresenceLogin(true);
                rig.Start = "home";
                rig.HomeAt(sink);
                rig.FallbackSink(sink);
            });

        // The uri branch's parsed coordinates at an exponent past the fixed
        // band in each direction: 0.00001 answers 1e-5f and the twenty-one
        // digits answer 1e20f, both under the regex at 699 and the parse at
        // 811-813, and both ride the question's position (316) and the
        // create's start_pos (AgentCircuitData.cs 214) at the raw float
        // rule's spelling — the recording's own witness for
        // osd-numbers.json's float_to_string rows, and the wire the fold
        // cannot mask: a component spelled by Rust's Display differs in the
        // body's text and in the access question's byte count alike.
        yield return ("launch-uri-position-wire",
            "the uri start-location's parsed coordinates ride both vector members past the fixed band, spelled the raw float rule answers",
            rig =>
            {
                var (sink, _) = rig.WireSim(
                    new WireAnswer(200, "application/json", Answered),
                    new WireAnswer(200, "application/json", Refused));
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(false);
                rig.InventoryPopulated();
                rig.PresenceAgents(0);
                rig.PresenceLogin(true);
                rig.WithAvatar(
                    ("Serial", "42"),
                    ("AvatarHeight", "1.85"),
                    ("BodyItem", AvatarItemId.ToString()),
                    ("BodyAsset", AvatarAssetId.ToString()));
                rig.Start = "uri:Named Region&0.00001&100000000000000000000&30";
                rig.NamedAt(sink, "Named Region", NamedRegionId);
            });
    }

    /// <summary>
    /// The god-kill bodies as the pin posted them, one row per
    /// <c>grid_instant_message</c> the recording made. Each carries the key the
    /// pin read, the two identifiers the body carries, the fixed timestamp, the
    /// posted byte count, the folded body's own count and digest, and the media
    /// type the request head carried, so the Rust side rebuilds the body from
    /// the recorded inputs, compares bytes, and compares the header its own
    /// send writes with the one the pin posted.
    /// </summary>
    static string GodKillDocument(string revision, List<RawCall> raws)
        => Document(revision, "god-kill", raws.Select(GodKillRow).ToList());

    static string GodKillRow(RawCall raw)
    {
        var text = Encoding.UTF8.GetString(raw.Body);
        var folded = FoldPostedBody(raw.Id, raw.Body);
        var foldedBytes = Encoding.UTF8.GetBytes(folded);
        var members = ParseMembers(raw.Id, text, out var method);
        if (method != "grid_instant_message")
            throw new InvalidOperationException(raw.Id + ": the recorded call is not the god-kill");
        var agent = MemberValue(members, "to_agent_id");
        var scope = MemberValue(members, "region_id");
        // The two identifiers the body carries, checked against the recorder's
        // own answers rather than read back out of the body the test rebuilds.
        if (!string.Equals(agent, AgentId.ToString(), StringComparison.Ordinal))
            throw new InvalidOperationException(raw.Id + ": the body's to_agent_id is " + agent
                + ", not the principal the account recorder answers for");
        if (!string.Equals(scope, ScopeId.ToString(), StringComparison.Ordinal))
            throw new InvalidOperationException(raw.Id + ": the body's region_id is " + scope
                + ", not the scope the account recorder answers for");

        var builder = new StringBuilder();
        builder.Append("    {\n");
        builder.Append("      \"id\": ").Append(JsonString(raw.Id)).Append(",\n");
        builder.Append("      \"method\": ").Append(JsonString(method)).Append(",\n");
        builder.Append("      \"content_type\": ")
            .Append(JsonString(raw.ContentType ?? string.Empty)).Append(",\n");
        builder.Append("      \"message_key\": ")
            .Append(raw.Key is null ? "null" : JsonString(raw.Key)).Append(",\n");
        builder.Append("      \"agent\": ").Append(JsonString(agent)).Append(",\n");
        builder.Append("      \"scope\": ").Append(JsonString(scope)).Append(",\n");
        builder.Append("      \"timestamp\": ").Append(JsonString(FixedTimestamp)).Append(",\n");
        builder.Append("      \"bytes\": ")
            .Append(raw.Body.Length.ToString(CultureInfo.InvariantCulture)).Append(",\n");
        builder.Append("      \"folded_bytes\": ")
            .Append(foldedBytes.Length.ToString(CultureInfo.InvariantCulture)).Append(",\n");
        builder.Append("      \"sha256\": ").Append(JsonString(Sha256(folded))).Append(",\n");
        builder.Append("      \"body\": ").Append(JsonString(folded)).Append("\n");
        builder.Append("    }");
        return builder.ToString();
    }

    /// <summary>One member's value text as the posted body spelled it.</summary>
    static string MemberValue(List<KeyValuePair<string, string>> members, string name)
    {
        foreach (var pair in members)
        {
            if (pair.Key != name)
                continue;
            var parts = pair.Value.Split(':', 2);
            return parts.Length > 1 ? parts[1] : string.Empty;
        }
        throw new InvalidOperationException("the posted body carries no " + name + " member");
    }

    static IEnumerable<(string Id, string Rule, Action<Rig> Build)> AdmissionDefinitions()
    {
        // --- the client rules, before any service is read ----------------
        // The two arms of 381-385 are told apart by an anchored pattern: a
        // version carrying a space is checked alone and one without it is
        // checked joined to the channel, so "^firestorm" matches only the
        // first and "^login " only the second.
        yield return ("client-allowed-space", "a version carrying a space is checked alone and matches",
            rig =>
            {
                rig.ClientVersion = "Firestorm 7.2.0";
                rig.Set("AllowedClients", "^firestorm");
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.Inventory(nullSkeleton: false);
            });

        yield return ("client-allowed-joined", "a version without a space is checked joined to the channel and matches",
            rig =>
            {
                rig.ClientVersion = "7.2.0";
                rig.Set("AllowedClients", "^login ");
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.Inventory(nullSkeleton: false);
            });

        yield return ("client-denied-by-allowed-regex", "the joined name does not match the allowed pattern: refused before the account is read",
            rig =>
            {
                rig.ClientVersion = "Viewer 1.0";
                rig.Set("AllowedClients", "^firestorm");
            });

        yield return ("client-denied", "the joined name matches the denied pattern",
            rig =>
            {
                rig.ClientVersion = "7.2.0";
                rig.Set("DeniedClients", "^login ");
                rig.Account(0);
            });

        // Both lists are matched with String.Contains over the whole text
        // (422 and 432), so the configured value carries the refused token
        // inside other text: an equality or a token-splitting implementation
        // would not refuse and would carry on to the account.
        yield return ("denied-mac", "the mac is refused by a substring match over the whole list",
            rig =>
            {
                rig.Set("DeniedMacs", "xx02:00:00:00:00:aayy");
                rig.Account(0);
            });

        yield return ("denied-id0", "the id0 is refused by a substring match over the whole list",
            rig =>
            {
                rig.Set("DeniedID0s", "xxid0-01yy");
                rig.Account(0);
            });

        // --- the account, the level, the god agent and the scope --------
        yield return ("unknown-account", "the account service answers null",
            rig => rig.Account(0, found: false));

        yield return ("low-level", "the account's level is under MinLoginLevel",
            rig =>
            {
                rig.Set("MinLoginLevel", "9");
                rig.Account(4);
            });

        yield return ("god-agent", "the principal is the services god agent",
            rig => rig.Account(200, principal: GodAgentId));

        yield return ("scope-mismatch", "the request's scope is one the account is not in",
            rig =>
            {
                rig.Account(0);
                rig.Request(OtherScope);
            });

        yield return ("scope-unscoped-account", "an account whose scope is zero is in every scope",
            rig =>
            {
                rig.Account(0, scope: UUID.Zero);
                rig.Request(OtherScope);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.Inventory(nullSkeleton: false);
            });

        yield return ("scope-zero", "a zero request scope takes the account's own",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.Inventory(nullSkeleton: false);
            });

        // --- the credential rule ----------------------------------------
        yield return ("wrong-password", "the authentication service answers an empty token",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate("", UUID.Zero);
            });

        yield return ("clear-password", "a clear password: the recorded call carries the stripped prefix",
            rig =>
            {
                rig.Passwd = "secret";
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.Inventory(nullSkeleton: false);
            });

        yield return ("double-marker-password", "a password already carrying the marker twice: exactly three characters come off",
            rig =>
            {
                rig.Passwd = "$1$$1$abc";
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.Inventory(nullSkeleton: false);
            });

        yield return ("token-not-a-uuid", "the token does not parse as a UUID",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate("not-a-uuid", RealId);
            });

        // 490-495 reads the token with OpenMetaverse's UUID.TryParse, and the
        // grammar `new UUID(string)` takes — the one request-credentials.json
        // records for the braced refusal — refuses the forms the uuid crate
        // would accept. This is the case that says which grammar TryParse
        // follows, so the port is not left guessing between the two.
        yield return ("braced-token", "the token is a UUID in the braced form",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate("{00000000-0000-4000-8000-0000000000dd}", RealId);
            });

        yield return ("urn-token", "the token is a UUID in the urn:uuid: form",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate("urn:uuid:00000000-0000-4000-8000-0000000000dd", RealId);
            });

        // --- the duplicate-presence branch -------------------------------
        yield return ("stale-online-flag", "the record says online with no presence session: it is cleared and the login proceeds",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true);
                rig.PresenceAgents(0);
                rig.Inventory(nullSkeleton: false);
            });

        yield return ("live-session", "a live session: the god-kill is posted to the region and the login is refused",
            rig =>
            {
                // The message key comes from [Messaging] (233-235), so the
                // posted body carries the conditional member.
                rig.Section("Messaging", "MessageKey", "grid-key");
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true);
                rig.PresenceAgents(1);
                rig.Region(listener: true);
            });

        // The converter's own seventeen members (its initializer assigns
        // region_id twice, at 94 and 101, so the hashtable holds it once) and
        // the connector's eighteenth, which the converter's caller adds.
        yield return ("live-session-no-message-key", "with no [Messaging] key the posted body carries seventeen members",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true);
                rig.PresenceAgents(1);
                rig.Region(listener: true);
            });

        // The body's one free-text member, with every character the writer's
        // rule turns on. [Messaging] MessageKey (233-235) is config-sourced
        // text and the ini format is line-based, so the key goes in on the
        // loaded config source: Nini-core 0.9.2.16 keeps a raw carriage return
        // and a raw tab inside a value but refuses a line feed, and the
        // measurement is in Ini.Memory's comment and in the manifest.
        yield return ("live-session-message-key-controls", "the posted key carries every character the writer's escaping turns on",
            rig =>
            {
                rig.Memory("Messaging", "MessageKey", ControlMessageKey());
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true);
                rig.PresenceAgents(1);
                rig.Region(listener: true);
            });

        yield return ("live-session-dead-region", "the region's ServerURI cannot be connected to",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true);
                rig.PresenceAgents(1);
                rig.Region(dead: true);
            });

        yield return ("live-session-null-region", "the grid service answers no region for the record's LastRegionID",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true);
                rig.PresenceAgents(1);
                rig.Region(nullRegion: true);
            });

        // 511's test is `Online && !LastRegionID.IsZero()`, and every recorded
        // record above answers a region, so this is the case that reaches the
        // other half: online, a session present so 502's staleness test fails,
        // and a nil LastRegionID so 511's fails too and the login goes on past
        // the branch to the inventory gate.
        yield return ("live-session-nil-last-region", "the record is online with a nil LastRegionID, so 511's test fails and the login goes past the duplicate-presence branch",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true, nilRegion: true);
                rig.PresenceAgents(1);
                rig.Inventory(nullSkeleton: false);
            });

        // 502 and 511 both open with `guinfo is not null`, and every recorded case
        // above answers a record, so this is the first conjunct's own case: the
        // grid-user service answers no record at all, both branches are skipped
        // whole and the login goes on to the inventory gate the way the nil-region
        // case does. The pin makes no LoggedOut call and posts no god-kill, and
        // that is what Ferroan's `None` path has to answer — until now it was
        // answered only by Ferroan's own unit test.
        yield return ("live-session-null-grid-user", "the grid-user service answers no record, so 502's `guinfo is not null` fails and the branch is skipped whole",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true, nullRow: true);
                rig.PresenceAgents(1);
                rig.Inventory(nullSkeleton: false);
            });

        yield return ("allow-duplicate-presences", "the [PresenceService] key turns duplicate presences on, so the branch is skipped whole",
            rig =>
            {
                rig.Section("PresenceService", "AllowDuplicatePresences", "true");
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true);
                rig.PresenceAgents(1);
                rig.Inventory(nullSkeleton: false);
            });

        // --- the exception path -----------------------------------------
        yield return ("exception-null-skeleton", "the skeleton is null and RequireInventory is off, so the count at 540 throws",
            rig =>
            {
                rig.Set("RequireInventory", "false");
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.Inventory(nullSkeleton: true);
            });

        yield return ("exception-store-refuses", "the account service throws, which is the store's refusal",
            rig => rig.RefuseAccount());

        // --- the continuation past 522 (Q36c, P1.13c) -------------------
        // The inventory gate (524-533), the skeleton fetch (539-546), the
        // presence login (548-562), the home region (564-598), the destination
        // call and its null path (600-621) and the Godlike join (627-628). The
        // destination decision itself is recorded in destination.json, driven
        // through the pin's own method; these are the cases whose outcome the
        // admission answers before the launch consumes the decision.

        // 527's gate reads the service's presence and not the skeleton, so the
        // case installs no inventory recorder at all: the constructor's
        // LoadPlugin answered null (ServerUtils.cs 186-292) and the gate
        // refuses before the fetch at 539 is reached.
        yield return ("inventory-no-service", "no inventory service and RequireInventory on: the gate at 527 refuses before the fetch",
            rig =>
            {
                rig.WithoutInventory();
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
            });

        // 540's test is `(RequireInventory && skel is null) || skel.Count == 0`.
        // The case above (exception-null-skeleton) is the null with the flag
        // off, which throws on the count; this is the null with the flag on,
        // which the first conjunct refuses. Together the two pin the
        // precedence the port has to read.
        yield return ("inventory-null-skeleton", "the skeleton is null and RequireInventory on: the first conjunct of 540 refuses",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.Inventory(nullSkeleton: true);
            });

        // 553-561: the presence login answers false, which refuses with
        // GridProblem. Every case recorded before Q36c stopped at the skeleton
        // and never reached the presence login.
        yield return ("presence-login-fails", "the presence login answers false: GridProblem at 560",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.InventoryPopulated();
                rig.PresenceLogin(false);
            });

        // 804-808's null guard is dead — Regex.Match does not return null — so
        // a start location matching none of the three forms reaches the parse
        // at 811-813 with the empty coordinate group and throws there. The
        // catch at 691-696 answers InternalError, not the null the log line at
        // 806 suggests. These two are the cases that tell the dead guard from a
        // real one: a port that honoured the guard would answer GridProblem
        // through the null path at 607-615 instead.
        yield return ("destination-plain-string", "a start location matching no form: the parse throws and the catch answers InternalError",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.InventoryPopulated();
                rig.PresenceLogin(true);
                rig.Start = "somewhere";
            });

        yield return ("destination-absent-start", "an absent start location: the same throw through the empty coordinate group",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.InventoryPopulated();
                rig.PresenceLogin(true);
                rig.Start = "";
            });

        // 600-621: the destination call answered null, so 609 logs the agent
        // out and 614 refuses with GridProblem. The @-bearing uri is the
        // cheapest way to a null destination that still reaches the call.
        yield return ("destination-uri-at-sign-logs-out", "the uri answers no destination: LogoutAgent at 609 then GridProblem at 614",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.InventoryPopulated();
                rig.PresenceLogin(true);
                rig.Start = "uri:Region@host&128&130&30";
            });

        // 592-598: the grid-user service answered null, so the admission
        // fabricates an empty record and the home branch reads it. The
        // fabricated record's HomeRegionID is nil, so no fetch runs and the
        // defaults and the alternative are both empty: the destination is null
        // and the login refuses. The GetDefaultRegions and GetFallbackRegions
        // calls are what tell the fabrication from the pinfo-null path at 723,
        // which would have returned before either call.
        yield return ("fabricated-grid-user", "the grid-user service answers null: the fabricated record, no defaults and no alternative, GridProblem",
            rig =>
            {
                rig.Account(0);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: true, nullRow: true);
                rig.InventoryPopulated();
                rig.PresenceLogin(true);
                rig.Start = "home";
            });

        // 627-628: a level-200 account joins Godlike to the flags. The join is
        // not observable through a reply — the launch consumes the flags — so
        // the case installs a simulation service and the CreateAgent call at
        // 1161 records them: ViaLogin | ViaHome | Godlike, 672. The launch
        // then fails (CreateAgent answers false) and the reply is the
        // launch-failure LLFailedLoginResponse, which P1.13d owns.
        yield return ("godlike-flag", "a level-200 account: the Godlike bit reaches CreateAgent's flags",
            rig =>
            {
                rig.Account(200);
                rig.Authenticate(Token.ToString(), RealId);
                rig.GridUserInfo(online: false);
                rig.HomeRegion();
                rig.InventoryPopulated();
                rig.PresenceLogin(true);
                rig.WithSim();
                rig.Start = "home";
            });

        // --- SetLevel and the console -----------------------------------
        yield return ("set-level", "SetLevel with a level-200 account and a token that parses",
            rig =>
            {
                rig.Set("AllowRemoteSetLoginLevel", "true");
                rig.Account(200);
                rig.Authenticate(Token.ToString(), RealId);
                rig.SetLevelCall = true;
            });

        yield return ("set-level-gated", "SetLevel with AllowRemoteSetLoginLevel off",
            rig =>
            {
                rig.Account(200);
                rig.SetLevelCall = true;
            });

        yield return ("set-level-user-not-found", "SetLevel for an account that does not exist",
            rig =>
            {
                rig.Set("AllowRemoteSetLoginLevel", "true");
                rig.Account(200, found: false);
                rig.SetLevelCall = true;
            });

        yield return ("set-level-low", "SetLevel for an account under level 200",
            rig =>
            {
                rig.Set("AllowRemoteSetLoginLevel", "true");
                rig.Account(3);
                rig.SetLevelCall = true;
            });

        yield return ("set-level-bad-token", "SetLevel whose authentication answers an empty token",
            rig =>
            {
                rig.Set("AllowRemoteSetLoginLevel", "true");
                rig.Account(200);
                rig.Authenticate("", UUID.Zero);
                rig.SetLevelCall = true;
            });

        // 333–336 reads the token through `UUID.TryParse`, the same grammar the
        // admission's 489 reads it through, so the braced and the `urn:` forms
        // are refused here too and the level is not set. A port that parses the
        // token with a library grammar wider than OpenMetaverse's would set the
        // level and answer `success = true` (a bool, 349) where the pin answers
        // `success = "false"` (a string, 305–308).
        yield return ("set-level-braced-token", "SetLevel whose authentication answers a braced UUID",
            rig =>
            {
                rig.Set("AllowRemoteSetLoginLevel", "true");
                rig.Account(200);
                rig.Authenticate("{00000000-0000-4000-8000-0000000000dd}", RealId);
                rig.SetLevelCall = true;
            });

        yield return ("set-level-urn-token", "SetLevel whose authentication answers a urn:uuid: token",
            rig =>
            {
                rig.Set("AllowRemoteSetLoginLevel", "true");
                rig.Account(200);
                rig.Authenticate("urn:uuid:00000000-0000-4000-8000-0000000000dd", RealId);
                rig.SetLevelCall = true;
            });

        yield return ("console-commands", "the three console commands through the handler the constructor registered",
            rig =>
            {
                rig.Set("MinLoginLevel", "25");
                rig.Account(0);
                rig.ConsoleDrive = true;
            });
    }

    /// <summary>
    /// The destination cases: one per branch of <c>FindDestination</c>
    /// (701-898) and per fallback the alternative walks (900-914). Each drives
    /// the pin's own method by reflection — the decision the launch consumes is
    /// not observable through a reply — and records the destination, the
    /// <c>where</c>, the position, the lookAt and the flags beside the calls
    /// the method made. The two start locations that match no branch (a plain
    /// string and an absent one) are admission cases: they answer
    /// <c>InternalError</c> through the catch at 691-696, which is the reply
    /// the row names, and not decisions at all.
    /// </summary>
    static IEnumerable<(string Id, string Rule, Action<Rig> Build)> DestinationDefinitions()
    {
        // --- the home branch (720-752) ----------------------------------
        yield return ("home-with-home", "the record's home region is set and the grid answers it: the home position, look and ViaHome",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.HomeRegion();
                rig.Start = "home";
            });

        yield return ("home-without-defaults", "no home region and default regions: the first default, where safe, ViaRegionID",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.DefaultRegions(Row(DefaultRegionId, "Default Region"));
                rig.Start = "home";
            });

        yield return ("home-without-alternative", "no home region, no defaults and a fallback region: the fallback, where safe",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.DefaultRegions();
                rig.FallbackRegions(Row(FallbackRegionId, "Fallback Region"));
                rig.Start = "home";
            });

        // --- the last branch (753-792) ----------------------------------
        yield return ("last-with-region", "the record's last region is set and the grid answers it: the last position and look, no flag beyond ViaLogin",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.LastRegion(256, 256);
                rig.Start = "last";
            });

        // 786-787 clamps X and Y into 0.5..size-0.5. The position sits past
        // both edges of a 512x256 region, so the clamp turns 600 into 511.5
        // and -5 into 0.5, and the Z the clamp never touches stays 30.
        yield return ("last-clamp-edges", "the last position past the region's sizes: clamped to 0.5 and size-0.5 on both axes",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.LastRegion(512, 256);
                rig.LastPosition(new Vector3(600f, -5f, 30f), new Vector3(0.5f, 0.25f, 0));
                rig.Start = "last";
            });

        // 763's test is `LastRegionID.Equals(UUID.Zero) || (region =
        // GetRegionByUUID(...)) == null`. The nil half short-circuits before
        // the fetch; the next case is the fetch-answers-null half.
        yield return ("last-without-defaults", "the record's last region is nil: no fetch, the first default, where safe",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false, nilRegion: true);
                rig.DefaultRegions(Row(DefaultRegionId, "Default Region"));
                rig.Start = "last";
            });

        yield return ("last-region-unfetchable", "the last region is set but the grid answers no row: the fetch runs, the defaults answer",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.DefaultRegions(Row(DefaultRegionId, "Default Region"));
                rig.Start = "last";
            });

        yield return ("last-without-alternative", "no last region, no defaults and a fallback region: the fallback, where safe",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false, nilRegion: true);
                rig.DefaultRegions();
                rig.FallbackRegions(Row(FallbackRegionId, "Fallback Region"));
                rig.Start = "last";
            });

        // 791: with neither defaults nor alternative the method answers null
        // with `where` still "last" — the pin sets "safe" only inside the
        // not-null test at 776 — and the flags stay ViaLogin. The flag is off
        // so the walk ends at the empty fallback list and the online read at
        // 908 is not reached; the flag-on walk is `fallback-online-order`.
        yield return ("last-without-nothing", "no last region, no defaults and no alternative: null with where still last",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false, nilRegion: true);
                rig.Set("AllowLoginFallbackToAnyRegion", "false");
                rig.DefaultRegions();
                rig.FallbackRegions();
                rig.Start = "last";
            });

        // --- the uri branch (775-892) -----------------------------------
        yield return ("uri-by-name", "the uri form names a region the grid knows: that region, where url, the parsed position",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.NamedRegion(NamedRegionName, NamedRegionId);
                rig.Start = "uri:Recorded Region&128.5&130.25&30";
            });

        yield return ("uri-unknown-defaults", "the uri names a region the grid does not know and defaults answer: the first default, where safe",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.DefaultRegions(Row(DefaultRegionId, "Default Region"));
                rig.Start = "uri:Unknown Region&128.5&130.25&30";
            });

        yield return ("uri-unknown-alternative", "the uri names an unknown region, no defaults and a fallback: the fallback, where safe",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.DefaultRegions();
                rig.FallbackRegions(Row(FallbackRegionId, "Fallback Region"));
                rig.Start = "uri:Unknown Region&128.5&130.25&30";
            });

        // 847-851: an @-bearing name is answered "no longer supported" and the
        // method returns null. The position is already parsed (811-813 runs
        // before the name is read), so the decision carries it.
        yield return ("uri-at-sign", "the uri names a region with an @: no longer supported, null with the parsed position",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.Start = "uri:Region@host&128&130&30";
            });

        // --- FindAlternativeRegion (900-914) ----------------------------
        // 902's fallback list first, then 906's flag and 908's online list.
        // The order is the recording: a fallback the grid answers stops the
        // walk before the online read, and the flag off stops it before that.
        yield return ("fallback-online-order", "no defaults, an empty fallback list and the flag on: the online regions answer, after the fallback read",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.Set("AllowLoginFallbackToAnyRegion", "true");
                rig.DefaultRegions();
                rig.FallbackRegions();
                rig.OnlineRegions(Row(OnlineRegionId, "Online Region"));
                rig.Start = "home";
            });

        // 906's flag off: the walk ends at the empty fallback list and 908's
        // online read is not reached, so the home branch answers null with
        // `where` still "home" and the flags stay ViaLogin. The online list is
        // configured and not answered, which is what tells the flag apart from
        // an empty online list.
        yield return ("fallback-online-flag-off", "no defaults, an empty fallback list and the flag off: null with where still home and no online read",
            rig =>
            {
                rig.Account(0);
                rig.GridUserInfo(online: false);
                rig.Set("AllowLoginFallbackToAnyRegion", "false");
                rig.DefaultRegions();
                rig.FallbackRegions();
                rig.OnlineRegions(Row(OnlineRegionId, "Online Region"));
                rig.Start = "home";
            });
    }

    static string RunAdmission(string id, string rule, Action<Rig> build,
        SortedDictionary<string, byte[]> bodies, List<RawCall> raws)
    {
        using var rig = new Rig();
        build(rig);
        return rig.Run(id, rule, bodies, raws);
    }

    /// <summary>
    /// One <c>grid_instant_message</c> POST, as the writer emitted it. The body
    /// is the posted bytes and not a re-rendering, because the rendering reads
    /// every value through <c>InnerText</c>, which decodes a character
    /// reference back to the character it names. <see cref="ContentType"/> is
    /// the media type the listener received, which the Rust side compares
    /// against the header its own send writes.
    /// </summary>
    sealed record RawCall(string Id, string Key, byte[] Body, string ContentType);

    // ------------------------------------------------------------------
    // the rig
    // ------------------------------------------------------------------

    /// <summary>One case's config, its recorders, its listeners and its drive.</summary>
    sealed class Rig : IDisposable
    {
        // Every admission case needs the two required keys, so they are in the
        // config before the case is built and a case that wants them absent
        // says so by clearing one.
        readonly Ini m_ini = new Ini().Required();
        readonly Recorders m_recorders = new();
        readonly List<string> m_temps = [];

        public string First = "Fixture";
        public string Last = "Resident";
        public string Passwd = "secret";
        public string Start = "last";
        public UUID RequestScope = UUID.Zero;
        public string ClientVersion = "Firestorm 7.2.0";
        public string Channel = "login";
        public string Mac = "02:00:00:00:00:aa";
        public string Id0 = "id0-01";
        public int SetLevelValue = 137;
        public bool SetLevelCall;
        public bool ConsoleDrive;

        public Rig Set(string key, string value)
        {
            m_ini.Set(key, value);
            return this;
        }

        /// <summary>A key in a section other than <c>[LoginService]</c>.</summary>
        public Rig Section(string name, string key, string value)
        {
            m_ini.Section(name, key, value);
            return this;
        }

        /// <summary>
        /// A row the case installs on the loaded config source rather than into
        /// the ini text, for a value the line-based format cannot carry. See
        /// <see cref="Ini.Memory"/>; the recording carries the row beside the
        /// ini text as <c>config_memory</c>.
        /// </summary>
        public Rig Memory(string name, string key, string value)
        {
            m_ini.Memory(name, key, value);
            return this;
        }

        public Rig Account(int level, bool found = true, UUID? principal = null, UUID? scope = null)
        {
            m_recorders.Account.Answer(level, found, principal ?? AgentId, scope ?? ScopeId);
            return this;
        }

        public Rig Authenticate(string token, UUID realId)
        {
            m_recorders.Auth.Answer(token, realId);
            return this;
        }

        public Rig RefuseAccount()
        {
            m_recorders.Account.Refuses = true;
            return this;
        }

        public Rig GridUserInfo(bool online, bool nilRegion = false, bool nullRow = false)
        {
            m_recorders.GridUser.Answer(online);
            if (nilRegion)
            {
                m_recorders.GridUser.AnswerNilRegion();
            }
            if (nullRow)
            {
                m_recorders.GridUser.AnswerNull();
            }
            return this;
        }

        public Rig PresenceAgents(int count)
        {
            m_recorders.Presence.Answer(count);
            return this;
        }

        public Rig Inventory(bool nullSkeleton)
        {
            m_recorders.Inventory.Answer(nullSkeleton);
            return this;
        }

        /// <summary>
        /// The case installed no inventory recorder, so the pin's
        /// <c>m_InventoryService</c> stays the null <c>LoadPlugin</c> answered
        /// and 527's gate reads it with <c>RequireInventory</c> on.
        /// </summary>
        public Rig WithoutInventory()
        {
            m_recorders.InventoryInstalled = false;
            return this;
        }

        /// <summary>A skeleton past 540's count test, so the login goes on.</summary>
        public Rig InventoryPopulated()
        {
            m_recorders.Inventory.AnswerPopulated();
            return this;
        }

        /// <summary>What 553's <c>LoginAgent</c> answers; false refuses at 560.</summary>
        public Rig PresenceLogin(bool success)
        {
            m_recorders.Presence.AnswerLoginAgent(success);
            return this;
        }

        /// <summary>
        /// The record's home region set, and the row the grid answers for it.
        /// 573's test turns on the id and 582's fetch on the row.
        /// </summary>
        public Rig HomeRegion()
        {
            m_recorders.GridUser.AnswerHome(HomeRegionId);
            m_recorders.Grid.Answer(Row(HomeRegionId, "Home Region"));
            return this;
        }

        /// <summary>
        /// The record's last position and look, for the clamp case whose
        /// position sits past the region's own sizes.
        /// </summary>
        public Rig LastPosition(Vector3 position, Vector3 lookAt)
        {
            m_recorders.GridUser.AnswerLast(position, lookAt);
            return this;
        }

        /// <summary>
        /// The last region's row, with the sizes 786-787 clamps against. The
        /// god-kill cases reach the same id through <see cref="Region"/>.
        /// </summary>
        public Rig LastRegion(int sizeX, int sizeY)
        {
            m_recorders.Grid.Answer(Row(RegionId, "Recorded Region", sizeX, sizeY));
            return this;
        }

        public Rig DefaultRegions(params GridRegion[] regions)
        {
            m_recorders.Grid.AnswerDefaults(regions.ToList());
            return this;
        }

        public Rig FallbackRegions(params GridRegion[] regions)
        {
            m_recorders.Grid.AnswerFallback(regions.ToList());
            return this;
        }

        public Rig OnlineRegions(params GridRegion[] regions)
        {
            m_recorders.Grid.AnswerOnline(regions.ToList());
            return this;
        }

        /// <summary>The region 820's <c>GetRegionByName</c> answers.</summary>
        public Rig NamedRegion(string name, UUID id)
        {
            m_recorders.Grid.AnswerByName(name, Row(id, name));
            return this;
        }

        /// <summary>
        /// The region the <c>uri:</c> form names at the sink, so the launch
        /// posts to it the way <see cref="HomeAt"/> answers the home decision
        /// (Q36d's launch case drives the uri branch).
        /// </summary>
        public Rig NamedAt(Loopback sink, string name, UUID id)
        {
            m_recorders.Grid.AnswerByName(name, SinkRow(id, name, sink));
            return this;
        }

        /// <summary>
        /// The case handed the constructor a simulation service, so the launch
        /// runs and the flags 627-628 left reach <c>CreateAgent</c>'s log line.
        /// </summary>
        public Rig WithSim()
        {
            m_recorders.SimInstalled = true;
            return this;
        }

        /// <summary>
        /// The case handed the constructor the pin's real simulation
        /// connector, so the launch speaks the connector's wire to the sink
        /// and the recording carries the requests from the wire (Q36d). The
        /// returned sink is the row's <c>ServerURI</c>: the connector
        /// concatenates it directly (312, 122) and the grid store's URI
        /// carries the trailing slash, so the root is the value as it stands.
        /// </summary>
        public (Loopback Sink, List<WireAnswer> Script) WireSim(params WireAnswer[] script)
        {
            m_recorders.WireSim = true;
            var answers = script.ToList();
            m_recorders.Sim.Script = answers;
            var loop = m_ini.Listener();
            loop.Responder = ScriptResponder(answers);
            loop.Start();
            return (loop, answers);
        }

        /// <summary>
        /// The case installed the avatar service with these rows, so the
        /// fetch at 633-636 runs and is recorded, and the circuit carries the
        /// pin's own conversion of them (Q36d).
        /// </summary>
        public Rig WithAvatar(params (string Key, string Value)[] rows)
        {
            m_recorders.AvatarInstalled = true;
            m_recorders.Avatar.Rows(rows);
            return this;
        }

        /// <summary>
        /// The record's home set and the home row pointed at the sink: the
        /// destination the "home" start decision answers is a row the launch
        /// posts to (Q36d).
        /// </summary>
        public Rig HomeAt(Loopback sink)
        {
            m_recorders.GridUser.AnswerHome(HomeRegionId);
            m_recorders.Grid.Answer(SinkRow(HomeRegionId, "Home Region", sink));
            return this;
        }

        /// <summary>
        /// The grid's fallback list a single row pointed at the same sink, so
        /// the relaunch at 1003 reaches it (Q36d).
        /// </summary>
        public Rig FallbackSink(Loopback sink)
        {
            m_recorders.Grid.AnswerFallback([SinkRow(FallbackRegionId, "Fallback Region", sink)]);
            return this;
        }

        /// <summary>A recorded row whose <c>ServerURI</c> is the sink's root.</summary>
        static GridRegion SinkRow(UUID id, string name, Loopback sink)
        {
            var region = Row(id, name);
            region.ServerURI = sink.Root();
            return region;
        }

        public Rig Request(UUID scope)
        {
            RequestScope = scope;
            return this;
        }

        public Rig Region(bool listener = false, bool dead = false, bool nullRegion = false)
        {
            if (nullRegion)
            {
                m_recorders.Grid.Answer(null);
                return this;
            }
            var region = new GridRegion();
            if (listener)
            {
                var loop = m_ini.Listener();
                loop.Responder = _ => new Loopback.Reply(200, "text/xml", Encoding.UTF8.GetBytes(
                    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<methodResponse><params><param>"
                    + "<value><struct><member><name>success</name><value><string>TRUE</string></value>"
                    + "</member></struct></value></param></params></methodResponse>"));
                loop.Start();
                region.ServerURI = loop.Root();
            }
            else if (dead)
            {
                region.ServerURI = Loopback.DeadRoot();
            }
            region.RegionID = RegionId;
            region.RegionName = "Recorded Region";
            m_recorders.Grid.Answer(region);
            return this;
        }

        /// <summary>A row for a case whose construction the pin refused.</summary>
        static string Thrown(string id, string rule, string text, string thrown)
        {
            var builder = new StringBuilder();
            builder.Append("    {\n");
            builder.Append("      \"id\": ").Append(JsonString(id)).Append(",\n");
            builder.Append("      \"rule\": ").Append(JsonString(rule)).Append(",\n");
            builder.Append("      \"config\": ").Append(JsonString(text)).Append(",\n");
            builder.Append("      \"threw\": ").Append(JsonString(thrown)).Append("\n");
            builder.Append("    }");
            return builder.ToString();
        }

        public string Run(string id, string rule, SortedDictionary<string, byte[]> bodies,
            List<RawCall> raws)
        {
            // As the pin reads it, and as the fixture records it.
            var raw = m_ini.Raw();
            var text = m_ini.Build();
            object service;
            try
            {
                service = Construct(raw, m_temps, m_recorders, m_ini.MemoryRows);
            }
            catch (Exception e)
            {
                // A construction the pin refuses is recorded like any other
                // outcome, so one bad case cannot take the run with it.
                return Thrown(id, rule, text, Describe(e));
            }
            var console = (ConsoleProxy)(object)MainConsole.Instance;
            object reply;
            var http = new List<string>();
            if (SetLevelCall)
            {
                reply = ((ILoginService)service).SetLevel(First, Last, Passwd, SetLevelValue,
                    new IPEndPoint(IPAddress.Parse(CallerAddress), 50000));
            }
            else if (ConsoleDrive)
            {
                reply = DriveConsole(console, service);
            }
            else
            {
                reply = ((ILoginService)service).Login(First, Last, Passwd, Start, RequestScope,
                    ClientVersion, Channel, Mac, Id0,
                    new IPEndPoint(IPAddress.Parse(CallerAddress), 50000));
                // The key the pin read, beside the bytes it posted: the body's
                // own message_key member is the pin's spelling of it and not the
                // input, so the recording carries the input too.
                var key = Field(service, "m_messageKey") as string;
                foreach (var received in m_ini.Drain())
                    http.Add(Capture(received, bodies, raws, id, key));
            }

            var builder = new StringBuilder();
            builder.Append("    {\n");
            builder.Append("      \"id\": ").Append(JsonString(id)).Append(",\n");
            builder.Append("      \"rule\": ").Append(JsonString(rule)).Append(",\n");
            builder.Append("      \"config\": ").Append(JsonString(text)).Append(",\n");
            if (m_ini.MemoryRows.Count > 0)
            {
                // The rows the ini format could not carry, recorded beside the
                // text it did carry, because the pin read both.
                builder.Append("      \"config_memory\": [\n");
                builder.Append(string.Join(",\n", m_ini.MemoryRows.Select(row =>
                    "        " + JsonObj(
                        ("section", JsonString(row.Section)),
                        ("key", JsonString(row.Key)),
                        ("value", JsonString(row.Value)))))).Append("\n      ],\n");
            }
            builder.Append("      \"request\": {\n");
            builder.Append("        \"first_name\": ").Append(JsonString(First)).Append(",\n");
            builder.Append("        \"last_name\": ").Append(JsonString(Last)).Append(",\n");
            builder.Append("        \"passwd\": ").Append(JsonString(Passwd)).Append(",\n");
            builder.Append("        \"start\": ").Append(JsonString(Start)).Append(",\n");
            builder.Append("        \"scope_id\": ").Append(JsonString(RequestScope.ToString())).Append(",\n");
            builder.Append("        \"client_version\": ").Append(JsonString(ClientVersion)).Append(",\n");
            builder.Append("        \"channel\": ").Append(JsonString(Channel)).Append(",\n");
            builder.Append("        \"mac\": ").Append(JsonString(Mac)).Append(",\n");
            builder.Append("        \"id0\": ").Append(JsonString(Id0)).Append(",\n");
            builder.Append("        \"client_ip\": ").Append(JsonString(CallerAddress + ":50000")).Append("\n");
            builder.Append("      },\n");
            builder.Append("      \"reply\": ").Append(JsonString(Describe(reply))).Append(",\n");
            if (SetLevelCall)
            {
                // 347: `m_MinLoginLevel = level` is the only thing SetLevel
                // stores and the reply does not carry it, so the recording
                // carries the stored value beside the reply. A drive the pin
                // refuses leaves the configured value alone, which is the
                // other half of the same reading: 450 admits or refuses the
                // admission on this field, so what SetLevel leaves in it is
                // observable behaviour and not an internal.
                builder.Append("      \"min_login_level\": ")
                    .Append(JsonString(Convert.ToString(
                        Field(service, "m_MinLoginLevel"), CultureInfo.InvariantCulture)))
                    .Append(",\n");
            }
            AppendStubs(builder);
            builder.Append("      \"commands\": [\n");
            builder.Append(string.Join(",\n", console.Commands.Select(Line))).Append("\n      ],\n");
            builder.Append("      \"calls\": [\n");
            builder.Append(string.Join(",\n", m_recorders.Log.Lines.Select(Line))).Append("\n      ],\n");
            builder.Append("      \"http\": [\n");
            builder.Append(string.Join(",\n", http.Select(Line))).Append("\n      ],\n");
            builder.Append("      \"console\": [\n");
            builder.Append(string.Join(",\n", (console.Driven.Count > 0 ? console.Driven : console.Outputs)
                .Select(Line))).Append("\n      ]\n");
            builder.Append("    }");
            return builder.ToString();
        }

        /// <summary>
        /// The stubs block, shared by the admission and the destination cases:
        /// what every recorder was configured to answer, and whether the case
        /// installed the inventory and simulation services at all.
        /// </summary>
        void AppendStubs(StringBuilder builder)
        {
            builder.Append("      \"stubs\": {\n");
            builder.Append("        \"account\": ").Append(m_recorders.Account.Describe()).Append(",\n");
            builder.Append("        \"auth\": ").Append(m_recorders.Auth.Describe()).Append(",\n");
            builder.Append("        \"grid_user\": ").Append(m_recorders.GridUser.Describe()).Append(",\n");
            builder.Append("        \"avatar\": ").Append(m_recorders.Avatar.Describe(m_recorders.AvatarInstalled)).Append(",\n");
            builder.Append("        \"region\": ").Append(m_recorders.Grid.Describe()).Append(",\n");
            builder.Append("        \"presence\": ").Append(m_recorders.Presence.Describe()).Append(",\n");
            builder.Append("        \"inventory\": ").Append(m_recorders.Inventory.Describe(m_recorders.InventoryInstalled)).Append(",\n");
            builder.Append("        \"sim\": ").Append(m_recorders.Sim.Describe(m_recorders.SimInstalled, m_recorders.WireSim)).Append("\n");
            builder.Append("      },\n");
        }

        /// <summary>
        /// One destination case: the pin's own <c>FindDestination</c> (701-898),
        /// invoked by reflection with the inputs the admission would have handed
        /// it, and the decision it answered recorded beside the calls it made.
        ///
        /// The decision is not observable through a <c>Login</c> reply — the
        /// launch consumes it and the reply carries the launch's outcome — so
        /// the destination cases drive the method directly. The inputs are built
        /// the way the admission builds them: the account from the account
        /// stub's configured answer (442-448), the record from the grid-user
        /// stub's (497-498, fabricated at 592-598 when it answers null), and
        /// the home through the grid stub's <c>GetRegionByUUID</c> (577-590),
        /// which runs as a recorded call exactly as the pin's does. The first
        /// two are built without a call because the admission's own calls are
        /// already recorded in <c>admission.json</c>; the scope is the one
        /// 464-479 resolves.
        /// </summary>
        public string RunDestination(string id, string rule)
        {
            var raw = m_ini.Raw();
            var text = m_ini.Build();
            object service;
            try
            {
                service = Construct(raw, m_temps, m_recorders, m_ini.MemoryRows);
            }
            catch (Exception e)
            {
                return Thrown(id, rule, text, Describe(e));
            }

            var account = m_recorders.Account.Build(First, Last)
                ?? throw new InvalidOperationException(id + ": the drive needs an account");
            var scope = RequestScope != UUID.Zero ? RequestScope : account.ScopeID;
            var fetched = m_recorders.GridUser.Build(account.PrincipalID.ToString());
            var pinfo = fetched ?? m_recorders.GridUser.Fabricated();
            GridRegion home = null;
            if (pinfo.HomeRegionID != UUID.Zero)
                home = m_recorders.Grid.GetRegionByUUID(scope, pinfo.HomeRegionID);

            var method = typeof(LLLoginService).GetMethod("FindDestination",
                BindingFlags.NonPublic | BindingFlags.Instance)
                ?? throw new InvalidOperationException("LLLoginService has no FindDestination");
            // The six inputs and the five outs, in the signature's order. The
            // session the admission generated (367) is an input the method
            // never reads (701-898), so the drive passes the zero UUID.
            var args = new object?[]
            {
                account, scope, pinfo, UUID.Zero, Start, home, null, null, null, null, null,
            };
            var destination = method.Invoke(service, args);

            var builder = new StringBuilder();
            builder.Append("    {\n");
            builder.Append("      \"id\": ").Append(JsonString(id)).Append(",\n");
            builder.Append("      \"rule\": ").Append(JsonString(rule)).Append(",\n");
            builder.Append("      \"config\": ").Append(JsonString(text)).Append(",\n");
            builder.Append("      \"request\": {\n");
            builder.Append("        \"first_name\": ").Append(JsonString(First)).Append(",\n");
            builder.Append("        \"last_name\": ").Append(JsonString(Last)).Append(",\n");
            builder.Append("        \"start\": ").Append(JsonString(Start)).Append(",\n");
            builder.Append("        \"scope_id\": ").Append(JsonString(scope.ToString())).Append(",\n");
            builder.Append("        \"client_ip\": ").Append(JsonString(CallerAddress + ":50000")).Append("\n");
            builder.Append("      },\n");
            AppendStubs(builder);
            // The decision the method answered: the six inputs went in, the
            // five outs and the return came back. The gatekeeper is the pin's
            // `out` at 712 and is null at this pin; the flags are the uint the
            // launch carries, before the Godlike join the caller applies.
            var decision = JsonObj(
                ("destination", destination is null ? "null" : RegionRow((GridRegion)destination)),
                ("gatekeeper", args[6] is null ? "null" : RegionRow((GridRegion)args[6])),
                ("where", JsonString((string)args[7])),
                ("position", JsonString(VectorText((Vector3)args[8]))),
                ("look_at", JsonString(VectorText((Vector3)args[9]))),
                ("flags", ((uint)(TeleportFlags)args[10]).ToString(CultureInfo.InvariantCulture)));
            builder.Append("      \"decision\": ").Append(decision).Append(",\n");
            builder.Append("      \"calls\": [\n");
            builder.Append(string.Join(",\n", m_recorders.Log.Lines.Select(Line))).Append("\n      ]\n");
            builder.Append("    }");
            return builder.ToString();
        }

        /// <summary>
        /// One launch case (Q36d): the pin's real <c>LLLoginService</c> over
        /// the case's config, the pin's real connector at 275 and 982-983, and
        /// the <c>Login</c> driven to the launch. The cases script the launch
        /// to fail on purpose: the success path past 654 is the reply's row
        /// (P1.13f) and its construction drags the friends, gesture and
        /// response stubs in with it, so the recording's evidence is the
        /// failure path — the requests the sink received, in order, with the
        /// bodies folded over the members nothing outside fixes — and the
        /// reply 645-651 answers, with its three members.
        /// </summary>
        public string RunLaunch(string id, string rule)
        {
            var raw = m_ini.Raw();
            var text = m_ini.Build();
            object service;
            try
            {
                service = Construct(raw, m_temps, m_recorders, m_ini.MemoryRows);
            }
            catch (Exception e)
            {
                return Thrown(id, rule, text, Describe(e));
            }
            var reply = ((ILoginService)service).Login(First, Last, Passwd, Start, RequestScope,
                ClientVersion, Channel, Mac, Id0,
                new IPEndPoint(IPAddress.Parse(CallerAddress), 50000));
            var wire = new List<string>();
            foreach (var received in m_ini.Drain())
                wire.Add(WireCapture(received));

            var builder = new StringBuilder();
            builder.Append("    {\n");
            builder.Append("      \"id\": ").Append(JsonString(id)).Append(",\n");
            builder.Append("      \"rule\": ").Append(JsonString(rule)).Append(",\n");
            builder.Append("      \"config\": ").Append(JsonString(text)).Append(",\n");
            builder.Append("      \"request\": {\n");
            builder.Append("        \"first_name\": ").Append(JsonString(First)).Append(",\n");
            builder.Append("        \"last_name\": ").Append(JsonString(Last)).Append(",\n");
            builder.Append("        \"passwd\": ").Append(JsonString(Passwd)).Append(",\n");
            builder.Append("        \"start\": ").Append(JsonString(Start)).Append(",\n");
            builder.Append("        \"scope_id\": ").Append(JsonString(RequestScope.ToString())).Append(",\n");
            builder.Append("        \"client_version\": ").Append(JsonString(ClientVersion)).Append(",\n");
            builder.Append("        \"channel\": ").Append(JsonString(Channel)).Append(",\n");
            builder.Append("        \"mac\": ").Append(JsonString(Mac)).Append(",\n");
            builder.Append("        \"id0\": ").Append(JsonString(Id0)).Append(",\n");
            builder.Append("        \"client_ip\": ").Append(JsonString(CallerAddress + ":50000")).Append("\n");
            builder.Append("      },\n");
            builder.Append("      \"reply\": ").Append(JsonString(Describe(reply))).Append(",\n");
            builder.Append("      \"reply_members\": ").Append(ReplyMembers(reply)).Append(",\n");
            AppendStubs(builder);
            builder.Append("      \"calls\": [\n");
            builder.Append(string.Join(",\n", m_recorders.Log.Lines.Select(Line))).Append("\n      ],\n");
            builder.Append("      \"wire\": [\n");
            builder.Append(string.Join(",\n", wire)).Append("\n      ]\n");
            builder.Append("    }");
            return builder.ToString();
        }

        /// <summary>
        /// The three commands, through the handler the pin registered, and the
        /// console text each one wrote. The order matters for <c>login text</c>:
        /// the pin prints the message it was typed and only then replaces the
        /// escape (1218-1223), so the printed line and the stored message differ.
        /// </summary>
        static string DriveConsole(ConsoleProxy console, object service)
        {
            foreach (var command in new[]
                     {
                         new[] { "login", "level", "137" },
                         new[] { "login", "level", "not-a-number" },
                         new[] { "login", "reset" },
                         new[] { "login", "text", "typed\\nstored" },
                         new[] { "login", "level" },
                         new[] { "login", "text" },
                         new[] { "login", "unknown" },
                     })
            {
                console.Driven.Add("--- " + string.Join(" ", command));
                console.Invoke(command);
                console.Driven.AddRange(console.TakeOutputs());
            }
            console.Driven.Add("--- state");
            // The stored message is written raw, not re-escaped: the console
            // line above carries the two-character sequence the operator typed
            // (1218-1223 prints before it replaces) and the stored one carries
            // the real newline, and JsonString tells the two apart — \n for a
            // newline, \\n for a backslash and an n.
            var stored = Text(service, "m_WelcomeMessage");
            console.Driven.Add("welcome=" + stored);
            console.Driven.Add("welcome_length="
                + stored.Length.ToString(CultureInfo.InvariantCulture));
            console.Driven.Add("min_login_level=" + Convert.ToString(Field(service, "m_MinLoginLevel"),
                CultureInfo.InvariantCulture));
            return "console";
        }

        public void Dispose()
        {
            m_ini.Stop();
            RemoveTemps(m_temps);
        }
    }

    // ------------------------------------------------------------------
    // the ini builder
    // ------------------------------------------------------------------

    /// <summary>
    /// Builds the ini text a case hands the constructor. The text is the
    /// fixture's record of the config, so it is written exactly as assembled
    /// and loaded from a file the way Robust loads one. Rows are grouped by
    /// section in first-appearance order, because a real ini does not repeat a
    /// section header and the pin's own precedence comes from the sections
    /// array at <c>LLLoginService.cs</c> 142, not from the file's order.
    /// </summary>
    sealed class Ini
    {
        readonly List<(string Section, string Key, string Value)> m_rows = [];
        readonly List<(string Section, string Key, string Value)> m_memory = [];
        readonly List<Loopback> m_listeners = [];

        /// <summary>
        /// The rows the case installs on the loaded config source rather than
        /// writes into the ini text, for a value the ini format cannot carry.
        /// The file is line-based: Nini-core 0.9.2.16 keeps a raw carriage
        /// return and a raw tab inside a value — a file row <c>MessageKey =
        /// A</c>, CR, <c>B</c> reads back as the two letters around the CR —
        /// but refuses a line feed: a quoted value throws <c>IniException:
        /// Expected closing quote</c>, a backslash and an <c>n</c> stay two
        /// characters, a leading line feed breaks the assignment and a
        /// trailing carriage return is trimmed. <see cref="Construct"/> sets
        /// these on the <c>IConfig</c> the pin reads at 233-235 after the
        /// load and before the constructor runs, so the value the pin reads is
        /// the one recorded here and not a transcription of it.
        /// </summary>
        public Ini Memory(string name, string key, string value)
        {
            m_memory.Add((name, key, value));
            return this;
        }

        /// <summary>The in-memory rows, in the order the case added them.</summary>
        public IReadOnlyList<(string Section, string Key, string Value)> MemoryRows => m_memory;

        /// <summary>The two keys the constructor requires (237-238).</summary>
        public Ini Required() => Set("UserAccountService", PluginPath())
            .Set("AuthenticationService", PluginPath());

        /// <summary>A key in <c>[LoginService]</c>.</summary>
        public Ini Set(string key, string value) => Section("LoginService", key, value);

        /// <summary>
        /// A key in a named section. The pin reads three of its settings from
        /// sections of their own — <c>MaxAgentGroups</c> from <c>[Groups]</c>
        /// (199-201), <c>AllowDuplicatePresences</c> from <c>[PresenceService]</c>
        /// (209-213) and <c>MessageKey</c> from <c>[Messaging]</c> (233-235) —
        /// and the four access-control texts are walked over
        /// <c>[AccessControl]</c> then <c>[LoginService]</c> (142-172), so a
        /// case that means to set one names the section it went to. The section
        /// is per call and not sticky, because a sticky one silently moves a
        /// later <c>[LoginService]</c> key into the section before it.
        /// </summary>
        public Ini Section(string name, string key, string value)
        {
            m_rows.Add((name, key, value));
            return this;
        }

        /// <summary>The text the recording carries: no host-local port or path.</summary>
        public string Build() => MaskAssembly(MaskPort(Raw()));

        /// <summary>
        /// The text exactly as assembled, with the listener's real port and the
        /// plugin's real path. This is what the constructor is handed: masking
        /// either would make the pin download from a URL that does not resolve
        /// and load a plugin that is not there.
        /// </summary>
        public string Raw()
        {
            var builder = new StringBuilder();
            foreach (var name in m_rows.Select(row => row.Section).Distinct(StringComparer.Ordinal))
            {
                builder.Append('[').Append(name).Append(']').Append('\n');
                foreach (var (_, key, value) in m_rows.Where(row => row.Section == name))
                    builder.Append(key).Append(" = ").Append(value).Append('\n');
            }
            return builder.ToString();
        }

        /// <summary>A loopback listener serving one fixed body, and its URL.</summary>
        public string Welcome(string path, string body)
        {
            var loop = new Loopback();
            loop.Responder = _ => new Loopback.Reply(200, "text/plain", Encoding.UTF8.GetBytes(body));
            loop.Start();
            m_listeners.Add(loop);
            return loop.Url(path);
        }

        public Loopback Listener()
        {
            var loop = new Loopback();
            m_listeners.Add(loop);
            return loop;
        }

        public string DeadUrl(string path) => Loopback.DeadRoot() + path;

        public List<Loopback.Received> Drain()
        {
            var held = new List<Loopback.Received>();
            foreach (var loop in m_listeners)
                held.AddRange(loop.Drain());
            return held;
        }

        public void Stop()
        {
            foreach (var loop in m_listeners)
                loop.Stop();
        }
    }

    // ------------------------------------------------------------------
    // the stubs
    // ------------------------------------------------------------------

    /// <summary>The recorders one case's service is installed with.</summary>
    sealed class Recorders
    {
        public readonly CallLog Log = new();
        public readonly AccountStub Account;
        public readonly AuthStub Auth;
        public readonly GridUserStub GridUser;
        public readonly GridStub Grid;
        public readonly PresenceStub Presence;
        public readonly InventoryStub Inventory;
        public readonly SimStub Sim;
        public readonly AvatarStub Avatar;

        /// <summary>
        /// The case installed no inventory recorder, so the pin's
        /// <c>m_InventoryService</c> stays the null the constructor's
        /// <c>LoadPlugin</c> answered (ServerUtils.cs 186-292) and 527's gate
        /// reads it. The recording carries the state beside the stub's answers,
        /// because the gate turns on it and not on the skeleton.
        /// </summary>
        public bool InventoryInstalled = true;

        /// <summary>
        /// The case handed the constructor a simulation service, so the launch
        /// at 982-994 runs and the flags 627-628 left the decision with reach
        /// <c>CreateAgent</c>'s log line.
        /// </summary>
        public bool SimInstalled;

        /// <summary>
        /// The case handed the constructor the pin's real
        /// <c>SimulationServiceConnector</c> instead of the stub, so the
        /// launch speaks the connector's wire to the case's sink (Q36d).
        /// </summary>
        public bool WireSim;

        /// <summary>
        /// The case installed the avatar service the continuation's fetch
        /// reads (633-636), with the rows its <c>GetAppearance</c> converts.
        /// </summary>
        public bool AvatarInstalled;

        public Recorders()
        {
            Account = new AccountStub(Log);
            Auth = new AuthStub(Log);
            GridUser = new GridUserStub(Log);
            Grid = new GridStub(Log);
            Presence = new PresenceStub(Log);
            Inventory = new InventoryStub(Log);
            Sim = new SimStub(Log);
            Avatar = new AvatarStub(Log);
        }

        public void Install(object service)
        {
            Set(service, "m_UserAccountService", Account.Proxy(Log));
            Set(service, "m_AuthenticationService", Auth.Proxy(Log));
            Set(service, "m_GridUserService", GridUser.Proxy(Log));
            Set(service, "m_GridService", Grid.Proxy(Log));
            Set(service, "m_PresenceService", Presence.Proxy(Log));
            if (InventoryInstalled)
                Set(service, "m_InventoryService", Inventory.Proxy(Log));
            if (AvatarInstalled)
                Set(service, "m_AvatarService", Avatar.Proxy(Log));
        }
    }

    abstract class Stub
    {
        protected readonly CallLog Log;

        protected Stub(CallLog log, string Label)
        {
            Log = log;
            this.Label = Label;
        }

        public string Label { get; }

        public abstract object Proxy(CallLog log);

        protected string Sig(string name, params string[] parts)
            => Label + "." + name + "(" + string.Join(", ", parts) + ")";
    }

    sealed class CallLog
    {
        readonly List<string> m_lines = [];
        public IReadOnlyList<string> Lines => m_lines;
        public void Add(string line) => m_lines.Add(line);
    }

    sealed class AccountStub : Stub
    {
        int m_level;
        bool m_found = true;
        UUID m_principal = AgentId;
        UUID m_scope = ScopeId;
        public bool Refuses;

        public AccountStub(CallLog log) : base(log, "IUserAccountService") { }

        public AccountStub Answer(int level, bool found, UUID principal, UUID scope)
        {
            m_level = level;
            m_found = found;
            m_principal = principal;
            m_scope = scope;
            return this;
        }

        /// <summary>What the case configured this stub to answer.</summary>
        public string Describe() => JsonObj(
            ("found", m_found ? "true" : "false"),
            ("level", m_level.ToString(CultureInfo.InvariantCulture)),
            ("principal", JsonString(m_principal.ToString())),
            ("scope", JsonString(m_scope.ToString())),
            ("refuses", Refuses ? "true" : "false"));

        public override object Proxy(CallLog log) => Recorder.For<IUserAccountService>(log, this);

        public UserAccount GetUserAccount(UUID scopeID, string firstName, string lastName)
        {
            Log.Add(Sig("GetUserAccount", Render(scopeID), Render(firstName), Render(lastName)));
            return Build(firstName, lastName);
        }

        /// <summary>
        /// The record the stub answers, without the call. The destination drive
        /// builds its input from the configured answer the way the admission
        /// does at 442-448, and the admission's own call is already recorded in
        /// <c>admission.json</c>.
        /// </summary>
        public UserAccount Build(string firstName, string lastName)
        {
            if (Refuses)
                throw new InvalidOperationException("the account service refuses");
            if (!m_found)
                return null;
            return new UserAccount
            {
                PrincipalID = m_principal,
                ScopeID = m_scope,
                UserLevel = m_level,
                FirstName = firstName,
                LastName = lastName,
                Email = "fixture@example.test",
            };
        }
    }

    sealed class AuthStub : Stub
    {
        string m_token = "";
        UUID m_realId = UUID.Zero;

        public AuthStub(CallLog log) : base(log, "IAuthenticationService") { }

        public void Answer(string token, UUID realId)
        {
            m_token = token;
            m_realId = realId;
        }

        /// <summary>What the case configured this stub to answer.</summary>
        public string Describe() => JsonObj(
            ("token", JsonString(m_token)),
            ("real_id", JsonString(m_realId.ToString())));

        public override object Proxy(CallLog log) => Recorder.For<IAuthenticationService>(log, this);

        /// <summary>
        /// The three-argument form, which <c>SetLevel</c> calls at
        /// <c>LLLoginService.cs</c> 333 and which takes no <c>out</c>. It is
        /// recorded under its own name so the recording shows which form the
        /// admission and <c>SetLevel</c> each reach.
        /// </summary>
        public string Authenticate(UUID principalID, string password, int lifetime)
        {
            Log.Add(Sig("Authenticate", Render(principalID), Render(password),
                lifetime.ToString(CultureInfo.InvariantCulture)));
            return m_token;
        }

        public string Authenticate(UUID principalID, string password, int lifetime, out UUID realID)
        {
            realID = m_realId;
            Log.Add(Sig("Authenticate", Render(principalID), Render(password),
                lifetime.ToString(CultureInfo.InvariantCulture), "out realID=" + Render(realID)));
            return m_token;
        }
    }

    sealed class GridUserStub : Stub
    {
        bool m_online;
        bool m_nilRegion;
        bool m_null;

        // The home fields 564-598 reads and 726-732 carries into the decision.
        // The home position and look differ from both the fabricated row's
        // (128, 128, 30) / (0, 0, 0) and the defaults' (128, 128, 0) / (0, 1,
        // 0), so a decision that carried the wrong pair differs from the
        // recording.
        UUID m_homeRegion = UUID.Zero;
        readonly Vector3 m_homePosition = new(127.5f, 129.25f, 31f);
        readonly Vector3 m_homeLookAt = new(0.5f, 0.25f, 0f);

        // The last position and look the 753-792 branch reads. The defaults
        // match every case recorded before Q36c; the clamp case answers its
        // own pair through AnswerLast.
        Vector3 m_lastPosition = new(128.5f, 130.25f, 30f);
        Vector3 m_lastLookAt = new(0f, 1f, 0f);

        public GridUserStub(CallLog log) : base(log, "IGridUserService") { }

        public void Answer(bool online) => m_online = online;

        /// <summary>
        /// The record's <c>LastRegionID</c> is nil. 511's test is
        /// <c>Online &amp;&amp; !LastRegionID.IsZero()</c>, so this is the half of
        /// the duplicate-presence branch no recorded case reached until now:
        /// every other record answers a region.
        /// </summary>
        public void AnswerNilRegion() => m_nilRegion = true;

        /// <summary>
        /// The grid-user service answers no record at all. 502 and 511 both open
        /// with <c>guinfo is not null</c>, so this is the first conjunct of the
        /// duplicate-presence branch and the only one no recorded case reached
        /// before now: every other case answers a row, one of them a nil region.
        /// </summary>
        public void AnswerNull() => m_null = true;

        /// <summary>
        /// The record's <c>HomeRegionID</c>. 573's test is
        /// <c>HomeRegionID.IsZero()</c>, so the zero default is the "no home
        /// set" half and a set id is the fetch half at 577-590.
        /// </summary>
        public void AnswerHome(UUID homeRegion) => m_homeRegion = homeRegion;

        /// <summary>
        /// The record's last position and look, which 783-789 carries into the
        /// decision and clamps. The clamp case answers a position past the
        /// region's own sizes so the clamp at 786-787 has an edge to turn.
        /// </summary>
        public void AnswerLast(Vector3 position, Vector3 lookAt)
        {
            m_lastPosition = position;
            m_lastLookAt = lookAt;
        }

        /// <summary>The region the record answers, nil when the case asked for nil.</summary>
        UUID LastRegion() => m_nilRegion ? UUID.Zero : RegionId;

        /// <summary>
        /// What the case configured this stub to answer. A case whose record is
        /// null carries <c>null: true</c> and nothing else, the marker
        /// <c>login_flow.rs</c> reads and the same word <c>GridStub</c> uses for
        /// the same answer; every other case answers a row and carries no such
        /// field, so the other rows' <c>stubs</c> block does not move. This stub
        /// carries no <c>answered</c> key, which in <c>GridStub</c> means "the
        /// case never configured the stub" and would say the opposite here.
        /// </summary>
        public string Describe() => m_null
            ? JsonObj(("null", "true"))
            : JsonObj(
                ("online", m_online ? "true" : "false"),
                ("last_region", JsonString(LastRegion().ToString())),
                ("last_position", JsonString(VectorText(m_lastPosition))),
                ("last_look_at", JsonString(VectorText(m_lastLookAt))),
                ("home_region", JsonString(m_homeRegion.ToString())),
                ("home_position", JsonString(VectorText(m_homePosition))),
                ("home_look_at", JsonString(VectorText(m_homeLookAt))));

        public override object Proxy(CallLog log) => Recorder.For<IGridUserService>(log, this);

        public GridUserInfo GetGridUserInfo(string userID)
        {
            Log.Add(Sig("GetGridUserInfo", Render(userID)));
            return Build(userID);
        }

        /// <summary>
        /// The record the stub answers, without the call. The destination drive
        /// builds its input from the configured answer the way the admission
        /// does at 497-498.
        /// </summary>
        public GridUserInfo Build(string userID)
        {
            if (m_null)
            {
                // 502 and 511 both open with `guinfo is not null`, so this is the
                // answer that skips both branches whole: no LoggedOut, no god-kill
                // POST, and the admission goes on to the skeleton fetch at 539,
                // which this case answers empty and the pin refuses at 545.
                return null;
            }
            return new GridUserInfo
            {
                UserID = userID,
                Online = m_online,
                LastRegionID = LastRegion(),
                LastPosition = m_lastPosition,
                LastLookAt = m_lastLookAt,
                HomeRegionID = m_homeRegion,
                HomePosition = m_homePosition,
                HomeLookAt = m_homeLookAt,
            };
        }

        /// <summary>
        /// The row 592-598 fabricates when the fetch answered null:
        /// <c>new GridUserInfo()</c> with both positions set to
        /// <c>(128, 128, 30)</c>, the struct's own defaults elsewhere. The
        /// admission runs the fabrication before it calls FindDestination, so
        /// the drive runs it too and the two read the same record.
        /// </summary>
        public GridUserInfo Fabricated()
        {
            var info = new GridUserInfo
            {
                LastPosition = new Vector3(128, 128, 30),
            };
            info.HomePosition = info.LastPosition;
            return info;
        }

        public bool LoggedOut(string userID, UUID sessionID, UUID regionID,
            Vector3 lastPosition, Vector3 lastLookAt)
        {
            Log.Add(Sig("LoggedOut", Render(userID), Render(sessionID), Render(regionID),
                Render(lastPosition), Render(lastLookAt)));
            return true;
        }
    }

    sealed class GridStub : Stub
    {
        // The lookups 564-598, 726-792 and 815-846 make. Each dictionary is
        // keyed by what the pin asked for, so an id or a name no case
        // configured answers null — the pin's own service answers null for a
        // region it does not know, and 731's, 766's and 821's tests read that
        // null. The three lists answer what the stub was configured to answer
        // and null when it was not: the pin's service builds its lists and
        // never answers null, so the null is the oracle's own "never asked",
        // and 735's, 766's, 826's and 903's `is not null` tests read it.
        readonly Dictionary<UUID, GridRegion> m_byId = new();
        readonly Dictionary<string, GridRegion> m_byName = new();
        List<GridRegion> m_defaults;
        List<GridRegion> m_fallback;
        List<GridRegion> m_online;

        public GridStub(CallLog log) : base(log, "IGridService") { }

        /// <summary>
        /// The region the god-kill cases answer: registered under its own
        /// <c>RegionID</c>, which is the record's <c>LastRegionID</c>, so the
        /// pin's 1249 lookup finds it.
        /// </summary>
        public void Answer(GridRegion region)
        {
            if (region is not null)
                m_byId[region.RegionID] = region;
        }

        /// <summary>A region <c>GetRegionByName</c> answers, 820's lookup.</summary>
        public void AnswerByName(string name, GridRegion region) => m_byName[name] = region;

        public void AnswerDefaults(List<GridRegion> regions) => m_defaults = regions;
        public void AnswerFallback(List<GridRegion> regions) => m_fallback = regions;
        public void AnswerOnline(List<GridRegion> regions) => m_online = regions;

        /// <summary>What the case configured this stub to answer.</summary>
        public string Describe() => JsonObj(
            ("by_uuid", RegionList(m_byId.Values)),
            ("by_name", RegionList(m_byName.Values)),
            ("defaults", RegionListOrNull(m_defaults)),
            ("fallback", RegionListOrNull(m_fallback)),
            ("online", RegionListOrNull(m_online)));

        static string RegionList(IEnumerable<GridRegion> regions)
            => "[" + string.Join(", ", regions.Select(RegionRow)) + "]";

        static string RegionListOrNull(List<GridRegion> regions)
            => regions is null ? "null" : RegionList(regions);

        public override object Proxy(CallLog log) => Recorder.For<IGridService>(log, this);

        public GridRegion GetRegionByUUID(UUID scopeID, UUID regionID)
        {
            Log.Add(Sig("GetRegionByUUID", Render(scopeID), Render(regionID)));
            return m_byId.TryGetValue(regionID, out var region) ? region : null;
        }

        public GridRegion GetRegionByName(UUID scopeID, string regionName)
        {
            Log.Add(Sig("GetRegionByName", Render(scopeID), Render(regionName)));
            return m_byName.TryGetValue(regionName, out var region) ? region : null;
        }

        public List<GridRegion> GetDefaultRegions(UUID scopeID)
        {
            Log.Add(Sig("GetDefaultRegions", Render(scopeID)));
            return m_defaults;
        }

        public List<GridRegion> GetFallbackRegions(UUID scopeID, int x, int y)
        {
            Log.Add(Sig("GetFallbackRegions", Render(scopeID),
                x.ToString(CultureInfo.InvariantCulture), y.ToString(CultureInfo.InvariantCulture)));
            return m_fallback;
        }

        public List<GridRegion> GetOnlineRegions(UUID scopeID, int x, int y, int maxCount)
        {
            Log.Add(Sig("GetOnlineRegions", Render(scopeID),
                x.ToString(CultureInfo.InvariantCulture), y.ToString(CultureInfo.InvariantCulture),
                maxCount.ToString(CultureInfo.InvariantCulture)));
            return m_online;
        }
    }

    sealed class PresenceStub : Stub
    {
        int m_count = 1;
        bool m_loginAgent = true;

        public PresenceStub(CallLog log) : base(log, "IPresenceService") { }

        public void Answer(int count) => m_count = count;

        /// <summary>
        /// What 553's <c>LoginAgent</c> answers. The pin refuses the login with
        /// <c>GridProblem</c> at 555-561 when it answers false; every case
        /// recorded before Q36c stopped at the skeleton and never reached it.
        /// </summary>
        public void AnswerLoginAgent(bool success) => m_loginAgent = success;

        /// <summary>What the case configured this stub to answer.</summary>
        public string Describe() => JsonObj(
            ("sessions", m_count.ToString(CultureInfo.InvariantCulture)),
            ("login_agent", m_loginAgent ? "true" : "false"));

        public override object Proxy(CallLog log) => Recorder.For<IPresenceService>(log, this);

        public PresenceInfo[] GetAgents(string[] userIDs)
        {
            Log.Add(Sig("GetAgents", Render(userIDs)));
            var sessions = new PresenceInfo[m_count];
            for (var i = 0; i < m_count; i++)
                sessions[i] = new PresenceInfo
                {
                    UserID = userIDs.Length > 0 ? userIDs[0] : string.Empty,
                    RegionID = RegionId,
                };
            return sessions;
        }

        public bool LoginAgent(string userID, UUID sessionID, UUID secureSessionID)
        {
            // The session is the one Login generated with UUID.Random() (367),
            // so its value is not reproducible and its shape is what the rule
            // turns on; the secure session is the token 489 parsed, which is.
            Log.Add(Sig("LoginAgent", Render(userID), Session(sessionID),
                Render(secureSessionID)));
            return m_loginAgent;
        }

        public bool LogoutAgent(UUID sessionID)
        {
            // The argument is the session Login generated with UUID.Random()
            // (LLLoginService.cs 367), so its value is not reproducible and its
            // shape is what the rule turns on: the pin passes the session it
            // made, and nothing else.
            Log.Add(Sig("LogoutAgent", Session(sessionID)));
            return true;
        }

        static string Session(UUID sessionID)
        {
            var text = sessionID.ToString();
            return V4.IsMatch(text) ? "session=<uuid-v4>" : "session=<not-v4>" + text;
        }

        static readonly Regex V4 = new(
            "^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$",
            RegexOptions.Compiled);
    }

    sealed class InventoryStub : Stub
    {
        // The three answers 539-546 reads: a list past the count test, the null
        // the first conjunct of 540 reads, and the empty list the second reads.
        // The pin's own service answers a list; the null and the empty are the
        // two shapes the test at 540 tells apart.
        enum Skeleton { Populated, Null, Empty }

        Skeleton m_skeleton = Skeleton.Empty;

        public InventoryStub(CallLog log) : base(log, "IInventoryService") { }

        /// <summary>The pre-Q36c entry point: null or empty, as before.</summary>
        public void Answer(bool nullSkeleton)
            => m_skeleton = nullSkeleton ? Skeleton.Null : Skeleton.Empty;

        /// <summary>
        /// A skeleton past the count test, so 540's test fails and the login
        /// goes on to the presence login at 548. The folder is the one the
        /// stubs block carries, because the admission holds the list it was
        /// answered and P1.13d's reply reads it.
        /// </summary>
        public void AnswerPopulated() => m_skeleton = Skeleton.Populated;

        public void AnswerNull() => m_skeleton = Skeleton.Null;

        public void AnswerEmpty() => m_skeleton = Skeleton.Empty;

        /// <summary>
        /// What the case configured this stub to answer, beside whether the
        /// case installed it at all: 527's gate turns on the service's presence
        /// and not on the skeleton, so the recording carries both.
        /// </summary>
        public string Describe(bool installed) => JsonObj(
            ("installed", installed ? "true" : "false"),
            ("skeleton", "\"" + m_skeleton.ToString().ToLowerInvariant() + "\""),
            ("folders", m_skeleton == Skeleton.Populated
                ? "[" + FolderRow() + "]"
                : "[]"));

        static string FolderRow() => JsonObj(
            ("id", JsonString(FolderId.ToString())),
            ("name", JsonString(InventoryFolderBase.ROOT_FOLDER_NAME)),
            ("owner", JsonString(AgentId.ToString())),
            ("parent", JsonString(UUID.Zero.ToString())),
            ("kind", "0"),
            ("version", "0"));

        public override object Proxy(CallLog log) => Recorder.For<IInventoryService>(log, this);

        public List<InventoryFolderBase> GetInventorySkeleton(UUID principalID)
        {
            Log.Add(Sig("GetInventorySkeleton", Render(principalID)));
            return m_skeleton switch
            {
                Skeleton.Null => null,
                Skeleton.Empty => [],
                _ =>
                [
                    new InventoryFolderBase
                    {
                        ID = FolderId,
                        Name = InventoryFolderBase.ROOT_FOLDER_NAME,
                        Owner = AgentId,
                        ParentID = UUID.Zero,
                        Type = 0,
                        Version = 0,
                    },
                ],
            };
        }
    }

    /// <summary>
    /// One answer a launch case's sink gives, in the order the case scripts
    /// them: the status, the media type and the body text the connector's
    /// reader takes. The recording carries the script and the Rust side
    /// answers from it, so both sides run the same exchange.
    /// </summary>
    sealed record WireAnswer(int Status, string ContentType, string Body);

    /// <summary>
    /// The scripted responder: one programmed answer per request, in order,
    /// and a 500 past the script — the shape a region that answers nothing
    /// leaves, which <c>EnsureSuccessStatusCode</c> (652) turns into the
    /// connector's caught path.
    /// </summary>
    static Func<Loopback.Received, Loopback.Reply> ScriptResponder(List<WireAnswer> script)
    {
        var index = 0;
        return _ =>
        {
            if (index < script.Count)
            {
                var answer = script[index++];
                return new Loopback.Reply(answer.Status, answer.ContentType,
                    Encoding.UTF8.GetBytes(answer.Body));
            }
            return new Loopback.Reply(500, "text/plain", Array.Empty<byte>());
        };
    }

    /// <summary>
    /// The simulation service the launch reads (982-994). Q36c's boundary is
    /// the Godlike join at 627-628, and the join's product is observable in
    /// exactly one place: the <c>flags</c> argument 994 hands
    /// <c>LaunchAgentDirectly</c>, which carries it to <c>CreateAgent</c> at
    /// 1161. A case that installs this stub and drives <c>Login</c> therefore
    /// records the flags the decision left the launch with — the only reading
    /// of the join the pin offers short of re-implementing it. Q36d's wire
    /// cases replace the stub with the pin's real connector and script the
    /// sink instead; the stub then only carries the script for the recording.
    /// </summary>
    sealed class SimStub : Stub
    {
        public bool QueryAccessResult = true;
        public bool CreateAgentResult;
        public List<WireAnswer> Script = [];

        public SimStub(CallLog log) : base(log, "ISimulationService") { }

        /// <summary>
        /// What the case configured this stub to answer, beside whether it
        /// handed the constructor one at all — or, for the wire cases, the
        /// script the real connector's sink answers from.
        /// </summary>
        public string Describe(bool installed, bool wireSim) => wireSim
            ? JsonObj(
                ("installed", "false"),
                ("wire", "true"),
                ("script", ScriptJson()))
            : JsonObj(
                ("installed", installed ? "true" : "false"),
                ("query_access", QueryAccessResult ? "true" : "false"),
                ("create_agent", CreateAgentResult ? "true" : "false"));

        string ScriptJson() => "[" + string.Join(", ", Script.Select(answer =>
            "{ \"status\": " + answer.Status.ToString(CultureInfo.InvariantCulture)
            + ", \"content_type\": " + JsonString(answer.ContentType)
            + ", \"body\": " + JsonString(answer.Body) + " }")) + "]";

        public override object Proxy(CallLog log) => Recorder.For<ISimulationService>(log, this);

        public bool QueryAccess(GridRegion destination, UUID agentID, string agentHomeURI,
            bool viaTeleport, Vector3 position, List<UUID> features, EntityTransferContext ctx,
            out string reason)
        {
            Log.Add(Sig("QueryAccess", Render(destination), Render(agentID),
                Render(agentHomeURI), viaTeleport ? "true" : "false", Render(position),
                "features=[]", "out reason="));
            reason = string.Empty;
            return QueryAccessResult;
        }

        public bool CreateAgent(GridRegion source, GridRegion destination,
            AgentCircuitData aCircuit, uint flags, EntityTransferContext ctx, out string reason)
        {
            // The flags are the reading: 627-628 has already run by the time
            // the launch carries them here, so a level-200 account's login
            // records the Godlike bit set and a level-0 one does not.
            Log.Add(Sig("CreateAgent", Render(source), Render(destination),
                "flags=" + flags.ToString(CultureInfo.InvariantCulture),
                "agent=" + Render(aCircuit.AgentID),
                "startpos=" + Render(aCircuit.startpos),
                "out reason="));
            reason = string.Empty;
            return CreateAgentResult;
        }
    }

    /// <summary>
    /// The avatar service the continuation's fetch reads (633-636): the line
    /// is recorded like the other services', and the answer is the pin's real
    /// <c>AvatarData.ToAvatarAppearance</c> (IAvatarService.cs 274-460) over
    /// the rows the case configured, so what the circuit's packed appearance
    /// carries is the pin's own conversion and not a transcription of it.
    /// </summary>
    sealed class AvatarStub : Stub
    {
        readonly List<(string Key, string Value)> m_rows = [];

        public AvatarStub(CallLog log) : base(log, "IAvatarService") { }

        public AvatarStub Rows(params (string Key, string Value)[] rows)
        {
            m_rows.AddRange(rows);
            return this;
        }

        /// <summary>
        /// What the case configured this stub to answer: whether the service
        /// was installed at all, and the rows its <c>GetAppearance</c>
        /// converts.
        /// </summary>
        public string Describe(bool installed) => JsonObj(
            ("installed", installed ? "true" : "false"),
            ("rows", RowsJson()));

        string RowsJson() => "[" + string.Join(", ", m_rows.Select(row =>
            "{ \"key\": " + JsonString(row.Key)
            + ", \"value\": " + JsonString(row.Value) + " }")) + "]";

        public override object Proxy(CallLog log) => Recorder.For<IAvatarService>(log, this);

        public AvatarAppearance GetAppearance(UUID userID)
        {
            Log.Add(Sig("GetAppearance", Render(userID)));
            // The default constructor leaves Data null (157-159) and the
            // pin's conversion reads Data.Count first, so the stub builds the
            // dictionary the way the store's read does.
            var data = new AvatarData { Data = new Dictionary<string, string>() };
            foreach (var (key, value) in m_rows)
                data.Data[key] = value;
            return data.ToAvatarAppearance();
        }
    }

    // ------------------------------------------------------------------
    // the proxies
    // ------------------------------------------------------------------

    /// <summary>
    /// The recorder shape the other oracles use: one <c>DispatchProxy</c> per
    /// interface, logging every call it receives and answering from the case's
    /// stub. A call the stub does not answer is logged as such and answered
    /// with the type's default, so the recording shows what the pin asked for
    /// instead of crashing into the admission's own catch.
    /// </summary>
    // Not sealed: DispatchProxy derives a runtime type from each proxy base and
    // refuses a sealed one.
    class Recorder : DispatchProxy
    {
        public CallLog Log;
        public Stub Stub;
        public string Iface = "?";

        public static T For<T>(CallLog log, Stub stub) where T : class
        {
            var proxy = Create<T, Recorder>();
            var recorder = (Recorder)(object)proxy;
            recorder.Log = log;
            recorder.Stub = stub;
            recorder.Iface = typeof(T).Name;
            return proxy;
        }

        protected override object Invoke(MethodInfo method, object[] args)
        {
            if (method.DeclaringType == typeof(object))
                return Default(method);
            // Resolved by name and parameter count: IAuthenticationService
            // declares Authenticate twice, at three and at four arguments
            // (IAuthenticationService.cs 67-68), and a name-only lookup is an
            // ambiguous match.
            var handle = Stub.GetType()
                .GetMethods(BindingFlags.Public | BindingFlags.Instance)
                .Where(candidate => candidate.Name == method.Name
                    && candidate.GetParameters().Length == method.GetParameters().Length)
                .OrderBy(candidate => candidate.ToString(), StringComparer.Ordinal)
                .FirstOrDefault();
            if (handle is null)
            {
                Log.Add(Stub.Label + "." + method.Name + "(UNSTUBBED "
                    + string.Join(", ", args.Select(Render)) + ")");
                return Default(method);
            }
            return handle.Invoke(Stub, args);
        }
    }

    /// <summary>
    /// The recording console. <c>MainConsole.Instance</c> is a null static
    /// until something sets it and <c>RegisterCommands</c> (289-293)
    /// dereferences it, so one is installed before every construction. The pin
    /// registers the same handler under three command names, so the handler is
    /// kept once however many times it is offered.
    /// </summary>
    class ConsoleProxy : DispatchProxy
    {
        public readonly List<string> Outputs = [];
        public readonly List<string> Commands = [];
        public readonly List<string> Driven = [];
        public readonly List<CommandDelegate> Handled = [];
        public ICommands CommandsProxy;

        public void Invoke(string[] command)
        {
            foreach (var handled in Handled)
                handled("Users", command);
        }

        public List<string> TakeOutputs()
        {
            var taken = new List<string>(Outputs);
            Outputs.Clear();
            return taken;
        }

        protected override object Invoke(MethodInfo method, object[] args)
        {
            switch (method.Name)
            {
                case "get_Commands":
                    CommandsProxy ??= DispatchProxy.Create<ICommands, CommandsProxy>();
                    ((CommandsProxy)(object)CommandsProxy).Owner = this;
                    return CommandsProxy;
                case "Output":
                    Outputs.Add(args.Length switch
                    {
                        1 => (string)args[0],
                        2 => string.Format((string)args[0], (object[])args[1]),
                        _ => method.Name,
                    });
                    return null;
                default:
                    return Default(method);
            }
        }
    }

    class CommandsProxy : DispatchProxy
    {
        public ConsoleProxy Owner;

        protected override object Invoke(MethodInfo method, object[] args)
        {
            if (method.Name == "AddCommand" && args.Length == 6)
            {
                var handler = (CommandDelegate)args[5];
                Owner.Commands.Add(string.Join(" ", args.Take(5)
                    .Select(part => Convert.ToString(part, CultureInfo.InvariantCulture)))
                    + " -> " + handler.Method.Name);
                if (!Owner.Handled.Any(handled => handled.Method == handler.Method
                        && ReferenceEquals(handled.Target, handler.Target)))
                    Owner.Handled.Add(handler);
                return null;
            }
            return Default(method);
        }
    }

    // ------------------------------------------------------------------
    // the loopback listener
    // ------------------------------------------------------------------

    /// <summary>
    /// A loopback HTTP listener standing in for the region and for the message
    /// server, so the pin's own sends are recorded from the wire.
    /// </summary>
    sealed class Loopback
    {
        /// <summary>
        /// One request as the listener received it. <see cref="ContentType"/> is
        /// the request's own <c>Content-Type</c>, or null when it carried none;
        /// the writer that set it is the pinned <c>xmlrpc.dll</c>, which is a
        /// binary in <c>Library/</c> and not source in the tree, so the header
        /// is recorded rather than read. <see cref="Headers"/> carries the rest
        /// as received, keyed case-insensitively: the launch wire cases read
        /// the encoding and connection headers off it.
        /// </summary>
        public sealed record Received(
            string Method,
            string Target,
            byte[] Body,
            string ContentType,
            IReadOnlyDictionary<string, string> Headers)
        {
            public string Header(string name) =>
                Headers.TryGetValue(name, out var value) ? value : null;
        }
        public sealed record Reply(int Status, string ContentType, byte[] Body);

        static readonly List<Loopback> All = [];

        readonly HttpListener mListener = new();
        readonly Thread m_thread;
        public readonly List<Received> Requests = [];
        public int Port { get; }
        public Func<Received, Reply> Responder { get; set; }

        public Loopback()
        {
            Port = FreePort();
            m_thread = new Thread(Loop) { IsBackground = true };
            lock (All)
                All.Add(this);
        }

        public static void StopAll()
        {
            Loopback[] held;
            lock (All)
            {
                held = [.. All];
                All.Clear();
            }
            foreach (var loop in held)
                loop.Stop();
        }

        public void Start()
        {
            mListener.Prefixes.Add($"http://127.0.0.1:{Port}/");
            mListener.Start();
            m_thread.Start();
        }

        public void Stop()
        {
            try
            {
                mListener.Stop();
            }
            catch (Exception)
            {
                // The listener is already down and the case is over.
            }
        }

        public string Root() => $"http://127.0.0.1:{Port}/";

        public string Url(string path) => Root() + path;

        public List<Received> Drain()
        {
            lock (Requests)
            {
                var held = new List<Received>(Requests);
                Requests.Clear();
                return held;
            }
        }

        void Loop()
        {
            while (mListener.IsListening)
            {
                HttpListenerContext context;
                try
                {
                    context = mListener.GetContext();
                }
                catch (Exception)
                {
                    return;
                }
                byte[] body;
                using (var buffer = new MemoryStream())
                {
                    context.Request.InputStream.CopyTo(buffer);
                    body = buffer.ToArray();
                }
                var headers = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                foreach (string name in context.Request.Headers)
                    headers[name] = context.Request.Headers[name] ?? string.Empty;
                var received = new Received(
                    context.Request.HttpMethod,
                    context.Request.Url?.ToString(),
                    body,
                    context.Request.ContentType,
                    headers);
                lock (Requests)
                    Requests.Add(received);
                var reply = Responder?.Invoke(received) ?? new Reply(200, "text/plain", Array.Empty<byte>());
                try
                {
                    context.Response.StatusCode = reply.Status;
                    context.Response.ContentType = reply.ContentType;
                    context.Response.OutputStream.Write(reply.Body);
                    context.Response.Close();
                }
                catch (Exception)
                {
                    // The client went away and the recording stands.
                }
            }
        }

        static int FreePort()
        {
            var probe = new TcpListener(IPAddress.Loopback, 0);
            probe.Start();
            var port = ((IPEndPoint)probe.LocalEndpoint).Port;
            probe.Stop();
            return port;
        }

        /// <summary>A loopback root nothing listens on, for the dead-region case.</summary>
        public static string DeadRoot() => $"http://127.0.0.1:{FreePort()}/";
    }

    // ------------------------------------------------------------------
    // the recording's helpers
    // ------------------------------------------------------------------

    /// <summary>
    /// Stands the pin's real <c>LLLoginService</c> up over one case's ini text.
    /// </summary>
    /// <param name="memory">
    /// The rows the case installs on the loaded config source instead of the
    /// ini text, for a value the line-based format cannot carry
    /// (<see cref="Ini.Memory"/>). They are set after the load and before the
    /// constructor runs, so the value the pin reads at 233-235 is the recorded
    /// one; an empty list leaves the file as the whole of the config.
    /// </param>
    static object Construct(string iniText, List<string> temps, Recorders recorders,
        IReadOnlyList<(string Section, string Key, string Value)> memory)
    {
        // The pin registers its console commands once per process
        // (LLLoginService.cs 289-293 and the static Initialized at 53), so the
        // flag is cleared and a fresh recording console installed for every
        // construction this mode makes.
        typeof(LLLoginService)
            .GetField("Initialized", BindingFlags.NonPublic | BindingFlags.Static)!
            .SetValue(null, false);
        MainConsole.Instance = DispatchProxy.Create<ICommandConsole, ConsoleProxy>();

        var path = Path.Combine(Path.GetTempPath(),
            "ferroan-login-flow-" + Guid.NewGuid().ToString("N") + ".ini");
        File.WriteAllText(path, iniText, new UTF8Encoding(false));
        temps.Add(path);
        var source = new IniConfigSource();
        source.Load(path);
        foreach (var (section, key, value) in memory)
        {
            // A section the file never named is added here, because the pin's
            // own read at 233-235 tests Configs["Messaging"] for null and
            // leaves m_messageKey alone when it is. AddConfig answers a
            // ConfigBase and the file's own sections are IniConfigs; both are
            // the IConfig the pin reads through.
            IConfig config = source.Configs[section] ?? source.AddConfig(section);
            if (config is null)
                throw new InvalidOperationException("Nini answered no config for [" + section + "]");
            config.Set(key, value);
        }
        // The simulation service goes in through the constructor's own argument
        // (275: `m_LocalSimulationService = simService`), the way a standalone
        // hands it over, and only when the case installed one: the launch at
        // 982-985 reads it before the remote one, and a case without it stops
        // at the null return there. Q36d's wire cases hand the constructor the
        // pin's real connector instead of the stub — its parameterless
        // constructor (SimulationServiceConnector.cs 51-53) holds nothing the
        // wire reads, and the region rows' `ServerURI` points the two posts at
        // the case's sink.
        ISimulationService sim = recorders is { WireSim: true }
            ? new SimulationServiceConnector()
            : recorders is { SimInstalled: true }
                ? (ISimulationService)recorders.Sim.Proxy(recorders.Log)
                : null;
        var service = new LLLoginService(source, sim, null);
        recorders?.Install(service);
        return service;
    }

    /// <summary>Removes the ini files one construction wrote into the OS temp
    /// directory. A file already gone is not an error, and nothing is read from
    /// it after <see cref="Construct"/> has answered: Nini parsed the text into
    /// memory during the load inside that method and the service holds the
    /// parsed config, so the file has served its one purpose by then. Both the
    /// admission path's <c>Rig.Dispose</c> and <see cref="RunStartup"/> call
    /// this, the second through a <c>finally</c> so a case whose constructor
    /// throws does not leave its ini behind either.</summary>
    static void RemoveTemps(List<string> temps)
    {
        foreach (var temp in temps)
        {
            try
            {
                File.Delete(temp);
            }
            catch (Exception)
            {
                // The temp file is already gone and nothing is recorded from it.
            }
        }
    }

    static void Set(object target, string name, object value)
    {
        var field = target.GetType().GetField(name, BindingFlags.NonPublic | BindingFlags.Instance)
            ?? throw new InvalidOperationException("LLLoginService has no field " + name);
        field.SetValue(target, value);
    }

    static object Field(object target, string name)
    {
        var field = target.GetType().GetField(name, BindingFlags.NonPublic | BindingFlags.Instance)
            ?? throw new InvalidOperationException("LLLoginService has no field " + name);
        return field.GetValue(target);
    }

    static string Text(object target, string name)
        => Convert.ToString(Field(target, name), CultureInfo.InvariantCulture) ?? string.Empty;

    /// <summary>
    /// What a proxy answers for a member neither the stub nor the case configures:
    /// the type's default, so the recording shows the call instead of faulting
    /// into the admission's own catch.
    /// </summary>
    static object Default(MethodInfo method)
        => method.ReturnType.IsValueType ? Activator.CreateInstance(method.ReturnType) : null;

    static string Describe(Exception e)
        => e is TargetInvocationException { InnerException: { } inner }
            ? inner.GetType().Name + ": " + inner.Message
            : e.GetType().Name + ": " + e.Message;

    /// <summary>What a plugin slot holds, without its object identity.</summary>
    static string Slot(object value) => value is null
        ? "null"
        : value.GetType().Assembly.GetName().Name + ":" + value.GetType().Name;

    static string Render(object value) => value switch
    {
        null => "null",
        string text => JsonString(text),
        UUID guid => guid.ToString(),
        bool flag => flag ? "true" : "false",
        Vector3 vector => "(" + Num(vector.X) + ", " + Num(vector.Y) + ", " + Num(vector.Z) + ")",
        IPEndPoint end => end.Address + ":" + end.Port.ToString(CultureInfo.InvariantCulture),
        string[] parts => "[" + string.Join(", ", parts.Select(Render)) + "]",
        UserAccount account => "UserAccount{principal=" + account.PrincipalID
            + ", scope=" + account.ScopeID
            + ", level=" + account.UserLevel.ToString(CultureInfo.InvariantCulture)
            + ", first=" + JsonString(account.FirstName)
            + ", last=" + JsonString(account.LastName) + "}",
        GridUserInfo info => "GridUserInfo{user=" + JsonString(info.UserID)
            + ", online=" + (info.Online ? "true" : "false")
            + ", lastRegion=" + info.LastRegionID
            + ", lastPosition=" + Render(info.LastPosition)
            + ", lastLookAt=" + Render(info.LastLookAt) + "}",
        GridRegion region => "GridRegion{regionId=" + region.RegionID
            + ", name=" + JsonString(region.RegionName)
            + ", serverUri=" + JsonString(region.RawServerURI) + "}",
        PresenceInfo info => "PresenceInfo{user=" + JsonString(info.UserID)
            + ", region=" + info.RegionID + "}",
        _ => value.GetType().Name + "(" + Convert.ToString(value, CultureInfo.InvariantCulture) + ")",
    };

    static string Num(float value) => value.ToString("R", CultureInfo.InvariantCulture);

    /// <summary>
    /// A vector as the recordings carry it: the components and commas of
    /// <see cref="Render"/> without its parentheses, the form
    /// <c>tests/login_flow.rs</c> parses back into a row.
    /// </summary>
    static string VectorText(Vector3 vector) => Render(vector).Trim('(', ')');

    /// <summary>
    /// One region row, every member the Rust <c>RegionRow</c> carries: the
    /// identity the lookups key on, the URI the god-kill posts to and the
    /// sizes and location the clamp (786-787) and the reply's destination
    /// section read.
    /// </summary>
    static string RegionRow(GridRegion region) => JsonObj(
        ("region_id", JsonString(region.RegionID.ToString())),
        ("region_name", JsonString(region.RegionName)),
        ("server_uri", JsonString(MaskPort(region.RawServerURI))),
        ("size_x", region.RegionSizeX.ToString(CultureInfo.InvariantCulture)),
        ("size_y", region.RegionSizeY.ToString(CultureInfo.InvariantCulture)),
        ("loc_x", region.RegionLocX.ToString(CultureInfo.InvariantCulture)),
        ("loc_y", region.RegionLocY.ToString(CultureInfo.InvariantCulture)));

    /// <summary>
    /// One region row for a case to configure: the identity the lookups key on
    /// and the name, with the sizes 786-787 clamps against. The server URI is
    /// left empty — a destination row is never posted to, and the empty URI is
    /// what the grid stub's own rows carry. The internal endpoint is set, though
    /// a recording never carries it: 618-620's debug line evaluates
    /// <c>destination.ExternalEndPoint</c>, whose getter reads
    /// <c>m_internalEndPoint.Port</c> before <c>Util.getEndPoint</c> can return
    /// null for a blank host, so a row with the default constructor's null
    /// endpoint throws there and the case answers InternalError. Only the
    /// godlike case reaches 618 (the launch is the first thing past it), but the
    /// endpoint costs nothing and keeps every row robust to it.
    /// </summary>
    static GridRegion Row(UUID id, string name, int sizeX = 256, int sizeY = 256)
    {
        var region = new GridRegion { RegionID = id, RegionName = name };
        region.RegionSizeX = sizeX;
        region.RegionSizeY = sizeY;
        region.InternalEndPoint = new IPEndPoint(IPAddress.Loopback, 0);
        return region;
    }

    /// <summary>
    /// Replaces a loopback port with a fixed token. The listener's port is
    /// handed out by the operating system and differs on every run, so it is
    /// host-local metadata in a byte-compared fixture the way
    /// <c>Environment.Version</c> is; the scheme, the host and the path the pin
    /// was given are what the recording carries.
    /// </summary>
    static string MaskPort(string text) => LoopbackPort.Replace(text, "127.0.0.1:<port>");

    static readonly Regex LoopbackPort = new(@"127\.0\.0\.1:\d+", RegexOptions.Compiled);

    /// <summary>
    /// Replaces the oracle's own assembly path with a token. The two required
    /// keys name a path the constructor loads a plugin from, and that path is
    /// this checkout's build directory: host-local, worktree-local and nothing
    /// the recording is about, so the fixture carries the token and the
    /// manifest says what it stands for.
    /// </summary>
    static string MaskAssembly(string text) => text.Replace(PluginPath(), "<oracle-assembly>",
        StringComparison.Ordinal);

    static string Line(string text) => "        " + JsonString(text);

    static string OversizedBody()
    {
        // One byte past Ferroan's login.welcome-bytes bound, so the pin's
        // "accepted at any size" is recorded against the number Ferroan
        // refuses at. The fixture carries the length and a digest, not the
        // megabyte.
        return new string('x', 1024 * 1024 + 1);
    }

    /// <summary>The pin's own plugin path: this tool's assembly, which holds no plugin.</summary>
    static string PluginPath() => typeof(FlowOracle).Assembly.Location;

    static string Sha256(string text)
        => Convert.ToHexString(SHA256.HashData(Encoding.UTF8.GetBytes(text))).ToLowerInvariant();

    static string Head(string text) => text.Length <= 24 ? text : text[..24];

    static string Tail(string text) => text.Length <= 24 ? text : text[^24..];

    /// <summary>
    /// Names the reply. A failed one is named by the static the pin returned,
    /// which is what tells the eight apart; a <c>Hashtable</c> is
    /// <c>SetLevel</c>'s reply and carries its members.
    /// </summary>
    static string Describe(object reply)
    {
        if (reply is null)
            return "null";
        if (reply is string text)
            return text;
        if (reply is Hashtable table)
        {
            var parts = table.Keys.Cast<object>()
                .Select(key => Convert.ToString(key, CultureInfo.InvariantCulture) + "="
                    + Convert.ToString(table[key], CultureInfo.InvariantCulture))
                .OrderBy(part => part, StringComparer.Ordinal);
            return "Hashtable{" + string.Join(", ", parts) + "}";
        }
        foreach (var (name, expected) in new[]
                 {
                     ("UserProblem", LLFailedLoginResponse.UserProblem),
                     ("GridProblem", LLFailedLoginResponse.GridProblem),
                     ("InventoryProblem", LLFailedLoginResponse.InventoryProblem),
                     ("DeadRegionProblem", LLFailedLoginResponse.DeadRegionProblem),
                     ("LoginBlockedProblem", LLFailedLoginResponse.LoginBlockedProblem),
                     ("UnverifiedAccountProblem", LLFailedLoginResponse.UnverifiedAccountProblem),
                     ("AlreadyLoggedInProblem", LLFailedLoginResponse.AlreadyLoggedInProblem),
                     ("InternalError", LLFailedLoginResponse.InternalError),
                 })
        {
            if (ReferenceEquals(reply, expected))
                return "LLFailedLoginResponse." + name;
        }
        return reply.GetType().Name;
    }

    static string JsonString(string value)
    {
        if (value is null)
            return "null";
        var builder = new StringBuilder("\"");
        foreach (var c in value)
        {
            switch (c)
            {
                case '\\': builder.Append("\\\\"); break;
                case '"': builder.Append("\\\""); break;
                case '\n': builder.Append("\\n"); break;
                case '\r': builder.Append("\\r"); break;
                case '\t': builder.Append("\\t"); break;
                default:
                    // Every control and every DEL is escaped, and so is every
                    // character past ASCII: the escaping case's key carries a
                    // raw DEL and a no-break space the pin posted, and an
                    // invisible byte in a byte-compared fixture is one an editor
                    // can drop without the diff showing it.
                    if (c < ' ' || c >= 0x7F)
                        builder.Append("\\u").Append(((int)c).ToString("x4", CultureInfo.InvariantCulture));
                    else
                        builder.Append(c);
                    break;
            }
        }
        return builder.Append('"').ToString();
    }

    /// <summary>An object whose values are already rendered as JSON: the key
    /// is escaped here and the value is appended exactly as given, so a caller
    /// hands over either <see cref="JsonString"/> of its text or a literal
    /// that already carries the quotes. <c>("last_position",
    /// "\"128.5, 130.25, 30\")</c> renders the JSON string
    /// <c>"128.5, 130.25, 30"</c>, and those two quotes are the JSON
    /// delimiters and not part of the value: the parsed value is
    /// <c>128.5, 130.25, 30</c>, which is what the recording's
    /// <c>IGridUserService.LoggedOut</c> line renders inside its parentheses
    /// and what <c>tests/login_flow.rs</c> builds its expected line from.
    /// Quoting the value again here would emit <c>""128.5, 130.25, 30""</c>,
    /// which is not JSON.</summary>
    static string JsonObj(params (string Key, string Value)[] members)
    {
        var builder = new StringBuilder("{");
        foreach (var (key, value) in members)
        {
            if (builder.Length > 1)
                builder.Append(", ");
            builder.Append(JsonString(key)).Append(": ").Append(value);
        }
        return builder.Append('}').ToString();
    }

    static string JsonValue(object value) => value switch
    {
        null => "null",
        string text => JsonString(text),
        bool flag => flag ? "true" : "false",
        _ => JsonString(Convert.ToString(value, CultureInfo.InvariantCulture)),
    };

    static string Document(string revision, string kind, List<string> rows)
    {
        var builder = new StringBuilder();
        builder.Append("{\n");
        builder.Append("  \"revision\": ").Append(JsonString(revision)).Append(",\n");
        builder.Append("  \"kind\": ").Append(JsonString(kind)).Append(",\n");
        builder.Append("  \"cases\": [\n");
        builder.Append(string.Join(",\n", rows));
        builder.Append("\n  ]\n");
        builder.Append("}\n");
        return builder.ToString();
    }

    static string Manifest(string revision)
    {
        var builder = new StringBuilder();
        builder.Append("revision ").Append(revision).Append('\n');
        builder.Append("mode flow\n");
        builder.Append("service OpenSim.Services.LLLoginService.LLLoginService\n");
        builder.Append("\n");
        builder.Append("The constructor's plugin loads are pointed at this tool's own assembly, which\n");
        builder.Append("holds no public type implementing any of the service interfaces, so\n");
        builder.Append("ServerUtils.LoadPlugin answers null after logging (ServerUtils.cs 186-292)\n");
        builder.Append("and the constructor completes; the two required keys are checked for length\n");
        builder.Append("only (LLLoginService.cs 237-238). The seven services the admission and the\n");
        builder.Append("launch read are then installed as DispatchProxy recorders over the pin's\n");
        builder.Append("protected fields.\n");
        builder.Append("That departs from the way Robust builds the service.\n");
        builder.Append("\n");
        builder.Append("MainConsole.Instance is installed before every construction and the static\n");
        builder.Append("Initialized flag (LLLoginService.cs 53) is cleared, because RegisterCommands\n");
        builder.Append("(289-293) dereferences the console and the pin registers once per process.\n");
        builder.Append("\n");
        builder.Append("Two members are fixed rather than captured, and both are not reproducible:\n");
        builder.Append("  timestamp — the god-kill body's, (uint)Util.UnixTimeSinceEpoch() at\n");
        builder.Append("    LLLoginService.cs 1259 through InstantMessageServiceConnector.cs 92.\n");
        builder.Append("    The oracle checks the captured value against its own clock within ");
        builder.Append(TimestampWindowSeconds.ToString(CultureInfo.InvariantCulture));
        builder.Append(" s and substitutes ").Append(FixedTimestamp).Append(".\n");
        builder.Append("  the session id — UUID.Random() at LLLoginService.cs 367, which only the\n");
        builder.Append("    exception path's LogoutAgent carries. The call log records its shape\n");
        builder.Append("    (session=<uuid-v4>) and not its value.\n");
        builder.Append("\n");
        builder.Append("The member order inside a captured call body is folded ordinally: a\n");
        builder.Append("Hashtable of strings enumerates in a per-process order because .NET\n");
        builder.Append("randomizes string hashes, so the pin's own order is not fixed either.\n");
        builder.Append("The tags, the values and the member set are the pin's.\n");
        builder.Append("\n");
        builder.Append("god-kill.json is the same POSTs a second time, as the writer emitted\n");
        builder.Append("them and not as a document reads them: one row per grid_instant_message,\n");
        builder.Append("carrying the key the pin read from [Messaging] MessageKey (233-235), the\n");
        builder.Append("body's own to_agent_id and region_id checked against the recorders' answers,\n");
        builder.Append("the fixed timestamp, the posted byte count, the folded body's byte count and\n");
        builder.Append("digest, and the folded body itself. Each row also carries the request\n");
        builder.Append("head's Content-Type as the listener received it, because the writer that set\n");
        builder.Append("it is XmlRpcRequest.Send inside the pinned Library/xmlrpc.dll, a binary and\n");
        builder.Append("not source in the tree, so no reading of the connector settles it: the pin\n");
        builder.Append("posts the bare media type and no charset parameter.\n");
        builder.Append("The fold is over the bytes and not over a parsed document, because a parsed\n");
        builder.Append("value read through InnerText decodes a character reference back to the\n");
        builder.Append("character it names and the rendering writes it raw, which is the one\n");
        builder.Append("distinction this file exists to keep: god-kill-request.xml is written from\n");
        builder.Append("the first POST whose bytes hold no reference, no byte the rendering would\n");
        builder.Append("not reproduce and no line break: the file's consumer strips every line\n");
        builder.Append("break before comparing, because the rendering inserts its own, and a strip\n");
        builder.Append("cannot tell a line break the body carries from one the rendering inserted.\n");
        builder.Append("\n");
        builder.Append("The escaping case's [Messaging] MessageKey is installed on the loaded config\n");
        builder.Append("source through IniConfig.Set rather than parsed out of the ini text, and the\n");
        builder.Append("case's row in admission.json carries it as config_memory beside the text the\n");
        builder.Append("file held. The ini format is line-based: Nini-core 0.9.2.16 was measured to\n");
        builder.Append("keep a raw carriage return and a raw tab inside a value, and to refuse a line\n");
        builder.Append("feed three ways — a quoted value throws IniException \"Expected closing quote\",\n");
        builder.Append("a backslash and an n stay two characters, a leading line feed breaks the\n");
        builder.Append("assignment, and a trailing carriage return is trimmed. The constructor reads\n");
        builder.Append("the same IConfig either way, so what the pin read is what the recording carries.\n");
        builder.Append("\n");
        builder.Append("The oversized welcome body is recorded as its byte length and its digest,\n");
        builder.Append("not as a megabyte of text: a message over 256 characters is carried as that\n");
        builder.Append("prefix with welcome_truncated true beside its byte length and digest.\n");
        builder.Append("\n");
        builder.Append("destination.json is the destination decision, recorded beside the\n");
        builder.Append("admissions and not through a Login reply, because the launch that\n");
        builder.Append("consumes it is past the admission's boundary and the reply is a later\n");
        builder.Append("row's. The oracle drives the pin's private FindDestination by reflection\n");
        builder.Append("over each case's start and records the destination, where, position,\n");
        builder.Append("lookAt and flags the method answered, beside the call sequence it made.\n");
        builder.Append("Every region row the grid stub answers carries a loopback internal\n");
        builder.Append("endpoint that no recording carries: 618-620's debug line evaluates\n");
        builder.Append("destination.ExternalEndPoint, whose getter reads\n");
        builder.Append("m_internalEndPoint.Port before Util.getEndPoint can return null for a\n");
        builder.Append("blank host, so a row with the default constructor's null endpoint throws\n");
        builder.Append("a NullReferenceException there and the case answers InternalError before\n");
        builder.Append("the launch. The endpoint keeps the stub robust to that line; it is not a\n");
        builder.Append("recorded member.\n");
        builder.Append("\n");
        builder.Append("launch.json is the launch's wire (Q36d): the pin's real\n");
        builder.Append("SimulationServiceConnector installed as the local simulation service (275,\n");
        builder.Append("982-983) over a loopback sink the case scripts, and the Login driven to the\n");
        builder.Append("failure path at 645-651 on purpose — the success path past 654 is the reply's\n");
        builder.Append("row (P1.13f). Each wire row carries the method, the masked target, the four\n");
        builder.Append("headers the connector's shape turns on (Content-Type, X-Content-Encoding,\n");
        builder.Append("Keep-Alive, Connection), the body gunzipped when the send compressed it and\n");
        builder.Append("folded over the three members nothing outside fixes: the random circuit code\n");
        builder.Append("(990), the random caps path (CapsUtil.cs 53-57) and the random session (367),\n");
        builder.Append("each to its shape marker (the two UUID members fold their canonical 8-4-4-4-12\n");
        builder.Append("runs, so a compound value's separators survive the fold and a value that is not\n");
        builder.Append("UUID-shaped keeps its own text), and the body's byte count where the body carries\n");
        builder.Append("no random member — the access questions' own count, byte for byte; the create\n");
        builder.Append("posts' counts answer null, because the random members' digit counts leak into\n");
        builder.Append("every raw length and the fold replaces the values but not the bytes, and\n");
        builder.Append("their folded bodies carry the comparison. The secure session, the service\n");
        builder.Append("session id, the scripted versions and positions and the appearance conversion\n");
        builder.Append("are the case's own and recorded as they came. The pin also carries\n");
        builder.Append("opensim-request-id (WebUtil.cs 649), the per-process diagnostic counter at\n");
        builder.Append("105-113 that no reader branches on; Ferroan omits it, docs/found/Q36d.md\n");
        builder.Append("names the departure and the recording does not carry it. Member order folds\n");
        builder.Append("away — the serializer's order fidelity is the region simulation client's byte\n");
        builder.Append("comparison's job.\n");
        builder.Append("\n");
        builder.Append("A loopback port is replaced by the token <port> wherever one appears. The\n");
        builder.Append("operating system hands the listener its port out and it differs on every run,\n");
        builder.Append("so it is host-local metadata in a byte-compared fixture the way\n");
        builder.Append("Environment.Version is; the scheme, the host and the path the pin was given\n");
        builder.Append("are what the recording carries.\n");
        return builder.ToString();
    }

    /// <summary>One recorded HTTP exchange, normalised for the fixture.</summary>
    static string Capture(Loopback.Received received, SortedDictionary<string, byte[]> bodies,
        List<RawCall> raws, string id, string key)
    {
        var body = Encoding.UTF8.GetString(received.Body);
        var members = ParseMembers(id, body, out var method);
        members = method is null ? members : NormalizeMembers(method, members);
        var normalized = method is null ? body : RenderCall(method, members);
        var builder = new StringBuilder();
        builder.Append("{\"method\": ").Append(JsonString(method ?? received.Method))
            .Append(", \"target\": ").Append(JsonString(MaskPort(received.Target ?? string.Empty)))
            .Append(", \"bytes\": ").Append(received.Body.Length.ToString(CultureInfo.InvariantCulture))
            .Append(", \"members\": [")
            .Append(string.Join(", ", members
                .OrderBy(pair => pair.Key, StringComparer.Ordinal)
                .Select(pair => JsonString(pair.Key + "=" + pair.Value))))
            .Append("], \"normalized_sha256\": ").Append(JsonString(Sha256(normalized)))
            .Append(" }");
        if (method == "grid_instant_message")
        {
            // The posted bytes, beside the rendering: god-kill.json carries
            // every one of them and god-kill-request.xml carries the first
            // whose rendering the parser leaves alone.
            raws.Add(new RawCall(id, key, received.Body, received.ContentType));
            if (RenderingSurvivesTheParser(received.Body) && !bodies.ContainsKey("god-kill-request.xml"))
                bodies["god-kill-request.xml"] = Encoding.UTF8.GetBytes(normalized);
        }
        return builder.ToString();
    }

    /// <summary>
    /// One launch request as the sink received it (Q36d): the method, the
    /// masked target, the headers the connector's shape turns on, the
    /// compressed body's byte count and the decompressed body, folded over
    /// the members nothing outside fixes. The pin also carries an
    /// <c>opensim-request-id</c> header (WebUtil.cs 649) — the per-process
    /// diagnostic counter at 105-113, which no reader branches on — and
    /// Ferroan omits it; the recording does not carry it and
    /// <c>docs/found/Q36d.md</c> names the departure.
    /// </summary>
    static string WireCapture(Loopback.Received received)
    {
        var gzip = received.Header("X-Content-Encoding") == "gzip";
        var body = gzip ? Gunzip(received.Body) : received.Body;
        // The byte count is recorded only for a body that carries no random
        // member: the circuit code's decimal text (990), the caps path
        // (CapsUtil.cs 53-57) and the session (367) are redrawn on every
        // run and their digit counts leak into every raw length, which the
        // fold replaces in the values but not in the bytes. The access
        // questions carry none of them and their count is the pin's own,
        // byte for byte; the create posts' counts answer null and their
        // folded bodies carry the comparison.
        var text = Encoding.UTF8.GetString(body);
        var random = text.Contains("\"circuit_code\"")
            || text.Contains("\"caps_path\"")
            || text.Contains("\"session_id\"");
        var builder = new StringBuilder();
        builder.Append("        {\n");
        builder.Append("          \"method\": ").Append(JsonString(received.Method)).Append(",\n");
        builder.Append("          \"target\": ")
            .Append(JsonString(MaskPort(received.Target ?? string.Empty))).Append(",\n");
        builder.Append("          \"content_type\": ")
            .Append(JsonString(received.ContentType ?? string.Empty)).Append(",\n");
        builder.Append("          \"gzip\": ").Append(gzip ? "true" : "false").Append(",\n");
        builder.Append("          \"keep_alive\": ")
            .Append(JsonString(received.Header("Keep-Alive") ?? string.Empty)).Append(",\n");
        builder.Append("          \"connection\": ")
            .Append(JsonString(received.Header("Connection") ?? string.Empty)).Append(",\n");
        builder.Append("          \"compressed_bytes\": ")
            .Append(random ? "null" : received.Body.Length.ToString(CultureInfo.InvariantCulture))
            .Append(",\n");
        builder.Append("          \"body\": ").Append(FoldBody(body)).Append("\n");
        builder.Append("        }");
        return builder.ToString();
    }

    static byte[] Gunzip(byte[] body)
    {
        using var compressed = new GZipStream(new MemoryStream(body), CompressionMode.Decompress);
        using var plain = new MemoryStream();
        compressed.CopyTo(plain);
        return plain.ToArray();
    }

    /// <summary>
    /// A body as JSON with the members nothing outside fixes folded to their
    /// shape: the random circuit code (990), the random caps path
    /// (CapsUtil.cs 53-57) and the random session (367) — the circuit code
    /// to its class marker, the two UUIDs run by run at the canonical
    /// 8-4-4-4-12 shape, so a compound value's separators survive the fold,
    /// the bare random UUID answers the marker it always did and a value
    /// that is not UUID-shaped keeps its own text. The secure session
    /// (487-489's token parse), the service session id (96-107's rotation),
    /// the versions and positions the answers script and everything the
    /// appearance conversion produced are the case's own and are recorded as
    /// they came. The member order folds away — the Rust side parses both
    /// bodies into sorted maps — because the serializer's order fidelity is
    /// the region simulation client's byte comparison's job, not this file's.
    /// </summary>
    static string FoldBody(byte[] body)
    {
        using var document = JsonDocument.Parse(Encoding.UTF8.GetString(body));
        return FoldToken(document.RootElement, null);
    }

    static string FoldToken(JsonElement element, string member)
    {
        switch (element.ValueKind)
        {
            case JsonValueKind.Object:
            {
                var parts = element.EnumerateObject()
                    .Select(property => JsonString(property.Name) + ": "
                        + FoldToken(property.Value, property.Name));
                return "{" + string.Join(", ", parts) + "}";
            }
            case JsonValueKind.Array:
                return "[" + string.Join(", ", element.EnumerateArray()
                    .Select(item => FoldToken(item, member))) + "]";
            case JsonValueKind.String when member == "circuit_code":
                return "\"<uint32>\"";
            case JsonValueKind.String when member is "caps_path" or "session_id":
                // The UUID text folds run by run at the canonical UUID
                // shape, so the value's own shape survives: the bare random
                // UUID (CapsUtil.cs 53-57, 367 — UUID.Random().ToString(),
                // the canonical 8-4-4-4-12 form) answers "<uuid>" exactly
                // as the whole-value marker did, and a compound path would
                // answer "<uuid>/<uuid>" rather than the bare marker. The
                // pattern is the canonical shape and not any 36 characters
                // of hex and dashes, so a dash run or an undashed hex run
                // keeps its own text: a value the wire does not carry as a
                // UUID fails the comparison instead of folding to the
                // marker the recording carries.
                return JsonString(
                    Regex.Replace(
                        element.GetString() ?? string.Empty,
                        "[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}",
                        "<uuid>"
                    )
                );
            default:
                return element.GetRawText();
        }
    }

    /// <summary>
    /// The failed reply's three members (47-49, rendered at 96-114): the
    /// general constructor at 649 fills them from the launch's reason and the
    /// reply's own <c>"false"</c>, and the recording reads them off the
    /// object the pin answered rather than off its name. A reply that is not
    /// a failed login answers <c>null</c>; the launch cases script failures.
    /// </summary>
    static string ReplyMembers(object reply)
    {
        if (reply is not LLFailedLoginResponse failed)
            return "null";
        var type = typeof(LLFailedLoginResponse);
        string Member(string name) =>
            (string)type.GetField(name, BindingFlags.NonPublic | BindingFlags.Instance)!
                .GetValue(failed)!;
        return JsonObj(
            ("key", JsonString(Member("m_key"))),
            ("value", JsonString(Member("m_value"))),
            ("login", JsonString(Member("m_login"))));
    }

    /// <summary>
    /// True when a posted body is one the normalized rendering reproduces.
    /// <see cref="ParseMembers"/> reads every value with <c>InnerText</c>,
    /// which decodes a character reference back to the character it names, and
    /// <see cref="RenderCall"/> writes that character raw, so a body carrying a
    /// reference or a byte outside what the writer leaves raw would come out of
    /// the rendering with the spelling the recording exists to keep gone. A raw
    /// line feed or carriage return fails as well, though the rendering
    /// reproduces those: the file's consumer strips every line break before
    /// comparing, because the rendering inserts its own, and a strip cannot
    /// tell a line break the body carries from one the rendering inserted.
    /// </summary>
    static bool RenderingSurvivesTheParser(byte[] body)
    {
        foreach (var b in body)
        {
            if (b >= 0x7F)
                return false;
            if (b < 0x20 && b is not 0x09)
                return false;
        }
        return !Encoding.UTF8.GetString(body).Contains("&#", StringComparison.Ordinal);
    }

    /// <summary>
    /// A posted body as the writer emitted it, with the two things a recording
    /// cannot leave live folded: the wall-clock timestamp replaced by
    /// <see cref="FixedTimestamp"/> after the captured value is checked against
    /// the oracle's clock, and the members put in ordinal order, because a
    /// <c>Hashtable</c> of strings enumerates in a per-process order. The fold
    /// is over the bytes and not over a parsed document, for the reason
    /// <see cref="RenderingSurvivesTheParser"/> gives. The split is asserted to
    /// consume the whole struct, so a shape the writer did not produce fails
    /// the run instead of recording a fragment.
    /// </summary>
    static string FoldPostedBody(string id, byte[] body)
    {
        const string Timestamp = "<member><name>timestamp</name><value><string>";

        var (prefix, blocks, suffix) = SplitCall(id, Encoding.UTF8.GetString(body));

        int replaced = 0;
        foreach (var block in blocks)
        {
            if (!block.StartsWith(Timestamp, StringComparison.Ordinal))
                continue;
            int stop = block.IndexOf("</string></value></member>", StringComparison.Ordinal);
            if (stop < 0)
                throw new InvalidOperationException(id + ": the timestamp member does not close");
            var observed = block[Timestamp.Length..stop];
            var seconds = long.TryParse(observed, NumberStyles.Integer,
                CultureInfo.InvariantCulture, out var parsed) ? parsed : -1L;
            var now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
            if (Math.Abs(now - seconds) > TimestampWindowSeconds)
                throw new InvalidOperationException(id + ": the captured grid_instant_message timestamp "
                    + observed + " is " + Math.Abs(now - seconds)
                    + " s from the oracle's clock, outside the "
                    + TimestampWindowSeconds.ToString(CultureInfo.InvariantCulture) + " s window");
            replaced++;
        }
        if (replaced != 1)
            throw new InvalidOperationException(id + ": the body carries " + replaced + " timestamp members");

        // Rebuilt rather than edited in place, so the substitution is over the
        // one member and nothing else moves.
        for (int i = 0; i < blocks.Count; i++)
        {
            if (!blocks[i].StartsWith(Timestamp, StringComparison.Ordinal))
                continue;
            int stop = blocks[i].IndexOf("</string></value></member>", StringComparison.Ordinal);
            blocks[i] = Timestamp + FixedTimestamp + blocks[i][stop..];
        }
        blocks.Sort((left, right) =>
            string.CompareOrdinal(MemberName(id, left), MemberName(id, right)));
        return prefix + string.Concat(blocks) + suffix;
    }

    /// <summary>
    /// Splits a call body into the bytes up to and including its struct's open
    /// tag, the member blocks between that and the close tag, and the bytes
    /// from the close tag on. The split is asserted to consume the whole
    /// struct, so a shape the writer did not produce fails the run instead of
    /// recording a fragment.
    /// </summary>
    static (string Prefix, List<string> Blocks, string Suffix) SplitCall(string id, string text)
    {
        const string Struct = "<struct>";
        const string CloseStruct = "</struct>";
        const string Open = "<member><name>";
        const string Close = "</member>";

        int start = text.IndexOf(Struct, StringComparison.Ordinal);
        int end = text.IndexOf(CloseStruct, StringComparison.Ordinal);
        if (start < 0 || end < start)
            throw new InvalidOperationException(id + ": the posted body holds no struct");
        string middle = text[(start + Struct.Length)..end];

        var blocks = new List<string>();
        int at = 0;
        while (true)
        {
            int open = middle.IndexOf(Open, at, StringComparison.Ordinal);
            if (open < 0)
                break;
            int close = middle.IndexOf(Close, open, StringComparison.Ordinal);
            if (close < 0)
                throw new InvalidOperationException(id + ": a member of the struct does not close");
            blocks.Add(middle[open..(close + Close.Length)]);
            at = close + Close.Length;
        }
        if (at != middle.Length)
            throw new InvalidOperationException(id + ": " + (middle.Length - at)
                + " bytes of the struct sit outside a member");
        if (blocks.Count is 0 or > 64)
            throw new InvalidOperationException(id + ": the struct holds " + blocks.Count + " members");
        return (text[..(start + Struct.Length)], blocks, text[end..]);
    }

    /// <summary>
    /// One member block as its three parts. The value text is what the writer
    /// put between the value's open and close tags and not a document's reading
    /// of it, so a character reference is recorded as the reference.
    /// </summary>
    static (string Name, string Tag, string Text) MemberParts(string id, string block)
    {
        const string Open = "<member><name>";
        const string Value = "</name><value><";
        const string Close = "</value></member>";

        int nameEnd = block.IndexOf(Value, Open.Length, StringComparison.Ordinal);
        if (nameEnd < 0)
            throw new InvalidOperationException(id + ": a member block names no value");
        int tagEnd = block.IndexOf('>', nameEnd + Value.Length);
        if (tagEnd < 0)
            throw new InvalidOperationException(id + ": a member's value opens no tag");
        string tag = block[(nameEnd + Value.Length)..tagEnd];
        string close = "</" + tag + ">" + Close;
        int stop = block.IndexOf(close, tagEnd + 1, StringComparison.Ordinal);
        if (stop < 0)
            throw new InvalidOperationException(id + ": a " + tag + " member does not close");
        return (block[Open.Length..nameEnd], tag, block[(tagEnd + 1)..stop]);
    }

    /// <summary>The name one member block carries.</summary>
    static string MemberName(string id, string block) => MemberParts(id, block).Name;

    /// <summary>
    /// Reads the method name and the member list out of a call body. Both are
    /// read as bytes and not as a document: a member's value is recorded with
    /// the characters the writer emitted, reference included, because the
    /// reference and the character it names are different bytes on the wire and
    /// telling them apart is what the recording is for.
    /// </summary>
    static List<KeyValuePair<string, string>> ParseMembers(string id, string body, out string method)
    {
        var members = new List<KeyValuePair<string, string>>();
        method = null;
        int nameStart = body.IndexOf("<methodName>", StringComparison.Ordinal);
        if (nameStart >= 0)
        {
            int nameEnd = body.IndexOf("</methodName>", nameStart, StringComparison.Ordinal);
            if (nameEnd < 0)
                throw new InvalidOperationException(id + ": the body names no method close");
            method = body[(nameStart + "<methodName>".Length)..nameEnd];
        }
        if (body.Contains("<struct>", StringComparison.Ordinal))
        {
            var (_, blocks, _) = SplitCall(id, body);
            foreach (var block in blocks)
            {
                var (name, tag, text) = MemberParts(id, block);
                members.Add(new(name, tag + ":" + text));
            }
        }
        return members;
    }

    /// <summary>
    /// Substitutes the wall-clock timestamp, after checking the captured value
    /// against the oracle's own clock. The substitution happens here and once,
    /// so the member list the row carries and the body the fixture holds agree.
    /// </summary>
    static List<KeyValuePair<string, string>> NormalizeMembers(
        string method, List<KeyValuePair<string, string>> members)
    {
        var normalized = new List<KeyValuePair<string, string>>(members.Count);
        foreach (var pair in members)
        {
            if (pair.Key != "timestamp")
            {
                normalized.Add(pair);
                continue;
            }
            var parts = pair.Value.Split(':', 2);
            var text = parts.Length > 1 ? parts[1] : string.Empty;
            var observed = long.TryParse(text, NumberStyles.Integer,
                CultureInfo.InvariantCulture, out var seconds) ? seconds : -1L;
            var now = DateTimeOffset.UtcNow.ToUnixTimeSeconds();
            if (Math.Abs(now - observed) > TimestampWindowSeconds)
                throw new InvalidOperationException("the captured " + method + " timestamp " + text
                    + " is " + Math.Abs(now - observed) + " s from the oracle's clock, outside the "
                    + TimestampWindowSeconds.ToString(CultureInfo.InvariantCulture) + " s window");
            normalized.Add(new(pair.Key, parts[0] + ":" + FixedTimestamp));
        }
        return normalized;
    }

    /// <summary>
    /// Re-emits a captured call body with its members in ordinal order. A
    /// member's name and value go out exactly as <see cref="ParseMembers"/>
    /// read them, which is as the writer emitted them: re-escaping here would
    /// turn the <c>&amp;amp;</c> of a value that already carried <c>&amp;amp;</c>
    /// into a spelling the pin never posted. The rendering's own line breaks are
    /// the fixture writer's and not the wire's, which is why
    /// <c>tests/login_flow.rs</c> removes them before comparing bytes, and why
    /// <see cref="RenderingSurvivesTheParser"/> keeps a body whose values carry
    /// a control character or a reference out of the file this produces.
    /// </summary>
    static string RenderCall(string method, List<KeyValuePair<string, string>> members)
    {
        var builder = new StringBuilder();
        builder.Append("<?xml version=\"1.0\" encoding=\"utf-8\"?>\r\n<methodCall><methodName>")
            .Append(Escape(method))
            .Append("</methodName><params><param><value><struct>\n");
        foreach (var pair in members.OrderBy(pair => pair.Key, StringComparer.Ordinal))
        {
            var parts = pair.Value.Split(':', 2);
            var tag = parts[0];
            var text = parts.Length > 1 ? parts[1] : string.Empty;
            builder.Append("<member><name>").Append(pair.Key).Append("</name><value><")
                .Append(tag).Append('>').Append(text).Append("</").Append(tag)
                .Append("></value></member>\n");
        }
        builder.Append("</struct></value></param></params></methodCall>\n");
        return builder.ToString();
    }

    static string Escape(string text) => text
        .Replace("&", "&amp;", StringComparison.Ordinal)
        .Replace("<", "&lt;", StringComparison.Ordinal)
        .Replace(">", "&gt;", StringComparison.Ordinal);
}
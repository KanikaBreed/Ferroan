// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The Q643 capture driver (P5.51b). `generate` writes
// `fixtures/experience/caps.json`; `verify` rebuilds the same document and
// compares it byte for byte, so a pin move moves the fixture instead of
// passing quietly.
//
// What is recorded, and why each half is the pin's:
//
//   gate    ExperienceModule.Initialise (45-64) and RegisterCaps (131-165)
//           over seven shapes of the [Experience] section, naming which of the
//           fourteen the pin registered. The paths themselves are
//           UUID.Random() per agent, so only their shape, their listener
//           registration and their distinctness are recorded, as
//           `object-media-oracle` records the same.
//   cases   The ten read handlers, each run through its own public class over
//           the pin's module, answering the bytes, the status, the content type
//           and any throw. The status and content type the handler left alone
//           are flagged as such and the content type is read out of the
//           pinned assembly, so the recording carries the value the layer
//           really sends.
//   wire    Beside every handler row, the form the pin's own connector posts
//           and the bytes the pin's own served post handler answers for it, so
//           the Rust side is served the pin's bytes and posts the pin's form.
//           Each entry names its shape: `pin` for a read the pin's module makes,
//           `coalesced` for the single read the Rust side makes where the pin
//           makes one per id (deviation 4), and `gated` for a read the pin's
//           scene presence gate closes and the Rust side's does not (deviation
//           8). `pin_calls` records what the pin's module actually asked the
//           service for, so the shapes are visible side by side rather than one
//           standing in for the other.

using System.Net;
using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Region.ClientStack.LindenCaps;
using OpenSim.Services.Connectors;
using OpenSim.Services.Interfaces;

namespace Ferroan.ExperienceCapsOracle;

public static class Program
{
    static readonly JsonSerializerOptions Json = new() { WriteIndented = true };

    static readonly FieldInfo EnabledField =
        typeof(ExperienceModule).GetField("m_Enabled", BindingFlags.NonPublic | BindingFlags.Instance)
        ?? throw new InvalidOperationException("ExperienceModule has no m_Enabled");

    static readonly FieldInfo SceneField =
        typeof(ExperienceModule).GetField("m_scene", BindingFlags.NonPublic | BindingFlags.Instance)
        ?? throw new InvalidOperationException("ExperienceModule has no m_scene");

    public static int Main(string[] args)
    {
        if (args.Length < 2 || (args[0] != "generate" && args[0] != "verify"))
        {
            Console.Error.WriteLine(
                "usage: ExperienceCapsOracle generate|verify <fixtures/experience> --revision <sha> [--doc caps|preferences]");
            return 2;
        }
        Directory.SetCurrentDirectory(AppContext.BaseDirectory);
        string revision = Revision(args);
        string directory = args[1];
        Directory.CreateDirectory(directory);

        var service = new StubService();
        var wire = Harness.Wire(service);
        BaseHttpServer server = wire.server;
        Served served = wire.served;
        ExperienceServicesConnector connector = wire.connector;

        // The Q644 document: the permission cache and the
        // `ExperiencePreferences` handler over it, in `preferences.json`. It
        // is a second capture and not more rows in `caps.json` because that
        // file's case count and byte size are quoted in documents of its own,
        // and regenerating it would make those quotes stale — the same reason
        // `connector-kv.json` and `replies-kv.json` exist beside their first
        // captures.
        if (Doc(args) == "preferences")
        {
            JsonArray preferences;
            try
            {
                preferences = PrefRunner.Run(service, served, connector);
            }
            finally
            {
                server.Stop(true);
            }
            JsonObject prefDocument = new()
            {
                ["pin"] = revision,
                ["backend"] = "in-process",
                ["cases"] = preferences,
            };
            string prefText = prefDocument.ToJsonString(Json) + "\n";
            string prefPath = Path.Combine(directory, "preferences.json");
            if (args[0] == "generate")
            {
                File.WriteAllText(prefPath, prefText);
                Console.WriteLine($"experience preferences: {preferences.Count} rows, "
                    + $"{prefText.Length} bytes");
                return 0;
            }
            if (!File.Exists(prefPath) || File.ReadAllText(prefPath) != prefText)
            {
                Console.Error.WriteLine("experience preferences: fixture does not match this revision");
                return 1;
            }
            Console.WriteLine($"experience preferences: {preferences.Count} rows "
                + $"match at {revision}");
            return 0;
        }

        JsonArray cases;
        JsonArray gate;
        try
        {
            cases = RunCases(service, served, connector);
            gate = Gate();
        }
        finally
        {
            server.Stop(true);
        }

        JsonObject document = new()
        {
            ["pin"] = revision,
            ["backend"] = "in-process",
            ["powers"] = new JsonObject
            {
                // Read out of the pin's OpenMetaverse assembly through the enum
                // the module casts, so a pin that moved a bit moves the record.
                ["experience_admin"] = Rows.Admin,
                ["experience_creator"] = Rows.Creator,
                ["default_content_type"] =
                    (string)Harness.DefaultContentTypeField.GetValue(null),
            },
            ["gate"] = gate,
            ["cases"] = cases,
        };
        string text = document.ToJsonString(Json) + "\n";
        if (args[0] == "generate")
        {
            File.WriteAllText(Path.Combine(directory, "caps.json"), text);
            Console.WriteLine($"experience caps: {gate.Count} gate rows, {cases.Count} handler rows, "
                + $"{text.Length} bytes");
            return 0;
        }
        string path = Path.Combine(directory, "caps.json");
        if (!File.Exists(path) || File.ReadAllText(path) != text)
        {
            Console.Error.WriteLine("experience caps: fixture does not match this revision");
            return 1;
        }
        Console.WriteLine($"experience caps: {gate.Count} gate rows and {cases.Count} handler rows "
            + $"match at {revision}");
        return 0;
    }

    static string Revision(string[] args)
    {
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (args[i] == "--revision")
            {
                return args[i + 1];
            }
        }
        throw new InvalidOperationException("no --revision argument");
    }

    /// <summary>
    /// Which document this run writes or checks: `caps` (the default, the Q643
    /// capture) or `preferences` (the Q644 capture).
    /// </summary>
    static string Doc(string[] args)
    {
        for (int i = 0; i < args.Length - 1; i++)
        {
            if (args[i] == "--doc")
            {
                return args[i + 1];
            }
        }
        return "caps";
    }

    /// <summary>
    /// One gate row: the module over seven shapes of the section, with the
    /// fourteen names `RegisterCaps` registers read back off the `Caps` the
    /// scene's own event produced.
    /// </summary>
    static JsonArray Gate()
    {
        var rows = new JsonArray();
        rows.Add(GateRow("no section", section: false, enabled: null, service: true));
        rows.Add(GateRow("section without the key", section: true, enabled: null, service: true));
        rows.Add(GateRow("enabled false", section: true, enabled: "false", service: true));
        rows.Add(GateRow("enabled true", section: true, enabled: "true", service: true));
        rows.Add(GateRow("enabled True", section: true, enabled: "True", service: true));
        rows.Add(GateRow("enabled one", section: true, enabled: "1", service: true));
        rows.Add(GateRow("enabled empty", section: true, enabled: string.Empty, service: true));
        rows.Add(GateRow("enabled spaced", section: true, enabled: " true ", service: true));
        // Deviation 1's measurement: `RegionLoaded` 98-105 returns before it
        // subscribes anything when the scene holds no `IExperienceService`, so
        // the pin registers no cap for an enabled module with no connector,
        // where this row's gate — `Enabled` alone — grants the ten names.
        rows.Add(GateRow("enabled true, no service", section: true, enabled: "true", service: false));
        return rows;
    }

    static JsonObject GateRow(string label, bool section, string enabled, bool service)
    {
        var config = new IniConfigSource();
        config.AddConfig("Startup");
        if (section)
        {
            var experience = config.AddConfig("Experience");
            if (enabled != null)
            {
                experience.Set("Enabled", enabled);
            }
        }

        var stub = new StubService();
        FixtureScene scene = Harness.NewScene(new Case());
        var module = new ExperienceModule();
        bool threw = false;
        string exception = null;
        try
        {
            if (service)
            {
                // What `RegionLoaded` 98-105 asks for. Without it the method
                // logs and returns before subscribing `OnRegisterCaps`, which
                // is the row below that measures.
                scene.RegisterModuleInterface<IExperienceService>(stub);
            }
            module.Initialise(config);
            module.AddRegion(scene);
            module.RegionLoaded(scene);
        }
        catch (Exception error)
        {
            threw = true;
            exception = error.GetType().Name;
        }

        var server = new OracleServer();
        var caps = new OpenSim.Framework.Capabilities.Caps(
            server, "127.0.0.1", 9000, "/CAPS/oracle/", Rows.AgentA, "Oracle");
        scene.EventManager.TriggerOnRegisterCaps(Rows.AgentA, caps);
        // The non-generic one: `GetCapsLocalPaths` answers
        // `System.Collections.IDictionary`, and the generic `IDictionary<,>`
        // from the implicit usings is the other candidate for the bare name.
        System.Collections.IDictionary paths = caps.CapsHandlers.GetCapsLocalPaths();

        var granted = new JsonArray();
        var grantedPaths = new List<string>();
        foreach (string name in Rows.Registered)
        {
            object value = paths.Contains(name) ? paths[name] : null;
            string path = value as string;
            // The literal path is not recorded. `RegisterHandler` builds it from
            // `UUID.Random()`, so no two runs agree and a byte comparison in
            // `verify` could never hold; its shape, its listener registration
            // and the set being distinct are recorded instead, as
            // `object-media-oracle` records the same two facts.
            bool uuidPath = path != null && path.Length == 37 && path[0] == '/'
                && UUID.TryParse(path[1..], out _);
            if (uuidPath)
            {
                grantedPaths.Add(path);
            }
            granted.Add(new JsonObject
            {
                ["name"] = name,
                ["granted"] = path != null,
                ["path_is_uuid"] = uuidPath,
                ["listener_has_path"] = path != null && server.Find(path) != null,
            });
        }

        return new JsonObject
        {
            ["label"] = label,
            ["section"] = section,
            ["enabled"] = enabled,
            ["service"] = service,
            ["initialise_threw"] = threw,
            ["exception"] = exception,
            ["module_enabled"] = (bool)EnabledField.GetValue(module),
            // `AddRegion` 68-76 returns before it assigns `m_scene` and before
            // it subscribes anything, so a module the gate left off attaches to
            // nothing and `RegionLoaded` 93-111 leaves both events unsubscribed.
            ["scene_attached"] = SceneField.GetValue(module) != null,
            ["caps"] = granted,
            ["paths_distinct"] = grantedPaths.Count == grantedPaths.Distinct().Count(),
        };
    }

    static JsonArray RunCases(StubService service, Served served,
        ExperienceServicesConnector connector)
    {
        var rows = new JsonArray();
        foreach (Case row in Rows.All())
        {
            rows.Add(RunOne(row, service, served, connector));
        }
        return rows;
    }

    static JsonObject RunOne(Case c, StubService service, Served served,
        ExperienceServicesConnector connector)
    {
        service.Permissions = c.Permissions;
        service.Owned = c.Owned;
        service.GroupExperiences = c.GroupExperiences;
        service.Infos = c.Infos;
        service.Found = c.Found;
        service.TakeCalls();

        FixtureScene scene = Harness.NewScene(c);
        ExperienceModule module = Harness.NewModule(scene, service, enabled: true);

        string cacheCall = null;
        if (c.CacheSeen)
        {
            // `OnNewClient` 113-116 fills the cache the cap reads, so the fill
            // is a service call of its own and is kept apart from the handler's.
            Harness.NewClient(scene, c.Agent, c.Powers);
            List<string> fill = service.TakeCalls();
            cacheCall = string.Join(";", fill);
        }
        if (c.Presence)
        {
            Harness.AddPresence(scene, c.Agent, c.Powers);
        }

        BaseStreamHandler handler = Handler(c.Cap, c.Agent, module);
        var request = new Request(c.Method, Rows.CapPath, c.Query);
        var response = new Response();
        byte[] body = null;
        bool threw = false;
        string threwType = string.Empty;
        try
        {
            body = handler.Handle(Rows.CapPath, Stream.Null, request, response);
        }
        catch (Exception error)
        {
            threw = true;
            threwType = error.GetType().Name;
        }
        List<string> pinCalls = service.TakeCalls();

        var wire = new JsonArray();
        foreach ((Action<ExperienceServicesConnector> call, string shape) in c.Wire)
        {
            served.TakePosts();
            bool wireThrew = false;
            string wireThrewType = string.Empty;
            try
            {
                call(connector);
            }
            catch (Exception error)
            {
                wireThrew = true;
                wireThrewType = error.GetType().Name;
            }
            List<(string Form, byte[] Reply)> posts = served.TakePosts();
            wire.Add(new JsonObject
            {
                // `pin` is a read the pin's own module makes; `coalesced` is
                // the one read the Rust side makes where the pin makes several
                // (deviation 4); `gated` is one the pin's presence gate closes
                // and the Rust side's does not (deviation 8). Every shape is
                // the pinned connector's own form and the pinned served
                // handler's own reply bytes.
                ["shape"] = shape,
                ["form"] = posts.Count == 1 ? posts[0].Form : null,
                // A null reply is a call whose service throw reached the wire
                // as a failed post; no Q643 row records one, and the Q644
                // fill-failure row does, through `PrefRunner`.
                ["reply"] = posts.Count == 1 && posts[0].Reply != null
                    ? Convert.ToHexStringLower(posts[0].Reply)
                    : null,
                ["posts"] = posts.Count,
                ["threw"] = wireThrew,
                ["threw_type"] = wireThrewType,
            });
        }

        var powers = new JsonObject();
        foreach ((UUID group, ulong value) in c.Powers)
        {
            powers[group.ToString()] = value;
        }
        var permissions = new JsonObject();
        foreach ((UUID experience, bool allow) in c.Permissions)
        {
            permissions[experience.ToString()] = allow;
        }

        return new JsonObject
        {
            ["label"] = c.Label,
            ["cap"] = c.Cap,
            // The handler's own declared method, read off the pin rather than
            // assumed: all ten are GET, which is what makes another method a
            // miss on the Rust side.
            ["handler_method"] = handler.HttpMethod,
            ["method"] = c.Method,
            ["query"] = c.Query,
            ["path"] = Rows.CapPath,
            ["agent"] = c.Agent.ToString(),
            ["presence"] = c.Presence,
            ["cache_seen"] = c.CacheSeen,
            ["cache_call"] = cacheCall,
            ["estate"] = new JsonObject
            {
                ["allowed"] = Ids(c.Allowed),
                ["key"] = Ids(c.Key),
                ["blocked"] = Ids(c.Blocked),
            },
            ["group_powers"] = powers,
            ["permissions_cache"] = permissions,
            ["service_data"] = new JsonObject
            {
                ["owned"] = Ids(c.Owned),
                ["group_experiences"] = Ids(c.GroupExperiences),
                ["infos"] = Described(c.Infos),
                ["found"] = Described(c.Found),
            },
            ["pin_calls"] = new JsonArray([.. pinCalls.Select(call => (JsonNode)call)]),
            ["wire"] = wire,
            ["status"] = response.StatusCode,
            ["status_set_by_handler"] = response.StatusSet,
            // The content type the pin's HTTP layer writes for a handler that
            // sets none, read from the pinned assembly (see
            // `Harness.DefaultContentTypeField`).
            ["content_type"] = response.ContentType
                ?? (string)Harness.DefaultContentTypeField.GetValue(null),
            ["content_type_set_by_handler"] = response.ContentTypeSet,
            ["body"] = body == null ? null : Encoding.UTF8.GetString(body),
            ["body_length"] = body?.Length ?? 0,
            ["body_sha256"] = body == null
                ? null
                : Convert.ToHexString(SHA256.HashData(body)).ToLowerInvariant(),
            ["threw"] = threw,
            ["threw_type"] = threwType,
        };
    }

    /// <summary>
    /// The handler the pin's own `RegisterCaps` 131-165 constructs for one
    /// name, with the same two arguments and the same fixed path, so the run is
    /// the registered handler and not a look-alike.
    /// </summary>
    static BaseStreamHandler Handler(string cap, UUID agent, ExperienceModule module) => cap switch
    {
        "GetExperiences" => new GetExperiencesGetHandler(Rows.CapPath, agent, module),
        "GetAdminExperiences" => new GetAdminExperiencesGetHandler(Rows.CapPath, agent, module),
        "GetCreatorExperiences" => new GetCreatorExperiencesGetHandler(Rows.CapPath, agent, module),
        "GetExperienceInfo" => new GetExperienceInfoGetHandler(Rows.CapPath, agent, module),
        "IsExperienceAdmin" => new IsExperienceAdminGetHandler(Rows.CapPath, agent, module),
        "IsExperienceContributor" => new IsExperienceContributorGetHandler(Rows.CapPath, agent, module),
        "RegionExperiences" => new RegionExperiencesGetHandler(Rows.CapPath, agent, module),
        "GroupExperiences" => new GroupExperiencesGetHandler(Rows.CapPath, agent, module),
        "FindExperienceByName" => new FindExperienceByNameGetHandler(Rows.CapPath, agent, module),
        "ExperienceQuery" => new ExperienceQueryGetHandler(Rows.CapPath, agent, module),
        _ => throw new InvalidOperationException("no read handler for " + cap),
    };

    static JsonObject Describe(ExperienceInfo info) => new()
    {
        ["public_id"] = info.public_id.ToString(),
        ["owner_id"] = info.owner_id.ToString(),
        ["name"] = info.name,
        ["description"] = info.description,
        ["group_id"] = info.group_id.ToString(),
        ["logo"] = info.logo.ToString(),
        ["marketplace"] = info.marketplace,
        ["slurl"] = info.slurl,
        ["properties"] = info.properties,
        ["maturity"] = info.maturity,
    };

    static JsonArray Described(ExperienceInfo[] infos) =>
        new([.. infos.Select(info => (JsonNode)Describe(info))]);

    static JsonArray Ids(UUID[] ids) => new([.. ids.Select(id => (JsonNode)id.ToString())]);
}
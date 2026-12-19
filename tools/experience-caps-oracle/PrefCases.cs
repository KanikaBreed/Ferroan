// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The Q644 capture: the permission cache — `OnNewClient`'s fill (113-116),
// `GetExperiencePermission` (355-365), `SetExperiencePermissions` (367-387),
// the two list reads (406-438) — and the `ExperiencePreferences` handler
// (169-188, 213-238) over it.
//
// A row is a sequence of steps run against ONE module, so the cache's own
// semantics are in the record: a refill replaces the entry wholesale, a
// replaced row keeps its place, a refused write writes nothing, and a failed
// fill leaves the cache as it was. The `get` and `dispatch` steps run through
// the `SimpleStreamHandler` the pin's own `RegisterCaps` 161-165 registered —
// found through the scene's caps event and the listener's handler table — so
// the 405 of the dispatch default and the 500 of `SimpleStreamHandler.Handle`'s
// catch are the registered handler's own answers, and not a look-alike's.
//
// The wire halves are the pin's too: each successful `fill` and every `set`
// step records the form the pinned connector posts and the bytes the pinned
// served post handler answers for it over the step's service data, so the Rust
// side is served the pin's bytes and posts the pin's form. A failed fill's wire
// half is the connector's own throw against a dead endpoint — the transport
// failure `OnNewClient` meets when the service cannot be reached, which
// `TriggerOnNewClient`'s catch (1322-1331) continues past — recorded with a
// null form, because the post never arrives at a served handler. The served
// handler's own catch is a different wiring: a service throw behind it answers
// a `FailureResult` document over a 200, which the connector parses into an
// empty map and the assignment stores. No row claims that one; the Rust stub
// answers the dead endpoint's stand-in with the error the failed fill folds,
// and the form it posts is the one the row's successful fill recorded.
//
// The `{registered_path}` token in a `get` step's query stands for the
// handler's registered path, which `UUID.Random()` builds per run and which no
// two runs agree on; the replay substitutes its own path, and the handler's
// split counts on it exactly as the pin's does.
//
// PUT and DELETE are not recorded: `HandlePutExperiencePreferences` and
// `HandleDeleteExperiencePreferences` are Q669's row (P5.51c), and this
// capture records only what Q644's Rust side answers today.

using System.Reflection;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using OpenMetaverse;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Region.ClientStack.LindenCaps;
using OpenSim.Services.Connectors;
using OpenSim.Services.Interfaces;

namespace Ferroan.ExperienceCapsOracle;

/// <summary>One step of a preferences row, and what it carries.</summary>
sealed class PrefStep
{
    /// <summary>`fill`, `set`, `get`, `dispatch`, `permission`, `lists` or `get_experiences`.</summary>
    public string Kind = "";
    /// <summary>The method a `get` or `dispatch` step sends.</summary>
    public string Method = "GET";
    /// <summary>The raw query a `get` step sends, placeholder token included as written.</summary>
    public string Query = "";
    /// <summary>The experience a `set` or `permission` step names.</summary>
    public UUID Experience = UUID.Zero;
    /// <summary>The `allow` a `set` step writes.</summary>
    public bool Allow = true;
    /// <summary>What the service's update answers, which 370 branches on.</summary>
    public bool UpdateResult = true;
    /// <summary>The permissions a `fill` step's service holds.</summary>
    public Dictionary<UUID, bool> Permissions = new();
    /// <summary>Whether a `fill` step's service throws on the fetch.</summary>
    public bool FetchThrows = false;
}

/// <summary>One recorded row: one module, one agent, a sequence of steps.</summary>
sealed class PrefRow
{
    public string Label = "";
    public string Note = "";
    public UUID Agent = Rows.AgentA;
    public List<PrefStep> Steps = [];
}

/// <summary>The rows, in the order the cache's story runs.</summary>
static class PrefRows
{
    public static List<PrefRow> All()
    {
        var rows = new List<PrefRow>();

        // The fill and the three answers 355-365 gives: Allowed, Blocked and
        // the None of an experience the entry does not hold.
        rows.Add(Row("fill fills the entry",
            "`OnNewClient` 113-116 assigns the service's map to the agent's entry; "
            + "the permission reads answer from it, and the None of an id the entry "
            + "does not hold is the third answer.",
            [Fill(new() { [Rows.First] = true, [Rows.Second] = false }),
             Permission(Rows.First), Permission(Rows.Second), Permission(Rows.Third),
             Lists()]));

        // An entry the service filled empty: the lists are empty and every
        // read answers None, the same answers a cold cache gives — which is
        // what makes the two indistinguishable on the read path.
        rows.Add(Row("fill with an empty entry",
            "A service with no permissions for the agent fills an empty entry; the "
            + "lists are empty and every id reads None.",
            [Fill(new()), Lists(), Permission(Rows.First)]));

        // The cold-cache GET, the key row: the handler reads the cache and
        // posts nothing, so a lazy-fill port that read the service per request
        // answers a different row — or posts a form this row does not have.
        rows.Add(Row("get over a cold cache",
            "No fill ran: the GET answers the None shape — `<undef />` in both "
            + "arrays — with no service call, which is what kills a lazy-fill "
            + "port whose GET reads the service.",
            [Get(Rows.First.ToString()), Lists()]));

        // The four GET shapes the query parse turns on: the held id, the id
        // the entry does not hold, the compact spelling that comes back dashed
        // and the spelling carrying a tail the parse ignores.
        rows.Add(Row("get answers allowed",
            "The held-and-allowed id answers `<uuid>` under `experiences` and "
            + "`<undef />` under `blocked`.",
            [Fill(new() { [Rows.First] = true }), Get(Rows.First.ToString())]));
        rows.Add(Row("get answers blocked",
            "The held-and-blocked id answers the other way round.",
            [Fill(new() { [Rows.Second] = false }), Get(Rows.Second.ToString())]));
        rows.Add(Row("get answers none for an id not held",
            "An id the entry does not hold answers `<undef />` in both arrays with "
            + "the 200 — the None arm of 227-231.",
            [Fill(new() { [Rows.First] = true }), Get(Rows.Second.ToString())]));
        rows.Add(Row("get answers the compact id dashed",
            "The static `UUID.Parse` 223 takes the 32-digit body, and the answer "
            + "writes the parsed id — dashed — not the spelling the query carried.",
            [Fill(new() { [Rows.First] = true }), Get("66666666666646668666666666666666")]));
        rows.Add(Row("get ignores the tail",
            "The parse ignores what follows the id, and the answer writes the "
            + "parsed id.",
            [Fill(new() { [Rows.First] = true }), Get(Rows.First.ToString() + "tail")]));

        // The two throws-and-splits the handler's own shape turns on: the
        // malformed value and the empty query, which `UUID.Parse` throws on
        // and `SimpleStreamHandler.Handle`'s catch answers with the 500 and no
        // body, and the query carrying the path, which makes the `Split` answer
        // three parts and the handler write nothing — the empty 200.
        rows.Add(Row("get malformed id is the handler's 500",
            "`UUID.Parse` throws on the text, the registered handler's own catch "
            + "sets the 500, and no body is written.",
            [Fill(new() { [Rows.First] = true }), Get("not-a-uuid")]));
        rows.Add(Row("get empty query is the handler's 500",
            "The empty query parses to the empty string, which `UUID.Parse` "
            + "throws on the same way.",
            [Fill(new() { [Rows.First] = true }), Get(string.Empty)]));
        rows.Add(Row("get query carrying the path writes nothing",
            "The path occurs twice in the URL, the `Split` answers three parts, "
            + "the `if` at 219 is false and the handler writes no body: the empty "
            + "200 at 234-237.",
            [Fill(new() { [Rows.First] = true }),
             Get("{registered_path}?" + Rows.First)]));

        // The dispatch default: a method the switch names none of takes the
        // 405 with no body, and the cache is not read.
        rows.Add(Row("dispatch post is the 405",
            "The default branch 182-186 sets the 405 and returns; no body and no "
            + "cache read.",
            [Dispatch("POST")]));

        // The write half 367-387: the append, the in-place replace, the
        // refused write, the cold-cache entry the 372-373 step creates, and
        // the cap read over a written cache. The script branch 377-384 is
        // Q721's; every row here runs without a presence, so
        // `TryGetScenePresence` closes it on the pin's side too.
        rows.Add(Row("set allow appends the row",
            "An accepted write of an id the entry does not hold appends it last, "
            + "and the lists enumerate the new order.",
            [Fill(new() { [Rows.First] = true, [Rows.Second] = false }),
             Set(Rows.Third, true), Lists()]));
        rows.Add(Row("set block replaces in place",
            "An accepted write of a held id replaces its value and keeps its "
            + "place — the indexer set at 375 — so the blocked list keeps the "
            + "first row's position.",
            [Fill(new() { [Rows.First] = true, [Rows.Second] = false }),
             Set(Rows.First, false), Lists()]));
        rows.Add(Row("set refused leaves the cache",
            "The service's `false` at 370 skips the whole write half: the "
            + "returned false, the cache as it was, and no entry created.",
            [Fill(new() { [Rows.First] = true }),
             Set(Rows.Second, true, updateResult: false), Lists()]));
        rows.Add(Row("set over a cold cache creates the entry",
            "The 372-373 step: an accepted write for an agent the cache never "
            + "saw creates the entry with the one row.",
            [Set(Rows.First, true), Lists(), Permission(Rows.First)]));
        rows.Add(Row("set over a cold cache refused creates nothing",
            "A refused write for a cold agent creates no entry: the lists stay "
            + "empty and the GET still answers the cold shape.",
            [Set(Rows.Second, true, updateResult: false), Lists(),
             Get(Rows.Second.ToString())]));
        rows.Add(Row("set then get_experiences reads the set",
            "The cap the cache serves after a write: `GetExperiences` answers the "
            + "written row under `blocked` beside the filled one under "
            + "`experiences`.",
            [Fill(new() { [Rows.First] = true }), Set(Rows.Second, false),
             GetExperiences()]));

        // The refill and the failed fill: the second fill replaces the entry
        // wholesale — the pin's assignment at 114, not a merge — and the
        // failed fill leaves the cache exactly as it was, the `EventManager`'s
        // catch 1322-1331 continuing past the throw.
        rows.Add(Row("refill replaces the entry wholesale",
            "A second `OnNewClient` for the same agent assigns the service's new "
            + "map over the old entry: the first fill's rows are gone, not "
            + "merged.",
            [Fill(new() { [Rows.First] = true }), Fill(new() { [Rows.Second] = false }),
             Lists(), Permission(Rows.First)]));
        rows.Add(Row("failed fill leaves the cache",
            "The service throws on the second fetch: the delegate's throw reaches "
            + "`TriggerOnNewClient`'s catch, the cache keeps the first fill, and "
            + "the wire records the failed post.",
            [Fill(new() { [Rows.First] = true }), FillThrows(), Lists(),
             Permission(Rows.First)]));

        return rows;
    }

    private static PrefRow Row(string label, string note, PrefStep[] steps) => new()
    {
        Label = label,
        Note = note,
        Steps = [.. steps],
    };

    private static PrefStep Fill(Dictionary<UUID, bool> permissions) => new()
    {
        Kind = "fill",
        Permissions = permissions,
    };

    private static PrefStep FillThrows() => new()
    {
        Kind = "fill",
        FetchThrows = true,
    };

    private static PrefStep Set(UUID experience, bool allow, bool updateResult = true) => new()
    {
        Kind = "set",
        Experience = experience,
        Allow = allow,
        UpdateResult = updateResult,
    };

    private static PrefStep Get(string query) => new()
    {
        Kind = "get",
        Query = query,
    };

    private static PrefStep Dispatch(string method) => new()
    {
        Kind = "dispatch",
        Method = method,
    };

    private static PrefStep Permission(UUID experience) => new()
    {
        Kind = "permission",
        Experience = experience,
    };

    private static PrefStep Lists() => new()
    {
        Kind = "lists",
    };

    private static PrefStep GetExperiences() => new()
    {
        Kind = "get_experiences",
    };
}

/// <summary>
/// Runs the preference rows: one module per row over the registered
/// `SimpleStreamHandler`, one served loopback for the whole run, and the
/// connector beside them. Every answer recorded here is the pin's own — the
/// module's, the registered handler's or the served post handler's — over the
/// stub service holding the step's data.
/// </summary>
static class PrefRunner
{
    static readonly FieldInfo PermissionsField =
        typeof(ExperienceModule).GetField("m_ExperiencePermissions",
            BindingFlags.NonPublic | BindingFlags.Instance)
        ?? throw new InvalidOperationException("ExperienceModule has no m_ExperiencePermissions");

    public static JsonArray Run(StubService service, Served served,
        ExperienceServicesConnector connector)
    {
        var cases = new JsonArray();
        foreach (PrefRow row in PrefRows.All())
        {
            cases.Add(RunOne(row, service, served, connector));
        }
        return cases;
    }

    static JsonObject RunOne(PrefRow row, StubService service, Served served,
        ExperienceServicesConnector connector)
    {
        service.UpdateResult = false;
        service.FetchThrows = false;
        service.TakeCalls();
        FixtureScene scene = Harness.NewScene(new Case());
        ExperienceModule module = Harness.NewModule(scene, service, enabled: true);

        // The registered handler, through the pin's own registration:
        // `RegisterCaps` 161-165 registers the name with
        // `RegisterSimpleHandler` at a `UUID.Random()` path, the scene's caps
        // event hands the module the `Caps`, and the listener's handler table
        // hands the run back the `SimpleStreamHandler` a real request would
        // reach.
        var server = new OracleServer();
        var caps = new OpenSim.Framework.Capabilities.Caps(
            server, "127.0.0.1", 9000, "/CAPS/oracle/", row.Agent, "Oracle");
        scene.EventManager.TriggerOnRegisterCaps(row.Agent, caps);
        System.Collections.IDictionary paths = caps.CapsHandlers.GetCapsLocalPaths();
        string prefsPath = paths.Contains("ExperiencePreferences")
            ? (string)paths["ExperiencePreferences"]
            : null;
        ISimpleStreamHandler handler = prefsPath == null ? null : server.Find(prefsPath);
        if (handler == null)
        {
            throw new InvalidOperationException("the listener holds no ExperiencePreferences handler");
        }
        // The registered path's shape: `/caps/` over a `UUID.Random()`, the
        // 42 characters `RegisterCaps` 161-165's `string.Format` builds. (The
        // gate rows' `path_is_uuid` column checks a 37-character `/{uuid}`
        // shape and so records false for these paths; the literal path is
        // irreproducible between runs either way, which is why the one query
        // carrying it records the `{registered_path}` token.)
        bool pathIsCapsUuid = prefsPath.StartsWith("/caps/")
            && UUID.TryParse(prefsPath["/caps/".Length..], out _);

        var steps = new JsonArray();
        foreach (PrefStep step in row.Steps)
        {
            steps.Add(RunStep(step, row, module, scene, service, served, connector,
                handler, prefsPath));
        }

        return new JsonObject
        {
            ["label"] = row.Label,
            ["note"] = row.Note,
            ["agent"] = row.Agent.ToString(),
            // The script branch 377-384 is Q721's: the rows run without a
            // presence, so `TryGetScenePresence` 379 closes it on the pin's
            // side and the recorded set answers are the cache's alone.
            ["presence"] = false,
            ["path_is_caps_uuid"] = pathIsCapsUuid,
            ["steps"] = steps,
        };
    }

    static JsonObject RunStep(PrefStep step, PrefRow row, ExperienceModule module,
        FixtureScene scene, StubService service, Served served,
        ExperienceServicesConnector connector, ISimpleStreamHandler handler,
        string prefsPath)
    {
        JsonObject obj = new() { ["kind"] = step.Kind };
        switch (step.Kind)
        {
            case "fill":
            {
                service.Permissions = step.Permissions;
                service.FetchThrows = step.FetchThrows;
                service.TakeCalls();
                // The trigger catches the delegate's throw itself, so a
                // throwing fetch is recorded by what it left, not by a throw
                // here.
                Harness.NewClient(scene, row.Agent, new Dictionary<UUID, ulong>());
                obj["call"] = string.Join(";", service.TakeCalls());
                // A successful fill's wire half is the pin's connector
                // posting to the pin's served handler. A failed fill's is
                // the connector's own throw against a dead endpoint: the
                // transport failure `OnNewClient` meets when the service
                // cannot be reached, which `TriggerOnNewClient`'s catch
                // continues past. The served handler is not in that chain —
                // its own catch would answer a `FailureResult` document over
                // a 200, which the connector parses into an empty map and
                // the assignment stores, a different wiring this row does not
                // claim to model — so no form is recorded from the served
                // side, and the form the Rust stub fails is the one the row's
                // successful fill recorded, byte for byte.
                obj["wire"] = step.FetchThrows
                    ? DeadEndpointWire(row.Agent)
                    : WireCall(served, connector,
                        c => c.FetchExperiencePermissions(row.Agent));
                AddCache(obj, module, row.Agent);
                break;
            }
            case "set":
            {
                service.UpdateResult = step.UpdateResult;
                service.TakeCalls();
                obj["experience"] = step.Experience.ToString();
                obj["allow"] = step.Allow;
                obj["update_result"] = step.UpdateResult;
                obj["returned"] = module.SetExperiencePermissions(
                    row.Agent, step.Experience, step.Allow);
                obj["call"] = string.Join(";", service.TakeCalls());
                ExperiencePermission permission = step.Allow
                    ? ExperiencePermission.Allowed
                    : ExperiencePermission.Blocked;
                obj["wire"] = WireCall(served, connector,
                    c => c.UpdateExperiencePermissions(row.Agent, step.Experience, permission));
                AddCache(obj, module, row.Agent);
                break;
            }
            case "get":
            case "dispatch":
            {
                string query = step.Query.Replace("{registered_path}", prefsPath);
                var request = new Request(step.Method, prefsPath, query);
                var response = new Response();
                served.TakePosts();
                handler.Handle(request, response);
                // The GET reads the cache and posts nothing; a row that
                // records a post here records a port's lazy fill, not the pin.
                obj["posts"] = served.TakePosts().Count;
                obj["method"] = step.Method;
                obj["query"] = step.Query;
                AddHttp(obj, response);
                break;
            }
            case "permission":
            {
                obj["experience"] = step.Experience.ToString();
                obj["answer"] = module
                    .GetExperiencePermission(row.Agent, step.Experience)
                    .ToString();
                break;
            }
            case "lists":
            {
                AddLists(obj, module, row.Agent);
                break;
            }
            case "get_experiences":
            {
                // The cap the cache serves, over the same module: its own
                // handler class, the same path the Q643 rows run under, the
                // empty query it reads.
                var getHandler = new GetExperiencesGetHandler(Rows.CapPath, row.Agent, module);
                var request = new Request("GET", Rows.CapPath, string.Empty);
                var response = new Response();
                byte[] body = getHandler.Handle(Rows.CapPath, Stream.Null, request, response);
                obj["status"] = response.StatusCode;
                obj["body"] = body == null ? null : Encoding.UTF8.GetString(body);
                obj["body_length"] = body?.Length ?? 0;
                obj["body_sha256"] = body == null
                    ? null
                    : Convert.ToHexString(SHA256.HashData(body)).ToLowerInvariant();
                break;
            }
            default:
                throw new InvalidOperationException("unknown step kind " + step.Kind);
        }
        return obj;
    }

    /// <summary>
    /// The connector's own throw against a dead endpoint — the transport
    /// failure behind a failed fill. The post never arrives, so no form is
    /// recorded from the served side; a dead endpoint that answers is a run
    /// defect, not a recording, and throws instead of being one.
    /// </summary>
    static JsonObject DeadEndpointWire(UUID agent)
    {
        uint port = Harness.FreePort();
        var connector = new ExperienceServicesConnector($"http://127.0.0.1:{port}");
        bool threw = false;
        string threwType = string.Empty;
        try
        {
            connector.FetchExperiencePermissions(agent);
        }
        catch (Exception error)
        {
            threw = true;
            threwType = error.GetType().Name;
        }
        if (!threw)
        {
            throw new InvalidOperationException(
                $"the dead endpoint {port} answered the connector's post");
        }
        return new JsonObject
        {
            ["form"] = null,
            ["reply"] = null,
            ["posts"] = 0,
            ["threw"] = threw,
            ["threw_type"] = threwType,
        };
    }

    /// <summary>
    /// One service call through the pin's connector over the pin's served post
    /// handler: the form and the reply bytes the Rust side is served, or the
    /// throw a service failure behind the post produced.
    /// </summary>
    static JsonObject WireCall(Served served, ExperienceServicesConnector connector,
        Action<ExperienceServicesConnector> call)
    {
        served.TakePosts();
        bool threw = false;
        string threwType = string.Empty;
        try
        {
            call(connector);
        }
        catch (Exception error)
        {
            threw = true;
            threwType = error.GetType().Name;
        }
        List<(string Form, byte[] Reply)> posts = served.TakePosts();
        return new JsonObject
        {
            ["form"] = posts.Count == 1 ? posts[0].Form : null,
            ["reply"] = posts.Count == 1 && posts[0].Reply != null
                ? Convert.ToHexStringLower(posts[0].Reply)
                : null,
            ["posts"] = posts.Count,
            ["threw"] = threw,
            ["threw_type"] = threwType,
        };
    }

    static void AddHttp(JsonObject obj, Response response)
    {
        obj["status"] = response.StatusCode;
        obj["status_set_by_handler"] = response.StatusSet;
        obj["content_type"] = response.ContentType
            ?? (string)Harness.DefaultContentTypeField.GetValue(null);
        obj["content_type_set_by_handler"] = response.ContentTypeSet;
        // A null body is a body the handler never wrote — the 405 default and
        // the catch's 500 — and an empty one is the handler's own empty write,
        // the three-part split at 234-237. The wire carries both as no bytes;
        // the record keeps the difference.
        obj["body"] = response.RawBuffer == null
            ? null
            : Encoding.UTF8.GetString(response.RawBuffer);
        obj["body_length"] = response.RawBuffer?.Length ?? 0;
        obj["body_sha256"] = response.RawBuffer == null
            ? null
            : Convert.ToHexString(SHA256.HashData(response.RawBuffer)).ToLowerInvariant();
    }

    /// <summary>
    /// The cache after a step: the two lists the cap's `foreach` enumerates,
    /// in the pin's insertion order, and the dictionary itself read through
    /// the field the module's own methods read.
    /// </summary>
    static void AddCache(JsonObject obj, ExperienceModule module, UUID agent)
    {
        AddLists(obj, module, agent);
        var cache = (Dictionary<UUID, Dictionary<UUID, bool>>)PermissionsField.GetValue(module);
        var after = new JsonObject();
        if (cache != null && cache.TryGetValue(agent, out Dictionary<UUID, bool> entry)
                && entry != null)
        {
            foreach ((UUID experience, bool allow) in entry)
            {
                after[experience.ToString()] = allow;
            }
        }
        obj["cache_after"] = after;
    }

    static void AddLists(JsonObject obj, ExperienceModule module, UUID agent)
    {
        obj["allowed"] = new JsonArray(
            [.. module.GetAllowedExperiences(agent).Select(id => (JsonNode)id.ToString())]);
        obj["blocked"] = new JsonArray(
            [.. module.GetBlockedExperiences(agent).Select(id => (JsonNode)id.ToString())]);
    }
}
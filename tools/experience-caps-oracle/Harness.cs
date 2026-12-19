// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The pieces the Q643 capture is built from, each one the pin's own code or a
// documented stand-in for it. Nothing here answers a question the pin does not
// answer: the module, the ten handlers, the served post handler and the
// connector are the pin's, and the four stand-ins are the scene shell, the
// service's data, the agent's group-power cache and the HTTP request the
// handlers read. Each is written beside the pin line that makes it safe.

using System.Collections;
using System.Collections.Specialized;
using System.Net;
using System.Net.Sockets;
using System.Reflection;
using System.Runtime.CompilerServices;
using System.Text;
using System.Web;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Region.ClientStack.LindenCaps;
using OpenSim.Region.Framework.Scenes;
using OpenSim.Server.Handlers.Experience;
using OpenSim.Services.Connectors;
using OpenSim.Services.Interfaces;

namespace Ferroan.ExperienceCapsOracle;

/// <summary>
/// A <see cref="Scene"/> over a bare <see cref="RegionInfo"/>, as
/// `object-media-oracle` builds one: the module reads
/// `RegionInfo.EstateSettings` and `GetScenePresence`, and needs no terrain,
/// no store and no listener behind either.
/// </summary>
sealed class FixtureScene(RegionInfo info, IConfigSource config) : Scene(info)
{
    protected override IConfigSource GetConfig() => config;
}

/// <summary>
/// The experience service the module is answered by. It holds one case's data
/// and logs every call, so the fixture records what the pin's module asked for
/// and not only what it answered. The fifteen members are
/// `IExperienceService.cs` 95-111; the seven key-value members are never reached
/// by a read cap and answer the defaults rather than throwing, so a case that
/// did reach one is recorded as a call and not as a failure.
/// </summary>
sealed class StubService : IExperienceService
{
    public Dictionary<UUID, bool> Permissions = new();
    public UUID[] Owned = [];
    public UUID[] GroupExperiences = [];
    public ExperienceInfo[] Infos = [];
    public ExperienceInfo[] Found = [];
    public readonly List<string> Calls = [];

    /// <summary>
    /// What `UpdateExperiencePermissions` answers, which is what
    /// `SetExperiencePermissions` 370 branches on: a refused write leaves the
    /// cache alone, an accepted one writes. Q643's rows never set it — the
    /// stub's own `false` default is what they recorded — so the Q644 flag
    /// moves no Q643 byte.
    /// </summary>
    public bool UpdateResult = false;

    /// <summary>
    /// Whether `FetchExperiencePermissions` throws, which is what a service
    /// the region cannot reach looks like from the module: `OnNewClient` 113-116
    /// throws inside it, and `EventManager.TriggerOnNewClient` 1322-1331
    /// catches the delegate's throw and continues, so the failed fill leaves
    /// the cache exactly as it was.
    /// </summary>
    public bool FetchThrows = false;

    private void Log(string call)
    {
        lock (Calls)
        {
            Calls.Add(call);
        }
    }

    public Dictionary<UUID, bool> FetchExperiencePermissions(UUID agent_id)
    {
        Log($"getpermissions {agent_id}");
        if (FetchThrows)
        {
            throw new InvalidOperationException("the stub service is set to throw on the fetch");
        }
        return Permissions;
    }

    public bool UpdateExperiencePermissions(UUID agent_id, UUID experience, ExperiencePermission perm)
    {
        Log($"updatepermission {agent_id} {experience} {perm}");
        return UpdateResult;
    }

    public ExperienceInfo[] GetExperienceInfos(UUID[] experiences)
    {
        Log("getexperienceinfos " + string.Join(",", experiences.Select(id => id.ToString())));
        return Infos.Where(info => experiences.Contains(info.public_id)).ToArray();
    }

    public UUID[] GetAgentExperiences(UUID agent_id)
    {
        Log($"getagentexperiences {agent_id}");
        return Owned;
    }

    public ExperienceInfo UpdateExperienceInfo(ExperienceInfo info)
    {
        Log("updateexperienceinfo " + info?.public_id.ToString());
        return info;
    }

    public ExperienceInfo[] FindExperiencesByName(string search)
    {
        Log($"findexperiences {search}");
        return Found;
    }

    public UUID[] GetGroupExperiences(UUID group_id)
    {
        Log($"getgroupexperiences {group_id}");
        return GroupExperiences;
    }

    public UUID[] GetExperiencesForGroups(UUID[] groups)
    {
        Log("getexperiencesforgroups " + string.Join(",", groups.Select(id => id.ToString())));
        return GroupExperiences;
    }

    public string GetKeyValue(UUID experience, string key)
    {
        Log($"getkeyvalue {experience} {key}");
        return null;
    }

    public string CreateKeyValue(UUID experience, string key, string value)
    {
        Log($"createkeyvalue {experience} {key}");
        return string.Empty;
    }

    public string UpdateKeyValue(UUID experience, string key, string val, bool check, string original)
    {
        Log($"updatekeyvalue {experience} {key}");
        return string.Empty;
    }

    public string DeleteKey(UUID experience, string key)
    {
        Log($"deletekey {experience} {key}");
        return string.Empty;
    }

    public int GetKeyCount(UUID experience)
    {
        Log($"getkeycount {experience}");
        return 0;
    }

    public string[] GetKeys(UUID experience, int start, int count)
    {
        Log($"getkeys {experience} {start} {count}");
        return [];
    }

    public int GetSize(UUID experience)
    {
        Log($"getsize {experience}");
        return 0;
    }

    public List<string> TakeCalls()
    {
        lock (Calls)
        {
            List<string> copy = [.. Calls];
            Calls.Clear();
            return copy;
        }
    }
}

/// <summary>
/// An <see cref="IClientAPI"/> that answers the two members the module's read
/// path touches: `AgentId` (113-116, through `OnNewClient`) and the two
/// `GetGroupPowers` overloads (689, 693). The pin's own test double cannot
/// stand in — `TestClient.GetGroupPowers()` answers an empty dictionary
/// (`Tests.Common/Mock/TestClient.cs` 432-442) — so the powers come from a
/// proxy, the shape `tools/parcel-props-oracle` uses. Every other member
/// throws by name, so a case that reaches one fails the run instead of
/// answering something the pin would not.
/// </summary>
public class ClientProxy : DispatchProxy
{
    private UUID m_agent;
    private Dictionary<UUID, ulong> m_powers;

    public static T For<T>(UUID agent, Dictionary<UUID, ulong> powers)
        where T : class
    {
        T proxy = Create<T, ClientProxy>();
        ((ClientProxy)(object)proxy).m_agent = agent;
        ((ClientProxy)(object)proxy).m_powers = powers;
        return proxy;
    }

    protected override object Invoke(MethodInfo method, object[] args)
    {
        // A property accessor arrives under its getter's name, not the
        // property's: `DispatchProxy.Invoke` is handed the `MethodInfo` of
        // `get_AgentId` for `client.AgentId`.
        if (method.Name == "get_AgentId" || method.Name == nameof(IClientAPI.AgentId))
        {
            return m_agent;
        }
        return method.Name switch
        {
            "GetGroupPowers" when args.Length == 0 => m_powers,
            "GetGroupPowers" => m_powers.TryGetValue((UUID)args[0], out ulong value) ? value : 0UL,
            _ => throw new NotSupportedException("IClientAPI." + method.Name),
        };
    }
}

/// <summary>
/// Enough of <see cref="IOSHttpRequest"/> for the ten read handlers, and the
/// one piece of the real request the handlers depend on: `OSHttpRequest`'s
/// `Query` and `QueryFlags` are built lazily by the private
/// `BuildQueryHashtable` (115-131, 278-294), which puts a non-empty name in
/// `Query` and an empty or null one in `QueryFlags`. A fake that left `Query`
/// empty would answer `GroupExperiences`' `Query.ContainsKey("")` and
/// `IsExperience*`'s `Query["experience_id"]` differently from the pin, so the
/// routing is replicated here over the runtime's own `ParseQueryString`, the
/// same call the handlers make.
/// </summary>
sealed class Request : IOSHttpRequest
{
    private readonly NameValueCollection m_parsed;

    public Request(string method, string path, string query)
    {
        HttpMethod = method;
        RawUrl = query.Length == 0 ? path : path + "?" + query;
        UriPath = path;
        Url = new Uri("http://127.0.0.1:9000" + RawUrl);
        RemoteIPEndPoint = new IPEndPoint(IPAddress.Loopback, 9);
        m_parsed = HttpUtility.ParseQueryString(query);
        QueryString = m_parsed;
        foreach (DictionaryEntry entry in BuildHashtable(m_parsed))
        {
            Query[(string)entry.Key] = entry.Value;
        }
        foreach (string flag in BuildFlags(m_parsed))
        {
            QueryFlags.Add(flag);
        }
    }

    /// <summary>`BuildQueryHashtable` 283-292, the `Query` half.</summary>
    private static IEnumerable BuildHashtable(NameValueCollection parsed)
    {
        var table = new Hashtable();
        for (int i = 0; i < parsed.Count; ++i)
        {
            string name = parsed.GetKey(i);
            if (!string.IsNullOrEmpty(name))
            {
                table[name] = parsed[i];
            }
        }
        return table;
    }

    /// <summary>`BuildQueryHashtable` 288-290, the `QueryFlags` half.</summary>
    private static IEnumerable<string> BuildFlags(NameValueCollection parsed)
    {
        for (int i = 0; i < parsed.Count; ++i)
        {
            string name = parsed.GetKey(i);
            if (string.IsNullOrEmpty(name))
            {
                yield return parsed[i];
            }
        }
    }

    public string[] AcceptTypes { get; } = [];
    public Encoding ContentEncoding { get; } = Encoding.UTF8;
    public long ContentLength => 0;
    public long ContentLength64 => 0;
    public string ContentType { get; } = "text/xml";
    public bool HasEntityBody => false;
    public NameValueCollection Headers { get; } = new();
    public string HttpMethod { get; }
    public Stream InputStream { get; } = Stream.Null;
    public bool IsSecured => false;
    public bool KeepAlive => false;
    public NameValueCollection QueryString { get; }
    public Hashtable Query { get; } = new();
    public HashSet<string> QueryFlags { get; } = new();
    public Dictionary<string, string> QueryAsDictionary { get; } = new();
    public string RawUrl { get; }
    public IPEndPoint RemoteIPEndPoint { get; }
    public IPEndPoint LocalIPEndPoint { get; } = new(IPAddress.Loopback, 9000);
    public Uri Url { get; }
    public string UriPath { get; }
    public string UserAgent { get; } = "experience-caps-oracle";
    public double ArrivalTS => 0;
}

/// <summary>
/// Enough of <see cref="IOSHttpResponse"/> for a handler that sets nothing.
/// Both flags record whether the handler wrote the member at all, so the
/// fixture can say the status and the content type it records are the layer's
/// and not the handler's: `OSHttpServer/HttpResponse.cs` initialises
/// `Status = HttpStatusCode.OK` (40, 57) and its `GetHeaders` (262) emits
/// `Content-Type: {m_contentType ?? DefaultContentType}`.
/// </summary>
sealed class Response : IOSHttpResponse
{
    private int m_status = 200;
    private string m_contentType;

    public bool StatusSet { get; private set; }
    public bool ContentTypeSet { get; private set; }

    public string ContentType
    {
        get => m_contentType;
        set
        {
            m_contentType = value;
            ContentTypeSet = true;
        }
    }

    public long ContentLength { get; set; }
    public long ContentLength64 { get; set; }
    public Encoding ContentEncoding { get; set; } = Encoding.UTF8;
    public bool KeepAlive { get; set; }
    public int KeepAliveTimeout { get; set; }
    public Stream OutputStream { get; } = new MemoryStream();
    public string ProtocolVersion { get; set; } = "HTTP/1.1";
    public int Priority { get; set; }
    public byte[] RawBuffer { get; set; }
    public int RawBufferStart { get; set; }
    public int RawBufferLen { get; set; }
    public Stream Body { get; } = new MemoryStream();
    public bool SendChunked { get; set; }

    public int StatusCode
    {
        get => m_status;
        set
        {
            m_status = value;
            StatusSet = true;
        }
    }

    public string StatusDescription { get; set; }
    public double RequestTS { get; }
    public void Redirect(string url, HttpStatusCode redirStatusCode = HttpStatusCode.Redirect)
    {
        throw new NotSupportedException();
    }

    public void AddHeader(string key, string value)
    {
        throw new NotSupportedException();
    }
}

/// <summary>
/// The pin's served experience handler on a loopback port, with the form it
/// was posted kept beside the bytes it answered. The Rust side is served these
/// bytes and posts these forms, so neither half of the comparison is a
/// re-encoding: the form is the pinned connector's own output and the reply is
/// the pinned served handler's own output over the same case data.
/// </summary>
sealed class Served : BaseStreamHandler
{
    private readonly ExperienceServerPostHandler m_inner;
    private readonly List<(string Form, byte[] Reply)> m_posts = [];

    public Served(IExperienceService service)
        : base("POST", "/experience")
    {
        m_inner = new ExperienceServerPostHandler(service, null);
    }

    protected override byte[] ProcessRequest(string path, Stream requestData,
            IOSHttpRequest httpRequest, IOSHttpResponse httpResponse)
    {
        string body = new StreamReader(requestData).ReadToEnd();
        byte[] reply;
        try
        {
            reply = m_inner.Handle(path, new MemoryStream(Encoding.UTF8.GetBytes(body)),
                    httpRequest, httpResponse);
        }
        catch
        {
            // A service throw behind the post handler reaches the wire as a
            // failed post, and the layer's catch answers it the 500. The form
            // is still the pinned connector's own output, so it is recorded
            // with a null reply; no Q643 row throws behind its post, so no
            // Q643 byte moves.
            lock (m_posts)
            {
                m_posts.Add((body, null));
            }
            throw;
        }
        lock (m_posts)
        {
            m_posts.Add((body, reply));
        }
        return reply;
    }

    public List<(string Form, byte[] Reply)> TakePosts()
    {
        lock (m_posts)
        {
            List<(string, byte[])> copy = [.. m_posts];
            m_posts.Clear();
            return copy;
        }
    }
}

static class Harness
{
    /// <summary>
    /// `OSHttpServer.HttpResponse.DefaultContentType` (10), read out of the
    /// pinned assembly rather than transcribed, as `object-media-oracle` does.
    /// </summary>
    public static readonly FieldInfo DefaultContentTypeField =
        typeof(OSHttpServer.HttpResponse)
            .GetField("DefaultContentType", BindingFlags.NonPublic | BindingFlags.Static)
        ?? throw new InvalidOperationException("OSHttpServer.HttpResponse has no DefaultContentType");

    private static readonly FieldInfo SceneGraphField =
        typeof(Scene).GetField("m_sceneGraph", BindingFlags.NonPublic | BindingFlags.Instance)
        ?? throw new InvalidOperationException("Scene has no m_sceneGraph");

    private static readonly FieldInfo PresenceMapField =
        typeof(SceneGraph).GetField("m_scenePresenceMap", BindingFlags.NonPublic | BindingFlags.Instance)
        ?? throw new InvalidOperationException("SceneGraph has no m_scenePresenceMap");

    /// <summary>
    /// A free loopback port, probed the way `ConnectorCases.cs` 338-342 probes
    /// one: bind, read, release.
    /// </summary>
    public static uint FreePort()
    {
        var probe = new TcpListener(IPAddress.Loopback, 0);
        probe.Start();
        int port = ((IPEndPoint)probe.LocalEndpoint).Port;
        probe.Stop();
        return (uint)port;
    }

    /// <summary>
    /// One scene holding one case's estate lists, with the case's service data
    /// registered as the region's `IExperienceService`
    /// (`SceneBase.cs` 407), which is what `RegionLoaded` 98-105 asks for.
    /// </summary>
    public static FixtureScene NewScene(Case data)
    {
        var info = new RegionInfo { RegionName = "Fixture" };
        info.EstateSettings.AllowedExperiences = data.Allowed;
        info.EstateSettings.KeyExperiences = data.Key;
        info.EstateSettings.BlockedExperiences = data.Blocked;
        var config = new IniConfigSource();
        config.AddConfig("Startup");
        return new FixtureScene(info, config);
    }

    /// <summary>
    /// The pin's module over one scene, enabled through the same
    /// `GetString`-and-compare gate `Initialise` 47-61 reads, and attached the
    /// way a region attaches it: `AddRegion` then `RegionLoaded`
    /// (68-76, 93-111).
    /// </summary>
    public static ExperienceModule NewModule(FixtureScene scene, StubService service, bool enabled)
    {
        scene.RegisterModuleInterface<IExperienceService>(service);
        var module = new ExperienceModule();
        var config = new IniConfigSource();
        var section = config.AddConfig("Experience");
        if (enabled)
        {
            section.Set("Enabled", "true");
        }
        module.Initialise(config);
        module.AddRegion(scene);
        module.RegionLoaded(scene);
        return module;
    }

    /// <summary>
    /// Fills the module's connect-time permission cache the way a login does:
    /// `RegionLoaded` 108 subscribes `OnNewClient`, and `OnNewClient` 113-116
    /// stores `FetchExperiencePermissions(client.AgentId)`. Triggered rather
    /// than written by reflection, so the fill is the pin's own.
    /// </summary>
    public static void NewClient(Scene scene, UUID agent, Dictionary<UUID, ulong> powers)
    {
        var client = ClientProxy.For<IClientAPI>(agent, powers);
        scene.EventManager.TriggerOnNewClient(client);
    }

    /// <summary>
    /// Puts a presence in the scene's map so `SceneGraph.GetScenePresence`
    /// 995-1008 — a plain `TryGetValue` under a read lock, which
    /// `Scene.GetScenePresence` 5725-5728 delegates to — hands back one whose
    /// `ControllingClient` answers the case's group powers. The read path
    /// touches nothing but that client (524-578, 580-630), so the presence is
    /// an uninitialised instance rather than one built from an appearance.
    /// </summary>
    public static void AddPresence(Scene scene, UUID agent, Dictionary<UUID, ulong> powers)
    {
        var presence = (ScenePresence)RuntimeHelpers.GetUninitializedObject(typeof(ScenePresence));
        presence.ControllingClient = ClientProxy.For<IClientAPI>(agent, powers);
        var graph = SceneGraphField.GetValue(scene)
            ?? throw new InvalidOperationException("the scene holds no scene graph");
        var map = PresenceMapField.GetValue(graph) as Dictionary<UUID, ScenePresence>
            ?? throw new InvalidOperationException("the scene graph holds no presence map");
        map[agent] = presence;
    }

    /// <summary>
    /// Starts the loopback served handler and returns it with the connector
    /// that posts to it. One server serves the whole run; each case swaps the
    /// data behind it.
    /// </summary>
    public static (BaseHttpServer server, Served served, ExperienceServicesConnector connector)
        Wire(StubService service)
    {
        uint port = FreePort();
        var served = new Served(service);
        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        server.AddStreamHandler(served);
        server.Start(false, false);
        var connector = new ExperienceServicesConnector($"http://127.0.0.1:{port}");
        return (server, served, connector);
    }
}

/// <summary>A listener that never binds. It exposes its handlers by path.</summary>
sealed class OracleServer : BaseHttpServer
{
    public OracleServer()
        : base(9000) { }

    public ISimpleStreamHandler Find(string path)
    {
        return m_simpleStreamHandlers.TryGetValue(path, out ISimpleStreamHandler handler)
            ? handler
            : null;
    }
}
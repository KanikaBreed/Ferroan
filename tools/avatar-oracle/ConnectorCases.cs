// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The connector-side forms Q52's save worker must post. The pinned
// AvatarServicesConnector runs the deferred-save scenario end to end — seed
// the stored row, read it back with `getavatar`, apply the packet's visual
// parameters and size the way Client_OnSetAppearance does, write the row back
// with `setavatar`, read it back again — through a recording handler that sits
// in front of the pinned Robust avatar service (AvatarServerPostHandler +
// AvatarService + the SQLite plugin) and forwards every form unchanged. The
// fixture keeps every posted form as it went on the wire, every reply the
// service gave, and both stored rows, so the Rust test compares the worker's
// emitted fields and count against the capture instead of against values its
// own `AvatarData::from_appearance` produced in the same run.

using System.Globalization;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Web;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Framework;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Server.Handlers.Avatar;
using OpenSim.Services.AvatarService;
using OpenSim.Services.Connectors;
using OpenSim.Services.Interfaces;

static class ConnectorCases
{
    // The pinned SQLite plugin, with the migration assembly override the
    // generic handler needs (as in ServiceCases).
    sealed class Database(string connection) : OpenSim.Data.SQLite.SQLiteAvatarData(connection, "Avatars"), IDisposable
    {
        protected override System.Reflection.Assembly Assembly => typeof(OpenSim.Data.SQLite.SQLiteAvatarData).Assembly;
        public void Dispose() => m_Connection.Dispose();
    }

    sealed class Service(IConfigSource source, IAvatarData store) : AvatarService(source, store);

    /// <summary>
    /// Records every form the connector posts, forwards it unchanged to the
    /// pinned service on <paramref name="targetPort"/>, and returns the
    /// service's reply bytes to the connector.
    /// </summary>
    sealed class Recorder(uint targetPort) : BaseStreamHandler("POST", "/avatar")
    {
        public readonly List<(string Body, string Reply)> Posts = new();
        readonly string target = $"http://127.0.0.1:{targetPort}/avatar";

        protected override byte[] ProcessRequest(string path, Stream requestData,
                IOSHttpRequest httpRequest, IOSHttpResponse httpResponse)
        {
            string body = new StreamReader(requestData).ReadToEnd();
            byte[] reply;
            using (var client = new HttpClient(new SocketsHttpHandler { UseProxy = false })
                       { Timeout = TimeSpan.FromSeconds(10) })
            {
                // `BaseRequestHandler` has a virtual `HttpMethod` string
                // property, so the type needs its full name here.
                using var request = new HttpRequestMessage(System.Net.Http.HttpMethod.Post, target);
                request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
                using var response = client.Send(request);
                reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
            }
            lock (Posts)
            {
                Posts.Add((body, new UTF8Encoding(false, true).GetString(reply)));
            }
            return reply;
        }
    }

    public static int Run(string action, string pin, uint port, string path)
    {
        string dir = Directory.CreateTempSubdirectory("avatar-connector-").FullName;
        try
        {
            CultureInfo.DefaultThreadCurrentCulture = CultureInfo.InvariantCulture;
            using var database = new Database($"Data Source={Path.Combine(dir, "Avatar.db")};Pooling=False;");
            var config = new IniConfigSource();
            config.AddConfig("AvatarService");
            var http = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
            http.AddStreamHandler(new AvatarServerPostHandler(
                    new Service(config, database), ServiceAuth.Create(config, "AvatarService")));
            http.Start(false, false);
            // The connector talks to the recorder, and the recorder forwards
            // to the real service, so every form below is the wire bytes the
            // pinned connector actually posted.
            uint wirePort = FreePort();
            var recorder = new Recorder(port);
            var wire = new BaseHttpServer(wirePort) { ListenIPAddress = IPAddress.Loopback };
            wire.AddStreamHandler(recorder);
            wire.Start(false, false);
            try
            {
                var connector = new AvatarServicesConnector($"http://127.0.0.1:{wirePort}");
                int cursor = 0;
                // "partial": the stored row carries only the two default
                // wearable rows, so the pinned `ToAvatarAppearance` fills the
                // empty HAIR and EYES slots — the shape the region worker's
                // test used before its expectations came from this capture.
                // "defaults": the stored row is the whole default appearance
                // (`new AvatarAppearance()`), so every stored row survives and
                // no slot is filled.
                var scenarios = new JsonArray
                {
                    Scenario(connector, recorder, ref cursor, "partial",
                            new UUID("22222222-2222-4222-8222-222222222222"), PartialSeed()),
                    Scenario(connector, recorder, ref cursor, "defaults",
                            new UUID("33333333-3333-4333-8333-333333333333"), new AvatarAppearance()),
                };
                var document = new JsonObject { ["pin"] = pin, ["scenarios"] = scenarios };
                string json = document.ToJsonString(new JsonSerializerOptions { WriteIndented = true }) + "\n";
                if (action == "generate")
                {
                    Directory.CreateDirectory(Path.GetDirectoryName(path)!);
                    File.WriteAllText(path, json);
                }
                else if (action == "verify")
                {
                    if (!File.Exists(path) || File.ReadAllText(path) != json)
                        throw new InvalidDataException("connector fixture differs from the C# observation");
                }
                else
                {
                    throw new ArgumentException("expected generate or verify");
                }
                Console.WriteLine($"avatar connector: {scenarios.Count} pinned scenarios {action} passed");
                return 0;
            }
            finally
            {
                wire.Stop(true);
                http.Stop(true);
            }
        }
        finally
        {
            Directory.Delete(dir, true);
        }
    }

    /// <summary>
    /// The job both scenarios apply between the read and the write: the
    /// visual parameters and the size a viewer's `AgentSetAppearance` packet
    /// carries — the same values the `set_appearance` section of
    /// `fixtures/viewer-bakes/cases.json` records.
    /// </summary>
    static readonly byte[] JobParams = { 9, 8, 7 };
    static readonly float JobHeight = 1.95f;

    /// <summary>The stored row of the flagged test's shape: two default
    /// wearable rows (BODY and SKIN, the pinned constants) and a short
    /// visual-parameter list. Every UUID in the seed therefore traces to the
    /// reference, and the two empty slots the pinned `ToAvatarAppearance`
    /// fills are the point of the scenario.</summary>
    static AvatarAppearance PartialSeed()
    {
        var seed = new AvatarAppearance();
        seed.ClearWearables();
        seed.Wearables[AvatarWearable.BODY].Wear(
                AvatarWearable.DEFAULT_BODY_ITEM, AvatarWearable.DEFAULT_BODY_ASSET);
        seed.Wearables[AvatarWearable.SKIN].Wear(
                AvatarWearable.DEFAULT_SKIN_ITEM, AvatarWearable.DEFAULT_SKIN_ASSET);
        seed.SetVisualParams(new byte[] { 1, 2, 3, 4 });
        return seed;
    }

    static uint FreePort()
    {
        var probe = new TcpListener(IPAddress.Loopback, 0);
        probe.Start();
        int port = ((IPEndPoint)probe.LocalEndpoint).Port;
        probe.Stop();
        return (uint)port;
    }

    /// <summary>
    /// One deferred-save scenario through the pinned connector: seed, read,
    /// apply the job, write, read back. The connector posts four forms — the
    /// seed `setavatar`, the `getavatar` read, the write `setavatar` under
    /// capture, and the read-back `getavatar` — and the service answers each.
    /// </summary>
    static JsonObject Scenario(
            AvatarServicesConnector connector, Recorder recorder, ref int cursor,
            string name, UUID agent, AvatarAppearance seed)
    {
        int first = cursor;
        bool seedAccepted = connector.SetAvatar(agent, new AvatarData(seed));
        AvatarData stored = connector.GetAvatar(agent);
        if (stored == null)
            throw new InvalidOperationException(name + ": the seeded row did not read back");
        AvatarAppearance appearance = stored.ToAvatarAppearance();
        if (appearance == null)
            throw new InvalidOperationException(name + ": the stored row did not read as an appearance");
        // The packet's visual parameters and size, applied as
        // AvatarFactoryModule.SetAppearance does before the deferred save.
        appearance.SetVisualParams(JobParams);
        appearance.SetSize(new Vector3(0.45f, 0.6f, JobHeight));
        bool writeAccepted = connector.SetAvatar(agent, new AvatarData(appearance));
        AvatarData after = connector.GetAvatar(agent);
        if (after == null)
            throw new InvalidOperationException(name + ": the written row did not read back");
        lock (recorder.Posts)
        {
            cursor = recorder.Posts.Count;
        }
        if (cursor - first != 4)
            throw new InvalidOperationException(
                    name + ": the connector posted " + (cursor - first) + " forms, expected 4");
        (string SeedBody, string SeedReply) = Posts(recorder, first);
        (string ReadBody, string StoredReply) = Posts(recorder, first + 1);
        (string WriteBody, string WriteReply) = Posts(recorder, first + 2);
        (string AfterBody, string AfterReply) = Posts(recorder, first + 3);
        return new JsonObject
        {
            ["name"] = name,
            ["agent"] = agent.ToString(),
            ["seed"] = SeedDocument(seed),
            ["job"] = new JsonObject
            {
                ["visual_params"] = Params(JobParams),
                ["height"] = JobHeight,
            },
            ["seed_accepted"] = seedAccepted,
            ["write_accepted"] = writeAccepted,
            ["seed_form"] = Form("seed", SeedBody),
            ["read_form"] = Form("read", ReadBody),
            ["stored_reply"] = StoredReply,
            ["write_form"] = Form("write", WriteBody),
            ["write_reply"] = WriteReply,
            ["stored_after_reply"] = AfterReply,
        };
    }

    static (string, string) Posts(Recorder recorder, int index)
    {
        lock (recorder.Posts)
        {
            return recorder.Posts[index];
        }
    }

    /// <summary>One posted form: the wire body, its decoded fields in posted
    /// order, the count, and the METHOD it names.</summary>
    static JsonObject Form(string label, string body)
    {
        var fields = new JsonArray();
        string method = null;
        foreach ((string key, string value) in Decode(body))
        {
            fields.Add(new JsonArray { key, value });
            if (key == "METHOD")
            {
                if (method != null)
                    throw new InvalidOperationException(label + ": the form names METHOD twice");
                method = value;
            }
        }
        if (method == null)
            throw new InvalidOperationException(label + ": the form names no METHOD");
        return new JsonObject
        {
            ["method"] = method,
            ["body"] = body,
            ["fields"] = fields,
            ["count"] = fields.Count,
        };
    }

    /// <summary>The percent-decoded form pairs, in posted order: `HttpUtility`
    /// decodes what the connector's `BuildQueryString` encoded, `+` for a
    /// space and `%xx` for every other unsafe byte.</summary>
    static List<(string Key, string Value)> Decode(string body)
    {
        var fields = new List<(string, string)>();
        foreach (string pair in body.Split('&'))
        {
            if (pair.Length == 0)
                continue;
            int at = pair.IndexOf('=');
            if (at < 0)
                fields.Add((HttpUtility.UrlDecode(pair), string.Empty));
            else
                fields.Add((HttpUtility.UrlDecode(pair[..at]), HttpUtility.UrlDecode(pair[(at + 1)..])));
        }
        return fields;
    }

    /// <summary>The seed as constructed: its wearable rows, serial, height and
    /// visual parameters, so the capture says what row the scenario started
    /// from.</summary>
    static JsonObject SeedDocument(AvatarAppearance seed)
    {
        var wearables = new JsonArray();
        for (int i = 0; i < seed.Wearables.Length; i++)
        {
            for (int j = 0; j < seed.Wearables[i].Count; j++)
            {
                WearableItem item = seed.Wearables[i][j];
                wearables.Add(new JsonObject
                {
                    ["slot"] = i,
                    ["item"] = item.ItemID.ToString(),
                    ["asset"] = item.AssetID.ToString(),
                });
            }
        }
        return new JsonObject
        {
            ["serial"] = seed.Serial,
            ["height"] = seed.AvatarHeight,
            ["visual_params"] = Params(seed.VisualParams),
            ["wearables"] = wearables,
        };
    }

    static JsonArray Params(byte[] values)
    {
        var array = new JsonArray();
        foreach (byte value in values)
        {
            array.Add(value);
        }
        return array;
    }
}
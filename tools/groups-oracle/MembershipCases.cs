// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// Records what the pinned C# answers for the seeded groups store, so the
// Rust readers can be compared against it instead of hand-written
// expectations (Q745): the three seed agents' active-membership answers,
// Local through `GroupsService.GetAgentActiveMembership`, and Remote over the
// real `GETMEMBERSHIP` wire — request bytes, reply bytes and the parsed
// answer — with `GroupsServiceRemoteConnector` posting through a recording
// handler to the same `GroupsServicePostHandler` Robust would run.

using System.Data.SQLite;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Nini.Config;
using OpenMetaverse;
using OpenSim.Framework.Servers;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Groups;

internal static class MembershipCases
{
    // The three seed agents of fixtures/group-memberships/seed.sql: the
    // member holds East's Everyone and Land roles, the owner holds the
    // Owners role, and the non-member has no principal row at all.
    private static readonly (string Agent, string Label)[] CaseAgents =
    {
        ("00000000-0000-0000-0000-000000000001", "member"),
        ("00000000-0000-0000-0000-000000000002", "owner"),
        ("00000000-0000-0000-0000-000000000003", "nonmember"),
    };

    public static int Run(string[] args)
    {
        if (args.Length != 4)
        {
            Console.Error.WriteLine("usage: GroupsOracle membership <generate|verify> <pin> <fixture.json>");
            return 2;
        }
        string action = args[1];
        string pin = args[2];
        string fixture = args[3];
        if ((action != "generate" && action != "verify") || pin.Length == 0)
        {
            Console.Error.WriteLine("membership expects generate or verify, and a non-empty pin");
            return 2;
        }
        string ado = Environment.GetEnvironmentVariable("FERROAN_GROUPS_ADO") ?? "";
        string seed = Environment.GetEnvironmentVariable("FERROAN_GROUPS_MEMBERSHIP_SEED") ?? "";
        if (ado.Length == 0 || seed.Length == 0)
        {
            Console.Error.WriteLine("FERROAN_GROUPS_ADO and FERROAN_GROUPS_MEMBERSHIP_SEED are required");
            return 2;
        }

        try
        {
            Run(action, pin, fixture, ado, seed);
            return 0;
        }
        catch (Exception error)
        {
            Console.Error.WriteLine(Scrub(error.ToString()));
            return 1;
        }
    }

    private static void Run(string action, string pin, string fixture, string ado, string seedPath)
    {
        Seed(seedPath, ado);

        // Two loopback ports: the connector posts to the wire port, the
        // recording handler forwards to the service port, where the same
        // `GroupsServicePostHandler` and `GroupsService` Robust would run
        // answer. Nothing leaves the machine.
        uint wirePort = FreePort();
        uint servicePort = FreePort();

        var config = new IniConfigSource();
        IConfig database = config.AddConfig("DatabaseService");
        // ServerUtils.LoadPlugin resolves the provider as a path, and the
        // oracle's per-project artifacts layout does not put
        // OpenSim.Data.SQLite.dll beside the executable, so name the assembly
        // the runtime already loaded through the project reference. The same
        // dll serves both plugins GroupsServiceBase loads (IGroupsData and
        // IGridUserData), as it does on a real grid.
        database.Set("StorageProvider", typeof(OpenSim.Data.SQLite.SQLiteGroupsData).Assembly.Location);
        database.Set("ConnectionString", ado);
        IConfig groups = config.AddConfig("Groups");
        groups.Set("GroupsServerURI", $"http://127.0.0.1:{wirePort}/");

        GroupsService service = new GroupsService(config);

        var serviceHttp = new BaseHttpServer(servicePort)
        {
            ListenIPAddress = IPAddress.Loopback
        };
        serviceHttp.AddStreamHandler(new GroupsServicePostHandler(service, ServiceAuth.Create(config, "Groups")));
        serviceHttp.Start(false, false);

        Recorder recorder = new Recorder(servicePort);
        var wire = new BaseHttpServer(wirePort)
        {
            ListenIPAddress = IPAddress.Loopback
        };
        wire.AddStreamHandler(recorder);
        wire.Start(false, false);

        try
        {
            GroupsServiceRemoteConnector connector = new GroupsServiceRemoteConnector(config);
            var agents = new JsonArray();
            foreach ((string agent, string label) in CaseAgents)
            {
                ExtendedGroupMembershipData local = service.GetAgentActiveMembership(agent, agent);
                ExtendedGroupMembershipData remote = connector.GetMembership(agent, agent, UUID.Zero);
                (string Body, string Reply) post = recorder.Last();
                agents.Add(new JsonObject
                {
                    ["agent"] = agent,
                    ["label"] = label,
                    ["local"] = MembershipJson(local),
                    ["remote"] = new JsonObject
                    {
                        ["request"] = post.Body,
                        ["response"] = post.Reply,
                        ["parsed"] = MembershipJson(remote),
                    },
                });
            }
            string json = JsonSerializer.Serialize(
                new { pin, agents },
                new JsonSerializerOptions { WriteIndented = true }) + "\n";
            Directory.CreateDirectory(Path.GetDirectoryName(fixture));
            if (action == "generate")
            {
                File.WriteAllText(fixture, json);
                Console.WriteLine($"groups: recorded {agents.Count} agents into {fixture}");
            }
            else
            {
                if (File.ReadAllText(fixture) != json)
                    throw new InvalidDataException("the recorded membership answers differ from the committed fixture");
                Console.WriteLine($"groups: membership fixture matches {fixture}");
            }
        }
        finally
        {
            wire.Stop(true);
            serviceHttp.Stop(true);
        }
    }

    // The recorded answer: the four fields the readers compare. A null
    // membership records JSON null, as the readers answer it.
    private static JsonNode MembershipJson(ExtendedGroupMembershipData membership)
    {
        if (membership == null)
            return null;
        return new JsonObject
        {
            ["group_id"] = membership.GroupID.ToString(),
            ["group_name"] = membership.GroupName,
            ["group_title"] = membership.GroupTitle,
            ["group_powers"] = membership.GroupPowers.ToString(),
        };
    }

    // Seeds the scratch store: whole-line comments go, then the remainder
    // splits on ';'. seed.sql has no embedded semicolons, so each fragment is
    // one statement.
    private static void Seed(string seedPath, string ado)
    {
        var text = new StringBuilder();
        foreach (string line in File.ReadAllLines(seedPath))
        {
            if (!line.TrimStart().StartsWith("--"))
                text.AppendLine(line);
        }
        using (var connection = new SQLiteConnection(ado))
        {
            connection.Open();
            foreach (string statement in text.ToString().Split(';'))
            {
                if (statement.Trim().Length == 0)
                    continue;
                using (var command = connection.CreateCommand())
                {
                    command.CommandText = statement;
                    command.ExecuteNonQuery();
                }
            }
        }
    }

    private static uint FreePort()
    {
        var probe = new TcpListener(IPAddress.Loopback, 0);
        probe.Start();
        int port = ((IPEndPoint)probe.LocalEndpoint).Port;
        probe.Stop();
        return (uint)port;
    }

    private static string Scrub(string text)
    {
        return Regex.Replace(text, "(?i)(password\\s*=\\s*)([^;\\s'\"]+)", "$1***");
    }

    // The recording handler: takes the connector's POST body verbatim,
    // forwards it unchanged to the service port, and records the pair.
    private sealed class Recorder : BaseStreamHandler
    {
        private readonly string target;
        private readonly object gate = new object();
        private readonly List<(string Body, string Reply)> posts = new List<(string Body, string Reply)>();

        public Recorder(uint servicePort)
            : base("POST", "/groups")
        {
            target = $"http://127.0.0.1:{servicePort}/groups";
        }

        public (string Body, string Reply) Last()
        {
            lock (gate)
            {
                if (posts.Count == 0)
                    throw new InvalidOperationException("no request was recorded");
                return posts[posts.Count - 1];
            }
        }

        protected override byte[] ProcessRequest(string path, Stream requestData,
            IOSHttpRequest httpRequest, IOSHttpResponse httpResponse)
        {
            string body;
            using (StreamReader reader = new StreamReader(requestData))
                body = reader.ReadToEnd();

            byte[] reply;
            using (var client = new HttpClient(new SocketsHttpHandler { UseProxy = false })
            {
                Timeout = TimeSpan.FromSeconds(30)
            })
            {
                using (var request = new HttpRequestMessage(System.Net.Http.HttpMethod.Post, target))
                {
                    request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
                    using (HttpResponseMessage response = client.Send(request))
                        reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                }
            }

            lock (gate)
                posts.Add((body, Encoding.UTF8.GetString(reply)));
            return reply;
        }
    }
}
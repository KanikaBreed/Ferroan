// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

using System.Net;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using MySqlConnector;
using Nini.Config;
using Npgsql;
using OpenMetaverse;
using OpenSim.Data;
using OpenSim.Framework.Servers.HttpServer;
using OpenSim.Framework.ServiceAuth;
using OpenSim.Server.Handlers.AgentPreferences;
using OpenSim.Services.UserAccountService;

static class ServiceCases
{
    const string AgentA = "11111111-1111-4111-8111-111111111111";
    const string AgentB = "22222222-2222-4222-8222-222222222222";

    public static int Run(string action, string pin, uint port, string path, string mode)
    {
        string backend = mode == "service-mysql" ? "mysql" : mode == "service-postgres" ? "postgres" : "sqlite";
        string file = Path.GetTempFileName();
        string ado = backend switch
        {
            "sqlite" => "Data Source=" + file + ";Version=3;Pooling=False;",
            "mysql" => Environment.GetEnvironmentVariable("FERROAN_AGENTPREFS_ADO_MYSQL") ?? "",
            _ => Environment.GetEnvironmentVariable("FERROAN_AGENTPREFS_ADO_POSTGRES") ?? "",
        };
        if (ado.Length == 0)
            throw new InvalidOperationException("missing ADO connection for " + backend);
        if (backend != "sqlite")
            DeleteAgents(backend, ado);

        var config = new IniConfigSource();
        var section = config.AddConfig("AgentPreferencesService");
        section.Set("StorageProvider", Provider(backend));
        section.Set("ConnectionString", ado);
        section.Set("Realm", "AgentPrefs");
        var service = new AgentPreferencesService(config);
        IAgentPreferencesData plugin = Open(backend, ado);
        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        server.AddStreamHandler(new AgentPreferencesServerPostHandler(service, ServiceAuth.Create(config, "AgentPreferencesService")));
        server.Start(false, false);
        var steps = new List<JsonObject>();
        try
        {
            using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(10) };
            void Post(string label, string body, bool shard = false, string watch = null)
            {
                using var request = new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + "/agentprefs");
                request.Content = new StringContent(body, Encoding.UTF8, "application/x-www-form-urlencoded");
                if (shard)
                    request.Headers.TryAddWithoutValidation("X-SecondLife-Shard", "fixture");
                using var response = client.Send(request);
                byte[] reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
                var step = new JsonObject
                {
                    ["label"] = label,
                    ["body"] = body,
                    ["shard"] = shard,
                    ["status"] = (int)response.StatusCode,
                    ["contentType"] = response.Content.Headers.ContentType?.ToString() ?? "",
                    ["reply"] = Convert.ToHexStringLower(reply),
                };
                if (watch != null)
                    step["stored"] = Snapshot(plugin, watch);
                steps.Add(step);
            }

            string Set(string id, string access, string hover, string language, string visible, string everyone, string group, string next) =>
                "METHOD=setagentprefs&PrincipalID=" + id
                + "&AccessPrefs=" + access
                + "&HoverHeight=" + hover
                + "&Language=" + language
                + "&LanguageIsPublic=" + visible
                + "&PermEveryone=" + everyone
                + "&PermGroup=" + group
                + "&PermNextOwner=" + next;

            Post("missing prefs", "METHOD=getagentprefs&UserID=" + AgentA);
            Post("missing language", "METHOD=getagentlang&UserID=" + AgentA);
            Post("missing method", "UserID=" + AgentA);
            Post("unknown method", "METHOD=nope&UserID=" + AgentA);
            Post("bad user", "METHOD=getagentprefs&UserID=not-a-uuid");
            Post("set missing fields", "METHOD=setagentprefs&PrincipalID=" + AgentA);
            Post("bool digit rejected", Set(AgentA, "A", "0", "en-us", "1", "0", "0", "0"));
            Post("bad hover", Set(AgentA, "A", "nope", "en-us", "True", "0", "0", "0"));
            Post("set public", Set(AgentA, "A", "1.25", "fr", "True", "1", "2", "4"));
            Post("get public", "METHOD=getagentprefs&UserID=" + AgentA);
            Post("lang public", "METHOD=getagentlang&UserID=" + AgentA);
            Post("set private", Set(AgentA, "M", "0", "de", "False", "0", "0", "532480"));
            Post("lang private", "METHOD=getagentlang&UserID=" + AgentA);
            Post("get private", "METHOD=getagentprefs&UserID=" + AgentA);
            Post("set second", Set(AgentB, "GA", "-0.5", "en-us", "True", "8", "16", "32"));
            Post("get second", "METHOD=getagentprefs&UserID=" + AgentB);
            Post("uppercase id", "METHOD=getagentprefs&UserID=" + AgentA.ToUpperInvariant());
            Post("whitespace perm", Set(AgentA, "A", "1.25", "fr", "true", " 7 ", "2", "4"));
            Post("get after whitespace", "METHOD=getagentprefs&UserID=" + AgentA);
            Post("shard refused", "METHOD=getagentprefs&UserID=" + AgentA, true);
            Post("empty body", "");
            string braced = "{" + AgentA + "}";
            Post("braced principal rejected", Set(braced, "Z", "9", "es", "True", "1", "1", "1"), watch: AgentA);
            Post("braced user rejected", "METHOD=getagentprefs&UserID=" + braced, watch: AgentA);
            Post("set negative zero", Set(AgentA, "A", "-0", "fr", "True", "7", "2", "4"), watch: AgentA);
            Post("get negative zero", "METHOD=getagentprefs&UserID=" + AgentA, watch: AgentA);
            Post("set grouped hover", Set(AgentA, "A", "1,234.5", "fr", "True", "7", "2", "4"), watch: AgentA);
            Post("get grouped hover", "METHOD=getagentprefs&UserID=" + AgentA, watch: AgentA);
            Post("set small hover", Set(AgentA, "A", "0.00001", "fr", "True", "7", "2", "4"), watch: AgentA);
            Post("get small hover", "METHOD=getagentprefs&UserID=" + AgentA, watch: AgentA);
            Post("set boundary hover", Set(AgentA, "A", "1E9", "fr", "True", "7", "2", "4"), watch: AgentA);
            Post("get boundary hover", "METHOD=getagentprefs&UserID=" + AgentA, watch: AgentA);
            Post("set large hover", Set(AgentA, "A", "1E20", "fr", "True", "7", "2", "4"), watch: AgentA);
            Post("get large hover", "METHOD=getagentprefs&UserID=" + AgentA, watch: AgentA);
        }
        finally
        {
            server.Stop();
        }

        JsonArray rows = new();
        foreach (var id in new[] { AgentA, AgentB })
        {
            var row = plugin.GetPrefs(UUID.Parse(id));
            rows.Add(row == null
                ? new JsonObject { ["principal"] = id, ["found"] = false }
                : new JsonObject { ["principal"] = id, ["found"] = true, ["data"] = Map(row.Data) });
        }
        var json = JsonSerializer.Serialize(new { pin, backend, steps, rows }, new JsonSerializerOptions { WriteIndented = true })
            .ReplaceLineEndings("\n") + "\n";
        if (action == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (action != "verify" || File.ReadAllText(path).ReplaceLineEndings("\n") != json)
            throw new InvalidOperationException("agent preferences HTTP observations differ");
        if (backend == "sqlite")
            TryDelete(file);
        Console.WriteLine("agentprefs: " + steps.Count + " steps match on " + backend);
        return 0;
    }

    static string Provider(string backend) => backend switch
    {
        "sqlite" => typeof(OpenSim.Data.SQLite.SQLiteAgentPreferencesData).Assembly.Location,
        "mysql" => typeof(OpenSim.Data.MySQL.MySQLAgentPreferencesData).Assembly.Location,
        _ => typeof(OpenSim.Data.PGSQL.PGSQLAgentPreferencesData).Assembly.Location,
    };

    static IAgentPreferencesData Open(string backend, string ado) => backend switch
    {
        "sqlite" => new OpenSim.Data.SQLite.SQLiteAgentPreferencesData(ado, "AgentPrefs"),
        "mysql" => new OpenSim.Data.MySQL.MySQLAgentPreferencesData(ado, "AgentPrefs"),
        _ => new OpenSim.Data.PGSQL.PGSQLAgentPreferencesData(ado, "AgentPrefs"),
    };

    static JsonObject Snapshot(IAgentPreferencesData plugin, string id)
    {
        var row = plugin.GetPrefs(UUID.Parse(id));
        return row == null
            ? new JsonObject { ["principal"] = id, ["found"] = false }
            : new JsonObject { ["principal"] = id, ["found"] = true, ["data"] = Map(row.Data) };
    }

    static JsonObject Map(Dictionary<string, string> data)
    {
        var obj = new JsonObject();
        foreach (var pair in data.OrderBy(pair => pair.Key, StringComparer.Ordinal))
            obj[pair.Key] = pair.Value ?? "";
        return obj;
    }

    static void DeleteAgents(string backend, string ado)
    {
        if (backend == "mysql")
        {
            using var db = new MySqlConnection(ado);
            db.Open();
            using var cmd = new MySqlCommand("DELETE FROM AgentPrefs WHERE PrincipalID IN (@a, @b)", db);
            cmd.Parameters.AddWithValue("a", AgentA);
            cmd.Parameters.AddWithValue("b", AgentB);
            try { cmd.ExecuteNonQuery(); } catch (MySqlException) { }
            return;
        }
        using var pg = new NpgsqlConnection(ado);
        pg.Open();
        using var drop = new NpgsqlCommand("DELETE FROM agentprefs WHERE \"PrincipalID\" IN (@a, @b)", pg);
        drop.Parameters.AddWithValue("a", Guid.Parse(AgentA));
        drop.Parameters.AddWithValue("b", Guid.Parse(AgentB));
        try { drop.ExecuteNonQuery(); } catch (PostgresException) { }
    }

    static void TryDelete(string file)
    {
        try { File.Delete(file); } catch (IOException) { }
    }
}

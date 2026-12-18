// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// One UserProfilesConnector and POST / JSON-RPC sequence on a real
// BaseHttpServer, over a new SQLite file or the local MySQL and PostgreSQL
// containers. stdout is one JSON object; the connection strings are not
// printed.
//
// The connector is the pinned one: it builds the JsonRpcProfileHandlers and
// registers the eighteen names itself, so this captures the service as a grid
// serves it rather than a re-implementation of its registration list.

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
using OpenSim.Server.Handlers.Profiles;
using OpenSim.Services.ProfilesService;

static class ServiceCases
{
    const string AgentA = "11111111-1111-4111-8111-111111111111";
    const string AgentB = "22222222-2222-4222-8222-222222222222";
    const string ParcelId = "33333333-3333-4333-8333-333333333333";
    const string SnapshotId = "44444444-4444-4444-8444-444444444444";
    const string PickId = "55555555-5555-4555-8555-555555555555";
    const string ClassifiedId = "66666666-6666-4666-8666-666666666666";
    const string OtherClassified = "77777777-7777-4777-8777-777777777777";

    public static int Run(string action, string pin, uint port, string path, string mode)
    {
        string backend = mode == "service-mysql" ? "mysql" : mode == "service-postgres" ? "postgres" : "sqlite";
        string file = Path.GetTempFileName();
        string accounts = Path.GetTempFileName();
        string ado = Connection(backend, file);
        if (ado.Length == 0)
            throw new InvalidOperationException("missing ADO connection for " + backend);
        if (backend != "sqlite")
            Clear(backend, ado);

        var config = EnabledConfig(ado, accounts, backend);

        var server = new BaseHttpServer(port) { ListenIPAddress = IPAddress.Loopback };
        var connector = new UserProfilesConnector(config, server, "UserProfilesService");
        if (!connector.Enabled)
            throw new InvalidOperationException("the connector did not enable");
        server.Start(false, false);

        var steps = new List<JsonObject>();
        try
        {
            using var client = new HttpClient(new SocketsHttpHandler { UseProxy = false }) { Timeout = TimeSpan.FromSeconds(10) };
            foreach (JsonObject step in Cases(backend))
                steps.Add(Post(client, port, step));
        }
        finally
        {
            server.Stop();
        }

        var json = JsonSerializer.Serialize(
            new { pin, backend, steps },
            new JsonSerializerOptions { WriteIndented = true }).ReplaceLineEndings("\n") + "\n";
        if (action == "generate")
        {
            Directory.CreateDirectory(Path.GetDirectoryName(path)!);
            File.WriteAllText(path, json);
        }
        else if (action != "verify" || File.ReadAllText(path).ReplaceLineEndings("\n") != json)
            throw new InvalidOperationException("user profiles HTTP observations differ");
        if (backend == "sqlite")
        {
            TryDelete(file);
            TryDelete(accounts);
        }
        Console.WriteLine("profiles: " + steps.Count + " steps recorded on " + backend);
        return 0;
    }

    /// <summary>
    /// The settings both captures build: the enabled `[UserProfilesService]`
    /// section over one backend, and the `[UserAccountService]` section whose
    /// plugin the service loads for the empty-email lookups
    /// (`UserProfilesService.cs` 46-63). `TrustCases` builds the same settings
    /// for its enabled phase, so the two runs reach the same server.
    /// </summary>
    internal static IniConfigSource EnabledConfig(string ado, string accounts, string backend)
    {
        var config = new IniConfigSource();
        var section = config.AddConfig("UserProfilesService");
        section.Set("Enabled", "true");
        section.Set("LocalServiceModule", typeof(UserProfilesService).Assembly.Location + ":UserProfilesService");
        section.Set("StorageProvider", Provider(backend));
        section.Set("ConnectionString", ado);
        section.Set("UserAccountService",
            typeof(OpenSim.Services.UserAccountService.UserAccountService).Assembly.Location + ":UserAccountService");
        var accountsSection = config.AddConfig("UserAccountService");
        accountsSection.Set("StorageProvider", typeof(OpenSim.Data.SQLite.SQLiteUserAccountData).Assembly.Location + ":SQLiteUserAccountData");
        accountsSection.Set("ConnectionString", "Data Source=" + accounts + ";Version=3;Pooling=False;");
        accountsSection.Set("Realm", "UserAccounts");
        return config;
    }

    /// <summary>
    /// The request bodies. Each one is a case the pin answers in a way a
    /// different order, filter or default would answer differently.
    /// </summary>
    static IEnumerable<JsonObject> Cases(string backend)
    {
        // The envelope, before any method runs.
        yield return case_body("not 2.0", Rpc("avatarpicksrequest", Picks(AgentA)));
        yield return case_body("version is a number", "{\"jsonrpc\":2.0,\"id\":\"1\",\"method\":\"avatarpicksrequest\"}");
        yield return case_body("unknown method", Rpc("no_such_method", Picks(AgentA)));
        yield return case_body("blank method", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"  \"}");
        yield return case_body("no method key", "{\"jsonrpc\":\"2.0\",\"id\":\"1\"}");
        yield return case_body("malformed json", "{\"jsonrpc\":\"2.0\",\"id\":");
        yield return case_body("litjson comment", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"avatarpicksrequest\"} // trailing");
        yield return case_body("top level array", "[1,2]");
        yield return case_body("number past long", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"avatarpicksrequest\",\"params\":{\"n\":9223372036854775808}}");
        yield return case_body("no id", "{\"jsonrpc\":\"2.0\",\"method\":\"avatarpicksrequest\",\"params\":{\"creatorId\":\"" + AgentA + "\"}}");
        yield return case_body("numeric id", "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"avatarpicksrequest\",\"params\":{\"creatorId\":\"" + AgentA + "\"}}");
        yield return case_body("null id", "{\"jsonrpc\":\"2.0\",\"id\":null,\"method\":\"avatarpicksrequest\",\"params\":{\"creatorId\":\"" + AgentA + "\"}}");

        // Picks.
        yield return case_body("picks_update", Rpc("picks_update", Pick(PickId, AgentA, "Top pick", true, true)));
        yield return case_body("pickinforequest", Rpc("pickinforequest", Pick(PickId, AgentA, "Top pick", true, true)));
        yield return case_body("avatarpicksrequest", Rpc("avatarpicksrequest", Picks(AgentA)));
        yield return case_body("avatarpicksrequest other", Rpc("avatarpicksrequest", Picks(AgentB)));
        yield return case_body("pickinforequest missing", Rpc("pickinforequest", Pick("88888888-8888-4888-8888-888888888888", AgentA, "x", false, false)));
        yield return case_body("picks_update no params", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"picks_update\"}");
        yield return case_body("picks_update params array", Rpc("picks_update", "[1,2]"));
        yield return case_body("picks_update bad uuid", Rpc("picks_update", Pick("not-a-uuid", AgentA, "x", false, false)));
        yield return case_body("picks_update shard", Rpc("picks_update", Pick(PickId, AgentA, "Top pick", true, true)), true);
        yield return case_body("picks_delete", Rpc("picks_delete", "{\"pickId\":\"" + PickId + "\"}"));
        yield return case_body("avatarpicksrequest after delete", Rpc("avatarpicksrequest", Picks(AgentA)));

        // Classifieds.
        yield return case_body("classified_update", Rpc("classified_update", Classified(ClassifiedId, AgentA, "A shop", 6, 250)));
        yield return case_body("classifieds_info_query", Rpc("classifieds_info_query", Classified(ClassifiedId, AgentA, "A shop", 6, 250)));
        yield return case_body("classified_update second", Rpc("classified_update", Classified(OtherClassified, AgentA, "B stall", 0, 0)));
        yield return case_body("avatarclassifiedsrequest", Rpc("avatarclassifiedsrequest", "{\"creatorId\":\"" + AgentA + "\"}"));
        yield return case_body("avatarclassifiedsrequest other", Rpc("avatarclassifiedsrequest", "{\"creatorId\":\"" + AgentB + "\"}"));
        yield return case_body("classified_update no flags", Rpc("classified_update", Classified(ClassifiedId, AgentA, "A shop", 0, 250)));
        yield return case_body("classifieds_info_query flags after", Rpc("classifieds_info_query", Classified(ClassifiedId, AgentA, "A shop", 0, 250)));
        yield return case_body("classified_update no params", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"classified_update\"}");
        yield return case_body("classified_update bad uuid", Rpc("classified_update", Classified("nope", AgentA, "x", 6, 1)));
        yield return case_body("classified_delete", Rpc("classified_delete", "{\"classifiedId\":\"" + OtherClassified + "\"}"));
        yield return case_body("avatarclassifiedsrequest after delete", Rpc("avatarclassifiedsrequest", "{\"creatorId\":\"" + AgentA + "\"}"));
        yield return case_body("image_assets_request", Rpc("image_assets_request", "{\"avatarId\":\"" + AgentA + "\"}"));

        // Notes.
        yield return case_body("avatar_notes_update", Rpc("avatar_notes_update", Note(AgentA, AgentB, "first note")));
        yield return case_body("avatarnotesrequest", Rpc("avatarnotesrequest", Note(AgentA, AgentB, null)));
        yield return case_body("avatarnotesrequest missing", Rpc("avatarnotesrequest", Note(AgentA, AgentB, null)));
        yield return case_body("avatar_notes_update clear", Rpc("avatar_notes_update", Note(AgentA, AgentB, "")));
        yield return case_body("avatarnotesrequest after clear", Rpc("avatarnotesrequest", Note(AgentA, AgentB, null)));
        yield return case_body("avatar_notes_update shard", Rpc("avatar_notes_update", Note(AgentA, AgentB, "x")), true);

        // Profile properties and interests.
        yield return case_body("avatar_properties_update", Rpc("avatar_properties_update", Props(AgentA)));
        // The read path with the field name the reflection matches. The
        // lowercase key below is a separate case: DeserializeMembers
        // compares field names exactly, so it leaves the model default.
        yield return case_body("avatar_properties_request", Rpc("avatar_properties_request", Props2(AgentA)));
        yield return case_body("avatar_properties_request missing", Rpc("avatar_properties_request", Props2(AgentB)));
        yield return case_body("avatar_interests_update", Rpc("avatar_interests_update", Interests(AgentA)));
        yield return case_body("avatar_properties_request after interests", Rpc("avatar_properties_request", Props2(AgentA)));
        yield return case_body("avatar_properties_update no params", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"avatar_properties_update\"}");
        yield return case_body("avatar_properties_request bad uuid", Rpc("avatar_properties_request", "{\"userId\":\"not-a-uuid\"}"));

        // Preferences. The pin answers these through the user account service.
        yield return case_body("user_preferences_update", Rpc("user_preferences_update", Prefs(AgentA, true, true, "")));
        yield return case_body("user_preferences_request", Rpc("user_preferences_request", "{\"userId\":\"" + AgentA + "\"}"));
        yield return case_body("user_preferences_update email", Rpc("user_preferences_update", Prefs(AgentA, false, true, "Someone@Example.invalid")));
        yield return case_body("user_preferences_request after email", Rpc("user_preferences_request", "{\"userId\":\"" + AgentA + "\"}"));
        yield return case_body("user_preferences_request shard", Rpc("user_preferences_request", "{\"userId\":\"" + AgentA + "\"}"), true);

        // Application data.
        yield return case_body("user_data_request", Rpc("user_data_request", AppData(AgentA, "tag", "key", "value")));
        yield return case_body("user_data_update", Rpc("user_data_update", AppData(AgentA, "tag", "key", "value")));
        yield return case_body("user_data_request after update", Rpc("user_data_request", AppData(AgentA, "tag", "key", "value")));
        yield return case_body("user_data_update shard", Rpc("user_data_update", AppData(AgentA, "tag", "k", "v")), true);
        yield return case_body("user_data_request no params", "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"user_data_request\"}");

        // A bound the pin has none of: the Ferroan depth cap. Recorded so the
        // Rust side answers the same code the capture would need.
        yield return case_body("deep nesting", Deep(80));

        // The content type is compared exactly, so the charset suffix the
        // StringContent form adds is a different request to the pin.
        yield return case_typed("charset suffix refused",
            Rpc("avatarpicksrequest", Picks(AgentA)), "application/json-rpc; charset=utf-8");
        yield return case_typed("json type refused",
            Rpc("avatarpicksrequest", Picks(AgentA)), "application/json");
    }

    static JsonObject case_typed(string label, string body, string content) =>
        new() { ["label"] = label, ["body"] = body, ["shard"] = false, ["requestType"] = content };

    internal static JsonObject Post(HttpClient client, uint port, JsonObject step)
    {
        string body = step["body"].GetValue<string>();
        bool shard = step["shard"].GetValue<bool>();
        using var request = new HttpRequestMessage(HttpMethod.Post, "http://127.0.0.1:" + port + "/");
        // WebUtil.MakeGridRequest sends the type through TryAddWithoutValidation
        // with no charset, and BaseHttpServer compares the raw header against
        // "application/json-rpc" exactly. A charset suffix is a different
        // request to the pin, so the two forms are captured separately.
        string content = step["requestType"]?.GetValue<string>() ?? "application/json-rpc";
        request.Content = new ByteArrayContent(Encoding.UTF8.GetBytes(body));
        request.Content.Headers.TryAddWithoutValidation("Content-Type", content);
        if (shard)
            request.Headers.TryAddWithoutValidation("X-SecondLife-Shard", "fixture");
        int status;
        string contentType;
        byte[] reply;
        try
        {
            using var response = client.Send(request);
            status = (int)response.StatusCode;
            contentType = response.Content.Headers.ContentType?.ToString() ?? "";
            reply = response.Content.ReadAsByteArrayAsync().GetAwaiter().GetResult();
        }
        catch (Exception error)
        {
            // The two cases the pin answers with a 500 and no body: an
            // InvalidCastException the server does not catch.
            status = -1;
            contentType = "";
            reply = Encoding.UTF8.GetBytes(error.GetType().Name);
        }
        var row = new JsonObject
        {
            ["label"] = step["label"].GetValue<string>(),
            ["body"] = body,
            ["shard"] = shard,
            ["requestType"] = content,
            ["status"] = status,
            ["contentType"] = contentType,
            ["reply"] = Convert.ToHexStringLower(reply),
        };
        // The classifieds write stamps the wall clock into the reply. Recording
        // the stamp lets the Rust side pin its own clock to it and compare the
        // rest of the bytes exactly.
        string text = Encoding.UTF8.GetString(reply);
        int at = text.IndexOf("\"CreationDate\":", StringComparison.Ordinal);
        if (at >= 0)
            row["clock"] = Number(text, at + "\"CreationDate\":".Length);
        int exp = text.IndexOf("\"ExpirationDate\":", StringComparison.Ordinal);
        if (exp >= 0)
            row["expiration"] = Number(text, exp + "\"ExpirationDate\":".Length);
        return row;
    }

    static int Number(string text, int at)
    {
        int end = at;
        while (end < text.Length && (char.IsDigit(text[end]) || text[end] == '-'))
            end++;
        return int.TryParse(text.AsSpan(at, end - at), out int value) ? value : 0;
    }

    internal static JsonObject case_body(string label, string body, bool shard = false) =>
        new() { ["label"] = label, ["body"] = body, ["shard"] = shard };

    internal static string Rpc(string method, string json) =>
        "{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"" + method + "\",\"params\":" + json + "}";

    static string Picks(string creator) => "{\"creatorId\":\"" + creator + "\"}";

    internal static string Pick(string id, string creator, string name, bool top, bool enabled) =>
        "{\"PickId\":\"" + id + "\",\"CreatorId\":\"" + creator + "\",\"TopPick\":"
        + (top ? "true" : "false") + ",\"Name\":\"" + name + "\",\"OriginalName\":\"orig\","
        + "\"Desc\":\"description\",\"ParcelId\":\"" + ParcelId + "\",\"SnapshotId\":\"" + SnapshotId
        + "\",\"ParcelName\":\"parcel\",\"SimName\":\"sim\",\"GlobalPos\":\"<1,2,3>\","
        + "\"Gatekeeper\":\"\",\"SortOrder\":3,\"Enabled\":" + (enabled ? "true" : "false") + "}";

    static string Classified(string id, string creator, string name, byte flags, int price) =>
        "{\"ClassifiedId\":\"" + id + "\",\"CreatorId\":\"" + creator + "\",\"Category\":2,"
        + "\"Name\":\"" + name + "\",\"Description\":\"\",\"ParcelId\":\"" + ParcelId
        + "\",\"ParentEstate\":0,\"SnapshotId\":\"" + SnapshotId + "\",\"SimName\":\"sim\","
        + "\"GlobalPos\":\"<4,5,6>\",\"ParcelName\":\"\",\"Flags\":" + flags + ",\"Price\":" + price + "}";

    static string Note(string user, string target, string notes) =>
        notes == null
            ? "{\"UserId\":\"" + user + "\",\"TargetId\":\"" + target + "\"}"
            : "{\"UserId\":\"" + user + "\",\"TargetId\":\"" + target + "\",\"Notes\":\"" + notes + "\"}";

    static string Props(string user) =>
        "{\"UserId\":\"" + user + "\",\"PartnerId\":\"" + AgentB + "\",\"PublishProfile\":true,"
        + "\"PublishMature\":false,\"WebUrl\":\"https://example.invalid\",\"WantToMask\":5,"
        + "\"WantToText\":\"want\",\"SkillsMask\":9,\"SkillsText\":\"skills\",\"Language\":\"en\","
        + "\"ImageId\":\"" + SnapshotId + "\",\"AboutText\":\"about\",\"FirstLifeImageId\":\""
        + ParcelId + "\",\"FirstLifeText\":\"first\"}";

    /// <summary>
    /// The read request for one avatar. GetAvatarProperties keys the lookup on
    /// UserId alone, so this carries that field and nothing else; the write case
    /// carries the whole model.
    /// </summary>
    static string Props2(string user) => "{\"UserId\":\"" + user + "\"}";

    static string Interests(string user) =>
        "{\"UserId\":\"" + user + "\",\"WantToMask\":7,\"WantToText\":\"new want\","
        + "\"SkillsMask\":11,\"SkillsText\":\"new skills\",\"Language\":\"fr\"}";

    static string Prefs(string user, bool imViaEmail, bool visible, string email) =>
        "{\"UserId\":\"" + user + "\",\"IMViaEmail\":" + (imViaEmail ? "true" : "false")
        + ",\"Visible\":" + (visible ? "true" : "false") + ",\"EMail\":\"" + email + "\"}";

    static string AppData(string user, string tag, string key, string value) =>
        "{\"UserId\":\"" + user + "\",\"TagId\":\"" + tag + "\",\"DataKey\":\"" + key
        + "\",\"DataVal\":\"" + value + "\"}";

    static string Deep(int depth)
    {
        var builder = new StringBuilder("{\"jsonrpc\":\"2.0\",\"id\":\"1\",\"method\":\"avatarpicksrequest\",\"params\":");
        for (int i = 0; i < depth; i++)
            builder.Append('[');
        builder.Append('1');
        for (int i = 0; i < depth; i++)
            builder.Append(']');
        builder.Append('}');
        return builder.ToString();
    }

    internal static string Connection(string backend, string file)
    {
        switch (backend)
        {
            case "sqlite":
                return "Data Source=" + file + ";Version=3;Pooling=False;";
            case "mysql":
                return Environment.GetEnvironmentVariable("FERROAN_PROFILES_ADO_MYSQL") ?? "";
            default:
                return Environment.GetEnvironmentVariable("FERROAN_PROFILES_ADO_POSTGRES") ?? "";
        }
    }

    static string Provider(string backend) => backend switch
    {
        "sqlite" => typeof(OpenSim.Data.SQLite.SQLiteUserProfilesData).Assembly.Location,
        "mysql" => typeof(OpenSim.Data.MySQL.UserProfilesData).Assembly.Location,
        _ => typeof(OpenSim.Data.PGSQL.UserProfilesData).Assembly.Location,
    };

    /// <summary>
    /// Empties the six tables of one identity so a re-run sees the same rows.
    /// The MySQL and PostgreSQL containers are the ones
    /// `cargo xtask schema servers` uses.
    /// </summary>
    static void Clear(string backend, string ado)
    {
        string[] tables = { "classifieds", "userpicks", "usernotes", "userprofile", "userdata", "usersettings" };
        if (backend == "mysql")
        {
            using var db = new MySqlConnection(ado);
            db.Open();
            foreach (string table in tables)
            {
                using var cmd = new MySqlCommand("DELETE FROM `" + table + "`", db);
                try { cmd.ExecuteNonQuery(); } catch (MySqlException) { }
            }
            return;
        }
        using var pg = new NpgsqlConnection(ado);
        pg.Open();
        foreach (string table in tables)
        {
            using var cmd = new NpgsqlCommand("DELETE FROM \"" + table + "\"", pg);
            try { cmd.ExecuteNonQuery(); } catch (PostgresException) { }
        }
    }

    internal static void TryDelete(string file)
    {
        try { File.Delete(file); } catch (IOException) { }
    }
}
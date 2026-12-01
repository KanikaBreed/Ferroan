// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One IAgentPreferencesData call, or the POST /agentprefs sequence.
// stdout of a store call is one JSON object. The connection string stays in the environment.

using System.Text.Json;
using System.Text.Json.Nodes;
using OpenSim.Data;

if (args.Length == 5 && args[0] is ("service" or "service-mysql" or "service-postgres")
    && ushort.TryParse(args[3], out var port) && port != 0)
{
    try
    {
        return ServiceCases.Run(args[1], args[2], port, args[4], args[0]);
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }
}

if (args.Length != 1 || args[0] is not ("get" or "store"))
{
    Console.Error.WriteLine("usage: AgentPrefsOracle get|store, or service|service-mysql|service-postgres generate|verify <pin> <port> <fixture>");
    return 2;
}

string backend = Environment.GetEnvironmentVariable("FERROAN_AGENTPREFS_BACKEND") ?? "";
string ado = Environment.GetEnvironmentVariable("FERROAN_AGENTPREFS_ADO") ?? "";
string realm = Environment.GetEnvironmentVariable("FERROAN_AGENTPREFS_REALM");
if (string.IsNullOrEmpty(realm))
    realm = "AgentPrefs";
if (backend.Length == 0 || ado.Length == 0)
{
    Console.Error.WriteLine("FERROAN_AGENTPREFS_BACKEND and FERROAN_AGENTPREFS_ADO are required");
    return 2;
}

try
{
    string text = Console.In.ReadToEnd();
    if (text.Length > 1024 * 1024)
        throw new InvalidOperationException("json is larger than 1 MiB");
    JsonNode body = JsonNode.Parse(text) ?? throw new InvalidOperationException("empty json");
    IAgentPreferencesData plugin = Open(backend, ado, realm);
    if (args[0] == "get")
    {
        var row = plugin.GetPrefs(OpenMetaverse.UUID.Parse(Text(body, "principal")));
        Write(row == null
            ? new JsonObject { ["found"] = false }
            : new JsonObject { ["found"] = true, ["data"] = Map(row.Data) });
    }
    else
    {
        var data = new AgentPreferencesData { Data = new Dictionary<string, string>() };
        foreach (var key in new[] { "PrincipalID", "AccessPrefs", "HoverHeight", "Language", "LanguageIsPublic", "PermEveryone", "PermGroup", "PermNextOwner" })
            data.Data[key] = Text(body, key);
        Write(new JsonObject { ["stored"] = plugin.Store(data) });
    }
}
catch (Exception error)
{
    Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
    return 1;
}
return 0;

static IAgentPreferencesData Open(string backend, string ado, string realm) => backend switch
{
    "sqlite" => new OpenSim.Data.SQLite.SQLiteAgentPreferencesData(ado, realm),
    "mysql" => new OpenSim.Data.MySQL.MySQLAgentPreferencesData(ado, realm),
    "postgres" => new OpenSim.Data.PGSQL.PGSQLAgentPreferencesData(ado, realm),
    _ => throw new InvalidOperationException("backend must be sqlite, mysql or postgres"),
};

static string Text(JsonNode body, string name)
{
    var value = body[name] ?? throw new InvalidOperationException("missing " + name);
    if (value is not JsonValue)
        throw new InvalidOperationException(name + " is not a string");
    return value.ToString().Trim('"');
}

static JsonObject Map(Dictionary<string, string> data)
{
    var obj = new JsonObject();
    foreach (var pair in data.OrderBy(pair => pair.Key, StringComparer.Ordinal))
        obj[pair.Key] = pair.Value;
    return obj;
}

static void Write(JsonObject obj) =>
    Console.WriteLine(obj.ToJsonString(new JsonSerializerOptions { WriteIndented = false }));

static string Scrub(string text)
{
    var lower = text.ToLowerInvariant();
    int at = lower.IndexOf("password", StringComparison.Ordinal);
    return at < 0 ? text : text[..at] + "password=redacted";
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The pinned UserProfiles wire forms: one JSON-RPC sequence against a real
// BaseHttpServer, one IProfilesData call against a database Tranquillity
// already migrated, or the OSD member forms of the six model classes. stdout
// is one JSON object; the connection string stays in the environment.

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

if (args.Length == 1 && args[0] == "members")
{
    try
    {
        return MemberCases.Run();
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }
}

if (args.Length == 1 && args[0] == "dump")
{
    string dumpBackend = Environment.GetEnvironmentVariable("FERROAN_PROFILES_BACKEND") ?? "";
    string dumpAdo = Environment.GetEnvironmentVariable("FERROAN_PROFILES_ADO") ?? "";
    if (dumpBackend != "sqlite" || dumpAdo.Length == 0)
    {
        Console.Error.WriteLine(
            "dump reads the SQLite tables only; set FERROAN_PROFILES_BACKEND=sqlite and FERROAN_PROFILES_ADO");
        return 2;
    }

    try
    {
        Write(StoreProbe.Dump(dumpAdo));
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }

    return 0;
}

if (args.Length == 1 && args[0] == "conv")
{
    try
    {
        string convText = Console.In.ReadToEnd();
        if (convText.Length > 1024 * 1024)
            throw new InvalidOperationException("json is larger than 1 MiB");
        JsonArray inputs = JsonNode.Parse(convText) as JsonArray
            ?? throw new InvalidOperationException("conv wants a json array of strings");
        Write(StoreProbe.Conversions(inputs));
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }

    return 0;
}

if (args.Length != 1 || args[0] is not ("get" or "store"))
{
    Console.Error.WriteLine(
        "usage: ProfilesOracle get|store|dump|conv|members, or service|service-mysql|service-postgres generate|verify <pin> <port> <fixture>");
    return 2;
}

string backend = Environment.GetEnvironmentVariable("FERROAN_PROFILES_BACKEND") ?? "";
string ado = Environment.GetEnvironmentVariable("FERROAN_PROFILES_ADO") ?? "";
if (backend.Length == 0 || ado.Length == 0)
{
    Console.Error.WriteLine("FERROAN_PROFILES_BACKEND and FERROAN_PROFILES_ADO are required");
    return 2;
}

try
{
    string text = Console.In.ReadToEnd();
    if (text.Length > 1024 * 1024)
        throw new InvalidOperationException("json is larger than 1 MiB");
    JsonNode body = JsonNode.Parse(text) ?? throw new InvalidOperationException("empty json");
    IProfilesData plugin = Store.Open(backend, ado);
    Write(args[0] == "get" ? Store.Read(plugin, body) : Store.Write(plugin, body));
}
catch (Exception error)
{
    Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
    return 1;
}

return 0;

static void Write(JsonNode node) =>
    Console.WriteLine(node.ToJsonString(new JsonSerializerOptions { WriteIndented = false }));

static string Scrub(string text)
{
    var lower = text.ToLowerInvariant();
    int at = lower.IndexOf("password", StringComparison.Ordinal);
    return at < 0 ? text : text[..at] + "password=redacted";
}
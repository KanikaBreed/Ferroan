// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

// The pinned UserProfiles wire forms: one JSON-RPC sequence against a real
// BaseHttpServer, the caller-state observations of that same server (its empty
// handler table and the two keys a body must not answer with), one IProfilesData
// call against a database Tranquillity already migrated, the OSD member forms of
// the six model classes, or the OSD scalar forms the wire layer writes and reads.
// stdout is one JSON object; the connection string stays in the environment.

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

if (args.Length == 5 && args[0] == "trust" && ushort.TryParse(args[3], out var trustPort) && trustPort != 0)
{
    try
    {
        return TrustCases.Run(args[1], args[2], trustPort, args[4]);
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

if (args.Length == 1 && args[0] == "scalars")
{
    try
    {
        return ScalarCases.Run();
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
    if (dumpAdo.Length == 0)
    {
        Console.Error.WriteLine(
            "dump requires FERROAN_PROFILES_ADO; set FERROAN_PROFILES_BACKEND to sqlite, mysql or postgres");
        return 2;
    }

    try
    {
        // The SQLite dump reads one database file the run owns and takes no body;
        // the MySQL and PostgreSQL dumps run on the shared servers and scope
        // themselves to the ids the run owns, so their bodies carry them.
        JsonNode dumped = dumpBackend switch
        {
            "sqlite" => StoreProbe.Dump(dumpAdo),
            "mysql" => StoreProbe.DumpMysql(dumpAdo, StoreProbe.ReadOwnedIds(ReadProbeBody())),
            "postgres" => StoreProbe.DumpPostgres(dumpAdo, StoreProbe.ReadOwnedIds(ReadProbeBody())),
            _ => throw new InvalidOperationException(
                "dump reads the sqlite, mysql or postgres tables; set FERROAN_PROFILES_BACKEND to sqlite, mysql or postgres"),
        };
        Write(dumped);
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
        string convText = ReadProbeBody();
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

if (args.Length == 1 && args[0] == "mysql-fill")
{
    string fillAdo = Environment.GetEnvironmentVariable("FERROAN_PROFILES_ADO") ?? "";
    if (fillAdo.Length == 0)
    {
        Console.Error.WriteLine("mysql-fill requires FERROAN_PROFILES_ADO");
        return 2;
    }

    try
    {
        Write(StoreProbe.FillProbe(fillAdo, StoreProbe.ReadId(ReadProbeBody())));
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
        "usage: ProfilesOracle get|store|dump|conv|mysql-fill|members|scalars, or service|service-mysql|service-postgres|trust generate|verify <pin> <port> <fixture>");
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
    string text = ReadProbeBody();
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

// The store refuses a row whose text passes 1 MiB (`profiles.row-bytes`), so a
// probe body past that is not one the store would answer, and the oracle must
// not record an answer for it. Reading the pipe in fixed pieces is what makes
// that bound real: `Console.In.ReadToEnd()` buffers the whole of it first, so
// the check would have run after the allocation it is meant to cap. The pieces
// come from `Console.In` itself, so the encoding and the decoder state are the
// ones `ReadToEnd` had, and so is the predicate — more than 1 MiB of input,
// counted in characters as `ReadToEnd` counted it — which is why no recorded
// fixture moves.
static string ReadProbeBody()
{
    const int limit = 1024 * 1024;
    var buffer = new char[limit + 1];
    int read = 0;
    while (read < buffer.Length)
    {
        int got = Console.In.ReadBlock(buffer, read, buffer.Length - read);
        if (got == 0)
            break;
        read += got;
    }
    if (read > limit)
        throw new InvalidOperationException("json is larger than 1 MiB");
    return new string(buffer, 0, read);
}

static void Write(JsonNode node) =>
    Console.WriteLine(node.ToJsonString(new JsonSerializerOptions { WriteIndented = false }));

static string Scrub(string text)
{
    var lower = text.ToLowerInvariant();
    int at = lower.IndexOf("password", StringComparison.Ordinal);
    return at < 0 ? text : text[..at] + "password=redacted";
}

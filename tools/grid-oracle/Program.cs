// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using OpenSim.Data;
using OpenSim.Data.Null;

// The pinned regions plugins and the pinned grid service: the Null provider's
// recorded sequence, the MySQL and PostgreSQL cross-reads, and the `POST /grid`
// service suite on the Null and MySQL providers. The caller names the realm, so
// the Rust provider and the plugin read one table without either side deriving
// its name; the connection strings stay in the environment.
switch (args)
{
    case ["mysql", var phase, var prefix, var realm]:
        return MysqlCross.Run(phase, prefix, realm);
    case ["postgres", var phase, var prefix, var realm]:
        return PgsqlCross.Run(phase, prefix, realm);
}

if (args.Length == 5 && args[0] is ("service" or "service-mysql") && args[1] is ("generate" or "verify")
    && ushort.TryParse(args[3], out var port) && port != 0)
{
    try
    {
        return ServiceMode.Run(args[0], args[1], args[2], port, args[4]);
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }
}

if (args.Length == 4 && args[0] is ("generate" or "verify") && args[2] == "--revision")
    return NullCases.Run(args[0], args[1], args[3]);

Console.Error.WriteLine(
    "usage: GridOracle mysql <phase> <prefix> <realm>\n" +
    "       GridOracle postgres <phase> <prefix> <realm>\n" +
    "       GridOracle service|service-mysql generate|verify <pin> <port> <fixture>\n" +
    "       GridOracle generate|verify <directory> --revision <pin>");
return 2;

static string Scrub(string text)
{
    // The offset is searched in the string it slices, and this runs in the catch
    // block that reports a failure: an offset taken from a differently shaped
    // copy would replace the redacted message with a second exception. Searching
    // a lowercased copy is not a crash on .NET 10.0.15 — 24 candidate code
    // points, U+0130 among them, none changes length under `ToLowerInvariant` —
    // so this removes the dependence on that property rather than fixing a live
    // fault, and `OrdinalIgnoreCase` agrees with it on every ASCII case probed.
    int at = text.IndexOf("password", StringComparison.OrdinalIgnoreCase);
    return at < 0 ? text : text[..at] + "password=redacted";
}
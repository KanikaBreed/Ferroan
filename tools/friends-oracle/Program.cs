// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// One suite of the friends and mute-list observations. The arguments name the
// suite, the backend mode, the action, the pin, the loopback port and the
// fixture; the connection strings stay in the environment.

if (args.Length == 6
    && args[0] is ("friends" or "mutelist")
    && args[1] is ("service" or "service-mysql" or "service-postgres")
    && args[2] is ("generate" or "verify")
    && ushort.TryParse(args[4], out var port)
    && port != 0)
{
    try
    {
        return ServiceCases.Run(args[0], args[1], args[2], args[3], port, args[5]);
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }
}

Console.Error.WriteLine(
    "usage: FriendsOracle friends|mutelist service|service-mysql|service-postgres generate|verify <pin> <port> <fixture>");
return 2;

static string Scrub(string text)
{
    var lower = text.ToLowerInvariant();
    int at = lower.IndexOf("password", StringComparison.Ordinal);
    return at < 0 ? text : text[..at] + "password=redacted";
}
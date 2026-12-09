// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

// The pinned estate and experience Robust handlers over HTTP. Each mode runs a
// fixed request sequence against a fresh store and writes, or checks, the
// replies. Connection strings stay in the environment.

if (args.Length == 5 && ushort.TryParse(args[3], out var port) && port != 0
    && args[1] is ("generate" or "verify"))
{
    try
    {
        return args[0] switch
        {
            "estate" or "estate-mysql" or "estate-postgres" => EstateCases.Run(args[1], args[2], port, args[4], args[0]),
            "experience-mysql" => ExperienceCases.Run(args[1], args[2], port, args[4]),
            _ => Usage(),
        };
    }
    catch (Exception error)
    {
        Console.Error.WriteLine(Steps.Scrub(error.GetType().Name + ": " + error.Message));
        return 1;
    }
}
return Usage();

static int Usage()
{
    Console.Error.WriteLine("usage: EstateExperienceOracle estate|estate-mysql|estate-postgres|experience-mysql generate|verify <pin> <port> <fixture>");
    return 2;
}

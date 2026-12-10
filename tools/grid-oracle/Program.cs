// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

using OpenSim.Data;
using OpenSim.Data.Null;

// The pinned regions plugins: the Null provider's recorded sequence, and
// MySQL and PostgreSQL cross-reads. The caller names the realm, so the Rust
// provider and the plugin read one table without either side deriving its
// name.
switch (args)
{
    case ["mysql", var phase, var prefix, var realm]:
        return MysqlCross.Run(phase, prefix, realm);
    case ["postgres", var phase, var prefix, var realm]:
        return PgsqlCross.Run(phase, prefix, realm);
}

if (args.Length == 4 && args[0] is ("generate" or "verify") && args[2] == "--revision")
    return NullCases.Run(args[0], args[1], args[3]);

return 2;
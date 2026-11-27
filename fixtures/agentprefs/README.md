# Agent preferences HTTP fixtures

Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` replies for `POST /agentprefs`.

| File | Backend |
| --- | --- |
| [service.json](service.json) | SQLite, a copy of [AgentPrefs.db](../db/sqlite/AgentPrefs.db) |
| [service-mysql.json](service-mysql.json) | MySQL version 1 |
| [service-postgres.json](service-postgres.json) | PostgreSQL version 1 |

Each file has 21 steps and the two rows those steps leave behind. `cargo xtask agentprefs service-verify` checks the bytes. `cargo xtask agentprefs service-generate` rewrites them. The oracle is [tools/agentprefs-oracle](../../tools/agentprefs-oracle/README.md).

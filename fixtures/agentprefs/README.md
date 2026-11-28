# Agent preferences HTTP fixtures

Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` replies for `POST /agentprefs`.

| File | Backend |
| --- | --- |
| [service.json](service.json) | SQLite, a copy of [AgentPrefs.db](../db/sqlite/AgentPrefs.db) |
| [service-mysql.json](service-mysql.json) | MySQL version 1 |
| [service-postgres.json](service-postgres.json) | PostgreSQL version 1 |

Each file has 29 steps and the two rows those steps leave behind. Eight of the steps record the raw form, the stored row and the reply for a braced id, negative zero, grouped hover height `1,234.5` and the small value `0.00001`. The braced id is Failure and the row is unchanged. MySQL rejects the grouped value. PostgreSQL stores negative zero as `-0`. The small value is returned as `1E-05`. `cargo xtask agentprefs service-verify` checks the bytes. `cargo xtask agentprefs service-generate` rewrites them. The oracle is [tools/agentprefs-oracle](../../tools/agentprefs-oracle/README.md).

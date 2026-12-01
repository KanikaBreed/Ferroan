# Agent preferences HTTP fixtures

Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4` replies for `POST /agentprefs`.

| File | Backend |
| --- | --- |
| [service.json](service.json) | SQLite, a copy of [AgentPrefs.db](../db/sqlite/AgentPrefs.db) |
| [service-mysql.json](service-mysql.json) | MySQL version 1 |
| [service-postgres.json](service-postgres.json) | PostgreSQL version 1 |

Each file has 33 steps and the two rows those steps leave behind. The shared steps record the raw form, the stored row and the reply for a braced id, negative zero, grouped hover height `1,234.5`, the small value `0.00001`, `1E9` and `1E20`. The braced id is Failure and the row is unchanged. MySQL rejects the grouped value. Its `DOUBLE(30, 27)` column also rejects `1E9` and `1E20`, so those writes are Failure and the row stays at the previous small hover, stored as `9.999999999999999E-06` and returned as `1E-05`. PostgreSQL stores negative zero as `-0`, stores `1E9` as `1000000000` with get reply `1E+09`, and stores and returns `1E20` as `1E+20`. It also stores the service language-public flag as false and pads `char` columns. On SQLite, `1E9` is stored as `1000000000` and the get reply is `1E+09`. `1E20` is stored and returned as `1E+20`. The small value is returned as `1E-05` on every backend. `cargo xtask agentprefs service-verify` checks the bytes and skips a backend whose ADO string is unset. `cargo xtask agentprefs service-generate` rewrites them. The oracle is [tools/agentprefs-oracle](../../tools/agentprefs-oracle/README.md).

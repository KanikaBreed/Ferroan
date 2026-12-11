# Estate service HTTP fixtures

Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a` replies for `GET` and `POST /estates`, from `EstateServerGetHandler` and `EstateServerPostHandler` over `EstateDataService`.

| File | Backend |
| --- | --- |
| [service.json](service.json) | SQLite, a copy of [EstateStore.db](../db/sqlite/EstateStore.db) |
| [service-mysql.json](service-mysql.json) | MySQL `EstateStore` version 38, emptied and its auto-increment set to 101 |
| [service-postgres.json](service-postgres.json) | PostgreSQL `EstateStore` version 16, truncated and its `estate_settings_id` sequence restarted at 100 |

Each file has 77 steps: region and id loads with and without `create`, name and owner searches, region links and lists, full and partial `OP=STORE` forms (lists, bans as LitJson, unknown keys, bad values that throw), and the shard header. Replies are hex so the bytes are exact. The PostgreSQL run truncates rather than deletes because `GetEstatesAll` has no `ORDER BY` and dead rows would move the heap order.

`cargo xtask estate service-verify` checks the bytes and skips a backend whose ADO string (`FERROAN_ESTATE_ADO_MYSQL`, `FERROAN_ESTATE_ADO_POSTGRES`) is unset. `cargo xtask estate service-generate` rewrites them. `crates/ferroan-services/tests/estate_service.rs` replays them; it skips `put`, `delete` and `prefix path`, which Robust answers from its own path and method lookup. The oracle is [tools/estate-experience-oracle](../../tools/estate-experience-oracle/README.md).

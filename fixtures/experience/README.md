# Experience service HTTP fixtures

Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a` replies for `POST /experience`, from `ExperienceServerPostHandler` over `ExperienceService` and `MySqlExperienceData`, the only Experience store the pin has.

| File | Backend |
| --- | --- |
| [service-mysql.json](service-mysql.json) | MySQL `Experience` version 4, its three tables emptied |

The 80 steps cover every method: info writes and reads (including a partial form, bad ids and numbers, and a name past the 42-character column), name search with `LIKE` wildcards, owner and group lists, permissions (allow, block, forget), and every key-value action (create, get, update with and without the check, delete, count, keys, size, a non-Latin key the `latin1_bin` column rejects). Replies are hex so the bytes are exact.

`cargo xtask experience service-verify` checks the bytes and skips when `FERROAN_EXPERIENCE_ADO_MYSQL` is unset. `cargo xtask experience service-generate` rewrites them. `crates/ferroan-services/tests/experience_service.rs` replays them; it skips `get method`, `put method` and `prefix path`, which Robust answers from its own path and method lookup. The oracle is [tools/estate-experience-oracle](../../tools/estate-experience-oracle/README.md).

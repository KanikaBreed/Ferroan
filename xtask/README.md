# xtask

Repository tasks, run as `cargo xtask <task>` ([D13](../docs/DECISIONS.md)). `cargo xtask check` is the check every change runs; [docs/TESTING.md](../docs/TESTING.md) lists the others. Its licence step (`src/licence.rs`, [D162](../docs/DECISIONS.md)) refuses a GPL, LGPL, AGPL or other copyleft `SPDX-License-Identifier` in any file Git tracks or would add (a scan that finds no header at all fails as well), and, in the full check, a locked dependency from `cargo metadata` whose licence has no choice that is not copyleft, a dependency that declares no SPDX licence, and a workspace crate that is not `MIT`. The module comments in `xtask/src/main.rs` describe each task.

## Tasks

Repository tasks: `cargo xtask check`, `oracle`, `schema`, `config`, `http`, `asset`, `access`, `permissions`, `take`, `griduser cross`, `grid cross mysql`, `avatar cross`, `groups cross sqlite` and `live`. Each live scenario is a row of `SCENARIOS` in `tools/bot/src/register.rs`. Repository tasks: `cargo xtask check`, `oracle`, `schema`, `config`, `http`, `asset`, `access`, `permissions`, `take`, `griduser cross`, `avatar cross`, `groups cross sqlite`, `groups cross postgres` and `live`.

## Oracles

The oracles build task-owned clones of the `docs/REFERENCES.md` pins under `.scratch/oracle-sources` (`oracle_reference`). The five `jolt` tasks build the `OpenSim-Tranquillity-jolt` row (Pin9) in `.scratch/oracle-sources/OpenSim-Tranquillity-jolt`; everything else builds the main `OpenSim-Tranquillity` row (Pin10, D157).

## Service comparisons

`griduser cross` compares GridUser rows with the pinned plugins and does not start a server. `grid generate` and `grid verify` record and check the pinned Null regions provider in `fixtures/grid/null.json`, and `grid cross mysql` compares the MySQL `regions` rows with the pinned plugin in both directions, in the default realm and in a configured one. `avatar cross` compares avatar rows with the pinned plugins. `groups cross sqlite` reads both directions over the eight `os_groups_Store` tables with the pinned Groups plugin, including a search text with `%`, `_` and a quote, raw rows whose declared integer columns hold REAL, out-of-range, empty and non-numeric text, and does not start a server. `inventory cross sqlite` compares `inventoryfolders` and `inventoryitems` rows with the pinned `SQLiteXInventoryData` in both directions on one SQLite file, and does not start a server. `inventory cross mysql` compares them with the pinned `MySQLXInventoryData` on the shared MySQL server the other database cross-reads use and also runs the row bound's refusal test, which seeds 45,000 rows on the same server; it does not start a server. `inventory cross postgres` does the same with the pinned `PGSQLXInventoryData` on a throwaway PostgreSQL 16 container named `ferroan-inventory-postgres-<base>`, which it loads from `fixtures/db/postgres/schema.sql` and removes when the command returns; `<base>` is `FERROAN_LIVE_PORT_BASE` when that value is a port at or above 1024 with room for the next port, and otherwise a port taken from the process id. It does not use the schema-server containers and does not start a server. The test skips with a printed reason unless the command sets `FERROAN_INVENTORY_CROSS`, `FERROAN_INVENTORY_ADO` and `FERROAN_INVENTORY_POSTGRES_URL`. After the cross-read the same command runs three further tests that need the database but not the oracle — the parse table for an integer field-list value, the store paths the cross-read cannot reach, and the three bounds a read can reach — publishing its own URL as `FERROAN_POSTGRES_URL` so they run on exactly the URL CI gives them, and each skips with a printed reason when that variable is unset. `inventory service-generate` and `inventory service-verify` run the pin's `XInventoryService` and `XInventoryConnectorPostHandler` on a loopback server over SQLite and write or check `fixtures/inventory/service.json`, the `POST /xinventory` replies and both tables. `avatar bakes-generate` and `avatar bakes-verify` capture and check XBakes HTTP, console replies and files. `appearance service-generate` and `appearance service-verify` capture and check the viewer bake GET on SQLite. `avatar service-verify` replays all five forms on the pinned loopback server. `avatar appearance-generate` records typed reads and writes from Pin8, and `avatar appearance-verify` compares them with the fixture. `groups cross postgres` reads the same two directions over the version 6 `os_groups_Store` on PostgreSQL 16, which the pinned plugin migrates on its first call, so an empty database is enough; the operator sets `FERROAN_GROUPS_ADO_POSTGRES` (no `Pooling` key, which `Pool::connect` refuses) and the task fails loudly when it is unset.

## Live runs

Each `live run` records one localhost request latency with the accepted socket's `TCP_NODELAY` off and one with it on. `live run` starts one region. `live run … grid` starts GridServer and two neighbouring regions. Every grid run prints each server process's `VmRSS` at idle, after each bot login and after logout, with its `VmHWM` peak (`xtask/src/memory.rs`), and `live memory` compares the C# and Ferroan region processes on the empty region and the 500-part store with bots logged in, plus four C# regions in one process (`xtask/src/memory_run.rs`).

## Live comparisons

`live compare assets` compares C# and Ferroan asset HTTP, and `live assets` is that same command. `live compare accounts` compares user-account HTTP the same way, and `live accounts` is that same command. `live compare auth` compares authentication HTTP the same way, and `live auth` is that same command.

`live compare avatar` compares avatar HTTP the same way, and `live avatar` is that same command.

The FSAssets live comparison runs both HTTP services with separate file stores and compares the catalog rows and published content after ordinary and forced imports. `live compare griduser`, `live compare agentprefs` and `live compare presence` fold the current time and compare those HTTP forms with the C# connectors. An impossible calendar day stays as written. A hop identifies the owner from the destination’s full avatar update and checks the landing height before logout. The owner’s `LastPosition` Z may differ by up to 0.05 m between runs. All other folded fields and rows must match exactly.

`--rust griduser` and `--rust agentprefs` point login and the regions at `ferroan-robust` on separate SQLite files. On SQLite, `--rust presence` leaves presence in the C# process. MySQL and PostgreSQL presence compares share one table, and login stays in C#.

## Rust services in a C# grid

`live run … grid --rust assets` serves assets from `ferroan-robust` on SQLite while C# Robust keeps the other services. `live run login grid --rust accounts` does the same for user accounts, through the C# remote connector, and `--rust assets,accounts` serves both from one process. `live run login grid --rust auth` serves authentication from `ferroan-robust` on its own AuthStore file. C# login stays on `PasswordAuthenticationService` and opens that same file, because `LLLoginService` passes two arguments and `AuthenticationServicesConnector` has no matching constructor. The harness posts `setpassword` itself, because that connector's `SetPassword` returns false.

`live run login grid --rust avatar` serves avatars from `ferroan-robust` on its own Avatar file. C# login and the account service use `AvatarServicesConnector`. C# Robust does not open that file. Before a C# login the harness stores Pin9's default visual parameters with the first byte set to 200. `live run login grid` records that `AvatarAppearance` body, and `--rust avatar` requires both login circuits to match those bytes and that recorded body. XBakes stays off.

`live up --assets ferroan` leaves a C# region and `ferroan-robust` running on a seeded asset store; `live run assets --running` checks that setup and `live down` stops both.

## Phase gate

`cargo xtask live gate` checks the Phase 2 manifest, compares each pass with the shipped baseline and its measured values, including an archive asset separate from its cache mode, and does not start a region.

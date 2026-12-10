# ferroan-db

sqlx pools for the three databases Tranquillity ships: SQLite, MySQL (MySqlConnector 2.6.2) and PostgreSQL (Npgsql 10.0.3).

`Pool::open` reads the `migrations` table and returns an error when a requested store is not at the version Tranquillity's migration resources reach from an empty database. The expected numbers are in `src/expected.rs`. They are not the same on each backend. The crate does not run migrations and does not create a missing SQLite file.

The versions come from `Source/OpenSim.Data/Migration.cs` and the `Resources/*.migrations` files (plus SQLite's old-style `001_GridUserStore.sql`) in the pinned Tranquillity checkout `7dbaf74dd6d4c520d31875b7e37a31fade29323a` (Pin10). Pin5 adds SQLite `UserAccount` version 5 (`UserCountry`) and a new SQLite `os_groups_Store` version 2, and raises MySQL and PostgreSQL `UserAccount` and `os_groups_Store`. Pin6 raises PostgreSQL `MuteListStore` to version 2. Pin7 changes no migration file. Pin8 raises `RegionStore` to SQLite 48, MySQL 71 and PostgreSQL 62: two indexes, `landaccesslist` by `LandUUID` and `land` by `RegionUUID` (#507). No column changes. Pin9 changes only the Jolt module and no migration file. Pin10 adds a SQLite `IM_Store` version 1 (`im_offline`, OpenSim-NGC #533, so a SQLite standalone keeps offline messages) and changes no MySQL or PostgreSQL migration. A test re-reads that checkout when `FERROAN_REF` (default `~/Git/reference`) is present and its `HEAD` is that revision. A checkout at another revision is skipped, so a stale local reference does not fail the suite. Ordinary CI has no checkout and uses the committed table and SQLite files under `fixtures/db/sqlite/`. The [Linux live workflow](../../.github/workflows/live.yml) has the pinned checkout and runs `cargo xtask schema verify` against C#; it does not rerun this Rust catalog-source test.

## Overview

sqlx pools for SQLite, MySQL and PostgreSQL. Checks Tranquillity's `migrations` versions and refuses to start when they differ. Does not migrate. Sessions use the server zone or Npgsql's `Timezone=` (D104).

## Reading a resource directory

`store_versions_in_dir` re-reads a directory of `*.migrations` resources, which is how the catalog test above checks the committed table against the pin. Tranquillity itself reads these out of its own assembly as embedded resources (`Migration.cs` 358), so at Pin10 they are the sizes it ships: the largest is `RegionStore.migrations` at 46,961 bytes and the three backends' directories hold 60 files totalling 195,639 bytes. A directory on disk is not, so the read is bounded before the buffer grows, on the declared length and again on the bytes read: 1 MiB per resource (`db.migration-file-bytes`) and 8 MiB per directory (`db.migration-total-bytes`). An invalid `:VERSION` marker names the line's number and never its text, as `Migration.cs` 389 does; a resource with no newline is one line, and embedding it returned a 67,109,058-byte error for a 64 MiB file.

## Connection strings

The parser accepts the forms in Tranquillity's shipped INI examples.

- SQLite: `URI=file:Asset.db` and `URI=file:OpenSim.db;UseUTF16Encoding=True`. The file must already exist. `UseUTF16Encoding` is accepted and ignored: the connection is UTF-8, and SQLite converts stored text on read. `mode=rwc` does not create the file.
- MySQL: `Data Source=localhost;Database=opensim;User ID=opensim;Password=...;SslMode=None`. With no `SslMode`, the mode is `Preferred`, which is MySqlConnector 2.6's default.
- PostgreSQL: `Server=localhost;Database=opensim;User Id=opensim;Password=...;SSL Mode=Disable`. With no SSL mode, the mode is `Prefer`, which is Npgsql 10's default.

`Maximum Pool Size` is rejected. Every pool is capped at 8 connections.

## Closing a pool

`Pool::close`, `PoolCloser::close` (from `Pool::closer`, for a pool that has moved into a store or service) and `close_sqlx_pool` (for a raw sqlx pool) all wait until the pool holds no connection. sqlx 0.8's own `Pool::close` can return with one still open, in two ways. A connection whose return to the pool started before the close lands on the idle queue after the close's last pass over it. And the close releases a permit for each idle connection it closes that the connection never held, so its final wait can end while a returned connection is still in the task that closes it. These helpers close again until the pool's count is zero, for at most `CLOSE_WAIT` (5 seconds) after sqlx's close has returned, and warn if a connection is still open after that. The first `CLOSE_YIELDS` (64) passes only yield to the runtime; later passes wait `CLOSE_STEP` (1 ms) on the blocking pool, not a timer, because the runtime may have no time driver. The bound does not cover a connection a caller still holds: sqlx's close waits for that one without a deadline before it returns. On Windows an open SQLite file cannot be removed, so tests that delete their database use these helpers.

## What is not checked here

MySQL and PostgreSQL tests run when `FERROAN_MYSQL_URL` or `FERROAN_POSTGRES_URL` is set to a sqlx URL for a database Tranquillity has migrated. The committed dumps are [fixtures/db/mysql](../../fixtures/db/mysql/README.md) and [fixtures/db/postgres](../../fixtures/db/postgres/README.md). The Linux `checks (ubuntu-latest)` job loads them into throwaway MySQL 8.4 and PostgreSQL 16 service containers and sets those variables. Windows and macOS leave the variables unset, and the tests skip with a printed reason.

SQLite is linked as bundled `libsqlite3-sys` ([D14](../../docs/DECISIONS.md)). Building this crate needs a C compiler.

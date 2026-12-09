# Avatar oracle

A .NET 10 console program that calls the pinned `SQLiteAvatarData`, `MySQLAvatarData` and `PGSQLAvatarData` plugins. Rust tests compare those rows. The program is a C# exception in [D13](../../docs/DECISIONS.md): it has to run Tranquillity's own types. Nothing from that checkout is copied into this repository.

`cargo xtask avatar cross` builds it. Build products go under `.scratch/avatar-oracle/`, not into the reference checkout. The command needs the .NET SDK, the pin checkout, and the local MySQL and PostgreSQL containers from `cargo xtask schema servers`. It does not start an HTTP server or the live harness. The Rust test skips with a printed reason unless that command sets `FERROAN_AVATAR_CROSS`.

Each invocation reads one JSON object on stdin and writes one JSON object on stdout. `FERROAN_AVATAR_BACKEND` is `sqlite`, `mysql` or `postgres`. `FERROAN_AVATAR_ADO` is the ADO connection string. `FERROAN_AVATAR_REALM` defaults to `Avatars`.

```sh
cargo xtask avatar cross
```

`get` returns `{rows:[{principal_id, name, value}]}`. `upsert` returns `{stored}`. `delete` and `delete-principal` return `{deleted}`. The store writes the value it is given. Height parsing and the preserve-and-replace rules are the avatar service.

## Avatar service HTTP

`cargo xtask avatar service-generate` writes [the HTTP fixture](../../fixtures/avatar/service.json). `cargo xtask avatar service-verify` checks it against a newly migrated SQLite database. Both start Pin8's HTTP server on loopback at the private Robust port for `FERROAN_LIVE_PORT_BASE`. On a shared development host run them under the live lock. Each case records the connector form, status, content type and response text decoded as strict UTF-8, retaining every byte including any BOM. When a case names a refused key, the database adapter returns false for that store only. Subsequent reads go through the real handler and SQLite plugin. The height table uses a dot-decimal process culture. With `FERROAN_AVATAR_ADO_MYSQL` set to a disposable test database, the commands also record or check [five MySQL replies](../../fixtures/avatar/service-mysql.json). They copy the migrated `Avatars` schema to a private table, submit a 33-character name after a serial update, read the remaining bake data, then drop the copy to make an item delete fail during execution. The Rust MySQL test uses `FERROAN_MYSQL_URL` and a separate copy.

`cargo xtask avatar appearance-generate` records the [typed appearance observations](../../fixtures/avatar/appearance.json). `appearance-verify` repeats both directions in process at the pin. Each read retains the input row order, process culture, per-type layer order, item and asset IDs, height, serial and visual-parameter bytes (hex). A null appearance records a conversion failure. The writer receives independently constructed appearances. Its dictionary is recorded verbatim in the invariant culture. Attachment points are sorted by number in the snapshot; item order within a point is preserved.

## Connector forms

`cargo xtask avatar connector-generate` records [the connector fixture](../../fixtures/avatar/connector.json); `cargo xtask avatar connector-verify` re-runs the same chain at the pin and requires the same bytes. Both need the .NET SDK and the pin checkout, on loopback at the private Robust port; they do not need the MySQL or PostgreSQL containers. The pinned `AvatarServicesConnector` runs Q52's deferred-save scenario end to end — seed the stored row, read it back with `getavatar`, apply the packet's visual parameters and size, write the row back with `setavatar`, read it back — through a recording handler in front of the pinned Robust avatar service (`AvatarServerPostHandler` + `AvatarService` + the SQLite plugin) that forwards every form unchanged, so each recorded body is the wire bytes the connector posted and each reply the service's own. The two scenarios store a two-row appearance (the pinned `ToAvatarAppearance` fills the empty HAIR and EYES slots) and the whole `new AvatarAppearance()` default row (every stored row survives). Each scenario keeps the seed and job descriptions, the four posted forms as body plus decoded fields, count and METHOD, every reply, and the row the service stored after the write. The Rust test in `crates/ferroan-region/src/appearance_save.rs` serves the captured replies over its stub and compares the worker's read and write forms against the capture field for field, in count.

## XBakes

Run `cargo xtask avatar bakes-generate` or `cargo xtask avatar bakes-verify` under the shared live lock with a free port base and `UseSharedCompilation=false`. Each run starts a loopback Pin8 HTTP server and a fresh file cache. The region module posts a synthetic texture, and the oracle checks that the first file contains exactly the captured upload. HTTP replies and files are recorded directly as base64. The oversize probe uses `Expect: 100-continue` so the reference can reject a declared length one byte over its parser limit before the body is sent. [Fixture](../../fixtures/avatar/bakes.json)

The extra `nonportableRead` observation uses an in-cache filename and records the actual Pin8 GET status and bytes. [Private review summary](../../fixtures/avatar/bakes-private-review.json) records the separate TB132 result supplied by the reviewer. The private request details are omitted. [D98](../../docs/DECISIONS.md) records the Ferroan policy.

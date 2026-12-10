# Inventory oracle

A .NET 10 console program that calls the pinned `SQLiteXInventoryData` plugin over the `XInventoryStore` SQLite tables. Rust tests compare those rows. The program is a C# exception in [D13](../../docs/DECISIONS.md): it has to run Tranquillity's own types. Nothing from that checkout is copied into this repository.

`cargo xtask inventory cross sqlite` builds it. Build products go under `.scratch/inventory-oracle/`, not into the reference checkout. The command needs the .NET SDK and the pin checkout at `docs/REFERENCES.md`. It does not start an HTTP server, a region or the live harness. The Rust test skips with a printed reason unless that command sets `FERROAN_INVENTORY_CROSS`. The checkout `FerroanRef` names has to carry the history Nerdbank.GitVersioning walks for the version height: the shared `~/Git/reference` checkout is depth-1, and a task clone made from it fails the build with "Shallow clone lacks the objects required to calculate version height". Point `FERROAN_REF` at a full clone of the pin, or deepen the task clone from GitHub with `git fetch --unshallow`.

Each invocation reads one JSON object on stdin and writes one JSON object on stdout. `FERROAN_INVENTORY_ADO` is the ADO connection string and is not printed. `SQLiteXInventoryData` ignores the realm it is given and names `inventoryfolders` and `inventoryitems` itself, so there is no realm to configure. MySQL and PostgreSQL are P1.5b and P1.5c and are not referenced here.

```sh
cargo xtask inventory cross sqlite
```

A read returns `{rows:[...], count}` and a write returns the bool the plugin answered. Keys are the `XInventoryStore` column names, so a reply reads like the row it came from: `folderName`, `type`, `version`, `folderID`, `agentID`, `parentFolderID` for a folder, and the 21 columns of `inventoryitems` for an item. Identifiers are the plugin's own `UUID.ToString()`, so they are hyphenated and lower case.

| operation | request | reply |
| --- | --- | --- |
| `get-folder` | `field`, `val` | `{rows, count}` |
| `get-folders`, `get-items` | `fields[]`, `vals[]` | `{rows, count}` |
| `store-folder` | `folder{...}` | `{stored, folderName_units, folderName_utf8_hex}` |
| `store-item` | `item{...}` | `{stored, inventoryName_units, inventoryName_utf8_hex, inventoryDescription_units, inventoryDescription_utf8_hex}` |
| `delete-folder`, `delete-item` | `field`, `val` | `{deleted}` |
| `delete-folders`, `delete-items` | `fields[]`, `vals[]` | `{deleted}` |
| `move-item`, `move-folder` | `id`, `new_parent` | `{moved}` |
| `get-active-gestures` | `principal_id` | `{rows, count}` |
| `get-asset-permissions` | `principal_id`, `asset_id` | `{permissions}` |
| `gesture-asset-type` | — | `{asset_type}` |
| `cut` | `text`, `kind` | `{kind, text_units, cut_units, cut_utf8_hex}` |

The two `*_units` and `*_utf8_hex` fields of a store reply are read back from the object the plugin mutated, which is where the pin's length cut is visible before it reaches the database. `cut` runs the pin's own `String.Substring(0, 64)` for a folder name and `Util.TruncateUtf16` for an item name and description, and reports the UTF-8 bytes, because a lone high surrogate a `Substring` cut leaves is stored as U+FFFD (TB82). `gesture-asset-type` reports `(int)AssetType.Gesture` from the pin's own enum.

A field name that is not one of the table's columns makes SQLite refuse the statement, and the program exits 1 with the exception type and message on stderr. The Rust store refuses that name before it builds a statement, and reports it as `StoreError::Field`.

## The `service` mode

The same project and the same artifacts directory also build the `POST /xinventory` suite, a second argument shape on one dll:

```sh
cargo xtask inventory service-generate   # runs the pin and writes fixtures/inventory/service.json
cargo xtask inventory service-verify     # runs the pin again and compares the committed fixture
```

`Service.cs` runs the pin's `XInventoryService` and `XInventoryConnectorPostHandler` on a loopback `BaseHttpServer`, seeds the `XInventoryStore` tables through the plugin's own `StoreFolder` and `StoreItem`, posts every case the dispatcher reaches, and records each reply's status, content type and bytes, the `X-SecondLife-Shard` refusal, and a snapshot of both tables. After the steps it replaces that server's handler with the one the pin's own `Initialise` builds from a config carrying `AllowllHTTPRequestIn` in `[Network]` — where `ServiceAuth.Create` reads it first, and with the default `AuthType` of None the flag true leaves the auth null, so `BaseStreamHandler.Handle` runs no authentication — and posts the sharded `GETMULTIPLEITEMS` whose principal is not UUID text once more. Its status, content type and bytes are recorded as `shard_allowed`, apart from the steps because every step runs under the default configuration. That request answers before the store is read (`XInventoryInConnector.cs` 622-627), so a replay reproduces those bytes from any state; the headerless step of the same body and the "shard refused" step record the two answers the flag sits between. The record after that one varies the other key: `ServiceAuth.Create` over a config source carrying `AuthType = TrustedGridAuthentication` in one section at a time, `[InventoryService]` and `[Network]`, builds the handler's auth and six answers go into `trusted_grid_auth` — Agent A's seeded root as a document, that body with the shard header as the 403 the compound's `DisallowLlHttpRequest` still gives, and a principal that is not UUID text, under each section. The pin serves all of them, because the authenticator that value installs refuses only a `GridTrustContext` of tier Blocked and nothing publishes a context on this transport, which is why `inventory/open.rs` accepts the value rather than refusing a configuration the pin serves. That record writes nothing: the pin's SQLite handler opens one static connection and never disposes a reader (`SQLiteGenericTableHandler.cs` 175, its `CloseCommand` commented out at 230), so once a step has read, a second connection writing to the file is refused with "database is locked"; it reads the row the seed step already wrote. It compiles the pin's `XInventoryInConnector.cs`, `ServerConnector.cs` and `ControlPlaneAccess.cs` into the oracle project the way `tools/friends-oracle` compiles its handler, because the handlers project itself references DLLs the oracle does not need; nothing from that checkout is copied into this repository. `cargo xtask inventory service-generate` writes the fixture and `service-verify` re-runs the pin and compares the whole file. SQLite reads in a rowid order the seed steps fix, so the comparison canonicalises nothing. The `GETFOLDERFORTYPE` cases include three whose `TYPE` does not fit the pin's `sbyte`-backed `FolderType` — `264` and `-248`, which the handler's `(FolderType)type` cast makes `Root`, and `255`, which it makes `None` and the service queries as `-1` — recorded against a seeded folder of type `-1`, because without that row the last of the three answers empty on both sides and pins nothing.

Three `GETMULTIPLEFOLDERSCONTENT` cases pin how the fill loop charges its slots (`XInventoryInConnector.cs` 365-373: `i += 1` at 373 sits outside the `if` at 371, so an id that does not parse consumes a slot without filling it). The first puts the bad id last, where a counter that advanced only on a parse would answer the same array, and so proves nothing on its own. The other two put a parseable id after it: at a `COUNT` of 2 the bad id's slot pushes that id past the end of the array and the request answers Failure, and at a `COUNT` of 3 the served document is keyed by the root, the zero UUID and Objects, the zero sitting between the two real ones where a parse-only counter would have answered root, Objects and zero.

The run starts from the committed `fixtures/db/sqlite/XInventoryStore.db`, which the pin's store does not migrate, so `FERROAN_INVENTORY_SQLITE_DIR` has to name that directory and the program refuses without it. `crates/ferroan-services/tests/inventory_service.rs` replays the same fixture against Ferroan and compares byte for byte; the bounds the pin does not have (`inventory.multi-ids`, `inventory.reply-rows`, `http.query-bytes`) are not fixture steps, because the pin succeeds where Ferroan refuses, and have their own Rust tests.
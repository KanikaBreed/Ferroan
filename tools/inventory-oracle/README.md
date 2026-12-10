# Inventory oracle

A .NET 10 console program that calls the pinned `SQLiteXInventoryData`, `MySQLXInventoryData` or `PGSQLXInventoryData` plugin over the `inventoryfolders` and `inventoryitems` tables. Rust tests compare those rows. The program is a C# exception in [D13](../../docs/DECISIONS.md): it has to run Tranquillity's own types. Nothing from that checkout is copied into this repository.

`cargo xtask inventory cross sqlite`, `cargo xtask inventory cross mysql` and `cargo xtask inventory cross postgres` build it. Build products go under `.scratch/inventory-oracle/`, not into the reference checkout. Those commands need the .NET SDK and the pin checkout at `docs/REFERENCES.md`. They do not start an HTTP server, a region or the live harness; `cross postgres` starts a throwaway PostgreSQL 16 container of its own and removes it. The Rust tests skip with a printed reason unless the command sets `FERROAN_INVENTORY_CROSS`, `FERROAN_INVENTORY_MYSQL_CROSS` or `FERROAN_INVENTORY_POSTGRES_URL`. The checkout `FerroanRef` names has to carry the history Nerdbank.GitVersioning walks for the version height: the shared `~/Git/reference` checkout is depth-1, and a task clone made from it fails the build with "Shallow clone lacks the objects required to calculate version height". Point `FERROAN_REF` at a full clone of the pin, or deepen the task clone from GitHub with `git fetch --unshallow`.

Each invocation reads one JSON object on stdin and writes one JSON object on stdout. `FERROAN_INVENTORY_ADO` is the ADO connection string and is not printed. The pinned plugins ignore the realm they are given and name `inventoryfolders` and `inventoryitems` themselves, so there is no realm to configure; the MySQL plugin's constructor runs the `InventoryStore` migration, so a MySQL database without the inventory tables gets them from the first call.

`FERROAN_INVENTORY_BACKEND` names the plugin: `sqlite`, `SQLiteXInventoryData`, the default, `mysql`, `MySQLXInventoryData`, or `postgres`, `PGSQLXInventoryData`. Any other value is an error. A request whose `"guard"` is `true` answers the exception a plugin call throws instead of exiting 1, as `{"ok": false, "operation": ..., "error": "<Type>: <message>", "sqlstate": "<five digits>"}`, because PostgreSQL refuses four of the pin's statements (TB274) and what its callers get is that exception: `XInventoryService.GetActiveGestures` (787–800) and `GetAssetPermissions` (802–805) add no catch, so it reaches the login's `catch (Exception e)` at `LLLoginService.cs` 691–696, which logs the agent out and answers `InternalError`. A successful guarded call answers the operation's own fields plus `"ok": true`. The guard is what lets `inventory_plugins_cross_read_postgres` assert each refusal beside the rows Ferroan answers for them; without it the program exits 1 and the test cannot compare.

```sh
cargo xtask inventory cross sqlite
cargo xtask inventory cross mysql
cargo xtask inventory cross postgres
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
| `parse` | `texts[]` | `{rows, count}`, each row `{text, hex, int, int_parsed, short, short_parsed}` |

The two `*_units` and `*_utf8_hex` fields of a store reply are read back from the object the plugin mutated, which is where the pin's length cut is visible before it reaches the database. `cut` runs the pin's own `String.Substring(0, 64)` for a folder name and `Util.TruncateUtf16` for an item name and description, and reports the UTF-8 bytes, because a lone high surrogate a `Substring` cut leaves is stored as U+FFFD (TB82). `gesture-asset-type` reports `(int)AssetType.Gesture` from the pin's own enum.

`parse` needs no database and answers the two BCL calls `PGSQLManager.CreateParameterValue` makes for an `integer` and a `smallint` field-list value (213-217 and 208-212), with the default `NumberStyles.Integer`: `int.TryParse` and `short.TryParse`, per input, with the UTF-8 hex of the input so a reader can see which bytes ran. `CreateParameterValue` itself cannot be called from the oracle, being `internal` with no `InternalsVisibleTo` on `OpenSim.Data.PGSQL`, so this is the same call on the same runtime rather than the pin's own method. A failed parse leaves the `out` parameter at 0, which is the number the pin binds, so each row carries `int_parsed` and `short_parsed` beside the number: `0` and `21x` answer the same 0 and are not the same input. `inventory_plugins_cross_read_postgres` compares every entry of its `PARSE_INT` and `PARSE_SHORT` tables against this reply, which is what makes those tables a comparison and not a transcription.

A field name that is not one of the table's columns makes the database refuse the statement, and the program exits 1 with the exception type and message on stderr; PostgreSQL answers `42703: column "<name>" does not exist`. The Rust stores refuse that name before they build a statement, and report it as `StoreError::Field`. On PostgreSQL four further statements of `PGSQLXInventoryData.cs` are refused whatever the field list is (TB274), and a guarded request answers the refusal as data rather than exiting.
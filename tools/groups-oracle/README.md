# groups-oracle

One `IGroupsData` call per process against the pinned `SQLiteGroupsData` or
`PGSQLGroupsData` plugin, so `cargo xtask groups cross sqlite` and
`cargo xtask groups cross postgres` can compare the Rust groups store with
the C# store in both directions over the eight `os_groups_*` tables.

The project references the pin's `OpenSim.Data`, `OpenSim.Data.SQLite` and
`OpenSim.Data.PGSQL` through `FerroanRef` (`FERROAN_REF`, default
`~/Git/reference`); nothing is copied into this repository. The connection
string stays in the environment: `FERROAN_GROUPS_ADO` is required and
`FERROAN_GROUPS_REALM` defaults to `os_groups`, the `[Groups] Realm` default.
`FERROAN_GROUPS_BACKEND` selects the plugin, `sqlite` (the default) or
`postgres`; any other value is a configuration mistake and exits 2. stdin is
one JSON object (at most 1 MiB), stdout one JSON object; a failure prints a
scrubbed message and exits 1.

The plugin's constructor runs the `os_groups_Store` migration, which is a
no-op on a database the schema tool already migrated. The SQLite cross-read
always hands it the `fixtures/db/sqlite/os_groups_Store.db` copy after the
Rust side has written to it, and closes its pool first; the PostgreSQL
cross-read hands it a database loaded from `fixtures/db/postgres/schema.sql`
or left empty for the constructor to migrate.

Each operation names the `IGroupsData` method it drives (`SQLiteGroupsData.cs`
or `PGSQLGroupsData.cs` at the pin); `retrieve-principal-group-membership`
and `retrieve-principal-group-memberships` answer null, as both plugins do.
This tool is not part of `cargo xtask check`; the cross-reads run it through
`cargo xtask groups cross sqlite` and `cargo xtask groups cross postgres`,
which need the .NET SDK.

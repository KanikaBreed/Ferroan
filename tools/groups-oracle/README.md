# groups-oracle

One `IGroupsData` call per process against the pinned `SQLiteGroupsData`
plugin, so `cargo xtask groups cross sqlite` can compare the Rust groups
store with the C# store in both directions over the eight `os_groups_*`
tables.

The project references the pin's `OpenSim.Data` and `OpenSim.Data.SQLite`
through `FerroanRef` (`FERROAN_REF`, default `~/Git/reference`); nothing is
copied into this repository. The connection string stays in the environment:
`FERROAN_GROUPS_ADO` is required and `FERROAN_GROUPS_REALM` defaults to
`os_groups`, the `[Groups] Realm` default. stdin is one JSON object (at most
1 MiB), stdout one JSON object; a failure prints a scrubbed message and
exits 1.

The plugin's constructor runs the `os_groups_Store` migration, which is a
no-op on a database the schema tool already migrated; the cross-read always
hands it the `fixtures/db/sqlite/os_groups_Store.db` copy after the Rust
side has written to it, and closes its pool first.

Each operation names the `IGroupsData` method it drives (`SQLiteGroupsData.cs`
at the pin); `retrieve-principal-group-membership` and
`retrieve-principal-group-memberships` answer null, as the SQLite plugin
does. This tool is not part of `cargo xtask check`; the cross-read runs it
through `cargo xtask groups cross sqlite`, which needs the .NET SDK.

# groups-oracle

One `IGroupsData` call per process against the pinned groups plugin, so
`cargo xtask groups cross sqlite` and `cargo xtask groups cross mysql` can
compare the Rust groups stores with the C# stores in both directions over the
eight `os_groups_*` tables.

`FERROAN_GROUPS_BACKEND` names the plugin and defaults to `sqlite`, so an
unset variable keeps the Q33a behavior: `SQLiteGroupsData` for the SQLite
cross-read and `MySQLGroupsData` for the MySQL one. The two read the same eight
tables with different statements and different readers, which is what the
cross-reads compare.

The project references the pin's `OpenSim.Data`, `OpenSim.Data.SQLite` and
`OpenSim.Data.MySQL` through `FerroanRef` (`FERROAN_REF`, default
`~/Git/reference`); nothing is copied into this repository. The connection
string stays in the environment: `FERROAN_GROUPS_ADO` is required and
`FERROAN_GROUPS_REALM` defaults to `os_groups`, the `[Groups] Realm` default.
stdin is one JSON object (at most 1 MiB), stdout one JSON object; a failure
prints a scrubbed message and exits 1.

The plugin's constructor runs the `os_groups_Store` migration, which is a
no-op on a database the schema tool already migrated. The `migrate` operation
is that constructor and nothing else, so `cargo xtask groups cross mysql` can
bring a fresh container to version 5 through the pinned code. The SQLite
cross-read hands the plugin the `fixtures/db/sqlite/os_groups_Store.db` copy
after the Rust side has written to it, and closes its pool first.

Each operation names the `IGroupsData` method it drives (`SQLiteGroupsData.cs`
and `MySQLGroupsData.cs` at the pin);
`retrieve-principal-group-membership` and
`retrieve-principal-group-memberships` answer null, as both plugins do. This
tool is not part of `cargo xtask check`; the cross-reads run it through
`cargo xtask groups cross sqlite` and `cargo xtask groups cross mysql`, which
need the .NET SDK.
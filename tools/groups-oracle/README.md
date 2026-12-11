# groups-oracle

One `IGroupsData` call per process against the pinned `SQLiteGroupsData`,
`MySQLGroupsData` or `PGSQLGroupsData` plugin, so `cargo xtask groups cross
sqlite`, `cargo xtask groups cross mysql` and `cargo xtask groups cross
postgres` can compare the Rust groups stores with the C# stores in both
directions over the eight `os_groups_*` tables.

The `membership` mode is the tool's second shape (Q745). It records what the
pinned code answers for the three seed agents of
`fixtures/group-memberships/seed.sql` — Local through
`GroupsService.GetAgentActiveMembership`, and Remote through
`GroupsServiceRemoteConnector` posting the real `GETMEMBERSHIP` form through
a recording handler to the same `GroupsServicePostHandler` Robust would run,
on two loopback ports — and writes or checks
`fixtures/group-memberships/active-membership.json`. It takes
`membership <generate|verify> <pin> <fixture.json>`, requires
`FERROAN_GROUPS_ADO` and `FERROAN_GROUPS_MEMBERSHIP_SEED` (the `seed.sql`
path), never reads stdin, and starts the two loopback servers; nothing
leaves the machine. `cargo xtask groups membership-generate` and
`cargo xtask groups membership-verify` run it. `StorageProvider` is set to
the absolute path of the loaded `OpenSim.Data.SQLite.dll`, because
`ServerUtils.LoadPlugin` resolves the provider as a path and the oracle's
per-project artifacts layout does not put the dll beside the executable; the
same dll serves both plugins `GroupsServiceBase` loads, as it does on a real
grid.

The project references the pin's `OpenSim.Data`, `OpenSim.Data.SQLite`,
`OpenSim.Data.MySQL`, `OpenSim.Data.PGSQL` and
`Addons/OpenSim.Addons.Groups` through `FerroanRef`
(`FERROAN_REF`, default `~/Git/reference`); nothing is copied into this
repository. The connection string stays in the environment:
`FERROAN_GROUPS_ADO` is required and `FERROAN_GROUPS_REALM` defaults to
`os_groups`, the `[Groups] Realm` default. `FERROAN_GROUPS_BACKEND` selects
the plugin, `sqlite` (the default), `mysql` or `postgres`; any other value
is a configuration mistake and exits 2. In the cross-read mode stdin is one JSON
object (at most 1 MiB), stdout one JSON object; a failure prints a scrubbed
message and exits 1.

The plugin's constructor runs the `os_groups_Store` migration, which is a
no-op on a database the schema tool already migrated. The `migrate`
operation is that constructor and nothing else, so `cargo xtask groups
cross mysql` can bring a fresh container to version 5 through the pinned
code. The SQLite cross-read always hands it the `fixtures/db/sqlite/os_groups_Store.db` copy after the
Rust side has written to it, and closes its pool first; the MySQL
cross-read hands it a throwaway `mysql:8.4` container of its own, on a
port nothing else holds, and the PostgreSQL cross-read hands it a database
loaded from `fixtures/db/postgres/schema.sql`
or left empty for the constructor to migrate.

Each operation names the `IGroupsData` method it drives (`SQLiteGroupsData.cs`,
`MySQLGroupsData.cs` or `PGSQLGroupsData.cs` at the pin);
`retrieve-principal-group-membership` and
`retrieve-principal-group-memberships` answer null, as all three plugins do.
This tool is not part of `cargo xtask check`; the cross-reads run it through
`cargo xtask groups cross sqlite`, `cargo xtask groups cross mysql` and
`cargo xtask groups cross postgres`, and the membership recording through `cargo xtask groups membership-generate`
and `cargo xtask groups membership-verify`, all of which need the .NET SDK.

# groups-oracle

One program, four shapes. The store shape is one `IGroupsData` call per
process against the pinned `SQLiteGroupsData`, `MySQLGroupsData` or
`PGSQLGroupsData` plugin, so `cargo xtask groups cross sqlite`,
`cargo xtask groups cross mysql` and `cargo xtask groups cross postgres` can
compare the Rust groups stores with the C# stores in both directions over the
eight `os_groups_*` tables. The two HTTP shapes drive the real
`GroupsServicePostHandler` over a loopback `BaseHttpServer`, always over the
SQLite plugin: `service` records the nine `POST /groups` reads into
`fixtures/groups/service.json`, and `memberships` records the three
`GETMEMBERSHIP` bodies in `fixtures/group-memberships`.
`cargo xtask groups service-generate` and `service-verify` run both HTTP shapes. The fourth, `membership`, records the three seed agents' active-membership answers (Q745) and `cargo xtask groups membership-generate` and `membership-verify` run it.

The `service` shape's cases are not only the nine reads' hits and misses: ten of
them pin OpenMetaverse's `UUID(string)` constructor, whose acceptance is wider
than the `UUID.TryParse` the store's columns use, because the connector builds
every request id with `new UUID` and the constructor reads a leading id out of a
longer text. Six send an id with a tail, one sends a leading tab the
constructor refuses, and three repeat the rule on three more handlers; each
recorded reply is compared with the step that sends the clean id, so a mirror
that accepted any text containing an id would match the six and not the seventh.
`fixtures/groups/README.md` lists them.
Two more of them pin `GroupPowers.GroupBanAccess` from both sides: the
seed's `Bans` role carries exactly bit 51 and its holder, who is not the
owners role, is answered the ban list, while a member who holds only
Everyone is refused, so a mirror whose bit is any other answers one of the
two steps differently.

The `membership` mode is the tool's fourth shape (Q745). It records what the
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
`OpenSim.Data.MySQL`, `OpenSim.Data.PGSQL`, `OpenSim.Addons.Groups` and
`OpenSim.Framework.Servers.HttpServer` through `FerroanRef` (`FERROAN_REF`,
default `~/Git/reference`); nothing is copied into this repository. The task
clone needs full history: on a shallow clone the build fails in
Nerdbank.GitVersioning, which cannot compute the version height without commit
`aaa519076af32f7de77e8ca2b61df0802e4ab24a`, and its height walk reads
historical `version.json` blobs through its own git reader, which does not ask
Git to fetch a missing one. Deepen `.scratch/oracle-sources/OpenSim-Tranquillity`
and fetch those blobs before building, as `docs/TESTING.md` describes for CI.

The connection strings stay in the environment. `FERROAN_GROUPS_ADO` is
required by the store shape and optional for the two HTTP shapes, which each
make a temporary copy of the committed `os_groups_Store.db` and
`GridUserStore.db` so neither fixture is seeded in place;
`FERROAN_GROUPS_GRIDUSER_ADO` overrides the second. Each shape removes the
copies it made when it returns or throws, as the estate and Experience oracles
do, so a run whose comparison fails leaves nothing in `$TMPDIR` either; an
override names no file to remove. `FERROAN_GROUPS_BACKEND` selects the plugin
the store shape drives, `sqlite` (the default), `mysql` or `postgres`; any other value
is a configuration mistake and exits 2, and the two HTTP shapes never read it.
`FERROAN_GROUPS_REALM` defaults to `os_groups` and
`FERROAN_GROUPS_GRIDUSER_REALM` to `GridUser`, the
`[Groups] Realm` and `[GridUserService] Realm` defaults. In the store shape
stdin is one JSON object (at most 1 MiB) and stdout one JSON object; a failure
prints a scrubbed message and exits 1.

The plugin's constructor runs the `os_groups_Store` migration, which is a
no-op on a database the schema tool already migrated. The `migrate`
operation is that constructor and nothing else, so `cargo xtask groups
cross mysql` can bring a fresh container to version 5 through the pinned
code. The SQLite cross-read always hands it the
`fixtures/db/sqlite/os_groups_Store.db` copy after the Rust side has written
to it, and closes its pool first; the MySQL cross-read hands it a throwaway
`mysql:8.4` container of its own, on a port nothing else holds, and the
PostgreSQL cross-read hands it a database loaded from
`fixtures/db/postgres/schema.sql` or left empty
for the constructor to migrate. The `memberships` shape reads that table's
`migrations` row before and after applying `fixtures/group-memberships/seed.sql`,
and both must say version 2.

`GroupsService` is built through its two-argument constructor, the one the pin's
own store tests use: the one-argument one starts a 24 hour cleanup timer. Its
`StorageProvider` is the built plugin's own assembly path, because the pin's
plugin loader looks for the file beside the running assembly. The handler takes
no `IServiceAuth` and no `SecretKey`, so the `[Groups] SecretKey` gate at
`GroupsServiceRobustConnector.cs` 143-149 is not exercised and the fixture
records no 403. Ferroan does not implement the gate either: a non-empty
`[Groups] SecretKey` refuses to start the connector, so the recorded steps are
the ones a grid without a key sees (see `crates/ferroan-services/README.md`).

Each operation names the `IGroupsData` method it drives (`SQLiteGroupsData.cs`,
`MySQLGroupsData.cs` or `PGSQLGroupsData.cs` at the pin);
`retrieve-principal-group-membership` and
`retrieve-principal-group-memberships` answer null, as all three plugins do.
This tool is not part of `cargo xtask check`; the cross-reads run it through
`cargo xtask groups cross sqlite`, `cargo xtask groups cross mysql` and
`cargo xtask groups cross postgres`, the two HTTP shapes through
`cargo xtask groups service-generate` and `service-verify`, and the membership
recording through `cargo xtask groups membership-generate`
and `cargo xtask groups membership-verify`, all of which need the .NET SDK.

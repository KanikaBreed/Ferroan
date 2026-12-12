# Profiles oracle

A .NET 10 console program that runs the pinned `UserProfilesConnector`,
`UserProfilesService` and the three `UserProfilesData` plugins. Rust tests
compare those replies and rows. The program is a C# exception in
[D13](../../docs/DECISIONS.md): it has to run Tranquillity's own types and its
own HTTP server. Nothing from that checkout is copied into this repository.

`OpenMetaverse` is a NuGet package at this revision with no source in the pin,
so `OSD.SerializeMembers`, `OSD.DeserializeMembers`, `OSDParser.SerializeJsonString`
and the LitJson reader are read here only by running them. That is what
[`fixtures/profiles/service.json`](../../fixtures/profiles/service.json) holds.

## Commands

The build needs the .NET SDK and a task-owned clone of the pin
(`FERROAN_REF`, prepared by `oracle_reference::prepare`), which
`cargo xtask profiles cross sqlite` checks out at `.scratch/oracle-sources`
before it builds. Build products go under `.scratch/profiles-oracle/`, never
into the reference checkout.

```sh
# From the repository root, and both paths absolute: MSBuild resolves a
# relative `ArtifactsPath` against each project's own directory rather than
# against the working one, so a relative value scatters products beside every
# referenced csproj — the pin's included.
dotnet build tools/profiles-oracle/ProfilesOracle.csproj -c Release \
  -p:FerroanRef="$PWD/.scratch/oracle-sources" -p:UseArtifactsOutput=true \
  -p:ArtifactsPath="$PWD/.scratch/profiles-oracle/artifacts" \
  -p:GeneratePackageOnBuild=false -p:ContinuousIntegrationBuild=true \
  -p:UseSharedCompilation=false -p:NBGV_SetCloudBuildVersionVars=false
```

`NBGV_SetCloudBuildVersionVars=false` and `ContinuousIntegrationBuild=true`
are the CI shield the other oracles use; a shallow clone cannot satisfy
Nerdbank.GitVersioning's version-height walk without them, so the task clone
must carry enough history.

```sh
# The OSD member forms of the six model classes, printed as JSON.
dotnet .scratch/profiles-oracle/artifacts/bin/ProfilesOracle/release/ProfilesOracle.dll members
```

`members` writes one JSON object. For each class it gives `serialized` (the
`OSD.SerializeMembers` text), `types` (each key's `OSDType`), `round_trip`
(the same map deserialized into a fresh instance and serialized again) and
`same`. It also runs every class at its C# defaults, which is how the
serializer's dropping of default values is observed.

```sh
# One IProfilesData call against a database Tranquillity already migrated.
FERROAN_PROFILES_BACKEND=sqlite FERROAN_PROFILES_ADO='Data Source=/tmp/x.db;Version=3;' \
  dotnet .../ProfilesOracle.dll get < input.json
```

`get` and `store` read one JSON object on stdin and write one on stdout.
`FERROAN_PROFILES_BACKEND` is `sqlite`, `mysql` or `postgres`; the connection
string stays in the environment and is never printed.

`get`, `store` and `conv` each read their stdin body in fixed pieces and
refuse it past 1 MiB, so the cap binds before the buffer does: the store
refuses a row whose text passes that many bytes (`profiles.row-bytes`), and a
body larger than it is not one the store would answer.

`get` takes `creator`, `user`, `target`, `target_two`, `pick`, `tag`,
`classified_info` and `classified_info_two`; each key it finds becomes one entry
of the reply, in `Store.Read`'s own order. Every model entry carries `found`,
the `result` the plugin wrote into, `member` (the `OSD.SerializeMembers` text)
and `fields` (every public field of the model with its value, in declaration
order). `fields` is what the store cross-read compares: `SerializeMembers`
leaves out a member whose value is false, 0, the empty string, the zero UUID or
the undef, so it cannot show which of those a field holds. The one field the
class leaves null, `UserProfileNotes.Notes`, is left out of `fields` as well.

`store` takes `classified`, `classified_two`, `pick`, `pick_two`, `note`,
`note_two`, `properties`, `interests`, `preferences`, `set_app_data`,
`delete_classified` and `delete_pick`, and runs them in that order. The reply
carries one bool per write — `classified_updated`, `classified_two_updated`,
`pick_updated`, `pick_two_updated`, `note_updated`, `note_two_updated`,
`properties_updated`, `interests_updated`, `preferences_updated`,
`app_data_set`, `classified_deleted`, `pick_deleted` — and the cross-read
compares all twelve with the answers the Rust store gives for the same script,
because two databases holding the same wrong rows would otherwise pass. The
`_two` keys exist so one run carries a classified whose price overflows
`Convert.ToInt16` beside one that does not, a pick that survives beside the one
it deletes, and a note that is written beside the one whose empty text takes the
delete path.

```sh
# Every cell of the six UserProfiles tables, with the storage class and the CLR
# type System.Data.SQLite gives each one.
FERROAN_PROFILES_BACKEND=sqlite FERROAN_PROFILES_ADO='Data Source=/tmp/x.db;Version=3;' \
  dotnet .../ProfilesOracle.dll dump
```

`dump` reads the tables through `System.Data.SQLite`, the driver the pinned
plugin opens and not sqlx, and needs no stdin. It reports `columns`, `rows`
(each with `$types`, SQLite's own `typeof()` of the column, and `$clr`, the type
the value was materialised as), `truncated_rows` and `missing`, bounded at 64
rows, 32 columns and 4,096 text bytes per cell. It exists because `IProfilesData`
cannot show a `usersettings` row at all on SQLite — `GetUserPreferences` throws
before it reads one — and cannot show whether `toppick` holds the integer 0 or
the text `"0"`, which is the whole of the SQLite pick defect: a stored 1 and a
stored 0 both parse to false. A SQL NULL is `{"$null": true}`, because the JSON
object indexer drops a null.

```sh
# The same six tables on the shared MySQL server, scoped to the ids the run
# owns through stdin.
FERROAN_PROFILES_BACKEND=mysql FERROAN_PROFILES_ADO='Server=127.0.0.1;Port=13306;...' \
  echo '{"owned": ["<uuid>", ...]}' | dotnet .../ProfilesOracle.dll dump
```

With `FERROAN_PROFILES_BACKEND=mysql` the `dump` reads through
`MySqlConnector`, the driver the pinned MySQL plugin opens, and takes the body
`{"owned": [ids]}` on stdin: at least one id, at most 256 non-empty strings of
at most 64 characters each. Each table's statement is scoped by its owner
column — `creatoruuid` for `classifieds` and `userpicks`, `UserId` for
`userdata`, `useruuid` for `usernotes`, `userprofile` and `usersettings` — with
one bound parameter per id, so neither the ids nor the column names are ever
spliced into the statement text. The scope is what a shared server needs: the
run's rows live beside other lanes' rows. Every cell is recorded with the CLR
type the driver materialised it as — what decides the plugin's hard `(string)`
and `(int)` casts and the connector's Guid handling: strings, numbers and bools
plain, a `byte[]` as `{"$blob": base64}`, a SQL NULL as `{"$null": true}`, and
everything else as `{"$type": FullName, "$text": ToString()}`, so a `char(36)`
cell reads as `{"$type": "System.Guid", "$text": ...}`. The bounds are the
SQLite dump's (64 rows, 32 columns, 4,096 bytes a cell) and each row carries
`$clr` the same way.

```sh
# One classifieds fill replayed statement by statement, recording each cell's
# CLR type and value or the throw that ended it.
FERROAN_PROFILES_ADO='Server=127.0.0.1;Port=13306;...' \
  echo '{"id": "<classifieduuid>"}' | dotnet .../ProfilesOracle.dll mysql-fill
```

`mysql-fill` replays `GetClassifiedInfo`'s fill one statement at a time under
its own guard, because the plugin's catch swallows the exception that stops the
fill and the return value cannot show which statement stopped it; the record
names each statement, the cell's CLR type and value, and the throw that ended
it. The `FormatException` a malformed `char(36)` Guid raises in the reader —
before the plugin's own conversion code runs — is what this mode measures
(`docs/found/Q34b.md`'s P8). The body is `{"id": ...}`, a non-empty string of
at most 64 characters.

```sh
# The .NET grammar the store's conversions follow, over inputs it reads on stdin.
dotnet .../ProfilesOracle.dll conv < inputs.json
```

`conv` reads a JSON array of at most 256 strings and writes one object per
string with the answer of `bool.TryParse`, `int.TryParse`, `UUID.TryParse`,
`new UUID(string)`, `Convert.ToInt32`, `Convert.ToInt16` and `Convert.ToUInt32`,
each as `{ok, value}` or `{ok: false, error, message}`.
[`fixtures/profiles/conv.json`](../../fixtures/profiles/README.md) is the
recorded run, and `crates/ferroan-services/src/profiles/convert.rs` is checked
against it.

```sh
# The HTTP sequence: a real BaseHttpServer with the real connector on it.
dotnet .../ProfilesOracle.dll service generate <pin> <port> fixtures/profiles/service.json
dotnet .../ProfilesOracle.dll service verify   <pin> <port> fixtures/profiles/service.json
```

`service`, `service-mysql` and `service-postgres` take
`generate|verify <pin> <port> <fixture>`. The oracle starts
`BaseHttpServer` on loopback, builds a `UserProfilesConnector` from an INI
section, and POSTs each case to `/` with `Content-Type: application/json-rpc`
sent the way `WebUtil.MakeGridRequest` sends it. `generate` writes the fixture;
`verify` fails when a fresh capture differs from the committed file. The
MySQL and PostgreSQL modes need the containers `cargo xtask schema servers`
resets and the `FERROAN_PROFILES_ADO_MYSQL` / `FERROAN_PROFILES_ADO_POSTGRES`
connection strings; they clear the six tables first.

## What the capture decides

The connector registers eighteen names and the handlers read the request map
by reflection over the C# field names, so the fixture is the only record of
which name is which, which key a field carries and which values the serializer
drops. Three points it settles that no reading of the source can:

- `HandleJsonRpcRequests` copies `id` out of the request before it tests
  `jsonrpc`, so a reply opens `{"id":...,"jsonrpc":"2.0",...}`.
- `SerializeJsonString` leaves out a member whose value is false, 0, the empty
  string, the zero UUID or the undef, which is why a default model answers
  `{}` and a written pick loses `TopPick` on SQLite.
- `BaseHttpServer` compares the raw `Content-Type` header against
  `application/json-rpc` exactly, so a charset suffix and `application/json`
  are both a 404. The two cases are in the fixture.

## Driving it from cargo

`cargo xtask profiles cross sqlite` builds this project through
[`xtask/src/asset_oracle.rs`](../../xtask/src/asset_oracle.rs), sets
`FERROAN_PROFILES_ORACLE` to the built DLL and `FERROAN_PROFILES_CROSS=1`, and
runs `profiles_sqlite_cross_read` in `ferroan-services`. A second test,
`the_profiles_list_bounds_refuse_instead_of_truncating`, needs no oracle: it
drives both list bounds from both sides and asserts the refusal and the limit id
`ferroan-diag` reports.

The cross-read writes the six tables through the pinned plugin and through
`crates/ferroan-services/src/profiles`, dumps both databases with `dump`, and
compares every cell; then it reads each database with the other side and
compares every field. The test says so and passes when the two environment
variables are unset, as the other stores' cross-reads do. With the gate set it does
not skip: the task builds the oracle before it runs cargo and reads a zero exit as
the cross-read having run, so an oracle path that is unset, empty or not a file
fails the test rather than reporting a read that never happened.

`cargo xtask profiles cross mysql` does the same against the pinned
`MySQLUserProfilesData` on the shared MySQL server the other database
cross-reads use: the task builds this project, sets `FERROAN_PROFILES_ORACLE`,
`FERROAN_PROFILES_MYSQL_CROSS=1`, `FERROAN_MYSQL_URL` and
`FERROAN_PROFILES_ADO_MYSQL`, and runs the `profiles_mysql` filter, which
matches both `profiles_mysql_cross_read` and
`profiles_mysql_list_bounds_refuse_instead_of_truncating` — the second needs
the server but no oracle and seeds 4,097 rows for the row bound and 3,604 rows
at 255-character names for the byte bound. The connection string the task sets
carries no `Old Guids` key and the cross-read refuses one that does: the run
measures the connector's default Guid mode, which is the mode the pin's own
reads run in. Both tests hold the profiles module's bounds mutex the SQLite
bounds tests share, because the `ferroan-diag` refuse counters are
process-global. `docs/found/Q34b.md` records what the phases compare.

`cargo xtask profiles cross postgres` is refused by name: that store is P1.11c.

## Pending

The `cargo xtask profiles service` command that builds this and compares the
Rust service with a fresh capture is not written yet, and the Rust service it
would compare against is P1.11e. See [docs/found/Q34.md](../../docs/found/Q34.md)
and [docs/found/Q34a.md](../../docs/found/Q34a.md).
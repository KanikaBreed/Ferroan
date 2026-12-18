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
`cargo xtask profiles cross sqlite` and `cargo xtask profiles cross postgres`
check out at `.scratch/oracle-sources` before they build. Build products go under `.scratch/profiles-oracle/`, never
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
must carry enough history. `oracle_reference::prepare` clones the shared
checkout, and a shared checkout made with `--depth 1` carries that boundary
into the clone, so where the walk fails the task clone has to be made from the
repository URL the way `.github/actions/live-setup/action.yml` makes it —
`git clone --filter=blob:none`, which keeps every commit and fetches the trees
at checkout — and then checked out at the pin. The `version.json` blobs the
height walk reads are the only ones it needs, and the action's
`git log -m --raw --no-renames` list fetches them.

```sh
# The OSD member forms of the six model classes, printed as JSON.
dotnet .scratch/profiles-oracle/artifacts/bin/ProfilesOracle/release/ProfilesOracle.dll members
```

`members` writes one JSON object with four arrays. `members` itself gives, for
each class, `serialized` (the `OSD.SerializeMembers` text), `types` (each key's
`OSDType`), `round_trip` (the same map deserialized into a fresh instance and
serialized again) and `same`. It also runs every class at its C# defaults, which
is how the serializer's dropping of default values is observed.

The other three are about a map whose member is the wrong OSD type for the field
it lands in, because `OSD.DeserializeMembers` reads a field by the type the field
declares and coerces rather than skipping: `mismatch` is one map per class in
which every member carries the same type and records what the instance holds
afterwards, `coerce` is one row per (declared kind, form a body can carry that
field) and records the field, and `coerce_numbers` is the JSON number texts a
body can carry where an `int` field is expected, the OSD type each becomes and
the field's value after the read. A Real in `coerce` carries its `bits` as well
as its text, because `NaN` and the two infinities have no JSON number that round
trips to them.

The string forms carry the spellings that decide the text-to-number rule: the
whole infinity word with or without a sign and in any casing, which the pin takes
as a number, beside the `inf` abbreviation with or without a sign, which it
refuses and leaves the field at its default. Rust's float parse takes every one
of them, so the rule is only visible by measuring it. `"42."`, `".5"` and
`"42 "` are recorded beside them because the two sides agree on those, and a rule
measured only where it differs cannot show an agreement.

```sh
# The OSD scalar forms the wire layer writes and reads, printed as JSON.
dotnet .scratch/profiles-oracle/artifacts/bin/ProfilesOracle/release/ProfilesOracle.dll scalars
```

`scalars` writes one JSON object with eight arrays and needs no database, no
server and no stdin: every value is a literal in `ScalarCases.cs`, so the run is
deterministic and [`fixtures/profiles/scalars.json`](../../fixtures/profiles/scalars.json)
is its stdout byte for byte.

`reals` gives, for each of the thirty-two doubles, `bits`
(`BitConverter.DoubleToInt64Bits`, so a negative zero, `NaN` and the subnormal
survive the record), `as_string` (`OSD.AsString`, the text the reply's `id`
carries when the request sent a number), `json` (`OSDParser.SerializeJsonString`
of the same value) and the two .NET texts the port's own doc comment names,
`to_string_invariant` and `to_string_g_invariant`. Recording the .NET texts
beside the OSD ones is what tells a divergence from the OSD writer apart from a
reading of the wrong target: the two are not the same text.

`uuid_text` gives, for each of the thirty-one texts, `try_parse`
(`UUID.TryParse`), `new_uuid` (`new UUID(string)`) and `field` — the
`ClassifiedId` of a fresh `UserClassifiedAdd` after `OSD.DeserializeMembers` read
the text as a map member, which is the form a request body carries a UUID field
in. The thirty-six-character bodies whose hyphens are not at indexes 8, 13, 18
and 23 are there because they decide between the two readings of the rule, and
the tab, newline, NUL and space tails because they decide which characters are
trimmed.

`json_id` gives, for each of the sixteen `id` literals a request body can send,
what `OSDParser.DeserializeJson` — the call `BaseHttpServer.cs` 1433 makes — boxes
it as and what `OSD.AsString` of that value is, which is the text
`HandleJsonRpcRequests` copies into the reply's `id`. Nine are numbers spanning
.NET's exponent window and one past `double`'s range; seven are the forms that
are not a Real — a boolean both ways, an integer, a JSON string, and the `null`,
`{}` and `[]` bodies — because the handler calls `AsString` whatever the value
turned out to be, and the port's model of that call is per OSD type. A body the
reader refuses is recorded as `{ok: false, error, message}` together with
`json_exception`, whether the throw is the one type the catch clause names; that
flag is what decides between the `-32604` a caught throw answers and the 500 with
no body an escaping one does, and the array carries the literal `service.json`'s
"number past long" step already records so the mapping is checked against the
capture rather than assumed.

`osd_as_string` gives `OSD.AsString` of each OSD type a body can carry, beside
the JSON the same value writes as, with the Real's `bits` where a decimal text
would not round trip. The row that decides the port's Boolean arm is the first
one: the pin answers `"1"` and `"0"`, not Rust's word for it.

`string_bodies` gives 31 request bodies whose `v` member carries one escape form,
each recorded three ways because one is not enough: `units` is what the .NET
string holds, `utf8_hex` is what .NET puts on the wire and `serialized_hex` is
what `SerializeJsonString` gives back — all three hex or numeric, so a lone
surrogate cannot break the record's own encoding. It measures the reader's
escapes and the writer's, which are not the same rule, and it is what showed the
writer escaping less than the pin does: the pin escapes every character outside
`0x20..=0x7E` with upper-case digits.

`malformed_bodies` gives 17 bodies the handler answers for, each as the throw it
raises: the exception's full name, its message — which is what the reply's
`error.message` carries — and whether the type is the one the catch clause names.
Two read, one throws a cast that escapes the catch clause, and ten of the
fourteen caught refusals carry a message the port does not send.

`decoder_bodies` gives nine bodies in the four byte orders a request can arrive
in — a UTF-16LE, a UTF-16BE and a UTF-32LE body carrying an astral character or
an accent or a NUL, beside the two UTF-8 ones — each recorded with `body_hex`,
the bytes the pin actually read, so a test drives that body rather than one it
re-encodes. All nine read: the pinned reader honours every byte order mark, and
the rows are what shows the port's decoder is not adding a tolerance. They also
decide the reader's surrogate rejoin, because a UTF-16 body carries U+1F600 as
two units and the pin rejoins them into the one character.

The array's first run measured nothing and concluded the opposite. `Encoding`'s
`GetBytes` does not write the preamble — only `GetPreamble` carries the mark —
so every "with BOM" row went out unmarked, the pin read them as UTF-8 full of
NUL bytes and refused all six, and the record appeared to say the pin ignores
UTF-16 and UTF-32. Each row now carries `body_hex` and the test asserts a mark
is present, which is what makes a row a decoder row.

`cast_errors` gives the eight arms of the `(OSDMap)json["params"]` cast the ten
`ContainsKey` handlers make: six bodies a request can carry — each read through
the pin's own `OSDParser.DeserializeJson`, exactly as a handler sees it — plus
the `OSDUUID` form built in code (`OSD.FromUUID`), which no body can carry, and
the empty map the cast accepts. Each row carries `params_literal`, the member's
JSON text itself, so an end-to-end test puts the same value in a whole request
envelope, and the `{ok, error, message}` of the throw — `InvalidCastException`
and the pinned package's own text — which `cast_params` in
`crates/ferroan-services/src/profiles/handlers.rs` answers verbatim and
`handler_error` wraps in the server's `[BASE HTTP SERVER]:` form
(BaseHttpServer.cs 1471-1477). The arm loop in `handlers.rs` compares every
arm's text with its row, and the test in `profiles_service.rs` drives the six
bodies through `classified_delete` and compares each whole reply.

`json_id`'s `id_json` is the reply's opening for that `id`, serialized by the
pin's own writer from `OSD.FromString(AsString)`. It is recorded separately
because the two texts differ: `1e400`'s `AsString` is U+221E and the wire carries
the escape for it.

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

# The same six tables over Npgsql, scoped to the ids the run owns.
echo '{"owned": ["34c00000-0000-4000-8000-000000000001"]}' \
  | FERROAN_PROFILES_BACKEND=postgres \
    FERROAN_PROFILES_ADO='Server=127.0.0.1;Port=15432;Database=ferroan;User Id=ferroan;Password=ferroan;SSL Mode=Disable;Pooling=false' \
    dotnet .../ProfilesOracle.dll dump
```

`dump` reads the tables through the driver the pinned plugin opens for the
backend `FERROAN_PROFILES_BACKEND` names and not sqlx. On SQLite that is
`System.Data.SQLite` and the mode needs no stdin. On PostgreSQL it is
Npgsql 10.0.4 and the body names the ids the run owns —
`{"owned": [ids]}`, at most 256 entries of at most 64 characters, every one
a uuid the driver can bind — because the server is shared and the dump scopes
itself to one creator's rows. Each table is scoped by the uuid key its owner
column is: `creatoruuid` for `classifieds` and `userpicks`, `"UserId"` for
`userdata` and `useruuid` for the other three. It reports `columns`, `rows`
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
`verify` fails when a fresh capture differs from the committed file — which is
expected against the committed `service.json`, because the classifieds writes
stamp `DateTime.Now` into six steps' replies and the wall clock of a later run
differs. `cargo xtask profiles service-verify` (Q34e) is the task that compares
against that file: it records a fresh capture, replays it through the Rust
service, and compares the two with the stamp numbers masked and the expiration
arithmetic compared. The
MySQL and PostgreSQL modes need the containers `cargo xtask schema servers`
resets and the `FERROAN_PROFILES_ADO_MYSQL` / `FERROAN_PROFILES_ADO_POSTGRES`
connection strings; they clear the six tables first.

```sh
# The observations the HTTP sequence carries none of: one server, five phases.
dotnet .../ProfilesOracle.dll trust generate <pin> <port> fixtures/profiles/trust.json
dotnet .../ProfilesOracle.dll trust verify   <pin> <port> fixtures/profiles/trust.json
```

`trust` takes the same `generate|verify <pin> <port> <fixture>` and answers the
two questions Q34e's first-pass review raised, the strict-constructor question
its review round raised, and the cast-envelope question the first-pass review at
`eed336ec2c` raised, on one loopback `BaseHttpServer` in five phases. Phase one
posts before any connector touches the server, so its JSON-RPC handler table is
empty. Phase two constructs the connector a section that is not enabled builds —
whose constructor returns at `UserProfilesConnector.cs` 71-75, before the plugin
loads and before 88-105 registers the eighteen names — and posts the same body
again. Phase three constructs the enabled connector and posts three bodies
carrying `__opensim_remote_address` or `__opensim_llhttprequest`, the two keys
`BaseHttpServer.cs` 1459-1460 places, in the body itself; one of the three is
sent with the `X-SecondLife-Shard` header. Phase four posts the five
strict-constructor sites — each reads its key with
`new UUID(request["<key>"].AsString())`, `UserProfilesHandlers.cs` 88, 145,
199, 277 and 499 — with the key absent, and `avatarclassifiedsrequest` once
more with a key present whose text is not a UUID. Phase five posts the six
non-map `params` bodies `fixtures/profiles/scalars.json`'s `cast_errors` array
carries (`ScalarCases.CastBodies`, the same literals) to `classified_delete`,
whose hard `(OSDMap)` cast (`UserProfilesHandlers.cs` 144, after the
`ContainsKey` check at 137) throws the `InvalidCastException` for each. Every
body of phases four and five is refused before the store is reached, and the
recorded reply is the whole `-32604` envelope the server's catch
(`BaseHttpServer.cs` 1471-1477) formats, so the Rust replay compares the pin's
own answer byte for byte instead of a text built from the fixture's pieces —
and, for the cast six, instead of a string the test formats from its own reading
of the catch.

The first two steps are byte-identical, which settles what a disabled section
leaves the server answering: 200 with `-32600` "No handler defined for", and not
a 404 — `HandleRequest` takes every request whose path is `/` before any handler
table is consulted (`BaseHttpServer.cs` 639-667), and the 404 belongs to the
other arms of that switch, which `service.json`'s two typed steps record. The
forged three are the replacement measurement: on each, the forged value and the
dispatch's own value have opposite answers, so the recorded reply says which one
`AuthorizeJsonRpc` read. No step carries a wall-clock stamp, so `verify` is a
whole-file compare and `cargo xtask profiles trust-verify` compares the replies
as recorded.

Every call comes from the loopback, which the trust list answers without a
settings entry (`ControlPlaneAccess.cs` 139), and a recording that reached a
non-loopback peer would change with the machine it ran on, so the untrusted half
of the question is not measured here: `crates/ferroan-services/tests/profiles_service.rs`
posts the same three bodies from `10.1.2.3`, and the answers it asserts rest on
these three steps plus the two lines that produce the value — 1459-1460 read the
socket's remote endpoint and the shard header, never the body.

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
runs `profiles_sqlite_cross_read` in `ferroan-services`.
`cargo xtask profiles cross postgres` does the same with
`FERROAN_PROFILES_POSTGRES_CROSS=1`, and also sets `FERROAN_POSTGRES_URL` for
the Rust store's own pool and `FERROAN_PROFILES_ADO_POSTGRES` for the plugin's,
both pointing at the schema-server container's `ferroan` database; it runs
`profiles_pgsql_cross_read`. A second test,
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

`cargo xtask profiles cross postgres` does the same two-direction comparison
against the pinned `PGSQLUserProfilesData` on the PostgreSQL 16 schema-server
container; [docs/found/Q34c.md](../../docs/found/Q34c.md) records what the
phases compare.

## Pending

`cargo xtask profiles service-verify` (Q34e) builds this and compares the Rust
service with a fresh capture: it records `service generate` under `.scratch/`,
replays the fresh recording through
`crates/ferroan-services/tests/profiles_service.rs`, and compares it with the
committed fixture with the wall-clock stamps normalised — the oracle's own
`verify` mode cannot pass the committed file, because the classifieds writes
stamp the day each step was recorded. See
[docs/found/Q34e.md](../../docs/found/Q34e.md).

The `service-mysql` and `service-postgres` modes still have no xtask caller
and no fixture beside them: this row's service evidence is the SQLite leg
(`fixtures/profiles/service.json`), and a capture of the other two backends
belongs to a later row.

# Friends and mute-list oracle

Runs the pinned `FriendsService` with `FriendsServerPostHandler` on `POST /friends`, and
the pinned `MuteListService` with `MuteListServerPostHandler` on `POST /mutelist`, each on a
loopback `BaseHttpServer` over SQLite, MySQL and PostgreSQL. `cargo xtask friends
service-generate` writes [fixtures/friends](../../fixtures/friends/README.md) and `cargo xtask
mutelist service-generate` writes [fixtures/mutelist](../../fixtures/mutelist/README.md); the
matching `service-verify` commands compare against them.

One binary serves both suites, and the integer recording below:

```
FriendsOracle friends|mutelist service|service-mysql|service-postgres generate|verify <pin> <port> <fixture>
FriendsOracle parse-generate|parse-verify <fixture directory> --revision <pin>
```

The SQLite run starts from the committed schema fixture in `fixtures/db/sqlite` when
`FERROAN_FRIENDS_SQLITE_DIR` names it, so the Rust replay and the oracle read the same file;
otherwise it starts from an empty file and the pin's own migration builds the schema. MySQL and
PostgreSQL use `FERROAN_FRIENDS_ADO_MYSQL` and `FERROAN_FRIENDS_ADO_POSTGRES`. Those strings
are not printed, and an error message redacts anything after `password`.

## What a fixture holds

`pin`, `backend`, `suite`, `steps` and `rows`. A step is either

- `kind: "sql"`, a statement the fixture seeds or clears. The service cannot write these rows:
  a `Flags` that does not convert, an `Offered` of 1, a `MuteID` that is not a uuid. The first
  steps clear the ids this fixture owns, so a replay starts from the same table on a database
  another run left behind.
- `kind: "post"`, one request: `route`, `body`, `shard`, the `status`, `contentType` and the
  lowercase-hex `reply`, and for a step that recorded the table afterwards, `table`.

A step that omits `mutestamp` also records `unix`. The oracle samples `Util.UnixTimeSinceEpoch()`
before the request and reads the row's stamp back, and a step whose clock crossed a second
boundary during the run makes it fail and say so rather than record an observation nobody can
repeat. The number it writes is the fixed `1700000008` (`DefaultStamp`), because the measured one
differs between two runs a second apart and `service-verify` compares whole files; every snapshot
from that step on carries the same number, and a replay fixes its own clock to it.

The integer spellings are recorded too, because the handlers reach `Int32.TryParse`,
`UInt32.TryParse` and `Convert.ToInt32` from URL-decoded text and the pinned runtime's parsers
are narrower than `char.IsWhiteSpace`: only U+0009 through U+000D and U+0020 are whitespace at
either end, a NUL is accepted only at the end after that whitespace, and `UInt32.TryParse`
accepts a leading minus sign only on a zero value. The friends suite sends `MyFlags` as `%C2%A07`,
`7%00` and `%007`, and seeds a `Flags` with a leading non-breaking space before a `7`; the
mute-list suite sends `mutecrc=-0`, `mutecrc=0%00`, a non-breaking-space `mutetype` and a
NUL-terminated `mutetype`. A probe on .NET 10 — SDK 10.0.114, the version the pin's `global.json`
rolls forward to — confirmed each answer under the invariant and the en-US culture alike.

`rows` is the whole table after the last step. Every column is cast to text and aliased in the
statement, so both sides read strings. A PostgreSQL `char(16)` is padded in storage — a stored
`Flags` measures 16 bytes with `octet_length` — but the `::text` cast trims the blanks, so a
snapshot compares the value and not the column width. The pinned handlers read through ADO and
see the padding; that is why `FriendsService` converts every flag with `Convert.ToInt32`, which
trims (`FriendsService.cs` 54-55 and 76-77).

## Cases the three backends answer differently

The fixture keeps them apart rather than picking one:

- MySQL finds a Hypergrid `uuid;url;name` row with a prefix lookup; SQLite matches exactly and
  PostgreSQL refuses a principal that is not a uuid, so only MySQL answers it.
- MySQL escapes `%` and `_` in that prefix (TB47); the fixture stores both a percent and an
  underscore principal and asks for each prefix.
- `getfriends_string` skips a row whose principal is not a uuid or a Hypergrid id before it
  reads any column (TB46). The fixture stores a junk principal whose first 36 characters are no
  uuid, seeds its `Flags` to text that does not convert, and asks for it: the empty list answers
  on all three — SQLite and MySQL because the service skipped the row their lookup returned,
  PostgreSQL because its store answered no rows for a principal that is not a uuid. A port that
  reads the flags before the skip answers Failure on the first two.
- `Store` is `REPLACE` on SQLite and MySQL and an `UPDATE` then an `INSERT` on PostgreSQL, so
  storing over a seeded `Offered` resets it on two backends and keeps it on the third.
- MySQL's `Friends` primary key covers the first 36 characters of each column, and a Hypergrid
  principal shares those with the bare uuid it prefixes, so storing a Hypergrid friend of an
  agent who already has that friend as a bare uuid replaces that row (TB264). The other two key
  on the whole value and keep both.
- `Delete(string, string)` on PostgreSQL refuses a principal that is not a uuid and answers
  Failure; the other two run the statement and answer Success.
- The SQLite `MuteList` key is `AgentID` alone, so a second mute of one agent replaces the
  first; MySQL and PostgreSQL keep both.
- A mute row whose `MuteID` is not a uuid reads as the zero uuid on SQLite and PostgreSQL and
  makes the whole `get` for that agent answer Failure on MySQL (TB263). The fixture seeds one
  with a statement, because the handler refuses to store it.
- `MuteName` is `varchar(64)`, so a 65-character name is stored on SQLite and refused by MySQL
  and PostgreSQL.
- `Delete` of a mute that is not there answers Success on PostgreSQL and Failure elsewhere.

`cargo xtask friends service-verify` and `cargo xtask mutelist service-verify` check the bytes
and skip a backend whose ADO string is unset. The Rust replays are
[crates/ferroan-services/tests/friends_service.rs](../../crates/ferroan-services/tests/friends_service.rs)
and [mutelist_service.rs](../../crates/ferroan-services/tests/mutelist_service.rs).

## The `Int64` fold the regions store binds

`ParseProbe.cs` is a third suite, and it needs neither a database nor an HTTP server. It records
what the pinned PostgreSQL parameter builder answers for an integer cell of either width:
`PGSQLManager.CreateParameterValue(object, string)` at Pin10
`Source/OpenSim.Data.PGSQL/PGSQLManager.cs` 200-243, whose `bigint` branch 218-222 calls
`long.TryParse` of the cell's text and returns the parsed `Int64`, and whose `integer` branch
213-217 does the same with `int.TryParse` and an `Int32`, zero in both cases when the text does
not parse. Those are the values the regions store binds for its five `bigint` handle columns and
its eleven `integer` ones (TB281's fix, [D175](../../docs/DECISIONS.md)), so the recording is the
source of every expected value the Rust side holds for either.

```
cargo xtask friends parse-generate    # writes fixtures/friends/dotnet-parse.json
cargo xtask friends parse-verify      # re-runs the pin and compares the whole file
```

Both build this project against the pin the way the two service suites do, and both need the
reference root (`FERROAN_REF`, default `~/Git/reference`); neither needs a connection string, so
`parse-verify` runs wherever the pin checkout does, and the live CI workflow runs it. The fixture
names the revision, the two cultures, the ladder's signature and the two field types it was asked
about, and one case per spelling: the text, its code points, and what the branch's own parser and
the pin's ladder answered under the invariant and the en-US culture. The 29 `bigint` spellings
cover the shapes a handle column's text of the version 10 `regions` table carries - padded,
signed, past the range at both ends, grouped, decimal, hexadecimal, exponential, and interleaved
with the whitespace and NUL characters the runtime's integer parsers accept or refuse. The 20
`integer_cases` spellings carry the same shapes around values inside the `Int32` range, and the
range is the point: past it the two parsers answer the same zero, so an edge character wrapped
around an out-of-range value proves nothing about the strip.

Three things keep it from being a transcription:

- The probe reaches the pin's compiled method by reflection, because the ladder is `internal`, and
  the run fails when the method is missing or answers anything but the branch's own integer type -
  an `Int64` for `bigint`, an `Int32` for `integer`. A probe that fell back to calling
  `long.TryParse` itself would record Ferroan's assumption about the pin instead of the pin's
  answer, and one that asked the wrong branch would record an answer the store never binds.
- Each spelling is asked under both cultures and the run fails when the two disagree, because the
  port answers one value. `Culture.cs` 84 builds the pin's en-US with `useUserOverride: false`, so
  a user override is not a culture this store can run under.
- Every spelling is recorded twice, as text and as code points, and the file escapes every
  non-ASCII character, so it holds no invisible byte. The Rust reader rebuilds each spelling from
  its code points and compares, and holds the file to the revision `docs/REFERENCES.md` pins, to
  each block's own case count and to that branch's ladder type, so a stale, truncated or
  hand-edited file fails the tests that read it instead of passing quietly.

The Rust side is `recorded_bigint_folds` and `recorded_integer_folds` in
[crates/ferroan-services/src/dotnet.rs](../../crates/ferroan-services/src/dotnet.rs), both read
through one function that holds a block to its own key, its own case count and its own ladder
type. `int64_parse_takes_the_range_and_the_same_edges` there reads the first, and the bind fold in
[crates/ferroan-services/src/regions/pgsql_tests.rs](../../crates/ferroan-services/src/regions/pgsql_tests.rs)
reads both, so the spellings and the answers the store is checked against come from the pin and
not from a table. The runtime the probe ran on goes to the run log and not into the file, so a
patch-level difference does not rewrite it; a difference in an answer does, and `parse-verify`
then fails until the fixture is regenerated.

What the probe does not record is the rest of `dotnet.rs`'s edge table. `Convert.ToInt32` and
`UInt32.TryParse` are not branches of this ladder, and the Unicode spaces and controls that edge
test walks are still answers probed on the host's .NET 10 rather than read from a committed
fixture. The friends and mute-list suites record the handful of shapes their own handlers reach;
the rest is open work, and [docs/found/Q29b.md](../../docs/found/Q29b.md) names it.
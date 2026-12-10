# Friends and mute-list oracle

Runs the pinned `FriendsService` with `FriendsServerPostHandler` on `POST /friends`, and
the pinned `MuteListService` with `MuteListServerPostHandler` on `POST /mutelist`, each on a
loopback `BaseHttpServer` over SQLite, MySQL and PostgreSQL. `cargo xtask friends
service-generate` writes [fixtures/friends](../../fixtures/friends/README.md) and `cargo xtask
mutelist service-generate` writes [fixtures/mutelist](../../fixtures/mutelist/README.md); the
matching `service-verify` commands compare against them.

One binary serves both suites:

```
FriendsOracle friends|mutelist service|service-mysql|service-postgres generate|verify <pin> <port> <fixture>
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
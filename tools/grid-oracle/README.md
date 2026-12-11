# Grid regions oracle

Drives the pinned regions plugins, `OpenSim.Data.Null.NullRegionData`,
`OpenSim.Data.MySQL.MySqlRegionData` and `OpenSim.Data.PGSQL.PGSQLRegionData`,
at the Pin10 revision in [docs/REFERENCES.md](../../docs/REFERENCES.md). Build
output goes under `.scratch/grid-oracle/artifacts`, never into the checkout.

## Null

`cargo xtask grid generate` writes `fixtures/grid/null.json`.
`cargo xtask grid verify` repeats the calls and compares the complete file byte
for byte.

The oracle builds three instances of the pinned provider in one process: a
`"!static"` instance first, then two default ones. The order is the point. The
first call is a flag list on the `"!static"` instance while no process
`Instance` exists, which the pin answers with a `NullReferenceException`
because `NullRegionData.cs` 286–289 tests `Instance != this` with no
`m_useStaticInstance` guard. Every later call records the inputs and results of
the operations the regions store serves: a store and the row it was given, a
read by id under a second scope, a read of a row the caller changed after
storing it, a 200-character name, the position and box searches, the eight name
patterns that tell an escaped percent from a wildcard, `GetSpecific`, the five
flag lists, a delete that misses and one that hits, the slot a removal frees
for the next insert, and the flag lists over malformed cells, which carry the
pin's exception names for every shape the port folds — `KeyNotFoundException`,
`FormatException` and two `OverflowException`s, each throwing row deleted before
the next is stored — beside the pin's list answers for the padded, negative and
null cells (D161).

`three_null_providers_match_the_pin10_sequence` in
`crates/ferroan-services/tests/regions_null.rs` replays those calls through the
`RegionStore` trait. It is a separate test binary because the provider keeps a
process-wide instance and the recording depends on the order the instances are
built in.

## MySQL

`cargo xtask grid cross mysql` runs the pinned MySQL plugin and the Rust
provider against one disposable MySQL 8.4 database, in the default `regions`
realm and in a second realm named by the Rust side and copied from the first.
Set `FERROAN_REGIONS_ADO_MYSQL` and `FERROAN_MYSQL_URL` to that database; both
default to the containers `cargo xtask schema servers` uses, and a value already
in the environment wins, so a machine whose canonical port belongs to another
run can point this one somewhere else. The account needs permission to run the
`GridStore` migration on an empty database. Credentials stay in the environment
and are not printed.

The command may be repeated. The Rust side clears the rows of `regions` before
the plugin seeds it, and drops and recopies the second realm, so a leftover row
cannot make a name search answer twice. The schema is left alone: the plugin's
constructor rebuilds `regions` only when its `GridStore` version row is absent.

The plugin writes and the Rust provider reads: a full row whose omitted cells
read back as null, a 200-character name cut to 128, a re-store of an unchanged
row and one under a new name that the update never writes, a row whose field
list is empty, a row without `regionHandle` and `Token`,
a row under another scope, a delete that hits and one that misses, the escaped
`LIKE` patterns, `GetSpecific`, both position searches and the range search
that only the `MaximumRegionSize` widening can answer, and the five flag lists.
The Rust provider then writes two rows and four rows behind its back, and the
plugin reads them, deletes one, and the Rust provider confirms both. The row the
Rust provider wrote under a scope is read back under that scope, under the zero
scope which reads no `ScopeID` clause, and under a second non-zero scope, which
answers nothing on both sides. One row has
no position at all, and both sides refuse it: the plugin throws
`InvalidCastException` out of `RunCommand` and Ferroan answers
`RegionStoreError::Row` (TB271). Three rows have a `uuid` cell that is not a
hyphenated id: `RunCommand` reads the cell through `DBGuid.FromDB`, so the
garbage cell answers the zero UUID on both sides and stays in the flag list and
the name search, a 32-hex compact id in upper case answers its real id because
`UUID.TryParse` accepts it, and the same compact id behind a tab answers the
zero UUID because only ASCII spaces pad.

`mysql_regions_lookup_bound_refuses_the_extra_row` needs no plugin. It writes a
private copy of the migrated schema, past `regions.results`, and checks the
refusal, so it runs in either order with the cross-read and never touches its
table.

## PostgreSQL

`cargo xtask grid cross postgres` runs the pinned PostgreSQL plugin and the Rust
provider against one disposable PostgreSQL 16 database, in the default
`regions` realm and in a second realm the Rust side names and copies from the
first with `LIKE regions INCLUDING ALL`, in lower case because PostgreSQL folds
an unquoted identifier. After the cross-read the same command runs the two
database-bound tests that read the migrated table and nothing the plugin wrote,
so they start after it has migrated it. Set `FERROAN_REGIONS_ADO_POSTGRES` and
`FERROAN_POSTGRES_URL` to that database; both default to the containers
`cargo xtask schema servers` uses, and a value already in the environment wins,
so a machine whose canonical port belongs to another run can point this one
somewhere else. The account needs permission to run the `GridStore` migration
on an empty database. Credentials stay in the environment and are not printed.

The command may be repeated: the Rust side truncates `regions` before the plugin seeds it —
`TRUNCATE`, not `DELETE`, because the unordered reads answer in heap order and a `DELETE`
leaves dead rows a later insert can slot into — and drops and recopies the second realm, so
a leftover row cannot make a name search answer twice. The schema is left alone.

The plugin writes and the Rust provider reads. The first store holds a `bigint`
column as a text cell: the pin's parameter pairs a `Varchar` type with an
`Int64` value and Npgsql refuses to write it, `Store` swallows the exception
and answers true with nothing written (TB281); the boxed `ulong` the
registration path produces does write, and reads back as text. Omitted cells
read back as the empty string where MySQL answers null: `regionRecvKey`, the
texture uuids, and a `regionHandle` that was never written. A 200-character
name is not cut: the insert fails against the `varchar(128)` column, the
swallow answers true, the row is absent and the caller's name stays whole
(TB282), where MySQL cuts it to 128; exactly 128 characters fit. An empty
field list answers true where MySQL answers false (TB269): the insert text
leaves an empty identifier and a trailing `,:`. A row with only `serverIP`
stores, because the version 10 schema gives `Token` and `flags` column
defaults where version 11 has `NOT NULL` without one. A name comparison folds
with `lower()` on both sides and the statement carries no `ESCAPE` clause, so
PostgreSQL's own default backslash escape applies and `Util.EscapeForLike`
output behaves as it does under MySQL's `escape x'5C'`. The rest matches the
MySQL cross-read: `GetSpecific`, both position searches (the widened one
answers only through the `MaximumRegionSize` widening), the range search, the
five flag lists, and a delete that hits and one that misses. The lists carry no
`ORDER BY`, so both sides read them in the server's heap order, which the
`TRUNCATE` the Rust side runs before the seed makes the insertion order.

The Rust provider then writes rows of its own: `Rust One` and a 128-character
name, a 129-character name and an evil-named field that both answer true with
nothing written (TB282), a row under a scope that is re-stored under another, a
row whose caller map still carries the nine reserved keys, a coercion row, and
a fresh row whose map holds the `bigint` handle as text. That last row is the
fix round's Rust-writes, C#-reads handle check: the store binds the cell as the
`Int64` the parse answers and writes it, where the pin's own store of the same
string shape is refused (TB281), and the pinned plugin reads the handle back
equal to the one written through the boxed-`ulong` registration shape (D175).
Two rows are written behind its back with raw SQL. The plugin reads them all,
throws `InvalidCastException` out of `RunCommand` for the row with no position
while Ferroan answers `RegionStoreError::Row` (TB271), reads the `NULL`
`ScopeID` row as the nil UUID on both sides — a typed `uuid` column leaves no
room for a garbage cell, where MySQL's `char(36)` throws `FormatException` —
deletes the 128-character row, and the Rust provider confirms both. The
re-store under another scope matches nothing in the update, collides with the
primary key on `uuid` and answers true with the row unchanged, on both sides
(TB282). The plugin seeds one coercion row and the Rust provider writes one:
the typed parameters from `INFORMATION_SCHEMA` fold an unparseable integer
cell to zero, parse a padded integer, bind a compact upper-case uuid as the
hyphenated id, bind an unparseable uuid as the nil UUID, and keep a text cell's
spaces, and both sides read the same cells back.

Eight threads race the first reads of a fresh plugin instance, and every row
they get back holds the whole 33-cell field map: the pin fills its column list
and then publishes it whole (TB8), and Ferroan reads a fixed list with no
publication step to get wrong.

`postgres_regions_lookup_bound_refuses_the_extra_row` needs no plugin. It
writes a private copy of the migrated schema, past `regions.results`, and
checks the refusal, so it runs in either order with the cross-read and never
touches its table.
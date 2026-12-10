# Grid regions oracle

Drives the two pinned regions plugins, `OpenSim.Data.Null.NullRegionData` and
`OpenSim.Data.MySQL.MySqlRegionData`, at the Pin10 revision in
[docs/REFERENCES.md](../../docs/REFERENCES.md). Build output goes under
`.scratch/grid-oracle/artifacts`, never into the checkout.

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
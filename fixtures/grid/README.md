# Grid regions fixtures

`null.json` is the recorded sequence of the pinned
`OpenSim.Data.Null.NullRegionData` provider at
[Pin10](../../docs/REFERENCES.md) `7dbaf74dd6d4c520d31875b7e37a31fade29323a`.
`cargo xtask grid generate` writes it and `cargo xtask grid verify` compares a
repeat run byte for byte. Every step carries its arguments and its result, so a
provider that answered a different value, or threw where the pin threw, cannot
match the file.

Three instances are recorded in one process: a `"!static"` instance built first,
then two default ones. The first step is a flag list on the `"!static"` instance
while no process `Instance` exists, which the pin answers with a
`NullReferenceException` because `NullRegionData.cs` 286–289 has no
`m_useStaticInstance` guard. The rest cover a store and the row it was given, a
read under a second scope, a read of a row the caller changed after storing it,
a 200-character name that is not truncated, the position and box searches, eight
name patterns, `GetSpecific`, the five flag lists, a delete that misses and one
that hits, the slot a removal frees for the next insert, and the flag lists
over malformed cells, which carry the pin's own exception names — `KeyNotFoundException`
over a row with no `flags` cell, `FormatException` over a cell that is not an integer, and
`OverflowException` over each cell outside `Int32`, every throwing row deleted before the
next is stored — beside the pin's list answers for the padded, negative and null cells,
which the replay compares whole. The replay checks each pinned exception before returning
Ferroan's own lists (D161, TB268).

`three_null_providers_match_the_pin10_sequence` in
`crates/ferroan-services/tests/regions_null.rs` replays the file. The MySQL
cross-read has no fixture: `cargo xtask grid cross mysql` runs the pinned plugin
and the Rust provider against one database and compares them in both directions.

`service.json` and `service-mysql.json` are the recorded `POST /grid` replies of
the pinned `GridService` and `GridServerPostHandler` on a loopback server over
the Null provider and over MySQL, at the same pin. `cargo xtask grid
service-generate` writes them and `cargo xtask grid service-verify` compares a
repeat run byte for byte, then replays both through the Rust handler: the seed
rows through the store the service holds, the POST bodies through its router,
and the status, the content type and the reply bytes against the recording. The
fixture carries the realm and the behavior keys the run used, so the replay
builds the same settings the pin ran with. Where the two providers disagree — a
malformed flags cell the Null provider keeps and MySQL refuses, a row without an
endpoint, a scoped read, and a take of a zero-scope row under another scope,
which Null refuses and MySQL registers because its overlap search carries the
`ScopeID` clause while the Null provider never reads the scope — each file
records its own provider's answer, so a port that answers one provider's shape
fails the other file. Every registration carries the zero scope, the scope the
seed rows are stored under, so the reservation, authenticate, `NoMove` and
`LockedOut` refusals are recorded on both; the one non-zero-scope registration
is the disagreement above.
`null_grid_service_matches_the_pin` and `mysql_grid_service_matches_the_pin` in
`crates/ferroan-services/tests/grid_service.rs` are the replay.
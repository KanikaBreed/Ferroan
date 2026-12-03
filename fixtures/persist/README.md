# Persist fixture

`snapshot.json` is the Pin9 `LoadObjects` and `LoadLandObjects` snapshot of one seeded linkset and the default parcel. `digest.txt` is the SHA-256 of that file, including its trailing newline. `revision.txt` is the Tranquillity pin that produced it.

`seeded.db` is that linkset as Pin9 `StoreObject` wrote it. `edited-columns.txt` is `quote()` of every column of `prims`, `primshapes`, `primitems`, `land` and `landaccesslist` after Pin9 loads that file, sets the root name to `edited root`, and assigns every part's `PseudoCRC` to the low 32 bits of one shared UTC tick count, then stores the group and its task inventory. A REAL whose `%!.15g` text does not read back exactly is written as its shortest exact digits in `quote()`'s `d.ddde-XX` form instead of SQLite's `%!.20e` fallback, whose digits differ between x86 Linux and macOS or Windows. A Ferroan save of the same edit matches that text. That shared stamp is the `edit` comparison. A live backup samples the clock inside each part copy and leaves the live stored revision unchanged.

The linkset is a parent and a child. The child's task inventory holds a notecard named `child-note`. The parcel is the 256 m whole-region parcel: 512 bytes of `0xFF`, area 65536, local id 1, and no access row. A removed group is absent from a second snapshot and the parcel remains. That second snapshot is checked by `cargo xtask persist verify` and is not stored here.

`cargo test -p xtask --bin xtask the_persist_fixture_matches_pin9` checks the digest. `cargo xtask persist verify` compares these files with a fresh Pin9 run and does not replace them. `cargo xtask persist generate` writes them. The build uses `.scratch/oracle-sources` and `.scratch/persist-oracle/artifacts`.

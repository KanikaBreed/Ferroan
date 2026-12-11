# OAR save fixtures

`save.json` is one Pin10 `save oar` observation in three parts, recorded by [the save oracle](../../tools/oar-save-oracle/README.md) at `7dbaf74dd6d4c520d31875b7e37a31fade29323a`.

`saves` holds seven console lines. Each was run through `ArchiverModule.HandleSaveOarConsoleCommand` against one in-process scene and each names the archive it wrote, the console text it produced, what it threw if anything, and the members that archive holds in order with their tar type flag. The first six cases cover the default name, `--noassets`, an explicit path, `-profile`, `--publish` with `--perm=full` and `--all`; the seventh runs after one prim has been added to the scene, so its archive carries the `objects/` member the other six cannot. The `archive.xml` member carries the control file the writer put in the archive, with `<datetime>` replaced by the fixture's `stamp`.

`controls` holds six `CreateControlFile` texts: a single region, the same without assets, three regions with a hole in a row and a row missing, one region, no regions at all, and two regions of different sizes at neighbouring cells. Each also names the subdirectory `CalcSceneLocations` gave every scene it was given.

`names` holds nine member names the pinned `ArchiveConstants` built: seven object filenames and paths over fixed ids, names and positions, and two `landdata/` paths. The six fractional positions are all ties `MathF.Round` resolves to even, one of them to a negative zero that keeps its sign; `-5` is negative, and `1000` and `12345` are past the three digits the `#000` field asks for without truncating them. The names carry a double space, a character past ASCII and the empty name.

No member body is recorded and no compressed byte is: the bodies belong to P5.64, P5.65 and P5.66, and Ferroan's gzip container is `flate2`'s. `crates/ferroan-scene/src/oar/save.rs` reads this file and compares `member_plan`, the member names the tar writer emits, `create_control_file` and the three naming functions against it. Expected ids and paths are the record's, not values typed into the test.

`cargo xtask oar-save generate` rewrites this directory and `cargo xtask oar-save verify` requires the committed bytes. The commands do not start a region. Ordinary tests do not start the oracle.
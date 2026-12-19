// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Repository tasks, run as `cargo xtask <task>`.
//!
//! `check` verifies that every Markdown link to a local file resolves and that
//! every limit id is listed in `docs/limits/` (one file per id, D-Q790) and
//! named from a call site, then runs formatting, clippy (warnings denied) and
//! the workspace tests.
//! It refuses a copyleft SPDX header and a copyleft-only locked dependency
//! (D162). With `--docs-only` it stops after the Markdown, limit-id,
//! login-gate, personal-path and licence-header checks.
//!
//! `docs <list>` prints the combined view of one of the one-file-per-entry
//! folders (D-Q790) for reading: `limits`, `notices`, `decisions`, `bugs`
//! and `testing`. Nothing is written: no generated index is committed.
//!
//! `frame-split measure <rev> --since <date>` re-runs the Q795 measurement
//! behind `docs/found/Q795.md`: for every commit in the window that touched
//! one of the two hot files, every changed line of every hunk is attributed
//! to the innermost item that encloses it, and a hunk counts once per item
//! it touches. `frame-split verify-move <commit>` and `frame-split
//! verify-sort <commit>` re-prove Q795a's move is byte-faithful and its sort
//! a permutation of the two central lists, every entry hashed before and
//! after. Each is pinned to the one commit it proves —
//! `83becf414210cffdb4c595c7585e70114d731774` for the move,
//! `8c579463738415842f7831e7780cc3694b109c4d` for the sort — and refuses
//! any other, because the run bounds and entry counts the checks hold a
//! commit to are those commits' own images. None of them is part of
//! `cargo xtask check`.
//!
//! `oracle` builds and runs the C# reference oracle: `build`, `generate` and
//! `verify`. The Linux live workflow runs `verify` against pinned references.
//!
//! `schema` builds the C# schema oracle and generates or verifies the SQLite
//! fixtures. The Linux live workflow runs `verify` with the .NET SDK and
//! reference checkouts.
//!
//! `config` builds the C# config oracle and generates or verifies the resolved
//! INI fixtures. The Linux live workflow runs `verify` with the .NET SDK and
//! reference checkouts.
//!
//! `http` builds the C# ServerUtils oracle and generates or verifies the
//! query-string and Robust XML fixtures. `http status-verify` runs the pinned
//! Grid, Presence and GridUser connectors against the status fixtures. Both
//! need the .NET SDK and the reference checkouts. The Linux live workflow
//! runs `verify` and `status-verify`.
//!
//! `login generate` and `login verify` run the pinned XML-RPC login handler
//! and reply serializer over `fixtures/login`. Neither starts a server.
//! `login flow generate` and `login flow verify` construct the pinned
//! `LLLoginService` itself from a `[LoginService]` shaped config with recorder
//! stub services and record what its constructor read, what its admission
//! answered and in what order it called its services, and what its exception
//! path does, into `fixtures/login/flow`. The god-kill and the welcome
//! download land on a loopback listener the tool runs, so neither starts a
//! server or a region.
//!
//! `xmlrpc generate` and `xmlrpc verify` run the pinned `XMLRPCModule` over
//! `fixtures/xmlrpc`: the inbound `llRemoteData` replies, the channel map and
//! the outbound request bodies it sends to a loopback listener. Neither starts
//! a region or a Robust server.
//!
//! `throttle generate` and `throttle verify` read the pinned category token
//! buckets and compare `fixtures/throttle/rates.json`. They also record the
//! child-agent distance scale in `fixtures/throttle/child.json`. Neither
//! starts a region.
//!
//! `viewer-bakes generate` and `viewer-bakes verify` read the pinned wearables
//! packet, cached-texture reply, bake-upload LLSD and baked-texture cache
//! check, and compare `fixtures/viewer-bakes/cases.json`. Neither starts a region.
//!
//! `wind generate` and `wind verify` read the pinned wind layer bytes, volume
//! store, console text, finite-float reader, Nini getter verdicts and bundled
//! wind plugin, and compare `fixtures/wind/round.json`. Neither starts a region.
//!
//! `jolt substeps` and `jolt substeps-verify` run the pinned
//! `SubstepAccumulator` and compare `fixtures/jolt/substeps.json`. `jolt
//! config` and `jolt config-verify` run the pinned `JoltConfig.FromConfig`
//! and compare `fixtures/jolt-config`. `jolt file` and `jolt file-verify`
//! run the pinned `JoltScene.NoteDilationSample` and `JoltCharacter`, and
//! compare `fixtures/jolt-file`. `jolt record` and `jolt record-verify` run the
//! pinned harness in-process for the stock `drop` and compare
//! `fixtures/jolt-record`. That command loads the stock native. `jolt
//! generate` and `jolt verify` run the same recorder with physics rate 45
//! and compare `fixtures/jolt-matched`. Ordinary `cargo xtask check` does
//! not run that pair. None of them starts a region.
//!
//! `presence generate` and `presence verify` record and compare the pinned Null
//! provider's calls and results in `fixtures/presence/null.json`.
//! `presence cross mysql` cross-reads a disposable MySQL Presence v4 store.
//! `presence cross postgres` cross-reads the PostgreSQL v4 store with Pin8.
//! `session-zone` checks MySQL and PostgreSQL session zones against Pin8 on
//! throwaway servers.
//!
//! `inventory cross sqlite` has the pinned `SQLiteXInventoryData` and the Rust
//! inventory store read each other's `inventoryfolders` and `inventoryitems`
//! rows on one SQLite file, in both directions. `inventory cross mysql` does
//! the same against the shared MySQL server with the pinned
//! `MySQLXInventoryData`, and its filter also runs the row bound's refusal
//! test, so the running-total refusal has an automated leg on that backend.
//! No HTTP and no live harness.
//!
//! `oar generate` builds the OAR oracle and writes the control-file fixture.
//! `oar verify` rebuilds it and compares that fixture. Neither starts a region.
//!
//! `regionstore generate` builds the region-store oracle and writes the SQLite
//! object fixture. `regionstore settings` writes the region-settings fixture.
//! `regionstore serialize` writes XML2 and original XML for that object fixture.
//! `regionstore read` reads that XML back through the pin and writes the fields.
//! `regionstore verify` reloads the object fixture. `regionstore unreadable-root`
//! writes the pin's load of that fixture with an unreadable root. `regionstore scales` writes
//! the admitted-scale fixture, and `regionstore scales-verify` checks it.
//! `regionstore inertia` writes the group-inertia fixture (the set, the stored
//! cell text and the computed get of actor-less groups),
//! `regionstore inertia-verify` checks it, and
//! `regionstore rotation-crosscheck` re-runs the 5000-rotation comparison of
//! the pin's `Vector3 * Quaternion` operator against the matrix-form
//! transcription `crates/ferroan-scene/src/obb.rs` ports.
//! `regionstore environment-cell` writes the environment cell fixture, five
//! cases sharing one file: the fixed environment, the missing-frames cell
//! whose geometry rows carry the `FindSkies` arm the pin's branch structure
//! took, the WindLight array, the generic cell whose every sky frame carries
//! four non-zero rotation components so its recorded directions tell a
//! pairwise `Quaternion.Normalize` sum from a left-to-right one, and the
//! orphan-water cell no serializer can write, recorded as the array shape
//! and every serializer's refusal. Each observation case carries the stored
//! text and its round trip, the five tracks as the cell holds them and as
//! `ToOSD` writes them, `FindTrack` at four altitudes, and `FindSkies` with
//! the four `getPositions` forms at four day fractions and the sun and moon
//! direction and rotation at each; a top-level `slerp` section carries ten
//! vectors OpenMetaverse's `Quaternion.Slerp` answered.
//! `regionstore environment-cell-verify` checks the file.
//! `crates/ferroan-scene/src/viewer_environment.rs` reads the same fixture,
//! so `cargo xtask check` compares the port against it without the .NET SDK;
//! the verify task is the one that re-runs the pin.
//! `regionstore reopen` runs the Q717 region-settings reopen proofs: the
//! viewer-write and the pin-written-row sequences in `ferroan-region`, judged
//! by the pin's own store reader and writer and the region-write fixture's
//! `flags` lines.
//! `regionstore cross` reloads SQLite and throwaway MySQL and PostgreSQL
//! containers, then removes the containers. None of them starts a server or
//! the live harness.
//!
//! `estate cross` has Pin8 store one estate on SQLite and on throwaway MySQL
//! and PostgreSQL containers, Ferroan read it, Ferroan write a decoy, Pin8
//! read that decoy, Ferroan write the settings and lists and link the region,
//! and Pin8 read that store. The MySQL and PostgreSQL phases are the evidence
//! for those two backends. The command removes the containers. It does not
//! start a server or the live harness.
//!
//! `raw32 verify` rebuilds the RAW32 oracle at the pin and diffs
//! `fixtures/oar-raw32`. It starts the in-process scene that oracle uses and
//! does not start the live harness.
//!
//! `yengine-tokens verify` rebuilds the YEngine token oracle at the pin once
//! and diffs `fixtures/yengine-tokens` and `fixtures/yengine-slots`. The slot
//! digest is the global name, type and index. It does not start the live
//! harness and it is not part of `cargo xtask check`.
//!
//! `yengine-values generate` rebuilds the MigrateOut value oracle at the pin
//! and writes `fixtures/yengine-values`. `yengine-values verify` diffs that
//! fixture. `yengine-values write-check` hands the bytes `ferroan-scripting`'
//! writer produces to the pin's `RecvArrays` and compares the text the pin
//! prints with the fixture. None of them starts the live harness, and none is
//! part of `cargo xtask check`.
//!
//! `slua-conformance` builds the pinned `slua` tree's own CMake target
//! `Luau.Conformance`, which ships `tests/SLConformance.test.cpp`, and runs
//! that doctest as the tree ships it: a sorted per-file manifest fingerprint
//! of the whole tree is checked against the pin before the build (D151), the
//! full run must pass, and the VM-only cases the P4.28b row names are each
//! listed and pass on their own. The sources come from
//! `FERROAN_SLUA_ARCHIVE`, a clean `$FERROAN_REF/slua` checkout or the GitHub
//! archive of the pin (D151), and the build stays out of source under
//! `.scratch/slua-conformance`. The same unchanged sources are also built and
//! run once under the engine's linked error mode — `LUAU_EXTERN_C=ON`, or the
//! MSVC option set on a Windows MSVC host, the distinction
//! `crates/ferroan-scripting/build.rs` makes — and that result is reported
//! next to the tree-default verdict. The unchanged doctest fails there — it
//! tests the exception-mode behaviour the tree ships with — and the three
//! cases it fails are the ones D-Q293 accepts as upstream failures of the
//! pinned engine: the report names each one it finds beside that decision
//! file, names any case the decision does not accept, and names any accepted
//! case the run did not report. A linked failure outside that set fails this
//! command, because the row tests the build P4.1b links; the tree-default
//! verdict, the doctest as the tree ships it, is still the row's subject, and
//! a linked build this host could not produce is reported as absent
//! evidence rather than as a failure, and a run that could not be reported
//! at all fails it too. Source acquisition, the source walk,
//! extraction and each run's captured output are bounded (`slua.*` ids in
//! LIMITS.md). It is not part of `cargo xtask check`.
//!
//! `yengine-globals generate` rebuilds the snapshot globals oracle at the pin
//! and writes `fixtures/yengine-globals`. `yengine-globals verify` diffs that
//! fixture. Neither starts the live harness, and neither is part of
//! `cargo xtask check`.
//!
//! `script-engine generate` rebuilds the `ResolveScriptEngine` routing oracle
//! at the pin and writes `fixtures/script-engine`. `script-engine verify`
//! diffs that fixture. It compiles the pinned `ScriptCompileTarget.cs` flag
//! decode and mirrors `Scene.ResolveScriptEngine`. Neither starts a region, and
//! neither is part of `cargo xtask check`.
//!
//! `load-oar-options generate` and `verify` rebuild the console parser oracle
//! and diff `fixtures/load-oar-options`. The scene is in-process. The command
//! does not start the live harness.
//!
//! `oar-save generate` and `verify` rebuild the save-side oracle and diff
//! `fixtures/oar-save`. It calls `ArchiverModule.HandleSaveOarConsoleCommand`
//! on an in-process scene, reads the archive it wrote back with the pinned
//! `TarArchiveReader`, and records `ArchiveWriteRequest.CreateControlFile` and
//! the `ArchiveConstants` member names. `verify` then runs the gated D180
//! load proof: the scene test writes the tall terrain archive through
//! `save_oar` and the oracle reads the member back with the pin's
//! `RAW32.LoadStream`. The command does not start the live harness.
//!
//! `iar generate` and `verify` rebuild the IAR load oracle and diff
//! `fixtures/iar`: the pinned `InventoryArchiverModule`'s `load iar` over
//! synthetic archives, with the console command and the read request each
//! observed. The scene is in-process; the command does not start the live
//! harness.
//!
//! `iar-save generate` and `verify` rebuild the IAR save oracle and diff
//! `fixtures/iar-save`: the same module's `save iar` over a seeded inventory
//! tree, recording the archive it wrote member by member, the log lines, the
//! saved event, and the tree the pin places when it loads that archive back.
//! The scene is in-process; the command does not start the live harness.
//!
//! `iar-save crosscheck` is the other direction of the same row's clause: the
//! port saves every case of `fixtures/iar-save` that saved an archive, the
//! pinned `load iar` loads each of those files, and the tree the pin places is
//! compared with the round trip the fixture recorded. It needs a .NET SDK and a
//! task-owned clone of the pin, and is not part of `cargo xtask check`.
//!
//! `terrain-member generate` and `verify` rebuild the terrain-member oracle
//! at the pin. It calls `RAW32.LoadStream` on a generated 75,759,615-byte
//! buffer and records the channel edge. It does not write that buffer and
//! does not start the live harness.
//!
//! `maptile generate` and `verify` rebuild the map tile oracle at the pin
//! (P5.57, Q672). It builds a real `Scene`, sets the heightmap and the region
//! settings, stores the case's terrain textures through the scene's asset
//! service and calls `MapImageModule.CreateMapTile`, then records the SHA-256
//! of the pre-encode bitmap in logical RGBA order and of the heightmap it was
//! drawn from. `fixtures/maptile/textures.txt` is an input in both modes. It
//! does not start the live harness.
//!
//! `terrain-image generate` and `verify` rebuild the terrain image oracle at
//! the pin (P5.18n, Q730; P5.18m, Q729). It calls the pinned `TIFF`, `JPEG`,
//! `BMP`, `PNG`, `GIF` and `GenericSystemDrawing` loaders over a known
//! heightmap, a real TIFF body, a real GIF body, a 4x1 translucent body and a
//! 16x16 body whose alpha sweeps 0 to 255, probes which `SKEncodedImageFormat`
//! values the pin's Skia can encode, and drives `TerrainModule.LoadFromStream`
//! / `SaveToStream` over the same, recording what each answered: the bytes a
//! save wrote and the pixels those bytes decode to, the channel a load
//! returned, every pixel `GetPixel` answered for the alpha body, and the
//! exception a refusal threw. The six files under `fixtures/terrain-image/`
//! that are inputs are committed and read in both modes, so a fixture cannot
//! be regenerated against bytes the run invented. The clone it builds against
//! has to carry history far enough back for Nerdbank.GitVersioning, which
//! `tools/terrain-image-oracle/README.md` says how to arrange. It does not
//! start the live harness.
//!
//! `terrain-image write-bmp` is not the oracle: it is the standalone writer
//! for `fixtures/terrain-image/bmp-ferroan-save.bmp`, the BMP body the Q729
//! row's load and read-back are measured on. The first-pass review found the
//! committed body to be `save_terrain_bmp`'s own output, so the test holding
//! the function to it could only detect change; the writer in
//! `xtask/src/terrain_image_bmp.rs` shares no code with the function or the
//! `image` crate and rebuilds the body from the recording's ladder values and
//! the pin's grayscale rule, so the byte comparison has an independent
//! reference. It checks the committed body by default and rewrites it only
//! under `--write`; its own tests run inside `cargo test --workspace`.
//!
//! `terrain-terragen generate` and `verify` rebuild the terrain Terragen
//! oracle at the pin (P5.18p, Q732). It calls the pinned `Terragen` loader
//! over eleven hand-built `.ter` bodies and over the bytes the pin's own saver
//! wrote, and `TerrainModule.LoadFromStream` / `SaveToStream` over the same,
//! and records what each answered: the channel a load returned and its
//! digest and cells, the exact bytes a save wrote, the shorts the tie map's
//! half-integer elevations landed on, and the exception every refusal threw.
//! The eleven bodies under `fixtures/terrain-terragen/` that are inputs are
//! committed and read in both modes, so a fixture cannot be regenerated
//! against bytes the run invented. It does not start the live harness.
//!
//! `sculpt-j2k generate` and `verify` run the Q140 sculpt JPEG 2000 compare
//! (P3.10b). It builds `tools/sculpt-j2k-oracle`, which cold-decodes with the
//! pin's CoreJ2K through the `Meshmerizer.cs` 669-684 path, decodes the same
//! bytes here with `pnj2k`, and compares the two full RGB planes sample for
//! sample against the criterion the P3.10b row itself states: the decoded
//! samples must match, and a difference blocks the row. No tolerance is applied.
//! A stream that differs on any sample is recorded as divergent with its signed
//! counts and its measured maximum, which is the blocking evidence, and the
//! summary's last line says `blocked` rather than grading it. The three preset
//! codestreams are the oracle's encode of the repository's standard 64x64
//! sculpt pattern; the other set is the pin's 51 stock `TexturesAssetSet`
//! textures, read from the checkout and never copied. It writes or checks
//! `fixtures/sculpt-j2k/`. It needs the .NET SDK and the pinned checkout, so it
//! is not part of `cargo xtask check`, whose job has neither; no CI job runs it
//! either, and not for want of either, since the live runner installs the SDK,
//! checks out the pinned references and exports `FERROAN_REF`, and `asset` below
//! builds a C# oracle over the same checkouts and the live workflow runs its
//! `verify`. No step names this command, and the module's unit tests over the
//! comparison's logic are the only part of it any gate runs.
//!
//! `llraw generate` and `verify` rebuild the LLRAW oracle at the pin
//! (P5.18o, Q731). It calls the pinned `LLRAW.LoadStream` and `SaveStream`
//! over the committed bodies and maps, `TerrainModule.LoadFromStream` and
//! `SaveToStream` over a real scene, and reads the pin's own lookup table back
//! through reflection: the arrangement `Array.Sort` leaves it in, and the index
//! every outcome class of the save's binary search picks. The four files under
//! `fixtures/llraw/` that are inputs are committed and read in both modes, so
//! a fixture cannot be regenerated against bytes the run invented. The clone
//! it builds against has to carry history far enough back for
//! Nerdbank.GitVersioning, which `tools/llraw-oracle/README.md` says how to
//! arrange. It does not start the live harness.
//!
//! `asset` builds the C# asset oracle and generates or verifies `AssetBase`
//! XML fixtures. It needs the .NET SDK and the reference checkouts. The Linux
//! live workflow runs `verify`. `asset xasset-cross` runs the XAsset plugins
//! against the local schema-server containers. `asset fsassets-cross` runs the
//! FSAssets plugins the same way. `asset fsassets-files` compares FSAssets
//! paths and decompressed bytes. `griduser cross` runs the GridUser plugins
//! the same way. `griduser service` runs one `POST /griduser` sequence on a
//! new SQLite file. `avatar cross` runs the avatar plugins the same way.
//! `profiles cross sqlite` runs the profiles store against the pinned SQLite
//! plugin, reading both directions over the six `UserProfiles` tables.
//! `profiles cross mysql` does the same against the shared MySQL server with
//! the pinned `MySQLUserProfilesData`, and its filter also runs the list
//! bounds' refusal test. `profiles cross postgres` runs the same pair against
//! the pinned PGSQL plugin on the local schema-server container. `profiles
//! service-verify` re-records the 61-step `POST /` capture from the pin,
//! replays it through the Rust service, and compares it with the committed
//! fixture with the wall-clock stamps normalised. `profiles trust-verify` does
//! the same for `fixtures/profiles/trust.json`, the seventeen observations the
//! 61-step capture carries none of: the five caller-state ones — the pin's
//! answer with an empty JSON-RPC handler table and with the connector a
//! section that is not enabled builds, and the three bodies that carry the two
//! caller keys the dispatch places themselves — the six strict-constructor
//! refusals, the five `new UUID(request["<key>"].AsString())` sites with their
//! key absent and one with a key whose text is not a UUID, and the six
//! non-map `params` bodies whose `InvalidCastException` the server's catch
//! wraps in the whole `-32604` envelope. `groups
//! cross sqlite` reads both directions over the eight `os_groups_Store`
//! tables on SQLite, `groups cross mysql` does the same over version 5 on a
//! throwaway MySQL container of its own — loaded from
//! `fixtures/db/mysql/schema.sql` through the container's own client — and
//! `groups cross postgres` over the version 6 schema on a database the
//! operator loads from the same fixture. The MySQL and PostgreSQL entries run
//! the Q33f replay of the 221 recorded exchanges through the connector their
//! engine's stores build, after the cross-read has passed. None of these
//! starts a server or the live harness.
//!
//! `groups service-generate` and `groups service-verify` run the pinned
//! `GroupsServicePostHandler` behind a loopback listener and record or check
//! the 221 `POST /groups` steps — the nine reads and the 137 write and
//! readback steps, 133 of them carrying the dump of the eight
//! `os_groups_Store` tables the step left — and the three `GETMEMBERSHIP`
//! bodies `fixtures/group-memberships` holds. Neither starts the live harness.
//!
//! `access` builds the C# full-region oracle and generates or verifies
//! `fixtures/access`. It calls `Scene.CheckLandPositionAccess` with
//! `DefaultPermissionsModule`. The Linux live workflow runs `verify`. It does
//! not start a region.
//!
//! `live` builds the pinned Tranquillity region into `.scratch/live/`,
//! starts or stops it, and runs bot scenarios against it. It runs on Linux.
//! The live CI job runs standalone and grid mode. `live experience` starts
//! the pinned C# Robust with `ExperienceServiceConnector` enabled over a
//! MySQL `Experience` store and replays the committed Pin10 capture of
//! `POST /experience` against the live process; no Ferroan store is built.
//!
//! `docker build` builds the Ferroan and pinned Tranquillity images without
//! pushing them. `docker smoke` logs in through that grid. Both run on Linux.
//!
//! `ci scope` classifies a pull request as documentation-only. `ci gate` is
//! the required live check: every parallel live job succeeded, or, on a
//! documentation-only pull request, every one was skipped. `ci ensure-sqlite`
//! installs the `sqlite3` command with `apt-get` only when it is missing.
//! `ci ensure-db-clients` does the same for the `mysql` and `psql` commands.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod access_oracle;
mod accounts;
mod arrival_fixtures;
mod asset_oracle;
mod assets;
mod auth;
mod avatar_live;
mod caps_fixtures;
mod ci;
mod circuit_fixtures;
mod config_oracle;
mod console_client;
mod console_forms;
mod diag_fetch;
mod docker;
mod docs;
mod dotnet_ci;
mod estate;
mod experience_live;
mod ferrobot;
mod ferrobot_build;
mod ferrobot_chat;
mod fixture_oracle;
mod fold;
mod form_compare;
mod frame_split;
mod friends_oracle;
mod fsasset_live;
mod gate;
mod grid;
mod grid_compare;
mod grid_smoke;
mod grid_state;
mod group_memberships;
mod groups_mysql;
mod host_names;
mod http_oracle;
mod iar_save_crosscheck;
mod inventory_pg;
mod inventory_probe;
mod inventory_service;
mod jolt;
mod licence;
mod limit_ids;
mod limits_probe;
mod live;
mod live_args;
mod live_proxy;
mod login_gate;
mod memory;
mod nodelay;
mod oar;
mod offlineim_oracle;
mod oracle;
mod oracle_reference;
mod ossl_builtins;
mod owner_lookups;
mod persist;
mod personal_paths;
mod pin3_oracle;
mod ports;
mod raw32;
mod region_report;
mod region_split;
mod regionstore;
mod schema;
mod sculpt_j2k;
mod session_zone;
mod signal;
mod slua_conformance;
mod terrain_image_bmp;
mod trailing_fixtures;
mod twice;
mod xasset_live;
mod yengine_globals;
mod yengine_tokens;
mod yengine_values;

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode};

/// Directories never searched for Markdown files.
const SKIP_DIRS: &[&str] = &[".git", "target", ".scratch"];

fn usage() -> String {
    const HEAD: &str = "\
usage: cargo xtask check [--docs-only]
       cargo xtask docs <list>   (limits|notices|decisions|bugs|testing — combined views of the one-file-per-entry folders, D-Q790)
       cargo xtask fold-entries [--check] [--doc architecture|testing|script-oracle]   (write those folders back into the generated sections of ARCHITECTURE.md, docs/TESTING.md and tools/script-oracle/README.md, D-Q797; --check writes nothing and fails on a stale section)
       cargo xtask frame-split measure <rev> --since <date> [--file <path>]... [--json <path>]   (the Q795 hunk-heat measurement behind docs/found/Q795.md)
       cargo xtask frame-split verify-move <commit>   (Q795a's move, re-proved byte for byte; pinned to 83becf414210cffdb4c595c7585e70114d731774, refuses any other commit)
       cargo xtask frame-split verify-sort <commit>   (Q795a's sort, re-proved a permutation in name order; pinned to 8c579463738415842f7831e7780cc3694b109c4d, refuses any other commit)
       cargo xtask frame-split split [--list] <inbound|scene_state|run|all>...   (Q795b's move: cut the areas' items out of frame.rs, widen them to pub(super), rewrite the child modules; re-runnable against an unsplit frame.rs -- while the branch is unmerged a merge round is take main's frame.rs, re-run, commit; once the move has landed the command refuses main's split image and a later round resolves in the child modules or restores the unsplit base)
       cargo xtask frame-split split-region [--list] <startup|circuit_dispatch|scene_call|all>...   (Q795d's move: cut the areas' items out of the region binary's main.rs, cut serve into its stages, widen the moved items to pub(super), rewrite the three child modules and re-cut main.rs's use block and the two source-text tests; re-runnable against an unsplit main.rs -- while the branch is unmerged a merge round is take main's main.rs, re-run, commit; once the move has landed the command refuses main's split image and a later round resolves in the child modules or restores the unsplit base)
       cargo xtask oracle build
       cargo xtask oracle generate [fixture-dir]
       cargo xtask oracle verify [fixture-dir]
       cargo xtask schema generate [directory]
       cargo xtask schema verify [directory]
       cargo xtask schema servers
       cargo xtask config generate [directory]
       cargo xtask config verify [directory]
       cargo xtask http generate [directory]
       cargo xtask http verify [directory]
       cargo xtask http auth-generate
       cargo xtask http auth-verify
       cargo xtask http status-generate
       cargo xtask http status-verify
       cargo xtask throttle generate
       cargo xtask throttle verify
       cargo xtask login generate
       cargo xtask login verify
       cargo xtask login flow generate
       cargo xtask login flow verify
       cargo xtask remote-admin generate
       cargo xtask remote-admin verify
       cargo xtask compressed-split generate
       cargo xtask compressed-split verify
       cargo xtask viewer-cache generate
       cargo xtask viewer-cache verify
       cargo xtask xfer-upload generate
       cargo xtask xfer-upload verify
       cargo xtask script-engine generate
       cargo xtask script-engine verify
       cargo xtask viewer-bakes generate
       cargo xtask viewer-bakes verify
       cargo xtask sound generate
       cargo xtask sound verify
       cargo xtask jolt substeps
       cargo xtask jolt substeps-verify
       cargo xtask jolt config
       cargo xtask jolt config-verify
       cargo xtask jolt file
       cargo xtask jolt file-verify
       cargo xtask jolt record
       cargo xtask jolt record-verify
       cargo xtask jolt generate
       cargo xtask jolt verify
       cargo xtask presence service-generate|service-verify
       cargo xtask agentprefs service-generate|service-verify
       cargo xtask agentprefs cross
       cargo xtask profiles cross sqlite
       cargo xtask profiles cross mysql
       cargo xtask profiles cross postgres
       cargo xtask profiles service-verify
       cargo xtask profiles trust-verify
       cargo xtask estate service-generate|service-verify
       cargo xtask experience service-generate|service-verify
       cargo xtask experience connector-generate|connector-verify
       cargo xtask experience reply-generate|reply-verify
       cargo xtask experience connector-kv-generate|connector-kv-verify
       cargo xtask experience reply-kv-generate|reply-kv-verify
       cargo xtask experience caps-generate|caps-verify
       cargo xtask experience preferences-generate|preferences-verify
       cargo xtask friends service-generate|service-verify
       cargo xtask friends parse-generate|parse-verify
       cargo xtask mutelist service-generate|service-verify
       cargo xtask inventory cross sqlite
       cargo xtask inventory cross mysql
       cargo xtask inventory service-generate|service-verify
       cargo xtask offlineim service-generate|service-verify
       cargo xtask offlineim parsers-generate|parsers-verify
       cargo xtask offlineim cross
       cargo xtask presence generate
       cargo xtask presence verify
       cargo xtask grid generate|verify
       cargo xtask grid cross mysql
       cargo xtask grid cross postgres
       cargo xtask grid service-generate|service-verify
       cargo xtask grid host-names-generate|host-names-verify
       cargo xtask world-map generate|verify
       cargo xtask presence cross mysql
       cargo xtask presence cross postgres
       cargo xtask session-zone
       cargo xtask asset generate [directory]
       cargo xtask asset verify [directory]
       cargo xtask asset cross
       cargo xtask asset xasset-cross
       cargo xtask asset fsassets-cross
       cargo xtask asset fsassets-files
       cargo xtask griduser cross
       cargo xtask griduser service
       cargo xtask library generate
       cargo xtask library verify
       cargo xtask library compare
       cargo xtask avatar bakes-generate|bakes-verify
       cargo xtask appearance service-generate|service-verify
       cargo xtask avatar service-generate|service-verify
       cargo xtask avatar connector-generate|connector-verify
       cargo xtask avatar appearance-generate|appearance-verify
       cargo xtask avatar cross
       cargo xtask groups cross sqlite
       cargo xtask groups cross mysql
       cargo xtask groups cross postgres
       cargo xtask groups service-generate|service-verify
       cargo xtask groups membership-generate|membership-verify
       cargo xtask regionstore generate
       cargo xtask regionstore prim-seed
       cargo xtask regionstore settings
       cargo xtask regionstore environment
       cargo xtask regionstore environment-cell
       cargo xtask regionstore environment-cell-verify
       cargo xtask regionstore coalesced
       cargo xtask regionstore parcels
       cargo xtask regionstore serialize
       cargo xtask regionstore read
       cargo xtask regionstore verify
       cargo xtask regionstore reopen   (the Q717 region-settings reopen proofs)
       cargo xtask regionstore unreadable-root
       cargo xtask raw32 verify
       cargo xtask yengine-tokens verify   (token headers and the slot digest)
       cargo xtask yengine-values generate|verify|write-check   (MigrateOut value fixture; write-check hands the Rust writer's bytes to the pin)
       cargo xtask slua-conformance [source-dir]   (the pinned slua tree's own doctest, as shipped)
       cargo xtask yengine-globals generate|verify   (snapshot globals fixture)
       cargo xtask load-oar-options generate|verify
       cargo xtask oar-save generate|verify
       cargo xtask iar generate|verify   (the IAR load oracle; scene in-process)
       cargo xtask iar-save generate|verify|crosscheck   (the IAR save oracle; scene in-process)
       cargo xtask terrain-member generate|verify
       cargo xtask terrain-brush generate|verify   (the terrain point brush's pin observations, Q624)
       cargo xtask maptile generate|verify   (pre-encode map tile bitmaps, Q672)
       cargo xtask terrain-image generate|verify   (terrain image loaders: JPEG, TIFF, BMP, PNG, GIF, Q730/Q729)
       cargo xtask terrain-image write-bmp [--write]   (the BMP body's standalone writer; checks the committed body, rewrites it under --write, Q729)
       cargo xtask terrain-terragen generate|verify   (the terrain Terragen loader, Q732)
       cargo xtask sculpt-j2k generate|verify   (the sculpt JPEG 2000 compare, Q140)
       cargo xtask llraw generate|verify   (the terrain LLRAW loader, Q731)
       cargo xtask regionstore scales
       cargo xtask regionstore scales-verify
       cargo xtask regionstore inertia
       cargo xtask regionstore inertia-verify
       cargo xtask regionstore rotation-crosscheck
       cargo xtask regionstore cross
       cargo xtask regionstore bulk <db> <region-uuid> <count>
       cargo xtask oar generate
       cargo xtask oar verify
       cargo xtask estate cross
       cargo xtask pin3 generate|verify
       cargo xtask script-oracle generate|verify
       cargo xtask ossl-gate-oracle generate|verify
       cargo xtask npc-oracle generate|verify
       cargo xtask bot-persistence-oracle generate|verify
       cargo xtask access generate|verify
       cargo xtask permissions generate|verify
       cargo xtask prim-edit generate|verify
       cargo xtask prim-flags generate|verify
       cargo xtask object-media generate|verify
       cargo xtask link generate|verify
       cargo xtask object-sale generate|verify
       cargo xtask object-buy generate|verify
       cargo xtask take generate|verify
       cargo xtask rez generate|verify
       cargo xtask give generate|verify
       cargo xtask persist generate|verify
       cargo xtask oar-owners generate|verify
       cargo xtask creator-name generate|verify
       cargo xtask skywater generate|verify
       cargo xtask vector-render generate|verify
       cargo xtask dynamic-texture generate|verify
       cargo xtask dynamic-texture-reuse generate|verify
       cargo xtask linkset-data generate|verify
       cargo xtask oar-parcels generate|verify
       cargo xtask parcel-props generate|verify
       cargo xtask dwell generate|verify
       cargo xtask parcel-divide generate|verify
       cargo xtask parcel-info generate|verify
       cargo xtask parcel-props-cap generate|verify
       cargo xtask parcel-media generate|verify
       cargo xtask prim-count generate|verify
       cargo xtask return generate|verify
       cargo xtask access-list generate|verify
       cargo xtask parcel-select generate|verify
       cargo xtask autoreturn generate|verify
       cargo xtask land-buy generate|verify
       cargo xtask oar-assets generate|verify
       cargo xtask oar-settings generate|verify
       cargo xtask environment-module generate|verify
       cargo xtask sit-oracle verify
       cargo xtask sit-height generate|verify
       cargo xtask sit-pose generate|verify
       cargo xtask wind generate|verify
       cargo xtask region-write generate|verify
       cargo xtask estate-access generate|verify
       cargo xtask map-refresh generate|verify   (the estate map refresh command, Q740)
       cargo xtask estate-delta generate|verify
       cargo xtask live build
       FERROAN_LIVE_PORT_BASE or --port-base <port> (a multiple of 32 outside the ephemeral range) moves every live port and gives the run its own directory
       cargo xtask live record-twice
       cargo xtask live up [--assets ferroan]
       cargo xtask live up grid --region ferroan [--bind <IPv4>]
       cargo xtask live group-memberships
       cargo xtask live owner-lookups
       cargo xtask live persistent-grid-check
       cargo xtask live memory [--bulk]
       cargo xtask live diag [url...]
       cargo xtask live down
";
    const TAIL: &str = "       cargo xtask live compare <service> [--db sqlite|mysql|pgsql]
       cargo xtask live compare region
       cargo xtask live gate
       cargo xtask live assets [--db sqlite|mysql|pgsql]
       cargo xtask live assets --backend xasset --db mysql|pgsql
       cargo xtask live accounts [--db sqlite|mysql|pgsql]
       cargo xtask live auth [--db sqlite|mysql|pgsql]
       cargo xtask live griduser
       cargo xtask live presence [--db sqlite|mysql|pgsql]
       cargo xtask live agentprefs
       cargo xtask live experience [--db mysql]
       cargo xtask docker build
       cargo xtask docker smoke
       cargo xtask console-client
       cargo xtask console-forms
       cargo xtask ci scope
       cargo xtask ci gate
       cargo xtask ci ensure-sqlite
       cargo xtask ci ensure-db-clients";
    format!("{HEAD}{}{TAIL}", ferroan_bot::register::live_run_help())
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    if refs.first() == Some(&"live") {
        return match live_args::dispatch(&refs[1..]) {
            live_args::Outcome::Exit(code) => code,
            live_args::Outcome::Usage => {
                eprintln!("{}", usage());
                ExitCode::from(2)
            }
        };
    }
    // Docker smoke and console-forms open listeners too. `live` installs from
    // the flag or the environment inside dispatch; every other command reads
    // the environment here.
    if let Err(text) = ports::install(None, false) {
        eprintln!("xtask: {text}");
        return ExitCode::from(2);
    }
    match refs.as_slice() {
        ["check"] => check(false),
        ["docs"] => docs::run(None),
        ["docs", list] => docs::run(Some(list)),
        ["fold-entries", tail @ ..] => fold::run(tail),
        ["frame-split", "measure", ..] => frame_split::measure(&refs[2..]),
        ["frame-split", "verify-move", ..] => frame_split::verify_move(&refs[2..]),
        ["frame-split", "verify-sort", ..] => frame_split::verify_sort(&refs[2..]),
        ["frame-split", "split", ..] => frame_split::split(&refs[2..]),
        ["frame-split", "split-region", ..] => region_split::split_region(&refs[2..]),
        ["pin3", "generate"] => pin3_oracle::run(true),
        ["pin3", "verify"] => pin3_oracle::run(false),
        ["script-oracle", "generate"] => {
            access_oracle::run_into("script", "ScriptOracle", "script-oracle", true)
        }
        ["script-oracle", "verify"] => {
            access_oracle::run_into("script", "ScriptOracle", "script-oracle", false)
        }
        ["ossl-gate-oracle", "generate"] => {
            access_oracle::run_into("ossl-gate", "OsslGateOracle", "ossl-gate", true)
        }
        ["ossl-gate-oracle", "verify"] => {
            access_oracle::run_into("ossl-gate", "OsslGateOracle", "ossl-gate", false)
        }
        ["npc-oracle", "generate"] => access_oracle::run_into("npc", "NpcOracle", "npc", true),
        ["npc-oracle", "verify"] => access_oracle::run_into("npc", "NpcOracle", "npc", false),
        ["bot-persistence-oracle", "generate"] => access_oracle::run_into(
            "bot-persistence",
            "BotPersistenceOracle",
            "bot-persistence",
            true,
        ),
        ["bot-persistence-oracle", "verify"] => access_oracle::run_into(
            "bot-persistence",
            "BotPersistenceOracle",
            "bot-persistence",
            false,
        ),
        ["access", "generate"] => access_oracle::run("access", "AccessOracle", true),
        ["access", "verify"] => access_oracle::run("access", "AccessOracle", false),
        ["permissions", "generate"] => access_oracle::run("permissions", "PermissionsOracle", true),
        ["permissions", "verify"] => access_oracle::run("permissions", "PermissionsOracle", false),
        ["prim-edit", "generate"] => access_oracle::run("prim-edit", "PrimEditOracle", true),
        ["prim-edit", "verify"] => access_oracle::run("prim-edit", "PrimEditOracle", false),
        ["prim-flags", "generate"] => access_oracle::run("prim-flags", "PrimFlagsOracle", true),
        ["prim-flags", "verify"] => access_oracle::run("prim-flags", "PrimFlagsOracle", false),
        ["object-media", "generate"] => {
            access_oracle::run("object-media", "ObjectMediaOracle", true)
        }
        ["object-media", "verify"] => {
            access_oracle::run("object-media", "ObjectMediaOracle", false)
        }
        ["link", "generate"] => access_oracle::run("link", "LinkOracle", true),
        ["link", "verify"] => access_oracle::run("link", "LinkOracle", false),
        ["object-sale", "generate"] => access_oracle::run("object-sale", "ObjectSaleOracle", true),
        ["object-sale", "verify"] => access_oracle::run("object-sale", "ObjectSaleOracle", false),
        ["object-buy", "generate"] => access_oracle::run("object-buy", "ObjectBuyOracle", true),
        ["object-buy", "verify"] => access_oracle::run("object-buy", "ObjectBuyOracle", false),
        ["take", "generate"] => access_oracle::run("take", "TakeOracle", true),
        ["take", "verify"] => access_oracle::run("take", "TakeOracle", false),
        ["rez", "generate"] => access_oracle::run("rez", "RezOracle", true),
        ["rez", "verify"] => access_oracle::run("rez", "RezOracle", false),
        ["give", "generate"] => access_oracle::run("give", "GiveOracle", true),
        ["give", "verify"] => access_oracle::run("give", "GiveOracle", false),
        ["persist", "generate"] => persist::generate(),
        ["persist", "verify"] => persist::verify(),
        ["oar-owners", "generate"] => access_oracle::run("oar-owners", "OarOwnersOracle", true),
        ["oar-owners", "verify"] => access_oracle::run("oar-owners", "OarOwnersOracle", false),
        ["creator-name", "generate"] => {
            access_oracle::run("creator-name", "CreatorNameOracle", true)
        }
        ["creator-name", "verify"] => {
            access_oracle::run("creator-name", "CreatorNameOracle", false)
        }
        ["skywater", "generate"] => access_oracle::run("skywater", "SkyWaterOracle", true),
        ["skywater", "verify"] => access_oracle::run("skywater", "SkyWaterOracle", false),
        ["vector-render", "generate"] => {
            access_oracle::run("vector-render", "VectorRenderOracle", true)
        }
        ["vector-render", "verify"] => {
            access_oracle::run("vector-render", "VectorRenderOracle", false)
        }
        ["dynamic-texture", "generate"] => {
            access_oracle::run("dynamic-texture", "DynamicTextureOracle", true)
        }
        ["dynamic-texture", "verify"] => {
            access_oracle::run("dynamic-texture", "DynamicTextureOracle", false)
        }
        // Q607's recording lives beside Q602's in the same fixture directory,
        // which is also where the committed font file both sides name.
        ["dynamic-texture-reuse", "generate"] => access_oracle::run_into(
            "dynamic-texture-reuse",
            "DynamicTextureReuseOracle",
            "vector-render",
            true,
        ),
        ["dynamic-texture-reuse", "verify"] => access_oracle::run_into(
            "dynamic-texture-reuse",
            "DynamicTextureReuseOracle",
            "vector-render",
            false,
        ),
        ["linkset-data", "generate"] => {
            access_oracle::run("linkset-data", "LinksetDataOracle", true)
        }
        ["linkset-data", "verify"] => {
            access_oracle::run("linkset-data", "LinksetDataOracle", false)
        }
        ["oar-parcels", "generate"] => access_oracle::run("oar-parcels", "OarParcelsOracle", true),
        ["oar-parcels", "verify"] => access_oracle::run("oar-parcels", "OarParcelsOracle", false),
        ["parcel-props", "generate"] => {
            access_oracle::run("parcel-props", "ParcelPropsOracle", true)
        }
        ["parcel-props", "verify"] => {
            access_oracle::run("parcel-props", "ParcelPropsOracle", false)
        }
        ["dwell", "generate"] => access_oracle::run("dwell", "DwellOracle", true),
        ["dwell", "verify"] => access_oracle::run("dwell", "DwellOracle", false),
        ["parcel-divide", "generate"] => {
            access_oracle::run("parcel-divide", "ParcelDivideOracle", true)
        }
        ["parcel-divide", "verify"] => {
            access_oracle::run("parcel-divide", "ParcelDivideOracle", false)
        }
        ["parcel-info", "generate"] => access_oracle::run("parcel-info", "ParcelInfoOracle", true),
        ["parcel-info", "verify"] => access_oracle::run("parcel-info", "ParcelInfoOracle", false),
        ["parcel-props-cap", "generate"] => {
            access_oracle::run("parcel-props-cap", "ParcelPropsCapOracle", true)
        }
        ["parcel-props-cap", "verify"] => {
            access_oracle::run("parcel-props-cap", "ParcelPropsCapOracle", false)
        }
        ["parcel-media", "generate"] => {
            access_oracle::run("parcel-media", "ParcelMediaOracle", true)
        }
        ["parcel-media", "verify"] => {
            access_oracle::run("parcel-media", "ParcelMediaOracle", false)
        }
        ["prim-count", "generate"] => access_oracle::run("prim-count", "PrimCountOracle", true),
        ["prim-count", "verify"] => access_oracle::run("prim-count", "PrimCountOracle", false),
        ["return", "generate"] => access_oracle::run("return", "ReturnOracle", true),
        ["return", "verify"] => access_oracle::run("return", "ReturnOracle", false),
        ["access-list", "generate"] => access_oracle::run("access-list", "AccessListOracle", true),
        ["access-list", "verify"] => access_oracle::run("access-list", "AccessListOracle", false),
        ["parcel-select", "generate"] => {
            access_oracle::run("parcel-select", "ParcelSelectOracle", true)
        }
        ["parcel-select", "verify"] => {
            access_oracle::run("parcel-select", "ParcelSelectOracle", false)
        }
        ["autoreturn", "generate"] => access_oracle::run("autoreturn", "AutoreturnOracle", true),
        ["autoreturn", "verify"] => access_oracle::run("autoreturn", "AutoreturnOracle", false),
        ["land-buy", "generate"] => access_oracle::run("land-buy", "LandBuyOracle", true),
        ["land-buy", "verify"] => access_oracle::run("land-buy", "LandBuyOracle", false),
        ["oar-assets", "generate"] => access_oracle::run("oar-assets", "OarAssetsOracle", true),
        ["oar-assets", "verify"] => access_oracle::run("oar-assets", "OarAssetsOracle", false),
        ["oar-settings", "generate"] => {
            access_oracle::run("oar-settings", "OarSettingsOracle", true)
        }
        ["oar-settings", "verify"] => {
            access_oracle::run("oar-settings", "OarSettingsOracle", false)
        }
        ["environment-module", "generate"] => {
            access_oracle::run("environment-module", "EnvironmentModuleOracle", true)
        }
        ["environment-module", "verify"] => {
            access_oracle::run("environment-module", "EnvironmentModuleOracle", false)
        }
        ["region-write", "generate"] => {
            access_oracle::run("region-write", "RegionWriteOracle", true)
        }
        ["region-write", "verify"] => {
            access_oracle::run("region-write", "RegionWriteOracle", false)
        }
        ["estate-access", "generate"] => {
            access_oracle::run("estate-access", "EstateAccessOracle", true)
        }
        ["estate-access", "verify"] => {
            access_oracle::run("estate-access", "EstateAccessOracle", false)
        }
        ["map-refresh", "generate"] => access_oracle::run("map-refresh", "MapRefreshOracle", true),
        ["map-refresh", "verify"] => access_oracle::run("map-refresh", "MapRefreshOracle", false),
        ["estate-delta", "generate"] => {
            access_oracle::run("estate-delta", "EstateDeltaOracle", true)
        }
        ["estate-delta", "verify"] => {
            access_oracle::run("estate-delta", "EstateDeltaOracle", false)
        }
        ["load-oar-options", "generate"] => {
            access_oracle::run("load-oar-options", "LoadOarOptionsOracle", true)
        }
        ["load-oar-options", "verify"] => {
            access_oracle::run("load-oar-options", "LoadOarOptionsOracle", false)
        }
        // The Q198 sit oracles: the AvatarSitResponse wire layout (the
        // package-version gate keeps it honest across a pin move), the
        // engine-seat height chain from the pin's own AvatarAppearance (Q198a)
        // and the explicit-target seat pose from the pin's own
        // ScenePresence.HandleAgentSit (Q198).
        ["sit-oracle", "verify"] => access_oracle::run_sit_oracle_verify(),
        ["sit-height", "generate"] => access_oracle::run("sit-height", "SitHeightOracle", true),
        ["sit-height", "verify"] => access_oracle::run("sit-height", "SitHeightOracle", false),
        ["sit-pose", "generate"] => access_oracle::run("sit-pose", "SitPoseOracle", true),
        ["sit-pose", "verify"] => access_oracle::run("sit-pose", "SitPoseOracle", false),
        ["oar-save", "generate"] => access_oracle::run("oar-save", "OarSaveOracle", true),
        ["oar-save", "verify"] => access_oracle::run_oar_save_verify(),
        ["iar", "generate"] => access_oracle::run("iar", "IarOracle", true),
        ["iar", "verify"] => access_oracle::run("iar", "IarOracle", false),
        ["iar-save", "generate"] => access_oracle::run("iar-save", "IarSaveOracle", true),
        ["iar-save", "verify"] => access_oracle::run("iar-save", "IarSaveOracle", false),
        ["iar-save", "crosscheck"] => iar_save_crosscheck::crosscheck(),
        ["check", "--docs-only"] => check(true),
        ["oracle", "build"] => oracle::run(oracle::CommandKind::Build, None),
        ["oracle", "generate"] => oracle::run(oracle::CommandKind::Generate, None),
        ["oracle", "verify"] => oracle::run(oracle::CommandKind::Verify, None),
        ["oracle", "generate", dir] => {
            oracle::run(oracle::CommandKind::Generate, Some(PathBuf::from(*dir)))
        }
        ["oracle", "verify", dir] => {
            oracle::run(oracle::CommandKind::Verify, Some(PathBuf::from(*dir)))
        }
        ["schema", "generate"] => schema::generate(None),
        ["schema", "generate", directory] => schema::generate(Some(PathBuf::from(directory))),
        ["schema", "verify"] => schema::verify(None),
        ["schema", "verify", directory] => schema::verify(Some(PathBuf::from(directory))),
        ["schema", "servers"] => schema::servers(),
        ["config", "generate"] => config_oracle::generate(None),
        ["config", "generate", directory] => {
            config_oracle::generate(Some(PathBuf::from(directory)))
        }
        ["config", "verify"] => config_oracle::verify(None),
        ["config", "verify", directory] => config_oracle::verify(Some(PathBuf::from(directory))),
        ["http", "generate"] => http_oracle::generate(None),
        ["http", "generate", directory] => http_oracle::generate(Some(PathBuf::from(directory))),
        ["http", "verify"] => http_oracle::verify(None),
        ["http", "verify", directory] => http_oracle::verify(Some(PathBuf::from(directory))),
        ["http", "auth-generate"] => http_oracle::auth_generate(),
        ["http", "auth-verify"] => http_oracle::auth_verify(),
        ["http", "status-generate"] => http_oracle::status_generate(),
        ["http", "status-verify"] => http_oracle::status_verify(),
        ["login", "generate"] => fixture_oracle::run(
            "login",
            "LoginOracle.csproj",
            &repo_root().join("fixtures/login"),
            "generate",
        ),
        ["login", "verify"] => fixture_oracle::run(
            "login",
            "LoginOracle.csproj",
            &repo_root().join("fixtures/login"),
            "verify",
        ),
        ["login", "flow", "generate"] => fixture_oracle::run(
            "login",
            "LoginOracle.csproj",
            &repo_root().join("fixtures/login/flow"),
            "flow-generate",
        ),
        ["login", "flow", "verify"] => fixture_oracle::run(
            "login",
            "LoginOracle.csproj",
            &repo_root().join("fixtures/login/flow"),
            "flow-verify",
        ),
        ["xmlrpc", "generate"] => fixture_oracle::run(
            "xmlrpc",
            "XmlRpcOracle.csproj",
            &repo_root().join("fixtures/xmlrpc"),
            "generate",
        ),
        ["xmlrpc", "verify"] => fixture_oracle::run(
            "xmlrpc",
            "XmlRpcOracle.csproj",
            &repo_root().join("fixtures/xmlrpc"),
            "verify",
        ),
        ["remote-admin", "generate"] => fixture_oracle::run(
            "remote-admin",
            "RemoteAdminOracle.csproj",
            &repo_root().join("fixtures/remote-admin"),
            "generate",
        ),
        ["remote-admin", "verify"] => fixture_oracle::run(
            "remote-admin",
            "RemoteAdminOracle.csproj",
            &repo_root().join("fixtures/remote-admin"),
            "verify",
        ),
        ["throttle", "generate"] => fixture_oracle::run(
            "throttle",
            "ThrottleOracle.csproj",
            &repo_root().join("fixtures/throttle"),
            "generate",
        ),
        ["throttle", "verify"] => fixture_oracle::run(
            "throttle",
            "ThrottleOracle.csproj",
            &repo_root().join("fixtures/throttle"),
            "verify",
        ),
        ["compressed-split", "generate"] => fixture_oracle::run(
            "compressed-split",
            "CompressedSplitOracle.csproj",
            &repo_root().join("fixtures/compressed-split"),
            "generate",
        ),
        ["compressed-split", "verify"] => fixture_oracle::run(
            "compressed-split",
            "CompressedSplitOracle.csproj",
            &repo_root().join("fixtures/compressed-split"),
            "verify",
        ),
        ["viewer-cache", "generate"] => fixture_oracle::run(
            "viewer-cache",
            "ViewerCacheOracle.csproj",
            &repo_root().join("fixtures/viewer-cache"),
            "generate",
        ),
        ["viewer-cache", "verify"] => fixture_oracle::run(
            "viewer-cache",
            "ViewerCacheOracle.csproj",
            &repo_root().join("fixtures/viewer-cache"),
            "verify",
        ),
        ["xfer-upload", "generate"] => fixture_oracle::run(
            "xfer-upload",
            "XferUploadOracle.csproj",
            &repo_root().join("fixtures/xfer-upload"),
            "generate",
        ),
        ["xfer-upload", "verify"] => fixture_oracle::run(
            "xfer-upload",
            "XferUploadOracle.csproj",
            &repo_root().join("fixtures/xfer-upload"),
            "verify",
        ),
        ["script-engine", "generate"] => fixture_oracle::run(
            "script-engine",
            "ScriptEngineOracle.csproj",
            &repo_root().join("fixtures/script-engine"),
            "generate",
        ),
        ["script-engine", "verify"] => fixture_oracle::run(
            "script-engine",
            "ScriptEngineOracle.csproj",
            &repo_root().join("fixtures/script-engine"),
            "verify",
        ),
        ["viewer-bakes", "generate"] => fixture_oracle::run(
            "viewer-bakes",
            "ViewerBakesOracle.csproj",
            &repo_root().join("fixtures/viewer-bakes"),
            "generate",
        ),
        ["viewer-bakes", "verify"] => fixture_oracle::run(
            "viewer-bakes",
            "ViewerBakesOracle.csproj",
            &repo_root().join("fixtures/viewer-bakes"),
            "verify",
        ),
        ["wind", "generate"] => fixture_oracle::run(
            "wind",
            "WindOracle.csproj",
            &repo_root().join("fixtures/wind"),
            "generate",
        ),
        ["wind", "verify"] => fixture_oracle::run(
            "wind",
            "WindOracle.csproj",
            &repo_root().join("fixtures/wind"),
            "verify",
        ),
        ["sound", "generate"] => fixture_oracle::run(
            "sound",
            "SoundOracle.csproj",
            &repo_root().join("fixtures/sound"),
            "generate",
        ),
        ["sound", "verify"] => fixture_oracle::run(
            "sound",
            "SoundOracle.csproj",
            &repo_root().join("fixtures/sound"),
            "verify",
        ),
        ["jolt", "substeps"] => jolt::substeps(true),
        ["jolt", "substeps-verify"] => jolt::substeps(false),
        ["jolt", "config"] => jolt::config(true),
        ["jolt", "config-verify"] => jolt::config(false),
        ["jolt", "file"] => jolt::file(true),
        ["jolt", "file-verify"] => jolt::file(false),
        ["jolt", "record"] => jolt::record(true),
        ["jolt", "record-verify"] => jolt::record(false),
        ["jolt", "generate"] => jolt::generate(true),
        ["jolt", "verify"] => jolt::generate(false),
        ["grid", "cross", "mysql"] => asset_oracle::grid_mysql_cross(),
        ["grid", "cross", "postgres"] => asset_oracle::grid_postgres_cross(),
        ["grid", "generate"] => fixture_oracle::run(
            "grid",
            "GridOracle.csproj",
            &repo_root().join("fixtures/grid"),
            "generate",
        ),
        ["grid", "verify"] => fixture_oracle::run(
            "grid",
            "GridOracle.csproj",
            &repo_root().join("fixtures/grid"),
            "verify",
        ),
        ["grid", "service-generate"] => asset_oracle::grid_service(true),
        ["grid", "service-verify"] => asset_oracle::grid_service(false),
        ["grid", "host-names-generate"] => host_names::run(true),
        ["grid", "host-names-verify"] => host_names::run(false),
        ["world-map", "generate"] => {
            access_oracle::run_into("world-map", "WorldMapOracle", "world-map", true)
        }
        ["world-map", "verify"] => {
            access_oracle::run_into("world-map", "WorldMapOracle", "world-map", false)
        }
        ["presence", "cross", "mysql"] => asset_oracle::presence_mysql_cross(),
        ["presence", "generate"] => fixture_oracle::run(
            "presence",
            "PresenceOracle.csproj",
            &repo_root().join("fixtures/presence"),
            "generate",
        ),
        ["presence", "service-generate"] => asset_oracle::presence_service(true),
        ["presence", "service-verify"] => asset_oracle::presence_service(false),
        ["agentprefs", "service-generate"] => asset_oracle::agentprefs_service(true),
        ["agentprefs", "service-verify"] => asset_oracle::agentprefs_service(false),
        ["agentprefs", "cross"] => asset_oracle::agentprefs_cross(),
        ["profiles", "cross", backend] => asset_oracle::profiles_cross(backend),
        ["profiles", "service-verify"] => asset_oracle::profiles_service_verify(),
        ["profiles", "trust-verify"] => asset_oracle::profiles_trust_verify(),
        ["estate", "service-generate"] => asset_oracle::estate_service(true),
        ["estate", "service-verify"] => asset_oracle::estate_service(false),
        ["experience", "service-generate"] => asset_oracle::experience_service(true),
        ["experience", "service-verify"] => asset_oracle::experience_service(false),
        ["experience", "connector-generate"] => asset_oracle::experience_connector(true),
        ["experience", "connector-verify"] => asset_oracle::experience_connector(false),
        ["experience", "reply-generate"] => asset_oracle::experience_reply(true),
        ["experience", "reply-verify"] => asset_oracle::experience_reply(false),
        ["experience", "connector-kv-generate"] => asset_oracle::experience_connector_kv(true),
        ["experience", "connector-kv-verify"] => asset_oracle::experience_connector_kv(false),
        ["experience", "reply-kv-generate"] => asset_oracle::experience_reply_kv(true),
        ["experience", "reply-kv-verify"] => asset_oracle::experience_reply_kv(false),
        ["experience", "caps-generate"] => access_oracle::run_into(
            "experience-caps",
            "ExperienceCapsOracle",
            "experience",
            true,
        ),
        ["experience", "caps-verify"] => access_oracle::run_into(
            "experience-caps",
            "ExperienceCapsOracle",
            "experience",
            false,
        ),
        ["experience", "preferences-generate"] => access_oracle::run_into_doc(
            "experience-caps",
            "ExperienceCapsOracle",
            "experience",
            "preferences",
            true,
        ),
        ["experience", "preferences-verify"] => access_oracle::run_into_doc(
            "experience-caps",
            "ExperienceCapsOracle",
            "experience",
            "preferences",
            false,
        ),
        ["friends", "service-generate"] => friends_oracle::friends_service(true),
        ["friends", "service-verify"] => friends_oracle::friends_service(false),
        ["friends", "parse-generate"] => friends_oracle::parse(true),
        ["friends", "parse-verify"] => friends_oracle::parse(false),
        ["mutelist", "service-generate"] => friends_oracle::mutelist_service(true),
        ["mutelist", "service-verify"] => friends_oracle::mutelist_service(false),
        ["inventory", "cross", "sqlite"] => asset_oracle::inventory_cross_sqlite(),
        ["inventory", "cross", "mysql"] => asset_oracle::inventory_cross_mysql(),
        ["inventory", "cross", "postgres"] => inventory_pg::cross(),
        ["inventory", "service-generate"] => inventory_service::inventory_service(true),
        ["inventory", "service-verify"] => inventory_service::inventory_service(false),
        ["offlineim", "service-generate"] => offlineim_oracle::service(true),
        ["offlineim", "service-verify"] => offlineim_oracle::service(false),
        ["offlineim", "parsers-generate"] => offlineim_oracle::parsers(true),
        ["offlineim", "parsers-verify"] => offlineim_oracle::parsers(false),
        ["offlineim", "cross"] => offlineim_oracle::cross(),
        ["presence", "cross", "postgres"] => asset_oracle::presence_postgres_cross(),
        ["session-zone"] => session_zone::run(),
        ["presence", "verify"] => fixture_oracle::run(
            "presence",
            "PresenceOracle.csproj",
            &repo_root().join("fixtures/presence"),
            "verify",
        ),
        ["asset", "generate"] => asset_oracle::generate(None),
        ["asset", "generate", directory] => asset_oracle::generate(Some(PathBuf::from(directory))),
        ["asset", "verify"] => asset_oracle::verify(None),
        ["asset", "verify", directory] => asset_oracle::verify(Some(PathBuf::from(directory))),
        ["asset", "cross"] => asset_oracle::cross(),
        ["asset", "xasset-cross"] => asset_oracle::xasset_cross(),
        ["asset", "fsassets-cross"] => asset_oracle::fsassets_cross(),
        ["asset", "fsassets-files"] => asset_oracle::fsassets_files(),
        ["griduser", "cross"] => asset_oracle::griduser_cross(),
        ["griduser", "service"] => asset_oracle::griduser_service(),
        ["library", "generate"] => asset_oracle::library_generate(),
        ["library", "verify"] => asset_oracle::library_verify(),
        ["library", "compare"] => asset_oracle::library_compare(),
        ["avatar", "appearance-generate"] => asset_oracle::avatar_appearance(true),
        ["avatar", "appearance-verify"] => asset_oracle::avatar_appearance(false),
        ["avatar", "bakes-generate"] => asset_oracle::avatar_bakes(true),
        ["avatar", "bakes-verify"] => asset_oracle::avatar_bakes(false),
        ["appearance", "service-generate"] => asset_oracle::appearance_service(true),
        ["appearance", "service-verify"] => asset_oracle::appearance_service(false),
        ["avatar", "service-generate"] => asset_oracle::avatar_service(true),
        ["avatar", "service-verify"] => asset_oracle::avatar_service(false),
        ["avatar", "connector-generate"] => asset_oracle::avatar_connector(true),
        ["avatar", "connector-verify"] => asset_oracle::avatar_connector(false),
        ["avatar", "cross"] => asset_oracle::avatar_cross(),
        ["groups", "cross", "sqlite"] => asset_oracle::groups_cross_sqlite(),
        ["groups", "cross", "mysql"] => asset_oracle::groups_cross_mysql(),
        ["groups", "cross", "postgres"] => asset_oracle::groups_cross_postgres(),
        ["groups", "service-generate"] => asset_oracle::groups_service(true),
        ["groups", "service-verify"] => asset_oracle::groups_service(false),
        ["groups", "membership-generate"] => asset_oracle::groups_membership(true),
        ["groups", "membership-verify"] => asset_oracle::groups_membership(false),
        ["regionstore", "prim-seed"] => regionstore::prim_seed(),
        ["regionstore", "generate"] => regionstore::generate(),
        ["regionstore", "parcels"] => regionstore::parcels(),
        ["regionstore", "settings"] => regionstore::settings(),
        ["regionstore", "environment"] => regionstore::environment_apply(),
        ["regionstore", "environment-cell"] => regionstore::environment_cell(true),
        ["regionstore", "environment-cell-verify"] => regionstore::environment_cell(false),
        ["regionstore", "coalesced"] => regionstore::coalesced(),
        ["regionstore", "serialize"] => regionstore::serialize(),
        ["regionstore", "read"] => regionstore::read(),
        ["regionstore", "verify"] => regionstore::verify(),
        ["regionstore", "reopen"] => regionstore::reopen(),
        ["regionstore", "unreadable-root"] => regionstore::unreadable_root(),
        ["raw32", "verify"] => raw32::verify(),
        ["yengine-tokens", "verify"] => yengine_tokens::verify(),
        ["ossl-builtins", "generate"] => ossl_builtins::generate(),
        ["ossl-builtins", "verify"] => ossl_builtins::verify(),
        ["yengine-values", "generate"] => yengine_values::generate(),
        ["yengine-values", "verify"] => yengine_values::verify(),
        ["yengine-values", "write-check"] => yengine_values::write_check(),
        ["slua-conformance"] => slua_conformance::run(None),
        ["slua-conformance", dir] => slua_conformance::run(Some(Path::new(dir))),
        ["yengine-globals", "generate"] => yengine_globals::generate(),
        ["yengine-globals", "verify"] => yengine_globals::verify(),
        ["terrain-member", "generate"] => {
            access_oracle::run("terrain-member", "TerrainMemberOracle", true)
        }
        ["terrain-member", "verify"] => {
            access_oracle::run("terrain-member", "TerrainMemberOracle", false)
        }
        ["terrain-brush", "generate"] => {
            access_oracle::run("terrain-brush", "TerrainBrushOracle", true)
        }
        ["terrain-brush", "verify"] => {
            access_oracle::run("terrain-brush", "TerrainBrushOracle", false)
        }
        ["maptile", "generate"] => access_oracle::run("maptile", "MapTileOracle", true),
        ["maptile", "verify"] => access_oracle::run("maptile", "MapTileOracle", false),
        ["sculpt-j2k", "generate"] => sculpt_j2k::generate(),
        ["sculpt-j2k", "verify"] => sculpt_j2k::verify(),
        ["terrain-image", "generate"] => {
            access_oracle::run("terrain-image", "TerrainImageOracle", true)
        }
        ["terrain-image", "verify"] => {
            access_oracle::run("terrain-image", "TerrainImageOracle", false)
        }
        ["terrain-image", "write-bmp"] => terrain_image_bmp::write(false),
        ["terrain-image", "write-bmp", "--write"] => terrain_image_bmp::write(true),
        ["terrain-terragen", "generate"] => {
            access_oracle::run("terrain-terragen", "TerrainTerragenOracle", true)
        }
        ["terrain-terragen", "verify"] => {
            access_oracle::run("terrain-terragen", "TerrainTerragenOracle", false)
        }
        ["llraw", "generate"] => access_oracle::run("llraw", "LlrawOracle", true),
        ["llraw", "verify"] => access_oracle::run("llraw", "LlrawOracle", false),
        ["regionstore", "scales"] => regionstore::scales(true),
        ["regionstore", "scales-verify"] => regionstore::scales(false),
        ["regionstore", "inertia"] => regionstore::inertia(true),
        ["regionstore", "inertia-verify"] => regionstore::inertia(false),
        ["regionstore", "rotation-crosscheck"] => regionstore::rotation_crosscheck(),
        ["regionstore", "cross"] => regionstore::cross(),
        ["regionstore", "bulk", db, region, count] => regionstore::bulk(db, region, count),
        ["oar", "generate"] => oar::generate(),
        ["oar", "verify"] => oar::verify(),
        ["estate", "cross"] => estate::cross(),
        ["docker", "build"] => docker::build(),
        ["docker", "smoke"] => docker::smoke(),
        ["console-client"] => console_client::run(),
        ["console-forms"] => console_forms::run(),
        ["ci", "scope"] => ci::scope(),
        ["ci", "gate"] => ci::gate(),
        ["ci", "ensure-sqlite"] => ci::ensure_sqlite(),
        ["ci", "ensure-db-clients"] => ci::ensure_db_clients(),
        _ => {
            eprintln!("{}", usage());
            ExitCode::from(2)
        }
    }
}

fn check(docs_only: bool) -> ExitCode {
    let root = repo_root();
    if !check_markdown(&root)
        || !limit_ids::check(&root)
        || !login_gate::check(&root)
        || !personal_paths::check(&root)
        || !licence::headers(&root)
    {
        return ExitCode::FAILURE;
    }
    if docs_only {
        return ExitCode::SUCCESS;
    }
    // The golden-fixtures feature carries the test-only part of the
    // scripting shim (P4.27a): `SavedThread` and the shim's saved entries
    // restore and run a saved thread on the calling thread. It is off by
    // default so an ordinary library consumer cannot reach it; the check
    // runs clippy and the tests with it on, and the plain build stays
    // gate-free.
    // The conformance feature carries the test-only part of the scripting
    // shim (P4.28a1). It is off by default so an ordinary library consumer
    // cannot reach it; the check runs clippy and the tests with it on, and
    // the plain build stays gate-free.
    let steps: [&[&str]; 3] = [
        &["fmt", "--all", "--", "--check"],
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--locked",
            "--features",
            "ferroan-scripting/conformance,ferroan-scripting/golden-fixtures",
            "--",
            "-D",
            "warnings",
        ],
        &[
            "test",
            "--workspace",
            "--locked",
            "--features",
            "ferroan-scripting/conformance,ferroan-scripting/golden-fixtures",
        ],
    ];
    let cargo = env::var_os("CARGO").unwrap_or_else(|| OsString::from("cargo"));
    if !licence::dependencies(&root, &cargo) {
        return ExitCode::FAILURE;
    }
    for step in steps {
        println!("$ cargo {}", step.join(" "));
        match Command::new(&cargo).args(step).current_dir(&root).status() {
            Ok(status) if status.success() => {}
            Ok(_) => return ExitCode::FAILURE,
            Err(error) => {
                eprintln!("could not run cargo: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

/// The workspace root: the parent of this crate's manifest directory.
pub(crate) fn repo_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest.parent().map(Path::to_path_buf).unwrap_or(manifest)
}

fn check_markdown(root: &Path) -> bool {
    let mut files = Vec::new();
    collect_markdown(root, &mut files);
    files.sort();
    let mut problems = Vec::new();
    for file in &files {
        match fs::read_to_string(file) {
            Ok(text) => problems.extend(broken_links(root, file, &text)),
            Err(error) => problems.push(format!("{}: unreadable: {error}", display(root, file))),
        }
    }
    for problem in &problems {
        eprintln!("{problem}");
    }
    if problems.is_empty() {
        println!("Markdown: local links resolve in {} files.", files.len());
    }
    problems.is_empty()
}

fn collect_markdown(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        if path.is_dir() {
            if !SKIP_DIRS.iter().any(|skip| name == *skip) {
                collect_markdown(&path, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "md") {
            out.push(path);
        }
    }
}

/// Reports links in `text` whose local target does not exist inside `root`.
fn broken_links(root: &Path, file: &Path, text: &str) -> Vec<String> {
    let mut problems = Vec::new();
    let mut fenced = false;
    let base = file.parent().unwrap_or(root);
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        for target in link_targets(line) {
            let Some(path) = local_path(target) else {
                continue;
            };
            let resolved = normalize(&base.join(path));
            if !resolved.starts_with(root) || !resolved.exists() {
                problems.push(format!(
                    "{}:{}: missing local target {target}",
                    display(root, file),
                    index + 1
                ));
            }
        }
    }
    problems
}

/// The targets of inline links `[text](target)` on one line.
fn link_targets(line: &str) -> Vec<&str> {
    let mut targets = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("](") {
        let after = &rest[start + 2..];
        let end = after
            .find(|c: char| c == ')' || c.is_whitespace())
            .unwrap_or(after.len());
        let target = after[..end].trim_start_matches('<').trim_end_matches('>');
        if !target.is_empty() {
            targets.push(target);
        }
        rest = &after[end..];
    }
    targets
}

/// The decoded file path of a link, or `None` for remote URLs and in-page anchors.
fn local_path(target: &str) -> Option<String> {
    if target.contains("://") || target.starts_with("mailto:") || target.starts_with('#') {
        return None;
    }
    let path = target.split(['#', '?']).next().unwrap_or("");
    if path.is_empty() {
        return None;
    }
    Some(percent_decode(path))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(high * 16 + low);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Resolves `.` and `..` without touching the file system.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

fn display(root: &Path, file: &Path) -> String {
    file.strip_prefix(root)
        .unwrap_or(file)
        .display()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_inline_link_targets() {
        let line = "See [a](docs/A.md), [b](<B.md>) and [c](https://example.com).";
        assert_eq!(
            link_targets(line),
            vec!["docs/A.md", "B.md", "https://example.com"]
        );
    }

    #[test]
    fn skips_remote_links_and_anchors() {
        assert_eq!(local_path("https://example.com/x.md"), None);
        assert_eq!(local_path("#section"), None);
        assert_eq!(local_path("docs/A.md#part").as_deref(), Some("docs/A.md"));
    }

    #[test]
    fn decodes_percent_escapes() {
        assert_eq!(percent_decode("My%20File.md"), "My File.md");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("bad%zzescape"), "bad%zzescape");
    }

    #[test]
    fn normalizes_parent_components() {
        assert_eq!(
            normalize(Path::new("/r/docs/../README.md")),
            PathBuf::from("/r/README.md")
        );
    }

    #[test]
    fn reports_missing_targets_outside_fences() {
        let root = repo_root();
        let file = root.join("README.md");
        let text = "[ok](LICENSE)\n[gone](no-such-file.md)\n```\n[ignored](missing.md)\n```\n";
        let problems = broken_links(&root, &file, text);
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("no-such-file.md"));
    }

    #[test]
    fn required_check_names_stay_put() {
        let root = repo_root();
        let live = fs::read_to_string(root.join(".github/workflows/live.yml")).unwrap();
        let ci = fs::read_to_string(root.join(".github/workflows/ci.yml")).unwrap();
        assert_eq!(live.matches("name: live (ubuntu-latest)").count(), 1);
        // One job per platform, each named after its required check. Linux keeps
        // the service containers; Windows and macOS are skipped (reported as
        // passed) on a docs-only pull request, and macOS runs only nightly and on
        // a manual run.
        for name in ["ubuntu-latest", "windows-latest", "macos-latest"] {
            assert_eq!(
                ci.matches(&format!("name: checks ({name})")).count(),
                1,
                "{name}"
            );
        }
        assert!(!ci.contains("matrix.os"));
        let macos = ci.split("name: checks (macos-latest)").nth(1).unwrap();
        let macos = macos.split("\n  checks-").next().unwrap();
        assert!(macos.contains(
            "if: github.event_name == 'schedule' || github.event_name == 'workflow_dispatch'"
        ));
        // A queued batch runs the same required checks on its merge commit:
        // the trigger carries no branch filter, so this holds for a batch on
        // any branch the merge queue is enabled on (today, main only). Both
        // workflows trigger on merge_group, and the scope steps take the
        // batch base when there is no pull request base. The macOS check
        // stays skipped and reported as passed on a batch, so the queue is
        // not blocked.
        for workflow in [&live, &ci] {
            assert!(workflow.contains("merge_group:"));
            assert!(workflow.contains("types: [checks_requested]"));
        }
        // Every landing on main produces a push event, so the full live
        // harness also runs after the merge: a landing that bypassed the
        // merge queue (an admin merge, a direct push, or the queue switched
        // off) cannot reach main with no live run at all. ci.yml has carried
        // this trigger all along; live.yml gains it in the second review
        // round of Q793. Both workflows keep exactly one push trigger,
        // filtered to main, and it adds no load to a pull request.
        for workflow in [&live, &ci] {
            assert_eq!(workflow.matches("push:\n    branches: [main]").count(), 1);
        }
        // Q793: a draft pull request starts no job, and marking it ready
        // re-runs the workflow through ready_for_review, so the required
        // names report for real before a merge. Both workflows list that
        // type. The guard skips a job on a draft pull request and lets every
        // other event run: in ci.yml it guards scope (the needs edge then
        // skips the Windows and macOS jobs), the Windows job next to its
        // docs-only condition, and the Linux job, which has no needs edge;
        // macOS keeps its schedule- and manual-only condition, which already
        // excludes drafts. In live.yml it guards scope and the gate; the
        // nine work jobs instead carry `github.event_name != 'pull_request'
        // &&`, so a pull request never starts them and the full harness runs
        // only in the merge queue, on the push a landing produces, nightly or
        // by hand.
        let draft_guard = "github.event_name != 'pull_request' || !github.event.pull_request.draft";
        for workflow in [&live, &ci] {
            assert!(workflow.contains("types: [opened, synchronize, reopened, ready_for_review]"));
        }
        assert_eq!(ci.matches(draft_guard).count(), 3);
        assert_eq!(live.matches(draft_guard).count(), 2);
        let work_guard =
            "if: github.event_name != 'pull_request' && needs.scope.outputs.docs_only != 'true'";
        // Nine, where this counted seven before Q591c split the `scenarios`
        // job into `scenarios_region`, `scenarios_services` and
        // `scenarios_harness`. The count moves with the split, and that is the
        // point of asserting it: a work job that loses the guard drops the
        // count and fails here instead of running a live harness on a pull
        // request, which is the load Q793 cut.
        assert_eq!(live.matches(work_guard).count(), 9);
        assert_eq!(
            ci.matches("github.event.pull_request.base.sha || github.event.merge_group.base_sha")
                .count(),
            2
        );
        assert_eq!(
            live.matches("github.event.pull_request.base.sha || github.event.merge_group.base_sha")
                .count(),
            1
        );
        // Each batch's concurrency group carries the merge group's head sha,
        // so no push or later batch cancels a running batch and stalls the
        // queue. The sha is empty on every other event, leaving those groups
        // and their cancellation unchanged.
        assert!(ci.contains(
            "group: ci-${{ github.workflow }}-${{ github.ref }}-${{ github.event.merge_group.head_sha }}"
        ));
        assert!(live.contains(
            "group: live-${{ github.workflow }}-${{ github.ref }}-${{ github.event.merge_group.head_sha }}"
        ));
        assert_eq!(live.matches("cargo xtask docker smoke").count(), 2);
        assert_eq!(
            live.matches("name: Build images and smoke the example grid")
                .count(),
            1
        );
        assert!(live.contains("cargo xtask ci scope"));
        assert!(live.contains("cargo xtask ci gate"));
        assert!(ci.contains("cargo xtask ci scope"));
        // The fold's staleness check runs when the diff touches one of the
        // three documents `fold-entries` writes or the fold task's own
        // source, so an item pull request that adds entry files only is not
        // failed by a section its own diff did not touch (D-Q797). Losing
        // the step, or its guard, drops the count and fails here instead of
        // silently checking nothing.
        assert!(ci.contains("cargo xtask fold-entries --check"));
        assert_eq!(
            ci.matches("if: steps.scope.outputs.folded == 'true'")
                .count(),
            1
        );
        // The same `folded` output also says where the workspace suite's
        // real-tree fold test runs: the full-check step passes it as
        // FERROAN_FOLD_REAL_TREE, so the test runs under exactly the
        // condition the staleness step runs under, and a pull request that
        // adds entry files only is not failed by it either. Dropping the env
        // line would silently stop the test from running anywhere without
        // reddening any other assertion, so it is pinned here.
        assert!(ci.contains("FERROAN_FOLD_REAL_TREE: ${{ steps.scope.outputs.folded }}"));
        assert!(!live.contains("tools/ci"));
        assert!(!ci.contains("tools/ci"));
        // Standalone Ferrobot does not publish the region. The job builds it.
        let ferrobot = live
            .split("name: live ferrobot")
            .nth(1)
            .unwrap()
            .split("name: live services")
            .next()
            .unwrap();
        assert!(ferrobot.contains("cargo xtask live build"));
        let images = live
            .split("name: live images")
            .nth(1)
            .unwrap()
            .split("name: live (ubuntu-latest)")
            .next()
            .unwrap();
        assert!(images.contains("vars.FERROAN_SELF_HOSTED == 'true'"));
        assert!(images.contains("github.event_name != 'pull_request'"));
        assert!(
            images.contains("github.event.pull_request.head.repo.full_name == github.repository")
        );
        assert!(images.contains("fromJSON('[\"self-hosted\",\"linux\",\"x64\",\"ferroan\"]')"));
        assert!(images.contains("|| 'ubuntu-latest'"));
        assert!(!images.contains("concurrency:"));
        assert!(!images.contains("cancel-in-progress"));
        assert!(images.contains("flock -o"));
        assert!(images.contains("${RUNNER_TEMP}/../ferroan-live-images.lock"));
        assert!(!images.contains("/tmp/ferroan-live-images.lock"));
        assert!(images.contains("RUNNER_ENVIRONMENT"));
        assert!(images.contains("runner.environment == 'self-hosted'"));
        assert!(images.contains("runner.name"));
        assert!(images.contains("rust-live-self-hosted-"));
        assert!(images.contains("rust-save:"));
        assert!(images.contains("refs/heads/main"));
        assert!(images.contains("github.event_name == 'schedule'"));
        let gate = live.split("name: live (ubuntu-latest)").nth(1).unwrap();
        assert!(gate.contains("runs-on: ubuntu-latest"));
        assert!(!gate.contains("self-hosted"));
        assert!(!gate.contains("FERROAN_SELF_HOSTED"));
        // Q793: the gate skips a draft, takes the quick path on a pull
        // request and reads the event name to tell the two paths apart.
        assert!(gate.contains(
            "if: always() && (github.event_name != 'pull_request' || !github.event.pull_request.draft)"
        ));
        assert!(gate.contains("EVENT_NAME: ${{ github.event_name }}"));
        let setup = fs::read_to_string(root.join(".github/actions/live-setup/action.yml")).unwrap();
        assert!(setup.contains("cargo xtask ci ensure-sqlite"));
        assert!(!setup.contains("apt-get"));
        // xtask links the SLua engine through ferroan-scene, so CMake must be
        // installed before the first `cargo xtask` in the setup.
        let cmake = setup
            .find("name: Install CMake and Ninja on a runner that has none")
            .unwrap();
        assert!(cmake < setup.find("cargo xtask").unwrap());
        assert!(setup.contains("cmake-$cmake_version-linux-x86_64.tar.gz"));
        assert!(setup.contains("sha256sum -c"));
        assert!(setup.contains("command -v g++"));
        assert!(!live.contains("apt-get"));
    }

    #[test]
    fn scenario_help_matches_the_lines_from_before_the_table() {
        let help = ferroan_bot::register::live_run_help();
        let expected = concat!(
            "       cargo xtask live run object-cross grid --physics basicphysics\n",
            "       cargo xtask live run object-cross grid --region ferroan --physics basicphysics\n",
            "       cargo xtask live object-cross-fixtures <capture-dir>\n",
            "       cargo xtask live run seated-cross grid --physics basicphysics\n",
            "       cargo xtask live seated-cross-fixtures <capture-dir>\n",
            "       cargo xtask live run seeded-sit grid --physics basicphysics\n",
            "       cargo xtask live seeded-sit-fixtures <capture-dir>\n",
            "       cargo xtask live run script-teleport grid --physics basicphysics\n",
            "       cargo xtask live run script-teleport grid --region ferroan\n",
            "       cargo xtask live script-teleport-fixtures <capture-dir>\n",
            "       cargo xtask live run parcel-timing grid --physics basicphysics\n",
            "       cargo xtask live run parcel-timing grid --region ferroan\n",
            "       cargo xtask live parcel-timing-fixtures <capture-dir>\n",
            "       cargo xtask live run parcel-properties grid --physics basicphysics\n",
            "       cargo xtask live run parcel-properties grid --region ferroan\n",
            "       cargo xtask live parcel-properties-fixtures <capture-dir>\n",
            "       cargo xtask live run parcel-hide grid --physics basicphysics\n",
            "       cargo xtask live run parcel-hide grid --region ferroan\n",
            "       cargo xtask live run parcel-empty|parcel-multi|parcel-lone|parcel-legacy grid --physics basicphysics\n",
            "       cargo xtask live run prim-load grid --physics basicphysics\n",
            "       cargo xtask live run store-handoff grid --physics basicphysics\n",
            "       cargo xtask live run prim-capture grid --physics basicphysics\n",
            "       cargo xtask live run prim-compressed grid --physics basicphysics\n",
            "       cargo xtask live run prim-compressed grid --region ferroan\n",
            "       cargo xtask live run prim-probes grid --physics basicphysics\n",
            "       cargo xtask live run prim-probes grid --region ferroan\n",
            "       cargo xtask live run child-view grid --physics basicphysics\n",
            "       cargo xtask live run child-view grid --region ferroan --physics basicphysics\n",
            "       cargo xtask live run child-mirror grid --physics basicphysics\n",
            "       cargo xtask live run child-teleport grid --physics basicphysics\n",
            "       cargo xtask live run child-teleport grid --region ferroan --physics basicphysics\n",
            "       cargo xtask live run prim-arrival grid --region ferroan\n",
            "       cargo xtask live run prim-arrival grid --physics basicphysics\n",
            "       cargo xtask live run material-override grid --physics basicphysics\n",
            "       cargo xtask live run material-override grid --region ferroan\n",
            "       cargo xtask live run object-properties grid --region ferroan\n",
            "       cargo xtask live run object-properties grid --physics basicphysics\n",
            "       cargo xtask live run object-culling grid --region ferroan\n",
            "       cargo xtask live run object-culling grid --physics basicphysics\n",
            "       cargo xtask live run object-culling-edge grid --region ferroan\n",
            "       cargo xtask live run object-culling-edge grid --physics basicphysics\n",
            "       cargo xtask live run rez-prim grid --region ferroan\n",
            "       cargo xtask live run rez-prim grid --physics basicphysics\n",
            "       cargo xtask live run rez-ray grid --region ferroan\n",
            "       cargo xtask live run rez-ray grid --physics basicphysics\n",
            "       cargo xtask live run perm-deny grid --region ferroan\n",
            "       cargo xtask live run perm-deny grid --physics basicphysics\n",
            "       cargo xtask live run edit-transform grid --region ferroan\n",
            "       cargo xtask live run edit-transform grid --physics basicphysics\n",
            "       cargo xtask live run edit-linkset grid --region ferroan\n",
            "       cargo xtask live run edit-linkset grid --physics basicphysics\n",
            "       cargo xtask live run bakes grid --region ferroan\n",
            "       cargo xtask live run bakes grid --physics basicphysics\n",
            "       cargo xtask live run <scenario>|all [grid] [--region ferroan] [--physics basicphysics] [--rust <service>,…] [--db sqlite|mysql|pgsql]\n",
            "       cargo xtask live run set-appearance grid --region ferroan\n",
            "       cargo xtask live run set-appearance grid --physics basicphysics\n",
            "       cargo xtask live run login grid --region ferroan\n",
            "       cargo xtask live run limits grid --region ferroan\n",
            "       cargo xtask live run caps grid [--region ferroan]\n",
            "       cargo xtask live run ferrobot [grid [--region ferroan]]\n",
            "       cargo xtask live run assets grid --region ferroan\n",
            "       cargo xtask live run <scenario>|all grid --rust assets [--db sqlite]\n",
            "       cargo xtask live run login grid --rust accounts\n",
            "       cargo xtask live run login grid --rust auth\n",
            "       cargo xtask live run login grid --rust assets,accounts\n",
            "       cargo xtask live caps-fixtures <capture-dir>\n",
            "       cargo xtask live login-fixtures <capture-dir>\n",
            "       cargo xtask live region-parity-fixtures <capture-dir>\n",
            "       cargo xtask live root-arrival-fixtures <capture-dir>\n",
            "       cargo xtask live circuit-fixtures <udp-capture>\n",
            "       cargo xtask live arrival-fixtures <udp-capture>\n",
            "       cargo xtask live trailing-fixtures <udp-capture>\n",
            "       cargo xtask live run assets --running\n",
        );
        assert_eq!(help, expected);
        let usage = super::usage();
        assert!(usage.contains(&help));
        assert!(usage.contains("cargo xtask live down\n       cargo xtask live run object-cross"));
        assert!(usage.contains(
            "cargo xtask live run assets --running\n       cargo xtask live compare <service>"
        ));
    }
}

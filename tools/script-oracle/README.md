# Script oracle

The C# harness the scripting rows compare against (P4.19, [D13](../../docs/DECISIONS.md)). It runs a real Phlox engine on a Tranquillity test scene and pumps the engine's `DoWork` by hand, so a run is deterministic. YEngine is optional.

The harness is the pin's `Tests/InWorldz.Phlox.Tests/SchedulerHarness.cs`, compiled from the task-owned clone with `TestWait.cs` and `YEngineProcessState.cs` beside it. Those three files, and `PhloxCompiler.cs` for the OSSL routing run, are MPL-2.0 (Copyright (c) 2026 Legion Builds) and are not copied into this repository. The project builds the pinned `InWorldz.Phlox`, `Phlox.ScriptEngine`, `OpenSim.Region.ScriptEngine.YEngine` and `OpenSim.Tests.Common`. Its assembly is named `InWorldz.Phlox.Tests` because `Phlox.ScriptEngine` opens its internals to that name (`StateManager.cs` 62) and the harness casts to the internal scheduler.

```sh
cargo xtask script-oracle generate
cargo xtask script-oracle verify
```

The task checks the `OpenSim-Tranquillity` pin of [REFERENCES.md](../../docs/REFERENCES.md) out under `.scratch/oracle-sources` (the shared reference checkout is only read) and builds into `.scratch/script-oracle/artifacts`. `generate` writes [fixtures/script-oracle](../../fixtures/script-oracle/README.md). `verify` runs again and fails if any file differs, or if the directory holds a file no recording set writes (other than its README). It reads at most one byte more than the generated file, so an oversized file is a mismatch and is not read whole. Ordinary CI does not run it, and it does not start a region.

Two host facts about the reference checkouts, observed on a lane host on 12 December 2026 and recorded with Q496's split. First, `FERROAN_REF` must be set when the references do not live under `$HOME/Git/reference`: `reference_root()` (`xtask/src/http_oracle.rs` 92-97, shared with this tool through `access_oracle.rs` 112) falls back to that home path when the variable is unset or empty, and `prepare_into` (`xtask/src/oracle_reference.rs` 35-36) skips a reference directory that does not exist, so a home without the directory runs the oracle with no references silently rather than failing. Second, a depth-1 shared reference checkout makes this tool's scratch clone shallow with it (`checkout_pin` clones with `--no-hardlinks --no-checkout`, `xtask/src/oracle_reference.rs` 112), and the harness's dotnet build then fails with MSB4018 errors from Nerdbank.GitVersioning, which cannot calculate the version height from a shallow clone; the repair is `git fetch --unshallow` in the reference checkout, or a full clone in its place.

## Recording sets

Each run is one recording set: a subclass of `RecordingSet` ([RecordingSet.cs](RecordingSet.cs)) in its own file under [Sets/](Sets), nested in the `partial` `Program` class so it can use the shared helpers in [Program.cs](Program.cs) and [EventTap.cs](EventTap.cs). Nothing lists the sets: `RecordingSet.Discover` finds every concrete subclass by reflection and the tool runs them in ordinal order of `Name`, each on its own harness. A set named `<set>` writes `<set>.txt` (its `Record` result), the files its `Inputs` list (its script, a case list), and `<set>.sha256`, the SHA-256 of `<set>.txt` alone (Q432). Two sets with one name, or two sets that write one file, fail the run.

To add a set (a P4.19x oracle row, or a function row's recording):

1. Add `Sets/<Name>.cs` with `private sealed class <Name>Set : RecordingSet` inside `internal static partial class Program`, its `Name`, its `Record` and its `Inputs`, and the run itself beside them. The file's header comment says what the recording holds and how its lines read; that is the set's documentation, so this README and the fixtures README are not edited per set. Pin any asset or item id the recording names to a value no other set uses, and give every **section** of one set its own key too: the loader's bytecode cache is a file keyed on the asset id under a folder every harness of this assembly shares (`SchedulerHarness.cs`'s `BytecodeDirForCaller`, `PhloxScriptLoader.cs`'s `TryStartFromDiskCache`), which `PerformLoad` tries before it compiles, so a section that rez's on an earlier section's key starts the earlier section's compiled script and never sees its own source — which is what Q546's first generate run recorded, its `stamps` section answering the gated script's two lines.
2. Run `cargo xtask script-oracle generate`. Only the new set's files appear in `git status`; every other set's files must stay byte-identical.
3. The Rust replay test reads `fixtures/script-oracle/<set>.txt` and checks it against `<set>.sha256`, in the row's own module or in its own file under `crates/ferroan-scripting/tests/`. `tests/script_oracle_digests.rs` covers the new digest without an edit.

What each set records, and the row that recorded it: one file per set under [entries/](entries/), each named for the set; a new set adds its own file there and edits no other entry or this file. The count and the whole list are at the end of this section, where a new set adds one name and nowhere else.

To record with YEngine registered first, as on a region running both engines, run the built tool with `--yengine` after `generate` or `verify` has built it:

```sh
dotnet run -c Release --no-build --project tools/script-oracle/ScriptOracle.csproj \
  -p:FerroanRef=$PWD/.scratch/oracle-sources -p:UseArtifactsOutput=true \
  -p:ArtifactsPath=$PWD/.scratch/script-oracle/artifacts/ \
  -- verify $PWD/fixtures/script-oracle --revision <pin> --yengine
```

The shipped `DefaultScriptEngine` is Phlox, so every script still runs on Phlox and the files must not change.

<!-- ferroan-fold:begin recording-sets -->
The recordings for P4.5 through P4.13d, P4.20, P4.21 and P4.23 (P4.19a through P4.19o) add their own sets to this tool, each in its own file under `Sets/`. Every set the tool writes is named here, ninety-two in all: `bot` (Q548), `default`, `flood`, `link` (P4.19e), `detect` (P4.19a), `listens` (P4.19c), `strings`, `overflow`, `reset`, `permissions` (P4.19h), `int`, `int-kill` (P4.F1.2), `parsestring2list` (P4.F2.8), `mindelay` (P4.19f), `timers` (P4.19b), `vec` (P4.F1.3), `json`, `json-lone-surrogate-get`, `json-lone-surrogate-list` (P4.F2.6), `json-set` (P4.F2.7), `rot` (P4.F1.5), `scale` (Q432c, Q498), `gltf` (Q505), `ossl` (Q418), `sensors` (P4.19d), `rsa-colour` (P4.F1.10), `formatstrings` (P4.F1.13b, Q348), `listmatch` (P4.F2.9), `hash`, `hash-lone-surrogate` (P4.F1.9, Q590), `service` (P4.19n), `variables` (P4.19i), `base64` (P4.F1.8), `permrestore` (P4.19l), `damage` (Q572), `random` (P4.F1.6), `stats` (P4.F2.4b, Q358), `local-time` (P4.G27.11, Q567), `time` (P4.G12.13, Q510), `plugins` (P4.19k), `ossl-aes` (P4.F1.15, Q353), `gamecontrol` (Q481), `list-edit` (P4.F2.2), `ground` (Q457), `list-search` (P4.F2.3), `inertia` (P4.G18.1, Q530), `keyframed` (Q470), `remote-data` (P4.G5.1, Q443), `text` (P4.G12.9, Q506), `restoredqueue` (P4.19j), `regex-calls` (Q347), `url` (P4.F3.9), `numeric` (P4.F1.11, Q345), `primurl` (P4.G10.6, Q492), `creation` (P4.G23.1, Q546), `ossl-info` (P4.G18.2, Q531), `touchcollision` (P4.19m), `sleeps` (P4.19o), `animation` (P4.G9.2, Q476), `object-animation` (P4.G9.3, Q477), `objectdetails` (P4.G12.2, Q496), `listtext` (P4.F2.5, Q359), `sort` (P4.F2.4, Q357), `region-identity` (P4.G7.7, Q459), `service-email` (P4.21a, Q273a), `snapshot` (P4.24c, Q279), `remote-load` (P4.G6.6, Q452), `notecard` (P4.F3.11, Q375), `speed` (P4.G18.4, Q533), `instant-message` (P4.F3.5, Q369), `make-notecard` (P4.G19.3, Q537), `simulator-data` (P4.G7.8, Q460), `grid-info` (P4.G22.1, Q544), `position` (P4.G12.3, Q497), `scriptaccounting` (P4.G12.2a, Q772), `detected-pose` (P4.G11.2, Q494), `lookat` (P4.G8.4, Q467), `onrez` (P4.G6.4b, Q450b), `inventory-names` (P4.G19.1, Q535), `whisper-say-shout` (P4.F3.1, Q364), `inventory` (P4.G6.1, Q447), `script-rez` (P4.G6.4d, Q450d), `save-appearance` (P4.G14.5, Q515), `texture-animation` (Q432d, need 1's worked example), `draw` (Q432d, need 2's worked example), `pen-color` (Q432d, need 3's worked example), `link-inventory` (Q432d, need 4's worked example), `changed` (Q432d, need 5's worked example), `phlox-envelope` (P4.15, Q252), `colour` (Q499), `plainstrings` (P4.F1.12, Q346) and `cast-ray` (P4.G8.8, Q471).
<!-- ferroan-fold:end recording-sets -->


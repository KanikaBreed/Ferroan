# YEngine value oracle

This program calls the pinned `SendArrays` and `RecvArrays` and writes `fixtures/yengine-values`. `cargo xtask yengine-values generate` builds it and writes that fixture. `cargo xtask yengine-values verify` builds it again and diffs the fixture. `cargo xtask yengine-values write-check` also uses its `--receive` mode. Neither command is part of `cargo xtask check`.

The `--receive` mode hands bytes another program wrote to the pin's `RecvArrays`: `dotnet YEngineValuesOracle.dll --receive <written-directory> <output-directory>`. The written directory holds `written.json`, rows of `{name, lead, refusal, hex}`; the output directory gets `received.json`, one `{name, text}` per row, the text `RecvArrays` printed or `refused <type>` for a row marked `refusal`. A row the pin does not treat the way the row says fails the run, the way capture mode does. `write-check` fills the written directory from `crates/ferroan-scripting/tests/migrate_write.rs` and diffs the texts with `fixtures/yengine-values/cases.json`.

The receive input is bounded before the allocation: the manifest at 64 MiB (`yengine.values-file-bytes`, [LIMITS.md](../../docs/LIMITS.md)) read from one open stream that stops at the cap, so a file that grows while it is read cannot push the bytes past the bound, the case count at 64 with the parse stopping at the 65th row before that row is allocated, and each case's hex at twice the 8 MiB snapshot cap (`yengine.migrate-bytes`) before `Convert.FromHexString`. A manifest past a bound fails the run with the bound named. A row that is null or has no `name` or no `hex` field fails the run before it is measured or decoded, the way an empty manifest does.

YEngine calls `Microsoft.Extensions.Logging` without a package reference of its own. `Logging.props` adds that package for the YEngine project only. Copy it to `$(MSBuildUserExtensionsPath)/<MSBuildToolsVersion>/Imports/Microsoft.Common.props/ImportBefore/Logging.props` and pass `ImportUserLocationsByWildcardBeforeMicrosoftCommonProps=true`. Point `MSBuildUserExtensionsPath` and `ArtifactsPath` at a scratch directory. `UseArtifactsOutput=true` keeps the pin free of `bin` and `obj`.

```
dotnet build tools/yengine-values-oracle/YEngineValuesOracle.csproj -c Release -m:1 \
  -p:UseArtifactsOutput=true -p:ArtifactsPath=$SCRATCH/artifacts/ \
  -p:GeneratePackageOnBuild=false -p:ContinuousIntegrationBuild=true \
  -p:UseSharedCompilation=false -p:TreatWarningsAsErrors=false \
  -p:NBGV_SetCloudBuildVersionVars=false \
  -p:ImportUserLocationsByWildcardBeforeMicrosoftCommonProps=true \
  -p:MSBuildUserExtensionsPath=$SCRATCH/msbuild
```

The project also references `OpenSim.Region.ScriptEngine.Shared.dll` from `$(ArtifactsPath)`. That file is produced while this same build compiles YEngine, so `ArtifactsPath` has to be set. A direct project reference to the Shared library rebuilds it outside YEngine's import graph.

The built program takes the output directory. It writes `cases.json` and `digest.json`. The runtime must report `10.0.14`. A direct run uses `FERROAN_REF`, or `~/Git/reference` when that variable is unset. The checkout must be the pin in [REFERENCES.md](../../docs/REFERENCES.md), and `git status --porcelain` must be empty.

The instance is allocated without running the script constructor. `glblVars` is a new `XMRInstArrays`. The private migration dictionaries are created from the field types. `SendArrays` writes the eleven slots. Reception uses a fresh `XMRInstArrays`, sets `heapLimit` to `int.MaxValue` through reflection, and calls `RecvArrays` once. When that throws, the row text is `refused` and the exception type. Otherwise the text is the eleven `iar*` fields: print ids follow the first time a string, list or array is printed, a list's backing array is not its own node, and `LSLInteger` and `LSLFloat` print as `(lslint ...)` and `(lslfloat ...)`. `after-empty` calls `SendObjValue` on an empty `object[]` before `SendArrays`, and `lead` records that one value. A self-referential `object[]` is not sent through `RecvArrays`, because `HeapTrackerObject.Size` does not return (TB245). Ferroan refuses that stream (D154).

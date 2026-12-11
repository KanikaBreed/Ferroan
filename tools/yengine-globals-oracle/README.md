# YEngine globals oracle

This program calls the pinned YEngine compiler, `SendArrays` and `RecvArrays` and writes `fixtures/yengine-globals`. `cargo xtask yengine-globals generate` builds it and writes that fixture. `cargo xtask yengine-globals verify` builds it again and diffs the fixture. Neither command is part of `cargo xtask check`.

YEngine calls `Microsoft.Extensions.Logging` without a package reference of its own. `Logging.props` adds that package for the YEngine project only. Copy it to `$(MSBuildUserExtensionsPath)/<MSBuildToolsVersion>/Imports/Microsoft.Common.props/ImportBefore/Logging.props` and pass `ImportUserLocationsByWildcardBeforeMicrosoftCommonProps=true`. Point `MSBuildUserExtensionsPath` and `ArtifactsPath` at a scratch directory. `UseArtifactsOutput=true` keeps the pin free of `bin` and `obj`.

```
dotnet build tools/yengine-globals-oracle/YEngineGlobalsOracle.csproj -c Release -m:1 \
  -p:UseArtifactsOutput=true -p:ArtifactsPath=$SCRATCH/artifacts/ \
  -p:GeneratePackageOnBuild=false -p:ContinuousIntegrationBuild=true \
  -p:UseSharedCompilation=false -p:TreatWarningsAsErrors=false \
  -p:NBGV_SetCloudBuildVersionVars=false \
  -p:ImportUserLocationsByWildcardBeforeMicrosoftCommonProps=true \
  -p:MSBuildUserExtensionsPath=$SCRATCH/msbuild
```

The project also references `OpenSim.Region.ScriptEngine.Shared.dll` from `$(ArtifactsPath)`. That file is produced while this same build compiles YEngine, so `ArtifactsPath` has to be set. A direct project reference to the Shared library rebuilds it outside YEngine's import graph.

The built program takes the output directory. It writes `cases.json`, `digest.json` and `objects/all-types.yobj`. The runtime must report `10.0.14`. A direct run uses `FERROAN_REF`, or `~/Git/reference` when that variable is unset. The checkout must be the pin in [REFERENCES.md](../../docs/REFERENCES.md), and `git status --porcelain` must be empty.

The instance is allocated without running the script constructor. `glblVars` is a new `XMRInstArrays`. The private migration dictionaries are created from the field types. `SendArrays` writes the eleven slots. Reception uses a fresh `XMRInstArrays`, sets `heapLimit` to `int.MaxValue` through reflection, and calls `RecvArrays` once. The instance type registers the LSL API field and the method and constant tables before the compile, because the case script calls `llSay`, `llGetListLength` and `llList2String`; the compiled code never runs here. The held text is one line per named global the compiled object records: the value `RecvArrays` left at its slot, printed with the values oracle's node forms, where a `double`, a vector component and a rotation component print as their raw bits. The say is the text the case script records once those values are its globals, computed from the held values: the float, vector and rotation entries are the script's own f32 comparisons against the literals the snapshot holds. The held float, vector and rotation values differ from those literals at f64 precision while rounding to them at f32, so a load path that does not round the held values to the literals' f32 would compare unequal and record 0; the held text shows the f64 the script never saw.
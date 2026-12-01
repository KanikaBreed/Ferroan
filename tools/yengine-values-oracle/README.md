# YEngine value oracle

This program calls the pinned `SendArrays` and `RecvObjValue` and writes `fixtures/yengine-values`. It is not part of `cargo xtask check`.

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

The instance is allocated without running the script constructor. `glblVars` is a new `XMRInstArrays`. The private migration dictionaries are created from the field types. `SendArrays` writes the eleven slots. Eleven `RecvObjValue` calls read them back. The text is that received graph: print ids follow the first time a string, list or array is printed, and a list's backing array is not its own node.

# Sky and water oracle

Records what Pin10's `SkyData` (`Source/OpenSim.Framework/ViewerSky.cs`) and `WaterData` (`Source/OpenSim.Framework/ViewerWater.cs`) do, through `ViewerEnvironment`'s four angle statics (`AzAlToRot`, `convertFromAngles`, `Xrot`, `convertToAngles`) and `Util.AddToGatheredIds`. It builds six frames — four sky and two water: the default, one with every field set to a distinct value, and two whose rotations are not unit — writes each through `ToOSD`, `ToWLOSD` and `GatherAssets`, and makes 38 single reads: a fresh frame, one body the pin produced or a hand-built one, and the fields, the notation written back and the exception the call threw. It does not start a region, an HTTP server or the live harness. It is not part of `cargo xtask check`.

`SkyData`'s six texture ids (126–131) are declared without an access modifier, so the fixed frame sets them and the dump reads them through reflection. The fixed sky leaves `rainbow_id` zero and the fixed water leaves `transpTexture` at `UUID.Zero`, which is how `GatherAssets` skips an id. `AssetType.Texture` is recorded as `(sbyte)AssetType.Texture` from the NuGet package rather than from the pin's tree, because the enum lives in `OpenMetaverse.Types`.

Each read starts from a fresh frame, the way `ViewerDaycycle.replaceSkyFromOSD` (164) and `replaceWaterFromOSD` (139) do, so the fields a read leaves are the pin's defaults plus what the body wrote. The asset form is called through an explicit `(OSDMap)` cast, as the caller makes; the WindLight form takes the `OSD` and dereferences it, so a body that is not a map is a `NullReferenceException` the recording keeps. A `FormatException`'s own message names the cast the pin performed, which is why `normScale` in the water WindLight body is `Invalid Vector3` while `ambient` in the sky one is `Invalid Vector4`.

```sh
cargo xtask skywater generate
cargo xtask skywater verify
```

Observations are committed in [fixtures/skywater](../../fixtures/skywater/README.md). The build uses `.scratch/oracle-sources` and `.scratch/skywater-oracle/artifacts`; the reference checkout is not modified. `FerroanRef` has to name a checkout whose history Nerdbank.GitVersioning can walk for the version height: the shared `~/Git/reference` is depth-1, so a task clone made from it fails the `OpenSim.Framework` build with "Shallow clone lacks the objects required to calculate version height". [The inventory oracle's README](../inventory-oracle/README.md) names the two steps that fix it, and this tool needs the same two.

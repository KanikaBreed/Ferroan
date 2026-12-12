# Region-info write oracle

`cargo xtask region-write generate` writes [fixtures/region-write](../../fixtures/region-write/README.md). `cargo xtask region-write verify` repeats the observations and checks the digest and the pin. The runner builds the pinned `OpenSim.Framework`, `OpenSim.Services.Interfaces`, `OpenSim.Region.Framework`, `OpenSim.Region.CoreModules`, `OpenSim.Region.ClientStack.LindenUDP` and `OpenSim.Tests.Common` from a clean scratch checkout at the revision in [REFERENCES.md](../../docs/REFERENCES.md), against the `nini-core` 0.9.2.16 and `UtopiaSkye.OpenMetaverse` 1.2.9 packages Tranquillity ships. The reference checkout is not modified.

The observations run the pin's own code on the pin's own assemblies:

- The coercion tables call `AsBoolean`, `AsInteger` and `AsReal` directly on the `OSD` types the NuGet package provides — the assembly the pin links, which the source tree at libopenmetaverse `a3596616` does not fully describe (the `OSDString` overrides differ; [docs/found/Q616.md](../../docs/found/Q616.md) records the rows that refute the source copy). The string rows carry both parse stages the assembly's `Double.TryParse` runs: the number grammar's white set, and the symbol retry it hands a failed grammar — the padded `NaN` words and the en-US infinity symbol U+221E, signed — on `value.Trim()`, the Unicode white set.
- The conversion rows run the same `Convert` calls the pin makes on the (260) message at `LLClientView.cs` 11036-11038 — the nested `ToInt16(ToDecimal(s, en-US))` pair, the float cast of the decimal parse and the single-argument `ToInt16` — on the `i16` boundary set, the grammar rows and the range-throw runs, the trailing-sign rows (`NumberStyles.Number`'s `AllowTrailingSign` on the decimal parse, refused by the `Integer` and `Float | AllowThousands` styles), and the unicode rows, which record the non-ASCII digit families and the white set U+0009 through U+000D and U+0020 — the two the parsers skip and the four they refuse — on every path.
- The param260 rows run the two client-stack helpers the (260) parameter decode goes through: `Utils.BytesToString` from the `UtopiaSkye.OpenMetaverse` assembly on the empty field, the trailing and embedded NULs, a UTF-8 pair and an invalid sequence, and the private static `LLClientView.convertParamStringToBool` through reflection on the accepting and rejecting forms.
- The cap rows run the real `EstateManagementModule.SetRegionInfobyCap` on a fresh `RegionSettings` per case, on a scene from `SceneHelpers.SetupScene`, with `RegionInfo.AgentCapacity` set to 100 and the estate owner and manager written into the estate settings.
- The handler rows invoke the private `EstateSetRegionInfoHandler` through reflection, the same fresh-settings pattern.
- The gate rows call the real `Scene.Permissions.CanIssueEstateCommand` behind the registered `DefaultPermissionsModule`.
- The sniff rows call `OSDParser.Deserialize(Stream)` on hand-written forms and on the bytes the pin's own serializers produce, and record the header bytes themselves.

Harness choices that keep the recording reproducible:

- The culture is pinned to en-US for the run: the pin's String coercions parse under the current culture, and the fixture records one culture's behaviour.
- The working directory is set to the application's base directory before the scene is built: the test scene's service connectors load plugin dlls by bare name, which `LoadFrom` resolves from the working directory.
- The scene has no clients and no covenant subscriber, so the fan-out, the save event and `TriggerRegionInfoChange`'s only subscriber are the no-ops they are on a region no viewer has joined, and the snapshots record only what the write assigned.
- A coercion that throws escapes the call; the row records the exception type and the settings as they stand, which is the half-write the pin leaves behind.

`Program.cs` is new Ferroan code; no C# source is copied.
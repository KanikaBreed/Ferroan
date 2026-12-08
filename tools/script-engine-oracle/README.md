# Script engine oracle

`cargo xtask script-engine generate` writes [fixtures/script-engine](../../fixtures/script-engine)
(`cases.json` and `digest.json`). `cargo xtask script-engine verify` rebuilds
them at the pin and requires the same bytes. The command is not part of
`cargo xtask check`.

The tool compiles the pinned `Source/OpenSim.Framework/ScriptCompileTarget.cs`
as shipped, so the engine-choice flag decode is the real `ScriptEngineChoices`
table, `FromFlags`, `NameFor` and `WithChoice`, and the real
`ScriptCompileTargets.FromFlags` and `WithTarget`. That file is self-contained
(System only), so it compiles on its own; the tool does not reference the whole
`OpenSim.Framework` project. The one package it references is the pinned
decoder: the raw-byte cases go through the `Utils.BytesToString` the rez path
runs on the script asset (`SceneObjectPartInventory.cs` 553), which lives in
`UtopiaSkye.OpenMetaverse.Types` 1.2.9 — the version the pin's
`Directory.Build.props` references (libopenmetaverse `UtilsConversions.cs`
1894–1902: one trailing NUL stripped, then `Encoding.UTF8.GetString` replacing
ill-formed bytes). The package is not copied into this repository, and the
`UUID` the rig names is that package's own.

The routing is the pinned resolver itself, not a mirror of it.
`PinnedResolver.cs` carries `ResolveScriptEngine`,
`AnotherEngineHoldsSavedState` and `HasHeaderAlias` verbatim from
`Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs` (108–202,
243–252 and 254–265) with the original BSD notice, over a stub rig that hands
them controlled engine lists. Before a single case is generated, `VerifyPinned`
reads the pinned `Scene.Inventory.cs` and requires each verbatim block to appear
in it ordinally, so the expected routes can only come from the pinned code at
the pinned revision; a block the pin does not carry fails the run. The rig then
runs the two engines Ferroan's routing considers, YEngine and Phlox, in the
registration order each case names. Step 1 (the viewer compile target) selects
nothing because neither engine accepts a target, and step 5 (`ClaimsScript`)
selects nothing because Phlox returns false and YEngine does not implement
`IScriptEngineSelection`. The rig is checked against the pinned expectations in
`Tests/OpenSim.Region.Framework.Tests/Scenes/Tests/ScriptEngineChoiceSelectionTests.cs`
(`ASavedEnginePicksTheEngineAheadOfTheFirstLine` and
`ASavedEngineThatIsNotLoadedFallsThroughToTheFirstLineAndTheDefault`); a
disagreement fails the run.

`cases.json` records, for each case, the source, the item flags, the configured
default engine, which engines are loaded and hold saved state, the registration
order the loaded engines were stacked in (`module_order`), and the engine
`ResolveScriptEngine` gives. The saved-state tie cases (`saved_state_tie_*`)
exercise the registration order: with an unavailable default and both engines
holding state, the engine registered first takes the script, as the pin iterates
`RequestModuleInterfaces` rather than a fixed order. Seven raw-byte cases
(`raw_bytes_*`) also carry the asset's bytes as lowercase hex (`source_hex`)
and the string the pinned `Utils.BytesToString` decoded them to: the replacement
after the colon names YEngine; the replacement before the name matches no
engine; the same bytes on a region whose default names no loaded engine reach no
engine at all — which they would not have done had the byte decoded to nothing
and left the name "YEngine"; valid multi-byte UTF-8 keeps the header check's
character count; a trailing NUL is the one the pinned decode strips; and two
put NEL (U+0085) beside the engine name — the pinned `String.Trim`/`TrimEnd`
treat it as whitespace, so the header still names its engine. The
Rust test compares its own decode against the captured string and routes the
bytes, so the decoding is the pinned runtime's, not an assumption. `digest.json`
carries the revision and the SHA-256 of `cases.json`. Ferroan's
`ferroan-scripting` routing port (`crates/ferroan-scripting/src/routing.rs`) is
compared against these cases; its own tests do not run this tool. The fixture is
generated at the pin in [REFERENCES.md](../../docs/REFERENCES.md), which is
Pin10 `7dbaf74dd6` for everything but the Jolt oracles.
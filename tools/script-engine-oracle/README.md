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
`OpenSim.Framework` project.

The routing steps mirror `Scene.ResolveScriptEngine`
(`Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs` 108–202) over the
two engines Ferroan's routing considers, YEngine and Phlox, stacked in that
order as the selection tests stack them. Step 1 (the viewer compile target)
selects nothing because neither engine accepts a target, and step 5
(`ClaimsScript`) selects nothing because Phlox returns false and YEngine does
not implement `IScriptEngineSelection`; the comments in `Program.cs` mark both.
Before its output becomes a fixture, the harness is checked against the pinned
expectations in
`Tests/OpenSim.Region.Framework.Tests/Scenes/Tests/ScriptEngineChoiceSelectionTests.cs`
(`ASavedEnginePicksTheEngineAheadOfTheFirstLine` and
`ASavedEngineThatIsNotLoadedFallsThroughToTheFirstLineAndTheDefault`); a
disagreement fails the build.

`cases.json` records, for each case, the source, the item flags, the configured
default engine, which engines are loaded and hold saved state, and the engine
`ResolveScriptEngine` gives. `digest.json` carries the revision and the SHA-256
of `cases.json`. Ferroan's `ferroan-scripting` routing port
(`crates/ferroan-scripting/src/routing.rs`) is compared against these cases;
its own tests do not run this tool. The fixture is generated at the pin in
[REFERENCES.md](../../docs/REFERENCES.md), which is Pin10 `7dbaf74dd6` for
everything but the Jolt oracles.
# Script oracle

The C# harness the scripting rows compare against (P4.19, [D13](../../docs/DECISIONS.md)). It runs a real Phlox engine on a Tranquillity test scene and pumps the engine's `DoWork` by hand, so a run is deterministic. YEngine is optional.

The harness is the pin's `Tests/InWorldz.Phlox.Tests/SchedulerHarness.cs`, compiled from the task-owned clone with `TestWait.cs` and `YEngineProcessState.cs` beside it. Those three files are MPL-2.0 (Copyright (c) 2026 Legion Builds) and are not copied into this repository. The project builds the pinned `InWorldz.Phlox`, `Phlox.ScriptEngine`, `OpenSim.Region.ScriptEngine.YEngine` and `OpenSim.Tests.Common`. Its assembly is named `InWorldz.Phlox.Tests` because `Phlox.ScriptEngine` opens its internals to that name (`StateManager.cs` 62) and the harness casts to the internal scheduler.

```sh
cargo xtask script-oracle generate
cargo xtask script-oracle verify
```

The task checks the `OpenSim-Tranquillity` pin of [REFERENCES.md](../../docs/REFERENCES.md) out under `.scratch/oracle-sources` (the shared reference checkout is only read) and builds into `.scratch/script-oracle/artifacts`. `generate` writes [fixtures/script-oracle](../../fixtures/script-oracle/README.md). `verify` runs again and fails if any file differs. It reads at most one byte more than the generated file, so an oversized file is a mismatch and is not read whole. Ordinary CI does not run it, and it does not start a region.

It records three runs:

- **The default script.** `Constants.DefaultScriptText` is rezzed into a prim named `Prim` (id `…1111`, owner `…2222`, at 12.5, 40, 23) with the pin's `ChatModule` on the scene. One viewer stands 10 m away, another far away. The tool pumps the loader and the execution scheduler in turn. Between the two it reads the posts waiting for the script and wraps each event's `Completed`, which the scheduler calls once when the handler finished or the event was dropped. It writes the events in order, the say (channel and bytes), every `SendChatMessage` each viewer's `TestClient` received, the datagram the pin's `LLClientView.SendChatMessage` makes of each of those calls, and the queue left over. `TestClient` only takes the arguments, so each call is handed to a real `LLClientView` on a fresh `LLUDPClient` (sequence 1) and the datagram is read back from a loopback socket. An event that runs without passing that tap stops the run.
- **The flood.** A script sleeps in `state_entry` (`llSleep(600)`) with `touch_start`, `timer` and `on_rez` handlers. The tool posts 70 events to it through the scheduler's `PostEvent`: 30 `touch_start`, a `timer`, 34 `touch_start`, an `on_rez`, two `touch_start`, a `timer` and a `touch_start`. One `DoWork` takes them in while the script stays asleep. The tool writes whether each post was queued or dropped and the script's own queue (`RuntimeState.EventQueue`), front first.
- **Random numbers and keys (P4.F1.6, Q340).** The verdict script (`random.lsl`) exercises `llFrand`, `llGenerateKey`, `iwIntRand`, `iwIntRandRange` and `iwFrandRange` and says one line per case in a single `llSay`: the case name, the type word (`llGetListEntryType`'s numbering, 1 int, 2 float, 4 key — the SLua engine answers with the same numbers), and the range or equal-bound verdict. Every line is deterministic although the values are not: `llFrand(0)` is zero, the equal-bound forms return the bound, `iwIntRandRange(-2147483648, 2147483647)` returns `-2147483648` (`Random.Next` takes equal bounds), and every range check is inclusive. `random.slua` is its SLua twin, which the Rust consumer runs — an LSL script cannot call an `iw*` name. The tool checks the say against the fourteen expected lines and stops the run on any disagreement. Then the throw script (`random-throw.lsl`, rezzed with both ids pinned, `…5555` and `…6666`) runs `iwIntRandRange(0, 2147483647)`, whose `max + 1` wraps to `int.MinValue` and makes `Random.Next` throw: recorded are the say before the throw, the shout on `DEBUG_CHANNEL` (2147483647) with its full text, and the killed run state. No random value is recorded; the row compares the range, the type and the equal-bound result, not bits.

To record with YEngine registered first, as on a region running both engines, run the built tool with `--yengine` after `generate` or `verify` has built it:

```sh
dotnet run -c Release --no-build --project tools/script-oracle/ScriptOracle.csproj \
  -p:FerroanRef=$PWD/.scratch/oracle-sources -p:UseArtifactsOutput=true \
  -p:ArtifactsPath=$PWD/.scratch/script-oracle/artifacts/ \
  -- verify $PWD/fixtures/script-oracle --revision <pin> --yengine
```

The shipped `DefaultScriptEngine` is Phlox, so both scripts still run on Phlox and the files must not change.

The recordings for P4.5 through P4.13d, P4.20, P4.21 and P4.23 (P4.19a through P4.19o) add their own runs to this tool.

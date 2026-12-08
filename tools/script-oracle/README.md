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
- **The detect record (P4.19a).** P4.5's script is rezzed into the same fixed prim, and a presence the scene knows touches it through the scene's own grab path: `EventManager.TriggerObjectGrab` into the engine's `OnObjectGrab`, so `BuildTouchDetectParams` and `ConvertDetectParams` build the detect record themselves. The grab carries surface data (face 2, ST (0.25, 0.75, 0), UV (0.5, 0.25, 0)). The script reads index 0 of the record, says what its getters returned, and messages itself with `llMessageLinked`; the link message arrives with the empty detect array the engine gives it, and the script reads index 0 of that, which is out of range. The tool waits for each post to land on the scheduler's pending queue before any `DoWork`, so the tap wraps every event before the scheduler runs it. It writes the events in order, each posted event's detect records (key, owner, group, link number, touch face, touch ST and touch UV), the script's `said` lines, and the queue left over.

To record with YEngine registered first, as on a region running both engines, run the built tool with `--yengine` after `generate` or `verify` has built it:

```sh
dotnet run -c Release --no-build --project tools/script-oracle/ScriptOracle.csproj \
  -p:FerroanRef=$PWD/.scratch/oracle-sources -p:UseArtifactsOutput=true \
  -p:ArtifactsPath=$PWD/.scratch/script-oracle/artifacts/ \
  -- verify $PWD/fixtures/script-oracle --revision <pin> --yengine
```

The shipped `DefaultScriptEngine` is Phlox, so every script still runs on Phlox and the files must not change.

The recordings for P4.6 through P4.13d, P4.20, P4.21 and P4.23 (P4.19b through P4.19o) add their own runs to this tool; P4.19a's detect recording is the third run above.

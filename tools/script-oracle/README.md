# Script oracle

The C# harness the scripting rows compare against (P4.19, [D13](../../docs/DECISIONS.md)). It runs a real Phlox engine on a Tranquillity test scene and pumps the engine's `DoWork` by hand, so a run is deterministic. YEngine is optional.

The harness is the pin's `Tests/InWorldz.Phlox.Tests/SchedulerHarness.cs`, compiled from the task-owned clone with `TestWait.cs` and `YEngineProcessState.cs` beside it. Those three files are MPL-2.0 (Copyright (c) 2026 Legion Builds) and are not copied into this repository. The project builds the pinned `InWorldz.Phlox`, `Phlox.ScriptEngine`, `OpenSim.Region.ScriptEngine.YEngine` and `OpenSim.Tests.Common`. Its assembly is named `InWorldz.Phlox.Tests` because `Phlox.ScriptEngine` opens its internals to that name (`StateManager.cs` 62) and the harness casts to the internal scheduler.

```sh
cargo xtask script-oracle generate
cargo xtask script-oracle verify
```

The task checks the `OpenSim-Tranquillity` pin of [REFERENCES.md](../../docs/REFERENCES.md) out under `.scratch/oracle-sources` (the shared reference checkout is only read) and builds into `.scratch/script-oracle/artifacts`. `generate` writes [fixtures/script-oracle](../../fixtures/script-oracle/README.md). `verify` runs again and fails if any file differs. It reads at most one byte more than the generated file, so an oversized file is a mismatch and is not read whole. Ordinary CI does not run it, and it does not start a region.

It records four runs:

- **The default script.** `Constants.DefaultScriptText` is rezzed into a prim named `Prim` (id `…1111`, owner `…2222`, at 12.5, 40, 23) with the pin's `ChatModule` on the scene. One viewer stands 10 m away, another far away. The tool pumps the loader and the execution scheduler in turn. It wraps each event's `Completed`, which the scheduler calls once when the handler finished or the event was dropped: the posts waiting for the script are read between the two schedulers, and the scheduler's work-arrived callback is wrapped too, so an event posted inside a pass — a timer wake posts its event in `CheckSleepingScripts` and the same pass delivers it — is wrapped the moment it is posted. It writes the events in order, the say (channel and bytes), every `SendChatMessage` each viewer's `TestClient` received, the datagram the pin's `LLClientView.SendChatMessage` makes of each of those calls, and the queue left over. `TestClient` only takes the arguments, so each call is handed to a real `LLClientView` on a fresh `LLUDPClient` (sequence 1) and the datagram is read back from a loopback socket. An event that runs without passing that tap stops the run.
- **The flood.** A script sleeps in `state_entry` (`llSleep(600)`) with `touch_start`, `timer` and `on_rez` handlers. The tool posts 70 events to it through the scheduler's `PostEvent`: 30 `touch_start`, a `timer`, 34 `touch_start`, an `on_rez`, two `touch_start`, a `timer` and a `touch_start`. One `DoWork` takes them in while the script stays asleep. The tool writes whether each post was queued or dropped and the script's own queue (`RuntimeState.EventQueue`), front first.
- **Reset and state change (P4.19g).** Four scripts, each on its own harness, driven by lines of chat on channel 7 and by posted `touch_start` events, with the engine clock the pin's test seam (`Clock.SetSourceForTesting`) frozen and moved by hand, so every sleep, timer wake and the throttle's one-second period are exact. The chat throttle is off, so only the reset throttle can put a script to sleep, and the per-script listen-event cap is off, so no driving line is refused. The four sections: a state change posts `state_exit` then `state_entry` and clears the queue with touches waiting on it and the listens (`PhloxExecutionScheduler.OnStateChange`, `RuntimeState.StateChangePrep`); a timer carries into a new state that has `timer()` and is not re-armed into one that has none (`FindEventHandler`, `CheckAndResetTimer`, `UnregisterFromNotifications`), and each tick's handler is captured as it runs inside the pass that woke it, with its place in the event trace on each side of the two state changes required; a reset does not keep globals and clears the queue (`LSLSystemAPI.OnScriptReset`, `PhloxExecutionScheduler.ResetNow`, `RuntimeState.Reset`); and the sixth reset in one frozen clock second sleeps 5 s with exactly one warning on the debug channel, counted in the recording (`LSLSystemAPI.ThrottleScriptResets`). Each section asserts the behavior before it records what the engine did. The four scripts are written to [reset.lsl](../../fixtures/script-oracle/README.md), each behind a `// == <name> ==` marker line.
- **The permission grants (P4.19h).** A script calls `llTakeControls` with the mask empty — the pin refuses it and shouts the denial on DEBUG_CHANNEL — reads the mask, and asks its owner for `PERMISSION_TAKE_CONTROLS` with `llRequestPermissions`. The owner stands in the scene as a resident, so the pin hooks the owner's client and sends the question; the tool waits for the `TestClient` to record it, then answers with exactly what was asked through `FireScriptAnswer`, the viewer's ScriptAnswerYes path, so the pin grants the bit and posts `run_time_permissions`. The handler calls `llTakeControls` again; with the bit set the call proceeds and writes the Control record (`RuntimeState.MiscAttr.Control`). The tool writes the events, the script's own mask reads and the pin's denial, the question and answer, that Control record, the granter the engine noted for the answer in the script's state (`NoteItemGrant`, not the recorder's constant), and the queue left over.

To record with YEngine registered first, as on a region running both engines, run the built tool with `--yengine` after `generate` or `verify` has built it:

```sh
dotnet run -c Release --no-build --project tools/script-oracle/ScriptOracle.csproj \
  -p:FerroanRef=$PWD/.scratch/oracle-sources -p:UseArtifactsOutput=true \
  -p:ArtifactsPath=$PWD/.scratch/script-oracle/artifacts/ \
  -- verify $PWD/fixtures/script-oracle --revision <pin> --yengine
```

The shipped `DefaultScriptEngine` is Phlox, so every script still runs on Phlox and the files must not change.

The recordings for P4.5 through P4.13d, P4.20, P4.21 and P4.23 (P4.19a through P4.19o) add their own runs to this tool; P4.19h's permission-grant recording is the fourth run above.

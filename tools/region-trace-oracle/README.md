# Region trace oracle

Runs the fresh region start through the Tranquillity pin's own scheduler harness — `Tests/InWorldz.Phlox.Tests` `SchedulerHarness`, a real `PhloxEngine` on a test scene with `DoWork` pumped by hand — and captures the observed execution trace: the actual event order (`state_entry` then `changed(CHANGED_REGION_START)`), what the item's lifetime looks like after the start (the registered interpreter, and a later touch reaching it), the stopped item's fresh hold, the parcel-paused outcome, the sleep that parks and resumes, a `changed` handler that sleeps (run once) and a start that needs many timeslices. Every scenario starts the way the region starts: an inventory item, then `SceneObjectPartInventory.CreateScriptInstance(item, 0, false, engine, 0)` — `StateSource.RegionStart`, no `PostOnRez`.

It writes `fixtures/region-trace/trace.txt` and its digest. The Rust comparison tests in `crates/ferroan-scripting/tests/region_trace.rs` run the same sources on the script thread and compare the actual event order, the held lifetime and the paused outcome against the capture.

The harness is the pin's (MPL-2.0, Legion Builds); the oracle references its test project and copies no code. It needs the clean pin checkout: set `FERROAN_REF` to its parent (the `.scratch/oracle-sources` clone works, as with the other pin-building oracles) and run from the tool's own output directory, because the pin's plugin loader resolves service assemblies by relative path:

```sh
FERROAN_REF=.scratch/oracle-sources dotnet build tools/region-trace-oracle -c Release
cd .scratch/region-trace-oracle/Release
FERROAN_REF=$OLDPWD/.scratch/oracle-sources dotnet RegionTraceOracle.dll $OLDPWD/fixtures/region-trace
```

It is not part of `cargo xtask check`. The full Phlox harness recording is `tools/script-oracle` (the P4.19 family, checked with `cargo xtask script-oracle verify`), which records the default script and the flood runs; this tool is the region-start slice beside it, recording what the region start itself runs.
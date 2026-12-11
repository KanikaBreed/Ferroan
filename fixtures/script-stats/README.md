# Script stats

`tools/script-stats-oracle` runs the pinned `SimStatsReporter` and `LLClientView.SendSimStats` on .NET 10.0.14, culture en-US. The revision is the one `docs/REFERENCES.md` records for the `OpenSim-Tranquillity` row — Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`, which P5.78 cites and [D157](../../docs/DECISIONS.md) puts at every oracle but the Jolt ones. The oracle reads that revision from the table instead of a literal and binds the reference root it was built from into the assembly, so a run refuses a tree it was not built at and refuses one the caller's `FERROAN_REF` disagrees with. Each frame's ticks go through `Scene.GetAndResetScriptExecutionTime`. This runtime's `Stopwatch.Frequency` is 1000000000, and every case uses that frequency. A tick count of 999999 is still under one millisecond. 12500000 ticks is 12 milliseconds. 16777217000000 ticks is 16777217 milliseconds. The reporter scales that sum and rounds the event product. The datagram is the buffer `SendSimStats` queues, sequence still 0. The three-pair block is active scripts (id 15), script events per second (id 31), then script milliseconds (id 10), taken from the reporter's array.

## Regenerating

The reference root must be a **full** clone. The pin's projects run Nerdbank.GitVersioning, which refuses a shallow one, and the shared `~/Git/reference` checkout is shallow at depth 1. Build the pin's four projects one at a time — building the oracle alone lets MSBuild take them in parallel and two compilers then fight over `OpenSim.Framework.pdb` — then run the assembly on the runtime the fixture records:

```sh
REF="$PWD/.scratch/oracle-sources"        # the parent of a full clone named OpenSim-Tranquillity
ART="$PWD/.scratch/script-stats-oracle/artifacts"
export MSBUILDDISABLENODEREUSE=1 FERROAN_REF="$REF" LANG=en_US.utf8 LC_ALL=en_US.utf8
PROPS=(-c Release -p:FerroanRef="$REF" -p:UseArtifactsOutput=true -p:ArtifactsPath="$ART"
       -p:GeneratePackageOnBuild=false -p:ContinuousIntegrationBuild=true
       -p:DirectoryBuildTargetsPath="$PWD/tools/script-stats-oracle/Oracle.Build.targets")
PIN="$REF/OpenSim-Tranquillity/Source"
for p in OpenSim.Framework OpenSim.Region.Framework OpenSim.Region.ClientStack.LindenUDP OpenSim.Region.CoreModules; do
  dotnet build "$PIN/$p/$p.csproj" "${PROPS[@]}"
done
dotnet build tools/script-stats-oracle/ScriptStatsOracle.csproj "${PROPS[@]}"
dotnet exec --fx-version 10.0.14 "$ART/bin/ScriptStatsOracle/release/ScriptStatsOracle.dll" \
  fixtures/script-stats/cases.json fixtures/script-stats/digest.json fixtures/script-stats/literals.json
```

`--fx-version 10.0.14` is needed on a host whose default 10.0.x runtime is newer, and `LANG` for the culture check; the oracle refuses any other runtime and any culture but en-US. `ArtifactsPath` keeps every assembly out of the clone and out of the repository, and the run names that assembly rather than `dotnet run --project`, which would rebuild it into `tools/script-stats-oracle/bin` — 352 MB inside the worktree for no gain. The command is not part of `cargo xtask check`.

## What the cases compare

`cargo test -p ferroan-scripting --test script_stats` rebuilds the canonical text and compares the digest and the literals. `a_fed_sim_stats_is_the_pinned_datagram` sends the `one-frame` datagram through the client circuit and compares the bytes after the sequence. `a_root_viewer_reads_script_stats_from_the_region_reports` (ferroan-region) logs a viewer in over UDP, rezzes the default script on the region's script thread, and reads idle, running and idle again from the frame's reports, with the configured location and `MaxPrims` and a root count of 1 in the same packet. Those live values are directional, not bit-compared: the clocks differ. A Firestorm check is pending. The idle capture includes eight agent updates and a 901 ms frame window. Its literals record the reporter's unrounded FPS alongside the rounded viewer field. The digest test builds each packet through `RegionReport::from_inputs` from the short scene's report plus the three script fields and compares that packet with the oracle datagram.

The `region-live` case sets `RegionLocX` 1000, `RegionLocY` 1001, the reporter's `m_objectCapacity` 22, one root and two child agents, three agent updates and the scene graph's `m_physicalPrim` 4 on the pinned reporter, so the region block and stat ids 3, 12, 13 and 14 are compared bit for bit too. `GetActiveObjectsCount` (id 12) is the physical part count, read apart from `GetTotalObjectsCount` (id 11).

The last two cases are the report's `RegionFlags`, the word `statsHeartBeat` reads from `estateModule.GetRegionFlags()` (`SimStatsReporter.cs` 260–266, passed at 408) and `SendSimStats` writes at offset 18 (`LLClientView.cs` 6134–6137). The oracle attaches a real `EstateManagementModule` to the short scene through the reporter's own `estateModule` field and sets `RegionInfo.RegionSettings`/`EstateSettings` from the case, so the recorded word is the pinned method's output, not a value the sender was handed. A case that names neither settings object keeps the null module and records 0, as the sixteen cases before it did.

- `estate-fresh` — an empty settings pair: the pin's fresh `RegionSettings`/`EstateSettings` defaults, whose word is `AllowLandmark`, `AllowSetHome`, `AllowParcelChanges` (from `AllowLandJoinDivide`) and `AllowVoice`, 0x14000006. The `LLClientView.GetRegionFlags` handshake word would carry 0x14108026 here — three bits more (`AllowParcelAccessOverride`, `ExternallyVisible`, `AllowDirectTeleport`) — so a sender deriving the field from the handshake word fails this case.
- `estate-stored` — a stored pair with every flag the method reads flipped away from its fresh default: thirteen region settings and six estate settings, giving 0x204c7fc9. A wrong bit, a wrong fresh default or a dropped flag changes the word.

`cargo test -p ferroan-scene --lib estate::tests::the_estate_word_matches_the_oracle_recording` compares Ferroan's `estate_region_flags` against these two recorded words; the digest test places the recorded word into the report and compares the datagram Ferroan encodes, and `a_root_viewer_reads_script_stats_from_the_region_reports` reads 0x14000006 out of a live packet from a region installed with no stored rows.

The last five cases are the unacked-byte stat, `StatsID.UnAckedBytes` 24 at `StatsIndex.UnAckedBytes` 15. `SendSimStats` splits its loop at that slot and writes it as `stats.StatsValues[i] / 1024` while every other stat goes raw (`LLClientView.cs` 6144–6152 at Pin10), and the reporter's array keeps the byte count (`SimStatsReporter.cs` 383). Each case feeds it through `SimStatsReporter.AddPacketsStats`, the method `Scene.SubscribeToClientNetworkEvents` subscribes to every client's `OnNetworkStatsUpdate` (`Scene.cs` 3719) and `LLUDPClient.SendPacketStats` raises from a ping check (`LLUDPClient.cs` 349–361, `LLUDPServer.cs` 1435–1439); its two packet counters stay 0, which no case names.

- `unacked-kb` — 1024 bytes, so the wire carries 1.0 and not 1024.0.
- `unacked-partial-kb` — 1500 bytes, so 1.46484375: a float division, not an integer one and not a rounding to whole kilobytes.
- `unacked-clamped` — −4096 bytes. `AddunAckedBytes` clamps a negative sum to 0 (`SimStatsReporter.cs` 517–521), so the reported count and the wire are both 0.
- `unacked-neighbour` — 204800 bytes beside `agent_ms` 2048, which lands at slot 16, `StatsIndex.AgentMS` id 8, the stat immediately after the unacked one. Slot 15 carries 200.0 and slot 16 carries 2048.0 raw, so a division applied to a window of slots rather than to slot 15 alone changes the datagram.
- `unacked-region-live` — the `region-live` inputs with 204800 bytes. Its datagram differs from `region-live`'s at exactly two bytes, both inside slot 15's float, and nowhere else in the 360.

The literals carry `unacked_bytes` (the count the pinned reporter reported, after its clamp) and `unacked_kb` (the float the sender divided), plus `agent_ms_slot` and `region_flags` (the word the report sent at offset 18, 0 where no estate module was attached), so the digest test compares the wire against the recording rather than against Ferroan's own array. Ferroan's region measures no unacked-byte total today, so the field is 0 in a live packet as it is at the pin; the division is in the sender for when one does.

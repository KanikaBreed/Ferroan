# RAW32 oracle

A .NET 10 console program. It writes a RAW32 member, packs it into a one-region OAR, and runs Pin8 `HandleLoadOarConsoleCommand` on a scene named `Raw32`. It saves the scene heightmap first, then loads that archive with the default console options and again with a displacement, rotations of 90, 45, 180, 270, −90 and −45, a rotation with a displacement, a bounding origin on a 512-square, a −65535 sample, that mask with a Z displacement, a negative bounding origin with a fractional size, a negative displacement X, a displacement and a bounding origin of 3e9, a `.f32` member, a bounding size the console clips to the region, and one load that combines a rotation, a displacement and a bounding origin on the 512-square. It also loads the 256 member into a 512 scene. Between loads it writes the saved heightmap back. It also runs `RAW32.LoadStream` and the section `LoadFile`. After those checks it writes the island back, stores a sentinel baked row, loads the default archive again, and requires that load to replace the sentinel. It writes `baked-row.bin` from `GetDatabaseBlob` of the baked row stored during that load. It then runs the patch check and the terrain tick, and writes `terrain-row.bin` from `GetDatabaseBlob` of the row `SaveTerrain` stored. A tick before the check does not store, and a later check and tick do not store again. Build it against a scratch clone of the pin, the same way `oracle_reference::prepare` does. Leave the reference checkout untouched.

The committed capture is [fixtures/oar-raw32](../../fixtures/oar-raw32/README.md). `cargo xtask raw32 verify` rebuilds this program against a task-owned clone of the pin and diffs a fresh run with that directory.

```sh
dotnet build tools/raw32-oracle /p:FerroanRef=.scratch/oracle-sources /p:UseSharedCompilation=false
```

Run the built program from `tools/raw32-oracle/bin/Debug/net10.0`, so `OpenSim.Tests.Common.dll` loads, under the shared live lock with a free port base and `UseSharedCompilation=false`. Pass an empty output directory. The run prints `load oar matches LoadStream`.

# LLRAW oracle

Records what the pinned terrain LLRAW loader answers, for P5.18o (Q731). It
builds a real `Scene` through `SceneHelpers`, installs `TerrainModule`, and
calls the pin's own `LLRAW` — `LoadStream` (`FileLoaders/LLRAW.cs` 152–179)
over the committed bodies and `SaveStream` (189–250) over two maps — plus
`TerrainModule.LoadFromStream` (440–448) and `SaveToStream` (562–580), so the
heightmap the viewer receives and the `SupportedHeight > MaxHeight()` gate are
measured rather than inferred.

```
cargo xtask llraw generate
cargo xtask llraw verify
```

The lookup table is measured, not reimplemented: the oracle invokes the pin's
own private `BuildLookupHeightTable` (60–72) through reflection, reads the
`LookupHeightTable` field back, and records the digest of the arrangement
`Array.Sort` leaves it in and of the index every outcome class of `SaveStream`'
binary search (213–217) picks — the found index per block value, the gap index
per value plus one 256th, and the above-maximum index. `Array.Sort` is not
stable and the arrangement decides which of several equal-height encodings a
save writes, so Ferroan's port of the runtime's introsort
(`crates/ferroan-scene/src/dotnet_sort.rs`) is compared against that digest
and against the whole save of the 16×16 ladder, committed byte for byte as
`fixtures/llraw/save-ladder.raw`. The reflection table is cross-checked against
the real save path: one cell of a 16×16 map at each of eight targets, the
thirteen bytes the pin wrote for that cell, and whether the reflected table's
prediction matches them.

The four files under [fixtures/llraw](../../fixtures/llraw/README.md) that are
inputs — `body.raw`, `trim.raw`, `short.raw`, `empty.raw` — are committed and
read in both modes, so a fixture cannot be regenerated against bytes the run
invented. The tail case and the three short-read cases (`cut1`, `cut11`,
`cut12`) are derived from the committed body in both modes, and each derived
input's length and SHA-256 go into the recording beside the committed inputs'
lines. The short-read cases measure the one place `LoadStream` does not throw
on a file shorter than the square its length implies: `ReadBytes(11)` (173)
answers the bytes a stream has, so the body one and eleven bytes under the full
square load as a complete channel and the body twelve bytes under it throws.
Every other file is a recording: `cases.txt` is the run's own output,
`digest.txt` its SHA-256, and `save-ladder.raw` the pin's save bytes.

## The clone has to carry history

The shared Pin10 checkout at `~/Git/reference/OpenSim-Tranquillity` is a
depth-1 clone, and a clone made from it fails the build in
Nerdbank.GitVersioning, which walks history to the last version-height reset
and cannot: `Shallow clone lacks the objects required to calculate version
height`. Deepen the task clone before building, without touching the shared
checkout:

```sh
git -C .scratch/oracle-sources/OpenSim-Tranquillity fetch --depth=2000 \
  https://github.com/OpenSim-NGC/OpenSim-Tranquillity.git develop
```

`HEAD` stays at the pin and the tree stays clean, which is what
`pinned_and_checked` and `restore_clone` require.
[tools/terrain-image-oracle/README.md](../terrain-image-oracle/README.md)
records the same fix, and [docs/found/Q264.md](../../docs/found/Q264.md) and
Q225.md the same for other rows.

The task does not start the live harness, and `cargo xtask check` does not
build it; the Linux live workflow runs `verify`.
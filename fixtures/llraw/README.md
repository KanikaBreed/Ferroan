# LLRAW terrain fixture

The evidence channel for P5.18o (Q731): the terrain LLRAW loader at Pin10
`7dbaf74dd6d4c520d31875b7e37a31fade29323a`, recorded by
[tools/llraw-oracle](../../tools/llraw-oracle/README.md) and ported by
[crates/ferroan-scene/src/llraw.rs](../../crates/ferroan-scene/src/llraw.rs).
`cargo xtask llraw generate` writes the recordings and `cargo xtask llraw
verify` rebuilds the oracle against a task-owned clone of the pin and diffs a
fresh run with this directory. The Linux live workflow runs `verify`.

`LLRAW.cs` is byte-identical at Pin9 `41f18f983b` and Pin10 `7dbaf74dd6`, so
the row's "match Pin9" and the references' Pin10 are the same code; the
recordings are generated at Pin10, the pin every non-Jolt row uses.

## The inputs

Four files are **inputs**, committed and read in both modes, so a fixture
cannot be regenerated against bytes the run invented:

* `body.raw` — a conformant 256×256 LLRAW file, 851,968 bytes: 13 bytes per
  cell, the first two the height (`byte0 * (byte1 / 128)`, `LLRAW.cs` 172),
  the rest the pattern the pin's own saver writes — `b0, b1, 20, 0, 0, 0, 0,
  255, 255, 255, 255, b0, b1`. The layout in channel coordinates `(x, cy)`,
  which `the_body_is_the_pattern_it_claims_to_be` in the port regenerates and
  holds the committed file to:
  * the file's row `fy` (top to bottom) lands in channel row `cy = 255 − fy`
    (`LLRAW.cs` 172), so the channel's bottom row is the file's last;
  * on that row, `x = 0..=16` and `x = 255` are special cells carrying the
    ties, the extremes and the byte pairs whose heights repeat:
    `(0,0)→0`, `(1,1)→0.0078125`, `(128,1)→1`, `(16,8)→1`, `(1,128)→1`,
    `(64,2)→1`, `(2,64)→1` (five encodings of height 1 with different bytes),
    `(0,100)→0`, `(100,0)→0`, `(200,51)→79.6875`, `(127,64)→63.5`,
    `(254,32)→63.5`, `(128,64)→64`, `(255,128)→255`, `(100,128)→100`,
    `(127,255)→253.0078125`, `(251,255)→500.0390625`, `(255,255)→508.0078125`
    (the table's maximum);
  * every other cell is the sweep `b0 = (37x + 91cy + 11) % 256`,
    `b1 = (53x + 17cy + 29) % 256`, asymmetric in x and in cy, so a transposed
    or vertically flipped reading changes the channel digest instead of
    passing.
* `trim.raw` — `body.raw` plus 6,669 bytes of `0xA5`: 257×257 cells' worth, so
  `LoadStream`'s square root lands on 257, the trim to a multiple of 256 takes
  it to 256, and the trailing 6,669 bytes are never read. The channel it
  answers is the body's.
* `short.raw` — 100 bytes of `0xA5`. The square trims up to 256 and the read
  runs out of stream: the `EndOfStreamException` the pin's `BinaryReader`
  throws.
* `empty.raw` — zero bytes. The same refusal with nothing read at all.

The tail case is derived from the committed body in both modes: the oracle
appends `0xA5 0x2B`, making the length 851,970, whose integer division by 13
is still 65,536, so the square is 256 and the two trailing bytes are never
read.

Three short-read cases are derived from the committed body in both modes too,
and each one's length and SHA-256 are recorded beside the committed inputs'
lines as `cut1`, `cut11` and `cut12`, so the derivation is pinned by the run's
own output and not only by the oracle's code. They measure the one place
`LoadStream` does not throw on a file shorter than the square its length
implies: `bs.ReadBytes(11)` (173) answers the bytes a stream has instead of
throwing, so at 851,967 bytes — one under the full square, where ten of the
last cell's eleven skip bytes remain — and at 851,957 — eleven under, where
none remain — the pin answers a complete 256×256 channel, the bytes the stream
ran out of being skip bytes that carry no height. At 851,956, one byte below
that window, the last cell's second `ReadByte` (172) is past the end and the
`EndOfStreamException` follows.

## The recordings

* `cases.txt` — the run's own output, one measurement per line (below), and
  `digest.txt` its SHA-256.
* `save-ladder.raw` — the pin's `SaveStream` bytes for the 16×16 ladder map,
  3,328 bytes, committed whole: the format writes no metadata and every byte
  is a measurement, so the save is compared byte for byte and not by digest
  alone.

What each measurement is for:

| Recorded | The pin's code | Why Ferroan is compared with it |
| --- | --- | --- |
| `load body`, `load trim`, `load tail` | `LLRAW.LoadStream` 152–179 | The channel a load answers: its size, the digest of every cell's float bits in `Heightmap` order, and eight literal cells — the height arithmetic, the row flip and the dimension guess, each of which a wrong port moves instead of passing. |
| `load short`, `load empty` | the same over a short body | The refusal: the pin's `EndOfStreamException`, which Ferroan answers `TerrainError::Llraw`. |
| `cut1`, `cut11`, `cut12` and their `load` lines | `LoadStream` 172–173 over a body one, eleven and twelve bytes under the full square | The short-read window: `ReadBytes(11)` answers the bytes a stream has, so the pin loads the first two lengths as a complete channel and throws at the third. Ferroan's `skip` short-reads the same way, and a loader that refused all three, or that loaded all three, fails here. |
| `loader LLRAW` | the class's identity facts | What the loader table (`TerrainModule.cs` 738) registers: extension `.raw`, `SupportedHeight` 4096, `ToString` "LL/SL RAW", both tile-save flags false. |
| `table built`, `arrangement`, `blocks` | `BuildLookupHeightTable` 60–72 with `Array.Sort`, read back through reflection after the pin's own method ran | The sorted lookup table: 65,536 entries, every encoding `(i, j)` of every product under 256 by 256. `Array.Sort` is not stable, and the arrangement it leaves is part of the format's observable output — which of several equal-height entries the save lands on decides the bytes it writes. The digest of the whole arrangement is what Ferroan's port of the runtime's introsort is compared against. |
| `outcomes` | `SaveStream`'s binary search 213–217 over that table | Every outcome class of the search: the index it picks for each of the 17,578 block values (found), each value plus one 256th (gap), and 1000 (above the table). The digest covers all 35,157 choices, so a port that resolves a tie the other way fails. |
| `crosscheck` | the real `SaveStream` over a 16×16 map with one cell at the target | The reflection table against the save path itself: the thirteen bytes the pin wrote for that cell, and whether the reflected table's prediction matches. A mismatch would mean the recorded arrangement is not what the save uses. |
| `ladder-values`, `map ladder`, `save ladder` | `SaveStream` 189–250 over the twenty-value ladder | The save bytes, committed whole. The ladder carries the tie blocks (0 has 511 encodings, 1 has 8), the clamp (−1, −100), the gaps (0.3, 300.5, 508), the maximum (508.0078125) and heights above it (511, 1000), tiled at `(x + 2y) mod 20`, which is asymmetric in x and in y. |
| `roundtrip save`, `roundtrip reload` | `SaveStream` then `LoadStream` over a 256×256 ladder map | The pin's round trip at the region size: the reloaded channel is not the saved map — every height is re-encoded through the table — and what the pin's round trip answers is what Ferroan's composition is compared against, not Ferroan's own. |
| `module load .raw`, `module channel after .raw load`, `module cells after .raw load` | `TerrainModule.LoadFromStream` 440–448 over a real scene | The heightmap the viewer receives: the scene's own channel after the pin loads the body through the module. Ferroan's side of the merge is Q216a's (`merge.rs`) and the module's dispatch is Q733's; this records the pin's answer for both. |
| `module save .raw` | `TerrainModule.SaveToStream` 562–580 over the loaded scene | The module-level save of the merged map: its length and digest. |
| `module save .raw gate` | the same over a map whose maximum puts `SupportedHeight` (4096) at or below `MaxHeight()` | The branch at 568 that selects no loader: the save writes nothing, silently. |

## The runtime

The arrangement, the outcomes and the exception texts are what the .NET 10.0.15
runtime answers; the introsort the table's sort uses has not moved across 10.0
releases, and the recording is the contract either way — a runtime that sorted
differently would fail `verify` and be dealt with as this repository deals with
every recording drift. [docs/found/Q731.md](../../docs/found/Q731.md) records
the measurements behind the tie question.
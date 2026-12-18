# sculpt-j2k-oracle

The pinned CoreJ2K cold decode of the sculpt JPEG 2000 streams that
[Q140 (P3.10b)](../../TASKS.md) compares against `pnj2k`, and the encoder that
writes the three preset codestreams the pin does not ship. It does not start a
region, an HTTP server or the live harness. **It is not part of `cargo xtask
check`**: the check job has no .NET SDK, and the command needs one plus the
pinned checkout. No CI job runs it either, and not for want of either
prerequisite — the live runner installs the SDK, checks out the pinned
references and exports `FERROAN_REF`, and the live workflow already runs `cargo
xtask asset verify`, a C# oracle over the same checkouts, which
`xtask/src/main.rs`'s own comment on that task says the live workflow runs. No
step there names this command, and the two scenario jobs that run the oracles
are skipped on the `pull_request` event. The gap and what would close it are
stated in [docs/testing/oracles/sculpt-j2k-oracle](../../docs/testing/oracles/sculpt-j2k-oracle.md).

## What it runs

The decode path is `Meshmerizer.cs` verbatim, and that file is byte-identical at
Pin9 `41f18f983b` and Pin10 `7dbaf74dd6`, so the path is the same file at both
pins:

- the decoder configuration is `new J2KDecoderConfiguration().WithHighestResolution()`
  (`Meshmerizer.cs` 81–82);
- the cold-cache branch (`if (idata == null)`, 669) calls
  `J2kImage.FromBytes(primShape.SculptData, decoderConfig)` (679) and
  `j2k?.As<SKBitmap>()` (680);
- the pixels are read with `GetPixel(x, y).Red/Green/Blue` exactly as
  `SculptMap.cs` 108–116 reads them.

The cached-sculpt branch at 655–667, which reads a decoded PNG off disk, is the
branch this program does not take: every decode here is cold, from the compressed
bytes, which is what the row asks for.

**No `Meshmerizer` code runs.** The program calls `J2kImage.FromBytes` and
`CompleteEncoderConfigurationBuilder` directly, so the `csproj` names the two
packages the pin's physics meshing module builds against
(`OpenSim.Region.PhysicsModules.Meshing.csproj` 11–12) instead of
`ProjectReference`-ing that project. It names the Pin10 pair, CoreJ2K.Skia
2.4.2.112 and SkiaSharp 4.157.0, which is the row's pin:
[docs/REFERENCES.md](../../docs/REFERENCES.md) names Pin10 for everything except
the Jolt oracles, and this is not a Jolt oracle. The two recorded Q140 rounds ran
the Pin9 pair, 2.4.1.108 and 4.153.1, and the pairs are equivalent for this
comparison — measured on this host, both write byte-identical codestreams for
all three presets and decode them to byte-identical planes, so the digests the
rounds recorded reproduce under either. `Meshmerizer.cs` is byte-identical at the
two pins and the 51 stock textures are SHA-256-identical there too, so nothing
else in the compare moves with the pin. The `SkiaSharp.NativeAssets.Linux` asset
is added for the same reason the pin's own projects add it: the managed SkiaSharp
copies no `libSkiaSharp.so` beside the build.

## The streams

Two sets, 54 streams in all.

The three preset codestreams are not in the pin. The oracle encodes the
repository's standard 64×64 sculpt pattern — `r = (x*17 + y*3) & 255`,
`g = (y*13 + 40) & 255`, `b = (x*5 + y*7 + 9) & 255`, the pattern
[tools/jolt-config-oracle/SculptOracle.cs](../jolt-config-oracle/SculptOracle.cs)
130–144 and the
[crates/ferroan-physics/src/sculpt.rs](../../crates/ferroan-physics/src/sculpt.rs)
400–410 test image use — under CoreJ2K's `ForLossless`, `ForBalanced` and
`ForHighQuality` presets. [xtask/src/sculpt_j2k.rs](../../xtask/src/sculpt_j2k.rs)
rebuilds the same pattern and reads back the `pattern_rgb_sha256` the oracle
writes, and refuses to compare if the two digests differ, so both sides start
from one bitmap and only the decoder differs.

The other set is the pin's own 51 stock `TexturesAssetSet` textures
(`Source/OpenSim.Services.InventoryService/AppData/assets/TexturesAssetSet/`),
read from the checkout the task resolves and never copied into this repository.
They are real encoded data rather than this encoder's output, and they go through
the same decode path a sculpt map takes.

## Running it

```sh
cargo xtask sculpt-j2k generate
cargo xtask sculpt-j2k verify
```

`FERROAN_REF` selects the checkout root and defaults to `~/Git/reference`; the
task checks that the checkout is at the revision `docs/REFERENCES.md` pins and
clean before it reads anything. Both commands build this project under
`.scratch/sculpt-j2k-oracle/artifacts`, run its three steps — `refusals` over
the committed canvas cases, then `presets`, then `decode` over the pin's
textures — decode every codestream again with `pnj2k` 0.3.0, and compare the
two full RGB planes sample for sample. `generate` writes
[fixtures/sculpt-j2k/](../../fixtures/sculpt-j2k/README.md); `verify` rebuilds
the same measurement and requires all three of its recordings byte for byte, the
two fixture files and the probe's report against `probe-cases/expected.txt`, so
a package bump, a pin move, a decoder change or a probe that stopped refusing
fails it until the recording moves with it.

The three oracle steps on their own, for reading what the C# side answers:

```sh
dotnet run -c Release --project tools/sculpt-j2k-oracle/SculptJ2kOracle.csproj -- presets <output-directory>
dotnet run -c Release --project tools/sculpt-j2k-oracle/SculptJ2kOracle.csproj -- decode <output-directory> <codestream-file>...
dotnet run -c Release --project tools/sculpt-j2k-oracle/SculptJ2kOracle.csproj -- refusals <output-directory> <case-file>...
```

`presets` writes the three `.jp2` codestreams, one `<name>.cs.rgba.hex` plane per
stream and `presets.txt`, whose `plane_equals_raw` line is the measurement that
the bitmap conversion changes no sample and whose `diff_from_source` line is how
far each preset sits from the pattern it was encoded from. `decode` writes one
RGBA hex plane per input and records a per-file failure instead of stopping the
run; a file over 64 MiB is refused before it is read, and a codestream declaring
a canvas over 16,777,216 samples (4096x4096) is refused before the decoder is
called at all, both dimensions coming from the SIZ marker the probe reads out of
the codestream header and their product overflowing `int` silently.

`refusals` runs that same canvas bound over the committed cases under
`fixtures/sculpt-j2k/probe-cases/` and writes `refusals.txt`, one tab-separated
line per case recording whether the probe refused it — with the exception type
and message — or passed it, with the canvas it accepted. It calls the same
`RequireDeclaredCanvas` the decode path calls rather than a copy of it, and it
decodes nothing. `xtask/src/sculpt_j2k.rs` runs that step in both `generate` and
`verify` and requires the report to match `expected.txt` beside the cases byte
for byte, so the refusal path has a witness in the tree and not only in a scratch
directory.

Both refusals name the limit id the Rust side of the same run holds for them —
`sculpt-j2k.codestream-bytes` and `sculpt-j2k.canvas-samples`, each with its own
entry under `docs/limits/` — which is as far as this side goes: `ferroan_diag` is
a Rust crate, so a C# process cannot report a hit through it, and no limit entry
is held by a `.cs` file.

## The verdict

The criterion is the one the P3.10b row itself states: the decoded samples must
match, and "if the pixels differ, the row blocks until a decoder matches". No
tolerance is applied by this tool, on either class. A stream that matches on
every sample is recorded `exact`; a stream that differs on any sample is
recorded `divergent` together with its differing-sample count, its signed
histogram and its measured maximum, and the summary's last line says `blocked`
rather than grading the divergence. Which class a stream is comes from the
codestream itself (`pnj2k`'s `Info::reversible`, the SPCod transformation), never
from the preset's name, and the class rides in the row's own `lossless` column.
Whether a measured divergence of one sample is tolerable is a change to that
criterion, and [D-Q140](../../docs/decisions/D-Q140-the-lossy-sculpt-tolerance.md)
records why this item does not make it and what a separate, separately approved
item would need to.

## What it does not settle

Real viewer-uploaded sculpt captures. Neither set is a sculpt a viewer uploaded:
the presets encode the repository's pattern, and the 51 textures are stock assets.
[docs/found/Q140.md](../../docs/found/Q140.md) keeps that as the pending manual
check the decision carries, and re-running these two commands on a captured
codestream is the whole of what it takes to close it.

The alpha channel. `SculptMap.cs` reads R, G and B only, so the compared plane is
RGB and the alpha differences the rounds measured on the captured Kelp 2 asset sit
outside it. The fixture records `alpha_not_255` per stream from the C# side, so
the comparison cannot be read as covering alpha.

The three-way arbitration. The rounds also ran a third decoder, the system
`openjpeg2` 2.5.4-1, to show which decoder is the odd one out on each stream;
that measurement is in [docs/found/Q140.md](../../docs/found/Q140.md) and is not
part of this tool, because the row's criterion is `pnj2k` against CoreJ2K and a
system package outside the repository's dependency set should not decide whether
a fixture reproduces.

The sculpt decode wiring. Decoding `SculptData` into the `SculptImage` plane
`sculpt.rs` samples, with every input size through Ferroan's limits before the
decoder sees it, is what P3.10a left open and stays future work on the scene rows
([D166](../../docs/decisions/D166-p3-72-narrows-to.md)). This tool compares two
decoders; it wires neither into the server.
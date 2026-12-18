# sculpt-j2k

The recording of the Q140 (P3.10b) sculpt JPEG 2000 compare: what the pin's
CoreJ2K decodes, what `pnj2k` decodes from the same bytes, and the verdict each
stream draws against the criterion the P3.10b row itself states — the decoded
samples must match, and a difference blocks the row. No tolerance is applied, so
a stream that differs is recorded `divergent` with its counts and its maximum as
the blocking evidence it is, and the summary ends `verdict blocked`;
[D-Q140](../../docs/decisions/D-Q140-the-lossy-sculpt-tolerance.md) records why
this item grants no tolerance and what a separate item would need. The two files
above are recordings and not inputs — no command reads anything there to produce
a measurement, so a fixture cannot be regenerated against bytes the run
invented. `probe-cases/` is the one part of this directory that is an input, and
it is described below.

Regenerate with:

```sh
cargo xtask sculpt-j2k generate
```

and check a fresh run against it with `cargo xtask sculpt-j2k verify`, which
rebuilds the whole measurement and requires both files byte for byte.
`FERROAN_REF` selects the checkout root and defaults to `~/Git/reference`; the
command refuses a checkout that is not at the revision `docs/REFERENCES.md` pins
or that is not clean. The C# build goes to `.scratch/sculpt-j2k-oracle/artifacts`
and the working planes to `.scratch/sculpt-j2k-oracle/work`, so nothing is
written inside the repository beside these two files. See
[the oracle notes](../../tools/sculpt-j2k-oracle/README.md) for what the two
steps are and what the compare does not settle.

## results.tsv

One row per stream, 54 of them: the three preset codestreams the oracle encodes
from the repository's standard 64×64 sculpt pattern, then the pin's 51 stock
`TexturesAssetSet` textures in name order. Tab-separated, one header line, and no
field may hold a separator. The columns are:

| column | what it holds |
| --- | --- |
| `set` | `preset` or `stock` |
| `name` | the preset's name, or the texture's file name |
| `bytes`, `sha256` | the codestream's length and SHA-256, upper case |
| `lossless` | `yes` when the codestream declares the reversible 5/3 transform, `no` for the irreversible 9/7 — read from the codestream, never from the preset's name |
| `w`, `h`, `comps` | the geometry the codestream declares, as `pnj2k` probed it |
| `samples` | the compared RGB samples, `w × h × 3` |
| `strict` | whether `Mode::Strict` also parsed the codestream; one stock file does not, and the Lenient parse recovers it |
| `parse_warnings`, `decode_warnings` | the warnings each side reported, `none` or the debug form |
| `reach_complete` | whether every packet of every tile was read and wholly present |
| `cs_plane_sha256`, `pj_plane_sha256` | the SHA-256 of each side's full RGB plane |
| `all_match`, `diffs`, `max_abs_delta` | whether the two planes are equal, how many samples differ, and the largest difference |
| `histogram` | the delta counts, `-1x297 +1x608`, or `-` when nothing differs |
| `first_diff` | the first differing sample with its pixel, channel, both values and its delta, or `-` |
| `verdict` | `exact` when every compared sample matches and `divergent` when any differs — a statement of the row's criterion, not a grade. The signed side counts are not columns: `histogram` already carries them per delta |

## summary.txt

The headline recording: the pin revision, the two package versions read back from
the `csproj` (so a version bump fails `verify` until it is re-recorded), the
pattern digest both sides checked before comparing anything, one line per preset
carrying the oracle's own `plane_equals_raw` and `diff_from_source` readings, the
stock totals with their denominators — the two signed counts on that line name
directions, not magnitudes, because `maximum` beside them is the size of every
difference and a bucket's size never reaches the totals — the strict-parse,
warning and reach counts over all 54 streams, the criterion the row states and the
absence of any tolerance, the divergent-stream count, and the verdict, which is
`blocked` for as long as any stream diverges and `exact` only when none does.

## probe-cases/

The witness for the canvas ceiling the oracle enforces before it decodes, and
the one part of this directory a command reads as an input. Five streams, 100
bytes between them, each declaring a canvas in its SIZ marker segment and nothing
else, so the only thing the probe can do is read the declaration and refuse or
pass: `huge-bare.j2k` and `huge-jp2.jp2` declare 8192×8192, four times the
ceiling, the first as a bare codestream and the second inside a JP2 container so
the box walk is exercised too; `max-bare.j2k` declares 4294967295 on both sides,
whose product overflows a signed 64-bit integer, so the per-dimension test has to
fire before the multiply; `zero-width.j2k` declares a zero canvas; and
`under-ceiling.j2k` declares 64×64 and must be let through, which is what shows
the probe refuses an over-ceiling declaration and not every declaration.

`expected.txt` is the recording: one tab-separated line per case,
`name`, then `refused` with the exception type and message or `passed` with the
canvas the probe accepted. `cargo xtask sculpt-j2k generate` and `verify` both
run the oracle's `refusals` step over these files, which calls the same
`RequireDeclaredCanvas` the decode path calls rather than a copy of it, and
require the report to match `expected.txt` byte for byte. So a probe that stopped
refusing, one that started refusing everything, or one that refused a case for
the wrong reason fails the run, and the refusal path is witnessed in the tree
rather than in a scratch directory.

## What is not here

The codestreams and the decoded planes. The three presets are the oracle's encode
of a stated pattern and come back byte-identical on every run, and the 51 textures
are the pin's own files, referenced by path and SHA-256 and never copied; the
planes run to 25 million samples and are recomputed by every run instead. The
`sha256` and plane-digest columns are what a re-run is held to.
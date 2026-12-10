# The `children_seeds` read-ratio census

`SEED_READ_RATIO` in `crates/ferroan-region/src/simulation.rs` is the largest
ratio of a whole `children_seeds` read to a thirty-second of it that still says
"one pass over the array". That bound is a measurement, and a measurement that
lives only in a scratch directory cannot be checked anywhere else. This fixture
is the measurement: every candidate line the timing test
`the_seed_read_is_one_pass_over_the_array` ever printed under `.scratch/`,
committed, so the figure behind the assertion is reproducible from the
repository.

`readings.tsv` holds 199 candidate lines from 128 logs. Each line is three
tab-separated fields:

1. the log the line came from, as the path it was found under;
2. the line number in that log;
3. the line itself, verbatim, including any `| ` prefix cargo's test harness put
   in front of it.

The census does not read `.scratch/`. It reads this file, and it re-derives the
bound from the durations committed here rather than quoting one.

## Re-derive the bound

```sh
cargo test -p ferroan-region --lib the_seed_read_bound -- --nocapture
```

That runs `simulation::tests::the_seed_read_bound_is_derived_from_its_census`,
which prints every reading it parsed, sorted by ratio, and then the census's
own summary:

```
86 readings from 45 logs
  199 candidate lines committed, 86 parsed, 113 dropped: 0 not three tab-separated fields, 113 not a reading of this array, 0 not of 34000 entries
  fixed (69): widest 60.0192 from .scratch/r7/c12-seed-release.log
  scan  (17): lowest 637.1509 from .scratch/k32-final-walks.log
  geometric mean of the two extremes: 195.5538 -> bound 195
  widest fixed under bound: 3.25x
  lowest scan over bound:   3.27x
```

The block is the test's own output verbatim, including the one long line the
drop breakdown prints.

and asserts that the bound it derived is `SEED_READ_RATIO`. The test is the
derivation and not a copy of its answer, so the constant cannot drift away from
the readings behind it: change either alone and the test goes red. `cargo xtask
check` runs the library tests, so the required check runs it too.

The 113 dropped candidates are not noise to be cleaned up. They are the lines a
loose `grep` for `read of 34000 entries took` also catches — the integration
test's own `seed read of …` print, and the readings an earlier version of the
test took when the smaller array was an eighth rather than a thirty-second and
so printed `an eighth of them` instead of `and 1062 of them`. Committing them
with the ones the census parses is what shows the filter is a rule applied to a
superset and not a selection.

## How the census classifies

A reading below a ratio of 200 is one of the fixed code and one at or above it
is the scan this item replaced. The two populations do not overlap: the widest
fixed reading is near 60 and the lowest scan reading is near 637, so the cut sits
in an empty band. The cut is stated in the test as `CENSUS_CUT` rather than left
inside a comparison, because a bound derived from a classified census is only as
good as its classification.

The bound is the geometric mean of the two extremes, truncated to an integer,
which is the point that leaves each side the same margin: 3.25 times the widest
fixed reading and 3.27 times the lowest scan reading. It is not the geometric
mean of the two theoretical multipliers (32 and 1024), because the measured ones
do not meet the theory.

## Regenerating the snapshot

The logs themselves are ignored and are not committed, so the snapshot cannot be
regenerated from a fresh clone. On a checkout that still holds them:

```sh
LC_ALL=C grep -rHn 'read of 34000 entries took' .scratch --include='*.log' \
  | LC_ALL=C sed -E 's|^([^:]+):([0-9]+):|\1\t\2\t|' \
  | LC_ALL=C sort > fixtures/seed-read-ratio/readings.tsv
```

The command walks the whole tree recursively. An earlier census globbed only
`.scratch/*.log` and `.scratch/r7/*.log`, which silently dropped 15 readings held
in `.scratch/mut-final/` and in a per-tip directory, so a census that claims to
cover `.scratch/` has to recurse or the claim is false.

This committed snapshot is the output of that command run before the review round
re-ran the timing test. Running it again on a checkout that has since run it
yields more candidate lines, from the runs those later chains left behind and
from any log that echoes the test's own output. The bound does not move with
them, and that is the point of the fixture: a bound that moved with however many
runs a host happened to keep would be a function of the directory and not of the
code it guards. Regenerating is a deliberate act that comes with re-deriving
`SEED_READ_RATIO`, and the census test is what makes that re-derivation
unavoidable.

## What this census is not

It is not a rule that fires on every log a chain leaves behind, and it is not
host-independent. The bound is fitted to readings of this code on the host that
took them, and a host worse than any the fixture holds can still turn the ratio
assertion red on correct code; the assertion prints both readings and the bound,
so such a red names itself. The census describes the two populations the readings
separate into.

The census was a Python script under `.scratch/r7/` until this fixture replaced
it. [D13](../../docs/DECISIONS.md) makes every script in this repository Rust, so
the census is the test above and the data it reads is this file. The two agree on
every figure the record quotes: 86 readings from 45 logs, the widest fixed
reading 60.0192 from `.scratch/r7/c12-seed-release.log`, the lowest scan reading
637.1509 from `.scratch/k32-final-walks.log`, and a geometric mean of 195.5538.
One difference is deliberate. The script mapped `ns` to 1e-3 milliseconds, which
is the microsecond factor; this one maps it to 1e-6, which is the nanosecond
factor. No reading in the fixture is in `ns` — the units present are 121 `ms`,
38 `µs` and 13 `s` — so the figures are unaffected, and the correction is recorded
here rather than left for the next reading that uses one.
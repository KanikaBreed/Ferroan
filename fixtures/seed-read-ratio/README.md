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
  199 candidate lines committed, 86 parsed, 113 dropped: 0 not three tab-separated fields, 113 not a reading of this array, 0 not of 34000 entries, 0 not of 1062 of them, 0 a zero small reading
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

## Which readings are pooled

A line is pooled only when its whole count is `SEED_ENTRIES`, 34,000, and its
small count is `SEED_ENTRIES_SMALL`, 1,062 — the array the guard times and a
thirty-second of it. Both are rules in the test, and each has its own tally in
the summary above, so a candidate the census turns away names the size that
turned it instead of vanishing into one "not a reading" count.

The two tallies are zero on this fixture. Every one of the 86 readings is of
34,000 and 1,062, and no dropped line carries a numbered small count other than
1,062 either. The rule is not there for this fixture; it is there because what
kept the differently-sized readings out until now was a fact about a print
statement — an earlier version of the test measured the smaller array as an
eighth and so printed `an eighth of them` instead of `and 1062 of them`, which
the pattern does not match — and a census whose exclusion rests on a print format
has no rule to point at once the format changes. A smaller array measured as an
eighth would also carry a ratio near eight where this code measures near
thirty-two, so it would be classified and averaged as if it had measured the
guard.

That the rule fires is not the same as it being present, so both were probed.
One reading of a 4,250-element smaller array was appended to this file and the
census run: the tally read `1 not of 1062 of them`, 114 of 200 candidates were
dropped, and the bound stayed 195. With the same line committed and the rule
removed from the test, the census pooled it as a scan reading at 625.0000,
derived 193 and went red naming both numbers. The first run's pass comes from the
rule and not from the reading being harmless.

`CENSUS_ENTRIES` is `SEED_ENTRIES` and not a restatement of 34,000, for the same
reason from the other side: moving the size the guard times moves what the census
insists on. With `SEED_ENTRIES` set to 34,001 the fixture holds no reading of the
array under the guard, all 86 are dropped by the first rule, and the test goes red
naming 34,001 — so a change to the array forces the re-derivation instead of
leaving the bound fitted to an array nobody reads any more.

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
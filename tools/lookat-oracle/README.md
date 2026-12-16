# Look-at oracle

The library-arithmetic probe of Q467's look-at row (P4.G8.4, `llLookAt`,
`llStopLookAt`, `llRotLookAt` and `llTargetOmega`). It is the pin-side half
of the evidence `crates/ferroan-scene/src/look_at.rs` rests on: the port
writes the SSE4.1 host's normalize shapes explicitly — the pairwise
quaternion dot sum against the vector's left-to-right sum, the divide
against the reciprocal multiply — because the library's own paths differ by
host and round differently, and the unit tests in that file carry the
library's exact answer bits. This tool re-derives every one of those bits
from the pinned library's own code, so the constants can be re-verified and
regenerated when the pin moves instead of resting on a prose recipe. It
carries the row's wire packing too: the six bytes the terse block writes for
a stored spin are the library's `ClampedToShortsBytes` answer, read back and
committed, not a computation over `terse.rs`'s port.

It is not the `lookat` recording set of [tools/script-oracle](../script-oracle/README.md):
that tool runs the pin's Phlox engine and records what each call leaves on
the part (`fixtures/script-oracle/lookat.txt`); this one runs the OpenMetaverse
value types and answers the arithmetic those recordings' bits must match.

What it runs, and where each piece comes from:

- **The package.** `UtopiaSkye.OpenMetaverse.Types` 1.2.9 (net10.0), the
  package build of libopenmetaverse at `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`
  — the revision [REFERENCES.md](../../docs/REFERENCES.md) names, and the
  commit the package's own nuspec records. `Vector3.Normalize`,
  `Quaternion.Normalize`, `Vector3.Cross`, `Vector3.LengthSquared`,
  `Vector3 * Quaternion`, `Quaternion.CreateFromRotationMatrix`, the
  `CreateRotationX/Y/Z` axis-angle builders and `Vector3.ClampedToShortsBytes`
  are all the package's.
- **The chain.** `LevellingChain` is the pin's `llLookAt` body
  (`Source/Phlox.ScriptEngine/LSLSystemAPI.cs` 11266-11300 at Pin10
  `7dbaf74dd6d4c520d31875b7e37a31fade29323a`), call for call, with the null
  host's return (11268) and the final `llRotLookAt` (11299) left out: the
  probe answers the levelling quaternion the body hands to `llRotLookAt`, or
  `refused` for the body's zero-distance refusal (11276-11277). `current`
  stands in for the group's `GroupRotation`
  (`SceneObjectGroup.cs` 634-637) and `from` for its `AbsolutePosition`
  (931-934).
- **The case list — 50 cases, the list the Rust tests carry.** Four
  axis-angle builds (the tests' `current` constants: a quarter turn about z,
  0.3 radians about x, 0.5 about y, and the quarter turn about x the kept-left
  fallback's cases turn on); three matrix branch-test ties (the frames whose
  trace is exactly zero, whose `m11` equals `m22` above `m33`, and whose `m22`
  equals `m33` — each a proper rotation with orthonormal signed-basis rows, so
  `llLookAt` can build it, and each the one equality that
  `Quaternion.CreateFromRotationMatrix`'s three branch tests turn on at
  `Quaternion.cs` 905, 915 and 925; no other case in the list reaches a tie,
  so the library's answer at each is committed rather than assumed);
  twenty-five levelling-chain cases (the east,
  west, north, south, up and down levellings, the three tilted targets, the
  four `current` rotations' cases, the zero-distance refusal pair, the far
  and extreme targets, and the two kept-left fallback cases — the quarter
  turn about x puts `UnitY` on Z, the kept left axis goes vertical, and the
  `[0, 1, 0]` fallback answers; no recording part is built at that rotation,
  so the unit tests are the only place the fallback branch is proved);
  eight `Vector3.Normalize` cases (the vector that separates the divide from
  the reciprocal multiply, and the guards' edges); five
  `Quaternion.Normalize` cases (the one the left-to-right sum misses by an
  ulp, the one the reciprocal multiply misses, a third random quaternion, and
  the two guards' edges); and the five `Vector3.ClampedToShortsBytes`
  packings the terse part block writes into its angular-velocity field at the
  64.0 range (`CreatePartImprovedTerseBlock`, `LLClientView.cs` 7169 and
  7203 at Pin10): the spin a `llTargetOmega` of 2 on z stores, the unwritten
  vector, a two-axis vector whose largest axis is past the range — its x
  moves when the scale is wrong even though z saturates either way — a
  negative component, and the floor. Those five are the constants
  `terse.rs`'s `clamped_shorts_takes_the_pins_packing_at_its_branches`
  carries and the first of them the constant the row's frame test reads off
  the block a stored spin offers.

The expected-value table in `Program.cs` is the committed constants: the run
of 2026-12-15 on .NET 10.0.15, X64 answered all 50 `ok` (`.scratch/` does not
carry it; the header line names the runtime and the architecture of the run
the table was taken on). The packing table earned its keep on the first run:
a hand computation had put its scaled case's x at 40421, and the library
answers 40447. The port's formula and the library's agree; the hand number
did not, which is why the table comes from runs. The bits are the SSE4.1 x86-64 host's — a host that
takes the library's scalar path instead answers different last bits, and the
run says so.

## Running

```sh
dotnet run --project tools/lookat-oracle
```

It prints one line per case — the name, the inputs, the library's answer as
eight-hex-digit little-endian float bits in x y z w order, and `ok` or `FAIL`
against the table — then a summary, and exits non-zero on any FAIL. The build
needs the NuGet package the pin references, from the local NuGet cache or a
feed; `bin/` and `obj/` under the tool are git-ignored, and a run that must
keep the worktree clean can point the build elsewhere:

```sh
dotnet run --project tools/lookat-oracle -p:ArtifactsPath=<outside the worktree>
```

## Regenerating

After a pin move that touches OpenMetaverse — or on a host whose
normalize path differs — re-run the tool. Every `FAIL` line names the case,
the library's new bits and the table's committed ones; update the table in
`Program.cs` and the constants in `look_at.rs`'s and `terse.rs`'s tests from
the printed output, in that order, and record what moved in the item's
`docs/found/<Qid>.md`. Never edit the Rust constants to match a hand
calculation: the table and the tests both come from this program's runs.

OpenSim-NGC/OpenSim-Tranquillity @ `7dbaf74dd6d4c520d31875b7e37a31fade29323a`
(the `llLookAt` body); OpenSim-NGC/libopenmetaverse @
`a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b` (the library the package builds).
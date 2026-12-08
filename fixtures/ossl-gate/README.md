# OSSL gate fixtures

The pinned `OsslGate.cs` verdicts for the Ferroan OSSL gate (P4.16), from
`cargo xtask ossl-gate-oracle generate`. Do not edit these files by hand.

The generator ([`tools/ossl-gate-oracle`](../../tools/ossl-gate-oracle/README.md))
compiles `Source/Phlox.ScriptEngine/OsslGate.cs` and `Source/InWorldz.Phlox/VM/VMException.cs`
from the task-owned checkout named by `FerroanRef` (`FERROAN_REF`, default
`~/Git/reference`) — the files are compiled from the checkout, not copied into
this repository — and runs them at the revision recorded in `shipped.txt`, the
[REFERENCES.md](../../docs/REFERENCES.md) main pin. The scene graph the gate reads is
the stub set in `Stubs.cs`; the gate's own decision code is the pin's. Nini
0.9.2.16 and OpenMetaverse 1.2.9 are the packages Tranquillity ships, so
`UUID.TryParse`, `Vector3` and the config parser are the pinned ones.

## Files

- `cases.txt` — 49 synthetic configurations, one block per case. A block holds
  the `ini` text, the `host` owner and position, the `item` and `land` facts,
  the `estate`, `gridgods`, `admins` and `presence` facts the decision reads
  (`none` is empty), the `gate` line the pin resolved (master switch and threat
  maximum), one `master`/`test`/`check` line per call with its answer (`ok`, or
  `denied` and the escaped reason or thrown text), and the `warn` lines the pin
  logged. `construct-error` marks a configuration the pin's constructor rejects.
- `shipped.txt` — the shipped `config-include/osslDefaultEnable.ini`, expanded
  with the pin's Nini and read by the pinned gate under an empty scene (the row's
  `NoWorld` stub, which grants no role token). One `pin`, one `gate`, one
  `master` and nine `test` lines, then any `warn` lines.
- `digest.txt` — SHA-256 of `cases.txt` and `shipped.txt` joined, hex and a
  newline. `the_fixtures_are_intact` checks it so a hand edit fails before any
  verdict is compared.

Values escape `\\` as `\\\\`, newline as `\\n`, carriage return as `\\r` and tab
as `\\t`. The threat level of a call is the enum word; the gate's own
`OSFunctionThreatLevel` word is separate and is reported through the maximum it
resolves to (the pin's switch has no `Nuisance` case, so that word falls to
`VeryLow`).

## The Rust test

[`crates/ferroan-scripting/tests/ossl_gate_oracle.rs`](../../crates/ferroan-scripting/tests/ossl_gate_oracle.rs)
feeds the same configurations to the Ferroan gate and compares every master
switch, threat maximum, verdict, thrown text and parse warning. The shipped case
reconstructs the `[OSSL]` section from
[`fixtures/config/region-shipped/resolved.txt`](../config/region-shipped/resolved.txt),
the committed Nini-resolved dump of the region config at the same pin; the
config oracle test proves that dump matches Nini, and the verdict comparison
fails if the reconstruction is not the section the pin read.

## Regenerate

```sh
cargo xtask ossl-gate-oracle generate
cargo xtask ossl-gate-oracle verify
```

The build uses `.scratch/oracle-sources` and `.scratch/ossl-gate-oracle/artifacts`.
The reference checkout is not modified.
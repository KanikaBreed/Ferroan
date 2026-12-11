# Linkset data recording

`cases.json` is the output of [the linkset-data oracle](../../tools/linkset-data-oracle/README.md)
at Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`, which compiles the pin's
`Source/OpenSim.Region.Framework/Scenes/LinksetData.cs` and drives it. That
file is byte-identical at Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`
(git blob `bedc85c3254ec682bd6e33be4df4ac9dd3a53da3`), so the row's "compiled
Pin9 call" and this Pin10 recording are the same bytes.

Regenerate it with `cargo xtask linkset-data generate`.
`cargo xtask linkset-data verify` rebuilds the oracle and requires the same
file. Neither command starts a region, and neither is part of
`cargo xtask check`; the live workflow runs the verify in its "Verify the
oracles" step. `crates/ferroan-scene/src/linkset_store/tests.rs` replays the
recorded steps against the port and compares the whole log, the parsed
documents and the escapes, and checks the fixture's own `revision` against
`docs/REFERENCES.md` before it believes any of it.

The header carries the pin, the culture the run was in (an empty name is the
invariant culture), whether that host had full globalization, and the pin's
`LINKSETDATA_MAX`. Each of the fourteen cases is a `name`, the `steps` that
were run and the `log` the pin answered for them, so the steps are the input
both sides replay and the log is the evidence.

`LinksetData.cs` keeps the byte account, so every step that can move it
records `bytes_used` and `bytes_free` beside its return code, and every step
that lists keys records the pin's own order. That order is cultural —
`SortedList<string, LinksetDataEntry>` uses `Comparer<string>.Default` — and
Ferroan's is ordinal, so the two differ on seven of the 42 key-listing steps
while holding the same keys. [docs/found/Q600.md](../../docs/found/Q600.md)
records the measurement; the document of a full store runs to 135387 bytes, so
its `json-length` step records the length, which the key order does not change.
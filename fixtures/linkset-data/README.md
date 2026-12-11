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

The header carries the pin, the culture the run was in — the invariant
culture, whose empty name is what the oracle pins rather than inherits, so
the key orders and the name are the same on any host — whether that runtime
had full globalization, and the pin's `LINKSETDATA_MAX`. Each of the
twenty-three cases is a `name`, the `steps` that were run and the `log` the pin
answered for them, so the steps are the input both sides replay and the log is
the evidence.

`LinksetData.cs` keeps the byte account, so every step that can move it
records `bytes_used` and `bytes_free` beside its return code, and every step
that lists keys records the pin's own order. That order is cultural —
`SortedList<string, LinksetDataEntry>` uses `Comparer<string>.Default` — and
Ferroan's is ordinal, so the two differ on seven of the 67 key-listing
steps, and the membership differs only for a key built from U+001C–U+001F,
which the pin's comparer makes one key and this store keeps four. Every
`json` step records the document twice, in that cultural order and
re-serialised with `StringComparer.Ordinal`, so a document of more than one
entry is compared byte for byte rather than only through the writer under
test. [docs/found/Q600.md](../../docs/found/Q600.md) records both
measurements. The `empty-store` case runs its `json`, `json-length`,
`json-reload` and `over-limit` steps before the first write and records the
pin's null document and its full 131072 bytes free. The two full stores'
documents run to 131176 and 135387 bytes, so their `json-length` steps
record the lengths, which the key order does not change, and their
`json-reload` steps record the pin's own `DeserializeLinksetData` verdict on
each: `bytes_used` 131073 and 131414 with `bytes_free` clamped at 0, and 2
and 131 entries. The `load-bytes-used-only` case records the column document
that carries `BytesUsed` but no `BytesFree`: the pin's parameterless
constructor's `BytesFree = LINKSETDATA_MAX` survives the deserialisation, so
both sides read the whole account free and `LinksetDataOverLimit` answers
false, and the store re-serialises with the constructor's figure written out —
the withdrawn D195's match, as a recorded figure. The
`write-onto-corrupted-account` case records the wrap a corrupted cell reaches:
an account of `BytesUsed` 2147483647 with `BytesFree` 131072 loads verbatim,
the next write's 6 bytes carry `BytesUsed` past `i32::MAX`, and both sides
answer the pin's unchecked wrap — `BytesUsed` -2147483643, `BytesFree` clamped
at 0, the over-limit verdict flipping — and re-serialise the wrapped figures.

The six Q667 cases run a second store beside the first — the incoming store
`SceneObjectGroup.LinkPartsToGroup` 4345 hands to `MergeLinksetData` — and each
`merge` step records both roots: `source_order`, the key order the pin's
`SortedList` walked; `root_before` and `child_before`, the two accounts the
merge started from; `root` and `child`, the surviving keys, `bytes_used`,
`bytes_free` and entry count each root was left holding; `root_column` and
`child_column`, the `prims.linksetdata` text each would write with its length
and its SHA-256 beside them; and `root_reload` and `child_reload`, what the
pin's own `DeserializeLinksetData` makes of each column, which is the state of
both sides after a restart. A column over 4096 UTF-16 code units is carried by
its length and its digest rather than its text, so the two near-cap cases hold
documents of 131177 and 131176 bytes without putting them in the file. None of
the six sources has a cultural and an ordinal order that differ, which is what
makes a copy that stopped at the cap comparable at all: the pin walks a
`SortedList` and Ferroan a `BTreeMap`, and where the two orders differ and the
cap bites inside the source the two sides copy different keys. Every recorded
source order is asserted to be this store's own, and at least one recorded copy
is asserted to have stopped early, so neither fact can quietly stop being
measured. [docs/found/Q667.md](../../docs/found/Q667.md) records the
measurement and the rest of the row.
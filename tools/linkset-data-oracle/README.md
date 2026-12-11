# Linkset data oracle

Runs the pinned `LinksetData` store and writes the evidence under
`fixtures/linkset-data` for Q600: the four return codes of
`AddOrUpdateLinksetDataKey`, the byte account after every step, the key list,
the reads, the cost table of `LinksetDataEntry.GetCost`, the verdicts of
`LinksetDataEntry.CheckPassword`, the JSON document `SerializeLinksetData`
writes, what `DeserializeLinksetData` makes of it, and the escapes the
serializer applies. It does not run Ferroan.

`LinksetData.cs` is byte-identical at Pin9 `41f18f983b` and Pin10
`7dbaf74dd6` (git blob `bedc85c3254ec682bd6e33be4df4ac9dd3a53da3`), and the
oracle is built at Pin10, which [REFERENCES.md](../../docs/REFERENCES.md) and
[D157](../../docs/DECISIONS.md) name for everything but the five
`cargo xtask jolt` oracles. The fixture's `revision` field is that pin, and
`ReferenceMismatch` in `Program.cs` refuses to write unless the `FerroanRef`
the build baked into the assembly, the pin `docs/REFERENCES.md` records and
that checkout's own `HEAD` all agree with the `--revision` argument.

## It needs no full clone

`LinksetData.cs` 13 builds its static logger with
`LoggerProvider.CreateLogger`, so the project compiles three files from the
pin — `Source/OpenSim.Region.Framework/Scenes/LinksetData.cs`,
`Source/OpenSim.Framework/LoggerProvider.cs` and
`Source/OpenSim.Framework/DeferredLogger.cs` — and references only the NuGet
package `Microsoft.Extensions.Logging.Abstractions` 10.0.15. No pin `.csproj`
is built, so the pin's `Directory.Build.props` never injects
Nerdbank.GitVersioning and the reference checkout's depth does not matter.
That is the difference from `tools/money-oracle` and `tools/skywater-oracle`,
which reference pin projects and so require a full clone of the pin.

Set `FERROAN_REF` to the absolute reference checkouts root. The xtask runner
does not: it checks the pins out under `.scratch/oracle-sources`
(`xtask/src/oracle_reference.rs`) and passes that clone as `-p:FerroanRef`, so
the root equality guard an oracle like `tools/object-say-oracle` carries would
refuse the very build the runner sets up.

```sh
FERROAN_REF=/abs/path/to/reference-root cargo xtask linkset-data generate
FERROAN_REF=/abs/path/to/reference-root cargo xtask linkset-data verify
```

`verify` rebuilds, re-runs and requires the same bytes. Neither command starts
a region, and the run is reproducible: two runs over the same pin write
identical bytes.

## What the recording holds

Fifteen cases, each a fresh store and a list of steps, with the pin's answer
to every step recorded beside it. `crates/ferroan-scene/src/linkset_store/tests.rs`
replays the steps and compares the whole log, so a wrong order of the pin's
four tests is a difference in the comparison rather than a number copied out
of the C#. The cases that carry the row's evidence:

| Case | What it decides |
| --- | --- |
| `empty-store` | an empty store's `json` is `null`, its `json-length` is −1 and its account is the whole 131072 bytes free |
| `new-key` | a new key answers 0 and is charged its UTF-8 cost; an empty stored password accepts any pass |
| `blank-key` | `""`, `" "`, `"\t\n"`, U+00A0, U+2003 + U+3000 and U+000B answer 2 and move the account not at all; U+200B is not whitespace, so `"k<U+200B>"` is stored, and neither is U+001C, which is stored and charged 2 bytes |
| `unchanged-value` | the stored password is tested before the value, so a wrong pass answers −1 and the right one 2; an unchanged value does not store the new password |
| `bad-password` | a wrong pass refuses a write and a read alike |
| `password-change` | a stored password is immutable; the only transition is from an empty one, and the old cost leaves before the new one is charged |
| `empty-stored-password` | `CheckPassword` is ordinal and exact, and an empty stored password accepts any supplied pass |
| `cost` | `GetCost` counts UTF-8 bytes, skips a whitespace-only value, charges a blank key nothing, and applies the 32-byte password floor on both sides of it |
| `read-missing`, `empty-value` | the three ways a read answers the empty string, and an empty value is storable and costs nothing |
| `escaping`, `escaping-key` | the serializer's escapes, character for character, in a single-key document that is byte-identical to what Ferroan writes |
| `one-byte-free`, `full-store` | TB224 and section 5 item 6: one write carries `BytesUsed` past 131072 and answers 0, every later write answers 1, and `json-reload` records what the pin's own `DeserializeLinksetData` makes of the over-cap document — the account and the entry count, not the 131 KiB text |
| `key-order` | the pin's cultural key order, recorded beside the culture it came from |

The oracle pins `CultureInfo.CurrentCulture`, `CurrentUICulture` and both
`DefaultThreadCurrent…` properties to the invariant culture before it runs
anything, as `tools/estate-oracle` 23–24 and
`tools/avatar-oracle/ConnectorCases.cs` 84 do. The fixture names the
culture and records the key orders it produced, so an unpinned oracle would
write different bytes on a runner whose locale is not this host's and
`verify` — which compares the whole file — would fail there for a reason
with nothing to do with the store. Pinning changes no byte here, and
`globalization` stays a measurement of the runtime rather than a choice:
it answers `full` when `new CultureInfo("en-US")` succeeds.

Every `json` step logs its document twice: `document` in the pin's cultural
key order and `ordinal` re-serialised with `StringComparer.Ordinal`, which is
the order Ferroan's `BTreeMap` holds. The second is what a document of more
than one entry is compared byte for byte against, since the first is
re-written by the writer under test when it is read back.

Two things the recording states rather than decides. The key order of a
document is the order of the pin's `SortedList<string, LinksetDataEntry>`,
whose comparer is `Comparer<string>.Default` and therefore culture-sensitive,
so the fixture names the culture at the top and the `key-order` case records
the order it produced; Ferroan orders ordinally and
`docs/found/Q600.md` records the measurement. And the two full stores' documents
run to 131176 and 135387 bytes, so `json-length` records their length — which
does not depend on the key order — and `json-reload` records the pin's own
`DeserializeLinksetData` verdict on each, the account and the entry count
rather than the text.

`Clear`, `Count`, `DeleteLinksetDataKey`, `FindLinksetDataKeys`,
`GetLinksetDataSubList`, `LinksetDataCountMatches`, `LinksetDataMultiDelete`
and `MergeLinksetData` are not driven: they are P5.49 (Q601) and P5.50 (Q667).
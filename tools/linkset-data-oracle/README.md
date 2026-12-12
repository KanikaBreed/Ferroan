# Linkset data oracle

Runs the pinned `LinksetData` store and writes the evidence under
`fixtures/linkset-data` for Q600, Q601 and Q667: the four return codes of
`AddOrUpdateLinksetDataKey`, the byte account after every step, the key list,
the reads, the cost table of `LinksetDataEntry.GetCost`, the verdicts of
`LinksetDataEntry.CheckPassword`, the JSON document `SerializeLinksetData`
writes, what `DeserializeLinksetData` makes of it, the escapes the serializer
applies, and — since Q601 — `Clear`, `DeleteLinksetDataKey`,
`FindLinksetDataKeys`, `GetLinksetDataSubList`, `LinksetDataCountMatches` and
`LinksetDataMultiDelete`, including the exception each pattern method raises for
a pattern the runtime refuses, the case mapping those three fold with, and a key
past the subject cap the script regex calls run under, and — from Q667 — what
`MergeLinksetData` leaves both roots holding, the `prims.linksetdata` column
each of them would write, and what a column document carrying `BytesUsed` but no
`BytesFree` loads as. It does not run Ferroan.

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

Thirty-three cases, each a fresh store and a list of steps, with the pin's answer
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
| `load-bytes-used-only` | a column document carrying `BytesUsed` but no `BytesFree`: the parameterless constructor's `BytesFree = LINKSETDATA_MAX` survives the deserialisation, `LinksetDataOverLimit` is false on both sides and the store re-serialises with the constructor's figure — the withdrawn D195's match, as a recorded figure |
| `write-onto-corrupted-account` | a cell no writer produces — `BytesUsed` i32::MAX with the whole account free — loads verbatim, and the next write's charge wraps the way the pin's unchecked `int` does: `BytesUsed` -2147483643, `BytesFree` clamped at 0, the over-limit verdict flipping, and the document re-serialised with the wrapped figures |
| `delete-key` | Q601: `DeleteLinksetDataKey`'s three codes and the order of its tests — a blank key before the empty store, an absent key, then a password that does not match answering 1 and leaving the key, then 0 with the cost given back; an unprotected key goes by any pass and an empty value gives nothing back |
| `find-and-list` | Q601: `GetLinksetDataSubList`, `FindLinksetDataKeys` and `LinksetDataCountMatches` over the eight mixed-case keys whose cultural and ordinal orders differ, whole-list only, plus the two patterns the runtime refuses |
| `find-window` | Q601: the same three calls over five lowercase keys whose two orders the recording shows to be one order, so a window compares exactly — `start` past the end, `count` below 1, `int.MinValue` and `int.MaxValue` starts, and the negative starts the row claims throw |
| `pattern-on-empty-store` | Q601: the four early returns. `LinksetDataCountMatches` answers 0 at 254 and `LinksetDataMultiDelete` answers at 277 before they build a `Regex`, while `FindLinksetDataKeys` builds one at 208 whatever its key list holds, so a refused pattern throws from an empty store there alone |
| `multi-delete` | Q601: a matching key whose stored password does not match stays and is counted in `not_deleted`, one with an empty stored password goes by any pass, the account gives each deleted key's cost back, a refused pattern deletes nothing, and a pattern that matches nothing counts nothing |
| `clear`, `clear-a-full-store` | Q601: `Clear` puts the account back to 0 and 131072, including from the store TB224's write leaves past the maximum, and a cleared store serialises to `null` again |
| `case-invariant-i-family` | Q601: the `RegexOptions.CultureInvariant` fold those three build with, over the `i` family — `i`, `I`, U+0130 and U+0131 — and the patterns `(?i)i`, `(?i)I`, `(?i)[a-z]` and `(?i)`U+0130, through find, count and multi-delete in that order. The current culture's mapping answers differently on exactly one pair of characters, so both answers are worth recording and only one of them is the pin's |
| `case-invariant-backreference` | Q601: the same mapping where a backreference compares at run time rather than at the parse. `(?i)(U+0130)\1` captures U+0130 and compares it with the unit after it, which the invariant mapping leaves unmatched and the current culture's folds to `i` and `I` |
| `key-past-the-subject-cap` | Q601: a 70,000-unit key, which the pin matches, counts and deletes because .NET caps no subject. The `write-long` step carries its shape — 70,000 units, `L` for the body and `Z` for the tail — rather than its text, every key list over 4096 code units is recorded as a length and a SHA-256, and the tail unit is what a matcher that stopped at the script engine's 65,536 would miss |

The six Q667 cases each run a second store beside the first — the incoming
store `SceneObjectGroup.LinkPartsToGroup` 4345 hands to
`MergeLinksetData` — and every `merge` step records both roots. The cases that
carry the row's evidence:

| Case | What it decides |
| --- | --- |
| `merge-basic` | a whole merge: the root's own key wins over the incoming one, the incoming entries arrive with their passwords, and the incoming store is cleared and its account reset from 60 bytes to a fresh 0 |
| `merge-near-cap` | a destination one byte from the cap: its own key is skipped before the cap is tested, the first incoming key is copied and carries `BytesUsed` to 131074 with `BytesFree` clamped at 0, and the keys after it are never visited — section 5 item 17's loss. Later writes answer 1, including the shrinking one |
| `merge-over-limit` | a destination already over the cap: the copy stops at the first candidate and every key of the source is lost |
| `merge-seeded-column` | the incoming store is a column document loaded the way `SQLiteSimulationData.cs` 1958 loads one, and it carries the three shapes the copy distinguishes: a blank key skipped, a key the root holds skipped, and a new key copied and charged. The document's account is 23, not the 57 its entries cost, and is read verbatim |
| `merge-loaded-root` | the destination is a column document whose account does not match the sum of its entries, so the merge answers 76 where one that rebuilt its account from the entries it holds would answer 41 |
| `merge-empty-child` | `MergeLinksetData` itself has no `Count() > 0` guard — that is the caller's, at `SceneObjectGroup.cs` 4335 — so an empty source runs the loop zero times and still clears |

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

A `merge` step logs both roots rather than one figure for the pair.
`source_order` is the key order the pin's `SortedList` walked, and it is the
one list the Rust side's `normalise` does not sort, because a source whose
cultural and ordinal orders differ would copy different keys wherever the cap
bites inside it; `the_merge_source_order_is_the_pins_and_not_the_ordinals`
holds every recorded source to an order this store can reproduce, and requires
that at least one of them stopped at the cap. `root_before` and `child_before`
are the two accounts the merge started from, `root` and `child` the two it left
each holding — surviving keys, `BytesUsed`, `BytesFree` and the entry count,
each on its own side and none collapsed to a total. `root_column` and
`child_column` are the `prims.linksetdata` text each root would write, in the
ordinal key order Ferroan holds, with `root_column_length` and
`root_column_sha256` beside them: a column over `ColumnRecordLimit` (4096
UTF-16 code units) is carried by its length and its digest instead of its text,
which is what keeps a near-cap case out of the fixture at 131 KiB.
`root_reload` and `child_reload` are what the pin's own
`DeserializeLinksetData` makes of each column — the state of both sides after a
restart, with the account, the entry count and the surviving keys.

Q601's six methods are driven, and a step whose call threw records the
exception's type name and message instead of an answer, because which of the two
a negative `start` raises is one of the row's claims and the recording holds
whichever the pin does.

`Count` 52–58 is not driven either, and no one row owns it: three of its four
callers at the pin are the `llLinksetData*` functions on P4.G4.1 to P4.G4.3
(`LSL_Api.cs` 21354 and `LSLSystemAPI.cs` 17123 and 17248), and the fourth is
the link-merge path at `SceneObjectGroup.cs` 4335 on P5.50 (Q667), in the block
that calls `MergeLinksetData`; [docs/found/Q601.md](../../docs/found/Q601.md)
carries the measurement.

The pin's `LinksetData.cs` 208, 257 and 280 build `new Regex(pattern,
RegexOptions.CultureInvariant)` with no match timeout, and the recording keeps
that unbounded match: section 5 item 15 of [the Phase 5
plan](../../docs/plans/PHASE5-REGION-FEATURES.md), decided by the maintainer on
10 December 2026, has Ferroan bound it under
[`linkset.pattern-match-timeout`](../../docs/LIMITS.md) and no case here can
show the bound firing, because a case that fired it would be a case the pin
never answers. `crates/ferroan-scene/src/linkset_store/tests.rs` carries that
bound's own test. The option is recorded too, and the fold it makes is the one
thing the two mappings answer differently on: the invariant mapping leaves
U+0130 out of the `i` family, so `case-invariant-i-family` and
`case-invariant-backreference` hold the pin's answers for the family and for a
backreference, and `key-past-the-subject-cap` holds the three verdicts for a
key past the script engine's cap, which the pin matches because .NET caps no
subject. An earlier version of this README said the pinned culture meant a
culture-sensitive pattern was not one this recording could decide. That was
wrong: a `RegexOptions.CultureInvariant` match does not read the culture at
all, so the recording decides it, and `\w` was named there as culture-sensitive
when it is a category read that holds the same 50,419 units under both
cultures.

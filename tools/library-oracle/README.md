# Library oracle

A .NET 10 console program that runs the pinned `LibraryService` — the
in-process service Robust's login loads (`Source/OpenSim.Services.InventoryService/LibraryService.cs`;
`LLLoginService.cs` 278-284 reads `[LoginService] LibraryService`) — over the
shipped `AppData/inventory/Libraries.xml` and the folders and items files it
names. The program is a C# exception in [D13](../../docs/DECISIONS.md): it has
to run Tranquillity's own types. Nothing from that checkout is copied into
this repository.

It records what Q28f compares: `GetAllFolders` (LibraryService.cs:273) and
`GetMultipleItems` (:304), the whole tree in the pin's answer order, a digest
of the order-sensitive canonical form, and representative literal cases, in
[fixtures/library/tree.json](../../fixtures/library/tree.json). Ordinary
`cargo xtask check` does not run it.

```sh
cargo xtask library generate   # re-record the fixture from the pin
cargo xtask library verify     # re-run the pin against the committed fixture
cargo xtask library compare    # the Rust tree against the pin's live answers
```

All three build the oracle against the `docs/REFERENCES.md` pin checked out
under `.scratch/oracle-sources` (`FERROAN_REF`, default `~/Git/reference`),
refuse a checkout that is not clean or not at the pin, and keep build
products under `.scratch/library-oracle/`. The reference root must be one
absolute path: `dotnet` resolves a symlinked `FerroanRef` inconsistently
between NuGet's graph and MSBuild's, and the pinned project then restores
without its project references. `cargo xtask` passes the prepared clone's
real path; a manual `dotnet build` must pass `-p:FerroanRef=<absolute path>`
too.

## What it records

- **The tree**: every folder in the `GetAllFolders` enumeration order — the
  root first, then `TraverseFolder`'s order (all direct children, then each
  child's subtree) — with id, parent, name, type, version, owner, its child
  ids and its item ids in dictionary order; every item in that folder order
  with all the fields `ReadItemFromConfig` writes and the constructor
  defaults it leaves (`group_id`, `group_owned`, `sale_price`, `sale_type`,
  `creator_id`, `owner`).
- **`CreationDate` is excluded from the digest**: `InventoryItemBase`
  initialises it to the wall clock at construction
  (`InventoryItemBase.cs:391`) and the Rust loader does the same, so the two
  runs cannot agree on its value. The fixture records
  `creation_date_near_now` instead, and the Rust side asserts the same about
  its own items.
- **Probes of `GetMultipleItems`**: the empty id list, the zero id, the root
  id, an id list that mixes unknown and known ids (unknown ids are dropped),
  and a reversed pair (answers follow the request order). All of them answer
  `null` when nothing is found, which is Ferroan's `items_by_id` `None`.
- **The digest**: SHA-256, lowercase hex, over the canonical form below. The
  fixture stores the digest and the counts, not the whole tree, so any
  difference in order, filtering or one field fails the comparison.

The canonical form, implemented identically in `Program.cs` and
`crates/ferroan-services/tests/library_tree.rs`:

```text
folder|id|parent|name|type|version|owner|child-ids|item-ids
item|id|asset_id|folder|name|description|asset_type|inv_type|current|next|
     |everyone|base|group|flags|group_id|group_owned|sale_price|sale_type|
     |creator|owner
```

Fields `|`-separated, lines `\n`-separated with no trailing newline, UTF-8;
ids lowercase hyphenated; numbers decimal invariant; `name` and
`description` escaped (`\` to `\\`, `|` to `\p`, newline to `\n`, carriage
return to `\r`, tab to `\t`, in that order). Folders come first in the
`GetAllFolders` order, then items in the collection order.

## The stack it pins

The fixture records the runtime, the Nini package and the OpenMetaverse
assembly. `nini-core` 0.9.2.16 and `UtopiaSkye.OpenMetaverse` 1.2.9 (whose
assembly carries version 1.2.0.0, the same string
[fixtures/nini/round.txt](../../fixtures/nini/round.txt) records) are
rejected on mismatch, because they do the parsing. The runtime is recorded,
not refused: the shipped documents are plain UTF-8 without declarations, so
no runtime name table or encoding registry is involved — unlike the nini
oracle's probes.

## The fixture's cases

The header carries the pin, the stack, the control file path relative to the
checkout and the library name (`OpenSim Library`, the Robust ini's value and
the pin's default). The cases spell out the root folder (its version is the
`RootVersion` section's 429), the three-deep Scripts chain, the Settings
group with its four children, and the two big library folders — plus the
first item of each of those folders that carries items — and the probes.
Every case id is asserted to exist: a pin move that drops one fails the run
loudly instead of silently shrinking the fixture.

## Regenerating the fixture

1. Nothing to move: the packages and the checkout pin are above.
2. `cargo xtask library generate`; it overwrites `fixtures/library/tree.json`.
3. `cargo xtask library verify` must print `verify match`, and
   `cargo xtask library compare` must pass. A changed digest fails both;
   investigate before touching any expectation.

The output is deterministic on one checkout: no timestamps, no paths beyond
the recorded control suffix, no random ids. The runtime line can differ
between machines.
# NPC

The output of [tools/npc-oracle](../../tools/npc-oracle/README.md) on Pin10
`7dbaf74dd6d4c520d31875b7e37a31fade29323a`: the configuration verdicts Q627
compares against. The stack is .NET 10 (no patch recorded, see below), Nini
0.9.2.16 and OpenMetaverse 1.2.9; the first lines of every file here record the
pin, the two packages and the sender.

`config.txt` holds one block per variant, each the escaped section text the
pinned `NPCModule.Initialise` ran on and the fields read back out of it —
`Enabled`, `NPCOptionFlags` as an int and as the four booleans the pin's own
enum gives, and `m_MaxNumberNPCperScene`, the private cap field the create test
at `NPCModule.cs` 162–166 reads — or the exception `Initialise` threw with its
message. There are thirty-two blocks: thirty synthetic variants and two
runs of the pin's shipped `RegionServerDefaults.ini`, `shipped-section` on the
`[NPC]` block extracted from that file (2829–2850, every key commented) and
`shipped-master` on the whole file. The two agree: `enabled true`, `flags 15`
— the four option flags at `0x01`, `0x02`, `0x04` and `0x08`; `objectGroup`
`0x10` is never set by `Initialise` — and `max 40`, the field initial. A
missing section records `enabled false` with the flags at 0, `section-lower-miss`
records the same for a section spelled `[npc]` — Nini matches the section name
exactly as it matches the keys, and a keyless lowercase section is the one
spelling that tells an exact-case test from a case fold, since `[npc]` carrying
`Enabled = false` answers false either way — and
`disabled-keeps-initial-cap` sets the cap to 7 and every flag false beside
`Enabled = false` and still records `max 40`, because those reads sit inside
`if (Enabled)` (60–75). Four variants record a throw: `ArgumentException` on an
`Enabled` that is neither `true` nor `false` (including empty), `FormatException`
on `MaxNumberNPCsPerScene = seven` and `OverflowException` on `2147483648`.

The thirty synthetic variants are twenty configuration cases, four that
clear exactly one option flag, and six cap-gate cases. The four flag cases exist
because `flags-false` clears all four and every other variant sets them, so on
those two alone the recorded int is 15 or 0 and a wrong bit position would still
match; `flags-not-owned-false`, `flags-sense-false`, `flags-clone-false` and
`flags-group-false` record 14, 13, 11 and 7, which pins each of the four bits of
`NPCOptionsFlags` (`INPCModule.cs` 38–41) on its own.

The six `gate-` variants go past `Initialise`: the oracle runs the pinned
`CreateNPC` with a root-presence count recorded as `create_count`, and records
`circuits` — how many circuits the create registered at `NPCModule.cs` 227, which
the cap test at 162–166 returns before — and `avatar_exception`, whether the
avatar constructor's catch logged (190–194). A refusal at the gate is therefore
`circuits 0` with no exception, and a create the gate admitted is `circuits 1`.
The returned id cannot carry that: the stub avatar draws none and the real
constructor draws a random id. The six are cap 40 at count 40 and at 39, cap 7 at
7 and at 6, and cap 0 and −1 each at 1000 — the last two are the row's "a
configured 0 is unlimited, and so is a negative value", recorded rather than read
off five lines, and the boundary pair at each of the two caps is what tells a `>`
from a `>=`.

`digest.txt` is the lowercase hex SHA-256 of `config.txt`'s text plus a
newline. The fixture records no runtime line on purpose: neither a Nini read nor
the module's field assignment consults a runtime table, so a .NET 10 patch
change alters no byte and `verify` stays green across one. The run is
reproducible — two runs over the same pin write identical bytes, and regenerating
over the committed files leaves `git status` clean.

The Rust side compares against these files, never a Ferroan round trip:
`npc_verdicts_match_the_npc_oracle` in `crates/ferroan-region/src/config.rs`
runs every resolvable section through the `[NPC]` resolver and compares
`enabled`, the four flags, the flag int and the cap, requires `cap_allows` to
answer what the pin's own cap test answered for the same count, asserts that the
resolver stops startup where the pin threw, and asserts that `shipped-master` —
which carries no section text, only the marker `<the pin's RegionServerDefaults.ini, embedded>` —
is the one variant it skips, so nothing the pin recorded goes unchecked. The
frame-side behaviour the fixture cannot show (the seat with no viewer circuit,
and the module-off refusal) is in `crates/ferroan-scene/src/frame.rs`. The
findings this row recorded are [docs/found/Q627.md](../../docs/found/Q627.md).
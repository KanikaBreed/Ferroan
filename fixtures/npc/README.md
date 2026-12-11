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
message. There are twenty-one blocks: nineteen synthetic variants and two runs
of the pin's shipped `RegionServerDefaults.ini`, `shipped-section` on the
`[NPC]` block extracted from that file (2829–2850, every key commented) and
`shipped-master` on the whole file. The two agree: `enabled true`, `flags 15`
— the four option flags at `0x01`, `0x02`, `0x04` and `0x08`; `objectGroup`
`0x10` is never set by `Initialise` — and `max 40`, the field initial. A
missing section records `enabled false` with the flags at 0, and
`disabled-keeps-initial-cap` sets the cap to 7 and every flag false beside
`Enabled = false` and still records `max 40`, because those reads sit inside
`if (Enabled)` (60–75). Four variants record a throw: `ArgumentException` on an
`Enabled` that is neither `true` nor `false` (including empty), `FormatException`
on `MaxNumberNPCsPerScene = seven` and `OverflowException` on `2147483648`.

`digest.txt` is the lowercase hex SHA-256 of `config.txt`'s text plus a
newline. The fixture records no runtime line on purpose: neither a Nini read nor
the module's field assignment consults a runtime table, so a .NET 10 patch
change alters no byte and `verify` stays green across one. The run is
reproducible — two runs over the same pin write identical bytes, and regenerating
over the committed files leaves `git status` clean.

The Rust side compares against these files, never a Ferroan round trip:
`npc_verdicts_match_the_npc_oracle` in `crates/ferroan-region/src/config.rs`
runs every resolvable section through the `[NPC]` resolver and compares
`enabled`, the four flags and the cap, asserts that the resolver stops startup
where the pin threw, and asserts that `shipped-master` — which carries no
section text, only the marker `<the pin's RegionServerDefaults.ini, embedded>` —
is the one variant it skips, so nothing the pin recorded goes unchecked. The
frame-side behaviour the fixture cannot show (the seat with no viewer circuit,
and the module-off refusal) is in `crates/ferroan-scene/src/frame.rs`. The
findings this row recorded are [docs/found/Q627.md](../../docs/found/Q627.md).
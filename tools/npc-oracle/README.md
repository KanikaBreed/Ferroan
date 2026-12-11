# NPC oracle

Runs the pinned `NPCModule` — compiled from the pin as single files — against
the pin's own Nini, and writes the configuration evidence under
`fixtures/npc` for Q627: which `[NPC]` section enables the module, the four
option flags it sets, and the per-scene creation cap it read. For every variant
it records the three resolved fields and the private `m_MaxNumberNPCperScene`,
or the exception `Initialise` threw with its message. It also runs the pin's
shipped `RegionServerDefaults.ini` twice, once through the `[NPC]` block
extracted from that file and once through the whole file, so the stock region
is recorded from the pin's own bytes and not from a transcription.

It is not part of `cargo xtask check`. Set `FERROAN_REF` to the absolute
reference root:

```sh
FERROAN_REF=/abs/path/to/reference-root cargo xtask npc-oracle verify
FERROAN_REF=/abs/path/to/reference-root cargo xtask npc-oracle generate
```

`generate` rewrites `fixtures/npc/config.txt` and its `digest.txt`; `verify`
regenerates into memory, compares byte for byte, names the first differing
line, and then checks the digest. The run is reproducible: two runs over the
same pin write identical bytes. The fixture records the pin, Nini 0.9.2.16 and
OpenMetaverse 1.2.9 but deliberately **no runtime line** — neither a Nini read
nor the module's field assignment consults a runtime table, so a .NET 10 patch
change alters no byte. The recording host had SDK 10.0.114 with
`Microsoft.NETCore.App` 10.0.14 and 10.0.15 installed; the project's
`runtimeconfig` asks for 10.0.0 and rolls forward, so no `--fx-version` flag is
needed and none of the verdicts depends on which patch answered.

## The reference root needs no full clone

[The money oracle](../money-oracle/README.md) builds against the pin's project
references, so the pin's `Directory.Build.props` injects Nerdbank.GitVersioning
tree-wide and a depth-1 checkout fails with "Shallow clone lacks the objects
required to calculate version height". This oracle has **no pin
`ProjectReference`**: it compiles `NPCModule.cs`, `INPCModule.cs`,
`PresenceType.cs`, `IRegionModuleBase.cs` and `ISharedRegionModule.cs` from the
reference checkout as single files (`NpcOracle.csproj`) against the NuGet
packages and the world doubles in `Stubs.cs`, so the shared depth-1 reference
root builds it as it stands. `xtask` still checks that the root's
`OpenSim-Tranquillity` HEAD equals the `REFERENCES.md` pin and is clean before
it runs, and the program takes the 40-hex revision as an argument and rejects
anything else.

## What the doubles stand in for

`Stubs.cs` holds the world the pinned module touches and nothing else:
`RegionInfo` and the logging provider, `IAvatarFactoryModule` and
`IAttachmentsModule`, `AvatarAppearance`, `AgentCircuitData`,
`AuthenticateHandler`, `ScenePresence` and `Scene`, and an `NPCAvatar`
implementing `INPC`. They exist so the real
`NPCModule.Initialise` compiles and runs; `Initialise` reads only the
`IConfigSource`, so **no verdict in the fixture depends on a double**. The
doubles matter to `CreateNPC`, `DeleteNPC` and the chat paths, which this oracle
does not drive — those are P5.41 to P5.44, and the bot module's session is
P5.45.

The cap field `m_MaxNumberNPCperScene` (`NPCModule.cs` 48) is private, so the
oracle reads it by reflection with `BindingFlags.Instance | BindingFlags.NonPublic`
and throws `the pin's cap field moved or was renamed` if the field is gone,
rather than recording a default that would look like a verdict.

## Variants

Nineteen synthetic sections plus the two shipped runs. They are chosen to tell
apart the implementations a wrong port would have: a missing section against a
bare one (`Configs["NPC"]` null against a keyless section that exists);
`Enabled` true, false, padded and upper-cased, empty and garbage (the two
throws); the cap at its default, 0, −1, 7, `+12` and `007`, plus `seven` and
`2147483648` as the `FormatException` and `OverflowException`; the four flags
all false; a wrongly cased `enabled` and a wrongly cased set of flags, which
miss their exact-case reads and leave the defaults; and a disabled section that
sets the cap to 7 and every flag false, which records the cap still at 40
because the flag and cap reads sit inside `if (Enabled)` (60–75).
# NPC oracle

Runs the pinned `NPCModule` — compiled from the pin as single files — against
the pin's own Nini, and writes the evidence under `fixtures/npc` for Q627: which
`[NPC]` section enables the module, the four option flags it sets, the per-scene
creation cap it read, and what the cap test at `NPCModule.cs` 162–166 answered.
For every variant it records the three resolved fields and the private
`m_MaxNumberNPCperScene`, or the exception `Initialise` threw with its message;
the six `gate-` variants then run the pinned `CreateNPC` and record whether it
registered a circuit. It also runs the pin's shipped `RegionServerDefaults.ini`
twice, once through the `[NPC]` block extracted from that file and once through
the whole file, so the stock region is recorded from the pin's own bytes and not
from a transcription.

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
`IConfigSource`, so **no configuration verdict in the fixture depends on a
double**. The cap-gate verdicts depend on two of them and only on their counts:
`Scene.GetRootNPCCount` answers the number the variant supplies, and
`AuthenticateHandler` counts the circuits `CreateNPC` registers, which the cap
test returns before. A create the gate admits reaches `AddNewAgent`, whose stub
records nothing, and `Scene.TryGetScenePresence` answers false, so the admitted
path is exercised far enough to count a circuit and no further. The logger
records only while a gate probe runs, so a configuration recording that reaches
it still throws. `DeleteNPC` and the chat paths are not driven at all — those are
P5.41 to P5.44, and the bot module's session is P5.45.

The cap field `m_MaxNumberNPCperScene` (`NPCModule.cs` 48) is private, so the
oracle reads it by reflection with `BindingFlags.Instance | BindingFlags.NonPublic`
and throws `the pin's cap field moved or was renamed` if the field is gone,
rather than recording a default that would look like a verdict. The root-presence
count the gate compares is `Scene.GetRootNPCCount`, which at this pin delegates
to the root-agent count (`Scene.cs` 5708–5711, TB308); the oracle supplies that
number, so no verdict here depends on which counter the pin meant and the
count's source is P5.41's decision (`docs/found/Q627.md`).

## Variants

Thirty synthetic sections plus the two shipped runs, chosen to tell apart
the implementations a wrong port would have.

Twenty configuration cases: a missing section against a bare one
(`Configs["NPC"]` null against a keyless section that exists); `Enabled` true,
false, padded and upper-cased, empty and garbage (the two throws); the cap at its
default, 0, −1, 7, `+12` and `007`, plus `seven` and `2147483648` as the
`FormatException` and `OverflowException`; the four flags all false; a wrongly
cased `enabled` and a wrongly cased set of flags, which miss their exact-case
reads and leave the defaults; a keyless section spelled `[npc]`, which records
`enabled false` because the section name is exact-case too — and only that
spelling tells an exact match from a fold, since `[npc]` carrying
`Enabled = false` answers false either way; and a disabled section that sets the
cap to 7 and every flag false, which records the cap still at 40 because the flag
and cap reads sit inside `if (Enabled)` (60–75).

Four clear exactly one option flag, because with `flags-false` (all four false)
and every other variant (all four true) the recorded int is only ever 15 or 0,
and a comparison that got a bit position wrong would still match. They record
14, 13, 11 and 7, pinning each of `NPCOptionsFlags`' four bits
(`INPCModule.cs` 38–41) on its own.

Six run the pinned `CreateNPC` against the cap test: cap 40 at a root count of 40
and of 39, cap 7 at 7 and at 6, and cap 0 and −1 each at 1000. The boundary pair
at each cap is what tells a `>` from a `>=`, and the last two are the row's "a
configured 0 is unlimited, and so is a negative value" recorded from the pin's
own gate rather than read off its five lines. Each records `circuits`, which the
cap test returns before (`NPCModule.cs` 162–166 against 227), and
`avatar_exception`, so a refusal at the gate cannot be confused with a create
that failed after passing it.
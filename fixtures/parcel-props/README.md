# Parcel edit observations from Pin10

`observations.json` records what the pinned `LandObject.UpdateLandProperties`
(`Source/OpenSim.Region.CoreModules/World/Land/LandObject.cs` 528-722 at
Tranquillity `7dbaf74dd6d4c520d31875b7e37a31fade29323a`) stores and answers
for 62 inputs. `tools/parcel-props-oracle` produces the file: a real `Scene`
over a real `RegionInfo`, the real `DefaultPermissionsModule` installed
through `Initialise` and `AddRegion` — the path that wires
`CanEditParcelProperties` into the scene's permission event
(`PermissionsModule.cs` 241, 273) — a recording `ILandChannel` proxy that
captures the `LandData` handed to `UpdateLandObject` (719), and a proxy
`IClientAPI` that supplies `AgentId`. Nothing here reimplements the decision.

Each record carries the input (`cases[].input`: actor, memberships and powers,
user level, the parcel before the edit including its stored landing point,
sale, pass values and SeeAVs, the estate and region flags) and what the pin
observed (`cases[].observed`: `updated`, `snapSelection`, `needOverlay`,
`landOptions`, `storedLocalId`, and the full `LandData` before and after).
`landOptions` is the `CanEditParcelProperties(LandOptions)` gate
`SetParcelOtherCleanTime` reads (`LandManagementModule.cs` 2384), computed
after the edit because `UpdateLandObject` (252-275) replaces the land object's
`LandData`.

## Case design

- The UDP packet carries every field `LLClientView.cs` 10908-10930 reads, so a
  case that does not set one has the update echo the parcel's stored value —
  what the viewer's cached copy sends back. The packet's `Flags` field is not
  read by the handler and no case sets it.
- Every case sets the parcel's current flags (`0x2800204b`, `LandData`'s own
  default at LandData.cs 60-64) and the flags the update sends, so the stored
  flags show the delta arithmetic: preserved bits plus the sent bits inside
  the actor's delta.
- The row's named cases are all here: the name change, the `ForSale` change,
  a landing point inside, one outside (the stored point stays), one past int's
  range (the pin's unchecked cast refuses it and the stored point stays) and
  the zero vector (the pin stores it — a cleared field resets the point) — sent twice, because the west half holds cell (0, 0) and so cannot tell that disjunct (624-626) from a plain containment check: `landing-zero-on-an-empty-bitmap` sends the same cleared field to a parcel whose bitmap holds no cell, where containment refuses every point and only the disjunct stores it — the session
  drop is the circuit's and is not this oracle's, `UseBanList` forced on when
  a ban entry exists (705-711), the estate `DenyMinors`/`DenyAnonymous`
  forcing (687-699, including over an actor whose delta holds no ban bits),
  and the `GroupID` rule (584-591) for a clear, the current group, an
  administrator, a member, the owner sending a group they are not in, and a
  group-owned parcel that takes no group at all.
- The estate's two stored bits force only where the region enforces them: the
  `EstateSettings.DenyMinors`/`DenyAnonymous` getters (236-239, 156-159) AND
  the stored bit with `DoDenyMinors`/`DoDenyAnonymous`, which
  `EstateManagementModule.RegionLoaded` (118-124) sets from the two
  `[EstateManagement]` ignore keys. `estate-deny-minors-ignored` and
  `estate-deny-anonymous-ignored` answer one key false against its stored bit
  and record the bit staying out of the stored flags — `0x2800204b` unchanged,
  against `0xa800204b` (DenyAgeUnverified, 2^31) and `0x2840204b`
  (DenyAnonymous, 2^22) for the enforced pair.
- The sale gate's three deed bits (595-597) sit inside the `!IsGroupOwned`
  guard, and `group-owned-deed-bits-unchanged` pins the placement: a
  group-owned parcel that reaches the sale gate (a member holding
  `LandSetSale`, the estate allowing resell, so `ForSale` stores) keeps its
  stored deed bits when the sent flags differ in all three — bit 13 cleared,
  bits 14 and 16 set — the stored side winning over the sent one.
- `CanResell` (738-743) has one case per reachable input: the estate's
  `AllowLandResell`, an estate manager who is also a group member with the
  power, an administrator; the estate owner who is none of those is refused
  at the edit gate first (TB233, section 5 question 11 of
  `docs/plans/PHASE5-LAND-ESTATES-GROUPS.md`).
- The permission gates cover owner, estate manager, estate owner, region-owner
  god, region-manager god, grid god at 200 and 199, and grid gods off.
- The module's mode is an input too (`settings.serverside_object_permissions`
  and `noPermissionsModule`): under bypass the module answers
  `m_bypassPermissionsValue` from `CanEditParcelProperties` (1407-1408) and
  from `IsGridAdministrator` (641-643), and with no `DefaultPermissionsModule`
  registered the handler-less `Scene.Permissions` answers true for both
  (911-923, 942-953). `bypass-stranger-edits`,
  `bypass-stranger-changes-group`, `bypass-stranger-resells`,
  `no-module-stranger-edits` and `no-module-stranger-changes-group` record a
  stranger's name, group change and resale storing under each mode — the resale
  with `AllowLandResell` off, so only the mode's `IsAdministrator` term
  (742) can admit it — against `stranger-no-change` and
  `group-owner-not-member`, which refuse the same edits under enforcement.
- `TaxFree` (661-685) is a pair differing in nothing but the flag: the stored
  pass price and hours tell the two branches apart. The pin keeps all three
  manage gates inside that one block, so two further pairs place the other two:
  `tax-free-keeps-access`/`not-tax-free-takes-access` and
  `tax-free-keeps-ban`/`not-tax-free-takes-ban`, each a group member on a
  group-owned parcel holding one manage power and sending the other gate's flag
  bits. A member holding one power passes no earlier gate, so under a tax-free
  estate `edited` stays false and `allowedDelta` stays zero (700) and the pin
  stores nothing at all — `updated` false and no `after` — where its twin
  stores the access or the ban bits.
- The `SoundLocal` bit moving in either direction sets `needOverlay` (713-717).
  `SeeAVs` cannot change over UDP: the packet carries no avatar settings and
  `WithoutMediaDetailsAndAvatarSettings` is true, so the `udp-keeps-media-details`
  case shows the stored `SeeAVs` and the media type `none/none` surviving an
  edit that sends neither. The two obsolete media bits are the one field the
  same case shows *not* surviving, and seeding them is the only reason either
  write is observable: the pin forces `ObscureMusic` to false and takes
  `ObscureMedia` from `args.ObscureMOAP`, which nothing on the UDP path sets —
  only the capability reads the `obscure_moap` key
  (`LandManagementModule.cs` 2166-2167) — so a stored true on either is
  cleared. The case starts both true (`startObscureMusic`, `startObscureMedia`)
  and records the true `before` against the false `after`; with every other case
  starting from `LandData`'s own false, dropping either write stores false over
  false and changes no recorded field.
- The `FindPlaces` branch (601-609) admits `1 << 23`, `ParcelFlags.LindenHome`,
  which 540-542 records as never settable; `findplaces-admits-linden-home`
  stores exactly `0x00861000`.
- The powers table's six bits no other case grants — `FindPlaces`,
  `LandChangeIdentity`, `SetLandingPoint`, `LandOptions`, `LandManageAllowed`
  and `LandManageBanned` — each have a group-member case on a group-owned
  parcel (the member edit path needs the parcel group-owned), and the update
  makes that branch's write observable: the category and the publish flags,
  the name and description, the landing point and look-at, the sent damage
  and push bits (whose case also records the `landOptions` gate true), and
  the two access bits or the ban bit. Each manage case sends the other's
  flag bits, so a transposed 2^29/2^30 constant stores the wrong set in both
  directions.
- The category cast (`LLClientView.cs` 10913) lands in an `sbyte`-backed enum
  (OpenMetaverse 1.2.9) under the pin's unchecked build, so a wire byte of 128
  or more stores negative: `findplaces-category-byte-stores-negative` sends
  category 200 and the pin stores -56 — sign-extended as the LLSD path (6784)
  sends it, and the record's `(sbyte)` cast is that stored value.
- 626's landing cast is C#'s unchecked float-to-int: past int's range x64 .NET
  answers `int.MinValue`, which `ContainsPoint`'s `x >= 0` refuses, and the
  port's saturating `as i32` answers `int.MaxValue`, which the `x < size` bound
  refuses. `landing-huge-coordinate` (wire X = 3e9, exact as a float) records
  the pin's answer for that class: the stored point stays at (64, 64, 22).

Membership semantics: `IsMemberOf` (745-746) is
`GetMembershipData(group, user) is not null`, and the pinned groups connector
answers a record for every membership row whatever its powers — a membership
with no roles is a member. `docs/found/Q647.md` records the chain.

## Reproduce

```sh
FERROAN_REF=<the reference checkouts root> cargo xtask parcel-props generate
FERROAN_REF=<the reference checkouts root> cargo xtask parcel-props verify
```

`verify` rebuilds the observations and compares the file byte for byte. The
build needs the task-owned clone at
`.scratch/oracle-sources/OpenSim-Tranquillity` deepened past depth 1: the
shared reference is a depth-1 clone and Nerdbank.GitVersioning fails with
"Shallow clone lacks the objects required to calculate version height"
(`docs/found/Q341.md` records the repair; `git fetch --depth=1000 github
develop` inside the clone is what worked here). The revision in the file must
be the Pin10 row of `docs/REFERENCES.md`.

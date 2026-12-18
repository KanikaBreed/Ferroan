# Parcel divide observations from Pin10

`observations.json` records what the pinned `LandManagementModule.Subdivide`
(`Source/OpenSim.Region.CoreModules/World/Land/LandManagementModule.cs`
1229-1324 at Tranquillity `7dbaf74dd6d4c520d31875b7e37a31fade29323a`) stores
and answers for 29 inputs, together with its first gate `JoinDivideAllowed`
(1331-1336) and the three sends the method makes after it stores: the two
`SendLandUpdateToAvatarsOverMe` calls (1320-1321) and
`ForEachClient(SendParcelOverlay)` (1322). `tools/parcel-divide-oracle`
produces the file: a real `Scene` over a real `RegionInfo`, the real
`DefaultPermissionsModule` installed through `Initialise` and `AddRegion`, the
real `PrimCountModule` the land module takes at `RegionLoaded` (188), parcels
the real `AddLandObject` (739-828) took, and recording `IClientAPI` proxies
seated in the scene's `ClientManager` so the overlay send runs for real.
Nothing here reimplements the decision.

Each record carries the input (`cases[].input`: actor, membership and powers,
user level, the permissions module's absence, `AllowLandJoinDivide`, the
estate, the parcels before the divide as rectangles and `LandData`, and the
selection in whole metres) and what the pin observed
(`cases[].observed`: `stored`, `lastLocalId`, `threw` and `threwMessage`,
`localIds`, every stored parcel's fields, `gridRuns`, and the two sends under
`overlay` and `properties`).

All three are inputs to the replay, and their encodings are choices a reader
should know. Two recorded parcel fields are not compared, and `assert_record`
in `crates/ferroan-scene/src/parcels/divide.rs` says why: `SimwidePrims`, for
which Ferroan keeps no per-parcel prim count, and the media details, the claim,
the auction and the access list, which the oracle leaves at their `LandData`
defaults on both sides. `gridRuns` is the cell map (`m_landIDList`,
one local id per 4 m cell, zero where no parcel holds it) run length encoded in
row-major order as `[local id, count]` pairs — 4,096 cells a case as rows would
be a dump — and the replay expands the runs and compares them cell for cell;
the encoding keeps every cell, so a difference still localises to a run.
`overlay` is a sha256 per packet over the pin's own 1,024-byte `byteArray`
(`LandManagementModule.cs` 1439, 1464), which is exactly what
`ParcelMap::overlay` encodes, so the replay hashes Ferroan's chunks for both
recipients and requires the pin's sequences and digests instead of comparing a
transcription of them. `properties` is the `SendLandProperties` argument list,
recorded by calling `SendLandProperties(0, false, 0, client)` on each stored
parcel because the root loop that would make the call needs a login (below);
the replay compares the three arguments that call fixes, the two prim counts
against the pin's own arithmetic over the areas the same record carries, and
the region's two constants as one value across a case.

The box's Z is zero on every parcel. `UpdateGeometryValues` samples
`m_scene.Heightmap` at both corners (`LandObject.cs` 1309 and 1327) and
the fixture's scene loads none, which is the pin's own answer at 1306-1309 and
1324-1327; the X and Y are the bitmap's and are recorded exactly.

**The gap.** `SendLandUpdateToAvatarsOverMe` (1007-1026) fires
`TriggerParcelPrimCountUpdate` — which reaches `FinalizeLandPrimCountUpdate`
(1157-1193) through the subscription `AddRegion` makes at 166, so the
`SimwideArea` recount is observed — and then walks the scene graph's roots. No
public path adds a root presence without a full login, so that loop body does
not run here and the avatar-selection rule (1010-1024), including the
`Invulnerable` write the parcel flags make, is unobservable in this harness.
What the loop would send is recorded instead: `SendLandProperties(0, false, 0,
client)` — the call `SendLandUpdateToClient` (995-999) makes — on each stored
parcel. Its arguments are the parcel's and the region's, not the client's, so
one client answers for both.

The file's head carries the revision, the region size, the region's
`ObjectCapacity`, the power bit the assembly names (`landDivideJoin`), the ids
the cases and the two recording clients name
(`users`) and the five permission settings every case runs under (`settings`).
The settings and the capacity are read from the oracle's own defaults and from
the first case's `RegionInfo` rather than repeated: `IsGridAdministrator`
(`PermissionsModule.cs` 641-660) and the mode fold read the five, no case
overrides them, and both prim counts scale by the capacity. `landDivideJoin` is
read off `OpenMetaverse.GroupPowers` itself, the enum not being in the pin's
source, and the replay asserts `powers::LAND_DIVIDE_JOIN` equals it.

Two recording clients are seated in the scene's `ClientManager` for every case,
so `ForEachClient(SendParcelOverlay)` (1322) runs for real and the overlay's
per-recipient type byte is observable for both: the actor and a stranger. The
two ids must differ, and the actor is the stranger in three cases — "admin",
"member" and "stranger" all send as it — so those three seat a second viewer
(`users.otherViewer`) instead, or the second seat replaces the first under
`Scene.SeatClient` and the actor's recorder records no overlay at all. A
refused divide reaches no send, so its two entries are empty; a stored one
records four packets per client.

## Case design

- The row's close, cases 1-3: a proper subset of one parcel. A 128 m × 256 m
  cut of a full-region parcel, one 4 m cell, and four cells. Each records the
  parent shrunk, the new parcel's fresh `GlobalID`, zero dwell, `ShowDirectory`
  cleared and an invalidated landing point, both areas recounted and every
  `SimwideArea` of the one owner set to the owner's total.
- Case 4, `off_grid_walk_cuts_one_cell`, records the pin's grid snap rather
  than fixing it. The walk at 1248-1257 counts metre points and its one use is
  the replace test, so 2 m to 6 m walks sixteen of them across cells 0 and 1;
  `ModifyLandBitmapSquare` (`LandObject.cs` 1381-1407) integer-divides each
  bound by `LandUnit` *first* (1391-1394), so the same selection cuts cell 0
  alone. The area check passes and a 16 m² parcel is stored, which is the area
  the walk counted — the two agree in total here and disagree in cells, so this
  case pins the cell map and not the areas. Ferroan reproduces both halves.
- Cases 5-8 are the refusals with no exception: a selection that is the whole
  parcel (a replace, 1265-1269), one of two parcels entirely, a selection that
  crosses a border (the walk's `tempLandObject != startLandObject` return at
  1253-1254), and one past the region edge.
- Cases 9-10 are the refusals the pin answers by throwing. `GetLandObject`'s
  public overload (`LandManagementModule.cs` 1023-1026 → 1029-1040) throws
  "Error: Parcel not found at point x, y" for a coordinate outside the region,
  and the start point is read at 1237, outside the loop's own `try` (1246), so
  the exception leaves `Subdivide` and its caller. Ferroan refuses instead of
  throwing; neither stores, which is the whole observable the two share, and
  `threwMessage` names the pin's.
- Cases 11-13 hold no whole four-metre cell — a 2 m band, a single point, an
  inverted rectangle — so `GetSquareLandBitmap` gives a parcel of no land and
  1288-1289 refuses before anything is stored.
- Cases 14-16 are the landing point. `ContainsPoint` (399-409) is read through
  the parent's bitmap *after* it lost the selection (1295) and before the
  parent is stored (1313), which is what 1299-1300's comment is for: a reset
  after the store was lost on restart and visitors to the parent landed on the
  new parcel. A point inside the selection clears the parent; one outside
  stays; `LandingType.Direct` (2) is never touched, and only
  `LandingType.LandingPoint` (1) resets.
- Case 17 starts a parcel with each of the four writes the other way —
  `ShowDirectory` set, dwell 12.5, a `LandingPoint` at (200, 8) — so all four
  land on the new parcel and none on the parent's.
- Case 18 is `Copy` (`LandObject.cs` 412-419): the name, the sale and pass
  prices and hours, the music url, the clean time and the group id of a parcel
  that is not group owned all carry over.
- Cases 19-24 are the two gates. With `AllowLandJoinDivide` off, `JoinDivideAllowed`
  (1331-1336) admits the estate's managers and an administrator and refuses
  everyone else; the pair that discriminates the first gate is case 19 against
  case 1, the same owner and the same selection with the setting on and off.
  Passing it is not enough: TB233, `CanEditParcelProperties` passes `false` for
  `allowEstateManager` whatever the call site passes
  (`PermissionsModule.cs` 1405-1411 → 1138-1152), so the estate-manager branch
  never fires and cases 20 and 22 are refused by the second gate. Cases 21 and
  23 pass both — an estate manager who owns the parcel, and an administrator.
  Case 24 is the same second gate refusing a stranger with the setting on.
- Cases 25-26 are the `LandDivideJoin` bit on a group-owned parcel: a
  member holding it is admitted and a member holding another power is not. The
  pair discriminates the bit rather than restating it — the two inputs differ in
  `id` and `powers` alone, the pin asks for `GroupPowers.LandDivideJoin`
  itself (1241), and `IsGroupMember` answers an asked power only when the held
  mask carries every asked bit, so the requested mask is a subset of the
  admitted 32768 and not of the refused 16384, which leaves 32768. The head's
  `landDivideJoin` reads the same value off the assembly.
  P5.30 (Q752) owns the bit's closing evidence; these two record what the pin
  answers today. Case 25 is also the one stored case whose parcel is group
  owned, so `SendParcelOverlay`'s group term — 1479, which reads
  `remote_client.IsGroupMember` for a group-owned cell — runs for it alone.
- Case 27 is the permissions module's absence: the handler-less
  `Scene.Permissions` answers `true` for both gates (`Scene.Permissions.cs`
  911-923, 942-953), so a stranger subdivides.
- Case 28 is the recount. Two 128 m parcels of one owner are cut into three,
  and `FinalizeLandPrimCountUpdate` (1157-1193) gives each the owner's whole
  65536 m², which is what `SendLandUpdateToAvatarsOverMe`'s
  `TriggerParcelPrimCountUpdate` (1009) makes observable with no presences.
- Case 29, `snapped_cut_whole_parcel_returns`, is the 1288 guard's second
  term and the self-review's check 4. The walk at 1248-1257 counts 253 × 253
  = 64009 square metres over `[3, 256)` and passes the replace test at
  1265-1269, but the cut divides each bound by `LandUnit` first
  (`LandObject.cs` 1391-1394) and 3 m is cell 0, so the selection cuts all 64
  cells per side and the new parcel's area is the parent's 65536 —
  `newLandData.Area >= startLandData.Area` at 1288 refuses the replace. Cases
  11-13 are the guard's first term; this is the only refusal the metre walk
  cannot see, and Ferroan's `created_area >= start.area` is the same term. The
  unit test `the_snapped_cut_growing_to_the_whole_parcel_stores_nothing` is
  the branch's proof: delete the branch and the 4096 moved cells would leave
  the parent a parcel of no land, and the test reddens on the store.

## Reproduce

```sh
FERROAN_REF=<the reference checkouts root> cargo xtask parcel-divide generate
FERROAN_REF=<the reference checkouts root> cargo xtask parcel-divide verify
```

`verify` rebuilds the observations and compares the file byte for byte. The
build needs the task-owned clone at
`.scratch/oracle-sources/OpenSim-Tranquillity` deepened past depth 1: the
shared reference is a depth-1 clone and Nerdbank.GitVersioning fails with
"Shallow clone lacks the objects required to calculate version height". Two
repairs are on record — `git fetch --depth=1000 github develop` inside the
clone (`docs/found/Q341.md`), and `git fetch --deepen=40000` from a sibling
lane's already-deep clone, which needs no network (`docs/found/Q647.md`, the
11 December entry on the clone's shallowness). The revision in the file must be
the Pin10 row of `docs/REFERENCES.md`.

The replay is `cargo test -p ferroan-scene parcels::divide`, which runs
`subdivided` over every case and compares the stored parcels, the cell map and
the refusals; the two exceptions are asserted as refusals, since the port
returns where the pin throws.
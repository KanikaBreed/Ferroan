# Land-buy observations from Pin10

`observations.json` records what the pinned land buy produces for 49 inputs:
`Scene.ProcessParcelBuy` (`Source/OpenSim.Region.Framework/Scenes/Scene.PacketHandlers.cs`
301-313 at Tranquillity `7dbaf74dd6d4c520d31875b7e37a31fade29323a`) through the
real `TriggerValidateLandBuy` and `TriggerLandBuy` (`EventManager.cs` 2339-2359,
2317-2337) into the real `LandManagementModule` handlers —
`EventManagerOnValidateLandBuy` (1827-1864), `CanResell` (1870-1874),
`HasGroupPowers` (1878-1882) and `EventManagerOnLandBuy`'s gate (1806-1821) —
over the real `LandObject.UpdateLandSold` (748-770) and the module's own
`UpdateLandObject` (252-275). `tools/land-buy-oracle` produces the file: a real
`Scene` over a real `RegionInfo`, the real `LandManagementModule` wired the way
`ServicesConnectorModule` wires it, the real `DefaultPermissionsModule`, and
where the case subscribes it the shipped `SampleMoneyModule` — its two private
land-buy handlers (708-728) subscribed as delegates over the methods, the
subscription the module's own `AddRegion` (168-169) makes minus its
`MainServer.Instance.DefaultServer` registration (135), which needs an HTTP
server the oracle process does not have. Nothing here reimplements the decision.

Each record carries the input (`cases[].input`: the seeded parcel's owner,
group, flags, sale price and authorised buyer, the owner's account level, the
packet's blocks, the region and estate answers, the money shape) and what the
pin observed (`cases[].observed`: `afterValidate`, `afterBuy` and
`afterTransfer` — the five mutable `LandBuyArgs` fields at the end of each
phase, snapshotted by a recorder subscribed last in that phase — `storedLocalId`,
`claimDateUpdated`, and the full `LandData` before and after). The claim date
is the one field the record omits: `UpdateLandSold` stamps the epoch at the
transfer (756) and no fixture may pin a wall clock, so the record proves it
moved. The 31 cases recorded before Q713 hold no clients and no presences, so
the transfer handler's two sends (1818-1819) and `SellLandObjects`' presence
lookups have nothing to walk and their record is those seven fields alone. The
18 cases Q713 added — 13 under P5.38 and the five the review-fix round
appended — carry a `rig` input and seven more observed fields, listed under "The
P5.38 record" below. The `numbers` section carries the four sale and directory
bits and the three group powers the handlers read and write, named bit by bit
and read off the package the pin binds — `ForSale` 4, `ForSaleObjects` 128,
`SellParcelObjects` 65536, `ShowDirectory` 4096, `LandDeed` 4096, `LandSetSale`
16384, `ObjectSetForSale` 549755813888 (1 << 39), and the 69764 mask the
transfer clears — so the port's constants are the pin's numbers and not a
reading of them. The `console` section is the proof the
run reached `RegisterCommands` (181, 2698-2716) rather than faulting there: the
five commands the permissions and land modules put on the console.

## Case design

- The row's named cases are all here. The same inputs Pin9 sees — not
  `ForSale` (`buy-not-for-sale-objects-bit-only`,
  `buy-not-for-sale-for-sale-objects-bit-only`, `buy-not-for-sale-plain`),
  price short (`buy-price-short`, and the signed comparison's
  `buy-negative-price`), wrong authorised buyer
  (`buy-wrong-authorised-buyer`), resale blocked (`buy-resale-blocked`), group
  buy without `LandDeed` (`buy-group-without-deed`) — leave `landValidated`
  false and transfer nothing, and a buy the checks admit
  (`buy-admitted`, `buy-price-above-sale`, `buy-right-authorised-buyer`) sets
  `landValidated` and `parcelOwnerID`.
- The gate's three terms each have a case that fails exactly one:
  `buy-no-money-module` and `buy-no-money-module-price-zero` fail
  `economyValidated` (the row's "with no callback the flags stay false and
  nothing transfers, including price 0" — the state this row's production code
  is in until P5.38 subscribes the module);
  `buy-standin-debit-short` fails the coverage term with `amountDebited` one
  under the price (`buy-standin-debit-exact` is its admitted pair); and every
  refused-by-land case above fails `landValidated` while the money half ran
  anyway — the money module validates and charges whatever the land half
  answered.
- The money half comes in the shapes the record can carry: the shipped module
  (most cases), no handler at all (the two `buy-no-money-module` cases), and a
  stand-in supplying the gate's inputs directly (the two `buy-standin-debit-*`
  cases — the shipped module always debits the full price, so a debit short of
  the price exists only as an input). `buy-sell-disabled-price-positive` and
  `buy-sell-disabled-price-zero` are TB220's two outcomes: `SellEnabled` off
  refuses a priced buy and still validates a price of 0.
- The claim price is the packet's price, not the debit: `buy-standin-debit-over`
  debits 700 against a price of 500 — the gate admits (700 covers 500) and the
  recorded `claimPrice` is 500, because `UpdateLandSold` is called with
  `e.parcelPrice` (LandManagementModule.cs 1817). The shipped module always
  debits the full price, so no stored case of its own can tell the two apart.
- The transfer mask is recorded bit by bit: `buy-clears-all-four-bits` seeds
  all four sale and directory bits beside the default seven and records the
  post-transfer flags as exactly `0x2800204b`. No other case sets
  `ForSaleObjects`, `SellParcelObjects` or `ShowDirectory`, so clearing them
  is invisible there; this case makes the port's mask constants observable.
  The `SellParcelObjects` bit makes `UpdateLandSold` call `SellLandObjects`
  (767-768), which returns at the missing BuySellModule (1872-1900; P5.38's).
- The phase order is in the recording: every case's `afterValidate.amountDebited`
  is 0 (the charge runs in `OnLandBuy`, after every validate handler, 1802-1804),
  and `afterTransfer` equals `afterBuy` in every case (the transfer handler
  writes no flag — 1806-1821 reads the three and stores). The replay test
  asserts both as the fixture's own cross-checks.
- 1829's guard is observable: `buy-prevalidated-guard-skips-validation` marks
  the buy validated with a stand-in subscribed before the land module's, on a
  parcel that is not `ForSale` at a price short of its sale price, and the buy
  transfers anyway — with `parcelOwnerID` still nil, because the guard skips
  the handler that would have set it. `buy-missing-parcel-prevalidated` is its
  missing-parcel pair: the gate passes and the transfer handler's own lookup
  (1810-1815) finds nothing, so nothing stores. `buy-missing-parcel` is the
  unvalidated pair: the validate handler's lookup fails and returns, the money
  half still runs, and the gate refuses on `landValidated`.
- `CanResell` asks about the parcel's owner, and each of its three terms has
  its cases: the estate's `AllowLandResell` on (every default case) and off
  with the owner nobody (`buy-resale-blocked`), the estate owner
  (`buy-resale-estate-owner`) and a listed manager (`buy-resale-manager`)
  selling with the flag off, the owner a grid administrator with the account
  service answering level 200 (`buy-resale-admin-owner`), and the two modes
  that answer for a non-nil owner whatever the rules —
  `buy-resale-bypass` (`serverside_object_permissions = false` installs the
  module's bypass value, 641-643) and `buy-resale-no-permissions-module` (the
  handler-less `Scene.Permissions`, 911-923).
- The group buy needs the buyer's `LandDeed` power in the group being bought
  for (1850-1852): a member with only `LandSetSale` refuses
  (`buy-group-without-deed`), the member with the power buys for the group and
  the stored owner and group are the group's with the parcel group-owned
  (`buy-group-with-deed`), a zero group id refuses whatever the powers say
  (`buy-group-zero-id`), and no membership at all is no powers
  (`buy-group-not-member`). `buy-personal-keeps-packet-group` pins 752-753's
  split: a personal buy stores the packet's group field unconditionally while
  the owner is the buyer and the parcel stays personal.
- Every case sets the parcel's flags to `0x2800204b` (`LandData`'s own default,
  LandData.cs 60-64) plus the sale bits it needs, so the stored flags show the
  four-bit clear (760) against those seven; `buy-not-for-sale-objects-bit-only`
  carries `SellParcelObjects` alone, the bit the viewer's "Cancel land sale"
  leaves set (1842-1845), and `buy-not-for-sale-for-sale-objects-bit-only`
  carries `ForSaleObjects` alone — the bit `llSetParcelForSale`'s
  `PARCEL_SALE_OBJECTS` option sets beside `ForSale` (LSLSystemAPI.cs 10502) —
  and both record the refusal, so each object bit of the family the transfer
  clears has a validate-side decoy beside the transfer mask's.
- The stored parcel records what `UpdateLandSold` writes and leaves alone:
  `claimPrice` is the offered price (757, `buy-price-above-sale` at 700),
  `salePrice` and `authBuyerID` clear (758-759), the `AuctionID` write is
  commented out at the pin (755) so the recorded auction id never moves, and
  the `area` parameter is unread (748-770 stores no area), so the recorded area
  never moves either.

## The P5.38 record

The 18 cases whose input carries a `rig` add seven fields to `observed`, after
the seven every case carries, so a case without a rig keeps the shape it had and
the 31 recorded before Q713 are untouched.

`input.rig` is what the case installs: `seedCoverage` the rectangle of the
region the seeded parcel's bitmap holds (null is the whole region, which is what
every case recorded before Q713 seeds), `viewers` in the order they are
installed, each with the position it stands at and whether the case asked for a
root and for an npc, `neighbours` the parcels beside the seeded one with the
rectangle each holds and the owner each has, `prims` the ones over the region
with the owner each has, the optional permission masks it carries (no case
setting any), the group it is deeded to and whether it is worn — the last two
keys the review-fix round added, left out of every case that declares neither,
so the 13 recorded before it keep their exact input — `buySellModule` whether
the region holds one, and `preSequence` a land-properties sequence the seed
holds before the buy. The input's own `sellMembership` answers the groups
module for a deeded prim's group: the UUID overload's group branch (1917-1921)
asks `IsGroupMember` about the prim's `GroupID`, and `IsGroupMember` (530-541)
reads `GroupsModule.GetMembershipData` — the group service, not the seller's
client cache. Null keeps the shipped shape, where only the group being bought
for answers, and the attribute leaves the key out of every case that declares
none.

- `parcels` and `prims`: what the rig placed beside the seeded parcel and over
  it, each with the tag the case named it by, so a recorded `localId` reads back
  as a name. `parcels[].globalId` is what a viewer's `currentParcel` is compared
  against; `prims[].owner` is the uuid the prim was created under.
- `viewers`: the viewers in the order the rig installed them, each with its tag
  and agent id, `root` and `npc` as the case asked for them, `child` and
  `presenceType` as the pin made the presence — `IsChildAgent` is the pin's own
  property, and an npc's is true whatever the case asked — the position the rig
  put it at, and what the walk left on it: `invulnerable` (LandObject.cs
  492-495, which runs inside every send, and 1042-1045) and `currentParcel`
  (1047, set only on the branch that found the viewer over the parcel; every
  other branch leaves it at the zero uuid).
- `sent`: every parcel-overlay packet and every land-properties send the
  recording proxy saw, in the order the pin made them, each with the `step` index
  and the viewer's `tag`. One overlay reaches a viewer as a run of packets:
  `SendParcelOverlay` fills 1024 land-unit cells per packet and flushes the
  remainder (LandManagementModule.cs 1434, 1462-1468, 1576-1582, 1588-1591) and a
  land unit is 4 m (`Constants.cs` 56), so the whole-region cases record four
  overlay entries per viewer under sequence ids 0 to 3. A `parcelOverlay` entry
  carries the packet's `sequenceId`, its `length` and the first sixteen hex digits
  of its SHA-256 — a digest rather than the 1024 bytes, which say the same thing
  about the bitmap and the parcel's ownership, and which differ per viewer
  because the viewer's own agent id is what the "owned by the requester" byte
  turns on (1474-1477). A `landProperties` entry carries the
  `(sequenceId, snapSelection, requestResult)` triple that reached the client
  (LandObject.cs 521-525), the `parcelLocalId` it was about, and the four values
  the pin folds alongside them: `objectBonus`, `parcelCapacity`, `simCapacity` and
  `regionFlags`, the last the `RegionFlags` combination at 502-505 with no estate
  module registered to replace it (507-508).
- `lastSequence`: the seeded land object's `m_lastSeqId` (LandObject.cs 52) after
  the buy — the value a later snap send at sequence 0 would reuse (511-513) and
  the value a `-10000` send stores (516-518). Read through the field, not derived.
- `objectSales`: the `BuyObject` calls `SellLandObjects` (LandObject.cs
  1872-1901) made at 1898, each with the `step` the case's shared send log gave
  it, the `client` the pin passed resolved to the tag the rig installed it under,
  the `category` it passed (`UUID.Zero`), the object's `localId`, the `saleType`
  byte and the `salePrice`. The recorded `saleType` is 1, the byte the pin passes
  as `(byte)SaleType.Original`. The `step` is the same counter `sent` draws from,
  so the two lists interleave as the pin ordered them instead of sitting in two
  lists that cannot be put in order against each other: the transfer handler runs
  `UpdateLandSold` at LandManagementModule.cs 1817 — holding the sale at
  LandObject.cs 767-768 — before the overlay at 1818 and the walk at 1819, and in
  the one case that sells the sale holds step 0 while the five sends hold 1-5.
  The region's `IBuySellModule` is a recorder that answers true, which the pin
  ignores there; whether the call happens at all is the pin's own decision, and
  `CanSellObject` (1897) is the real `DefaultPermissionsModule`'s.
- `logErrors`: the errors the land channel's own loggers raised while the case
  ran. This is how `SellLandObjects`' two `LogError` texts (LandObject.cs 1883,
  1889) are observable. The bare scene's other gaps log through loggers that are
  not the land channel's and are not recorded; `tools/land-buy-oracle/README.md`
  names the one and says why it is left alone.

`requestResult` is 0 in every recorded send: all three branches of
`SendLandUpdateToAvatars` (LandObject.cs 1037, 1048, 1051) pass
`LandChannel.LAND_RESULT_SINGLE` (`LandChannel.cs` 46).

### The P5.38 cases

- `p538-root-over-parcel`: one root standing on the parcel. The land-properties
  entry is `(0, true, 0)` — the snap branch, because `m_lastSeqId` starts at 0 and
  that branch stores nothing (LandObject.cs 511-513) — and the viewer's
  `currentParcel` is the seeded parcel, so the walk found it over the parcel
  (1040-1049). The four overlay entries are the run the overlay at 1818 sends:
  the region is 64 by 64 land units (`regionSize` 256, a land unit 4 m) and a
  packet carries 1024 cells, so one call fills four.
- `p538-root-over-neighbour` and `p538-root-over-no-parcel`: a root the seeded
  parcel's `ContainsPoint` (1040) does not hold — the first over a parcel the
  region really holds beside it, the second over no parcel at all, inside the
  region and outside every bitmap. Both record `(-10000, false, 0)` and leave
  `currentParcel` at zero, so a port that sent the snap triple here, or that
  skipped the send for a viewer over no parcel, records a different triple. The
  no-parcel case is the one that tells `SendLandUpdateToAvatars` (1028-1053),
  which sends `-10000` to such a root, apart from `LandManagementModule`'s
  `UpdateLandProperties` (1648-1680), which sends nothing when its own
  `GetLandObject` finds no parcel under the avatar. The two cases' overlay
  packets agree for the first two and differ for the third and fourth, which is
  what says the region's bitmap differs.
- `p538-child-over-parcel`: a child agent standing on the parcel. The
  `IsChildAgent` branch (LandObject.cs 1035-1039) returns before `ContainsPoint`,
  so a child over the parcel is refused the snap send: `(-10000, false, 0)`, and
  `currentParcel` still zero. A port that checked the parcel first, or that
  promoted the child to a root, records a different triple.
- `p538-npc-over-parcel`: an npc and a root, both on the parcel. The npc records
  nothing at all — the walk skips it at LandObject.cs 1032-1033 and
  `SendParcelOverlay` skips it at LandManagementModule.cs 1431-1432 — and the root
  beside it is recorded, so the npc's empty entry is not a vacuous one. Its
  `invulnerable` is the presence's own default, because 492-495 runs inside
  `SendLandProperties` and the walk never reaches that for an npc.
- `p538-walk-order`: three roots added in the order on-the-parcel,
  over-the-neighbour, on-the-parcel again. `GetScenePresences` (`SceneGraph.cs`
  963-988) hands the walk the presence map's values, so the record's order is the
  order they were installed, and `m_lastSeqId`'s effect is inside one buy: the
  first takes 0 and stores nothing (511-513), the second takes `-10000` and stores
  it (516-518), and the third's snap send at sequence 0 carries the stored
  `-10000` and not 0. `lastSequence` ends at `-10000`. A port that reset the
  sequence per viewer, or that walked in another order, records a different
  triple.
- `p538-last-seq-seeded`: the same fold from a seed that already holds a non-zero
  sequence. The rig asks the land object for its properties at 77 before the buy,
  which stores 77 (516-518), so the walk's snap send carries 77 and not 0; the
  second viewer's `-10000` then stores over it. The rig clears its own seed send
  out of `sent`, so the record holds only the buy's.
- `p538-sell-no-buysell-module`, `p538-sell-buyer-absent` and
  `p538-sell-buyer-present`: the `SellParcelObjects` bit set on the seeded parcel
  with no `IBuySellModule` registered, one registered and the new owner absent
  from the scene, and one registered and the buyer present. `UpdateLandSold`
  (LandObject.cs 748-770) calls `SellLandObjects` at 767-768 when the bit is set
  on the old data and the buy is not for a group (762-763). The first two record
  the `LogError` text that names the return — "BuySellModule not found" (1883) and
  "New owner is not present in scene" (1889) — and no `BuyObject`; the third
  records the walk. Two prims stand on the parcel there, one under the parcel's
  previous owner and one under a stranger, and `CanSellObject` (1897) admits only
  the first, so the record names the object that reached `BuyObject` and, by its
  absence, the one that did not. That `BuyObject` also carries step 0 against the
  case's five sends at 1-5, which is how the record says the sale ran inside 1817
  and ahead of 1818 and 1819 rather than leaving the order to be read off the C#.
- `p538-sell-group-owned`: the seeded parcel group-owned before the buy, so
  `before.isGroupOwned` is true. `sellObjects` reads the **old** data's
  `IsGroupOwned` (LandObject.cs 762-763), that term fails, `SellLandObjects` is
  never called, and the record carries neither a log nor a buy — the same shape as
  the bit being clear, and distinguished from it only by `before.isGroupOwned`.
  Note for the port: 1877-1878's own return is unreachable from `UpdateLandSold`,
  because `sellObjects` already requires `!groupOwned` from the packet and
  `UpdateLandObject` (LandManagementModule.cs 252-275, storing the copy at 265)
  puts the packet's `groupOwned` into the data that return reads, so it can never
  be group-owned on this path.
- `p538-sell-bit-set-buy-refused` and `p538-not-admitted-no-sends`: the gate at
  LandManagementModule.cs 1808 refuses — the offered price is 499 against a
  parcel whose sale price is 500, so the validate handler leaves `landValidated`
  false while the money half validates and debits 499 anyway — and
  `UpdateLandSold` never runs. Both record an empty `sent`, an empty
  `objectSales` and an empty `logErrors` while their viewers are still listed: the
  overlay, the walk and the sale are all inside the gate. The first carries the
  `SellParcelObjects` bit and the second does not, which is recorded in
  `before.flags`; a port that sold the parcel's objects on the flag rather than on
  the transfer would sell in the first and not in the second, and neither of these
  does.

The five cases the review-fix round appended — the recording the review found
could not tell the two defects it named apart from a correct port — cover the
worn prim, the deeded prim's group branch and the nil actor:

- `p538-sell-worn-skipped` and `p538-sell-worn-admin`: the object sale over
  prims that are worn. `attached` seats the prim through the `AttachmentPoint`
  setter (SceneObjectGroup.cs 452-457), the flag the `primsOverMe` rebuild
  drops before the walk ever sees it (LandManagementModule.cs 1205,
  `!sog.IsDeleted && !sog.IsAttachment`). Both cases stand a worn prim and a
  ground prim over the parcel, both under the previous owner, and both record
  the walk selling only the ground prim — the first as an ordinary seller, the
  second with `ownerUserLevel` 200, the answer `IsGridAdministrator` (641-660)
  reads from the account service, which the administrator branch at 1903
  admits through. The attachment refusal (1900) is ahead of the administrator
  (1903), so the worn prim stays in the administrator's case too. A port that
  filtered the walk on position alone sells both in each case, and one that
  read the administrator before the attachment sells both as well; the record
  names the one sale in each.
- `p538-sell-group-deeded` and `p538-sell-group-deeded-without-power`: the
  UUID overload's group branch — the deeded prim's `GroupID` non-zero and its
  `OwnerID` equal to it (1917-1919), then `IsGroupMember(sog.GroupID, userID,
  GroupPowers.ObjectSetForSale)` (1921), which reads `GroupsModule.
  GetMembershipData` (530-541) — the group service the `sellMembership` input
  answers, not the seller's client cache. The first answers the sale power
  (`ObjectSetForSale` is 1 << 39 in the OpenMetaverse 1.2.9 package the pin
  binds, recorded in `numbers`) and the pin sells the deeded prim; the second
  answers a membership whose powers are 0, and `IsGroupMember`'s second clause
  (539) asks `(GroupPowers & powers) == powers`, so the sale power is not
  there and the prim stays. The two differ in the powers alone, which is the
  point: a port that read the seller's client membership cache — empty for a
  seller who logged out — or that refused every deeded object leaves the first
  case's prim unsold, and a port that sells every deeded object records a sale
  in the second where the pin records none. The buyer is present and the buy
  stores in both, so an empty `objectSales` is the refusal and not a refused
  buy.
- `p538-sell-nil-previous-owner`: a parcel whose stored owner is the nil UUID
  (`ownerId` zero) with a prim owned by the nil UUID itself. The user id
  overload returns false on `userID.IsZero()` at 1896, ahead of the attachment
  refusal (1900) and the administrator answer (1903), so nothing sells — not
  even the prim an owner comparison alone would admit
  (`sog.OwnerID.Equals(userID)` at 1914, and nil equals nil). The buy itself
  stores: `after.ownerId` is the buyer viewer's agent. A port without the nil
  term sells the nil-owned prim here, where the pin records nothing.

## Reproduce

```sh
FERROAN_REF=<the reference checkouts root> cargo xtask land-buy generate
FERROAN_REF=<the reference checkouts root> cargo xtask land-buy verify
```

`verify` rebuilds the observations and compares the file byte for byte. The
build needs the task-owned clone at
`.scratch/oracle-sources/OpenSim-Tranquillity` deepened past depth 1: the
shared reference is a depth-1 clone and Nerdbank.GitVersioning fails with
"Shallow clone lacks the objects required to calculate version height"
(`docs/found/Q341.md` records the repair; `git fetch --depth=1000 <the
Tranquillity upstream> develop` inside the clone is what worked here). The
revision in the file must be the Pin10 row of `docs/REFERENCES.md`.

The scene tests replay the file: `cargo test -p ferroan-scene parcels::buy`
runs the ported pipeline over every case, with the money half entering as the
recorded callback flags — the row's "the callback's flags are the inputs" —
and compares the three phase snapshots, the stored parcel and the claim-date
move.
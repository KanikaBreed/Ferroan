# ferroan-scene

Region terrain, stored prims, parcels, estates, object XML and the frame thread of one region (Phase 2). `ferroan-region` starts the frame; [`ferroan-client`](../ferroan-client/README.md) is the circuit side and [`ferroan-physics`](../ferroan-physics/README.md) the physics worker.

## Frame thread

Terrain and the frame thread.

The thread ticks at the shipped `FrameTime` without drift, holds presence, answers chat with those positions (an object say on channel 0 blocks one caller and returns a packet at the stored prim's world position; any other channel returns none, and the packet is not queued on a viewer), applies a local teleport (the only copy of the landing rule, with `IsFlying` from the stored flight) and a hop completion (the returning `UpdateAgent`'s far, rotations, control flags and always-run; like a login pose, its actor waits until the arrival packet samples the landing, so `AgentMovementComplete` carries the position GridUser and Presence were given), and stores `AgentUpdate` movement intent on a monotonic clock. Circuits never block on it: `AgentUpdate`, `SetAlwaysRun`, `RegionHandshakeReply`, `AgentAnimation` and the child flag are posted without an answer on a bounded queue (a refused `AgentUpdate`, `SetAlwaysRun` or handshake reply waits on the circuit, the latest of each; a refused `AgentAnimation` stays on the circuit while its retry queue has room), and calls that need an answer go on a request channel and return a tokio oneshot the circuit awaits. A source hop asks it for the departure (flight, camera center, rotations, and the animator's animations, default, implicit default and motion state for `CopyTo`).

Each tick integrates that intent with the walking stand-in. Teleport packets stay on the circuit.

The frame owns the region's single local-id counter (`SceneBase.AllocateLocalId`). Stored prims take IDs at admission, avatars at attach, and the serve uses the same counter if attach fails.

## Animations

Each presence carries `ScenePresenceAnimator` (`animation.rs`): `AddNewMovement`, a finish-anim packet and every second `RegionHeartbeatEnd` choose the movement state from the held controls and the stand-in's flight, ground contact and vertical speed, and a new state sets the default animation with the next sequence number. A hop completion applies the returning `UpdateAgent`'s animator fields (`CopyFrom`), and a hop away that arrived resets the set (`MakeChildAgent`). The 250 ms delayed stop ends in the animator, a local teleport stands a ground sitter up first (`TeleportWithMomentum`), `[Startup] enableflyslow` plays `FLYSLOW` for a flight with a direction, and a set holds at most 254 animations besides the default (`region.agent-animations`). The serve's end removes the presence, also on a panic, and answers the walked position and the flattened camera look GridUser's logout reports.

## Avatar delivery

The frame keeps each viewer's feed, an entity-update queue ordered by the default avatar-responsiveness prioritizer. After each tick the frame waits out `SendInitialData` (the `RegionHandshakeReply`, the seed answer, then four frames), runs `ScenePresence.Update`'s terse thresholds on each avatar, and offers a due update to every attached viewer, its own first. The circuit takes blocks from its feed when the task category asks for more (fewer than five task packets waiting, at most every 20 ms, 30 ms of the task rate) and sends `ImprovedTerseObjectUpdate`, reliable and zero-coded, through the task bucket. An arrival turns the avatar to the arrival look and queues its full `ObjectUpdate`, then its `AvatarAppearance`, for every other attached viewer whose circuit is open (C# has no presence before `UseCircuitCode`); the frame that ends a viewer's `SendInitialData` wait queues every other root avatar's full update and appearance for it. A root that leaves is killed on every remaining open viewer, which also drops its waiting terse update there; a hop away kills it, once the destination has it, on root viewers with no open child in the destination, and out of view range both ways first. Every 50th frame (the shipped `UpdateCoarseLocationsEveryNFrames`) the frame lists the root avatars, at most 60, in attach order and queues each viewer whose circuit is open its `CoarseLocationUpdate` (X and Y as bytes, Z divided by four, its own index in `You`, `Prey` -1; an empty list once); a list still waiting at the back of the queue is replaced by the newer one. These avatar packets wait beside the feed's queue (`region.avatar-packets`) and the circuit puts them on the task outbox, in order, ahead of terse blocks; the minimap list leaves unreliable and unencoded.

Whenever a root's animator owes a pack (`SendAnimPack`: a new movement state, or a viewer's `AgentAnimation`), the frame queues its animation set, default first, for every open viewer, its own and children included; an arrival queues it for its own viewer and, after the appearance, for every other open viewer, and `SendInitialData` queues each other root's set after its appearance. A viewer's `AgentAnimation` is one post without an answer: each block starts (next sequence number, no object) or stops an animation (stopping the default resets it: another default becomes `STAND` 1, a `STAND` default keeps its sequence), then one pack follows whatever changed (`HandleAgentAnimation`, `avnChangeAnim`); a child changes nothing and sends nothing.

The frame hands the region's terrain and water inputs to the physics worker the way Pin9 connects them: startup submits the loaded map and the 20 m default water before the first request (`PhysicsScene.Initialise` 118–122), and every stored water height goes to the worker with the next hand-off (`JoltScene.SetWaterLevel` 3691–3695). The OAR load path has no worker and only stores. A tainted terrain tick also only stores: no production caller runs the tick yet, and the C# order's `PhysicsScene.SetTerrain` step (`TerrainModule.cs` 949–960) lands with the caller that runs it.

## Child agents and culling

The child gate offers one enable at SendInitialData for a root, not from CompleteMovement, and reproduces the arrival stamp wrap (TB155, D113).

With `[InterestManagement] ObjectsCullingByDistance` on and `[ClientStack.LindenUDP] SupportViewerObjectsCache` off, SendInitialData offers only the stored groups inside the viewer's range instead of every part. A login starts at the 16 m default draw. The range is the draw plus `[InterestManagement] RootReprioritizationDistance` plus 16 m (the distance floors at 32 m; the interval is 5000 ms when `ReprioritizationInterval` is absent and 2000 ms in the shipped file). A group that leaves is a root kill. A group that returns is queued `CancelKill` after the update pass. The cache defaults to on, and then startup warns and leaves culling off, because a return would need `CancelKill | UpdateProbe`.

Attachments, parcel-hidden avatars and the collision plane are still later phase 2 work.

## Object properties and delete

Each open viewer keeps a property queue beside its entity queue. A family request queues the root and a select queues each live part. The drain sends `ObjectProperties`, then `ObjectPropertiesFamily`, and an `ObjectPhysicsProperties` event for an object-flag update. `DeRezObject` Delete removes an allowed root from the in-memory scene, and every open viewer receives `KillObject` at once and again from the delayed kill. The store row stays. A queued update for the root of a removed group becomes one more root kill in that pass.

## Stored prims

It reads and writes object XML2 and original XML, and it loads one region's prims, shapes and task items from SQLite, MySQL and PostgreSQL.

`ferroan-scene::prim_update` builds full LLUDP blocks for stored world prims. The frame assigns local IDs to the region's restored groups and resolves each child's parent to its root. When ClampPrimSize is enabled it applies the effective nonphysical limits to all parts before building their blocks. A part that would receive a physics actor is also clamped to the physical or nonphysical size limits, including when ClampPrimSize is off, so a stored zero scale is sent as Pin8 sends it ([prim scale fixture](../../fixtures/prim-scale/README.md)). A restored part retains its payload and cache revision across viewers. Each block takes its viewer-specific permission flags from the linkset. The caller supplies the recipient's god state, group powers and friend grant. `StoredPrimUpdate::block_for` uses these permissions under the region's configured mode.

At SendInitialData, after the other avatars, culling off queues every stored part, root first and then by link number.

The interval and the distance are read once from the region file. Tied children retain their storage order for both local IDs and delivery. Each part takes its root's physical priority when the Physics flag is set, the region admits collisions, and the root is neither flexible nor attached. Full and terse entries share the Q42 queue.

## Update packets

At dequeue the separate budget update `24 + 20 * count` when the queued animation flag, viewer support and a non-null part animation collection are present. The animation packet also requires the root's current mesh-flags entry. A root that lost the entry still sends the full update, keeps that reservation and skips the animation packet. A compressed part reserves the same bytes, because Pin9 charges them before it chooses compressed or full output, and a cachable root never has the entry, so its animation packet is always skipped. Each Task queue-empty callback charges Pin8's per-list and per-part estimates. Reliable full packets precede terse packets, split at zero-encoder position 900 and charge the bucket for their actual wire size.

The [store handoff](../../fixtures/store-handoff/README.md) compares viewer blocks after C# persists a changed linkset and Ferroan opens that SQLite file. The [500-part handoff](../../fixtures/prim-load/README.md) measures first delivery on both circuits at the same Task rate.

## Rez

A prim rezzed after startup keeps the admitted groups unchanged and is offered to every open viewer. The next frame schedules one follow-up full update for every open viewer, because AggregatePerms sees the masks leave zero; a viewer that still holds the first block gets one merged update, and `CreateSelected` is only the owner's first block.

A denied rez, including one past `region.objects`, sends `You cannot create objects here.` Parcel prim counts include rezzed prims on the next arrival notice and on `ParcelPropertiesRequest`. Edit, select, copy and transfer masks fold every part. A geometric scene trace places a ray that names an unknown target; the filtered physics ray stays with P3.16b ([rez fixture](../../fixtures/rez-prim/README.md), [rez ray](../../fixtures/rez-ray/README.md)). Rez placement uses the stored `RegionSettings.WaterHeight` when a settings row was loaded, and 20 m otherwise. Grass and trees take the vegetation path: phantom, the adapted tree scale, and no `CreateSelected`. A group member's login powers answer `CanRezObject` and the edit and select checks. A rezzed or restored prim is not an attachment. A non-owner select queues the full update before the property reply.

## Region start

At a fresh region start `ferroan-region` walks the stored groups and hands each LSL item whose Running flag is on its fetched asset to the frame (`region_start.rs`). `TerrainFrame::start_region_script` compiles and starts it on the region's script thread, and the instance stays held by item id there, as the pin keeps its interpreter: `state_entry`, then `changed(CHANGED_REGION_START)` (`0x400`) only when the state has `changed()`. There is no `on_rez`. An item whose flag is off, or that the frame no longer stores, is `Stopped` and is not started. A script the parcel does not allow is `Paused`, with those events queued, and the script thread never drives it. A start that sleeps or needs more than one drive is answered at once and finished by the script thread's own scheduler loop; the caller's sink takes every drive's says, the start's own first, and must only queue them, since the frame waits for the script thread while the start runs. An asset-service failure is `FetchFailed`, kept apart from the `MissingAsset` the service answering that the asset is absent records. Until Phase 5 supplies parcel script rules the region passes that the parcel allows the script. The [region-start fixture](../../fixtures/region-start/README.md) records the pin's rules.

## Persistence

When PeriodicBackup is on and the frame count divides UpdateStorageEveryNFrames, the frame queues a backup batch; shutdown queues a forced batch. A region task writes that batch to SQLite. UseSceneBackup and the two persistence windows are read at startup. The frame does not run the SQL. The task writes the default parcel once when the region has no land row ([persist fixture](../../fixtures/persist/README.md)). A group that becomes temporary on the ordinary flag path is deleted from the store. An extra-physics block does not queue that delete, and a later permanent flag drops a delete that has not been written. A backup batch does not both save and delete the same group. Each backup copy reads the clock when that part is copied and stores that reading's low 32 bits, and leaves the live stored revision. Each edit keeps the first dirty timestamp and refreshes the persistence window from the region at that edit. Shutdown sends the writer a final batch so it exits while a circuit still holds the frame, and a failed grid deregistration still completes the local save. A part row is replaced by its UUID, so a part that left the group remains.

## Edits

A `MultipleObjectUpdate` move of one prim is an improved terse block for every viewer, and a rotation or a scale is a full block. The group variants move, turn and scale the linkset. Scale uses the nonphysical limits unless a physical actor is present. A scale without edit permission is dropped, and a move without it is kept only when the object can be moved. The edit restarts that five-minute clock ([edit fixture](../../fixtures/edit-transform/README.md)). A restored group's terse root writes its group position, because `IsAttachment` stays false. The stored linkset's child move, child rotation, group move, group rotation and uniform group scale are the [linkset edit fixture](../../fixtures/edit-linkset/README.md).

A moved stored prim is traced and counted at its posed position. An appearance edit (texture, shape, extra parameters, click action or material) changes that posed part, revises its full-update block and stamps the cache clock. A texture that compares equal is left untouched. Click action does not schedule a full update. An extra-params edit offers a full update with animations when that part has stored animations and the root carries the mesh-flags entry. A viewer that negotiated `ObjectAnimation` then receives one reliable unencoded High 30 packet: the sender is the part id, and the list is that collection, at most as many entries as fit in `udp.datagram`, each with the sequence assigned when the part was loaded. A viewer that did not negotiate the capability receives the full update only. Material queues physics properties for the editing client. A child shape edit restarts the root rez clock.

A flag edit offers a full update for each part whose stored flags change and advances that part's wire CRC once ([prim flags fixture](../../fixtures/prim-flags/README.md)). A permission edit always offers the root full update and queues object properties for the requesting agent, including when the masks do not change. An allowed edit advances the root wire CRC twice and a denial advances it once. A child is offered only when its owner, group, everyone or next-owner mask changes. Copying the base mask onto a child that keeps those four masks stores the mask and does not advance that child's wire CRC. An extra-physics block with a valid shape queues physics properties for that agent. A shape-type change is stored and does not schedule a full update or advance the CRC. Each changed density, gravity, friction or restitution schedules one full update and advances the CRC once. A denied permission edit on a full-perm object leaves the masks unchanged. A next-owner transfer folds the part and item masks in that same fixture. The physical flag's dynamics stay on the later physics row.

An `AgentPosition` reprioritisation reads that posed root position, the same position the initial queue and the edit offer use. A child position edit whose rotation is unchanged is sent and restarts the clock (D134, TB185). An empty `MultipleObjectUpdate` block that names a missing part still gets the ghost kill (TB186).

## Viewer object cache

The group is not viewer-cachable while selected or for five minutes after the rez or the edit.

When `[ClientStack.LindenUDP] SupportViewerObjectsCache` is on, an eligible stored group that is still cachable when dequeued leaves as message 13 `ObjectUpdateCompressed`, reliable and zero-coded. A group is cachable when its root is not an attachment, not temporary and not physical, and has no mesh-flag extra and no keyframe motion. Tree, grass and new tree estimate 64 bytes and other compressed parts 120, plus 18 on the first compressed list. A compressed packet splits at zero-encoder position 1000 once it already holds a block: the earlier packet keeps its pending zero run, and the block that crossed the limit is encoded again ([threshold packets](../../fixtures/compressed-split/README.md)). A handshake whose empty-cache bit is clear, and the same region setting, sends message 14 `ObjectUpdateCached` for those groups instead. Each record is the local id, the revised PseudoCRC the compressed block sends, and the client flags. The packet is reliable and not zero-coded, and it splits after 98 records. `RequestMultipleObjects` queues the part's full flags, which the same setting then sends compressed when the group is cachable. An edit rebuilds a cached part's compressed payload with the revised pose and CRC, so the part leaves compressed again once the edit window ends, also when its full block is too large for the wire. Avatars stay on the full update. A physical root in the probe capture stays a full update ([probe fixture](../../fixtures/prim-probes/README.md)).

## Coalesced objects

`ferroan-scene` writes coalesced inventory assets as ordered original-format linksets. The wrapper records the combined world bounds and each root's offset from the minimum. The member reader follows `TryFromXml` and restores positions from the parts. Rez must also parse the wrapper sizes and offsets and refuse invalid values, as `GetObjectsToRez` does (3185–3208). The member reader alone cannot place these groups for rez. Crossings carry the source inventory item UUID separately in `ExtraFromItemID`.

## Permissions

The scene aggregates the root's permission masks with every linked part's inventory. For each recipient the dispatcher intersects its input with the permission module's result before writing `ObjectUpdate.UpdateFlags` (TB95). `ferroan-scene::object_permissions` evaluates the build actions against the resolved prim, linkset and parcel. Live-client calls use the presence's god state and cached group powers. UUID calls use administrator eligibility and group service membership. Rez checks the requested parcel and duplicate checks the parcel under the object. Selection and build actions use one friendship lookup. Delete and take preserve Pin8's object-UUID lookups (TB96). The [permissions oracle](../../tools/permissions-oracle/README.md) records the module and viewer words and the object and parcel decisions for P2.7b and P2.7c.

## Terrain

A height change sets the 16 m patch taint. `check_terrain_updates` clears those patches and raises the save flag only when one was set. `save_terrain_on_tick` clears that flag and stores the live terrain row; a clear flag writes nothing. After a merge, `store_loaded_baked_terrain` stores a clean copy as the baked row and leaves the live map tainted.

At startup the region takes its heightmap from `ferroan-scene`'s store module as `Scene.LoadWorldMap` does: the `terrain` row of the region store (SQLite, MySQL or PostgreSQL, the same store as prims and settings), else the `bakedterrain` row, else `[Terrain] InitialTerrain` (`pinhead-island` or `flat`), and it writes the missing `terrain` and `bakedterrain` rows in C#'s revision 23 form before the frame starts. Those two rows are the only region-store writes at startup; each is a delete and insert in one transaction, behind `store.rs`, and a SQLite file that does not exist gets the map in memory only.

A stored height blob shorter than eight bytes is `TerrainError::Damaged` before the clipped read (TB88, D72). Pin9 logs that blob and returns. Initial terrain and a RAW32 member allocate their cell buffer only after `terrain.edge`. A parcel bitmap is read with the map width from `ParcelMap::empty`, which uses that same edge, or with the legacy stride of 64 when the clipped bitmap is 512 bytes. An OAR parcel bitmap is refused at `oar.parcel-bitmap-bytes` before `Grid::from_bytes`. Object XML spells a finite float from ASCII digits of that value. One character reference in an OAR document returns, including at the end of the buffer.

## Region settings

`settings.rs` reads one `regionsettings` row and its spawn points on the same three databases. `store_region_settings` writes them the way Pin10's `StoreRegionSettings` does: the row and all of the region's spawn points in one transaction. The writer stores what the C# properties hold, not what the struct retains: the inert sun properties store their getter constants, a zero classic texture stores the shipped default, and the elevation, water and limit setters clamp as `Utils.Clamp` does. Startup does not call the writer; the OAR load rows do, where `RegionSettings.Save()` calls it.

## Environment

`environment.rs` stores and removes one `regionenvironment` row on the same three databases. Startup applies a stored document and does not write one.

## OAR loads

`load_oar` in the `oar` module reads an OAR control file and maps each member path to a region. It does not yet load terrain, objects, parcels or settings. `load_oar_assets` uploads `assets/` members. The RAW32 decoder matches Pin8 `LoadStream` and the section `LoadFile`. `merge.rs` is the console merge (`MergeWithBounding`; `load oar` always inserts `bounding-origin`).

For each selected terrain member, P2.0e4.3b (Q216b) merges into the scene resolved from the archive path and stores that scene’s baked row before reading the next header. A control-only load leaves every baked row alone. The live-row write stays on the deferred tick: P2.0e4.4b (Q382) runs the check and the tick from the frame loop.

`parse_load_oar` is `HandleLoadOarConsoleCommand`: the flags, the vectors and `--default-user`. A vector that does not parse is logged and stays at its default, and the load still starts. An unresolved name is logged and the load does not start. A missing option value is `OptionException` and the load does not start.

`load_oar_terrain` wires that merge for a `terrains/` member whose name ends in `.r32` or `.f32` and whose declared size is at most 75,759,615 bytes (`oar.terrain-member`). A larger declaration of a member the walk will read is refused before the body is read. `--merge` without `--merge-terrain`, and another region's terrain, are skipped before that cap. `--merge` skips a terrain member unless `--merge-terrain`. The walk takes those flags and does not parse the console line.

### Owners and groups

`ferroan-scene::oar_owners` is the owner and group rewrite of an OAR load (`ModifySceneObject`). `OwnerResolver` keeps a creator that is an account or has creator data, keeps an owner or last owner that is an account or a group, clears a group with no record, and otherwise takes the alias (`lookup-aliases`) or the default user (`default-user` or the estate owner, unless `no-defaultuser`). It asks the region's services through the `OwnerLookups` trait and remembers each answer for the load (`oar.owner-lookups`). The region implements that trait: account existence, the Groups V2 record, the remote alias, and `AddCreatorUser` into the name cache `UUIDNameReply` reads. `load_oar_assets` calls it for each object asset. The object load (P2.0e4.5b) will call the same resolver. The [OAR owner oracle](../../tools/oar-owners-oracle/README.md) records Pin8's rewrite, and the [creator-name oracle](../../tools/creator-name-oracle/README.md) records `AddCreatorUser` and `GetUser`.

### Assets

`ferroan-scene::oar::load_oar_assets` is the asset half of an OAR load (`loadNeededAssets`). It keeps `assets/` members the walker would use, in batches of 32. One kept `assets/` member over `oar.asset-bytes` is refused before its body is read. The archive total stays on `oar.members`. A filename whose id has a non-space unit after the dashed or compact form is a failed restore and is not sent to `AssetsExist`. With forced cache and a cache, it uploads every parsed file and marks it cached (`forced-cache`). Otherwise it asks `AssetExistence` once per batch and uploads only a missing asset (`existence-reply`). A null or wrong-sized reply fails that batch and leaves the next batch to run.

An object asset is rewritten by that `OwnerResolver`. A coalesced document that `XmlDocument.LoadXml` accepts is stored as the rewritten coalesced XML. Any other tail the fragment reader can finish is stored as the first group's original XML. Either form ends with a trailing NUL the way `Utils.StringToBytes` writes it. `Utils.BytesToString` drops one trailing NUL on the way in. `LoadXml` still accepts whitespace, a comment, a processing instruction whose target is not `xml`, or a NUL straight after markup, so a second trailing NUL is still stored. A second XML declaration, a comment that contains `--`, a duplicate attribute, a processing instruction with an empty target, the literal `]]>` in element text, a default namespace of `http://www.w3.org/2000/xmlns/`, or an element the fragment reader cannot finish fails both readers and stores nothing. A top-level CDATA section is a fragment the reader can finish. Namespace values are expanded before the `xmlns:xml` check, the reserved-namespace check and the duplicate-name check. Each distinct namespace URI is kept once, and the names on one element are a set. A declaration-free child reuses the inherited prefix scope and does not copy it. A tail nested past `oar.xml-depth` is refused and stores nothing. A NUL after whitespace fails the read and nothing is stored. Text, a second root, or a BOM makes `LoadXml` reject the document, and Pin9 then stores the first group's original XML. A NUL before the root element ends fails that read, as `CheckCharacters` does.

Other asset bytes are stored unchanged. This does not place objects or write the region asset service. The [OAR asset oracle](../../tools/oar-assets-oracle/README.md) records Pin9's uploads.

### Archive parcels

`ferroan-scene::parcels::oar` is the parcel half of an OAR load (`LoadParcels`). `load_parcels` reads each `landdata/` file as `LandDataSerializer` does, skips a parcel with no land, turns, clips and moves its bitmap into one the size of the region, and with `--merge --merge-parcels` gives it a new id and clears its land from the region's parcels. It then resolves the group, the owner (a group-owned parcel is its group's; otherwise the estate owner replaces a stranger) and the access list through the load's `OwnerResolver`, so parcels and objects share one set of lookups as in Pin8. The result, `ParcelLoad`, is the list Pin8 installs and whether the default parcel is set up; nothing installs or stores it yet (P2.0e4.6b). A bad value keeps its field and the read goes on (D139, TB203). The [OAR parcel oracle](../../tools/oar-parcels-oracle/README.md) records Pin8's list.

## Estates

`ferroan-scene::estate_store` writes estate settings the way Pin8's `StoreEstateSettings` does, and links a region the way `LinkRegion` does, on SQLite, MySQL and PostgreSQL. `write_estate` writes the settings row and the ban, manager, user, group and experience lists. SQLite and PostgreSQL only update an existing settings row and report a missing row. MySQL uses `REPLACE`. `link_region` replaces `estate_map` for one region. `regions` on the loaded estate is the read side. An `EstateID` of 0 or above `i32::MAX` is refused, and a `ParentEstateID` above `i32::MAX` is refused. An id below 100 is stored as given. `load_estate` keeps store order.

`cargo xtask estate cross` is the MySQL and PostgreSQL evidence: Pin8 migrates and stores the canonical estate, Ferroan reads it, Ferroan writes a decoy, Pin8 reads that decoy, Ferroan writes the same estate, and Pin8 reads that store again. The cross also has Pin8 read Ferroan's first `estate_map` row, and on MySQL the settings row `REPLACE` inserts. The [estate oracle](../../tools/estate-oracle/README.md) is the Pin8 side. `open_estate` stays the SQLite access read.

## Parcels

The frame also holds the immutable four-metre parcel map loaded at startup from SQLite, MySQL or PostgreSQL, and the bounding box each parcel had at that load.

An empty SQLite region or a region with no store gets one estate-owned parcel in memory (D39). The MySQL and PostgreSQL region stores load that parcel map.

The scene's `ParcelMap::overlay` encodes the loaded 4 m cells for one viewer using the requester's ID and membership in each owning group. It yields numbered 1,024-byte payloads in south-to-north row order. Q60c supplies arrival timing and delivery on the Land throttle.

### Parcel properties

The parcel-properties harness records Pin8's original event-queue elements on arrival, on a one-cell request, on a two-parcel span and on a border walk. `cargo xtask live run parcel-properties grid --physics basicphysics` captures them. `cargo xtask live parcel-properties-fixtures <grid-run-directory>` re-extracts a grid run, and `cargo test -p xtask parcel_properties` replays the five published elements. The [Pin8 recording](../../fixtures/parcel-properties/README.md) names the moments, sequence ids and land results.

It queues one ParcelProperties element on arrival, at the zero-flag initial-data gate for a root, and when a root's parcel GlobalID changes after a move of more than half a metre.

The bounding box in that element is the one stored when the land was loaded. A `ParcelPropertiesRequest` is decoded on the circuit, posted as `ParcelRequest`, and answered by `answer_parcel`, which calls `ParcelMap::properties_request`. A span skips a banned parcel. `TaxFree`, an administrator under the permissions god rule, the stored estate owner, an estate manager and the parcel owner are exempt, and the first Ban entry decides expiry. Arrival and a walk store that parcel's sequence as 0. A request stores the sequence it sends, and a snap with sequence 0 reads it.

That sequence is one clock per parcel, shared by every client. `parcel.reply` caps a multi-parcel reply. `parcel.text` refuses an element longer than the empty element for the region plus 8192 bytes, on arrival, a walk and a request.

`cargo test -p ferroan-scene parcels::properties` and `cargo test -p ferroan-region land_properties` run those checks. `send_land_properties_matches_each_captured_element` matches the five files.

The element reads Regions.ini `MaxPrims`, the regionsettings `ObjectBonus`, and estate `TaxFree` and `AllowEnviromentOverride`, and its prim tally counts only the groups admitted at startup (runtime rez, moves, selection and sitting are not counted; MySQL and PostgreSQL regions send the stored object bonus and the stored estate tax-free and allow-environment flags when those rows are present). Before logins the region installs the sender and points it at that agent's event queue.

### Hidden avatars

A root whose parcel has `SeeAVs` off is hidden from a viewer on a different parcel. The hide bit is stored with the parcel id. A walk onto another parcel runs `ParcelCrossCheck`: the full update, the appearance and the animations when that viewer should see the avatar, and `KillObject` when it should not. A near hop kills every other root on that hidden parcel on the leaver's viewer, then clears the parcel id. `MakeChildAgent` clears it too. The provisional child flag does not. Two roots that change parcels in one frame are cross-checked one at a time, so each check still sees the other on the parcel it has not left.

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The scene's own state: `Scene` and its fields, the queue slots
//! that bound the region's worker doors, the script frame's clock and
//! the bridge the script thread's scene calls ride.
//!
//! Q795b moved these out of `crate::frame` and edited no body, so a
//! feature that edits one of them lands here and not in `frame.rs`,
//! and a merge that changes one of them lands here too. The split
//! command runs only against an unsplit `frame.rs`: once the move
//! has landed, main's `frame.rs` declares this module and the command
//! refuses it, so a later round resolves in the child modules, or
//! restores the `frame.rs` from before the declarations landed and
//! re-runs `split all`. Every item is
//! `pub(super)`, which is the visibility a private item of
//! `crate::frame` had before the move: the frame module and its
//! descendants, and no one else. For a struct that is the field's own
//! scope too, so `Scene`'s fields read from here exactly as they read
//! from `frame.rs`. The measurement behind the split and the rest of
//! the map are in
//! [docs/found/Q795.md](../../../../docs/found/Q795.md).

use super::*;

/// The presences, the attached viewers and the board their blocks read.
pub(super) struct Scene {
    pub(super) presences: HashMap<Uuid, Avatar>,
    pub(super) viewers: HashMap<Uuid, Viewer>,
    pub(super) board: AvatarBoard,
    pub(super) local_ids: Arc<LocalIds>,
    pub(super) watch: Arc<ChildWatch>,
    pub(super) parcels: Option<Arc<crate::parcels::ParcelMap>>,
    pub(super) parcel_out: Option<ParcelSender>,
    pub(super) parcel_region: crate::parcels::ParcelRegion,
    /// The sink a given copy's bulk-update element is queued through
    /// (`EventQueueGetModule.SendBulkUpdateInventoryItem`, 466-516). The region
    /// points it at the recipient's own event queue, as it does
    /// [`Self::parcel_out`]. A missing sink logs and drops the element.
    pub(super) give_out: Option<GiveSender>,
    /// The sink a server-initiated teleport is queued through (Q482c). The
    /// region points it at the agent's circuit seat, as it does
    /// [`Self::parcel_out`]. A missing sink, or a seat that is absent or full,
    /// refuses the call: the pin's `GetScenePresence` leg answers null or a
    /// deleted presence with a silent return (`Scene.cs` 5391-5393,
    /// 5439-5441), and `TeleportHome` answers `false`
    /// (`EntityTransferModule.cs` 1702-1709), so no packet goes out for a
    /// refusal. Ferroan holds no deleted-presence state, so its membership
    /// check is both of the pin's legs (Q615).
    pub(super) server_teleport_out: Option<ServerTeleportSender>,
    /// `RegionInfo.RegionSettings.RegionUUID`, which the pin's
    /// `GridInstantMessage` constructor reads off the scene
    /// (`GridInstantMessage.cs` 96-99). It starts at the nil value and the
    /// region installs it once, through `Request::ImRegion`, from the resolved
    /// settings, and nothing takes it back.
    ///
    /// Its neighbour is not the same shape and this comment does not cover it:
    /// the constructor's other read, `RegionInfo.EstateSettings.ParentEstateID`,
    /// is [`Self::im_parent_estate_id`], which starts at
    /// [`inventory_transfer::DEFAULT_PARENT_ESTATE_ID`] and nothing on the
    /// region side changes. Of the three fields named here only
    /// [`Self::parcel_region`] keeps a capture default until the region
    /// installs it, and `im_region_id` is the one the region installs.
    pub(super) im_region_id: Uuid,
    /// [`inventory_transfer::DEFAULT_PARENT_ESTATE_ID`], which nothing on the
    /// region side changes.
    pub(super) im_parent_estate_id: u32,
    /// `EstateManagementModule.GetRegionFlags`, the word the `SimStats` report
    /// writes at offset 18 (`SimStatsReporter.cs` 260–266, 408;
    /// `LLClientView.cs` 6134–6137). Installed from the loaded region and
    /// estate settings before logins; the parcel element keeps
    /// [`parcel_region`](Self::parcel_region)'s D108 word.
    pub(super) stats_region_flags: u32,
    /// `RegionInfo.ExternalHostName`, the host name `llGetSimulatorHostname`
    /// answers (`LSLSystemAPI.cs` 1882 at Pin10 `7dbaf74dd6`). Installed from
    /// the region's `ExternalHostName` config key before logins; the empty
    /// text until then, as the pin answers a scene whose region info carries
    /// none (Q459).
    pub(super) external_hostname: String,
    /// The region's money module (`SampleMoneyModule`), installed from the
    /// resolved `[Economy]` section before logins. The default is the shipped
    /// region: the module registered with the Nini-default prices.
    pub(super) money: crate::money::MoneyModule,
    /// The `OnValidateLandBuy` handlers the region appended after the money
    /// module's (`EventManager.cs` 1141), which `TriggerValidateLandBuy`
    /// (2339-2359) runs before the buy phase. The land module's own validator is
    /// not in it: it is the core module's handler and
    /// [`crate::parcels::buy::process_parcel_buy`] calls it directly. The
    /// shipped money module's `ValidateLandBuy` (`SampleMoneyModule.cs`
    /// 708-718) is not in it either — [`Self::apply_parcel_buy`] puts it first
    /// behind `AddRegion`'s `if (m_enabled)` guard (132), so a test frame cannot
    /// hold an enabled module with its handlers unsubscribed. Production leaves
    /// this empty; the frame's tests append stand-ins.
    pub(super) land_validate_listeners: Vec<crate::parcels::buy::LandBuyListener>,
    /// The `OnLandBuy` handlers the region appended after the money module's
    /// (`EventManager.cs` 1152), which `TriggerLandBuy` (2317-2337) runs before
    /// every `OnLandBuyTransfer` handler, so a handler that charges has recorded
    /// the payment before the transfer handler reads it
    /// (`LandManagementModule.cs` 1802-1804). The shipped money module's
    /// `processLandBuy` (720-728) runs first, put there by
    /// [`Self::apply_parcel_buy`] behind `AddRegion`'s `if (m_enabled)` guard
    /// (132), so a region that registered the module validates and debits every
    /// buy and the transfer gate (1808) has something to read. A region that
    /// named another module subscribed neither handler: `economyValidated` and
    /// `amountDebited` keep their initial values and no buy transfers, price 0
    /// included. Production leaves this empty; the frame's tests append
    /// stand-ins to both lists.
    pub(super) land_buy_listeners: Vec<crate::parcels::buy::LandBuyListener>,
    /// `DefaultDwellModule.m_Enabled` (`DwellModule.cs` 40, 52-63), as the
    /// region's config resolved the `[Dwell]` section's `DwellModule` key.
    /// False until the region installs it before logins, as the pin's
    /// `Initialise` runs before the first client; while it is false
    /// `OnNewClient` (92-95) subscribes nobody and a `ParcelDwellRequest`
    /// goes unanswered (`LLUDPServer.cs` 1327-1330 runs the pin's
    /// `NeedValidateIDs`, and 11009's `?.Invoke` finds no subscriber).
    pub(super) dwell_module: bool,
    /// `Scene.RegionInfo.RegionHandle`: the dwell reply's `LandData.FakeID`
    /// packs it with the parcel's last marked cell
    /// (`LandObject.cs` 1271, 1292 through `Util.BuildFakeParcelID`), and
    /// `TriggerSoundLimited` writes it into a triggered sound's packet
    /// (`SoundModule.cs` 451, Q610). Zero until the region installs it
    /// before logins, as the pin has no region info before the scene loads
    /// its land. Every install path carries the same `RegionConfig::handle` —
    /// `set_region_handle` for the dwell reply, the startup install beside
    /// the region location (Q701b) and `set_sound` for the sound line — so
    /// the install is idempotent.
    ///
    /// `Scene.RegionInfo.RegionHandle` (`RegionInfo.cs` 427-430): the world
    /// metres packed by `Util.UIntsToLong(WorldLocX, WorldLocY)`, the value
    /// the region installs from its config at startup — the same word
    /// `RegionConfig::handle` packs and the handshake advertises. A fresh
    /// frame reports 0. The `ParcelInfoRequest` handler compares the parsed
    /// handle against it (`LandManagementModule.cs` 2316) and derives the
    /// reply's `GlobalX/Y` from its world metres (Q701b).
    pub(super) region_handle: u64,
    /// The world map module's registration on this scene
    /// (`WorldMapModule.AddRegion`, WorldMapModule.cs 156-181), which the
    /// `refreshmapvisibility` case's `RequestModuleInterface<IWorldMapModule>()`
    /// stands in for (Q740). Installed from the resolved `[Map]`/`[Startup]`
    /// `WorldMapModule` key before logins; the default is the shipped region:
    /// the key commented out at `RegionServerDefaults.ini` 503, so it resolves
    /// to its `"WorldMap"` default and the module registers.
    pub(super) world_map: crate::map_refresh::WorldMapModule,
    /// The pin's `m_lastMapRegenTime` static (LLClientView.cs 11015): the
    /// two-minute map regeneration cooldown every client's
    /// `refreshmapvisibility` shares (Q740). The region is one process with
    /// one frame, so this is that shared instance — the pin's static is
    /// shared by every client and region in the process (11016), and every
    /// circuit's command reaches this copy in turn on the frame thread.
    pub(super) map_regen: crate::map_refresh::MapRegenCooldown,
    /// How many regenerations the `refreshmapvisibility` case has run
    /// (Q740): the readout of the seam [`Self::regenerate_maptile`] is. The
    /// pin's regeneration draws and stores the tile (Scene.cs 6427-6431,
    /// WorldMapModule.cs 1526 onward); the tile bytes are part 2, P5.58
    /// (Q674), and this count stands in for them until that row fills the
    /// seam. It grows by one per completed regeneration, at most once per
    /// cooldown per process, and nothing refuses on it.
    pub(super) maptile_regenerations: u64,
    /// `Scene.RegionInfo` with its `RegionSettings` and `EstateSettings`
    /// (Q616a), which the `RegionInfo` packet reads. Installed before logins
    /// and replaced when a write lands.
    pub(super) region_info: crate::region_info::RegionInfoModel,
    /// The terrain half of `Scene.RegionInfo.RegionSettings` (Q621):
    /// `TerrainTexture1` to `_4`, `TerrainPBR1` to `_4` and the eight
    /// elevations. The `RegionInfo` packet does not read them and
    /// [`crate::region_info::RegionInfoSettings`] does not carry them; the
    /// resent handshake does. Installed from the loaded row before logins and
    /// moved by the two viewer terrain writes.
    pub(super) terrain: crate::terrain_handshake::TerrainSettings,
    /// `LLClientView.SendRegionHandshake`'s packet builder (Q621), installed
    /// by the region, which owns the `HandshakeConfig` and the caps registry.
    /// `None` before the region installs it, and then
    /// [`Self::send_region_handshake_to_all`] sends nothing: the pin's
    /// `sendRegionHandshakeToAll` (205-208) always has the estate module
    /// beside it, so a region that fans out without one has a wiring bug.
    pub(super) handshake_builder: Option<crate::terrain_handshake::HandshakeBuilder>,
    /// The `ParcelInfoRequest` reply cache (`LandManagementModule.cs` 99,
    /// Q701b). The frame thread owns it: no lock and no timer thread, the
    /// purge riding the frame tick the way `appearance_due` stands in for
    /// the C# timer.
    pub(super) parcel_info: crate::parcels::info::ParcelInfoCache,
    /// The config-resolved environment strings `llGetEnv` answers
    /// (Q460), read once at open because the region ini does not change
    /// after it: the `[Chat]` distances and the `[GridInfoService]` and
    /// grid-name texts. A `[Chat]` distance the pin's `GetInt` cannot
    /// convert refused the open, as the pin's `PhloxEngine.Initialise`
    /// throw refuses region startup.
    pub(super) sim_env: crate::simulator_data::SimulatorEnv,
    /// The region's geometry and identity for the two environment functions
    /// (Q460): the world location, the sizes, the external host, the scope
    /// and the version texts. The region installs it through
    /// [`TerrainFrame::set_simulator_geo`] before its scripts start; the
    /// default is the fresh-`RegionInfo` state.
    pub(super) sim_geo: crate::simulator_data::SimulatorGeo,
    /// The region's neighbour grid for `llRequestSimulatorData` (Q460),
    /// installed through [`TerrainFrame::set_simulator_grid`]. `None` is
    /// the pin's null `World.GridService`: the neighbour lookup answers the
    /// body's default reply.
    pub(super) sim_grid: Option<Arc<dyn crate::simulator_data::SimulatorGrid>>,
    /// The run loop's frame counter, mirrored for the `llGetEnv` handler
    /// (Q460): `World.Frame` (Scene.cs 1755), which the loop increments
    /// once per tick. The handler reads the mirror; the loop keeps its own
    /// counter for `Request::Frames`.
    pub(super) frame_count: u64,
    /// `Scene.m_unixStartTime` (Scene.cs 1657): the Unix seconds the region
    /// started, read at the top of the run loop. `region_start_time` answers
    /// it and `region_up_time` the difference from now (Q460).
    pub(super) unix_start: i64,
    /// `Scene.m_scripts_enabled` (`Scene.cs` 173), the live scripts-enabled
    /// value (Q741). The constructor writes it from `!DisableScripts`
    /// (`Scene.cs` 960), which is what installing the model does here, and
    /// the estate debug request writes it again from its own parameter
    /// (`EstateManagementModule.cs` 1644) before the commands module's
    /// `scripting` key reaches the same setter (`SceneCommandsModule.cs`
    /// 188-193). It is the value, not the suspension: Ferroan has no script
    /// suspension yet, so nothing pauses or resumes when it moves, and the
    /// pin's other reader — the commands module's `debug scene get` dump
    /// (`SceneCommandsModule.cs` 135) — is not ported.
    pub(super) scripts_enabled: bool,
    /// The region's OSSL gate (Q418, D167), the one built from the region ini
    /// at the start and given to the script thread for its pure `os*` bodies.
    /// The frame's scene-call handler reads this same gate for the gated
    /// `os*` calls it answers (Q546), because the pin runs `OsslCheck` inside
    /// the engine before the body reaches `World` and a scene binding's body
    /// is the handler. The gate is immutable, so the two holders are one
    /// object.
    pub(super) ossl: Arc<OsslGate>,
    /// The region's grid identity (Q544): the four values
    /// `osGetGridName`, `osGetGridNick`, `osGetGridHomeURI` and
    /// `osGetGridGatekeeperURI` read. The pin's counterpart is
    /// `Scene.SceneGridInfo` (`Scene.cs` 852, 948), built once from the
    /// region's config and its server URI; the frame resolves the config side
    /// at open with an empty server URI and the region's own resolution
    /// replaces it through [`Request::SetGridInfo`] before logins.
    pub(super) grid: crate::grid_info::GridInfo,
    /// The `[GridInfoService]` section's keys, snapshotted at open (Q544):
    /// what `osGetGridLoginURI` (`login`) and `osGetGridCustom` (any key)
    /// read. The pin reads `m_ScriptEngine.ConfigSource` at the call
    /// (`LSLSystemAPI.cs` 11766-11770, 11780-11785 at Pin10); the section
    /// has no runtime change path, so the open-time snapshot is the same
    /// reading. The section's size is bounded by the config parser's
    /// per-section key cap, as every section is.
    pub(super) grid_service: HashMap<String, String>,
    /// The region's NPC module (`NPCModule`), installed from the resolved
    /// `[NPC]` section before logins (Q627). The default is the shipped
    /// region: the section exists with every key commented, so the module is
    /// enabled with the Nini-default flags and the cap at its field initial.
    pub(super) npc: crate::npc::NpcModule,
    /// The module's in-memory NPC records (`NPCModule.m_avatars`,
    /// `NPCModule.cs` 45, 236), by agent id (Q628). The seat each record
    /// describes — the look and the local id — rides the presence's
    /// [`Avatar::npc`], as `ScenePresence.Appearance` and
    /// `ScenePresence.LocalId` do beside the pin's dictionary. Nothing here
    /// is persisted: the pin's `CreateNPC`, `DeleteNPC`, `CloseAgent` and
    /// `RemoveClient` contain no persistence call.
    pub(super) npcs: HashMap<Uuid, crate::npc::NpcRecord>,
    /// The attachments door the NPC paths reach through
    /// ([`crate::npc::NpcAttachments`]). `None` until the attachments rows
    /// (P2.13a–g, Q571) install one: the create and the appearance change
    /// then run the pin's null-module case (`NPCModule.cs` 132–133,
    /// 142–143; `ScenePresence.cs` 2531–2546).
    pub(super) npc_attachments: Option<Arc<dyn crate::npc::NpcAttachments>>,
    /// The region's bot session (`BotManager.m_bots` and the two outfit maps,
    /// `BotManager.cs` 144–151), by bot id (Q631). A bot is an NPC plus this
    /// record: the seat each record describes rides the presence's
    /// [`Avatar::npc`] as an NPC's does (Q628), and the scene the pin's record
    /// carries (`BotData.BotScene`) is this frame, one region per frame. Nothing
    /// here is persisted — the pin's `CreateBotIn` and `RemoveBot` contain no
    /// persistence call, and the remove's one persistence statement
    /// (`m_persistence?.OnBotRemoved`, 573) reaches a manager P5.45a builds.
    pub(super) bots: crate::bot::BotSession,
    /// `BotManager.m_navPollTimer`'s next fire (161–162, 190–193, Q634): the
    /// pin's 500 ms `System.Timers.Timer` on a thread-pool thread, which the
    /// frame's tick stands in for as it does for every other driver (D6), each
    /// pass firing at the first tick past its deadline. Seeded half a second
    /// past the scene's own start, as the timer is seeded when `Initialise`
    /// starts it.
    pub(super) nav_poll_next: Instant,
    /// `RegionInfo.DefaultLandingPoint` (`RegionInfo.cs` 117), the landing
    /// point `CompleteMovement` substitutes for the (128, 128, 22.5) sentinel
    /// (`ScenePresence.cs` 2371–2373) — on an NPC create's position too, as
    /// the check carries no `IsNPC` gate. The seed is the pin's field initial;
    /// at the pin the value is per-region — `RegionInfo`'s config constructor
    /// reads a `DefaultLanding` key with the parse default `<128, 128, 30>`
    /// and sanity-clamps it (`RegionInfo.cs` 637–648, 711–758) — while the
    /// shipped ini carries no such key, so the stock region lands on the seed.
    /// Ferroan has no writer: the region's local-teleport construction
    /// hardcodes the same initial (`crates/ferroan-region/src/main.rs`), and
    /// the row that owns region configuration installs a configured value
    /// here for both paths (docs/found/Q628.md).
    pub(super) default_landing: [f32; 3],
    /// Groups admitted at startup. The prim tally reads this set and the rezzed prims.
    pub(super) groups: Arc<Vec<ObjectGroup>>,
    /// `LandObject.m_lastSeqId` for each local id, shared by every client.
    pub(super) parcel_seq: HashMap<i32, i32>,
    /// `LandObject.m_listTransactions` (LandObject.cs 64) for each local id:
    /// the transaction ids a stored update recorded at 1128-1130, so the next
    /// packet on that flags word appends instead of clearing the parcel's access
    /// and ban lists (Q651). An update the cap refuses records nothing, because
    /// the pin's `Add` runs on the one path that then assigns
    /// `ParcelAccessList` (1155-1171). The pin holds one cache per land object;
    /// the frame holds one per local id, which outlives a parcel replace the
    /// same way the pin's land object does.
    pub(super) access_transactions: HashMap<i32, crate::parcels::access::ListTransactions>,
    pub(super) objects: Arc<StoredScene>,
    /// The region's local dynamic-texture assets (Q604), the frame side of
    /// the `Arc` the handle gives the region's `GetTexture` binding. The
    /// pin's `iac.Cache` (DynamicTextureModule.cs 534) fills it.
    pub(super) dynamic_assets: Arc<crate::dynamic_texture::DynamicTextureAssets>,
    /// The in-flight dynamic-texture updaters (Q604): the pin's `Updaters`
    /// dictionary (70), bounded by
    /// [`crate::dynamic_texture::MAX_DYNAMIC_UPDATERS`] with the oldest
    /// registration evicted.
    pub(super) dynamic_updaters: HashMap<Uuid, DynamicUpdaterEntry>,
    /// The registration order of [`Self::dynamic_updaters`], the eviction
    /// key when the map is full.
    pub(super) dynamic_seq: u64,
    /// `Scene.m_useFlySlow`, `[Startup] enableflyslow`.
    pub(super) fly_slow: bool,
    /// `PhloxEngine.AllowGodFunctions` (`PhloxEngine.cs` 164-165, read at
    /// 294-298 from `[InWorldz.Phlox]` then `[YEngine]`), the god-function
    /// switch `llSetObjectPermMask` gates on (D222). False until the region
    /// installs it, as the engine's own default is false and the shipped ini
    /// carries neither key uncommented.
    pub(super) allow_god_functions: bool,
    /// `ScenePresence.LegacySitOffsets` (182), read from the scene at 1205: the
    /// legacy sit pose lifts the seat by a fixed 0.05, the other by the avatar's
    /// height. The pin reads `[Startup] LegacySitOffsets` into its scene field
    /// (`Scene.cs` 985) over a true default (236), and the region installs the
    /// configured value here before logins (`set_legacy_sit_offsets`), the
    /// shape the `fly_slow` flag rides; `seat_avatar` reads it at the seat.
    pub(super) legacy_sit_offsets: bool,
    /// Each part UUID whose sit target an avatar claimed
    /// (`SceneObjectPart.SitTargetAvatar`, set by `AddSittingAvatar`
    /// 5867-5868), mapped to the claiming agent, so
    /// `FindNextAvailableSitTarget` skips a full target. Cleared on a stand.
    /// Both sit pipelines record and release through this one map (Q629):
    /// the viewer's `seat_avatar`, and the NPC door's `AddSittingAvatar`
    /// (5863–5875) when the target is set and free and its
    /// `RemoveSittingAvatar` (5892–5901), read by the availability tests
    /// at 3445, 3463, 3503 and 3819.
    ///
    /// The pin stores it on the part. Ferroan's admitted parts are one `Arc`
    /// shared with the simulation service, so a write there would copy every
    /// group in the region per sit, as [docs/found/Q608.md] records for the
    /// media read; the scene holds the map instead and the part stays read-only.
    /// A claim whose owner is no longer a presence reads free (D203), the
    /// read-side guard the removal paths that do not evict rely on.
    ///
    /// [docs/found/Q608.md]: ../../../../docs/found/Q608.md
    pub(super) sit_claims: HashMap<Uuid, Uuid>,
    /// `Scene.m_useTrashOnDelete`, `[Startup] UseTrashOnDelete`, true by
    /// default (`Scene.cs` 272). A `Delete` joins the deleter queue with
    /// trash on, or when a god deletes another owner's object
    /// (`Scene.Inventory.cs` 2962); with the key off and neither holding,
    /// `DeleteSceneObject(g, false)` removes the group at once.
    pub(super) use_trash_on_delete: bool,
    /// `[InterestManagement]`. Off unless the ini turns culling on.
    pub(super) interest: CullSettings,
    /// `RegionInfo.RegionSettings.WaterHeight`. Twenty until a stored row is installed.
    pub(super) water_height: f32,
    /// `RegionInfo.RegionSettings.AllowLandResell`, which
    /// `LandObject.CanResell` (737-742) reads on every sale edit. True until
    /// a stored row is installed: the pin's field initializer is true
    /// (`RegionSettings.cs` 162).
    pub(super) allow_land_resell: bool,
    /// `RegionInfo.RegionSettings.AllowLandJoinDivide`, which
    /// `JoinDivideAllowed` (LandManagementModule.cs 1331-1336) reads before
    /// `Subdivide` (1230) and `Join` (1348) do anything else. True until a
    /// stored row is installed: the pin's field initializer is true
    /// (`RegionSettings.cs` 169).
    pub(super) allow_land_join_divide: bool,
    /// The permissions module's mode the parcel edit gate reads (Q647), which
    /// the region installs from `StaffPermissions`: enforcement keeps the
    /// folded rules, bypass and no module answer through the edit's mode arms
    /// (`PermissionsModule.cs` 1407-1408, 641-643; the handler-less
    /// `Scene.Permissions.cs` 911-923, 942-953). Enforcement is the default,
    /// as the module's own initializer is.
    pub(super) permission_mode: PermissionMode,
    /// A water height a `WaterHeight` request stored that the worker has not
    /// taken yet. The hand-off pushes it, as `SetWaterLevel`
    /// (`JoltScene.cs` 3691-3695) pushes the backend.
    pub(super) water_pending: Option<f32>,
    /// Inertia overrides a `SetInertiaData` post stored that the worker has
    /// not taken yet, as `(root, data)` pairs. The hand-off pushes them to
    /// `Physics::set_inertia_data`, where the Jolt module's empty virtual
    /// writes nothing. Q530's `osSetInertia*` and `osClearInertia` handlers
    /// feed this queue from the frame's own request loop, as the Q573 posts
    /// do.
    pub(super) inertia_pending: Vec<(u32, ferroan_physics::InertiaData)>,
    /// Tests only: every `(root, data)` pair [`submit_inertia`] has forwarded
    /// to the worker, in hand-off order. The worker accepts each value and
    /// writes nothing, so this record is the only observation that the
    /// hand-off ran.
    #[cfg(test)]
    pub(super) inertia_forwarded: Vec<(u32, ferroan_physics::InertiaData)>,
    /// Tests only: every `(root, on)` pair the `osSetPrimFloatOnWater` handler
    /// (Q533) has forwarded to the worker's
    /// [`ferroan_physics::Physics::set_scene_prim_float_on_water`], in call
    /// order, `on` carrying the pin's `floatYN == 1` conversion. The seam
    /// stores the flag nowhere (P3.88, Q575), so like [`submit_inertia`]'s
    /// record this is the only observation that the handler ran the forward —
    /// the pin's own backend command, the actor's set-only no-op setter
    /// (`PhysicsActor.cs` 541), leaves nothing to read.
    #[cfg(test)]
    pub(super) float_on_water_forwarded: Vec<(u32, bool)>,
    /// `RegionInfo.RegionSettings.AllowDamage`. False until the region installs
    /// the stored row, as `RegionSettings.cs` 148–152 defaults it.
    pub(super) allow_damage: bool,
    /// The installed damage delivery, or `None` for the pin's null-handler case.
    pub(super) damage_listener: Option<Arc<dyn DamageListener>>,
    /// The remote-data door the five remote-data scene-call handlers and the
    /// frame's pump reach the region's XML-RPC module through (Q443). `None`
    /// is the pin's null-module case — `RequestModuleInterface<IXMLRPC>`
    /// answers null and every body runs its absent-module path
    /// (`LSLSystemAPI.cs` 15489-15490, 15515-15517, 15540-15542,
    /// 15555-15557 at Pin10). Nothing installs one until the transport row
    /// mounts the module and its listener (`docs/found/Q568.md`).
    pub(super) remote_data: Option<Arc<dyn RemoteDataDoor>>,
    /// The instant-message door `llInstantMessage`'s scene-call handler reaches
    /// the region's transfer module through (Q369). `None` is the pin's
    /// null-module case — `RequestModuleInterface<IMessageTransferModule>`
    /// answers null and the body returns (`LSLSystemAPI.cs` 1684-1685 at Pin10)
    /// — and nothing installs one until a row mounts the module and the transport
    /// that puts its message on the wire (P4.30 leaves both pending, and
    /// `docs/found/Q369.md` records the deferral).
    pub(super) instant_message: Option<Arc<dyn InstantMessageDoor>>,
    /// The scene-chat sink the `llWhisper` and `llShout` handlers hand the
    /// chat they computed to (Q364). `None` is the pin's null-delivery case:
    /// the cut line is computed and dropped, as `HostSimChat` drops a chat the
    /// scene never raises. The region installs one over the viewer audience
    /// and the listen manager.
    pub(super) chat_sink: Option<Arc<dyn ScriptChatSink>>,
    /// Rezzed prims whose one follow-up is not yet offered. The instant is
    /// the earliest frame that may send it, so the rez's own tick does not
    /// merge it into the block still waiting.
    pub(super) rez_follow: Mutex<Vec<(u32, Instant)>>,
    /// While set, only an explicit schedule sends the follow-up.
    #[cfg(test)]
    pub(super) rez_follow_hold: bool,
    /// `Scene.PhysicsEnabled`. The constructor default is true. The estate
    /// and console keys change it through [`console_physics`].
    pub(super) physics_enabled: bool,
    /// Script rays waiting for the next simulate (`JoltScene.cs` 2802–2811).
    /// A disabled frame leaves them. A failed heartbeat puts them back.
    pub(super) held_rays: Vec<oneshot::Sender<Result<RayReply, Refusal>>>,
    /// Bodies inserted before that simulate. The reply is the post-step view.
    pub(super) held_bodies: Vec<(PlacedBody, oneshot::Sender<Result<StepView, Refusal>>)>,
    /// `PhysicsScene.SupportsRayCast()`, read from the worker when it starts.
    pub(super) camera_supported: bool,
    /// Camera rays `checkCameraCollision` made since the last submit. Each
    /// viewer has at most one ray in flight (`m_doingCamRayCast`).
    pub(super) camera_out: Vec<(Uuid, u32, ferroan_physics::CameraRay)>,
    /// Submitted camera rays the worker has not answered yet. At most
    /// [`ferroan_physics::CAMERA_RAY_BACKLOG`]: a ray the worker answers at
    /// once is delivered at once, and the worker queues no more than that.
    pub(super) camera_waiting: Vec<CameraWait>,
    /// The prims placed in the worker's region scene, by root, as they were
    /// placed.
    pub(super) physics_placed: HashMap<u32, Vec<ferroan_physics::ScenePrim>>,
    /// Stand-in rays waiting for simulate. A disabled frame leaves them. Only
    /// a successful heartbeat clears them. This is not a queued simulator ray.
    #[cfg(test)]
    pub(super) pending_rays: u32,
    /// The pose of the last heartbeat that answered a held ray or body.
    /// A test reads which heartbeat answered without racing the next one.
    #[cfg(test)]
    pub(super) held_answered_pose: Option<Pose>,
    /// `Scene.TimeDilation`. The physics window, shared with each viewer's feed.
    pub(super) time_dilation: Arc<AtomicU32>,
    /// `Scene.ScriptRezzedObjectsDieAtEdge` (`Scene.cs` 269), read from
    /// `[EntityTransfer] ScriptRezzedObjectsDieAtEdge` at construction with a
    /// false default (`Scene.cs` 1172) and false in the shipped ini
    /// (`RegionServerDefaults.ini` 1023). Ferroan's config reads no
    /// `[EntityTransfer]` section, so a script rez keeps the pin's default
    /// until a row supplies the section; the field is the seam that row sets.
    pub(super) script_rez_die_at_edge: AtomicBool,
    /// A clone of the handle [`TerrainFrame::script_rez`] sends on: the frame
    /// thread admits a script rez job into the region's script-rez queue from
    /// here, because the checks that decide whether to admit it run here (Q450d).
    pub(super) script_rez_tx: tokio::sync::mpsc::Sender<ScriptRezSlot>,
    /// Installed by the region. Off until then, so a bare scene does not back up.
    pub(super) backup: crate::persist::BackupPolicy,
    pub(super) backup_tx: tokio::sync::mpsc::Sender<crate::persist::QueuedBackup>,
    /// Keeps the channel open when no region task has taken the receiver.
    /// The value is held for its drop, so nothing reads it.
    pub(super) _backup_hold: Option<tokio::sync::mpsc::Receiver<crate::persist::QueuedBackup>>,
    /// Set by the shutdown backup so a later tick does not queue an older batch.
    pub(super) backup_stopped: bool,
    /// `TerrainModule._modifyLock` (`TerrainModule.cs` 69 at Pin10, the same
    /// at the Pin8 this row cites). The pin's terrain check and tick handlers
    /// gate on `Monitor.TryEnter` (898, 951), as does the only other holder,
    /// `client_OnModifyTerrain` (1371–1541): a handler that finds the lock
    /// held is skipped, and its taint or save flag stays for the next due
    /// frame. Ferroan's scene state lives on the frame thread (D39) and every
    /// map mutation would run there, so no other holder exists today; the
    /// gate keeps the pin's shape for the row that adds a terrain editor
    /// (P5.18k, Q624). The `Arc` is the pin's reachability: the lock outlives
    /// any one handler's borrow of the scene, which is what a holder outside
    /// the frame's own calls needs.
    pub(super) terrain_modify: Arc<Mutex<()>>,
    /// `TerrainModule.NextModifyTerrainTime` (`TerrainModule.cs` 1363, Q624):
    /// the 20 ms cooldown the brush handler's `finally` (1537-1541) stamps
    /// after every block it took the lock for. A brush that arrives before
    /// the stamp returns without touching the map (1369-1370), and the stamp
    /// is a monotonic reading — the pin's `Util.GetTimeStamp` is
    /// `Stopwatch.GetTimestamp` (Util.cs 3678-3681), so `Instant` is its
    /// counterpart. `None` before the first brush, as the pin's
    /// `double.MinValue` leaves every first brush admitted.
    pub(super) next_modify_terrain: Option<Instant>,
    /// `TerrainModule.m_baked` (`TerrainModule.cs` 80, Q624): the pin's
    /// `Scene.Bakedmap`, the estate-limit baseline (`LimitChannelChanges`
    /// 1078-1114) and the `Revert` brush's revert map (714). The region
    /// installs the store's `bakedterrain` row through
    /// [`TerrainFrame::set_baked_terrain`]; until it lands, and when the
    /// store has no row, the frame thread holds the startup map's copy — the
    /// pin's `AddRegion` fallback (`UpdateBakedMap`, 752-758:
    /// `m_baked = m_channel.MakeCopy()` when `Scene.Bakedmap` is null).
    pub(super) baked: Option<Heightmap>,
    /// `Scene.m_update_terrain` (`Scene.cs` 388, 1158): the terrain tick's
    /// period in frames, read from `[Startup] UpdateTerrainEveryNFrames` at
    /// open, default 1000.
    pub(super) update_terrain_every_n_frames: u64,
    /// Heightmaps bound for the region's store worker: one per due tick
    /// that found the save flag set, and one baked copy per bake (Q739).
    pub(super) terrain_tx: tokio::sync::mpsc::Sender<TerrainSaveJob>,
    /// Keeps the terrain channel open when no region task has taken the
    /// receiver. The value is held for its drop, so nothing reads it.
    pub(super) _terrain_hold: Option<tokio::sync::mpsc::Receiver<TerrainSaveJob>>,
    /// Admitted Take and TakeCopy jobs bound for the region's copy worker.
    pub(super) take_tx: tokio::sync::mpsc::Sender<crate::take::TakeJob>,
    /// Keeps the take channel open when no region task has taken the receiver.
    /// The value is held for its drop, so nothing reads it.
    pub(super) _take_hold: Option<tokio::sync::mpsc::Receiver<crate::take::TakeJob>>,
    /// Take jobs accepted and not yet taken by the copy worker — the
    /// `region.take-jobs` count. A [`TakeSlot`] is reserved before the frame
    /// copies any group; [`crate::take::TakeInbox`] frees one as the worker
    /// takes the job.
    pub(super) take_waiting: Arc<AtomicUsize>,
    /// Admitted Copy and Contents buy jobs bound for the region's buy worker.
    pub(super) buy_tx: tokio::sync::mpsc::Sender<crate::buy::BuyJob>,
    /// Keeps the buy channel open when no region task has taken the
    /// receiver. The value is held for its drop, so nothing reads it.
    pub(super) _buy_hold: Option<tokio::sync::mpsc::Receiver<crate::buy::BuyJob>>,
    /// Buy jobs accepted and not yet taken by the buy worker — the
    /// `region.buy-jobs` count. A [`BuySlot`] is reserved before the frame
    /// snapshots anything; [`crate::buy::BuyInbox`] frees one as the worker
    /// takes the job.
    pub(super) buy_waiting: Arc<AtomicUsize>,
    /// Cache-missed notecard fetches bound for the region's notecard worker
    /// (Q375).
    pub(super) notecard_tx: tokio::sync::mpsc::Sender<NotecardJob>,
    /// Keeps the notecard channel open when no region task has taken the
    /// receiver. The value is held for its drop, so nothing reads it.
    pub(super) _notecard_hold: Option<tokio::sync::mpsc::Receiver<NotecardJob>>,
    /// Notecard fetch jobs accepted and not yet taken by the worker — the
    /// `region.notecard-fetch-jobs` count. A [`NotecardSlot`] is reserved
    /// before the frame queues the job; [`NotecardInbox`] frees one as the
    /// worker takes it.
    pub(super) notecard_waiting: Arc<AtomicUsize>,
    /// The four `[InWorldz.Phlox]` notecard knobs (Q375), resolved once at
    /// the scene open as the pin's `PhloxEngine.Initialise` reads them.
    pub(super) notecard_cfg: NotecardConfig,
    /// `[InWorldz.Phlox] ChatThrottle` (Q375): the 15 ms gate the miss
    /// shouts' `ChatSleep` runs under, the engine throttles' own reading.
    pub(super) notecard_chat_throttle: bool,
    /// The region's parsed-notecard cache (Q375): the pin's
    /// `PhloxNotecardCache`, with Ferroan's entry and byte bounds.
    pub(super) notecard_cache: NotecardCache,
    /// Admitted `osMakeNotecard` assets bound for the region's asset worker,
    /// bounded by [`NOTECARD_ASSET_JOBS`].
    pub(super) notecard_asset_tx: tokio::sync::mpsc::Sender<crate::notecard::NotecardAsset>,
    /// Keeps the notecard-asset channel open when no region task has taken
    /// the receiver. The value is held for its drop, so nothing reads it.
    pub(super) _notecard_asset_hold:
        Option<tokio::sync::mpsc::Receiver<crate::notecard::NotecardAsset>>,
    /// `AvatarFactoryModule.m_sendqueue` and `m_savequeue`: one entry per agent
    /// with an `AgentSetAppearance` change still awaiting its deferred broadcast
    /// or row write. An entry leaves when both its instants have fired.
    pub(super) appearance: HashMap<Uuid, AppearanceTiming>,
    /// Appearance save jobs bound for the region's save worker. `None` until the
    /// region installs it, so a bare scene queues the broadcast and drops the row.
    pub(super) save_tx: Option<tokio::sync::mpsc::Sender<AppearanceSave>>,
    /// Crossings bound for the region's crossing worker.
    pub(super) cross_tx: tokio::sync::mpsc::Sender<crate::crossing::CrossJob>,
    /// Keeps the crossing channel open when no region task has taken the
    /// receiver, so a crossing the frame cannot hand on stays here. The value
    /// is held for its drop, so nothing reads it.
    pub(super) _cross_hold: Option<tokio::sync::mpsc::Receiver<crate::crossing::CrossJob>>,
    /// Crossings in transit, by root local id: the root uuid and every part's
    /// local id. At most [`crate::crossing::CROSS_JOBS`].
    pub(super) crossings: HashMap<u32, (Uuid, Vec<u32>)>,
    /// `SoundModule.MaxDistance`, `[Sounds] MaxDistance`. A triggered sound
    /// with no part, or a part whose `SoundRadius` is 0, uses this and the
    /// part keeps what it was given (`SoundModule.cs` 175, 191–196).
    /// [`crate::sound::DEFAULT_MAX_DISTANCE`] until the region installs the
    /// ini value.
    pub(super) sound_max_distance: f32,
    /// The reporter's frame sums and the script thread they reach.
    pub(super) script_clock: FrameScriptClock,
    /// Remote-load starts bound for the region's remote-load worker (Q452),
    /// bounded by [`REMOTE_LOAD_JOBS`]. The frame's `llRemoteLoadScriptPin`
    /// handler posts one per admitted start, after the copied item has
    /// landed; the receiver goes to the region once through
    /// [`TerrainFrame::remote_load_inbox`].
    pub(super) remote_load_tx: tokio::sync::mpsc::Sender<crate::remote_load::RemoteLoadRez>,
    /// The next `Command::Rez` key a remote-load post allocates (Q452): the
    /// thread's API carries a `u64` and not the item UUID, and a destination
    /// part's local id would collide when a second script loads into the same
    /// part. One allocation per post, never reused; the production rez flow
    /// owns the field that would carry the item itself.
    pub(super) next_remote_load_id: u64,
    /// The script thread's run-time state (Q510): the shared clock
    /// [`ScriptThread::set_region_clock`] freezes and the per-session
    /// run-time marks the thread publishes, which the Time row's scene
    /// calls are answered from — the thread is blocked inside the call, so
    /// the frame computes the answer from what the thread published (D181).
    /// `None` until the worker starts the thread, and `None` after a thread
    /// that failed to start: its scene calls are refused as every scene
    /// call of a thread without a bridge is.
    pub(super) script_runtime: Option<Arc<SharedRuntime>>,
    /// The zone `llGetWallclock` reports in: `GetWallclockTimeZone` from
    /// `[InWorldz.Phlox]`, else the same key from `[YEngine]`, resolved once
    /// at open (`LSLSystemAPI.cs` 1895-1910 at Pin10). `None` is UTC — the
    /// key absent, or an unknown id, which the pin answers with its warning
    /// (`WallclockZone.cs` 38-40) logged here at open.
    pub(super) wallclock_zone: Option<WallclockZone>,
    /// The wall-clock verification cell (Q510): a fixed instant, Unix
    /// nanos, the four "now" getters read when a test injects one — the
    /// pin's `WallclockUtcNow` seam (`LSLSystemAPI.cs` 1886) — and `None`
    /// reads the host clock. Shared with [`TerrainFrame::wall_override`],
    /// as `time_dilation` is shared with the region.
    pub(super) wall_override: Arc<Mutex<Option<i64>>>,
    /// The attached-sound seam's record sink (Q612's first-pass review,
    /// check 4): the six arguments [`Self::send_sound`]'s attached branch
    /// passes to [`Self::play_attached_sound`], recorded by the seam's
    /// test-only write so [`TerrainFrame::attached_sound_seam_records`] can
    /// pin them while the body is Q613's. The same [`Arc`] the frame's
    /// handle holds, as `wall_override` is shared. Tests only: the
    /// production build carries no field and no write, so nothing bounds
    /// the sink from outside — its bound is the test's own post count.
    #[cfg(test)]
    pub(super) attached_seam: Arc<Mutex<Vec<AttachedSoundSeamRecord>>>,
    /// The land-sale seam's record sink (Q713's first-pass review, check 4):
    /// the ordered [`SaleSeamRecord`]s the three test-only writes push —
    /// [`Self::buy_sell_object`]'s entry, the overlay chunks
    /// [`Self::send_parcel_overlay`] sends and the parcel elements
    /// [`Self::emit_parcel`] sends — so the sale's arguments and the sends'
    /// positions ride one channel a test can read, the frame side of the one
    /// the rig records the pin's on. A test installs it through the record
    /// sink it holds; `None` carries nothing, and the production build
    /// carries neither the field nor a write. As with `attached_seam`,
    /// nothing bounds the record from outside — its bound is the test's own
    /// post count.
    #[cfg(test)]
    pub(super) sale_seam: Option<Arc<Mutex<Vec<SaleSeamRecord>>>>,
    /// `WindModule` for this region (`[Wind]` and `[Weather]`), built from the
    /// region ini at open and ticked with the frame. The frame thread owns it.
    pub(super) wind: crate::wind::WindModule,
    /// The cast-refusal log's throttle state, by the session that made the
    /// call (Q471): the pin's `CountRefusedCastRay` counters
    /// (`LSLSystemAPI.cs` 17743-17764 at Pin10), which bound the log a
    /// script casting in a loop can force to one line per script per
    /// `CastRayRefusedLineIntervalMs`. Shared with [`TerrainFrame`] for the
    /// tests' read side, as `wall_override` is, and bounded by
    /// [`CAST_REFUSED_LOGS`] (`script.cast-refused-logs`): the pin's counters
    /// die with their script's API object and the frame's map has no such
    /// owner, so a past-the-bound session clears the state rather than let
    /// retired sessions accumulate.
    pub(super) cast_refused_logs: Arc<Mutex<HashMap<SessionId, CastRefusedLog>>>,
}

/// One agent's deferred appearance broadcast and row write
/// (`m_sendqueue` / `m_savequeue`). An instant of `None` has fired or was never
/// queued; `QueueAppearanceSend` overwrites `send`, `QueueAppearanceSave` sets
/// `save` only when something changed.
#[derive(Clone, Copy, Debug)]
pub(super) struct AppearanceTiming {
    pub(super) send: Option<Instant>,
    pub(super) save: Option<Instant>,
}

/// One `script.rez-requests` slot. Dropping it, when the frame has handled
/// the request or the channel is gone, frees the slot. `pub(crate)`: the
/// `Request::RezScript` variant carries it, and the request enum is
/// crate-visible for the simulator-data lane body's facts request (Q460).
pub(crate) struct RezTicket(Arc<AtomicUsize>);

impl RezTicket {
    /// Take a slot, or refuse and report when [`REZ_REQUESTS`] are waiting.
    pub(super) fn take(waiting: &Arc<AtomicUsize>) -> Option<Self> {
        let held = waiting.fetch_add(1, Ordering::AcqRel);
        if held < REZ_REQUESTS {
            return Some(Self(Arc::clone(waiting)));
        }
        waiting.fetch_sub(1, Ordering::AcqRel);
        refuse(
            SCRIPT_REZ_REQUESTS,
            Kind::Hard,
            REZ_REQUESTS as u64,
            held as u64 + 1,
            "script rez",
        );
        None
    }
}

impl Drop for RezTicket {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// One `region.take-jobs` slot. The frame reserves it before it snapshots any
/// admitted group, so a call the queue refuses allocates nothing. Dropping it
/// — the call sent nothing, or the queue dropped the job — frees the slot;
/// [`TakeSlot::keep`] hands it to the queued job, whose
/// [`crate::take::TakeInbox`] frees it when the copy worker takes the job.
pub(super) struct TakeSlot(Option<Arc<AtomicUsize>>);

impl TakeSlot {
    /// Take a slot, or refuse and report when [`TAKE_JOBS`] jobs are already
    /// accepted and untaken.
    pub(super) fn take(waiting: &Arc<AtomicUsize>) -> Option<Self> {
        let held = waiting.fetch_add(1, Ordering::AcqRel);
        if held < TAKE_JOBS {
            return Some(Self(Some(Arc::clone(waiting))));
        }
        waiting.fetch_sub(1, Ordering::AcqRel);
        refuse(
            REGION_TAKE_JOBS,
            Kind::Hard,
            TAKE_JOBS as u64,
            held as u64 + 1,
            "take",
        );
        None
    }

    /// Hand the slot to the queued job: the copy worker's inbox frees it on
    /// receipt, so the frame keeps nothing.
    pub(super) fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for TakeSlot {
    fn drop(&mut self) {
        if let Some(waiting) = self.0.as_ref() {
            waiting.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// One `region.buy-jobs` slot, the [`TakeSlot`] pattern for the buy queue.
/// The frame reserves it before it snapshots a copy group or an item list,
/// so a refused caller allocates nothing. Dropping it — the block sent
/// nothing, or the queue dropped the job — frees the slot;
/// [`BuySlot::keep`] hands it to the queued job, whose
/// [`crate::buy::BuyInbox`] frees it when the buy worker takes the job.
pub(super) struct BuySlot(Option<Arc<AtomicUsize>>);

impl BuySlot {
    /// Take a slot, or refuse and report when [`BUY_JOBS`] jobs are already
    /// accepted and untaken.
    pub(super) fn take(waiting: &Arc<AtomicUsize>) -> Option<Self> {
        let held = waiting.fetch_add(1, Ordering::AcqRel);
        if held < BUY_JOBS {
            return Some(Self(Some(Arc::clone(waiting))));
        }
        waiting.fetch_sub(1, Ordering::AcqRel);
        refuse(
            REGION_BUY_JOBS,
            Kind::Hard,
            BUY_JOBS as u64,
            held as u64 + 1,
            "buy",
        );
        None
    }

    /// Hand the slot to the queued job: the buy worker's inbox frees it on
    /// receipt, so the frame keeps nothing.
    pub(super) fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for BuySlot {
    fn drop(&mut self) {
        if let Some(waiting) = self.0.as_ref() {
            waiting.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// One `region.notecard-fetch-jobs` slot, the [`BuySlot`] pattern for the
/// notecard queue (Q375). The frame reserves it before it queues the fetch
/// job, so a refused read allocates nothing. Dropping it — the job sent
/// nothing, or the queue dropped the job — frees the slot;
/// [`NotecardSlot::keep`] hands it to the queued job, whose region-side
/// notecard worker's inbox frees it on receipt.
pub(super) struct NotecardSlot(Option<Arc<AtomicUsize>>);

impl NotecardSlot {
    /// Take a slot, or refuse and report when [`NOTECARD_JOBS`] jobs are
    /// already accepted and untaken.
    pub(super) fn take(waiting: &Arc<AtomicUsize>) -> Option<Self> {
        let held = waiting.fetch_add(1, Ordering::AcqRel);
        if held < NOTECARD_JOBS {
            return Some(Self(Some(Arc::clone(waiting))));
        }
        waiting.fetch_sub(1, Ordering::AcqRel);
        refuse(
            REGION_NOTECARD_FETCH_JOBS,
            Kind::Hard,
            NOTECARD_JOBS as u64,
            held as u64 + 1,
            "notecard-fetch",
        );
        None
    }

    /// Hand the slot to the queued job: the notecard worker's inbox frees it
    /// on receipt, so the frame keeps nothing.
    pub(super) fn keep(mut self) {
        self.0 = None;
    }
}

impl Drop for NotecardSlot {
    fn drop(&mut self) {
        if let Some(waiting) = self.0.as_ref() {
            waiting.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

/// The script thread, the stats reporter's shared sums, and its timer.
/// `llGetRegionFPS` reads the unrounded FPS of the last closed interval, and
/// `llGetRegionTimeDilation` reads the physics dilation of the last frame.
/// The frame does not compute a second dilation.
pub(super) struct FrameScriptClock {
    /// The reporter's timer. It holds its own handle on the script thread.
    pub(super) reporter: Option<Reporter>,
    pub(super) thread: Option<Arc<ScriptThread>>,
    pub(super) stats: Arc<Mutex<StatsShared>>,
    /// `RegionInfo.RegionLocX` and `RegionLocY`, installed by the region.
    pub(super) location: [u32; 2],
}

impl FrameScriptClock {
    pub(super) fn idle() -> Self {
        Self {
            reporter: None,
            thread: None,
            stats: Arc::new(Mutex::new(StatsShared::new(
                statistics_fps_factor(true, FRAME_TIME),
                Instant::now(),
            ))),
            location: [0, 0],
        }
    }
}

/// The scene-call bridge the region frame installs on the script thread at
/// startup (Q432c): every call a script makes inline goes on the frame's own
/// request channel and the answer comes back on the script thread's wait —
/// the `object_say` shape, run from the other side. One call is in flight:
/// the script thread is one, so a second concurrent caller is a misuse the
/// bridge refuses rather than queues, the one-in-flight rule
/// (`TerrainError::SayInFlight`) states for the object say. The refusal
/// answers `Failed`, which stops the script with the text the way the pin's
/// kill stops it; a frame that stopped answers the same.
pub(super) struct FrameBridge {
    pub(super) tx: Sender<Request>,
    pub(super) in_flight: AtomicBool,
}

impl SceneBridge for FrameBridge {
    fn call(&self, call: SceneCall) -> SceneAnswer {
        if self.in_flight.swap(true, Ordering::AcqRel) {
            return SceneAnswer::Failed("a scene call is already in flight".into());
        }
        let answer = self.deliver(call);
        self.in_flight.store(false, Ordering::Release);
        answer
    }
}

/// The scene-call refusal for a session with no run-time mark (Q510): the
/// thread's admission and retirement rules make the shape unreachable —
/// every session whose scene calls reach the frame holds a mark — so the
/// frame refuses the internal mismatch rather than answer a guess from.
/// The refusal stops the script with its text, as a scene refusal does.
pub(super) const NO_RUNTIME_MARK: &str = "the calling session holds no run-time mark";

impl FrameBridge {
    /// One call on the frame's request channel, blocked for the answer. The
    /// frame answers every request on its own loop and never waits on the
    /// script thread while a scene call is in flight (the fresh-start,
    /// derez and clock handlers answer by completion, Q432c), so the wait
    /// ends: an answer, or the frame's drop of the reply when it stopped.
    pub(super) fn deliver(&self, call: SceneCall) -> SceneAnswer {
        let (reply_tx, reply_rx) = mpsc::channel();
        if self
            .tx
            .send(Request::ScriptScene {
                call,
                reply: reply_tx,
            })
            .is_err()
        {
            return SceneAnswer::Failed("the region frame has stopped".into());
        }
        match reply_rx.recv() {
            Ok(answer) => answer,
            Err(_) => {
                SceneAnswer::Failed("the frame dropped the scene call without an answer".into())
            }
        }
    }
}

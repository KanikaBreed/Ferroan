// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Opening a region's frame: `TerrainFrame`'s constructors, the
//! scene they build, and the inboxes the region's workers take and
//! hand back.
//!
//! Q795a moved this run of `impl TerrainFrame` out of
//! `crate::frame` with no edit to any body, so a feature that
//! edits one of these lands here and not in `frame.rs`. A merge
//! that changes one of these bodies lands its change here, as the
//! one that brought this file up to date did; see
//! [docs/found/Q795.md](../../../../docs/found/Q795.md) for the
//! measurement behind the split and for the rest of the map.

use super::*;

impl TerrainFrame {
    /// Precomputes land packets on the frame thread, then returns.
    pub fn start(map: Heightmap) -> Result<Self, TerrainError> {
        Self::start_region(Some(map), None)
    }

    /// Tick and store login poses when the region has no heightmap.
    pub fn start_without_map() -> Result<Self, TerrainError> {
        Self::start_region(None, None)
    }

    /// Start the frame with its immutable startup parcel map.
    pub fn start_region(
        map: Option<Heightmap>,
        parcels: Option<crate::parcels::ParcelMap>,
    ) -> Result<Self, TerrainError> {
        Self::with_object_settings(
            map,
            parcels,
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            default_jolt_config()?,
        )
    }

    /// Admit this region's restored groups before the first avatar can attach.
    pub fn with_objects(
        map: Option<Heightmap>,
        groups: Arc<Vec<ObjectGroup>>,
        limits: Option<PrimScaleLimits>,
    ) -> Result<Self, TerrainError> {
        Self::with_object_settings(
            map,
            None,
            groups,
            limits,
            PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            default_jolt_config()?,
        )
    }

    /// Use the region's configured scale limits, CollidablePrims setting,
    /// viewer-object cache and ini. `region_name` is the region's name for the
    /// wind module's console text and logs (`m_scene.Name`). `config` is
    /// passed to `Physics::start`, so `[Jolt]` keys and the warning for a
    /// `[Startup] physics` other than `Jolt` apply here.
    /// `viewer_objects_cache` is the region's already parsed
    /// `[ClientStack.LindenUDP] SupportViewerObjectsCache`. Absent means on.
    /// Ordinary startup does not place the stock drop box.
    #[allow(clippy::too_many_arguments)]
    pub fn with_object_settings(
        map: Option<Heightmap>,
        parcels: Option<crate::parcels::ParcelMap>,
        groups: Arc<Vec<ObjectGroup>>,
        limits: Option<PrimScaleLimits>,
        physics: PhysicsScaleLimits,
        collidable_prims: bool,
        viewer_objects_cache: bool,
        region_name: String,
        config: Config,
    ) -> Result<Self, TerrainError> {
        Self::open_scene(
            map,
            parcels,
            groups,
            limits,
            physics,
            collidable_prims,
            viewer_objects_cache,
            region_name,
            FramePhysics {
                config,
                stock_heartbeat: None,
            },
        )
    }

    /// The stock drop scenario. The frame's reply carries that box. Ordinary
    /// [`Self::start`] does not call this.
    #[cfg(test)]
    pub(crate) fn start_stock_drop(heartbeat_seconds: f32) -> Result<Self, TerrainError> {
        Self::open_scene(
            None,
            None,
            Arc::default(),
            None,
            PhysicsScaleLimits::default(),
            true,
            true,
            String::new(),
            FramePhysics {
                config: default_jolt_config()?,
                stock_heartbeat: Some(heartbeat_seconds),
            },
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn open_scene(
        map: Option<Heightmap>,
        mut parcels: Option<crate::parcels::ParcelMap>,
        groups: Arc<Vec<ObjectGroup>>,
        limits: Option<PrimScaleLimits>,
        physics: PhysicsScaleLimits,
        collidable_prims: bool,
        viewer_objects_cache: bool,
        region_name: String,
        frame_physics: FramePhysics,
    ) -> Result<Self, TerrainError> {
        // `ForceUpdateLandInfo` stores the bounding box before the first encode.
        if let Some(parcels) = parcels.as_mut() {
            parcels.update_geometry(map.as_ref());
        }
        // The wind module reads the region ini while the scene opens, as
        // `WindModule.Initialise` and `AddRegion` run there: the gates, the
        // plugin discovery and the volume store come up before the first tick,
        // and the region name is the console and log text (`m_scene.Name`).
        let wind = crate::wind::WindModule::new(&frame_physics.config, region_name, None);
        let parcels = parcels.map(Arc::new);
        // `PhloxEngine.Initialise` (`PhloxEngine.cs` 248–251) reads the gate
        // from the region's config before anything runs; a value the gate
        // refuses throws out of the module's `Initialise`, and the region
        // does not start (`RegionModulesControllerPlugin.cs` 401, no catch).
        let ossl = Arc::new(OsslGate::new(&frame_physics.config)?);
        // `Scene.cs` 948: `SceneGridInfo = new GridInfo(config,
        // RegionInfo.ServerURI)`. The frame resolves the config side here,
        // with an empty server URI: the region's own resolution — the pin's
        // `RegionInfo.ServerURI` — arrives through `Request::SetGridInfo`
        // before logins (`crates/ferroan-region/src/main.rs`), and this one
        // is what a frame nobody installed answers from. The DNS step the
        // pin's constructor runs is not ported, as `grid_info.rs` records.
        let grid = crate::grid_info::GridInfo::from_config(&frame_physics.config, "");
        // The `[GridInfoService]` snapshot the two config-reading grid
        // getters answer from (Q544).
        let grid_service = frame_physics
            .config
            .keys("GridInfoService")
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        // `PhloxEngine.Initialise` (`PhloxEngine.cs` 248–251, 304, 310) reads
        // the engine's two anti-abuse switches beside the gate, in the same
        // throw-on-a-bad-boolean shape (Q348).
        let throttles = EngineThrottles::from_config(&frame_physics.config)?;
        // `PhloxEngine.Initialise` (`PhloxEngine.cs` 279-285) reads the
        // `[Chat]` distances beside the gate and the throttles, and a
        // `GetInt` throw there fails region startup the same way (Q460).
        // The read resolves the environment strings `llGetEnv` answers; the
        // grid name and the `[GridInfoService]` texts come with it.
        let sim_env = crate::simulator_data::SimulatorEnv::from_config(&frame_physics.config)?;
        // `Scene.m_update_terrain` (`Scene.cs` 388, 1158): the terrain tick's
        // period, read from the region's config before the first frame, as
        // the scene constructor reads it. A value the frame test cannot divide
        // by stops the open, as the backup interval does (Q382).
        let update_terrain = terrain_interval(&frame_physics.config)?;
        // The notecard knobs (Q375): `NotecardThrottle`, `NotecardPause` and
        // `NotecardCache` beside the gate's, and the line cap the pin reads
        // lazily on the first read (`LSLSystemAPI.cs` 466-485 at Pin10) —
        // Ferroan resolves it here, once per scene open, as it resolves
        // `GetWallclockTimeZone` below. A value the pin's Nini reads throw
        // on stops the open instead of the first call.
        let notecard_cfg = NotecardConfig::from_config(&frame_physics.config)?;
        // The miss shouts' `ChatSleep` gate, the engine throttles' own
        // reading of the same key the pin's `ChatSleep` checks.
        let notecard_chat_throttle = throttles.chat_throttle;
        // `WallclockTimeZone` (`LSLSystemAPI.cs` 1895-1910 at Pin10):
        // `GetWallclockTimeZone` from `[InWorldz.Phlox]`, else the same key
        // from `[YEngine]`, else UTC — the pin reads it once per script API
        // life and caches it, and Ferroan resolves it here, once per scene
        // open. An unknown id is UTC with the pin's warning
        // (`WallclockZone.cs` 38-40): the pin warns once per id for the
        // life of the process, Ferroan once per open — the warning is
        // server-log text either way, and docs/found/Q510.md records the
        // difference.
        let zone_id = frame_physics
            .config
            .get("InWorldz.Phlox", "GetWallclockTimeZone")
            .or_else(|| frame_physics.config.get("YEngine", "GetWallclockTimeZone"))
            .unwrap_or("")
            .to_owned();
        let wallclock_zone = match lookup_zone(&zone_id) {
            ZoneLookup::Known(zone) => Some(zone),
            ZoneLookup::Unknown => {
                log::warn!(
                    "ferroan-scene: GetWallclockTimeZone '{zone_id}' is not a known time zone; llGetWallclock uses UTC"
                );
                None
            }
            ZoneLookup::Empty => None,
        };
        // The wall-clock verification cell (Q510), shared with the frame's
        // handle so a test injects the pin's `WallclockUtcNow` instant.
        let wall_override = Arc::new(Mutex::new(None));
        // The attached-sound seam's record sink (Q612's first-pass review,
        // check 4), shared with the frame's handle so a test reads back the
        // six arguments the attached call site passed while the body is
        // Q613's. Tests only: the production build has no field to fill.
        #[cfg(test)]
        let attached_seam = Arc::new(Mutex::new(Vec::new()));
        let cast_refused_logs = Arc::new(Mutex::new(HashMap::new()));
        let has_map = map.is_some();
        let (tx, rx) = mpsc::channel();
        let (inbound, inbound_rx) = mpsc::sync_channel(SCENE_INBOUND);
        let (ready_tx, ready_rx) = mpsc::channel();
        let wake = Arc::new(AtomicBool::new(false));
        let frame_wake = Arc::clone(&wake);
        let board = AvatarBoard::default();
        let local_ids = Arc::new(LocalIds::default());
        let objects = Arc::new(StoredScene::admit(
            groups,
            limits,
            physics,
            collidable_prims,
            viewer_objects_cache,
            || local_ids.allocate(),
        ));
        // The region's local dynamic-texture assets (Q604), shared with the
        // handle so the region's `GetTexture` binding reads what the scene
        // caches.
        let dynamic_assets = Arc::new(crate::dynamic_texture::DynamicTextureAssets::new());
        let watch = Arc::new(ChildWatch::new());
        // Culling stays off until `set_interest`. The cache flag is the same
        // value admission already used, so a disabled region cache sends full
        // updates before the region replaces both settings.
        let interest = crate::culling::settings(
            false,
            viewer_objects_cache,
            crate::culling::DEFAULT_REPRIORITIZATION_INTERVAL_MS,
            crate::culling::MIN_REPRIORITIZATION_DISTANCE,
        );
        let time_dilation = Arc::new(AtomicU32::new(1.0f32.to_bits()));
        let (backup_tx, backup_rx) = backup_channel();
        let (take_tx, take_rx) = take_channel();
        let (buy_tx, buy_rx) = buy_channel();
        let (notecard_asset_tx, notecard_asset_rx) =
            tokio::sync::mpsc::channel(NOTECARD_ASSET_JOBS);
        let (inventory_rez_tx, inventory_rez_rx) = tokio::sync::mpsc::channel(INVENTORY_REZ_JOBS);
        let (script_rez_tx, script_rez_rx) = script_rez_channel();
        let (give_tx, give_rx) = tokio::sync::mpsc::channel(GIVE_JOBS);
        let (remote_load_tx, remote_load_rx) = tokio::sync::mpsc::channel(REMOTE_LOAD_JOBS);
        let (save_tx, save_rx) = appearance_channel();
        let (terrain_tx, terrain_rx) = terrain_channel();
        let take_waiting = Arc::new(AtomicUsize::new(0));
        let buy_waiting = Arc::new(AtomicUsize::new(0));
        let (notecard_tx, notecard_rx) = tokio::sync::mpsc::channel(NOTECARD_JOBS);
        let notecard_waiting = Arc::new(AtomicUsize::new(0));
        let (cross_tx, cross_rx) = cross_channel();
        let scene = Scene {
            presences: HashMap::new(),
            viewers: HashMap::new(),
            board: board.clone(),
            local_ids: Arc::clone(&local_ids),
            watch: Arc::clone(&watch),
            parcels: parcels.clone(),
            parcel_out: None,
            parcel_region: crate::parcels::ParcelRegion::default(),
            give_out: None,
            server_teleport_out: None,
            im_region_id: Uuid::nil(),
            im_parent_estate_id: inventory_transfer::DEFAULT_PARENT_ESTATE_ID,
            stats_region_flags: 0,
            external_hostname: String::new(),
            money: crate::money::MoneyModule::default(),
            land_validate_listeners: Vec::new(),
            land_buy_listeners: Vec::new(),
            dwell_module: false,
            region_handle: 0,
            world_map: crate::map_refresh::WorldMapModule::default(),
            map_regen: crate::map_refresh::MapRegenCooldown::default(),
            maptile_regenerations: 0,
            region_info: crate::region_info::RegionInfoModel::default(),
            terrain: crate::terrain_handshake::TerrainSettings::default(),
            handshake_builder: None,
            parcel_info: crate::parcels::info::ParcelInfoCache::default(),
            sim_env,
            sim_geo: crate::simulator_data::SimulatorGeo::default(),
            sim_grid: None,
            frame_count: 0,
            unix_start: 0,
            scripts_enabled: true,
            ossl: Arc::clone(&ossl),
            grid,
            grid_service,
            npc: crate::npc::NpcModule::default(),
            npcs: HashMap::new(),
            npc_attachments: None,
            bots: crate::bot::BotSession::new(),
            nav_poll_next: Instant::now() + Duration::from_millis(crate::bot::NAV_POLL_INTERVAL_MS),
            default_landing: DEFAULT_NPC_LANDING,
            groups: Arc::clone(&objects.groups),
            parcel_seq: HashMap::new(),
            access_transactions: HashMap::new(),
            objects: Arc::clone(&objects),
            dynamic_assets: Arc::clone(&dynamic_assets),
            dynamic_updaters: HashMap::new(),
            dynamic_seq: 0,
            fly_slow: false,
            allow_god_functions: false,
            legacy_sit_offsets: true,
            sit_claims: HashMap::new(),
            use_trash_on_delete: true,
            interest,
            water_height: rez::DEFAULT_WATER_HEIGHT,
            water_pending: None,
            inertia_pending: Vec::new(),
            #[cfg(test)]
            inertia_forwarded: Vec::new(),
            #[cfg(test)]
            float_on_water_forwarded: Vec::new(),
            allow_damage: false,
            damage_listener: None,
            allow_land_resell: true,
            allow_land_join_divide: true,
            permission_mode: PermissionMode::Enforce,
            remote_data: None,
            instant_message: None,
            chat_sink: None,
            rez_follow: Mutex::new(Vec::new()),
            #[cfg(test)]
            rez_follow_hold: false,
            physics_enabled: true,
            held_rays: Vec::new(),
            camera_supported: false,
            camera_out: Vec::new(),
            camera_waiting: Vec::new(),
            physics_placed: HashMap::new(),
            held_bodies: Vec::new(),
            #[cfg(test)]
            pending_rays: 0,
            #[cfg(test)]
            held_answered_pose: None,
            time_dilation: Arc::clone(&time_dilation),
            script_rez_tx,
            script_rez_die_at_edge: AtomicBool::new(false),
            backup: crate::persist::BackupPolicy {
                use_backup: false,
                periodic: false,
                ..crate::persist::BackupPolicy::default()
            },
            backup_tx: backup_tx.clone(),
            _backup_hold: None,
            backup_stopped: false,
            terrain_modify: Arc::new(Mutex::new(())),
            next_modify_terrain: None,
            baked: None,
            update_terrain_every_n_frames: update_terrain,
            terrain_tx,
            _terrain_hold: None,
            take_tx: take_tx.clone(),
            _take_hold: None,
            take_waiting: Arc::clone(&take_waiting),
            buy_tx,
            _buy_hold: None,
            buy_waiting: Arc::clone(&buy_waiting),
            notecard_tx: notecard_tx.clone(),
            _notecard_hold: None,
            notecard_waiting: Arc::clone(&notecard_waiting),
            notecard_cfg,
            notecard_chat_throttle,
            notecard_cache: NotecardCache::new(),
            notecard_asset_tx,
            _notecard_asset_hold: None,
            appearance: HashMap::new(),
            save_tx: Some(save_tx.clone()),
            cross_tx,
            _cross_hold: None,
            crossings: HashMap::new(),
            sound_max_distance: crate::sound::DEFAULT_MAX_DISTANCE,
            script_clock: FrameScriptClock::idle(),
            remote_load_tx,
            next_remote_load_id: 1,
            script_runtime: None,
            wallclock_zone,
            wall_override: Arc::clone(&wall_override),
            #[cfg(test)]
            attached_seam: Arc::clone(&attached_seam),
            #[cfg(test)]
            sale_seam: None,
            wind,
            cast_refused_logs: Arc::clone(&cast_refused_logs),
        };
        // Start the packet clock before the first AgentUpdate can be stamped.
        clock_ms(Instant::now());
        // The frame's own handle on its request channel, for the scene-call
        // bridge the script thread installs (Q432c): a script's inline scene
        // call rides the channel the frame already answers.
        let bridge_tx = tx.clone();
        // The status layer's handle on the reporter's sums (Q700), taken here
        // before the scene moves to the frame thread so both hold one `Arc`.
        let stats = Arc::clone(&scene.script_clock.stats);
        let thread = std::thread::Builder::new()
            .name("ferroan-scene".to_owned())
            .spawn(move || {
                run(
                    map,
                    scene,
                    rx,
                    inbound_rx,
                    frame_wake,
                    ready_tx,
                    frame_physics,
                    ossl,
                    throttles,
                    bridge_tx,
                )
            })
            .map_err(|_| TerrainError::Thread)?;
        ready_rx.recv().map_err(|_| TerrainError::Thread)?;
        Ok(Self {
            tx,
            inbound,
            wake,
            say_in_flight: AtomicBool::new(false),
            thread: Some(thread),
            has_map,
            parcels,
            objects,
            dynamic_assets,
            local_ids,
            board,
            watch,
            time_dilation,
            backup_tx,
            backup_rx: Mutex::new(Some(backup_rx)),
            take_rx: Mutex::new(Some(take_rx)),
            buy_rx: Mutex::new(Some(buy_rx)),
            notecard_rx: Mutex::new(Some(notecard_rx)),
            notecard_asset_rx: Mutex::new(Some(notecard_asset_rx)),
            appearance_rx: Mutex::new(Some(save_rx)),
            cross_rx: Mutex::new(Some(cross_rx)),
            terrain_rx: Mutex::new(Some(terrain_rx)),
            inventory_rez_tx,
            inventory_rez_rx: Mutex::new(Some(inventory_rez_rx)),
            script_rez_rx: Mutex::new(Some(script_rez_rx)),
            give_tx,
            give_rx: Mutex::new(Some(give_rx)),
            remote_load_rx: Mutex::new(Some(remote_load_rx)),
            take_waiting,
            buy_waiting,
            notecard_waiting,
            rez_waiting: Arc::new(AtomicUsize::new(0)),
            #[cfg(test)]
            wall_override,
            #[cfg(test)]
            attached_seam,
            stats,
            #[cfg(test)]
            cast_refused_logs,
        })
    }

    /// The region's local dynamic-texture asset store (Q604): the handle
    /// side of the `Arc` the frame thread's scene caches into. The region
    /// binds it to its `GetTexture` cap, so a viewer reads the asset the
    /// pin's `FlotsamAssetCache` would have kept region-local
    /// (DynamicTextureModule.cs 534).
    pub fn dynamic_assets(&self) -> Arc<crate::dynamic_texture::DynamicTextureAssets> {
        Arc::clone(&self.dynamic_assets)
    }

    /// The region task takes this once and writes each queued batch.
    pub fn take_backup_inbox(
        &self,
    ) -> Option<tokio::sync::mpsc::Receiver<crate::persist::QueuedBackup>> {
        self.backup_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    /// A clone the region uses for the shutdown batch. The frame keeps its own.
    pub fn backup_sender(&self) -> tokio::sync::mpsc::Sender<crate::persist::QueuedBackup> {
        self.backup_tx.clone()
    }

    /// The region's copy worker takes this once and copies each admitted job.
    /// Every job the inbox takes back its `region.take-jobs` slot, so the
    /// frame's reservation keeps counting the jobs accepted and untaken.
    pub fn take_inbox(&self) -> Option<crate::take::TakeInbox> {
        self.take_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            .map(|rx| crate::take::TakeInbox::new(rx, Arc::clone(&self.take_waiting)))
    }

    /// The region's buy worker takes this once and copies each admitted job.
    /// Every job the inbox takes back its `region.buy-jobs` slot, so the
    /// frame's reservation keeps counting the jobs accepted and untaken.
    pub fn buy_inbox(&self) -> Option<crate::buy::BuyInbox> {
        self.buy_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            .map(|rx| crate::buy::BuyInbox::new(rx, Arc::clone(&self.buy_waiting)))
    }

    /// The region's notecard worker takes this once and fetches each admitted
    /// job (Q375). Every job the inbox takes back its `region.notecard-fetch-jobs`
    /// slot, so the frame's reservation keeps counting the jobs accepted and
    /// untaken.
    pub fn notecard_inbox(&self) -> Option<NotecardInbox> {
        self.notecard_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            .map(|rx| NotecardInbox::new(rx, Arc::clone(&self.notecard_waiting)))
    }

    /// The region's asset worker takes this once and stores each admitted
    /// `osMakeNotecard` asset the way the pin's deferred call does
    /// (`World.AssetService.Store`, `OSSL_Api.cs` 2286 at Pin10). `None` when
    /// it was already taken.
    pub fn notecard_asset_inbox(
        &self,
    ) -> Option<tokio::sync::mpsc::Receiver<crate::notecard::NotecardAsset>> {
        self.notecard_asset_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    /// The region's save worker takes this once and drains the deferred
    /// `AgentSetAppearance` row writes. `None` when it was already taken.
    pub fn appearance_inbox(&self) -> Option<tokio::sync::mpsc::Receiver<AppearanceSave>> {
        self.appearance_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    /// The region's store worker takes this once and drains the heightmaps
    /// the frame hands off: the tainted live map of each due tick, writing
    /// its `terrain` row (`EventManager_OnTerrainTick`, `TerrainModule.cs`
    /// 949–971 at Pin10), and the baked copy of each bake, writing its
    /// `bakedterrain` row (`UpdateBakedMap`, 752–759, Q739). `None` when it
    /// was already taken.
    pub fn terrain_inbox(&self) -> Option<tokio::sync::mpsc::Receiver<crate::TerrainSaveJob>> {
        self.terrain_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }
    /// The region's crossing worker takes this once and runs each crossing.
    pub fn cross_inbox(&self) -> Option<crate::crossing::CrossInbox> {
        self.cross_rx
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
            .map(crate::crossing::CrossInbox::new)
    }

    /// The crossing worker's answer. `crossed` is a successful `CreateObject`:
    /// the group is deleted, silently and from the store. Anything else keeps
    /// it, put back inside the border with a full update.
    pub fn finish_crossing(&self, root: u32, crossed: bool) -> Result<(), TerrainError> {
        self.request(Request::CrossDone { root, crossed })
    }

    /// `UseSceneBackup`, `PeriodicBackup` and the persistence window.
    pub fn install_backup(
        &self,
        policy: crate::persist::BackupPolicy,
    ) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::InstallBackup { policy, reply })?;
        Ok(answer)
    }

    /// Test-only (Q707): rewinds the region-start stamp the run loop wrote at
    /// its top — `Scene.m_unixStartTime`, the instant a startup-admitted
    /// box's autoreturn age is measured against — to `seconds` ago. The
    /// sweep's own "now" reads the host clock, so a test that injects a
    /// wall-clock instant here would skew the two apart and must not.
    #[cfg(test)]
    pub fn age_region_start(&self, seconds: i64) -> Result<Pending<()>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::AgeRegionStart { seconds, reply })?;
        Ok(answer)
    }

    /// `Backup(true)` after circuits have drained. The returned batch is what
    /// the region task writes. Dirty groups are cleared as C# clears
    /// `HasGroupChanged` before `StoreObject`.
    pub fn force_backup(&self) -> Result<Pending<crate::persist::BackupBatch>, TerrainError> {
        let (reply, answer) = pending();
        self.request(Request::ForcedBackup { reply })?;
        Ok(answer)
    }
}

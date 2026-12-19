// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The region's startup: `serve` split into one function per stage, in the
//! order the stages run, with the driver that calls them at the top of this
//! file.
//!
//! Q795d moved these out of the region binary's `main.rs`. The stage split
//! is the one place the move is not a pure one: every statement keeps its
//! order inside its stage, and what a stage needs arrives as an argument
//! and what it makes leaves as a return value, so no behaviour, log line
//! or error text changed. The only text a stage body loses is a `mut` the
//! split leaves unused once the mutable use moved to a later stage, and
//! the command reports each one. A stage also declares
//! `#[allow(clippy::needless_borrow)]`, because the frozen lines borrow
//! names `serve` held owned and the stage takes them as references, the
//! shape clippy reads as a needless borrow of the reference. The split
//! command re-runs the move:
//! `cargo xtask frame-split split-region all` reads an unsplit `main.rs`,
//! cuts the areas' items and `serve`'s segments at the anchors in
//! `xtask/src/region_split.rs`, and rewrites this file, its two siblings and
//! `main.rs`; it refuses a `main.rs` that already declares the modules, so
//! a later round resolves in the child modules, or restores the unsplit
//! base and re-runs. The measurement behind the split and the rest of the
//! map are in [docs/found/Q795.md](../../../docs/found/Q795.md).

use super::circuit_dispatch::dispatch_circuits;
use super::*;
use ferroan_client::CircuitServer;
use ferroan_client::ServerTeleportHub;
use ferroan_region::grid::GridClient;
use ferroan_region::inventory::InventoryClient;
use ferroan_region::remote_admin::BindPolicy;
use ferroan_region::settings::region_info_model_for;
use ferroan_region::source_hop::HopEnv;
use ferroan_region::source_hop::HopPresence;
use ferroan_region::status::StatusState;
use ferroan_region::status::metrics_router;
use ferroan_region::status::region_router;
use std::sync::OnceLock;
use tokio::sync::watch;

pub(super) async fn serve(mut config: RegionConfig) -> Result<(), RunError> {
    let (log_guard, terrain, region_settings) = stage_config(&mut config).await?;
    let (scripts_disabled, mut start_chat, mut object_backup, environment_module) =
        stage_environment(&mut config, &terrain, &region_settings).await?;
    let (
        mut shutdown,
        meters,
        circuit,
        listener,
        metrics_listener,
        remote_admin_shared,
        remote_admin_listener,
    ) = stage_listeners(&config, &terrain, &start_chat).await?;
    let (
        fetch,
        caps,
        region_info_jobs,
        region_info_inbox,
        region_info_gate,
        estate_access_context,
        media,
    ) = stage_caps(&config, &terrain).await?;
    let (
        mut simulation,
        agents,
        mut child_drive,
        mut take_drive,
        mut buy_drive,
        mut appearance_save,
        mut terrain_save,
        mut notecard_store,
        mut cross_drive,
        mut rez_drive,
        mut script_rez_drive,
        mut give_drive,
        mut remote_load_drive,
        mut notecard_drive,
        region_write_drive,
    ) = stage_workers(
        &config,
        &terrain,
        &region_settings,
        scripts_disabled,
        &start_chat,
        environment_module,
        &circuit,
        &caps,
        &fetch,
        &media,
        &meters,
        &object_backup,
    )
    .await?;
    let mut region_write_drive = stage_estate(
        &config,
        &mut simulation,
        &terrain,
        &region_settings,
        &caps,
        &region_info_gate,
        &estate_access_context,
        region_info_inbox,
        region_write_drive,
    )
    .await?;
    let (
        mut http,
        stop_http,
        mut metrics_task,
        stop_metrics,
        mut remote_admin_task,
        stop_remote_admin,
    ) = stage_http(
        &config,
        &terrain,
        &log_guard,
        &meters,
        &simulation,
        &caps,
        &region_info_jobs,
        &remote_admin_shared,
        listener,
        metrics_listener,
        remote_admin_listener,
    )
    .await?;
    let (grid, terrain, stop_http, stop_metrics, stop_remote_admin) = stage_register(
        &config,
        &mut simulation,
        &mut object_backup,
        &mut child_drive,
        &mut take_drive,
        &mut buy_drive,
        &mut appearance_save,
        &mut terrain_save,
        &mut notecard_store,
        &mut cross_drive,
        &mut rez_drive,
        &mut script_rez_drive,
        &mut region_write_drive,
        &mut give_drive,
        &mut remote_load_drive,
        &mut notecard_drive,
        &mut http,
        stop_http,
        &mut metrics_task,
        stop_metrics,
        &mut remote_admin_task,
        stop_remote_admin,
        terrain,
        &meters,
    )
    .await?;
    let (outcome, terrain_hold) = stage_circuits(
        &config,
        circuit,
        terrain,
        agents,
        &mut simulation,
        &caps,
        &region_info_jobs,
        &mut shutdown,
        &mut http,
    )
    .await?;
    stage_shutdown(
        &config,
        &meters,
        grid,
        &mut simulation,
        &mut object_backup,
        &mut child_drive,
        &mut take_drive,
        &mut buy_drive,
        &mut appearance_save,
        &mut terrain_save,
        &mut notecard_store,
        &mut cross_drive,
        &mut rez_drive,
        &mut script_rez_drive,
        &mut region_write_drive,
        &mut remote_load_drive,
        &mut notecard_drive,
        &mut start_chat,
        &mut http,
        stop_http,
        &mut metrics_task,
        stop_metrics,
        &mut remote_admin_task,
        stop_remote_admin,
        outcome,
        terrain_hold,
    )
    .await
}

/// The region's opening: the log, the prioritization warning, the
/// experience connector, the terrain and the stored settings.
#[allow(clippy::needless_borrow)]
async fn stage_config(
    mut config: &mut RegionConfig,
) -> Result<
    (
        ferroan_log::Guard,
        Option<Arc<TerrainFrame>>,
        Option<Arc<ferroan_scene::RegionSettings>>,
    ),
    RunError,
> {
    let log_guard = ferroan_log::install(&config.logs)?;
    if ferroan_region::config::prioritization_scheme_differs(
        config.prioritization_scheme.as_deref(),
    ) {
        let scheme = config.prioritization_scheme.as_deref().unwrap_or("").trim();
        tracing::warn!(
            "ferroan-region: [InterestManagement] UpdatePrioritizationScheme is {scheme}; entity updates use BestAvatarResponsiveness"
        );
    }
    // The experience connector the shipped includes select (Grid.ini 29 and
    // GridHypergrid.ini 35 the remote one; Standalone.ini 26 and 134–135 the
    // local one with its in-process MySQL service): it opens here, before the
    // terrain, as the pin's module loader initialises the connectors before
    // the region loads. A grid region whose remote connector cannot name its
    // service does not start, the loader's catch not covering Initialise's
    // throw; a standalone region whose store cannot load starts with the
    // connector off, as C# logs and stays disabled. The opened client is held
    // on the config the agent dispatch carries, for the caps module Q643
    // ports.
    config.resolve_experience().await?;
    let terrain = load_terrain(&config).await?;
    // The stored region settings are read before the script walk: the
    // pin's `CreateScriptInstance` returns before starting an item when
    // `RegionSettings.DisableScripts` is on
    // (SceneObjectPartInventory.cs:494), so the walk needs the stored
    // answer. The load also overlays the handshake, which the walk does
    // not read.
    let region_settings = load_stored_settings(&mut config).await?;
    Ok((log_guard, terrain, region_settings))
}

/// The region's environment: the simulator geometry and grid, the
/// script walk's answer, the chat route, the backup worker, the
/// environment module and the control plane.
#[allow(clippy::needless_borrow)]
async fn stage_environment(
    config: &mut RegionConfig,
    terrain: &Option<Arc<TerrainFrame>>,
    region_settings: &Option<Arc<ferroan_scene::RegionSettings>>,
) -> Result<
    (
        bool,
        Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>>,
        Option<LiveBackup>,
        ferroan_scene::EnvironmentModule,
    ),
    RunError,
> {
    // Q460: the simulator geometry and the neighbour grid the two
    // environment functions read, installed before the script walk starts
    // an item — the pin's region holds its `RegionInfo` and its
    // `GridService` before `CreateScriptInstances` runs, and a script's
    // first `llRequestSimulatorData` reads both. The world location is the
    // config's location scaled by `Constants.RegionSize` — the composition
    // `handle()` applies (config.rs 757) and the registration's `locX` and
    // `locY` fields carry — and the version texts are the geometry's own
    // defaults ("Ferroan <workspace version>", Q435's answer 5). An install
    // failure warns, as the region info model's does: the functions then
    // answer the fresh-region state and the default neighbour reply.
    if let Some(frame) = &terrain {
        let geo = simulator_geo(&config);
        match frame.set_simulator_geo(geo) {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!(
                        "ferroan-region: the simulator geometry was not installed: {error}"
                    );
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: the simulator geometry was not installed: {error}");
            }
        }
        let grid = Arc::new(ferroan_region::grid::LaneSimulatorGrid::new(
            ferroan_region::grid::GridClient::new(&config),
            tokio::runtime::Handle::current(),
        ));
        match frame.set_simulator_grid(grid) {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!("ferroan-region: the simulator grid was not installed: {error}");
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: the simulator grid was not installed: {error}");
            }
        }
    }
    // `Scene.cs` 1105–1118 would install `MaptileStaticUUID` on
    // `RegionSettings.TerrainImageID` here when `GenerateMaptiles` is false.
    // `RegionConfig::from_configs` reads the two ini keys and refuses a region
    // that names one, because nothing serves the asset yet: the settings row's
    // map tile id is P5.58 (Q674)'s to write and the grid region record's
    // `regionMapTexture` is P5.55 (Q645)'s to fill from the stored
    // `TerrainImageID`. The refusal's own comment names both, and
    // `docs/found/Q672.md` records what the full install needs.
    // `Scene.CreateScriptInstances` at the pin: every loaded prim's LSL
    // item is fetched, compiled and started here, before the region
    // advertises itself. A fetch failure skips the item, as the pin's
    // StoreScriptError does. Until Phase 5 supplies parcel script rules,
    // the parcel allows the script. The started items' chat route stays
    // open while the region runs, for the says of their later drives, and
    // is closed on shutdown; on an early return its drop closes it.
    // The stored `DisableScripts` answer, read once: the region-start walk
    // gates on it, and so does the rez worker, whose rezzed object's scripts
    // the pin's `CreateScriptInstance` refuses under the same setting
    // (`SceneObjectPartInventory.cs` 494, Q450b).
    let scripts_disabled = region_settings
        .as_deref()
        .is_some_and(|settings| settings.disable_scripts);
    // The chat route is shared under a mutex from here: the rez worker (Q450b)
    // takes it for a rezzed object's `on_rez` says while the region runs.
    let mut start_chat: Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>> = None;
    if let Some(frame) = &terrain {
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .ok();
        let assets = http.and_then(|http| AssetClient::new(&config.asset_server_uri, http));
        let mut chat = ferroan_region::region_scripts::StartChat::new(frame);
        // The frame's `llWhisper` and `llShout` scene calls hand the chat
        // line they computed to this sink (Q364); it queues onto the route
        // the walk's delivery thread drains. Installed before the walk so
        // the first started item's first drive already has it; the delivery
        // thread itself still spawns lazily on the first item, so a region
        // that starts none spawns none.
        if let Err(error) = chat.install_chat_sink(frame).await {
            tracing::warn!(
                "ferroan-region: region start: scene chat sink not installed; whisper and shout are computed and dropped: {error}"
            );
        }
        let records = ferroan_region::region_scripts::start_loaded_scripts(
            frame,
            assets.as_ref(),
            scripts_disabled,
            &config.script_engines,
            &mut chat,
        )
        .await;
        ferroan_region::region_scripts::log_summary(&records);
        start_chat = Some(Arc::new(Mutex::new(chat)));
    }
    let object_backup = start_object_backup(terrain.as_ref(), &config).await;
    let environment_module = load_environment_module(&config).await?;
    config.resolve_control_plane().await?;
    Ok((
        scripts_disabled,
        start_chat,
        object_backup,
        environment_module,
    ))
}

/// The shutdown watch, the meters, the circuit and the HTTP
/// listeners, the remote-admin binds and the two startup
/// notifications.
#[allow(clippy::needless_borrow)]
async fn stage_listeners(
    config: &RegionConfig,
    terrain: &Option<Arc<TerrainFrame>>,
    start_chat: &Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>>,
) -> Result<
    (
        tokio::task::JoinHandle<std::io::Result<()>>,
        Arc<RegionMeters>,
        CircuitServer,
        TcpListener,
        Option<TcpListener>,
        Option<Arc<RemoteAdmin>>,
        Option<(
            TcpListener,
            axum::extract::connect_info::IntoMakeServiceWithConnectInfo<axum::Router, SocketAddr>,
        )>,
    ),
    RunError,
> {
    // Install handlers before registration. A termination received while the
    // bounded grid request is in flight is handled as soon as it completes,
    // so a successful registration is still followed by deregistration.
    let shutdown = tokio::spawn(shutdown_signal()?);
    // Bind both sockets before advertising the region. Early viewer datagrams
    // remain in the socket until Robust supplies the matching circuit.
    let meters = Arc::new(RegionMeters::new());
    ferroan_diag::set_context("ferroan-region", &config.name);
    ferroan_diag::set_configuration(&format!(
        "server=ferroan-region name={} id={} http_bind={} udp_bind={}",
        config.name, config.id, config.http_bind, config.udp_bind
    ));
    ferroan_diag::set_snapshot({
        let meters = Arc::clone(&meters);
        Arc::new(move || meters.diag_lines())
    });
    let circuit = CircuitServer::bind_at(config.udp_bind)
        .await?
        .with_handshake(config.handshake.clone())
        .with_timing(config.circuit_timing)?
        .with_throttle(config.circuit_throttle)
        .with_udp_counters(meters.udp());
    if let Some(path) = &config.udp_capture
        && let Err(error) = circuit.open_datagram_log(path)
    {
        tracing::warn!("ferroan-region: datagram capture did not open: {error}");
    }
    // The started items' later says (a script resumed after a sleep) go to
    // the circuits seated for chat when each say is delivered, so a viewer
    // who arrives while a script sleeps hears it (ChatModule.cs 451-456).
    if let Some(chat) = &start_chat {
        chat.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .set_audience(circuit.chat_audience_source());
    }
    let listener = TcpListener::bind(config.http_bind).await?;
    let metrics_listener = match config.monitoring.metrics_listen {
        Some(listen) => Some(TcpListener::bind(listen).await?),
        None => None,
    };
    // [RemoteAdmin] (P5.74, Q688). `enabled` false binds nothing, and section 5
    // item 4 of the Phase 5 region plan refuses to bind while the password is
    // empty or still the shipped word. A whitelist name that is not a method
    // stops startup on the binds this build makes, as the pin's does (TB242).
    // The refused branch below reads no table: where the pin would have died
    // on the name there — an empty or shipped password — Ferroan instead
    // starts the region without a listener, which is the divergence
    // docs/found/Q688.md records.
    let remote_admin_policy =
        RemoteAdmin::bind_policy(&config.remote_admin, config.http_bind.port());
    // The region the P5.75b bodies read (Q691). The pin's plugin reaches its
    // scene through `m_application.SceneManager`; a Ferroan region process
    // hosts one, so the identity and the frame behind it are attached here.
    let admin_region = || ferroan_region::remote_admin::AdminRegion {
        id: config.id,
        name: config.name.clone(),
        frame: terrain.clone(),
    };
    let remote_admin_shared = match &remote_admin_policy {
        // Port 0: the plugin gets the region's own HTTP server, so the dispatch
        // goes on that server's root and no socket of its own is bound.
        BindPolicy::Shared => Some(Arc::new(
            RemoteAdmin::new(&config.remote_admin)?.with_region(admin_region()),
        )),
        BindPolicy::Refused(refusal) => {
            tracing::error!(
                "ferroan-region: [RemoteAdmin] is enabled but {}; refusing to bind a remote-admin listener",
                refusal.reason()
            );
            None
        }
        BindPolicy::Off | BindPolicy::Listen { .. } => None,
    };
    let remote_admin_listener = match &remote_admin_policy {
        BindPolicy::Listen { address, port } => Some(
            dedicated_admin_mount(
                Arc::new(RemoteAdmin::new(&config.remote_admin)?.with_region(admin_region())),
                *address,
                *port,
                config.http_bind.ip(),
            )
            .await?,
        ),
        BindPolicy::Off | BindPolicy::Refused(_) | BindPolicy::Shared => None,
    };
    // PresenceDetector.AddRegion and ActivityDetector.AddRegion clear users
    // stranded by a previous process. Finish before exposing admission: stale
    // Robust registration may still address this listener. A refusal is
    // nonfatal, as in C#.
    notify_region_presence(&PresenceClient::new(&config.presence_server_uri), config.id).await;
    notify_startup(
        &GridUserClient::new(&config.grid_user_server_uri),
        config.id,
    )
    .await;
    Ok((
        shutdown,
        meters,
        circuit,
        listener,
        metrics_listener,
        remote_admin_shared,
        remote_admin_listener,
    ))
}

/// The cap registry: the fetch and bake caps, the parcel,
/// region-info, estate-access, inventory and experience caps, the
/// media cap and the registry that composes them.
#[allow(clippy::needless_borrow)]
async fn stage_caps(
    config: &RegionConfig,
    terrain: &Option<Arc<TerrainFrame>>,
) -> Result<
    (
        Arc<FetchCaps>,
        CapsRegistry,
        mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
        mpsc::Receiver<ferroan_region::region_info_write::RegionWriteJob>,
        Arc<OnceLock<StaffGate>>,
        Arc<OnceLock<ferroan_region::estate_access::EstateContext>>,
        Arc<ferroan_region::object_media::ObjectMedia>,
    ),
    RunError,
> {
    let fetch = Arc::new(FetchCaps::new(&config));
    let bakes = Arc::new(ferroan_region::viewer_bakes::BakeUploads::new());
    // LandManagementModule.EventManagerOnRegisterCaps registers
    // RemoteParcelRequest on every agent. It reads the region's parcel map off
    // the frame, so it holds the same frame the simulation does.
    let parcel_caps = Arc::new(ferroan_region::parcel_id::ParcelIdCaps::new(
        terrain.clone(),
        config.handle(),
        config.id,
    ));
    // The same handler registers ParcelPropertiesUpdate on every agent
    // (LandManagementModule.cs 2087-2091, Q660): the viewer's About Land
    // panel writes the parcel through it. The presence read, the land-list
    // lookup and the queued edit all go through the same frame.
    let parcel_props_caps =
        Arc::new(ferroan_region::parcel_properties::ParcelPropertiesCaps::new(terrain.clone()));
    // BunchOfCaps.RegisterRegionServiceHandlers registers DispatchRegionInfo
    // on every region's cap set (`BunchOfCaps.cs` 231-232). Its write runs on
    // the region's write worker, and the (260) setregioninfo method queues
    // onto the same worker through `dispatch_circuits`, so the queue and the
    // estate gate are made here and shared. The gate binds after the estate
    // store loads, below; the cap fails closed to 501 until it does, and the
    // listener does not serve until after that.
    let (region_info_jobs, region_info_inbox) =
        mpsc::channel(ferroan_region::region_info_write::WRITE_QUEUE);
    let region_info_gate: Arc<OnceLock<StaffGate>> = Arc::new(OnceLock::new());
    let region_info_caps = Arc::new(ferroan_region::region_info_write::RegionInfoWriteCaps::new(
        terrain.clone(),
        config.agent_capacity,
        region_info_jobs.clone(),
        Arc::clone(&region_info_gate),
    ));
    // EstateAccessCapModule.RegisterCaps (EstateAccess.cs 127-135) registers
    // the cap on every accepted agent of a region whose Initialise (54-68)
    // found Cap_EstateAccess enabled; the shipped defaults enable it
    // (RegionServerDefaults.ini 924), and caps_policy grants it there. Its
    // four lists come from the estate row startup loads below and its gate is
    // the region's staff gate; both bind into one context after that load,
    // and the cap fails closed to 401 until it does, as the listener does not
    // serve until after that.
    let estate_access_context: Arc<OnceLock<ferroan_region::estate_access::EstateContext>> =
        Arc::new(OnceLock::new());
    let estate_access_caps = Arc::new(ferroan_region::estate_access::EstateAccessCaps::new(
        terrain.clone(),
        Arc::clone(&estate_access_context),
    ));
    let inventory_caps = ferroan_region::viewer_bakes::compose(bakes.service(), fetch.service());
    // ExperienceModule's ten read caps (Q643). They read the experience
    // connector and the groups client, neither of which is the scene, and their
    // names are disjoint from every name above, so the compose order between
    // them does not matter; they sit before the media capability so the scene
    // reader stays last.
    let experience_caps = Arc::new(ferroan_region::experience_caps::ExperienceCaps::new(
        config.experience.clone(),
        config.groups.clone(),
    ));
    // The media capability reads the scene, so it is tried last: its two names
    // are disjoint from the inventory, asset and upload names above.
    let media = Arc::new(ferroan_region::object_media::ObjectMedia::new());
    let caps = CapsRegistry::with_grants(
        &config.server_uri,
        config.cap_grants.clone(),
        Some(ferroan_region::viewer_bakes::compose(
            ferroan_region::viewer_bakes::compose(
                ferroan_region::viewer_bakes::compose(
                    ferroan_region::viewer_bakes::compose(
                        ferroan_region::viewer_bakes::compose(
                            ferroan_region::viewer_bakes::compose(
                                parcel_props_caps.service(),
                                parcel_caps.service(),
                            ),
                            region_info_caps.service(),
                        ),
                        estate_access_caps.service(),
                    ),
                    inventory_caps,
                ),
                experience_caps.service(),
            ),
            media.service(),
        )),
    )?;
    fetch.bind_uploader_routes(caps.uploader_routes());
    bakes.bind_routes(caps.uploader_routes());
    fetch.bind_local_assets(Arc::clone(&bakes));
    // The region's local dynamic-texture assets (Q604), bound through the
    // helper the wiring's own test drives.
    wire_dynamic_assets(&fetch, &terrain);
    Ok((
        fetch,
        caps,
        region_info_jobs,
        region_info_inbox,
        region_info_gate,
        estate_access_context,
        media,
    ))
}

/// The simulation state and the region's workers: the admission
/// queue, the thirteen worker tasks and the frame senders.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::needless_borrow)]
async fn stage_workers(
    config: &RegionConfig,
    terrain: &Option<Arc<TerrainFrame>>,
    region_settings: &Option<Arc<ferroan_scene::RegionSettings>>,
    scripts_disabled: bool,
    start_chat: &Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>>,
    environment_module: ferroan_scene::EnvironmentModule,
    circuit: &CircuitServer,
    caps: &CapsRegistry,
    fetch: &Arc<FetchCaps>,
    media: &Arc<ferroan_region::object_media::ObjectMedia>,
    meters: &Arc<RegionMeters>,
    object_backup: &Option<LiveBackup>,
) -> Result<
    (
        SimulationState,
        mpsc::Receiver<AcceptedAgent>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
        Option<tokio::task::JoinHandle<()>>,
    ),
    RunError,
> {
    // A full child share must leave room for queued roots as well as running ones.
    let (accepted, agents) = ferroan_region::simulation::dispatch_queue();
    let mut simulation =
        SimulationState::with_meters(&config, caps.clone(), accepted, meters.clone());
    simulation.set_environment(environment_module);
    simulation.bind_circuit(circuit.clone());
    // Child HTTP runs on this task. The scene thread only try_sends a notice.
    // Abort the task on the way out: it holds the frame, and the frame holds
    // the notice sender, so the task would not otherwise see the channel close.
    let mut child_drive = None;
    let mut take_drive = None;
    let mut buy_drive = None;
    let mut appearance_save = None;
    let mut terrain_save = None;
    let mut notecard_store = None;
    let mut cross_drive = None;
    let mut rez_drive = None;
    let mut script_rez_drive = None;
    let mut give_drive = None;
    let mut remote_load_drive = None;
    let mut notecard_drive = None;
    let region_write_drive = None;
    if let Some(frame) = &terrain {
        media.bind_scene(Arc::clone(frame));
        simulation.keep_objects(frame.stored_groups());
        simulation.keep_scene(Arc::clone(frame));
        let (minimum, maximum) = config.region_view.limits();
        frame.set_view_limits(minimum, maximum);
        frame.set_reprioritize(
            config.reprioritization_interval_ms,
            config.root_reprioritization_distance,
        );
        match ferroan_region::simulation_client::SimulationClient::new() {
            Ok(client) => {
                let (tx, rx) = mpsc::channel(ferroan_scene::CHILD_NOTICE_QUEUE);
                frame.watch_children(tx);
                child_drive = Some(tokio::spawn(ferroan_region::child_drive::run(
                    rx,
                    simulation.clone(),
                    config.clone(),
                    Arc::clone(frame),
                    client,
                )));
            }
            Err(error) => {
                tracing::warn!("ferroan-region: child neighbours will not be posted: {error}");
            }
        }
        // The take copy worker (Q212). The frame holds the sender, so a missing
        // worker closes the channel and admitted jobs are dropped with their own
        // log line rather than pile up; only a full queue reports
        // `region.take-jobs`.
        match frame.take_inbox() {
            Some(inbox) => {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok();
                let inventory = http.as_ref().and_then(|http| {
                    InventoryClient::new(&config.inventory_server_uri, http.clone())
                });
                let assets = http.and_then(|http| AssetClient::new(&config.asset_server_uri, http));
                match (inventory, assets) {
                    (Some(inventory), Some(assets)) => {
                        let backup_tx = object_backup.as_ref().map(|backup| backup.tx.clone());
                        take_drive = Some(ferroan_region::take_drive::spawn(
                            inbox,
                            inventory,
                            assets,
                            backup_tx,
                            Arc::clone(frame),
                            config.propagate_permissions,
                        ));
                    }
                    _ => tracing::warn!(
                        "ferroan-region: take copies will not run; the inventory or asset service URI is missing"
                    ),
                }
            }
            None => {
                tracing::warn!("ferroan-region: the take queue was already taken");
            }
        }
        // The buy worker (Q711). The frame holds the sender, so a missing
        // worker closes the channel and admitted copy and contents jobs drop
        // with their own log line rather than pile up; only a full queue
        // reports `region.buy-jobs`. The bypass flag is the same resolution
        // the rez worker reads: the module's `m_bypassPermissions`
        // (`PermissionsModule.cs` 158), true while server-side object
        // permissions are off, and true with no module at all.
        match frame.buy_inbox() {
            Some(inbox) => {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok();
                let inventory = http.as_ref().and_then(|http| {
                    InventoryClient::new(&config.inventory_server_uri, http.clone())
                });
                let assets = http.and_then(|http| AssetClient::new(&config.asset_server_uri, http));
                match (inventory, assets) {
                    (Some(inventory), Some(assets)) => {
                        let bypass = config.staff_permissions != StaffPermissions::Enforce;
                        buy_drive = Some(ferroan_region::buy_drive::spawn(
                            inbox,
                            inventory,
                            assets,
                            Arc::clone(frame),
                            config.propagate_permissions,
                            bypass,
                            config.handle(),
                        ));
                    }
                    _ => tracing::warn!(
                        "ferroan-region: object buys will not run; the inventory or asset service URI is missing"
                    ),
                }
            }
            None => {
                tracing::warn!("ferroan-region: the buy queue was already taken");
            }
        }
        // The appearance save worker (Q52). The frame's appearance timer fills
        // the channel; an empty avatar service URI writes no row, as the login
        // `getavatar` is skipped then too. The receiver is taken either way: with
        // no worker it is dropped, which closes the queue, so the frame takes the
        // silent closed path instead of filling the channel and reporting a
        // full-queue refusal for a write nothing would perform.
        match frame.appearance_inbox() {
            Some(inbox) if !config.avatar_server_uri.is_empty() => {
                appearance_save = Some(ferroan_region::appearance_save::spawn(
                    inbox,
                    config.avatar_server_uri.clone(),
                ));
            }
            Some(_inbox) => {
                // No avatar service: dropping the receiver closes the queue.
            }
            None => {
                tracing::warn!("ferroan-region: the appearance save queue was already taken");
            }
        }
        // The terrain store worker (Q382). The frame's terrain tick hands a
        // tainted map over every `UpdateTerrainEveryNFrames` frames; a region
        // without an object store has no map and never fills the channel. The
        // receiver is taken either way: with no worker it is dropped, which
        // closes the queue, so the frame takes the abandoning closed path
        // instead of filling the channel and reporting a full-queue refusal
        // for a write nothing would perform.
        match (frame.terrain_inbox(), config.object_store.clone()) {
            (Some(inbox), Some(store)) => {
                terrain_save = Some(ferroan_region::terrain_save::spawn(inbox, store, config.id));
            }
            (Some(_inbox), None) => {
                // No object store: dropping the receiver closes the queue.
            }
            (None, _) => {
                tracing::warn!("ferroan-region: the terrain save queue was already taken");
            }
        }
        // The notecard asset store worker (Q537). The frame queues one asset
        // per admitted `osMakeNotecard`; a region without an asset service URI
        // stores none. The receiver is taken either way: with no worker it is
        // dropped, which closes the queue, so the frame takes the silent
        // closed path instead of filling the channel and reporting a
        // full-queue refusal for a store nothing would perform.
        match frame.notecard_asset_inbox() {
            Some(inbox) if !config.asset_server_uri.is_empty() => {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok();
                match http.and_then(|http| AssetClient::new(&config.asset_server_uri, http)) {
                    Some(assets) => {
                        notecard_store = Some(ferroan_region::notecard_store::spawn(inbox, assets));
                    }
                    None => tracing::warn!(
                        "ferroan-region: notecard assets will not be stored; the asset service request client could not be built"
                    ),
                }
            }
            Some(_inbox) => {
                // No asset service: dropping the receiver closes the queue.
            }
            None => {
                tracing::warn!("ferroan-region: the notecard asset queue was already taken");
            }
        }
        // The object crossing worker (Q77). A missing worker leaves the
        // channel closed, so a crossing keeps its object.
        match (
            frame.cross_inbox(),
            ferroan_region::simulation_client::SimulationClient::new(),
        ) {
            (Some(inbox), Ok(client)) => {
                cross_drive = Some(ferroan_region::object_cross::spawn(
                    inbox,
                    Arc::clone(frame),
                    ferroan_region::object_cross::CrossContext::new(&config, client),
                ));
            }
            (None, _) => tracing::warn!("ferroan-region: the crossing queue was already taken"),
            (_, Err(error)) => {
                tracing::warn!("ferroan-region: objects will not cross: {error}");
            }
        }
        // The rez worker (Q73). The frame holds the sender; the worker is the
        // queue's one receiver. A closed queue — no rez worker holds the
        // receiver, a missing inventory or asset URI, or an inbox already
        // taken — is not the bound: the request drops with its own log line
        // instead. Only a full queue reports `region.inventory-rez-jobs`
        // (docs/LIMITS.md).
        // `BypassPermissions` is the module's `m_bypassPermissions`
        // (`PermissionsModule.cs` 158): true while server-side object
        // permissions are off, and true with no module at all, where
        // `Scene.Permissions.BypassPermissions` finds no handler and answers
        // true (`Scene.Permissions.cs` 221–233).
        match frame.inventory_rez_inbox() {
            Some(inbox) => {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok();
                let inventory = http.as_ref().and_then(|http| {
                    InventoryClient::new(&config.inventory_server_uri, http.clone())
                });
                let assets = http.and_then(|http| AssetClient::new(&config.asset_server_uri, http));
                match (inventory, assets) {
                    (Some(inventory), Some(assets)) => {
                        let bypass = config.staff_permissions != StaffPermissions::Enforce;
                        // The script facts (Q450b): the region's engine
                        // layout, the stored `DisableScripts` answer read
                        // once above, and the chat route the region-start
                        // walk opened — shared under the mutex, so a rezzed
                        // object's `on_rez` says ride the same delivery
                        // thread. A region that reached this block has a
                        // frame, and a frame opened the route, so the clone
                        // is always `Some`; `None` would start the scripts
                        // with a sink that drops their notes.
                        rez_drive = Some(ferroan_region::rez_drive::spawn(
                            Arc::clone(frame),
                            inbox,
                            inventory,
                            assets,
                            fetch.library().clone(),
                            config.propagate_permissions,
                            bypass,
                            config.name.clone(),
                            config.script_engines.clone(),
                            scripts_disabled,
                            start_chat.clone(),
                        ));
                    }
                    _ => tracing::warn!(
                        "ferroan-region: inventory rezzes will not run; the inventory or asset service URI is missing"
                    ),
                }
            }
            None => {
                tracing::warn!("ferroan-region: the rez queue was already taken");
            }
        }
        // The script-rez worker (Q450d). An admitted `llRezObject` or
        // `llRezAtRoot` waits here for the object asset the frame thread cannot
        // read (D39); the frame holds the sender and the worker is the queue's
        // one receiver. A closed queue — no worker, or no asset URI — is not
        // the bound: the frame logs its own warning and answers the same
        // `Refusal::JobQueue` a full queue does (`frame.rs` 15406-15412); only
        // a full queue reports `region.script-rez-jobs` in docs/limits/.
        match frame.script_rez_inbox() {
            Some(inbox) => {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok();
                match http.and_then(|http| AssetClient::new(&config.asset_server_uri, http)) {
                    Some(assets) => {
                        script_rez_drive = Some(ferroan_region::script_rez_drive::spawn(
                            Arc::clone(frame),
                            inbox,
                            assets,
                        ));
                    }
                    None => tracing::warn!(
                        "ferroan-region: script rezzes will not run; the asset service URI is missing"
                    ),
                }
            }
            None => {
                tracing::warn!("ferroan-region: the script-rez queue was already taken");
            }
        }
        // The give worker (Q625). An admitted offer waits here for the
        // inventory service; the frame holds the sender and the worker is the
        // queue's one receiver. A closed queue — no give worker holds the
        // receiver, a missing inventory URI, or an inbox already taken — is not
        // the bound: the offer drops with its own log line instead, and nothing
        // is copied or sent. Only a full queue reports `region.give-jobs`
        // (docs/LIMITS.md).
        match frame.give_inbox() {
            Some(inbox) => {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok();
                let inventory = http.as_ref().and_then(|http| {
                    InventoryClient::new(&config.inventory_server_uri, http.clone())
                });
                match inventory {
                    Some(inventory) => {
                        let bypass = config.staff_permissions != StaffPermissions::Enforce;
                        give_drive = Some(ferroan_region::give_drive::spawn(
                            Arc::clone(frame),
                            inbox,
                            inventory,
                            config.propagate_permissions,
                            bypass,
                        ));
                    }
                    None => tracing::warn!(
                        "ferroan-region: inventory offers will not be given; the inventory service URI is missing"
                    ),
                }
            }
            None => {
                tracing::warn!("ferroan-region: the give queue was already taken");
            }
        }
        // The remote-load worker (Q452). An admitted start waits here for
        // the asset service; the frame holds the sender and the worker is
        // the queue's one receiver. A closed queue — no worker holds the
        // receiver, a missing asset URI, or an inbox already taken — is not
        // the bound: the start drops with its own log line instead, and the
        // copied item stays in the destination's task inventory. Only a full
        // queue reports `region.remote-load-jobs` (docs/LIMITS.md).
        match frame.remote_load_inbox() {
            Some(inbox) => {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok();
                match http.and_then(|http| AssetClient::new(&config.asset_server_uri, http)) {
                    Some(assets) => {
                        // The region's scripts-disabled setting, read once
                        // at the region's open as the region start reads it.
                        let scripts_disabled = region_settings
                            .as_deref()
                            .is_some_and(|settings| settings.disable_scripts);
                        remote_load_drive = Some(ferroan_region::remote_load_drive::spawn(
                            Arc::clone(frame),
                            inbox,
                            assets,
                            config.script_engines.clone(),
                            scripts_disabled,
                        ));
                    }
                    None => tracing::warn!(
                        "ferroan-region: remote loads will not start; the asset service URI is missing"
                    ),
                }
            }
            None => {
                tracing::warn!("ferroan-region: the remote-load queue was already taken");
            }
        }
        // The notecard fetch worker (Q375). The frame's notecard reads queue
        // their misses here, as the pin queues every miss on the thread pool
        // (`AnswerNotecardRead`, `LSLSystemAPI.cs` 415-439), and the worker
        // runs the asset GET the frame thread may not (D39). A missing asset
        // service URI leaves the queue without a worker: the inbox drops with
        // this block, the frame's queue closes, and every read answers the
        // fetch-failure shape with the frame's own log line — the row's one
        // refusal, and not `region.notecard-fetch-jobs`, which bounds the
        // queue only while a worker holds it open.
        match frame.notecard_inbox() {
            Some(inbox) => {
                let http = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(Duration::from_secs(30))
                    .build()
                    .ok();
                let assets = http.and_then(|http| AssetClient::new(&config.asset_server_uri, http));
                match assets {
                    Some(assets) => {
                        notecard_drive = Some(ferroan_region::notecard_drive::spawn(
                            Arc::clone(frame),
                            inbox,
                            assets,
                        ));
                    }
                    None => tracing::warn!(
                        "ferroan-region: notecard fetches will not run; the asset service URI is missing"
                    ),
                }
            }
            None => {
                tracing::warn!("ferroan-region: the notecard queue was already taken");
            }
        }
        let caps_out = caps.clone();
        let installed = frame.set_parcel_sender(Arc::new(move |agent, element| {
            if let Err(error) = caps_out.enqueue_raw_for(agent, element, "parcel-properties") {
                tracing::warn!(
                    "ferroan-region: parcel properties were not queued for {agent}: {error}"
                );
            }
        }));
        match installed {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!("ferroan-region: parcel sender was not installed: {error}");
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: parcel sender was not installed: {error}");
            }
        }
        // The sink a given copy's bulk-update element is queued through
        // (Q625): `EventQueueGetModule.SendBulkUpdateInventoryItem` writes the
        // element to the recipient's own queue, and this is that queue.
        let give_caps = caps.clone();
        let installed = frame.set_give_sender(Arc::new(move |agent, element| {
            if let Err(error) = give_caps.enqueue_raw_for(agent, element, "inventory-give") {
                tracing::warn!(
                    "ferroan-region: a given item's bulk update was not queued for {agent}: {error}"
                );
            }
        }));
        match installed {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!("ferroan-region: the give sender was not installed: {error}");
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: the give sender was not installed: {error}");
            }
        }
        // Q482c: the server-initiated teleport. One hub is the door between
        // the two sides: the frame checks the presence and queues the spec to
        // the agent's circuit seat (that sender), and the circuit seats each
        // served agent when its circuit code opens and sends what the queue
        // answers. Both halves install before logins are enabled, as the
        // parcel and give sinks do. The home read is the region's —
        // GridUser's `Home*` fields, then the grid's `GetRegionByUUID` for
        // the handle — the same two reads the pin's `TeleportHome` runs
        // (`EntityTransferModule.cs` 1722, 1742).
        let teleport_hub = ServerTeleportHub::new();
        circuit.install_server_teleport(
            teleport_hub.clone(),
            Arc::new(ferroan_region::grid::GridHomeSource::new(&config)),
        );
        let installed = frame.set_server_teleport_sender(Arc::new(move |agent, spec| {
            teleport_hub.deliver(agent, spec)
        }));
        match installed {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!(
                        "ferroan-region: the teleport sender was not installed: {error}"
                    );
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: the teleport sender was not installed: {error}");
            }
        }
    }
    Ok((
        simulation,
        agents,
        child_drive,
        take_drive,
        buy_drive,
        appearance_save,
        terrain_save,
        notecard_store,
        cross_drive,
        rez_drive,
        script_rez_drive,
        give_drive,
        remote_load_drive,
        notecard_drive,
        region_write_drive,
    ))
}

/// The estate rows and the frame's installs: the parcel
/// administrator, the region values, the region-info model, the
/// terrain row, the handshake builder, the write worker and the
/// water height.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::needless_borrow)]
async fn stage_estate(
    config: &RegionConfig,
    simulation: &mut SimulationState,
    terrain: &Option<Arc<TerrainFrame>>,
    region_settings: &Option<Arc<ferroan_scene::RegionSettings>>,
    caps: &CapsRegistry,
    region_info_gate: &Arc<OnceLock<StaffGate>>,
    estate_access_context: &Arc<OnceLock<ferroan_region::estate_access::EstateContext>>,
    region_info_inbox: mpsc::Receiver<ferroan_region::region_info_write::RegionWriteJob>,
    mut region_write_drive: Option<tokio::task::JoinHandle<()>>,
) -> Result<Option<tokio::task::JoinHandle<()>>, RunError> {
    let mut stored_estate = None;
    match (config.estate_store.as_deref(), config.estate_kind) {
        (Some(connection), Some(kind)) => {
            match ferroan_scene::open_estate_on(connection, kind, config.id).await {
                Ok(Some(access)) => {
                    stored_estate = Some(access.clone());
                    simulation.apply_estate(access);
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!("ferroan-region: estate tables were not read: {error}");
                }
            }
        }
        (Some(_), None) => {
            tracing::warn!(
                "ferroan-region: estate connection has no SQLite, MySQL or PostgreSQL provider"
            );
        }
        (None, _) => {}
    }
    // The DispatchRegionInfo cap's gate reads the estate identities the store
    // loaded above: bind the same snapshot the parcel administrator closure
    // and the circuit dispatch take. Until this runs the cap fails closed to
    // 501, and the listener does not serve until after it.
    let _ = region_info_gate.set(simulation.staff_gate());
    // The full estate row, which is the estate half of the region's live
    // model (Q616a). The access columns above are the narrower read the parcel
    // ban list and the staff gate use, and stay as they were; this one loads
    // the settings row and the lists the `RegionInfo` packet reads. A store
    // that cannot be read leaves the model on the C# fresh `EstateSettings`
    // defaults, so the region starts rather than refusing, and every arm below
    // says which of the three cases it is and that the defaults are what a
    // viewer is told. The log line is the only place that is visible: the
    // counter carries the bound, not the consequence.
    let mut stored_full_estate = None;
    if let (Some(connection), Some(kind)) = (config.estate_store.as_deref(), config.estate_kind) {
        match ferroan_scene::open_stored_estate_on(connection, kind, config.id).await {
            Ok(Some(row)) => stored_full_estate = Some(row),
            // No row for this region. A fresh grid has no estate and the pin
            // reads the same `EstateSettings` initialisers, so this is the
            // expected case and not a warning.
            Ok(None) => {}
            // A row a bound refused. `load_estate` already reported it through
            // ferroan-diag under its own limit id at the check that refused it
            // (`estate.list-rows` or `estate.text-bytes`, both in LIMITS.md),
            // so this line does not report the same bound twice; it names the
            // bound and the fallback, which is the half the counter does not
            // carry. The behaviour is unchanged: the region starts.
            Err(ferroan_scene::EstateError::Limit(id)) => {
                tracing::warn!(
                    "ferroan-region: the estate row was refused by the {id} bound; the region \
                     keeps the C# fresh EstateSettings defaults, EstateID 0 and AllowVoice, \
                     AllowLandmark and AllowSetHome on"
                );
            }
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: the estate row was not read: {error}; the region keeps the \
                     C# fresh EstateSettings defaults, EstateID 0 and AllowVoice, AllowLandmark \
                     and AllowSetHome on"
                );
            }
        }
    }
    // The EstateAccess cap's context (Q718): the staff gate and the estate
    // lists snapshot from the row loaded above — a store that gave nothing
    // snapshots to the fresh EstateSettings shape, the empty lists the pin's
    // cap answers on a region without an estate row. Binding happens after
    // the estate load and before the listener serves, as the gate above is.
    let _ = estate_access_context.set(ferroan_region::estate_access::EstateContext {
        gate: simulation.staff_gate(),
        lists: ferroan_region::estate_access::EstateLists::from_stored(stored_full_estate.as_ref()),
    });
    if let Some(frame) = &terrain {
        if let Some(map) = frame.parcels() {
            if let Some(access) = stored_estate.as_ref() {
                map.set_estate(access.owner, access.managers.clone(), access.tax_free);
            }
            let staff = simulation.staff_gate();
            map.set_administrator(Arc::new(move |agent| staff.is_administrator(agent)));
        }
        install_region_values(
            frame,
            &config,
            region_settings.as_deref(),
            stored_estate.as_ref(),
        )
        .await;
        // The live estate and region-settings model the `RegionInfo` packet
        // reads (Q616a). The mapping itself lives in `region_info_model_for`,
        // which a test drives with two capacities that differ.
        let model = region_info_model_for(
            &config,
            region_settings.as_deref(),
            stored_full_estate.as_ref(),
        );
        match frame.set_region_info_model(model) {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!(
                        "ferroan-region: the region info model was not installed: {error}"
                    );
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: the region info model was not installed: {error}");
            }
        }
        // The live terrain half of `Scene.RegionInfo.RegionSettings` and the
        // packet a terrain write resends (Q621). Both go on before the worker
        // below can take a job, so the first write already has a model, a
        // store and a builder. `region_settings` is the row
        // `apply_stored_settings` gave `HandshakeConfig` above and
        // `region_info_model_for` gave the model: the same four texture ids on
        // both sets and the same eight elevations. A region with no row starts
        // from the fresh `RegionSettings` the pin's initialisers give, which
        // is [`ferroan_scene::TerrainSettings::default`].
        let stored_terrain = region_settings
            .as_deref()
            .map(ferroan_scene::TerrainSettings::from_stored)
            .unwrap_or_default();
        match frame.set_terrain_settings(stored_terrain) {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!(
                        "ferroan-region: the terrain settings were not installed: {error}"
                    );
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: the terrain settings were not installed: {error}");
            }
        }
        let handshake_config = config.handshake.clone();
        let handshake_caps = caps.clone();
        match frame.set_handshake_builder(Arc::new(move |agent, terrain| {
            terrain_handshake_for(&handshake_config, &handshake_caps, agent, terrain)
        })) {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!(
                        "ferroan-region: the region handshake builder was not installed: {error}"
                    );
                }
            }
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: the region handshake builder was not installed: {error}"
                );
            }
        }
        // The region's write worker (Q616, Q621): the DispatchRegionInfo cap,
        // the (260) setregioninfo method and the two (260) terrain methods
        // queue here, and the worker owns the model move, the stored row and
        // the fan-out, in the pin's order. It starts after the model and the
        // terrain state are installed and the listener does not serve until
        // after this block, so no job can precede either.
        region_write_drive = Some(ferroan_region::region_info_write::spawn_write_worker(
            Arc::clone(frame),
            region_info_inbox,
            config.object_store.clone(),
            config.id,
        ));
        if let Some(settings) = region_settings.as_deref() {
            let narrow = settings.water_height as f32;
            let height = if narrow.is_finite() { narrow } else { 0.0 };
            match frame.set_water_height(height) {
                Ok(pending) => {
                    if let Err(error) = pending.wait().await {
                        tracing::warn!("ferroan-region: water height was not installed: {error}");
                    }
                }
                Err(error) => {
                    tracing::warn!("ferroan-region: water height was not installed: {error}");
                }
            }
        }
    }
    Ok(region_write_drive)
}

/// The status and console mounts, the currency attach and the
/// three HTTP servers' tasks.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::needless_borrow)]
async fn stage_http(
    config: &RegionConfig,
    terrain: &Option<Arc<TerrainFrame>>,
    log_guard: &ferroan_log::Guard,
    meters: &Arc<RegionMeters>,
    simulation: &SimulationState,
    caps: &CapsRegistry,
    region_info_jobs: &mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    remote_admin_shared: &Option<Arc<RemoteAdmin>>,
    listener: TcpListener,
    metrics_listener: Option<TcpListener>,
    remote_admin_listener: Option<(
        TcpListener,
        axum::extract::connect_info::IntoMakeServiceWithConnectInfo<axum::Router, SocketAddr>,
    )>,
) -> Result<
    (
        tokio::task::JoinHandle<std::io::Result<()>>,
        oneshot::Sender<()>,
        Option<tokio::task::JoinHandle<std::io::Result<()>>>,
        Option<oneshot::Sender<()>>,
        Option<tokio::task::JoinHandle<std::io::Result<()>>>,
        Option<oneshot::Sender<()>>,
    ),
    RunError,
> {
    let status = StatusState::new(
        config.id,
        config.name.clone(),
        &config.monitoring,
        meters.clone(),
        terrain.clone(),
    );
    let mut app = simulation
        .clone()
        .router()
        .merge(caps.router())
        .merge(region_router(status));
    // `MonitorModule.AddRegion` registers `monitor report` on the scene
    // (`MonitorModule.cs` 91–94 at Pin10 `7dbaf74dd6`); the remote console is
    // this server's console, so the command goes there. The pin registers it
    // unconditionally, so a region that loaded no scene keeps the command and
    // prints the zeros the monitor page falls back to.
    ferroan_region::status::register_monitor_report(&log_guard, &config.name, terrain.as_ref());
    // Q482c: the server-initiated teleport's console surface. The pin has no
    // teleport console command; this is the region's operational trigger over
    // the frame's internal call, and the live harness's `script-teleport`
    // scenario drives it for the Ferroan side. It registers beside the
    // monitor's, unconditionally, with the scene the region loaded.
    ferroan_region::teleport_console::register_teleport_commands(&log_guard, terrain.as_ref());
    // Q727: the estate console's five commands, which
    // `EstateManagementCommands.Initialise` (`EstateManagementCommands.cs`
    // 51-84 at Pin10 `7dbaf74dd6`) registers on the scene the estate module was
    // added to. A region that loaded no scene has no estate module and so
    // registers none of them, which is what leaves the words answering
    // `Invalid command`. The writes join the queue the four packet paths use, so
    // no two of them interleave a read-modify-write of the one
    // `Scene.RegionInfo.RegionSettings`.
    if let Some(frame) = terrain.as_ref() {
        let console = ferroan_region::estate_console::EstateConsole::new(
            region_info_jobs.clone(),
            Arc::clone(frame),
            // The pin reads the estate owner's name through the scene's
            // `IUserManagement` (`EstateManagementModule.cs` 52 and 120), and
            // Ferroan ports no user-management module, so the seam is installed
            // empty and `estate show` answers the text
            // `UserManagementModule.GetUserName` gives for an id it holds no
            // user for (`UserManagementModule.cs` 403). [docs/found/Q727.md]
            // records that as the row's open question.
            None,
        );
        ferroan_region::estate_console::register_estate_console_commands(&log_guard, console);
    }
    // `SampleMoneyModule.AddRegion` (130–171) puts `/currency.php` and
    // `/landtool.php` on the default server inside its `if (m_enabled)` guard,
    // so a region whose `[Economy]` section names another module serves neither
    // path and a request to one is not a currency reply, and `RegionLoaded`
    // (177–190) publishes `currency-base-uri`. Both are the one call, which a
    // test drives (Q709).
    app = ferroan_region::currency::attach(app, &config, &simulation);
    if let Some(console) = log_guard.console_router() {
        app = app.merge(console);
    }
    let service = shared_http_service(app, remote_admin_shared.clone(), meters.clone());
    let (stop_http, stopped) = oneshot::channel();
    let http = tokio::spawn(async move {
        axum::serve(ferroan_http::accepted_nodelay(listener), service)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
    });
    let (stop_metrics, metrics_task) = if let Some(listener) = metrics_listener {
        let metrics = metrics_router(meters.clone());
        let (stop_metrics, stopped_metrics) = oneshot::channel();
        let task = tokio::spawn(async move {
            axum::serve(ferroan_http::accepted_nodelay(listener), metrics)
                .with_graceful_shutdown(async {
                    let _ = stopped_metrics.await;
                })
                .await
        });
        (Some(stop_metrics), Some(task))
    } else {
        (None, None)
    };
    let (stop_remote_admin, remote_admin_task) =
        if let Some((listener, service)) = remote_admin_listener {
            let (stop_remote_admin, stopped_remote_admin) = oneshot::channel();
            let task = tokio::spawn(async move {
                axum::serve(ferroan_http::accepted_nodelay(listener), service)
                    .with_graceful_shutdown(async {
                        let _ = stopped_remote_admin.await;
                    })
                    .await
            });
            (Some(stop_remote_admin), Some(task))
        } else {
            (None, None)
        };
    Ok((
        http,
        stop_http,
        metrics_task,
        stop_metrics,
        remote_admin_task,
        stop_remote_admin,
    ))
}

/// The grid registration and, when it fails, the whole shutdown's
/// abort cascade; the logins-enabled line when it holds.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::needless_borrow)]
async fn stage_register(
    config: &RegionConfig,
    mut simulation: &mut SimulationState,
    mut object_backup: &mut Option<LiveBackup>,
    child_drive: &mut Option<tokio::task::JoinHandle<()>>,
    take_drive: &mut Option<tokio::task::JoinHandle<()>>,
    buy_drive: &mut Option<tokio::task::JoinHandle<()>>,
    appearance_save: &mut Option<tokio::task::JoinHandle<()>>,
    terrain_save: &mut Option<tokio::task::JoinHandle<()>>,
    notecard_store: &mut Option<tokio::task::JoinHandle<()>>,
    cross_drive: &mut Option<tokio::task::JoinHandle<()>>,
    rez_drive: &mut Option<tokio::task::JoinHandle<()>>,
    script_rez_drive: &mut Option<tokio::task::JoinHandle<()>>,
    region_write_drive: &mut Option<tokio::task::JoinHandle<()>>,
    give_drive: &mut Option<tokio::task::JoinHandle<()>>,
    remote_load_drive: &mut Option<tokio::task::JoinHandle<()>>,
    notecard_drive: &mut Option<tokio::task::JoinHandle<()>>,
    http: &mut tokio::task::JoinHandle<std::io::Result<()>>,
    stop_http: oneshot::Sender<()>,
    metrics_task: &mut Option<tokio::task::JoinHandle<std::io::Result<()>>>,
    stop_metrics: Option<oneshot::Sender<()>>,
    remote_admin_task: &mut Option<tokio::task::JoinHandle<std::io::Result<()>>>,
    stop_remote_admin: Option<oneshot::Sender<()>>,
    terrain: Option<Arc<TerrainFrame>>,
    meters: &Arc<RegionMeters>,
) -> Result<
    (
        GridClient,
        Option<Arc<TerrainFrame>>,
        oneshot::Sender<()>,
        Option<oneshot::Sender<()>>,
        Option<oneshot::Sender<()>>,
    ),
    RunError,
> {
    let grid = GridClient::new(&config);
    if let Err(error) = grid.register(&config).await {
        if let Some(task) = child_drive.as_mut() {
            task.abort();
            let _ = task.await;
            simulation.abort_every_admission().await;
            ferroan_region::child_drive::close_staged_after_stop(&simulation).await;
        }
        if let Some(task) = take_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = buy_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = appearance_save.as_mut() {
            task.abort();
            let _ = task.await;
        }
        // The terrain store worker goes with it. The pin has no shutdown
        // terrain save — the tick is the only writer — so a region that
        // stops between ticks loses the change there too.
        if let Some(task) = terrain_save.as_mut() {
            task.abort();
            let _ = task.await;
        }
        // The notecard asset store worker too: a store in flight is abandoned
        // the same way, and the queued assets' items stay landed pointing at
        // assets the service never took — the pin's own ignored store
        // failure's outcome.
        if let Some(task) = notecard_store.as_mut() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = cross_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = rez_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = script_rez_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        // A region-info write in flight dies here with its worker: the cap's
        // answer channel drops and the request answers 500.
        if let Some(task) = region_write_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        if let Some(task) = give_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        // A remote-load start in flight dies here with its worker, as the
        // rez worker's does: the copied item stays in the destination's
        // task inventory.
        if let Some(task) = remote_load_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        // The notecard fetch worker goes with it (Q375): a fetch in flight is
        // abandoned the way the buy worker's is.
        if let Some(task) = notecard_drive.as_mut() {
            task.abort();
            let _ = task.await;
        }
        let _ = stop_http.send(());
        http.abort();
        let _ = http.await;
        if let Some(stop) = stop_metrics {
            let _ = stop.send(());
        }
        if let Some(task) = metrics_task.as_mut() {
            task.abort();
            let _ = task.await;
        }
        if let Some(stop) = stop_remote_admin {
            let _ = stop.send(());
        }
        if let Some(task) = remote_admin_task.as_mut() {
            task.abort();
            let _ = task.await;
        }
        if let Err(backup) =
            finish_object_backup(terrain, &mut object_backup, &mut simulation).await
        {
            tracing::error!("ferroan-region: shutdown backup failed: {backup}");
        }
        return Err(error.into());
    }
    meters.set_registered(true);
    let region_name = &config.name;
    tracing::info!("INITIALIZATION COMPLETE FOR {region_name} - LOGINS ENABLED");
    Ok((grid, terrain, stop_http, stop_metrics, stop_remote_admin))
}

/// The circuit dispatch's spawn, the wait for the first of the
/// shutdown signal, the HTTP server or the dispatcher to end, and
/// the logout drain.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::needless_borrow)]
async fn stage_circuits(
    config: &RegionConfig,
    circuit: CircuitServer,
    terrain: Option<Arc<TerrainFrame>>,
    agents: mpsc::Receiver<AcceptedAgent>,
    simulation: &mut SimulationState,
    caps: &CapsRegistry,
    region_info_jobs: &mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    mut shutdown: &mut tokio::task::JoinHandle<std::io::Result<()>>,
    mut http: &mut tokio::task::JoinHandle<std::io::Result<()>>,
) -> Result<(Result<(), RunError>, Option<Arc<TerrainFrame>>), RunError> {
    let (stop_circuits, stopped_circuits) = watch::channel(false);
    let hop = HopEnv::from_region(&config, caps.clone(), HopPresence::live(simulation.clone()));
    let terrain_hold = terrain.clone();
    let mut circuits = tokio::spawn(dispatch_circuits(
        circuit,
        config.clone(),
        terrain,
        agents,
        stopped_circuits,
        StartGate::new(),
        hop,
        simulation.staff_gate(),
        region_info_jobs.clone(),
        caps.clone(),
    ));
    let mut circuits_consumed = false;
    let mut outcome: Result<(), RunError> = tokio::select! {
        signal = &mut shutdown => signal.map_err(RunError::Task).and_then(|result| result.map_err(RunError::Io)),
        result = &mut http => match result {
            Ok(result) => result.map_err(RunError::Io),
            Err(error) => Err(RunError::Task(error)),
        },
        result = &mut circuits => {
            circuits_consumed = true;
            match result {
                Ok(Ok(())) => Err(RunError::DispatcherStopped),
                Ok(Err(error)) => Err(RunError::Grid(error)),
                Err(error) => Err(RunError::Task(error)),
            }
        },
    };
    shutdown.abort();
    simulation.stop_accepting();
    let _ = stop_circuits.send(true);
    if !circuits_consumed {
        // Allow time for in-flight detector writes, replacement cleanup and a final
        // admission. Each agent drains independently within the shutdown deadline.
        let drained = tokio::time::timeout(Duration::from_secs(275), &mut circuits).await;
        let error = match drained {
            Ok(Ok(Ok(()))) => None,
            Ok(Ok(Err(error))) => Some(RunError::Grid(error)),
            Ok(Err(error)) => Some(RunError::Task(error)),
            Err(_) => {
                circuits.abort();
                let _ = circuits.await;
                Some(RunError::LogoutDrainTimeout)
            }
        };
        if let Some(error) = error {
            tracing::error!("ferroan-region: logout cleanup failed: {error}");
            outcome = Err(error);
        }
    }
    Ok((outcome, terrain_hold))
}

/// The shutdown: the workers' abort cascade, the deregistration,
/// the three servers' joins, the chat route's close and the final
/// backup, reported through `finish_region`.
#[allow(clippy::too_many_arguments)]
#[allow(clippy::needless_borrow)]
async fn stage_shutdown(
    config: &RegionConfig,
    meters: &Arc<RegionMeters>,
    grid: GridClient,
    mut simulation: &mut SimulationState,
    mut object_backup: &mut Option<LiveBackup>,
    child_drive: &mut Option<tokio::task::JoinHandle<()>>,
    take_drive: &mut Option<tokio::task::JoinHandle<()>>,
    buy_drive: &mut Option<tokio::task::JoinHandle<()>>,
    appearance_save: &mut Option<tokio::task::JoinHandle<()>>,
    terrain_save: &mut Option<tokio::task::JoinHandle<()>>,
    notecard_store: &mut Option<tokio::task::JoinHandle<()>>,
    cross_drive: &mut Option<tokio::task::JoinHandle<()>>,
    rez_drive: &mut Option<tokio::task::JoinHandle<()>>,
    script_rez_drive: &mut Option<tokio::task::JoinHandle<()>>,
    region_write_drive: &mut Option<tokio::task::JoinHandle<()>>,
    remote_load_drive: &mut Option<tokio::task::JoinHandle<()>>,
    notecard_drive: &mut Option<tokio::task::JoinHandle<()>>,
    start_chat: &mut Option<Arc<Mutex<ferroan_region::region_scripts::StartChat>>>,
    mut http: &mut tokio::task::JoinHandle<std::io::Result<()>>,
    stop_http: oneshot::Sender<()>,
    metrics_task: &mut Option<tokio::task::JoinHandle<std::io::Result<()>>>,
    stop_metrics: Option<oneshot::Sender<()>>,
    remote_admin_task: &mut Option<tokio::task::JoinHandle<std::io::Result<()>>>,
    stop_remote_admin: Option<oneshot::Sender<()>>,
    outcome: Result<(), RunError>,
    terrain_hold: Option<Arc<TerrainFrame>>,
) -> Result<(), RunError> {
    if let Some(task) = child_drive.as_mut() {
        task.abort();
        let _ = task.await;
        // Spawned admissions outlive the drive task. Abort them so a guard
        // that logout already won stages its close, then take every close.
        simulation.abort_every_admission().await;
        ferroan_region::child_drive::close_staged_after_stop(&simulation).await;
    }
    // The copy worker goes with it: a copy in flight is abandoned the way the
    // pin's worker thread dies with the process. The buy worker too, and the
    // rez worker.
    if let Some(task) = take_drive.as_mut() {
        task.abort();
        let _ = task.await;
    }
    if let Some(task) = buy_drive.as_mut() {
        task.abort();
        let _ = task.await;
    }
    // The appearance save worker goes with it: a row write in flight is
    // abandoned the same way. The terrain store worker too, and the pin has
    // no shutdown terrain save at all — the tick is the only writer, so a
    // region that stops between ticks loses the change there as well.
    if let Some(task) = appearance_save.as_mut() {
        task.abort();
        let _ = task.await;
    }
    if let Some(task) = terrain_save.as_mut() {
        task.abort();
        let _ = task.await;
    }
    // The notecard asset store worker goes with it, and the queued assets'
    // items stay landed pointing at assets the service never took — the
    // pin's ignored store failure's own outcome.
    if let Some(task) = notecard_store.as_mut() {
        task.abort();
        let _ = task.await;
    }
    // A crossing still being posted dies here with its worker: the task is
    // cancelled before it answers, so the frame never hears and the object
    // stays, as the pin's crossing thread dies with the process.
    if let Some(task) = cross_drive.as_mut() {
        task.abort();
        let _ = task.await;
    }
    if let Some(task) = rez_drive.as_mut() {
        task.abort();
        let _ = task.await;
    }
    // A script rez in flight dies here with its worker: the object asset read
    // is abandoned and the caller's answer channel drops, as the pin's own rez
    // thread does with the process.
    if let Some(task) = script_rez_drive.as_mut() {
        task.abort();
        let _ = task.await;
    }
    // The region-info write worker goes with it: a write in flight — model,
    // row or fan-out — is abandoned the way the appearance save worker's row
    // write is, and the queued jobs' answer channels drop.
    if let Some(task) = region_write_drive.as_mut() {
        task.abort();
        let _ = task.await;
    }
    // The remote-load worker goes with it: a start in flight is abandoned
    // the way the rez worker's is, and the copied item stays.
    if let Some(task) = remote_load_drive.as_mut() {
        task.abort();
        let _ = task.await;
    }
    // The notecard fetch worker goes with it (Q375): a fetch in flight is
    // abandoned the way the buy worker's is, and the reads it owed are left
    // without their events as the pin leaves them.
    if let Some(task) = notecard_drive.as_mut() {
        task.abort();
        let _ = task.await;
    }
    // PresenceDetector.RemoveRegion. A failure is logged and shutdown continues.
    notify_region_presence(&PresenceClient::new(&config.presence_server_uri), config.id).await;
    meters.set_registered(false);
    let deregistered = grid.deregister(config.id).await;
    if let Some(stop) = stop_metrics {
        let _ = stop.send(());
    }
    if let Some(task) = metrics_task.as_mut()
        && !task.is_finished()
        && tokio::time::timeout(Duration::from_secs(5), &mut *task)
            .await
            .is_err()
    {
        task.abort();
        let _ = task.await;
    }
    if let Some(stop) = stop_remote_admin {
        let _ = stop.send(());
    }
    if let Some(task) = remote_admin_task.as_mut()
        && !task.is_finished()
        && tokio::time::timeout(Duration::from_secs(5), &mut *task)
            .await
            .is_err()
    {
        task.abort();
        let _ = task.await;
    }
    let _ = stop_http.send(());
    if !http.is_finished()
        && tokio::time::timeout(Duration::from_secs(5), &mut http)
            .await
            .is_err()
    {
        http.abort();
        let _ = http.await;
    }
    if let Err(error) = &deregistered {
        tracing::error!("ferroan-region: deregistration failed: {error}");
    } else {
        tracing::info!("ferroan-region: deregistered");
    }
    // No viewer is left to hear the started items' later says, nor a rezzed
    // object's `on_rez` says (Q450b). The route is joined here, after the
    // rez worker's abort above: no sink is built against a closed route.
    if let Some(chat) = start_chat.take() {
        chat.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .close();
    }
    let saved = finish_object_backup(terrain_hold, &mut object_backup, &mut simulation).await;
    finish_region(outcome, deregistered, saved)
}

// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Root-arrival and logout behavior ported from
//   Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/GridUser/ActivityDetector.cs
//   Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/Presence/PresenceDetector.cs
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs (Lookat)
//   Source/OpenSim.Region.Framework/Scenes/Scene.LoginArrivals.cs
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs (ping and outgoing workers)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs (async movement dispatch)
//   Source/OpenSim.Region.CoreModules/Framework/EntityTransfer/EntityTransferModule.cs
//     (TeleportAgentWithinRegion)
//   KanikaBreed/OpenSim-Tranquillity @ 40432e0f83d3802434f898a4e28687bd977d5cf5
// QR9 reference: Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs
// (HandleUseCircuitCode) and Source/OpenSim.Region.Framework/Scenes/{SceneBase,ScenePresence}.cs
// (AllocateLocalId and avatar creation) at c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// Ferroan changes: async lifecycle, generation-safe cleanup and process orchestration.
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Register a single region with C# Robust and accept its local login messages.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use std::collections::{BTreeSet, HashMap};
use std::env;
use std::future::Future;
use std::net::{IpAddr, SocketAddr};
use std::process::ExitCode;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferroan_client::{
    AddedPrim, AppearanceUpdate, CapsRegistry, CircuitServer, CircuitStop, ExtraPhysicsUpdate,
    FlagUpdate, HandshakeConfig, LandLayer, NameSource, ObjectEdit, PermissionUpdate,
    RegionTerrainMessage, SceneAgentData, SceneAnswer, SceneCall, SceneRefused, SceneReply,
    ServerTeleportHub, ShapeUpdate, TerrainHeightsMessage, TerrainTextureMessage, UserName,
};
use ferroan_config::{Config, RegionLoad};
use ferroan_region::config::{RegionConfig, RegionConfigError, StaffPermissions};
use ferroan_region::fetch_caps::FetchCaps;
use ferroan_region::grid::{GridClient, GridError, GridUserClient, PresenceClient};
use ferroan_region::groups::GroupsClient;
use ferroan_region::inventory::InventoryClient;
use ferroan_region::remote_admin::{BindPolicy, RemoteAdmin};
use ferroan_region::remote_asset::AssetClient;
use ferroan_region::settings::region_info_model_for;
use ferroan_region::simulation::{
    AcceptedAgent, DISPATCH_CAPACITY, SimulationState, release_callback,
};
use ferroan_region::source_hop::{HopEnv, HopLogin, HopPresence};
use ferroan_region::staff::StaffGate;
use ferroan_region::status::{
    RegionMeters, StatusState, metrics_router, region_router, with_request_counts,
};
use ferroan_scene::TerrainFrame;
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinSet;
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
enum RunError {
    #[error("{0}")]
    Arguments(&'static str),
    #[error(transparent)]
    Config(#[from] RegionConfigError),
    /// `[RemoteAdmin] enabled_methods` names a method the plugin does not
    /// register (TB242). The pin throws `KeyNotFoundException` out of
    /// `Initialise`, because its catch is `NullReferenceException` only, so
    /// startup stops here too.
    #[error(transparent)]
    RemoteAdmin(#[from] ferroan_region::remote_admin::UnknownMethod),
    #[error(transparent)]
    Log(#[from] ferroan_log::LogError),
    #[error(transparent)]
    Grid(#[from] GridError),
    #[error(transparent)]
    Caps(#[from] ferroan_client::CapsError),
    #[error(transparent)]
    Circuit(#[from] ferroan_client::CircuitError),
    #[error("region I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("region task: {0}")]
    Task(#[from] tokio::task::JoinError),
    #[error("the circuit dispatcher stopped")]
    DispatcherStopped,
    #[error("timed out draining region logout notifications")]
    LogoutDrainTimeout,
    #[error("terrain: {0}")]
    Terrain(String),
    #[error("objects: {0}")]
    Objects(String),
    #[error("parcels: {0}")]
    Parcels(#[from] ferroan_scene::parcels::ParcelError),
    #[error("region settings: {0}")]
    Settings(String),
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ferroan-region: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), RunError> {
    let Some(load) = arguments()? else {
        return Ok(());
    };
    let config = RegionConfig::load(&load)?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(serve(config))
}

fn arguments() -> Result<Option<RegionLoad>, RunError> {
    let mut argv = Config::default();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => {
                println!(
                    "usage: ferroan-region [--inimaster FILE] [--inifile FILE] [--inidirectory DIR] [--background]"
                );
                return Ok(None);
            }
            "--inimaster" | "--inifile" | "--inidirectory" => {
                let value = args
                    .next()
                    .ok_or(RunError::Arguments("configuration option needs a value"))?;
                argv.set("Startup", &arg[2..], &value);
            }
            "--background" => {}
            _ => {
                return Err(RunError::Arguments(
                    "unsupported command-line argument; use --help",
                ));
            }
        }
    }
    Ok(Some(RegionLoad {
        config_dir: env::current_dir()?,
        argv,
        environment: env::vars().collect(),
    }))
}

/// `SendLandProperties` region values. The handshake word is the one stored
/// settings already applied, including `RestrictPushing`. A missing settings
/// row sends bonus 1. A missing estate leaves tax-free and the environment
/// override clear.
fn parcel_region(
    config: &RegionConfig,
    settings: Option<&ferroan_scene::RegionSettings>,
    estate: Option<&ferroan_scene::EstateAccess>,
) -> ferroan_scene::parcels::ParcelRegion {
    let object_bonus = settings.map(|row| row.object_bonus).unwrap_or(1.0);
    ferroan_scene::parcels::ParcelRegion::from_handshake(
        config.handshake.region_flags,
        object_bonus,
        config.object_capacity,
        estate.is_some_and(|access| access.tax_free),
        estate.is_some_and(|access| access.allow_environment_override),
    )
}

/// The region id the outgoing instant message carries: the stored row's when
/// there is one, the config's own otherwise. Every Pin10 store sets
/// `RegionUUID = regionUUID` on the default it returns for a missing row —
/// `SQLiteSimulationData.cs` 489-497, `MySQLSimulationData.cs` 864-865,
/// `NullSimulationData.cs` 105-109 — and `Scene.cs` 895 loads it with
/// `RegionInfo.RegionID`, so the pin's `GridInstantMessage` (96-99) always
/// carries the region's own uuid; a row is looked up by that id, so
/// `row.region_id` equals `config.id` when a row exists.
fn im_region_id_of(
    settings: Option<&ferroan_scene::RegionSettings>,
    config: &RegionConfig,
) -> Uuid {
    settings.map(|row| row.region_id).unwrap_or(config.id)
}

/// The region values the frame's parcel elements, `SimStats` report and
/// region-identity script calls read: the parcel element's D108 flags and
/// `RegionInfo.ObjectCapacity`, the `EstateManagementModule.GetRegionFlags`
/// word the report writes at offset 18 (`SimStatsReporter.cs` 185, 260–266
/// and 405–409), `RegionLocX` and `RegionLocY`, and `RegionInfo.ExternalHostName`
/// for `llGetSimulatorHostname` (Q459).
async fn install_region_values(
    frame: &TerrainFrame,
    config: &RegionConfig,
    settings: Option<&ferroan_scene::RegionSettings>,
    estate: Option<&ferroan_scene::EstateAccess>,
) {
    let installed = parcel_region(config, settings, estate);
    match frame.set_parcel_region(installed) {
        Ok(pending) => {
            if let Err(error) = pending.wait().await {
                tracing::warn!("ferroan-region: parcel region values were not installed: {error}");
            }
        }
        Err(error) => {
            tracing::warn!("ferroan-region: parcel region values were not installed: {error}");
        }
    }
    // `estateModule.GetRegionFlags()` (`SimStatsReporter.cs` 260–266), computed
    // from the same loaded rows the pin's module reads. The parcel element
    // keeps its D108 word; this is the report's own.
    let stats_flags = ferroan_scene::estate_region_flags(settings, estate);
    match frame.stats_region_flags(Some(stats_flags)) {
        Ok(pending) => {
            if let Err(error) = pending.wait().await {
                tracing::warn!(
                    "ferroan-region: sim stats region flags were not installed: {error}"
                );
            }
        }
        Err(error) => {
            tracing::warn!("ferroan-region: sim stats region flags were not installed: {error}");
        }
    }
    match frame.set_region_location(config.location) {
        Ok(pending) => {
            if let Err(error) = pending.wait().await {
                tracing::warn!("ferroan-region: region location was not installed: {error}");
            }
        }
        Err(error) => {
            tracing::warn!("ferroan-region: region location was not installed: {error}");
        }
    }
    // `RegionInfo.RegionHandle` (Q701b): the word the handshake advertises
    // and the `ParcelInfoRequest` handler compares the parsed parcel id
    // against, deriving the reply's `GlobalX/Y` from its world metres.
    match frame.set_region_handle(config.handle()) {
        Ok(pending) => {
            if let Err(error) = pending.wait().await {
                tracing::warn!("ferroan-region: the region handle was not installed: {error}");
            }
        }
        Err(error) => {
            tracing::warn!("ferroan-region: the region handle was not installed: {error}");
        }
    }
    // `RegionInfo.ExternalHostName` (`RegionInfo.cs` 197–206, 374–379), the
    // host name `llGetSimulatorHostname` answers (`LSLSystemAPI.cs` 1882;
    // Q459). The config key is already bounded where it is read
    // (`config.rs` 537–549: no `SYSTEMIP`, at most 253 bytes), so this
    // installs the value as parsed and adds no second bound.
    match frame.set_simulator_hostname(config.external_host.clone()) {
        Ok(pending) => {
            if let Err(error) = pending.wait().await {
                tracing::warn!("ferroan-region: simulator hostname was not installed: {error}");
            }
        }
        Err(error) => {
            tracing::warn!("ferroan-region: simulator hostname was not installed: {error}");
        }
    }
    // `RegionInfo.RegionSettings.RegionUUID`, which the pin's
    // `GridInstantMessage` constructor reads for every instant message it
    // builds (Q625). The id is always the region's own, with or without a
    // stored row: every Pin10 store sets `RegionUUID = regionUUID` on the
    // default it returns for a missing row, and a row is looked up by
    // `config.id`, so `row.region_id` equals it anyway.
    match frame.set_im_region(im_region_id_of(settings, config)) {
        Ok(pending) => {
            if let Err(error) = pending.wait().await {
                tracing::warn!(
                    "ferroan-region: the instant-message region id was not installed: {error}"
                );
            }
        }
        Err(error) => {
            tracing::warn!(
                "ferroan-region: the instant-message region id was not installed: {error}"
            );
        }
    }
    // `RegionInfo.RegionSettings.AllowDamage` (`RegionSettings.cs` 148–152), the
    // region flag the script rows gate damage on (`LSLSystemAPI.cs` 13287, 20164
    // and 21741; `OSSL_Api.cs` 3840). The scene holds it beside the damage door
    // (Q572), and `the_stored_allow_damage_reaches_the_scene` drives it from a
    // stored row. The write path is the estates plan's region-options row.
    if let Some(settings) = settings {
        match frame.allow_damage(Some(settings.allow_damage)) {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!("ferroan-region: AllowDamage was not installed: {error}");
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: AllowDamage was not installed: {error}");
            }
        }
        // `LandObject.CanResell` (738-743) reads this on every sale edit.
        // A missing settings row keeps the pin's initializer, true, so
        // only a loaded row installs.
        match frame.set_allow_land_resell(settings.allow_land_resell) {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!("ferroan-region: land resell was not installed: {error}");
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: land resell was not installed: {error}");
            }
        }
        // `JoinDivideAllowed` (LandManagementModule.cs 1331-1336) reads this
        // before `Subdivide` (1230) and `Join` (1348) do anything else. A
        // missing settings row keeps the pin's initializer, true
        // (RegionSettings.cs 169), so only a loaded row installs.
        match frame.set_allow_land_join_divide(settings.allow_land_join_divide) {
            Ok(pending) => {
                if let Err(error) = pending.wait().await {
                    tracing::warn!(
                        "ferroan-region: land join and divide was not installed: {error}"
                    );
                }
            }
            Err(error) => {
                tracing::warn!("ferroan-region: land join and divide was not installed: {error}");
            }
        }
    }
    // `LandObject.UpdateLandProperties` forces the estate's deny
    // bits onto every parcel edit (688-699), so the region reads
    // them with the rest of the estate row. What it forces is
    // `EstateSettings.DenyMinors` and `DenyAnonymous`, whose getters are
    // `DoDenyMinors && m_DenyMinors` (EstateSettings.cs 236-239,
    // 156-159): `EstateManagementModule.RegionLoaded` (118-124) sets the
    // `DoDeny` halves from the two `[EstateManagement]` ignore keys, which
    // default to true with the section present — the shipped
    // `RegionServerDefaults.ini` 636-645 carries it with both keys
    // commented out — so a stock region stores the bits and does not
    // enforce them, and a config without the section enforces (the
    // module's field initializer, false, 60-61).
    if let (Some(map), Some(access)) = (frame.parcels(), estate) {
        map.set_estate_deny(
            access.deny_minors && !config.estate_ignore_minors,
            access.deny_anonymous && !config.estate_ignore_anonymous,
        );
    }
    // The parcel edit gate's permissions mode (Q647): `StaffPermissions`
    // folds one-to-one into the scene's `PermissionMode`. Enforcement keeps
    // the folded rules; bypass (`serverside_object_permissions = false`) and
    // no `DefaultPermissionsModule` answer through the edit's mode arms, as
    // the pin's `CanEditParcelProperties` (PermissionsModule.cs 1407-1408)
    // and the handler-less `Scene.Permissions` (942-953) do.
    let edit_permissions = match config.staff_permissions {
        StaffPermissions::NoModule => ferroan_scene::client_flags::PermissionMode::NoModule,
        StaffPermissions::Bypass => ferroan_scene::client_flags::PermissionMode::Bypass,
        StaffPermissions::Enforce => ferroan_scene::client_flags::PermissionMode::Enforce,
    };
    match frame.set_edit_permissions(edit_permissions) {
        Ok(pending) => {
            if let Err(error) = pending.wait().await {
                tracing::warn!("ferroan-region: the permissions mode was not installed: {error}");
            }
        }
        Err(error) => {
            tracing::warn!("ferroan-region: the permissions mode was not installed: {error}");
        }
    }
}

/// The region's HTTP app mounted the way `serve` mounts it: the remote-admin
/// middleware in front when the bind policy is `Shared`, the request counters
/// behind it, and the connect-info carry the middleware's address check reads.
///
/// `serve` and this file's `the_shared_mount_dispatches_the_root` both go
/// through here, the test over a real socket, so the two cannot drift apart:
/// a removed layer or a dropped carry fails the test and not only production
/// (Q688's first-pass review). The middleware answers the root for every
/// method but OPTIONS and passes everything else on, so the caps fallback
/// keeps answering `/` for OPTIONS as it does when remote admin is off.
fn shared_http_service(
    app: axum::Router,
    admin: Option<Arc<RemoteAdmin>>,
    meters: Arc<RegionMeters>,
) -> axum::extract::connect_info::IntoMakeServiceWithConnectInfo<axum::Router, SocketAddr> {
    let mut app = app;
    if let Some(admin) = admin {
        app = app.layer(axum::middleware::from_fn_with_state(
            admin,
            RemoteAdmin::middleware,
        ));
    }
    with_request_counts(app, meters).into_make_service_with_connect_info::<SocketAddr>()
}

/// The dedicated remote-admin listener's whole mount (P5.74): the
/// `BindPolicy::Listen` address and port resolved to the socket the policy
/// chose — an empty `bind_ip_address` binds where `[Network] bind_ip_address`
/// says, which is what `MainServer.DefaultListenIPAddress` holds
/// (`MainServer.cs` 394) — bound, and the router served with the connect-info
/// carry the dispatch reads the caller from. `serve` and this file's
/// `the_dedicated_listener_mount_dispatches_the_root` both go through here,
/// the test over a real socket, so the two cannot drift apart: a dropped
/// carry, a swapped fallback address or a router no longer wrapped in the
/// carry fails the test and not only production — the dedicated half of the
/// gap Q688's first-pass review closed for the shared mount.
async fn dedicated_admin_mount(
    admin: Arc<RemoteAdmin>,
    address: Option<IpAddr>,
    port: u16,
    http_ip: IpAddr,
) -> Result<
    (
        TcpListener,
        axum::extract::connect_info::IntoMakeServiceWithConnectInfo<axum::Router, SocketAddr>,
    ),
    RunError,
> {
    let socket = SocketAddr::new(address.unwrap_or(http_ip), port);
    tracing::info!("ferroan-region: remote admin listening on {socket}");
    let listener = TcpListener::bind(socket).await?;
    Ok((
        listener,
        RemoteAdmin::router(admin).into_make_service_with_connect_info::<SocketAddr>(),
    ))
}

/// The `SimulatorGeo` the region installs for `llGetEnv` and
/// `llRequestSimulatorData` (Q460), composed from the region config: the world
/// location is the config's location scaled by `Constants.RegionSize` (256),
/// the size and external host and scope id the config's own fields, and the
/// version texts the geometry's defaults (Q435's answer 5). Factored out of
/// `serve` so the composition is tested against a configured location rather
/// than only through the replay's hand-written geometry.
fn simulator_geo(config: &RegionConfig) -> ferroan_scene::simulator_data::SimulatorGeo {
    ferroan_scene::simulator_data::SimulatorGeo {
        world_loc: (
            config.location[0].wrapping_mul(256),
            config.location[1].wrapping_mul(256),
        ),
        size: (config.size[0], config.size[1]),
        external_host: config.external_host.clone(),
        scope_id: config.scope_id,
        ..Default::default()
    }
}

async fn serve(mut config: RegionConfig) -> Result<(), RunError> {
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
    let mut object_backup = start_object_backup(terrain.as_ref(), &config).await;
    let environment_module = load_environment_module(&config).await?;
    config.resolve_control_plane().await?;
    // Install handlers before registration. A termination received while the
    // bounded grid request is in flight is handled as soon as it completes,
    // so a successful registration is still followed by deregistration.
    let mut shutdown = tokio::spawn(shutdown_signal()?);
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
    let mut region_write_drive = None;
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
    let mut http = tokio::spawn(async move {
        axum::serve(ferroan_http::accepted_nodelay(listener), service)
            .with_graceful_shutdown(async {
                let _ = stopped.await;
            })
            .await
    });
    let (stop_metrics, mut metrics_task) = if let Some(listener) = metrics_listener {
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
    let (stop_remote_admin, mut remote_admin_task) =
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

/// The deregistration error and the backup error are both reported. The save
/// has already run. An earlier shutdown error is kept when only the backup fails.
fn finish_region(
    outcome: Result<(), RunError>,
    deregistered: Result<(), GridError>,
    saved: Result<(), String>,
) -> Result<(), RunError> {
    match (deregistered, saved) {
        (Ok(()), Ok(())) => outcome,
        (Err(grid), Ok(())) => {
            if let Err(error) = &outcome {
                tracing::error!("ferroan-region: shutdown stopped early: {error}");
            }
            Err(grid.into())
        }
        (Ok(()), Err(backup)) => {
            if outcome.is_err() {
                tracing::error!("ferroan-region: shutdown backup failed: {backup}");
                outcome
            } else {
                Err(RunError::Objects(backup))
            }
        }
        (Err(grid), Err(backup)) => Err(RunError::Objects(format!(
            "grid deregistration failed: {grid}; object backup failed: {backup}"
        ))),
    }
}

struct LiveBackup {
    tx: tokio::sync::mpsc::Sender<ferroan_scene::QueuedBackup>,
    task: tokio::task::JoinHandle<()>,
}

/// SQLite regions queue prim backup on the frame and write it here.
/// Another store logs once and does not write. `PeriodicBackup` stays the
/// scene default, true.
async fn start_object_backup(
    frame: Option<&Arc<TerrainFrame>>,
    config: &RegionConfig,
) -> Option<LiveBackup> {
    let frame = frame?;
    let mut policy = config.backup.clone();
    let sqlite = matches!(
        config.object_store.as_ref().map(|store| store.kind),
        Some(ferroan_scene::ObjectStoreKind::Sqlite)
    );
    if !sqlite {
        if config.object_store.is_some() {
            tracing::info!(
                "ferroan-region: object backup writes SQLite only; this store is not written"
            );
        }
        policy.use_backup = false;
        policy.periodic = false;
        if let Err(error) = install_backup(frame, policy).await {
            tracing::warn!("ferroan-region: backup policy was not installed: {error}");
        }
        return None;
    }
    let store = config.object_store.clone()?;
    let Some(rx) = frame.take_backup_inbox() else {
        tracing::warn!("ferroan-region: backup queue was already taken");
        return None;
    };
    let parcel = default_parcel_identity(frame, config);
    let tx = frame.backup_sender();
    let task = ferroan_region::objects::spawn_backup_writer(rx, store, config.id, parcel);
    if let Err(error) = install_backup(frame, policy).await {
        tracing::warn!("ferroan-region: backup policy was not installed: {error}");
    }
    Some(LiveBackup { tx, task })
}

async fn install_backup(
    frame: &TerrainFrame,
    policy: ferroan_scene::BackupPolicy,
) -> Result<(), String> {
    frame
        .install_backup(policy)
        .map_err(|error| error.to_string())?
        .wait()
        .await
        .map_err(|error| error.to_string())
}

fn default_parcel_identity(
    frame: &TerrainFrame,
    config: &RegionConfig,
) -> ferroan_scene::DefaultParcel {
    if let Some(map) = frame.parcels() {
        let parcel = map
            .parcels()
            .iter()
            .find(|parcel| parcel.local_id == 1)
            .or_else(|| map.parcels().first());
        if let Some(parcel) = parcel {
            return ferroan_scene::DefaultParcel {
                id: parcel.id,
                owner: parcel.owner,
                claim_date: parcel.claim_date,
                local_id: parcel.local_id,
            };
        }
    }
    ferroan_scene::DefaultParcel {
        id: Uuid::nil(),
        owner: config.estate_owner,
        claim_date: 0,
        local_id: 1,
    }
}

/// `Backup(true)` after the circuits have drained, then tell the writer to exit.
/// The finish message is acknowledged before this drops the frame. The circuit's
/// login callback can still hold that frame, so the writer must not wait for
/// every sender to disappear.
async fn finish_object_backup(
    frame: Option<Arc<TerrainFrame>>,
    backup: &mut Option<LiveBackup>,
    simulation: &mut SimulationState,
) -> Result<(), String> {
    let mut failure: Option<String> = None;
    if let Some(frame) = frame.as_ref() {
        match frame.force_backup() {
            Ok(pending) => match pending.wait().await {
                Ok(batch) => {
                    if let Some(live) = backup.as_ref()
                        && let Err(error) = send_backup(live, batch, false).await
                    {
                        tracing::error!("ferroan-region: shutdown backup failed: {error}");
                        remember(&mut failure, error);
                    }
                }
                Err(error) => {
                    let error = error.to_string();
                    tracing::warn!("ferroan-region: shutdown backup was not collected: {error}");
                    remember(&mut failure, error);
                }
            },
            Err(error) => {
                let error = error.to_string();
                tracing::warn!("ferroan-region: shutdown backup was not collected: {error}");
                remember(&mut failure, error);
            }
        }
    }
    if let Some(live) = backup.as_ref()
        && let Err(error) = send_backup(live, ferroan_scene::BackupBatch::default(), true).await
    {
        tracing::error!("ferroan-region: shutdown backup did not finish: {error}");
        remember(&mut failure, error);
    }
    simulation.release_scene();
    drop(frame);
    if let Some(live) = backup.take() {
        drop(live.tx);
        let _ = live.task.await;
    }
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

fn remember(failure: &mut Option<String>, error: String) {
    *failure = Some(match failure.take() {
        Some(first) => format!("{first}; {error}"),
        None => error,
    });
}

async fn send_backup(
    live: &LiveBackup,
    batch: ferroan_scene::BackupBatch,
    finish: bool,
) -> Result<(), String> {
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    live.tx
        .send(ferroan_scene::QueuedBackup {
            batch,
            done: Some(done_tx),
            finish,
        })
        .await
        .map_err(|_| "shutdown backup was not queued".to_owned())?;
    done_rx
        .await
        .map_err(|_| "shutdown backup did not answer".to_owned())?
}

async fn notify_startup(grid_user: &GridUserClient, region: uuid::Uuid) {
    if let Err(error) = grid_user.logged_out_region(region).await {
        tracing::error!("ferroan-region: startup GridUser cleanup failed: {error}");
    }
}

/// `EnvironmentModule.Initialise` and `RegionLoaded` (76-92, 118-205): the
/// cap gate from the config, then — enabled — the default day asset, the
/// stored row with its WindLight migration and the clock reset. The asset
/// fetch is the region's asset client, the read the row names:
/// `asset.remote-body` bounds its body and `remote_asset` reports a hit
/// through ferroan-diag. A client that is absent or whose read fails answers
/// the null-asset branch; `docs/found/Q569c.md` records the pin's throw for
/// a missing asset service and this part's recorded divergence.
async fn load_environment_module(
    config: &RegionConfig,
) -> Result<ferroan_scene::EnvironmentModule, RunError> {
    let mut module = ferroan_scene::EnvironmentModule::new(config.id, config.name.clone());
    module.initialise(config.environment_settings_cap.as_deref());
    if !module.enabled() {
        return Ok(module);
    }
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()
        .ok();
    let assets = http.and_then(|http| AssetClient::new(&config.asset_server_uri, http));
    let pool = match config.object_store.as_ref() {
        Some(store) => {
            let backend = match store.kind {
                ferroan_scene::ObjectStoreKind::Sqlite => ferroan_db::Backend::Sqlite,
                ferroan_scene::ObjectStoreKind::Mysql => ferroan_db::Backend::Mysql,
                ferroan_scene::ObjectStoreKind::Postgres => ferroan_db::Backend::Postgres,
            };
            // SQLite, as `open_region_settings` and the terrain load do: a
            // missing file stores nothing, and the pool never creates one
            // (`create_if_missing(false)`), so the module reads no stored row
            // and runs fresh — the shape an absent store takes. The
            // console-forms harness deletes the file between its two runs, and
            // failing the start there hid the module behind a store the rest
            // of the startup already treats as empty. Every other open
            // failure — permissions, a wrong schema, a remote store down —
            // stays fatal.
            let missing = store.kind == ferroan_scene::ObjectStoreKind::Sqlite
                && !ferroan_db::sqlite_filename(&store.connection)
                    .map_err(|error| RunError::Settings(error.to_string()))?
                    .exists();
            if missing {
                None
            } else {
                Some(
                    ferroan_db::Pool::open(backend, &store.connection, &["RegionStore"])
                        .await
                        .map_err(|error| RunError::Settings(error.to_string()))?,
                )
            }
        }
        None => None,
    };
    let result = module
        .region_loaded(pool.as_ref(), |id| {
            let assets = assets.clone();
            async move {
                match assets {
                    Some(client) => client.get(id).await.ok().flatten().map(|asset| asset.data),
                    None => None,
                }
            }
        })
        .await;
    if let Some(pool) = pool {
        pool.close().await;
    }
    result.map_err(|error| RunError::Settings(error.to_string()))?;
    if module.region_environment().is_some() {
        tracing::info!(
            "ferroan-region: applied region environment version {}",
            module.region_environment_version()
        );
    } else {
        tracing::info!("ferroan-region: no region environment is applied");
    }
    Ok(module)
}

async fn load_stored_settings(
    config: &mut RegionConfig,
) -> Result<Option<std::sync::Arc<ferroan_scene::RegionSettings>>, RunError> {
    ferroan_region::settings::apply_stored_settings(
        config.object_store.as_ref(),
        config.id,
        &mut config.handshake,
    )
    .await
    .map_err(RunError::Settings)
}

async fn load_stored_objects(
    config: &RegionConfig,
) -> Result<Arc<Vec<ferroan_scene::ObjectGroup>>, RunError> {
    let stored =
        ferroan_region::objects::load_stored_objects(config.object_store.as_ref(), config.id)
            .await
            .map_err(RunError::Objects)?;
    let (objects, prims) = {
        let prims: usize = stored.groups.iter().map(|group| group.parts.len()).sum();
        (stored.groups.len(), prims)
    };
    tracing::info!(
        "ferroan-region: loaded {objects} objects, {prims} prims in {ms} ms",
        ms = stored.elapsed_ms
    );
    Ok(stored.groups)
}

async fn load_terrain(config: &RegionConfig) -> Result<Option<Arc<TerrainFrame>>, RunError> {
    // `SimulationDataService` keeps terrain in the same store as prims and
    // settings: `[SimulationDataStore]` over `[DatabaseService]`.
    let mut baked: Option<ferroan_scene::Heightmap> = None;
    let map = match config.object_store.as_ref() {
        Some(store) => {
            let width = i32::try_from(config.size[0]).unwrap_or(i32::MAX);
            let height = i32::try_from(config.size[1]).unwrap_or(i32::MAX);
            let loaded = ferroan_scene::load_world_map(
                &store.connection,
                store.kind,
                config.id,
                width,
                height,
                config.initial_terrain,
            )
            .await
            .map_err(|error| RunError::Terrain(error.to_string()))?;
            log_world_map(&loaded, config.initial_terrain);
            baked = loaded.baked;
            Some(loaded.map)
        }
        None => None,
    };
    let parcels = match &config.object_store {
        Some(store) => {
            let parcels = ferroan_scene::parcels::open_stored_parcels(
                Some(&store.connection),
                store.kind,
                config.id,
                config.size,
                config.estate_owner,
            )
            .await?;
            tracing::info!("ferroan-region: loaded {} parcels", parcels.parcels().len());
            Some(parcels)
        }
        None => {
            let parcels = ferroan_scene::parcels::open_parcels(
                None,
                config.id,
                config.size,
                config.estate_owner,
            )
            .await?;
            tracing::info!("ferroan-region: loaded {} parcels", parcels.parcels().len());
            Some(parcels)
        }
    };
    let objects = load_stored_objects(config).await?;
    let frame = TerrainFrame::with_object_settings(
        map,
        parcels,
        objects,
        config.prim_scale_limits,
        config.physics_scale_limits,
        config.collidable_prims,
        config.viewer_objects_cache,
        config.name.clone(),
        config.server.clone(),
    )
    .map_err(|error| RunError::Terrain(error.to_string()))?;
    frame.set_physical_prims(config.physical_prims);
    frame.set_linkset_capacity(config.linkset_prims);
    frame.set_propagate_permissions(config.propagate_permissions);
    // `BypassPermissions` is the module's `m_bypassPermissions`
    // (`PermissionsModule.cs` 158): true while server-side object permissions
    // are off, and true with no module at all, where
    // `Scene.Permissions.BypassPermissions` finds no handler and answers true
    // (`Scene.Permissions.cs` 222–234). The buy's `SetOwner` fold gate and
    // the contents move's removal gate read it (Q711).
    frame.set_bypass_permissions(config.staff_permissions != StaffPermissions::Enforce);
    // `TerrainModule.AddRegion`'s `m_baked` (`TerrainModule.cs` 243-250,
    // Q624): the pin's `Scene.Bakedmap` row is the estate-limit baseline and
    // the `Revert` brush's revert map. The store's row goes in before any
    // login can brush; when the store had none, the frame thread holds its
    // own copy of the startup map, as the pin's `UpdateBakedMap` (752-758)
    // copies the channel when `Scene.Bakedmap` is null.
    if let Some(baked) = baked {
        frame
            .set_baked_terrain(baked)
            .map_err(|error| RunError::Terrain(error.to_string()))?
            .wait()
            .await
            .map_err(|error| RunError::Terrain(error.to_string()))?;
    }
    frame
        .set_fly_slow(config.fly_slow)
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // The script engine's god-function switch (Q496, D222):
    // `PhloxEngine.Initialise` reads `AllowGodFunctions` from
    // `[InWorldz.Phlox]` then `[YEngine]` before anything runs
    // (`PhloxEngine.cs` 293-298), and `llSetObjectPermMask` gates on it
    // before the administrator rule. Installed before logins, as the
    // engine's own `Initialise` is; false until then, as the engine's
    // default is.
    frame
        .set_allow_god_functions(config.allow_god_functions)
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // `Scene.LegacySitOffsets` (`Scene.cs` 236, 985): the seated pose lift the
    // region's config picks, installed before logins as the pin's `Initialise`
    // runs before the first client and each presence copies the scene's value
    // at its login (`ScenePresence.cs` 1205).
    frame
        .set_legacy_sit_offsets(config.legacy_sit_offsets)
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    frame
        .set_use_trash_on_delete(config.use_trash_on_delete)
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // The `[Economy]` money module (Q614): installed before logins, as the
    // pin's `Initialise` runs before the first client.
    frame
        .set_money_config(config.money.clone())
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // The `[NPC]` module (Q627): the same install point, as the pin's
    // `NPCModule.Initialise` and `BotManager.Initialise` both run before the
    // first region is added.
    frame
        .set_npc_config(config.npc.clone())
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // The `[Dwell]` module (Q654): `DefaultDwellModule.Initialise`
    // (`DwellModule.cs` 52-63) reads the section before the first client,
    // and the region installs the resolved flag here.
    frame
        .set_dwell_module(config.dwell_module)
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // `Scene.RegionInfo.RegionHandle`: the dwell reply's `LandData.FakeID`
    // packs it with the parcel's last marked cell (`LandObject.cs` 1292).
    // Installed before logins, as the pin computes `FakeID` when it loads
    // the land.
    frame
        .set_region_handle(config.handle())
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // The `[Map]`/`[Startup]` `WorldMapModule` key (Q740): the same install
    // point, as the pin's `WorldMapModule.Initialise` and `AddRegion` run
    // before the first client, and the `refreshmapvisibility` case's
    // `RequestModuleInterface<IWorldMapModule>()` reads their registration.
    frame
        .set_world_map_module(config.world_map_module.clone())
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // The region's grid identity (Q544): `Scene.cs` 948 builds
    // `SceneGridInfo` from the region's config and `RegionInfo.ServerURI`
    // before the first script, and the six `osGet*` grid getters read it.
    // The frame resolved the config side at open with an empty server URI;
    // the region installs the resolved pair — the same server tree the
    // frame's own resolution and `RegionConfig.grid_home` read — before
    // logins, as the pin's constructor runs before the first script.
    frame
        .set_grid_info(ferroan_scene::grid_info::GridInfo::from_config(
            &config.server,
            &config.server_uri,
        ))
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    frame
        .set_interest(
            config.objects_culling_by_distance,
            config.support_viewer_objects_cache,
            config.reprioritization_interval_ms,
            config.root_reprioritization_distance,
        )
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    // `[Sounds] MaxDistance` and `RegionInfo.RegionHandle`, the two
    // `SoundModule` values the frame does not own.
    frame
        .set_sound(config.sound_max_distance, config.handle())
        .map_err(|error| RunError::Terrain(error.to_string()))?
        .wait()
        .await
        .map_err(|error| RunError::Terrain(error.to_string()))?;
    Ok(Some(Arc::new(frame)))
}

/// The region's local dynamic-texture assets (Q604): the frame's scene
/// caches the pin's `iac.Cache` entries there, and the `GetTexture` cap
/// reads them ahead of the asset service, as the pin's
/// `FlotsamAssetCache` answers a cache hit before it asks the service and
/// dynamic images never leave the region (`DynamicTextureModule.cs` 531,
/// 534). `serve` makes this one call, and the region's cap-wiring test
/// drives the cap through it, so a dropped bind reddens that test.
fn wire_dynamic_assets(fetch: &FetchCaps, terrain: &Option<Arc<TerrainFrame>>) {
    if let Some(terrain) = terrain {
        fetch.bind_dynamic_assets(terrain.dynamic_assets());
    }
}

/// Ferroan's lines for the cases `Scene.LoadWorldMap` logs.
fn log_world_map(loaded: &ferroan_scene::WorldMap, initial: ferroan_scene::InitialTerrain) {
    use ferroan_scene::TerrainSource;
    let name = match initial {
        ferroan_scene::InitialTerrain::Flat => "flat",
        ferroan_scene::InitialTerrain::PinheadIsland => "pinhead-island",
    };
    match loaded.source {
        TerrainSource::Stored => {}
        TerrainSource::Baked => {
            tracing::warn!("ferroan-region: terrain not found. Used stored baked terrain.");
        }
        TerrainSource::Generated => tracing::info!(
            "ferroan-region: no default terrain. Generated {name} and stored it as the terrain row."
        ),
        TerrainSource::GeneratedUnstored => tracing::warn!(
            "ferroan-region: the region store file does not exist. Running {name} without storing it."
        ),
    }
    if loaded.stored_baked {
        tracing::info!("ferroan-region: stored the heightmap as the bakedterrain row.");
    }
}

/// `MakeRootAgent` without physics: lift Z, and take the precomputed land packets.
/// Both answers are awaited, so the frame thread never blocks this worker.
/// A view child still takes the layers and keeps the posted Z.
async fn terrain_login(
    frame: Option<&TerrainFrame>,
    start: [f32; 3],
    lift: bool,
) -> ([f32; 3], Vec<LandLayer>) {
    let Some(frame) = frame else {
        return (start, Vec::new());
    };
    if !frame.has_map() {
        return (start, Vec::new());
    }
    let mut position = start;
    let ground = frame.ground(position[0], position[1]);
    let layers = frame.layers();
    let height = match ground {
        Ok(pending) => pending.wait().await,
        Err(error) => Err(error),
    };
    if lift {
        match height {
            Ok(height) => position[2] = ferroan_scene::movement_z(position[2], height),
            Err(error) => tracing::error!("ferroan-region: terrain height: {error}"),
        }
    }
    let layers = match layers {
        Ok(pending) => pending.wait().await,
        Err(error) => Err(error),
    };
    let land = match layers {
        Ok(layers) => layers
            .into_iter()
            .map(|layer| LandLayer {
                kind: layer.kind,
                data: layer.data,
            })
            .collect(),
        Err(error) => {
            tracing::error!("ferroan-region: terrain layers: {error}");
            Vec::new()
        }
    };
    (position, land)
}

/// The outbound chunks for one arrival's overlay: the frame's
/// `arrival_overlay` answer, in the frame's order. The rules are the map's —
/// a root with no parcel under them gets none (`sendClientInitialLandInfo`
/// returns before the overlay, after terrain was already queued), a child
/// skips that lookup and still receives it, and group cells use key presence
/// only — every one of them built on the frame thread from the frame's
/// current map, so an arrival after a parcel edit sees the edited bits.
fn overlay_chunks(
    packets: Vec<ferroan_scene::parcels::OverlayPacket>,
) -> Vec<ferroan_client::ParcelOverlayChunk> {
    packets
        .into_iter()
        .map(|packet| ferroan_client::ParcelOverlayChunk {
            sequence_id: packet.sequence_id,
            data: packet.data.to_vec(),
        })
        .collect()
}

async fn notify_region_presence(presence: &PresenceClient, region: uuid::Uuid) {
    if let Err(error) = presence.logout_region(region).await {
        tracing::error!("ferroan-region: Presence logoutregion failed: {error}");
    }
}

#[derive(Clone)]
struct LifecycleClients {
    grid_user: GridUserClient,
    presence: PresenceClient,
}

/// Counts dequeued generations. A test can hold one count after it is counted
/// and before that generation skips or poses, then sample the frame.
struct StartGate {
    count: AtomicUsize,
    hold: Mutex<Option<(usize, oneshot::Receiver<()>)>>,
}

impl StartGate {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            count: AtomicUsize::new(0),
            hold: Mutex::new(None),
        })
    }
}

#[derive(Clone)]
struct DispatchCtx {
    circuit: CircuitServer,
    config: RegionConfig,
    terrain: Option<Arc<TerrainFrame>>,
    clients: LifecycleClients,
    stop: watch::Receiver<bool>,
    /// Tests wait until a dequeued agent has passed same-agent cleanup.
    started: Arc<StartGate>,
    hop: HopEnv,
    /// Account, group and alias lookups, and the creator-name cache the
    /// circuit's `UUIDNameRequest` answers from.
    owners: ferroan_region::owners::RegionOwners,
    /// The estate staff and god flags, sharing the admission level cache.
    /// The login flow reads the viewer-god flag from it at attach.
    staff: StaffGate,
}

fn motion_of(update: ferroan_client::AgentMotionUpdate) -> ferroan_scene::MotionUpdate {
    ferroan_scene::MotionUpdate {
        now_ms: ferroan_scene::clock_ms(update.received),
        sequence: update.sequence,
        child: update.child,
        in_transit: update.in_transit,
        body_rotation: update.body_rotation,
        head_rotation: update.head_rotation,
        state: update.state,
        camera_center: update.camera_center,
        camera_at: update.camera_at,
        camera_left: update.camera_left,
        camera_up: update.camera_up,
        far: update.far,
        control_flags: update.control_flags,
        flags: update.flags,
    }
}

/// A returning `UpdateAgent`'s animator fields for the frame's `CopyFrom`.
fn scene_animations(sent: ferroan_client::AgentAnimations) -> ferroan_scene::AnimationTransfer {
    let anim = |anim: ferroan_client::Anim| ferroan_scene::Anim {
        animation: anim.animation,
        sequence: anim.sequence,
        object_id: anim.object_id,
    };
    ferroan_scene::AnimationTransfer {
        animations: sent.animations.into_iter().map(anim).collect(),
        default_animation: sent.default_animation.map(anim),
        animation_state: sent.animation_state.map(anim),
        motion_state: sent.motion_state,
    }
}

/// The frame's animator for a departure's `CopyTo`.
fn agent_animations(live: ferroan_scene::AnimationTransfer) -> ferroan_client::AgentAnimations {
    let anim = |anim: ferroan_scene::Anim| ferroan_client::Anim {
        animation: anim.animation,
        object_id: anim.object_id,
        sequence: anim.sequence,
    };
    ferroan_client::AgentAnimations {
        animations: live.animations.into_iter().map(anim).collect(),
        default_animation: live.default_animation.map(anim),
        animation_state: live.animation_state.map(anim),
        motion_state: live.motion_state,
    }
}

fn pose_reply(stored: ferroan_scene::Presence) -> SceneReply {
    SceneReply::Pose(ferroan_client::LoginPose {
        position: stored.position,
        rotation: stored.rotation,
        velocity: stored.velocity,
        control_flags: stored.control_flags,
        draw_distance: stored.draw_distance,
    })
}

/// A post the frame answers. The circuit awaits the answer on its own task.
fn answered<T: Send + 'static>(
    posted: Result<ferroan_scene::Pending<T>, ferroan_scene::TerrainError>,
    reply: impl FnOnce(T) -> Result<SceneReply, SceneRefused> + Send + 'static,
) -> SceneAnswer {
    match posted {
        Ok(pending) => SceneAnswer::wait(async move {
            match pending.wait().await {
                Ok(value) => reply(value),
                Err(_) => Err(SceneRefused),
            }
        }),
        Err(_) => SceneAnswer::Ready(Err(SceneRefused)),
    }
}

fn rez_of(added: AddedPrim) -> ferroan_scene::RezRequest {
    ferroan_scene::RezRequest {
        group: added.group,
        pcode: added.pcode,
        state: added.state,
        path_curve: added.path_curve,
        profile_curve: added.profile_curve,
        path_begin: added.path_begin,
        path_end: added.path_end,
        path_scale_x: added.path_scale_x,
        path_scale_y: added.path_scale_y,
        path_shear_x: added.path_shear_x,
        path_shear_y: added.path_shear_y,
        path_twist: added.path_twist,
        path_twist_begin: added.path_twist_begin,
        path_radius_offset: added.path_radius_offset,
        path_taper_x: added.path_taper_x,
        path_taper_y: added.path_taper_y,
        path_revolutions: added.path_revolutions,
        path_skew: added.path_skew,
        profile_begin: added.profile_begin,
        profile_end: added.profile_end,
        profile_hollow: added.profile_hollow,
        ray_start: added.ray_start,
        ray_end: added.ray_end,
        ray_target: added.ray_target,
        ray_end_is_intersection: added.ray_end_is_intersection,
        scale: added.scale,
        rotation: added.rotation,
        add_flags: added.add_flags,
    }
}

/// A post with no answer. A full queue or a stopped frame is refused.
fn queued(posted: Result<(), ferroan_scene::TerrainError>) -> SceneAnswer {
    SceneAnswer::Ready(
        posted
            .map(|()| SceneReply::Applied)
            .map_err(|_| SceneRefused),
    )
}

/// The (260) `setregioninfo` write: the gate, the conversion and the queue
/// (`LLClientView.cs` 11030-11039). A gate failure is the pin's silent
/// return (11031): no alert, no write, and the connection lives. A full
/// queue drops the job as the pin's packet queue drops one when it is full
/// (`JobEngine.cs` 206-214) and reports the bound; the circuit gets no retry,
/// because the pin gives none.
fn set_region_info_write(
    jobs: mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    staff: StaffGate,
    capacity: i32,
    agent: Uuid,
    message: ferroan_client::SetRegionInfoMessage,
) -> SceneAnswer {
    if !staff.can_issue_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    let write = ferroan_region::region_info_write::write_from_message(&message, capacity);
    let job = ferroan_region::region_info_write::RegionWriteJob::Info(
        ferroan_region::region_info_write::RegionInfoWriteJob {
            write,
            stage: ferroan_region::region_info_write::WriteStage::Full,
            reply: None,
        },
    );
    match jobs.try_send(job) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            ferroan_diag::refuse(
                ferroan_diag::REGION_INFO_WRITES,
                ferroan_diag::Kind::Hard,
                ferroan_region::region_info_write::WRITE_QUEUE as u64,
                ferroan_region::region_info_write::WRITE_QUEUE as u64 + 1,
                "region-info",
            );
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            tracing::warn!(
                "ferroan-region: the region info write worker is gone; the setregioninfo write was dropped"
            );
        }
    }
    SceneAnswer::Ready(Ok(SceneReply::Applied))
}

/// The (260) `texturedetail` write: the gate, the viewer's terrain-PBR flag
/// and the queue (`LLClientView.cs` 11056-11073,
/// `EstateManagementModule.cs` 635-683). A gate failure is the pin's silent
/// return at 11057, before the `foreach`: no alert, no write and no
/// handshake, and the connection lives. The flag is the **requesting**
/// viewer's (640), read once for the packet because it is the viewer's and
/// not the block's.
fn set_terrain_textures(
    jobs: mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    staff: StaffGate,
    caps: &CapsRegistry,
    agent: Uuid,
    textures: Vec<TerrainTextureMessage>,
) -> SceneAnswer {
    if !staff.can_issue_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    let pbr = supports_terrain_pbr(caps, agent);
    queue_terrain_writes(
        jobs,
        ferroan_region::region_info_write::terrain_texture_writes(&textures, pbr),
    )
}

/// The (260) `textureheights` write (`LLClientView.cs` 11074-11091,
/// `EstateManagementModule.cs` 686-712), with the same gate at 11075. No
/// viewer flag rides it: `SetEstateTerrainTextureHeights`'s `client` parameter
/// (686) is unused in its body.
fn set_terrain_heights(
    jobs: mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    staff: StaffGate,
    agent: Uuid,
    heights: Vec<TerrainHeightsMessage>,
) -> SceneAnswer {
    if !staff.can_issue_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    queue_terrain_writes(
        jobs,
        ferroan_region::region_info_write::terrain_height_writes(&heights),
    )
}

/// The (260) `setregionterrain` write: the gate and the queue
/// (`LLClientView.cs` 11095-11125, `EstateManagementModule.cs` 720-756). A
/// gate failure is the pin's silent return at 11096, which runs before the
/// length check and the conversions: no alert, no write and no packet, and
/// the connection lives.
///
/// One packet is one write here, unlike Q621's two terrain methods, so there
/// is no block to cut and [`queue_terrain_writes`]'s bound does not reach it:
/// the pin fires one event with the nine converted arguments (11116) and the
/// method runs one assignment set, one `SetWaterLevel` and one fan-out. The
/// queue bound still covers it — `region.info-writes`, whose route label is
/// `water` so a tripped queue does not read as a terrain or a region-info
/// refusal.
fn set_region_terrain_write(
    jobs: mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    staff: StaffGate,
    agent: Uuid,
    terrain: RegionTerrainMessage,
) -> SceneAnswer {
    if !staff.can_issue_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    let job = ferroan_region::region_info_write::RegionWriteJob::Water(ferroan_scene::WaterWrite {
        water_height: terrain.water_height,
        terrain_raise_limit: terrain.terrain_raise_limit,
        terrain_lower_limit: terrain.terrain_lower_limit,
    });
    match jobs.try_send(job) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            ferroan_diag::refuse(
                ferroan_diag::REGION_INFO_WRITES,
                ferroan_diag::Kind::Hard,
                ferroan_region::region_info_write::WRITE_QUEUE as u64,
                ferroan_region::region_info_write::WRITE_QUEUE as u64 + 1,
                "water",
            );
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            tracing::warn!(
                "ferroan-region: the region write worker is gone; a water write was dropped"
            );
        }
    }
    SceneAnswer::Ready(Ok(SceneReply::Applied))
}

/// One converted packet onto the region's write queue. The circuit posts only
/// a packet that converted at least one block, so `writes` is never empty
/// here, and the pin's `foreach` over an empty `ParamList` fires no event and
/// queues nothing either (`LLClientView.cs` 11059, 11077).
///
/// The packet's blocks are cut to `region.terrain-blocks` before the job is
/// built, so one packet cannot put more than that many saves and fan-outs on
/// this worker (`region_info_write::cut_terrain_writes`,
/// `docs/LIMITS.md`). The cut keeps the packet's prefix, which is the pin's
/// own semantics at the throw, and reports the count the wire carried.
///
/// A full queue drops the job as the pin's packet queue drops one when it is
/// full (`JobEngine.cs` 206-214) and reports the bound under the id the
/// region-info write already reports (`region.info-writes`, `docs/LIMITS.md`):
/// the two share one queue and one worker, so one bound covers both. The
/// readout's route label is `terrain` rather than the region-info path's, so
/// a tripped terrain queue does not read as a `setregioninfo` refusal. A
/// worker that is gone logs and the packet is dropped, which is the pin's own
/// silence for a failed job (`JobEngine.cs` 246-250).
fn queue_terrain_writes(
    jobs: mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    writes: Vec<ferroan_scene::TerrainWrite>,
) -> SceneAnswer {
    let writes = ferroan_region::region_info_write::cut_terrain_writes(writes);
    let job = ferroan_region::region_info_write::RegionWriteJob::Terrain(
        ferroan_region::region_info_write::TerrainWriteJob { writes },
    );
    match jobs.try_send(job) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            ferroan_diag::refuse(
                ferroan_diag::REGION_INFO_WRITES,
                ferroan_diag::Kind::Hard,
                ferroan_region::region_info_write::WRITE_QUEUE as u64,
                ferroan_region::region_info_write::WRITE_QUEUE as u64 + 1,
                "terrain",
            );
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            tracing::warn!(
                "ferroan-region: the region write worker is gone; a terrain write was dropped"
            );
        }
    }
    SceneAnswer::Ready(Ok(SceneReply::Applied))
}

/// The (260) `estatechangecovenantid` write (Q724): the gate, the stamp and
/// the queue (`LLClientView.cs` 11137-11146,
/// `EstateManagementModule.cs` 787-796). A gate failure is the pin's silent
/// return at 11138, before the `foreach`: no alert, no write, and the
/// connection lives. The stamp is the pin's `Util.UnixTimeSinceEpoch()`
/// (`Util.cs` 1143-1147), taken once here — the instant the pin's walk would
/// have run — because the worker's per-block saves all carry it (the pin's
/// per-block stamps fall inside this one instant; docs/found/Q724.md). The
/// ids are cut to `region.covenant-blocks` before the job is built, so one
/// packet cannot put more than that many saves on this worker. A full queue
/// drops the job as the pin's packet queue drops one when it is full
/// (`JobEngine.cs` 206-214) and reports the bound under the id the region-info
/// write already reports (`region.info-writes`, `docs/LIMITS.md`): the four
/// jobs and the five paths share one queue and one worker, so one bound covers them.
fn change_estate_covenant(
    jobs: mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    staff: StaffGate,
    agent: Uuid,
    ids: Vec<Uuid>,
) -> SceneAnswer {
    if !staff.can_issue_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    let ids = ferroan_region::region_info_write::cut_covenant_ids(ids);
    let job = ferroan_region::region_info_write::RegionWriteJob::Covenant(
        ferroan_region::region_info_write::CovenantWriteJob {
            ids,
            at: unix_seconds(),
        },
    );
    match jobs.try_send(job) {
        Ok(()) => {}
        Err(mpsc::error::TrySendError::Full(_)) => {
            ferroan_diag::refuse(
                ferroan_diag::REGION_INFO_WRITES,
                ferroan_diag::Kind::Hard,
                ferroan_region::region_info_write::WRITE_QUEUE as u64,
                ferroan_region::region_info_write::WRITE_QUEUE as u64 + 1,
                "covenant",
            );
        }
        Err(mpsc::error::TrySendError::Closed(_)) => {
            tracing::warn!(
                "ferroan-region: the region write worker is gone; a covenant write was dropped"
            );
        }
    }
    SceneAnswer::Ready(Ok(SceneReply::Applied))
}

/// `Util.UnixTimeSinceEpoch()` (`Util.cs` 1143-1147): `(int)` of the seconds
/// past the Unix epoch, the stamp the covenant write carries. A clock before
/// the epoch reads as 0, and the `as i32` narrows as C#'s unchecked cast does.
fn unix_seconds() -> i32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i32
}

/// `(remoteClient.ViewerFlags & ViewerFlags.TPBR) != 0`
/// (`EstateManagementModule.cs` 640) for one viewer, and
/// `SupportTerrainPBR` (`LLClientView.cs` 972) for the handshake that viewer
/// would be sent. Both come from `CapsFlags.TPBR`, which the seed names that
/// set it are `VTPBR` on a 256 m region and `VETPBR` (`BunchOfCaps.cs`
/// 385-397) — not `ModifyMaterialParams`, which sets `CapsFlags.PBR` alone
/// (406-408) and is the material path's bit (docs/found/Q65c3b.md). The
/// registry's flag is the pin's: `CapsRegistry::seed_flags` answers
/// `SeedFlags::supports_terrain_pbr`, stored by the seed handler for those
/// two names. Ferroan's regions are all
/// 256 × 256 (`ferroan-region`'s config refuses other sizes), so the pin's
/// size condition on `VTPBR` is always true here. A viewer with no
/// registration has answered no caps and so supports no PBR, which is the
/// pin's own default before `GetViewerCaps()` (932) runs.
fn supports_terrain_pbr(caps: &CapsRegistry, agent: Uuid) -> bool {
    caps.seed_flags(agent)
        .is_some_and(|flags| flags.supports_terrain_pbr.load(Ordering::Acquire))
}

/// `LLClientView.SendRegionHandshake`'s packet for one viewer, from the
/// region's `HandshakeConfig` and the terrain a write just left behind (Q621).
///
/// The pin reads the live `RegionSettings` (934-1010), so the resend carries
/// the post-write textures and elevations rather than the snapshot the config
/// took at startup, and 972-994 picks the set with the **receiving** viewer's
/// `SupportTerrainPBR`. [`HandshakeConfig::build`] makes that choice and every
/// non-terrain field; this overwrites the twelve terrain fields the pin reads
/// live. The elevations cast as 996-1010 do, `(float)`, and every value
/// reaching them is inside the elevation clamp (−100 to 4000,
/// `Constants.cs` 60-61), so the cast is finite and cannot be NaN.
///
/// Two of the pin's per-client inputs the config does not hold, answered here
/// as the login send already answers them: 938's
/// `Permissions.IsEstateManager` (owner or manager) is Ferroan's
/// `estate_owner == agent` test, which the three login build sites in
/// `ferroan-client/src/circuit.rs` run, and 1044's
/// `IServerSideBakingRegion.BakesFor(agent)` is the config's one
/// `server_side_baking` bit. docs/found/Q621.md records both.
fn terrain_handshake_for(
    config: &HandshakeConfig,
    caps: &CapsRegistry,
    agent: Uuid,
    terrain: &ferroan_scene::TerrainSettings,
) -> ferroan_protocol::msgs::RegionHandshake {
    let pbr = supports_terrain_pbr(caps, agent);
    let mut packet = config.build(config.estate_owner == agent, pbr);
    let textures = if pbr { &terrain.pbr } else { &terrain.textures };
    let info = &mut packet.region_info;
    // 975-981 and 987-993: the four detail ids of the set the viewer's flag
    // chose. `terrain_base0` to `_3` stay the four zero UUIDs 971 writes.
    info.terrain_detail0 = textures[0];
    info.terrain_detail1 = textures[1];
    info.terrain_detail2 = textures[2];
    info.terrain_detail3 = textures[3];
    // 996-1002: Elevation1 SW, NW, SE, NE in the wire order.
    info.terrain_start_height00 = terrain.start_heights[0] as f32;
    info.terrain_start_height01 = terrain.start_heights[1] as f32;
    info.terrain_start_height10 = terrain.start_heights[2] as f32;
    info.terrain_start_height11 = terrain.start_heights[3] as f32;
    // 1004-1010: Elevation2 sent as it stands, not Elevation2 minus Elevation1.
    info.terrain_height_range00 = terrain.height_ranges[0] as f32;
    info.terrain_height_range01 = terrain.height_ranges[1] as f32;
    info.terrain_height_range10 = terrain.height_ranges[2] as f32;
    info.terrain_height_range11 = terrain.height_ranges[3] as f32;
    packet
}

/// The (260) `refreshmapvisibility` command (Q740): the estate gate and the
/// post (`LLClientView.cs` 11290-11316). A gate failure is the pin's silent
/// return (11291): no alert, no regeneration, and the connection lives,
/// exactly as a post the region refuses. The frame runs the case's own
/// checks — the world map module (11293), the shared cooldown static (11299,
/// 11305-11306), the regeneration (11313) and the alert — and answers with
/// the alert to this client; a full inbound queue drops the command as the
/// pin's packet queue drops a job when it is full (`JobEngine.cs` 206-214)
/// and reports the bound.
fn map_visibility_refresh(frame: &TerrainFrame, staff: StaffGate, agent: Uuid) -> SceneAnswer {
    if !staff.can_issue_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    queued(frame.refresh_map_visibility(agent))
}

/// The (260) `terrain`/`bake` request (Q739): the two gates and the frame
/// call, in the pin's order. `LLClientView.cs` 11235-11262 runs the packet's
/// gate first — `CanIssueEstateCommand(c.m_agentId, false)` at 11236, the
/// manager fold — and a refusal is the case's silent `return` (11262): no
/// alert, no event, the connection lives. The `bake` parameter then fires
/// `OnBakeTerrain` into `client_OnBakeTerrain`
/// (`TerrainModule.cs` 1546-1554), which asks the same chain with the owner
/// flag (1551, `CanIssueEstateCommand(agentId, true)` — the bypass value,
/// then `IsAdministrator`, then `IsEstateOwner` at
/// `EstateSettings.cs` 381-384) and does nothing when that fails: the `if`
/// has no `else`. A manager who is neither the owner nor an administrator
/// passes the packet's gate and writes nothing — the row's closing case,
/// recorded at the pin by the terrain-brush oracle's bake rows.
///
/// Past both gates the frame thread runs `UpdateBakedMap`
/// (`TerrainModule.cs` 752-759): the live map's copy becomes `m_baked`, the
/// revert baseline moves with it, and `Scene.SaveBakedTerrain` (757) writes
/// the `bakedterrain` row through the store worker. Nothing goes back to
/// the viewer: the pin's delegate returns void and the bake sends no packet
/// — the viewer's next `LayerData` and handshake are other paths'. Both
/// refusals answer `Applied` exactly as the pin's silent returns do, and
/// the frame call rides the inbound queue, whose full-queue refusal is the
/// pin's packet-queue drop (`JobEngine.cs` 206-214) reported under the
/// bound it already carries.
fn bake_terrain(frame: &TerrainFrame, staff: StaffGate, agent: Uuid) -> SceneAnswer {
    // The packet's gate (11236), before the parameter is even read.
    if !staff.can_issue_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    // The handler's own gate (1551), with the owner flag.
    if !staff.can_issue_owner_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    queued(frame.bake_terrain())
}

/// The (260) `setregiondebug` request (Q741): the gate and the two frame
/// calls. `LLClientView.cs` 11202-11214 asks `CanIssueEstateCommand` first and
/// converts the three parameter words; a gate failure is the pin's silent
/// return (11203) — no alert, no write, and the connection lives. Then
/// `HandleEstateDebugRegionRequest` (`EstateManagementModule.cs` 1633-1656)
/// runs, and this is its two halves in its order.
///
/// The stored half goes first: the three `RegionSettings` disable flags and
/// `Scene.ScriptsEnabled` (1637-1639, 1644). The commands module's
/// `SetSceneDebugOptions` (1646-1656) follows and reaches the physics worker
/// through P3.58's [`TerrainFrame::estate_debug`], which changes the worker
/// only when the module is present. Of its three keys only `physics` moves
/// anything here: `scripting` re-assigns the value the stored half just wrote,
/// and the pin's `collisions` branch is a commented-out TODO
/// (`SceneCommandsModule.cs` 202-206).
///
/// `Save()` (1640) and `TriggerRegionInfoChange()` (1641) are not this row's.
/// The stored-row swap waits on the settings writer, the trigger's only
/// subscriber is the covenant check that a write never touching `Covenant`
/// leaves inert, and the row does not resend the handshake. Nothing goes back
/// to the viewer: the pin's delegate returns void.
fn set_region_debug(
    frame: &std::sync::Arc<TerrainFrame>,
    staff: &StaffGate,
    commands_present: bool,
    agent: Uuid,
    debug: ferroan_client::RegionDebugMessage,
) -> SceneAnswer {
    if !staff.can_issue_estate_command(agent) {
        return SceneAnswer::Ready(Ok(SceneReply::Applied));
    }
    let frame = std::sync::Arc::clone(frame);
    SceneAnswer::wait(async move {
        let state = frame
            .write_region_debug(
                debug.disable_scripts,
                debug.disable_collisions,
                debug.disable_physics,
            )
            .map_err(|_| SceneRefused)?
            .wait()
            .await
            .map_err(|_| SceneRefused)?;
        frame
            .estate_debug(commands_present, state.disable_physics)
            .map_err(|_| SceneRefused)?
            .wait()
            .await
            .map_err(|_| SceneRefused)?;
        Ok(SceneReply::Applied)
    })
}

/// The (260) `estateaccessdelta` manager delta (Q617): the gates, the owner
/// drop and the manager list are [`StaffGate::estate_access_delta_posted`]'s,
/// and the alert and the `setaccess` reply go to the frame, which queues them
/// on the requesting viewer's feed and carries the changed list to the parcel
/// map's estate row mirror. The pin's identities are the one live
/// `EstateSettings` object; Ferroan's are the shared cell inside the gate,
/// so the committed list is visible to every clone — admission, the caps
/// gate, this closure — before the frame answers. A stopped frame warns and
/// drops the delta; the circuit still gets its `Applied`, because the (260)
/// message has no error reply in the pin and the connection lives.
///
/// The **posted** form is what keeps the mirror agreeing with the gate. Each
/// login is served by its own task and the region spawns one per accepted
/// agent, so two circuits reach this closure at once; with the commit and the
/// hand-off as two steps they can be taken in one order and queued in the
/// other, and the frame would then install the earlier list last — leaving the
/// mirror holding a list older than the gate's until the next delta, and
/// refusing at the parcel edits' `IsEstateManagerOrOwner` read a manager the
/// gate had just admitted. The pin has no such window because every one of its
/// reads goes through the one live object. `estate_access_delta_posted` calls
/// the callback with the identities lock still held, so the frame queue's
/// order is the commit's order.
fn estate_access_delta(
    frame: &TerrainFrame,
    staff: StaffGate,
    agent: Uuid,
    delta: ferroan_client::EstateAccessDeltaMessage,
) -> SceneAnswer {
    staff.estate_access_delta_posted(
        agent,
        delta.invoice,
        delta.access_type,
        delta.user,
        |send| {
            if send.alert.is_none() && send.managers.is_none() {
                // The pin's drop: the outer gate, the owner drop, or no manager
                // bit. No alert, no list, no change.
                return SceneAnswer::Ready(Ok(SceneReply::Applied));
            }
            match frame.estate_access_delta(agent, send) {
                Ok(_) => {}
                Err(error) => {
                    tracing::warn!(
                        "ferroan-region: the estate access delta was not queued: {error}"
                    );
                }
            }
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        },
    )
}

/// `GroupsModule.SendDataUpdate`: the 387 `AgentDataUpdate` for one agent.
/// With the module off — the shipped config — no group is answered and no 387
/// goes out. The membership and the account name are looked up per request, as
/// C# does; a name miss reads as `Unknown`/`Unknown`, C#'s own account-null
/// branch.
fn agent_data_update(groups: GroupsClient, names: Arc<dyn NameSource>, agent: Uuid) -> SceneAnswer {
    if !groups.registered() {
        return SceneAnswer::Ready(Ok(SceneReply::Missing));
    }
    SceneAnswer::wait(async move {
        let membership = match groups.active_membership(agent).await {
            Ok(membership) => membership,
            Err(error) => {
                tracing::error!("ferroan-region: active group membership lookup failed: {error}");
                return Err(SceneRefused);
            }
        };
        let name = names
            .account(agent)
            .await
            .unwrap_or_else(|| UserName::new("Unknown", "Unknown"));
        let (active_group_id, group_name, group_title, group_powers) = membership
            .map_or((Uuid::nil(), String::new(), String::new(), 0), |m| {
                (m.group_id, m.group_name, m.group_title, m.group_powers)
            });
        Ok(SceneReply::AgentDataUpdate(SceneAgentData {
            first_name: name.first,
            last_name: name.last,
            group_title,
            group_name,
            active_group_id,
            group_powers,
        }))
    })
}

/// One circuit call onto the frame. Nothing here waits for the frame thread.
fn scene_call(frame: &TerrainFrame, agent: Uuid, call: SceneCall) -> SceneAnswer {
    match call {
        SceneCall::Pose(pose, owner) => answered(
            frame.post_login(
                agent,
                ferroan_scene::Presence {
                    position: pose.position,
                    rotation: pose.rotation,
                    velocity: pose.velocity,
                    control_flags: pose.control_flags,
                    draw_distance: pose.draw_distance,
                },
                owner,
            ),
            |stored| Ok(pose_reply(stored)),
        ),
        SceneCall::Teleport(request) => answered(
            frame.teleport_local(
                agent,
                ferroan_scene::LocalTeleport {
                    position: request.position,
                    look_at: request.look_at,
                    half_height: request.half_height,
                    default_landing: request.default_landing,
                    size_x: request.size_x,
                    size_y: request.size_y,
                    flags: request.flags,
                },
            ),
            |stored| {
                Ok(SceneReply::Moved(ferroan_client::SceneMove {
                    position: stored.pose.position,
                    look_at: stored.look_at,
                    flags: stored.flags,
                }))
            },
        ),
        SceneCall::Complete(pose) => answered(
            frame.complete_hop(
                agent,
                ferroan_scene::HopReturn {
                    position: pose.position,
                    look_at: pose.look_at,
                    data: ferroan_scene::ReturnData {
                        velocity: pose.velocity,
                        far: pose.far,
                        body_rotation: pose.body_rotation,
                        head_rotation: pose.head_rotation,
                        control_flags: pose.control_flags,
                        always_run: pose.always_run,
                        animations: scene_animations(pose.animations),
                    },
                },
            ),
            |stored| Ok(pose_reply(stored)),
        ),
        SceneCall::Arrive(pose, look_at) => answered(
            frame.arrive(
                agent,
                ferroan_scene::Presence {
                    position: pose.position,
                    rotation: pose.rotation,
                    velocity: pose.velocity,
                    control_flags: pose.control_flags,
                    draw_distance: pose.draw_distance,
                },
                look_at,
            ),
            |stored| Ok(pose_reply(stored)),
        ),
        SceneCall::InitialLand => answered(frame.initial_land(agent), |()| Ok(SceneReply::Applied)),
        // `ClientSendDetailedEstateData` (Q715): the frame queues the
        // `estateupdateinfo` packet and the four `setaccess` lists onto this
        // viewer's own feed before it answers, so the post is applied and the
        // count carries nothing the circuit reads. The gate ran in the
        // login-scene closure, as the pin's runs in `HandleEstateOwnerMessage`
        // before it raises the event.
        SceneCall::EstateInfoRequest { invoice } => {
            answered(frame.estate_floater(agent, invoice), |_queued| {
                Ok(SceneReply::Applied)
            })
        }
        SceneCall::Read => answered(frame.presence(agent), |stored| {
            Ok(stored.map_or(SceneReply::Missing, pose_reply))
        }),
        SceneCall::Departure => answered(frame.departure(agent), |departure| {
            let departure = departure.map_or(
                ferroan_client::SceneDeparture {
                    flying: false,
                    pose: ferroan_client::HopPose::default(),
                },
                |departure| ferroan_client::SceneDeparture {
                    flying: departure.flying,
                    pose: ferroan_client::HopPose {
                        always_run: departure.always_run,
                        center: departure.camera_center,
                        head_rotation: departure.head_rotation,
                        body_rotation: departure.body_rotation,
                        animations: agent_animations(departure.animations),
                    },
                },
            );
            Ok(SceneReply::Departure(departure))
        }),
        SceneCall::Places(ids) => answered(frame.chat_positions(&ids), |places| {
            Ok(SceneReply::Places(places))
        }),
        SceneCall::AgentUpdate(update) => queued(frame.agent_update(agent, motion_of(update))),
        SceneCall::AlwaysRun(always_run) => queued(frame.set_always_run(agent, always_run)),
        SceneCall::AgentAnimation(changes) => queued(frame.agent_animation(agent, changes)),
        SceneCall::SetAppearance(input) => queued(frame.set_appearance(agent, input)),
        SceneCall::HandshakeReply(flags) => queued(frame.handshake_reply(agent, flags)),
        SceneCall::ParcelRequest(query) => answered(
            frame.parcel_request(
                agent,
                ferroan_scene::parcels::PropertiesRequest {
                    west: query.west,
                    south: query.south,
                    east: query.east,
                    north: query.north,
                    sequence_id: query.sequence_id,
                    snap_selection: query.snap_selection,
                },
            ),
            |()| Ok(SceneReply::Applied),
        ),
        SceneCall::PropertiesFamily {
            object_id,
            request_flags,
        } => queued(frame.properties_family(agent, object_id, request_flags)),
        SceneCall::ObjectSelect(local_ids) => queued(frame.object_select(agent, local_ids)),
        SceneCall::DeRezDelete {
            destination_id,
            local_ids,
        } => queued(frame.derez_delete(agent, destination_id, local_ids)),
        SceneCall::DeRezTake {
            take_copy,
            destination_id,
            local_ids,
        } => queued(frame.derez_take(agent, take_copy, destination_id, local_ids)),
        SceneCall::ObjectAdd(request) => queued(frame.object_add(agent, rez_of(request))),
        SceneCall::RezObject(rez) => queued(frame.rez_object(
            ferroan_scene::inventory_rez::RezObjectRequest {
                agent,
                item_id: rez.item_id,
                group: rez.group,
                ray_start: rez.ray_start,
                ray_end: rez.ray_end,
                ray_target: rez.ray_target,
                ray_end_is_intersection: rez.ray_end_is_intersection,
                rez_selected: rez.rez_selected,
            },
        )),
        SceneCall::InventoryOffer(offer) => queued(frame.offer_item(agent, offer)),
        SceneCall::ObjectName(edits) => queued(frame.object_name(agent, edits)),
        SceneCall::ObjectDescription(edits) => queued(frame.object_description(agent, edits)),
        SceneCall::ObjectSaleInfo(blocks) => queued(frame.object_sale_info(agent, blocks)),
        SceneCall::ObjectBuy { category, blocks } => {
            queued(frame.object_buy(agent, category, blocks))
        }
        SceneCall::ParcelPropertiesUpdate { local_id, args } => {
            queued(frame.parcel_properties_update(agent, local_id, args))
        }
        SceneCall::ParcelBuy(args) => queued(frame.parcel_buy(args)),
        SceneCall::ParcelSetOtherCleanTime { local_id, seconds } => {
            queued(frame.parcel_clean_time(agent, local_id, seconds))
        }
        SceneCall::ParcelDwellRequest { local_id } => {
            queued(frame.parcel_dwell_request(agent, local_id))
        }
        SceneCall::ParcelDivide {
            west,
            south,
            east,
            north,
        } => queued(frame.parcel_divide(agent, west, south, east, north)),
        SceneCall::ParcelInfoRequest(parcel_id) => {
            queued(frame.parcel_info_request(agent, parcel_id))
        }
        SceneCall::ParcelReturnObjects {
            local_id,
            return_type,
            owner_ids,
            task_ids,
        } => queued(frame.parcel_return_objects(agent, local_id, return_type, owner_ids, task_ids)),
        SceneCall::ParcelAccessRequest { local_id } => {
            answered(frame.parcel_access_request(agent, local_id), |()| {
                Ok(SceneReply::Applied)
            })
        }
        SceneCall::ParcelAccessUpdate {
            flags,
            transaction_id,
            local_id,
            entries,
        } => queued(frame.parcel_access_update(agent, flags, transaction_id, local_id, entries)),
        SceneCall::ModifyTerrain(blocks) => queued(frame.modify_terrain(agent, blocks)),
        SceneCall::ParcelSelectObjects {
            local_id,
            request_type,
            return_ids,
        } => queued(frame.parcel_select_objects(agent, local_id, request_type, return_ids)),
        SceneCall::ObjectDeselect(local_ids) => queued(frame.object_deselect(local_ids)),
        SceneCall::EconomyDataRequest => queued(frame.economy_data_request(agent)),
        SceneCall::MoneyBalance {
            client_session,
            request_agent,
            request_session,
            transaction_id,
        } => queued(frame.money_balance_request(
            agent,
            client_session,
            request_agent,
            request_session,
            transaction_id,
        )),
        SceneCall::RequestPayPrice { object_id } => {
            queued(frame.request_pay_price(agent, object_id))
        }
        SceneCall::SitRequest { target, offset } => {
            queued(frame.sit_request(agent, target, offset))
        }
        SceneCall::AgentSit => queued(frame.agent_sit(agent)),
        SceneCall::MultipleObjectUpdate(edits) => {
            queued(frame.object_change(agent, edits_of(edits)))
        }
        SceneCall::Objects(ids) => answered(frame.request_objects(agent, ids), |()| {
            Ok(SceneReply::Applied)
        }),
        SceneCall::PrimAppearance(edits) => {
            queued(frame.prim_appearance(agent, appearances_of(edits)))
        }
        SceneCall::PrimFlags(update) => queued(frame.prim_flags(agent, flag_of(update))),
        SceneCall::PrimPermissions(edits) => {
            queued(frame.prim_permissions(agent, permissions_of(edits)))
        }
        SceneCall::ObjectLink { parent, children } => {
            queued(frame.object_link(agent, parent, children))
        }
        SceneCall::ObjectDelink(local_ids) => queued(frame.object_delink(agent, local_ids)),
        SceneCall::ObjectDuplicate {
            group_id,
            offset,
            flags,
            local_ids,
        } => queued(frame.object_duplicate(agent, group_id, offset, flags, local_ids)),
        SceneCall::AgentDataUpdateRequest => {
            // The login-scene closure routes this call to the groups bridge
            // before it reaches the frame; the arm keeps the match exhaustive
            // and answers with no group if it is reached directly.
            SceneAnswer::Ready(Ok(SceneReply::Missing))
        }
        SceneCall::SetRegionInfo(_) => {
            // The login-scene closure routes this call to the region's write
            // queue before it reaches the frame; the arm keeps the match
            // exhaustive and refuses if it is reached directly, where there
            // is no queue to hand the write to.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::SetTerrainTextures(_) | SceneCall::SetTerrainHeights(_) => {
            // The same routing as `SetRegionInfo` above, for the same reason:
            // Q621's two (260) terrain methods go through the region's write
            // queue, which the login-scene closure installs before the frame
            // sees the call. Reaching this arm means the queue was never
            // installed, and there is no write to answer.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::ChangeEstateCovenant(_) => {
            // The same routing again (Q724): `estatechangecovenantid` goes
            // through the region's write queue behind the estate gate, which
            // the login-scene closure installs before the frame sees the call.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        // `HandleEstateCovenantRequest` (EstateManagementModule.cs
        // 1922-1924) answers the (203) request with the reply the frame builds
        // from the live model (Q724). No gate: the pin's case reads no
        // permission.
        SceneCall::EstateCovenantRequest => queued(frame.estate_covenant_request(agent)),
        SceneCall::SetRegionTerrain(_) => {
            // The same routing again for Q622's `setregionterrain`: the water
            // write mutates the one `RegionSettings` object the other three
            // paths carry, so it queues onto the same worker.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::RefreshMapVisibility => {
            // The login-scene closure routes this call behind the estate gate
            // before it reaches the frame; the arm keeps the match exhaustive
            // and refuses if it is reached directly, where the gate has not
            // run.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::BakeTerrain => {
            // The same routing for Q739's `terrain`/`bake`: the packet's
            // gate (LLClientView.cs 11236) and the handler's owner gate
            // (TerrainModule.cs 1551) run in the login-scene closure, which
            // this dispatcher does not carry. The arm keeps the match
            // exhaustive and refuses if it is reached directly, where
            // neither gate has run and the bake would write unasked.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        // `RequestRegionInfo` (141, Q714) reaches the frame directly, with no
        // gate ahead of it. `HandleRequestRegionInfo`
        // (`LLClientView.cs` 11352-11356) invokes `OnRegionInfoRequest` and
        // `HandleRegionInfoRequest` (`EstateManagementModule.cs` 1894-1920)
        // reads no permission, so unlike the (260) methods above there is no
        // `CanIssueEstateCommand` to run and nothing for the login-scene
        // closure to intercept. The frame answers with one `RegionInfo` packet
        // to the viewer who asked.
        SceneCall::RequestRegionInfo => queued(frame.request_region_info(agent)),
        SceneCall::SetRegionDebug(_) => {
            // The login-scene closure routes this call too (Q741): it needs
            // the staff gate and the commands module's presence, which this
            // dispatcher does not carry. The arm keeps the match exhaustive
            // and refuses if it is reached directly, where neither is in hand.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        SceneCall::CommitEstateTerrainTexture => {
            // `HandleCommitEstateTerrainTextureRequest`
            // (EstateManagementModule.cs 715–718) is the pin's empty handler:
            // its one line is the commented-out `sendRegionHandshakeToAll()`
            // (717), so a commit changes no setting and resends no handshake
            // (Q623, P5.18d). The case carries no estate gate
            // (LLClientView.cs 11092–11094), so unlike the gated terrain writes
            // and `refreshmapvisibility` above the login-scene closure does not
            // route this call and this arm is the handler: it answers without
            // touching the frame, as the empty handler does.
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        }
        SceneCall::EstateAccessDelta(_) => {
            // The login-scene closure routes this call to the estate delta
            // handler before it reaches the frame (Q617); the arm keeps the
            // match exhaustive and refuses if it is reached directly, where
            // the gate and the manager list are not in hand.
            SceneAnswer::Ready(Err(SceneRefused))
        }
        // `HandleSoundTrigger` (`LLClientView.cs` 9516–9525) invokes
        // `OnSoundTrigger` with the circuit's agent id as the owner, the
        // object and the parent, so all three are this agent. The packet's own
        // three ids are never read.
        SceneCall::SoundTrigger {
            sound_id,
            gain,
            position,
            handle,
        } => queued(frame.trigger_sound(ferroan_scene::sound::TriggerSound {
            sound_id,
            owner_id: agent,
            object_id: agent,
            parent_id: agent,
            gain: f64::from(gain),
            position,
            handle,
        })),
    }
}

fn flag_of(update: FlagUpdate) -> ferroan_scene::PrimFlagEdit {
    ferroan_scene::PrimFlagEdit::Flags {
        local_id: update.local_id,
        use_physics: update.use_physics,
        temporary: update.temporary,
        phantom: update.phantom,
        extra: update.extra.map(extra_of),
    }
}

fn extra_of(extra: ExtraPhysicsUpdate) -> ferroan_scene::ExtraPhysics {
    ferroan_scene::ExtraPhysics {
        shape_type: extra.shape_type,
        density: extra.density,
        friction: extra.friction,
        restitution: extra.restitution,
        gravity_multiplier: extra.gravity_multiplier,
    }
}

/// God and the permission gate are decided on the frame. These two fields are placeholders.
fn permissions_of(edits: Vec<PermissionUpdate>) -> Vec<ferroan_scene::PrimFlagEdit> {
    edits
        .into_iter()
        .map(|edit| ferroan_scene::PrimFlagEdit::Permissions {
            local_id: edit.local_id,
            field: edit.field,
            set: edit.set,
            mask: edit.mask,
            god: false,
            can_change: false,
        })
        .collect()
}

fn appearances_of(edits: Vec<AppearanceUpdate>) -> Vec<ferroan_scene::AppearanceEdit> {
    edits
        .into_iter()
        .map(|edit| match edit {
            AppearanceUpdate::Texture { local_id, bytes } => {
                ferroan_scene::AppearanceEdit::Texture { local_id, bytes }
            }
            AppearanceUpdate::Shape { local_id, fields } => ferroan_scene::AppearanceEdit::Shape {
                local_id,
                fields: shape_of(fields),
            },
            AppearanceUpdate::Extra {
                local_id,
                kind,
                in_use,
                data,
            } => ferroan_scene::AppearanceEdit::Extra {
                local_id,
                kind,
                in_use,
                data,
            },
            AppearanceUpdate::Click { local_id, action } => {
                ferroan_scene::AppearanceEdit::Click { local_id, action }
            }
            AppearanceUpdate::Material { local_id, material } => {
                ferroan_scene::AppearanceEdit::Material { local_id, material }
            }
        })
        .collect()
}

fn shape_of(fields: ShapeUpdate) -> ferroan_scene::ShapeFields {
    ferroan_scene::ShapeFields {
        path_begin: fields.path_begin,
        path_end: fields.path_end,
        path_scale_x: fields.path_scale_x,
        path_scale_y: fields.path_scale_y,
        path_shear_x: fields.path_shear_x,
        path_shear_y: fields.path_shear_y,
        path_skew: fields.path_skew,
        profile_begin: fields.profile_begin,
        profile_end: fields.profile_end,
        path_curve: fields.path_curve,
        profile_curve: fields.profile_curve,
        profile_hollow: fields.profile_hollow,
        path_radius_offset: fields.path_radius_offset,
        path_revolutions: fields.path_revolutions,
        path_taper_x: fields.path_taper_x,
        path_taper_y: fields.path_taper_y,
        path_twist: fields.path_twist,
        path_twist_begin: fields.path_twist_begin,
    }
}

fn edits_of(edits: Vec<ObjectEdit>) -> Vec<ferroan_scene::PrimEdit> {
    edits
        .into_iter()
        .map(|edit| ferroan_scene::PrimEdit {
            local_id: edit.local_id,
            kind: edit.kind,
            data: edit.data,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
async fn dispatch_circuits(
    circuit: CircuitServer,
    config: RegionConfig,
    terrain: Option<Arc<TerrainFrame>>,
    agents: mpsc::Receiver<AcceptedAgent>,
    stop: watch::Receiver<bool>,
    started: Arc<StartGate>,
    hop: HopEnv,
    // Shared with the admission gate: the level cache and the estate store.
    staff: StaffGate,
    // The region's write queue (Q616, Q621): the (260) setregioninfo method,
    // the two (260) terrain methods and the DispatchRegionInfo cap share one
    // worker, because all of them mutate the one `RegionSettings` object.
    region_writes: mpsc::Sender<ferroan_region::region_info_write::RegionWriteJob>,
    // The cap registry, for the requesting viewer's terrain-PBR flag
    // (`EstateManagementModule.cs` 640) on the (260) terrain write.
    caps: CapsRegistry,
) -> Result<(), GridError> {
    circuit.enable_chat();
    // UserManagementModule: names from the account service, then GridUser.
    // Creator names are inserted into this same cache.
    let grid_names: Arc<dyn NameSource> = ferroan_region::names::GridNames::new(
        &config.user_account_server_uri,
        config.scope_id,
        &config.grid_user_server_uri,
        config.grid_home.clone(),
    );
    let names = ferroan_client::RegionNames::start(Arc::clone(&grid_names));
    circuit.install_names(names.clone());
    // WorldMapModule and MapSearchModule: a map click's rectangle and a map
    // name search go to the grid service, and the blocks come back on the Land
    // category with the search's alert on Task. One worker serves every
    // agent's blocks; a second answers the searches, as the pin's two
    // execution contexts do.
    circuit.install_world_map(ferroan_client::WorldMap::start(
        ferroan_region::world_map::GridMapBlocks::new(&config),
        ferroan_region::world_map::GridMapNames::new(&config),
        config.scope_id,
        config.name.clone(),
    ));
    let owners = ferroan_region::owners::RegionOwners::new(&config, names);
    // GroupsModule: a 386 `AgentDataUpdateRequest` is answered from the group
    // connector and the account service, not the frame. With the module off —
    // the shipped config — the bridge answers no group and no 387 goes out.
    let groups = config.groups.clone();
    if let Some(frame) = terrain.as_ref() {
        let frame = Arc::clone(frame);
        // The (260) write's gate and capacity, copied out before `staff` and
        // `config` move into the dispatch context below.
        let estate_gate = staff.clone();
        let capacity = config.agent_capacity;
        let terrain_caps = caps;
        // The commands module's presence for the (260) `setregiondebug`
        // request (Q741), resolved from `[Modules]` at startup and copied out
        // for the same reason.
        let scene_commands = config.scene_commands_module;
        circuit.set_login_scene(Arc::new(move |agent, call| {
            if let SceneCall::AgentDataUpdateRequest = call {
                return agent_data_update(groups.clone(), Arc::clone(&grid_names), agent);
            }
            if let SceneCall::SetRegionInfo(write) = call {
                return set_region_info_write(
                    region_writes.clone(),
                    estate_gate.clone(),
                    capacity,
                    agent,
                    write,
                );
            }
            // Q621: the two terrain methods join the same queue and worker.
            // The gate is the pin's `CanIssueEstateCommand` at 11057 and
            // 11075, before the `foreach`, and the texture write's set comes
            // from the requesting viewer's flag (640).
            if let SceneCall::SetTerrainTextures(textures) = call {
                return set_terrain_textures(
                    region_writes.clone(),
                    estate_gate.clone(),
                    &terrain_caps,
                    agent,
                    textures,
                );
            }
            if let SceneCall::SetTerrainHeights(heights) = call {
                return set_terrain_heights(
                    region_writes.clone(),
                    estate_gate.clone(),
                    agent,
                    heights,
                );
            }
            // Q724: `estatechangecovenantid` joins the same queue and worker.
            // The gate is the pin's `CanIssueEstateCommand` at 11138, before
            // the `foreach`, and the stamp is the pin's
            // `Util.UnixTimeSinceEpoch()` taken once for the packet.
            if let SceneCall::ChangeEstateCovenant(ids) = call {
                return change_estate_covenant(
                    region_writes.clone(),
                    estate_gate.clone(),
                    agent,
                    ids,
                );
            }
            // Q622: `setregionterrain` joins the same queue and worker. The
            // gate is the pin's `CanIssueEstateCommand` at 11096, before the
            // length check and the conversions.
            if let SceneCall::SetRegionTerrain(terrain) = call {
                return set_region_terrain_write(
                    region_writes.clone(),
                    estate_gate.clone(),
                    agent,
                    terrain,
                );
            }
            if let SceneCall::RefreshMapVisibility = call {
                return map_visibility_refresh(&frame, estate_gate.clone(), agent);
            }
            // Q739: `terrain`/`bake` joins the same routed calls. The
            // packet's gate is the pin's `CanIssueEstateCommand` at 11236
            // and the handler's is the owner-flag ask at
            // `TerrainModule.cs` 1551; both run here, where the staff state
            // lives, before the frame sees the call.
            if let SceneCall::BakeTerrain = call {
                return bake_terrain(&frame, estate_gate.clone(), agent);
            }
            if let SceneCall::SetRegionDebug(debug) = call {
                return set_region_debug(&frame, &estate_gate, scene_commands, agent, debug);
            }
            if let SceneCall::EstateInfoRequest { .. } = call
                // `LLClientView.cs` 11024–11029: the `getinfo` case asks
                // `CanIssueEstateCommand` at 11025 before it raises
                // `OnDetailedEstateDataRequest`, and returns at 11029 either
                // way, so a client that may not issue estate commands gets no
                // reply and no alert — the check and the silent return the
                // `setregioninfo` case makes at 11031 and 11040, and the
                // answer `set_region_info_write` gives a refusal it queues
                // nothing for.
                && !estate_gate.can_issue_estate_command(agent)
            {
                return SceneAnswer::Ready(Ok(SceneReply::Applied));
            }
            if let SceneCall::EstateAccessDelta(delta) = call {
                return estate_access_delta(&frame, estate_gate.clone(), agent, delta);
            }
            scene_call(&frame, agent, call)
        }));
    }
    let ctx = DispatchCtx {
        circuit,
        clients: LifecycleClients {
            grid_user: GridUserClient::new(&config.grid_user_server_uri),
            presence: PresenceClient::new(&config.presence_server_uri),
        },
        config,
        terrain,
        stop: stop.clone(),
        started,
        hop,
        owners,
        staff,
    };
    tracing::debug!(
        alias = ctx.owners.alias_enabled(),
        "owner lookups follow the region's account, groups and alias connectors"
    );
    dispatch(agents, stop, DISPATCH_CAPACITY, |mut agent, stopping| {
        let ctx = ctx.clone();
        async move {
            agent.wait_for_predecessor().await;
            ctx.started.count.fetch_add(1, Ordering::Release);
            let hold = {
                let mut gate = ctx
                    .started
                    .hold
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner());
                let now = ctx.started.count.load(Ordering::Acquire);
                match gate.take() {
                    Some((count, hold)) if now == count => Some(hold),
                    other => {
                        *gate = other;
                        None
                    }
                }
            };
            if let Some(hold) = hold {
                let _ = hold.await;
            }
            if stopping
                || *ctx.stop.borrow()
                || ctx.stop.has_changed().is_err()
                || !agent.is_current()
            {
                // The HTTP accept may already have seated this generation.
                // This branch never reaches `ForgetPresence`.
                if let Some(frame) = ctx.terrain.as_ref() {
                    match frame.remove_owned(agent.expect.agent_id, agent.generation()) {
                        Ok(pending) => {
                            let _ = pending.wait().await;
                        }
                        Err(error) => {
                            tracing::debug!(
                                "ferroan-region: skipped presence was not removed: {error}"
                            );
                        }
                    }
                }
                let position = agent.start_pos;
                settle(
                    &ctx.clients.grid_user,
                    &ctx.clients.presence,
                    &ctx.config,
                    agent,
                    false,
                    position,
                    [0.0; 3],
                )
                .await;
            } else {
                serve_agent(ctx, agent).await;
            }
        }
    })
    .await;
    Ok(())
}

/// Reap completions even when admission is idle. Dropping the set aborts its tasks.
/// Closing admission drains every reserved generation before shutdown returns.
async fn dispatch<T, F, R>(
    mut agents: mpsc::Receiver<T>,
    mut stop: watch::Receiver<bool>,
    capacity: usize,
    serve: impl Fn(T, bool) -> F,
) where
    F: Future<Output = R> + Send + 'static,
    R: Send + 'static,
{
    let mut running = JoinSet::new();
    let mut stopping = *stop.borrow();
    if stopping {
        agents.close();
    }
    loop {
        tokio::select! {
            biased;
            changed = stop.changed(), if !stopping => {
                if changed.is_err() || *stop.borrow() {
                    stopping = true;
                    agents.close();
                }
            }
            Some(result) = running.join_next(), if !running.is_empty() => {
                if let Err(error) = result { tracing::error!("circuit task ended: {error}"); }
            }
            next = agents.recv(), if running.len() < capacity => {
                let Some(agent) = next else { break };
                running.spawn(serve(agent, stopping));
            }
        }
    }
    while let Some(result) = running.join_next().await {
        if let Err(error) = result {
            tracing::error!("circuit task ended: {error}");
        }
    }
}

/// How many movement-complete events one circuit may queue for the region's
/// Hypergrid arrival listener before a full channel drops one. A dropped
/// firing costs nothing the pin would have delivered: the wiring holds its
/// fetch back while the forward delivers nothing (`hg_arrival.rs`'s
/// `FORWARD_DELIVERS`), so no firing consumes, and once the fetch runs again
/// the rows a dropped firing would have answered stay for a later arrival,
/// because the service deletes only inside a `GetMessages` that answers them
/// (`OfflineIMService.cs` 116–117). The UDP loop never waits on the listener,
/// and the drop carries the `region.movement-listener` readout
/// (`docs/limits/region.movement-listener.md`).
const MOVEMENT_LISTENER_DEPTH: usize = 4;

async fn serve_agent(ctx: DispatchCtx, mut agent: AcceptedAgent) {
    let DispatchCtx {
        circuit,
        config,
        terrain,
        mut stop,
        clients,
        hop,
        staff,
        ..
    } = ctx;
    let LifecycleClients {
        grid_user,
        presence,
    } = clients;
    // The guard goes first so even an early return or a panic removes the presence.
    let forget = ForgetPresence::new(terrain.clone(), agent.expect.agent_id, agent.generation());
    let mut root_arrived = false;
    let view_child = agent.return_slot.is_view();
    let already_stopped = *stop.borrow_and_update();
    let (position, land, members, group_powers) = if already_stopped {
        (agent.start_pos, Vec::new(), BTreeSet::new(), HashMap::new())
    } else {
        // RefreshGroupMembership runs in the ScenePresence constructor, before
        // the viewer connects. A transport error leaves the map empty: the
        // overlay still goes out, and every group cell reads as non-member.
        let frame = terrain.as_deref();
        let ((position, land), memberships) = tokio::join!(
            terrain_login(frame, agent.start_pos, !view_child),
            config.groups.memberships(agent.expect.agent_id),
        );
        let group_powers = match memberships {
            Ok(rows) => rows.into_iter().collect(),
            Err(error) => {
                tracing::error!("ferroan-region: group membership lookup failed: {error}");
                HashMap::new()
            }
        };
        let members = group_powers.keys().copied().collect();
        (position, land, members, group_powers)
    };
    // Logout reports this. It starts as the login position and follows a local landing.
    let landed = Arc::new(Mutex::new(position));
    // `LLClientView.IsActive`: the frame sends minimap dots only once the
    // viewer's `UseCircuitCode` has opened the circuit.
    let circuit_open = Arc::new(std::sync::atomic::AtomicBool::new(false));
    if !already_stopped {
        let mut avatar = ferroan_region::avatar::load(
            &config.avatar_server_uri,
            agent.expect.agent_id,
            &agent.first_name,
            &agent.last_name,
        )
        .await;
        let expect = agent.expect;
        let half_height = avatar.height / 2.0;
        let mut arrival = config.arrival(position);
        arrival.land = land;
        arrival.teleport_flags = agent.teleport_flags;
        arrival.crossing_flags = 0;
        // `sendClientInitialLandInfo` → `SendParcelOverlay` reads the live
        // `LandData`, so the overlay is built on the frame thread from the map
        // the frame holds now: a parcel edit this region made replaces that
        // map, and the load-time handle would send the startup copy (Q647).
        // The frame answers every request after the inbound posts before it,
        // so an edit stored before this arrival is already in the map it
        // reads. A frame that cannot answer sends none, as a region with no
        // map does, and says so.
        let packets = match terrain.as_deref() {
            Some(frame) => {
                match frame.arrival_overlay(
                    expect.agent_id,
                    position,
                    agent.return_slot.is_child(),
                    &members,
                ) {
                    Ok(pending) => match pending.wait().await {
                        Ok(packets) => packets,
                        Err(error) => {
                            tracing::warn!(
                                "ferroan-region: the arrival overlay was not built: {error}"
                            );
                            Vec::new()
                        }
                    },
                    Err(error) => {
                        tracing::warn!(
                            "ferroan-region: the arrival overlay was not built: {error}"
                        );
                        Vec::new()
                    }
                }
            }
            None => Vec::new(),
        };
        arrival.overlay = overlay_chunks(packets);
        // `GodController`'s initial `IsViewerUIGod`, built at the same point
        // as the C# presence (`ScenePresence.cs` 1208–1218). The account
        // lookup runs for every grid-god candidate, estate staff included,
        // as C# fetches the account for every presence, and shares the
        // admission cache; a failure reads as no level.
        let god_level = staff.god_level(expect.agent_id).await;
        let viewer_god = staff.viewer_ui_god(expect.agent_id, god_level);
        // The owner and the frame use the same region id space, even if attach fails.
        let attached = if let Some(frame) = terrain.as_deref() {
            let feed = frame.new_feed();
            let link = ferroan_scene::ViewerLink {
                feed: Arc::clone(&feed),
                seeds_sent: Arc::clone(&agent.seeds_sent),
                circuit_open: Arc::clone(&circuit_open),
                teleport_flags: agent.teleport_flags,
                look: Arc::new(ferroan_scene::AvatarLook {
                    first_name: avatar.first_name.clone(),
                    last_name: avatar.last_name.clone(),
                    title: avatar.title.clone(),
                    visual_params: avatar.visual_params.clone(),
                    texture: avatar.texture.clone(),
                    height: avatar.height,
                    hover: avatar.hover,
                }),
                rights: ferroan_scene::DeleteRights {
                    groups: group_powers.clone(),
                    ..ferroan_scene::DeleteRights::default()
                },
                viewer_god,
            };
            let attached = match frame.attach(expect.agent_id, link) {
                Ok(pending) => pending.wait().await.ok(),
                Err(_) => None,
            };
            if attached.is_some() {
                let events = {
                    let hop = hop.clone();
                    let viewer = expect.agent_id;
                    Arc::new(move |element: &[u8]| hop.enqueue_event(viewer, element))
                        as Arc<dyn Fn(&[u8]) + Send + Sync>
                };
                arrival.updates = Some(ferroan_client::EntityFeed {
                    wake: feed.wake(),
                    updates: Arc::new(SceneFeed {
                        viewer: expect.agent_id,
                        object_animations: Arc::clone(&agent.object_animations),
                        supports_pbr: Arc::clone(&agent.supports_pbr),
                        viewer_objects_cache: config.viewer_objects_cache,
                        feed,
                        region_handle: arrival.region_handle,
                        events: Some(events),
                    }),
                });
            }
            attached
        } else {
            None
        };
        avatar.local_id = attached.unwrap_or_else(|| {
            // The production region always has a frame. Isolated circuit tests can omit it.
            terrain
                .as_deref()
                .map_or(1, TerrainFrame::allocate_local_id)
        });
        arrival.avatar = Some(avatar);
        if let Some(appearance) = &agent.appearance {
            arrival.bake = Some(ferroan_region::simulation_client::seated_bake(appearance));
        }
        // TeleportAgentWithinRegion. Godlike needs a cached user level, so it
        // stays off. The frame owns the landing and IsFlying. A handle this
        // grid does not know gets the not-found packet and one offline map
        // block. An in-view hop demotes this root and keeps the caps and the
        // circuit. SendLocalTeleport's queue is the circuit's.
        arrival.teleport = Some(ferroan_client::TeleportRegion {
            world_x: config.location[0].wrapping_mul(256),
            world_y: config.location[1].wrapping_mul(256),
            size_x: config.size[0] as f32,
            size_y: config.size[1] as f32,
            default_landing: [128.0, 128.0, 30.0],
            half_height,
            allow_movement: true,
            godlike: false,
            position: Arc::clone(&landed),
        });
        arrival.return_slot = Some(agent.return_slot.clone());
        let mut promotions = agent.return_slot.take_promotions();
        // The region's Hypergrid arrival listener (`hg_arrival.rs`), armed
        // only while the connector's load gate is open: the pin's connector
        // subscribes its handler per client only when the module loaded
        // (`GroupsServiceHGConnectorModule.cs` 105, 160–163). The circuit
        // raises one event per `CompleteAgentMovement` packet whose circuit
        // code matches, with no root-or-child guard and no dedup, as the pin
        // raises `OnCompleteMovementToRegion` (`LLClientView.cs` 9456–9463).
        let mut movement_listener = if config.hg_arrival.active() {
            let (sender, receiver) = mpsc::channel(MOVEMENT_LISTENER_DEPTH);
            arrival.movement = Some(sender);
            Some(receiver)
        } else {
            None
        };
        // A different session already staged the previous root's children.
        // The closes go out on a separate task with the old session id.
        // This login does not wait on them.
        hop.close_staged(expect.agent_id).await;
        arrival.source_hop = Some(hop.install(HopLogin {
            agent_id: expect.agent_id,
            session_id: expect.session_id,
            secure_session_id: agent.secure_session_id,
            circuit_code: expect.circuit_code,
            caps_path: agent.caps_path.clone(),
            first_name: agent.first_name.clone(),
            last_name: agent.last_name.clone(),
            viewer: agent.viewer.clone(),
            channel: agent.channel.clone(),
            mac: agent.mac.clone(),
            id0: agent.id0.clone(),
            service_urls: agent.service_urls.clone(),
            appearance: agent.appearance.clone(),
        }));
        let (report, mut report_ready) = oneshot::channel();
        let (opened, mut opening) = oneshot::channel();
        let (close_tx, close_rx) = oneshot::channel();
        // Scene.CacheUserName. CreateAgent's service URLs are not kept, so
        // every arrival is a resident of this grid, as an empty HomeURI is.
        circuit.cache_arrival_name(expect.agent_id, &agent.first_name, &agent.last_name);
        circuit.attach_chat(
            expect.agent_id,
            format!("{} {}", agent.first_name, agent.last_name),
            position,
            agent.generation(),
        );
        if view_child && let Some(frame) = terrain.as_deref() {
            // After the chat pose on the same queue, so a login hold cannot
            // remain. The HTTP accept already seated this child; this one
            // keeps the posted start if that pose has not run yet.
            let posted = ferroan_scene::Presence {
                position,
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                control_flags: 0,
                draw_distance: agent.start_far,
            };
            let seated = match frame.seat_view_child(expect.agent_id, posted, agent.generation()) {
                Ok(pending) => pending.wait().await,
                Err(error) => Err(error),
            };
            if let Err(error) = seated {
                tracing::debug!("ferroan-region: view child was not seated: {error}");
            }
        }
        let serving = circuit.serve_login(expect, arrival, report, opened, close_rx);
        tokio::pin!(serving);
        let mut close_tx = Some(close_tx);
        let mut reported = false;
        let mut connected = false;
        let deadline = agent.accepted_at + config.login_connect_wait;
        loop {
            tokio::select! {
                biased;
                result = stop.changed() => {
                    if result.is_err() || *stop.borrow() {
                        // Scene.Close kicks a connected viewer. An unopened
                        // login is dropped with no DisableSimulator.
                        if connected && let Some(tx) = close_tx.take() {
                            let _ = tx.send(CircuitStop::Shutdown);
                            match (&mut serving).await {
                                Ok(()) => tracing::info!("ferroan-region: LogoutReply sent"),
                                Err(error) => {
                                    tracing::error!("ferroan-region: circuit ended: {error}")
                                }
                            }
                        }
                        break;
                    }
                }
                kind = agent.replaced() => {
                    match kind {
                        CircuitStop::Quiet => {
                            tracing::info!("ferroan-region: CloseAgent closed the circuit")
                        }
                        CircuitStop::Disable | CircuitStop::Shutdown => {
                            tracing::info!("ferroan-region: circuit replaced by a new login")
                        }
                    }
                    if let Some(tx) = close_tx.take() {
                        let _ = tx.send(kind);
                    }
                    match (&mut serving).await {
                        Ok(()) => tracing::info!("ferroan-region: LogoutReply sent"),
                        Err(error) => tracing::error!("ferroan-region: circuit ended: {error}"),
                    }
                    break;
                }
                _ = &mut opening, if !connected => {
                    connected = true;
                    circuit_open.store(true, std::sync::atomic::Ordering::Release);
                }
                _ = tokio::time::sleep_until(deadline), if !connected && !config.login_connect_wait.is_zero() => {
                    tracing::error!("ferroan-region: login viewer did not connect before its deadline");
                    break;
                }
                report = &mut report_ready, if !reported => {
                    reported = true;
                    if let Ok(report) = report {
                        // A view child completes movement without becoming root.
                        // The oneshot still completes so the circuit cannot hang.
                        if !agent.return_slot.is_view() {
                            root_arrived = true;
                        }
                        // C# runs movement callbacks separately from ping,
                        // ACK and resend handling. Keep polling UDP during
                        // HTTP, but defer cancellation until writes finish.
                        let reporting = async {
                            let _guard = agent.lock_lifecycle().await;
                            if agent.is_current() && !agent.return_slot.is_view() {
                                agent.mark_root();
                                notify_root_arrival(&grid_user, &presence, &config, &agent, position).await;
                            }
                        };
                        tokio::pin!(reporting);
                        let ended = tokio::select! {
                            _ = &mut reporting => None,
                            result = &mut serving => {
                                // A logout or timeout cannot cancel a write
                                // which could otherwise race its cleanup.
                                reporting.await;
                                Some(result)
                            }
                        };
                        report.complete();
                        if let Some(result) = ended {
                            match result {
                                Ok(()) => tracing::info!("ferroan-region: LogoutReply sent"),
                                Err(error) => tracing::error!("ferroan-region: circuit ended: {error}"),
                            }
                            break;
                        }
                    }
                }
                promoted = async {
                    match promotions.as_mut() {
                        Some(incoming) => incoming.recv().await,
                        None => std::future::pending().await,
                    }
                }, if promotions.is_some() => {
                    let Some(token) = promoted else {
                        promotions = None;
                        continue;
                    };
                    // The parked circuit already consumed the login signal.
                    // This one makes the child root again, then the circuit
                    // sends AgentMovementComplete. A view child does not.
                    if !agent.return_slot.is_view() {
                        root_arrived = true;
                    }
                    let position = token.position;
                    *landed.lock().unwrap_or_else(|poison| poison.into_inner()) = position;
                    let reporting = async {
                        let _guard = agent.lock_lifecycle().await;
                        if agent.is_current() && !agent.return_slot.is_view() {
                            agent.mark_root();
                            if let Some(callback) = agent.return_slot.take_callback() {
                                tokio::spawn(release_callback(callback));
                            }
                            notify_root_arrival(
                                &grid_user,
                                &presence,
                                &config,
                                &agent,
                                position,
                            )
                            .await;
                        }
                    };
                    tokio::pin!(reporting);
                    let ended = tokio::select! {
                        _ = &mut reporting => None,
                        result = &mut serving => {
                            reporting.await;
                            Some(result)
                        }
                    };
                    token.complete();
                    if let Some(result) = ended {
                        match result {
                            Ok(()) => tracing::info!("ferroan-region: LogoutReply sent"),
                            Err(error) => {
                                tracing::error!("ferroan-region: circuit ended: {error}")
                            }
                        }
                        break;
                    }
                }
                event = async {
                    match movement_listener.as_mut() {
                        Some(listener) => listener.recv().await,
                        None => std::future::pending().await,
                    }
                }, if movement_listener.is_some() => {
                    if event.is_none() {
                        // The circuit ended and took its sender with it.
                        movement_listener = None;
                        continue;
                    }
                    // The pin raises the handler for this packet
                    // (`LLClientView.cs` 9456–9463). The wiring runs to
                    // completion before the circuit is dropped, as the
                    // root-arrival arm does for its service work; what it runs
                    // today is the gates and the hold-back, and the report or
                    // its absence is logged inside the wiring.
                    let firing = async {
                        use ferroan_region::hg_arrival::ArrivalOutcome;
                        let outcome = config
                            .hg_arrival
                            .on_movement_complete(
                                terrain.as_deref(),
                                agent.expect.agent_id,
                                agent.teleport_flags,
                            )
                            .await;
                        // The wiring logs the two branches that reach the
                        // service or would have reached it (`FetchHeld`,
                        // `FetchFailed`), and when the fetch runs it logs the
                        // count it forwarded; a firing that stopped before
                        // them says why here, so a closed gate is told apart
                        // from a wiring that never ran. The three stops are
                        // named rather than caught: a catch-all would also
                        // bind `Fetched`, whose forwarding the wiring has
                        // already logged, and that firing would carry a
                        // second line denying the first. `Fetched` cannot
                        // arrive while `FORWARD_DELIVERS` is false, and the
                        // row that turns it owns this arm's next change.
                        match outcome {
                            ArrivalOutcome::FetchHeld | ArrivalOutcome::FetchFailed => {}
                            stopped @ (
                                ArrivalOutcome::ConnectorClosed
                                | ArrivalOutcome::NoSeat
                                | ArrivalOutcome::GateClosed
                            ) => tracing::debug!(
                                "ferroan-region: the Hypergrid arrival ran no handler for {}: {stopped:?}",
                                agent.expect.agent_id
                            ),
                            // The fetch ran and the core forwarded it, and the
                            // wiring logged the count and each message's own
                            // report, so this arm adds no line.
                            ArrivalOutcome::Fetched(_) => {}
                        }
                    };
                    tokio::pin!(firing);
                    let ended = tokio::select! {
                        _ = &mut firing => None,
                        result = &mut serving => {
                            firing.await;
                            Some(result)
                        }
                    };
                    if let Some(result) = ended {
                        match result {
                            Ok(()) => tracing::info!("ferroan-region: LogoutReply sent"),
                            Err(error) => {
                                tracing::error!("ferroan-region: circuit ended: {error}")
                            }
                        }
                        break;
                    }
                }
                result = &mut serving => {
                    match result {
                        Ok(()) if agent.still_root() => {
                            tracing::info!("ferroan-region: LogoutReply sent")
                        }
                        Ok(()) => tracing::info!("ferroan-region: circuit closed"),
                        Err(error) => tracing::error!("ferroan-region: circuit ended: {error}"),
                    }
                    break;
                }
            }
        }
    }
    // The serve is over: the presence leaves the frame, so nothing reads a
    // ghost and a later login of this agent posts a fresh pose and filter.
    // A same-agent replacement waits for this generation to finish cleanup
    // before it posts to the frame.
    let leaving = forget.finish().await;
    // The reply is already out. Close the neighbour child before the harness
    // stops the proxy, the same moment a root logout closes known children.
    if agent.still_root() {
        hop.close_open_child(agent.expect.agent_id, agent.expect.session_id)
            .await;
    }
    // The circuit that was replaced drains the same list when it ends first.
    // The sends do not hold this cleanup. Abort and await this circuit's
    // admission tasks before this take: a cancelled admission stages its
    // close when the guard drops, and an earlier take leaves it in the book.
    hop.abort_admissions(agent.expect.agent_id).await;
    hop.close_staged(agent.expect.agent_id).await;
    // ActivityDetector reads AbsolutePosition and Lookat when the connection
    // closes: the walked position and the flattened camera at axis. Without
    // a frame record, the login or landing position and a zero look.
    let (logout_position, logout_look) = match leaving {
        Some(leaving) => (leaving.position, leaving.look_at),
        None => (
            *landed.lock().unwrap_or_else(|poison| poison.into_inner()),
            [0.0; 3],
        ),
    };
    // A far hop, a demoted child and a child that never rooted leave Presence
    // where it is. Failed login is a ViaLogin session that never rooted. A
    // root that was still root when another Presence session replaced it
    // still logs that session out. A demoted or departed generation does not.
    settle(
        &grid_user,
        &presence,
        &config,
        agent,
        root_arrived,
        logout_position,
        logout_look,
    )
    .await;
}

/// `ObjectPhysicsProperties` for one signed-in viewer.
type PhysicsEvents = Arc<dyn Fn(&[u8]) + Send + Sync>;

/// One viewer's frame feed, as the circuit drains it.
struct SceneFeed {
    object_animations: Arc<std::sync::atomic::AtomicBool>,
    supports_pbr: Arc<std::sync::atomic::AtomicBool>,
    /// `[ClientStack.LindenUDP] SupportViewerObjectsCache`. Handshake flags
    /// do not choose compressed blocks. They choose probes at `SendInitialData`.
    viewer_objects_cache: bool,
    viewer: Uuid,
    feed: Arc<ferroan_scene::terse::ViewerFeed>,
    region_handle: u64,
    /// Absent in tests that never select an object.
    events: Option<PhysicsEvents>,
}

impl ferroan_client::EntityUpdates for SceneFeed {
    fn has_updates(&self) -> bool {
        self.feed.has_updates()
    }

    fn take_updates(&self, batch: &mut ferroan_client::TaskBatch) {
        use ferroan_scene::terse::ViewerUpdate;
        let supports_animations = self
            .object_animations
            .load(std::sync::atomic::Ordering::Acquire);
        // One `ProcessEntityUpdates` pass. `m_killRecord` starts empty.
        self.feed.begin_update_pass();
        let pbr = self.supports_pbr.load(std::sync::atomic::Ordering::Acquire);
        let viewer = self.viewer;
        // One pass of what is already queued. The rez follow-up is a later
        // frame, so it cannot merge into the block this pass is still filling.
        self.feed.drain_pass(
            supports_animations,
            batch,
            ferroan_client::TaskBatch::accepts,
            |batch, update| match update {
                ViewerUpdate::Terse(block) => batch.push_terse(&block),
                ViewerUpdate::PrimTerse {
                    block,
                    texture_entry,
                } => batch.push_terse_with_texture(&block, &texture_entry),
                ViewerUpdate::Kill { local_id } => batch.note_kill(local_id),
                ViewerUpdate::Probe {
                    local_id,
                    crc,
                    flags,
                } => batch.push_probe(local_id, crc, flags),
                ViewerUpdate::Full {
                    update,
                    animations,
                    animation_count,
                    part,
                    queued,
                    cachable,
                } => {
                    // An animations-only word (Q477): the pin's
                    // `SendEntityUpdate` masks a word with no full-update
                    // bit to None (`LLClientView.cs` 5239-5244), so no
                    // entity update rides it — only the dequeue reservation
                    // (5196-5203, charged before the packet is chosen and
                    // kept when the packet is skipped) and the
                    // `ObjectAnimation` body, which the root's mesh-flags
                    // entry and the viewer's support gate (5698-5700). The
                    // branch runs before the update block is read: the
                    // packet does not depend on the part's block, even a
                    // refused one.
                    if queued.flags & ferroan_scene::FULL_UPDATE == 0 {
                        batch.push_animation_reservation(animation_count);
                        if let Some(anims) = animations.as_deref() {
                            let listed: Vec<(uuid::Uuid, i32)> =
                                anims.iter().map(|anim| (anim.id, anim.sequence)).collect();
                            batch.push_animation(ferroan_client::object_animation_payload(
                                part.uuid, &listed,
                            ));
                        }
                        if pbr && queued.flags & ferroan_scene::MATERIAL_OVR != 0 {
                            push_part_material(batch, part.as_ref());
                        }
                        return;
                    }
                    let Ok(update) = update.as_ref().as_ref() else {
                        return;
                    };
                    if self.viewer_objects_cache
                        && cachable
                        && let Some((flags, data)) = update.compressed_for(viewer)
                    {
                        // Pin9 subtracts 24 + 20 * count at dequeue, before it
                        // chooses compressed or full output, then may skip the
                        // packet. The count stays when the packet does not.
                        batch.push_compressed(flags, data, part.shape.pcode, animation_count);
                    } else if update.sends_full() {
                        batch.push_full(&update.block_for(viewer), animation_count);
                    } else {
                        return;
                    }
                    if let Some(anims) = animations.as_deref() {
                        let listed: Vec<(uuid::Uuid, i32)> =
                            anims.iter().map(|anim| (anim.id, anim.sequence)).collect();
                        batch.push_animation(ferroan_client::object_animation_payload(
                            part.uuid, &listed,
                        ));
                    }
                    if pbr && queued.flags & ferroan_scene::MATERIAL_OVR != 0 {
                        push_part_material(batch, part.as_ref());
                    }
                }
            },
        );
        // `CancelKill` for groups that re-entered during this pass.
        self.feed.finish_update_pass();
    }

    fn take_land_pass(&self) -> bool {
        self.feed.take_land_pass()
    }

    fn take_wind(&self) -> Option<ferroan_scene::wind::WindPacket> {
        self.feed.take_wind()
    }

    fn take_terrain_patches(&self, max: usize) -> Vec<ferroan_scene::TerrainLayer> {
        self.feed.take_terrain_patches(max)
    }

    fn time_dilation(&self) -> f32 {
        self.feed.time_dilation()
    }

    fn take_properties(&self, budget: i32) -> ferroan_client::PropertySend {
        let drained = self.feed.drain_properties(budget);
        if !drained.physics.is_empty()
            && let Some(events) = &self.events
        {
            events(&ferroan_scene::object_properties::physics_event(
                &drained.physics,
            ));
        }
        ferroan_client::PropertySend {
            objects: ferroan_client::object_property_packets(&drained.objects),
            families: drained.families,
        }
    }

    fn take_avatar_packets(&self, max: usize) -> Vec<ferroan_client::AvatarPacket> {
        let mut out = Vec::new();
        for packet in self.feed.take_avatar_packets(max) {
            match packet {
                ferroan_scene::AvatarPacket::CameraConstraint(plane) => {
                    out.push(ferroan_client::AvatarPacket::camera_constraint(plane));
                }
                ferroan_scene::AvatarPacket::Full(full) => {
                    let wire = avatar_wire(full.agent, full.local_id, &full.look);
                    let live = ferroan_client::LiveAvatar {
                        collision_plane: full.collision_plane,
                        position: full.position,
                        velocity: full.velocity,
                        rotation: full.rotation,
                        parent: full.parent,
                    };
                    out.push(ferroan_client::AvatarPacket::Full(wire.live_update(
                        self.region_handle,
                        &live,
                        self.feed.time_dilation(),
                    )));
                }
                ferroan_scene::AvatarPacket::SitResponse(response) => {
                    out.push(ferroan_client::AvatarPacket::SitResponse(response));
                }
                ferroan_scene::AvatarPacket::Appearance { agent, look } => {
                    out.push(ferroan_client::AvatarPacket::Appearance(
                        avatar_wire(agent, 0, &look).appearance(),
                    ));
                }
                ferroan_scene::AvatarPacket::Animations { agent, animations } => {
                    let set: Vec<ferroan_client::Anim> = animations
                        .iter()
                        .map(|anim| ferroan_client::Anim {
                            animation: anim.animation,
                            object_id: anim.object_id,
                            sequence: anim.sequence,
                        })
                        .collect();
                    out.push(ferroan_client::AvatarPacket::Animation(
                        ferroan_client::avatar_animation(self.viewer, agent, &set),
                    ));
                }
                ferroan_scene::AvatarPacket::Kill(ids) => {
                    out.extend(
                        ferroan_client::kill_packets(&ids)
                            .into_iter()
                            .map(ferroan_client::AvatarPacket::Kill),
                    );
                }
                ferroan_scene::AvatarPacket::Coarse(coarse) => {
                    out.push(ferroan_client::AvatarPacket::Coarse(
                        ferroan_client::coarse_update(
                            &coarse.locations,
                            coarse.you,
                            coarse.prey,
                            &coarse.agents,
                        ),
                    ));
                }
                ferroan_scene::AvatarPacket::Alert(text) => {
                    out.push(ferroan_client::AvatarPacket::Alert(
                        ferroan_client::alert_message(&text),
                    ));
                }
                // `SendAgentAlertMessage` (P3.61, Q181): the viewer's own
                // agent id, the "/" the method prepends, the task category.
                ferroan_scene::AvatarPacket::AgentAlert(text) => {
                    out.push(ferroan_client::AvatarPacket::AgentAlert(
                        ferroan_client::agent_alert(self.viewer, &text, false),
                    ));
                }
                ferroan_scene::AvatarPacket::SimStats(stats) => {
                    out.push(ferroan_client::AvatarPacket::SimStats(stats));
                }
                ferroan_scene::AvatarPacket::CreateUpdate(packet) => {
                    out.push(ferroan_client::AvatarPacket::CreateUpdate(packet));
                }
                ferroan_scene::AvatarPacket::BulkUpdate(packet) => {
                    out.push(ferroan_client::AvatarPacket::BulkUpdate(packet));
                }
                ferroan_scene::AvatarPacket::EconomyData(packet) => {
                    out.push(ferroan_client::AvatarPacket::EconomyData(packet));
                }
                ferroan_scene::AvatarPacket::MoneyBalanceReply(packet) => {
                    out.push(ferroan_client::AvatarPacket::MoneyBalanceReply(packet));
                }
                ferroan_scene::AvatarPacket::InstantMessage(packet) => {
                    out.push(ferroan_client::AvatarPacket::InstantMessage(packet));
                }
                ferroan_scene::AvatarPacket::PayPriceReply(packet) => {
                    out.push(ferroan_client::AvatarPacket::PayPriceReply(packet));
                }
                // The frame already built the packet from the region's live
                // estate and region-settings state; only the circuit's own
                // session is missing, and `take_avatar_packets` stamps it.
                ferroan_scene::AvatarPacket::RegionInfo(packet) => {
                    out.push(ferroan_client::AvatarPacket::RegionInfo(packet));
                }
                // The frame already built this one from the live model too
                // (Q724). It carries no `AgentData`, so unlike `RegionInfo`
                // above there is no session for the circuit to stamp.
                ferroan_scene::AvatarPacket::EstateCovenantReply(packet) => {
                    out.push(ferroan_client::AvatarPacket::EstateCovenantReply(packet));
                }
                // The frame already built the `setaccess` packet from the
                // changed manager list (Q617); only the circuit's own
                // session is missing, and `take_avatar_packets` stamps it.
                ferroan_scene::AvatarPacket::EstateAccessList(packet) => {
                    out.push(ferroan_client::AvatarPacket::EstateAccessList(packet));
                }
                // The frame already built this one, from the region's
                // installed handshake builder and the terrain the write left
                // behind. It carries no `AgentData`, so unlike `RegionInfo`
                // above there is no session for the circuit to stamp (Q621).
                ferroan_scene::AvatarPacket::RegionHandshake(packet) => {
                    out.push(ferroan_client::AvatarPacket::RegionHandshake(packet));
                }
                // The frame already built both parcel media packets from the
                // parcel's stored fields (Q661). Neither carries an
                // `AgentData`, so as with `RegionInfo` above there is no
                // session for the circuit to stamp.
                ferroan_scene::AvatarPacket::ParcelMediaUpdate(packet) => {
                    out.push(ferroan_client::AvatarPacket::ParcelMediaUpdate(packet));
                }
                ferroan_scene::AvatarPacket::ParcelMediaCommandMessage(packet) => {
                    out.push(ferroan_client::AvatarPacket::ParcelMediaCommandMessage(
                        packet,
                    ));
                }
                ferroan_scene::AvatarPacket::Health(health) => {
                    out.push(ferroan_client::AvatarPacket::Health(health));
                }
                ferroan_scene::AvatarPacket::BlueBox(text) => {
                    out.push(ferroan_client::AvatarPacket::BlueBox(
                        ferroan_client::blue_box_message(self.viewer, &text),
                    ));
                }
                ferroan_scene::AvatarPacket::Descendents(packet) => {
                    out.push(ferroan_client::AvatarPacket::Descendents(packet));
                }

                ferroan_scene::AvatarPacket::ParcelOverlay { sequence_id, data } => {
                    out.push(ferroan_client::AvatarPacket::ParcelOverlay {
                        sequence_id,
                        data: data.to_vec(),
                    });
                }
                // The frame already built the reply with the recipient's own
                // agent id (`SendParcelDwellReply`, Q654); nothing is missing.
                ferroan_scene::AvatarPacket::ParcelDwellReply(packet) => {
                    out.push(ferroan_client::AvatarPacket::ParcelDwellReply(packet));
                }
                // The frame already built the reply from the cache snapshot
                // and the live region inputs (Q701b); the circuit encodes it
                // reliable and zero-coded as packet 55 is.
                ferroan_scene::AvatarPacket::ParcelInfoReply(packet) => {
                    out.push(ferroan_client::AvatarPacket::ParcelInfoReply(packet));
                }
                ferroan_scene::AvatarPacket::TriggeredSound(sound) => {
                    out.push(ferroan_client::AvatarPacket::TriggeredSound(
                        ferroan_client::triggered_sound(&sound),
                    ));
                }
                ferroan_scene::AvatarPacket::AccessListReply(packet) => {
                    out.push(ferroan_client::AvatarPacket::AccessListReply(*packet));
                }
                ferroan_scene::AvatarPacket::AttachedSoundGainChange(change) => {
                    out.push(ferroan_client::AvatarPacket::AttachedSoundGainChange(
                        ferroan_client::attached_sound_gain_change(&change),
                    ));
                }

                ferroan_scene::AvatarPacket::ForceObjectSelect {
                    reset_list,
                    local_ids,
                } => {
                    out.push(ferroan_client::AvatarPacket::ForceObjectSelect {
                        reset_list,
                        local_ids,
                    });
                }
                // The frame built the estate floater's packet whole (Q715);
                // only the circuit's own session is missing, and
                // `take_avatar_packets` stamps it into the `setaccess` packets
                // and into none of the `estateupdateinfo` one.
                ferroan_scene::AvatarPacket::EstateOwnerMessage(packet) => {
                    out.push(ferroan_client::AvatarPacket::EstateOwnerMessage(packet));
                }
            }
        }
        out
    }
}

/// `needMaterials` after the full block. A dropped full datagram was already dequeued.
fn push_part_material(batch: &mut ferroan_client::TaskBatch, part: &ferroan_scene::ObjectPart) {
    let Some(materials) = part.shape.materials.as_ref() else {
        return;
    };
    let faces: Vec<ferroan_client::Face<'_>> = materials
        .overrides
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|entry| ferroan_client::Face {
            te_index: entry.te_index,
            data: entry.data.as_str(),
        })
        .collect();
    if let Some(body) =
        ferroan_client::material_packet(part.local_id, part.shape.pcode, Some(&faces))
    {
        batch.push_material(body);
    }
}

/// The wire form of another avatar, from what its own viewer attached with.
fn avatar_wire(
    agent: Uuid,
    local_id: u32,
    look: &ferroan_scene::AvatarLook,
) -> ferroan_client::AvatarWire {
    let mut wire =
        ferroan_client::AvatarWire::standing(agent, local_id, &look.first_name, &look.last_name);
    wire.title.clone_from(&look.title);
    wire.visual_params.clone_from(&look.visual_params);
    wire.texture.clone_from(&look.texture);
    wire.height = look.height;
    wire.hover = look.hover;
    wire
}

/// Removes one agent's scene presence when its serve ends. `finish` awaits
/// the removal. A serve that panics or is aborted drops this instead, which
/// still queues the removal before a replacement can post.
struct ForgetPresence {
    frame: Option<Arc<TerrainFrame>>,
    agent: Uuid,
    /// Removes only the presence this generation seated.
    generation: Uuid,
}

impl ForgetPresence {
    fn new(frame: Option<Arc<TerrainFrame>>, agent: Uuid, generation: Uuid) -> Self {
        Self {
            frame,
            agent,
            generation,
        }
    }

    /// The presence's last position and look, when the frame had one.
    async fn finish(mut self) -> Option<ferroan_scene::Leaving> {
        let frame = self.frame.take()?;
        let removed = match frame.remove_owned(self.agent, self.generation) {
            Ok(pending) => pending.wait().await,
            Err(error) => Err(error),
        };
        match removed {
            Ok(leaving) => leaving,
            Err(error) => {
                tracing::debug!("ferroan-region: scene presence was not removed: {error}");
                None
            }
        }
    }
}

impl Drop for ForgetPresence {
    fn drop(&mut self) {
        if let Some(frame) = self.frame.take() {
            // Queued behind posts already sent. A newer generation's presence stays.
            let _ = frame.remove_owned(self.agent, self.generation);
        }
    }
}

async fn settle(
    grid_user: &GridUserClient,
    presence: &PresenceClient,
    config: &RegionConfig,
    agent: AcceptedAgent,
    became_root: bool,
    position: [f32; 3],
    look_at: [f32; 3],
) {
    // Keep the generation lease and admission gate throughout both HTTP
    // calls. A stale generation must never mark its replacement offline.
    let guard = agent.lock_lifecycle().await;
    let failed_login = !became_root && agent.via_login && !config.login_connect_wait.is_zero();
    // The replacement is the current generation, so this does not mark it offline.
    // `became_root` stays set after a demotion. The session flag is the root
    // bit at the moment this generation was removed.
    let replaced = became_root && agent.replaced_by_other_session();
    let result = if became_root && agent.still_root() {
        notify_logout(grid_user, presence, config, &agent, position, look_at).await
    } else if failed_login || replaced {
        notify_failed_login(grid_user, presence, &agent).await
    } else {
        Ok(())
    };
    drop(agent);
    drop(guard);
    if let Err(error) = result {
        tracing::error!("ferroan-region: logout notification failed: {error}");
    }
}

async fn notify_failed_login(
    grid_user: &GridUserClient,
    presence: &PresenceClient,
    agent: &AcceptedAgent,
) -> Result<(), GridError> {
    // Scene.LogOutLogin first checks that this exact Presence session remains;
    // a later login elsewhere removes it and must not be marked offline here.
    if !agent.may_logout_presence()
        || !presence
            .verify(agent.expect.agent_id, agent.expect.session_id)
            .await?
    {
        return Ok(());
    }
    if let Err(error) = presence.logout(agent.expect.session_id).await {
        tracing::error!("ferroan-region: failed-login Presence logout failed: {error}");
    }
    if agent.is_current()
        && let Some(previous) = grid_user.location(agent.expect.agent_id).await?
        && previous.online
    {
        grid_user
            .logged_out(
                agent.expect.agent_id,
                previous.region_id,
                previous.position,
                previous.look_at,
            )
            .await?;
    }
    Ok(())
}

async fn notify_root_arrival(
    grid_user: &GridUserClient,
    presence: &PresenceClient,
    config: &RegionConfig,
    agent: &AcceptedAgent,
    position: [f32; 3],
) {
    // The two OnMakeRootAgent detectors ignore their connector's bool result.
    // Failure is observable in diagnostics, but does not deny viewer arrival
    // or skip the other detector. The accepted local user is already known.
    if let Err(error) = presence
        .report_agent(agent.expect.session_id, config.id)
        .await
    {
        tracing::error!("ferroan-region: root Presence report failed: {error}");
    }
    // ScenePresence.Lookat still has its initial zero camera axis; the nonzero
    // CompleteMovement fallback belongs only to the viewer arrival packet.
    if let Err(error) = grid_user
        .set_last_position(agent.expect.agent_id, config.id, position, [0.0; 3])
        .await
    {
        tracing::error!("ferroan-region: root GridUser position report failed: {error}");
    }
}

async fn notify_logout(
    grid_user: &GridUserClient,
    presence: &PresenceClient,
    config: &RegionConfig,
    agent: &AcceptedAgent,
    position: [f32; 3],
    look_at: [f32; 3],
) -> Result<(), GridError> {
    let grid_result = if agent.is_current() {
        // ActivityDetector reads AbsolutePosition and ScenePresence.Lookat
        // (zero before camera updates), not CompleteMovement's nonzero
        // arrival-packet fallback.
        grid_user
            .logged_out(agent.expect.agent_id, config.id, position, look_at)
            .await
    } else {
        Ok(())
    };
    // Attempt both services even if the first refused or timed out. Presence
    // logout is session-specific, unlike GridUserService.LoggedOut.
    let presence_result = if agent.may_logout_presence() {
        presence.logout(agent.expect.session_id).await
    } else {
        Ok(())
    };
    grid_result.and(presence_result)
}

fn shutdown_signal() -> std::io::Result<impl std::future::Future<Output = std::io::Result<()>>> {
    #[cfg(unix)]
    {
        let mut terminate =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        let mut interrupt =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())?;
        Ok(async move {
            tokio::select! {
                _ = interrupt.recv() => Ok(()),
                _ = terminate.recv() => Ok(()),
            }
        })
    }
    #[cfg(not(unix))]
    {
        Ok(async { tokio::signal::ctrl_c().await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `region.info-writes` `refuse` counter's serialization lock. The
    /// three write helpers' full-queue sections each report it, and libtest
    /// runs their bodies in parallel against one process-global diagnostics
    /// state, so every test that snapshots the counter around a full-queue
    /// call holds this mutex: an increment from one landing between another's
    /// `before` snapshot and its re-read would satisfy the delta even when
    /// that read's own call never reported. The hit's route is not a metrics
    /// label — `ferroan_limit_hits_total` keys on limit and action alone —
    /// so what the assertion proves is that the funnel's own `refuse` ran;
    /// the route stays the readout's own text.
    static INFO_WRITES_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn lock_info_writes_serial() -> std::sync::MutexGuard<'static, ()> {
        INFO_WRITES_SERIAL
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The `region.info-writes` `refuse` count, read the way the crate's
    /// other counter tests read theirs: the metrics text's one line per
    /// (limit, action) pair.
    fn info_writes_refuses() -> u64 {
        let needle = format!(
            "ferroan_limit_hits_total{{limit=\"{}\",action=\"refuse\"}} ",
            ferroan_diag::REGION_INFO_WRITES
        );
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&needle)?.parse().ok())
            .unwrap_or(0)
    }

    /// A gate whose estate owner is the given agent, for the (260) write
    /// helper's tests: the shipped configuration enforces, so the owner is
    /// estate staff and nobody else is.
    fn estate_gate(owner: Uuid) -> StaffGate {
        let server = Config::parse(&format!(
            "[Network]\nbind_ip_address=127.0.0.1\nhttp_listener_port=9000\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [Estates]\nDefaultEstateOwnerUUID={owner}\n"
        ))
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        StaffGate::from_config(&RegionConfig::from_configs(&server, &regions).unwrap())
    }

    /// The production `SimulatorGeo` composition (Q460): the world location is
    /// the configured location scaled by 256, and the size, external host and
    /// scope id are the config's own fields. The replay installs a hand-written
    /// geometry, so this is the check that `serve` reads the right fields and
    /// scales them the way the pin's harness does — its region at (1000, 1000)
    /// answers `DATA_SIM_POS` `<256000, 256000, 0>`.
    #[test]
    fn the_simulator_geo_composition_scales_the_configured_location() {
        let server = Config::parse(
            "[Network]\nbind_ip_address=127.0.0.1\nhttp_listener_port=9000\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [Estates]\nDefaultEstateOwnerUUID=00000000-0000-0000-0000-000000000001\n",
        )
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=grid.example.test\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        let geo = simulator_geo(&config);
        // The location scaled by Constants.RegionSize (256): 1000 -> 256000,
        // 1001 -> 256256, the two components distinct so a swap fails.
        assert_eq!(geo.world_loc, (256000, 256256));
        assert_eq!(geo.external_host, "grid.example.test");
        assert_eq!(geo.size, (config.size[0], config.size[1]));
        assert_eq!(geo.scope_id, config.scope_id);
    }

    /// The (260) write helper: the gate's silent return, the conversion, and
    /// the queue. A refused agent queues nothing and the circuit still gets
    /// its Applied — the pin sends no alert (LLClientView.cs 11031) — and a
    /// full queue drops the job with the `region.info-writes` readout, again
    /// behind an Applied, as the pin's packet queue drops one.
    #[test]
    fn the_set_region_info_write_helper_gates_converts_and_queues() {
        use ferroan_client::SetRegionInfoMessage;
        use ferroan_region::region_info_write::{RegionInfoWriteJob, RegionWriteJob, WriteStage};

        let owner = Uuid::from_u128(42);
        let stranger = Uuid::from_u128(43);
        let gate = estate_gate(owner);
        let message = SetRegionInfoMessage {
            block_terraform: true,
            no_fly: false,
            allow_damage: false,
            block_land_resell: false,
            max_agents: 60,
            object_bonus_factor: 1.25,
            mature_level: 20,
            restrict_push_object: false,
            allow_parcel_changes: true,
        };

        // The gate failure queues nothing. The helper takes its sender by
        // value and drops it, so this clone keeps the channel open: an empty
        // receive is then the proof that nothing was queued, rather than the
        // disconnected answer an empty buffer with no sender also gives.
        let (jobs, mut inbox) = mpsc::channel(4);
        let keep_alive = jobs.clone();
        let answer = set_region_info_write(jobs, gate.clone(), 100, stranger, message.clone());
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
        assert!(matches!(
            inbox.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        drop(keep_alive);

        // The owner's write queues the converted message: every field the
        // handler assigns (EstateManagementModule.cs 543-563), the clamp,
        // the bucket, and the double negation of blockLandResell.
        let (jobs, mut inbox) = mpsc::channel(4);
        let answer = set_region_info_write(jobs, gate.clone(), 100, owner, message.clone());
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
        let Ok(ferroan_region::region_info_write::RegionWriteJob::Info(job)) = inbox.try_recv()
        else {
            panic!("the owner's write queued");
        };
        assert_eq!(job.stage, WriteStage::Full);
        assert!(job.reply.is_none(), "the (260) path has no answer channel");
        assert_eq!(
            job.write,
            ferroan_scene::RegionInfoWrite {
                block_terraform: Some(true),
                block_fly: Some(false),
                allow_damage: Some(false),
                allow_land_resell: Some(true),
                restrict_pushing: Some(false),
                allow_land_join_divide: Some(true),
                block_show_in_search: None,
                agent_limit: Some(60),
                object_bonus: Some(1.25),
                maturity: Some(1),
            }
        );

        // A full queue drops the job with the readout; the answer is still
        // Applied. The counter is snapshotted around the call under the
        // serialization lock, so a funnel that stopped reporting fails here
        // instead of leaving the suite green.
        let (jobs, _inbox) = mpsc::channel(1);
        jobs.try_send(RegionWriteJob::Info(RegionInfoWriteJob {
            write: ferroan_scene::RegionInfoWrite::default(),
            stage: WriteStage::Full,
            reply: None,
        }))
        .unwrap();
        let _serial = lock_info_writes_serial();
        let before = info_writes_refuses();
        let answer = set_region_info_write(jobs, gate, 100, owner, message);
        assert_eq!(
            info_writes_refuses(),
            before + 1,
            "the full queue reports region.info-writes exactly once"
        );
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
    }

    /// `terrain_handshake_for` (Q621): the twelve terrain fields come from the
    /// settings the write left behind and not from the config's startup
    /// snapshot, and the **receiving** viewer's flag chooses the set
    /// (`LLClientView.cs` 972-994). The rest of the packet is
    /// [`HandshakeConfig::build`]'s, which `ferroan-client`'s capture test
    /// already pins byte for byte, so this checks only what the resend changes.
    #[test]
    fn the_terrain_handshake_carries_the_written_terrain() {
        let owner = Uuid::from_u128(31);
        let plain = Uuid::from_u128(32);
        let pbr_viewer = Uuid::from_u128(33);
        let mut config = HandshakeConfig::for_region(Uuid::from_u128(1));
        config.estate_owner = owner;
        // A startup snapshot the live settings have moved past.
        config.terrain_textures = [Uuid::from_u128(0xaa); 4];
        config.terrain_pbr = [Uuid::from_u128(0xbb); 4];
        config.terrain_start_heights = [1.0; 4];
        config.terrain_height_ranges = [2.0; 4];
        let terrain = ferroan_scene::TerrainSettings {
            textures: [Uuid::from_u128(0x11); 4],
            pbr: [Uuid::from_u128(0x22); 4],
            start_heights: [11.5, 12.5, 13.5, 14.5],
            height_ranges: [61.5, 62.5, 63.5, 64.5],
        };
        let caps = CapsRegistry::new("http://127.0.0.1:9").unwrap();
        caps.register_agent(
            &format!("/CAPS/{}/0000/", pbr_viewer.as_simple()),
            pbr_viewer,
        )
        .unwrap();
        // The registry's terrain-PBR flag is the pin's `CapsFlags.TPBR`,
        // which `VTPBR` (256 m) and `VETPBR` set and `ModifyMaterialParams`
        // does not; the seed-name mapping itself is driven through the real
        // handler in `the_seed_names_decide_the_terrain_set_through_the_real_handler`.
        caps.seed_flags(pbr_viewer)
            .unwrap()
            .supports_terrain_pbr
            .store(true, Ordering::Release);
        assert!(supports_terrain_pbr(&caps, pbr_viewer));
        assert!(
            !supports_terrain_pbr(&caps, plain),
            "a viewer that answered no caps supports no PBR, which is the pin's \
             own default before GetViewerCaps() runs (932)"
        );

        // 996-1010: the eight elevations in the pin's SW, NW, SE, NE wire
        // order, and Elevation2 goes as it stands.
        let elevations = |packet: &ferroan_protocol::msgs::RegionHandshake| {
            assert_eq!(packet.region_info.terrain_start_height00, 11.5);
            assert_eq!(packet.region_info.terrain_start_height01, 12.5);
            assert_eq!(packet.region_info.terrain_start_height10, 13.5);
            assert_eq!(packet.region_info.terrain_start_height11, 14.5);
            assert_eq!(packet.region_info.terrain_height_range00, 61.5);
            assert_eq!(packet.region_info.terrain_height_range01, 62.5);
            assert_eq!(packet.region_info.terrain_height_range10, 63.5);
            assert_eq!(packet.region_info.terrain_height_range11, 64.5);
        };

        // 987-993: the classic set, for the estate owner and for a viewer with
        // no registration.
        for viewer in [owner, plain] {
            let packet = terrain_handshake_for(&config, &caps, viewer, &terrain);
            assert_eq!(packet.region_info.terrain_detail0, Uuid::from_u128(0x11));
            assert_eq!(packet.region_info.terrain_detail1, Uuid::from_u128(0x11));
            assert_eq!(packet.region_info.terrain_detail2, Uuid::from_u128(0x11));
            assert_eq!(packet.region_info.terrain_detail3, Uuid::from_u128(0x11));
            elevations(&packet);
            // 971: the four base ids stay the zero UUIDs, whatever the write.
            assert_eq!(packet.region_info.terrain_base0, Uuid::nil());
            assert_eq!(packet.region_info.terrain_base3, Uuid::nil());
            // 938 and 958: Ferroan's estate-owner test, as the login send's
            // three build sites run, and not the pin's owner-or-manager one.
            assert_eq!(
                packet.region_info.is_estate_manager,
                viewer == owner,
                "Ferroan's estate-owner test, as the login send's three build sites run"
            );
        }

        // 975-981: the PBR set, for the viewer whose seed named one.
        let packet = terrain_handshake_for(&config, &caps, pbr_viewer, &terrain);
        assert_eq!(packet.region_info.terrain_detail0, Uuid::from_u128(0x22));
        assert_eq!(packet.region_info.terrain_detail3, Uuid::from_u128(0x22));
        elevations(&packet);
        assert!(!packet.region_info.is_estate_manager);
    }

    /// Q621: `TerrainSettings::default()` and `HandshakeConfig::for_region` are
    /// one region written twice, in two crates that cannot see each other, and
    /// both `terrain_handshake.rs`'s `Default` doc and the region README name
    /// that. This is the only place the claim can be asserted.
    ///
    /// The capture behind both: `fixtures/circuit/manifest.json` records the C#
    /// region's own `terrain_detail` as the four ids `DEFAULT_TEXTURES` carries,
    /// and its `terrain_start_heights` and `terrain_height_ranges` as eight
    /// values of 10 and 60, which is what `RegionSettings.cs` 286-340 declares.
    /// `ferroan-scene`'s own test reads those eight and the four details off the
    /// wire. This one adds the `pbr` half, which has no capture behind it: the
    /// pin's `TerrainPBR1` to `_4` start at `UUID.Zero` (257-282) and the fill
    /// at `Scene.cs` 923-931 puts the classics in their place, measured by
    /// `regionstore_empty_pbr_matches_the_csharp_scene_save` against
    /// `fixtures/regionstore/settings.json`. So the `pbr` assertion below is the
    /// consistency claim and nothing more; the value behind it is measured there.
    #[test]
    fn the_default_and_the_login_config_start_from_one_region() {
        let default = ferroan_scene::TerrainSettings::default();
        let config = HandshakeConfig::for_region(Uuid::from_u128(1));
        assert_eq!(
            default.textures, config.terrain_textures,
            "TerrainTexture1 to _4"
        );
        assert_eq!(default.pbr, config.terrain_pbr, "TerrainPBR1 to _4");
        assert_eq!(
            default.start_heights,
            config.terrain_start_heights.map(f64::from),
            "Elevation1SW to _NE"
        );
        assert_eq!(
            default.height_ranges,
            config.terrain_height_ranges.map(f64::from),
            "Elevation2SW to _NE"
        );
    }

    /// Q621: the corner a (260) block names and the wire field the resent
    /// handshake reports are the same corner, on the pin's own order.
    ///
    /// The fixture measures it. `tools/region-write-oracle/Program.cs`
    /// 1076-1079 seeds `Elevation1SW` to `_NE` as 11, 12, 13 and 14, and
    /// 1092-1097 reports the four in that order, so `terrain260 set
    /// classic_null_level0` to `_level3` and `terrain260 heights corner0` to
    /// `corner3` name corner 0 as SW, 1 as NW, 2 as SE and 3 as NE.
    /// `SendRegionHandshake` writes Elevation1SW to `terrain_start_height00` and
    /// the rest in that order (996-1010), and the four detail ids come from the
    /// same four fields (975-993).
    ///
    /// Each corner's expected array is written out rather than indexed by the
    /// corner, because indexing cannot fail: `apply` puts the value at the
    /// corner's index and `terrain_handshake_for` reports that index back, so
    /// `field[corner]` holds by construction on either side and a reversed
    /// switch, a reversed array or a wrong index on either side is invisible to
    /// a per-side test. Here a corner mapped wrong on either side fails.
    #[test]
    fn each_corner_lands_on_the_wire_field_the_pin_names() {
        let owner = Uuid::from_u128(62);
        let mut config = HandshakeConfig::for_region(Uuid::from_u128(1));
        config.estate_owner = owner;
        let caps = CapsRegistry::new("http://127.0.0.1:9").unwrap();
        let plain = ferroan_scene::TerrainSettings::default();
        let base = terrain_handshake_for(&config, &caps, owner, &plain);
        let base_detail = [
            base.region_info.terrain_detail0,
            base.region_info.terrain_detail1,
            base.region_info.terrain_detail2,
            base.region_info.terrain_detail3,
        ];
        let base_low = [
            base.region_info.terrain_start_height00,
            base.region_info.terrain_start_height01,
            base.region_info.terrain_start_height10,
            base.region_info.terrain_start_height11,
        ];
        let base_high = [
            base.region_info.terrain_height_range00,
            base.region_info.terrain_height_range01,
            base.region_info.terrain_height_range10,
            base.region_info.terrain_height_range11,
        ];

        // The four corners' own values, each distinct from the region's starting
        // ones, applied one corner at a time in the pin's order.
        let texture = [
            Uuid::from_u128(0x6210),
            Uuid::from_u128(0x6211),
            Uuid::from_u128(0x6212),
            Uuid::from_u128(0x6213),
        ];
        let low = [11.5f32, 12.5, 13.5, 14.5];
        let high = [61.25f32, 62.25, 63.25, 64.25];

        let mut settings = plain;
        for corner in 0..4i32 {
            let index = usize::try_from(corner).expect("0 to 3");
            for write in [
                ferroan_scene::TerrainWrite::Texture {
                    corner,
                    texture: texture[index],
                    pbr: false,
                },
                ferroan_scene::TerrainWrite::Heights {
                    corner,
                    low: low[index],
                    high: high[index],
                },
            ] {
                let ferroan_scene::TerrainApplied::Moved(moved) = write.apply(&mut settings) else {
                    panic!("corner {corner} assigns");
                };
                settings = moved;
            }

            // The corners already written keep their own value, this one lands on
            // the field the pin names for it, and the ones not yet written are
            // still where the region started. Every slot is a literal rather than
            // the loop's index, so neither side's indexing can hide a wrong one.
            let expected_detail = match corner {
                0 => [texture[0], base_detail[1], base_detail[2], base_detail[3]],
                1 => [texture[0], texture[1], base_detail[2], base_detail[3]],
                2 => [texture[0], texture[1], texture[2], base_detail[3]],
                _ => texture,
            };
            let expected_low = match corner {
                0 => [low[0], base_low[1], base_low[2], base_low[3]],
                1 => [low[0], low[1], base_low[2], base_low[3]],
                2 => [low[0], low[1], low[2], base_low[3]],
                _ => low,
            };
            let expected_high = match corner {
                0 => [high[0], base_high[1], base_high[2], base_high[3]],
                1 => [high[0], high[1], base_high[2], base_high[3]],
                2 => [high[0], high[1], high[2], base_high[3]],
                _ => high,
            };
            let info = &terrain_handshake_for(&config, &caps, owner, &settings).region_info;
            assert_eq!(
                [
                    info.terrain_detail0,
                    info.terrain_detail1,
                    info.terrain_detail2,
                    info.terrain_detail3,
                ],
                expected_detail,
                "corner {corner} moves one TerrainTexture"
            );
            assert_eq!(
                [
                    info.terrain_start_height00,
                    info.terrain_start_height01,
                    info.terrain_start_height10,
                    info.terrain_start_height11,
                ],
                expected_low,
                "corner {corner} moves one Elevation1"
            );
            assert_eq!(
                [
                    info.terrain_height_range00,
                    info.terrain_height_range01,
                    info.terrain_height_range10,
                    info.terrain_height_range11,
                ],
                expected_high,
                "corner {corner} moves one Elevation2"
            );
            assert_ne!(
                expected_detail[index], base_detail[index],
                "corner {corner} is not where the region started"
            );
        }
    }

    /// The two (260) terrain helpers (Q621): the gate's silent return at
    /// `LLClientView.cs` 11057 and 11075, the requesting viewer's
    /// terrain-PBR flag on the texture write and not on the heights write
    /// (`EstateManagementModule.cs` 640, and 686's `client` parameter, which
    /// the body never reads), and the queue. A refused agent queues nothing and
    /// the circuit still gets its Applied, and a full queue drops the job with
    /// the `region.info-writes` readout, again behind an Applied, as the pin's
    /// packet queue drops one (`JobEngine.cs` 206-214).
    #[test]
    fn the_terrain_write_helpers_gate_and_queue() {
        use ferroan_client::{TerrainHeightsMessage, TerrainTextureMessage};
        use ferroan_region::region_info_write::{RegionWriteJob, TerrainWriteJob};
        use ferroan_scene::TerrainWrite;

        let owner = Uuid::from_u128(42);
        let stranger = Uuid::from_u128(43);
        let gate = estate_gate(owner);
        let texture = Uuid::from_u128(0x6210);
        let textures = vec![
            TerrainTextureMessage { corner: 0, texture },
            TerrainTextureMessage {
                corner: 2,
                texture: Uuid::nil(),
            },
        ];
        let heights = vec![TerrainHeightsMessage {
            corner: 1,
            low: 11.5,
            high: 61.25,
        }];
        let caps = CapsRegistry::new("http://127.0.0.1:9").unwrap();

        // The gate failure queues nothing. The helpers take their sender by
        // value and drop it, so a clone keeps the channel open: an empty
        // receive is then the proof, not the disconnected answer an empty
        // buffer with no sender also gives.
        let (jobs, mut inbox) = mpsc::channel(4);
        let keep_alive = jobs.clone();
        let answer = set_terrain_textures(jobs, gate.clone(), &caps, stranger, textures.clone());
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
        let answer =
            set_terrain_heights(keep_alive.clone(), gate.clone(), stranger, heights.clone());
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
        assert!(matches!(
            inbox.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        drop(keep_alive);

        // The owner's texture write queues every block, in the packet's order,
        // with the flag the registry answers for it: this viewer registered no
        // caps, so 640 reads false and the classic set is the one 665-674
        // would write. The zero id is still converted here — the refusal is the
        // estate module's, at 637-638, and the worker runs it.
        let (jobs, mut inbox) = mpsc::channel(4);
        let answer = set_terrain_textures(jobs, gate.clone(), &caps, owner, textures.clone());
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
        let Ok(RegionWriteJob::Terrain(TerrainWriteJob { writes })) = inbox.try_recv() else {
            panic!("the owner's texture write queued");
        };
        assert_eq!(
            writes,
            vec![
                TerrainWrite::Texture {
                    corner: 0,
                    texture,
                    pbr: false,
                },
                TerrainWrite::Texture {
                    corner: 2,
                    texture: Uuid::nil(),
                    pbr: false,
                },
            ]
        );

        // A viewer whose seed named a terrain-PBR cap — `VTPBR` on a 256 m
        // region or `VETPBR`, the names that set TPBR — writes the PBR set
        // (640); `ModifyMaterialParams` sets PBR alone and writes the classic
        // one, which the seed-name test below measures through the handler.
        caps.register_agent(&format!("/CAPS/{}/0000/", owner.as_simple()), owner)
            .unwrap();
        caps.seed_flags(owner)
            .unwrap()
            .supports_terrain_pbr
            .store(true, Ordering::Release);
        let (jobs, mut inbox) = mpsc::channel(4);
        set_terrain_textures(jobs, gate.clone(), &caps, owner, textures.clone());
        let Ok(RegionWriteJob::Terrain(TerrainWriteJob { writes })) = inbox.try_recv() else {
            panic!("the flagged viewer's write queued");
        };
        assert_eq!(
            writes[0],
            TerrainWrite::Texture {
                corner: 0,
                texture,
                pbr: true,
            },
            "the viewer's own flag decides the set"
        );

        // The heights write carries no flag: 686's `client` is unused.
        let (jobs, mut inbox) = mpsc::channel(4);
        set_terrain_heights(jobs, gate.clone(), owner, heights);
        let Ok(RegionWriteJob::Terrain(TerrainWriteJob { writes })) = inbox.try_recv() else {
            panic!("the owner's heights write queued");
        };
        assert_eq!(
            writes,
            vec![TerrainWrite::Heights {
                corner: 1,
                low: 11.5,
                high: 61.25,
            }]
        );

        // A full queue drops the job with the readout; the answer is still
        // Applied, behind the gate. The counter is snapshotted around the
        // call under the serialization lock, so a funnel that stopped
        // reporting fails here instead of leaving the suite green.
        let (jobs, _inbox) = mpsc::channel(1);
        jobs.try_send(RegionWriteJob::Terrain(TerrainWriteJob {
            writes: vec![TerrainWrite::Heights {
                corner: 0,
                low: 0.0,
                high: 0.0,
            }],
        }))
        .unwrap();
        let _serial = lock_info_writes_serial();
        let before = info_writes_refuses();
        let answer = set_terrain_textures(jobs, gate, &caps, owner, textures);
        assert_eq!(
            info_writes_refuses(),
            before + 1,
            "the full queue reports region.info-writes exactly once"
        );
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
    }

    /// The (260) `estatechangecovenantid` helper (Q724): the gate's silent
    /// return at `LLClientView.cs` 11138, the cut of the walk's prefix and
    /// the queue with one stamp per packet. A refused agent queues nothing
    /// and the circuit still gets its Applied — the pin's `if` leaves no
    /// alert — and a full queue drops the job with the `region.info-writes`
    /// readout under the `covenant` route, again behind an Applied, as the
    /// pin's packet queue drops one (`JobEngine.cs` 206-214). The cut's own
    /// readout is proven in `region_info_write.rs`; this one proves the
    /// production funnel runs it and stamps once, where the pin's per-block
    /// re-read (`EstateManagementModule.cs` 794) differs only when a second
    /// boundary falls between blocks (docs/found/Q724.md).
    #[test]
    fn the_estate_covenant_write_helper_gates_cuts_and_queues() {
        use ferroan_region::region_info_write::{
            COVENANT_BLOCKS_PER_PACKET, CovenantWriteJob, RegionWriteJob,
        };

        let owner = Uuid::from_u128(42);
        let stranger = Uuid::from_u128(43);
        let gate = estate_gate(owner);
        let first = Uuid::from_u128(0xd2);
        let second = Uuid::from_u128(0xd3);
        let ids = vec![first, second];

        // The gate failure queues nothing. The helper takes its sender by
        // value and drops it, so a clone keeps the channel open: an empty
        // receive is then the proof, not the disconnected answer an empty
        // buffer with no sender also gives.
        let (jobs, mut inbox) = mpsc::channel(4);
        let keep_alive = jobs.clone();
        let answer = change_estate_covenant(jobs, gate.clone(), stranger, ids.clone());
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
        assert!(matches!(
            inbox.try_recv(),
            Err(mpsc::error::TryRecvError::Empty)
        ));
        drop(keep_alive);

        // The owner's packet queues the walk's prefix in the packet's own
        // order under one stamp taken here, inside this call.
        let (jobs, mut inbox) = mpsc::channel(4);
        let before = unix_seconds();
        let answer = change_estate_covenant(jobs, gate.clone(), owner, ids);
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
        let after = unix_seconds();
        let Ok(RegionWriteJob::Covenant(CovenantWriteJob { ids, at })) = inbox.try_recv() else {
            panic!("the owner's packet queued");
        };
        assert_eq!(
            ids,
            vec![first, second],
            "the packet's own prefix in its own order"
        );
        assert!(
            (before..=after).contains(&at),
            "one stamp taken inside the call, {at} not in {before}..={after}"
        );

        // A packet past the bound queues the bound's worth of ids in the
        // packet's own order: a funnel that forgot the cut fails here.
        let many: Vec<Uuid> = (0..(COVENANT_BLOCKS_PER_PACKET as u128 + 36))
            .map(Uuid::from_u128)
            .collect();
        let (jobs, mut inbox) = mpsc::channel(4);
        change_estate_covenant(jobs, gate.clone(), owner, many);
        let Ok(RegionWriteJob::Covenant(CovenantWriteJob { ids, .. })) = inbox.try_recv() else {
            panic!("the oversized packet queued");
        };
        assert_eq!(
            ids.len(),
            COVENANT_BLOCKS_PER_PACKET,
            "the bound's ids, not the packet's"
        );
        assert_eq!(
            ids,
            (0..COVENANT_BLOCKS_PER_PACKET as u128)
                .map(Uuid::from_u128)
                .collect::<Vec<_>>(),
            "the prefix in the packet's own order"
        );

        // A full queue drops the job with the readout; the answer is still
        // Applied. The counter is snapshotted around the call under the
        // serialization lock, so deleting the funnel's `refuse` — or its
        // reporting under any other id — fails here instead of leaving the
        // suite green.
        let (jobs, _inbox) = mpsc::channel(1);
        jobs.try_send(RegionWriteJob::Covenant(CovenantWriteJob {
            ids: vec![first],
            at: 0,
        }))
        .unwrap();
        let _serial = lock_info_writes_serial();
        let before = info_writes_refuses();
        let answer = change_estate_covenant(jobs, gate, owner, vec![second]);
        assert_eq!(
            info_writes_refuses(),
            before + 1,
            "the full queue reports region.info-writes exactly once"
        );
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));
    }

    /// The first-pass review's heights finding through the funnel the
    /// circuit's post reaches: a packet past `region.terrain-blocks` queues the
    /// bound's worth of blocks and no more (`set_terrain_heights` and
    /// `set_terrain_textures` → `queue_terrain_writes` → [`TerrainWriteJob`]),
    /// in the packet's own order, and still answers Applied behind the gate.
    /// The cut itself is proven in `region_info_write.rs`; this one proves the
    /// production funnel runs it, which a funnel that forgot the call would
    /// not, that the queue carries the prefix rather than the tail, and that
    /// both of the packet's methods go through it.
    #[test]
    fn a_terrain_packet_past_the_block_bound_queues_the_bound() {
        use ferroan_client::{TerrainHeightsMessage, TerrainTextureMessage};
        use ferroan_region::region_info_write::{
            RegionWriteJob, TERRAIN_BLOCKS_PER_PACKET, TerrainWriteJob,
        };
        use ferroan_scene::TerrainWrite;

        let owner = Uuid::from_u128(42);
        let gate = estate_gate(owner);
        // The wire's own worst case for `textureheights`: `"0 0 0"` converts at
        // five bytes, so the 4089 bytes a plain 4096-byte datagram leaves carry
        // about 800 of them (docs/found/Q621.md's block-count bullet).
        let heights: Vec<TerrainHeightsMessage> = (0..800)
            .map(|index| TerrainHeightsMessage {
                corner: (index % 4) as i16,
                low: index as f32,
                high: index as f32 + 1.0,
            })
            .collect();

        let (jobs, mut inbox) = mpsc::channel(4);
        let answer = set_terrain_heights(jobs, gate.clone(), owner, heights);
        assert!(
            matches!(answer, SceneAnswer::Ready(Ok(SceneReply::Applied))),
            "the cut packet still answers Applied, as the pin's packet does"
        );
        let Ok(RegionWriteJob::Terrain(TerrainWriteJob { writes })) = inbox.try_recv() else {
            panic!("the packet queued");
        };
        assert_eq!(
            writes.len(),
            TERRAIN_BLOCKS_PER_PACKET,
            "the queued job carries the bound's blocks, not the packet's"
        );
        assert_eq!(
            writes,
            (0..TERRAIN_BLOCKS_PER_PACKET)
                .map(|index| TerrainWrite::Heights {
                    corner: (index % 4) as i32,
                    low: index as f32,
                    high: index as f32 + 1.0,
                })
                .collect::<Vec<_>>(),
            "the queued job carries the packet's own prefix in its own order"
        );

        // The cut is in the funnel and not in one caller: a `texturedetail`
        // packet past the bound is cut in the same place, into its own prefix,
        // so a cut moved into `set_terrain_heights` fails here. The viewer
        // registered no caps, so 640 reads false and the writes carry the
        // classic set's flag.
        let textures: Vec<TerrainTextureMessage> = (0..200)
            .map(|index| TerrainTextureMessage {
                corner: (index % 4) as i16,
                texture: Uuid::from_u128(0x6210 + index as u128),
            })
            .collect();
        let caps = CapsRegistry::new("http://127.0.0.1:9").unwrap();
        let (jobs, mut inbox) = mpsc::channel(4);
        set_terrain_textures(jobs, gate, &caps, owner, textures);
        let Ok(RegionWriteJob::Terrain(TerrainWriteJob { writes })) = inbox.try_recv() else {
            panic!("the textures packet queued");
        };
        assert_eq!(
            writes.len(),
            TERRAIN_BLOCKS_PER_PACKET,
            "the textures packet is cut in the same funnel"
        );
        assert_eq!(
            writes,
            (0..TERRAIN_BLOCKS_PER_PACKET)
                .map(|index| TerrainWrite::Texture {
                    corner: (index % 4) as i32,
                    texture: Uuid::from_u128(0x6210 + index as u128),
                    pbr: false,
                })
                .collect::<Vec<_>>(),
            "the textures packet keeps its own prefix in its own order"
        );
    }

    /// The first-pass review's Q621 finding, as a test. The pin gates both
    /// terrain lines on `ViewerFlags.TPBR` alone, and the seed names that set
    /// TPBR are `VTPBR` on a 256 m region and `VETPBR` (`BunchOfCaps.cs`
    /// 385-397); `ModifyMaterialParams` sets `PBR` alone (406-408), the
    /// material path's bit (docs/found/Q65c3b.md).
    /// A viewer whose seed named `ModifyMaterialParams` only therefore writes
    /// the classic set (`EstateManagementModule.cs` 640) and receives the
    /// classic set in the resend (`LLClientView.cs` 972-994, `SupportTerrainPBR`
    /// set from `CapsFlags.TPBR` alone at 13776-13779). Ferroan's config
    /// refuses every region size but 256 × 256, so the pin's size condition
    /// on `VTPBR` is always true here. The seeds run through the real handler
    /// over the registry's router, so the mapping under test is the production
    /// one and not a flag the test stores itself; the fixture pins the
    /// consequence for a viewer whose `ViewerFlags` carry PBR without TPBR —
    /// `terrain260 set no_pbr_pbr_bit_only` (0x10000) writes the classic set
    /// where `pbr_with_every_bit` (0x7F000) writes the PBR one.
    #[tokio::test]
    async fn the_seed_names_decide_the_terrain_set_through_the_real_handler() {
        use ferroan_client::TerrainTextureMessage;
        use ferroan_region::region_info_write::{RegionWriteJob, TerrainWriteJob};
        use ferroan_scene::TerrainWrite;

        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let caps = CapsRegistry::new(&base).unwrap();
        let serving_caps = caps.clone();
        let serving =
            tokio::spawn(
                async move { axum::serve(listener, serving_caps.router()).await.unwrap() },
            );
        let http = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(10))
            .build()
            .unwrap();

        // One viewer per seed: the material cap alone, and the terrain cap.
        // Each viewer issues from a gate whose estate owner it is.
        let material = Uuid::from_u128(6211);
        let tpbr_viewer = Uuid::from_u128(6212);
        for (viewer, names) in [
            (material, ["EventQueueGet", "ModifyMaterialParams"]),
            (tpbr_viewer, ["EventQueueGet", "VETPBR"]),
        ] {
            let path = format!("/CAPS/{}0000/", viewer.as_simple());
            caps.register_agent(&path, viewer).unwrap();
            let mut array = ferroan_llsd::Llsd::new_array();
            for name in names {
                array.push(name);
            }
            let answer = http
                .post(format!("{base}{path}"))
                .header("content-type", "application/llsd+xml")
                .body(ferroan_llsd::to_xml(&array))
                .send()
                .await
                .unwrap();
            assert_eq!(answer.status().as_u16(), 200, "the seed of {viewer}");
        }

        let texture = Uuid::from_u128(0x6210);
        let textures = vec![TerrainTextureMessage { corner: 0, texture }];
        for (viewer, want_pbr) in [(material, false), (tpbr_viewer, true)] {
            assert_eq!(
                supports_terrain_pbr(&caps, viewer),
                want_pbr,
                "the seed names decide the terrain flag: {viewer}"
            );
            let gate = estate_gate(viewer);
            let (jobs, mut inbox) = mpsc::channel(4);
            let answer = set_terrain_textures(jobs, gate, &caps, viewer, textures.clone());
            assert!(matches!(
                answer,
                SceneAnswer::Ready(Ok(SceneReply::Applied))
            ));
            let Ok(RegionWriteJob::Terrain(TerrainWriteJob { writes })) = inbox.try_recv() else {
                panic!("the {viewer} write queued");
            };
            assert_eq!(
                writes,
                vec![TerrainWrite::Texture {
                    corner: 0,
                    texture,
                    pbr: want_pbr,
                }],
                "the seed names decide the set the write carries: {viewer}"
            );
        }

        // The resend's receiving viewer picks the set the same way (972-994),
        // and the live terrain rides it rather than the config's startup
        // snapshot.
        let mut config = HandshakeConfig::for_region(Uuid::from_u128(1));
        config.estate_owner = material;
        config.terrain_textures = [Uuid::from_u128(0xaa); 4];
        config.terrain_pbr = [Uuid::from_u128(0xbb); 4];
        let terrain = ferroan_scene::TerrainSettings {
            textures: [Uuid::from_u128(0x11); 4],
            pbr: [Uuid::from_u128(0x22); 4],
            start_heights: [1.0; 4],
            height_ranges: [2.0; 4],
        };
        for (viewer, want) in [(material, 0x11u128), (tpbr_viewer, 0x22u128)] {
            let packet = terrain_handshake_for(&config, &caps, viewer, &terrain);
            assert_eq!(
                packet.region_info.terrain_detail0,
                Uuid::from_u128(want),
                "the resend of {viewer} carries the set the seed names picked"
            );
        }
        serving.abort();
    }

    /// The (260) write's production routing: a `setregioninfo` packet on an
    /// admitted circuit reaches the write queue through the login-scene
    /// closure `dispatch_circuits` installs, and a stranger's packet reaches
    /// the same closure and queues nothing behind the gate. The helper test
    /// above calls `set_region_info_write` directly, and the client's
    /// `estate_owner_message_set_region_info_posts_converted_arguments` posts
    /// the converted call into a recording scene, so neither covers the arm
    /// that joins them: deleting that arm would leave both green while
    /// production fell through to `scene_call`'s refusal and stored nothing.
    ///
    /// The nine parameters are the helper test's message read backwards, and
    /// every step of the pair is pinned: the bool words by the fixture's
    /// `param260 bool` rows, the two decimal runs by its `convert260` rows,
    /// the conversion by the client's own test, and the write by the pin's
    /// handler (`EstateManagementModule.cs` 543-563) at the capacity the
    /// configuration's default gives (100, `RegionInfo.cs` 698).
    #[tokio::test]
    async fn a_260_setregioninfo_packet_queues_through_the_dispatch_closure() {
        use ferroan_protocol::msgs::{EstateOwnerMessage, estate_owner_message::ParamList};
        use ferroan_region::region_info_write::WriteStage;

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(frame),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"setregioninfo".to_vec();
        for parameter in ["1", "0", "0", "1", "60", "1.25", "20", "0", "1"] {
            message.param_list.push(ParamList {
                parameter: parameter.as_bytes().to_vec(),
            });
        }
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;

        let ferroan_region::region_info_write::RegionWriteJob::Info(job) =
            tokio::time::timeout(Duration::from_secs(10), harness.region_inbox.recv())
                .await
                .expect("the routed write arrives on the queue")
                .expect("the harness holds the receiver open")
        else {
            panic!("the (260) write queued a region-info job, not a terrain one");
        };
        assert_eq!(job.stage, WriteStage::Full);
        assert!(job.reply.is_none(), "the (260) path has no answer channel");
        assert_eq!(
            job.write,
            ferroan_scene::RegionInfoWrite {
                block_terraform: Some(true),
                block_fly: Some(false),
                allow_damage: Some(false),
                allow_land_resell: Some(true),
                restrict_pushing: Some(false),
                allow_land_join_divide: Some(true),
                block_show_in_search: None,
                agent_limit: Some(60),
                object_bonus: Some(1.25),
                maturity: Some(1),
            }
        );

        // The same closure for an agent the gate refuses: the packet posts,
        // the helper returns its silent Applied, and nothing reaches the
        // queue. The window is the same path the write above took, so a
        // misrouted job would arrive well inside it.
        let stranger = harness.admit_other().await;
        let other = open(&harness, stranger).await;
        movement(&other, stranger, 2).await;
        wait_arrival(&other).await;
        message.agent_data.agent_id = stranger.agent_id;
        message.agent_data.session_id = stranger.session_id;
        send(&other, &message, 3).await;
        assert!(
            tokio::time::timeout(Duration::from_secs(3), harness.region_inbox.recv())
                .await
                .is_err(),
            "a refused agent queues nothing"
        );
        harness.finish().await.unwrap();
    }

    /// The real offline-IM service on a temporary copy of the fixture schema,
    /// as `hg_arrival.rs`'s own tests run it: the harness points the region's
    /// `[Messaging] OfflineMessageURL` at its address, so the arrival wiring's
    /// fetch is the served endpoint's read-then-delete, not a stub.
    struct OfflineService {
        database: std::path::PathBuf,
        addr: SocketAddr,
        server: Option<tokio::task::JoinHandle<()>>,
        /// The service's pool drain handle, kept outside the spawned task so
        /// the passing path closes every connection before the folder goes.
        closer: Option<ferroan_db::PoolCloser>,
        /// Ends the serve task's graceful shutdown; the task completes on it.
        shutdown: Option<tokio::sync::oneshot::Sender<()>>,
        /// Declared last, so the panic path's field drops remove the folder
        /// after everything else. `stop` takes it once the pool is drained.
        dir: Option<ferroan_testkit::TempDir>,
    }

    impl Drop for OfflineService {
        /// The panic path: cancel the task without a drain. The passing path
        /// goes through `stop`, which joins the task and closes the pool
        /// before the folder is removed and asserted gone.
        fn drop(&mut self) {
            if let Some(server) = &self.server {
                server.abort();
            }
        }
    }

    impl OfflineService {
        /// The passing path's teardown, the contract `ferroan-testkit` names:
        /// stop the service and join it, drain its pool with a real await,
        /// then remove the folder and fail when it is still there. On Windows
        /// an open handle makes removal a sharing violation, so the drain is
        /// what lets the guard remove the folder there.
        async fn stop(&mut self) {
            if let Some(shutdown) = self.shutdown.take() {
                let _ = shutdown.send(());
            }
            if let Some(server) = self.server.take() {
                let _ = server.await;
            }
            self.closer
                .take()
                .expect("stop drains the service's pool once")
                .close()
                .await;
            if let Some(dir) = self.dir.take() {
                dir.assert_removed();
            }
        }
    }

    async fn offline_service() -> OfflineService {
        let dir = ferroan_testkit::TempDir::new("ferroan-q756-offline");
        let database = dir.path().join("IM_Store.db");
        std::fs::copy(
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/db/sqlite/IM_Store.db"),
            &database,
        )
        .expect("the schema fixture");
        let service = Config::parse(&format!(
            "[DatabaseService]\nStorageProvider = OpenSim.Data.SQLite.dll\nConnectionString = Data Source={};Version=3\n",
            database.display()
        ))
        .expect("the service ini");
        let http = ferroan_services::offlineim::OfflineImHttp::open(&service)
            .await
            .expect("the service");
        let closer = http.closer();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (shutdown, stopped) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            axum::serve(listener, http.into_router())
                .with_graceful_shutdown(async move {
                    let _ = stopped.await;
                })
                .await
                .unwrap()
        });
        OfflineService {
            database,
            addr,
            server: Some(server),
            closer: Some(closer),
            shutdown: Some(shutdown),
            dir: Some(dir),
        }
    }

    /// One stored message through the service's own `STORE` method, addressed
    /// to `to` — the principal the fetch's `PrincipalID` names.
    async fn seed_message(service: &OfflineService, to: Uuid, from: u128, message: &str) {
        let mut fields = FieldMap::new();
        fields.insert("METHOD".to_string(), Field::Str("STORE".to_string()));
        fields.insert("ToAgentID".to_string(), Field::Str(to.to_string()));
        fields.insert(
            "FromAgentID".to_string(),
            Field::Str(Uuid::from_u128(from).to_string()),
        );
        fields.insert(
            "FromAgentName".to_string(),
            Field::Str("Sender Resident".to_string()),
        );
        fields.insert("Message".to_string(), Field::Str(message.to_string()));
        let reply = ferroan_http::post_form(&format!("http://{}/offlineim", service.addr), &fields)
            .await
            .expect("the store");
        assert_eq!(
            reply.get("RESULT"),
            Some(&Field::Str("True".to_string())),
            "the store answered {reply:?}"
        );
    }

    /// The rows the store holds for `principal`, read over a second connection
    /// so the read cannot consume them.
    async fn stored_message_count(service: &OfflineService, principal: Uuid) -> i64 {
        let pool = ferroan_db::open_sqlite_file(&service.database, &["IM_Store"])
            .await
            .expect("the probe pool");
        let (count,) =
            sqlx::query_as::<_, (i64,)>("SELECT COUNT(*) FROM im_offline WHERE PrincipalID = ?")
                .bind(principal.to_string())
                .fetch_one(pool.sqlite().expect("the sqlite pool"))
                .await
                .expect("the count");
        pool.close().await;
        count
    }

    /// A `MakeWriter` collecting everything the subscriber formats, as
    /// `terrain_save.rs`'s capture harness does, so the wiring's hold-back is
    /// an observed fact and not a window that expired. The subscriber is this
    /// thread's default, set before the region starts: the test's runtime is
    /// current-thread, so the region's dispatch and its per-circuit tasks are
    /// polled on this thread and their events reach it. A global install would
    /// be process-wide state shared with every other test in this binary, and
    /// one subscriber per process is all there is.
    ///
    /// Every subscriber built from this harness raises its maximum level to
    /// DEBUG: `tracing_subscriber::fmt()`'s own default is INFO
    /// (`Subscriber::DEFAULT_MAX_LEVEL`, tracing-subscriber 0.3.23
    /// `src/fmt/mod.rs` 349), and every line these two tests wait for is a
    /// `debug!`, so the default filters the wiring's readout out and the wait
    /// expires on a region that ran the arm — a capture that cannot see its own
    /// needle reads exactly like a wiring that never fired. `terrain_save.rs`'s
    /// harness needs no such line because what it waits for is an `error!`.
    #[derive(Clone, Default)]
    struct CapturedLines(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedLines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CapturedLines {
        type Writer = CapturedLines;

        fn make_writer(&'a self) -> CapturedLines {
            self.clone()
        }
    }

    /// Wait, bounded, for `needle` in everything the subscriber has formatted,
    /// so the assertion after it cannot pass on a region whose movement arm
    /// never ran: the firing is observed, and the row count that follows is the
    /// wiring's doing rather than an arm that stayed idle.
    async fn wait_for_log_line(lines: &CapturedLines, needle: &str) -> String {
        let start = tokio::time::Instant::now();
        loop {
            let out = String::from_utf8(
                lines
                    .0
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .clone(),
            )
            .expect("the subscriber formats UTF-8");
            if out.contains(needle) {
                return out;
            }
            if start.elapsed() > Duration::from_secs(20) {
                panic!("the line {needle:?} never appeared within 20 s; captured:\n{out}");
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The row's close on the real path, at the step the independent review of
    /// 15 December 2026 marked FIX 1: an HG visitor's `CompleteAgentMovement`
    /// packet raises the circuit's movement event — the pin's
    /// `OnCompleteMovementToRegion` scope, `LLClientView.cs` 9456–9463 — the
    /// region's select arm runs the arrival wiring against the scene frame, the
    /// wiring's gates open on the `ViaHGLogin` bit with both modules set, and
    /// the fetch is held back rather than run, because the service's
    /// read-then-delete (`OfflineIMService.cs` 107–117) would destroy the
    /// visitor's only copy of a forward that reaches no one. The visitor's two
    /// rows are therefore still there when the wiring's own hold-back line has
    /// been observed, and the direct `GET` at the end is the control that the
    /// service in this test does delete: two rows left behind are the
    /// hold-back's doing and not an inert store. A wiring that fetched would
    /// drain them and fail at the count.
    ///
    /// The seat the wiring reads is the one the serve setup posted through
    /// `attach_chat`; the frame answers requests in order, so a query behind
    /// that post sees the seat.
    #[tokio::test]
    async fn a_completed_hg_movement_leaves_the_stored_messages() {
        let lines = CapturedLines::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(lines.clone())
            .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
            .finish();
        // This thread's default, set before the region starts; the
        // current-thread runtime polls the region's tasks here.
        let _guard = tracing::subscriber::set_default(subscriber);
        let mut service = offline_service().await;
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness =
            Harness::with_hg_arrival(Some(Arc::clone(&frame)), format!("http://{}", service.addr))
                .await;
        let visitor = harness.admit_hypergrid().await;
        seed_message(&service, visitor.agent_id, 0xF1, "first").await;
        seed_message(&service, visitor.agent_id, 0xF2, "second").await;
        let socket = open(&harness, visitor).await;
        movement(&socket, visitor, 2).await;
        wait_arrival(&socket).await;
        wait_for_log_line(
            &lines,
            &format!("the Hypergrid arrival for {}", visitor.agent_id),
        )
        .await;
        assert_eq!(
            stored_message_count(&service, visitor.agent_id).await,
            2,
            "the arrival consumed the visitor's stored messages"
        );
        // The control: the same service, asked directly, answers the set and
        // deletes it, so the count above is the wiring's hold-back and not a
        // store that never removes a row.
        let mut fields = FieldMap::new();
        fields.insert("METHOD".to_string(), Field::Str("GET".to_string()));
        fields.insert(
            "PrincipalID".to_string(),
            Field::Str(visitor.agent_id.to_string()),
        );
        let reply = ferroan_http::post_form(&format!("http://{}/offlineim", service.addr), &fields)
            .await
            .expect("the get");
        assert!(
            matches!(reply.get("RESULT"), Some(Field::Map(_))),
            "the direct get did not answer a set: {reply:?}"
        );
        assert_eq!(
            stored_message_count(&service, visitor.agent_id).await,
            0,
            "the direct get left the rows the pin's delete removes"
        );
        harness.finish().await.unwrap();
        service.stop().await;
    }

    /// The same packet on a plain arrival: the event fires — the circuit arms
    /// the listener per circuit, not per login — and the wiring's gate closes
    /// at the pin's bit test (`Constants.cs` 152,
    /// `GroupsServiceHGConnectorModule.cs` 171–172), so the fetch never runs
    /// and the stored set stays in place for a later HG arrival.
    ///
    /// The proof is the movement arm's own line for a stopped firing, which
    /// names the branch: the packet reached the wiring and the gate closed on
    /// the bit. A row count alone would not do it — under the hold-back every
    /// gate configuration leaves the rows where they are, which is why
    /// `hg_arrival.rs`'s closed-gate test asserts the outcome per branch and
    /// why this one waits for the branch instead of for a window to expire.
    #[tokio::test]
    async fn a_completed_movement_without_the_hg_bit_consumes_nothing() {
        let lines = CapturedLines::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(lines.clone())
            .with_max_level(tracing_subscriber::filter::LevelFilter::DEBUG)
            .finish();
        // This thread's default, set before the region starts; the
        // current-thread runtime polls the region's tasks here.
        let _guard = tracing::subscriber::set_default(subscriber);
        let mut service = offline_service().await;
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness =
            Harness::with_hg_arrival(Some(Arc::clone(&frame)), format!("http://{}", service.addr))
                .await;
        let visitor = harness.admit(false, false).await;
        seed_message(&service, visitor.agent_id, 0xF1, "first").await;
        seed_message(&service, visitor.agent_id, 0xF2, "second").await;
        let socket = open(&harness, visitor).await;
        movement(&socket, visitor, 2).await;
        wait_arrival(&socket).await;
        wait_for_log_line(
            &lines,
            &format!(
                "the Hypergrid arrival ran no handler for {}: GateClosed",
                visitor.agent_id
            ),
        )
        .await;
        assert_eq!(stored_message_count(&service, visitor.agent_id).await, 2);
        harness.finish().await.unwrap();
        service.stop().await;
    }

    /// The two (260) terrain methods' production routing (Q621): a
    /// `texturedetail` and a `textureheights` packet on an admitted circuit
    /// reach the write queue through the login-scene closure
    /// `dispatch_circuits` installs, and a stranger's reaches the same closure
    /// and queues nothing behind the gate. The helper test above calls the two
    /// helpers directly and the client's own test posts the converted call into
    /// a recording scene, so neither covers the arms that join them: deleting
    /// either would leave both green while production fell through to
    /// `scene_call`'s refusal, which stores nothing and resends no handshake.
    ///
    /// The blocks are the shapes the pin's own walk leaves behind: corner 9
    /// converts and the estate module refuses it later (656-657, 676-677), and
    /// a doubled space makes three fields, which 11063 and 11081 skip.
    #[tokio::test]
    async fn a_260_terrain_packet_queues_through_the_dispatch_closure() {
        use ferroan_protocol::msgs::{EstateOwnerMessage, estate_owner_message::ParamList};
        use ferroan_region::region_info_write::{RegionWriteJob, TerrainWriteJob};
        use ferroan_scene::TerrainWrite;

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(frame),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        let packet = |method: &[u8], parameters: &[&str]| {
            let mut message = EstateOwnerMessage::default();
            message.method_data.method = method.to_vec();
            for parameter in parameters {
                message.param_list.push(ParamList {
                    parameter: parameter.as_bytes().to_vec(),
                });
            }
            message.agent_data.agent_id = owner.agent_id;
            message.agent_data.session_id = owner.session_id;
            message
        };
        let message = packet(
            b"texturedetail",
            &[
                "0 b8d3965aad78bf43699bbff8eca6c975",
                "9 b8d3965aad78bf43699bbff8eca6c976",
                "2  b8d3965aad78bf43699bbff8eca6c977",
            ],
        );
        send(&socket, &message, 3).await;
        let RegionWriteJob::Terrain(TerrainWriteJob { writes }) =
            tokio::time::timeout(Duration::from_secs(10), harness.region_inbox.recv())
                .await
                .expect("the routed write arrives on the queue")
                .expect("the harness holds the receiver open")
        else {
            panic!("a terrain packet queued a terrain job");
        };
        assert_eq!(
            writes,
            vec![
                TerrainWrite::Texture {
                    corner: 0,
                    texture: Uuid::parse_str("b8d3965a-ad78-bf43-699b-bff8eca6c975").unwrap(),
                    pbr: false,
                },
                TerrainWrite::Texture {
                    corner: 9,
                    texture: Uuid::parse_str("b8d3965a-ad78-bf43-699b-bff8eca6c976").unwrap(),
                    pbr: false,
                },
            ],
            "the doubled-space block is three fields and the pin skips it \
             (11063); corner 9 converts here and the estate module refuses it"
        );

        let message = packet(
            b"textureheights",
            &["1 11.5 61.25", "1 2", "3 -250 9000000"],
        );
        // A sequence the circuit has not seen: `open` used 1, the movement 2
        // and the texture packet above 3, and a repeat of 3 is a duplicate the
        // circuit does not act on twice.
        send(&socket, &message, 4).await;
        let RegionWriteJob::Terrain(TerrainWriteJob { writes }) =
            tokio::time::timeout(Duration::from_secs(10), harness.region_inbox.recv())
                .await
                .expect("the routed write arrives on the queue")
                .expect("the harness holds the receiver open")
        else {
            panic!("a heights packet queued a terrain job");
        };
        assert_eq!(
            writes,
            vec![
                TerrainWrite::Heights {
                    corner: 1,
                    low: 11.5,
                    high: 61.25,
                },
                TerrainWrite::Heights {
                    corner: 3,
                    low: -250.0,
                    high: 9_000_000.0,
                },
            ],
            "the two-field block is skipped (11081), and the clamp is the \
             elevation property's, which the write applies"
        );

        // The same closure for an agent the gate refuses: the packet posts,
        // the helper returns its silent Applied, and nothing reaches the queue.
        // The window is the same path the writes above took, so a misrouted job
        // would arrive well inside it.
        let stranger = harness.admit_other().await;
        let other = open(&harness, stranger).await;
        movement(&other, stranger, 2).await;
        wait_arrival(&other).await;
        let mut refused = packet(b"texturedetail", &["0 b8d3965aad78bf43699bbff8eca6c975"]);
        refused.agent_data.agent_id = stranger.agent_id;
        refused.agent_data.session_id = stranger.session_id;
        send(&other, &refused, 3).await;
        assert!(
            tokio::time::timeout(Duration::from_secs(3), harness.region_inbox.recv())
                .await
                .is_err(),
            "a refused agent queues nothing"
        );
        harness.finish().await.unwrap();
    }

    /// Q622's production routing: a `setregionterrain` packet on an admitted
    /// circuit reaches the write queue through the login-scene closure
    /// `dispatch_circuits` installs, and neither a packet whose length is not
    /// nine nor a stranger's reaches it. The client's own test posts the
    /// converted call into a recording scene and the region's worker test
    /// queues a job directly, so neither covers the arms that join them:
    /// deleting the circuit's arm, the closure's arm or the gate would leave
    /// both green while production fell through to `scene_call`'s refusal,
    /// which stores nothing and fans out to nobody.
    ///
    /// The parameters are the shapes the pin's own conversions leave behind:
    /// a water height past the panel's 100 m, which 730 clamps, and two stored
    /// limits outside the method's ranges, which only the worker can clamp.
    #[tokio::test]
    async fn a_260_water_packet_queues_through_the_dispatch_closure() {
        use ferroan_protocol::msgs::{EstateOwnerMessage, estate_owner_message::ParamList};
        use ferroan_region::region_info_write::RegionWriteJob;
        use ferroan_scene::WaterWrite;

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(frame),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"setregionterrain".to_vec();
        for parameter in [
            "250", "111.5", "-111.5", "true", "t", "7.5", "1", "yes", "19.25",
        ] {
            message.param_list.push(ParamList {
                parameter: parameter.as_bytes().to_vec(),
            });
        }
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;
        let RegionWriteJob::Water(write) =
            tokio::time::timeout(Duration::from_secs(10), harness.region_inbox.recv())
                .await
                .expect("the routed write arrives on the queue")
                .expect("the harness holds the receiver open")
        else {
            panic!("a water packet queued a water job");
        };
        assert_eq!(
            write,
            WaterWrite {
                water_height: 250.0,
                terrain_raise_limit: 111.5,
                terrain_lower_limit: -111.5,
            },
            "the circuit converts and leaves the clamps to the method (730-732)"
        );

        // 11098-11101: a `ParamList` whose length is not nine logs and writes
        // nothing, and the same silence is a post that never happens. Eight is
        // the case that tells this method's exact nine apart from the
        // region-info path's "at least nine".
        let mut short = message.clone();
        short.param_list.pop();
        send(&socket, &short, 4).await;
        assert!(
            tokio::time::timeout(Duration::from_secs(3), harness.region_inbox.recv())
                .await
                .is_err(),
            "eight parameter blocks queue nothing"
        );

        // The same closure for an agent the gate refuses: 11096 runs before
        // the length check and the conversions, so the packet posts, the
        // helper returns its silent Applied and nothing reaches the queue.
        let stranger = harness.admit_other().await;
        let other = open(&harness, stranger).await;
        movement(&other, stranger, 2).await;
        wait_arrival(&other).await;
        let mut refused = message.clone();
        refused.agent_data.agent_id = stranger.agent_id;
        refused.agent_data.session_id = stranger.session_id;
        send(&other, &refused, 3).await;
        assert!(
            tokio::time::timeout(Duration::from_secs(3), harness.region_inbox.recv())
                .await
                .is_err(),
            "a refused agent queues nothing"
        );
        harness.finish().await.unwrap();
    }

    /// The next `AlertMessage` datagram on a socket: the decoded text plus
    /// the wire header the fixture records beside every alert line — the
    /// reliability and zero-code bits, the `AlertInfo` block count and the
    /// packet's own id. The loop reads and drops every other packet: an
    /// arrival's land packets and the throttle's retransmits share the
    /// socket with the alert.
    async fn recv_alert(socket: &tokio::net::UdpSocket) -> (String, bool, bool, usize, MsgId) {
        use ferroan_protocol::msgs::AlertMessage;
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == AlertMessage::ID {
                    let alert = packet.decode::<AlertMessage>().unwrap();
                    return (
                        ferroan_protocol::field_str(&alert.alert_data.message),
                        packet.reliable(),
                        packet.flags & ferroan_protocol::PacketFlags::ZEROCODED != 0,
                        alert.alert_info.len(),
                        packet.id,
                    );
                }
            }
        })
        .await
        .expect("the case answers with an alert")
    }

    /// The alert header the fixture's line for `case` records: the packet
    /// id, the reliability and zero-code bits and the `AlertInfo` block
    /// count, parsed off the line rather than substring-matched.
    fn fixture_alert_header(recording: &str, case: &str) -> (u16, bool, bool, usize) {
        let line = recording
            .lines()
            .find(|line| line.starts_with(&format!("case {case} ")))
            .unwrap_or_else(|| panic!("the fixture has no case {case}"));
        let field = |key: &str| {
            line.split_whitespace()
                .find_map(|word| word.strip_prefix(key))
                .unwrap_or_else(|| panic!("{case}: the line has no {key} field"))
        };
        (
            field("id=").parse().expect("the id parses"),
            field("reliable=") == "true",
            field("zerocoded=") == "true",
            field("info=").parse().expect("the count parses"),
        )
    }

    /// One received alert's header against the fixture's line for `case`:
    /// the reliability and zero-code bits, the `AlertInfo` count and the
    /// packet id the recording carries for that alert.
    fn assert_alert_header(recording: &str, case: &str, wire: (bool, bool, usize, MsgId)) {
        let (want_id, want_reliable, want_zerocoded, want_info) =
            fixture_alert_header(recording, case);
        let (reliable, zerocoded, info, id) = wire;
        assert_eq!(reliable, want_reliable, "{case}: the reliability bit");
        assert_eq!(zerocoded, want_zerocoded, "{case}: the zero-code bit");
        assert_eq!(info, want_info, "{case}: the AlertInfo count");
        assert_eq!(MsgId::Low(want_id), id, "{case}: the packet id");
    }

    /// Q740: the (260) `refreshmapvisibility` packet's whole path — the
    /// circuit posts the parameterless call, the dispatch closure's estate
    /// gate admits the owner, the frame runs the case's checks and the
    /// regeneration, and the client's first alert is `Terrain map generated`
    /// (LLClientView.cs 11314). The command's own second, inside the
    /// two-minute wait the success stored (11315), answers the wait text
    /// (11308) — the pin's static shared by every client in the process
    /// (11015-11016), and Ferroan's one frame runs every circuit's commands
    /// in turn.
    #[tokio::test]
    async fn a_260_refreshmapvisibility_packet_alerts_generated_then_the_wait() {
        use ferroan_protocol::msgs::EstateOwnerMessage;
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"refreshmapvisibility".to_vec();
        // The case reads no parameter block: none travel with the packet.
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;
        let (text, reliable, zerocoded, info, id) = recv_alert(&socket).await;
        assert_eq!(text, "Terrain map generated");
        assert_alert_header(
            include_str!("../../../fixtures/map-refresh/cases.txt"),
            "success-first",
            (reliable, zerocoded, info, id),
        );

        send(&socket, &message, 4).await;
        let (text, reliable, zerocoded, info, id) = recv_alert(&socket).await;
        assert_eq!(
            text,
            "Please wait at least 2 minutes between map generation commands"
        );
        assert_alert_header(
            include_str!("../../../fixtures/map-refresh/cases.txt"),
            "immediate-second",
            (reliable, zerocoded, info, id),
        );
        harness.finish().await.unwrap();
    }

    /// Q740: the gate is the case's first statement (LLClientView.cs
    /// 11291), and its failure is the pin's silent return: a stranger's
    /// command posts nothing, alerts nothing, and the module and cooldown
    /// behind it never run. The window is the same path the admitted command
    /// above took, so a stray alert would arrive well inside it.
    #[tokio::test]
    async fn a_strangers_refreshmapvisibility_packet_alerts_nothing() {
        use ferroan_protocol::msgs::EstateOwnerMessage;
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let stranger = harness.admit_other().await;
        let socket = open(&harness, stranger).await;
        movement(&socket, stranger, 2).await;
        wait_arrival(&socket).await;

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"refreshmapvisibility".to_vec();
        message.agent_data.agent_id = stranger.agent_id;
        message.agent_data.session_id = stranger.session_id;
        send(&socket, &message, 3).await;
        let mut alerts = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(3), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == ferroan_protocol::msgs::AlertMessage::ID {
                    alerts.push(packet.id);
                    break;
                }
            }
        })
        .await;
        assert!(
            alerts.is_empty(),
            "the gate's silent return answered with {alerts:?}"
        );
        harness.finish().await.unwrap();
    }

    /// Q740: the case's second check is the world map module's registration
    /// (LLClientView.cs 11293-11298). A region whose `[Map]`/`[Startup]`
    /// key names no module — the config parser resolves it, and the test
    /// swaps the frame's copy the way the load would have — answers the
    /// missing-generator alert with the pin's misspelling (11296), whatever
    /// the cooldown holds, and regenerates nothing. The production install
    /// of that swap — the key reaching the frame through `load_terrain` —
    /// has its own test below, which fails when the install is removed.
    #[tokio::test]
    async fn a_region_without_the_world_map_module_alerts_the_misspelling() {
        use ferroan_protocol::msgs::EstateOwnerMessage;
        use ferroan_scene::map_refresh::WorldMapModule;

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        frame
            .set_world_map_module(WorldMapModule::new(false))
            .unwrap()
            .wait()
            .await
            .unwrap();
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"refreshmapvisibility".to_vec();
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;
        let (text, reliable, zerocoded, info, id) = recv_alert(&socket).await;
        assert_eq!(text, "Terrain map generator not avaiable");
        assert_alert_header(
            include_str!("../../../fixtures/map-refresh/cases.txt"),
            "module-absent",
            (reliable, zerocoded, info, id),
        );
        // The misspelling is the text: a second command inside the wait the
        // first did not start still answers the missing module, 11293 before
        // 11305 — the same row's answer, header included.
        send(&socket, &message, 4).await;
        let (text, reliable, zerocoded, info, id) = recv_alert(&socket).await;
        assert_eq!(text, "Terrain map generator not avaiable");
        assert_alert_header(
            include_str!("../../../fixtures/map-refresh/cases.txt"),
            "module-absent",
            (reliable, zerocoded, info, id),
        );
        harness.finish().await.unwrap();
    }

    /// Q740 review (check 4): the misspelling test above writes the frame's
    /// flag directly, so dropping the `set_world_map_module` install from
    /// `load_terrain` would leave every test green while a region configured
    /// without the module still answered it as present — the frame's default
    /// registers the module, as the shipped configuration's default key does.
    /// This drives the production load path instead: a bare config whose
    /// `[Map]` key names no module, the frame `load_terrain` builds from it,
    /// and the same (260) packet the end-to-end walks. The answer is the
    /// misspelling with the fixture's own header, so the config-to-frame
    /// wiring goes red when the install is removed and the frame's default
    /// answers `Terrain map generated`.
    #[tokio::test]
    async fn load_terrain_installs_the_world_map_module_the_key_names() {
        use ferroan_protocol::msgs::EstateOwnerMessage;

        let server = Config::parse(
            "[Network]\nbind_ip_address=127.0.0.1\nhttp_listener_port=9000\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\nWorldMapModule=None\n",
        )
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert!(
            !config.world_map_module.enabled(),
            "the ini reached the config"
        );

        let frame = load_terrain(&config)
            .await
            .unwrap()
            .expect("load_terrain builds a frame");
        assert!(
            !frame.has_map(),
            "the bare config builds the map-less frame"
        );

        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(frame),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"refreshmapvisibility".to_vec();
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;
        let (text, reliable, zerocoded, info, id) = recv_alert(&socket).await;
        assert_eq!(text, "Terrain map generator not avaiable");
        assert_alert_header(
            include_str!("../../../fixtures/map-refresh/cases.txt"),
            "module-absent",
            (reliable, zerocoded, info, id),
        );
        harness.finish().await.unwrap();
    }

    /// Q740: the fixture's gate rows and alert bytes, measured against the
    /// region's own gate and the client's alert builder. The gate rows: the
    /// stranger and the nil uuid the fixture ran are the two agents the
    /// estate gate refuses — the pin's silent return (LLClientView.cs
    /// 11291, PermissionsModule.cs 1548-1560 with its nil check at
    /// 674-679) — and the owner and the manager it admitted are the two
    /// `IsEstateManager` accepts. The alert bytes: every recorded text is
    /// one of the four alert constants with the pin's `StringToBytes256`
    /// terminator, the client's `alert_message` builder reproduces those
    /// bytes exactly, the protocol's field read round-trips them, and the
    /// header the pin wrote is the `AlertMessage` template's own — 134,
    /// reliable, unencoded, with the empty `AlertInfo` the pin's
    /// `SendAlertMessage` (3186-3193) leaves.
    #[test]
    fn the_fixture_gate_rows_and_alert_bytes_match_the_region() {
        use ferroan_scene::map_refresh::{COOLDOWN, GENERATED, IN_PROGRESS, NOT_AVAILABLE};

        let recording = include_str!("../../../fixtures/map-refresh/cases.txt");
        let owner = Uuid::from_u128(0x2a);
        let manager = Uuid::from_u128(0x2b);
        let stranger = Uuid::from_u128(0x2c);
        let mut gate = estate_gate(owner);
        gate.set_managers(vec![manager]);

        let mut alerts = 0;
        for line in recording.lines().filter(|line| line.starts_with("case ")) {
            let name = line.split_whitespace().nth(1).unwrap_or_default();
            let agent = fixture_field(line, "agent=").unwrap_or_default();
            let admitted = match agent.as_str() {
                "owner" | "manager" => true,
                "stranger" | "nil" => false,
                other => panic!("{name}: unknown agent {other}"),
            };
            let agent_uuid = match agent.as_str() {
                "owner" => owner,
                "manager" => manager,
                "nil" => Uuid::nil(),
                _ => stranger,
            };
            assert_eq!(
                gate.can_issue_estate_command(agent_uuid),
                admitted,
                "{name}: the gate's verdict for {agent}"
            );
            if !admitted {
                // The refusal is the pin's silent return: no datagram.
                assert!(line.contains("datagrams=0"), "{name}: the silent refusal");
            }
            let Some(text_hex) = fixture_field(line, "text=") else {
                continue;
            };
            alerts += 1;
            let wire = fixture_unhex(&text_hex);
            // The terminator NUL the pin's `StringToBytes256` appends.
            assert_eq!(wire.last(), Some(&0), "{name}: the text's terminator");
            let text =
                std::str::from_utf8(&wire[..wire.len() - 1]).expect("{name}: the text's UTF-8");
            assert!(
                [NOT_AVAILABLE, IN_PROGRESS, COOLDOWN, GENERATED].contains(&text),
                "{name}: {text:?} is not one of the four alerts"
            );
            // The client's builder reproduces the recorded bytes exactly.
            assert_eq!(
                ferroan_client::alert_message(text).alert_data.message,
                wire,
                "{name}: the builder's message field"
            );
            // The protocol's field read round-trips the same bytes.
            assert_eq!(
                ferroan_protocol::field_str(&wire),
                text,
                "{name}: the field read"
            );
            // The header the pin wrote: the `AlertMessage` template's own,
            // parsed off the line — the end-to-end tests compare the wire's
            // own header against these same fields, case by case.
            let (id, reliable, zerocoded, info) = fixture_alert_header(recording, name);
            assert_eq!(id, 134, "{name}: the packet id");
            assert!(reliable, "{name}: the reliability bit");
            assert!(!zerocoded, "{name}: the zero-code bit");
            assert_eq!(info, 0, "{name}: the AlertInfo count");
            // The packet the client builds carries the empty AlertInfo the
            // recording's count is.
            assert_eq!(
                ferroan_client::alert_message(text).alert_info.len(),
                info,
                "{name}: the builder's AlertInfo count"
            );
        }
        assert_eq!(alerts, 13, "the fixture's alert rows");
    }

    /// One `key=value` field of a fixture row. The value stops at the next
    /// space.
    fn fixture_field(line: &str, key: &str) -> Option<String> {
        line.split_whitespace()
            .find_map(|word| word.strip_prefix(key))
            .map(|value| value.to_owned())
    }

    /// Uppercase hex, the fixture's spelling, back to bytes.
    fn fixture_unhex(hex: &str) -> Vec<u8> {
        assert!(hex.len().is_multiple_of(2), "{hex} is not byte-aligned");
        (0..hex.len() / 2)
            .map(|index| {
                u8::from_str_radix(&hex[2 * index..2 * index + 2], 16)
                    .unwrap_or_else(|error| panic!("{hex}: {error}"))
            })
            .collect()
    }

    /// The (260) `setregiondebug` request's production routing (Q741): a
    /// packet on an admitted circuit reaches the login-scene closure
    /// `dispatch_circuits` installs, the gate lets the estate owner through,
    /// and the three stored flags land on the frame's model with
    /// `Scene.ScriptsEnabled` moving in the same call
    /// (`EstateManagementModule.cs` 1637-1644). The physics worker stops too,
    /// because a stock region has the commands module:
    /// `RegionModulesControllerPlugin.cs` 352-356 loads every registered
    /// non-shared module unless `[Modules] Setup_<id>` is exactly `disabled`,
    /// and the harness config names none.
    ///
    /// A stranger's packet reaches the same closure and changes nothing, which
    /// is `LLClientView.cs` 11203's silent return. Deleting the closure's arm
    /// leaves this red while the client's and the frame's tests stay green:
    /// the call then falls through to `scene_call`, which refuses it, and no
    /// flag moves.
    #[tokio::test]
    async fn a_260_setregiondebug_packet_reaches_the_frame_through_the_dispatch_closure() {
        use ferroan_protocol::msgs::{EstateOwnerMessage, estate_owner_message::ParamList};

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        // The worker starts enabled, and the read is the one that changes
        // nothing: `estate_debug` with the module absent reads the flag.
        assert!(
            frame
                .estate_debug(false, false)
                .unwrap()
                .wait()
                .await
                .unwrap(),
            "the worker starts stepping"
        );
        let (model, scripts) = frame.region_info_state().unwrap().wait().await.unwrap();
        assert!(scripts, "a fresh model leaves scripts on");
        assert!(!model.settings.disable_physics);

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"setregiondebug".to_vec();
        // "1" is true, "0" is false and "y" is true: the packet's table.
        for parameter in ["1", "0", "y"] {
            message.param_list.push(ParamList {
                parameter: parameter.as_bytes().to_vec(),
            });
        }
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;

        let (model, scripts) = landed(&frame).await;
        assert!(model.settings.disable_scripts, "parameter 0 stored");
        assert!(
            !model.settings.disable_collisions,
            "parameter 1 stored false"
        );
        assert!(model.settings.disable_physics, "parameter 2 stored");
        assert!(!scripts, "Scene.ScriptsEnabled moved immediately");
        let flags = model.region_flags();
        assert_eq!(flags & (1 << 12), 0, "collisions stay enabled");
        assert_eq!(flags & (1 << 13), 1 << 13, "scripts are disabled");
        assert_eq!(flags & (1 << 14), 1 << 14, "physics is disabled");
        // The worker's stop is the routed request's *second* half and
        // `landed` answers after the first, so the flag is waited for instead
        // of read once: the circuit task issues `estate_debug` only after
        // `write_region_debug`'s reply lands, and a test read queued ahead of
        // that would see the flag before it moved.
        assert!(
            !physics_flag_reaches(&frame, false).await,
            "the commands module is present, so the worker stopped"
        );

        // A stranger's packet, with different words: the gate refuses it and
        // every value above stands.
        let stranger = harness.admit_other().await;
        let other = open(&harness, stranger).await;
        movement(&other, stranger, 2).await;
        wait_arrival(&other).await;
        message.agent_data.agent_id = stranger.agent_id;
        message.agent_data.session_id = stranger.session_id;
        message.param_list.clear();
        for parameter in ["0", "1", "0"] {
            message.param_list.push(ParamList {
                parameter: parameter.as_bytes().to_vec(),
            });
        }
        send(&other, &message, 4).await;
        // The refusal is the absence of a write, so the window is polled and
        // every read inside it has to agree: the stranger's packet travels
        // through the circuit task and could otherwise land behind this read,
        // the race `physics_flag_held` was added for.
        region_debug_held(&frame, Duration::from_millis(500)).await;
        harness.finish().await.unwrap();
    }

    /// The same (260) `setregiondebug` request on a region whose config refuses
    /// the commands module (Q741): `[Modules]
    /// Setup_SceneCommandsModule=disabled`, the one word
    /// `RegionModulesControllerPlugin.cs` 352-356 skips a non-shared module
    /// on, so the pin's `Scene.RequestModuleInterface<ISceneCommandsModule>()`
    /// (1646) answers null and `HandleEstateDebugRegionRequest`'s
    /// `if (scm != null)` (1648) does not run. The stored half is
    /// unconditional — the pin's own comment at 1643 says it "pauses or resumes
    /// the scripts whether or not the scene commands module is loaded" — so the
    /// three flags and `Scene.ScriptsEnabled` still land, and the physics
    /// worker keeps stepping.
    ///
    /// This is the fixture's `debug all-on commands-absent` row driven through
    /// the real packet instead of reflection: that row records
    /// `disable_physics=True disable_scripts=True disable_collisions=True
    /// scripts_before=True scripts_after=False physics_before=True
    /// physics_after=True`, and its `commands-present` twin records
    /// `physics_after=False`. The test above is that twin.
    ///
    /// Hardcoding `true` for `commands_present` at the call site leaves this
    /// red while every other test stays green: the worker's flag would move to
    /// disabled by the `(!disablePhysics).ToString()` key. Hardcoding `false`
    /// leaves the test above red. The configured value therefore reaches
    /// `estate_debug` from the config and not from a literal.
    #[tokio::test]
    async fn a_260_setregiondebug_packet_with_the_module_disabled_keeps_the_worker_stepping() {
        use ferroan_protocol::msgs::{EstateOwnerMessage, estate_owner_message::ParamList};

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_commands_module_disabled(Some(Arc::clone(&frame))).await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        // The row's `physics_before` and the fresh model's four values. The
        // read is `estate_debug` with the module absent, which changes nothing.
        assert!(
            frame
                .estate_debug(false, false)
                .unwrap()
                .wait()
                .await
                .unwrap(),
            "the worker starts stepping"
        );
        let (model, scripts) = frame.region_info_state().unwrap().wait().await.unwrap();
        assert!(scripts, "a fresh model leaves scripts on");
        assert!(!model.settings.disable_physics);
        assert!(!model.settings.disable_scripts);
        assert!(!model.settings.disable_collisions);

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"setregiondebug".to_vec();
        // All three on, the fixture's `all-on` input: parameter 0 is
        // `scripted`, 1 `collisionEvents` and 2 `physics`
        // (`LLClientView.cs` 11207-11209), and `"1"` is true in
        // `convertParamStringToBool`'s table (6494).
        for parameter in ["1", "1", "1"] {
            message.param_list.push(ParamList {
                parameter: parameter.as_bytes().to_vec(),
            });
        }
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;

        let (model, scripts) = landed(&frame).await;
        assert!(model.settings.disable_scripts, "parameter 0 stored");
        assert!(model.settings.disable_collisions, "parameter 1 stored");
        assert!(model.settings.disable_physics, "parameter 2 stored");
        assert!(
            !scripts,
            "Scene.ScriptsEnabled moves with the module absent, as 1644 does"
        );
        let flags = model.region_flags();
        assert_eq!(flags & (1 << 12), 1 << 12, "collisions are disabled");
        assert_eq!(flags & (1 << 13), 1 << 13, "scripts are disabled");
        assert_eq!(flags & (1 << 14), 1 << 14, "physics is disabled");

        // The row's `physics_after`, and the assertion the review asked for:
        // the configured value reached `estate_debug`, so the worker never
        // moved. A literal `true` at the call site fails here. The flag is
        // held across a window rather than read once, because there is no
        // value to wait for: a wrong call site's `set_physics` would be in
        // the frame's queue inside the window, and this test's own read can
        // be the one queued ahead of it.
        physics_flag_held(&frame, Duration::from_millis(500)).await;
        harness.finish().await.unwrap();
    }

    /// The worker's physics flag, read until it reaches `want` or a deadline
    /// passes.
    ///
    /// The routed request's second half is issued by the circuit task only
    /// after the first half's reply lands, and [`TerrainFrame::request`] puts
    /// both on one FIFO channel, so a test that reads the flag the moment the
    /// model shows the stored write can have its read queued ahead of the
    /// production one and see the value before it moves. Waiting for the
    /// value removes that race and keeps both mutations: a call site
    /// hardcoding `false` never reaches `false`, and one hardcoding `true`
    /// reaches the wrong value and never the one a present module leaves.
    async fn physics_flag_reaches(frame: &Arc<TerrainFrame>, want: bool) -> bool {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let flag = frame
                .estate_debug(false, false)
                .unwrap()
                .wait()
                .await
                .unwrap();
            if flag == want {
                return flag;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the worker's physics flag never reached {want}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Assert the worker's physics flag stays `true` for `window`.
    ///
    /// The commands-module-absent request's second half changes nothing, so
    /// unlike [`physics_flag_reaches`] there is no value to wait for and no
    /// completion to observe. What proves the configured value reached
    /// `estate_debug` is that the flag does not move, and a single read cannot
    /// show that: a wrong call site's `set_physics` may already be behind this
    /// test's read on the frame's queue. Every read inside the window has to
    /// agree, so a literal `true` at the call site reddens the test on its
    /// second read at the latest.
    async fn physics_flag_held(frame: &Arc<TerrainFrame>, window: Duration) {
        let deadline = tokio::time::Instant::now() + window;
        loop {
            assert!(
                frame
                    .estate_debug(false, false)
                    .unwrap()
                    .wait()
                    .await
                    .unwrap(),
                "the commands module is absent, so the worker kept stepping"
            );
            if tokio::time::Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Assert the estate owner's stored values, the scripts value and the
    /// worker's physics flag all stand for `window`.
    ///
    /// A refusal is the absence of a write, and a single read cannot show that:
    /// the refused packet travels through the circuit task and reaches the
    /// frame's queue behind this test's read, so a gate that stopped refusing
    /// could land its write after the one read and leave the block green. This
    /// is [`physics_flag_held`] for the stored half, for the same reason, and
    /// the values it holds are the owner request's: `["1", "0", "y"]` stores
    /// scripts and physics, leaves collisions, and moves `ScriptsEnabled` off.
    async fn region_debug_held(frame: &Arc<TerrainFrame>, window: Duration) {
        let deadline = tokio::time::Instant::now() + window;
        loop {
            let (model, scripts) = frame.region_info_state().unwrap().wait().await.unwrap();
            assert!(
                model.settings.disable_scripts,
                "a refused agent stores nothing"
            );
            assert!(
                !model.settings.disable_collisions,
                "a refused agent stores nothing"
            );
            assert!(
                model.settings.disable_physics,
                "a refused agent stores nothing"
            );
            assert!(!scripts, "a refused agent moves no scripts value");
            assert!(
                !frame
                    .estate_debug(false, false)
                    .unwrap()
                    .wait()
                    .await
                    .unwrap(),
                "a refused agent leaves the worker alone"
            );
            if tokio::time::Instant::now() >= deadline {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// The frame's model and scripts value once the routed request has landed:
    /// polled, because the closure answers on the circuit's own task and the
    /// write runs on the frame thread.
    ///
    /// "Landed" here is the request's **first** half only — the stored write.
    /// The circuit task issues the second (`estate_debug`) after this reply,
    /// so a caller that needs the worker's state waits for it with
    /// [`physics_flag_reaches`] or [`physics_flag_held`] rather than reading
    /// the flag once from here.
    async fn landed(frame: &Arc<TerrainFrame>) -> (ferroan_scene::RegionInfoModel, bool) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let state = frame.region_info_state().unwrap().wait().await.unwrap();
            if state.0.settings.disable_physics {
                return state;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the routed request never landed"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Q739: the terrain-brush fixture's gate rows, replayed against the
    /// region's own staff gate. Every one of the fixture's cases records the
    /// pin's two `CanIssueEstateCommand` verdicts for its actor — the
    /// packet's `false` flag (`LLClientView.cs` 11236, the manager fold) and
    /// the handler's `true` flag (`TerrainModule.cs` 1551, the owner fold) —
    /// and the bake closes on the pair's split: a manager who is neither the
    /// owner nor an administrator passes the packet's gate and writes
    /// nothing. The replay builds one gate per row from the ini the oracle
    /// gave the pin's module — `[Permissions] allow_grid_gods=true` on every
    /// row (the oracle's `Settings` record), `serverside_object_permissions=
    /// false` under the bypass key, the module disabled under `NoModule` —
    /// with the case's own account level noted, and asserts both verdicts.
    #[test]
    fn the_terrain_bake_fixture_gate_rows_match_the_region_gates() {
        #[derive(serde::Deserialize)]
        struct Fixture {
            revision: String,
            users: Users,
            cases: Vec<Row>,
        }

        #[derive(serde::Deserialize)]
        struct Users {
            #[serde(rename = "estateOwner")]
            estate_owner: String,
            manager: String,
            #[serde(rename = "parcelOwner")]
            parcel_owner: String,
            stranger: String,
        }

        #[derive(serde::Deserialize)]
        struct Row {
            observed: Observed,
        }

        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Observed {
            id: String,
            actor: String,
            user_level: i32,
            estate_managers: bool,
            bypass: bool,
            no_module: bool,
            gates: Gates,
        }

        #[derive(serde::Deserialize)]
        struct Gates {
            manager: bool,
            owner: bool,
        }

        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/terrain-brush/observations.json"),
        )
        .expect("the terrain-brush fixture reads");
        let fixture: Fixture =
            serde_json::from_str(&text).expect("the terrain-brush fixture parses");
        assert_eq!(
            fixture.revision, "7dbaf74dd6d4c520d31875b7e37a31fade29323a",
            "the fixture was generated at the row's pin"
        );
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let manager = Uuid::parse_str(&fixture.users.manager).expect("the manager parses");
        let mut closing = 0;
        for row in &fixture.cases {
            let observed = &row.observed;
            let id = observed.id.as_str();
            // The oracle's `ActorId` switch: the fixture's actor names are
            // its own account constants.
            let actor = Uuid::parse_str(match observed.actor.as_str() {
                "estate-owner" => &fixture.users.estate_owner,
                "manager" => &fixture.users.manager,
                "owner" => &fixture.users.parcel_owner,
                "stranger" => &fixture.users.stranger,
                other => panic!("{id}: unknown actor {other}"),
            })
            .expect("the fixture's actor id parses");
            // `NoModule` is the oracle's unregistered module: the pin's
            // facade finds no handler and answers true to both flags
            // (`Scene.Permissions.cs` 867-880), which is the config's
            // disabled-module reading here.
            let module = if observed.no_module {
                "[Startup]\nSecurePermissionsLoading=false\n\
                 [Modules]\nSetup_DefaultPermissionsModule=disabled\n"
            } else {
                ""
            };
            let server = Config::parse(&format!(
                "[Network]\nbind_ip_address=127.0.0.1\nhttp_listener_port=9000\n\
                 [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
                 [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
                 [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
                 [Map]\nGenerateMaptiles=false\n\
                 [Estates]\nDefaultEstateOwnerUUID={estate}\n\
                 [Permissions]\nallow_grid_gods=true\n\
                 serverside_object_permissions={serverside}\n\
                 {module}",
                estate = fixture.users.estate_owner,
                serverside = !observed.bypass,
            ))
            .expect("the row's config parses");
            let config = RegionConfig::from_configs(&server, &regions)
                .unwrap_or_else(|error| panic!("{id}: the row's config reads: {error}"));
            let mut gate = StaffGate::from_config(&config);
            if observed.estate_managers {
                gate.set_managers(vec![manager]);
            }
            if observed.user_level > 0 {
                gate.note_level(actor, observed.user_level);
            }
            assert_eq!(
                gate.can_issue_estate_command(actor),
                observed.gates.manager,
                "{id}: the packet's gate (LLClientView.cs 11236)"
            );
            assert_eq!(
                gate.can_issue_owner_estate_command(actor),
                observed.gates.owner,
                "{id}: the handler's gate (TerrainModule.cs 1551)"
            );
            if observed.gates.manager && !observed.gates.owner {
                closing += 1;
            }
        }
        assert!(
            closing >= 1,
            "the fixture carries the row's closing case: a manager who passes \
             the packet's gate and fails the handler's"
        );
    }

    /// Q739: the shipped `bake_terrain` over a real frame — the two gates in
    /// the pin's order, then the inbound post that carries the row write.
    /// The estate owner's bake hands the frame thread a `Baked` job carrying
    /// the live map's cells, the row write the store worker performs. The
    /// manager — the row's closing case — passes the packet's gate (asserted
    /// here, so the pair below is the split and not a shared refusal) and
    /// fails the handler's: the pin's `if` has no `else`, so the region
    /// answers the `Applied` the pin's silent return leaves the connection
    /// with, and no job rides. The stranger fails the packet's gate itself.
    /// The end-to-end wire is
    /// `a_260_terrain_bake_packet_moves_the_baked_baseline_through_the_dispatch_closure`.
    #[tokio::test]
    async fn the_bake_helper_hands_the_owner_a_row_job_and_nothing_for_the_managers() {
        let owner = Uuid::from_u128(0x7390_0001);
        let manager = Uuid::from_u128(0x7390_0002);
        let stranger = Uuid::from_u128(0x7390_0003);
        let mut gate = estate_gate(owner);
        gate.set_managers(vec![manager]);

        let map = ferroan_scene::Heightmap::from_cells(32, 32, vec![18.0; 32 * 32]);
        let frame = TerrainFrame::start(map).unwrap();
        let mut inbox = frame
            .terrain_inbox()
            .expect("a fresh frame's terrain inbox is untaken");

        // The startup baseline: the pin's no-row fallback (`UpdateBakedMap`
        // 752-758) copies the loaded map while the store's row is absent.
        let baseline = frame
            .baked_terrain()
            .unwrap()
            .wait()
            .await
            .unwrap()
            .expect("the frame thread's startup copy");
        assert_eq!(
            baseline.cells(),
            [18.0; 32 * 32].as_slice(),
            "the fresh frame's baseline is the live map's copy"
        );

        // The estate owner: both gates admit, the post queues, the job rides.
        assert!(
            gate.can_issue_estate_command(owner),
            "the owner passes the packet's gate"
        );
        assert!(
            gate.can_issue_owner_estate_command(owner),
            "the owner passes the handler's"
        );
        let answer = bake_terrain(&frame, gate.clone(), owner);
        assert!(
            matches!(answer, SceneAnswer::Ready(Ok(SceneReply::Applied))),
            "the owner's bake answers the pin's silence with Applied"
        );
        let job = tokio::time::timeout(Duration::from_secs(10), inbox.recv())
            .await
            .expect("the owner's bake handed a row job")
            .expect("the queue is open");
        let ferroan_scene::TerrainSaveJob::Baked(stored) = job else {
            panic!("the owner's bake handed a job that is not the baked row's");
        };
        assert_eq!(
            stored.cells(),
            [18.0; 32 * 32].as_slice(),
            "the job carries the live map's cells"
        );

        // The manager: the packet's gate admits (11236) and the handler's
        // refuses (1551). The write the pin does not make, the region does
        // not make either.
        assert!(
            gate.can_issue_estate_command(manager),
            "the manager passes the packet's gate"
        );
        assert!(
            !gate.can_issue_owner_estate_command(manager),
            "the manager fails the handler's"
        );
        let answer = bake_terrain(&frame, gate.clone(), manager);
        assert!(
            matches!(answer, SceneAnswer::Ready(Ok(SceneReply::Applied))),
            "the refused bake answers Applied like the pin's silent return"
        );
        let arrived = tokio::time::timeout(Duration::from_millis(500), inbox.recv()).await;
        assert!(
            arrived.is_err(),
            "the manager's bake handed no row job: {arrived:?}"
        );

        // The stranger: the packet's gate itself refuses (11236), before the
        // parameter is even read.
        assert!(!gate.can_issue_estate_command(stranger));
        assert!(!gate.can_issue_owner_estate_command(stranger));
        let answer = bake_terrain(&frame, gate, stranger);
        assert!(
            matches!(answer, SceneAnswer::Ready(Ok(SceneReply::Applied))),
            "the refused bake answers Applied like the pin's silent return"
        );
        let arrived = tokio::time::timeout(Duration::from_millis(500), inbox.recv()).await;
        assert!(
            arrived.is_err(),
            "the stranger's bake handed no row job: {arrived:?}"
        );
    }

    /// Q739 end to end: a real 260 `terrain`/`bake` packet on an admitted
    /// circuit reaches the frame through the login-scene closure
    /// `dispatch_circuits` installs, the way Q741's `setregiondebug` does.
    /// The estate owner's bake moves the frame's baked baseline from the
    /// stored row's install to the live map's copy — the `UpdateBakedMap`
    /// (752-759) the pin's delegate runs — and a stranger's, refused at the
    /// packet's gate (11236), leaves the baseline standing across a held
    /// window, a refusal being the absence of a write.
    ///
    /// The manager fold (the packet's gate admits, the handler's refuses) has
    /// no harness seat: the harness's gate carries no managers and its config
    /// names none. The fixture's gate rows and
    /// `the_bake_helper_hands_the_owner_a_row_job_and_nothing_for_the_managers`
    /// carry that split.
    #[tokio::test]
    async fn a_260_terrain_bake_packet_moves_the_baked_baseline_through_the_dispatch_closure() {
        use ferroan_protocol::msgs::{EstateOwnerMessage, estate_owner_message::ParamList};

        let map = ferroan_scene::Heightmap::from_cells(32, 32, vec![18.0; 32 * 32]);
        let frame = Arc::new(TerrainFrame::start(map).unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        // A stored row stands in for the region's load: the baseline the
        // bake must move, installed the way `load_terrain` installs the
        // store's `bakedterrain` row.
        let row = ferroan_scene::Heightmap::from_cells(32, 32, vec![20.0; 32 * 32]);
        frame.set_baked_terrain(row).unwrap().wait().await.unwrap();
        let installed = frame
            .baked_terrain()
            .unwrap()
            .wait()
            .await
            .unwrap()
            .expect("the stored row's baseline");
        assert_eq!(
            installed.cells(),
            [20.0; 32 * 32].as_slice(),
            "the harness frame holds the row's baseline before the packet"
        );

        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"terrain".to_vec();
        message.param_list.push(ParamList {
            parameter: b"bake".to_vec(),
        });
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;

        // The baseline moves to the live map's copy: polled, because the
        // packet travels through the circuit task and the write runs on the
        // frame thread.
        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let baked = frame
                .baked_terrain()
                .unwrap()
                .wait()
                .await
                .unwrap()
                .expect("the bake leaves a baseline");
            if baked.cells() == [18.0; 32 * 32].as_slice() {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "the owner's bake never moved the baseline"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        // A distinct baseline goes back in before the stranger's packet: the
        // owner's bake leaves the baseline as the live map's copy (flat 18),
        // so a wrongly admitted stranger bake would install the very same
        // cells and the hold below would read an admission as a refusal.
        // With the distinct row installed, an admitted stranger bake replaces
        // 20.0 with the live map's 18.0 and the hold reddens.
        let distinct = ferroan_scene::Heightmap::from_cells(32, 32, vec![20.0; 32 * 32]);
        frame
            .set_baked_terrain(distinct)
            .unwrap()
            .wait()
            .await
            .unwrap();

        // A stranger's packet under the same words: the packet's gate
        // refuses it (11236) and the installed row stands. Held across a
        // window rather than read once, as `region_debug_held` holds: the
        // refused packet could otherwise land behind this read.
        let stranger = harness.admit_other().await;
        let other = open(&harness, stranger).await;
        movement(&other, stranger, 2).await;
        wait_arrival(&other).await;
        message.agent_data.agent_id = stranger.agent_id;
        message.agent_data.session_id = stranger.session_id;
        send(&other, &message, 4).await;
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        loop {
            let baked = frame
                .baked_terrain()
                .unwrap()
                .wait()
                .await
                .unwrap()
                .expect("the refused bake leaves the baseline standing");
            assert_eq!(
                baked.cells(),
                [20.0; 32 * 32].as_slice(),
                "a refused bake moves nothing: an admitted stranger's bake \
                 would replace the installed row with the live map's copy"
            );
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        harness.finish().await.unwrap();
    }

    /// The (260) read's production routing: a `getinfo` packet on an admitted
    /// circuit that may issue estate commands reaches the frame through the
    /// login-scene closure `dispatch_circuits` installs, and the viewer that
    /// asked gets the whole reply on its own socket — the `estateupdateinfo`
    /// packet with both of its ids nil (`LLClientView.cs` 6698-6701) and the
    /// four `setaccess` lists carrying the asker's id and the session the
    /// circuit stamps (6518-6519). A stranger's packet reaches the same closure
    /// and gets nothing at all, the silent return at 11029.
    ///
    /// Neither end of the pair covers the arm that joins them: the client's
    /// `estate_info_request_posts_the_invoice` posts the call into a recording
    /// scene, and the frame's
    /// `the_estate_floater_reaches_only_the_client_that_asked` builds the
    /// packets without a circuit. Deleting the gate arm would leave both green
    /// while production answered a stranger's `getinfo` with the region's
    /// estate.
    #[tokio::test]
    async fn a_260_getinfo_packet_replies_through_the_dispatch_closure() {
        use ferroan_protocol::msgs::EstateOwnerMessage;

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(frame),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        // The request's method name is `getinfo`
        // (`estate_owner_message::estate_info_invoice`); the reply's first
        // packet is the `estateupdateinfo` one.
        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"getinfo\0".to_vec();
        message.method_data.invoice = Uuid::from_u128(0xe1);
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 4).await;

        let replies = floater_datagrams(&socket, 5).await;
        // The measured bytes and not the constants the builder writes: this test
        // reads the reply off a real socket, so comparing it with the value
        // `estate_floater` put there would pass whatever those held. The pin's
        // `Utils.StringToBytes` appends the terminator (6701 and 6521), so the
        // wire carries `11` over seventeen bytes and `0a` over ten, which is
        // what the fixture's two `reencoded` rows read at the method's offset.
        assert_eq!(
            replies[0].method_data.method,
            b"estateupdateinfo\0".to_vec()
        );
        assert_eq!(replies[0].method_data.invoice, Uuid::from_u128(0xe1));
        assert_eq!(replies[0].agent_data.agent_id, Uuid::nil(), "6698-6701");
        assert_eq!(replies[0].agent_data.session_id, Uuid::nil(), "6698-6701");
        let methods: Vec<Vec<u8>> = replies[1..]
            .iter()
            .map(|reply| reply.method_data.method.clone())
            .collect();
        let lists: Vec<u8> = b"setaccess\0".to_vec();
        assert!(
            methods.iter().all(|method| **method == lists),
            "the four lists follow the detail packet"
        );
        for reply in &replies[1..] {
            assert_eq!(reply.agent_data.agent_id, owner.agent_id, "6518");
            assert_eq!(
                reply.agent_data.session_id, owner.session_id,
                "the circuit stamps it"
            );
            assert_eq!(reply.method_data.invoice, Uuid::from_u128(0xe1));
        }

        // A stranger's `getinfo` answers nothing at all: no packet, no alert.
        let stranger = harness.admit_other().await;
        let other = open(&harness, stranger).await;
        movement(&other, stranger, 2).await;
        wait_arrival(&other).await;
        message.agent_data.agent_id = stranger.agent_id;
        message.agent_data.session_id = stranger.session_id;
        send(&other, &message, 3).await;
        assert_eq!(
            floater_datagrams_quiet(&other).await,
            0,
            "a refused agent gets no reply at all"
        );
        harness.finish().await.unwrap();
    }

    /// The (260) delta helper: the gate's silent return, and the queue into
    /// the frame. A refused agent answers its `Applied` and queues nothing;
    /// the owner's delta queues the `setaccess` reply on the owner's feed,
    /// with the frame's default estate id (no model installed), and the
    /// mirror takes the committed list — which the gate's own later read
    /// also sees, the shared identities' proof. The frame's periodic sends
    /// share the feed, so the answer is read by variant.
    #[test]
    fn the_estate_access_delta_helper_gates_and_queues() {
        use ferroan_client::EstateAccessDeltaMessage;
        use ferroan_scene::AvatarPacket;

        let owner = Uuid::from_u128(42);
        let stranger = Uuid::from_u128(43);
        let added = Uuid::from_u128(44);
        let frame = Arc::new(
            TerrainFrame::start_region(
                None,
                Some(ferroan_scene::parcels::test_parcel_cover(owner, 0)),
            )
            .unwrap(),
        );
        let feed = frame.new_feed();
        let link = ferroan_scene::ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::new(ferroan_scene::AvatarLook {
                first_name: "Owner".to_owned(),
                last_name: "Resident".to_owned(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![4],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(owner, link).unwrap().blocking_wait().unwrap();
        // The arrival's own packets are not what this test reads.
        feed.take_avatar_packets(usize::MAX);

        let gate = estate_gate(owner);
        let delta = EstateAccessDeltaMessage {
            invoice: Uuid::from_u128(77),
            access_type: 256,
            user: added,
        };

        // The stranger's delta: the outer gate's silent return. The helper
        // answers Applied — the (260) message has no error reply in the pin —
        // and queues nothing. The frame answers requests in order, so anything
        // the stranger's request would queue lands in the same drain as the
        // owner's reply below, ahead of its packet, and the silence is read
        // from that drain.
        let answer = estate_access_delta(&frame, gate.clone(), stranger, delta.clone());
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));

        // The owner's delta: the changed list queues as the setaccess reply
        // on the owner's feed, and the mirror took the list.
        let answer = estate_access_delta(&frame, gate.clone(), owner, delta);
        assert!(matches!(
            answer,
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        ));

        // The helper queues the request and returns, so the reply lands on
        // the feed when the frame thread runs it.
        let mut lists = Vec::new();
        let mut alerts = Vec::new();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            for packet in feed.take_avatar_packets(usize::MAX) {
                match packet {
                    AvatarPacket::EstateAccessList(packet) => lists.push(*packet),
                    AvatarPacket::Alert(text) => alerts.push(text),
                    _ => {}
                }
            }
            if !lists.is_empty() || std::time::Instant::now() > deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(lists.len(), 1, "one setaccess packet");
        assert!(
            alerts.is_empty(),
            "the stranger's silence and the owner's add raise no alert"
        );
        let reply = &lists[0];
        assert_eq!(reply.agent_data.agent_id, owner, "the requester's own id");
        assert_eq!(reply.method_data.method.as_slice(), b"setaccess\0");
        assert_eq!(reply.method_data.invoice, Uuid::from_u128(77));
        assert_eq!(reply.param_list.len(), 7);
        assert_eq!(
            reply.param_list[0].parameter,
            b"0\0".to_vec(),
            "the default estate id"
        );
        assert_eq!(reply.param_list[1].parameter, b"8\0".to_vec());
        assert_eq!(reply.param_list[5].parameter, b"1\0".to_vec());
        assert_eq!(
            reply.param_list[6].parameter,
            added.as_bytes().to_vec(),
            "the raw id block"
        );
        assert!(
            frame.parcels().expect("the map").is_estate_staff(added),
            "the mirror took the committed list"
        );
        assert!(gate.managers().contains(&added), "the gate's own read");
    }

    /// The dispatch closure commits and hands off as **one ordered step** (Q617),
    /// which is what keeps the parcel map's mirror agreeing with the gate when two
    /// circuits reach it at once. Each login is served by its own task and the
    /// region spawns one per accepted agent (`serve_login` inside the per-agent
    /// `running.spawn(serve(agent, stopping))`), so this drives the real closure
    /// from two threads the way two viewers would.
    ///
    /// What it proves and what it does not. It proves the lock scope does not
    /// deadlock: the identities lock is now held across a post to the frame's
    /// request channel, and a frame thread that ever took the same lock would
    /// turn every concurrent delta into a hang rather than a failure. It proves
    /// the mirror ends holding both committed ids, which is the convergence the
    /// lost update broke. It is **not** a race reproduction — the window between
    /// a commit and a hand-off is a few instructions wide, so a build taking them
    /// as two steps would pass this almost every run. The ordering itself is
    /// proved deterministically by `StaffGate`'s
    /// `estate_access_delta_posted_holds_the_commit_across_the_post`, which stops
    /// inside the callback with the lock still held and asserts a second task
    /// cannot commit until it is released.
    #[test]
    fn the_estate_access_delta_helper_orders_two_concurrent_circuits() {
        use ferroan_client::EstateAccessDeltaMessage;
        use std::sync::mpsc;

        let owner = Uuid::from_u128(42);
        let first = Uuid::from_u128(44);
        let second = Uuid::from_u128(45);
        let frame = Arc::new(
            TerrainFrame::start_region(
                None,
                Some(ferroan_scene::parcels::test_parcel_cover(owner, 0)),
            )
            .unwrap(),
        );
        let gate = estate_gate(owner);
        assert!(
            gate.managers().is_empty(),
            "the helper's own list starts empty"
        );

        let (done_tx, done_rx) = mpsc::channel::<&'static str>();
        for (who, user) in [("A", first), ("B", second)] {
            let frame = Arc::clone(&frame);
            let gate = gate.clone();
            let done_tx = done_tx.clone();
            std::thread::spawn(move || {
                let delta = EstateAccessDeltaMessage {
                    invoice: Uuid::from_u128(77),
                    access_type: 256,
                    user,
                };
                let answer = estate_access_delta(&frame, gate, owner, delta);
                assert!(
                    matches!(answer, SceneAnswer::Ready(Ok(SceneReply::Applied))),
                    "the (260) message has no error reply in the pin"
                );
                done_tx.send(who).expect("the done channel is live");
            });
        }
        drop(done_tx);

        // Two posts to an unbounded channel. A hang past this bound is the
        // deadlock the lock scope must not have, and it is reported as one
        // rather than left to stop the suite.
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let mut seen = Vec::new();
        while seen.len() < 2 {
            match done_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(who) => seen.push(who),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "only {seen:?} of the two circuits finished: the commit and \
                         the hand-off of it are deadlocked on the identities lock"
                    );
                }
                Err(other) => panic!("the done channel failed: {other:?}"),
            }
        }
        seen.sort();
        assert_eq!(seen, vec!["A", "B"], "both circuits answered");

        // The frame thread installs the mirror from the queue, in queue order.
        let parcels = frame.parcels().expect("the map");
        let settled = std::time::Instant::now() + Duration::from_secs(10);
        while !(parcels.is_estate_staff(first) && parcels.is_estate_staff(second)) {
            assert!(
                std::time::Instant::now() < settled,
                "the mirror took {} but not both",
                if parcels.is_estate_staff(first) {
                    "the first"
                } else {
                    "neither"
                }
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        // Both ids and nothing else, and deliberately not in this order: which of
        // the two threads wins the identities lock first decides the order the
        // commits land in, so an exact comparison here reports a race the
        // documentation above says this test is not. The rate is the host's
        // load, not the test's: two batteries of 200 runs each reddened the
        // exact-order form 3 times in one and 21 in the other, the second at
        // loadavg 50-66, and this form 0 of 200 in both.
        // What the length carries is the lost update this row fixed — two
        // circuits that both read the empty list leave one id behind, not two —
        // and the two `contains` carry which ids.
        let committed = gate.managers();
        assert_eq!(
            committed.len(),
            2,
            "the gate's own list carries exactly the two commits"
        );
        for (who, user) in [("A", first), ("B", second)] {
            assert!(committed.contains(&user), "the gate carries {who}'s commit");
        }
        assert!(
            parcels.is_estate_staff(first) && parcels.is_estate_staff(second),
            "the mirror agrees with the gate"
        );
    }

    /// The next `setaccess` 260 datagram whose block count is `blocks`,
    /// reading past the circuit's other packets: a reliable packet this
    /// socket never acknowledges is retransmitted, so the first 260 on the
    /// socket is not necessarily the reply the request just earned, and the
    /// two replies this test reads differ in their block count.
    async fn setaccess_reply_with_blocks(
        socket: &tokio::net::UdpSocket,
        blocks: usize,
    ) -> ferroan_protocol::msgs::EstateOwnerMessage {
        use ferroan_protocol::msgs::EstateOwnerMessage;
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id != EstateOwnerMessage::ID {
                    continue;
                }
                let message = packet.decode::<EstateOwnerMessage>().unwrap();
                if message.method_data.method.as_slice() == b"setaccess\0"
                    && message.param_list.len() == blocks
                {
                    return message;
                }
            }
        })
        .await
        .expect("the setaccess reply arrives")
    }

    /// The (260) delta's production routing: an `estateaccessdelta` packet on
    /// an admitted circuit reaches the frame through the login-scene closure
    /// `dispatch_circuits` installs, and the `setaccess` reply comes back on
    /// the viewer's own socket — the wire the pin's viewer reads. The helper
    /// test above calls `estate_access_delta` directly, and the client's
    /// `estate_owner_message_estate_access_delta_posts_converted_values` posts
    /// the converted call into a recording scene, so neither covers the arm
    /// that joins them: deleting that arm would leave both green while
    /// production fell through to `scene_call`'s refusal and replied nothing.
    ///
    /// The remove's reply also proves the shared identities end to end: the
    /// gate clone the closure holds sees the manager the add committed, so
    /// the remove finds it and the list comes back empty. The harness's
    /// admitted agent is the configuration's estate owner, and the stranger
    /// on the same closure gets the outer gate's silence.
    #[tokio::test]
    async fn a_260_estateaccessdelta_packet_replies_through_the_dispatch_closure() {
        use ferroan_protocol::msgs::{EstateOwnerMessage, estate_owner_message::ParamList};

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(frame),
            false,
        )
        .await;
        let owner = harness.admit(false, false).await;
        let socket = open(&harness, owner).await;
        movement(&socket, owner, 2).await;
        wait_arrival(&socket).await;

        // The owner adds a manager: bit 256, the user the fixture's owner
        // will remove again below.
        let added = "00000000-0000-4000-8000-000000000064";
        let mut message = EstateOwnerMessage::default();
        message.method_data.method = b"estateaccessdelta".to_vec();
        message.method_data.invoice = Uuid::from_u128(77);
        for parameter in ["ignored", "256", added] {
            message.param_list.push(ParamList {
                parameter: parameter.as_bytes().to_vec(),
            });
        }
        message.agent_data.agent_id = owner.agent_id;
        message.agent_data.session_id = owner.session_id;
        send(&socket, &message, 3).await;

        let reply = setaccess_reply_with_blocks(&socket, 7).await;
        assert_eq!(reply.method_data.invoice, Uuid::from_u128(77));
        assert_eq!(
            reply.agent_data.session_id, owner.session_id,
            "the circuit stamps the reply"
        );
        assert_eq!(
            reply.param_list[0].parameter,
            b"0\0".to_vec(),
            "the default estate id"
        );
        assert_eq!(reply.param_list[1].parameter, b"8\0".to_vec());
        assert_eq!(reply.param_list[5].parameter, b"1\0".to_vec());
        assert_eq!(
            reply.param_list[6].parameter,
            Uuid::parse_str(added).unwrap().as_bytes().to_vec()
        );

        // The remove: the closure's gate clone holds the committed manager,
        // so the list comes back empty and the packet carries no ids.
        message.param_list[1].parameter = b"512".to_vec();
        send(&socket, &message, 4).await;
        let reply = setaccess_reply_with_blocks(&socket, 6).await;
        assert_eq!(reply.method_data.invoice, Uuid::from_u128(77));
        assert_eq!(reply.param_list[5].parameter, b"0\0".to_vec());

        // The stranger on the same closure: the outer gate's silence, in the
        // window the write's test above uses for its refused agent.
        let stranger = harness.admit_other().await;
        let other = open(&harness, stranger).await;
        movement(&other, stranger, 2).await;
        wait_arrival(&other).await;
        message.agent_data.agent_id = stranger.agent_id;
        message.agent_data.session_id = stranger.session_id;
        message.param_list[1].parameter = b"256".to_vec();
        send(&other, &message, 3).await;
        let quiet = tokio::time::timeout(Duration::from_secs(3), async {
            let mut bytes = [0; 4096];
            loop {
                let len = other.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == EstateOwnerMessage::ID {
                    return packet.decode::<EstateOwnerMessage>().unwrap();
                }
            }
        })
        .await;
        assert!(quiet.is_err(), "a refused agent gets no setaccess");
        harness.finish().await.unwrap();
    }

    /// The circuit's login callback keeps the frame, and therefore a backup
    /// sender, for the whole call. Deregistration has already failed. The
    /// writer still stores the edited linkset and then exits.
    #[tokio::test]
    async fn shutdown_saves_when_deregister_fails_while_the_circuit_holds_the_frame() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-shutdown");
        let path = dir.path().join("store.db");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/persist/seeded.db");
        std::fs::copy(fixture, &path).unwrap();
        let connection = format!("Data Source={};Version=3", path.display());
        let region = Uuid::parse_str("00000000-0000-0000-0000-000000000074").unwrap();
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let groups = ferroan_scene::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        let frame = Arc::new(TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap());
        let inbox = frame.take_backup_inbox().expect("backup inbox");
        let mut backup = Some(LiveBackup {
            tx: frame.backup_sender(),
            task: ferroan_region::objects::spawn_backup_writer(
                inbox,
                ferroan_region::config::ObjectStore {
                    connection: connection.clone(),
                    kind: ferroan_scene::ObjectStoreKind::Sqlite,
                },
                region,
                ferroan_scene::DefaultParcel {
                    id: Uuid::nil(),
                    owner: Uuid::nil(),
                    claim_date: 0,
                    local_id: 1,
                },
            ),
        });
        install_backup(&frame, ferroan_scene::BackupPolicy::default())
            .await
            .unwrap();
        let owner = frame.stored_groups()[0].parts[0].owner_id;
        let root_id = frame.stored_groups()[0].parts[0].local_id;
        let link = ferroan_scene::ViewerLink {
            feed: frame.new_feed(),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::new(ferroan_scene::AvatarLook {
                first_name: "Owner".to_owned(),
                last_name: "Resident".to_owned(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![4],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(owner, link).unwrap().wait().await.unwrap();
        // Attach registers the viewer. Edit still needs a seated presence;
        // a missing presence denies the name change.
        frame
            .post_login(
                owner,
                ferroan_scene::Presence {
                    position: [128.0, 128.0, 25.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0, 0.0, 0.0],
                    control_flags: 0,
                    draw_distance: 255.0,
                },
                Uuid::nil(),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let start = frame.frames().unwrap().wait().await.unwrap();
        frame
            .object_name(owner, vec![(root_id, "edited root".to_owned())])
            .unwrap();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            let now = frame.frames().unwrap().wait().await.unwrap();
            if now >= start.saturating_add(2) {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "frame did not tick");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let circuit = CircuitServer::bind().await.unwrap();
        let scene_frame = Arc::clone(&frame);
        circuit.set_login_scene(Arc::new(move |agent, call| {
            scene_call(&scene_frame, agent, call)
        }));
        let server = Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=\"Data Source=127.0.0.1;Version=3\"\n",
        )
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        let (agents, _accepted) = mpsc::channel(4);
        let caps = CapsRegistry::new("http://127.0.0.1:9").unwrap();
        let mut simulation = SimulationState::new(&config, caps, agents);
        simulation.bind_circuit(circuit.clone());
        simulation.keep_scene(Arc::clone(&frame));
        let saved = tokio::time::timeout(
            Duration::from_secs(15),
            finish_object_backup(Some(Arc::clone(&frame)), &mut backup, &mut simulation),
        )
        .await
        .expect("shutdown backup timed out while the circuit held the frame");
        assert!(saved.is_ok(), "{saved:?}");
        let shutdown = finish_region(
            Ok(()),
            Err(GridError::Rejected {
                message: "grid down".to_owned(),
            }),
            saved,
        );
        match shutdown {
            Err(RunError::Grid(GridError::Rejected { message })) => {
                assert!(message.contains("grid down"), "{message}");
            }
            other => panic!("expected the deregister error, got {other:?}"),
        }
        drop(circuit);
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let stored = ferroan_scene::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].parts.len(), 2);
        assert!(
            stored[0]
                .parts
                .iter()
                .any(|part| part.name == "edited root")
        );
        // Each part copy reads the clock. Two real readings can share a low
        // 32 bits, so this reopen does not require the CRCs to differ.
        for part in &stored[0].parts {
            assert!(part.pseudo_crc.is_some());
            assert_ne!(part.pseudo_crc, Some(7401));
            assert_ne!(part.pseudo_crc, Some(7402));
        }
    }

    #[tokio::test]
    async fn mysql_storage_provider_startup_does_not_open_sqlite() {
        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\nStorageProvider=OpenSim.Data.MySQL.dll\n\
             ConnectionString=\"Data Source=127.0.0.1;Port=1;Database=ferroan;User ID=ferroan;Password=unused\"\n",
        )
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let mut config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert_eq!(
            config.object_store.as_ref().map(|store| store.kind),
            Some(ferroan_scene::ObjectStoreKind::Mysql)
        );
        let settings = load_stored_settings(&mut config).await.unwrap_err();
        let settings = settings.to_string();
        assert!(
            settings.contains("could not connect to mysql"),
            "{settings}"
        );
        // Terrain is read from the MySQL store, which is not running: startup
        // stops on the MySQL connect, not on a SQLite file named by the string.
        match load_terrain(&config).await {
            Err(RunError::Terrain(text)) => {
                assert!(
                    text.starts_with("terrain store: could not connect to mysql"),
                    "{text}"
                );
            }
            Err(other) => panic!("unexpected error: {other}"),
            Ok(_) => panic!("an unreachable MySQL store loaded terrain"),
        }

        let bare = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\n\
             ConnectionString=Data Source=127.0.0.1;Database=ferroan;User ID=ferroan;Password=unused\n",
        )
        .unwrap();
        let bare_config = RegionConfig::from_configs(&bare, &regions).unwrap();
        assert!(bare_config.object_store.is_none());
        let bare_terrain = load_terrain(&bare_config).await.unwrap().unwrap();
        assert!(!bare_terrain.has_map());
        assert_eq!(bare_terrain.parcels().unwrap().parcels().len(), 1);
    }

    /// The Q544 install test's script: the name and the two URIs, said in
    /// one fixed order under a ceiling that lets the gated calls through.
    const WIRING_SCRIPT: &str = concat!(
        "default\n{\n    state_entry()\n    {\n",
        "        llSay(0, \"name=[\" + osGetGridName() + \"]\");\n",
        "        llSay(0, \"home=[\" + osGetGridHomeURI() + \"]\");\n",
        "        llSay(0, \"gatekeeper=[\" + osGetGridGatekeeperURI() + \"]\");\n",
        "    }\n}\n",
    );

    /// Q544: the region installs the resolved grid identity at load — the
    /// production half of `Scene.cs` 948. The frame's own open-time
    /// resolution runs with an empty default URI, so without this install a
    /// running region answers both URI getters the empty string; only this
    /// wiring carries the region's config tree and the server URI the
    /// region builds to the frame. The test drives the getters from a real
    /// script through `start_region_script`, the region start's own entry,
    /// and pins the name the region's config holds and the two URIs the
    /// server URI's normalization makes.
    #[tokio::test]
    async fn the_region_installs_the_grid_identity_at_load() {
        // Seed a SQLite store the way the region's backup writer saves one:
        // a single part holding a single LSL item, so `load_terrain` loads
        // the group and the frame holds the item the script start re-reads.
        // The row is exactly what the scene replay's `grid_part` builds —
        // the item id, the inventory type and the running flag — and the
        // start drives the same three ids the replay drives.
        let dir = ferroan_testkit::TempDir::new("ferroan-region-grid-wiring");
        let path = dir.path().join("store.db");
        let connection = format!("Data Source={};Version=3", path.display());
        let region_id = Uuid::parse_str("54400054-4400-4000-8000-000000000544").unwrap();
        let part_id = Uuid::from_u128(0x5440_0001);
        let item_id = Uuid::from_u128(0x5440_0011);
        let asset_id = Uuid::parse_str("00000000-0000-0000-0000-000005440007").unwrap();
        {
            // The schema-store fixture, copied the way the environment tests
            // copy it: the migrations and object tables exist, so `Pool::open`
            // passes its schema check and `save_groups` writes into a ready
            // store. The fixture's own rows belong to other region ids, and
            // the load below filters on this test's.
            std::fs::copy(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/regionstore/settings.db"),
                &path,
            )
            .unwrap();
            let pool =
                ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                    .await
                    .unwrap();
            let mut part = ferroan_scene::blank_part();
            part.uuid = part_id;
            let mut row = ferroan_scene::blank_item(1);
            row.item_id = item_id;
            row.inv_type = ferroan_scene::INV_TYPE_LSL;
            row.running = true;
            part.items.push(row);
            ferroan_scene::save_groups(
                &pool,
                region_id,
                &[ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }],
            )
            .await
            .unwrap();
            pool.close().await;
        }
        // The connection string carries `;`, which the ini reader ends a
        // value at outside a quote, so the value is quoted the way the
        // store-bearing inis above quote theirs.
        let server = Config::parse(&format!(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\nConnectionString=\"{connection}\"\n\
             [OSSL]\nOSFunctionThreatLevel = Moderate\n\
             [GridInfo]\nGridName = Region Installed Grid\n"
        ))
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=54400054-4400-4000-8000-000000000544\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        // The store resolution the ini above must produce: a SQLite
        // connection with no provider is the object store (`config.rs`'s
        // `provider_kind`), which is what carries the seeded group into the
        // frame.
        assert!(config.object_store.is_some());
        // The server URI the region builds from its own `ExternalHostName`
        // and listener port (`config.rs` 550), trailing slash and all — the
        // slash the `OSHHTPHost` normalization cuts.
        assert_eq!(config.server_uri, "http://127.0.0.1:9100/");
        let frame = load_terrain(&config).await.unwrap().unwrap();
        let item = ferroan_scene::RegionScriptItem {
            item_id,
            part_id,
            asset_id,
        };
        // The std channel the frame's own request plumbing carries: the
        // sink runs on the script thread and the test drains it after the
        // start's reply, with a timeout that shrinks once the first note
        // lands.
        let (tx, rx) = std::sync::mpsc::channel();
        let sink: ferroan_scene::RegionSink = Box::new(move |note| {
            let _ = tx.send(note);
        });
        let outcome = frame
            .start_region_script(
                item,
                WIRING_SCRIPT.as_bytes(),
                true,
                sink,
                ferroan_scene::EngineLayout::new("InWorldz.Phlox"),
            )
            .expect("the frame is running")
            .wait()
            .await
            .expect("the frame answered");
        assert!(
            matches!(outcome, ferroan_scene::RegionScriptOutcome::Started { .. }),
            "the wiring script did not start: {outcome:?}"
        );
        let mut says = Vec::new();
        let mut wait = Duration::from_secs(60);
        while let Ok(note) = rx.recv_timeout(wait) {
            if let ferroan_scene::RegionNote::Says(driven) = note {
                says.extend(driven);
            }
            wait = Duration::from_millis(250);
        }
        let lines: Vec<(i32, String)> = says
            .iter()
            .map(|say| {
                (
                    say.channel,
                    String::from_utf8_lossy(&say.message).into_owned(),
                )
            })
            .collect();
        assert_eq!(
            lines,
            vec![
                (0, "name=[Region Installed Grid]".to_owned()),
                (0, "home=[http://127.0.0.1:9100]".to_owned()),
                (0, "gatekeeper=[http://127.0.0.1:9100]".to_owned()),
            ],
            "the region did not install the resolved grid identity"
        );
    }

    /// Q625: the instant-message region id is the region's own even when no
    /// stored settings row exists. Every Pin10 store sets `RegionUUID =
    /// regionUUID` on the default it returns for a missing row
    /// (`SQLiteSimulationData.cs` 489-497, `MySQLSimulationData.cs` 864-865,
    /// `NullSimulationData.cs` 105-109), and `Scene.cs` 895 loads it with
    /// `RegionInfo.RegionID`, so the pin's `GridInstantMessage` always carries
    /// the region's uuid; the nil the startup used to send diverged on a fresh
    /// region whose store has no `regionsettings` row yet. The scene side —
    /// whatever `set_im_region` installs is what the outgoing message carries —
    /// is `an_inventory_offer_travels_from_the_queue_to_the_viewer` in
    /// `crates/ferroan-scene/src/frame.rs`; this is the region's choice, and
    /// `install_region_values` passes it through [`im_region_id_of`].
    #[test]
    fn the_instant_message_region_id_is_the_regions_own_without_a_row() {
        let region = Uuid::parse_str("00000000-0000-0000-0000-000000000625").unwrap();
        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n",
        )
        .unwrap();
        let regions = ferroan_config::Config::parse(&format!(
            "[Ferroan Test]\nRegionUUID={region}\nLocation=1000,1001\n\
             InternalAddress=127.0.0.1\nInternalPort=9100\nExternalHostName=127.0.0.1\n"
        ))
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert_eq!(
            im_region_id_of(None, &config),
            region,
            "no stored row: the config's own id, not the nil the startup used to send"
        );
    }

    /// The other half of the same value, and the half nothing covered: the call
    /// site. The test above pins what [`im_region_id_of`] answers, and
    /// `an_inventory_offer_travels_from_the_queue_to_the_viewer` in
    /// `crates/ferroan-scene/src/frame.rs` pins that whatever
    /// [`TerrainFrame::set_im_region`]
    /// installs is what an outgoing message carries. What is left is the argument
    /// `install_region_values` passes, and a test of the helper cannot see it.
    /// Measured, not argued: reverting the call to
    /// `settings.map(|row| row.region_id).unwrap_or_default()` — the nil a fresh
    /// region's store has no row for, which `1a0a24164` fixed — builds clean and
    /// leaves all 605 tests of this crate passing over 11 result sections, and
    /// `install_region_values` is private to this binary, so no other crate can
    /// reach it either.
    ///
    /// So this reads the source, the way `serve_installs_the_region_reprioritization`
    /// below reads it for the reason its own comment gives. There is no cheaper
    /// behavioural route from here: the frame holds the installed id in a field the
    /// frame thread alone reads and exposes no accessor for, and the scene observes
    /// it only by putting it in an outgoing message, which this crate's socket
    /// harness has no decoder for.
    #[test]
    fn install_region_values_passes_the_regions_own_id_to_the_frame() {
        let source = include_str!("main.rs");
        let body = source
            .split_once("async fn install_region_values(")
            .expect("install_region_values")
            .1
            .split_once("\nasync fn ")
            .expect("the install ends at the next function");
        let call = body
            .0
            .find("frame.set_im_region(")
            .map(|start| &body.0[start..])
            .expect("the install sets the instant-message region id");
        assert!(
            call.starts_with("frame.set_im_region(im_region_id_of(settings, config))"),
            "the install must pass the region's own id with or without a stored row; \
             what it passes is `{}`",
            call.lines().next().unwrap_or("")
        );
    }

    /// `serve` installs the region interval and distance on the frame. The
    /// frame's built-in values match the shipped file, so a test of those
    /// defaults still passes when the call is deleted. A non-default pair
    /// is what the call stores.
    #[tokio::test]
    async fn serve_installs_the_region_reprioritization() {
        let source = include_str!("main.rs");
        let body = source
            .split_once("async fn serve(")
            .expect("serve")
            .1
            .split_once("async fn notify_startup(")
            .expect("notify_startup")
            .0;
        let call = body
            .find("frame.set_reprioritize(")
            .map(|start| &body[start..])
            .expect("serve installs reprioritization");
        assert!(
            call.contains("config.reprioritization_interval_ms"),
            "serve must pass the region interval"
        );
        assert!(
            call.contains("config.root_reprioritization_distance"),
            "serve must pass the region distance"
        );

        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [InterestManagement]\nReprioritizationInterval=7500\n\
             RootReprioritizationDistance=48\n\
             [DatabaseService]\n\
             ConnectionString=Data Source=127.0.0.1;Database=ferroan;User ID=ferroan;Password=unused\n",
        )
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert!(config.object_store.is_none());
        assert_eq!(config.reprioritization_interval_ms, 7500.0);
        assert_eq!(config.root_reprioritization_distance, 48.0);
        let frame = load_terrain(&config).await.unwrap().unwrap();
        assert_eq!(frame.reprioritize_settings(), (2000.0, 32.0));
        frame.set_reprioritize(
            config.reprioritization_interval_ms,
            config.root_reprioritization_distance,
        );
        assert_eq!(frame.reprioritize_settings(), (7500.0, 48.0));
    }

    /// `serve` installs the stored terrain row on the frame and the region's own
    /// handshake builder beside it, before the write worker can take a job
    /// (Q621). The harness never runs that part of `serve`, and neither half of
    /// the install is new machinery: `TerrainSettings::from_stored` over a real
    /// store row is what
    /// `region_info_write::tests::a_terrain_packet_moves_the_row_and_resends_the_handshake`
    /// installs, and `terrain_handshake_for` is what this file's own packet tests
    /// drive. What no test could see is that `serve` performs them, on the row it
    /// loaded, in front of the worker. A frame that misses the install starts on
    /// [`ferroan_scene::TerrainSettings::default`], so the first terrain write
    /// would store those defaults over the row's other corners, and the resend
    /// would answer zero with the log line saying a builder was never installed.
    ///
    /// The arrangement is `serve_installs_the_region_reprioritization`'s, for the
    /// same reason: `serve`'s body is the subject, so the call is asserted in it.
    /// A test that repeated the two expressions would pass with the body deleted,
    /// which is the mutation this one exists to refuse. The installs are pinned
    /// as awaited as well: both frame methods hand back the frame's `Pending`,
    /// and a dropped `wait` is the fire-and-forget refactor the two slice
    /// assertions below refuse.
    #[test]
    fn serve_installs_the_terrain_row_and_the_handshake_builder() {
        let source = include_str!("main.rs");
        let body = source
            .split_once("async fn serve(")
            .expect("serve")
            .1
            .split_once("async fn notify_startup(")
            .expect("notify_startup")
            .0;
        let row = body
            .find("let stored_terrain = region_settings")
            .expect("serve maps the row it loaded");
        // The whole call, not the method name: `serve` could keep both methods
        // and still install something else, and the row is the point of the
        // install. A default in place of `stored_terrain` is the mutation this
        // refuses.
        let terrain = body
            .find("frame.set_terrain_settings(stored_terrain)")
            .expect("serve installs the terrain settings");
        let builder = body
            .find("frame.set_handshake_builder(Arc::new(move |agent, terrain| {")
            .expect("serve installs the handshake builder");
        let worker = body
            .find("spawn_write_worker(")
            .expect("serve spawns the write worker");
        assert!(
            row < terrain && terrain < builder && builder < worker,
            "the row, the install, the builder and the worker must appear in that order \
             in serve, the worker being the first thing that can take a job: row at {row}, \
             terrain at {terrain}, builder at {builder}, worker at {worker}"
        );

        let install = &body[row..builder];
        assert!(
            install.contains(".map(ferroan_scene::TerrainSettings::from_stored)"),
            "the install must map the row `serve` loaded rather than build a fresh one; \
             what it reads is `{}`",
            install.lines().next().unwrap_or("")
        );
        assert!(
            install.contains(".unwrap_or_default();"),
            "a region with no stored row must start from the fresh `RegionSettings` the \
             pin's initialisers give, which is `TerrainSettings::default`"
        );
        assert!(
            install.contains("let handshake_config = config.handshake.clone();")
                && install.contains("let handshake_caps = caps.clone();"),
            "the builder must be made from the region's own config and caps registry, the \
             same two the login send reads, so the resend and the login agree on every \
             field they share"
        );
        assert!(
            body.contains(
                "terrain_handshake_for(&handshake_config, &handshake_caps, agent, terrain)"
            ),
            "the installed builder must be the region's own `terrain_handshake_for` and \
             not a stand-in: the resent packet's fields are its and no other's"
        );

        // Both installs are awaited, not fire-and-forget: the frame methods
        // hand back the frame's `Pending`, and a dropped wait leaves the
        // request queued behind the worker's first job. The same slice idiom
        // as the install check above: the wait must sit between the fragments
        // it orders.
        assert!(
            body[terrain..builder].contains("pending.wait().await"),
            "the terrain install must be awaited before the builder goes in: a dropped \
             `pending.wait()` leaves `SetTerrainSettings` racing the worker's first job"
        );
        assert!(
            body[builder..worker].contains("pending.wait().await"),
            "the builder install must be awaited before the worker is spawned: a dropped \
             `pending.wait()` leaves `SetHandshakeBuilder` racing the worker's first job"
        );
    }

    /// The dwell oracle's own recording of the fixture region's handle — the
    /// top-level `handle` field of `fixtures/dwell/observations.json`, what
    /// the pin's `RegionInfo` carried for `Location=256,256`
    /// (`Util.UIntsToLong`, `RegionInfo.cs` 427-429). The round-10
    /// self-review's ask: the two config assertions below read this recording
    /// instead of a literal recomputed from the formula under test, so a
    /// `handle()` that disagrees with the pin's output reddens both.
    fn fixture_recorded_handle() -> u64 {
        let text = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/dwell/observations.json"),
        )
        .expect("the dwell fixture reads");
        let fixture: serde_json::Value =
            serde_json::from_str(&text).expect("the dwell fixture parses");
        fixture["handle"].as_u64().expect("the fixture's handle")
    }

    /// `load_terrain` installs the resolved `[Dwell]` flag and the region's
    /// own handle on the frame before the first login (Q654) — `serve` calls
    /// it before anything listens: the pin's `DefaultDwellModule.Initialise`
    /// (`DwellModule.cs` 52-63) reads the section before the first client,
    /// and `LandObject` packs `FakeID` with the scene's own handle
    /// (`RegionInfo.cs` 427-429, `LandObject.cs` 1292). The other dwell
    /// tests install their own flag and handle, and the frame's defaults
    /// (off, 0) are what a deleted or re-argumented call leaves behind with
    /// no read-back getter to show it — so the load body's source is what
    /// pins the wiring, in the form `serve_installs_the_region_reprioritization`
    /// uses for the interval pair and stricter: the two calls are matched
    /// whole, argument included. The parse beside them shows the two fields
    /// carry the shipped section's verdict and the fixture's handle, the pair
    /// the e2e test's literals stand for. The behavioural complement below
    /// drives the same load over the wire and reddens when the load's install
    /// outcome is wrong — the flag off is the pin's silence, a wrong handle
    /// packs a different fake id — while this match is what pins each call's
    /// own text, the handle install being an idempotent pair with the sound
    /// line's.
    #[test]
    fn load_terrain_installs_the_dwell_flag_and_handle() {
        let source = include_str!("main.rs");
        let body = source
            .split_once("async fn load_terrain(")
            .expect("load_terrain")
            .1
            .split_once("fn log_world_map(")
            .expect("log_world_map")
            .0;
        assert!(
            body.contains("frame\n        .set_dwell_module(config.dwell_module)"),
            "the terrain load must install the resolved [Dwell] flag, argument whole"
        );
        assert!(
            body.contains("frame\n        .set_region_handle(config.handle())"),
            "the terrain load must install the region's own handle, argument whole"
        );
        // One install of the handle in this function. The sound line at its
        // end writes the same frame field through `Request::Sound`, so a
        // second `set_region_handle` here would be a duplicate the match
        // above cannot tell apart from the first, and the record's "idempotent
        // pair" would be describing two calls of one kind.
        assert_eq!(
            body.matches("set_region_handle(").count(),
            1,
            "load_terrain installs the region handle once"
        );
        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [Dwell]\nDwellModule = DefaultDwellModule\n\
             [DatabaseService]\n\
             ConnectionString=Data Source=127.0.0.1;Database=ferroan;User ID=ferroan;Password=unused\n",
        )
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\n\
             Location=256,256\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert!(
            config.dwell_module,
            "the shipped section turns the module on"
        );
        assert_eq!(
            config.handle(),
            fixture_recorded_handle(),
            "world location 256, 256 packs the fixture's recorded handle"
        );
    }

    /// The round-4 self-review's ask: the source-text match above cannot see a
    /// call that stays in the text but stops taking effect — moved behind an
    /// early return, dead-coded — and every other dwell test installs its own
    /// flag and handle by hand, so only this test drives the production load.
    /// It runs the real `load_terrain` over the real config parse — the
    /// shipped section's verdict and the fixture's handle, the pair the
    /// literals below stand for — and then the e2e test's socket flow against
    /// the frame the load returned, so the load's install outcome is pinned on
    /// the wire. What reddens what is measured, not assumed — the battery at
    /// this tip, both halves re-run when the first-pass review asked for it:
    /// the flag call is the module's only writer, so re-argumenting it to
    /// false is the pin's silence, the driven test's 30 s wait for the reply
    /// and its red beside the source match's (`load-dwell` reddens both). The
    /// handle install is an idempotent pair: the second writer is this
    /// function's own sound line, `set_sound(config.sound_max_distance,
    /// config.handle())`, the last install `load_terrain` makes, and its
    /// `Request::Sound` arm writes the same frame field after the dwell call
    /// (Q610; `docs/found/Q654.md` names the arm's lines at the tip the
    /// battery ran at). So re-argumenting only the dwell call leaves the
    /// outcome correct — the driven test stays green and the source match
    /// reddens alone (`load-handle`) — while re-argumenting the sound line's
    /// reddens the driven test at the pin's parcel id and Q610's own driven
    /// test, so neither call is decoration. That is the pair dividing the
    /// work — the text match pins each call's own line, and the driven test
    /// reddens when no writer leaves the frame with the right handle: the
    /// handle packs the fake id's first eight bytes little-endian
    /// (`land_id.rs` 65-82), so the frame's default 0 packs a different id
    /// than the pin-recorded literal below. Q610's
    /// `load_terrain_installs_the_sounds_distance_and_the_region_handle`
    /// established the driven form in this file. The finding's "left
    /// unawaited" variant is inert at the API — both setters queue their
    /// `Request` at call time (`frame.rs` 4033-4048) and the `Pending` is
    /// only the frame's confirmation — so dropping it changes nothing the
    /// wire can see.
    ///
    /// The parcel is the generated whole-region default (`fill_unclaimed`
    /// over the empty map: local id 1, every cell marked, dwell 0.0), not the
    /// fixture's stored one: no production fixture store carries a full cover
    /// at dwell 90 (`fixtures/persist/seeded.db`'s single land row is the
    /// default at 0, and `DefaultParcel` has no dwell field to write), so the
    /// reply's dwell is the default's 0.0 and the pin-recorded full-cover
    /// parcel id — the same literal the e2e asserts off `observations.json` —
    /// is what the installed handle must pack.
    #[tokio::test]
    async fn load_terrain_installs_the_dwell_flag_and_handle_over_the_wire() {
        use ferroan_protocol::Msg;
        use ferroan_protocol::msgs::ParcelDwellReply;
        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [Dwell]\nDwellModule = DefaultDwellModule\n\
             [Estates]\nDefaultEstateOwnerUUID=00000000-0000-0000-0000-000000000007\n",
        )
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\n\
             Location=256,256\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert!(
            config.object_store.is_none(),
            "the driven load takes the storeless path: no DatabaseService section"
        );
        assert!(
            config.dwell_module,
            "the shipped section turns the module on"
        );
        assert_eq!(
            config.handle(),
            fixture_recorded_handle(),
            "the config's handle is the oracle's recording for 256, 256"
        );

        // The production load itself — not a hand-built frame.
        let frame = load_terrain(&config)
            .await
            .unwrap()
            .expect("load_terrain builds a frame");

        let mut harness = Harness::with_god_account(Some(frame)).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        wait_packet(&socket, RegionHandshake::ID).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;

        let mut request = ferroan_protocol::msgs::ParcelDwellRequest::default();
        request.agent_data.agent_id = expect.agent_id;
        request.agent_data.session_id = expect.session_id;
        request.data.local_id = 1;
        send(&socket, &request, 3).await;

        // The arrival's own packets may still be in flight; collect until the
        // reply shows up.
        let reply = tokio::time::timeout(Duration::from_secs(30), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == ParcelDwellReply::ID {
                    return packet.decode::<ParcelDwellReply>().unwrap();
                }
            }
        })
        .await
        .expect("the dwell reply arrives");
        assert_eq!(reply.agent_data.agent_id, expect.agent_id);
        assert_eq!(reply.data.local_id, 1);
        assert_eq!(
            reply.data.dwell, 0.0,
            "the generated default parcel's dwell rides the reply as the pin's F32"
        );
        assert_eq!(
            reply.data.parcel_id.to_string(),
            "00000100-0000-0100-fc00-0000fc000000",
            "the pin's dwell-sent parcel id: the full cover's last cell with the handle load_terrain installed"
        );
        harness.finish().await.unwrap();
    }

    /// The startup path opens the experience connector before the terrain
    /// (Q641's review): a grid region whose remote connector cannot name its
    /// service does not start, and the error is the config error, not the
    /// terrain's. The unreachable MySQL store behind the gate is what makes
    /// the wiring's absence fail fast: delete the `resolve_experience` call
    /// and startup stops on the terrain instead, which this test reddens on.
    /// This is the only test that calls `serve`: it installs the
    /// process-wide tracing subscriber once (`ferroan_log::install`'s
    /// `try_init`), and a second caller would answer `AlreadyInstalled`
    /// before reaching the gate.
    #[tokio::test]
    async fn serve_stops_on_a_remote_connector_that_cannot_name_its_service() {
        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [Modules]\nExperienceServices = RemoteExperienceServicesConnector\n\
             [DatabaseService]\nStorageProvider=OpenSim.Data.MySQL.dll\n\
             ConnectionString=\"Data Source=127.0.0.1;Port=1;Database=ferroan;User ID=ferroan;Password=unused\"\n",
        )
        .unwrap();
        // The same continuations as `experience.rs`'s `startup_config`, and the
        // same hazard: a `\` eats the newline and the next line's indentation,
        // so a `\n` missing before one glues `[GridService]` onto
        // `bind_ip_address` and the gate below would fail for the wrong reason —
        // a missing URI rather than a missing section. Both are asserted before
        // `serve` runs, so the test cannot pass on a glued ini.
        assert_eq!(
            server.get("Network", "bind_ip_address"),
            Some("127.0.0.2"),
            "the ini's continuation glued the next section onto bind_ip_address"
        );
        assert_eq!(
            server.get("GridService", "GridServerURI"),
            Some("http://127.0.0.1:8003"),
            "the ini's continuation did not open the GridService section"
        );
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        match serve(config).await {
            Err(RunError::Config(error)) => {
                let text = error.to_string();
                assert!(
                    text.contains("[ExperienceService] ExperienceServerURI"),
                    "startup stopped on the wrong config error: {text}"
                );
            }
            Err(other) => panic!("startup stopped somewhere else: {other}"),
            Ok(()) => panic!("a remote connector with no section started the region"),
        }
    }

    /// The shared mount driven the way `serve` drives it (Q688's first-pass
    /// review): the same `shared_http_service` `serve` calls, over a real
    /// socket, with an XML-RPC body posted to `/`. The body is one the dispatch
    /// answers 200 for if it ever sees one with an address — the wrong-password
    /// `admin_broadcast` `fixtures/remote-admin/http.json` records — so the 200
    /// below can only come from the middleware and the connect-info carry
    /// together: a removed layer answers the fallback's 404, and a dropped
    /// carry answers the refusal's 404. The non-root path shows the layer
    /// passes the region on, with no dispatch CORS header on the fallback's
    /// reply.
    #[tokio::test]
    async fn the_shared_mount_dispatches_the_root() {
        let settings = ferroan_region::config::RemoteAdminSettings {
            enabled: true,
            port: 0,
            bind_ip_address: String::new(),
            access_password: "s3cret-pass".to_owned(),
            access_ip_addresses: Vec::new(),
            enabled_methods: "all".to_owned(),
        };
        let admin = Arc::new(RemoteAdmin::new(&settings).expect("a listener"));
        let socket = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = socket.local_addr().expect("the address");
        // A stand-in for the region's own routers: the fallback answers 404
        // with no body for a path the region does not serve, as the caps
        // fallback does.
        let base = axum::Router::new().fallback(region_fallback);
        let service = shared_http_service(base, Some(admin), Arc::new(RegionMeters::new()));
        tokio::spawn(async move {
            axum::serve(socket, service)
                .await
                .expect("the listener serves");
        });
        let client = reqwest::Client::new();
        // An empty or unparsable body answers 404 from the dispatch too, so
        // only a body that would answer 200 tells the mount from no mount.
        let dispatchable = "<methodCall><methodName>admin_broadcast</methodName><params><param><value><struct>\
                            <member><name>password</name><value><string>nope</string></value></member>\
                            </struct></value></param></params></methodCall>";

        let wrong = client
            .post(format!("http://{address}/"))
            .header(reqwest::header::CONTENT_TYPE, "text/xml")
            .body(dispatchable.to_owned())
            .send()
            .await
            .expect("the root answers");
        assert_eq!(
            wrong.status().as_u16(),
            200,
            "the mount carried the root to the dispatch: a removed layer or a \
             dropped connect-info carry answers 404 here"
        );
        let reply = wrong.bytes().await.expect("the reply");
        assert!(
            String::from_utf8_lossy(&reply).contains("wrong password"),
            "the root reached the auth: {}",
            String::from_utf8_lossy(&reply)
        );

        let elsewhere = client
            .post(format!("http://{address}/simstatus"))
            .header(reqwest::header::CONTENT_TYPE, "text/xml")
            .body(dispatchable.to_owned())
            .send()
            .await
            .expect("another path answers");
        assert_eq!(
            elsewhere.status().as_u16(),
            404,
            "a path that is not the root is passed on to the region (HandleRequest 639)"
        );
        assert!(
            elsewhere
                .headers()
                .get(reqwest::header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .is_none(),
            "the dispatch's CORS header is not on a reply the middleware passed on"
        );
    }

    /// The stand-in fallback the mount test serves: 404 with no body, as the
    /// caps fallback answers for a path the region does not serve.
    async fn region_fallback() -> (axum::http::StatusCode, String) {
        (axum::http::StatusCode::NOT_FOUND, String::new())
    }

    /// The dedicated listener's mount driven the way `serve` drives it (Q688's
    /// self-review): the same `dedicated_admin_mount` `serve` calls, over a
    /// real socket, in both directions of the address rule. The policy's
    /// address wins over the region's own bind address, and an empty policy
    /// address falls back to it; the decoy is TEST-NET-1, not a local address,
    /// so a mount that swapped the two inputs fails to bind rather than
    /// answering, and one that ignored the policy address binds the decoy. The
    /// posted body then proves the carry: a root request with no connect-info
    /// is refused 404 — `a_root_request_with_no_connect_info_is_refused`
    /// records the pin's answer for it — so the 200 wrong-password fault below
    /// can only come from the listener serving the router with the carry.
    #[tokio::test]
    async fn the_dedicated_listener_mount_dispatches_the_root() {
        let decoy: IpAddr = "192.0.2.7".parse().expect("a TEST-NET-1 address");
        let loopback: IpAddr = "127.0.0.1".parse().expect("a loopback address");
        let settings = ferroan_region::config::RemoteAdminSettings {
            enabled: true,
            port: 0,
            bind_ip_address: String::new(),
            access_password: "s3cret-pass".to_owned(),
            access_ip_addresses: Vec::new(),
            enabled_methods: "all".to_owned(),
        };
        let admin = Arc::new(RemoteAdmin::new(&settings).expect("a listener"));

        // The policy's address wins: with the decoy as the region's own
        // address, a swapped pair binds an interface this host does not have.
        let (listener, service) =
            dedicated_admin_mount(Arc::clone(&admin), Some(loopback), 0, decoy)
                .await
                .expect("the policy address binds");
        let bound = listener.local_addr().expect("the bound address");
        assert_eq!(bound.ip(), loopback, "the policy's address wins the bind");
        let serving = tokio::spawn(async move {
            axum::serve(listener, service)
                .await
                .expect("the listener serves");
        });

        let client = reqwest::Client::new();
        // The body `fixtures/remote-admin/http.json` records the dispatch
        // answering 200 for with the pin's wrong-password fault.
        let dispatchable = "<methodCall><methodName>admin_broadcast</methodName><params><param><value><struct>\
                            <member><name>password</name><value><string>nope</string></value></member>\
                            </struct></value></param></params></methodCall>";
        let wrong = client
            .post(format!("http://{bound}/"))
            .header(reqwest::header::CONTENT_TYPE, "text/xml")
            .body(dispatchable.to_owned())
            .send()
            .await
            .expect("the root answers");
        assert_eq!(
            wrong.status().as_u16(),
            200,
            "the mount carried the root to the dispatch: a dropped carry \
             answers the refusal's 404 here"
        );
        let reply = wrong.bytes().await.expect("the reply");
        assert!(
            String::from_utf8_lossy(&reply).contains("wrong password"),
            "the root reached the auth: {}",
            String::from_utf8_lossy(&reply)
        );
        serving.abort();

        // The fallback direction: an empty policy address binds where the
        // region's own bind address says, which is what
        // `MainServer.DefaultListenIPAddress` holds.
        let (listener, _service) = dedicated_admin_mount(Arc::clone(&admin), None, 0, loopback)
            .await
            .expect("the fallback address binds");
        let bound = listener.local_addr().expect("the bound address");
        assert_eq!(
            bound.ip(),
            loopback,
            "an empty policy address falls back to the region's own"
        );
    }

    /// The stored `AllowDamage` reaches the scene through the startup path the
    /// region runs (Q572), in both directions: a row that stores the flag on is read
    /// back by the frame's own request, the one the script rows will make, and a row
    /// that stores it off writes it back off.
    ///
    /// The row is the region store fixture's, which stores `allow_damage = 1` for the
    /// test region, and the install is `install_region_values`, the helper `serve`
    /// calls with exactly these two values. The first direction is the one that
    /// proves the install ran: the scene starts the flag false and so does the pin's
    /// stored default (`RegionSettings.cs` 148–152), so a stored `false` reads back
    /// `false` whether the install ran or not. The scene's own default is checked
    /// first, so a scene that started the flag on would fail there rather than pass
    /// by accident, and the loader's answer is checked between the two so a row the
    /// loader read as off fails on the row and not on the scene. The second direction
    /// runs on the same scene, which a moment ago read `true`, so it tells an install
    /// that writes the row from one that writes a literal.
    #[tokio::test]
    async fn the_stored_allow_damage_reaches_the_scene() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-allow-damage");
        let path = dir.path().join("settings.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/regionstore/settings.db"),
            &path,
        )
        .unwrap();
        let server = ferroan_config::Config::parse(&format!(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=\"Data Source={};Version=3\"\n",
            path.display()
        ))
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=11111111-1111-1111-1111-111111111111\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let mut config = RegionConfig::from_configs(&server, &regions).unwrap();
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        assert!(
            !frame.allow_damage(None).unwrap().wait().await.unwrap(),
            "the scene starts the flag off, as the pin's stored default does"
        );
        let stored = load_stored_settings(&mut config).await.unwrap();
        let stored = stored.as_deref().expect("the fixture stores a row");
        assert!(
            stored.allow_damage,
            "the region store fixture must store the flag on"
        );
        install_region_values(&frame, &config, Some(stored), None).await;
        assert!(
            frame.allow_damage(None).unwrap().wait().await.unwrap(),
            "the flag the script rows read is the stored row's"
        );

        // The same scene and the same config, with the copied row's flag turned off.
        // The scene read `true` a moment ago, so this is the install writing what the
        // row says rather than a literal and rather the scene's own default.
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
        )
        .await
        .unwrap();
        let turned =
            sqlx::query("UPDATE regionsettings SET allow_damage = 0 WHERE regionuuid = ?1")
                .bind("11111111-1111-1111-1111-111111111111")
                .execute(&pool)
                .await
                .unwrap();
        assert_eq!(turned.rows_affected(), 1, "the copied row was updated");
        ferroan_db::close_sqlx_pool(&pool).await;
        let off = load_stored_settings(&mut config).await.unwrap();
        let off = off.as_deref().expect("the row is still there");
        assert!(!off.allow_damage, "the copied row now stores the flag off");
        install_region_values(&frame, &config, Some(off), None).await;
        assert!(
            !frame.allow_damage(None).unwrap().wait().await.unwrap(),
            "the install writes the stored row's flag, not a literal"
        );
    }

    /// The handle the region installs at startup is the word its config
    /// packs, read back through the frame's own request (Q701b). The whole
    /// `ParcelInfoRequest` answer hangs on the handler comparing the parsed
    /// id's handle against what the scene holds (`LandManagementModule.cs`
    /// 2316): a region whose install dropped the `set_region_handle` call, or
    /// passed it anything but `config.handle()`, answers every request as
    /// foreign — caching the stock connector's null and replying nothing
    /// (2330-2336) — while the frame test of the install path drives the
    /// setter directly and every other parcel-info test writes the scene's
    /// field itself. Measured before this test: with the call deleted, the
    /// crate's 788 tests over 14 result sections stayed green at rc 0. This
    /// drives `serve`'s own install helper and reads the word back through
    /// the frame's request. The literal between the two reads is what keeps
    /// the comparison from passing vacuously: the config must pack the
    /// non-zero word `Location = 1000,1001` names, so the post-install read
    /// proves the wiring carried it rather than a second reading of zero.
    #[tokio::test]
    async fn the_startup_installs_the_config_handle_on_the_frame() {
        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\n\
             ConnectionString=Data Source=127.0.0.1;Database=ferroan;User ID=ferroan;Password=unused\n",
        )
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=44444444-4444-4444-4444-444444444444\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert_eq!(
            config.handle(),
            (256_000u64 << 32) | 256_256,
            "Location 1000,1001 packs to the world metres 256000 and 256256"
        );
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        assert_eq!(
            frame.region_handle().unwrap().wait().await.unwrap(),
            0,
            "a fresh frame reports 0, as the setter's document says"
        );
        install_region_values(&frame, &config, None, None).await;
        assert_eq!(
            frame.region_handle().unwrap().wait().await.unwrap(),
            config.handle(),
            "the install passes the config's handle to the frame"
        );
    }

    /// The estate word the report sends is computed from the rows the install
    /// was given, not from fresh defaults: a stored settings row and a stored
    /// estate produce the word `estate_region_flags` computes for exactly
    /// those two, read back through the frame's own request. The estate-side
    /// bits are asserted on their own so an install that passed fresh defaults
    /// or dropped the estate fails here and not only in the comparison.
    #[tokio::test]
    async fn the_installed_estate_word_comes_from_the_stored_rows() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-estate-word");
        let path = dir.path().join("settings.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/regionstore/settings.db"),
            &path,
        )
        .unwrap();
        let server = ferroan_config::Config::parse(&format!(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=\"Data Source={};Version=3\"\n",
            path.display()
        ))
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=11111111-1111-1111-1111-111111111111\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let mut config = RegionConfig::from_configs(&server, &regions).unwrap();
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        assert_eq!(
            frame
                .stats_region_flags(None)
                .unwrap()
                .wait()
                .await
                .unwrap(),
            0,
            "the scene starts the word at 0, as the pin's report sends while \
             its estate module is missing"
        );
        let stored = load_stored_settings(&mut config).await.unwrap();
        let stored = stored.as_deref().expect("the fixture stores a row");
        let estate = ferroan_scene::EstateAccess {
            owner: None,
            managers: Vec::new(),
            tax_free: false,
            allow_environment_override: true,
            allow_landmark: false,
            allow_set_home: true,
            allow_voice: false,
            block_dwell: true,
            reset_home_on_teleport: false,
            deny_minors: false,
            deny_anonymous: false,
        };
        install_region_values(&frame, &config, Some(stored), Some(&estate)).await;
        let installed = frame
            .stats_region_flags(None)
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert_eq!(
            installed,
            ferroan_scene::estate_region_flags(Some(stored), Some(&estate)),
            "the install writes the word the loaded rows compute"
        );
        // The estate's `AllowSetHome` and `BlockDwell` are in the word and its
        // `AllowVoice` is not, so an install that passed fresh defaults
        // (0x14000006) or dropped the estate fails on these too.
        assert_eq!(installed & (1 << 2), 1 << 2, "AllowSetHome");
        assert_eq!(installed & (1 << 18), 1 << 18, "BlockDwell");
        assert_eq!(installed & (1 << 28), 0, "AllowVoice");
        assert_ne!(installed, 0x1400_0006, "not the fresh-default word");
    }

    /// One frame holding one part with the two running LSL items the identity
    /// test starts: `45901` before the install and `45903` after it, so the
    /// second start is a fresh item and not a re-start of the held one.
    fn identity_frame() -> Arc<TerrainFrame> {
        let item = |id: u128| ferroan_scene::InventoryItem {
            item_id: Uuid::from_u128(id),
            parent_part_id: Uuid::nil(),
            asset_id: Uuid::from_u128(id),
            parent_id: Uuid::nil(),
            inv_type: ferroan_scene::INV_TYPE_LSL,
            asset_type: 7,
            name: "script".to_owned(),
            description: String::new(),
            creation_date: 0,
            creator_id: Uuid::nil().to_string(),
            xml_creator_data: None,
            owner_id: Uuid::nil(),
            last_owner_id: Uuid::nil(),
            group_id: Uuid::nil(),
            next_permissions: 0,
            current_permissions: 0,
            base_permissions: 0,
            everyone_permissions: 0,
            group_permissions: 0,
            flags: 0,
            experience_id: Uuid::nil(),
            running: true,
            perms_granter: Uuid::nil(),
            perms_mask: 0,
        };
        let mut part = ferroan_scene::blank_part();
        part.uuid = Uuid::from_u128(45900);
        part.owner_id = Uuid::from_u128(45900);
        part.items.push(item(45901));
        part.items.push(item(45903));
        Arc::new(
            TerrainFrame::with_objects(
                None,
                Arc::new(vec![ferroan_scene::ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: vec![part],
                }]),
                None,
            )
            .unwrap(),
        )
    }

    /// What one running item's region start says: `llGetSimulatorHostname` on
    /// channel 0 and `llGetRegionName` on channel 1. This is the path a live
    /// region runs — the frame's `StartRegionScript` handler, the script
    /// thread's region-start command and the scene bridge — and not a call
    /// into either handler.
    async fn identity_answers(frame: &TerrainFrame, item: u128, source: &[u8]) -> [Vec<u8>; 2] {
        let outcome = frame
            .start_region_script(
                ferroan_scene::RegionScriptItem {
                    item_id: Uuid::from_u128(item),
                    part_id: Uuid::from_u128(45900),
                    asset_id: Uuid::from_u128(item),
                },
                source,
                true,
                Box::new(|_| {}),
                ferroan_scene::EngineLayout::from_region("InWorldz.Phlox", true, true),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let says = match outcome {
            ferroan_scene::RegionScriptOutcome::Started { says, .. } => says,
            other => panic!("the region start did not run: {other:?}"),
        };
        assert_eq!(
            says.len(),
            2,
            "the script said {} lines, not two",
            says.len()
        );
        assert_eq!(says[0].channel, 0, "the host name is not on channel 0");
        assert_eq!(says[1].channel, 1, "the region name is not on channel 1");
        [says[0].message.clone(), says[1].message.clone()]
    }

    /// The two text answers this row installs are the config's own values, read
    /// back through the real script path. `install_region_values` sends
    /// `RegionConfig.external_host` to `set_simulator_hostname` (278) and
    /// `region_info_model_for` fills `RegionInfoModel.sim_name` from
    /// `RegionConfig.name`, and no other test in the row drives either one:
    /// the replay in `ferroan-scene` installs both straight onto the frame, so
    /// a wrong field, an empty string or a dropped install here would leave
    /// every other test green while a live region answered the empty text for
    /// `llGetSimulatorHostname` forever. The two config values differ, so a
    /// swap between them reads wrong too.
    #[tokio::test]
    async fn the_installed_identity_is_what_the_scripts_answer() {
        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=\"Data Source=q459-identity.db;Version=3\"\n",
        )
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Identity]\nRegionUUID=22222222-2222-2222-2222-222222222222\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=192.0.2.11\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert_eq!(
            config.name, "Ferroan Identity",
            "the region section names the region, as `config.rs` 416-422 reads it"
        );
        assert_eq!(config.external_host, "192.0.2.11");
        assert_ne!(
            config.name, config.external_host,
            "the two answers must differ or a swap reads right"
        );

        let source = b"default { state_entry() { llSay(0, \"host \" + llGetSimulatorHostname()); llSay(1, \"name \" + llGetRegionName()); } }";
        let frame = identity_frame();

        // Nothing is installed yet, so both answers are the frame's own empty
        // text — the pin's `?? string.Empty` form, and the only absent case
        // that reaches the frame: the section name and `ExternalHostName` are
        // both required (`config.rs` 421-422, 537), so a region ini missing
        // one fails to parse rather than arriving here empty.
        let before = identity_answers(&frame, 45901, source).await;
        assert_eq!(
            before[0], b"host ",
            "a frame nothing was installed on already answers a host name"
        );
        assert_eq!(
            before[1], b"name ",
            "a frame nothing was installed on already answers a region name"
        );

        install_region_values(&frame, &config, None, None).await;
        frame
            .set_region_info_model(region_info_model_for(&config, None, None))
            .unwrap()
            .wait()
            .await
            .unwrap();

        let after = identity_answers(&frame, 45903, source).await;
        assert_eq!(
            after[0],
            format!("host {}", config.external_host).into_bytes(),
            "llGetSimulatorHostname answers the config's own host name, not the internal address and not the empty text"
        );
        assert_eq!(
            after[1],
            format!("name {}", config.name).into_bytes(),
            "llGetRegionName answers the config's own section name"
        );
        assert_ne!(after[0], before[0], "the install changed the host answer");
        assert_ne!(after[1], before[1], "the install changed the name answer");
    }

    /// The region's estate install, from the stored rows to the doors the
    /// scene answers through: `install_region_values` — the seam `serve`
    /// calls — installs the estate row's `DenyMinors` and `DenyAnonymous` on
    /// the parcel map and the settings row's `AllowLandResell` on the scene.
    /// Nothing else drives either install line: the frame tests drive the
    /// setters and the request directly, and the word test's estate literal
    /// stores both deny bits false, the `EstateBan` default. The fixture's
    /// settings row stores the resell flag off (read off
    /// `fixtures/regionstore/settings.db`), and the scene and the pin's
    /// initializer (`RegionSettings.cs` 162) both start it on, so each
    /// install has exactly one direction that can pass without running.
    #[tokio::test]
    async fn the_region_installs_the_estate_deny_bits_and_the_resell_flag() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-estate-install");
        let path = dir.path().join("settings.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/regionstore/settings.db"),
            &path,
        )
        .unwrap();
        let server = ferroan_config::Config::parse(&format!(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=\"Data Source={};Version=3\"\n",
            path.display()
        ))
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=11111111-1111-1111-1111-111111111111\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let mut config = RegionConfig::from_configs(&server, &regions).unwrap();
        let parcels =
            ferroan_scene::parcels::open_parcels(None, config.id, [256, 256], Uuid::nil())
                .await
                .unwrap();
        let frame = Arc::new(TerrainFrame::start_region(None, Some(parcels)).unwrap());
        let flags = frame.parcels().unwrap().estate_flags();
        assert!(
            !flags.deny_minors && !flags.deny_anonymous,
            "the map starts the deny bits off, as the EstateBan default does"
        );
        assert!(
            frame.allow_land_resell().unwrap().wait().await.unwrap(),
            "the scene starts the flag on, as the pin's initializer does"
        );
        let stored = load_stored_settings(&mut config).await.unwrap();
        let stored = stored.as_deref().expect("the fixture stores a row");
        assert!(
            !stored.allow_land_resell,
            "the region store fixture must store the flag off"
        );
        let estate = ferroan_scene::EstateAccess {
            owner: None,
            managers: Vec::new(),
            tax_free: false,
            allow_environment_override: true,
            allow_landmark: true,
            allow_set_home: false,
            allow_voice: true,
            block_dwell: false,
            reset_home_on_teleport: true,
            deny_minors: true,
            deny_anonymous: true,
        };
        install_region_values(&frame, &config, Some(stored), Some(&estate)).await;
        let flags = frame.parcels().unwrap().estate_flags();
        assert!(
            flags.deny_minors,
            "the install writes the estate row's DenyMinors"
        );
        assert!(
            flags.deny_anonymous,
            "the install writes the estate row's DenyAnonymous"
        );
        assert!(
            !frame.allow_land_resell().unwrap().wait().await.unwrap(),
            "the install writes the stored row's flag, not the pin's initializer"
        );
    }

    /// The estate deny install follows the `[EstateManagement]` section, as the
    /// pin's module does. `EstateManagementModule.Initialise` (88-97) reads the
    /// two ignore keys with the section present, defaulting each to true, and
    /// without the section the fields keep their initializer, false (60-61);
    /// `RegionLoaded` (118-124) sets `DoDenyMinors`/`DoDenyAnonymous` to their
    /// negations, and the `EstateSettings` getters (236-239, 156-159) AND them
    /// with the stored bits. The shipped `RegionServerDefaults.ini` 636-645
    /// carries the section with both keys commented out, so a stock region
    /// stores the bits and does not force them; the section-absent config
    /// enforces. The test drives `install_region_values` — the seam `serve`
    /// calls — over one estate row with both stored bits on.
    #[tokio::test]
    async fn the_estate_deny_install_follows_the_estate_management_section() {
        let estate = ferroan_scene::EstateAccess {
            owner: None,
            managers: Vec::new(),
            tax_free: false,
            allow_environment_override: true,
            allow_landmark: false,
            allow_set_home: true,
            allow_voice: false,
            block_dwell: true,
            reset_home_on_teleport: false,
            deny_minors: true,
            deny_anonymous: true,
        };
        // (section text, DenyMinors enforced, DenyAnonymous enforced)
        for (section, minors, anonymous) in [
            // The shipped defaults: the section present, both keys commented
            // out, so both read true and neither stored bit is forced.
            (
                "[EstateManagement]\nAllowRegionRestartFromClient=true\n",
                false,
                false,
            ),
            // One key answered false: that bit forces, the other still
            // defaults to true and stays ignored.
            (
                "[EstateManagement]\nIgnoreEstateMinorAccessControl=false\n",
                true,
                false,
            ),
            (
                "[EstateManagement]\nIgnoreEstatePaymentAccessControl=false\n",
                false,
                true,
            ),
            // No section at all: the module's field initializer, false, so
            // both stored bits force.
            ("", true, true),
        ] {
            let server = ferroan_config::Config::parse(&format!(
                "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
                 [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
                 [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
                 [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
                 [Map]\nGenerateMaptiles=false\n{section}"
            ))
            .unwrap();
            let regions = ferroan_config::Config::parse(
                "[Ferroan Test]\nRegionUUID=11111111-1111-1111-1111-111111111111\n\
                 Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
                 ExternalHostName=127.0.0.1\n",
            )
            .unwrap();
            let config = RegionConfig::from_configs(&server, &regions).unwrap();
            let parcels =
                ferroan_scene::parcels::open_parcels(None, config.id, [256, 256], Uuid::nil())
                    .await
                    .unwrap();
            let frame = TerrainFrame::start_region(None, Some(parcels)).unwrap();
            install_region_values(&frame, &config, None, Some(&estate)).await;
            let flags = frame.parcels().unwrap().estate_flags();
            let context = format!("section {section:?}");
            assert_eq!(
                flags.deny_minors, minors,
                "{context}: the stored DenyMinors forces only when the ignore key is false"
            );
            assert_eq!(
                flags.deny_anonymous, anonymous,
                "{context}: the stored DenyAnonymous forces only when the ignore key is false"
            );
        }
    }

    /// The region installs the permissions mode the parcel edit gate reads:
    /// `StaffPermissions` folds one-to-one into the scene's `PermissionMode`
    /// and the install posts it through the frame request, so the door answers
    /// it back. Enforcement is the default; `serverside_object_permissions =
    /// false` under a loaded `DefaultPermissionsModule` bypasses (the module's
    /// `m_bypassPermissionsValue`, PermissionsModule.cs 81-82, 158), which the
    /// edit's `CanEditParcelProperties` answers before any rule (1407-1408);
    /// and a region whose `[Permissions] permissionmodules` lists no
    /// `DefaultPermissionsModule` runs handler-less (Scene.Permissions.cs
    /// 911-923, 942-953), which `StaffPermissions::read` answers NoModule.
    /// `the_permissions_mode_admits_the_stranger_where_enforcement_refuses`
    /// drives what each mode admits once installed.
    #[tokio::test]
    async fn the_region_installs_the_permissions_mode() {
        // (extra server sections, folded StaffPermissions, installed mode)
        for (section, folded, expected) in [
            (
                "",
                StaffPermissions::Enforce,
                ferroan_scene::client_flags::PermissionMode::Enforce,
            ),
            (
                "[Permissions]\nserverside_object_permissions=false\n",
                StaffPermissions::Bypass,
                ferroan_scene::client_flags::PermissionMode::Bypass,
            ),
            (
                "[Permissions]\npermissionmodules=PrimLimitsModule\n",
                StaffPermissions::NoModule,
                ferroan_scene::client_flags::PermissionMode::NoModule,
            ),
        ] {
            let server = ferroan_config::Config::parse(&format!(
                "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
                 [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
                 [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
                 [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
                 [Map]\nGenerateMaptiles=false\n{section}"
            ))
            .unwrap();
            let regions = ferroan_config::Config::parse(
                "[Ferroan Test]\nRegionUUID=11111111-1111-1111-1111-111111111111\n\
                 Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
                 ExternalHostName=127.0.0.1\n",
            )
            .unwrap();
            let config = RegionConfig::from_configs(&server, &regions).unwrap();
            let context = format!("section {section:?}");
            assert_eq!(
                config.staff_permissions, folded,
                "{context}: the config folds the sections into one mode"
            );
            let frame = TerrainFrame::start_region(None, None).unwrap();
            install_region_values(&frame, &config, None, None).await;
            let installed = frame.edit_permissions().unwrap().wait().await.unwrap();
            assert_eq!(
                installed, expected,
                "{context}: the install posts the mode the edit gate reads"
            );
        }
    }

    /// The installed mode reaches a stranger's stored edit end to end in the
    /// crate that folds it: the config reads into `StaffPermissions`,
    /// `install_region_values` posts it into the scene, and the frame's edit
    /// door admits or refuses on it. The observable is the `SoundLocal` bit in
    /// the arrival overlay's cell byte: the edit's delta carries that bit
    /// through the `ChangeMedia` gate (`LandObject.cs` 634-659), so a refused
    /// edit stores nothing and the byte keeps the startup value. Under bypass
    /// the module answers `m_bypassPermissionsValue` before any rule
    /// (`PermissionsModule.cs` 1407-1408), and with no module registered the
    /// handler-less `Scene.Permissions` answers true (`Scene.Permissions.cs`
    /// 942-953), so the stranger stores; enforcement keeps the folded rules
    /// and refuses a non-owner who is not an administrator (1138-1152).
    #[tokio::test]
    async fn the_installed_mode_admits_the_stranger_s_stored_edit() {
        let owner = Uuid::from_u128(7);
        let stranger = Uuid::from_u128(62);
        let members = std::collections::BTreeSet::new();
        let sound = ferroan_scene::parcels::edit::flags::SOUND_LOCAL;
        // (extra server sections, the stranger's edit stores)
        for (section, admitted) in [
            ("", false),
            ("[Permissions]\nserverside_object_permissions=false\n", true),
            ("[Permissions]\npermissionmodules=PrimLimitsModule\n", true),
        ] {
            let server = ferroan_config::Config::parse(&format!(
                "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
                 [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
                 [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
                 [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
                 [Map]\nGenerateMaptiles=false\n{section}"
            ))
            .unwrap();
            let regions = ferroan_config::Config::parse(
                "[Ferroan Test]\nRegionUUID=11111111-1111-1111-1111-111111111111\n\
                 Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
                 ExternalHostName=127.0.0.1\n",
            )
            .unwrap();
            let config = RegionConfig::from_configs(&server, &regions).unwrap();
            let frame = TerrainFrame::start_region(
                None,
                Some(ferroan_scene::parcels::test_parcel_cover(owner, 0)),
            )
            .unwrap();
            install_region_values(&frame, &config, None, None).await;
            let local_id = frame.parcels().unwrap().by_local_id(1).unwrap().local_id;
            let current = frame
                .parcels()
                .unwrap()
                .by_local_id(local_id)
                .cloned()
                .unwrap();
            // The viewer echoes its cached copy for every field the edit does
            // not change (LLClientView.cs 10908-10930); only the flags carry
            // the bit.
            let args = ferroan_scene::parcels::edit::LandUpdateArgs {
                name: current.name.clone(),
                desc: current.description.clone(),
                parcel_flags: current.flags ^ sound,
                sale_price: current.sale_price,
                auth_buyer: current.auth_buyer,
                group: current.group,
                category: current.category as u8,
                user_location: current.location,
                user_look_at: current.look_at,
                landing_type: current.landing_type,
                music_url: current.music_url.clone(),
                media_url: current.media_url.clone(),
                media_id: current.media_id,
                media_auto_scale: current.media_auto_scale,
                pass_price: current.pass_price,
                pass_hours: current.pass_hours,
                snapshot: current.snapshot,
                without_media_details: true,
                ..Default::default()
            };
            frame
                .parcel_properties_update(stranger, local_id, args)
                .unwrap();
            let overlay = frame
                .arrival_overlay(owner, [128.0, 128.0, 20.0], false, &members)
                .unwrap()
                .wait()
                .await
                .unwrap();
            assert_eq!(overlay.len(), 4, "a 256 m region is four chunks");
            let bit = overlay[2].data[32] & 0x20;
            let context = format!("section {section:?}");
            if admitted {
                assert_ne!(
                    bit, 0,
                    "{context}: the stranger's edit stores under the installed mode"
                );
            } else {
                assert_eq!(bit, 0, "{context}: enforcement refuses the stranger's edit");
            }
        }
    }

    /// The arrival overlay is built from the frame's current map (Q647): a
    /// `SoundLocal` edit stored through the production inbound door — the one
    /// the circuit's `ParcelPropertiesUpdate` dispatch posts — shows in the
    /// overlay the `arrival_overlay` door answers, while the load-time handle
    /// still holds the startup copy. The pin's `sendClientInitialLandInfo`
    /// reads the live `LandData`, so an arrival built from the stale copy
    /// would send the pre-edit byte. The editor stands at (128, 128): cell
    /// (32, 32), the 2080th from the southwest, in the third chunk at offset
    /// 32 — the cell the frame's own `SoundLocal` test reads.
    #[tokio::test]
    async fn the_arrival_overlay_sees_an_edit_the_load_time_map_does_not() {
        let owner = Uuid::from_u128(7);
        let frame = TerrainFrame::start_region(
            None,
            Some(ferroan_scene::parcels::test_parcel_cover(owner, 0)),
        )
        .unwrap();
        let local_id = frame.parcels().unwrap().by_local_id(1).unwrap().local_id;
        let current = frame
            .parcels()
            .unwrap()
            .by_local_id(local_id)
            .cloned()
            .unwrap();
        let sound = ferroan_scene::parcels::edit::flags::SOUND_LOCAL;
        // The viewer echoes its cached copy for every field the edit does not
        // change (LLClientView.cs 10908-10930); only the flags carry the bit.
        let args = ferroan_scene::parcels::edit::LandUpdateArgs {
            name: current.name.clone(),
            desc: current.description.clone(),
            parcel_flags: current.flags ^ sound,
            sale_price: current.sale_price,
            auth_buyer: current.auth_buyer,
            group: current.group,
            category: current.category as u8,
            user_location: current.location,
            user_look_at: current.look_at,
            landing_type: current.landing_type,
            music_url: current.music_url.clone(),
            media_url: current.media_url.clone(),
            media_id: current.media_id,
            media_auto_scale: current.media_auto_scale,
            pass_price: current.pass_price,
            pass_hours: current.pass_hours,
            snapshot: current.snapshot,
            without_media_details: true,
            ..Default::default()
        };
        let members = std::collections::BTreeSet::new();
        let before = frame
            .arrival_overlay(owner, [128.0, 128.0, 20.0], false, &members)
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert_eq!(before.len(), 4, "a 256 m region is four chunks");
        assert_eq!(
            before[2].data[32] & 0x20,
            0,
            "the startup map carries no SoundLocal at the cell"
        );
        frame
            .parcel_properties_update(owner, local_id, args)
            .unwrap();
        // The frame answers every request after the inbound posts before it,
        // so the edit is stored when this arrival reads.
        let after = frame
            .arrival_overlay(owner, [128.0, 128.0, 20.0], false, &members)
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert_eq!(after.len(), 4, "the edit moves no parcel");
        assert_ne!(
            after[2].data[32] & 0x20,
            0,
            "the arrival's overlay shows the edited bit"
        );
        assert_eq!(
            after[2].data[32] & !0x20_u8,
            before[2].data[32] & !0x20_u8,
            "and nothing else moved"
        );
        // The load-time handle keeps the startup copy, as its doc says: the
        // region's other readers there take identity and geometry, which an
        // edit does not move.
        assert_eq!(
            frame
                .parcels()
                .unwrap()
                .by_local_id(local_id)
                .unwrap()
                .flags
                & sound,
            0,
            "the load-time copy keeps the pre-edit flags"
        );
    }

    /// The settings database with the Pin9 fixture's sample cell stored in
    /// the test region, the fixture case itself and the database's path. The
    /// returned directory keeps the database alive for the caller.
    async fn stored_environment_db() -> (
        serde_json::Value,
        ferroan_testkit::TempDir,
        std::path::PathBuf,
    ) {
        let fixture: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/regionstore/environment-apply.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let sample = fixture["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"] == "sample")
            .unwrap()
            .clone();
        let text = sample["text"].as_str().unwrap().to_owned();
        let dir = ferroan_testkit::TempDir::new("ferroan-region-env");
        let path = dir.path().join("settings.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/regionstore/settings.db"),
            &path,
        )
        .unwrap();
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
        )
        .await
        .unwrap();
        sqlx::query(
            "INSERT INTO regionenvironment (region_id, llsd_settings) VALUES (?1, ?2)
             ON CONFLICT(region_id) DO UPDATE SET llsd_settings = excluded.llsd_settings",
        )
        .bind("11111111-1111-1111-1111-111111111111")
        .bind(text)
        .execute(&pool)
        .await
        .unwrap();
        ferroan_db::close_sqlx_pool(&pool).await;
        (sample, dir, path)
    }

    /// The region config for the environment tests, with `cap_lines` — the
    /// `[ClientStack.LindenCaps]` section or nothing — spliced in ahead of
    /// the store section.
    fn environment_test_config(path: &std::path::Path, cap_lines: &str) -> RegionConfig {
        let server = ferroan_config::Config::parse(&format!(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             {cap_lines}\
             [DatabaseService]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=\"Data Source={};Version=3\"\n",
            path.display()
        ))
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=11111111-1111-1111-1111-111111111111\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        RegionConfig::from_configs(&server, &regions).unwrap()
    }

    /// The region process applies the document stored in a C#-written settings
    /// file. The scalars are the Pin9 `RegionLoaded` fixture's sample case.
    #[tokio::test]
    async fn sqlite_startup_applies_the_stored_region_environment() {
        let (sample, _dir, path) = stored_environment_db().await;
        let mut config = environment_test_config(
            &path,
            "[ClientStack.LindenCaps]\nCap_EnvironmentSettings=localhost\n",
        );
        assert_eq!(
            config.object_store.as_ref().map(|store| store.kind),
            Some(ferroan_scene::ObjectStoreKind::Sqlite)
        );
        let _settings = load_stored_settings(&mut config).await.unwrap().unwrap();
        assert_eq!(config.handshake.water_height, 42.5);
        let module = load_environment_module(&config).await.unwrap();
        assert!(module.enabled());
        // The asset client is absent in the test — no asset server URI — so
        // the default resolves through the null-asset branch to a fresh
        // environment, which is what the pin's 170 `??=` leaves.
        let default = module.default_environment().expect("the default resolved");
        assert_eq!(default.day_length, 14400);
        assert_eq!(default.day_offset, 57600);
        let applied = module
            .region_environment()
            .expect("the sample cell applies");
        assert_eq!(sample["applied"].as_bool(), Some(true));
        assert_eq!(
            i64::from(module.region_environment_version()),
            sample["version"].as_i64().unwrap()
        );
        assert_ne!(module.region_environment_version(), -1);
        assert_eq!(
            i64::from(applied.day_length),
            sample["day_length"].as_i64().unwrap()
        );
        assert_eq!(
            i64::from(applied.day_offset),
            sample["day_offset"].as_i64().unwrap()
        );
        assert_eq!(i64::from(applied.flags), sample["flags"].as_i64().unwrap());
        let altitudes = sample["altitudes"].as_array().unwrap();
        for index in 0..3 {
            assert_eq!(
                applied.altitudes[index],
                altitudes[index].as_f64().unwrap() as f32
            );
        }
        config.object_store = None;
        let absent = load_environment_module(&config).await.unwrap();
        assert!(absent.enabled());
        assert!(absent.region_environment().is_none());
        assert_eq!(absent.region_environment_version(), -1);
    }

    /// A missing SQLite file stores nothing, so the module runs fresh instead
    /// of failing the start: the pool never creates the file
    /// (`create_if_missing(false)`), and the console-forms harness deletes it
    /// between its two runs — PR #767's CI failure, where the region exited
    /// before `INITIALIZATION COMPLETE` while the settings, terrain and parcel
    /// loads around it already treated the same missing file as empty. The
    /// shape is the one an absent store takes: the module stays enabled, the
    /// default resolves through the null-asset branch, and no stored row
    /// applies. Every other open failure stays fatal — the test above holds
    /// the file-present path.
    #[tokio::test]
    async fn a_missing_sqlite_file_leaves_the_environment_fresh() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-env-missing");
        let path = dir.path().join("settings.db");
        assert!(!path.exists());
        let config = environment_test_config(
            &path,
            "[ClientStack.LindenCaps]\nCap_EnvironmentSettings=localhost\n",
        );
        assert_eq!(
            config.object_store.as_ref().map(|store| store.kind),
            Some(ferroan_scene::ObjectStoreKind::Sqlite)
        );
        let module = load_environment_module(&config).await.unwrap();
        assert!(module.enabled());
        let default = module.default_environment().expect("the default resolved");
        assert_eq!(default.day_length, 14400);
        assert_eq!(default.day_offset, 57600);
        assert!(module.region_environment().is_none());
        assert_eq!(module.region_environment_version(), -1);
    }

    /// The cap gate (76-92): without the `[ClientStack.LindenCaps]` section
    /// `Initialise` returns without a log line and the module stays
    /// disabled, and a value other than `localhost` — the empty string the
    /// absent key reads as included — logs that the module is disabled and
    /// stays disabled. Both runs have the stored row in place, so the gate,
    /// not the store, is what leaves the module without an environment.
    #[tokio::test]
    async fn the_cap_gate_leaves_the_stored_environment_unapplied() {
        let (_sample, _dir, path) = stored_environment_db().await;
        for cap_lines in [
            "",
            "[ClientStack.LindenCaps]\n",
            "[ClientStack.LindenCaps]\nCap_EnvironmentSettings=someother\n",
            "[ClientStack.LindenCaps]\nCap_EnvironmentSettings=\n",
        ] {
            let config = environment_test_config(&path, cap_lines);
            let module = load_environment_module(&config).await.unwrap();
            assert!(
                !module.enabled(),
                "cap lines {cap_lines:?}: the module stays disabled"
            );
            assert!(
                module.region_environment().is_none(),
                "cap lines {cap_lines:?}: the stored row does not load"
            );
            assert_eq!(module.region_environment_version(), -1);
            assert!(
                module.default_environment().is_none(),
                "cap lines {cap_lines:?}: RegionLoaded never runs"
            );
        }
    }

    #[tokio::test]
    async fn terrain_is_stored_in_the_simulation_data_store() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-terrain");
        let path = dir.path().join("RegionStore.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let seed = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(&path),
        )
        .await
        .unwrap();
        sqlx::raw_sql(include_str!("../../../fixtures/regionstore/parcels.sql"))
            .execute(&seed)
            .await
            .unwrap();
        // Put the parcel fixture's home rows in the prim fixture's region.
        sqlx::query("UPDATE land SET RegionUUID = ? WHERE RegionUUID = ?")
            .bind("6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01")
            .bind("11111111-1111-1111-1111-111111111111")
            .execute(&seed)
            .await
            .unwrap();
        ferroan_db::close_sqlx_pool(&seed).await;
        // `[DatabaseService]` names MySQL; `[SimulationDataStore]` replaces it.
        let server = ferroan_config::Config::parse(&format!(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n\
             [DatabaseService]\nStorageProvider=OpenSim.Data.MySQL.dll\n\
             ConnectionString=Data Source=127.0.0.1;Port=1;Database=ferroan;User ID=ferroan;Password=unused\n\
             [SimulationDataStore]\nStorageProvider=OpenSim.Data.SQLite.dll\n\
             ConnectionString=URI=file:{};UseUTF16Encoding=True\n",
            path.display()
        ))
        .unwrap();
        let mut regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        regions.set("Ferroan Test", "ClampPrimSize", "true");
        regions.set("Ferroan Test", "NonPhysicalPrimMin", "2");
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        let terrain = load_terrain(&config).await.unwrap().unwrap();
        assert!(terrain.has_map());
        let parcels = terrain.parcels().unwrap();
        assert_eq!(parcels.parcels().len(), 3);
        assert_eq!(parcels.at_cell(1, 0).unwrap().name, "West");
        assert_eq!(parcels.at_cell(2, 0).unwrap().name, "East");
        let groups = terrain.stored_groups();
        let linked = groups.iter().find(|group| group.parts.len() == 2).unwrap();
        let child = &linked.parts[1]; // Persisted scale (0.5, 0.5, 0.5).
        assert_ne!(linked.parts[0].local_id, 0);
        assert_eq!(child.parent_id, linked.parts[0].local_id);
        assert_eq!(child.shape.scale, [2.0; 3]);
        let stored = ferroan_scene::open_terrain(
            &format!("URI=file:{};UseUTF16Encoding=True", path.display()),
            config.id,
            256,
            256,
            ferroan_scene::ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        assert!(stored.is_some());
    }

    use ferroan_client::CircuitExpect;
    use ferroan_client::EntityUpdates;
    use ferroan_http::{Field, FieldMap};
    use ferroan_protocol::msgs::{
        AgentMovementComplete, AgentUpdate, CompleteAgentMovement, CompletePingCheck,
        DisableSimulator, KickUser, LogoutReply, LogoutRequest, RegionHandshake, SetAlwaysRun,
        StartPingCheck, UseCircuitCode,
    };
    use ferroan_protocol::{Msg, MsgId, build_packet, parse_packet};
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex};
    use uuid::Uuid;

    fn csharp_lifecycle() -> Value {
        serde_json::from_str(include_str!("../../../fixtures/pin3/lifecycle.json")).unwrap()
    }

    /// The task drain sends an avatar terse block. Dropping that arm would
    /// leave the batch empty.
    #[tokio::test]
    async fn a_task_drain_sends_the_avatar_terse_block() {
        use std::sync::atomic::AtomicBool;

        use ferroan_scene::{AvatarLook, Presence, ViewerLink};

        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(46);
        let feed = frame.new_feed();
        let seeds = Arc::new(AtomicBool::new(false));
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::clone(&seeds),
            circuit_open: Arc::new(AtomicBool::new(true)),
            look: Arc::new(AvatarLook {
                first_name: "Terse".into(),
                last_name: "Resident".into(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![2],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        let local_id = frame.attach(agent, link).unwrap().wait().await.unwrap();
        let pose = Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(agent, pose, Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .arrive(agent, pose, [1.0, 0.0, 0.0])
            .unwrap()
            .wait()
            .await
            .unwrap();
        seeds.store(true, std::sync::atomic::Ordering::Release);
        frame.handshake_reply(agent, 0x7).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !feed.has_updates() {
            assert!(
                std::time::Instant::now() < deadline,
                "no terse update arrived"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let scene = SceneFeed {
            viewer_objects_cache: false,
            object_animations: Arc::new(AtomicBool::new(false)),
            supports_pbr: Arc::new(AtomicBool::new(false)),
            viewer: agent,
            feed,
            region_handle: 0,
            events: None,
        };
        let packets = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 8);
        assert!(!packets.terse.is_empty());
        assert_eq!(&packets.terse[0].0[0..4], &local_id.to_le_bytes());
    }

    /// The task drain sends a prim terse block. Emptying that arm leaves the batch without it.
    #[tokio::test]
    async fn a_task_drain_sends_the_prim_terse_block() {
        use std::sync::atomic::AtomicBool;

        use ferroan_scene::{AvatarLook, ObjectStoreKind, Presence, PrimEdit, ViewerLink};

        let dir = ferroan_testkit::TempDir::new("ferroan-prim-terse");
        let path = dir.path().join("scene.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let region = Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let groups = ferroan_scene::open_objects(
            &format!("Data Source={};Version=3", path.display()),
            region,
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let root = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| part.parent_id == 0 && !(part.shape.pcode == 9 && part.shape.state != 0))
            .expect("stored root")
            .clone();
        let local_id = root.local_id;
        let owner = root.owner_id;
        let feed = frame.new_feed();
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(AtomicBool::new(false)),
            circuit_open: Arc::new(AtomicBool::new(true)),
            look: Arc::new(AvatarLook {
                first_name: "Edit".into(),
                last_name: "Resident".into(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![2],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(owner, link).unwrap().wait().await.unwrap();
        let pose = Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(owner, pose, Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        let moved_x = if root.group_position[0] < 200.0 {
            root.group_position[0] + 5.0
        } else {
            root.group_position[0] - 5.0
        };
        let mut data = Vec::new();
        for axis in [moved_x, root.group_position[1], root.group_position[2]] {
            data.extend(axis.to_le_bytes());
        }
        frame
            .object_change(
                owner,
                vec![PrimEdit {
                    local_id,
                    kind: 1,
                    data,
                }],
            )
            .unwrap();
        let scene = SceneFeed {
            object_animations: Arc::new(AtomicBool::new(false)),
            supports_pbr: Arc::new(AtomicBool::new(false)),
            viewer: owner,
            feed: Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        let mut found = Vec::new();
        loop {
            if feed.has_updates() {
                let packets = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 32);
                found.extend(packets.terse.into_iter().filter(|(block, _)| {
                    block.len() == ferroan_scene::terse::PRIM_TERSE_LEN
                        && block[..4] == local_id.to_le_bytes()
                }));
            }
            if !found.is_empty() {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "no prim terse block arrived"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(found.len(), 1);
    }

    /// The end-to-end wire proof of Q604: a viewer attached to the
    /// recording's part, one dynamic texture request through the frame's
    /// real handle, and the terse block the drain sends is the pin's
    /// recorded block — the 44-byte block and the texture-entry section
    /// behind it — with the local id and the random asset id substituted
    /// for the recording's. The texture section *is* the stored entry
    /// behind its `u32` length, so this comparison is also the stored
    /// entry's, and the asset the store holds is read back from the frame.
    #[tokio::test]
    async fn a_dynamic_texture_request_sends_the_pins_recorded_terse_block() {
        use std::sync::atomic::AtomicBool;

        use ferroan_scene::dynamic_texture::{
            DynamicTextureAnswer, DynamicTextureBody, DynamicTextureRequest,
        };
        use ferroan_scene::{AvatarLook, Presence, ViewerLink};

        let document: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/dynamic-texture/record.json"
        ))
        .expect("the dynamic texture recording parses");
        let case = document["cases"]
            .as_array()
            .expect("the cases array")
            .iter()
            .find(|case| case["name"].as_str() == Some("vector_data_all_sides"))
            .expect("the recording carries the all-sides case");
        let record_scene = &document["scene"];
        let unhex = |text: &str| -> Vec<u8> {
            assert!(
                text.len().is_multiple_of(2),
                "the recorded hex has a half byte"
            );
            (0..text.len() / 2)
                .map(|index| {
                    u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).expect("a hex byte")
                })
                .collect()
        };
        let hex =
            |bytes: &[u8]| -> String { bytes.iter().map(|byte| format!("{byte:02x}")).collect() };
        let token: Uuid = "00000000-0000-4000-8000-000000000001"
            .parse()
            .expect("the mask token parses");

        let prim: Uuid = record_scene["part_uuid"]
            .as_str()
            .expect("the part uuid")
            .parse()
            .expect("the recorded part uuid parses");
        let owner: Uuid = record_scene["owner"]
            .as_str()
            .expect("the owner")
            .parse()
            .expect("the recorded owner parses");
        let position = record_scene["position"].as_array().expect("the position");
        let at = [
            position[0].as_f64().expect("x") as f32,
            position[1].as_f64().expect("y") as f32,
            position[2].as_f64().expect("z") as f32,
        ];
        let mut part = ferroan_scene::blank_part();
        part.uuid = prim;
        part.name = record_scene["part_name"]
            .as_str()
            .expect("the name")
            .to_owned();
        part.owner_id = owner;
        part.group_position = at;
        part.shape.texture = unhex(
            record_scene["initial_entry_hex"]
                .as_str()
                .expect("the entry"),
        );
        let frame = TerrainFrame::with_objects(
            None,
            Arc::new(vec![ferroan_scene::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
        )
        .expect("the frame opens");
        let local_id = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| part.uuid == prim)
            .expect("the recorded root")
            .local_id;

        let feed = frame.new_feed();
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(AtomicBool::new(false)),
            circuit_open: Arc::new(AtomicBool::new(true)),
            look: Arc::new(AvatarLook {
                first_name: "Dynamic".into(),
                last_name: "Texture".into(),
                title: String::new(),
                visual_params: vec![1],
                texture: vec![2],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        frame
            .attach(owner, link)
            .expect("the attach")
            .wait()
            .await
            .expect("attached");
        let pose = Presence {
            position: [at[0] + 2.0, at[1] + 2.0, at[2]],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(owner, pose, Uuid::nil())
            .expect("the login")
            .wait()
            .await
            .expect("logged in");
        let scene = SceneFeed {
            object_animations: Arc::new(AtomicBool::new(false)),
            supports_pbr: Arc::new(AtomicBool::new(false)),
            viewer: owner,
            feed: Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };

        // Drain the arrivals before the request: an offer merges into the
        // queued word for the part (`merge_flags`), and a full word the
        // arrival queued would carry the texture as a full update instead
        // of the improved-terse block this test reads.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while feed.has_updates() {
            let _ = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 32);
            if std::time::Instant::now() > deadline {
                panic!("the arrival updates never drained");
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        let request = DynamicTextureRequest {
            prim,
            content_type: case["request"]["content_type"]
                .as_str()
                .expect("the content type")
                .to_owned(),
            body: DynamicTextureBody::Data,
            extra_params: case["request"]["extra"]
                .as_str()
                .expect("the extras")
                .to_owned(),
            blend: case["request"]["blend"].as_bool().expect("the blend"),
            alpha: case["request"]["alpha"].as_i64().expect("the alpha") as u8,
            disp: case["request"]["disp"].as_i64().expect("the disp") as i32,
            face: case["request"]["face"].as_i64().expect("the face") as i32,
        };
        let answer = frame
            .dynamic_texture(request)
            .expect("the request")
            .wait()
            .await
            .expect("the answer");
        let (asset, chat) = match answer {
            DynamicTextureAnswer::Id { asset, chat } => (asset, chat),
            other => panic!("the request answered {other:?}"),
        };
        assert!(chat.is_none(), "the data path wrote a chat");
        assert_ne!(asset, Uuid::nil(), "the request answered the zero");
        assert_eq!(asset.get_version_num(), 4, "the id is not version 4");

        // The terse block the drain sends for the part.
        let mut pair = None;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while pair.is_none() {
            let packets = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 32);
            for (block, texture) in packets.terse {
                if block.len() == ferroan_scene::terse::PRIM_TERSE_LEN
                    && block[..4] == local_id.to_le_bytes()
                {
                    pair = Some((block, texture));
                    break;
                }
            }
            if pair.is_none() {
                assert!(
                    std::time::Instant::now() < deadline,
                    "no dynamic texture terse block arrived"
                );
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        let (block, texture) = pair.expect("the pair");

        let wire = &case["wire"];
        assert_eq!(wire["size_byte"].as_u64(), Some(44), "the pin's size byte");
        let mut expected_block = unhex(wire["block_hex"].as_str().expect("the block"));
        let pin_local_id = wire["local_id"].as_u64().expect("the local id") as u32;
        assert_eq!(
            u32::from_le_bytes(expected_block[0..4].try_into().expect("the id")),
            pin_local_id,
            "the recording's block does not carry its own local id"
        );
        expected_block[0..4].copy_from_slice(&local_id.to_le_bytes());
        assert_eq!(block, expected_block, "the terse block");

        // The texture section: the recording's token out for this run's id.
        // The recorded section carries the packet's `u16` total length in
        // front of the `u32`-lengthed payload the terse pair holds; the
        // pair's own `u16` rides the `ObjectData` encode the client test
        // compares.
        let recorded_section = unhex(wire["texture_section_hex"].as_str().expect("the section"));
        let (totlen, payload) = recorded_section.split_at(2);
        assert_eq!(
            u16::from_le_bytes(totlen.try_into().expect("the u16")),
            payload.len() as u16,
            "the recording's section length is not its own payload"
        );
        let expected_section = hex(payload).replace(&hex(token.as_bytes()), &hex(asset.as_bytes()));
        assert_eq!(hex(&texture), expected_section, "the texture section");

        // The asset the frame's store holds.
        let held = frame.dynamic_assets().get(asset).expect("the cached asset");
        assert_eq!(
            held.type_code as i64,
            case["asset"]["type"].as_i64().expect("the type"),
            "the asset type"
        );
        assert!(held.local, "the asset is not local");
        assert_eq!(
            held.temporary,
            case["asset"]["temporary"].as_bool().expect("temporary"),
            "the temporary bit"
        );
        assert_eq!(
            held.creator_id,
            case["asset"]["creator"].as_str().expect("the creator"),
            "the creator"
        );
        assert_eq!(
            held.description,
            case["asset"]["description"]
                .as_str()
                .expect("the description"),
            "the description"
        );
        assert!(
            held.name.starts_with("DynamicImage"),
            "the asset name is {}",
            held.name
        );
        assert!(
            held.data.len() >= 4,
            "the codestream is {} bytes",
            held.data.len()
        );
        assert_eq!(
            hex(&held.data[..4]),
            case["asset"]["data_head_hex"].as_str().expect("the head"),
            "the codestream markers"
        );
    }

    /// Q604 round-three review (check 4): the fetch cap's dynamic arm had a
    /// test that bound the store by hand, and the end-to-end test above reads
    /// the frame's store directly, so dropping the bind from `serve` would
    /// leave every check green while a viewer's fetch for a dynamic texture
    /// fell through to the asset service and answered a miss. This drives the
    /// wiring the way `serve` makes it — the same helper, on a frame
    /// `load_terrain` built — and answers through the cap's public service,
    /// the surface the listener exposes, so the bind the helper makes is what
    /// puts the store where the cap reads it.
    #[tokio::test]
    async fn the_serve_wiring_answers_the_frames_cached_dynamic_asset_through_the_cap() {
        use axum::http::StatusCode;

        use ferroan_client::CapExchange;
        use ferroan_services::Asset;

        let server = Config::parse(
            "[Network]\nbind_ip_address=127.0.0.1\nhttp_listener_port=9000\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\nWorldMapModule=None\n",
        )
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        let frame = load_terrain(&config)
            .await
            .unwrap()
            .expect("load_terrain builds a frame");
        let fetch = Arc::new(FetchCaps::new(&config));
        // The call `serve` makes, on a frame `load_terrain` built.
        wire_dynamic_assets(&fetch, &Some(frame.clone()));
        // An asset the request path would have cached, under an id of this
        // row's own.
        let id = Uuid::from_u128(0x6042);
        frame.dynamic_assets().cache(Asset {
            id,
            name: "DynamicImage1".to_owned(),
            description: "URL image : Local image".to_owned(),
            type_code: 0,
            local: true,
            temporary: true,
            creator_id: Uuid::from_u128(1).to_string(),
            flags: 0,
            data: b"serve-wired-body".to_vec(),
            upload_attempts: 0,
        });
        let answer = fetch.service()(CapExchange {
            name: "GetTexture".to_owned(),
            path: "/texture".to_owned(),
            method: "GET".to_owned(),
            query: format!("texture_id={id}"),
            range: None,
            body: Vec::new(),
            agent_id: Uuid::from_u128(1),
            peer: None,
        })
        .await;
        assert!(answer.handled, "the cap handled the exchange");
        assert_eq!(answer.status, StatusCode::OK);
        assert_eq!(answer.body, b"serve-wired-body");
        assert_eq!(answer.content_type, "image/x-j2c");
    }

    /// A restored animesh root with one known animation sends that
    /// `ObjectAnimation` when the viewer negotiated the capability, and only
    /// the full update when it did not (`LLClientView.cs` 5196–5203, 5685–5727).
    #[tokio::test]
    async fn a_restored_animesh_sends_one_object_animation_when_the_viewer_supports_it() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use ferroan_protocol::msgs::ObjectAnimation;
        use ferroan_protocol::{PacketFlags, parse_packet};
        use ferroan_scene::{ObjectAnimation as StoredAnimation, ObjectStoreKind};

        let dir = ferroan_testkit::TempDir::new("ferroan-object-anim");
        let path = dir.path().join("scene.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let region = uuid::Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let mut groups = ferroan_scene::open_objects(
            &format!("Data Source={};Version=3", path.display()),
            region,
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let known = uuid::Uuid::from_u128(0x0a11);
        let mut armed = false;
        for group in &mut groups {
            let Some(part) = group
                .parts
                .iter_mut()
                .find(|part| part.shape.extra_params.contains(&0x70))
            else {
                continue;
            };
            part.animations = Some(vec![StoredAnimation {
                id: known,
                name: "turn".into(),
                sequence: 41,
            }]);
            armed = true;
            break;
        }
        assert!(armed, "animesh root");
        let frame = TerrainFrame::with_objects(None, std::sync::Arc::new(groups), None).unwrap();
        let part = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| {
                part.animations
                    .as_ref()
                    .is_some_and(|anims| anims.iter().any(|anim| anim.id == known))
            })
            .expect("animated mesh")
            .clone();
        let feed = frame.new_feed();
        let support = std::sync::Arc::new(AtomicBool::new(true));
        let scene = SceneFeed {
            object_animations: std::sync::Arc::clone(&support),
            supports_pbr: std::sync::Arc::new(AtomicBool::new(false)),
            viewer: part.owner_id,
            feed: std::sync::Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };
        feed.offer_full_anim(4, part.local_id);
        let on = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 8);
        assert_eq!(on.animations.len(), 1);
        assert!(!on.full.is_empty());
        let mut wire = vec![PacketFlags::RELIABLE, 0, 0, 0, 1, 0];
        wire.extend_from_slice(&on.animations[0]);
        let message = parse_packet(&wire)
            .unwrap()
            .decode::<ObjectAnimation>()
            .unwrap();
        assert_eq!(message.sender.id, part.uuid);
        assert_eq!(message.animation_list.len(), 1);
        assert_eq!(message.animation_list[0].anim_id, known);
        assert_eq!(message.animation_list[0].anim_sequence_id, 41);

        support.store(false, Ordering::Release);
        feed.offer_full_anim(4, part.local_id);
        let off = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 8);
        assert!(off.animations.is_empty());
        assert!(!off.full.is_empty());
    }

    /// A queued animation whose root no longer has the mesh-flags entry still
    /// sends the full update and skips `ObjectAnimation` (`LLClientView.cs`
    /// 5698–5700). `offer_full_anim` does not repeat the schedule-time check.
    #[tokio::test]
    async fn a_queued_animation_without_the_root_mesh_entry_sends_no_packet() {
        use std::sync::atomic::AtomicBool;

        use ferroan_scene::{ObjectAnimation as StoredAnimation, ObjectStoreKind};

        let dir = ferroan_testkit::TempDir::new("ferroan-object-anim-stale");
        let path = dir.path().join("scene.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let region = uuid::Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let mut groups = ferroan_scene::open_objects(
            &format!("Data Source={};Version=3", path.display()),
            region,
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let known = uuid::Uuid::from_u128(0x0b22);
        let mut armed = false;
        for group in &mut groups {
            let root = &mut group.parts[0];
            if root.shape.extra_params.contains(&0x70) {
                continue;
            }
            root.animations = Some(vec![StoredAnimation {
                id: known,
                name: "turn".into(),
                sequence: 41,
            }]);
            armed = true;
            break;
        }
        assert!(armed, "plain root");
        let frame = TerrainFrame::with_objects(None, std::sync::Arc::new(groups), None).unwrap();
        let part = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| {
                part.animations
                    .as_ref()
                    .is_some_and(|anims| anims.iter().any(|anim| anim.id == known))
            })
            .expect("queued animation")
            .clone();
        assert!(
            !part.shape.extra_params.contains(&0x70),
            "root still has the mesh-flags entry"
        );
        let feed = frame.new_feed();
        let scene = SceneFeed {
            object_animations: std::sync::Arc::new(AtomicBool::new(true)),
            supports_pbr: std::sync::Arc::new(AtomicBool::new(false)),
            viewer: part.owner_id,
            feed: std::sync::Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };
        feed.offer_full_anim(4, part.local_id);
        let sent = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 8);
        assert!(sent.animations.is_empty());
        assert!(!sent.full.is_empty());
    }

    /// One ordinary full update with one animation and no root mesh entry costs
    /// 212 bytes (18 + 150 + 44). A 169-byte budget therefore takes that part
    /// and leaves the next one queued (`LLClientView.cs` 5037, 5196–5203,
    /// 5309–5321, 5698–5700). The suppressed packet is not refunded.
    #[tokio::test]
    async fn a_missing_root_mesh_entry_still_reserves_one_animation_on_a_169_byte_budget() {
        use std::sync::atomic::AtomicBool;

        use ferroan_protocol::msgs::ObjectUpdate;
        use ferroan_protocol::parse_packet;
        use ferroan_scene::terse::ViewerUpdate;
        use ferroan_scene::{ObjectAnimation as StoredAnimation, ObjectStoreKind};

        let dir = ferroan_testkit::TempDir::new("ferroan-object-anim-budget");
        let path = dir.path().join("scene.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let region = uuid::Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let mut groups = ferroan_scene::open_objects(
            &format!("Data Source={};Version=3", path.display()),
            region,
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let known = uuid::Uuid::from_u128(0x0c33);
        let mut armed = false;
        for group in &mut groups {
            let root = &mut group.parts[0];
            if root.shape.extra_params.contains(&0x70) || matches!(root.shape.pcode, 95 | 111 | 255)
            {
                continue;
            }
            root.animations = Some(vec![StoredAnimation {
                id: known,
                name: "turn".into(),
                sequence: 41,
            }]);
            armed = true;
            break;
        }
        assert!(armed, "ordinary root");
        let frame = TerrainFrame::with_objects(None, std::sync::Arc::new(groups), None).unwrap();
        let stored = frame.stored_groups();
        let first = stored
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| {
                part.animations
                    .as_ref()
                    .is_some_and(|anims| anims.iter().any(|anim| anim.id == known))
            })
            .expect("queued animation")
            .clone();
        assert!(
            !first.shape.extra_params.contains(&0x70),
            "root still has the mesh-flags entry"
        );
        assert!(
            !matches!(first.shape.pcode, 95 | 111 | 255),
            "a tree costs 70 and would not cross 169"
        );
        let second = stored
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| part.local_id != first.local_id)
            .expect("second part")
            .clone();
        let feed = frame.new_feed();
        let scene = SceneFeed {
            object_animations: std::sync::Arc::new(AtomicBool::new(true)),
            supports_pbr: std::sync::Arc::new(AtomicBool::new(false)),
            viewer: first.owner_id,
            feed: std::sync::Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };
        feed.offer_full_anim(4, first.local_id);
        feed.offer_full(4, second.local_id);
        let sent = ferroan_client::TaskBatch::drain(&scene, 0, 169, 8);
        assert!(sent.animations.is_empty());
        let mut sent_ids = Vec::new();
        for body in &sent.full {
            let mut wire = vec![0xc0, 0, 0, 0, 1, 0];
            wire.extend_from_slice(body);
            let packet = parse_packet(&wire)
                .unwrap()
                .decode::<ObjectUpdate>()
                .unwrap();
            sent_ids.extend(packet.object_data.iter().map(|block| block.id));
        }
        assert_eq!(sent_ids, vec![first.local_id]);
        let Some(ViewerUpdate::Full { part: waiting, .. }) = feed.take_update() else {
            panic!("the 169-byte budget drained the second part");
        };
        assert_eq!(waiting.local_id, second.local_id);
        assert!(feed.take_update().is_none());
    }

    /// An animations-only word (Q477: a script's start or stop landing on a
    /// part whose group is no attachment) sends its `ObjectAnimation` and no
    /// entity update at all: the pin's `SendEntityUpdate` masks a word with
    /// no full-update bit to None (`LLClientView.cs` 5239-5244), so the block
    /// never rides, while the dequeue reservation and the packet do
    /// (5196-5203, 5685-5727). A viewer that never negotiated the capability
    /// takes the word and sends nothing (`LLClientView.cs` 5196-5203).
    #[tokio::test]
    async fn an_animation_only_word_sends_the_packet_and_no_entity_update() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use ferroan_protocol::msgs::ObjectAnimation;
        use ferroan_protocol::{PacketFlags, parse_packet};
        use ferroan_scene::{ObjectAnimation as StoredAnimation, ObjectStoreKind};

        let dir = ferroan_testkit::TempDir::new("ferroan-anim-only");
        let path = dir.path().join("scene.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let region = uuid::Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let mut groups = ferroan_scene::open_objects(
            &format!("Data Source={};Version=3", path.display()),
            region,
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let known = uuid::Uuid::from_u128(0x0d44);
        let mut armed = false;
        for group in &mut groups {
            let Some(part) = group
                .parts
                .iter_mut()
                .find(|part| part.shape.extra_params.contains(&0x70))
            else {
                continue;
            };
            part.animations = Some(vec![StoredAnimation {
                id: known,
                name: "turn".into(),
                sequence: 41,
            }]);
            armed = true;
            break;
        }
        assert!(armed, "animesh root");
        let frame = TerrainFrame::with_objects(None, std::sync::Arc::new(groups), None).unwrap();
        let part = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .find(|part| {
                part.animations
                    .as_ref()
                    .is_some_and(|anims| anims.iter().any(|anim| anim.id == known))
            })
            .expect("animated mesh")
            .clone();
        let feed = frame.new_feed();
        let support = std::sync::Arc::new(AtomicBool::new(true));
        let scene = SceneFeed {
            object_animations: std::sync::Arc::clone(&support),
            supports_pbr: std::sync::Arc::new(AtomicBool::new(false)),
            viewer: part.owner_id,
            feed: std::sync::Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };
        feed.offer_animation(4, part.local_id);
        let on = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 8);
        // The packet, with the part as its sender and the entry's own id and
        // sequence.
        assert_eq!(on.animations.len(), 1);
        let mut wire = vec![PacketFlags::RELIABLE, 0, 0, 0, 1, 0];
        wire.extend_from_slice(&on.animations[0]);
        let message = parse_packet(&wire)
            .unwrap()
            .decode::<ObjectAnimation>()
            .unwrap();
        assert_eq!(message.sender.id, part.uuid);
        assert_eq!(message.animation_list.len(), 1);
        assert_eq!(message.animation_list[0].anim_id, known);
        assert_eq!(message.animation_list[0].anim_sequence_id, 41);
        // And no entity update: neither the full list nor the compressed one
        // holds anything — the animations-only word rides alone.
        assert!(
            on.full.is_empty(),
            "an animations-only word sent a full update"
        );
        assert!(
            on.compressed.is_empty(),
            "an animations-only word sent a compressed update"
        );

        // The viewer that never negotiated the capability takes the word and
        // sends nothing, reservation and packet both.
        support.store(false, Ordering::Release);
        feed.offer_animation(4, part.local_id);
        let off = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 8);
        assert!(off.animations.is_empty());
        assert!(off.full.is_empty());
        assert!(off.compressed.is_empty());
        assert!(
            !feed.has_updates(),
            "the unsupported viewer's word stayed queued"
        );
    }

    /// The dequeue reservation on an animations-only word (Q477): the same
    /// `24 + 20 * count` the full and compressed pushes charge, taken at the
    /// dequeue before the packet is chosen. A 44-byte budget — exactly one
    /// one-animation reservation — therefore takes one of two queued
    /// animations-only words and leaves the other queued, and the two passes
    /// together send exactly the one packet the mesh-flags entry allows.
    /// Without the reservation both words would leave in the first pass.
    #[tokio::test]
    async fn an_animation_only_reservation_is_charged_at_dequeue() {
        use std::sync::atomic::AtomicBool;

        use ferroan_scene::{ObjectAnimation as StoredAnimation, ObjectStoreKind};

        let dir = ferroan_testkit::TempDir::new("ferroan-anim-only-budget");
        let path = dir.path().join("scene.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let region = uuid::Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let mut groups = ferroan_scene::open_objects(
            &format!("Data Source={};Version=3", path.display()),
            region,
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let known = uuid::Uuid::from_u128(0x0e55);
        // One animesh root and one ordinary root: whichever leaves first, the
        // mesh-flags entry decides only whether that pass carries a packet,
        // and the reservation is charged either way.
        let mut meshed = false;
        let mut plain = false;
        for group in &mut groups {
            for part in group.parts.iter_mut() {
                if matches!(part.shape.pcode, 95 | 111 | 255) {
                    continue;
                }
                let is_mesh = part.shape.extra_params.contains(&0x70);
                if (is_mesh && meshed) || (!is_mesh && plain) {
                    continue;
                }
                part.animations = Some(vec![StoredAnimation {
                    id: known,
                    name: "turn".into(),
                    sequence: 41,
                }]);
                if is_mesh {
                    meshed = true;
                } else {
                    plain = true;
                }
                if meshed && plain {
                    break;
                }
            }
            if meshed && plain {
                break;
            }
        }
        assert!(meshed && plain, "an animesh root and an ordinary root");
        let frame = TerrainFrame::with_objects(None, std::sync::Arc::new(groups), None).unwrap();
        let parts: Vec<_> = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .filter(|part| {
                part.animations
                    .as_ref()
                    .is_some_and(|anims| anims.iter().any(|anim| anim.id == known))
            })
            .cloned()
            .collect();
        assert_eq!(parts.len(), 2, "both armed roots are live");
        let feed = frame.new_feed();
        let scene = SceneFeed {
            object_animations: std::sync::Arc::new(AtomicBool::new(true)),
            supports_pbr: std::sync::Arc::new(AtomicBool::new(false)),
            viewer: parts[0].owner_id,
            feed: std::sync::Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };
        for part in &parts {
            feed.offer_animation(4, part.local_id);
        }
        // The first pass: one reservation fits, so exactly one word leaves —
        // the other waits, which is the reservation's proof.
        let first = ferroan_client::TaskBatch::drain(&scene, 0, 44, 8);
        assert!(
            first.animations.len() <= 1,
            "the 44-byte budget drained both animations-only words"
        );
        assert!(first.full.is_empty());
        assert!(first.compressed.is_empty());
        assert!(
            feed.has_updates(),
            "the second animations-only word left with the first"
        );
        // The second pass takes the rest, and the two passes together carry
        // exactly the one packet the mesh-flags entry allows.
        let second = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 8);
        assert!(second.full.is_empty());
        assert!(second.compressed.is_empty());
        assert_eq!(
            first.animations.len() + second.animations.len(),
            1,
            "the two passes did not carry exactly one ObjectAnimation"
        );
        assert!(!feed.has_updates());
    }

    /// A root without the mesh-flags entry still reserves the animation at
    /// the dequeue and sends no packet (Q477, `LLClientView.cs` 5196-5203,
    /// then 5698-5700): with two queued animations-only words on two such
    /// roots, a 44-byte budget takes exactly one — the reservation, charged
    /// with the packet suppressed — and leaves the other queued.
    #[tokio::test]
    async fn a_root_without_the_mesh_entry_reserves_the_animation_and_sends_no_packet() {
        use std::sync::atomic::AtomicBool;

        use ferroan_scene::{ObjectAnimation as StoredAnimation, ObjectStoreKind};

        let dir = ferroan_testkit::TempDir::new("ferroan-anim-only-no-mesh");
        let path = dir.path().join("scene.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let region = uuid::Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let mut groups = ferroan_scene::open_objects(
            &format!("Data Source={};Version=3", path.display()),
            region,
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let known = uuid::Uuid::from_u128(0x0a77);
        // Two ordinary roots: the frame's allocator gives the parts their
        // local ids, so the armed pair is found frame-side by the animation
        // it carries, the way the reservation test above finds its pair.
        let mut armed = 0;
        for group in &mut groups {
            for part in group.parts.iter_mut() {
                if part.shape.extra_params.contains(&0x70)
                    || matches!(part.shape.pcode, 95 | 111 | 255)
                {
                    continue;
                }
                part.animations = Some(vec![StoredAnimation {
                    id: known,
                    name: "turn".into(),
                    sequence: 41,
                }]);
                armed += 1;
                if armed == 2 {
                    break;
                }
            }
            if armed == 2 {
                break;
            }
        }
        assert_eq!(armed, 2, "two plain roots");
        let frame = TerrainFrame::with_objects(None, std::sync::Arc::new(groups), None).unwrap();
        let parts: Vec<_> = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .filter(|part| {
                part.animations
                    .as_ref()
                    .is_some_and(|anims| anims.iter().any(|anim| anim.id == known))
            })
            .cloned()
            .collect();
        assert_eq!(parts.len(), 2, "both armed roots are live");
        for part in &parts {
            assert!(
                !part.shape.extra_params.contains(&0x70),
                "an armed root still has the mesh-flags entry"
            );
        }
        let feed = frame.new_feed();
        let scene = SceneFeed {
            object_animations: std::sync::Arc::new(AtomicBool::new(true)),
            supports_pbr: std::sync::Arc::new(AtomicBool::new(false)),
            viewer: parts[0].owner_id,
            feed: std::sync::Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };
        for part in &parts {
            feed.offer_animation(4, part.local_id);
        }
        let sent = ferroan_client::TaskBatch::drain(&scene, 0, 44, 8);
        // No packet on either root — the mesh-flags gate suppresses it — but
        // the reservation was charged: one word left the queue, the other
        // waits, and a budget that took both would prove no reservation.
        assert!(sent.animations.is_empty());
        assert!(sent.full.is_empty());
        assert!(sent.compressed.is_empty());
        assert!(
            feed.has_updates(),
            "the suppressed packet's reservation was not charged"
        );
    }

    /// The zero-count half of a landed stop's wire path (Q477): the pin's
    /// `RemoveAnimation` empties the dictionaries and leaves them non-null
    /// (`SceneObjectPart.cs` 6042-6076), so the part still schedules — the
    /// bit's strip runs only for a null collection (3471-3482) — the
    /// dequeue still charges `24 + 20 * 0` (`LLClientView.cs`
    /// 5196-5203) and the `ObjectAnimation` packet still goes out with its
    /// count byte zero (5684-5727, over `GetAnimations`' 0 for the empty
    /// dictionary, 6096-6115). The frame test
    /// `stopping_the_last_animation_offers_the_word_with_the_emptied_collection`
    /// proves a landed stop leaves the part in the state armed here — the
    /// emptied collection materialized, the animations-only word offered
    /// with a zero count — and the stored scene's
    /// `stop_of_a_part_that_plays_nothing_is_false` pins the
    /// materialization; this is the drain half. A 24-byte budget takes
    /// exactly one of the two queued zero-count words — the reservation,
    /// charged at the dequeue; a drain that skipped it for an empty
    /// collection would take both — and the two passes together carry
    /// exactly the one zero-entry packet the mesh-flags entry allows, with
    /// no entity update on either pass.
    #[tokio::test]
    async fn the_emptied_collection_still_charges_the_reservation_and_sends_the_zero_count_packet()
    {
        use std::sync::atomic::AtomicBool;

        use ferroan_protocol::msgs::ObjectAnimation;
        use ferroan_protocol::{PacketFlags, parse_packet};
        use ferroan_scene::ObjectStoreKind;

        let dir = ferroan_testkit::TempDir::new("ferroan-anim-zero-count");
        let path = dir.path().join("scene.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/prim-updates/scene.db"),
            &path,
        )
        .unwrap();
        let region = uuid::Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let mut groups = ferroan_scene::open_objects(
            &format!("Data Source={};Version=3", path.display()),
            region,
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        // One animesh root and one ordinary root, both carrying the state a
        // landed stop of the last animation leaves: the collection emptied
        // and materialized, never nulled.
        let mut mesh_uuid = None;
        let mut plain_uuid = None;
        for group in &mut groups {
            for part in group.parts.iter_mut() {
                if matches!(part.shape.pcode, 95 | 111 | 255) {
                    continue;
                }
                let is_mesh = part.shape.extra_params.contains(&0x70);
                if (is_mesh && mesh_uuid.is_some()) || (!is_mesh && plain_uuid.is_some()) {
                    continue;
                }
                part.animations = Some(Vec::new());
                if is_mesh {
                    mesh_uuid = Some(part.uuid);
                } else {
                    plain_uuid = Some(part.uuid);
                }
                if mesh_uuid.is_some() && plain_uuid.is_some() {
                    break;
                }
            }
            if mesh_uuid.is_some() && plain_uuid.is_some() {
                break;
            }
        }
        let (Some(mesh_uuid), Some(plain_uuid)) = (mesh_uuid, plain_uuid) else {
            panic!("no animesh root and no ordinary root to arm");
        };
        let frame = TerrainFrame::with_objects(None, std::sync::Arc::new(groups), None).unwrap();
        let parts: Vec<_> = frame
            .stored_groups()
            .iter()
            .flat_map(|group| group.parts.iter())
            .filter(|part| part.uuid == mesh_uuid || part.uuid == plain_uuid)
            .cloned()
            .collect();
        assert_eq!(parts.len(), 2, "both armed roots are live");
        for part in &parts {
            assert_eq!(
                part.animations.as_deref(),
                Some(&[][..]),
                "the armed root did not keep the emptied collection"
            );
        }
        let mesh = parts
            .iter()
            .find(|part| part.uuid == mesh_uuid)
            .expect("the mesh root");
        let feed = frame.new_feed();
        let scene = SceneFeed {
            object_animations: std::sync::Arc::new(AtomicBool::new(true)),
            supports_pbr: std::sync::Arc::new(AtomicBool::new(false)),
            viewer: mesh.owner_id,
            feed: std::sync::Arc::clone(&feed),
            region_handle: 0,
            events: None,
            viewer_objects_cache: false,
        };
        for part in &parts {
            feed.offer_animation(4, part.local_id);
        }
        // The first pass: the zero-count reservation is 24 bytes, so exactly
        // one of the two queued words leaves — the other waits, which is the
        // charge's proof.
        let first = ferroan_client::TaskBatch::drain(&scene, 0, 24, 8);
        assert!(first.full.is_empty());
        assert!(first.compressed.is_empty());
        assert!(first.animations.len() <= 1);
        assert!(
            feed.has_updates(),
            "the 24-byte zero-count reservation was not charged"
        );
        // The second pass takes the rest, and the two passes together carry
        // exactly the one packet the mesh-flags entry allows: the zero-entry
        // `ObjectAnimation` of the emptied collection, from the mesh root.
        let second = ferroan_client::TaskBatch::drain(&scene, 0, 10_000, 8);
        assert!(second.full.is_empty());
        assert!(second.compressed.is_empty());
        let mut bodies = first.animations;
        bodies.extend(second.animations);
        assert_eq!(
            bodies.len(),
            1,
            "the two passes did not carry exactly one zero-entry packet"
        );
        let mut wire = vec![PacketFlags::RELIABLE, 0, 0, 0, 1, 0];
        wire.extend_from_slice(&bodies[0]);
        let message = parse_packet(&wire)
            .unwrap()
            .decode::<ObjectAnimation>()
            .unwrap();
        assert_eq!(
            message.sender.id, mesh_uuid,
            "the zero-entry packet's sender is not the mesh root"
        );
        assert!(
            message.animation_list.is_empty(),
            "the packet carried entries for the emptied collection"
        );
        assert!(!feed.has_updates());
    }

    async fn elapse(duration: Duration) {
        tokio::time::pause();
        tokio::time::advance(duration).await;
        tokio::time::resume();
    }

    struct Harness {
        state: SimulationState,
        base: String,
        udp: SocketAddr,
        requests: Arc<Mutex<Vec<FieldMap>>>,
        presence_missing: Arc<std::sync::atomic::AtomicBool>,
        fail_presence_logout: Arc<std::sync::atomic::AtomicBool>,
        hold_next_logout: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
        sessions: Arc<Mutex<std::collections::HashSet<String>>>,
        online: Arc<std::sync::atomic::AtomicBool>,
        stop: Option<watch::Sender<bool>>,
        running: Option<tokio::task::JoinHandle<Result<(), GridError>>>,
        tasks: Vec<tokio::task::AbortHandle>,
        started: Arc<StartGate>,
        users: Arc<Mutex<std::collections::HashMap<String, String>>>,
        account_hits: Arc<std::sync::atomic::AtomicUsize>,
        // The (260) write queue's receiver, kept so the routing test can read
        // the job the dispatch closure queued. No other test sends a write, so
        // every other harness's queue stays empty and never fills.
        region_inbox: mpsc::Receiver<ferroan_region::region_info_write::RegionWriteJob>,
    }
    impl Drop for Harness {
        fn drop(&mut self) {
            for task in &self.tasks {
                task.abort();
            }
        }
    }
    impl Harness {
        async fn new(short_timeout: bool, fail_grid_user: bool) -> Self {
            Self::with_arrival_control(short_timeout, fail_grid_user, false, None).await
        }

        async fn with_arrival_control(
            short_timeout: bool,
            fail_grid_user: bool,
            fail_arrival: bool,
            report_gate: Option<Arc<tokio::sync::Semaphore>>,
        ) -> Self {
            Self::with_settings(
                short_timeout,
                fail_grid_user,
                fail_arrival,
                report_gate,
                Duration::from_secs(120),
            )
            .await
        }

        async fn with_settings(
            short_timeout: bool,
            fail_grid_user: bool,
            fail_arrival: bool,
            report_gate: Option<Arc<tokio::sync::Semaphore>>,
            login_wait: Duration,
        ) -> Self {
            Self::with_scene(
                short_timeout,
                fail_grid_user,
                fail_arrival,
                report_gate,
                login_wait,
                None,
                false,
            )
            .await
        }

        /// The god-account harness: grid gods allowed with `automatic_gods`
        /// and the account service answering level 200 for every agent, as
        /// the attach path's viewer-god fetch expects.
        async fn with_god_account(scene: Option<Arc<TerrainFrame>>) -> Self {
            Self::with_scene(
                false,
                false,
                false,
                None,
                Duration::from_secs(120),
                scene,
                true,
            )
            .await
        }

        async fn with_scene(
            short_timeout: bool,
            fail_grid_user: bool,
            fail_arrival: bool,
            report_gate: Option<Arc<tokio::sync::Semaphore>>,
            login_wait: Duration,
            scene: Option<Arc<TerrainFrame>>,
            god_account: bool,
        ) -> Self {
            Self::with_scene_and_settings(
                short_timeout,
                fail_grid_user,
                fail_arrival,
                report_gate,
                login_wait,
                scene,
                god_account,
                String::new(),
            )
            .await
        }

        /// The Hypergrid arrival harness (Q756): the connector's load gate
        /// open, the offline module selected against `offline_url`, and
        /// whatever scene frame the arrival wiring reads its seat from.
        async fn with_hg_arrival(scene: Option<Arc<TerrainFrame>>, offline_url: String) -> Self {
            Self::with_scene_and_settings(
                false,
                false,
                false,
                None,
                Duration::from_secs(120),
                scene,
                false,
                format!(
                    "[Groups]\nEnabled=true\nServicesConnectorModule=Groups HG Service Connector\n[Messaging]\nOfflineMessageModule=Offline Message Module V2\nOfflineMessageURL={offline_url}\n"
                ),
            )
            .await
        }

        /// The commands-module-absent harness (Q741): the region config names
        /// `[Modules] Setup_SceneCommandsModule=disabled`, the one word
        /// `RegionModulesControllerPlugin.cs` 352-356 skips a non-shared
        /// module on, so `RegionConfig::scene_commands_module` is false and the
        /// login-scene closure hands `set_region_debug` a false
        /// `commands_present`. A stock region names no key and loads the
        /// module, which is what every other harness here runs.
        async fn with_commands_module_disabled(scene: Option<Arc<TerrainFrame>>) -> Self {
            Self::with_scene_and_settings(
                false,
                false,
                false,
                None,
                Duration::from_secs(120),
                scene,
                false,
                "[Modules]\nSetup_SceneCommandsModule=disabled\n".to_string(),
            )
            .await
        }

        /// [`Harness::with_scene`] with ini sections appended after the god
        /// settings, for a test whose wiring reads keys the fixed ini does not
        /// carry.
        #[allow(clippy::too_many_arguments)]
        async fn with_scene_and_settings(
            short_timeout: bool,
            fail_grid_user: bool,
            fail_arrival: bool,
            report_gate: Option<Arc<tokio::sync::Semaphore>>,
            login_wait: Duration,
            scene: Option<Arc<TerrainFrame>>,
            god_account: bool,
            extra_settings: String,
        ) -> Self {
            let requests = Arc::new(Mutex::new(Vec::new()));
            let seen = requests.clone();
            let presence_missing = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let missing = presence_missing.clone();
            let sessions = Arc::new(Mutex::new(std::collections::HashSet::new()));
            let service_sessions = sessions.clone();
            let online = Arc::new(std::sync::atomic::AtomicBool::new(true));
            let service_online = online.clone();
            let fail_presence_logout = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let fail_logout = fail_presence_logout.clone();
            let hold_next_logout = Arc::new(Mutex::new(None::<oneshot::Receiver<()>>));
            let logout_gate = Arc::clone(&hold_next_logout);
            let users = Arc::new(Mutex::new(std::collections::HashMap::new()));
            let service_users = users.clone();
            let account_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let service_hits = account_hits.clone();
            let app = axum::Router::new().fallback(move |body: String| {
                let fields = ferroan_http::parse_query_string(&body).unwrap();
                let method = match &fields["METHOD"] { Field::Str(s) => s.clone(), _ => panic!() };
                let session = match fields.get("SessionID") { Some(Field::Str(s)) => s.clone(), _ => String::new() };
                seen.lock().unwrap().push(fields);
                let report_gate = report_gate.clone();
                let hold = if method == "logout" { logout_gate.lock().unwrap().take() } else { None };
                let missing = missing.clone();
                let sessions = service_sessions.clone();
                let online = service_online.clone();
                let fail_logout = fail_logout.clone();
                let users = service_users.clone();
                let service_hits = service_hits.clone();
                async move {
                    if let Some(release) = hold { let _ = release.await; }
                    if method == "report" && let Some(gate) = report_gate {
                        gate.acquire_owned().await.unwrap().forget();
                    }
                    if method == "logout" { sessions.lock().unwrap().remove(&session); }
                    if method == "loggedout" && !fail_grid_user { online.store(false, std::sync::atomic::Ordering::Relaxed); }
                    if method == "getagent" && (missing.load(std::sync::atomic::Ordering::Relaxed) || !sessions.lock().unwrap().contains(&session)) {
                        "<ServerResponse><result>null</result></ServerResponse>".to_string()
                    } else if method == "getagent" {
                        let user = users.lock().unwrap().get(&session).cloned().unwrap_or_else(|| {
                            "00000000-0000-4000-8000-000000000001".to_string()
                        });
                        format!("<ServerResponse><result type=\"List\"><UserID>{user}</UserID><RegionID>00000000-0000-0000-0000-000000000000</RegionID></result></ServerResponse>")
                    } else if method == "getgriduserinfo" {
                        "<ServerResponse><result type=\"List\"><Online>True</Online><LastRegionID>00000000-0000-4000-8000-000000000900</LastRegionID><LastPosition>&lt;1, 2, 3&gt;</LastPosition><LastLookAt>&lt;0, 1, 0&gt;</LastLookAt></result></ServerResponse>".to_string()
                    } else if method == "getaccount" {
                        service_hits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        "<ServerResponse><result type=\"List\"><UserLevel>200</UserLevel></result></ServerResponse>".to_string()
                    } else if (method == "logout" && fail_logout.load(std::sync::atomic::Ordering::Relaxed))
                        || (fail_grid_user && method == "loggedout")
                        || (fail_arrival && matches!(method.as_str(), "report" | "setposition"))
                    {
                        "<ServerResponse><result>Failure</result></ServerResponse>".to_string()
                    } else {
                        "<ServerResponse><result>Success</result></ServerResponse>".to_string()
                    }
                }
            });
            let mock = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let service = format!("http://{}", mock.local_addr().unwrap());
            let mock = tokio::spawn(async move { axum::serve(mock, app).await.unwrap() });
            let god_settings = if god_account {
                format!(
                    "[Permissions]\nallow_grid_gods=true\nautomatic_gods=true\n[UserAccountService]\nUserAccountServerURI={service}\n"
                )
            } else {
                String::new()
            };
            let config = Config::parse(&format!(
                "[Network]\nhttp_listener_port=9000\nbind_ip_address=127.0.0.1\n[GridService]\nGridServerURI={service}\n[PresenceService]\nPresenceServerURI={service}\n[GridUserService]\nGridUserServerURI={service}\n[Map]\nGenerateMaptiles=false\n[Estates]\nDefaultEstateOwnerUUID=00000000-0000-4000-8000-000000000001\n{god_settings}{extra_settings}"
            )).unwrap();
            let regions = Config::parse("[Fixture Region]\nRegionUUID=00000000-0000-4000-8000-000000000002\nLocation=1000,1000\nInternalAddress=127.0.0.1\nInternalPort=9000\nExternalHostName=127.0.0.1\n").unwrap();
            let mut config = RegionConfig::from_configs(&config, &regions).unwrap();
            config.login_connect_wait = login_wait;
            config.resolve_control_plane().await.unwrap();
            if short_timeout {
                config.circuit_timing.ack_timeout = Duration::from_millis(20);
            }
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let caps = CapsRegistry::new(&base).unwrap();
            let (sender, agents) = mpsc::channel(1);
            let started = StartGate::new();
            let mut state = SimulationState::new(&config, caps.clone(), sender.clone());
            if let Some(frame) = &scene {
                state.keep_scene(Arc::clone(frame));
            }
            let circuit = CircuitServer::bind()
                .await
                .unwrap()
                .with_timing(config.circuit_timing)
                .unwrap()
                .with_throttle(config.circuit_throttle);
            state.bind_circuit(circuit.clone());
            let app = state.clone().router().merge(caps.router());
            let http = tokio::spawn(async move {
                axum::serve(
                    listener,
                    app.into_make_service_with_connect_info::<SocketAddr>(),
                )
                .await
                .unwrap()
            });
            let (stop, stopped) = watch::channel(false);
            let udp = circuit.local_addr().unwrap();
            let hop = HopEnv::from_region(&config, caps.clone(), HopPresence::live(state.clone()));
            // The harness runs no write worker: the receiver stays in the
            // harness, unread, so a setregioninfo write finds a queue that is
            // open and never drained. The routing test reads it.
            let (region_writes, region_inbox) =
                mpsc::channel(ferroan_region::region_info_write::WRITE_QUEUE);
            let running = tokio::spawn(dispatch_circuits(
                circuit,
                config,
                scene,
                agents,
                stopped,
                Arc::clone(&started),
                hop,
                state.staff_gate(),
                region_writes,
                caps.clone(),
            ));
            let tasks = vec![
                mock.abort_handle(),
                http.abort_handle(),
                running.abort_handle(),
            ];
            Self {
                state,
                base,
                udp,
                requests,
                presence_missing,
                fail_presence_logout,
                hold_next_logout,
                sessions,
                online,
                stop: Some(stop),
                running: Some(running),
                tasks,
                started,
                users,
                account_hits,
                region_inbox,
            }
        }

        async fn admit(&self, replacement: bool, same_session: bool) -> CircuitExpect {
            let started = self.started.count.load(Ordering::Acquire);
            let expect = self.submit_login(replacement, same_session).await;
            tokio::time::timeout(Duration::from_secs(2), async {
                while self.started.count.load(Ordering::Acquire) == started {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            expect
        }

        async fn submit_login(&self, replacement: bool, same_session: bool) -> CircuitExpect {
            let mut body: Value = serde_json::from_str(include_str!(
                "../../../fixtures/region-login/create-agent.request.json"
            ))
            .unwrap();
            if replacement {
                body["caps_path"] = json!(Uuid::from_u128(10).to_string());
                body["circuit_code"] = json!("2");
                if !same_session {
                    body["session_id"] = json!(Uuid::from_u128(11).to_string());
                }
            }
            let session_id = body["session_id"].as_str().unwrap().to_owned();
            let agent_id = body["agent_id"].as_str().unwrap().to_owned();
            self.sessions.lock().unwrap().insert(session_id.clone());
            self.users.lock().unwrap().insert(session_id, agent_id);
            self.online
                .store(true, std::sync::atomic::Ordering::Relaxed);
            let response = reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap()
                .post(format!(
                    "{}/agent/{}/",
                    self.base,
                    body["agent_id"].as_str().unwrap()
                ))
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .unwrap();
            assert!(response.status().is_success());
            let value: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
            assert_eq!(value["success"], true);
            CircuitExpect {
                agent_id: body["agent_id"].as_str().unwrap().parse().unwrap(),
                session_id: body["session_id"].as_str().unwrap().parse().unwrap(),
                circuit_code: body["circuit_code"].as_str().unwrap().parse().unwrap(),
                region_id: "00000000-0000-4000-8000-000000000002".parse().unwrap(),
            }
        }

        async fn admit_other(&self) -> CircuitExpect {
            let mut body: Value = serde_json::from_str(include_str!(
                "../../../fixtures/region-login/create-agent.request.json"
            ))
            .unwrap();
            body["agent_id"] = json!(Uuid::from_u128(20).to_string());
            body["session_id"] = json!(Uuid::from_u128(21).to_string());
            body["secure_session_id"] = json!(Uuid::from_u128(22).to_string());
            body["circuit_code"] = json!("7");
            body["caps_path"] = json!(Uuid::from_u128(23).to_string());
            body["first_name"] = json!("Other");
            body["last_name"] = json!("Resident");
            let session_id = body["session_id"].as_str().unwrap().to_owned();
            let agent_id = body["agent_id"].as_str().unwrap().to_owned();
            self.sessions.lock().unwrap().insert(session_id.clone());
            self.users.lock().unwrap().insert(session_id, agent_id);
            self.online
                .store(true, std::sync::atomic::Ordering::Relaxed);
            let started = self.started.count.load(Ordering::Acquire);
            let response = reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap()
                .post(format!(
                    "{}/agent/{}/",
                    self.base,
                    body["agent_id"].as_str().unwrap()
                ))
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .unwrap();
            assert!(response.status().is_success());
            let value: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
            assert_eq!(value["success"], true, "{value}");
            tokio::time::timeout(Duration::from_secs(2), async {
                while self.started.count.load(Ordering::Acquire) == started {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            CircuitExpect {
                agent_id: body["agent_id"].as_str().unwrap().parse().unwrap(),
                session_id: body["session_id"].as_str().unwrap().parse().unwrap(),
                circuit_code: body["circuit_code"].as_str().unwrap().parse().unwrap(),
                region_id: "00000000-0000-4000-8000-000000000002".parse().unwrap(),
            }
        }

        async fn admit_child(&self) -> CircuitExpect {
            let mut body: Value = serde_json::from_str(include_str!(
                "../../../fixtures/region-login/create-agent.request.json"
            ))
            .unwrap();
            body["child"] = json!(true);
            body["teleport_flags"] = json!("16");
            body["caps_path"] = json!(Uuid::from_u128(30).to_string());
            let session_id = body["session_id"].as_str().unwrap().to_owned();
            let agent_id = body["agent_id"].as_str().unwrap().to_owned();
            self.sessions.lock().unwrap().insert(session_id.clone());
            self.users.lock().unwrap().insert(session_id, agent_id);
            self.online
                .store(true, std::sync::atomic::Ordering::Relaxed);
            let started = self.started.count.load(Ordering::Acquire);
            let response = reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap()
                .post(format!(
                    "{}/agent/{}/",
                    self.base,
                    body["agent_id"].as_str().unwrap()
                ))
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .unwrap();
            assert!(response.status().is_success(), "{}", response.status());
            let value: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
            assert_eq!(value["success"], true, "{value}");
            tokio::time::timeout(Duration::from_secs(2), async {
                while self.started.count.load(Ordering::Acquire) == started {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            CircuitExpect {
                agent_id: body["agent_id"].as_str().unwrap().parse().unwrap(),
                session_id: body["session_id"].as_str().unwrap().parse().unwrap(),
                circuit_code: body["circuit_code"].as_str().unwrap().parse().unwrap(),
                region_id: "00000000-0000-4000-8000-000000000002".parse().unwrap(),
            }
        }

        /// The Hypergrid visitor (Q756): the fixture's login with the
        /// `ViaHGLogin` bit added to the teleport word
        /// (`Constants.cs` 152), the bit the connector's circuit test reads.
        /// The arrival packets are the plain fixture's: both words are
        /// nonzero, and the client's landing tests read the word, not the
        /// bit (`crates/ferroan-client`'s `land_at_complete`).
        async fn admit_hypergrid(&self) -> CircuitExpect {
            let mut body: Value = serde_json::from_str(include_str!(
                "../../../fixtures/region-login/create-agent.request.json"
            ))
            .unwrap();
            // The fixture's 4224 with `ViaHGLogin` (1 << 30) added.
            body["teleport_flags"] = json!((4224u32 | (1 << 30)).to_string());
            let session_id = body["session_id"].as_str().unwrap().to_owned();
            let agent_id = body["agent_id"].as_str().unwrap().to_owned();
            self.sessions.lock().unwrap().insert(session_id.clone());
            self.users.lock().unwrap().insert(session_id, agent_id);
            self.online
                .store(true, std::sync::atomic::Ordering::Relaxed);
            let started = self.started.count.load(Ordering::Acquire);
            let response = reqwest::Client::builder()
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap()
                .post(format!(
                    "{}/agent/{}/",
                    self.base,
                    body["agent_id"].as_str().unwrap()
                ))
                .header("content-type", "application/json")
                .body(body.to_string())
                .send()
                .await
                .unwrap();
            assert!(response.status().is_success(), "{}", response.status());
            let value: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
            assert_eq!(value["success"], true, "{value}");
            tokio::time::timeout(Duration::from_secs(2), async {
                while self.started.count.load(Ordering::Acquire) == started {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            CircuitExpect {
                agent_id: body["agent_id"].as_str().unwrap().parse().unwrap(),
                session_id: body["session_id"].as_str().unwrap().parse().unwrap(),
                circuit_code: body["circuit_code"].as_str().unwrap().parse().unwrap(),
                region_id: "00000000-0000-4000-8000-000000000002".parse().unwrap(),
            }
        }

        fn count(&self, method: &str) -> usize {
            self.requests
                .lock()
                .unwrap()
                .iter()
                .filter(|fields| fields.get("METHOD") == Some(&Field::Str(method.into())))
                .count()
        }

        async fn seed_status(&self) -> reqwest::StatusCode {
            let fixture: Value = serde_json::from_str(include_str!(
                "../../../fixtures/region-login/create-agent.request.json"
            ))
            .unwrap();
            reqwest::Client::builder()
                .timeout(Duration::from_secs(2))
                .build()
                .unwrap()
                .post(format!(
                    "{}/CAPS/{}0000/",
                    self.base,
                    fixture["caps_path"].as_str().unwrap()
                ))
                .header("content-type", "application/llsd+xml")
                .body("<llsd><array/></llsd>")
                .send()
                .await
                .unwrap()
                .status()
        }

        async fn wait_seed_removed(&self) {
            tokio::time::timeout(Duration::from_secs(2), async {
                while self.seed_status().await != reqwest::StatusCode::NOT_FOUND {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        }

        async fn matches_csharp_state(&self, expected: &Value) {
            let active = self.seed_status().await == reqwest::StatusCode::OK;
            assert_eq!(json!(active), expected["circuit"]);
            assert_eq!(
                json!(self.online.load(std::sync::atomic::Ordering::Relaxed)),
                expected["online"]
            );
            let initial_session = "00000000-0000-4000-8000-000000000004";
            let present = !self
                .presence_missing
                .load(std::sync::atomic::Ordering::Relaxed)
                && self.sessions.lock().unwrap().contains(initial_session);
            assert_eq!(json!(present), expected["presence_session"]);
        }

        async fn finish(&mut self) -> Result<(), GridError> {
            self.state.stop_accepting();
            if let Some(stop) = self.stop.take() {
                let _ = stop.send(true);
            }
            tokio::time::timeout(Duration::from_secs(3), self.running.take().unwrap())
                .await
                .unwrap()
                .unwrap()
        }
    }

    async fn send<M: Msg>(socket: &tokio::net::UdpSocket, message: &M, sequence: u32) {
        let mut wire = Vec::new();
        build_packet(message, sequence, true, false, &[], &mut wire);
        socket.send(&wire).await.unwrap();
    }

    async fn open(harness: &Harness, expect: CircuitExpect) -> tokio::net::UdpSocket {
        let socket = tokio::net::UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.connect(harness.udp).await.unwrap();
        let mut message = UseCircuitCode::default();
        message.circuit_code.id = expect.agent_id;
        message.circuit_code.session_id = expect.session_id;
        message.circuit_code.code = expect.circuit_code;
        send(&socket, &message, 1).await;
        socket
    }

    async fn movement(socket: &tokio::net::UdpSocket, expect: CircuitExpect, sequence: u32) {
        let mut message = CompleteAgentMovement::default();
        message.agent_data.agent_id = expect.agent_id;
        message.agent_data.session_id = expect.session_id;
        message.agent_data.circuit_code = expect.circuit_code;
        send(socket, &message, sequence).await;
    }

    async fn wait_arrival(socket: &tokio::net::UdpSocket) {
        wait_packet(socket, AgentMovementComplete::ID).await;
    }

    async fn wait_packet(socket: &tokio::net::UdpSocket, id: MsgId) {
        tokio::time::timeout(Duration::from_secs(3), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                if parse_packet(&bytes[..len]).unwrap().id == id {
                    break;
                }
            }
        })
        .await
        .unwrap();
    }

    /// The `ParcelOverlay` datagrams on a socket until `chunks` distinct
    /// sequence ids have been seen, in wire order. An arrival's chunks are
    /// reliable and this socket never acknowledges them, so the circuit
    /// retransmits them; the collector stops at the first complete pass. Every
    /// other packet an arrival sends is read and dropped: the overlay is not
    /// the only thing that follows a movement.
    async fn overlay_datagrams(
        socket: &tokio::net::UdpSocket,
        chunks: usize,
    ) -> Vec<(i32, Vec<u8>)> {
        use ferroan_protocol::msgs::ParcelOverlay;
        let mut found = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        // Generous beside `wait_packet`'s three seconds: the chunks are task
        // packets behind the circuit's throttle, and a loaded host slows both.
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut bytes = [0; 4096];
            while seen.len() < chunks {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id != ParcelOverlay::ID {
                    continue;
                }
                let message = packet.decode::<ParcelOverlay>().unwrap();
                seen.insert(message.parcel_data.sequence_id);
                found.push((message.parcel_data.sequence_id, message.parcel_data.data));
            }
        })
        .await
        .unwrap();
        found
    }

    /// Every `EstateOwnerMessage` datagram on a socket until `count` have been
    /// seen, in wire order. An estate floater reply is five or six task packets
    /// behind the circuit's throttle, so the window is generous beside
    /// `wait_packet`'s three seconds; every other packet an arrival sends is
    /// read and dropped.
    async fn floater_datagrams(
        socket: &tokio::net::UdpSocket,
        count: usize,
    ) -> Vec<ferroan_protocol::msgs::EstateOwnerMessage> {
        use ferroan_protocol::msgs::EstateOwnerMessage;
        let mut found = Vec::new();
        tokio::time::timeout(Duration::from_secs(30), async {
            let mut bytes = [0; 4096];
            while found.len() < count {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id != EstateOwnerMessage::ID {
                    continue;
                }
                found.push(packet.decode::<EstateOwnerMessage>().unwrap());
            }
        })
        .await
        .unwrap();
        found
    }

    /// How many `EstateOwnerMessage` datagrams reach a socket in three seconds.
    /// The negative half of the routing test: a refused agent's `getinfo`
    /// answers nothing, so this counts what must not arrive, and the window is
    /// the one the write's stranger row uses.
    async fn floater_datagrams_quiet(socket: &tokio::net::UdpSocket) -> usize {
        use ferroan_protocol::msgs::EstateOwnerMessage;
        let mut count = 0;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut bytes = [0; 4096];
        while let Some(remaining) = deadline.checked_duration_since(tokio::time::Instant::now()) {
            match tokio::time::timeout(remaining, socket.recv(&mut bytes)).await {
                Ok(Ok(len)) => {
                    if parse_packet(&bytes[..len]).unwrap().id == EstateOwnerMessage::ID {
                        count += 1;
                    }
                }
                Ok(Err(error)) => panic!("the refused agent's socket errored: {error}"),
                Err(_) => break,
            }
        }
        count
    }

    #[tokio::test]
    async fn validated_arrival_reports_once_and_service_failure_does_not_deny_arrival() {
        for fail_arrival in [false, true] {
            let mut harness = Harness::with_arrival_control(false, false, fail_arrival, None).await;
            let expect = harness.admit(false, false).await;
            assert_eq!(harness.count("report"), 0);
            assert_eq!(harness.count("setposition"), 0);
            let socket = open(&harness, expect).await;
            movement(
                &socket,
                CircuitExpect {
                    circuit_code: expect.circuit_code + 1,
                    ..expect
                },
                2,
            )
            .await;
            movement(&socket, expect, 3).await;
            wait_arrival(&socket).await;
            // A duplicate sequence and a distinct valid movement must not run
            // root detectors again; a subsequent replacement does run them.
            movement(&socket, expect, 3).await;
            movement(&socket, expect, 4).await;
            let next = harness.admit(true, false).await;
            assert_eq!(harness.count("report"), 1);
            assert_eq!(harness.count("setposition"), 1);
            let second = open(&harness, next).await;
            movement(&second, next, 2).await;
            wait_arrival(&second).await;
            assert_eq!(harness.count("report"), 2);
            assert_eq!(harness.count("setposition"), 2);
            harness.finish().await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_replacement_waiting_for_logout_allows_another_root_to_arrive() {
        let mut harness = Harness::new(false, false).await;
        let first = harness.admit(false, false).await;
        let socket = open(&harness, first).await;
        movement(&socket, first, 2).await;
        wait_arrival(&socket).await;

        let (release, hold) = oneshot::channel();
        *harness.hold_next_logout.lock().unwrap() = Some(hold);
        let next = harness.submit_login(true, false).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("logout") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(harness.started.count.load(Ordering::Acquire), 1);
        let other = harness.admit_other().await;
        let other_socket = open(&harness, other).await;
        movement(&other_socket, other, 2).await;
        wait_arrival(&other_socket).await;
        assert_eq!(harness.started.count.load(Ordering::Acquire), 2);

        release.send(()).unwrap();
        let next_socket = open(&harness, next).await;
        wait_packet(&next_socket, RegionHandshake::ID).await;
        movement(&next_socket, next, 2).await;
        wait_arrival(&next_socket).await;
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn dispatch_reaps_finished_tasks_while_admission_is_idle() {
        let (submit, queue) = mpsc::channel(1);
        let (_stop, stopping) = watch::channel(false);
        let dispatcher = tokio::spawn(dispatch(
            queue,
            stopping,
            1,
            |result, _| async move { result },
        ));
        for _ in 0..3 {
            let (result, reaped) = oneshot::channel::<()>();
            submit.send(result).await.unwrap();
            // The sender is the task output. It is dropped only when the JoinSet is reaped.
            assert!(
                tokio::time::timeout(Duration::from_secs(1), reaped)
                    .await
                    .unwrap()
                    .is_err()
            );
        }
        drop(submit);
        dispatcher.await.unwrap();
    }

    #[tokio::test]
    async fn two_arrivals_with_the_region_frame_receive_distinct_object_local_ids() {
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(frame.clone()),
            false,
        )
        .await;
        let previous_id = frame.allocate_local_id();
        let first = harness.admit(false, false).await;
        let second = harness.admit_other().await;
        let mut ids = Vec::new();
        for expect in [first, second] {
            let socket = open(&harness, expect).await;
            movement(&socket, expect, 2).await;
            let id = tokio::time::timeout(Duration::from_secs(2), async {
                let mut buf = [0; 4096];
                loop {
                    let len = socket.recv(&mut buf).await.unwrap();
                    let packet = parse_packet(&buf[..len]).unwrap();
                    if packet.id == ferroan_protocol::msgs::ObjectUpdate::ID {
                        let update = packet
                            .decode::<ferroan_protocol::msgs::ObjectUpdate>()
                            .unwrap();
                        let block = &update.object_data[0];
                        if block.full_id == expect.agent_id {
                            break block.id;
                        }
                    }
                }
            })
            .await
            .unwrap();
            assert_ne!(id, 0);
            ids.push(id);
        }
        assert_ne!(ids[0], ids[1]);
        // A serve that cannot attach draws its fallback from this same counter.
        let fallback = frame.allocate_local_id();
        assert_eq!(ids, [previous_id + 1, previous_id + 2]);
        assert_eq!(fallback, previous_id + 3);
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn two_roots_keep_their_circuits_when_one_logs_out() {
        let mut harness = Harness::new(false, false).await;
        let first = harness.admit(false, false).await;
        let second = harness.admit_other().await;
        let left = open(&harness, first).await;
        let right = open(&harness, second).await;
        wait_packet(&left, RegionHandshake::ID).await;
        wait_packet(&right, RegionHandshake::ID).await;
        let mut ping = StartPingCheck::default();
        ping.ping_id.ping_id = 11;
        send(&left, &ping, 2).await;
        ping.ping_id.ping_id = 12;
        send(&right, &ping, 2).await;
        wait_packet(&left, CompletePingCheck::ID).await;
        wait_packet(&right, CompletePingCheck::ID).await;
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = first.agent_id;
        logout.agent_data.session_id = first.session_id;
        send(&left, &logout, 3).await;
        wait_packet(&left, LogoutReply::ID).await;
        ping.ping_id.ping_id = 13;
        send(&right, &ping, 3).await;
        wait_packet(&right, CompletePingCheck::ID).await;
        logout.agent_data.agent_id = second.agent_id;
        logout.agent_data.session_id = second.session_id;
        send(&right, &logout, 4).await;
        wait_packet(&right, LogoutReply::ID).await;
        harness.finish().await.unwrap();
    }

    async fn scene_until<T>(
        frame: &TerrainFrame,
        mut read: impl FnMut(&TerrainFrame) -> ferroan_scene::Pending<T>,
        mut done: impl FnMut(&T) -> bool,
    ) -> T {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let value = read(frame).wait().await.unwrap();
                if done(&value) {
                    return value;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap()
    }

    async fn walk(socket: &tokio::net::UdpSocket, expect: CircuitExpect, sequence: u32) {
        let mut update = AgentUpdate::default();
        update.agent_data.agent_id = expect.agent_id;
        update.agent_data.session_id = expect.session_id;
        update.agent_data.far = 128.0;
        update.agent_data.control_flags = 1;
        send(socket, &update, sequence).await;
    }

    /// The next `SimStats` the viewer's socket receives, decoded, with the raw
    /// datagram. The reporter's interval is three seconds.
    async fn next_sim_stats(
        socket: &tokio::net::UdpSocket,
    ) -> (ferroan_protocol::msgs::SimStats, Vec<u8>) {
        use ferroan_protocol::msgs::SimStats;
        tokio::time::timeout(Duration::from_secs(8), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == SimStats::ID {
                    return (packet.decode::<SimStats>().unwrap(), bytes[..len].to_vec());
                }
            }
        })
        .await
        .unwrap()
    }

    fn sim_stat(message: &ferroan_protocol::msgs::SimStats, id: u32) -> f32 {
        message
            .stat
            .iter()
            .find(|stat| stat.stat_id == id)
            .unwrap()
            .stat_value
    }

    /// A root viewer on a real circuit reads idle, running and idle again
    /// from the frame's own reports. The default script's `state_entry` runs
    /// on the script thread. Nothing in this test sets a count, a time or an
    /// event.
    #[tokio::test]
    async fn a_root_viewer_reads_script_stats_from_the_region_reports() {
        use ferroan_protocol::PacketFlags;
        // `StatsID` in `SimStats.cs`: ScriptMS 10, ActiveScripts 15, ScriptEps 31.
        const STATS_ID_SCRIPT_MS: u32 = 10;
        const STATS_ID_ACTIVE_SCRIPTS: u32 = 15;
        const STATS_ID_SCRIPT_EPS: u32 = 31;

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        // The values `serve` installs from Regions.ini.
        let server = Config::parse(
            "[Network]\nhttp_listener_port=9100\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n",
        )
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\nMaxPrims=22\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        install_region_values(&frame, &config, None, None).await;

        let first = harness.admit(false, false).await;
        let agent = first.agent_id;
        let socket = open(&harness, first).await;
        wait_packet(&socket, RegionHandshake::ID).await;
        movement(&socket, first, 2).await;
        wait_arrival(&socket).await;
        scene_until(&frame, |f| f.presence(agent).unwrap(), Option::is_some).await;

        let (idle, raw) = next_sim_stats(&socket).await;
        assert_eq!(raw[0] & PacketFlags::RELIABLE, 0);
        assert_eq!(raw[0] & PacketFlags::ZEROCODED, 0);
        assert_eq!(idle.region.region_x, 1000);
        assert_eq!(idle.region.region_y, 1001);
        assert_eq!(idle.region.object_capacity, 22);
        // The report's region flags are the estate module's word
        // (`SimStatsReporter.cs` 260–266, 408), computed here from no stored
        // row and no estate: the pin's fresh defaults, the four bits the
        // oracle records for its fresh pair. The parcel element's D108 word
        // (0x14108026 on a fresh region) is not what this packet carries.
        assert_eq!(idle.region.region_flags, 0x1400_0006);
        // `StatsID.Agents` 13 and `ChildAgents` 14.
        assert_eq!(sim_stat(&idle, 13), 1.0, "root agents");
        assert_eq!(sim_stat(&idle, 14), 0.0, "child agents");
        assert_eq!(sim_stat(&idle, STATS_ID_ACTIVE_SCRIPTS), 0.0);
        assert_eq!(sim_stat(&idle, STATS_ID_SCRIPT_MS), 0.0);
        assert_eq!(sim_stat(&idle, STATS_ID_SCRIPT_EPS), 0.0);
        assert!(sim_stat(&idle, 1) > 0.0, "sim fps");

        // `ScriptEps` is `Math.Round(events * updateTimeFactor)`: one event in
        // a three-second interval rounds to 0, two round to 1.
        let lsl = include_bytes!("../../../fixtures/script-default/lsl.txt");
        let routing = ferroan_scene::RezRouting {
            object: 0,
            flags: 0,
            layout: ferroan_scene::EngineLayout::new("InWorldz.Phlox"),
        };
        for id in [1, 2] {
            let said = frame
                .rez_script(id, lsl, true, routing.clone())
                .unwrap()
                .wait()
                .await
                .unwrap()
                .unwrap();
            assert_eq!(said.message, b"Script running");
        }
        // Both rezzes follow the idle report at once, so the next interval
        // holds both events.
        let (running, _) = next_sim_stats(&socket).await;
        assert_eq!(sim_stat(&running, STATS_ID_ACTIVE_SCRIPTS), 2.0);
        assert!(sim_stat(&running, STATS_ID_SCRIPT_MS) > 0.0);
        assert!(sim_stat(&running, STATS_ID_SCRIPT_EPS) > 0.0);

        for id in [1, 2] {
            assert!(frame.derez_script(id).unwrap().wait().await.unwrap());
        }
        let (idle_again, _) = next_sim_stats(&socket).await;
        assert_eq!(sim_stat(&idle_again, STATS_ID_ACTIVE_SCRIPTS), 0.0);
        assert_eq!(sim_stat(&idle_again, STATS_ID_SCRIPT_MS), 0.0);
        assert_eq!(sim_stat(&idle_again, STATS_ID_SCRIPT_EPS), 0.0);
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn a_logout_removes_the_scene_presence_and_a_new_login_starts_fresh() {
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let first = harness.admit(false, false).await;
        let agent = first.agent_id;
        let socket = open(&harness, first).await;
        wait_packet(&socket, RegionHandshake::ID).await;
        movement(&socket, first, 2).await;
        wait_arrival(&socket).await;
        let login = scene_until(&frame, |f| f.presence(agent).unwrap(), Option::is_some)
            .await
            .unwrap();
        // A high sequence on the first circuit, a walk, and always-run.
        walk(&socket, first, 50).await;
        let mut run = SetAlwaysRun::default();
        run.agent_data.agent_id = agent;
        run.agent_data.session_id = first.session_id;
        run.agent_data.always_run = true;
        send(&socket, &run, 51).await;
        let walking = scene_until(
            &frame,
            |f| f.motion(agent).unwrap(),
            |motion| motion.is_some_and(|motion| motion.always_run),
        )
        .await
        .unwrap();
        assert_eq!(walking.control_flags, 1);
        assert!(walking.target_velocity[0] > 0.0);
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = agent;
        logout.agent_data.session_id = first.session_id;
        send(&socket, &logout, 52).await;
        wait_packet(&socket, LogoutReply::ID).await;
        // The serve ended: no ghost for chat, terse updates or a re-login.
        scene_until(&frame, |f| f.presence(agent).unwrap(), Option::is_none).await;
        assert!(
            frame
                .chat_positions(&[agent])
                .unwrap()
                .wait()
                .await
                .unwrap()
                .is_empty()
        );

        let second = harness.admit(true, false).await;
        let socket = open(&harness, second).await;
        wait_packet(&socket, RegionHandshake::ID).await;
        movement(&socket, second, 2).await;
        wait_arrival(&socket).await;
        let fresh = scene_until(&frame, |f| f.presence(agent).unwrap(), Option::is_some)
            .await
            .unwrap();
        // The login pose again, not where the first circuit walked to. Z may
        // already be on the ground after a tick.
        assert_eq!(fresh.position[..2], login.position[..2]);
        assert_eq!(fresh.control_flags, 0);
        assert_eq!(fresh.draw_distance, 255.0);
        let rested = frame.motion(agent).unwrap().wait().await.unwrap().unwrap();
        assert!(!rested.always_run);
        assert_eq!(rested.target_velocity, [0.0, 0.0, 0.0]);
        // A new client view: sequence 3 is newer than nothing, not older than 50.
        walk(&socket, second, 3).await;
        let walking = scene_until(
            &frame,
            |f| f.motion(agent).unwrap(),
            |motion| motion.is_some_and(|motion| motion.control_flags == 1),
        )
        .await
        .unwrap();
        assert!(walking.target_velocity[0] > 0.0);
        harness.finish().await.unwrap();
        assert!(
            frame
                .presence(agent)
                .unwrap()
                .wait()
                .await
                .unwrap()
                .is_none()
        );
    }

    /// The attach path wires the GodController's initial viewer-god flag end
    /// to end: `serve_agent` fetches the account level for the grid-god
    /// candidate — the fixture agent is the estate owner here, as C# fetches
    /// the account for every presence (`ScenePresence.cs` 1208–1218) and
    /// applies the level to every agent (`GodController.cs` 138) —
    /// `viewer_ui_god` fills the flag, and the frame's link carries it for
    /// the hide checks. A replacement attach for the same agent then reads
    /// the cached level: the account service saw one fetch.
    #[tokio::test]
    async fn the_attach_path_fetches_and_caches_the_viewer_god_level() {
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_god_account(Some(Arc::clone(&frame))).await;
        let first = harness.admit(false, false).await;
        let agent = first.agent_id;
        let old = open(&harness, first).await;
        wait_packet(&old, RegionHandshake::ID).await;
        movement(&old, first, 2).await;
        wait_arrival(&old).await;
        assert_eq!(
            scene_until(&frame, |f| f.viewer_god(agent).unwrap(), Option::is_some).await,
            Some(true),
            "a grid-god estate owner keeps the viewer-god flag on the link"
        );
        assert_eq!(
            harness
                .account_hits
                .load(std::sync::atomic::Ordering::Acquire),
            1,
            "the first attach fetched the account level once"
        );
        // The replacement re-runs the same attach steps for the same agent.
        let second = harness.admit(true, false).await;
        wait_packet(&old, DisableSimulator::ID).await;
        let socket = open(&harness, second).await;
        wait_packet(&socket, RegionHandshake::ID).await;
        movement(&socket, second, 2).await;
        wait_arrival(&socket).await;
        assert_eq!(
            scene_until(&frame, |f| f.viewer_god(agent).unwrap(), Option::is_some).await,
            Some(true)
        );
        assert_eq!(
            harness
                .account_hits
                .load(std::sync::atomic::Ordering::Acquire),
            1,
            "the second attach read the cached level"
        );
        harness.finish().await.unwrap();
    }

    /// Q654 end to end over the region harness: a viewer logs into a region
    /// whose `[Dwell]` module is on, whose handle is installed and whose
    /// parcel covers the region at dwell 90, then asks local id 1 over UDP.
    /// The `ParcelDwellReply` that reaches the wire carries the recipient's
    /// own agent id, the echoed local id, the parcel's fake id — the installed
    /// handle packed with the full cover's last cell — and the stored dwell,
    /// the whole datagram-to-wire path `DwellModule.cs` 92-106 reaches through
    /// `LLClientView.SendParcelDwellReply` (4437-4450). The fixture replay in
    /// the frame test proves the fields against the pin; this proves the
    /// region's own wiring posts them.
    #[tokio::test]
    async fn a_dwell_request_answers_the_seated_viewer_over_the_wire() {
        use ferroan_protocol::Msg;
        use ferroan_protocol::msgs::ParcelDwellReply;
        let owner = Uuid::from_u128(7);
        let handle = 281_474_976_776_192_u64;
        let frame = Arc::new(
            TerrainFrame::start_region(
                None,
                Some(ferroan_scene::parcels::test_parcel_dwell(owner, 90.0)),
            )
            .unwrap(),
        );
        frame.set_dwell_module(true).unwrap().wait().await.unwrap();
        frame
            .set_region_handle(handle)
            .unwrap()
            .wait()
            .await
            .unwrap();
        let mut harness = Harness::with_god_account(Some(frame)).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        wait_packet(&socket, RegionHandshake::ID).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;

        let mut request = ferroan_protocol::msgs::ParcelDwellRequest::default();
        request.agent_data.agent_id = expect.agent_id;
        request.agent_data.session_id = expect.session_id;
        request.data.local_id = 1;
        send(&socket, &request, 3).await;

        // The arrival's own packets may still be in flight; collect until the
        // reply shows up.
        let reply = tokio::time::timeout(Duration::from_secs(30), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == ParcelDwellReply::ID {
                    return packet.decode::<ParcelDwellReply>().unwrap();
                }
            }
        })
        .await
        .expect("the dwell reply arrives");
        assert_eq!(reply.agent_data.agent_id, expect.agent_id);
        assert_eq!(reply.data.local_id, 1);
        assert_eq!(reply.data.dwell, 90.0);
        // The pin's own value, not the production packer restated: the
        // `dwell-sent` case records the same full cover at dwell 90 and its
        // `parcelId` is `00000100-0000-0100-fc00-0000fc000000`
        // (`fixtures/dwell/observations.json`, and `reply.txt`'s
        // `parcel_id` line) — an expectation built from `build_fake_parcel_id`
        // would pass even if the walk or the packing were wrong.
        assert_eq!(
            reply.data.parcel_id.to_string(),
            "00000100-0000-0100-fc00-0000fc000000",
            "the pin's dwell-sent parcel id: the full cover's last cell with the installed handle"
        );
        harness.finish().await.unwrap();
    }

    /// The arrival's overlay reaches the viewer's wire (Q647, the third
    /// self-review). `serve_agent` posts the frame's `arrival_overlay` door,
    /// waits for the answer and hands the chunks to the circuit, which writes
    /// one `ParcelOverlay` datagram per chunk; the frame's own test reads the
    /// door, this reads the region. A `SoundLocal` edit stored on the frame
    /// before the login shows as the 0x20 bit in every one of the region's
    /// 4096 cell bytes — the fixture parcel covers the whole 256 m map — and an
    /// arrival with no edit carries none, so a region that sent the load-time
    /// copy, or none of the chunks, or them out of order, cannot pass both
    /// halves.
    ///
    /// The edit's place before the login is measured, not assumed: the region
    /// stages an arrival's chunks when the presence is created, so a chunk
    /// posted after it is not in what the movement sends. It is not lost — the
    /// edit's own `needOverlay` re-send (`LandObject.cs` 713-717) carries the
    /// whole overlay to the attached presence — but a test that edited after
    /// the login would be reading that re-send and not the arrival.
    #[tokio::test]
    async fn the_arrival_sends_the_edited_overlay_bit_over_the_wire() {
        let owner = Uuid::from_u128(7);
        for edited in [false, true] {
            let frame = Arc::new(
                TerrainFrame::start_region(
                    None,
                    Some(ferroan_scene::parcels::test_parcel_cover(owner, 0)),
                )
                .unwrap(),
            );
            if edited {
                // The viewer echoes its cached copy for every field the edit
                // does not change (LLClientView.cs 10908-10930); only the
                // flags carry the bit. The parcel's owner passes every gate.
                let local_id = frame.parcels().unwrap().by_local_id(1).unwrap().local_id;
                let current = frame
                    .parcels()
                    .unwrap()
                    .by_local_id(local_id)
                    .cloned()
                    .unwrap();
                let sound = ferroan_scene::parcels::edit::flags::SOUND_LOCAL;
                let args = ferroan_scene::parcels::edit::LandUpdateArgs {
                    name: current.name.clone(),
                    desc: current.description.clone(),
                    parcel_flags: current.flags ^ sound,
                    sale_price: current.sale_price,
                    auth_buyer: current.auth_buyer,
                    group: current.group,
                    category: current.category as u8,
                    user_location: current.location,
                    user_look_at: current.look_at,
                    landing_type: current.landing_type,
                    music_url: current.music_url.clone(),
                    media_url: current.media_url.clone(),
                    media_id: current.media_id,
                    media_auto_scale: current.media_auto_scale,
                    pass_price: current.pass_price,
                    pass_hours: current.pass_hours,
                    snapshot: current.snapshot,
                    without_media_details: true,
                    ..Default::default()
                };
                frame
                    .parcel_properties_update(owner, local_id, args)
                    .unwrap();
            }
            let mut harness = Harness::with_god_account(Some(Arc::clone(&frame))).await;
            let expect = harness.admit(false, false).await;
            let socket = open(&harness, expect).await;
            wait_packet(&socket, RegionHandshake::ID).await;
            movement(&socket, expect, 2).await;
            let chunks = overlay_datagrams(&socket, 4).await;
            let context = format!("edited={edited}");
            let mut order: Vec<i32> = Vec::new();
            for (sequence, _) in &chunks {
                if !order.contains(sequence) {
                    order.push(*sequence);
                }
            }
            assert_eq!(
                order,
                vec![0, 1, 2, 3],
                "{context}: the four chunks leave in the frame's order"
            );
            for (sequence, data) in &chunks {
                assert_eq!(
                    data.len(),
                    1024,
                    "{context}: chunk {sequence} is the template's size"
                );
                let set = data.iter().filter(|byte| *byte & 0x20 != 0).count();
                if edited {
                    assert_eq!(
                        set, 1024,
                        "{context}: chunk {sequence} carries the edited bit in every cell byte"
                    );
                } else {
                    assert_eq!(
                        set, 0,
                        "{context}: chunk {sequence} carries no SoundLocal bit before the edit"
                    );
                }
            }
            harness.finish().await.unwrap();
        }
    }

    #[tokio::test]
    async fn a_replaced_login_removes_the_old_presence_before_the_new_one_posts() {
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let first = harness.admit(false, false).await;
        let agent = first.agent_id;
        let old = open(&harness, first).await;
        wait_packet(&old, RegionHandshake::ID).await;
        movement(&old, first, 2).await;
        wait_arrival(&old).await;
        walk(&old, first, 50).await;
        let mut run = SetAlwaysRun::default();
        run.agent_data.agent_id = agent;
        run.agent_data.session_id = first.session_id;
        run.agent_data.always_run = true;
        send(&old, &run, 51).await;
        scene_until(
            &frame,
            |f| f.motion(agent).unwrap(),
            |motion| motion.is_some_and(|motion| motion.always_run),
        )
        .await;
        // A second login for the same agent replaces the first circuit. The
        // old serve ends through `replaced()` and removes its presence; the
        // new serve's seat then posts a fresh one.
        let second = harness.admit(true, false).await;
        wait_packet(&old, DisableSimulator::ID).await;
        let seated = scene_until(
            &frame,
            |f| f.motion(agent).unwrap(),
            |motion| motion.is_some_and(|motion| !motion.always_run),
        )
        .await
        .unwrap();
        assert_eq!(seated.target_velocity, [0.0, 0.0, 0.0]);
        let socket = open(&harness, second).await;
        wait_packet(&socket, RegionHandshake::ID).await;
        movement(&socket, second, 2).await;
        wait_arrival(&socket).await;
        walk(&socket, second, 3).await;
        scene_until(
            &frame,
            |f| f.motion(agent).unwrap(),
            |motion| motion.is_some_and(|motion| motion.control_flags == 1),
        )
        .await;
        harness.finish().await.unwrap();
        assert!(
            frame
                .presence(agent)
                .unwrap()
                .wait()
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn a_dropped_serve_still_removes_its_presence() {
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let agent = Uuid::from_u128(77);
        frame
            .post_login(
                agent,
                ferroan_scene::Presence {
                    position: [1.0, 2.0, 3.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0; 3],
                    control_flags: 0,
                    draw_distance: 255.0,
                },
                Uuid::nil(),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        // A panicking or aborted serve never reaches `finish`.
        drop(ForgetPresence::new(
            Some(Arc::clone(&frame)),
            agent,
            Uuid::nil(),
        ));
        assert!(
            frame
                .presence(agent)
                .unwrap()
                .wait()
                .await
                .unwrap()
                .is_none()
        );
        // `finish` takes the frame, so the drop after it does nothing more.
        ForgetPresence::new(Some(Arc::clone(&frame)), agent, Uuid::nil())
            .finish()
            .await;
        ForgetPresence::new(None, agent, Uuid::nil()).finish().await;
    }

    /// A replaced root's cleanup does not remove the view child that replaced it.
    #[tokio::test]
    async fn a_replaced_root_does_not_remove_the_view_child() {
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let agent = Uuid::from_u128(78);
        let root = Uuid::from_u128(1);
        let child = Uuid::from_u128(2);
        frame
            .post_login(
                agent,
                ferroan_scene::Presence {
                    position: [200.0, 128.0, 25.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0; 3],
                    control_flags: 0,
                    draw_distance: 255.0,
                },
                root,
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .seat_view_child(
                agent,
                ferroan_scene::Presence {
                    position: [-56.0, 128.0, 6.916],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0; 3],
                    control_flags: 0,
                    draw_distance: 0.0,
                },
                child,
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        drop(ForgetPresence::new(Some(Arc::clone(&frame)), agent, root));
        let seat = frame.seated(agent).unwrap().wait().await.unwrap().unwrap();
        assert_eq!(seat.pose.position[0], -56.0);
        assert!(seat.child);
        assert!(!seat.actor);
        ForgetPresence::new(Some(frame), agent, child)
            .finish()
            .await;
    }

    /// The HTTP seat of a view child whose circuit is skipped must not remain
    /// for the next login to pose over.
    #[tokio::test]
    async fn a_skipped_view_child_is_removed_before_the_next_login_poses() {
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let first = harness.admit(false, false).await;
        let agent = first.agent_id;
        let socket = open(&harness, first).await;
        movement(&socket, first, 2).await;
        wait_arrival(&socket).await;

        let (release_logout, hold_logout) = oneshot::channel();
        *harness.hold_next_logout.lock().unwrap() = Some(hold_logout);
        // Pause the view child after it is counted and before it checks
        // `is_current`. The root drops its agent before the lifecycle lock, so
        // the next login has to be accepted during this pause or the child is
        // still current and gets served.
        let (release_child, hold_child) = oneshot::channel();
        *harness.started.hold.lock().unwrap() = Some((2, hold_child));

        let mut child: Value = serde_json::from_str(include_str!(
            "../../../fixtures/region-login/create-agent.request.json"
        ))
        .unwrap();
        let child_session = Uuid::from_u128(80).to_string();
        child["session_id"] = json!(child_session);
        child["secure_session_id"] = json!(Uuid::from_u128(81).to_string());
        child["circuit_code"] = json!("8");
        child["caps_path"] = json!(Uuid::from_u128(82).to_string());
        child["teleport_flags"] = json!("0");
        child["child"] = json!(true);
        child["start_pos"] = json!("<-56, 128, 6.916>");
        harness
            .sessions
            .lock()
            .unwrap()
            .insert(child_session.clone());
        harness
            .users
            .lock()
            .unwrap()
            .insert(child_session, agent.to_string());
        let response = reqwest::Client::builder()
            .timeout(Duration::from_secs(3))
            .build()
            .unwrap()
            .post(format!("{}/agent/{agent}/", harness.base))
            .header("content-type", "application/json")
            .body(child.to_string())
            .send()
            .await
            .unwrap();
        assert!(response.status().is_success(), "{}", response.status());
        let value: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
        assert_eq!(value["success"], true, "{value}");
        let seated = frame.seated(agent).unwrap().wait().await.unwrap().unwrap();
        assert_eq!(seated.pose.position[0], -56.0);
        assert!(seated.child);

        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("logout") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert_eq!(harness.started.count.load(Ordering::Acquire), 1);

        let third = {
            let login = harness.submit_login(true, false);
            tokio::pin!(login);
            tokio::select! {
                _ = &mut login => panic!("the replacement login finished while the root logout was held"),
                _ = tokio::time::sleep(Duration::from_millis(200)) => {}
            }
            release_logout.send(()).unwrap();
            login.await
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.started.count.load(Ordering::Acquire) < 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let (release_pose, hold_pose) = oneshot::channel();
        *harness.started.hold.lock().unwrap() = Some((3, hold_pose));
        release_child.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.started.count.load(Ordering::Acquire) < 3 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            frame.seated(agent).unwrap().wait().await.unwrap().is_none(),
            "a skipped view child stayed in the frame"
        );
        release_pose.send(()).unwrap();

        let socket = open(&harness, third).await;
        movement(&socket, third, 2).await;
        wait_arrival(&socket).await;
        let arrived = scene_until(
            &frame,
            |frame| frame.presence(agent).unwrap(),
            Option::is_some,
        )
        .await
        .unwrap();
        assert_eq!(arrived.position[0], 128.0);
        assert_eq!(arrived.position[1], 128.0);
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = agent;
        logout.agent_data.session_id = third.session_id;
        send(&socket, &logout, 3).await;
        wait_packet(&socket, LogoutReply::ID).await;
        scene_until(
            &frame,
            |frame| frame.presence(agent).unwrap(),
            Option::is_none,
        )
        .await;
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn shutdown_finishes_arrival_writes_before_logout() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let mut harness =
            Harness::with_arrival_control(false, false, false, Some(gate.clone())).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("report") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        harness.state.stop_accepting();
        harness.stop.take().unwrap().send(true).unwrap();
        assert_eq!(harness.count("loggedout"), 0);
        gate.add_permits(1);
        harness.finish().await.unwrap();
        let methods: Vec<_> = harness
            .requests
            .lock()
            .unwrap()
            .iter()
            .map(|f| f["METHOD"].clone())
            .collect();
        assert_eq!(
            methods,
            ["getagent", "report", "setposition", "loggedout", "logout"]
                .map(|s| Field::Str(s.into()))
        );
    }

    #[tokio::test]
    async fn held_arrival_backend_does_not_block_udp_ping_handling() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let mut harness =
            Harness::with_arrival_control(false, false, false, Some(gate.clone())).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("report") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let mut ping = StartPingCheck::default();
        ping.ping_id.ping_id = 73;
        send(&socket, &ping, 3).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                assert_ne!(
                    packet.id,
                    AgentMovementComplete::ID,
                    "arrival must await reporting"
                );
                if packet.id == CompletePingCheck::ID {
                    assert_eq!(
                        packet
                            .decode::<CompletePingCheck>()
                            .unwrap()
                            .ping_id
                            .ping_id,
                        73
                    );
                    break;
                }
            }
        })
        .await
        .expect("UDP ping response blocked behind service report");
        assert_eq!(harness.count("setposition"), 0);
        gate.add_permits(1);
        wait_arrival(&socket).await;
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn logout_during_pending_arrival_finishes_writes_before_cleanup() {
        let gate = Arc::new(tokio::sync::Semaphore::new(0));
        let mut harness =
            Harness::with_arrival_control(false, false, false, Some(gate.clone())).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("report") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = expect.agent_id;
        logout.agent_data.session_id = expect.session_id;
        send(&socket, &logout, 3).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                assert_ne!(packet.id, AgentMovementComplete::ID);
                if packet.id == LogoutReply::ID {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(harness.count("loggedout"), 0);
        gate.add_permits(1);
        harness.finish().await.unwrap();
        let methods: Vec<_> = harness
            .requests
            .lock()
            .unwrap()
            .iter()
            .map(|f| f["METHOD"].clone())
            .collect();
        assert_eq!(
            methods,
            ["getagent", "report", "setposition", "loggedout", "logout"]
                .map(|s| Field::Str(s.into()))
        );
    }

    #[tokio::test]
    async fn replacement_waits_for_root_writes_and_old_generation_cannot_report_again() {
        for same_session in [false, true] {
            let gate = Arc::new(tokio::sync::Semaphore::new(0));
            let mut harness =
                Harness::with_arrival_control(false, false, false, Some(gate.clone())).await;
            let expect = harness.admit(false, false).await;
            let socket = open(&harness, expect).await;
            movement(&socket, expect, 2).await;
            tokio::time::timeout(Duration::from_secs(2), async {
                while harness.count("report") == 0 {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            {
                let admission = harness.admit(true, same_session);
                tokio::pin!(admission);
                assert!(
                    tokio::time::timeout(Duration::from_millis(20), &mut admission)
                        .await
                        .is_err()
                );
                assert_eq!(
                    harness.count("getagent"),
                    1,
                    "replacement verification must wait behind reporting"
                );
                gate.add_permits(1);
                admission.await;
            }
            // A late movement from the superseded circuit cannot trigger
            // another old write. Shutdown drains the accepted replacement.
            movement(&socket, expect, 3).await;
            harness.finish().await.unwrap();
            assert_eq!(harness.count("report"), 1);
            assert_eq!(harness.count("setposition"), 1);
            assert_eq!(harness.count("loggedout"), 1);
            assert_eq!(harness.count("logout"), 1 + usize::from(!same_session));
            let methods: Vec<_> = harness
                .requests
                .lock()
                .unwrap()
                .iter()
                .map(|f| f["METHOD"].clone())
                .collect();
            assert_eq!(
                &methods[..4],
                ["getagent", "report", "setposition", "getagent"].map(|s| Field::Str(s.into()))
            );
        }
    }

    #[tokio::test]
    async fn shutdown_and_inactivity_both_report_griduser_and_presence_logout() {
        for timeout in [false, true] {
            let mut harness = Harness::new(timeout, false).await;
            let expect = harness.admit(false, false).await;
            if timeout {
                let _socket = open(&harness, expect).await;
                tokio::time::timeout(Duration::from_secs(2), async {
                    while harness.count("logout") == 0 {
                        tokio::task::yield_now().await;
                    }
                })
                .await
                .unwrap();
            }
            harness.finish().await.unwrap();
            assert_eq!(harness.count("loggedout"), 1);
            assert_eq!(harness.count("logout"), 1);
        }
    }

    #[tokio::test]
    async fn replacement_cleanup_cannot_offline_the_new_generation_or_reused_session() {
        for same_session in [false, true] {
            let mut harness = Harness::new(false, false).await;
            harness.admit(false, false).await;
            harness.admit(true, same_session).await;
            assert_eq!(harness.count("loggedout"), 0);
            assert_eq!(harness.count("logout"), usize::from(!same_session));
            harness.finish().await.unwrap();
            assert_eq!(harness.count("loggedout"), 1);
            assert_eq!(harness.count("logout"), 1 + usize::from(!same_session));
        }
    }

    #[tokio::test]
    async fn griduser_failure_still_removes_presence_and_keeps_dispatcher_available() {
        let mut harness = Harness::new(false, true).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = expect.agent_id;
        logout.agent_data.session_id = expect.session_id;
        send(&socket, &logout, 3).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("logout") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        // A failed handler did not stop admission or the dispatcher.
        harness.wait_seed_removed().await;
        assert_eq!(
            json!(harness.seed_status().await == reqwest::StatusCode::OK),
            csharp_lifecycle()["close_handlers"]["circuit"]
        );
        harness.admit(true, false).await;
        assert_eq!(harness.count("loggedout"), 1);
        assert_eq!(harness.count("logout"), 1);
        let result = harness.finish().await;
        assert_eq!(
            json!(result.is_err()),
            csharp_lifecycle()["close_handlers"]["close_threw"]
        );
        result.unwrap();
    }

    #[tokio::test]
    async fn pending_login_deadline_preserves_last_location_and_releases_caps() {
        let mut harness =
            Harness::with_settings(false, false, false, None, Duration::from_secs(120)).await;
        harness.admit(false, false).await;
        let fixture = csharp_lifecycle();
        harness
            .matches_csharp_state(&fixture["never_connected"]["before"])
            .await;
        elapse(Duration::from_secs(121)).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("loggedout") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        {
            let requests = harness.requests.lock().unwrap();
            let logout = requests
                .iter()
                .find(|f| f["METHOD"] == Field::Str("loggedout".into()))
                .unwrap();
            assert_eq!(
                logout["RegionID"],
                Field::Str("00000000-0000-4000-8000-000000000900".into())
            );
            assert_eq!(logout["Position"], Field::Str("<1, 2, 3>".into()));
            assert_eq!(logout["LookAt"], Field::Str("<0, 1, 0>".into()));
            let methods: Vec<_> = requests.iter().map(|f| f["METHOD"].clone()).collect();
            assert_eq!(
                methods,
                [
                    "getagent",
                    "getagent",
                    "logout",
                    "getgriduserinfo",
                    "loggedout"
                ]
                .map(|s| Field::Str(s.into()))
            );
        }
        harness.wait_seed_removed().await;
        harness
            .matches_csharp_state(&fixture["never_connected"]["after"])
            .await;
        harness.admit(true, false).await;
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn expired_old_session_does_not_log_out_a_new_grid_login() {
        let mut harness =
            Harness::with_settings(false, false, false, None, Duration::from_secs(120)).await;
        harness.admit(false, false).await;
        harness
            .presence_missing
            .store(true, std::sync::atomic::Ordering::Relaxed);
        elapse(Duration::from_secs(121)).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("getagent") < 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        harness.finish().await.unwrap();
        harness.wait_seed_removed().await;
        harness
            .matches_csharp_state(&csharp_lifecycle()["later_session"])
            .await;
        assert_eq!(harness.count("logout"), 0);
        assert_eq!(harness.count("getgriduserinfo"), 0);
        assert_eq!(harness.count("loggedout"), 0);
    }

    #[tokio::test]
    async fn zero_wait_keeps_unopened_login_beyond_client_inactivity() {
        let mut harness = Harness::with_settings(true, false, false, None, Duration::ZERO).await;
        harness.admit(false, false).await;
        elapse(Duration::from_secs(121)).await;
        assert_eq!(harness.count("getagent"), 1);
        assert_eq!(harness.count("logout"), 0);
        assert!(!harness.running.as_ref().unwrap().is_finished());
        assert_eq!(harness.seed_status().await, reqwest::StatusCode::OK);
        harness
            .matches_csharp_state(&csharp_lifecycle()["zero_wait"])
            .await;
        harness.finish().await.unwrap();
        assert_eq!(harness.count("loggedout"), 0);
    }

    #[tokio::test]
    async fn connected_and_root_logins_survive_login_deadline_like_csharp() {
        for root in [false, true] {
            let mut harness =
                Harness::with_settings(false, false, false, None, Duration::from_secs(1)).await;
            let expect = harness.admit(false, false).await;
            let socket = open(&harness, expect).await;
            let mut bytes = [0; 4096];
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    let len = socket.recv(&mut bytes).await.unwrap();
                    if parse_packet(&bytes[..len]).unwrap().id == RegionHandshake::ID {
                        break;
                    }
                }
            })
            .await
            .unwrap();
            if root {
                movement(&socket, expect, 2).await;
                wait_arrival(&socket).await;
            }
            elapse(Duration::from_secs(2)).await;
            harness
                .matches_csharp_state(
                    &csharp_lifecycle()[if root {
                        "root_arrived"
                    } else {
                        "connected_past_deadline"
                    }],
                )
                .await;
            assert_eq!(harness.count("logout"), 0);
            harness.finish().await.unwrap();
            if !root {
                harness
                    .matches_csharp_state(&csharp_lifecycle()["removed_before_root"])
                    .await;
            }
        }
    }

    #[tokio::test]
    async fn a_far_hop_does_not_log_presence_out() {
        let mut harness = Harness::new(false, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;
        assert_eq!(harness.count("logout"), 0);
        assert_eq!(harness.count("loggedout"), 0);
        harness.state.close_departed(
            expect.agent_id,
            &ferroan_region::children::FarDestination {
                end: ferroan_region::simulation_client::RegionEnd {
                    server_uri: "http://127.0.0.1:9/".to_string(),
                    region_id: Uuid::from_u128(99),
                    name: "Away".to_string(),
                    loc_x: 768,
                    loc_y: 768,
                },
                size_x: 256,
                size_y: 256,
            },
        );
        harness.finish().await.unwrap();
        assert_eq!(harness.count("logout"), 0);
        assert_eq!(harness.count("loggedout"), 0);
    }

    #[tokio::test]
    async fn a_demoted_child_timeout_does_not_log_presence_out() {
        let mut harness = Harness::new(true, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;
        harness.state.demote_child(expect.agent_id).unwrap();
        drop(socket);
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.seed_status().await != reqwest::StatusCode::NOT_FOUND {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the demoted child did not time out");
        assert_eq!(harness.count("logout"), 0);
        assert_eq!(harness.count("loggedout"), 0);
        harness.finish().await.unwrap();
        assert_eq!(harness.count("logout"), 0);
        assert_eq!(harness.count("loggedout"), 0);
    }

    #[tokio::test]
    async fn a_fresh_child_that_never_roots_does_not_log_presence_out() {
        let mut harness =
            Harness::with_settings(false, false, false, None, Duration::from_secs(1)).await;
        harness.admit_child().await;
        let seed = format!("{}/CAPS/{}0000/", harness.base, Uuid::from_u128(30));
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap();
        let before = client
            .post(&seed)
            .header("content-type", "application/llsd+xml")
            .body("<llsd><array/></llsd>")
            .send()
            .await
            .unwrap()
            .status();
        assert_eq!(before, reqwest::StatusCode::OK);
        elapse(Duration::from_secs(2)).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let status = client
                    .post(&seed)
                    .header("content-type", "application/llsd+xml")
                    .body("<llsd><array/></llsd>")
                    .send()
                    .await
                    .unwrap()
                    .status();
                if status == reqwest::StatusCode::NOT_FOUND {
                    break;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the child seed was not released");
        assert_eq!(harness.count("logout"), 0);
        assert_eq!(harness.count("loggedout"), 0);
        harness.finish().await.unwrap();
        assert_eq!(harness.count("logout"), 0);
        assert_eq!(harness.count("loggedout"), 0);
    }

    #[tokio::test]
    async fn a_demoted_child_replaced_by_another_session_does_not_log_presence_out() {
        let mut harness = Harness::new(false, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;
        harness.state.demote_child(expect.agent_id).unwrap();
        harness.admit(true, false).await;
        let deadline = std::time::Instant::now() + Duration::from_millis(300);
        while std::time::Instant::now() < deadline {
            assert_eq!(harness.count("logout"), 0);
            assert_eq!(harness.count("loggedout"), 0);
            tokio::task::yield_now().await;
        }
        harness.finish().await.unwrap();
        let old = Field::Str(expect.session_id.to_string());
        let logged_old = harness.requests.lock().unwrap().iter().any(|fields| {
            fields.get("METHOD") == Some(&Field::Str("logout".into()))
                && fields.get("SessionID") == Some(&old)
        });
        assert!(!logged_old);
    }

    #[tokio::test]
    async fn close_agent_of_a_root_still_logs_presence_out() {
        let mut harness = Harness::new(false, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;
        let denied = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap()
            .delete(format!(
                "{}/agent/{}/{}/?auth=not-the-session",
                harness.base, expect.agent_id, expect.region_id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(denied.status(), reqwest::StatusCode::OK);
        assert_eq!(harness.count("logout"), 0);
        let closed = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap()
            .delete(format!(
                "{}/agent/{}/{}/?auth={}",
                harness.base, expect.agent_id, expect.region_id, expect.session_id
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(closed.status(), reqwest::StatusCode::OK);
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("logout") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("CloseAgent did not log the root out");
        assert_eq!(harness.count("loggedout"), 1);
        let mut saw_disable = false;
        let mut buf = [0u8; 4096];
        let deadline = std::time::Instant::now() + Duration::from_millis(200);
        while std::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(40), socket.recv(&mut buf)).await {
                Ok(Ok(len)) => {
                    if parse_packet(&buf[..len]).unwrap().id == DisableSimulator::ID {
                        saw_disable = true;
                    }
                }
                _ => break,
            }
        }
        assert!(!saw_disable, "CloseAgent must not send DisableSimulator");
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn same_endpoint_circuit_open_preserves_pending_login_like_csharp() {
        let mut harness = Harness::new(false, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        let mut again = UseCircuitCode::default();
        again.circuit_code.id = expect.agent_id;
        again.circuit_code.session_id = expect.session_id;
        again.circuit_code.code = expect.circuit_code;
        send(&socket, &again, 2).await;
        let mut ping = StartPingCheck::default();
        ping.ping_id.ping_id = 74;
        send(&socket, &ping, 3).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                if parse_packet(&bytes[..len]).unwrap().id == CompletePingCheck::ID {
                    break;
                }
            }
        })
        .await
        .unwrap();
        let captured = csharp_lifecycle()["pre_root_endpoint_reconnect"].clone();
        assert_eq!(captured["same_endpoint_preserves_presence"], true);
        harness
            .matches_csharp_state(&captured["same_endpoint"])
            .await;
        assert_eq!(harness.count("logout"), 0);
        movement(&socket, expect, 4).await;
        wait_arrival(&socket).await;
        assert_eq!(harness.count("report"), 1);
        harness.finish().await.unwrap();
    }

    /// TB11. A different UDP endpoint keeps the circuit, scene presence,
    /// watcher, Presence session and online flag (Pin5, #437). Rust still
    /// refuses the other endpoint; this reconnect is not ported.
    #[test]
    fn csharp_pre_root_other_endpoint_keeps_watcher_and_online() {
        let captured = csharp_lifecycle()["pre_root_endpoint_reconnect"].clone();
        let after = &captured["after"];
        let shows_fix = after["circuit"] == true
            && after["scene_presence"] == true
            && after["watched"] == true
            && after["presence_session"] == true
            && after["online"] == true;
        assert!(
            shows_fix,
            "TB11: fixtures/pin3/lifecycle.json pre_root_endpoint_reconnect.after does not keep the circuit, scene presence, watcher, Presence session and GridUser online state. The fixture is the evidence; do not claim the fix if C# still drops them. {after}"
        );
    }

    #[tokio::test]
    async fn startup_cleanup_matches_csharp_and_ignores_old_robust_failure() {
        for case in ["startup_success", "startup_old_robust_failure"] {
            let fixture = csharp_lifecycle()[case].clone();
            let captured = fixture.clone();
            let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let seen = calls.clone();
            let app = axum::Router::new().fallback(
                move |method: axum::http::Method,
                      uri: axum::http::Uri,
                      headers: axum::http::HeaderMap,
                      body: String| {
                    assert_eq!(method.as_str(), captured["method"].as_str().unwrap());
                    assert_eq!(uri.path(), captured["path"].as_str().unwrap());
                    assert_eq!(
                        headers["content-type"],
                        captured["content_type"].as_str().unwrap()
                    );
                    assert_eq!(body, captured["request"].as_str().unwrap());
                    seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let reply = captured["response"].as_str().unwrap().to_owned();
                    async move { reply }
                },
            );
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            let region = fixture["detector_region_calls"][0]
                .as_str()
                .unwrap()
                .parse()
                .unwrap();
            notify_startup(&GridUserClient::new(&base), region).await;
            assert_eq!(
                calls.load(std::sync::atomic::Ordering::Relaxed),
                fixture["detector_region_calls"].as_array().unwrap().len()
            );
            server.abort();
        }
    }

    #[tokio::test]
    async fn presence_logoutregion_matches_csharp_and_ignores_failure() {
        let fixture: Value =
            serde_json::from_str(include_str!("../../../fixtures/pin3/login-robustness.json"))
                .unwrap();
        let region = fixture["logout_region"]["region"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        for reply in [
            fixture["logout_region"]["calls"][0]["response"]
                .as_str()
                .unwrap(),
            "<ServerResponse><result>Failure</result></ServerResponse>",
        ] {
            let seen = Arc::new(Mutex::new(Vec::new()));
            let recorded = seen.clone();
            let body_reply = reply.to_owned();
            let app = axum::Router::new().fallback(move |uri: axum::http::Uri, body: String| {
                recorded.lock().unwrap().push((uri.path().to_owned(), body));
                let body_reply = body_reply.clone();
                async move { body_reply }
            });
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
            notify_region_presence(&PresenceClient::new(&base), region).await;
            server.abort();
            let seen = seen.lock().unwrap();
            assert_eq!(seen.len(), 1);
            assert_eq!(seen[0].0, fixture["logout_region"]["calls"][0]["path"]);
            assert_eq!(
                seen[0].1,
                fixture["logout_region"]["calls"][0]["request"]
                    .as_str()
                    .unwrap()
            );
        }
    }

    #[tokio::test]
    async fn presence_logout_failure_keeps_the_dispatcher_and_the_next_login() {
        let mut harness = Harness::new(false, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;
        harness
            .fail_presence_logout
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = expect.agent_id;
        logout.agent_data.session_id = expect.session_id;
        send(&socket, &logout, 3).await;
        tokio::time::timeout(Duration::from_secs(2), async {
            while harness.count("logout") == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            !harness.running.as_ref().unwrap().is_finished(),
            "a Presence logout Failure must not stop the dispatcher"
        );
        harness
            .fail_presence_logout
            .store(false, std::sync::atomic::Ordering::Relaxed);
        harness.admit(true, false).await;
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn failed_presence_on_a_root_replacement_still_logs_the_old_root_out() {
        let mut harness = Harness::new(false, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;
        harness
            .presence_missing
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let mut body: Value = serde_json::from_str(include_str!(
            "../../../fixtures/region-login/create-agent.request.json"
        ))
        .unwrap();
        body["caps_path"] = json!(Uuid::from_u128(10).to_string());
        body["circuit_code"] = json!("2");
        body["session_id"] = json!(Uuid::from_u128(11).to_string());
        let response = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .post(format!(
                "{}/agent/{}/",
                harness.base,
                body["agent_id"].as_str().unwrap()
            ))
            .header("content-type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .unwrap();
        let value: Value = serde_json::from_str(&response.text().await.unwrap()).unwrap();
        assert_ne!(value.get("success"), Some(&json!(true)));
        assert!(harness.count("loggedout") >= 1);
        assert!(harness.count("logout") >= 1);
        harness
            .presence_missing
            .store(false, std::sync::atomic::Ordering::Relaxed);
        harness.admit(true, false).await;
        harness.finish().await.unwrap();
    }

    async fn wait_id(socket: &tokio::net::UdpSocket, id: ferroan_protocol::MsgId) {
        let mut buf = [0u8; 4096];
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let len = socket.recv(&mut buf).await.unwrap();
                if parse_packet(&buf[..len]).unwrap().id == id {
                    break;
                }
            }
        })
        .await
        .unwrap();
    }

    fn closing_packets(buf: &[u8]) -> Option<ferroan_protocol::IncomingPacket> {
        let packet = parse_packet(buf).unwrap();
        matches!(packet.id, KickUser::ID | DisableSimulator::ID).then_some(packet)
    }

    #[tokio::test]
    async fn shutdown_kicks_then_disables_and_timeout_or_replacement_only_disables() {
        let mut harness = Harness::new(false, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        wait_id(&socket, RegionHandshake::ID).await;
        harness.finish().await.unwrap();
        let mut order = Vec::new();
        let mut buf = [0u8; 4096];
        let deadline = std::time::Instant::now() + Duration::from_millis(400);
        while std::time::Instant::now() < deadline {
            match tokio::time::timeout(Duration::from_millis(50), socket.recv(&mut buf)).await {
                Ok(Ok(len)) => {
                    if let Some(packet) = closing_packets(&buf[..len]) {
                        if packet.id == KickUser::ID {
                            let kick = packet.decode::<KickUser>().unwrap();
                            assert_eq!(kick.user_info.reason, b"The simulator is going down.\0");
                            assert_eq!(kick.target_block.target_ip, [0, 0, 0, 0]);
                            assert_eq!(kick.target_block.target_port, 0);
                            assert!(packet.reliable());
                        }
                        if packet.id == DisableSimulator::ID {
                            assert!(packet.reliable() && packet.body.is_empty());
                        }
                        order.push(packet.id);
                    }
                }
                _ => break,
            }
        }
        assert_eq!(order, vec![KickUser::ID, DisableSimulator::ID]);

        let mut harness = Harness::new(true, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        let mut order = Vec::new();
        let mut buf = [0u8; 4096];
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let len = socket.recv(&mut buf).await.unwrap();
                if let Some(packet) = closing_packets(&buf[..len]) {
                    order.push(packet.id);
                    if packet.id == DisableSimulator::ID {
                        assert!(packet.reliable() && packet.body.is_empty());
                        break;
                    }
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(order, vec![DisableSimulator::ID]);
        harness.finish().await.unwrap();

        let mut harness = Harness::new(false, false).await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        wait_id(&socket, RegionHandshake::ID).await;
        let next = harness.admit(true, false).await;
        let mut order = Vec::new();
        let mut buf = [0u8; 4096];
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let len = socket.recv(&mut buf).await.unwrap();
                if let Some(packet) = closing_packets(&buf[..len]) {
                    order.push(packet.id);
                    if packet.id == DisableSimulator::ID {
                        break;
                    }
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(order, vec![DisableSimulator::ID]);
        let replacement = open(&harness, next).await;
        wait_id(&replacement, RegionHandshake::ID).await;
        harness.finish().await.unwrap();
    }

    #[tokio::test]
    async fn scene_departure_reads_always_run_from_the_frame() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(7);
        let pose = ferroan_client::LoginPose {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            control_flags: 0,
            draw_distance: 255.0,
        };
        scene_call(&frame, agent, SceneCall::Arrive(pose, [1.0, 0.0, 0.0]))
            .reply()
            .await
            .unwrap();
        for enabled in [true, false] {
            scene_call(&frame, agent, SceneCall::AlwaysRun(enabled))
                .reply()
                .await
                .unwrap();
            let SceneReply::Departure(departure) = scene_call(&frame, agent, SceneCall::Departure)
                .reply()
                .await
                .unwrap()
            else {
                panic!("expected the frame's departure state");
            };
            assert_eq!(departure.pose.always_run, enabled);
        }
    }

    /// The number of `RegionHandshake` packets one feed holds, draining it — the
    /// read `region_info_write::tests::handshakes` makes for Q621's fan-out.
    fn feed_handshake_count(feed: &ferroan_scene::terse::ViewerFeed) -> usize {
        feed.take_avatar_packets(usize::MAX)
            .into_iter()
            .filter(|packet| matches!(packet, ferroan_scene::AvatarPacket::RegionHandshake(_)))
            .count()
    }

    /// Q623 (P5.18d): the `texturecommit` call reaches the region's empty
    /// handler and resends no handshake. `HandleCommitEstateTerrainTextureRequest`
    /// (EstateManagementModule.cs 715–718) is empty — its one line is the
    /// commented-out `sendRegionHandshakeToAll()` (717) — so a commit changes no
    /// setting and fans no packet out, where the `texturedetail` and
    /// `textureheights` writes do (Q621's worker test in
    /// `region_info_write::tests`). The case carries no estate gate
    /// (LLClientView.cs 11092–11094), so the handler accepts any client's commit
    /// and answers `Applied`, where the gated terrain arms refuse a call the
    /// login-scene closure should have routed. The positive control runs the
    /// frame's own fan-out and counts it, so the commit's silence is the empty
    /// handler's and not a builder or feed that never records.
    #[tokio::test]
    async fn the_texture_commit_call_is_accepted_and_resends_no_handshake() {
        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let agent = Uuid::from_u128(623);
        // One open viewer, attached the way region_info_write's helper does:
        // `is_open` is the only gate `send_region_handshake_to_all` applies.
        let feed = frame.new_feed();
        let link = ferroan_scene::ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::new(ferroan_scene::AvatarLook {
                first_name: "Terrain".to_owned(),
                last_name: "Commit".to_owned(),
                title: String::new(),
                visual_params: vec![1, 2, 3],
                texture: vec![4, 5],
                height: 1.9,
                hover: 0.0,
            }),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        frame.attach(agent, link).unwrap().wait().await.unwrap();
        // A builder for the fan-out; the test reads the feed, not the builder.
        frame
            .set_handshake_builder(Arc::new(
                |_agent: Uuid, _settings: &ferroan_scene::TerrainSettings| {
                    ferroan_protocol::msgs::RegionHandshake::default()
                },
            ))
            .unwrap()
            .wait()
            .await
            .unwrap();

        // Positive control: the frame's own fan-out reaches the viewer, so the
        // feed counts a resend when one happens.
        frame
            .send_region_handshake_to_all(ferroan_scene::TerrainSettings::default())
            .unwrap()
            .wait()
            .await
            .unwrap();
        assert_eq!(
            feed_handshake_count(&feed),
            1,
            "the control fan-out reaches the viewer"
        );

        // The commit: accepted by the empty handler, and it fans nothing out.
        let reply = scene_call(&frame, agent, SceneCall::CommitEstateTerrainTexture)
            .reply()
            .await
            .unwrap();
        assert!(
            matches!(reply, SceneReply::Applied),
            "the empty handler accepts the commit: {reply:?}"
        );
        assert_eq!(
            feed_handshake_count(&feed),
            0,
            "the commit resends no handshake (EstateManagementModule.cs 715–718)"
        );
    }

    /// A returning `UpdateAgent`'s animator fields go through the frame's
    /// `CopyFrom`, and the next departure's `CopyTo` reads them back.
    #[tokio::test]
    async fn a_return_animation_set_reaches_the_next_departure_through_the_frame() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(8);
        let fly = Uuid::from_u128(0xaec4610c_757f_bc4e_c092_c6e9caf18daf);
        let extra = ferroan_client::Anim {
            animation: Uuid::from_u128(5),
            object_id: Uuid::from_u128(6),
            sequence: 41,
        };
        let sent = ferroan_client::Anim {
            animation: fly,
            object_id: Uuid::from_u128(9),
            sequence: 40,
        };
        let pose = ferroan_client::ReturnPose {
            origin: Uuid::from_u128(70),
            animations: ferroan_client::AgentAnimations {
                animations: vec![extra],
                default_animation: Some(sent),
                animation_state: None,
                motion_state: 1,
            },
            ..Default::default()
        };
        scene_call(&frame, agent, SceneCall::Complete(pose))
            .reply()
            .await
            .unwrap();
        let SceneReply::Departure(departure) = scene_call(&frame, agent, SceneCall::Departure)
            .reply()
            .await
            .unwrap()
        else {
            panic!("expected the frame's departure state");
        };
        let copied = ferroan_client::Anim {
            object_id: Uuid::nil(),
            ..sent
        };
        let animations = departure.pose.animations;
        assert_eq!(animations.default_animation, Some(copied));
        assert_eq!(animations.animation_state, Some(copied));
        assert_eq!(animations.animations, [extra]);
        assert_eq!(animations.motion_state, 1);
    }

    #[tokio::test]
    async fn the_scene_feed_delivers_the_child_in_the_same_drain_as_a_refused_root() {
        use ferroan_protocol::msgs::ObjectUpdate;

        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/regionstore/objects-xml.json"
        ))
        .unwrap();
        let mut group =
            ferroan_scene::from_xml2(fixture["groups"][1]["xml2"].as_str().unwrap()).unwrap();
        assert_eq!(group.parts.len(), 2);
        group.parts[0]
            .shape
            .texture
            .resize(usize::from(u16::MAX) + 1, 1);
        let child = group.parts[1].uuid;
        let frame = TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap();
        let viewer = Uuid::from_u128(91);
        let feed = frame.new_feed();
        frame
            .attach(
                viewer,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(true.into()),
                    circuit_open: Arc::new(true.into()),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Test".into(),
                        last_name: "User".into(),
                        title: String::new(),
                        texture: Vec::new(),
                        visual_params: Vec::new(),
                        height: 1.8,
                        hover: 0.0,
                    }),
                    teleport_flags: 1 << 7,
                    rights: ferroan_scene::DeleteRights::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let pose = ferroan_scene::Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(viewer, pose, uuid::Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .arrive(viewer, pose, [1.0, 0.0, 0.0])
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame.handshake_reply(viewer, 0x7).unwrap();
        let wake = feed.wake();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !feed.has_updates() {
                wake.notified().await;
            }
        })
        .await
        .unwrap();
        // Wait for the frame that offered the root to finish offering its child.
        frame.frames().unwrap().wait().await.unwrap();
        let packets = drain_scene(feed, viewer, false);
        let ferroan_client::TaskPackets { full, .. } = packets;
        assert_eq!(full.len(), 1);
        let mut wire = vec![0xc0, 0, 0, 0, 1, 0];
        wire.extend_from_slice(&full[0]);
        let packet = ferroan_protocol::parse_packet(&wire)
            .unwrap()
            .decode::<ObjectUpdate>()
            .unwrap();
        assert_eq!(packet.object_data.len(), 1);
        assert_eq!(packet.object_data[0].full_id, child);
    }

    #[tokio::test]
    async fn camera_callback_delivers_pinned_hit_plane_and_reset() {
        use ferroan_protocol::msgs::CameraConstraint;
        let source: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/regionstore/objects-xml.json"
        ))
        .unwrap();
        let mut group =
            ferroan_scene::from_xml2(source["groups"][1]["xml2"].as_str().unwrap()).unwrap();
        group.parts[0].volume_detect = false;
        group.parts[0].flags &= !0x4000;
        let frame = TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap();
        let object_id = frame.stored_groups()[0].parts[0].local_id;
        let agent = Uuid::from_u128(91);
        let feed = frame.new_feed();
        let viewer = frame
            .attach(
                agent,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(true.into()),
                    circuit_open: Arc::new(true.into()),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Test".into(),
                        last_name: "User".into(),
                        title: String::new(),
                        texture: Vec::new(),
                        visual_params: Vec::new(),
                        height: 1.8,
                        hover: 0.0,
                    }),
                    teleport_flags: 0,
                    rights: Default::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let fixture = include_str!("../../../fixtures/jolt-file/camera/rays.txt");
        let bits = |line: &str| {
            line.split_whitespace()
                .skip(1)
                .map(|x| u32::from_str_radix(x, 16).unwrap())
                .collect::<Vec<_>>()
        };
        let input = bits(
            fixture
                .lines()
                .find(|line| line.starts_with("constraint_hit "))
                .unwrap(),
        );
        let hit = ferroan_scene::CameraReply {
            hit: true,
            id: object_id,
            depth_bits: 3.0_f32.to_bits(),
            position_bits: input[..3].try_into().unwrap(),
            normal_bits: input[3..].try_into().unwrap(),
        };
        let miss = ferroan_scene::CameraReply { hit: false, ..hit };
        for ray in [hit, hit, miss, miss] {
            frame.camera_ray_reply(agent, viewer, ray).unwrap();
        }
        frame.frames().unwrap().wait().await.unwrap();
        let adapter = SceneFeed {
            feed,
            viewer: agent,
            region_handle: 7,
            object_animations: Arc::default(),
            supports_pbr: Arc::default(),
            events: None,
            viewer_objects_cache: false,
        };
        let packets = adapter.take_avatar_packets(8);
        let planes: Vec<_> = fixture
            .lines()
            .filter(|line| line.starts_with("constraint_plane "))
            .map(bits)
            .collect();
        assert_eq!(packets.len(), 2);
        assert_eq!(planes.len(), packets.len());
        for (packet, expected) in packets.into_iter().zip(planes) {
            let ferroan_client::AvatarPacket::CameraConstraint(packet) = packet else {
                panic!("camera packet");
            };
            let mut wire = Vec::new();
            ferroan_protocol::build_packet(&packet, 1, true, false, &[], &mut wire);
            let received = ferroan_protocol::parse_packet(&wire)
                .unwrap()
                .decode::<CameraConstraint>()
                .unwrap();
            assert_eq!(
                received
                    .camera_collide_plane
                    .plane
                    .to_array()
                    .map(f32::to_bits)
                    .as_slice(),
                expected
            );
        }
    }

    /// Q156 on the viewer connection: a region restored with a one-metre
    /// box, a viewer whose `AgentUpdate` puts its camera behind the box,
    /// then in clear space. The frame casts against the box the restore put
    /// in the physics scene, and the circuit adapter sends the Pin9 hit
    /// plane, then the reset, as `CameraConstraint` packets.
    #[tokio::test]
    async fn a_restored_wall_constrains_the_viewer_camera_then_resets() {
        // The review's three walls. Pin9 hits the near face at X = 126.5 for
        // each: the hollow box through the mesher's triangle mesh, the
        // physical one through its convex cells (camera-shapes.txt).
        for variant in ["solid", "hollow", "physical"] {
            restored_wall_case(variant).await;
        }
    }

    async fn restored_wall_case(variant: &str) {
        use ferroan_protocol::msgs::CameraConstraint;
        let agent = Uuid::from_u128(92);
        let mut part = ferroan_scene::blank_part();
        part.uuid = Uuid::from_u128(93);
        part.owner_id = agent;
        part.group_position = [126.0, 128.0, 26.0];
        part.shape.scale = [1.0, 1.0, 1.0];
        part.shape.profile_curve = 1;
        part.shape.path_curve = 16;
        part.shape.path_scale_x = 100;
        part.shape.path_scale_y = 100;
        match variant {
            "hollow" => part.shape.profile_hollow = 25000,
            "physical" => {
                part.shape.profile_hollow = 25000;
                // PrimFlags.Physics.
                part.flags |= 1;
            }
            _ => {}
        }
        let group = ferroan_scene::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        let frame = TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap();
        let feed = frame.new_feed();
        frame
            .attach(
                agent,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(true.into()),
                    circuit_open: Arc::new(true.into()),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Test".into(),
                        last_name: "User".into(),
                        title: String::new(),
                        texture: Vec::new(),
                        visual_params: Vec::new(),
                        height: 1.8,
                        hover: 0.0,
                    }),
                    teleport_flags: 0,
                    rights: Default::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .post_login(
                agent,
                ferroan_scene::Presence {
                    position: [128.0, 128.0, 25.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0; 3],
                    control_flags: 0,
                    draw_distance: 255.0,
                },
                Uuid::nil(),
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let adapter = SceneFeed {
            feed,
            viewer: agent,
            region_handle: 7,
            object_animations: Arc::default(),
            supports_pbr: Arc::default(),
            events: None,
            viewer_objects_cache: false,
        };
        let fixture = include_str!("../../../fixtures/jolt-file/camera/rays.txt");
        let oracle_plane = |step: &str| -> Vec<u32> {
            let head = format!("check {step} ");
            fixture
                .lines()
                .skip_while(|line| !line.starts_with(&head))
                .skip(1)
                .take_while(|line| !line.starts_with("check "))
                .find_map(|line| line.strip_prefix("check_plane "))
                .unwrap()
                .split(' ')
                .map(|x| u32::from_str_radix(x, 16).unwrap())
                .collect()
        };
        let now = ferroan_scene::clock_ms(std::time::Instant::now());
        for (sequence, camera, step) in [
            (1, [124.0, 128.0, 26.0], "behind"),
            (2, [128.0, 124.0, 26.0], "clear"),
        ] {
            frame
                .agent_update(
                    agent,
                    ferroan_scene::MotionUpdate {
                        now_ms: now + u64::from(sequence) * 50,
                        sequence,
                        child: false,
                        in_transit: false,
                        body_rotation: [0.0, 0.0, 0.0, 1.0],
                        head_rotation: [0.0, 0.0, 0.0, 1.0],
                        state: 0,
                        camera_center: camera,
                        camera_at: [1.0, 0.0, 0.0],
                        camera_left: [0.0, 1.0, 0.0],
                        camera_up: [0.0, 0.0, 1.0],
                        far: 96.0,
                        control_flags: 0,
                        flags: 0,
                    },
                )
                .unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let packet = loop {
                let found = adapter
                    .take_avatar_packets(64)
                    .into_iter()
                    .find_map(|packet| match packet {
                        ferroan_client::AvatarPacket::CameraConstraint(packet) => Some(packet),
                        _ => None,
                    });
                if let Some(packet) = found {
                    break packet;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "{variant}: no {step} plane"
                );
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            };
            let mut wire = Vec::new();
            ferroan_protocol::build_packet(&packet, 1, true, false, &[], &mut wire);
            let received = ferroan_protocol::parse_packet(&wire)
                .unwrap()
                .decode::<CameraConstraint>()
                .unwrap();
            assert_eq!(
                received
                    .camera_collide_plane
                    .plane
                    .to_array()
                    .map(f32::to_bits)
                    .as_slice(),
                oracle_plane(step),
                "{variant}: {step}"
            );
        }
    }

    #[tokio::test]
    async fn a_cached_child_leaves_as_object_update_compressed() {
        use ferroan_protocol::msgs::ObjectUpdateCompressed;

        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/regionstore/objects-xml.json"
        ))
        .unwrap();
        let mut group =
            ferroan_scene::from_xml2(fixture["groups"][1]["xml2"].as_str().unwrap()).unwrap();
        assert_eq!(group.parts.len(), 2);
        group.parts[0]
            .shape
            .texture
            .resize(usize::from(u16::MAX) + 1, 1);
        let child = group.parts[1].uuid;
        let frame = TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap();
        let viewer = Uuid::from_u128(91);
        let feed = frame.new_feed();
        frame
            .attach(
                viewer,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(true.into()),
                    circuit_open: Arc::new(true.into()),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Test".into(),
                        last_name: "User".into(),
                        title: String::new(),
                        texture: Vec::new(),
                        visual_params: Vec::new(),
                        height: 1.8,
                        hover: 0.0,
                    }),
                    teleport_flags: 1 << 7,
                    rights: ferroan_scene::DeleteRights::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let pose = ferroan_scene::Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(viewer, pose, uuid::Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .arrive(viewer, pose, [1.0, 0.0, 0.0])
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame.handshake_reply(viewer, 0x7).unwrap();
        let wake = feed.wake();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !feed.has_updates() {
                wake.notified().await;
            }
        })
        .await
        .unwrap();
        frame.frames().unwrap().wait().await.unwrap();
        let ferroan_client::TaskPackets {
            full, compressed, ..
        } = drain_scene(feed, viewer, true);
        assert!(full.is_empty());
        assert_eq!(compressed.len(), 1);
        let mut wire = vec![0xc0, 0, 0, 0, 1, 0];
        wire.extend_from_slice(&compressed[0]);
        let packet = ferroan_protocol::parse_packet(&wire).unwrap();
        assert_eq!(packet.id, ObjectUpdateCompressed::ID);
        assert_ne!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
        let update = packet.decode::<ObjectUpdateCompressed>().unwrap();
        assert_eq!(update.object_data.len(), 1);
        assert_eq!(&update.object_data[0].data[..16], child.as_bytes());
    }

    /// A physical root is not cachable. Cache on still sends the full blocks.
    /// Dropping `&& cachable` sends the compressed payload built for that group.
    #[tokio::test]
    async fn a_physical_root_stays_on_the_full_update_when_the_cache_is_on() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/regionstore/objects-xml.json"
        ))
        .unwrap();
        let mut group =
            ferroan_scene::from_xml2(fixture["groups"][1]["xml2"].as_str().unwrap()).unwrap();
        assert_eq!(group.parts.len(), 2);
        group.parts[0].flags |= 1;
        let frame = TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap();
        let viewer = Uuid::from_u128(91);
        let feed = frame.new_feed();
        frame
            .attach(
                viewer,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(true.into()),
                    circuit_open: Arc::new(true.into()),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Test".into(),
                        last_name: "User".into(),
                        title: String::new(),
                        texture: Vec::new(),
                        visual_params: Vec::new(),
                        height: 1.8,
                        hover: 0.0,
                    }),
                    teleport_flags: 1 << 7,
                    rights: ferroan_scene::DeleteRights::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let pose = ferroan_scene::Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(viewer, pose, uuid::Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .arrive(viewer, pose, [1.0, 0.0, 0.0])
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame.handshake_reply(viewer, 0x7).unwrap();
        let wake = feed.wake();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !feed.has_updates() {
                wake.notified().await;
            }
        })
        .await
        .unwrap();
        frame.frames().unwrap().wait().await.unwrap();
        let ferroan_client::TaskPackets {
            full, compressed, ..
        } = drain_scene(feed, viewer, true);
        assert!(!full.is_empty());
        assert!(compressed.is_empty());
    }

    /// Handshake `0x5` is `0x7` with the empty-cache bit clear. A cachable
    /// linkset leaves as `ObjectUpdateCached`, reliable and not zero-coded,
    /// with the stored `PseudoCRC`. `RequestMultipleObjects` then drains the
    /// compressed blocks. A physical root stays on the full update.
    #[tokio::test]
    async fn a_filled_cache_sends_cached_probes_then_compressed_replies() {
        use ferroan_protocol::msgs::ObjectUpdateCached;
        use ferroan_types::PERM_ALL_EFFECTIVE;

        let mut group = xml_linkset();
        group.parts[0].pseudo_crc = Some(6510);
        group.parts[0].base_mask = PERM_ALL_EFFECTIVE;
        group.parts[0].owner_mask = PERM_ALL_EFFECTIVE;
        group.parts[1].pseudo_crc = Some(6509);
        let (frame, viewer, feed) = arrive_stored(group, 0x4 | 0x1).await;
        let ferroan_client::TaskPackets {
            full,
            compressed,
            probes,
            ..
        } = drain_scene(Arc::clone(&feed), viewer, true);
        assert!(full.is_empty());
        assert!(compressed.is_empty());
        assert_eq!(probes.len(), 1);
        let mut wire = vec![0x40, 0, 0, 0, 1, 0];
        wire.extend_from_slice(&probes[0]);
        let packet = ferroan_protocol::parse_packet(&wire).unwrap();
        assert_eq!(packet.id, ObjectUpdateCached::ID);
        assert!(packet.reliable());
        assert_eq!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
        let update = packet.decode::<ObjectUpdateCached>().unwrap();
        assert!(
            update
                .object_data
                .iter()
                .all(|block| block.update_flags != 0),
            "each probe carries GenerateClientFlags, not a zero word"
        );
        let mut crcs: Vec<u32> = update.object_data.iter().map(|block| block.crc).collect();
        crcs.sort();
        assert_eq!(crcs, vec![6509, 6511]);
        let ids: Vec<u32> = update.object_data.iter().map(|block| block.id).collect();
        frame
            .request_objects(viewer, ids)
            .unwrap()
            .wait()
            .await
            .unwrap();
        let ferroan_client::TaskPackets {
            full,
            compressed,
            probes,
            ..
        } = drain_scene(feed, viewer, true);
        assert!(full.is_empty());
        assert!(probes.is_empty());
        assert_eq!(compressed.len(), 1);
        let mut wire = vec![0xc0, 0, 0, 0, 1, 0];
        wire.extend_from_slice(&compressed[0]);
        let packet = ferroan_protocol::parse_packet(&wire).unwrap();
        assert_ne!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
        let reply = packet
            .decode::<ferroan_protocol::msgs::ObjectUpdateCompressed>()
            .unwrap();
        assert_eq!(reply.object_data.len(), 2);
        let mut reply_crcs: Vec<u32> = reply
            .object_data
            .iter()
            .map(|block| u32::from_le_bytes(block.data[22..26].try_into().unwrap()))
            .collect();
        reply_crcs.sort();
        assert_eq!(reply_crcs, vec![6509, 6511]);
    }

    /// A cachable child whose texture entry is 65,536 bytes cannot be probed.
    /// With one reliable slot already spent on the root probe, that skip must
    /// not dequeue the following TemporaryOnRez full update.
    #[tokio::test]
    async fn a_skipped_child_probe_does_not_spend_the_last_slot() {
        use ferroan_protocol::msgs::ObjectUpdateCached;

        const TEMPORARY_ON_REZ: u32 = 0x2000_0000;

        async fn drain(
            oversized: bool,
        ) -> (ferroan_client::TaskPackets, ferroan_client::TaskPackets) {
            let mut link = xml_linkset();
            if oversized {
                link.parts[1]
                    .shape
                    .texture
                    .resize(usize::from(u16::MAX) + 1, 1);
            }
            let mut temporary = xml_linkset();
            temporary.parts.truncate(1);
            temporary.parts[0].uuid = Uuid::from_u128(0x7100_0000_0000_4000_8000_0000_0000_0001);
            temporary.parts[0].flags |= TEMPORARY_ON_REZ;
            let frame =
                TerrainFrame::with_objects(None, Arc::new(vec![link, temporary]), None).unwrap();
            let viewer = Uuid::from_u128(94);
            let feed = frame.new_feed();
            frame
                .attach(
                    viewer,
                    ferroan_scene::ViewerLink {
                        feed: Arc::clone(&feed),
                        seeds_sent: Arc::new(true.into()),
                        circuit_open: Arc::new(true.into()),
                        look: Arc::new(ferroan_scene::AvatarLook {
                            first_name: "Test".into(),
                            last_name: "User".into(),
                            title: String::new(),
                            texture: Vec::new(),
                            visual_params: Vec::new(),
                            height: 1.8,
                            hover: 0.0,
                        }),
                        teleport_flags: 1 << 7,
                        rights: ferroan_scene::DeleteRights::default(),
                        viewer_god: false,
                    },
                )
                .unwrap()
                .wait()
                .await
                .unwrap();
            let pose = ferroan_scene::Presence {
                position: [128.0, 128.0, 25.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                control_flags: 0,
                draw_distance: 255.0,
            };
            frame
                .post_login(viewer, pose, uuid::Uuid::nil())
                .unwrap()
                .wait()
                .await
                .unwrap();
            frame
                .arrive(viewer, pose, [1.0, 0.0, 0.0])
                .unwrap()
                .wait()
                .await
                .unwrap();
            frame.handshake_reply(viewer, 0x4 | 0x1).unwrap();
            // The frame after `SendInitialData` queues the avatar's own terse
            // update, and the frame thread keeps running. That update would
            // take the one reliable slot before the parts, so wait for it and
            // take it: the parts are queued by then.
            let wake = feed.wake();
            tokio::time::timeout(Duration::from_secs(5), async {
                while !feed.has_avatar_terse() {
                    wake.notified().await;
                }
            })
            .await
            .unwrap();
            assert!(!feed.take_terse(0).is_empty());
            let scene_feed = SceneFeed {
                feed: Arc::clone(&feed),
                viewer,
                region_handle: 7,
                object_animations: Arc::default(),
                supports_pbr: Arc::new(false.into()),
                viewer_objects_cache: true,
                events: None,
            };
            let first = ferroan_client::TaskBatch::drain(&scene_feed, 7, 0, 1);
            let second = ferroan_client::TaskBatch::drain(&scene_feed, 7, 0, 1);
            (first, second)
        }

        fn records(body: &[u8]) -> usize {
            let mut wire = vec![0x40, 0, 0, 0, 1, 0];
            wire.extend_from_slice(body);
            ferroan_protocol::parse_packet(&wire)
                .unwrap()
                .decode::<ObjectUpdateCached>()
                .unwrap()
                .object_data
                .len()
        }

        let (first, second) = drain(false).await;
        assert!(first.full.is_empty());
        assert_eq!(first.probes.len(), 1);
        assert_eq!(records(&first.probes[0]), 2);
        assert!(!second.full.is_empty());

        let (first, second) = drain(true).await;
        assert!(first.full.is_empty(), "the temporary update stayed queued");
        assert_eq!(first.probes.len(), 1);
        assert_eq!(records(&first.probes[0]), 1);
        assert!(
            !second.full.is_empty(),
            "the temporary update was not dropped"
        );
    }

    #[tokio::test]
    async fn a_physical_root_with_a_filled_cache_stays_on_the_full_update() {
        let mut group = xml_linkset();
        group.parts[0].flags |= 1;
        let (_frame, viewer, feed) = arrive_stored(group, 0x4 | 0x1).await;
        let ferroan_client::TaskPackets {
            full,
            compressed,
            probes,
            ..
        } = drain_scene(feed, viewer, true);
        assert!(probes.is_empty());
        assert!(compressed.is_empty());
        assert!(!full.is_empty());
    }

    /// Arrival omits `MaterialOvr` for a reflection probe and for an empty
    /// override list. `RequestPrim` adds it whenever `RenderMaterials` is
    /// present (`Scene.PacketHandlers.cs` 177–181), and a PBR viewer then
    /// gets the streaming body, including `{'id':…,'od':[],'te':[]}`.
    #[tokio::test]
    async fn a_request_sends_materials_for_a_probe_and_an_empty_override_list() {
        let mut group = xml_linkset();
        group.parts[0].shape.extra_params = vec![1, 0x90, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        group.parts[0].shape.materials = Some(ferroan_scene::RenderMaterials {
            overrides: Some(vec![ferroan_scene::MaterialOverride {
                te_index: 0,
                data: "{}".into(),
            }]),
        });
        group.parts[1].shape.materials = Some(ferroan_scene::RenderMaterials {
            overrides: Some(Vec::new()),
        });
        let (frame, viewer, feed) = arrive_stored(group, 0x7).await;
        let mut parts = Vec::new();
        while let Some(update) = feed.take_update() {
            match update {
                ferroan_scene::terse::ViewerUpdate::Terse(_)
                | ferroan_scene::terse::ViewerUpdate::PrimTerse { .. } => {}
                ferroan_scene::terse::ViewerUpdate::Full { part, queued, .. } => {
                    assert_eq!(queued.flags & ferroan_scene::MATERIAL_OVR, 0);
                    let empty = part
                        .shape
                        .materials
                        .as_ref()
                        .and_then(|materials| materials.overrides.as_ref())
                        .is_some_and(|entries| entries.is_empty());
                    parts.push((part.local_id, part.shape.pcode, empty));
                }
                ferroan_scene::terse::ViewerUpdate::Probe { .. } => {
                    panic!("the empty-cache bit keeps the arrival on the full update");
                }
                ferroan_scene::terse::ViewerUpdate::Kill { .. } => {
                    panic!("arrival does not kill a stored part");
                }
            }
        }
        assert_eq!(parts.len(), 2);
        let ids: Vec<u32> = parts.iter().map(|(id, _, _)| *id).collect();
        frame
            .request_objects(viewer, ids)
            .unwrap()
            .wait()
            .await
            .unwrap();
        let ferroan_client::TaskPackets { materials, .. } =
            drain_scene_pbr(feed, viewer, true, true);
        assert_eq!(materials.len(), 2);
        for (id, pcode, empty) in parts {
            let faces = if empty {
                Vec::new()
            } else {
                vec![ferroan_client::Face {
                    te_index: 0,
                    data: "{}",
                }]
            };
            let body = ferroan_client::material_packet(id, pcode, Some(&faces)).unwrap();
            assert!(
                materials.contains(&body),
                "missing material body for local id {id}"
            );
        }
    }

    fn xml_linkset() -> ferroan_scene::ObjectGroup {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/regionstore/objects-xml.json"
        ))
        .unwrap();
        let group =
            ferroan_scene::from_xml2(fixture["groups"][1]["xml2"].as_str().unwrap()).unwrap();
        assert_eq!(group.parts.len(), 2);
        group
    }

    async fn arrive_stored(
        group: ferroan_scene::ObjectGroup,
        flags: u32,
    ) -> (TerrainFrame, Uuid, Arc<ferroan_scene::terse::ViewerFeed>) {
        let frame = TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap();
        let viewer = Uuid::from_u128(93);
        let feed = frame.new_feed();
        frame
            .attach(
                viewer,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(true.into()),
                    circuit_open: Arc::new(true.into()),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Test".into(),
                        last_name: "User".into(),
                        title: String::new(),
                        texture: Vec::new(),
                        visual_params: Vec::new(),
                        height: 1.8,
                        hover: 0.0,
                    }),
                    teleport_flags: 1 << 7,
                    rights: ferroan_scene::DeleteRights::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let pose = ferroan_scene::Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(viewer, pose, uuid::Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .arrive(viewer, pose, [1.0, 0.0, 0.0])
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame.handshake_reply(viewer, flags).unwrap();
        let wake = feed.wake();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !feed.has_updates() {
                wake.notified().await;
            }
        })
        .await
        .unwrap();
        frame.frames().unwrap().wait().await.unwrap();
        (frame, viewer, feed)
    }

    fn drain_scene(
        feed: Arc<ferroan_scene::terse::ViewerFeed>,
        viewer: Uuid,
        viewer_objects_cache: bool,
    ) -> ferroan_client::TaskPackets {
        drain_scene_pbr(feed, viewer, viewer_objects_cache, false)
    }

    fn drain_scene_pbr(
        feed: Arc<ferroan_scene::terse::ViewerFeed>,
        viewer: Uuid,
        viewer_objects_cache: bool,
        supports_pbr: bool,
    ) -> ferroan_client::TaskPackets {
        let scene_feed = SceneFeed {
            feed,
            viewer,
            region_handle: 7,
            object_animations: Arc::default(),
            supports_pbr: Arc::new(supports_pbr.into()),
            viewer_objects_cache,
            events: None,
        };
        ferroan_client::TaskBatch::drain(&scene_feed, 7, 0, 8)
    }

    /// The feed turns the frame's avatar packets into the wire messages:
    /// another avatar's full update with its local id, name and live values,
    /// its appearance, its animations as another viewer gets them, and the
    /// kill.
    /// `SendAnimations` picks the layout by the viewer the feed belongs to:
    /// the agent's own viewer gets an animation that names another object
    /// first, with that object, and any other viewer gets the set in order
    /// with no objects. No set the frame makes today names another object,
    /// so the set is queued on the feed directly.
    #[test]
    fn the_scene_feed_gives_only_the_agents_own_viewer_the_object_layout() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(95);
        let other = Uuid::from_u128(96);
        let object = Uuid::from_u128(97);
        let stand = ferroan_scene::Anim {
            animation: Uuid::from_u128(0x2408fe9e_df1d_1d7d_f4ff_1384fa7b350f),
            sequence: 1,
            object_id: agent,
        };
        let held = ferroan_scene::Anim {
            animation: Uuid::from_u128(0xa11),
            sequence: 9,
            object_id: object,
        };
        let packets_for = |viewer: Uuid| {
            let feed = frame.new_feed();
            feed.send_avatar_packet(ferroan_scene::AvatarPacket::Animations {
                agent,
                animations: vec![stand, held],
            });
            let scene_feed = SceneFeed {
                viewer,
                object_animations: Arc::default(),
                supports_pbr: Arc::default(),
                viewer_objects_cache: false,
                feed,
                region_handle: 77,
                events: None,
            };
            let packets = scene_feed.take_avatar_packets(usize::MAX);
            assert_eq!(packets.len(), 1);
            let ferroan_client::AvatarPacket::Animation(animation) = &packets[0] else {
                panic!("an AvatarAnimation");
            };
            assert_eq!(animation.sender.id, agent);
            let list: Vec<(Uuid, i32)> = animation
                .animation_list
                .iter()
                .map(|block| (block.anim_id, block.anim_sequence_id))
                .collect();
            let sources: Vec<Uuid> = animation
                .animation_source_list
                .iter()
                .map(|block| block.object_id)
                .collect();
            (list, sources)
        };
        assert_eq!(
            packets_for(agent),
            (
                vec![(held.animation, 9), (stand.animation, 1)],
                vec![object]
            )
        );
        assert_eq!(
            packets_for(other),
            (vec![(stand.animation, 1), (held.animation, 9)], Vec::new())
        );
    }

    /// P3.61 (Q181): the feed's `SendAgentAlertMessage` turn — the viewer's
    /// own agent id, the "/" the method prepends (`LLClientView.cs` 3237),
    /// not modal, and the dialog body the frame carried.
    #[test]
    fn the_scene_feed_stamps_the_agent_alert_with_the_viewer_and_the_slash() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let viewer = Uuid::from_u128(98);
        let feed = frame.new_feed();
        feed.send_avatar_packet(ferroan_scene::AvatarPacket::AgentAlert(
            "Object was too complex to be made physical: (4 of 3 convex hulls)".to_owned(),
        ));
        let scene_feed = SceneFeed {
            viewer,
            object_animations: Arc::default(),
            supports_pbr: Arc::default(),
            viewer_objects_cache: false,
            feed,
            region_handle: 77,
            events: None,
        };
        let packets = scene_feed.take_avatar_packets(usize::MAX);
        assert_eq!(packets.len(), 1);
        let ferroan_client::AvatarPacket::AgentAlert(alert) = &packets[0] else {
            panic!("an AgentAlertMessage");
        };
        assert_eq!(alert.agent_data.agent_id, viewer);
        assert!(!alert.alert_data.modal);
        assert_eq!(
            ferroan_protocol::field_str(&alert.alert_data.message),
            "/Object was too complex to be made physical: (4 of 3 convex hulls)"
        );
    }

    #[test]
    fn the_scene_feed_writes_another_avatars_packets() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let feed = frame.new_feed();
        let agent = Uuid::from_u128(90);
        let look = Arc::new(ferroan_scene::AvatarLook {
            first_name: "Chat".to_string(),
            last_name: "Bot".to_string(),
            title: String::new(),
            visual_params: vec![7, 8],
            texture: vec![1; 64],
            height: 1.8,
            hover: 0.0,
        });
        let link = ferroan_scene::ViewerLink {
            feed: frame.new_feed(),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::clone(&look),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        let watcher = Uuid::from_u128(91);
        let watcher_link = ferroan_scene::ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            look: Arc::clone(&look),
            teleport_flags: 1 << 7,
            rights: ferroan_scene::DeleteRights::default(),
            viewer_god: false,
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async {
            frame
                .attach(watcher, watcher_link)
                .unwrap()
                .wait()
                .await
                .unwrap();
            let local_id = frame.attach(agent, link).unwrap().wait().await.unwrap();
            let pose = ferroan_scene::Presence {
                position: [100.0, 120.0, 22.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                control_flags: 0,
                draw_distance: 255.0,
            };
            frame
                .arrive(agent, pose, [1.0, 0.0, 0.0])
                .unwrap()
                .wait()
                .await
                .unwrap();
            frame.remove(agent).unwrap().wait().await.unwrap();
            let scene_feed = SceneFeed {
                viewer: watcher,
                object_animations: Arc::default(),
                supports_pbr: Arc::default(),
                viewer_objects_cache: false,
                feed,
                region_handle: 77,
                events: None,
            };
            let packets = scene_feed.take_avatar_packets(usize::MAX);
            assert_eq!(packets.len(), 4);
            let ferroan_client::AvatarPacket::Full(update) = &packets[0] else {
                panic!("the full update comes first");
            };
            assert_eq!(update.region_data.region_handle, 77);
            let block = &update.object_data[0];
            assert_eq!(block.id, local_id);
            assert_eq!(block.full_id, agent);
            assert_eq!(block.scale.z, 1.8);
            assert!(
                String::from_utf8_lossy(&block.name_value)
                    .contains("FirstName STRING RW SV Chat\n")
            );
            assert_eq!(&block.object_data[16..20], &100.0f32.to_le_bytes());
            let ferroan_client::AvatarPacket::Appearance(appearance) = &packets[1] else {
                panic!("the appearance follows");
            };
            assert_eq!(appearance.sender.id, agent);
            assert_eq!(appearance.visual_param.len(), 2);
            let ferroan_client::AvatarPacket::Animation(animation) = &packets[2] else {
                panic!("the animations follow");
            };
            assert_eq!(animation.sender.id, agent);
            assert_eq!(animation.animation_list.len(), 1);
            assert_eq!(
                animation.animation_list[0].anim_id,
                Uuid::from_u128(0x2408fe9e_df1d_1d7d_f4ff_1384fa7b350f)
            );
            assert_eq!(animation.animation_list[0].anim_sequence_id, 1);
            assert!(animation.animation_source_list.is_empty());
            let ferroan_client::AvatarPacket::Kill(kill) = &packets[3] else {
                panic!("the kill comes last");
            };
            assert_eq!(kill.object_data[0].id, local_id);
        });
    }

    /// The region's `SceneFeed` copies the seat group's root local id from the
    /// scene's seated avatar block into the viewer's update, as
    /// `LLClientView.cs` 7537–7541 reads `ParentPart.ParentGroup.LocalId`. The
    /// scene produces this block for a real sit and the client encodes
    /// `parent_id` into the block, each asserted in its own crate; this is the
    /// pass-through between them, so a `parent_id` that a literal `0` replaces
    /// fails here.
    #[test]
    fn the_scene_feed_carries_a_seated_avatars_seat_group_root() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let feed = frame.new_feed();
        let agent = Uuid::from_u128(62918);
        let look = Arc::new(ferroan_scene::AvatarLook {
            first_name: "Sitter".to_string(),
            last_name: "Npc".to_string(),
            title: String::new(),
            visual_params: Vec::new(),
            texture: Vec::new(),
            height: 1.8,
            hover: 0.0,
        });
        // The seated block the scene's sit test produces: the group-local offset
        // and the seat's tilted rotation, with the seat group's root local id as
        // the parent rather than the zero of a standing avatar.
        let seated = ferroan_scene::AvatarFull {
            agent,
            local_id: 200,
            look: Arc::clone(&look),
            collision_plane: [0.0, 0.0, 0.0, 1.0],
            position: [0.0, 0.035_355_34, 1.364_644_7],
            velocity: [0.0; 3],
            rotation: [0.382_683_4, 0.0, 0.0, 0.923_879_5],
            parent: 112,
        };
        feed.send_avatar_packet(ferroan_scene::AvatarPacket::Full(seated));
        let scene_feed = SceneFeed {
            viewer: Uuid::from_u128(91),
            object_animations: Arc::default(),
            supports_pbr: Arc::default(),
            viewer_objects_cache: false,
            feed,
            region_handle: 77,
            events: None,
        };
        let packets = scene_feed.take_avatar_packets(usize::MAX);
        assert_eq!(packets.len(), 1);
        let ferroan_client::AvatarPacket::Full(update) = &packets[0] else {
            panic!("the seated avatar's full update");
        };
        assert_eq!(
            update.object_data[0].parent_id, 112,
            "the seat group's root local id reaches the viewer"
        );
    }

    /// Q198a: the seated parent rides the bridge. A full update whose
    /// `AvatarFull.parent` is a linkset root's local id reaches the wire
    /// block's `ParentID` field (`CreateAvatarUpdateBlock` 7537-7541) through
    /// `take_avatar_packets`: dropping the `parent: full.parent` copy would
    /// leave the block's default 0 and this test red.
    #[test]
    fn the_seated_parent_rides_the_bridge_into_the_block() {
        let feed = Arc::new(ferroan_scene::terse::ViewerFeed::new(
            ferroan_scene::terse::AvatarBoard::default(),
        ));
        let look = ferroan_scene::AvatarLook {
            first_name: "Seated".to_string(),
            last_name: "Resident".to_string(),
            title: String::new(),
            visual_params: vec![7, 8],
            texture: vec![1; 64],
            height: 1.9,
            hover: 0.0,
        };
        feed.send_avatar_packet(ferroan_scene::AvatarPacket::Full(
            ferroan_scene::AvatarFull {
                agent: Uuid::from_u128(90),
                local_id: 77,
                look: Arc::new(look),
                collision_plane: [0.0, 0.0, 0.0, 1.0],
                // A seated block's position is the group-relative seat offset.
                position: [0.0, 0.0, 1.05],
                velocity: [0.0; 3],
                rotation: [0.0, 0.0, 0.0, 1.0],
                parent: 5,
            },
        ));
        let scene_feed = SceneFeed {
            object_animations: Arc::default(),
            supports_pbr: Arc::default(),
            viewer_objects_cache: false,
            viewer: Uuid::from_u128(91),
            feed,
            region_handle: 77,
            events: None,
        };
        let packets = scene_feed.take_avatar_packets(1);
        assert_eq!(packets.len(), 1);
        let ferroan_client::AvatarPacket::Full(update) = &packets[0] else {
            panic!("the full update comes through, got {:?}", packets[0]);
        };
        assert_eq!(update.object_data[0].parent_id, 5);
    }

    fn override_list(faces: &[(u8, &str)]) -> ferroan_scene::RenderMaterials {
        ferroan_scene::RenderMaterials {
            overrides: Some(
                faces
                    .iter()
                    .map(|(te_index, data)| ferroan_scene::MaterialOverride {
                        te_index: *te_index,
                        data: (*data).to_owned(),
                    })
                    .collect(),
            ),
        }
    }

    fn material_scene() -> (ferroan_scene::ObjectGroup, Uuid, Uuid, Uuid) {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/regionstore/objects-xml.json"
        ))
        .unwrap();
        let mut group =
            ferroan_scene::from_xml2(fixture["groups"][1]["xml2"].as_str().unwrap()).unwrap();
        group.parts.truncate(1);
        group.parts[0].shape.pcode = 9;
        group.parts[0].shape.extra_params = vec![0];
        group.parts[0].animations = None;
        group.parts[0].shape.materials = Some(override_list(&[
            (0, "{'bc':[r1,r0,r0,r1]}"),
            (2, "{'ds':1}"),
        ]));
        let root = group.parts[0].uuid;
        let mut tree = group.parts[0].clone();
        tree.uuid = Uuid::from_u128(0x6500_0000_0000_4000_8000_0000_0000_0003);
        tree.link_num = 2;
        tree.shape.pcode = 255;
        tree.shape.materials = Some(override_list(&[(0, "{'tree':1}")]));
        let tree_id = tree.uuid;
        let mut probe = group.parts[0].clone();
        probe.uuid = Uuid::from_u128(0x6500_0000_0000_4000_8000_0000_0000_0006);
        probe.link_num = 3;
        probe.shape.pcode = 9;
        probe.shape.extra_params = vec![1, 0x90, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        probe.shape.materials = Some(override_list(&[(0, "{'probe':1}")]));
        let probe_id = probe.uuid;
        group.parts.push(tree);
        group.parts.push(probe);
        (group, root, tree_id, probe_id)
    }

    async fn delivered(
        group: ferroan_scene::ObjectGroup,
        pbr: bool,
    ) -> (Vec<(Uuid, u8, u32)>, Vec<String>) {
        use ferroan_protocol::msgs::{GenericStreamingMessage, ObjectUpdate};

        let frame = TerrainFrame::with_objects(None, Arc::new(vec![group]), None).unwrap();
        let viewer = Uuid::from_u128(91);
        let feed = frame.new_feed();
        frame
            .attach(
                viewer,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(true.into()),
                    circuit_open: Arc::new(true.into()),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Test".into(),
                        last_name: "User".into(),
                        title: String::new(),
                        texture: Vec::new(),
                        visual_params: Vec::new(),
                        height: 1.8,
                        hover: 0.0,
                    }),
                    teleport_flags: 1 << 7,
                    rights: ferroan_scene::DeleteRights::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let pose = ferroan_scene::Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0; 3],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(viewer, pose, uuid::Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .arrive(viewer, pose, [1.0, 0.0, 0.0])
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame.handshake_reply(viewer, 0x7).unwrap();
        let wake = feed.wake();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !feed.has_updates() {
                wake.notified().await;
            }
        })
        .await
        .unwrap();
        frame.frames().unwrap().wait().await.unwrap();
        let scene_feed = SceneFeed {
            feed,
            viewer,
            region_handle: 7,
            object_animations: Arc::default(),
            supports_pbr: Arc::new(pbr.into()),
            viewer_objects_cache: false,
            events: None,
        };
        let ferroan_client::TaskPackets {
            full, materials, ..
        } = ferroan_client::TaskBatch::drain(&scene_feed, 7, 0, 8);
        let mut parts = Vec::new();
        for body in full {
            let mut wire = vec![0xc0, 0, 0, 0, 1, 0];
            wire.extend(body);
            let packet = ferroan_protocol::parse_packet(&wire)
                .unwrap()
                .decode::<ObjectUpdate>()
                .unwrap();
            for block in packet.object_data {
                if block.p_code != 47 {
                    parts.push((block.full_id, block.p_code, block.id));
                }
            }
        }
        let mut notes = Vec::new();
        for body in materials {
            assert_eq!(body[0], 31);
            let message = GenericStreamingMessage::decode(&body[1..]).unwrap();
            assert_eq!(message.method_data.method, 16757);
            notes.push(String::from_utf8(message.data_block.data).unwrap());
        }
        (parts, notes)
    }

    #[tokio::test]
    async fn a_pbr_viewer_gets_material_overrides_for_an_ordinary_part_only() {
        let (group, root, tree, probe) = material_scene();
        let (parts, notes) = delivered(group, true).await;
        let local = parts.iter().find(|part| part.0 == root).unwrap().2;
        assert!(parts.iter().any(|part| part.0 == tree && part.1 == 255));
        assert!(parts.iter().any(|part| part.0 == probe && part.1 == 9));
        assert_eq!(
            notes,
            vec![format!(
                "{{'id':i{local},'te':[i0,i2],'od':[{{'bc':[r1,r0,r0,r1]}},{{'ds':1}}]}}"
            )]
        );

        let (mut group, root, _, _) = material_scene();
        group.parts.truncate(1);
        group.parts[0].shape.materials = Some(ferroan_scene::RenderMaterials {
            overrides: Some(vec![ferroan_scene::MaterialOverride {
                te_index: 0,
                data: "a".repeat(5000),
            }]),
        });
        let (parts, notes) = delivered(group, true).await;
        assert!(parts.iter().any(|part| part.0 == root));
        assert!(notes.is_empty());

        let (group, root, _, _) = material_scene();
        let (parts, notes) = delivered(group, false).await;
        assert!(parts.iter().any(|part| part.0 == root));
        assert!(notes.is_empty());
    }

    /// A stored row with restrict pushing and object bonus 2 reaches the
    /// parcel region. `InitialLand` is posted for that agent.
    #[tokio::test]
    async fn a_stored_row_sets_push_override_and_bonus_and_initial_land_uses_the_agent() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-parcel");
        let path = dir.path().join("settings.db");
        std::fs::copy(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../fixtures/regionstore/settings.db"),
            &path,
        )
        .unwrap();
        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}", path.display()))
            .await
            .unwrap();
        let updated = sqlx::query(
            "UPDATE regionsettings SET object_bonus = 2.0, restrict_pushing = 1 \
             WHERE lower(regionUUID) = '11111111-1111-1111-1111-111111111111'",
        )
        .execute(&pool)
        .await
        .unwrap()
        .rows_affected();
        ferroan_db::close_sqlx_pool(&pool).await;
        assert_eq!(updated, 1);

        let server = ferroan_config::Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n",
        )
        .unwrap();
        let regions = ferroan_config::Config::parse(
            "[Ferroan Test]\nRegionUUID=11111111-1111-1111-1111-111111111111\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\nMaxPrims=22000\n",
        )
        .unwrap();
        let mut config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert_eq!(config.object_capacity, 22_000);
        config.object_store = Some(ferroan_region::config::ObjectStore {
            connection: format!("Data Source={};Version=3", path.display()),
            kind: ferroan_scene::ObjectStoreKind::Sqlite,
        });
        let settings = load_stored_settings(&mut config).await.unwrap().unwrap();
        assert!(settings.restrict_pushing);
        assert_eq!(settings.object_bonus, 2.0);
        let estate = ferroan_scene::EstateAccess {
            owner: None,
            managers: Vec::new(),
            tax_free: false,
            allow_environment_override: true,
            allow_landmark: true,
            allow_set_home: false,
            allow_voice: true,
            block_dwell: false,
            reset_home_on_teleport: true,
            deny_minors: false,
            deny_anonymous: false,
        };
        let region = parcel_region(&config, Some(settings.as_ref()), Some(&estate));
        assert_eq!(region.object_bonus, 2.0);
        assert_eq!(region.object_capacity, 22_000);
        assert_eq!(region.region_flags & (1 << 22), 1 << 22);
        assert_eq!(region.region_flags & (1 << 9), 1 << 9);
        assert!(!region.tax_free);
        // The report's own word reads the same two rows: the estate's
        // `ResetHomeOnTeleport` and the missing `AllowSetHome`, and the stored
        // `RestrictPushing` as `RestrictPushObject`.
        let stats_flags =
            ferroan_scene::estate_region_flags(Some(settings.as_ref()), Some(&estate));
        assert_eq!(stats_flags & (1 << 3), 1 << 3);
        assert_eq!(stats_flags & (1 << 2), 0);
        assert_eq!(stats_flags & (1 << 22), 1 << 22);
        assert_eq!(stats_flags & (1 << 28), 1 << 28);

        let parcels =
            ferroan_scene::parcels::open_parcels(None, config.id, [256, 256], Uuid::nil())
                .await
                .unwrap();
        let frame = TerrainFrame::start_region(None, Some(parcels)).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        frame
            .set_parcel_sender(Arc::new(move |agent, _element| {
                record.lock().unwrap().push(agent);
            }))
            .unwrap()
            .wait()
            .await
            .unwrap();
        let agent = Uuid::from_u128(0x61c1);
        frame
            .arrive(
                agent,
                ferroan_scene::Presence {
                    position: [128.0, 128.0, 25.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                    velocity: [0.0, 0.0, 0.0],
                    control_flags: 0,
                    draw_distance: 64.0,
                },
                [1.0, 0.0, 0.0],
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        scene_call(&frame, agent, SceneCall::InitialLand)
            .reply()
            .await
            .unwrap();
        assert_eq!(seen.lock().unwrap().as_slice(), &[agent]);
    }

    /// Q614 (P5.36a), end to end through the real circuit: an
    /// `EconomyDataRequest` on an open circuit answers the shipped
    /// `EconomyData` packet (Low(25), reliable, zero-coded), and a matching
    /// `MoneyBalanceRequest` answers the zero-balance `MoneyBalanceReply`
    /// (Low(314), reliable, zero-coded).
    #[tokio::test]
    async fn the_money_module_answers_on_an_open_circuit() {
        use ferroan_protocol::PacketFlags;
        use ferroan_protocol::msgs::{
            EconomyData, EconomyDataRequest, MoneyBalanceReply, MoneyBalanceRequest,
        };

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;

        send(&socket, &EconomyDataRequest::default(), 3).await;
        let data = tokio::time::timeout(Duration::from_secs(3), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == EconomyData::ID {
                    assert_ne!(
                        packet.flags & PacketFlags::RELIABLE,
                        0,
                        "SendEconomyData sets the packet reliable (LLClientView.cs 3062-3088)"
                    );
                    return packet.decode::<EconomyData>().unwrap();
                }
            }
        })
        .await
        .expect("the economy packet");
        assert_eq!(data.info.object_capacity, 15_000);
        assert_eq!(data.info.object_count, 0);
        assert_eq!(data.info.price_upload, 0);
        assert_eq!(data.info.price_group_create, -1);
        assert_eq!(data.info.price_public_object_decay, 4);

        let transaction = Uuid::from_u128(0xF709);
        let mut request = MoneyBalanceRequest::default();
        request.agent_data.agent_id = expect.agent_id;
        request.agent_data.session_id = expect.session_id;
        request.money_data.transaction_id = transaction;
        send(&socket, &request, 4).await;
        let reply = tokio::time::timeout(Duration::from_secs(3), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == MoneyBalanceReply::ID {
                    assert_ne!(
                        packet.flags & PacketFlags::RELIABLE,
                        0,
                        "SendMoneyBalance sets the packet reliable (LLClientView.cs 2320-2338)"
                    );
                    return packet.decode::<MoneyBalanceReply>().unwrap();
                }
            }
        })
        .await
        .expect("the balance reply");
        assert_eq!(reply.money_data.agent_id, expect.agent_id);
        assert_eq!(reply.money_data.transaction_id, transaction);
        assert!(reply.money_data.transaction_success);
        assert_eq!(reply.money_data.money_balance, 0);
        assert!(reply.money_data.description.is_empty());
        harness.finish().await.unwrap();
    }

    /// `LLUDPServer` drops a `MoneyBalanceRequest` whose `AgentData` ids
    /// disagree with the circuit's before the module sees it (1327-1330,
    /// `NeedValidateIDs`): the mismatch produces neither the module's alert
    /// nor a reply, and the matching request sent after it still answers.
    #[tokio::test]
    async fn a_mismatched_money_balance_request_never_reaches_the_module() {
        use ferroan_protocol::msgs::{AlertMessage, MoneyBalanceReply, MoneyBalanceRequest};

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;

        let transaction = Uuid::from_u128(0xF70A);
        let mut mismatched = MoneyBalanceRequest::default();
        mismatched.agent_data.agent_id = Uuid::from_u128(0xDEAD);
        mismatched.agent_data.session_id = expect.session_id;
        mismatched.money_data.transaction_id = transaction;
        send(&socket, &mismatched, 3).await;
        let mut matching = MoneyBalanceRequest::default();
        matching.agent_data.agent_id = expect.agent_id;
        matching.agent_data.session_id = expect.session_id;
        matching.money_data.transaction_id = transaction;
        send(&socket, &matching, 4).await;

        let reply = tokio::time::timeout(Duration::from_secs(3), async {
            let mut bytes = [0; 4096];
            let mut alerts = 0;
            let mut strangers = 0;
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == AlertMessage::ID {
                    alerts += 1;
                } else if packet.id == MoneyBalanceReply::ID {
                    let decoded = packet.decode::<MoneyBalanceReply>().unwrap();
                    if decoded.money_data.transaction_id == transaction {
                        assert_eq!(alerts, 0, "the dropped request produced no alert");
                        assert_eq!(strangers, 0, "the dropped request produced no reply");
                        return decoded;
                    }
                    strangers += 1;
                }
            }
        })
        .await
        .expect("the matching reply");
        assert_eq!(reply.money_data.money_balance, 0);
        harness.finish().await.unwrap();
    }

    /// A module the `[Economy]` section does not name registers nothing:
    /// both requests travel the real circuit and answer no economy packet,
    /// no balance reply and no alert. The ini half is `config.rs`'s; the
    /// region installs the resolved section at load (`load_terrain`), and
    /// this test swaps the frame's module for the disabled one the same way
    /// the load would have.
    #[tokio::test]
    async fn a_disabled_money_module_sends_nothing_on_an_open_circuit() {
        use ferroan_protocol::msgs::{
            AlertMessage, EconomyData, EconomyDataRequest, MoneyBalanceReply, MoneyBalanceRequest,
        };

        let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let expect = harness.admit(false, false).await;
        frame
            .set_money_config(ferroan_scene::money::MoneyModuleConfig {
                enabled: false,
                ..Default::default()
            })
            .unwrap()
            .wait()
            .await
            .unwrap();
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;

        send(&socket, &EconomyDataRequest::default(), 3).await;
        let mut request = MoneyBalanceRequest::default();
        request.agent_data.agent_id = expect.agent_id;
        request.agent_data.session_id = expect.session_id;
        request.money_data.transaction_id = Uuid::from_u128(0xF70B);
        send(&socket, &request, 4).await;

        let mut money = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == EconomyData::ID
                    || packet.id == MoneyBalanceReply::ID
                    || packet.id == AlertMessage::ID
                {
                    money.push(packet.id);
                    break;
                }
            }
        })
        .await;
        assert!(
            money.is_empty(),
            "a disabled module answered with {money:?}"
        );
        harness.finish().await.unwrap();
    }

    /// Q615: the pay price answer travels the real circuit. A
    /// `RequestPayPrice` for a stored part answers a `PayPriceReply` carrying
    /// the root part's pay price and the requested id (`requestPayPrice`
    /// 667–680 over `SendPayPrice` 2339–2371). A request for an unknown id
    /// gets nothing — the part is missing (674–676).
    #[tokio::test]
    async fn a_pay_price_request_answers_on_an_open_circuit() {
        use ferroan_protocol::msgs::{PayPriceReply, RequestPayPrice};

        let part_uuid = Uuid::from_u128(0x6150_0007);
        let mut part = ferroan_scene::blank_part();
        part.uuid = part_uuid;
        part.pay_price = [100, 200, 300, 400, 500];
        part.shape.pcode = 9;
        part.shape.scale = [1.0, 1.0, 1.0];
        let groups = Arc::new(vec![ferroan_scene::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }]);
        let frame = Arc::new(TerrainFrame::with_objects(None, groups, None).unwrap());
        let mut harness = Harness::with_scene(
            false,
            false,
            false,
            None,
            Duration::from_secs(120),
            Some(Arc::clone(&frame)),
            false,
        )
        .await;
        let expect = harness.admit(false, false).await;
        let socket = open(&harness, expect).await;
        movement(&socket, expect, 2).await;
        wait_arrival(&socket).await;

        let mut request = RequestPayPrice::default();
        request.object_data.object_id = part_uuid;
        send(&socket, &request, 3).await;

        let reply = tokio::time::timeout(Duration::from_secs(3), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == PayPriceReply::ID {
                    return packet.decode::<PayPriceReply>().unwrap();
                }
            }
        })
        .await
        .expect("the pay price reply");
        assert_eq!(reply.object_data.object_id, part_uuid);
        assert_eq!(reply.object_data.default_pay_price, 100);
        let buttons: Vec<i32> = reply.button_data.iter().map(|b| b.pay_button).collect();
        assert_eq!(buttons, [200, 300, 400, 500]);

        // An unknown id: the part is missing, and nothing is sent. The
        // first reply is reliable and this socket never acks, so its
        // rewrites keep arriving; only a reply carrying the missing id
        // would be an answer to the second request.
        let missing_uuid = Uuid::from_u128(0x9999);
        let mut missing = RequestPayPrice::default();
        missing.object_data.object_id = missing_uuid;
        send(&socket, &missing, 4).await;
        let mut answered = Vec::new();
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            let mut bytes = [0; 4096];
            loop {
                let len = socket.recv(&mut bytes).await.unwrap();
                let packet = parse_packet(&bytes[..len]).unwrap();
                if packet.id == PayPriceReply::ID {
                    let decoded = packet.decode::<PayPriceReply>().unwrap();
                    if decoded.object_data.object_id == missing_uuid {
                        answered.push(missing_uuid);
                        break;
                    }
                }
            }
        })
        .await;
        assert!(answered.is_empty(), "a missing part answered");
        harness.finish().await.unwrap();
    }

    /// Counts the bridge's account lookups and answers each one with a fixed
    /// `Option`, so a test can tell the `Unknown`/`Unknown` answer from a
    /// lookup that never happened. The test keeps the counter's `Arc` and
    /// hands the fake to the bridge as its own.
    struct CountingNames {
        lookups: Arc<AtomicUsize>,
        answer: Option<UserName>,
    }

    impl CountingNames {
        fn named(answer: Option<UserName>) -> Self {
            Self {
                lookups: Arc::new(AtomicUsize::new(0)),
                answer,
            }
        }
    }

    impl NameSource for CountingNames {
        fn account(&self, _id: Uuid) -> ferroan_client::NameFuture {
            self.lookups.fetch_add(1, Ordering::SeqCst);
            Box::pin(std::future::ready(self.answer.clone()))
        }

        fn grid_user(&self, _id: Uuid) -> ferroan_client::NameFuture {
            Box::pin(std::future::ready(None))
        }
    }

    /// A local groups client over the Q745 fixture store, seeded the way the
    /// `groups.rs` tests seed theirs: agent one is an East member, agent two
    /// holds East's owners role but has no principal row, and agent three is
    /// in no group. The scratch directory outlives the returned client, whose
    /// store opens per lookup.
    async fn seeded_groups(scratch: &ferroan_testkit::TempDir) -> GroupsClient {
        let path = scratch.path().join("os_groups_Store.db");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/db/sqlite/os_groups_Store.db");
        std::fs::copy(fixture, &path).unwrap();
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(&path)
                    .create_if_missing(false),
            )
            .await
            .unwrap();
        sqlx::raw_sql(include_str!("../../../fixtures/group-memberships/seed.sql"))
            .execute(&pool)
            .await
            .unwrap();
        ferroan_db::close_sqlx_pool(&pool).await;
        let mut config = Config::parse(
            "[Groups]\nEnabled=true\nModule=Groups Module V2\nServicesConnectorModule=Groups Local Service Connector\n",
        )
        .unwrap();
        config.set(
            "DatabaseService",
            "StorageProvider",
            "OpenSim.Data.SQLite.dll",
        );
        config.set(
            "Groups",
            "ConnectionString",
            &format!("Data Source={};Version=3", path.display()),
        );
        config.set("Groups", "Realm", "os_groups");
        GroupsClient::from_config(&config).unwrap()
    }

    /// The shipped config leaves the module off: the bridge answers no group
    /// and no name lookup happens, as the handler table answers the 386 with
    /// no entry (`LLClientView.cs` 8568).
    #[tokio::test]
    async fn the_bridge_answers_no_group_without_the_module() {
        let names = CountingNames::named(Some(UserName::new("Known", "Resident")));
        let lookups = Arc::clone(&names.lookups);
        let source: Arc<dyn NameSource> = Arc::new(names);
        let result = agent_data_update(GroupsClient::default(), source, Uuid::from_u128(1))
            .reply()
            .await;
        assert!(matches!(result, Ok(SceneReply::Missing)));
        assert_eq!(lookups.load(Ordering::SeqCst), 0);
    }

    /// An agent in no group still gets the 387 with every field at its
    /// default, and the account-null branch — a miss reads as
    /// `Unknown`/`Unknown` — after the one lookup (`SendDataUpdate`,
    /// `GroupsModule.cs` 1608–1650).
    #[tokio::test]
    async fn the_bridge_answers_a_default_group_for_an_agent_in_no_group() {
        let scratch = ferroan_testkit::TempDir::new("ferroan-region-bridge");
        let groups = seeded_groups(&scratch).await;
        let names = CountingNames::named(None);
        let lookups = Arc::clone(&names.lookups);
        let source: Arc<dyn NameSource> = Arc::new(names);
        let result = agent_data_update(groups, source, Uuid::from_u128(3))
            .reply()
            .await
            .unwrap();
        let SceneReply::AgentDataUpdate(data) = result else {
            panic!("the agent in no group was not answered");
        };
        assert_eq!(data.first_name, "Unknown");
        assert_eq!(data.last_name, "Unknown");
        assert_eq!(data.active_group_id, Uuid::nil());
        assert!(data.group_name.is_empty());
        assert!(data.group_title.is_empty());
        assert_eq!(data.group_powers, 0);
        assert_eq!(lookups.load(Ordering::SeqCst), 1);
    }

    /// A member reads the seeded group with the account name attached: the
    /// East membership the store answers and the name the `NameSource`
    /// gives, as `SendDataUpdate` reads both per request.
    #[tokio::test]
    async fn the_bridge_answers_the_seeded_group_with_the_account_name() {
        let scratch = ferroan_testkit::TempDir::new("ferroan-region-bridge");
        let groups = seeded_groups(&scratch).await;
        let names = CountingNames::named(Some(UserName::new("First", "Last")));
        let lookups = Arc::clone(&names.lookups);
        let source: Arc<dyn NameSource> = Arc::new(names);
        let result = agent_data_update(groups, source, Uuid::from_u128(1))
            .reply()
            .await
            .unwrap();
        let SceneReply::AgentDataUpdate(data) = result else {
            panic!("the East member was not answered");
        };
        assert_eq!(data.active_group_id, Uuid::from_u128(10));
        assert_eq!(data.group_name, "East");
        assert_eq!(data.group_title, "Member");
        assert_eq!(data.group_powers, 33554440);
        assert_eq!(data.first_name, "First");
        assert_eq!(data.last_name, "Last");
        assert_eq!(lookups.load(Ordering::SeqCst), 1);
    }

    /// A groups store that cannot be opened refuses the bridge before any
    /// name lookup: the circuit logs the failure and sends no 387, as C#'s
    /// thrown read leaves the handler. `from_config` validates the connection
    /// string only; the store opens per lookup.
    #[tokio::test]
    async fn the_bridge_refuses_when_the_groups_store_cannot_be_opened() {
        let mut config = Config::parse(
            "[Groups]\nEnabled=true\nModule=Groups Module V2\nServicesConnectorModule=Groups Local Service Connector\n",
        )
        .unwrap();
        config.set(
            "DatabaseService",
            "StorageProvider",
            "OpenSim.Data.SQLite.dll",
        );
        config.set(
            "Groups",
            "ConnectionString",
            "Data Source=/nonexistent-q745-directory/groups.db;Version=3",
        );
        config.set("Groups", "Realm", "os_groups");
        let groups = GroupsClient::from_config(&config).unwrap();
        assert!(groups.registered());
        let names = CountingNames::named(None);
        let lookups = Arc::clone(&names.lookups);
        let source: Arc<dyn NameSource> = Arc::new(names);
        let result = agent_data_update(groups, source, Uuid::from_u128(1))
            .reply()
            .await;
        assert!(matches!(result, Err(SceneRefused)));
        assert_eq!(lookups.load(Ordering::SeqCst), 0);
    }

    /// The one production mapping into `RegionInfoModel::new` (Q616a). Its two
    /// capacity arguments are adjacent `i32` parameters, so a call site that
    /// swaps them compiles, and every viewer would then be told
    /// `HardMaxAgents` is the object bound and `HardMaxObjects` the agent
    /// bound with nothing red. This region names both bounds and they differ,
    /// so neither assertion below can pass by symmetry.
    #[test]
    fn the_region_info_model_takes_the_config_s_own_capacities() {
        let server = Config::parse(
            "[Network]\nhttp_listener_port=9100\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n",
        )
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\nRegionType=Ferroan Basic\n\
             MaxPrims=15000\nMaxAgents=44\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert_ne!(
            config.agent_capacity, config.object_capacity,
            "the two bounds have to differ or a swap is invisible"
        );
        let model = region_info_model_for(&config, None, None);
        assert_eq!(model.agent_capacity, 44, "MaxAgents reaches the agent slot");
        assert_eq!(
            model.object_capacity, 15_000,
            "MaxPrims reaches the object slot"
        );
        assert_eq!(model.sim_name, "Ferroan Test");
        assert_eq!(model.region_type, "Ferroan Basic");
        // The packet is what a viewer reads, so the slots are checked there too.
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(packet.region_info2.hard_max_agents, 44);
        assert_eq!(packet.region_info2.hard_max_objects, 15_000);
    }

    /// Q624 self-review (check 4): the store's `bakedterrain` row reaches
    /// `TerrainFrame` only through `load_terrain`'s `baked = loaded.baked` and
    /// the `set_baked_terrain` install below it, and a frame test that calls
    /// `set_baked_terrain` itself leaves that wiring green while a region runs
    /// on the startup copy — the gap the sound-distance test below closes for
    /// `[Sounds] MaxDistance`. This seeds a terrain row at 21 and a distinct
    /// `bakedterrain` row at 100, drives `load_terrain` over the store and reads
    /// the baseline back: dropping `baked = loaded.baked`, skipping the install,
    /// or letting the startup copy clobber the stored row leaves 21.0 in place
    /// and reddens this.
    #[tokio::test]
    async fn load_terrain_installs_the_stored_baked_row_as_the_frame_baseline() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-baked");
        let path = dir.path().join("store.db");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/persist/seeded.db");
        std::fs::copy(fixture, &path).unwrap();
        let connection = format!("Data Source={};Version=3", path.display());

        let mut server = Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n[GridService]\nGridServerURI=http://127.0.0.1:8003\n[PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n[GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n[Map]\nGenerateMaptiles=false\n",
        )
        .unwrap();
        server.set("DatabaseService", "StorageProvider", "SQLite");
        server.set("DatabaseService", "ConnectionString", &connection);
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\nLocation=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\nExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert!(
            config.object_store.is_some(),
            "the store reached the config"
        );

        // A terrain row at 21 and a distinct `bakedterrain` row at 100 for this
        // region: the store "had" a baked row, so `world_map` hands it back in
        // `WorldMap.baked` and `load_terrain` installs it, while the frame
        // thread's startup copy holds the terrain row's 21.
        let map = ferroan_scene::Heightmap::from_cells(256, 256, vec![21.0; 256 * 256]);
        let baked = ferroan_scene::Heightmap::from_cells(256, 256, vec![100.0; 256 * 256]);
        {
            let pool =
                ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                    .await
                    .unwrap();
            ferroan_scene::store_terrain(&pool, config.id, &map)
                .await
                .unwrap();
            ferroan_scene::store_baked_terrain(&pool, config.id, &baked)
                .await
                .unwrap();
            pool.close().await;
        }

        let frame = load_terrain(&config)
            .await
            .unwrap()
            .expect("load_terrain builds a frame");
        let installed = frame
            .baked_terrain()
            .unwrap()
            .wait()
            .await
            .unwrap()
            .expect("the store's bakedterrain row reached the frame");
        assert!(
            installed.cells().iter().all(|cell| *cell == 100.0),
            "the frame's baseline is the store's `bakedterrain` row (100.0), not the 21.0 terrain row the startup copy would hold: {:?}",
            &installed.cells()[..4]
        );
    }

    /// A server config with an optional `[EstateManagement]` section appended,
    /// for the two ignore keys `estate_access_ignores` reads under it.
    fn estate_config(estate_management: &str) -> RegionConfig {
        let server = Config::parse(&format!(
            "[Network]\nhttp_listener_port=9100\n\
             [GridService]\nGridServerURI=http://127.0.0.1:8003\n\
             [PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n\
             [GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n\
             [Map]\nGenerateMaptiles=false\n{estate_management}"
        ))
        .unwrap();
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\n\
             Location=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\n\
             ExternalHostName=127.0.0.1\n",
        )
        .unwrap();
        RegionConfig::from_configs(&server, &regions).unwrap()
    }

    /// A stored estate row with both deny bits on and everything else at the
    /// pin's fresh values, the row a region whose operators stored the bits
    /// loads.
    fn stored_deny_row() -> ferroan_scene::StoredEstate {
        ferroan_scene::StoredEstate {
            estate_id: 120,
            regions: Vec::new(),
            name: "Deny".to_owned(),
            owner: Uuid::nil(),
            abuse_email: String::new(),
            parent_estate_id: 1,
            price_per_meter: 1,
            redirect_grid_x: 0,
            redirect_grid_y: 0,
            billable_factor: 0.0,
            sun_position: 0.0,
            allow_landmark: true,
            allow_parcel_changes: true,
            allow_set_home: true,
            use_global_time: false,
            fixed_sun: false,
            allow_voice: true,
            allow_direct_teleport: false,
            deny_anonymous: true,
            deny_identified: false,
            deny_transacted: false,
            abuse_email_to_estate_owner: false,
            block_dwell: false,
            estate_skip_scripts: false,
            reset_home_on_teleport: false,
            tax_free: false,
            public_access: true,
            deny_minors: true,
            allow_environment_override: false,
            managers: Vec::new(),
            users: Vec::new(),
            groups: Vec::new(),
            allowed_experiences: Vec::new(),
            key_experiences: Vec::new(),
            blocked_experiences: Vec::new(),
            bans: Vec::new(),
        }
    }

    /// The `DoDeny` factor the estate word reads: the pin's `GetEstateFlags`
    /// (2360-2405) reads the `DenyAnonymous` and `DenyMinors` properties,
    /// whose getters (EstateSettings.cs 156-159, 236-239) fold `DoDeny*`
    /// (307-308) into the stored bits, and `EstateManagementModule.RegionLoaded`
    /// (122-123) replaces the `true` initialisers with the negations of the
    /// two `[EstateManagement]` ignore keys at region load. The shipped
    /// `RegionServerDefaults.ini` 636-645 carries the section with both keys
    /// commented out, so a stock region stores the bits and does not answer
    /// them; a config without the section enforces (the module's field
    /// initialisers, 60-61); and each factor folds its own key only —
    /// `DoDenyAnonymous` from `IgnoreEstatePaymentAccessControl` (123). This
    /// drives `region_info_model_for` over a stored row with both bits on and
    /// the three config shapes, reading the word `estateupdateinfo`'s
    /// parameter 3 carries; the fixture's two `DoDeny` rows measure the same
    /// suppression on the pin's own property.
    #[test]
    fn the_estate_word_folds_the_deny_factor_the_config_carries() {
        let stored = stored_deny_row();

        // Stock: the section present, both keys absent, as the shipped ini
        // carries them commented out.
        let stock = estate_config("[EstateManagement]\nAllowRegionRestartFromClient=true\n");
        let word = region_info_model_for(&stock, None, Some(&stored)).estate_flags();
        assert_eq!(
            word & (1 << 23),
            0,
            "a stock region does not answer the stored DenyAnonymous"
        );
        assert_eq!(
            word & (1 << 30),
            0,
            "a stock region does not answer the stored DenyMinors"
        );

        // No section: the module's field initialisers keep both ignores
        // false, so both stored bits are answered.
        let bare = estate_config("");
        let word = region_info_model_for(&bare, None, Some(&stored)).estate_flags();
        assert_ne!(
            word & (1 << 23),
            0,
            "without the section DenyAnonymous is answered"
        );
        assert_ne!(
            word & (1 << 30),
            0,
            "without the section DenyMinors is answered"
        );

        // One key false and the other absent: each factor folds its own key,
        // and the absent payment key keeps its `GetBoolean` default of true.
        let mixed = estate_config("[EstateManagement]\nIgnoreEstateMinorAccessControl=false\n");
        let word = region_info_model_for(&mixed, None, Some(&stored)).estate_flags();
        assert_ne!(
            word & (1 << 30),
            0,
            "IgnoreEstateMinorAccessControl=false answers DenyMinors"
        );
        assert_eq!(
            word & (1 << 23),
            0,
            "an absent payment key still ignores DenyAnonymous"
        );
    }

    /// `[Sounds] MaxDistance` and `RegionInfo.RegionHandle` reach the frame only
    /// through `load_terrain`, and every frame test installs both by calling
    /// `TerrainFrame::set_sound` itself, so dropping that call would leave the
    /// suite green while the distance fell back to the 100 m default and the
    /// handle to 0. This drives `load_terrain` over the seeded store and reads
    /// both back out of one `TriggerSoundLimited`: the cut-off is the configured
    /// 42.5 m and not 100, and the packet carries the configured handle.
    /// `TriggerSoundLimited` reads no `SoundRadius`, so the stored part's 0 is
    /// not in the way.
    #[tokio::test]
    async fn load_terrain_installs_the_sounds_distance_and_the_region_handle() {
        let dir = ferroan_testkit::TempDir::new("ferroan-region-sound");
        let path = dir.path().join("store.db");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/persist/seeded.db");
        std::fs::copy(fixture, &path).unwrap();
        let connection = format!("Data Source={};Version=3", path.display());

        let mut server = Config::parse(
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n[GridService]\nGridServerURI=http://127.0.0.1:8003\n[PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n[GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n[Map]\nGenerateMaptiles=false\n",
        )
        .unwrap();
        server.set("DatabaseService", "StorageProvider", "SQLite");
        server.set("DatabaseService", "ConnectionString", &connection);
        server.set("Sounds", "MaxDistance", "42.5");
        let regions = Config::parse(
            "[Ferroan Test]\nRegionUUID=00000000-0000-0000-0000-000000000074\nLocation=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\nExternalHostName=127.0.0.1\n",
        )
        .unwrap();

        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        assert_eq!(
            config.sound_max_distance, 42.5,
            "the ini reached the config"
        );
        let handle = config.handle();
        assert_ne!(handle, 0, "Location gives a non-zero handle");
        assert!(
            config.object_store.is_some(),
            "the store reached the config"
        );

        let frame = load_terrain(&config)
            .await
            .unwrap()
            .expect("load_terrain builds a frame");
        let part = &frame.stored_groups()[0].parts[0];
        let at = part.group_position;
        let prim = part.uuid;

        // One viewer inside the configured distance and one past it. `arrive` is
        // what gives a posted pose the actor that makes it a root.
        let agents = [
            (Uuid::from_u128(0x710), at[0] + 20.0),
            (Uuid::from_u128(0x711), at[0] + 45.0),
        ];
        let mut feeds = Vec::new();
        for (agent, x) in agents {
            let feed = frame.new_feed();
            frame
                .attach(
                    agent,
                    ferroan_scene::ViewerLink {
                        feed: Arc::clone(&feed),
                        seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                        circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                        look: Arc::new(ferroan_scene::AvatarLook {
                            first_name: "Sound".to_owned(),
                            last_name: "Resident".to_owned(),
                            title: String::new(),
                            visual_params: vec![1],
                            texture: vec![4],
                            height: 1.9,
                            hover: 0.0,
                        }),
                        teleport_flags: 1 << 7,
                        rights: ferroan_scene::DeleteRights::default(),
                        viewer_god: false,
                    },
                )
                .unwrap()
                .wait()
                .await
                .unwrap();
            let pose = ferroan_scene::Presence {
                position: [x, at[1], at[2]],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0, 0.0, 0.0],
                control_flags: 0,
                draw_distance: 255.0,
            };
            frame
                .post_login(agent, pose, Uuid::nil())
                .unwrap()
                .wait()
                .await
                .unwrap();
            frame
                .arrive(agent, pose, [1.0, 0.0, 0.0])
                .unwrap()
                .wait()
                .await
                .unwrap();
            feeds.push((agent, feed));
        }

        frame
            .trigger_sound_limited(ferroan_scene::sound::TriggerSoundLimited {
                object_id: prim,
                sound: Uuid::from_u128(0x610),
                volume: 0.8,
                min: [at[0] - 200.0, at[1] - 200.0, at[2] - 200.0],
                max: [at[0] + 200.0, at[1] + 200.0, at[2] + 200.0],
            })
            .unwrap();
        // A round trip through the frame thread, so the trigger above has been
        // served by the time it answers.
        let placed = frame
            .chat_positions(&agents.iter().map(|(agent, _)| *agent).collect::<Vec<_>>())
            .unwrap()
            .wait()
            .await
            .unwrap();
        for (agent, x) in agents {
            let found = *placed
                .get(&agent)
                .unwrap_or_else(|| panic!("{agent}: not a logged-in presence"));
            assert_eq!(found, [x, at[1], at[2]], "{agent}: the pose moved");
        }

        let mut heard = Vec::new();
        for (agent, feed) in &feeds {
            for packet in feed.take_avatar_packets(usize::MAX) {
                if let ferroan_scene::AvatarPacket::TriggeredSound(sound) = packet {
                    heard.push((*agent, sound));
                }
            }
        }
        assert_eq!(
            heard.len(),
            1,
            "only the presence inside the configured 42.5 m is served, got {heard:?}"
        );
        let (served, packet) = &heard[0];
        assert_eq!(*served, agents[0].0, "the farther presence was served");
        assert_eq!(packet.sound_id, Uuid::from_u128(0x610));
        assert_eq!(
            packet.handle, handle,
            "the frame carries RegionInfo.RegionHandle, not 0"
        );
        assert_eq!(packet.position, part.group_position);
    }

    /// `HandleSoundTrigger` (`LLClientView.cs` 9516–9525) invokes
    /// `OnSoundTrigger` with the circuit's agent id as the owner, the object and
    /// the parent, and the packet's own three ids are never read. Nothing else
    /// in the crate reaches that substitution: the frame tests call
    /// `TerrainFrame::trigger_sound` directly with the ids they choose, and
    /// `a_recorded_sound_trigger_packet_decodes_to_the_frame_post` stops at the
    /// post. So an arm that read `sound_id` for all three, or that dropped the
    /// substitution altogether, would leave the suite green. This drives
    /// `SceneCall::SoundTrigger` through `scene_call` and reads the three ids
    /// back out of the delivered packet.
    #[tokio::test]
    async fn a_viewer_sound_trigger_through_scene_call_carries_the_agents_three_ids() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(0x61d);
        let feed = frame.new_feed();
        frame
            .attach(
                agent,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Sound".to_owned(),
                        last_name: "Trigger".to_owned(),
                        title: String::new(),
                        visual_params: vec![1],
                        texture: vec![4],
                        height: 1.9,
                        hover: 0.0,
                    }),
                    teleport_flags: 1 << 7,
                    rights: ferroan_scene::DeleteRights::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        let pose = ferroan_scene::Presence {
            position: [128.0, 128.0, 25.0],
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: 255.0,
        };
        frame
            .post_login(agent, pose, Uuid::nil())
            .unwrap()
            .wait()
            .await
            .unwrap();
        // `arrive` is what gives a posted pose the actor that makes it a root,
        // and only a root is served.
        frame
            .arrive(agent, pose, [1.0, 0.0, 0.0])
            .unwrap()
            .wait()
            .await
            .unwrap();

        let sound = Uuid::from_u128(0x610);
        let position = [130.0, 128.0, 25.0];
        let handle = 0x202_0000_0007u64;
        let gain = 0.75f32;
        scene_call(
            &frame,
            agent,
            SceneCall::SoundTrigger {
                sound_id: sound,
                gain,
                position,
                handle,
            },
        )
        .reply()
        .await
        .unwrap();
        // A round trip through the frame thread, so the post above has been
        // served by the time it answers.
        frame
            .chat_positions(&[agent])
            .unwrap()
            .wait()
            .await
            .unwrap();

        let heard: Vec<_> = feed
            .take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                ferroan_scene::AvatarPacket::TriggeredSound(sound) => Some(sound),
                _ => None,
            })
            .collect();
        assert_eq!(heard.len(), 1, "the triggering agent hears its own sound");
        let packet = &heard[0];
        assert_eq!(packet.sound_id, sound);
        assert_eq!(
            packet.owner_id, agent,
            "HandleSoundTrigger passes the agent for the owner"
        );
        assert_eq!(packet.object_id, agent, "and for the object");
        assert_eq!(packet.parent_id, agent, "and for the parent");
        assert_eq!(packet.handle, handle);
        assert_eq!(packet.position, position);
        assert_eq!(packet.gain, gain);
    }

    /// `RequestRegionInfo` (141, Q714) through `scene_call`: the arm routes to
    /// the frame, and the frame answers with one `RegionInfo` packet to the
    /// agent that asked.
    ///
    /// Three arms of this match are stubs that refuse, and they cover four
    /// variants between them — `SetRegionInfo`, the two (260) terrain writes,
    /// which share one arm through its `|` pattern, and
    /// `refreshmapvisibility`. The login-scene closure intercepts all four
    /// before the frame, so an arm written as another stub would leave the
    /// suite green while every viewer's Region tab stayed empty. This drives
    /// the call through `scene_call` and reads the packet back out of the
    /// requester's own feed.
    ///
    /// The agent is nobody in particular: not the estate owner and not a
    /// manager, and no gate is consulted on this route. That is the pin's
    /// shape, not an oversight — `HandleRequestRegionInfo`
    /// (`LLClientView.cs` 11352-11356) invokes `OnRegionInfoRequest` and
    /// `HandleRegionInfoRequest` (`EstateManagementModule.cs` 1894-1920) reads
    /// no permission, so every client that can ask can read the Region tab.
    /// Q715's `getinfo` is the row that gates on `CanIssueEstateCommand`
    /// (`LLClientView.cs` 11025), and a gate added here would make this test
    /// red for the wrong reason.
    #[tokio::test]
    async fn a_region_info_request_through_scene_call_reaches_the_requester() {
        let frame = TerrainFrame::start_without_map().unwrap();
        let agent = Uuid::from_u128(0x714);
        let feed = frame.new_feed();
        frame
            .attach(
                agent,
                ferroan_scene::ViewerLink {
                    feed: Arc::clone(&feed),
                    seeds_sent: Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    circuit_open: Arc::new(std::sync::atomic::AtomicBool::new(true)),
                    look: Arc::new(ferroan_scene::AvatarLook {
                        first_name: "Region".to_owned(),
                        last_name: "Info".to_owned(),
                        title: String::new(),
                        visual_params: vec![1],
                        texture: vec![4],
                        height: 1.9,
                        hover: 0.0,
                    }),
                    teleport_flags: 1 << 7,
                    rights: ferroan_scene::DeleteRights::default(),
                    viewer_god: false,
                },
            )
            .unwrap()
            .wait()
            .await
            .unwrap();
        frame
            .set_region_info_model(ferroan_scene::RegionInfoModel {
                sim_name: "Q714 Route".to_owned(),
                region_type: "Basic".to_owned(),
                ..Default::default()
            })
            .unwrap()
            .wait()
            .await
            .unwrap();

        scene_call(&frame, agent, SceneCall::RequestRegionInfo)
            .reply()
            .await
            .unwrap();
        // A round trip through the frame thread, so the post above has been
        // served by the time it answers.
        frame
            .chat_positions(&[agent])
            .unwrap()
            .wait()
            .await
            .unwrap();

        let heard: Vec<_> = feed
            .take_avatar_packets(usize::MAX)
            .into_iter()
            .filter_map(|packet| match packet {
                ferroan_scene::AvatarPacket::RegionInfo(info) => Some(*info),
                _ => None,
            })
            .collect();
        assert_eq!(heard.len(), 1, "one RegionInfo to the viewer who asked");
        assert_eq!(heard[0].agent_data.agent_id, agent);
        assert_eq!(heard[0].region_info.sim_name, b"Q714 Route\0");
        assert_eq!(heard[0].region_info2.product_name, b"Basic\0");
    }
}

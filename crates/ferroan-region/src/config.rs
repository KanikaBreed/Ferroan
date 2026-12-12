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
// Ported to Rust for Ferroan from
//   Source/OpenSim.Framework/RegionInfo.cs (ReadNiniConfig)
//   Source/OpenSim.Framework/NetworkServersInfo.cs
//   Source/OpenSim.ApplicationPlugins.LoadRegions/RegionLoaderFileSystem.cs
//   Source/OpenSim.Server.RegionServer/OpenSimBase.cs (CreateRegion)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs (map configuration)
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs (CompleteMovement)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs (constructor)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPClient.cs (constructor)
//   Source/OpenSim.Framework/Util.cs (GetConfigVarFromSections)
//   Source/OpenSim.Framework/ServiceAuth/ServiceAuth.cs (Create)
//   Source/OpenSim.Framework/GridInfo.cs (OSHHTPHost host/port URI validation)
//   KanikaBreed/OpenSim-Tranquillity @ 40432e0f83d3802434f898a4e28687bd977d5cf5
// Stored scale limits follow Scene.cs and RegionInfo.cs at c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// Permission settings follow Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs
// and the startup checks in Source/OpenSim.Server.RegionServer/OpenSimBase.cs and
// Source/OpenSim.ApplicationPlugins.RegionModulesController/RegionModulesControllerPlugin.cs
// at c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

// Child view settings follow Source/OpenSim.Region.Framework/Scenes/Scene.cs
// and ScenePresence.cs at c401bceecd1684832ae8ba86a31b5ee01a4ded7b.

//! The single region used by P2.0d. INI syntax, includes and substitutions
//! belong to ferroan-config. Interactive creation, XML regions, variable
//! region sizes and TLS listeners remain unsupported and are refused.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use ferroan_client::{
    CLIENT_MAX_BPS, CLIENT_MAX_BPS_RANGE, CapGrantSet, CircuitThrottle, CircuitTiming,
    HandshakeConfig, SCENE_MAX_BPS,
};
use ferroan_config::{Config, RegionLoad};
use ferroan_diag::{self, Kind, TIMER_MILLISECONDS, TIMER_SECONDS};
use ferroan_http::control_plane::{ControlPlaneAccess, ControlPlaneError};
use uuid::Uuid;

#[derive(Debug, thiserror::Error)]
pub enum RegionConfigError {
    #[error(transparent)]
    Ini(#[from] ferroan_config::ConfigError),
    #[error("[{section}] {key}: {reason}")]
    Value {
        section: String,
        key: &'static str,
        reason: &'static str,
    },
    #[error("required permission module {0:?} was not found")]
    MissingPermissionModule(String),
    #[error("regionload_regionsdir must define exactly one region across all INI files")]
    RegionCount,
    #[error("XML region files are not supported; use INI region configuration")]
    XmlRegions,
    #[error(transparent)]
    ControlPlane(#[from] ControlPlaneError),
}

/// Scene.RegionViewDistance settings for child discovery (Pin8 Scene.cs
/// 975-995 and ScenePresence.cs 725-730). The circuit retains its draw distance.
#[derive(Clone, Copy)]
pub struct RegionViewDistances {
    minimum: f32,
    pub(crate) maximum: f32,
}

impl RegionViewDistances {
    pub(crate) fn read(server: &Config) -> Result<Self, RegionConfigError> {
        let read = |key, default| match server.get("Startup", key) {
            None => Ok(default),
            Some(text) => text
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| value("Startup", key, "expected a finite distance")),
        };
        let maximum = read("MaxRegionsViewDistance", 255.)?.min(read("MaxDrawDistance", 512.)?);
        let minimum = read("MinRegionsViewDistance", 96.)?.max(96.).min(maximum);
        Ok(Self { minimum, maximum })
    }

    pub fn for_draw_distance(&self, draw_distance: f32) -> f32 {
        (draw_distance + 64.).clamp(self.minimum, self.maximum)
    }

    /// `MinRegionViewDistance` and `MaxRegionViewDistance` after the ini clamp.
    pub fn limits(&self) -> (f32, f32) {
        (self.minimum, self.maximum)
    }
}

/// Resolved public settings. Deliberately no Debug: region_secret is private.
#[derive(Clone)]
pub struct RegionConfig {
    pub id: Uuid,
    pub name: String,
    pub scope_id: Uuid,
    pub region_view: RegionViewDistances,
    /// Map tiles, as written in Regions.ini. Registration uses metres.
    pub location: [u32; 2],
    pub size: [u32; 2],
    pub udp_bind: SocketAddr,
    pub http_bind: SocketAddr,
    pub external_host: String,
    pub server_uri: String,
    pub grid_server_uri: String,
    pub presence_server_uri: String,
    pub grid_user_server_uri: String,
    pub groups: crate::groups::GroupsClient,
    /// Remote user aliases. Disabled unless `[Modules] UserAliasServices` is
    /// `RemoteUserAliasServicesConnector` and `[UserAliasService]` is present.
    pub alias: crate::alias::AliasClient,
    pub control_plane: ControlPlaneAccess,
    pub estate_owner: Uuid,
    /// `IgnoreEstateMinorAccessControl` under `[EstateManagement]`, as
    /// `EstateManagementModule.Initialise` reads it (EstateManagementModule.cs
    /// 94): true when the section is present and the key is absent, false
    /// without the section (the field initializer, 60). `RegionLoaded`
    /// (122-123) sets `EstateSettings.DoDenyMinors` to its negation, and
    /// `DenyMinors` is `DoDenyMinors && m_DenyMinors` (EstateSettings.cs
    /// 236-239), so the estate row's stored bit is enforced only when this is
    /// false. The shipped `RegionServerDefaults.ini` 636-645 carries the
    /// section with the key commented out, so a stock region does not enforce.
    pub estate_ignore_minors: bool,
    /// `IgnoreEstatePaymentAccessControl`, the same shape for
    /// `DenyAnonymous` (EstateSettings.cs 156-159, 308).
    pub estate_ignore_anonymous: bool,
    pub staff_permissions: StaffPermissions,
    /// The region's `Permissions.PropagatePermissions()` for a copy to
    /// inventory: the `propagate_permissions` key (code default true) under
    /// enforcement, false under bypass, and true without the permissions
    /// module (`Scene.Permissions.cs` 236–248 has no handler then).
    pub propagate_permissions: bool,
    /// `allow_grid_gods` after `force_grid_gods_only`. Code default is false.
    /// `RegionServerDefaults.ini` sets it true, and a region process loads that
    /// file as inimaster.
    pub allow_grid_gods: bool,
    /// `region_owner_is_god`. Forced off when `force_grid_gods_only` is set.
    pub region_owner_is_god: bool,
    /// `region_manager_is_god`. Forced off when `force_grid_gods_only` is set.
    pub region_manager_is_god: bool,
    /// `automatic_gods`: the GodController fills the initial `viewergodlevel`
    /// with the rights level, so a god account is `IsViewerUIGod` from
    /// creation. Code default is false.
    pub automatic_gods: bool,
    /// `implicit_gods`: god actions without god mode. The constructor's
    /// `implicit_gods` branch suppresses `automatic_gods`' viewer level, so
    /// this reads false for the viewer-god flag. Code default is false.
    pub implicit_gods: bool,
    /// `[UserAccountService] UserAccountServerURI`. Empty skips the level lookup.
    pub user_account_server_uri: String,
    /// This grid's gatekeeper, which tells a GridUser visitor's name from a
    /// resident's for `UUIDNameRequest`.
    pub grid_home: crate::names::GridHome,
    /// Estate connection, resolved like `EstateDataService`: DatabaseService
    /// `ConnectionString`, then `EstateConnectionString`, then
    /// `[EstateDataStore] ConnectionString`. Absent means no estate tables.
    pub estate_store: Option<String>,
    /// Estate provider, resolved like `EstateDataService`: DatabaseService
    /// `StorageProvider`, then `[EstateDataStore] StorageProvider` when that
    /// key is present. A SQLite connection with no provider is SQLite.
    pub estate_kind: Option<ferroan_scene::ObjectStoreKind>,
    pub handshake: HandshakeConfig,
    pub circuit_timing: CircuitTiming,
    /// `[ClientStack.LindenUDP]` client and scene throttle caps.
    pub circuit_throttle: CircuitThrottle,
    /// Deadline for ViaLogin circuits which have not opened a viewer connection.
    /// Zero retains the C# legacy behavior of waiting until region shutdown.
    pub login_connect_wait: std::time::Duration,
    /// `[Startup] enableflyslow`: flying with a direction plays `FLYSLOW`.
    /// A value other than true or false stops startup. The region passes
    /// this to the frame (`TerrainFrame::set_fly_slow`) before logins.
    pub fly_slow: bool,
    /// `[Startup] UseSceneBackup`, `UpdateStorageEveryNFrames` and the two
    /// persistence windows. `PeriodicBackup` starts true. It is not an ini key.
    pub backup: ferroan_scene::BackupPolicy,
    /// Server identity sent in AgentMovementComplete, like Scene.GetSimulatorVersion.
    pub channel_version: String,
    pub region_secret: Uuid,
    /// Robust xinventory base. Empty when this region has no inventory service.
    pub inventory_server_uri: String,
    /// Robust asset service base. Empty when this region has no asset service.
    pub asset_server_uri: String,
    /// `[AvatarService] AvatarServerURI`. Empty skips `getavatar` and uses the
    /// constructor appearance. The region does not serve the avatar service.
    pub avatar_server_uri: String,
    /// True when `[LibraryService]` is present. The tree is loaded in-process.
    pub library_enabled: bool,
    pub library_name: String,
    /// Resolved by [`Self::load`] against the region directory. [`Self::from_configs`] leaves this empty.
    pub library_file: Option<PathBuf>,
    pub cap_grants: CapGrantSet,
    pub monitoring: MonitoringSettings,
    /// Stdout, `LOGDIR`, JSON, OTLP and the remote console. Not `Debug`.
    pub logs: ferroan_log::Settings,
    /// `[Terrain] InitialTerrain` (`pinhead-island` when absent): the map a
    /// region store with no `terrain` and no `bakedterrain` row gets. The
    /// terrain rows live in [`Self::object_store`], as C#'s
    /// `SimulationDataService` keeps prims, settings and terrain in one store.
    /// A SQLite file that is not on disk runs it without storing it.
    pub initial_terrain: ferroan_scene::InitialTerrain,
    /// SceneGraph's optional clamp on the scale of restored world prims.
    pub prim_scale_limits: Option<ferroan_scene::PrimScaleLimits>,
    /// Size limits applied when a restored part would receive a physics actor.
    /// Always set, including when [`Self::prim_scale_limits`] is absent.
    pub physics_scale_limits: ferroan_scene::PhysicsScaleLimits,
    /// Whether stored prims can acquire physics actors on admission.
    pub collidable_prims: bool,
    /// `[Startup] physical_prim`, default true: whether a flag edit can make
    /// an actor physical (`Scene.PhysicalPrims`).
    pub physical_prims: bool,
    /// The engine layout the pin's `ResolveScriptEngine` reads at each
    /// script start: `[Startup] DefaultScriptEngine` (`YEngine` when absent,
    /// `Scene.cs` 1077), `[YEngine] Enabled` and `[InWorldz.Phlox] Enabled`
    /// (false when absent, as each engine reads it). A value other than true
    /// or false stops startup, as Nini's `GetBoolean` throws at the pin. The
    /// region start routes each loaded item with it, and a compile refusal on
    /// a YEngine route is the `script.yengine-only` refusal (D125).
    pub script_engines: ferroan_scene::EngineLayout,
    /// `[Startup] UseTrashOnDelete`, default true: a Delete copies the group
    /// to the owner's Trash folder (or Lost and Found for another owner's
    /// object) instead of removing it without a copy (`Scene.m_useTrashOnDelete`,
    /// `Scene.Inventory.cs` 2962). The region passes this to the frame
    /// (`TerrainFrame::set_use_trash_on_delete`) before logins.
    pub use_trash_on_delete: bool,
    /// The linkset capacity `LinkPartsToGroup` refuses a merge against:
    /// `[Startup] LinksetPrims`, default 0 (`Scene.cs` 1048), replaced by the
    /// region's own `LinksetPrims` in its Regions.ini section when that reads
    /// positive (`RegionInfo.cs` 683, `Scene.cs` 1049–1051). A negative value
    /// leaves the C# `> 0` gate open, so it reads 0, and the D42 hard cap of
    /// `MAX_LINKSET_PRIMS` stands as the only bound (Q71). A positive value
    /// above the cap stays as configured here, but the bound clamps it to the
    /// cap where a link runs (`ferroan-scene`'s `effective_capacity`): the
    /// backup refuses to write such a linkset, the store refuses to load it
    /// and the physics cook refuses it, so an unclamped merge would leave the
    /// region running a linkset none of the layers can persist or cook.
    pub linkset_prims: u32,
    /// `RegionInfo.ObjectCapacity`. Regions.ini `MaxPrims`, default 15,000.
    /// A value that is not a signed 32-bit integer stops startup.
    pub object_capacity: i32,
    /// `[Economy]`: the region's money module (Q614). The default is the
    /// shipped region — the master ini's section exists with every key
    /// commented out, so the module is registered with the Nini defaults.
    /// A value that is not a signed 32-bit integer, a float or `true`/`false`
    /// stops startup, as the pin's `GetInt`/`GetFloat`/`GetBoolean` throwing
    /// out of `Initialise` does.
    pub money: ferroan_scene::money::MoneyModuleConfig,
    /// `RegionInfo.AgentCapacity` (`RegionInfo.cs` 293, 698). The region's own
    /// section reads `MaxAgents`, default 100 — the same section and the same
    /// `GetInt` as `MaxPrims`, so this is not a `[Startup]` key. The
    /// `RegionInfo` packet sends it as `RegionInfo2.HardMaxAgents`
    /// (`LLClientView.cs` 6660). A value that is not a signed 32-bit integer
    /// stops startup, as `MaxPrims` does.
    pub agent_capacity: i32,
    /// `[NPC]`: the region's NPC module and its per-scene creation cap (Q627).
    /// The default is the shipped region — the master ini's `[NPC]` section
    /// exists with every key commented (2829–2850), so the module is enabled
    /// with the Nini defaults and the cap at its field initial, 40. A missing
    /// section leaves the module off, as it leaves `BotManager` off
    /// (`BotManager.cs` 184–189). A value that is not a signed 32-bit integer
    /// or `true`/`false` stops startup, as the pin's `GetInt`/`GetBoolean`
    /// throwing out of `Initialise` does.
    pub npc: ferroan_scene::npc::NpcModuleConfig,
    /// Region store for prims. `[SimulationDataStore]` replaces
    /// `[DatabaseService]` when its key is present. SQLite, MySQL and
    /// PostgreSQL providers are kept. A null provider leaves this empty.
    pub object_store: Option<ObjectStore>,
    /// `[ClientStack.LindenUDP] CaptureFile`. Empty leaves datagram capture off.
    pub udp_capture: Option<PathBuf>,
    /// `[ClientStack.LindenUDP] SupportViewerObjectsCache`. Absent means on,
    /// matching `LLUDPServer`'s field default. The harness writes false for the
    /// full-update captures.
    pub viewer_objects_cache: bool,
    /// `[InterestManagement] UpdatePrioritizationScheme` when that key is set.
    /// Absent leaves the shipped default. Startup warns when the value is not
    /// `BestAvatarResponsiveness`. This process does not compute another scheme.
    pub prioritization_scheme: Option<String>,
    /// `[InterestManagement] ReprioritizationInterval`, milliseconds. Code
    /// default is 5000 (`Scene.cs` 1270; the constructor reads the key at
    /// 1195–1196). `RegionServerDefaults.ini` sets 2000, and a region process
    /// loads that file as inimaster. The key is absent only with inimaster
    /// none or a custom master.
    pub reprioritization_interval_ms: f32,
    /// `[InterestManagement] RootReprioritizationDistance`, already clamped
    /// to at least 32 m. Absent is 32. The shipped file sets 10.0.
    pub root_reprioritization_distance: f32,
    /// `[InterestManagement] ObjectsCullingByDistance`. Absent is false.
    /// Applied when true; the viewer object cache no longer turns it off
    /// (Q387), because a returning group is queued `CancelKill | UpdateProbe`
    /// (`LLClientView.cs` 5962–5967).
    pub objects_culling_by_distance: bool,
    /// `[ClientStack.LindenUDP] SupportViewerObjectsCache`. Absent is true,
    /// as `LLUDPServer` starts. `HandlerRegionHandshakeReply` stores the
    /// agent's flags here (`LLClientView.cs` 9311–9323), and the empty-cache
    /// bit decides whether a re-entry probes the group or sends it in full.
    pub support_viewer_objects_cache: bool,
    /// The region server ini. The frame passes it to `Physics::start`, so
    /// `[Jolt]` keys apply (`PhysicsStepRate = 0` is one step) and a
    /// `[Startup] physics` value other than `Jolt` logs the D110 warning.
    pub server: Config,
}

/// Status and metrics settings. Not `Debug`: the managed-stats password is private.
#[derive(Clone)]
pub struct MonitoringSettings {
    /// `[Monitoring] Enabled`. Absent means true, as in `MonitorModule`.
    pub monitor_enabled: bool,
    /// Loopback metrics listener. `None` unless `[Monitoring] Metrics` is true.
    pub metrics_listen: Option<SocketAddr>,
    /// `Startup.ManagedStatsRemoteFetchURI`. Empty leaves the route unregistered.
    pub managed_stats_uri: String,
    /// `Startup.ManagedStatsRemoteFetchPassword`. Empty means the route is open.
    pub managed_stats_password: String,
    /// `[WebStats] enabled`. Absent means false.
    pub web_stats: bool,
}

impl RegionConfig {
    pub fn load(load: &RegionLoad) -> Result<Self, RegionConfigError> {
        let resolved = load.load()?;
        let directory = resolved
            .config
            .get("Startup", "regionload_regionsdir")
            .unwrap_or("Regions")
            .trim();
        let regions_path = load.config_dir.join(Path::new(directory));
        let regions = load_regions(&regions_path)?;
        let mut region = Self::from_configs(&resolved.config, &regions)?;
        region.library_file = library_file(&load.config_dir, &resolved.config)?;
        Ok(region)
    }

    pub async fn resolve_control_plane(&mut self) -> Result<(), RegionConfigError> {
        self.control_plane.resolve().await?;
        Ok(())
    }

    pub fn from_configs(server: &Config, regions: &Config) -> Result<Self, RegionConfigError> {
        let mut names = regions.section_names();
        let name = names.next().ok_or(RegionConfigError::RegionCount)?;
        if names.next().is_some() {
            return Err(RegionConfigError::RegionCount);
        }
        if name.is_empty() || name.len() > 256 {
            return Err(value(name, "region name", "must contain 1 to 256 bytes"));
        }
        let id = uuid(regions, name, "RegionUUID", None)?;
        if id.is_nil() {
            return Err(value(name, "RegionUUID", "must not be zero"));
        }
        let location = required(regions, name, "Location")?;
        let (x, y) = location.split_once(',').ok_or_else(|| {
            value(
                name,
                "Location",
                "expected two map coordinates separated by a comma",
            )
        })?;
        let coordinate = |text: &str| -> Result<u32, RegionConfigError> {
            let tile: u32 = text
                .trim()
                .parse()
                .map_err(|_| value(name, "Location", "expected unsigned map coordinates"))?;
            if tile > i32::MAX as u32 / 256 {
                return Err(value(
                    name,
                    "Location",
                    "coordinate exceeds the grid's signed metre range",
                ));
            }
            Ok(tile)
        };
        let location = [coordinate(x)?, coordinate(y)?];
        // Util.GetConfigVarFromSections visits Map, then Startup; the latter
        // overrides values already found, including an explicitly empty value.
        let generate_maps = server
            .get("Startup", "GenerateMaptiles")
            .or_else(|| server.get("Map", "GenerateMaptiles"))
            .unwrap_or("true");
        if !generate_maps.eq_ignore_ascii_case("false") {
            return Err(value(
                "Map",
                "GenerateMaptiles",
                "P5.58 (Q674) generates, encodes and stores the tiles; set false until it lands",
            ));
        }
        // `Scene.cs` 1105–1118, the `GenerateMaptiles` false branch. The pin
        // installs the resolved value on `RegionSettings.TerrainImageID`: the
        // `[Map]`/`[Startup]` `MaptileStaticUUID` when its text is not the zero
        // UUID and parses, and the region section's own `MaptileStaticUUID`
        // otherwise (`RegionInfo.cs` 686–691). It logs only the fallback, and
        // logs it even when that reads zero.
        //
        // **Nothing in Ferroan serves that asset**, so a region that names one is
        // refused rather than started advertising a map texture the store does
        // not hold. This is the refusal `origin/main` carried before P5.57 read
        // the key, and the alternative the review offered: installing the value
        // needs both halves of the pin's chain, the settings row's id — which
        // P5.58 (Q674) writes — and the grid region record's `regionMapTexture`,
        // which `grid.rs` sends as the zero UUID for every region and which the
        // pin fills from the *stored* `TerrainImageID` when no config key names
        // one (`IGridService.cs` 295 and 428). Sending the config value alone
        // would fix the configured region and leave the migrated one wrong, so
        // it is not a half of this row's. P5.57's "installs `MaptileStaticUUID`"
        // clause therefore stays open, recorded as D196, and
        // `docs/found/Q672.md` records what the full install needs.
        //
        // Refusing either key is the refusal the pin's install would produce:
        // the installed value is non-nil exactly when the global key is non-nil
        // or, with it nil, the region section's is. The precedence between the
        // two keys decides *which* asset a later row installs and has no
        // observable effect while none does, so it is recorded here and not
        // carried as code.
        //
        // A key that does not parse stops startup here rather than falling back
        // as the pin does, because Ferroan reports a malformed configuration
        // value instead of ignoring it (AGENTS.md 6). D196 records the
        // divergence and `docs/found/Q672.md` its measurement.
        let map_section = if server.get("Startup", "MaptileStaticUUID").is_some() {
            "Startup"
        } else {
            "Map"
        };
        let global_tile = uuid(server, map_section, "MaptileStaticUUID", Some(Uuid::nil()))?;
        let region_tile = uuid(regions, name, "MaptileStaticUUID", Some(Uuid::nil()))?;
        if !global_tile.is_nil() || !region_tile.is_nil() {
            return Err(value(
                name,
                "MaptileStaticUUID",
                "P5.57 (Q672) reads the key and nothing serves the asset; P5.58 (Q674) writes the settings row's map tile id",
            ));
        }
        let mut size = [256, 256];
        for (index, key) in ["SizeX", "SizeY"].into_iter().enumerate() {
            size[index] = number(regions, name, key, "256")?;
            if size[index] != 256 {
                return Err(value(name, key, "P2.0d supports 256 metre regions"));
            }
        }
        let udp_ip = ip(regions, name, "InternalAddress", "0.0.0.0")?;
        let udp_port = port(regions, name, "InternalPort", "9000")?;
        let http_ip = ip(server, "Network", "bind_ip_address", "0.0.0.0")?;
        let http_port = port(server, "Network", "http_listener_port", "9000")?;
        if boolean(server, "Network", "http_listener_ssl")?
            || boolean(server, "Network", "https_listener")?
        {
            return Err(value(
                "Network",
                "http_listener_ssl",
                "TLS listeners are not implemented",
            ));
        }
        if boolean(regions, name, "ResolveAddress")? {
            return Err(value(
                name,
                "ResolveAddress",
                "startup DNS rewriting is not implemented",
            ));
        }
        let external_host = required(regions, name, "ExternalHostName")?;
        if external_host == "SYSTEMIP"
            || external_host.len() > 253
            || external_host
                .chars()
                .any(|c| c.is_whitespace() || matches!(c, '/' | '\\' | '?' | '#' | '@'))
        {
            return Err(value(
                name,
                "ExternalHostName",
                "give an explicit IP address or host name",
            ));
        }
        let server_uri = format!("http://{external_host}:{http_port}/");
        check_uri(&server_uri).map_err(|reason| value(name, "ExternalHostName", reason))?;
        let grid_server_uri = required(server, "GridService", "GridServerURI")?;
        check_uri(grid_server_uri)
            .map_err(|reason| value("GridService", "GridServerURI", reason))?;
        let presence_server_uri = required(server, "PresenceService", "PresenceServerURI")?;
        check_uri(presence_server_uri)
            .map_err(|reason| value("PresenceService", "PresenceServerURI", reason))?;
        let grid_user_server_uri = required(server, "GridUserService", "GridUserServerURI")?;
        check_uri(grid_user_server_uri)
            .map_err(|reason| value("GridUserService", "GridUserServerURI", reason))?;
        // GridUserServicesConnector uses OSHHTPHost.URI, a host/port base;
        // unlike the other connectors it does not accept a service path prefix.
        if reqwest::Url::parse(grid_user_server_uri)
            .map_err(|_| {
                value(
                    "GridUserService",
                    "GridUserServerURI",
                    "expected an HTTP service URI",
                )
            })?
            .path()
            != "/"
        {
            return Err(value(
                "GridUserService",
                "GridUserServerURI",
                "expected a host/port base without a path prefix",
            ));
        }
        reject_unsupported_auth(server)?;
        let inventory_server_uri = optional_uri(server, "InventoryService", "InventoryServerURI")?;
        let asset_server_uri = optional_uri(server, "AssetService", "AssetServerURI")?;
        let avatar_server_uri = optional_uri(server, "AvatarService", "AvatarServerURI")?;
        let (library_enabled, library_name) = library_settings(server)?;
        let estate_owner = uuid(
            server,
            "Estates",
            "DefaultEstateOwnerUUID",
            Some(Uuid::nil()),
        )?;
        let (estate_ignore_minors, estate_ignore_anonymous) = estate_access_ignores(server)?;
        let product_name = regions.get(name, "RegionType").unwrap_or("");
        if product_name.len() > 4096 {
            return Err(value(name, "RegionType", "exceeds 4096 bytes"));
        }
        // RegionSettings is not an INI section. The handshake owner stays the
        // INI estate owner. Admission may replace it from the estate tables.
        let staff_permissions = StaffPermissions::read(server)?;
        let propagate_permissions = match staff_permissions {
            // No module: `ScenePermissions.PropagatePermissions` finds no
            // handler and answers true.
            StaffPermissions::NoModule => true,
            // `PermissionsModule.PropagatePermissions` answers false while
            // server-side object permissions are off.
            StaffPermissions::Bypass => false,
            StaffPermissions::Enforce => permission_flag(server, "propagate_permissions", true)?,
        };
        // The GodController reads the god keys itself at every presence,
        // with or without a permissions module (`GodController.cs` 74–112),
        // so Ferroan reads them unconditionally; the module decides only the
        // admission handlers. Under `NoModule` the rights fold's manager
        // check answers true for every agent, because
        // `Scene.Permissions.IsEstateManager` finds no handler and returns
        // true (`Scene.Permissions.cs` 926–938); `StaffGate` models that.
        let (allow_grid_gods, region_owner_is_god, region_manager_is_god) =
            crate::staff::fold_god_flags(
                permission_flag(server, "allow_grid_gods", false)?,
                permission_flag(server, "region_owner_is_god", false)?,
                permission_flag(server, "region_manager_is_god", false)?,
                permission_flag(server, "force_grid_gods_only", false)?,
            );
        let (automatic_gods, implicit_gods) = (
            permission_flag(server, "automatic_gods", false)?,
            permission_flag(server, "implicit_gods", false)?,
        );
        let user_account_server_uri =
            optional_uri(server, "UserAccountService", "UserAccountServerURI")?;
        let grid_home = crate::names::GridHome::from_config(server, &server_uri);
        let mut handshake = HandshakeConfig::for_region(id);
        handshake.sim_name = name.to_owned();
        handshake.product_name = product_name.to_owned();
        handshake.estate_owner = estate_owner;
        let scales = scale_limits(server, regions, name)?;
        Ok(Self {
            id,
            name: name.to_owned(),
            region_view: RegionViewDistances::read(server)?,
            scope_id: uuid(regions, name, "ScopeID", Some(Uuid::nil()))?,
            location,
            size,
            udp_bind: SocketAddr::new(udp_ip, udp_port),
            http_bind: SocketAddr::new(http_ip, http_port),
            external_host: external_host.to_owned(),
            server_uri,
            grid_server_uri: grid_server_uri.to_owned(),
            presence_server_uri: presence_server_uri.to_owned(),
            grid_user_server_uri: grid_user_server_uri.to_owned(),
            control_plane: ControlPlaneAccess::from_config(server)?,
            estate_owner,
            estate_ignore_minors,
            estate_ignore_anonymous,
            staff_permissions,
            propagate_permissions,
            allow_grid_gods,
            region_owner_is_god,
            region_manager_is_god,
            automatic_gods,
            implicit_gods,
            user_account_server_uri,
            groups: crate::groups::GroupsClient::from_config(server)?,
            alias: crate::alias::AliasClient::from_config(server)?,
            grid_home,
            estate_store: estate_connection(server),
            estate_kind: estate_provider(server),
            handshake,
            circuit_timing: circuit_timing(server)?,
            circuit_throttle: circuit_throttle(server)?,
            login_connect_wait: login_connect_wait(server)?,
            fly_slow: boolean(server, "Startup", "enableflyslow")?,
            backup: backup_policy(server)?,
            channel_version: concat!("Ferroan ", env!("CARGO_PKG_VERSION")).to_owned(),
            region_secret: Uuid::new_v4(),
            inventory_server_uri,
            asset_server_uri,
            avatar_server_uri,
            library_enabled,
            library_name,
            library_file: None,
            cap_grants: crate::caps_policy::cap_grants(server)?,
            monitoring: monitoring_settings(server)?,
            logs: ferroan_log::Settings::from_config(
                "ferroan-region",
                server,
                Some(name),
                Some(id),
            )
            .map_err(log_config_error)?,
            initial_terrain: ferroan_scene::InitialTerrain::from_name(
                server
                    .get("Terrain", "InitialTerrain")
                    .unwrap_or(ferroan_scene::DEFAULT_INITIAL_TERRAIN),
            ),
            prim_scale_limits: scales.clamp,
            physics_scale_limits: scales.physics,
            collidable_prims: boolean_or(server, "Startup", "collidable_prim", true)?,
            physical_prims: boolean_or(server, "Startup", "physical_prim", true)?,
            script_engines: script_engines(server)?,
            use_trash_on_delete: boolean_or(server, "Startup", "UseTrashOnDelete", true)?,
            linkset_prims: linkset_prims(server, regions, name)?,
            object_capacity: object_capacity(regions, name)?,
            money: money_config(server)?,
            agent_capacity: agent_capacity(regions, name)?,
            npc: npc_config(server)?,
            object_store: object_store(server),
            udp_capture: server
                .get("ClientStack.LindenUDP", "CaptureFile")
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            viewer_objects_cache: boolean_or(
                server,
                "ClientStack.LindenUDP",
                "SupportViewerObjectsCache",
                true,
            )?,
            prioritization_scheme: server
                .get("InterestManagement", "UpdatePrioritizationScheme")
                .map(str::to_owned),
            reprioritization_interval_ms: interest_f32(server, "ReprioritizationInterval", 5000.0)?,
            root_reprioritization_distance: interest_f32(
                server,
                "RootReprioritizationDistance",
                32.0,
            )?
            .max(32.0),
            objects_culling_by_distance: boolean_or(
                server,
                "InterestManagement",
                "ObjectsCullingByDistance",
                false,
            )?,
            support_viewer_objects_cache: boolean_or(
                server,
                "ClientStack.LindenUDP",
                "SupportViewerObjectsCache",
                true,
            )?,
            server: server.clone(),
        })
    }

    pub fn handle(&self) -> u64 {
        (u64::from(self.location[0]) * 256) << 32 | (u64::from(self.location[1]) * 256)
    }

    /// CompleteMovement's initial zero-camera/zero-velocity fallback.
    /// `position` is the login start, or the terrain-lifted start when the
    /// caller has a heightmap. Land packets are attached by the dispatcher.
    pub fn arrival(&self, position: [f32; 3]) -> ferroan_client::ArrivalConfig {
        ferroan_client::ArrivalConfig {
            position,
            look_at: [0.99, 0.042, 0.0],
            region_handle: self.handle(),
            channel_version: self.channel_version.clone(),
            land: Vec::new(),
            overlay: Vec::new(),
            // `serve_agent` overwrites this from the accepted login.
            teleport_flags: 0,
            crossing_flags: 0,
            avatar: None,
            teleport: None,
            source_hop: None,
            return_slot: None,
            updates: None,
            bake: None,
        }
    }
}

/// True when the ini names a scheme other than the one this region computes.
///
/// An absent key does not warn. C# falls back when the name is missing or
/// unrecognized. A name that is set, including `SimpleAngularDistance`, is
/// still `BestAvatarResponsiveness` here until that scheme is queued.
pub fn prioritization_scheme_differs(scheme: Option<&str>) -> bool {
    scheme.is_some_and(|value| {
        !value
            .trim()
            .eq_ignore_ascii_case("BestAvatarResponsiveness")
    })
}

fn login_connect_wait(server: &Config) -> Result<std::time::Duration, RegionConfigError> {
    let seconds = server
        .get("Startup", "LoginConnectWaitSeconds")
        .unwrap_or("120")
        .trim()
        .parse::<i32>()
        .map_err(|_| {
            value(
                "Startup",
                "LoginConnectWaitSeconds",
                "expected signed 32-bit seconds",
            )
        })?;
    Ok(std::time::Duration::from_secs(seconds.max(0) as u64))
}

fn load_regions(directory: &Path) -> Result<Config, RegionConfigError> {
    const MAX_DIRECTORY_ENTRIES: usize = 4096;
    const MAX_INI_FILES: usize = 256;
    const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
    let failure = |error: std::io::Error| ferroan_config::ConfigError::Io {
        path: directory.display().to_string(),
        message: error.to_string(),
    };
    let entries = std::fs::read_dir(directory).map_err(failure)?;
    let mut paths = Vec::new();
    for (index, entry) in entries.enumerate() {
        if index >= MAX_DIRECTORY_ENTRIES {
            return Err(ferroan_config::ConfigError::Limit {
                what: "region directory entries",
            }
            .into());
        }
        let entry = entry.map_err(failure)?;
        if entry.file_type().map_err(failure)?.is_dir() {
            continue;
        }
        let path = entry.path();
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        let matches = |expected: &str| {
            if cfg!(windows) {
                extension.eq_ignore_ascii_case(expected)
            } else {
                extension == expected
            }
        };
        if matches("xml") {
            return Err(RegionConfigError::XmlRegions);
        }
        if matches("ini") {
            if paths.len() >= MAX_INI_FILES {
                return Err(ferroan_config::ConfigError::Limit {
                    what: "region INI file count",
                }
                .into());
            }
            paths.push(path);
        }
    }
    paths.sort();
    let mut selected = None;
    let mut total_bytes = 0u64;
    for path in paths {
        total_bytes = total_bytes.saturating_add(std::fs::metadata(&path).map_err(failure)?.len());
        if total_bytes > MAX_TOTAL_BYTES {
            return Err(ferroan_config::ConfigError::Limit {
                what: "region INI total bytes",
            }
            .into());
        }
        let config = Config::parse_file(&path)?;
        // Each section in each file creates a region in C#. Do not merge files:
        // identical section names in two files still represent two regions.
        let count = config.section_names().count();
        if count > 1 || (count == 1 && selected.is_some()) {
            return Err(RegionConfigError::RegionCount);
        }
        if count == 1 {
            selected = Some(config);
        }
    }
    selected.ok_or(RegionConfigError::RegionCount)
}

fn reject_unsupported_auth(config: &Config) -> Result<(), RegionConfigError> {
    // ServiceAuth.Create uses Network first and the service section last.
    // At the pin, None, none, an empty value and TrustedGridAuthentication add
    // no Authorization header (TrustedGrid's signer is null). This region
    // accepts those four and does not implement signing. BasicHttpAuthentication
    // adds credentials, and any other value is refused: C#'s default branch
    // accepts unknown names, which this row does not ask for.
    for section in [
        "Network",
        "GridService",
        "PresenceService",
        "GridUserService",
        "InventoryService",
        "AssetService",
    ] {
        let setting = config
            .get(section, "AuthType")
            .or_else(|| config.get("Network", "AuthType"))
            .unwrap_or("None");
        if !matches!(setting, "None" | "none" | "" | "TrustedGridAuthentication") {
            return Err(value(
                section,
                "AuthType",
                "only None, none, an empty value, or TrustedGridAuthentication is supported by this region",
            ));
        }
    }
    Ok(())
}

fn log_config_error(error: ferroan_log::LogError) -> RegionConfigError {
    match error {
        ferroan_log::LogError::Format => {
            value("Monitoring", "LogFormat", "must be json, plain or text")
        }
        ferroan_log::LogError::Endpoint => value(
            "Monitoring",
            "OtlpEndpoint",
            "must be an http URL without credentials",
        ),
        ferroan_log::LogError::Host => value(
            "Monitoring",
            "OtlpEndpoint",
            "host is longer than 253 bytes (otlp.host-bytes)",
        ),
        ferroan_log::LogError::Size => value(
            "Monitoring",
            "OtlpEndpoint",
            "is longer than 2048 bytes (otlp.endpoint-bytes)",
        ),
        ferroan_log::LogError::Lookup => value(
            "Monitoring",
            "OtlpEndpoint",
            "host lookup timed out (otlp.dns)",
        ),
        ferroan_log::LogError::Busy => value(
            "Monitoring",
            "OtlpEndpoint",
            "host lookup is already running (otlp.lookups)",
        ),
        ferroan_log::LogError::Origin => value(
            "Network",
            "ConsoleAllowedOrigin",
            "is not a valid header value",
        ),
        ferroan_log::LogError::Directory(_)
        | ferroan_log::LogError::Export(_)
        | ferroan_log::LogError::AlreadyInstalled => {
            value("Monitoring", "OtlpEndpoint", "could not be applied")
        }
    }
}

pub(crate) fn value(section: &str, key: &'static str, reason: &'static str) -> RegionConfigError {
    RegionConfigError::Value {
        section: section.to_owned(),
        key,
        reason,
    }
}

fn required<'a>(
    config: &'a Config,
    section: &str,
    key: &'static str,
) -> Result<&'a str, RegionConfigError> {
    config
        .get(section, key)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| value(section, key, "is required"))
}

fn circuit_timing(config: &Config) -> Result<CircuitTiming, RegionConfigError> {
    const SECTION: &str = "ClientStack.LindenUDP";
    let rto = |key, fallback| -> Result<Duration, RegionConfigError> {
        let milliseconds = number(config, SECTION, key, "0")?;
        if milliseconds > i32::MAX as u32 {
            ferroan_diag::refuse(
                TIMER_MILLISECONDS,
                Kind::Hard,
                i32::MAX as u64,
                u64::from(milliseconds),
                key,
            );
            return Err(value(
                SECTION,
                key,
                "must fit a positive signed millisecond timer",
            ));
        }
        // LLUDPClient treats zero as "use the default", not an immediate retry.
        Ok(Duration::from_millis(u64::from(if milliseconds == 0 {
            fallback
        } else {
            milliseconds
        })))
    };
    let silence = |key, fallback| -> Result<Duration, RegionConfigError> {
        let seconds = number(config, SECTION, key, fallback)?;
        // C# multiplies GetInt by 1000. Refuse nonpositive/overflowing timers
        // rather than accepting a disabled or wrapped inactivity bound.
        if seconds == 0 || seconds > i32::MAX as u32 / 1000 {
            ferroan_diag::refuse(
                TIMER_SECONDS,
                Kind::Hard,
                (i32::MAX as u32 / 1000) as u64,
                u64::from(seconds),
                key,
            );
            return Err(value(
                SECTION,
                key,
                "must be positive seconds fitting a signed millisecond timer",
            ));
        }
        Ok(Duration::from_secs(u64::from(seconds)))
    };
    Ok(CircuitTiming {
        default_rto: rto("DefaultRTO", 1000)?,
        max_rto: rto("MaxRTO", 3000)?,
        ack_timeout: silence("AckTimeout", "60")?,
        paused_ack_timeout: silence("PausedAckTimeout", "300")?,
    })
}

/// `ThrottleRates.cs` lines 82-86 and `LLUDPServer.cs` lines 414 and 455.
fn circuit_throttle(config: &Config) -> Result<CircuitThrottle, RegionConfigError> {
    const SECTION: &str = "ClientStack.LindenUDP";
    if !config.section_names().any(|name| name == SECTION) {
        // Without the section C# reads neither key and the scene bucket is 0.
        return Ok(CircuitThrottle {
            client_max_bps: CLIENT_MAX_BPS,
            scene_max_bps: 0,
        });
    }
    // ThrottleRates reads the client cap inside a try. A value that is not an
    // integer throws and leaves the default; a parsed value is clamped.
    let client_max_bps = match config.get(SECTION, "client_throttle_max_bps") {
        None => CLIENT_MAX_BPS,
        Some(text) => match csharp_int(text) {
            Some(rate) => rate.clamp(*CLIENT_MAX_BPS_RANGE.start(), *CLIENT_MAX_BPS_RANGE.end()),
            None => CLIENT_MAX_BPS,
        },
    };
    // LLUDPServer reads the scene cap with no try, so a bad value stops startup.
    let scene_max_bps = match config.get(SECTION, "scene_throttle_max_bps") {
        None => SCENE_MAX_BPS,
        Some(text) => csharp_int(text).ok_or_else(|| {
            value(
                SECTION,
                "scene_throttle_max_bps",
                "expected a signed 32-bit integer",
            )
        })?,
    };
    Ok(CircuitThrottle {
        client_max_bps,
        scene_max_bps,
    })
}

/// `RegionInfo` reads `MaxPrims` from the region section. Absent keeps 15,000.
/// `GetInt` throws when the text is not a signed 32-bit integer.
fn object_capacity(regions: &Config, name: &str) -> Result<i32, RegionConfigError> {
    match regions.get(name, "MaxPrims") {
        None => Ok(15_000),
        Some(text) => csharp_int(text)
            .ok_or_else(|| value(name, "MaxPrims", "expected a signed 32-bit integer")),
    }
}

/// `RegionInfo.AgentCapacity` reads `MaxAgents` from the same region section,
/// two lines below `MaxPrims` (`RegionInfo.cs` 677 and 698). Absent keeps 100.
/// `JoltConfig.cs` 419 names both as region-section keys.
fn agent_capacity(regions: &Config, name: &str) -> Result<i32, RegionConfigError> {
    match regions.get(name, "MaxAgents") {
        None => Ok(100),
        Some(text) => csharp_int(text)
            .ok_or_else(|| value(name, "MaxAgents", "expected a signed 32-bit integer")),
    }
}

/// Nini `GetInt`: `Convert.ToInt32` of the text, surrounding white space and
/// a sign allowed.
fn csharp_int(text: &str) -> Option<i32> {
    text.trim().parse().ok()
}

/// `[Economy]`: `SampleMoneyModule.ReadConfigAndPopulate` (248–284) at Pin10.
///
/// The module name is read from `economymodule`, then `EconomyModule` — Nini's
/// keys and section names are case-sensitive, and the pin tries both
/// spellings (254–256). An empty or missing name leaves the shipped module
/// enabled; any other name, `None` included, disables it and returns before
/// the price reads (258–263), so a disabled module's prices are the pin's
/// field initials (86–101) and nothing ever reads them: the module registers
/// nothing and sends no economy packet and no balance reply.
///
/// The shipped region merges the master `RegionServerDefaults.ini`
/// (`ConfigurationLoader.cs` 82), whose `[Economy]` section (2384–2402) exists
/// with every key commented out, so the `GetInt`/`GetFloat`/`GetBoolean`
/// defaults apply: `PriceUpload` 0 (274), `PriceGroupCreate` −1 (282),
/// `PricePublicObjectDecay` 4 (270), `SellEnabled` true (283). Ferroan's code
/// defaults are those shipped values. The pin's other field-initial path —
/// the section entirely absent, which leaves `PricePublicObjectDecay` at its
/// field initial 0 (95, not 4) — needs a replaced `inimaster`, which Ferroan
/// has no equivalent of, so it is not modelled (docs/found/Q614.md).
///
/// A value that is not an integer, a float, or `true`/`false` stops startup,
/// as the pin's `GetInt`/`GetFloat` throwing `FormatException` and
/// `GetBoolean` throwing `ArgumentException` out of `Initialise` does.
fn money_config(
    server: &Config,
) -> Result<ferroan_scene::money::MoneyModuleConfig, RegionConfigError> {
    let mut config = ferroan_scene::money::MoneyModuleConfig::default();
    let mut name = server.get("Economy", "economymodule").unwrap_or("");
    if name.is_empty() {
        name = server.get("Economy", "EconomyModule").unwrap_or("");
    }
    if !name.is_empty() && name != ferroan_scene::money::NAME {
        config.enabled = false;
        return Ok(config);
    }
    // The pin's read order (268–283); any bad value stops startup, so the
    // order only decides which one is named.
    config.price_energy_unit = economy_int(server, "PriceEnergyUnit", 0)?;
    config.price_object_claim = economy_int(server, "PriceObjectClaim", 0)?;
    config.price_public_object_decay = economy_int(server, "PricePublicObjectDecay", 4)?;
    config.price_public_object_delete = economy_int(server, "PricePublicObjectDelete", 0)?;
    config.price_parcel_claim = economy_int(server, "PriceParcelClaim", 0)?;
    config.price_parcel_claim_factor = economy_float(server, "PriceParcelClaimFactor", 1.0)?;
    config.price_upload = economy_int(server, "PriceUpload", 0)?;
    config.price_rent_light = economy_int(server, "PriceRentLight", 0)?;
    config.teleport_min_price = economy_int(server, "TeleportMinPrice", 0)?;
    config.teleport_price_exponent = economy_float(server, "TeleportPriceExponent", 2.0)?;
    config.energy_efficiency = economy_float(server, "EnergyEfficiency", 1.0)?;
    config.price_object_rent = economy_float(server, "PriceObjectRent", 0.0)?;
    config.price_object_scale_factor = economy_float(server, "PriceObjectScaleFactor", 10.0)?;
    config.price_parcel_rent = economy_int(server, "PriceParcelRent", 0)?;
    config.price_group_create = economy_int(server, "PriceGroupCreate", -1)?;
    config.sell_enabled = boolean_or(server, "Economy", "SellEnabled", true)?;
    Ok(config)
}

/// Nini `GetInt` over `[Economy]`: absent keeps `default`; the pin's
/// `Convert.ToInt32` throws on text that is not an integer, which stops
/// startup here as [`RegionConfigError`].
fn economy_int(config: &Config, key: &'static str, default: i32) -> Result<i32, RegionConfigError> {
    match config.get("Economy", key) {
        None => Ok(default),
        Some(text) => csharp_int(text)
            .ok_or_else(|| value("Economy", key, "expected a signed 32-bit integer")),
    }
}

/// Nini `GetFloat` over `[Economy]`: absent keeps `default`. The pin's
/// `Convert.ToSingle` accepts `NaN`, `Infinity` and an overflowing magnitude
/// (it returns infinity, not an error), so this filters nothing beyond the
/// parse itself.
fn economy_float(
    config: &Config,
    key: &'static str,
    default: f32,
) -> Result<f32, RegionConfigError> {
    match config.get("Economy", key) {
        None => Ok(default),
        Some(text) => text
            .trim()
            .parse::<f32>()
            .ok()
            .ok_or_else(|| value("Economy", key, "expected a number")),
    }
}

/// `[NPC]`: `NPCModule.Initialise` (54–76) at Pin10, and the same test
/// `BotManager.Initialise` takes before it starts its navigation poll
/// (`BotManager.cs` 184–197).
///
/// The module is enabled only when the section exists and `Enabled` is true,
/// and that key defaults to true (58). A missing `[NPC]` leaves both modules
/// off; the shipped section — every key commented,
/// `RegionServerDefaults.ini` 2829–2850 — leaves both on with the Nini
/// defaults. The four option flags and the cap are read only inside
/// `if (Enabled)` (60–75), so a disabled module keeps `NPCOptionsFlags.None`
/// (59) and the cap field's initial 40 (48) whatever the section sets; the
/// oracle's `disabled-keeps-initial-cap` variant records that. Nini's section
/// and key names are case-sensitive, so a lowercase `enabled` or flag key
/// misses its read (`lower-key-miss`, `lower-flag-miss`) and a section spelled
/// `[npc]` is not the one `Configs["NPC"]` finds: `section-lower-miss` records
/// `enabled false` for it, so the exact-case test at the section is recorded
/// too and not only at the keys.
///
/// A value that is not `true`/`false`, or not a signed 32-bit integer, stops
/// startup, as Nini's `GetBoolean` throwing `ArgumentException` and `GetInt`
/// throwing `FormatException` — or `OverflowException` past the i32 range —
/// out of `Initialise` does. The oracle records both throw types; Ferroan
/// names one reason for either and neither changes the outcome.
fn npc_config(server: &Config) -> Result<ferroan_scene::npc::NpcModuleConfig, RegionConfigError> {
    if !server.section_names().any(|name| name == "NPC") {
        return Ok(ferroan_scene::npc::NpcModuleConfig::disabled());
    }
    let mut config = ferroan_scene::npc::NpcModuleConfig::disabled();
    config.enabled = boolean_or(server, "NPC", "Enabled", true)?;
    if config.enabled {
        config.allow_not_owned = boolean_or(server, "NPC", "AllowNotOwned", true)?;
        config.allow_sense_as_avatar = boolean_or(server, "NPC", "AllowSenseAsAvatar", true)?;
        config.allow_clone_other_avatars =
            boolean_or(server, "NPC", "AllowCloneOtherAvatars", true)?;
        config.no_npc_group = boolean_or(server, "NPC", "NoNPCGroup", true)?;
        config.max_npcs_per_scene = npc_int(server)?;
    }
    Ok(config)
}

/// Nini `GetInt` over `[NPC] MaxNumberNPCsPerScene`: absent keeps the field
/// initial 40 (`NPCModule.cs` 48, 74). [`csharp_int`] is the `trim` and `i32`
/// parse the region already applies to a region's `MaxPrims`, and the oracle
/// records both ends of its rule from the pin: `+12` answers 12 and `007`
/// answers 7, while `seven` throws `FormatException` and `2147483648` throws
/// `OverflowException` out of `Initialise`. Ferroan stops startup for all four
/// the same way, and `npc_verdicts_match_the_npc_oracle` compares them.
fn npc_int(config: &Config) -> Result<i32, RegionConfigError> {
    match config.get("NPC", "MaxNumberNPCsPerScene") {
        None => Ok(ferroan_scene::npc::DEFAULT_MAX_NPCS_PER_SCENE),
        Some(text) => csharp_int(text).ok_or_else(|| {
            value(
                "NPC",
                "MaxNumberNPCsPerScene",
                "expected a signed 32-bit integer",
            )
        }),
    }
}

fn number(
    config: &Config,
    section: &str,
    key: &'static str,
    default: &str,
) -> Result<u32, RegionConfigError> {
    config
        .get(section, key)
        .unwrap_or(default)
        .trim()
        .parse()
        .map_err(|_| value(section, key, "expected an unsigned integer"))
}

fn port(
    config: &Config,
    section: &str,
    key: &'static str,
    default: &str,
) -> Result<u16, RegionConfigError> {
    let port = number(config, section, key, default)?;
    u16::try_from(port)
        .ok()
        .filter(|value| *value != 0)
        .ok_or_else(|| value(section, key, "expected a port from 1 to 65535"))
}

fn uuid(
    config: &Config,
    section: &str,
    key: &'static str,
    default: Option<Uuid>,
) -> Result<Uuid, RegionConfigError> {
    match config.get(section, key) {
        Some(text) => {
            Uuid::parse_str(text.trim()).map_err(|_| value(section, key, "expected a UUID"))
        }
        None => default.ok_or_else(|| value(section, key, "is required")),
    }
}

fn ip(
    config: &Config,
    section: &str,
    key: &'static str,
    default: &str,
) -> Result<IpAddr, RegionConfigError> {
    let text = config.get(section, key).unwrap_or(default).trim();
    if text.is_empty() {
        return Ok(IpAddr::V4(Ipv4Addr::UNSPECIFIED));
    }
    text.parse()
        .map_err(|_| value(section, key, "expected an IP address"))
}

fn monitoring_settings(server: &Config) -> Result<MonitoringSettings, RegionConfigError> {
    let monitor_enabled = match server.get("Monitoring", "Enabled") {
        None => true,
        Some(text) => match text.trim().to_ascii_lowercase().as_str() {
            "true" => true,
            "false" => false,
            _ => {
                return Err(value("Monitoring", "Enabled", "expected true or false"));
            }
        },
    };
    let metrics_listen = if boolean(server, "Monitoring", "Metrics")? {
        Some(metrics_listen_address(server)?)
    } else {
        None
    };
    let managed_stats_uri = server
        .get("Startup", "ManagedStatsRemoteFetchURI")
        .unwrap_or("")
        .trim()
        .to_owned();
    if !managed_stats_uri.is_empty()
        && (managed_stats_uri.len() > 64
            || !managed_stats_uri
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'))
    {
        return Err(value(
            "Startup",
            "ManagedStatsRemoteFetchURI",
            "expected one ASCII path segment",
        ));
    }
    let managed_stats_password = server
        .get("Startup", "ManagedStatsRemoteFetchPassword")
        .unwrap_or("")
        .to_owned();
    if managed_stats_password.len() > 256
        || managed_stats_password
            .bytes()
            .any(|byte| byte == b'\n' || byte == b'\r' || byte == 0)
    {
        return Err(value(
            "Startup",
            "ManagedStatsRemoteFetchPassword",
            "expected a single line of at most 256 bytes",
        ));
    }
    Ok(MonitoringSettings {
        monitor_enabled,
        metrics_listen,
        managed_stats_uri,
        managed_stats_password,
        web_stats: boolean(server, "WebStats", "enabled")?,
    })
}

fn metrics_listen_address(server: &Config) -> Result<SocketAddr, RegionConfigError> {
    match server
        .get("Monitoring", "Listen")
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        None => Ok(SocketAddr::from((Ipv4Addr::LOCALHOST, 9109))),
        Some(text) => text
            .parse()
            .map_err(|_| value("Monitoring", "Listen", "expected host:port")),
    }
}

/// Which Pin8 permissions handlers participate in full-region admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StaffPermissions {
    NoModule,
    Bypass,
    Enforce,
}

impl StaffPermissions {
    pub(crate) fn read(config: &Config) -> Result<Self, RegionConfigError> {
        let modules = config
            .get("Permissions", "permissionmodules")
            .or_else(|| config.get("Startup", "permissionmodules"))
            .unwrap_or("DefaultPermissionsModule");
        let secure = config.get("Startup", "SecurePermissionsLoading").is_none()
            || boolean(config, "Startup", "SecurePermissionsLoading")?;
        let mut default_loaded = false;
        for name in modules.split(',').map(str::trim) {
            let loaded = match name {
                "DefaultPermissionsModule" => {
                    config.get("Modules", "Setup_DefaultPermissionsModule") != Some("disabled")
                }
                "PrimLimitsModule" => {
                    config.get("Modules", "Setup_PrimLimitsModule") != Some("disabled")
                }
                _ => false,
            };
            if secure && !loaded {
                return Err(RegionConfigError::MissingPermissionModule(name.to_owned()));
            }
            default_loaded |= loaded && name == "DefaultPermissionsModule";
        }
        if !default_loaded {
            return Ok(Self::NoModule);
        }
        if permission_flag(config, "serverside_object_permissions", true)? {
            Ok(Self::Enforce)
        } else {
            Ok(Self::Bypass)
        }
    }
}

/// The two `[EstateManagement]` ignore keys, as
/// `EstateManagementModule.Initialise` reads them (EstateManagementModule.cs
/// 88-97): with the section present each key defaults to true, and without it
/// the module's fields keep their initializer, false (60-61). `RegionLoaded`
/// (118-124) sets `EstateSettings.DoDenyMinors`/`DoDenyAnonymous` to their
/// negations, and the estate row's stored bits answer through the getters
/// `DoDenyMinors && m_DenyMinors` (EstateSettings.cs 236-239, 156-159), so the
/// region enforces a stored bit only when its ignore is false. The section is
/// read under its own name only — no `[Startup]` or `[Permissions]` fallback,
/// which `permission_flag` below models for the keys the module reads through
/// `GetConfigVarFromSections`. Only `true` and `false` are accepted, as the
/// other ini booleans here are.
fn estate_access_ignores(config: &Config) -> Result<(bool, bool), RegionConfigError> {
    if !config
        .section_names()
        .any(|name| name == "EstateManagement")
    {
        return Ok((false, false));
    }
    let minors = estate_ignore_key(config, "IgnoreEstateMinorAccessControl")?;
    let anonymous = estate_ignore_key(config, "IgnoreEstatePaymentAccessControl")?;
    Ok((minors, anonymous))
}

fn estate_ignore_key(config: &Config, key: &'static str) -> Result<bool, RegionConfigError> {
    match nonempty(config, "EstateManagement", key) {
        None => Ok(true),
        Some(text) => match text.to_ascii_lowercase().as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(value("EstateManagement", key, "expected true or false")),
        },
    }
}

/// `[Permissions]` overwrites `[Startup]`, as `GetConfigVarFromSections` does.
/// A missing key keeps `default`. Only `true` and `false` are accepted.
fn permission_flag(
    config: &Config,
    key: &'static str,
    default: bool,
) -> Result<bool, RegionConfigError> {
    let permissions = nonempty(config, "Permissions", key);
    let startup = nonempty(config, "Startup", key);
    let (section, raw) = if permissions.is_some() {
        ("Permissions", permissions)
    } else {
        ("Startup", startup)
    };
    match raw {
        None => Ok(default),
        Some(text) => match text.to_ascii_lowercase().as_str() {
            "true" => Ok(true),
            "false" => Ok(false),
            _ => Err(value(section, key, "expected true or false")),
        },
    }
}

fn nonempty<'a>(config: &'a Config, section: &str, key: &str) -> Option<&'a str> {
    config
        .get(section, key)
        .map(str::trim)
        .filter(|text| !text.is_empty())
}

/// Connection and driver for the region object store. The driver is `StorageProvider`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectStore {
    pub connection: String,
    pub kind: ferroan_scene::ObjectStoreKind,
}

/// `[SimulationDataStore]` replaces `[DatabaseService]` for a key that is present.
/// A SQLite provider, a MySQL provider, a PostgreSQL provider, or a SQLite connection with no provider, is the object store.
fn object_store(config: &Config) -> Option<ObjectStore> {
    let mut provider = nonempty(config, "DatabaseService", "StorageProvider").map(str::to_owned);
    let mut connection = nonempty(config, "DatabaseService", "ConnectionString").map(str::to_owned);
    if config
        .get("SimulationDataStore", "StorageProvider")
        .is_some()
    {
        provider = nonempty(config, "SimulationDataStore", "StorageProvider").map(str::to_owned);
    }
    if config
        .get("SimulationDataStore", "ConnectionString")
        .is_some()
    {
        connection = nonempty(config, "SimulationDataStore", "ConnectionString").map(str::to_owned);
    }
    let connection = connection?;
    let kind = provider_kind(provider.as_deref(), &connection)?;
    Some(ObjectStore { connection, kind })
}

fn provider_kind(
    provider: Option<&str>,
    connection: &str,
) -> Option<ferroan_scene::ObjectStoreKind> {
    match provider {
        Some(provider) if provider.to_ascii_lowercase().contains("null") => None,
        Some(provider) if provider.to_ascii_lowercase().contains("sqlite") => {
            Some(ferroan_scene::ObjectStoreKind::Sqlite)
        }
        Some(provider) if provider.to_ascii_lowercase().contains("mysql") => {
            Some(ferroan_scene::ObjectStoreKind::Mysql)
        }
        Some(provider)
            if provider.to_ascii_lowercase().contains("pgsql")
                || provider.to_ascii_lowercase().contains("postgres") =>
        {
            Some(ferroan_scene::ObjectStoreKind::Postgres)
        }
        Some(_) => None,
        None if sqlite_connection(connection) => Some(ferroan_scene::ObjectStoreKind::Sqlite),
        None => None,
    }
}

fn sqlite_connection(connection: &str) -> bool {
    let lower = connection.to_ascii_lowercase();
    if lower.contains("uri=file:") {
        return !lower.contains("mode=memory");
    }
    lower.contains("data source=") && lower.contains("version=3") && !lower.contains("database=")
}

/// Later keys replace earlier ones. An empty value clears the string.
fn estate_provider(config: &Config) -> Option<ferroan_scene::ObjectStoreKind> {
    let mut provider = nonempty(config, "DatabaseService", "StorageProvider");
    if config.get("EstateDataStore", "StorageProvider").is_some() {
        provider = nonempty(config, "EstateDataStore", "StorageProvider");
    }
    let connection = estate_connection(config).unwrap_or_default();
    provider_kind(provider, &connection)
}

fn estate_connection(config: &Config) -> Option<String> {
    let mut current = None;
    for (section, key) in [
        ("DatabaseService", "ConnectionString"),
        ("DatabaseService", "EstateConnectionString"),
        ("EstateDataStore", "ConnectionString"),
    ] {
        if config.get(section, key).is_some() {
            current = nonempty(config, section, key).map(str::to_owned);
        }
    }
    current
}

struct ScaleSettings {
    clamp: Option<ferroan_scene::PrimScaleLimits>,
    physics: ferroan_scene::PhysicsScaleLimits,
}

/// Scene.cs and RegionInfo.cs at Pin8 c401bceecd: positive region sizes
/// override Startup; the region setting can enable the startup clamp.
/// Physical limits are always applied by ClampScale. The nonphysical pair is
/// also the ClampPrimSize pass when that flag is set.
fn scale_limits(
    server: &Config,
    regions: &Config,
    name: &str,
) -> Result<ScaleSettings, RegionConfigError> {
    fn size(
        config: &Config,
        section: &str,
        key: &'static str,
        default: f32,
    ) -> Result<f32, RegionConfigError> {
        config.get(section, key).map_or(Ok(default), |s| {
            s.trim()
                .parse::<f32>()
                .ok()
                .filter(|n| n.is_finite())
                .ok_or_else(|| value(section, key, "expected a finite number"))
        })
    }
    fn region_int(
        regions: &Config,
        name: &str,
        key: &'static str,
    ) -> Result<i32, RegionConfigError> {
        regions
            .get(name, key)
            .unwrap_or("0")
            .trim()
            .parse::<i32>()
            .map_err(|_| value(name, key, "expected an integer"))
    }
    let startup_min = size(server, "Startup", "NonPhysicalPrimMin", 0.001)?;
    let startup_max = size(server, "Startup", "NonPhysicalPrimMax", 256.0)?;
    let region_min = size(regions, name, "NonPhysicalPrimMin", 0.0)?;
    let region_max = region_int(regions, name, "NonPhysicalPrimMax")?;
    let startup_phys_min = size(server, "Startup", "PhysicalPrimMin", 0.01)?;
    let startup_phys_max = size(server, "Startup", "PhysicalPrimMax", 10.0)?;
    let region_phys_min = size(regions, name, "PhysicalPrimMin", 0.0)?;
    let region_phys_max = region_int(regions, name, "PhysicalPrimMax")?;
    let startup_clamp = boolean(server, "Startup", "ClampPrimSize")?;
    let region_clamp = boolean(regions, name, "ClampPrimSize")?;
    let min = if region_min > 0.0 {
        region_min
    } else {
        startup_min
    };
    let max = if region_max > 0 {
        region_max as f32
    } else {
        startup_max
    };
    let phys_min = if region_phys_min > 0.0 {
        region_phys_min
    } else {
        startup_phys_min
    };
    let phys_max = if region_phys_max > 0 {
        region_phys_max as f32
    } else {
        startup_phys_max
    };
    let nonphys_min = min.max(0.001);
    let nonphys_max = max.min(65536.0);
    Ok(ScaleSettings {
        clamp: (startup_clamp || region_clamp).then_some(ferroan_scene::PrimScaleLimits {
            min: nonphys_min,
            max: nonphys_max,
        }),
        physics: ferroan_scene::PhysicsScaleLimits {
            nonphys_min,
            nonphys_max,
            phys_min: phys_min.max(0.01),
            phys_max: phys_max.min(2048.0),
        },
    })
}

pub(crate) fn boolean(
    config: &Config,
    section: &str,
    key: &'static str,
) -> Result<bool, RegionConfigError> {
    boolean_or(config, section, key, false)
}

/// `[InterestManagement]` float. Absent uses `default`. A non-finite value
/// stops startup, as the other distance readers do.
fn interest_f32(
    config: &Config,
    key: &'static str,
    default: f32,
) -> Result<f32, RegionConfigError> {
    match config.get("InterestManagement", key) {
        None => Ok(default),
        Some(text) => text
            .trim()
            .parse::<f32>()
            .ok()
            .filter(|value| value.is_finite())
            .ok_or_else(|| value("InterestManagement", key, "expected a finite number")),
    }
}

/// `UseSceneBackup` defaults true. `UpdateStorageEveryNFrames` defaults to 200.
/// A value outside 1..=`MAX_BACKUP_FRAMES` stops startup. The second counts are
/// `GetLong` results multiplied by 10_000_000. Overflow stops startup.
fn backup_policy(server: &Config) -> Result<ferroan_scene::BackupPolicy, RegionConfigError> {
    let use_backup = boolean_or(server, "Startup", "UseSceneBackup", true)?;
    let every_n_frames = match server.get("Startup", "UpdateStorageEveryNFrames") {
        None => ferroan_scene::DEFAULT_BACKUP_FRAMES,
        Some(text) => {
            let configured = text.trim().parse::<i64>().map_err(|_| {
                value(
                    "Startup",
                    "UpdateStorageEveryNFrames",
                    "expected a signed integer",
                )
            })?;
            ferroan_scene::backup_interval(configured).map_err(|_| {
                value(
                    "Startup",
                    "UpdateStorageEveryNFrames",
                    "expected a frame count from 1 to 1000000",
                )
            })?
        }
    };
    let min_ticks = persist_ticks(
        server,
        "MinimumTimeBeforePersistenceConsidered",
        ferroan_scene::DEFAULT_MIN_SECONDS,
    )?;
    let max_ticks = persist_ticks(
        server,
        "MaximumTimeBeforePersistenceConsidered",
        ferroan_scene::DEFAULT_MAX_SECONDS,
    )?;
    Ok(ferroan_scene::BackupPolicy {
        use_backup,
        periodic: true,
        every_n_frames,
        min_ticks,
        max_ticks,
    })
}

/// The linkset capacity `LinkPartsToGroup` refuses a merge against:
/// `[Startup] LinksetPrims`, default 0 (`Scene.cs` 1048, `GetInt` with the
/// field's zero initial value), replaced by the region's own `LinksetPrims`
/// when that reads positive — `RegionInfo` reads it from the region's
/// Regions.ini section with a 0 default (`RegionInfo.cs` 683) and `Scene.cs`
/// 1049–1051 overrides the startup capacity with it. A value that is not a
/// signed 32-bit integer stops startup, as each `GetInt` throws; a negative
/// one reads 0, as the C# `> 0` gate does (Q71).
fn linkset_prims(server: &Config, regions: &Config, name: &str) -> Result<u32, RegionConfigError> {
    // The pin parses the region section first: `RegionInfo` reads its
    // section's `LinksetPrims` when the region config loads (`RegionInfo.cs`
    // 683, the `RegionInfo` built at `OpenSim.cs` 727 before `CreateRegion`
    // hands it to the `Scene` constructor that reads `[Startup]` at
    // `Scene.cs` 1048), so a bad region value throws before the startup key
    // is read. This function resolves the startup default first and then
    // applies the region override, matching the value resolution at
    // `Scene.cs` 1048–1051; with both values bad it names the startup key
    // where the pin's throw names the region section. Both stop startup
    // either way (docs/found/Q71.md, 10 December review NIT).
    let startup = match server.get("Startup", "LinksetPrims") {
        None => 0,
        Some(text) => text
            .trim()
            .parse::<i32>()
            .map_err(|_| value("Startup", "LinksetPrims", "expected a signed integer"))?,
    };
    let region = match regions.get(name, "LinksetPrims") {
        None => 0,
        Some(text) => csharp_int(text)
            .ok_or_else(|| value(name, "LinksetPrims", "expected a signed 32-bit integer"))?,
    };
    let effective = if region > 0 { region } else { startup };
    Ok(u32::try_from(effective).unwrap_or(0))
}

fn persist_ticks(
    server: &Config,
    key: &'static str,
    default_seconds: i64,
) -> Result<i64, RegionConfigError> {
    let seconds = match server.get("Startup", key) {
        None => default_seconds,
        Some(text) => text
            .trim()
            .parse::<i64>()
            .map_err(|_| value("Startup", key, "expected a signed integer"))?,
    };
    seconds
        .checked_mul(ferroan_scene::TICKS_PER_SECOND)
        .ok_or_else(|| {
            value(
                "Startup",
                key,
                "expected a persistence window that fits in ticks",
            )
        })
}

/// The region's engine layout for the script start's routing (see
/// [`RegionConfig::script_engines`]). Each engine reads `Enabled` only from
/// its own section, and an absent section or key leaves it unloaded
/// (`XMREngine.cs` 196-204, `PhloxEngine.cs` 251-258).
pub(crate) fn script_engines(
    server: &Config,
) -> Result<ferroan_scene::EngineLayout, RegionConfigError> {
    let default_engine = server
        .get("Startup", "DefaultScriptEngine")
        .unwrap_or("YEngine");
    let yengine = boolean(server, "YEngine", "Enabled")?;
    let phlox = boolean(server, "InWorldz.Phlox", "Enabled")?;
    Ok(ferroan_scene::EngineLayout::from_region(
        default_engine,
        yengine,
        phlox,
    ))
}

pub(crate) fn boolean_or(
    config: &Config,
    section: &str,
    key: &'static str,
    default: bool,
) -> Result<bool, RegionConfigError> {
    let Some(text) = config.get(section, key) else {
        return Ok(default);
    };
    match text.to_ascii_lowercase().as_str() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(value(section, key, "expected true or false")),
    }
}

fn optional_uri(
    config: &Config,
    section: &str,
    key: &'static str,
) -> Result<String, RegionConfigError> {
    match config
        .get(section, key)
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        None => Ok(String::new()),
        Some(text) => {
            check_uri(text).map_err(|reason| value(section, key, reason))?;
            Ok(text.to_owned())
        }
    }
}

fn library_settings(config: &Config) -> Result<(bool, String), RegionConfigError> {
    if !config.section_names().any(|name| name == "LibraryService") {
        return Ok((false, String::new()));
    }
    let name = config
        .get("LibraryService", "LibraryName")
        .unwrap_or("OpenSim Library")
        .trim();
    if name.len() > 256 {
        return Err(value("LibraryService", "LibraryName", "exceeds 256 bytes"));
    }
    Ok((true, name.to_owned()))
}

/// `DefaultLibrary` may be absolute. A relative path is joined to the region directory.
fn library_file(config_dir: &Path, config: &Config) -> Result<Option<PathBuf>, RegionConfigError> {
    if !config.section_names().any(|name| name == "LibraryService") {
        return Ok(None);
    }
    let Some(raw) = config
        .get("LibraryService", "DefaultLibrary")
        .map(str::trim)
        .filter(|text| !text.is_empty())
    else {
        return Ok(None);
    };
    if raw.len() > 4096 {
        return Err(value(
            "LibraryService",
            "DefaultLibrary",
            "exceeds 4096 bytes",
        ));
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        Ok(Some(path.to_path_buf()))
    } else {
        Ok(Some(config_dir.join(path)))
    }
}

pub(crate) fn check_uri(text: &str) -> Result<(), &'static str> {
    if text.len() > 2048 {
        return Err("URI exceeds 2048 bytes");
    }
    let uri = reqwest::Url::parse(text).map_err(|_| "expected an HTTP service URI")?;
    if !matches!(uri.scheme(), "http" | "https")
        || uri.host_str().is_none()
        || !uri.username().is_empty()
        || uri.password().is_some()
        || uri.query().is_some()
        || uri.fragment().is_some()
    {
        return Err("expected an HTTP service URI without credentials, query or fragment");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::fs;

    fn server() -> Config {
        Config::parse("[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n[GridService]\nGridServerURI=http://127.0.0.1:8003\n[PresenceService]\nPresenceServerURI=http://127.0.0.1:8003\n[GridUserService]\nGridUserServerURI=http://127.0.0.1:8003\n[Map]\nGenerateMaptiles=false\n").unwrap()
    }

    fn regions() -> Config {
        Config::parse("[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\nLocation=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\nExternalHostName=127.0.0.1\n").unwrap()
    }

    #[test]
    fn enableflyslow_is_read_from_startup_and_false_by_default() {
        let mut server = server();
        let read = |server: &Config| RegionConfig::from_configs(server, &regions());
        assert!(!read(&server).unwrap().fly_slow);
        server.set("Startup", "enableflyslow", "True");
        assert!(read(&server).unwrap().fly_slow);
        server.set("Startup", "enableflyslow", "maybe");
        assert!(read(&server).is_err());
    }

    #[test]
    fn use_scene_backup_defaults_true_and_reads_the_window() {
        let mut server = server();
        let loaded = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert!(loaded.backup.use_backup);
        assert!(loaded.backup.periodic);
        assert_eq!(loaded.backup.every_n_frames, 200);
        assert_eq!(
            loaded.backup.min_ticks,
            60 * ferroan_scene::TICKS_PER_SECOND
        );
        assert_eq!(
            loaded.backup.max_ticks,
            600 * ferroan_scene::TICKS_PER_SECOND
        );
        server.set("Startup", "UseSceneBackup", "false");
        server.set("Startup", "UpdateStorageEveryNFrames", "10");
        server.set("Startup", "MinimumTimeBeforePersistenceConsidered", "1");
        server.set("Startup", "MaximumTimeBeforePersistenceConsidered", "-2");
        let loaded = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert!(!loaded.backup.use_backup);
        assert_eq!(loaded.backup.every_n_frames, 10);
        assert_eq!(loaded.backup.min_ticks, ferroan_scene::TICKS_PER_SECOND);
        assert_eq!(
            loaded.backup.max_ticks,
            -2 * ferroan_scene::TICKS_PER_SECOND
        );
        server.set("Startup", "UpdateStorageEveryNFrames", "0");
        assert!(RegionConfig::from_configs(&server, &regions()).is_err());
        server.set("Startup", "UpdateStorageEveryNFrames", "10");
        server.set("Startup", "UseSceneBackup", "maybe");
        assert!(RegionConfig::from_configs(&server, &regions()).is_err());
    }

    #[test]
    fn login_connect_wait_matches_csharp_default_zero_and_negative_settings() {
        let mut server = server();
        assert_eq!(
            RegionConfig::from_configs(&server, &regions())
                .unwrap()
                .login_connect_wait,
            Duration::from_secs(120)
        );
        for (setting, expected) in [("0", 0), ("-1", 0), ("17", 17)] {
            server.set("Startup", "LoginConnectWaitSeconds", setting);
            assert_eq!(
                RegionConfig::from_configs(&server, &regions())
                    .unwrap()
                    .login_connect_wait,
                Duration::from_secs(expected)
            );
        }
        for invalid in ["not seconds", "2147483648"] {
            server.set("Startup", "LoginConnectWaitSeconds", invalid);
            assert!(RegionConfig::from_configs(&server, &regions()).is_err());
        }
    }

    #[test]
    fn viewer_objects_cache_defaults_true_in_the_lindenudp_section() {
        assert!(
            RegionConfig::from_configs(&server(), &regions())
                .unwrap()
                .viewer_objects_cache
        );
        let mut configured = server();
        configured.set(
            "ClientStack.LindenUDP",
            "SupportViewerObjectsCache",
            "false",
        );
        assert!(
            !RegionConfig::from_configs(&configured, &regions())
                .unwrap()
                .viewer_objects_cache
        );
        configured.set("ClientStack.LindenUDP", "SupportViewerObjectsCache", "true");
        assert!(
            RegionConfig::from_configs(&configured, &regions())
                .unwrap()
                .viewer_objects_cache
        );
        let mut wrong = server();
        wrong.set("Startup", "SupportViewerObjectsCache", "false");
        assert!(
            RegionConfig::from_configs(&wrong, &regions())
                .unwrap()
                .viewer_objects_cache
        );
    }

    #[test]
    fn max_prims_is_the_region_object_capacity() {
        let loaded = RegionConfig::from_configs(&server(), &regions()).unwrap();
        assert_eq!(loaded.object_capacity, 15_000);
        let mut regions = regions();
        regions.set("Ferroan Test", "MaxPrims", "2");
        assert_eq!(
            RegionConfig::from_configs(&server(), &regions)
                .unwrap()
                .object_capacity,
            2
        );
        regions.set("Ferroan Test", "MaxPrims", "-3");
        assert_eq!(
            RegionConfig::from_configs(&server(), &regions)
                .unwrap()
                .object_capacity,
            -3
        );
        regions.set("Ferroan Test", "MaxPrims", "not prims");
        assert!(RegionConfig::from_configs(&server(), &regions).is_err());
    }

    /// Q614: no `[Economy]` keys is the shipped region — the master ini's
    /// section exists with every key commented out, so the Nini defaults
    /// apply and the module is registered.
    #[test]
    fn money_defaults_are_the_shipped_region() {
        let mut cfg = server();
        // The shipped `[Economy]` section (RegionServerDefaults.ini
        // 2384–2427), its keys commented out.
        let shipped = Config::parse(
            "[Economy]\n\
             ; the economy module in use\n\
             ; default is the provided BetaGridLikeMoneyModule\n\
             ; economymodule = BetaGridLikeMoneyModule\n\
             ;; Enables selling things for $0.  Default is true.\n\
             ; SellEnabled = true\n\
             ;; Money Unit fee to upload textures, animations etc.  Default is 0.\n\
             ;PriceUpload = 0\n\
             ;; Money Unit fee to create groups.  Default is 0.\n\
             ;PriceGroupCreate = 0\n\
             ;PricePublicObjectDecay = 0\n",
        )
        .unwrap();
        cfg.merge(&shipped).unwrap();
        let money = RegionConfig::from_configs(&cfg, &regions()).unwrap().money;
        assert!(money.enabled);
        assert!(money.sell_enabled);
        assert_eq!(money.price_upload, 0);
        assert_eq!(money.price_group_create, -1);
        assert_eq!(money.price_public_object_decay, 4);
        assert_eq!(money.energy_efficiency, 1.0);
        assert_eq!(money.price_object_scale_factor, 10.0);
        assert_eq!(money.teleport_price_exponent, 2.0);
        // The plain default, with no `[Economy]` section at all, is the same
        // shipped region: Ferroan has no `inimaster`, so an absent section
        // means the master's commented-out section (docs/found/Q614.md).
        let plain = RegionConfig::from_configs(&server(), &regions())
            .unwrap()
            .money;
        assert_eq!(plain, money);
    }

    /// Q614: `ReadConfigAndPopulate` 254–263. Nini's keys are case-sensitive,
    /// so the pin reads `economymodule` then `EconomyModule`; an empty or
    /// missing name leaves the module enabled, and any other name — `None`
    /// included — disables it. The name comparison is ordinal, so a wrongly
    /// cased `BetaGridLikeMoneyModule` disables the shipped module too.
    #[test]
    fn money_module_name_decides_registration() {
        let read = |server: &Config| {
            RegionConfig::from_configs(server, &regions())
                .unwrap()
                .money
                .enabled
        };
        let mut cfg = server();
        assert!(read(&cfg), "no section keeps the module");
        cfg.set("Economy", "EconomyModule", "BetaGridLikeMoneyModule");
        assert!(read(&cfg), "its own name keeps the module");
        cfg.set("Economy", "EconomyModule", "None");
        assert!(!read(&cfg), "None registers nothing");
        cfg.set("Economy", "EconomyModule", "DTLNSLMoneyModule");
        assert!(!read(&cfg), "another module registers nothing");
        cfg.set("Economy", "EconomyModule", "betagridlikemoneymodule");
        assert!(!read(&cfg), "the name comparison is ordinal");
        cfg.set("Economy", "EconomyModule", "");
        assert!(read(&cfg), "an empty name keeps the module");
        // The lowercase key is read first (254–256).
        let mut lower = server();
        lower.set("Economy", "economymodule", "None");
        assert!(!read(&lower), "the lowercase key disables too");
        // Both spellings present: the first non-empty one wins.
        lower.set("Economy", "EconomyModule", "BetaGridLikeMoneyModule");
        assert!(!read(&lower), "economymodule wins when non-empty");
        // An uppercase spelling misses both reads: Nini's keys are
        // case-sensitive, so the module stays enabled. The oracle records
        // the same quirk from the pin's own Nini.
        let mut upper = server();
        upper.set("Economy", "ECONOMYMODULE", "None");
        assert!(read(&upper), "ECONOMYMODULE misses both reads");
        // An empty first key falls through to the second.
        let mut empty_first = server();
        empty_first.set("Economy", "economymodule", "");
        empty_first.set("Economy", "EconomyModule", "None");
        assert!(!read(&empty_first), "the second key is read");
    }

    /// Q614: the sixteen price reads (268–283), with their Nini defaults and
    /// their exact-case keys. A wrongly cased key misses, as the probe of
    /// the pin's Nini records.
    #[test]
    fn money_prices_read_with_nini_defaults_and_exact_case() {
        let mut cfg = server();
        cfg.set("Economy", "PriceEnergyUnit", "1");
        cfg.set("Economy", "PriceObjectClaim", "2");
        cfg.set("Economy", "PricePublicObjectDecay", "4");
        cfg.set("Economy", "PricePublicObjectDelete", "5");
        cfg.set("Economy", "PriceParcelClaim", "6");
        cfg.set("Economy", "PriceParcelClaimFactor", "1.5");
        cfg.set("Economy", "PriceUpload", "7");
        cfg.set("Economy", "PriceRentLight", "8");
        cfg.set("Economy", "TeleportMinPrice", "9");
        cfg.set("Economy", "TeleportPriceExponent", "3.5");
        cfg.set("Economy", "EnergyEfficiency", "0.25");
        cfg.set("Economy", "PriceObjectRent", "11.5");
        cfg.set("Economy", "PriceObjectScaleFactor", "12");
        cfg.set("Economy", "PriceParcelRent", "13");
        cfg.set("Economy", "PriceGroupCreate", "-2");
        cfg.set("Economy", "SellEnabled", "false");
        let money = RegionConfig::from_configs(&cfg, &regions()).unwrap().money;
        assert!(money.enabled);
        assert_eq!(money.price_energy_unit, 1);
        assert_eq!(money.price_object_claim, 2);
        assert_eq!(money.price_public_object_decay, 4);
        assert_eq!(money.price_public_object_delete, 5);
        assert_eq!(money.price_parcel_claim, 6);
        assert_eq!(
            money.price_parcel_claim_factor, 1.5,
            "PriceParcelClaimFactor"
        );
        assert_eq!(money.price_upload, 7);
        assert_eq!(money.price_rent_light, 8);
        assert_eq!(money.teleport_min_price, 9);
        assert_eq!(money.teleport_price_exponent, 3.5);
        assert_eq!(money.energy_efficiency, 0.25);
        assert_eq!(money.price_object_rent, 11.5);
        assert_eq!(money.price_object_scale_factor, 12.0);
        assert_eq!(money.price_parcel_rent, 13);
        assert_eq!(money.price_group_create, -2);
        assert!(!money.sell_enabled);
        // A wrongly cased key misses its exact-case read: the pin's Nini is
        // case-sensitive, and the oracle records `priceupload = 7` leaving
        // `PriceUpload` at its default.
        let text = "[Economy]\npriceupload = 7\n";
        let parsed = Config::parse(text).unwrap();
        let mut with_case = server();
        for (section, key, value) in parsed.entries() {
            with_case.set(section, key, value);
        }
        let money = RegionConfig::from_configs(&with_case, &regions())
            .unwrap()
            .money;
        assert_eq!(money.price_upload, 0, "the lowercase key misses");
        // A float key accepts what `Convert.ToSingle` accepts.
        let mut floats = server();
        floats.set("Economy", "TeleportPriceExponent", "NaN");
        assert!(
            RegionConfig::from_configs(&floats, &regions())
                .unwrap()
                .money
                .teleport_price_exponent
                .is_nan()
        );
        floats.set("Economy", "TeleportPriceExponent", "1e40");
        assert!(
            RegionConfig::from_configs(&floats, &regions())
                .unwrap()
                .money
                .teleport_price_exponent
                .is_infinite()
        );
    }

    /// Q614: a value the pin's `GetInt`/`GetFloat`/`GetBoolean` rejects throws
    /// out of `Initialise` and stops the region; Ferroan stops startup too.
    #[test]
    fn money_bad_values_stop_startup() {
        for (section, key, value) in [
            ("Economy", "PriceUpload", "abc"),
            ("Economy", "PriceUpload", "12.0"),
            ("Economy", "PriceUpload", "2147483648"),
            ("Economy", "PriceGroupCreate", "0x10"),
            ("Economy", "TeleportPriceExponent", "abc"),
            ("Economy", "EnergyEfficiency", "1.2.3"),
            ("Economy", "SellEnabled", "maybe"),
            ("Economy", "SellEnabled", "1"),
            ("Economy", "SellEnabled", ""),
        ] {
            let mut server = server();
            server.set(section, key, value);
            let error = RegionConfig::from_configs(&server, &regions())
                .err()
                .unwrap_or_else(|| panic!("{key} = {value} must stop startup"));
            assert!(error.to_string().contains(key), "{error} must name {key}");
        }
    }

    /// Q614: the Rust resolver and the pinned module agree on every verdict
    /// the money oracle recorded. Each variant's section text goes through
    /// the same parse the region does, and the resolved `MoneyModuleConfig`
    /// is compared with the fields the oracle read back out of the module. A
    /// disabled module's price rows are the C# field initialisers, which the
    /// resolver does not model: a disabled module answers nothing, so its
    /// prices are unobservable and only `enabled` is compared. The packets
    /// block ties the fixture's identities to the protocol template.
    #[test]
    fn money_verdicts_match_the_money_oracle() {
        use ferroan_protocol::msgs::{AlertMessage, EconomyData, MoneyBalanceReply};
        use ferroan_protocol::{Msg, MsgId};
        use ferroan_scene::money::{MoneyModule, UploadMoney};
        use std::collections::HashMap;

        let table = include_str!("../../../fixtures/money/config.txt");

        // The variant blocks: `=== variant <name>`, then the escaped
        // `section` row and the `key value` rows; the `=== packets` block
        // holds the probed identities.
        let mut sections: HashMap<String, String> = HashMap::new();
        let mut rows: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut packets: HashMap<String, String> = HashMap::new();
        let mut block: Option<String> = None;
        for line in table.lines() {
            if let Some(rest) = line.strip_prefix("=== variant ") {
                block = Some(rest.to_owned());
                rows.insert(rest.to_owned(), HashMap::new());
                continue;
            }
            if line.starts_with("=== ") {
                block = Some("packets".to_owned());
                continue;
            }
            match block.as_deref() {
                None => {}
                Some("packets") => {
                    let mut parts = line.splitn(3, ' ');
                    if let (Some(label), Some(key), Some(value)) =
                        (parts.next(), parts.next(), parts.next())
                    {
                        packets.insert(format!("{label}.{key}"), value.to_owned());
                    }
                }
                Some(name) => {
                    if let Some((key, value)) = line.split_once(' ') {
                        if key == "section" {
                            sections.insert(name.to_owned(), unescape_oracle(value));
                        } else {
                            rows.get_mut(name)
                                .unwrap()
                                .insert(key.to_owned(), value.to_owned());
                        }
                    }
                }
            }
        }
        assert!(!rows.is_empty() && !sections.is_empty() && !packets.is_empty());

        let resolve = |section: &str| {
            let mut cfg = server();
            let parsed = Config::parse(section).unwrap();
            for (name, key, value) in parsed.entries() {
                cfg.set(name, key, value);
            }
            RegionConfig::from_configs(&cfg, &regions()).map(|config| config.money)
        };

        for (name, row) in &rows {
            let section = &sections[name];
            if row.contains_key("initialise") {
                assert!(
                    resolve(section).is_err(),
                    "{name}: the resolver must stop startup where the module throws"
                );
                continue;
            }
            let money = resolve(section).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(
                row["enabled"].parse::<bool>().unwrap(),
                money.enabled,
                "{name}: enabled"
            );
            if !money.enabled {
                // The C# rows are the field initialisers: unobservable.
                continue;
            }
            assert_eq!(
                row["sell_enabled"].parse::<bool>().unwrap(),
                money.sell_enabled,
                "{name}: sell"
            );
            let ints = [
                ("price_energy_unit", money.price_energy_unit),
                ("price_group_create", money.price_group_create),
                ("price_object_claim", money.price_object_claim),
                ("price_parcel_claim", money.price_parcel_claim),
                ("price_parcel_rent", money.price_parcel_rent),
                ("price_public_object_decay", money.price_public_object_decay),
                (
                    "price_public_object_delete",
                    money.price_public_object_delete,
                ),
                ("price_rent_light", money.price_rent_light),
                ("price_upload", money.price_upload),
                ("teleport_min_price", money.teleport_min_price),
            ];
            for (key, value) in ints {
                assert_eq!(
                    rows[name][key].parse::<i32>().unwrap(),
                    value,
                    "{name}: {key}"
                );
            }
            let floats = [
                ("price_parcel_claim_factor", money.price_parcel_claim_factor),
                ("price_object_rent", money.price_object_rent),
                ("price_object_scale_factor", money.price_object_scale_factor),
                ("teleport_price_exponent", money.teleport_price_exponent),
                ("energy_efficiency", money.energy_efficiency),
            ];
            for (key, value) in floats {
                assert_eq!(
                    rows[name][key].parse::<f32>().unwrap(),
                    value,
                    "{name}: {key}"
                );
            }
            // Q708: the upload members the cap reads — the charge the offer
            // prices with, the covered answer both upload stages run, and
            // the charge the inventory applies once the bytes are stored —
            // against the module the resolver built from the same section,
            // and the balance that charge leaves in place: the row carries
            // the pin's `GetBalance` answer (780–783), recorded before the
            // pin's own before/after probe, whose equality the `silent` row
            // above records.
            let module = MoneyModule::new(money);
            assert_eq!(
                rows[name]["upload_charge"].parse::<i32>().unwrap(),
                module.upload_charge(),
                "{name}: upload_charge"
            );
            assert_eq!(
                rows[name]["upload_covered"].parse::<bool>().unwrap(),
                module.upload_covered(Uuid::nil(), 100),
                "{name}: upload_covered"
            );
            assert_eq!(
                rows[name]["apply_upload_charge"], "silent true",
                "{name}: apply_upload_charge"
            );
            module.apply_upload_charge(Uuid::nil(), 100, "Asset upload");
            assert_eq!(
                rows[name]["get_balance"].parse::<i32>().unwrap(),
                module.get_balance(),
                "{name}: get_balance"
            );
        }

        // The identities the oracle probed from the loaded OpenMetaverse
        // assembly are the template's.
        assert_eq!(packets["money_balance_reply.id"], "314");
        assert_eq!(packets["economy_data.id"], "25");
        assert_eq!(packets["alert_message.id"], "134");
        assert_eq!(<MoneyBalanceReply as Msg>::ID, MsgId::Low(314));
        assert_eq!(<EconomyData as Msg>::ID, MsgId::Low(25));
        assert_eq!(<AlertMessage as Msg>::ID, MsgId::Low(134));
        assert_eq!(packets["money_balance_reply.zerocoded"], "true");
        assert_eq!(packets["economy_data.zerocoded"], "true");
        assert_eq!(packets["alert_message.zerocoded"], "false");
        const { assert!(<MoneyBalanceReply as Msg>::ZEROCODED) };
        const { assert!(<EconomyData as Msg>::ZEROCODED) };
        const { assert!(!<AlertMessage as Msg>::ZEROCODED) };
    }

    /// Q627: every recorded variant of the NPC oracle runs through the
    /// resolver, and the resolved section matches the pin's module field for
    /// field — `Enabled`, the four option flags and the cap the oracle read
    /// back by reflection. A variant the pin threw on must stop startup here.
    ///
    /// `shipped-master` carries no section text (the oracle ran the whole
    /// embedded ini), so the resolver compares on `shipped-section`, the
    /// `[NPC]` block extracted from that same file, and the two agreeing is
    /// what proves the stock region: enabled, the four flags at their Nini
    /// defaults, and the cap at the field initial 40.
    ///
    /// The six `gate-` variants go past `Initialise`: the oracle runs the pinned
    /// `CreateNPC` and records how many circuits it registered, which the cap
    /// test at 162–166 returns before. This test then requires `cap_allows` to
    /// answer what the pin's gate answered for the same count, so the `> 0` test
    /// and the `>=` comparison are evidence and not a reading.
    #[test]
    fn npc_verdicts_match_the_npc_oracle() {
        use std::collections::HashMap;

        /// The oracle's marker for the variant that ran the whole embedded ini
        /// and therefore recorded no section text.
        const WHOLE_FILE: &str = "<the pin's RegionServerDefaults.ini, embedded>";

        let table = include_str!("../../../fixtures/npc/config.txt");
        let mut sections: HashMap<String, String> = HashMap::new();
        let mut rows: HashMap<String, HashMap<String, String>> = HashMap::new();
        let mut block: Option<String> = None;
        for line in table.lines() {
            if let Some(name) = line.strip_prefix("variant ") {
                block = Some(name.to_owned());
                rows.entry(name.to_owned()).or_default();
                continue;
            }
            let Some(name) = block.as_deref() else {
                continue;
            };
            let Some((key, value)) = line.split_once(' ') else {
                continue;
            };
            if key == "section" {
                sections.insert(name.to_owned(), unescape_oracle(value));
            } else {
                rows.get_mut(name)
                    .unwrap()
                    .insert(key.to_owned(), value.to_owned());
            }
        }
        // The variants the row's claims rest on must all be present.
        for required in [
            "shipped-section",
            "shipped-master",
            "missing",
            "bare",
            "enabled-false",
            "enabled-true",
            "enabled-garbage",
            "enabled-empty",
            "enabled-padded-case",
            "lower-key-miss",
            "section-lower-miss",
            "cap-default",
            "cap-zero",
            "cap-negative",
            "cap-seven",
            "cap-plus-sign",
            "cap-leading-zero",
            "cap-garbage",
            "cap-overflow",
            "flags-false",
            "flags-not-owned-false",
            "flags-sense-false",
            "flags-clone-false",
            "flags-group-false",
            "disabled-keeps-initial-cap",
            "lower-flag-miss",
            "gate-cap40-at-40",
            "gate-cap40-below-40",
            "gate-cap7-at-7",
            "gate-cap7-below-7",
            "gate-cap0-unlimited",
            "gate-cap-negative-unlimited",
        ] {
            assert!(rows.contains_key(required), "the fixture lost {required}");
        }

        let resolve = |section: &str| {
            let mut cfg = server();
            // `merge`, not the `entries` loop: the shipped `[NPC]` section has
            // every key commented, so it parses to a section with no keys at
            // all, and `entries` would drop it. Nini keeps an empty section and
            // answers `Configs["NPC"] != null` for it, which is what turns the
            // module on; the resolver's presence test needs the same section to
            // survive into the merged config.
            cfg.merge(&Config::parse(section).unwrap()).unwrap();
            RegionConfig::from_configs(&cfg, &regions()).map(|config| config.npc)
        };

        let mut compared = 0;
        let mut skipped = Vec::new();
        for (name, row) in &rows {
            let Some(section) = sections.get(name) else {
                skipped.push(name.as_str());
                continue;
            };
            // `shipped-master` runs the whole embedded ini and so has no
            // section text to resolve: `WHOLE_FILE` is the oracle's marker for
            // it. The resolver compares on `shipped-section`, that same file's
            // `[NPC]` block, so nothing the pin recorded goes unchecked.
            if section == WHOLE_FILE {
                skipped.push(name.as_str());
                continue;
            }
            if row.contains_key("threw") {
                assert!(
                    resolve(section).is_err(),
                    "{name}: the resolver must stop startup where the module throws {}",
                    row["threw"]
                );
                compared += 1;
                continue;
            }
            let npc = resolve(section).unwrap_or_else(|error| panic!("{name}: {error}"));
            for (key, value) in [
                ("enabled", npc.enabled),
                ("allow_not_owned", npc.allow_not_owned),
                ("allow_sense_as_avatar", npc.allow_sense_as_avatar),
                ("allow_clone_other_avatars", npc.allow_clone_other_avatars),
                ("no_npc_group", npc.no_npc_group),
            ] {
                assert_eq!(row[key].parse::<bool>().unwrap(), value, "{name}: {key}");
            }
            // The flag int as well as the four booleans, because the booleans
            // do not cover every bit: `NPCOptionsFlags` (`INPCModule.cs`
            // 35–43) is `None` 0x00, `AllowNotOwned` 0x01, `AllowSenseAsAvatar`
            // 0x02, `AllowCloneOtherAvatars` 0x04, `NoNPCGroup` 0x08 and
            // `objectGroup` 0x10, and `Initialise` sets none of the last. The
            // recorded 15 is therefore the proof that the four booleans are the
            // whole of what the module read, and a resolver that answered a
            // fifth bit would not pass on the booleans alone.
            let flags = u32::from(npc.allow_not_owned)
                | u32::from(npc.allow_sense_as_avatar) << 1
                | u32::from(npc.allow_clone_other_avatars) << 2
                | u32::from(npc.no_npc_group) << 3;
            assert_eq!(row["flags"].parse::<u32>().unwrap(), flags, "{name}: flags");
            assert_eq!(
                row["max"].parse::<i32>().unwrap(),
                npc.max_npcs_per_scene,
                "{name}: max"
            );
            // The cap gate, recorded from the pinned `CreateNPC` rather than read
            // off its five lines: `circuits` counts the circuits the create
            // registered (`NPCModule.cs` 227), which the cap test at 162–166
            // returns before, so 0 is a refusal at the gate and 1 is a create it
            // admitted. `cap_allows` must answer what the pin's gate answered for
            // the same count — which is what tells a `>` from a `>=`, and a cap
            // of 0 that refuses everything from one the gate widens to unlimited.
            if let (Some(count), Some(circuits)) = (row.get("create_count"), row.get("circuits")) {
                let gate =
                    ferroan_scene::npc::NpcModule::new(ferroan_scene::npc::NpcModuleConfig {
                        enabled: row["enabled"].parse().unwrap(),
                        allow_not_owned: row["allow_not_owned"].parse().unwrap(),
                        allow_sense_as_avatar: row["allow_sense_as_avatar"].parse().unwrap(),
                        allow_clone_other_avatars: row["allow_clone_other_avatars"]
                            .parse()
                            .unwrap(),
                        no_npc_group: row["no_npc_group"].parse().unwrap(),
                        max_npcs_per_scene: row["max"].parse().unwrap(),
                    });
                let admitted = circuits.parse::<i32>().unwrap() == 1;
                assert_eq!(
                    row.get("avatar_exception"),
                    Some(&"false".to_owned()),
                    "{name}: a create that failed after the gate proves nothing about it"
                );
                assert_eq!(
                    admitted,
                    gate.cap_allows(count.parse::<usize>().unwrap()),
                    "{name}: the cap gate at count {count}"
                );
            }
            compared += 1;
        }
        assert_eq!(
            compared + skipped.len(),
            rows.len(),
            "every variant accounted for"
        );
        assert_eq!(
            skipped,
            ["shipped-master"],
            "only the whole-file run is skipped"
        );

        // The stock region, and the two claims the row states outright.
        let shipped = resolve(&sections["shipped-section"]).unwrap();
        assert!(shipped.enabled, "the shipped section leaves the module on");
        assert_eq!(shipped.max_npcs_per_scene, 40);
        let missing = resolve(&sections["missing"]).unwrap();
        assert!(!missing.enabled, "a missing section leaves the module off");
        assert_eq!(missing.max_npcs_per_scene, 40);
        // The section name is exact-case the way the keys are, so `[npc]` is not
        // the section `Configs["NPC"]` finds and the module stays off. The
        // spelling matters: a lowercase section carrying `Enabled = false`
        // answers false either way, and only the keyless `[npc]` tells a case
        // fold from an exact match (`section-lower-miss`).
        let lower = resolve(&sections["section-lower-miss"]).unwrap();
        assert!(
            !lower.enabled,
            "a lowercase section name misses the exact-case test"
        );
        assert_eq!(lower.max_npcs_per_scene, 40);
        // A disabled module reads neither the flags nor the cap: the section
        // sets 7 and false everywhere and the field keeps its initial.
        let disabled = resolve(&sections["disabled-keeps-initial-cap"]).unwrap();
        assert!(!disabled.enabled);
        assert_eq!(disabled.max_npcs_per_scene, 40);
    }

    /// The money oracle's escape, reversed: `\n`, `\r`, `\t` and `\\` become
    /// a newline, a carriage return, a tab and one backslash.
    fn unescape_oracle(text: &str) -> String {
        let mut out = String::new();
        let mut chars = text.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        }
        out
    }

    /// `RegionInfo.cs` 698 reads `MaxAgents` from the region's own section,
    /// the same `config` object and the same `GetInt` as `MaxPrims` at 677,
    /// and `JoltConfig.cs` 419 names both as region-section keys. A
    /// `[Startup]` section does not carry it, so a `[Startup] MaxAgents`
    /// beside a region one reads the region's.
    #[test]
    fn max_agents_is_the_region_agent_capacity() {
        let loaded = RegionConfig::from_configs(&server(), &regions()).unwrap();
        assert_eq!(loaded.agent_capacity, 100, "the RegionInfo.cs 698 default");
        let mut section = regions();
        section.set("Ferroan Test", "MaxAgents", "250");
        assert_eq!(
            RegionConfig::from_configs(&server(), &section)
                .unwrap()
                .agent_capacity,
            250
        );
        section.set("Ferroan Test", "MaxAgents", "-1");
        assert_eq!(
            RegionConfig::from_configs(&server(), &section)
                .unwrap()
                .agent_capacity,
            -1,
            "GetInt keeps a negative; the packet's unchecked uint cast does not"
        );
        section.set("Ferroan Test", "MaxAgents", "not agents");
        assert!(RegionConfig::from_configs(&server(), &section).is_err());
        // A `[Startup] MaxAgents` beside a region one does not reach this
        // reader: `from_configs` reads the region section only, and the region
        // config holds exactly one section, so the startup key lives in the
        // server config here. `MaxPrims` is untouched by either.
        let mut with_startup = server();
        with_startup.set("Startup", "MaxAgents", "7");
        let mut section = regions();
        section.set("Ferroan Test", "MaxAgents", "250");
        let loaded = RegionConfig::from_configs(&with_startup, &section).unwrap();
        assert_eq!(loaded.agent_capacity, 250, "the region section wins");
        assert_eq!(loaded.object_capacity, 15_000);
        // And with no region key, the default stands even when `[Startup]`
        // carries one.
        let bare = RegionConfig::from_configs(&with_startup, &regions()).unwrap();
        assert_eq!(bare.agent_capacity, 100);
    }

    #[test]
    fn an_other_prioritization_scheme_is_stored_for_the_startup_warning() {
        let plain = RegionConfig::from_configs(&server(), &regions()).unwrap();
        assert!(plain.prioritization_scheme.is_none());
        assert!(!prioritization_scheme_differs(
            plain.prioritization_scheme.as_deref()
        ));

        let mut server = server();
        server.set(
            "InterestManagement",
            "UpdatePrioritizationScheme",
            "BestAvatarResponsiveness",
        );
        let named = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(
            named.prioritization_scheme.as_deref(),
            Some("BestAvatarResponsiveness")
        );
        assert!(!prioritization_scheme_differs(
            named.prioritization_scheme.as_deref()
        ));

        server.set(
            "InterestManagement",
            "UpdatePrioritizationScheme",
            "  bestavatarresponsiveness ",
        );
        let folded = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert!(!prioritization_scheme_differs(
            folded.prioritization_scheme.as_deref()
        ));

        server.set(
            "InterestManagement",
            "UpdatePrioritizationScheme",
            "SimpleAngularDistance",
        );
        let angular = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(
            angular.prioritization_scheme.as_deref(),
            Some("SimpleAngularDistance")
        );
        assert!(prioritization_scheme_differs(
            angular.prioritization_scheme.as_deref()
        ));
    }

    #[test]
    fn interest_management_uses_the_shipped_interval_and_clamps_distance() {
        let plain = RegionConfig::from_configs(&server(), &regions()).unwrap();
        assert_eq!(plain.reprioritization_interval_ms, 5000.0);
        assert_eq!(plain.root_reprioritization_distance, 32.0);
        assert!(!plain.objects_culling_by_distance);
        assert!(plain.support_viewer_objects_cache);

        let mut server = server();
        server.set("InterestManagement", "ReprioritizationInterval", "2000.0");
        server.set("InterestManagement", "RootReprioritizationDistance", "10.0");
        let shipped = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(shipped.reprioritization_interval_ms, 2000.0);
        assert_eq!(shipped.root_reprioritization_distance, 32.0);

        server.set("InterestManagement", "ReprioritizationInterval", "2500");
        server.set("InterestManagement", "RootReprioritizationDistance", "64");
        let wider = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(wider.reprioritization_interval_ms, 2500.0);
        assert_eq!(wider.root_reprioritization_distance, 64.0);

        server.set("InterestManagement", "RootReprioritizationDistance", "0");
        let floored = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(floored.root_reprioritization_distance, 32.0);

        server.set("InterestManagement", "ObjectsCullingByDistance", "true");
        assert!(
            RegionConfig::from_configs(&server, &regions())
                .unwrap()
                .objects_culling_by_distance
        );
        server.set(
            "ClientStack.LindenUDP",
            "SupportViewerObjectsCache",
            "false",
        );
        assert!(
            !RegionConfig::from_configs(&server, &regions())
                .unwrap()
                .support_viewer_objects_cache
        );
        server.set("InterestManagement", "ObjectsCullingByDistance", "maybe");
        assert!(RegionConfig::from_configs(&server, &regions()).is_err());
        server.set("InterestManagement", "ObjectsCullingByDistance", "false");
        server.set("InterestManagement", "ReprioritizationInterval", "nope");
        assert!(RegionConfig::from_configs(&server, &regions()).is_err());
    }

    #[test]
    fn stored_prim_collisions_follow_startup_and_default_to_enabled() {
        let mut server = server();
        let regions = regions();
        assert!(
            RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .collidable_prims
        );
        server.set("Startup", "collidable_prim", "false");
        assert!(
            !RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .collidable_prims
        );
    }

    /// The engine layout follows the pin's keys and defaults: `YEngine` is
    /// the default engine when `DefaultScriptEngine` is absent, and an engine
    /// is loaded only when its own section says `Enabled = true`.
    #[test]
    fn script_engines_follow_the_pin_keys_and_defaults() {
        let mut server = server();
        let regions = regions();
        let read = |server: &Config| {
            RegionConfig::from_configs(server, &regions)
                .unwrap()
                .script_engines
        };
        let absent = read(&server);
        assert_eq!(absent.default_engine, "YEngine");
        assert!(!absent.yengine_loaded);
        assert!(!absent.phlox_loaded);
        assert!(absent.module_order.is_empty());

        server.set("Startup", "DefaultScriptEngine", "InWorldz.Phlox");
        server.set("YEngine", "Enabled", "true");
        server.set("InWorldz.Phlox", "Enabled", "True");
        let shipped = read(&server);
        assert_eq!(shipped.default_engine, "InWorldz.Phlox");
        assert!(shipped.yengine_loaded);
        assert!(shipped.phlox_loaded);
        assert!(!shipped.yengine_state && !shipped.phlox_state);

        server.set("YEngine", "Enabled", "maybe");
        assert!(RegionConfig::from_configs(&server, &regions).is_err());
    }

    #[test]
    fn physical_prims_follow_startup_and_default_to_enabled() {
        let mut server = server();
        let regions = regions();
        assert!(
            RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .physical_prims
        );
        server.set("Startup", "physical_prim", "false");
        assert!(
            !RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .physical_prims
        );
        server.set("Startup", "physical_prim", "nope");
        assert!(RegionConfig::from_configs(&server, &regions).is_err());
    }

    #[test]
    fn use_trash_on_delete_follows_startup_and_defaults_to_enabled() {
        let mut server = server();
        let regions = regions();
        assert!(
            RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .use_trash_on_delete
        );
        server.set("Startup", "UseTrashOnDelete", "false");
        assert!(
            !RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .use_trash_on_delete
        );
        server.set("Startup", "UseTrashOnDelete", "nope");
        assert!(RegionConfig::from_configs(&server, &regions).is_err());
    }

    #[test]
    fn linkset_prims_follow_startup_and_read_zero_when_unbounded() {
        let mut server = server();
        let regions = regions();
        assert_eq!(
            RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .linkset_prims,
            0
        );
        server.set("Startup", "LinksetPrims", "256");
        assert_eq!(
            RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .linkset_prims,
            256
        );
        // The C# `> 0` gate reads a negative capacity as no bound at all.
        server.set("Startup", "LinksetPrims", "-5");
        assert_eq!(
            RegionConfig::from_configs(&server, &regions)
                .unwrap()
                .linkset_prims,
            0
        );
        server.set("Startup", "LinksetPrims", "nope");
        assert!(RegionConfig::from_configs(&server, &regions).is_err());
    }

    #[test]
    fn linkset_prims_region_override_replaces_startup_when_positive() {
        let plain = server();
        let mut server = server();
        let read = |server: &Config, regions: &Config| {
            RegionConfig::from_configs(server, regions)
                .unwrap()
                .linkset_prims
        };
        // No region key: the startup value stands (`Scene.cs` 1048).
        server.set("Startup", "LinksetPrims", "256");
        assert_eq!(read(&server, &regions()), 256);
        // No startup key and a positive region key: the region value reads.
        let mut regions = regions();
        regions.set("Ferroan Test", "LinksetPrims", "50");
        assert_eq!(read(&plain, &regions), 50);
        // A positive region value replaces the startup one
        // (`Scene.cs` 1049–1051, `RegionInfo.cs` 683).
        assert_eq!(read(&server, &regions), 50);
        // A region value of 0 or below keeps the startup value, as the C#
        // `> 0` gate does.
        regions.set("Ferroan Test", "LinksetPrims", "0");
        assert_eq!(read(&server, &regions), 256);
        regions.set("Ferroan Test", "LinksetPrims", "-5");
        assert_eq!(read(&server, &regions), 256);
        // A region value that is not an integer stops startup, as Nini's
        // `GetInt` throws (`RegionInfo.cs` 683).
        regions.set("Ferroan Test", "LinksetPrims", "nope");
        assert!(matches!(
            RegionConfig::from_configs(&server, &regions),
            Err(RegionConfigError::Value { key, .. }) if key == "LinksetPrims"
        ));
        // A bad startup value stops startup even under a positive region
        // override. The pin parses the region section first (`RegionInfo.cs`
        // 683, at region-config load, before the `Scene` constructor reads
        // `[Startup]` at `Scene.cs` 1048), so with both bad the pin's throw
        // names the region section; this reads the startup default first and
        // names that. Both stop startup either way.
        regions.set("Ferroan Test", "LinksetPrims", "50");
        server.set("Startup", "LinksetPrims", "nope");
        assert!(RegionConfig::from_configs(&server, &regions).is_err());
    }

    #[test]
    fn stored_prim_scale_settings_follow_startup_and_region_overrides() {
        use ferroan_scene::{PhysicsScaleLimits, PrimScaleLimits};
        let mut server = server();
        let mut regions = regions();
        let read = |server: &Config, regions: &Config| {
            let config = RegionConfig::from_configs(server, regions).unwrap();
            (config.prim_scale_limits, config.physics_scale_limits)
        };
        let defaults = PhysicsScaleLimits {
            nonphys_min: 0.001,
            nonphys_max: 256.0,
            phys_min: 0.01,
            phys_max: 10.0,
        };
        assert_eq!(read(&server, &regions), (None, defaults));
        server.set("Startup", "ClampPrimSize", "true");
        assert_eq!(
            read(&server, &regions),
            (
                Some(PrimScaleLimits {
                    min: 0.001,
                    max: 256.0
                }),
                defaults
            )
        );
        server.set("Startup", "NonPhysicalPrimMin", "0.25");
        server.set("Startup", "NonPhysicalPrimMax", "64.5");
        regions.set("Ferroan Test", "NonPhysicalPrimMin", "-1");
        regions.set("Ferroan Test", "NonPhysicalPrimMax", "0");
        let sized = PhysicsScaleLimits {
            nonphys_min: 0.25,
            nonphys_max: 64.5,
            phys_min: 0.01,
            phys_max: 10.0,
        };
        assert_eq!(
            read(&server, &regions),
            (
                Some(PrimScaleLimits {
                    min: 0.25,
                    max: 64.5
                }),
                sized
            )
        );
        server.set("Startup", "ClampPrimSize", "false");
        regions.set("Ferroan Test", "ClampPrimSize", "true");
        regions.set("Ferroan Test", "NonPhysicalPrimMin", "0.00001");
        regions.set("Ferroan Test", "NonPhysicalPrimMax", "70000");
        let floored = PhysicsScaleLimits {
            nonphys_min: 0.001,
            nonphys_max: 65536.0,
            phys_min: 0.01,
            phys_max: 10.0,
        };
        assert_eq!(
            read(&server, &regions),
            (
                Some(PrimScaleLimits {
                    min: 0.001,
                    max: 65536.0
                }),
                floored
            )
        );
        regions.set("Ferroan Test", "NonPhysicalPrimMax", "3.5");
        assert!(RegionConfig::from_configs(&server, &regions).is_err());
        regions.set("Ferroan Test", "NonPhysicalPrimMax", "32");
        server.set("Startup", "PhysicalPrimMin", "0.2");
        server.set("Startup", "PhysicalPrimMax", "4.5");
        regions.set("Ferroan Test", "PhysicalPrimMin", "0.00001");
        regions.set("Ferroan Test", "PhysicalPrimMax", "9000");
        assert_eq!(
            read(&server, &regions).1,
            PhysicsScaleLimits {
                nonphys_min: 0.001,
                nonphys_max: 32.0,
                phys_min: 0.01,
                phys_max: 2048.0,
            }
        );
        regions.set("Ferroan Test", "PhysicalPrimMax", "8");
        regions.set("Ferroan Test", "PhysicalPrimMin", "0");
        assert_eq!(
            read(&server, &regions).1,
            PhysicsScaleLimits {
                nonphys_min: 0.001,
                nonphys_max: 32.0,
                phys_min: 0.2,
                phys_max: 8.0,
            }
        );
        regions.set("Ferroan Test", "PhysicalPrimMax", "3.5");
        assert!(RegionConfig::from_configs(&server, &regions).is_err());
    }

    #[test]
    fn initial_terrain_is_the_island_unless_exactly_flat() {
        use ferroan_scene::InitialTerrain;
        let plain = RegionConfig::from_configs(&server(), &regions()).unwrap();
        assert_eq!(plain.initial_terrain, InitialTerrain::PinheadIsland);
        for (setting, expected) in [
            ("flat", InitialTerrain::Flat),
            ("Flat", InitialTerrain::PinheadIsland),
            ("pinhead-island", InitialTerrain::PinheadIsland),
        ] {
            let mut server = server();
            server.set("Terrain", "InitialTerrain", setting);
            let config = RegionConfig::from_configs(&server, &regions()).unwrap();
            assert_eq!(config.initial_terrain, expected, "{setting}");
        }
    }

    #[test]
    fn grid_coordinates_and_advertised_address_are_separate_from_bind_address() {
        let region = RegionConfig::from_configs(&server(), &regions()).unwrap();
        assert_eq!(region.location, [1000, 1001]);
        assert_eq!(region.handle(), (256000u64 << 32) | 256256);
        assert_eq!(region.http_bind, "127.0.0.2:9100".parse().unwrap());
        assert_eq!(region.udp_bind, "127.0.0.1:9100".parse().unwrap());
        assert_eq!(region.server_uri, "http://127.0.0.1:9100/");
        assert_eq!(region.size, [256, 256]);
    }

    #[test]
    fn circuit_settings_follow_csharp_units_defaults_and_zero_rto_override() {
        let mut server = server();
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(
            config.circuit_timing.default_rto,
            Duration::from_millis(1000)
        );
        assert_eq!(config.circuit_timing.max_rto, Duration::from_millis(3000));
        assert_eq!(config.circuit_timing.ack_timeout, Duration::from_secs(60));
        assert_eq!(
            config.circuit_timing.paused_ack_timeout,
            Duration::from_secs(300)
        );
        for (key, setting) in [
            ("DefaultRTO", "750"),
            ("MaxRTO", "6000"),
            ("AckTimeout", "90"),
            ("PausedAckTimeout", "420"),
        ] {
            server.set("ClientStack.LindenUDP", key, setting);
        }
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(
            config.circuit_timing.default_rto,
            Duration::from_millis(750)
        );
        assert_eq!(config.circuit_timing.max_rto, Duration::from_millis(6000));
        assert_eq!(config.circuit_timing.ack_timeout, Duration::from_secs(90));
        assert_eq!(
            config.circuit_timing.paused_ack_timeout,
            Duration::from_secs(420)
        );
        server.set("ClientStack.LindenUDP", "DefaultRTO", "0");
        server.set("ClientStack.LindenUDP", "MaxRTO", "0");
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(
            config.circuit_timing.default_rto,
            Duration::from_millis(1000)
        );
        assert_eq!(config.circuit_timing.max_rto, Duration::from_millis(3000));
    }

    #[test]
    fn throttle_caps_follow_throttle_rates_and_the_udp_server() {
        let config = RegionConfig::from_configs(&server(), &regions()).unwrap();
        // No [ClientStack.LindenUDP]: the scene bucket is built with 0.
        assert_eq!(
            config.circuit_throttle,
            CircuitThrottle {
                client_max_bps: 640_000,
                scene_max_bps: 0,
            }
        );
        let mut server = server();
        server.set("ClientStack.LindenUDP", "DefaultRTO", "0");
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(config.circuit_throttle, CircuitThrottle::default());
        assert_eq!(config.circuit_throttle.scene_max_bps, 6_250_000);
        for (setting, expected) in [
            ("100", 6_250),
            (" 320000 ", 320_000),
            ("9000000", 1_000_000),
            ("-4", 6_250),
            ("1.5", 640_000),
            ("fast", 640_000),
            ("", 640_000),
        ] {
            server.set("ClientStack.LindenUDP", "client_throttle_max_bps", setting);
            let config = RegionConfig::from_configs(&server, &regions()).unwrap();
            assert_eq!(
                config.circuit_throttle.client_max_bps, expected,
                "{setting:?}"
            );
        }
        for (setting, expected) in [("0", 0), ("-1", -1), ("+125000", 125_000)] {
            server.set("ClientStack.LindenUDP", "scene_throttle_max_bps", setting);
            let config = RegionConfig::from_configs(&server, &regions()).unwrap();
            assert_eq!(
                config.circuit_throttle.scene_max_bps, expected,
                "{setting:?}"
            );
        }
        for setting in ["many", "2147483648", ""] {
            server.set("ClientStack.LindenUDP", "scene_throttle_max_bps", setting);
            assert!(
                matches!(
                    RegionConfig::from_configs(&server, &regions()),
                    Err(RegionConfigError::Value {
                        key: "scene_throttle_max_bps",
                        ..
                    })
                ),
                "{setting:?}"
            );
        }
    }

    #[test]
    fn invalid_or_overflowing_circuit_timer_settings_are_refused() {
        for (key, setting) in [
            ("DefaultRTO", "-1"),
            ("MaxRTO", "2147483648"),
            ("AckTimeout", "0"),
            ("PausedAckTimeout", "2147484"),
            ("AckTimeout", "not-a-number"),
        ] {
            let mut server = server();
            server.set("ClientStack.LindenUDP", key, setting);
            assert!(
                matches!(RegionConfig::from_configs(&server, &regions()), Err(RegionConfigError::Value { key: actual, .. }) if actual == key)
            );
        }
    }

    #[test]
    fn arrival_preserves_login_position_and_uses_region_identity() {
        let mut region = RegionConfig::from_configs(&server(), &regions()).unwrap();
        region.channel_version = "Configured server identity".into();
        let arrival = region.arrival([17.0, 29.0, 0.0]);
        assert_eq!(arrival.position, [17.0, 29.0, 0.0]);
        assert_eq!(arrival.look_at, [0.99, 0.042, 0.0]);
        assert_eq!(arrival.region_handle, (256000u64 << 32) | 256256);
        assert_eq!(arrival.channel_version, "Configured server identity");
        assert!(arrival.teleport.is_none());
    }

    #[test]
    fn captured_full_region_bypass_matches_the_staff_gate() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/access/full-region.json"))
                .unwrap();
        assert_eq!(
            fixture["pin"].as_str().unwrap(),
            "7dbaf74dd6d4c520d31875b7e37a31fade29323a"
        );
        assert_eq!(fixture["agent_limit"].as_u64().unwrap(), 0);
        let owner = Uuid::parse_str(fixture["owner"].as_str().unwrap()).unwrap();
        let manager = Uuid::parse_str(fixture["manager"].as_str().unwrap()).unwrap();
        let cases = fixture["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 20);
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let mut config = server();
            config.set("Estates", "DefaultEstateOwnerUUID", &owner.to_string());
            for (section, modules, permissions) in [
                (
                    "Startup",
                    "permissionmodules",
                    "serverside_object_permissions",
                ),
                (
                    "Permissions",
                    "permissions_modules_override",
                    "permissions_serverside_override",
                ),
            ] {
                if let Some(value) = case[modules].as_str() {
                    config.set(section, "permissionmodules", value);
                }
                if let Some(value) = case[permissions].as_bool() {
                    config.set(
                        section,
                        "serverside_object_permissions",
                        if value { "true" } else { "false" },
                    );
                }
            }
            for key in [
                "allow_grid_gods",
                "region_owner_is_god",
                "region_manager_is_god",
                "force_grid_gods_only",
            ] {
                config.set(
                    "Permissions",
                    key,
                    if case[key].as_bool().unwrap() {
                        "true"
                    } else {
                        "false"
                    },
                );
            }
            // These four captures run the module in isolation. A region with
            // secure loading enabled would reject their required module list.
            if matches!(
                name,
                "default-module-absent"
                    | "default-module-empty"
                    | "default-module-case-sensitive"
                    | "default-module-in-list"
            ) {
                config.set("Startup", "SecurePermissionsLoading", "false");
            }
            let region = RegionConfig::from_configs(&config, &regions()).unwrap();
            let mut gate = crate::staff::StaffGate::from_config(&region);
            gate.set_managers(vec![manager]);
            let agent = Uuid::parse_str(case["agent"].as_str().unwrap()).unwrap();
            let level = i32::try_from(case["user_level"].as_i64().unwrap()).unwrap();
            if region.staff_permissions != StaffPermissions::Enforce {
                assert!(!gate.needs_account_level(agent), "{name}");
            }
            let success = case["success"].as_bool().unwrap();
            assert_eq!(
                gate.bypasses(agent, Some(level)),
                success,
                "{name} disagreed with CheckLandPositionAccess"
            );
            let reason = case["reason"].as_str().unwrap();
            if success {
                assert_eq!(reason, "", "{name}");
            } else {
                assert_eq!(reason, "The region is full", "{name}");
            }
        }
    }

    #[test]
    fn full_region_permissions_follow_the_selected_module_and_section_order() {
        let mut server = server();
        let mode = |server: &Config| {
            RegionConfig::from_configs(server, &regions())
                .unwrap()
                .staff_permissions
        };
        assert_eq!(mode(&server), StaffPermissions::Enforce);
        server.set("Startup", "serverside_object_permissions", "false");
        assert_eq!(mode(&server), StaffPermissions::Bypass);
        server.set("Permissions", "serverside_object_permissions", "true");
        assert_eq!(mode(&server), StaffPermissions::Enforce);
        server.set("Startup", "permissionmodules", "PrimLimitsModule");
        assert_eq!(mode(&server), StaffPermissions::NoModule);
        server.set(
            "Permissions",
            "permissionmodules",
            "PrimLimitsModule, DefaultPermissionsModule ",
        );
        assert_eq!(mode(&server), StaffPermissions::Enforce);
        server.set("Permissions", "permissionmodules", "PrimLimitsModule");
        server.set("Permissions", "serverside_object_permissions", "unused");
        assert_eq!(mode(&server), StaffPermissions::NoModule);
        // The GodController reads the god keys with or without the module
        // (`GodController.cs` 74–112), so a value that is neither true nor
        // false stops startup under NoModule too, as it does under the
        // module. `serverside_object_permissions` stays unread: the module
        // list decides the mode before it is read.
        server.set("Permissions", "allow_grid_gods", "unused");
        assert!(RegionConfig::from_configs(&server, &regions()).is_err());
    }

    /// Whether a copy widens the item's permissions to its next owner is the
    /// region's `PropagatePermissions()` answer. With no permissions module no
    /// handler answers and the region propagates (`Scene.Permissions.cs`
    /// 236–248); `PermissionsModule` answers false while server-side object
    /// permissions are off (159, 684–690) and otherwise reads the
    /// `propagate_permissions` key, whose code default is true (159).
    #[test]
    fn the_propagate_answer_follows_the_module_and_the_key() {
        let propagate = |server: &Config| {
            RegionConfig::from_configs(server, &regions())
                .unwrap()
                .propagate_permissions
        };
        // A value that is neither true nor false is an error, not a default.
        let mut broken = server();
        broken.set("Permissions", "propagate_permissions", "perhaps");
        assert!(RegionConfig::from_configs(&broken, &regions()).is_err());
        let mut server = server();
        // No key anywhere: the code default is true.
        assert!(propagate(&server));
        // `[Permissions]` overwrites `[Startup]`, and an empty value is not a
        // value: it falls through as `GetConfigVarFromSections` does.
        server.set("Permissions", "propagate_permissions", "false");
        assert!(!propagate(&server));
        server.set("Permissions", "propagate_permissions", "");
        server.set("Startup", "propagate_permissions", "false");
        assert!(!propagate(&server));
        server.set("Startup", "propagate_permissions", "true");
        assert!(propagate(&server));
        // Server-side object permissions off: the module answers false whatever
        // the key says.
        server.set("Permissions", "propagate_permissions", "true");
        server.set("Startup", "serverside_object_permissions", "false");
        assert!(!propagate(&server));
        server.set("Permissions", "serverside_object_permissions", "true");
        assert!(propagate(&server));
        // No permissions module: no handler answers, and the region propagates
        // whatever the key says.
        server.set("Permissions", "propagate_permissions", "false");
        server.set("Permissions", "serverside_object_permissions", "unused");
        server.set("Startup", "permissionmodules", "PrimLimitsModule");
        assert!(propagate(&server));
    }

    #[test]
    fn secure_permissions_loading_names_the_first_missing_module() {
        let mut server = server();
        server.set("Permissions", "SecurePermissionsLoading", "false");
        for (list, missing) in [
            ("Other", "Other"),
            ("", ""),
            ("defaultpermissionsmodule", "defaultpermissionsmodule"),
            ("DefaultPermissionsModule, First, Last", "First"),
        ] {
            server.set("Startup", "permissionmodules", list);
            assert!(
                matches!(
                    RegionConfig::from_configs(&server, &regions()),
                    Err(RegionConfigError::MissingPermissionModule(name)) if name == missing
                ),
                "{list:?}"
            );
        }
        server.set("Startup", "SecurePermissionsLoading", "false");
        server.set("Startup", "permissionmodules", "Other");
        assert_eq!(
            StaffPermissions::read(&server).unwrap(),
            StaffPermissions::NoModule
        );
    }

    #[test]
    fn a_disabled_required_module_is_missing_at_startup() {
        let mut server = server();
        server.set("Modules", "Setup_DefaultPermissionsModule", "disabled");
        assert!(matches!(
            RegionConfig::from_configs(&server, &regions()),
            Err(RegionConfigError::MissingPermissionModule(name)) if name == "DefaultPermissionsModule"
        ));
        server.set("Startup", "SecurePermissionsLoading", "false");
        assert_eq!(
            StaffPermissions::read(&server).unwrap(),
            StaffPermissions::NoModule
        );

        server.set("Startup", "SecurePermissionsLoading", "true");
        server.set("Startup", "permissionmodules", "PrimLimitsModule");
        assert_eq!(
            StaffPermissions::read(&server).unwrap(),
            StaffPermissions::NoModule
        );
        server.set("Modules", "Setup_PrimLimitsModule", "disabled");
        assert!(matches!(
            StaffPermissions::read(&server),
            Err(RegionConfigError::MissingPermissionModule(name)) if name == "PrimLimitsModule"
        ));
    }

    #[test]
    fn permission_flags_follow_startup_then_permissions_and_force_grid_gods() {
        let config = RegionConfig::from_configs(&server(), &regions()).unwrap();
        assert!(!config.allow_grid_gods);
        assert!(!config.region_owner_is_god);
        assert!(config.user_account_server_uri.is_empty());
        assert!(config.estate_store.is_none());

        let mut server = server();
        server.set("Startup", "allow_grid_gods", "false");
        server.set("Permissions", "allow_grid_gods", "true");
        server.set("Startup", "region_owner_is_god", "true");
        server.set(
            "DatabaseService",
            "ConnectionString",
            "Data Source=region.db;Version=3",
        );
        server.set(
            "EstateDataStore",
            "ConnectionString",
            "Data Source=estate.db;Version=3",
        );
        server.set(
            "UserAccountService",
            "UserAccountServerURI",
            "http://127.0.0.1:8003",
        );
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert!(config.allow_grid_gods);
        assert!(config.region_owner_is_god);
        assert_eq!(config.user_account_server_uri, "http://127.0.0.1:8003");
        assert_eq!(
            config.estate_store.as_deref(),
            Some("Data Source=estate.db;Version=3")
        );

        server.set("Permissions", "force_grid_gods_only", "true");
        server.set("Permissions", "region_manager_is_god", "true");
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert!(config.allow_grid_gods);
        assert!(!config.region_owner_is_god);
        assert!(!config.region_manager_is_god);

        server.set("Permissions", "allow_grid_gods", "maybe");
        assert!(RegionConfig::from_configs(&server, &regions()).is_err());
    }

    /// `automatic_gods` and `implicit_gods` read like the other god keys. The
    /// GodController reads them itself, with or without the permissions
    /// module (`GodController.cs` 74–112), so a region without the module
    /// reads them the same way and the folded flags follow
    /// `force_grid_gods_only` exactly as with the module.
    #[test]
    fn automatic_and_implicit_gods_follow_the_god_keys() {
        let config = RegionConfig::from_configs(&server(), &regions()).unwrap();
        assert!(!config.automatic_gods);
        assert!(!config.implicit_gods);

        // No module: the keys still read, and the fold still applies.
        let mut no_module = server();
        no_module.set("Startup", "permissionmodules", "PrimLimitsModule");
        no_module.set("Startup", "automatic_gods", "true");
        no_module.set("Startup", "region_manager_is_god", "true");
        no_module.set("Permissions", "force_grid_gods_only", "true");
        no_module.set("Permissions", "region_owner_is_god", "true");
        let config = RegionConfig::from_configs(&no_module, &regions()).unwrap();
        assert_eq!(config.staff_permissions, StaffPermissions::NoModule);
        assert!(config.automatic_gods);
        assert!(!config.implicit_gods);
        // `force_grid_gods_only` forces the grid flag on and both estate
        // flags off, as with the module (`GodController.cs` 84–98).
        assert!(config.allow_grid_gods);
        assert!(!config.region_owner_is_god);
        assert!(!config.region_manager_is_god);

        let mut server = server();
        server.set("Startup", "automatic_gods", "true");
        server.set("Permissions", "implicit_gods", "true");
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert!(config.automatic_gods);
        assert!(config.implicit_gods);

        server.set("Permissions", "automatic_gods", "false");
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert!(!config.automatic_gods);
        assert!(config.implicit_gods);

        server.set("Permissions", "automatic_gods", "maybe");
        assert!(RegionConfig::from_configs(&server, &regions()).is_err());
    }

    #[test]
    fn object_store_follows_the_simulation_section() {
        let mut server = server();
        assert!(
            RegionConfig::from_configs(&server, &regions())
                .unwrap()
                .object_store
                .is_none()
        );
        server.set(
            "DatabaseService",
            "ConnectionString",
            "URI=file:OpenSim.db;UseUTF16Encoding=True",
        );
        server.set(
            "DatabaseService",
            "StorageProvider",
            "OpenSim.Data.SQLite.dll",
        );
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(
            config
                .object_store
                .as_ref()
                .map(|store| store.connection.as_str()),
            Some("URI=file:OpenSim.db;UseUTF16Encoding=True")
        );
        assert_eq!(
            config.object_store.as_ref().map(|store| store.kind),
            Some(ferroan_scene::ObjectStoreKind::Sqlite)
        );
        server.set(
            "SimulationDataStore",
            "ConnectionString",
            "Data Source=prims.db;Version=3",
        );
        let config = RegionConfig::from_configs(&server, &regions()).unwrap();
        assert_eq!(
            config
                .object_store
                .as_ref()
                .map(|store| store.connection.as_str()),
            Some("Data Source=prims.db;Version=3")
        );
        server.set(
            "SimulationDataStore",
            "StorageProvider",
            "OpenSim.Data.Null.dll",
        );
        assert!(
            RegionConfig::from_configs(&server, &regions())
                .unwrap()
                .object_store
                .is_none()
        );
        server.set(
            "SimulationDataStore",
            "StorageProvider",
            "OpenSim.Data.MySQL.dll",
        );
        server.set(
            "SimulationDataStore",
            "ConnectionString",
            "Server=127.0.0.1;Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None",
        );
        let mysql = RegionConfig::from_configs(&server, &regions())
            .unwrap()
            .object_store
            .unwrap();
        assert_eq!(
            mysql.connection,
            "Server=127.0.0.1;Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None"
        );
        assert_eq!(mysql.kind, ferroan_scene::ObjectStoreKind::Mysql);
        server.set(
            "SimulationDataStore",
            "ConnectionString",
            "Data Source=127.0.0.1;Database=ferroan;User ID=ferroan;Password=ferroan",
        );
        let shipped = RegionConfig::from_configs(&server, &regions())
            .unwrap()
            .object_store
            .unwrap();
        assert_eq!(shipped.kind, ferroan_scene::ObjectStoreKind::Mysql);
        assert!(shipped.connection.contains("Data Source="));
        server.set(
            "SimulationDataStore",
            "StorageProvider",
            "OpenSim.Data.PGSQL.dll",
        );
        server.set(
            "SimulationDataStore",
            "ConnectionString",
            "Host=127.0.0.1;Port=15433;Database=ferroan;Username=ferroan;Password=ferroan;SSL Mode=Disable",
        );
        let postgres = RegionConfig::from_configs(&server, &regions())
            .unwrap()
            .object_store
            .unwrap();
        assert_eq!(
            postgres.connection,
            "Host=127.0.0.1;Port=15433;Database=ferroan;Username=ferroan;Password=ferroan;SSL Mode=Disable"
        );
        assert_eq!(postgres.kind, ferroan_scene::ObjectStoreKind::Postgres);
    }

    #[test]
    fn handshake_uses_region_identity_type_and_configured_estate_owner() {
        let mut server = server();
        server.set(
            "Estates",
            "DefaultEstateOwnerUUID",
            "00000000-0000-0000-0000-000000000003",
        );
        let mut regions = regions();
        regions.set("Ferroan Test", "RegionType", "Configured Region Type");
        let config = RegionConfig::from_configs(&server, &regions).unwrap();
        let packet = config.handshake.build(true, false);
        assert_eq!(packet.region_info.sim_name, b"Ferroan Test\0");
        assert_eq!(
            packet.region_info3.product_name,
            b"Configured Region Type\0"
        );
        assert_eq!(packet.region_info2.region_id, config.id);
        assert_eq!(packet.region_info.sim_owner, config.estate_owner);
        assert!(!packet.region_info.cache_id.is_nil());
        assert_eq!(
            packet.region_info.cache_id,
            config.clone().handshake.cache_id
        );
    }

    #[test]
    fn invalid_region_inputs_return_errors_before_any_network_binding() {
        for (key, setting) in [
            ("RegionUUID", "not-a-uuid"),
            ("Location", "8388608,0"),
            ("Location", "-1,1000"),
            ("Location", "1000,1000,1000"),
            ("InternalPort", "65536"),
            ("InternalPort", "0"),
            ("InternalAddress", "host.example.invalid"),
            ("ExternalHostName", "host.example.invalid/path"),
            ("SizeX", "512"),
            // A value that does not parse stops startup, as every other
            // configuration UUID does. This key is in the region section, so a
            // *parsed* non-zero value is refused there too; the two refusals are
            // different lines and
            // `the_region_section_is_read_and_a_named_static_tile_is_refused`
            // covers the second one.
            ("MaptileStaticUUID", "not-a-uuid"),
        ] {
            let mut regions = regions();
            regions
                .merge(&Config::parse(&format!("[Ferroan Test]\n{key}={setting}\n")).unwrap())
                .expect("merge");
            assert!(
                RegionConfig::from_configs(&server(), &regions).is_err(),
                "{key}"
            );
        }
        let mut multiple = regions();
        multiple
            .merge(
                &Config::parse(
                    "[Second Region]\nRegionUUID=00000000-0000-0000-0000-000000000002\n",
                )
                .unwrap(),
            )
            .expect("merge");
        assert!(matches!(
            RegionConfig::from_configs(&server(), &multiple),
            Err(RegionConfigError::RegionCount)
        ));
    }

    #[test]
    fn service_uri_credentials_are_refused_without_echoing_them() {
        let mut config = server();
        config
            .merge(
                &Config::parse(
                    "[GridService]\nGridServerURI=http://test:private-test-value@localhost:8003\n",
                )
                .unwrap(),
            )
            .expect("merge");
        let error = RegionConfig::from_configs(&config, &regions())
            .err()
            .unwrap();
        assert!(!error.to_string().contains("private-test-value"));
    }

    #[test]
    fn region_server_includes_and_substitution_use_ferroan_config() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.scratch")
            .join(format!("region-config-{}", Uuid::new_v4()));
        fs::create_dir_all(dir.join("Regions")).unwrap();
        fs::write(dir.join("RegionServer.ini"), "[Const]\nServicePort=8003\n[GridService]\nGridServerURI=http://127.0.0.1:${Const|ServicePort}\n[PresenceService]\nPresenceServerURI=http://127.0.0.1:${Const|ServicePort}\n[GridUserService]\nGridUserServerURI=http://127.0.0.1:${Const|ServicePort}\n[Startup]\nInclude-Network=network.ini\n").unwrap();
        fs::write(
            dir.join("network.ini"),
            "[Network]\nhttp_listener_port=9100\nbind_ip_address=127.0.0.2\n[Map]\nGenerateMaptiles=false\n",
        )
        .unwrap();
        fs::write(dir.join("Regions/custom-name.ini"), "[Ferroan Test]\nRegionUUID=6d1a7f4e-0c3b-4f53-9a1e-5f0e3c2a9b01\nLocation=1000,1001\nInternalAddress=127.0.0.1\nInternalPort=9100\nExternalHostName=127.0.0.1\n").unwrap();
        let load = RegionLoad {
            config_dir: dir.clone(),
            argv: Config::parse(
                "[Startup]\ninimaster=none\ninifile=RegionServer.ini\ninidirectory=missing\n",
            )
            .unwrap(),
            environment: BTreeMap::new(),
        };
        let config = RegionConfig::load(&load).unwrap();
        assert_eq!(config.grid_server_uri, "http://127.0.0.1:8003");
        assert_eq!(config.http_bind, "127.0.0.2:9100".parse().unwrap());
        fs::remove_dir_all(dir).unwrap();
    }

    const ZERO_TILE: &str = "00000000-0000-0000-0000-000000000000";
    const FIRST_TILE: &str = "00000000-0000-0000-0000-000000000001";
    const SECOND_TILE: &str = "00000000-0000-0000-0000-000000000002";

    fn regions_with_static_tile(tile: &str) -> Config {
        let mut regions = regions();
        regions.set("Ferroan Test", "MaptileStaticUUID", tile);
        regions
    }

    /// `Scene.cs` 1092 and 1105–1118: `GenerateMaptiles` that is not false stops
    /// startup, and the false branch's `MaptileStaticUUID` is refused while
    /// nothing serves the asset.
    ///
    /// The pin's precedence between the `[Map]`/`[Startup]` key and the region
    /// section's own is **not** observable here, and the test does not claim it
    /// is: both keys are read, either being non-nil is the refusal, and
    /// `RegionConfigError::Value` carries a `&'static str` reason that cannot
    /// name which UUID was resolved. Which of two non-nil values the pin would
    /// have installed is therefore indistinguishable, and `docs/found/Q672.md`
    /// records the precedence for P5.58 (Q674), the row that installs it.
    #[test]
    fn startup_overrides_map_section_for_generation_and_refuses_a_static_tile() {
        // The local `server` shadows the helper of that name, so the config with
        // no map key at all is taken first.
        let only_map = server();
        let mut server = server();
        server.set("Map", "GenerateMaptiles", "true");
        server.set("Startup", "GenerateMaptiles", "false");
        server.set("Map", "MaptileStaticUUID", FIRST_TILE);
        server.set("Startup", "MaptileStaticUUID", ZERO_TILE);
        // Startup's key is present, so it is the section read, and its zero names
        // no asset. The region section names none either, so the region starts:
        // this is the half a refusal widened to every region would fail.
        RegionConfig::from_configs(&server, &regions())
            .expect("a region that names no static tile starts");

        server.set("Map", "GenerateMaptiles", "false");
        server.set("Startup", "GenerateMaptiles", "true");
        assert!(matches!(
            RegionConfig::from_configs(&server, &regions()),
            Err(RegionConfigError::Value {
                key: "GenerateMaptiles",
                ..
            })
        ));

        // Startup's non-zero key is the one the pin would install, and the
        // refusal names the region's own section.
        server.set("Startup", "GenerateMaptiles", "false");
        server.set("Map", "MaptileStaticUUID", ZERO_TILE);
        server.set("Startup", "MaptileStaticUUID", FIRST_TILE);
        assert!(matches!(
            RegionConfig::from_configs(&server, &regions()),
            Err(RegionConfigError::Value {
                section,
                key: "MaptileStaticUUID",
                ..
            }) if section == "Ferroan Test"
        ));

        // With no Startup key at all the read falls to Map, and Map's non-zero
        // key is refused the same way. `server` above still carries one, and
        // Startup would win.
        let mut without_startup = only_map;
        without_startup.set("Map", "MaptileStaticUUID", SECOND_TILE);
        assert!(matches!(
            RegionConfig::from_configs(&without_startup, &regions()),
            Err(RegionConfigError::Value {
                key: "MaptileStaticUUID",
                ..
            })
        ));
    }

    /// `Scene.cs` 1113–1116: a `[Map]`/`[Startup]` key that is absent or zero
    /// falls back to `RegionInfo.MaptileStaticUUID`, the region's own section,
    /// and a region section that names none leaves the zero UUID. Ferroan starts
    /// on the two combinations that name no asset and refuses the two that name
    /// one, from either section.
    #[test]
    fn the_region_section_is_read_and_a_named_static_tile_is_refused() {
        // The local `server` in the other test shadows the helper of that name,
        // and a closure over one config cannot outlive a write to it, so each
        // config here is its own binding.
        let no_key = server();
        let mut with_zero = server();
        with_zero.set("Map", "MaptileStaticUUID", ZERO_TILE);
        let mut with_first = server();
        with_first.set("Map", "MaptileStaticUUID", FIRST_TILE);
        let refused = |config: &Config, regions: &Config| {
            matches!(
                RegionConfig::from_configs(config, regions),
                Err(RegionConfigError::Value {
                    key: "MaptileStaticUUID",
                    ..
                })
            )
        };
        let accepted = |config: &Config, regions: &Config| {
            RegionConfig::from_configs(config, regions)
                .expect("a region that names no static tile starts");
        };
        // A zero `[Map]` key and no region key name no asset.
        accepted(&with_zero, &regions());
        // …but the region section's own key is read, and a non-zero one is
        // refused even though `[Map]` is zero. Without that read this line and
        // the last would both be accepted and the test would not notice.
        assert!(refused(&with_zero, &regions_with_static_tile(SECOND_TILE)));
        // A non-zero `[Map]` key is refused over the region section's.
        assert!(refused(&with_first, &regions_with_static_tile(SECOND_TILE)));
        // With no key at all in either section the default holds, and the region
        // section alone still decides.
        accepted(&no_key, &regions_with_static_tile(ZERO_TILE));
        assert!(refused(&no_key, &regions_with_static_tile(FIRST_TILE)));
    }

    #[test]
    fn unsupported_auth_is_refused_for_network_and_each_used_service_without_secrets() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/pin3/login-robustness.json"))
                .unwrap();
        for section in [
            "Network",
            "GridService",
            "PresenceService",
            "GridUserService",
            "InventoryService",
            "AssetService",
        ] {
            for entry in fixture["auth_types"]["network"].as_array().unwrap() {
                let auth = entry["auth"].as_str().unwrap();
                let mut config = server();
                config.set(section, "AuthType", auth);
                config.set(section, "HttpAuthPassword", "private-test-value");
                let result = RegionConfig::from_configs(&config, &regions());
                if entry["adds_authorization"].as_bool() == Some(true) {
                    let error = result.err().unwrap();
                    assert!(
                        matches!(
                            error,
                            RegionConfigError::Value {
                                key: "AuthType",
                                ..
                            }
                        ),
                        "{section} {auth}"
                    );
                    assert!(!error.to_string().contains("private-test-value"));
                } else {
                    assert!(result.is_ok(), "{section} {auth}");
                }
            }
            let mut config = server();
            config.set(section, "AuthType", "NotAServiceAuthValue");
            let error = RegionConfig::from_configs(&config, &regions())
                .err()
                .unwrap();
            assert!(matches!(
                error,
                RegionConfigError::Value {
                    key: "AuthType",
                    ..
                }
            ));
        }
    }

    #[test]
    fn required_presence_and_grid_user_uris_are_validated_without_credentials() {
        for (section, key) in [
            ("PresenceService", "PresenceServerURI"),
            ("GridUserService", "GridUserServerURI"),
        ] {
            for setting in [
                "",
                "not-a-uri",
                "http://test:private-test-value@localhost:8003",
            ] {
                let mut config = server();
                config.set(section, key, setting);
                let error = RegionConfig::from_configs(&config, &regions())
                    .err()
                    .unwrap();
                assert!(
                    matches!(error, RegionConfigError::Value { key: actual, .. } if actual == key)
                );
                assert!(!error.to_string().contains("private-test-value"));
            }
        }
        let mut config = server();
        config.set(
            "GridUserService",
            "GridUserServerURI",
            "http://127.0.0.1:8003/",
        );
        assert!(RegionConfig::from_configs(&config, &regions()).is_ok());
        config.set(
            "GridUserService",
            "GridUserServerURI",
            "http://127.0.0.1:8003/prefix",
        );
        assert!(matches!(
            RegionConfig::from_configs(&config, &regions()),
            Err(RegionConfigError::Value {
                key: "GridUserServerURI",
                ..
            })
        ));
    }

    #[test]
    fn all_ini_files_count_regions_separately_and_xml_is_refused() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.scratch")
            .join(format!("region-files-{}", Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        assert!(matches!(
            load_regions(&dir),
            Err(RegionConfigError::RegionCount)
        ));
        fs::write(dir.join("empty.ini"), "; no region here\n").unwrap();
        fs::write(dir.join("custom.ini"), "[Same Name]\nLocation=1000,1000\n").unwrap();
        assert_eq!(
            load_regions(&dir).unwrap().get("Same Name", "Location"),
            Some("1000,1000")
        );
        fs::write(dir.join("second.ini"), "[Same Name]\nLocation=1001,1000\n").unwrap();
        assert!(matches!(
            load_regions(&dir),
            Err(RegionConfigError::RegionCount)
        ));
        fs::remove_file(dir.join("second.ini")).unwrap();
        fs::write(dir.join("old-region.xml"), "<Region/>\n").unwrap();
        assert!(matches!(
            load_regions(&dir),
            Err(RegionConfigError::XmlRegions)
        ));
        fs::remove_dir_all(dir).unwrap();
    }
}

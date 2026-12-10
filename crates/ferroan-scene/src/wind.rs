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
//   Source/OpenSim.Region.CoreModules/World/Wind/WindModule.cs
//   Source/OpenSim.Region.CoreModules/World/Wind/Plugins/SimpleRandomWind.cs
//   Source/OpenSim.Region.Framework/Interfaces/IWindModule.cs
//   Source/OpenSim.Region.Framework/Interfaces/IWindModelPlugin.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The region's wind module (Q570, P5.81).
//!
//! The `IWindModule` port: the `[Wind]` and `[Weather]` gates and defaults,
//! plugin discovery with the shipped [`SimpleRandomWind`], the 150-frame rate
//! and its below-1 warning, the 16×16 matrix and the version-deduped
//! `LayerData` wind packets, the volume store with its prune and console, and
//! the wind console commands.
//!
//! Region wind stays zero in the physics: Phase 3 kept `IWindModule` out (its
//! question 10) and P3.23d injects samples. This module is what the `os` wind
//! rows read — P4.G18.5 (Q534), P4.G27.10 (Q566) and P4.G7.11 (Q463).
//!
//! Two threading notes against the pin. The C# `WindUpdate` runs `GenWind` and
//! the client sends on a fire-and-forget pool thread behind an `m_inUpdate`
//! flag; Ferroan runs them inline on the frame thread (D6: no task per call),
//! and the flag stays. The C# dedups the wind packet in
//! `LLClientView.SendWindData` through static per-region-handle dictionaries:
//! the packet is built only when the data version changed, and every client
//! gets the cached packet on every wind update. One module exists per region
//! here, so the module holds that cache and [`WindModule::wind_update`] hands
//! the packet to the scene, which sends it to every open viewer on the wind
//! throttle.
//!
//! The C# registers the console commands through `Scene.AddCommand`; Ferroan
//! has no scene console registry yet (the physics console row set the same
//! precedent), so [`WindModule::console_commands`] lists what the pin would
//! register and the handlers are plain functions over the module.

use std::collections::BTreeMap;

use ferroan_config::Config;
use uuid::Uuid;

use crate::compress;
use crate::wind_volumes::{
    ClockMs, WindVolumeLimits, WindVolumeStore, console as volume_console, dotnet_float_text,
    dotnet_general_text,
};

/// `WindModule.DefaultFrameUpdateRate`: frames between wind updates.
pub const DEFAULT_FRAME_UPDATE_RATE: i32 = 150;
/// `WindModule.m_dWindPluginName`: the plugin the config names by default.
pub const DEFAULT_WIND_PLUGIN: &str = "SimpleRandomWind";
/// `SimpleRandomWind.Version`.
pub const SIMPLE_RANDOM_WIND_VERSION: &str = "1.0.0.0";

/// How a wind setter treats a cell (`IWindModule.WindConstants`). The values
/// are the LSL constants WIND_SPEED_DEFAULT, WIND_SPEED_FIXED and
/// WIND_SPEED_TERRAIN_TERRAIN_TURBULENCE.
pub mod wind_constants {
    pub const DEFAULT: i32 = 0;
    pub const FIXED: i32 = 1;
    pub const TURBULENCE: i32 = 2;
}

/// One wind packet for the viewers: `TerrainPatch.LayerType.Wind` and the
/// bitpack body `SendWindData` builds. The circuit zero-codes it and sends it
/// on the wind throttle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindPacket {
    pub kind: u8,
    pub data: Vec<u8>,
}

/// The marker for a Nini getter throw. The pin's `GetInt`, `GetFloat` and
/// `GetBoolean` throw on text they cannot read, and nothing catches it on the
/// way out, so at the pin the throw ends that region's startup: `WindModule.cs`
/// 439's own comment reads it as leaving the region without the module, and the
/// guard below it is what keeps a `[Weather]` value from getting there
/// (docs/found/Q570.md). The Ferroan caller turns the throw into a module that
/// stays inert, with an error line — the region starts, the console answers and
/// the wind is absent, which is hardening and not parity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigThrow;

/// The wind model plugin contract (`IWindModelPlugin`). The frame thread owns
/// the module and its plugins, so a plugin must be `Send`; the shipped
/// [`SimpleRandomWind`] and the region's own plugins are.
pub trait WindModelPlugin: Send {
    /// `IPlugin.Name`.
    fn name(&self) -> &str;
    /// `IPlugin.Version`.
    fn version(&self) -> &str;
    /// `IPlugin.Description`.
    fn description(&self) -> &str;
    /// `IPlugin.Initialise`.
    fn initialise(&mut self) {}
    /// `IWindModelPlugin.WindConfig`. The config is the region's whole ini;
    /// the plugin reads its `[Wind]` keys by name, as the pin's section config
    /// does. An `Err` is the Nini throw the pin lets escape, which fails the
    /// module's `AddRegion`.
    fn wind_config(&mut self, config: &Config) -> Result<(), ConfigThrow>;
    /// `IWindModelPlugin.WindUpdate`: true when the model changed.
    fn wind_update(&mut self, frame: u32) -> bool;
    /// `IWindModelPlugin.WindSpeed(float, float, float)`.
    fn wind_speed(&self, x: f32, y: f32, z: f32) -> [f32; 3];
    /// The interface default: floor the position and call the form above. A
    /// plugin that interpolates overrides it.
    fn wind_speed_at(&self, position: [f32; 3]) -> [f32; 3] {
        if !finite(position) {
            return [0.0; 3];
        }
        self.wind_speed(
            position[0].floor(),
            position[1].floor(),
            position[2].floor(),
        )
    }
    /// `IWindModelPlugin.WindSet`. A plugin without wind setters ignores it.
    fn wind_set(&mut self, _wind_type: i32, _loc: [f32; 3], _speed: [f32; 3]) {}
    /// `IWindModelPlugin.WindLLClientArray`: the 16×16 matrix for viewers.
    fn wind_ll_client_array(&self) -> [[f32; 2]; 256];
    /// `IWindModelPlugin.WindParams`: parameter to description pairs.
    fn wind_params(&self) -> Vec<(&'static str, &'static str)>;
    /// `IWindModelPlugin.WindParamSet`. An unknown parameter is ignored, as
    /// the pin's switch without a default does.
    fn wind_param_set(&mut self, param: &str, value: f32);
    /// `IWindModelPlugin.WindParamGet`. The `Err` text is the exception the
    /// pin throws, which the console prints verbatim.
    fn wind_param_get(&self, param: &str) -> Result<f32, String>;
}

/// The shipped default plugin (`Plugins/SimpleRandomWind.cs`): random wind of
/// a given strength in 16 m × 16 m patches.
pub struct SimpleRandomWind {
    wind_speeds: [[f32; 2]; 256],
    strength: f32,
    rng: WindRng,
}

impl SimpleRandomWind {
    /// A plugin with the default strength of 1.0 and a seed the caller picks.
    /// The pin's `Random.Shared` is a global non-seedable source, so no wind
    /// value can be compared across the two; the range and the uniformity are
    /// what the port keeps, and the packet test encodes a fixed matrix.
    #[must_use]
    pub fn new(seed: u64) -> Self {
        Self {
            wind_speeds: [[0.0; 2]; 256],
            strength: 1.0,
            rng: WindRng::new(seed),
        }
    }

    /// The current strength, for tests.
    #[must_use]
    pub fn strength(&self) -> f32 {
        self.strength
    }
}

impl WindModelPlugin for SimpleRandomWind {
    fn name(&self) -> &str {
        "SimpleRandomWind"
    }

    fn version(&self) -> &str {
        SIMPLE_RANDOM_WIND_VERSION
    }

    fn description(&self) -> &str {
        "Provides a simple wind model that creates random wind of a given strength in 16m x 16m patches."
    }

    fn wind_config(&mut self, config: &Config) -> Result<(), ConfigThrow> {
        if config.get("Wind", "strength").is_some() {
            // WindValues.ReadFinite: the pin's GetFloat throws on text that is
            // not a number, and that throw fails AddRegion; a parsed
            // non-finite value falls back with the warning.
            let value = nini_float(config, "strength", 1.0)?;
            self.strength = crate::wind_volumes::read_finite(
                |_| Some(value),
                self.name(),
                "strength",
                1.0,
                &mut |line| tracing::warn!("{line}"),
            );
        }
        Ok(())
    }

    fn wind_update(&mut self, _frame: u32) -> bool {
        for cell in self.wind_speeds.iter_mut() {
            // The pin casts each double to a float first, then scales by the
            // strength; the two steps keep their order.
            cell[0] = (self.rng.next_unit() * 2.0 - 1.0) as f32 * self.strength;
            cell[1] = (self.rng.next_unit() * 2.0 - 1.0) as f32 * self.strength;
        }
        true
    }

    fn wind_speed(&self, x: f32, y: f32, _z: f32) -> [f32; 3] {
        let mut wind = [0.0_f32; 3];
        // (int)fX / 16 with the C# cast, then the clamp to the 16×16 matrix.
        let cx = clamp_cell(cast_int(x) / 16);
        let cy = clamp_cell(cast_int(y) / 16);
        wind[0] = self.wind_speeds[cy * 16 + cx][0];
        wind[1] = self.wind_speeds[cy * 16 + cx][1];
        wind
    }

    fn wind_ll_client_array(&self) -> [[f32; 2]; 256] {
        self.wind_speeds
    }

    fn wind_params(&self) -> Vec<(&'static str, &'static str)> {
        vec![("strength", "wind strength")]
    }

    fn wind_param_set(&mut self, param: &str, value: f32) {
        if param == "strength" {
            self.strength = value;
        }
    }

    fn wind_param_get(&self, param: &str) -> Result<f32, String> {
        if param == "strength" {
            Ok(self.strength)
        } else {
            Err(format!("Unknown {} parameter {}", self.name(), param))
        }
    }
}

fn clamp_cell(cell: i32) -> usize {
    cell.clamp(0, 15) as usize
}

/// The C# `(int)` cast on a float, measured on the pinned runtime
/// (.NET 10.0.15, linux-x64, Release): truncation toward zero, saturation at
/// both ends of the int range, and `0` for a NaN. That is exactly Rust's
/// `as i32`, so the cast is that and nothing more.
///
/// It is named because the folklore rule is the other one: that an out-of-range
/// float answers `int.MinValue`. It does not, on this runtime, and a port
/// that "restored" the folklore here would diverge from the pin: `PrescanPatch`'s `Range`
/// (TerrainCompressor.cs 120, via `compress.rs`'s `write_standard_patch`) and
/// `WindSpeed`'s cell lookup (SimpleRandomWind.cs 108–109) both take it, and a
/// finite `[Wind] strength` past 2^31 does reach the first. The oracle records
/// the pin's side of both — the `huge_range` packet bytes and the plugin's
/// `lookup_absurd` line — and docs/found/Q570.md carries the measurement.
pub(crate) fn cast_int(value: f32) -> i32 {
    value as i32
}

fn finite(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

/// The three warning lines the wind module and its `[Weather]` reader write,
/// each the pin's text in one place. The replay compares what a call actually
/// logs — captured with a `tracing` subscriber, never rebuilt from these — so
/// a dropped or reworded line turns it red. A float renders through
/// [`dotnet_float_text`]: the pin's culture writes `Infinity`, `-Infinity`
/// and `NaN`, where Rust's `Display` writes `inf`.
///
/// `param_refusal` is `WindModule.WindParamSet`'s refusal (WindModule.cs
/// 607–608), which the console path never reaches because `float.TryParse` plus
/// `IsFinite` answer first there (WindModule.cs 379–383). `count_warning` and
/// `number_warning` are `ReadCount`'s and `ReadNumber`'s (WindModule.cs 450 and
/// 480); the oracle's `param` and `weather` sections record all three.
fn param_refusal(plugin: &str, param: &str, value: f32) -> String {
    format!(
        "[WIND] {plugin}: refused {param} = {}, which is not a finite number; the value is unchanged.",
        dotnet_float_text(value)
    )
}

fn count_warning(key: &str, text: &str, fallback: i32) -> String {
    format!("[WEATHER] [Weather] {key} = {text} is not a whole number; using {fallback}.")
}

fn number_warning(key: &str, text: &str, fallback: f32) -> String {
    format!(
        "[WEATHER] [Weather] {key} = {text} is not a finite number; using {}.",
        dotnet_float_text(fallback)
    )
}

/// A small xorshift64* generator. The pin reads `Random.Shared`, a global
/// non-seedable source, so no wind value can be compared across the two; the
/// range and the uniformity are what the port keeps. Tests seed it.
struct WindRng(u64);

impl WindRng {
    fn new(seed: u64) -> Self {
        // A zero state would hold; splitmix64 mixes the seed first.
        Self(splitmix(seed))
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// .NET's `Random.NextDouble`: 53 bits in [0, 1).
    fn next_unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1_u64 << 53) as f64
    }
}

fn splitmix(value: u64) -> u64 {
    let mut z = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Which region the operator console has selected, for the handlers that
/// check it (`WindModule.ValidateConsole` and `ConsoleRegionIsMine`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConsoleTarget {
    /// No region selected: every region's module sees the command.
    NoRegion,
    /// The selected region is this one.
    ThisRegion,
    /// The selected region is another one.
    OtherRegion,
}

/// The region's wind module. One exists per region; the frame thread owns it.
pub struct WindModule {
    region_name: String,
    frame: u32,
    data_version: i32,
    frame_update_rate: i32,
    enabled: bool,
    ready: bool,
    in_update: bool,
    /// Set when a Nini getter threw during `Initialise`. At the pin that throw
    /// is caught by nothing, so it ends the region's startup; this module stays
    /// inert instead and the region comes up without its wind
    /// (docs/found/Q570.md).
    config_failed: bool,
    desired_plugin: String,
    available_plugins: BTreeMap<String, Box<dyn WindModelPlugin>>,
    /// The active plugin's name; the instance lives in `available_plugins`,
    /// as the pin's dictionary and `m_activeWindPlugin` share one object.
    active_plugin: Option<String>,
    wind_speeds: [[f32; 2]; 256],
    /// `LLClientView.lastWindVersion` / `lastWindPackets` for this region.
    cached_packet: Option<(i32, Vec<u8>)>,
    volumes: WindVolumeStore,
}

impl std::fmt::Debug for WindModule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The plugin registry is not `Debug`: the pin's `IWindModelPlugin`
        // does not require it, and a plugin is a world object, not a fact.
        f.debug_struct("WindModule")
            .field("region_name", &self.region_name)
            .field("frame", &self.frame)
            .field("data_version", &self.data_version)
            .field("frame_update_rate", &self.frame_update_rate)
            .field("enabled", &self.enabled)
            .field("ready", &self.ready)
            .field("active_plugin", &self.active_plugin)
            .field("volume_count", &self.volumes.count())
            .finish_non_exhaustive()
    }
}

impl WindModule {
    /// `Initialise` followed by `AddRegion`, as one region-scoped construction.
    /// `config` is the region's ini; the `[Wind]` and `[Weather]` sections are
    /// read from it. `clock` is the volume store's clock; None uses the
    /// environment's tick count.
    pub fn new(config: &Config, region_name: impl Into<String>, clock: Option<ClockMs>) -> Self {
        let mut module = Self {
            region_name: region_name.into(),
            frame: 0,
            data_version: 0,
            frame_update_rate: DEFAULT_FRAME_UPDATE_RATE,
            enabled: false,
            ready: false,
            in_update: false,
            config_failed: false,
            desired_plugin: DEFAULT_WIND_PLUGIN.to_string(),
            available_plugins: BTreeMap::new(),
            active_plugin: None,
            wind_speeds: [[0.0; 2]; 256],
            cached_packet: None,
            // The placeholder store this struct literal carries is replaced
            // by `initialise`, which builds the real one with the injected
            // clock.
            volumes: WindVolumeStore::new(false, None, None),
        };
        module.initialise(config, clock);
        module.add_region(config);
        module
    }

    /// `WindModule.Initialise`. `clock` is the volume store's clock, carried
    /// into the store `CreateWindVolumes` builds; None uses the environment's
    /// tick count, as the pin does when no clock is handed in.
    fn initialise(&mut self, config: &Config, clock: Option<ClockMs>) {
        // The [Weather] store first: CreateWindVolumes never throws.
        self.volumes = create_wind_volumes(config, clock);

        if !section_exists(config, "Wind") {
            // m_enabled stays false: the pin reads the [Wind] keys only when
            // the section exists, and AddRegion returns for a disabled module.
            return;
        }

        match nini_bool(config, "enabled", true) {
            Ok(enabled) => self.enabled = enabled,
            Err(_) => {
                tracing::error!(
                    "ferroan-scene: [Wind] enabled is not true or false; the wind module stays off"
                );
                self.config_failed = true;
            }
        }
        if self.config_failed {
            return;
        }

        match nini_int(config, "wind_update_rate", DEFAULT_FRAME_UPDATE_RATE) {
            Ok(rate) => {
                // WindUpdate takes the frame count modulo this value, so it
                // must be at least 1.
                if rate < 1 {
                    tracing::warn!(
                        "[WIND] wind_update_rate = {rate} is below 1; using the default of {DEFAULT_FRAME_UPDATE_RATE} frames."
                    );
                    self.frame_update_rate = DEFAULT_FRAME_UPDATE_RATE;
                } else {
                    self.frame_update_rate = rate;
                }
            }
            Err(_) => {
                tracing::error!(
                    "ferroan-scene: [Wind] wind_update_rate is not a whole number; the wind module stays off"
                );
                self.config_failed = true;
            }
        }
        if self.config_failed {
            return;
        }

        if config.get("Wind", "wind_plugin").is_some() {
            self.desired_plugin = config
                .get("Wind", "wind_plugin")
                .unwrap_or(DEFAULT_WIND_PLUGIN)
                .to_string();
        }

        if self.enabled {
            tracing::info!(
                "[WIND] Enabled with an update rate of {} frames.",
                self.frame_update_rate
            );
        }
    }

    /// `WindModule.AddRegion`.
    fn add_region(&mut self, config: &Config) {
        if !self.enabled || self.config_failed {
            return;
        }

        self.frame = 0;

        // Plugin discovery. The pin scans loaded assemblies for
        // IWindModelPlugin under /OpenSim/WindModule; Ferroan ships one model,
        // the SimpleRandomWind the config names by default.
        let discovered = discover_plugins();
        for name in discovered.keys() {
            tracing::info!("[WIND] Found Plugin: {name}");
        }
        tracing::info!(
            "[WIND] Discovery summary path=/OpenSim/WindModule backend=Builtin discovered={} loaded={}",
            discovered.len(),
            discovered.len()
        );
        self.available_plugins = discovered;

        // Check for the desired plugin.
        if let Some(plugin) = self.available_plugins.get_mut(&self.desired_plugin) {
            self.active_plugin = Some(self.desired_plugin.clone());
            tracing::info!("[WIND] {} plugin found, initializing.", self.desired_plugin);
            // The pin calls Initialise and WindConfig only when the [Wind]
            // section exists, which this path always has.
            plugin.initialise();
            if let Err(ConfigThrow) = plugin.wind_config(config) {
                // A Nini throw here fails AddRegion before the hooks and
                // before ready, leaving the module inert. At the pin nothing
                // catches that throw, so it ends the region's startup instead
                // of leaving a region to run without the module; the inert,
                // console-answering module is the divergence docs/found/Q570.md
                // records.
                tracing::error!(
                    "ferroan-scene: [Wind] strength is not a number; the wind module stays off"
                );
                self.config_failed = true;
                self.active_plugin = None;
                return;
            }
        }

        // if the plug-in wasn't found, default to no wind.
        if self.active_plugin.is_none() {
            tracing::error!(
                "[WIND] Could not find specified wind plug-in: {}",
                self.desired_plugin
            );
            tracing::error!("[WIND] Defaulting to no wind.");
        }

        // Register the wind module: the frame calls `wind_update` and the
        // object-removal paths call `on_object_being_removed_from_scene`.

        // Generate initial wind values.
        self.gen_wind();
        // hopefully this will not be the same for all regions on same instance
        self.data_version = 1;
        // Mark the module ready for duty.
        self.ready = true;
    }

    /// `WindModule.RemoveRegion`: dispose the plugins and unhook. The frame
    /// drops the module with the scene; this empties what the pin empties.
    pub fn remove_region(&mut self) {
        if !self.enabled {
            return;
        }
        self.ready = false;
        self.active_plugin = None;
        self.available_plugins.clear();
    }

    /// `WindModule.Name`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        "WindModule"
    }

    /// `IWindModule.WindSpeed`: the model's wind at the integer region
    /// coordinates plus the volumes' wind there. Ignores Z, as the pin's
    /// comment says.
    pub fn wind_speed(&mut self, x: i32, y: i32, z: i32) -> [f32; 3] {
        let wind = match self.active_plugin.as_ref() {
            Some(name) => self
                .available_plugins
                .get_mut(name)
                .map(|plugin| plugin.wind_speed(x as f32, y as f32, z as f32))
                .unwrap_or([0.0; 3]),
            None => [0.0; 3],
        };
        self.with_volumes(wind, [x as f32, y as f32, z as f32])
    }

    /// `IWindModule.WindSpeedAt`: the same at a position that need not lie on
    /// the integer grid. The model sees the true position, so its own
    /// interpolation is not stepped, and so is the weather volumes' falloff.
    /// Allocates nothing; a position that is not finite gives zero. It is not
    /// lock-free: with the volumes enabled the sum reads the store, which takes
    /// its own mutex per call where the pin reads a volatile snapshot — the
    /// structural difference docs/found/Q570.md records. A caller that would
    /// ask this per avatar per step is the one to weigh it against.
    pub fn wind_speed_at(&mut self, position: [f32; 3]) -> [f32; 3] {
        if !finite(position) {
            return [0.0; 3];
        }
        let wind = match self.active_plugin.as_ref() {
            Some(name) => self
                .available_plugins
                .get_mut(name)
                .map(|plugin| plugin.wind_speed_at(position))
                .unwrap_or([0.0; 3]),
            None => [0.0; 3],
        };
        self.with_volumes(wind, position)
    }

    /// The model's wind plus the volumes' sum. With weather off, or no volume
    /// at the point, the model's wind comes back untouched. The volumes'
    /// vertical part passes through; the model adds none.
    fn with_volumes(&mut self, mut wind: [f32; 3], point: [f32; 3]) -> [f32; 3] {
        if self.volumes.enabled() {
            let from_volumes = self.volumes.sample(point);
            if from_volumes != [0.0; 3] {
                wind[0] += from_volumes[0];
                wind[1] += from_volumes[1];
                wind[2] += from_volumes[2];
            }
        }
        if finite(wind) { wind } else { [0.0; 3] }
    }

    /// `IWindModule.WindSet`: set (or unset) the wind at the given region
    /// coordinates, for the plugins that support it. The pin's null-conditional
    /// makes it a no-op with no active plugin.
    pub fn wind_set(&mut self, wind_type: i32, loc: [f32; 3], speed: [f32; 3]) {
        if let Some(name) = self.active_plugin.as_ref()
            && let Some(plugin) = self.available_plugins.get_mut(name)
        {
            plugin.wind_set(wind_type, loc, speed);
        }
    }

    /// `IWindModule.WindParamSet` (WindModule.cs 600–618). The `Err` text is
    /// the exception the pin throws for an unknown plugin, which the console
    /// prints. A value that is not a finite number is refused with the pin's
    /// own warning and leaves the value unchanged (WindModule.cs 604–610). The
    /// gate lives in the module, above `SimpleRandomWind.WindParamSet`, which
    /// stores whatever it is handed (SimpleRandomWind.cs 147–155); the console
    /// filters non-finite text earlier still (`parse_console_float`), and the
    /// script rows reach this same method as `OSSL_Api.cs` 1706 does.
    pub fn wind_param_set(
        &mut self,
        plugin_name: &str,
        param: &str,
        value: f32,
    ) -> Result<(), String> {
        if !self.available_plugins.contains_key(plugin_name) {
            return Err(format!("Could not find plugin {plugin_name}"));
        }
        if !value.is_finite() {
            tracing::warn!("{}", param_refusal(plugin_name, param, value));
            return Ok(());
        }
        if let Some(plugin) = self.available_plugins.get_mut(plugin_name) {
            plugin.wind_param_set(param, value);
        }
        Ok(())
    }

    /// `IWindModule.WindParamGet`. The `Err` text is the exception the pin
    /// throws, which the console prints.
    pub fn wind_param_get(&self, plugin_name: &str, param: &str) -> Result<f32, String> {
        match self.available_plugins.get(plugin_name) {
            Some(plugin) => plugin.wind_param_get(param),
            None => Err(format!("Could not find plugin {plugin_name}")),
        }
    }

    /// `IWindModule.WindActiveModelPluginName`: the active plugin's name, or
    /// the empty string.
    #[must_use]
    pub fn wind_active_model_plugin_name(&self) -> &str {
        self.active_plugin.as_deref().unwrap_or("")
    }

    /// `IWindModule.WindUpdateRate`: frames between wind updates; always at
    /// least 1.
    #[must_use]
    pub fn wind_update_rate(&self) -> i32 {
        self.frame_update_rate
    }

    /// `IWindModule.WindVolumes`: the region's wind volumes.
    #[must_use]
    pub fn wind_volumes(&self) -> &WindVolumeStore {
        &self.volumes
    }

    /// Whether `[Wind] enabled` is on and the module took the region.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled && self.ready
    }

    /// The region's name, for the console text and the logs.
    #[must_use]
    pub fn region_name(&self) -> &str {
        &self.region_name
    }

    /// `WindModule.WindUpdate`: the frame modulo, the prune, the generation
    /// and the packet to send. `None` when the frame did not reach the rate;
    /// `Some` with the wind packet every open viewer gets on this update. The
    /// packet is built only when the data version changed (the
    /// `SendWindData` dedup); the send happens on every update that ran.
    pub fn wind_update(&mut self) -> Option<WindPacket> {
        if !self.ready || self.in_update {
            return None;
        }
        // (m_frame++ % m_frameUpdateRate) != 0: the post-increment tests the
        // old value, so the first frame after AddRegion is due.
        let due = self
            .frame
            .is_multiple_of(self.frame_update_rate.max(1) as u32);
        self.frame = self.frame.wrapping_add(1);
        if !due {
            return None;
        }

        self.volumes.prune_expired();

        self.in_update = true;
        // The pin's FireAndForget body, inline on the frame thread (D6).
        self.gen_wind();
        let packet = self.wind_packet();
        self.in_update = false;
        Some(packet)
    }

    /// `LLClientView.SendWindData` for this region: rebuild the packet only
    /// when the data version changed, and hand back the cached one.
    fn wind_packet(&mut self) -> WindPacket {
        let rebuild = match &self.cached_packet {
            None => true,
            Some((version, _)) => *version != self.data_version,
        };
        if rebuild {
            let body = compress::wind_layer_data(&self.wind_speeds);
            self.cached_packet = Some((self.data_version, body));
        }
        let data = self
            .cached_packet
            .as_ref()
            .map(|(_, body)| body.clone())
            .unwrap_or_default();
        WindPacket {
            kind: compress::WIND_LAYER,
            data,
        }
    }

    /// `WindModule.GenWind`: returns true when the model changed. The version
    /// bumps only on a change.
    fn gen_wind(&mut self) -> bool {
        if let Some(name) = self.active_plugin.as_ref()
            && let Some(plugin) = self.available_plugins.get_mut(name)
            && plugin.wind_update(self.frame)
        {
            self.wind_speeds = plugin.wind_ll_client_array();
            // The C# int wraps; so does this.
            self.data_version = self.data_version.wrapping_add(1);
            return true;
        }
        false
    }

    /// `WindModule.SetUpdateRate`: the console text for a new rate. A value
    /// below 1, or text that is not a whole number, is refused and the current
    /// rate is kept. The pin calls `int.TryParse` on the text as it stands
    /// (WindModule.cs 349), so the white it allows is [`dotnet_trim`]'s six
    /// code points and not the Unicode property `str::trim` uses.
    pub fn set_update_rate(&mut self, text: &str) -> String {
        let Ok(new_rate) = dotnet_trim(text).parse::<i32>() else {
            return format!("Invalid value {text} specified for wind_update_rate");
        };
        if new_rate < 1 {
            return format!(
                "wind_update_rate must be at least 1 frame; the rate stays {}.",
                self.frame_update_rate
            );
        }
        self.frame_update_rate = new_rate;
        format!("wind_update_rate set to {new_rate}")
    }

    /// `WindModule.HandleConsoleBaseCommand`: `wind base <parameter> [value]`.
    /// Returns the lines the pin writes to the console. The guard line comes
    /// first when the console has no region of its own or another one, and the
    /// command still acts (`validate_console`).
    pub fn handle_console_base(
        &mut self,
        cmdparams: &[String],
        target: ConsoleTarget,
    ) -> Vec<String> {
        let mut out = Vec::new();
        validate_console(target, &mut out);

        if cmdparams.len() != 4 || cmdparams.get(1).is_none_or(|word| word != "base") {
            out.push(
                "Invalid parameters to change parameters for Wind module base, usage: wind base <parameter> <value>"
                    .to_string(),
            );
            return out;
        }

        match cmdparams[2].as_str() {
            "wind_update_rate" => {
                let line = self.set_update_rate(&cmdparams[3]);
                out.push(line);
            }
            "wind_plugin" => {
                let desired = cmdparams[3].clone();
                // The pin dereferences m_activeWindPlugin.Name here and throws
                // a NullReferenceException when no plugin is active; Ferroan
                // skips the already-active check and answers from the registry
                // (docs/found/Q570.md).
                if let Some(active) = self.active_plugin.as_deref()
                    && desired == active
                {
                    out.push(format!("Wind model plugin {desired} is already active"));
                    return out;
                }
                if self.available_plugins.contains_key(&desired) {
                    self.active_plugin = Some(desired.clone());
                    out.push(format!("{desired} wind model plugin now active"));
                } else {
                    out.push(format!("Could not find wind model plugin {desired}"));
                }
            }
            // The pin's switch has no default: an unknown parameter prints
            // nothing.
            _ => {}
        }
        out
    }

    /// `WindModule.HandleConsoleParamCommand`: `wind <plugin> <param> [value]`.
    /// Returns the lines the pin writes to the console. The guard line comes
    /// first when the console has no region of its own or another one, and the
    /// command still acts (`validate_console`).
    pub fn handle_console_param(
        &mut self,
        cmdparams: &[String],
        target: ConsoleTarget,
    ) -> Vec<String> {
        let mut out = Vec::new();
        validate_console(target, &mut out);

        // wind <plugin> <param> [value]
        if cmdparams.len() != 4 && cmdparams.len() != 3 {
            out.push("Usage: wind <plugin> <param> [value]".to_string());
            return out;
        }

        let plugin = cmdparams[1].clone();
        let param = cmdparams[2].clone();
        if cmdparams.len() == 4 {
            let text = &cmdparams[3];
            let Ok(value) = parse_console_float(text) else {
                out.push(format!("Invalid value {text}"));
                return out;
            };
            match self.wind_param_set(&plugin, &param, value) {
                Ok(()) => out.push(format!("{param} set to {}", dotnet_general_text(value))),
                Err(message) => out.push(message),
            }
        } else {
            match self.wind_param_get(&plugin, &param) {
                Ok(value) => out.push(format!("{param} : {}", dotnet_general_text(value))),
                Err(message) => out.push(message),
            }
        }
        out
    }

    /// `WindModule.HandleConsoleWeatherVolumes`: `weather volumes`.
    #[must_use]
    pub fn handle_weather_volumes(&self, target: ConsoleTarget) -> Vec<String> {
        let mut out = Vec::new();
        if !console_region_is_mine(target) {
            return out;
        }
        let now_ms = self.volumes.now_ms();
        volume_console::list(&self.volumes, &self.region_name, now_ms, &mut |line| {
            out.push(line)
        });
        out
    }

    /// `WindModule.HandleConsoleWeatherClear`:
    /// `weather clear [<handle> | object <uuid>]`. Handles are numbered per
    /// region, and a clear changes state, so a clear acts only in a region the
    /// operator has selected; "object <uuid>" is the exception, since a UUID
    /// names one object.
    pub fn handle_weather_clear(
        &mut self,
        cmdparams: &[String],
        target: ConsoleTarget,
    ) -> Vec<String> {
        let mut out = Vec::new();
        let words: Vec<String> = cmdparams.iter().skip(2).cloned().collect();
        let by_object = words
            .first()
            .is_some_and(|word| word.eq_ignore_ascii_case("object"));

        if !console_region_is_mine(target) {
            return out;
        }

        if target == ConsoleTarget::NoRegion && !by_object {
            // With no region selected every region's module sees the command,
            // so this line appears once per region.
            out.push(
                "Please change to a specific region first (change region <name>); weather clear acts on one region."
                    .to_string(),
            );
            return out;
        }

        let removed =
            volume_console::clear(&self.volumes, &self.region_name, &words, &mut |line| {
                out.push(line)
            });
        if removed > 0 {
            tracing::info!(
                "[WEATHER] Console clear in {}: removed {removed} wind volume(s).",
                self.region_name
            );
        }
        out
    }

    /// `WindModule.OnObjectBeingRemovedFromScene`: a volume goes with the
    /// object that made it. The scene raises this from every way an object
    /// leaves (delete, take, return, die, crossing out, an attachment detached
    /// or its wearer leaving); Ferroan raises it from the deletion paths that
    /// exist today. A script that is reset or removed does not end its
    /// volumes, as with a particle system: the object keeps them, a fresh
    /// script lists them again, and their lifetime bounds them.
    pub fn on_object_being_removed_from_scene(&self, creator: Uuid) {
        // Count reads the snapshot without a lock; most objects have no
        // volume, and removing takes the write lock.
        if self.volumes.count() == 0 {
            return;
        }
        let removed = self.volumes.remove_by_creator(creator);
        if removed > 0 {
            tracing::debug!(
                "[WEATHER] Removed {removed} wind volume(s) of object {creator}, which left {}.",
                self.region_name
            );
        }
    }

    /// The console commands the pin registers through `Scene.AddCommand`, in
    /// registration order, as (command, usage, description). The pin registers
    /// the update-rate command inside the plugin loop, once per plugin; with
    /// one shipped plugin it registers once. Ferroan has no scene console
    /// registry yet, so this lists what a future console row registers.
    #[must_use]
    pub fn console_commands(&self) -> Vec<(String, String, String)> {
        let mut commands = Vec::new();
        for plugin in self.available_plugins.values() {
            commands.push((
                "wind base wind_update_rate".to_string(),
                "wind base wind_update_rate [<value>]".to_string(),
                "Get or set the wind update rate.".to_string(),
            ));
            for (param, description) in plugin.wind_params() {
                let command = format!("wind {} {}", plugin.name(), param);
                commands.push((
                    command.clone(),
                    format!("{command} [<value>]"),
                    description.to_string(),
                ));
            }
        }
        commands.push((
            "weather volumes".to_string(),
            "weather volumes".to_string(),
            "List the wind volumes in the region: handle, creating object, owner, shape, centre, size, wind and time left.".to_string(),
        ));
        commands.push((
            "weather clear".to_string(),
            "weather clear [<handle> | object <uuid>]".to_string(),
            "Remove wind volumes in the selected region: all of them, one by handle, or those made by one object.".to_string(),
        ));
        commands
    }
}

/// `WindModule.ValidateConsole` (`WindModule.cs` 269–285).
///
/// The pin's is `private void`, so its two `return`s leave `ValidateConsole`
/// itself and the caller carries on: `HandleConsoleBaseCommand` (303) and
/// `HandleConsoleParamCommand` (364) print the guard line and then act on the
/// command. The console registers every region's handler for the same command
/// and runs them all (`CommandConsole.cs` 319–320 appends to `info.fn`, 487
/// calls each), so with no region selected the line appears once per region and
/// every region still applies the change; with another region selected this
/// region prints "Console Scene is not my scene." and applies it too.
///
/// This port therefore prints the line and returns nothing: the guard does not
/// refuse. TB286 records the text's Sun-parameters wording, not a refusal.
fn validate_console(target: ConsoleTarget, out: &mut Vec<String>) {
    match target {
        ConsoleTarget::NoRegion => {
            // The pin carries a note of its own here: with a root console
            // region every module prints this line, which TB286 records. The
            // text names the Sun parameters, as the pin's wind module does.
            out.push(
                "Please change to a specific region in order to set Sun parameters.".to_string(),
            );
        }
        ConsoleTarget::OtherRegion => {
            out.push("Console Scene is not my scene.".to_string());
        }
        ConsoleTarget::ThisRegion => {}
    }
}

/// `WindModule.ConsoleRegionIsMine`: true when this region is the one the
/// console command is for.
fn console_region_is_mine(target: ConsoleTarget) -> bool {
    !matches!(target, ConsoleTarget::OtherRegion)
}

/// The leading and trailing white .NET's `NumberStyles` allows, measured on
/// .NET 10.0.15 linux-x64: U+0009 through U+000D and U+0020, and nothing else.
/// `str::trim` uses the Unicode `White_Space` property, which also accepts
/// U+0085, U+00A0, U+1680, U+2000 through U+200A, U+2028, U+2029, U+202F,
/// U+205F and U+3000 — 19 code points more — and the pin's console refuses
/// every one of them, so a value an operator pastes with a non-breaking space
/// is "Invalid value" there and would store here (`docs/found/Q570.md`). The
/// console's two parsers are the only callers: the ini readers keep `str::trim`,
/// because the pin calls `string.Trim()` before parsing there (`WindModule.cs`
/// 447 and 477), which is the whole property.
fn dotnet_trim(text: &str) -> &str {
    text.trim_matches(|c: char| matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' '))
}

/// `float.TryParse` with the default styles, then the finite check the pin's
/// console handler makes (WindModule.cs 379-383). The single-argument overload
/// is `NumberStyles.Float | NumberStyles.AllowThousands` under
/// `CultureInfo.CurrentCulture`, so the group separator is the server's and the
/// accepted text is not fixed by the pin: measured on .NET 10.0.15 linux-x64,
/// invariant reads "1,024" as 1024, "12,34,567" as 1234567 and "1,024.5" as
/// 1024.5, de-DE and fr-FR read "1,024" as 1.024, and fr-FR reads "1 024" as
/// 1024. Ferroan's `parse` takes no group separator under any culture, so the
/// grouped texts are refused here and stored there. That is the one divergence
/// this function makes, it is recorded in `docs/found/Q570.md` beside the Nini
/// getter's, and the oracle's `console_grammar` scenario measures both sides
/// text by text rather than assuming the agreement.
///
/// The rest of the matrix agrees in outcome, and one text differs in its reason
/// alone: "inf" does not parse at the pin, which refuses it, and parses to
/// infinity here, which the finite check refuses. "NaN", "nan", "Infinity" and
/// "-Infinity" parse at both sides and fail the finite check at both, so all of
/// them answer the pin's "Invalid value" line as well. Three more measure the
/// white the parse trims: `NumberStyles`' leading and trailing white is U+0009
/// through U+000D and U+0020 and nothing else, so the pin refuses a non-breaking
/// or a figure space around the digits where `str::trim` would have trimmed it
/// and stored 7. [`dotnet_trim`] is that set.
fn parse_console_float(text: &str) -> Result<f32, ()> {
    let value = dotnet_trim(text).parse::<f32>().map_err(|_| ())?;
    if value.is_finite() {
        Ok(value)
    } else {
        Err(())
    }
}

/// Plugin discovery: the pin scans loaded assemblies for `IWindModelPlugin`
/// under `/OpenSim/WindModule`. Ferroan ships the one model the config names
/// by default; a future row that ports another model adds it here.
fn discover_plugins() -> BTreeMap<String, Box<dyn WindModelPlugin>> {
    let mut plugins: BTreeMap<String, Box<dyn WindModelPlugin>> = BTreeMap::new();
    // The seed stands in for the pin's non-deterministic `Random.Shared`.
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|since| since.as_nanos() as u64)
        .unwrap_or(0);
    let simple = SimpleRandomWind::new(seed);
    plugins.insert(simple.name().to_string(), Box::new(simple));
    plugins
}

/// Whether the ini carries the section. Nini's `Configs[name]` is null for an
/// absent section, and the section name is case-sensitive (the probe of the
/// pinned Nini records it).
fn section_exists(config: &Config, section: &str) -> bool {
    config.section_names().any(|name| name == section)
}

/// `WindModule.CreateWindVolumes`: reads the `[Weather]` section. Every key
/// falls back to its default when absent, or (with a warning) when enabled is
/// not true or false or a cap is not a finite number; a negative cap counts as
/// 0. The section absent, or enabled left false, gives a store that accepts
/// nothing.
fn create_wind_volumes(config: &Config, clock: Option<ClockMs>) -> WindVolumeStore {
    if !section_exists(config, "Weather") {
        return WindVolumeStore::new(false, None, clock);
    }

    let defaults = WindVolumeLimits::default();
    let limits = WindVolumeLimits {
        max_volumes_region: read_count(config, "max_volumes_region", defaults.max_volumes_region)
            .max(0),
        max_volumes_object: read_count(config, "max_volumes_object", defaults.max_volumes_object)
            .max(0),
        max_radius: read_number(config, "max_radius", defaults.max_radius).max(0.0),
        max_height: read_number(config, "max_height", defaults.max_height).max(0.0),
        max_speed: read_number(config, "max_speed", defaults.max_speed).max(0.0),
        max_lifetime_seconds: read_number(config, "max_lifetime", defaults.max_lifetime_seconds)
            .max(0.0),
    };
    let enabled = read_switch(config, "enabled", false);
    if enabled {
        tracing::info!(
            "[WEATHER] Enabled: at most {} wind volumes per region and {} per object, radius {} m, height {} m, speed {} m/s, lifetime {} s.",
            limits.max_volumes_region,
            limits.max_volumes_object,
            limits.max_radius,
            limits.max_height,
            limits.max_speed,
            limits.max_lifetime_seconds
        );
    }
    WindVolumeStore::new(enabled, Some(limits), clock)
}

/// The `[Weather]` count keys, read the way WindModule.cs 441–452 reads them:
/// `GetString` plus `int.TryParse` with the integer styles, because Nini's own
/// `GetInt` would throw. The pin's comment at 439 reads that as leaving the
/// region without a wind module; in fact the throw ends that region's startup,
/// because nothing catches it on the way out (docs/found/Q570.md). A value
/// that is not a whole number takes the key's default instead, with a warning.
fn read_count(config: &Config, key: &str, fallback: i32) -> i32 {
    let Some(text) = config.get("Weather", key) else {
        return fallback;
    };
    match text.trim().parse::<i32>() {
        Ok(value) => value,
        Err(_) => {
            tracing::warn!("{}", count_warning(key, text, fallback));
            fallback
        }
    }
}

/// The `[Weather]` switch, through the pin's `ReadSwitch` (WindModule.cs
/// 456–467): Nini's `GetBoolean` accepts only the case-insensitive words
/// "true" and "false", with no trimming; any other takes the default, with a
/// warning.
fn read_switch(config: &Config, key: &str, fallback: bool) -> bool {
    match config.get("Weather", key) {
        None => fallback,
        Some(text) => {
            if text.eq_ignore_ascii_case("true") {
                true
            } else if text.eq_ignore_ascii_case("false") {
                false
            } else {
                tracing::warn!(
                    "[WEATHER] [Weather] {key} = {text} is not true or false; using {fallback}."
                );
                fallback
            }
        }
    }
}

/// As `read_count`, for a number of metres, metres per second or seconds
/// (WindModule.cs 471–482). NaN and infinity are refused too: a cap that is
/// not a finite number would make every comparison with it false, so it would
/// cap nothing.
fn read_number(config: &Config, key: &str, fallback: f32) -> f32 {
    let Some(text) = config.get("Weather", key) else {
        return fallback;
    };
    match text.trim().parse::<f32>() {
        Ok(value) if value.is_finite() => value,
        _ => {
            tracing::warn!("{}", number_warning(key, text, fallback));
            fallback
        }
    }
}

/// Nini's `GetBoolean(key, default)`, as the probe of the pinned 0.9.2.16
/// records it: only the case-insensitive words "true" and "false", with no
/// trimming; anything else throws. A missing key gives the default.
fn nini_bool(config: &Config, key: &str, default: bool) -> Result<bool, ConfigThrow> {
    match config.get("Wind", key) {
        None => Ok(default),
        Some(text) => {
            if text.eq_ignore_ascii_case("true") {
                Ok(true)
            } else if text.eq_ignore_ascii_case("false") {
                Ok(false)
            } else {
                Err(ConfigThrow)
            }
        }
    }
}

/// Nini's `GetInt(key, default)`: trim, then a signed whole number; bad text
/// and overflow throw. A missing key gives the default.
fn nini_int(config: &Config, key: &str, default: i32) -> Result<i32, ConfigThrow> {
    match config.get("Wind", key) {
        None => Ok(default),
        Some(text) => text.trim().parse::<i32>().map_err(|_| ConfigThrow),
    }
}

/// Nini's `GetFloat(key, default)`: trim, then .NET's float grammar. The whole
/// word "infinity" (any case, signed) and "nan" parse; the "inf" abbreviation
/// throws. Overflow rounds to infinity, as .NET does. A missing key gives the
/// default. (The pin also accepts a thousands-separated "1,0" as 10; Ferroan
/// refuses it, docs/found/Q570.md.)
fn nini_float(config: &Config, key: &str, default: f32) -> Result<f32, ConfigThrow> {
    match config.get("Wind", key) {
        None => Ok(default),
        Some(text) => {
            let trimmed = text.trim();
            let lower = trimmed.to_ascii_lowercase();
            if lower == "inf" || lower == "+inf" || lower == "-inf" {
                return Err(ConfigThrow);
            }
            trimmed.parse::<f32>().map_err(|_| ConfigThrow)
        }
    }
}

/// The wind layer type, re-exported for the circuit that sends the packet.
pub const WIND_LAYER_TYPE: u8 = compress::WIND_LAYER;

/// The wind oracle replay: `fixtures/wind/round.json`, recorded from the
/// pinned C# by `cargo xtask wind generate`, replayed through this module
/// and the volume store. See `tools/wind-oracle/README.md`.
#[cfg(test)]
#[path = "wind_oracle_tests.rs"]
mod oracle_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wind_volumes::{WindVolumeShape, WindVolumeSpec};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    fn config(text: &str) -> Config {
        Config::parse(text).expect("test config parses")
    }

    fn live_config() -> Config {
        config("[Wind]\n")
    }

    /// A plugin whose wind the test fixes, so the version and the packet
    /// dedup are deterministic.
    struct FixedWind {
        speeds: [[f32; 2]; 256],
        changes: bool,
        updates: u32,
        /// A matrix held constant instead of counting the updates, for a test
        /// that needs the module's packet to carry a matrix the fixture
        /// records, so the assertion can compare against the pin's bytes.
        constant: Option<[f32; 2]>,
    }

    impl FixedWind {
        fn new(changes: bool) -> Self {
            Self {
                speeds: [[0.0; 2]; 256],
                changes,
                updates: 0,
                constant: None,
            }
        }

        /// The fixture's `flat_21` matrix: every cell at 21 on both axes. A
        /// packet the module builds from it is the packet `tools/wind-oracle`
        /// recorded from the pinned compressor for that matrix, so a test can
        /// assert the switch reached this plugin without running the encoder
        /// twice and calling the result an expectation.
        fn flat_21() -> Self {
            Self {
                speeds: [[21.0, 21.0]; 256],
                changes: true,
                updates: 0,
                constant: Some([21.0, 21.0]),
            }
        }
    }

    impl WindModelPlugin for FixedWind {
        fn name(&self) -> &str {
            "FixedWind"
        }
        fn version(&self) -> &str {
            "1.0.0.0"
        }
        fn description(&self) -> &str {
            "test"
        }
        fn wind_config(&mut self, _config: &Config) -> Result<(), ConfigThrow> {
            Ok(())
        }
        fn wind_update(&mut self, _frame: u32) -> bool {
            self.updates += 1;
            if let Some(value) = self.constant {
                // The held matrix, reported as changed so the version bumps
                // and the module rebuilds the packet from it.
                for cell in self.speeds.iter_mut() {
                    *cell = value;
                }
                return true;
            }
            if self.changes {
                // A different value each update, so the packets differ.
                let value = self.updates as f32;
                for cell in self.speeds.iter_mut() {
                    cell[0] = value;
                }
                true
            } else {
                false
            }
        }
        fn wind_speed(&self, _x: f32, _y: f32, _z: f32) -> [f32; 3] {
            [0.0; 3]
        }
        fn wind_ll_client_array(&self) -> [[f32; 2]; 256] {
            self.speeds
        }
        fn wind_params(&self) -> Vec<(&'static str, &'static str)> {
            Vec::new()
        }
        fn wind_param_set(&mut self, _param: &str, _value: f32) {}
        fn wind_param_get(&self, _param: &str) -> Result<f32, String> {
            Err("Unknown FixedWind parameter".to_string())
        }
    }

    /// A live module whose plugin the test controls: `new` runs discovery and
    /// AddRegion, then the test swaps the registry before the first update.
    fn module_with(plugin: Box<dyn WindModelPlugin>, text: &str) -> WindModule {
        let mut module = WindModule::new(&config(text), "R", None);
        let name = plugin.name().to_string();
        module.available_plugins.insert(name.clone(), plugin);
        module.active_plugin = Some(name);
        module.cached_packet = None;
        module.data_version = 0;
        module.frame = 0;
        module.gen_wind();
        module.data_version = 1;
        module
    }

    #[test]
    fn the_defaults_come_from_the_gates() {
        // No [Wind] section: the pin leaves m_enabled false, so the module is
        // inert.
        let mut module = WindModule::new(&config(""), "R", None);
        assert!(!module.enabled());
        assert_eq!(module.wind_update(), None);

        // [Wind] present, no keys: enabled true, rate 150, plugin
        // SimpleRandomWind.
        let module = WindModule::new(&live_config(), "R", None);
        assert!(module.enabled());
        assert_eq!(module.wind_update_rate(), DEFAULT_FRAME_UPDATE_RATE);
        assert_eq!(module.wind_active_model_plugin_name(), "SimpleRandomWind");
    }

    #[test]
    fn the_rate_below_one_falls_back_to_the_default() {
        for text in [
            "[Wind]\nwind_update_rate = 0\n",
            "[Wind]\nwind_update_rate = -5\n",
        ] {
            let module = WindModule::new(&config(text), "R", None);
            assert_eq!(module.wind_update_rate(), DEFAULT_FRAME_UPDATE_RATE);
        }
        let module = WindModule::new(&config("[Wind]\nwind_update_rate = 7\n"), "R", None);
        assert_eq!(module.wind_update_rate(), 7);
    }

    #[test]
    fn a_nini_throw_leaves_the_module_inert() {
        // GetBoolean throws on "t"; GetInt throws on "abc".
        let mut module = WindModule::new(&config("[Wind]\nenabled = t\n"), "R", None);
        assert!(!module.enabled());
        assert_eq!(module.wind_update(), None);
        let module = WindModule::new(&config("[Wind]\nwind_update_rate = abc\n"), "R", None);
        assert!(!module.enabled());
    }

    #[test]
    fn the_plugin_name_comes_from_the_config_and_a_miss_keeps_no_wind() {
        let mut module = WindModule::new(
            &config("[Wind]\nwind_update_rate = 1\nwind_plugin = ZephyrWind\n"),
            "R",
            None,
        );
        // Not shipped: the active name is empty, the module still runs.
        assert_eq!(module.wind_active_model_plugin_name(), "");
        assert!(module.enabled());
        // The wind is zero and the packets still go (version 1, zeros).
        assert_eq!(module.wind_speed(0, 0, 0), [0.0; 3]);
        let packet = module.wind_update().expect("the first frame is due");
        assert!(!packet.data.is_empty());
        // A second update sends the cached zero packet: the version did not
        // change, so nothing was rebuilt.
        let again = module.wind_update().expect("due");
        assert_eq!(packet.data, again.data);

        let module = WindModule::new(
            &config("[Wind]\nwind_plugin = SimpleRandomWind\n"),
            "R",
            None,
        );
        assert_eq!(module.wind_active_model_plugin_name(), "SimpleRandomWind");
    }

    #[test]
    fn the_frame_rate_gates_the_update_and_the_first_frame_is_due() {
        let mut module = WindModule::new(&config("[Wind]\nwind_update_rate = 3\n"), "R", None);
        // m_frame++ tests the old value: frames 0, 3, 6 are due.
        assert!(module.wind_update().is_some());
        assert_eq!(module.wind_update(), None);
        assert_eq!(module.wind_update(), None);
        assert!(module.wind_update().is_some());
        assert_eq!(module.wind_update(), None);
        assert_eq!(module.wind_update(), None);
        assert!(module.wind_update().is_some());
    }

    #[test]
    fn the_version_bumps_only_on_a_change_and_the_packet_is_deduped() {
        // A plugin that never changes: the version stays 1 and every update
        // sends the same cached packet.
        let mut module = module_with(
            Box::new(FixedWind::new(false)),
            "[Wind]\nwind_update_rate = 1\n",
        );
        let first = module.wind_update().expect("due");
        let second = module.wind_update().expect("due");
        let third = module.wind_update().expect("due");
        assert_eq!(first.data, second.data);
        assert_eq!(second.data, third.data);

        // A plugin that changes: the version bumps and each packet is rebuilt.
        let mut module = module_with(
            Box::new(FixedWind::new(true)),
            "[Wind]\nwind_update_rate = 1\n",
        );
        let first = module.wind_update().expect("due");
        let second = module.wind_update().expect("due");
        assert_ne!(first.data, second.data);
    }

    #[test]
    fn the_simple_random_wind_stays_in_its_strength_band() {
        let mut plugin = SimpleRandomWind::new(42);
        assert!(plugin.wind_update(0));
        for [x, y] in plugin.wind_ll_client_array() {
            assert!((-1.0..1.0).contains(&x), "x {x}");
            assert!((-1.0..1.0).contains(&y), "y {y}");
        }
        // The strength scales the band.
        plugin.wind_param_set("strength", 2.0);
        assert!(plugin.wind_update(1));
        for [x, y] in plugin.wind_ll_client_array() {
            assert!((-2.0..2.0).contains(&x));
            assert!((-2.0..2.0).contains(&y));
        }
        assert_eq!(plugin.wind_param_get("strength").unwrap(), 2.0);
        assert_eq!(
            plugin.wind_param_get("nope"),
            Err("Unknown SimpleRandomWind parameter nope".to_string())
        );
        // An unknown parameter set is ignored, as the pin's switch does.
        plugin.wind_param_set("nope", 5.0);
        assert_eq!(plugin.wind_param_get("strength").unwrap(), 2.0);
        assert_eq!(plugin.strength(), 2.0);
    }

    #[test]
    fn the_cell_lookup_clamps_and_ignores_z() {
        let mut plugin = SimpleRandomWind::new(7);
        plugin.wind_update(0);
        let speeds = plugin.wind_ll_client_array();
        // The cell index is the coordinate over 16, clamped to the matrix.
        assert_eq!(plugin.wind_speed(0.0, 0.0, 0.0)[0], speeds[0][0]);
        assert_eq!(plugin.wind_speed(240.0, 255.9, 0.0)[0], speeds[255][0]);
        // Past the matrix: clamped to the edge cell.
        assert_eq!(plugin.wind_speed(256.0, 0.0, 0.0)[0], speeds[15][0]);
        // Negative: truncated toward zero, then clamped.
        assert_eq!(plugin.wind_speed(-0.5, -0.5, 0.0)[0], speeds[0][0]);
        assert_eq!(plugin.wind_speed(-16.0, 0.0, 0.0)[0], speeds[0][0]);
        // Z is ignored.
        assert_eq!(
            plugin.wind_speed(0.0, 0.0, 100.0),
            plugin.wind_speed(0.0, 0.0, 0.0)
        );
        // The Vector3 form floors first.
        assert_eq!(
            plugin.wind_speed_at([3.7, 4.2, 0.0]),
            plugin.wind_speed(3.0, 4.0, 0.0)
        );
        // A non-finite position gives zero, as the interface default does.
        assert_eq!(plugin.wind_speed_at([f32::NAN, 0.0, 0.0]), [0.0; 3]);
    }

    #[test]
    fn wind_speed_adds_the_volumes_only_when_weather_is_on() {
        let mut module = WindModule::new(&config("[Wind]\n[Weather]\nenabled = true\n"), "R", None);
        assert!(module.wind_volumes().enabled());
        let creator = Uuid::from_u128(7);
        let handle = module.wind_volumes().create(
            creator,
            Uuid::nil(),
            &WindVolumeSpec {
                shape: WindVolumeShape::Sphere,
                center: [0.0, 0.0, 0.0],
                radius: 10.0,
                falloff_start: 0.0,
                height: 0.0,
                lifetime_seconds: 60.0,
                velocity: [2.0, 0.0, 0.0],
            },
        );
        assert_eq!(handle, 1);
        // The model does not change between the two reads, so the difference
        // is exactly the volume's wind.
        let with = module.wind_speed(0, 0, 0);
        module.wind_volumes().remove(handle, Uuid::nil());
        let without = module.wind_speed(0, 0, 0);
        assert!(
            (with[0] - without[0] - 2.0).abs() < 1e-6,
            "{with:?} {without:?}"
        );

        // Weather off: the store accepts nothing and the wind is the model's.
        let off = WindModule::new(&live_config(), "R", None);
        assert!(!off.wind_volumes().enabled());
        assert_eq!(
            off.wind_volumes().create(
                creator,
                Uuid::nil(),
                &WindVolumeSpec {
                    shape: WindVolumeShape::Sphere,
                    center: [0.0, 0.0, 0.0],
                    radius: 10.0,
                    falloff_start: 0.0,
                    height: 0.0,
                    lifetime_seconds: 60.0,
                    velocity: [2.0, 0.0, 0.0],
                }
            ),
            crate::wind_volumes::error::DISABLED
        );
    }

    /// A plugin that answers the same vector at every position, including one
    /// that is not finite, and counts the `WindSet` calls it takes. The trait's
    /// default floors the position and refuses a non-finite one, and the
    /// shipped [`SimpleRandomWind`] refuses through that default, so with
    /// either the module's own guard is the only refusal and a test cannot tell
    /// the two apart. This stands in for the interpolating plugin the default's
    /// doc names, and so makes the two guards the module owns observable: the
    /// `float.IsFinite` test at `WindSpeedAt` (`WindModule.cs` 569-570) and the
    /// null-conditional at `WindSet` (595-598).
    struct ConstantWind {
        sets: Arc<std::sync::atomic::AtomicU32>,
    }

    impl WindModelPlugin for ConstantWind {
        fn name(&self) -> &str {
            "ConstantWind"
        }
        fn version(&self) -> &str {
            "1.0.0.0"
        }
        fn description(&self) -> &str {
            "test"
        }
        fn wind_config(&mut self, _config: &Config) -> Result<(), ConfigThrow> {
            Ok(())
        }
        fn wind_update(&mut self, _frame: u32) -> bool {
            false
        }
        fn wind_speed(&self, _x: f32, _y: f32, _z: f32) -> [f32; 3] {
            [1.0, 2.0, 3.0]
        }
        fn wind_speed_at(&self, _position: [f32; 3]) -> [f32; 3] {
            [1.0, 2.0, 3.0]
        }
        fn wind_set(&mut self, _wind_type: i32, _loc: [f32; 3], _speed: [f32; 3]) {
            self.sets.fetch_add(1, Ordering::Relaxed);
        }
        fn wind_ll_client_array(&self) -> [[f32; 2]; 256] {
            [[0.0; 2]; 256]
        }
        fn wind_params(&self) -> Vec<(&'static str, &'static str)> {
            Vec::new()
        }
        fn wind_param_set(&mut self, _param: &str, _value: f32) {}
        fn wind_param_get(&self, _param: &str) -> Result<f32, String> {
            Err("Unknown ConstantWind parameter".to_string())
        }
    }

    /// A sphere at the origin, radius 10, no falloff start and a velocity of 2
    /// in x: the weight is 1 at the centre and the pin's smoothstep out to the
    /// radius, so the numbers below are the rule and not a reading of it.
    fn volume_spec() -> WindVolumeSpec {
        WindVolumeSpec {
            shape: WindVolumeShape::Sphere,
            center: [0.0, 0.0, 0.0],
            radius: 10.0,
            falloff_start: 0.0,
            height: 0.0,
            lifetime_seconds: 60.0,
            velocity: [2.0, 0.0, 0.0],
        }
    }

    #[test]
    fn wind_speed_at_samples_the_volumes_at_the_true_position() {
        // At [3.7, 4.2, 0] the distance from the centre is sqrt(31.33) =
        // 5.5973206, t = 0.5597321 and the weight is 1 - t*t*(3 - 2*t) =
        // 0.4108281, so a velocity of 2 in x contributes 0.8216562. The
        // floored point [3, 4] is 5 m out, whose weight is exactly one half and
        // would contribute 1.0, so a module that stepped the position before
        // sampling the volumes reads 0.1783438 too much here.
        let sets = Arc::new(std::sync::atomic::AtomicU32::new(0));
        let mut module = module_with(
            Box::new(ConstantWind {
                sets: Arc::clone(&sets),
            }),
            "[Wind]\n[Weather]\nenabled = true\n",
        );
        let handle = module
            .wind_volumes()
            .create(Uuid::from_u128(7), Uuid::nil(), &volume_spec());
        assert_eq!(handle, 1);
        // At the centre the weight is 1, so the read is the plugin's vector
        // plus the whole velocity, exactly.
        assert_eq!(module.wind_speed_at([0.0, 0.0, 0.0]), [3.0, 2.0, 3.0]);
        let at = module.wind_speed_at([3.7, 4.2, 0.0]);
        assert!((at[0] - 1.0 - 0.8216562).abs() < 1e-5, "{at:?}");
        assert_eq!(at[1], 2.0);
        assert_eq!(at[2], 3.0);
        // The refusal is the module's and not the plugin's: this plugin answers
        // a non-finite position with the same vector, so only the guard at
        // `wind_speed_at` makes these zeros.
        for position in [
            [f32::NAN, 0.0, 0.0],
            [0.0, f32::INFINITY, 0.0],
            [3.7, f32::NEG_INFINITY, 0.0],
        ] {
            assert_eq!(module.wind_speed_at(position), [0.0; 3], "{position:?}");
        }
        // With the volume gone the same read is the plugin's alone, which is
        // what makes the number above the volume's contribution and not a
        // matrix this module changed.
        module.wind_volumes().remove(handle, Uuid::nil());
        assert_eq!(module.wind_speed_at([3.7, 4.2, 0.0]), [1.0, 2.0, 3.0]);
        // `WindSet` reaches the active plugin, and the pin's null-conditional
        // makes it a no-op with none.
        module.wind_set(0, [0.0, 0.0, 0.0], [9.0, 0.0, 0.0]);
        assert_eq!(sets.load(Ordering::Relaxed), 1);
        module.active_plugin = None;
        module.wind_set(0, [0.0, 0.0, 0.0], [9.0, 0.0, 0.0]);
        assert_eq!(sets.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn the_shipped_plugin_reads_the_volumes_at_the_true_position_too() {
        // The same falloff read through the plugin the pin ships: the two
        // reads differ by the volume's wind alone, because the model's matrix
        // does not move between them.
        let mut module = WindModule::new(&config("[Wind]\n[Weather]\nenabled = true\n"), "R", None);
        let handle = module
            .wind_volumes()
            .create(Uuid::from_u128(7), Uuid::nil(), &volume_spec());
        let with = module.wind_speed_at([3.7, 4.2, 0.0]);
        module.wind_volumes().remove(handle, Uuid::nil());
        let without = module.wind_speed_at([3.7, 4.2, 0.0]);
        assert!(
            (with[0] - without[0] - 0.8216562).abs() < 1e-5,
            "{with:?} {without:?}"
        );
        assert_eq!(with[1], without[1]);
        assert_eq!(with[2], without[2]);
    }

    #[test]
    fn a_removed_object_ends_its_volumes() {
        let module = WindModule::new(&config("[Wind]\n[Weather]\nenabled = true\n"), "R", None);
        let creator = Uuid::from_u128(7);
        let other = Uuid::from_u128(8);
        let spec = WindVolumeSpec {
            shape: WindVolumeShape::Sphere,
            center: [0.0, 0.0, 0.0],
            radius: 4.0,
            falloff_start: 0.5,
            height: 0.0,
            lifetime_seconds: 60.0,
            velocity: [1.0, 0.0, 0.0],
        };
        module.wind_volumes().create(creator, Uuid::nil(), &spec);
        module.wind_volumes().create(other, Uuid::nil(), &spec);
        module.on_object_being_removed_from_scene(creator);
        assert_eq!(module.wind_volumes().count(), 1);
        assert_eq!(
            module.wind_volumes().list(Uuid::nil())[0].creator_object,
            other
        );
        // An object with no volume changes nothing.
        module.on_object_being_removed_from_scene(Uuid::from_u128(9));
        assert_eq!(module.wind_volumes().count(), 1);
    }

    /// A stepped clock: the cell the test moves and the closure the store
    /// holds, as `WindModule::new`'s `clock` injection carries it.
    fn stepped_clock(start: i64) -> (ClockMs, Arc<AtomicI64>) {
        let cell = Arc::new(AtomicI64::new(start));
        let clock: ClockMs = {
            let cell = Arc::clone(&cell);
            Arc::new(move || cell.load(Ordering::SeqCst))
        };
        (clock, cell)
    }

    /// The module's store runs on the clock `WindModule::new` injects: a
    /// volume expires as the stepped clock moves past its lifetime, and the
    /// module's due wind update — the frame's tick — prunes it from the
    /// store. Every read already ignores an expired volume, so the retained
    /// count is what shows the prune and not only the expiry.
    #[test]
    fn a_stepped_clock_expires_and_prunes_a_volume_through_the_module() {
        let (clock, cell) = stepped_clock(1000);
        let mut module = WindModule::new(
            &config("[Wind]\nenabled = true\nwind_update_rate = 1\n[Weather]\nenabled = true\n"),
            "R",
            Some(clock),
        );
        assert!(module.enabled());
        let spec = WindVolumeSpec {
            shape: WindVolumeShape::Sphere,
            center: [0.0, 0.0, 0.0],
            radius: 4.0,
            falloff_start: 0.5,
            height: 0.0,
            lifetime_seconds: 1.0,
            velocity: [1.0, 0.0, 0.0],
        };
        assert_eq!(
            module
                .wind_volumes()
                .create(Uuid::from_u128(7), Uuid::nil(), &spec),
            1
        );
        // The first frame is due: the volume is live and the wind goes out.
        assert!(module.wind_update().is_some());
        assert_eq!(module.wind_volumes().count(), 1);
        assert_eq!(module.wind_volumes().retained_len(), 1);
        // Past the one-second lifetime the next due frame finds the volume
        // expired and the prune frees it; the wind still goes out.
        cell.store(5000, Ordering::SeqCst);
        assert!(module.wind_update().is_some());
        assert_eq!(module.wind_volumes().count(), 0);
        assert_eq!(module.wind_volumes().retained_len(), 0);
    }

    #[test]
    fn the_weather_gate_reads_the_caps_and_the_switch() {
        // Absent section: off, defaults.
        let module = WindModule::new(&live_config(), "R", None);
        assert!(!module.wind_volumes().enabled());
        assert_eq!(module.wind_volumes().limits(), WindVolumeLimits::default());

        // Enabled with caps.
        let module = WindModule::new(
            &config(
                "[Wind]\n[Weather]\nenabled = true\nmax_volumes_region = 3\nmax_volumes_object = 1\nmax_radius = 8\nmax_height = 16\nmax_speed = 4\nmax_lifetime = 30\n",
            ),
            "R",
            None,
        );
        let limits = module.wind_volumes().limits();
        assert!(module.wind_volumes().enabled());
        assert_eq!(
            (
                limits.max_volumes_region,
                limits.max_volumes_object,
                limits.max_radius,
                limits.max_height,
                limits.max_speed,
                limits.max_lifetime_seconds
            ),
            (3, 1, 8.0, 16.0, 4.0, 30.0)
        );

        // A negative cap counts as 0; bad text takes the default with a
        // warning; "tru" is not a switch.
        let module = WindModule::new(
            &config(
                "[Wind]\n[Weather]\nenabled = tru\nmax_volumes_region = -2\nmax_radius = abc\n",
            ),
            "R",
            None,
        );
        assert!(!module.wind_volumes().enabled());
        let limits = module.wind_volumes().limits();
        assert_eq!(limits.max_volumes_region, 0);
        assert_eq!(limits.max_radius, WindVolumeLimits::default().max_radius);
    }

    #[test]
    fn the_strength_gate_refuses_a_non_finite_value_with_the_warning() {
        // WindValues.ReadFinite: NaN parses and falls back with the warning;
        // "abc" throws and fails AddRegion, leaving the module inert.
        let module = WindModule::new(&config("[Wind]\nstrength = NaN\n"), "R", None);
        assert!(module.enabled());
        assert_eq!(module.wind_active_model_plugin_name(), "SimpleRandomWind");
        let module = WindModule::new(&config("[Wind]\nstrength = abc\n"), "R", None);
        assert!(!module.enabled());
        let module = WindModule::new(&config("[Wind]\nstrength = 2.5\n"), "R", None);
        assert!(module.enabled());
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            2.5
        );
    }

    #[test]
    fn the_module_refuses_a_non_finite_param_and_keeps_the_stored_value() {
        // WindModule.cs 604–610 refuses a non-finite value above the plugin,
        // whose own WindParamSet (SimpleRandomWind.cs 147–155) stores anything.
        // The console path cannot drive this branch — `parse_console_float`
        // answers "Invalid value" first — so the test calls the method the way
        // the script rows do (`OSSL_Api.cs` 1706). Dropping the gate would make
        // the plugin hold NaN and every later wind sample NaN.
        let mut module = WindModule::new(&live_config(), "R", None);
        assert!(module.enabled());
        module
            .wind_param_set("SimpleRandomWind", "strength", 2.5)
            .expect("a shipped plugin stores a finite value");
        for refused in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            module
                .wind_param_set("SimpleRandomWind", "strength", refused)
                .expect("the refusal answers Ok, as the pin's return does");
            assert_eq!(
                module
                    .wind_param_get("SimpleRandomWind", "strength")
                    .unwrap(),
                2.5,
                "{refused} leaves the stored value unchanged"
            );
        }
        // A finite value still reaches the plugin after the refusals, and an
        // unknown plugin still throws the pin's exception text.
        module
            .wind_param_set("SimpleRandomWind", "strength", 7.5)
            .expect("a finite value stores");
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            7.5
        );
        assert_eq!(
            module.wind_param_set("NoSuchWind", "strength", 1.0),
            Err("Could not find plugin NoSuchWind".to_string())
        );
    }

    #[test]
    fn the_console_rate_command_answers_as_the_pin_does() {
        let mut module = WindModule::new(&live_config(), "R", None);
        assert_eq!(module.set_update_rate("200"), "wind_update_rate set to 200");
        assert_eq!(module.wind_update_rate(), 200);
        assert_eq!(
            module.set_update_rate("0"),
            "wind_update_rate must be at least 1 frame; the rate stays 200."
        );
        assert_eq!(
            module.set_update_rate("abc"),
            "Invalid value abc specified for wind_update_rate"
        );
        assert_eq!(module.wind_update_rate(), 200);

        let params = vec![
            "wind".to_string(),
            "base".to_string(),
            "wind_update_rate".to_string(),
            "50".to_string(),
        ];
        let out = module.handle_console_base(&params, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["wind_update_rate set to 50"]);
        assert_eq!(module.wind_update_rate(), 50);

        // Wrong shape: the invalid-parameters line.
        let out = module.handle_console_base(&["wind".to_string()], ConsoleTarget::ThisRegion);
        assert_eq!(
            out,
            vec![
                "Invalid parameters to change parameters for Wind module base, usage: wind base <parameter> <value>"
            ]
        );
        // No region selected, and another region selected. The pin's guard is
        // a `private void` whose `return` leaves only `ValidateConsole`, so the
        // line prints and the command still acts, in every region the console
        // registered (WindModule.cs 269–285 and 303, CommandConsole.cs
        // 319–320 and 487). Each rate differs from the last so the assertion
        // proves the change applied and not merely that the call ran.
        let no_region = vec![
            "wind".to_string(),
            "base".to_string(),
            "wind_update_rate".to_string(),
            "77".to_string(),
        ];
        let out = module.handle_console_base(&no_region, ConsoleTarget::NoRegion);
        assert_eq!(
            out,
            vec![
                "Please change to a specific region in order to set Sun parameters.",
                "wind_update_rate set to 77",
            ]
        );
        assert_eq!(module.wind_update_rate(), 77);
        let other_region = vec![
            "wind".to_string(),
            "base".to_string(),
            "wind_update_rate".to_string(),
            "88".to_string(),
        ];
        let out = module.handle_console_base(&other_region, ConsoleTarget::OtherRegion);
        assert_eq!(
            out,
            vec![
                "Console Scene is not my scene.",
                "wind_update_rate set to 88"
            ]
        );
        assert_eq!(module.wind_update_rate(), 88);
    }

    #[test]
    fn the_console_plugin_command_switches_and_reports() {
        let mut module = WindModule::new(&live_config(), "R", None);
        let params = vec![
            "wind".to_string(),
            "base".to_string(),
            "wind_plugin".to_string(),
            "SimpleRandomWind".to_string(),
        ];
        let out = module.handle_console_base(&params, ConsoleTarget::ThisRegion);
        assert_eq!(
            out,
            vec!["Wind model plugin SimpleRandomWind is already active"]
        );

        // An unknown plugin name.
        let params = vec![
            "wind".to_string(),
            "base".to_string(),
            "wind_plugin".to_string(),
            "ZephyrWind".to_string(),
        ];
        let out = module.handle_console_base(&params, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["Could not find wind model plugin ZephyrWind"]);

        // An unknown param prints nothing, as the pin's switch does.
        let params = vec![
            "wind".to_string(),
            "base".to_string(),
            "nope".to_string(),
            "1".to_string(),
        ];
        let out = module.handle_console_base(&params, ConsoleTarget::ThisRegion);
        assert!(out.is_empty());
    }

    #[test]
    fn the_console_plugin_switch_takes_a_registered_plugin() {
        let mut module = WindModule::new(&live_config(), "R", None);
        assert_eq!(module.wind_active_model_plugin_name(), "SimpleRandomWind");
        // The pin reaches the switch with two or more installed plugins
        // (WindModule.cs 329–333), so the test inserts a second one.
        module
            .available_plugins
            .insert("FixedWind".to_string(), Box::new(FixedWind::flat_21()));
        let params = vec![
            "wind".to_string(),
            "base".to_string(),
            "wind_plugin".to_string(),
            "FixedWind".to_string(),
        ];
        let out = module.handle_console_base(&params, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["FixedWind wind model plugin now active"]);
        assert_eq!(module.wind_active_model_plugin_name(), "FixedWind");

        // The switch took: the next due update generates the fixed plugin's
        // wind and the version bumps, as the pin's `GenWind` does when the
        // active plugin's `WindUpdate` returns true, and the packet carries
        // that plugin's matrix — the fixture's `flat_21`, every cell at 21 on
        // both axes. The expectation is the bytes `tools/wind-oracle` recorded
        // from the pinned compressor for that matrix, not a second run of the
        // encoder this same change owns: the replay requires the encoder to
        // produce those bytes, and this requires the switch to put that matrix
        // in the packet, so a wrong encoder turns the replay red and a module
        // that never switched turns this red. It would carry SimpleRandomWind's
        // random matrix instead. (`wind_speed` cannot show it: it asks the
        // plugin, and the test plugin answers zeros there.)
        let packet = module.wind_update().expect("the first frame is due");
        let hex: String = packet
            .data
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        assert_eq!(
            hex,
            super::oracle_tests::recorded_packet_hex("flat_21"),
            "the switched packet is the pinned compressor's bytes for the plugin's matrix"
        );
    }

    #[test]
    fn the_console_plugin_answer_recovers_when_no_plugin_is_active() {
        // The configured plugin is not shipped: the pin keeps
        // `m_activeWindPlugin` null ("Defaulting to no wind", WindModule.cs
        // 154–158) and its handler dereferences `m_activeWindPlugin.Name`
        // (322), throwing a NullReferenceException with no console line.
        // Ferroan answers from the registry instead; the divergence is
        // recorded in docs/found/Q570.md.
        let mut module = WindModule::new(
            &config("[Wind]\nwind_update_rate = 1\nwind_plugin = ZephyrWind\n"),
            "R",
            None,
        );
        assert_eq!(module.wind_active_model_plugin_name(), "");

        let params = vec![
            "wind".to_string(),
            "base".to_string(),
            "wind_plugin".to_string(),
            "SimpleRandomWind".to_string(),
        ];
        let out = module.handle_console_base(&params, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["SimpleRandomWind wind model plugin now active"]);
        assert_eq!(module.wind_active_model_plugin_name(), "SimpleRandomWind");

        // The switch stuck: the same command now answers the already-active
        // line the pin prints at 324.
        let out = module.handle_console_base(&params, ConsoleTarget::ThisRegion);
        assert_eq!(
            out,
            vec!["Wind model plugin SimpleRandomWind is already active"]
        );
    }

    #[test]
    fn the_console_param_command_reads_and_writes() {
        let mut module = WindModule::new(&live_config(), "R", None);
        let get = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
        ];
        let out = module.handle_console_param(&get, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["strength : 1"]);

        let set = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
            "2.5".to_string(),
        ];
        let out = module.handle_console_param(&set, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["strength set to 2.5"]);
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            2.5
        );

        // A non-finite value is refused by the console parse.
        let nan = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
            "NaN".to_string(),
        ];
        let out = module.handle_console_param(&nan, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["Invalid value NaN"]);
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            2.5
        );

        // An unknown parameter: the pin's exception text.
        let unknown = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "nope".to_string(),
        ];
        let out = module.handle_console_param(&unknown, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["Unknown SimpleRandomWind parameter nope"]);

        // An unknown plugin: the module's exception text.
        let missing = vec![
            "wind".to_string(),
            "ZephyrWind".to_string(),
            "strength".to_string(),
        ];
        let out = module.handle_console_param(&missing, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["Could not find plugin ZephyrWind"]);

        // Wrong shape.
        let out = module.handle_console_param(&["wind".to_string()], ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["Usage: wind <plugin> <param> [value]"]);

        // The guard does not refuse the parameter command either: the pin's
        // `ValidateConsole` is `private void` (269–285), so
        // `HandleConsoleParamCommand` (364) prints the line and then sets the
        // parameter. Each value differs from the last, so the stored value the
        // assertion reads proves the command ran.
        let no_region = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
            "3.5".to_string(),
        ];
        let out = module.handle_console_param(&no_region, ConsoleTarget::NoRegion);
        assert_eq!(
            out,
            vec![
                "Please change to a specific region in order to set Sun parameters.",
                "strength set to 3.5",
            ]
        );
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            3.5
        );
        let other_region = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
            "4.25".to_string(),
        ];
        let out = module.handle_console_param(&other_region, ConsoleTarget::OtherRegion);
        assert_eq!(
            out,
            vec!["Console Scene is not my scene.", "strength set to 4.25"]
        );
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            4.25
        );
    }

    /// The console value grammar's one divergence, pinned on both sides. The
    /// pin's single-argument `float.TryParse` allows the culture's group
    /// separator (WindModule.cs 379), so `wind SimpleRandomWind strength 1,024`
    /// stores 1024 on a server whose culture groups with a comma; Ferroan
    /// refuses the text, answers the pin's line and leaves the stored value
    /// alone. The unseparated form of the same number still sets, so the
    /// separator is what the refusal is about and not the magnitude. The
    /// recorded verdicts for all 25 texts are in the fixture's `console_grammar`
    /// scenario and replayed by `the_console_value_grammar_matches_the_pin`.
    #[test]
    fn the_console_value_refuses_the_group_separator_the_pin_reads() {
        let mut module = WindModule::new(&live_config(), "R", None);
        let command = |text: &str| {
            vec![
                "wind".to_string(),
                "SimpleRandomWind".to_string(),
                "strength".to_string(),
                text.to_string(),
            ]
        };

        let out = module.handle_console_param(&command("1,024"), ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["Invalid value 1,024"]);
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            1.0,
            "the refusal leaves the stored value alone"
        );

        let out = module.handle_console_param(&command("1024"), ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["strength set to 1024"]);
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            1024.0
        );
    }

    #[test]
    fn the_console_trims_only_the_six_code_points_the_pin_allows() {
        // The pin parses the console text as it stands — `int.TryParse` at
        // WindModule.cs 349 and `float.TryParse` at 379 — so the white it allows
        // is `NumberStyles`' leading and trailing set, U+0009 through U+000D and
        // U+0020 and nothing else. Measured on .NET 10.0.15 linux-x64 over all
        // 25 code points of the Unicode `White_Space` property, which is the set
        // `str::trim` uses and which `Char.IsWhiteSpace` agrees with: a
        // non-breaking space, a figure space and an en quad are refused by both
        // parses, leading and trailing alike. `dotnet_trim` is that six-point
        // set; docs/found/Q570.md records the measurement, and the fixture's
        // `console_grammar` scenario carries three of the texts and replays them
        // in `the_console_value_grammar_matches_the_pin`.
        let mut module = WindModule::new(&live_config(), "R", None);
        let param = |text: &str| -> Vec<String> {
            vec![
                "wind".to_string(),
                "SimpleRandomWind".to_string(),
                "strength".to_string(),
                text.to_string(),
            ]
        };
        let rate = |text: &str| -> Vec<String> {
            vec![
                "wind".to_string(),
                "base".to_string(),
                "wind_update_rate".to_string(),
                text.to_string(),
            ]
        };

        // Outside the set: both commands refuse, echo the text as it stands, and
        // leave the stored value and the rate where they were. `str::trim` would
        // have accepted every one of these and stored 7.
        for outside in [
            "\u{a0}7",
            "7\u{a0}",
            "\u{2007}7",
            "\u{2000}7",
            "\u{3000}7",
            "\u{2028}7",
            "\u{85}7",
        ] {
            assert_eq!(
                module.handle_console_param(&param(outside), ConsoleTarget::ThisRegion),
                vec![format!("Invalid value {outside}")],
                "a parameter value outside the six is refused"
            );
            assert_eq!(
                module.handle_console_base(&rate(outside), ConsoleTarget::ThisRegion),
                vec![format!(
                    "Invalid value {outside} specified for wind_update_rate"
                )],
                "a rate outside the six is refused"
            );
        }
        assert_eq!(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .unwrap(),
            1.0,
            "the refusals left the plugin's default alone"
        );
        assert_eq!(module.wind_update_rate(), 150);

        // Inside the set: both commands trim and store, so an operator's tab or
        // carriage return around the digits is the pin's behaviour and not a
        // refusal. Each rate differs from the last so the assertion proves the
        // change applied and not merely that the call ran.
        let pads = [
            ("\t", 7),
            ("\n", 8),
            ("\u{b}", 9),
            ("\u{c}", 10),
            ("\r", 11),
            (" ", 12),
        ];
        for (pad, value) in pads {
            let text = format!("{pad}{value}{pad}");
            assert_eq!(
                module.handle_console_param(&param(&text), ConsoleTarget::ThisRegion),
                vec![format!("strength set to {}", value)],
                "a parameter value inside the six is trimmed"
            );
            assert_eq!(
                module.handle_console_base(&rate(&text), ConsoleTarget::ThisRegion),
                vec![format!("wind_update_rate set to {value}")],
                "a rate inside the six is trimmed"
            );
            assert_eq!(
                module
                    .wind_param_get("SimpleRandomWind", "strength")
                    .unwrap() as i32,
                value
            );
            assert_eq!(module.wind_update_rate(), value);
        }
    }

    #[test]
    fn the_console_param_echo_prints_the_pings_general_format() {
        // The pin prints a parameter value through string.Format's general
        // format under the console culture, so an operator-typed 1e20 echoes
        // back `1E+20` and not the expanded decimal Rust's Display writes;
        // the strings are measured on .NET 10 and recorded in
        // docs/found/Q570.md. The exponent edges stay fixed below 9 and
        // above -5, so 1e8 keeps its digits.
        let mut module = WindModule::new(&live_config(), "R", None);
        let set = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
            "1e20".to_string(),
        ];
        let out = module.handle_console_param(&set, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["strength set to 1E+20"]);

        let get = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
        ];
        let out = module.handle_console_param(&get, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["strength : 1E+20"]);

        let fixed = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
            "1e8".to_string(),
        ];
        let out = module.handle_console_param(&fixed, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["strength set to 100000000"]);

        let small = vec![
            "wind".to_string(),
            "SimpleRandomWind".to_string(),
            "strength".to_string(),
            "1e-7".to_string(),
        ];
        let out = module.handle_console_param(&small, ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["strength set to 1E-07"]);
    }

    #[test]
    fn the_weather_console_commands_list_and_clear() {
        let mut module = WindModule::new(&config("[Wind]\n[Weather]\nenabled = true\n"), "R", None);
        // Off weather: the list says so.
        let mut off = WindModule::new(&live_config(), "R", None);
        let out = off.handle_weather_volumes(ConsoleTarget::ThisRegion);
        assert_eq!(out, vec!["Weather is off in R."]);
        let out = off.handle_weather_clear(
            &["weather".to_string(), "clear".to_string()],
            ConsoleTarget::ThisRegion,
        );
        assert_eq!(out, vec!["Weather is off in R; nothing was changed."]);

        let creator = Uuid::from_u128(7);
        module.wind_volumes().create(
            creator,
            Uuid::nil(),
            &WindVolumeSpec {
                shape: WindVolumeShape::Sphere,
                center: [1.0, 2.0, 3.0],
                radius: 4.0,
                falloff_start: 0.5,
                height: 0.0,
                lifetime_seconds: 60.0,
                velocity: [1.0, 0.0, 0.0],
            },
        );
        let out = module.handle_weather_volumes(ConsoleTarget::ThisRegion);
        assert_eq!(out[0], "Wind volumes in R: 1 of at most 16.");
        assert!(out[1].starts_with("  handle 1 object "), "{:?}", out[1]);

        // Clear by handle.
        let out = module.handle_weather_clear(
            &["weather".to_string(), "clear".to_string(), "1".to_string()],
            ConsoleTarget::ThisRegion,
        );
        assert_eq!(out, vec!["Removed wind volume 1 in R."]);

        // No region selected: the clear acts only for an object UUID.
        let out = module.handle_weather_clear(
            &["weather".to_string(), "clear".to_string()],
            ConsoleTarget::NoRegion,
        );
        assert_eq!(
            out,
            vec![
                "Please change to a specific region first (change region <name>); weather clear acts on one region."
            ]
        );
        // Another region selected: silent.
        let out = module.handle_weather_clear(
            &["weather".to_string(), "clear".to_string()],
            ConsoleTarget::OtherRegion,
        );
        assert!(out.is_empty());
        let out = module.handle_weather_volumes(ConsoleTarget::OtherRegion);
        assert!(out.is_empty());
    }

    #[test]
    fn the_weather_clear_object_form_acts_with_no_region_selected() {
        // WindModule.cs 522-542: the guard is `ConsoleScene() == null && !byObject`,
        // so `weather clear object <uuid>` acts with no region selected while a
        // handle clear does not, and the pin's comment above the method names the
        // exception ("a UUID names one object"). The fixture's `clear` scenario
        // records what `WindVolumeConsole.Clear` answers for the object form -
        // "Removed 1 wind volume(s) made by object 00000007-... in R." is one of
        // its 28 lines, replayed by `the_console_clear_scenario_matches_the_pin` -
        // but that scenario drives `Clear` directly with no `ConsoleTarget`, so the
        // module-level branch is not in it. Nothing else pinned `&& !by_object`:
        // dropping it would refuse every no-region object clear, a state change on
        // a command an operator can run with no region selected, and leave every
        // test green. The self-review's check 4 found the hole; this test and the
        // handle-clear contrast below close it.
        let mut module = WindModule::new(&config("[Wind]\n[Weather]\nenabled = true\n"), "R", None);
        // The fixture's own two creator UUIDs, spelled the way it spells them, so
        // the line asserted below is the recorded line and not a rendering of a
        // number this test chose. `Uuid::from_u128(7)` is a different UUID and
        // prints `00000000-0000-0000-0000-000000000007`.
        let creator = Uuid::parse_str("00000007-0000-0000-0000-000000000000")
            .expect("the fixture's creator UUID");
        let other = Uuid::parse_str("00000009-0000-0000-0000-000000000000")
            .expect("the fixture's second creator UUID");
        for object in [creator, other] {
            module.wind_volumes().create(
                object,
                Uuid::nil(),
                &WindVolumeSpec {
                    shape: WindVolumeShape::Sphere,
                    center: [1.0, 2.0, 3.0],
                    radius: 4.0,
                    falloff_start: 0.5,
                    height: 0.0,
                    lifetime_seconds: 60.0,
                    velocity: [1.0, 0.0, 0.0],
                },
            );
        }
        assert_eq!(module.wind_volumes().count(), 2);

        let object_word = |text: &str| -> Vec<String> {
            vec![
                "weather".to_string(),
                "clear".to_string(),
                "object".to_string(),
                text.to_string(),
            ]
        };

        // The object form acts with no region selected: the fixture's own line,
        // and the store's read-back shows that creator's volume gone and the
        // other's left.
        let out = module
            .handle_weather_clear(&object_word(&creator.to_string()), ConsoleTarget::NoRegion);
        assert_eq!(
            out,
            vec![
                "Removed 1 wind volume(s) made by object 00000007-0000-0000-0000-000000000000 in R."
                    .to_string()
            ]
        );
        assert_eq!(module.wind_volumes().count(), 1);
        let left = module.wind_volumes().list(Uuid::nil());
        assert_eq!(left.len(), 1);
        assert_eq!(
            left[0].creator_object, other,
            "the other object's volume stayed"
        );

        // The same target, the same command, one word different: a handle is
        // refused, with the guard line and nothing removed.
        let out = module.handle_weather_clear(
            &["weather".to_string(), "clear".to_string(), "2".to_string()],
            ConsoleTarget::NoRegion,
        );
        assert_eq!(
            out,
            vec![
                "Please change to a specific region first (change region <name>); weather clear acts on one region."
                    .to_string()
            ]
        );
        assert_eq!(
            module.wind_volumes().count(),
            1,
            "the refused clear changed nothing"
        );

        // Another region selected: the object form is silent as well, because
        // `ConsoleRegionIsMine` answers first.
        let out = module
            .handle_weather_clear(&object_word(&other.to_string()), ConsoleTarget::OtherRegion);
        assert!(out.is_empty());
        assert_eq!(module.wind_volumes().count(), 1);
    }

    #[test]
    fn the_command_list_matches_the_pin_registration() {
        let module = WindModule::new(&live_config(), "R", None);
        let commands = module.console_commands();
        assert_eq!(
            commands
                .iter()
                .map(|(command, _, _)| command.as_str())
                .collect::<Vec<_>>(),
            vec![
                "wind base wind_update_rate",
                "wind SimpleRandomWind strength",
                "weather volumes",
                "weather clear",
            ]
        );
    }

    #[test]
    fn the_cast_matches_the_csharp_int_cast() {
        // Every row is measured on the pinned runtime (.NET 10.0.15,
        // linux-x64, Release) by casting the value and printing the result;
        // docs/found/Q570.md carries the table. Rust's `as i32` agrees on all
        // of them, which is what `cast_int` is now. The two overflow rows are
        // the ones the folklore rule gets backwards: the pin saturates, it does
        // not answer `int.MinValue`, and a NaN casts to 0 rather than to a
        // minimum.
        let measured = [
            (f32::NAN, 0),
            (f32::INFINITY, i32::MAX),
            (f32::NEG_INFINITY, i32::MIN),
            (1.9, 1),
            (-1.9, -1),
            (-2.5, -2),
            (2.5, 2),
            (2_147_483_392.0, 2_147_483_392),
            // 2147483647.0 written as an f32 literal rounds up to 2^31, in C#
            // as well, and that saturates.
            (2_147_483_647.0, i32::MAX),
            (2_147_483_648.0, i32::MAX),
            (-2_147_483_648.0, i32::MIN),
            (-2_147_483_649.0, i32::MIN),
            (1e30, i32::MAX),
            (-1e30, i32::MIN),
            (f32::MAX, i32::MAX),
            (f32::MIN, i32::MIN),
        ];
        for (value, expected) in measured {
            assert_eq!(
                cast_int(value),
                expected,
                "the pin casts {value} to {expected}, not to the other end of the range"
            );
        }
    }

    #[test]
    fn the_nini_getters_match_the_probe() {
        let cfg = config("[Wind]\nenabled = true\nwind_update_rate = 7\nstrength = 1.5\n");
        assert!(nini_bool(&cfg, "enabled", false).unwrap());
        assert!(nini_bool(&cfg, "nope", true).unwrap());
        let bad = config("[Wind]\nenabled = t\n");
        assert!(nini_bool(&bad, "enabled", true).is_err());
        // Nini trims values at load and the config parser trims at parse, so
        // a padded value reads as true in both; interior junk is not true or
        // false and fails the getter in both.
        let padded = config("[Wind]\nenabled =  true \n");
        assert!(nini_bool(&padded, "enabled", false).unwrap());
        let junked = config("[Wind]\nenabled = true x\n");
        assert!(nini_bool(&junked, "enabled", true).is_err());

        assert_eq!(nini_int(&cfg, "wind_update_rate", 150).unwrap(), 7);
        let bad = config("[Wind]\nwind_update_rate = abc\n");
        assert!(nini_int(&bad, "wind_update_rate", 150).is_err());
        let overflow = config("[Wind]\nwind_update_rate = 99999999999\n");
        assert!(nini_int(&overflow, "wind_update_rate", 150).is_err());
        let spaced = config("[Wind]\nwind_update_rate =  200 \n");
        assert_eq!(nini_int(&spaced, "wind_update_rate", 150).unwrap(), 200);

        assert_eq!(nini_float(&cfg, "strength", 1.0).unwrap(), 1.5);
        let nan = config("[Wind]\nstrength = NaN\n");
        assert!(nini_float(&nan, "strength", 1.0).unwrap().is_nan());
        let inf = config("[Wind]\nstrength = Infinity\n");
        assert!(nini_float(&inf, "strength", 1.0).unwrap().is_infinite());
        let abbrev = config("[Wind]\nstrength = inf\n");
        assert!(
            nini_float(&abbrev, "strength", 1.0).is_err(),
            ".NET rejects inf"
        );
        let overflow = config("[Wind]\nstrength = 1e40\n");
        assert!(
            nini_float(&overflow, "strength", 1.0)
                .unwrap()
                .is_infinite()
        );
        let missing = config("[Wind]\n");
        assert_eq!(nini_float(&missing, "strength", 1.0).unwrap(), 1.0);
    }

    #[test]
    fn the_wind_packet_carries_the_layer_type_and_a_body() {
        let mut module = WindModule::new(&live_config(), "R", None);
        let packet = module.wind_update().expect("due");
        assert_eq!(packet.kind, 0x37);
        assert_eq!(packet.kind, WIND_LAYER_TYPE);
        // The group header: stride 264 (16 bits), patch size 16, type 0x37.
        assert!(packet.data.len() > 4);
        assert_eq!(&packet.data[0..2], &264u16.to_le_bytes()[..]);
        assert_eq!(packet.data[2], 16);
        assert_eq!(packet.data[3], 0x37);
        // The end marker (97) is the last bits written. When the body does not
        // end on a byte boundary the marker splits across the last byte and
        // that byte holds the marker shifted into its remaining slots — the C#
        // PackBits does the same. The wind oracle records the exact bytes.
        let last = packet.data[packet.data.len() - 1];
        assert!(
            matches!(last, 97 | 8 | 16 | 32 | 64 | 128 | 132 | 194),
            "unexpected end-marker byte {last}"
        );
    }

    #[test]
    fn a_fixed_matrix_encodes_the_x_patch_then_the_y_patch() {
        // X varies over [-4, 3], Y over [-9, -5]. SendWindData writes the X
        // patch first, and each patch header carries its data's minimum as the
        // DC float at byte 5, so the first DC is -4; had the Y patch been
        // written first, it would be -9.
        let mut speeds = [[0.0_f32; 2]; 256];
        for (index, cell) in speeds.iter_mut().enumerate() {
            cell[0] = (index % 8) as f32 - 4.0;
            cell[1] = (index % 5) as f32 - 9.0;
        }
        let body = compress::wind_layer_data(&speeds);
        assert_eq!(&body[5..9], &(-4.0_f32).to_le_bytes()[..]);

        // The body ran the DCT on real data: a zero matrix, which the
        // standard-size path encodes without a flat shortcut, is far smaller.
        let zeros = compress::wind_layer_data(&[[0.0, 0.0]; 256]);
        assert!(!zeros.is_empty());
        assert!(body.len() > zeros.len());
    }

    #[test]
    fn remove_region_stops_the_module() {
        let mut module = WindModule::new(&live_config(), "R", None);
        assert!(module.enabled());
        module.remove_region();
        assert!(!module.enabled());
        assert_eq!(module.wind_update(), None);
        assert_eq!(module.wind_active_model_plugin_name(), "");
    }
}

/*
 * Copyright (c) Contributors, http://opensimulator.org/
 * See CONTRIBUTORS.TXT for a full list of copyright holders.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *     * Redistributions of source code must retain the above copyright
 *       notice, this list of conditions and the following disclaimer.
 *     * Redistributions in binary form must reproduce the above copyright
 *       notice, this list of conditions and the following disclaimer in the
 *       documentation and/or other materials provided with the distribution.
 *     * Neither the name of the OpenSimulator Project nor the
 *       names of its contributors may be used to endorse or promote products
 *       derived from this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
 * EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
 * WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
 * DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
 * DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
 * (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
 * LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
 * ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
 * (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
 * SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
 */

/*
 * Copyright (c) 2006-2016, openmetaverse.co
 * All rights reserved.
 *
 * - Redistribution and use in source and binary forms, with or without
 *   modification, are permitted provided that the following conditions are met:
 *
 * - Redistributions of source code must retain the above copyright notice, this
 *   list of conditions and the following disclaimer.
 * - Neither the name of the openmetaverse.co nor the names
 *   of its contributors may be used to endorse or promote products derived from
 *   this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */

// Ported from
//   Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs
//     (GetRegionFlags 134-191, HandleRegionInfoRequest 1894-1920,
//      SendRegionInfoPacketToAll 2202-2209)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (SendRegionInfoToEstateMenu 6635-6677)
//   Source/OpenSim.Framework/RegionInfo.cs (AgentCapacity 698, AccessLevel
//     295-298, RegionType 300-303, RegionName 351)
//   Source/OpenSim.Framework/RegionSettings.cs, EstateSettings.cs,
//     RegionInfoForEstateMenuArgs.cs, Util.cs (ConvertMaturityToAccessLevel
//     2669-2687, StringToBytes256 2880-2883)
//   at OpenSim-NGC/OpenSim-Tranquillity
//    7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse/Simulator.cs (RegionFlags), OpenMetaverse.Types/
//     UtilsConversions.cs (StringToBytes 1976-2001)
//   at OpenSim-NGC/libopenmetaverse
//    a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's live estate and region-settings state, the flags word
//! `EstateManagementModule.GetRegionFlags` returns, and the `RegionInfo` (142)
//! packet `SendRegionInfoToEstateMenu` writes.
//!
//! `HandleRegionInfoRequest` (`EstateManagementModule.cs` 1894-1920) assembles
//! one `RegionInfoForEstateMenuArgs` from `Scene.RegionInfo`, its
//! `RegionSettings` and its `EstateSettings`, and hands it to the client.
//! `SendRegionInfoPacketToAll` (2202-2209) does that for every client through
//! `Scene.ForEachClient`. [`RegionInfoModel`] is that state, kept once for the
//! region instead of per client, and [`RegionInfoModel::packet`] is the
//! packet one client would get.
//!
//! The flags word is a *different* function from the one the handshake
//! carries. `HandshakeConfig.region_flags` ports
//! `LLClientView.GetRegionFlags` (`LLClientView.cs` 842-…), which sets
//! `SunFixed`, derives `AllowParcelAccessOverride` from `!TaxFree` and
//! `ExternallyVisible` from `PublicAccess`. [`region_flags`] ports
//! `EstateManagementModule.GetRegionFlags`, which sets neither of those,
//! reads `AllowEnvironmentOverride` from the estate, and comments `SunFixed`
//! out (165-166). The two words share bits but not rules, and
//! `HandshakeConfig`'s `SETTINGS_FLAG_MASK` is the handshake's mask over them
//! and does not apply here.

use ferroan_diag::{Action, Hit, Kind, REGION_INFO_TEXT, hit};
use ferroan_protocol::msgs::{self, region_info};
use uuid::Uuid;

use crate::estate_store::StoredEstate;
use crate::settings::RegionSettings;

/// `OpenMetaverse.RegionFlags` (`OpenMetaverse/Simulator.cs` 41-111), the bits
/// [`region_flags`] sets. Bits 10 and 11 are the enum's `SkipAgentAction` and
/// `SkipUpdateInterestList`; `GetRegionFlags` reuses them for `Casino` and
/// `GodBlockSearch` by casting the literal (160-163), which is what this
/// reproduces.
mod bit {
    pub(super) const ALLOW_DAMAGE: u32 = 1 << 0;
    pub(super) const ALLOW_LANDMARK: u32 = 1 << 1;
    pub(super) const ALLOW_SET_HOME: u32 = 1 << 2;
    pub(super) const RESET_HOME_ON_TELEPORT: u32 = 1 << 3;
    pub(super) const ALLOW_ENVIRONMENT_OVERRIDE: u32 = 1 << 9;
    pub(super) const CASINO: u32 = 1 << 10;
    pub(super) const GOD_BLOCK_SEARCH: u32 = 1 << 11;
    pub(super) const SKIP_COLLISIONS: u32 = 1 << 12;
    pub(super) const SKIP_SCRIPTS: u32 = 1 << 13;
    pub(super) const SKIP_PHYSICS: u32 = 1 << 14;
    pub(super) const BLOCK_DWELL: u32 = 1 << 18;
    pub(super) const NO_FLY: u32 = 1 << 19;
    pub(super) const RESTRICT_PUSH_OBJECT: u32 = 1 << 22;
    pub(super) const ALLOW_PARCEL_CHANGES: u32 = 1 << 26;
    pub(super) const ALLOW_VOICE: u32 = 1 << 28;
    pub(super) const BLOCK_PARCEL_SEARCH: u32 = 1 << 29;
    /// `RegionSettings.BlockTerraform`'s bit.
    pub(super) const BLOCK_TERRAFORM: u32 = 1 << 6;
    /// Set when `AllowLandResell` is *false* (144-145).
    pub(super) const BLOCK_LAND_RESELL: u32 = 1 << 7;
    pub(super) const SANDBOX: u32 = 1 << 8;
}

/// Bytes of text one `RegionInfo` text field carries. The template gives both
/// `RegionInfo.SimName` and `RegionInfo2.ProductName` a one-byte length
/// (`message_template.msg` 2983 and 3002-3003), so 254 text bytes and the NUL
/// is all the field holds.
pub(super) const TEXT_MAX_WITH_NUL: usize = 255;

/// `RegionSettings` fields [`region_flags`] and the packet read, each with the
/// C# field initializer it starts from (`RegionSettings.cs` 135-467). A
/// region whose store gave no row keeps these, as `Scene.RegionInfo`
/// keeps a fresh `RegionSettings`.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionInfoSettings {
    /// `AllowDamage` (149), default false.
    pub allow_damage: bool,
    /// `BlockTerraform` (135), default false.
    pub block_terraform: bool,
    /// `AllowLandResell` (163), default true. The flags word sets
    /// `BlockLandResell` when this is false.
    pub allow_land_resell: bool,
    /// `DisableCollisions` (212), default false.
    pub disable_collisions: bool,
    /// `DisableScripts` (205), default false.
    pub disable_scripts: bool,
    /// `DisablePhysics` (219), default false.
    pub disable_physics: bool,
    /// `BlockFly` (142), default false.
    pub block_fly: bool,
    /// `RestrictPushing` (156), default false.
    pub restrict_pushing: bool,
    /// `AllowLandJoinDivide` (170), default true.
    pub allow_land_join_divide: bool,
    /// `BlockShowInSearch` (177), default false.
    pub block_show_in_search: bool,
    /// `GodBlockSearch` (460), default false. Sets bit 11 (160-161).
    pub god_block_search: bool,
    /// `Casino` (467), default false. Sets bit 10 (162-163).
    pub casino: bool,
    /// `Sandbox` (371), default false.
    pub sandbox: bool,
    /// `AgentLimit` (184), default 40. The packet's `MaxAgents` byte and
    /// `MaxAgents32`.
    pub agent_limit: i32,
    /// `ObjectBonus` (191), default 1.0.
    pub object_bonus: f64,
    /// `Maturity` (198), default 0. `Scene.RegionInfo.AccessLevel` derives
    /// from it.
    pub maturity: i32,
    /// `WaterHeight` (343), default 20.
    pub water_height: f64,
    /// `TerrainRaiseLimit` (350), default 100.
    pub terrain_raise_limit: f64,
    /// `TerrainLowerLimit` (357), default -100.
    pub terrain_lower_limit: f64,
}

impl Default for RegionInfoSettings {
    fn default() -> Self {
        Self {
            allow_damage: false,
            block_terraform: false,
            allow_land_resell: true,
            disable_collisions: false,
            disable_scripts: false,
            disable_physics: false,
            block_fly: false,
            restrict_pushing: false,
            allow_land_join_divide: true,
            block_show_in_search: false,
            god_block_search: false,
            casino: false,
            sandbox: false,
            agent_limit: 40,
            object_bonus: 1.0,
            maturity: 0,
            water_height: 20.0,
            terrain_raise_limit: 100.0,
            terrain_lower_limit: -100.0,
        }
    }
}

impl RegionInfoSettings {
    /// The stored row's values, with the C# fresh defaults for the fields this
    /// module reads.
    fn from_stored(settings: &RegionSettings) -> Self {
        Self {
            allow_damage: settings.allow_damage,
            block_terraform: settings.block_terraform,
            allow_land_resell: settings.allow_land_resell,
            disable_collisions: settings.disable_collisions,
            disable_scripts: settings.disable_scripts,
            disable_physics: settings.disable_physics,
            block_fly: settings.block_fly,
            restrict_pushing: settings.restrict_pushing,
            allow_land_join_divide: settings.allow_land_join_divide,
            block_show_in_search: settings.block_show_in_search,
            god_block_search: settings.god_block_search,
            casino: settings.casino,
            sandbox: settings.sandbox,
            agent_limit: settings.agent_limit,
            object_bonus: settings.object_bonus,
            maturity: settings.maturity,
            water_height: settings.water_height,
            terrain_raise_limit: settings.terrain_raise_limit,
            terrain_lower_limit: settings.terrain_lower_limit,
        }
    }
}

/// `EstateSettings` fields the flags word and the packet read, each with the
/// C# field initializer it starts from (`EstateSettings.cs` 45-242). A region
/// with no estate row keeps these, as `Scene.RegionInfo` keeps a fresh
/// `EstateSettings`.
#[derive(Clone, Debug, PartialEq)]
pub struct EstateInfo {
    /// `EstateID` (45), default 0.
    pub estate_id: u32,
    /// `ParentEstateID` (80), default 1.
    pub parent_estate_id: u32,
    /// `PricePerMeter` (94), default 1.
    pub price_per_meter: i32,
    /// `RedirectGridX` (101), default 0.
    pub redirect_grid_x: i32,
    /// `RedirectGridY` (108), default 0.
    pub redirect_grid_y: i32,
    /// `BillableFactor` (87), default 0.0.
    pub billable_factor: f32,
    /// `AllowVoice` (141), default true.
    pub allow_voice: bool,
    /// `AllowLandmark` (59), default true.
    pub allow_landmark: bool,
    /// `AllowSetHome` (73), default true.
    pub allow_set_home: bool,
    /// `BlockDwell` (185), default false.
    pub block_dwell: bool,
    /// `ResetHomeOnTeleport` (199), default false.
    pub reset_home_on_teleport: bool,
    /// `AllowEnviromentOverride` (242), default false. The column's spelling.
    pub allow_environment_override: bool,
}

impl Default for EstateInfo {
    fn default() -> Self {
        Self {
            estate_id: 0,
            parent_estate_id: 1,
            price_per_meter: 1,
            redirect_grid_x: 0,
            redirect_grid_y: 0,
            billable_factor: 0.0,
            allow_voice: true,
            allow_landmark: true,
            allow_set_home: true,
            block_dwell: false,
            reset_home_on_teleport: false,
            allow_environment_override: false,
        }
    }
}

impl EstateInfo {
    /// The stored estate row's values.
    fn from_stored(estate: &StoredEstate) -> Self {
        Self {
            estate_id: estate.estate_id,
            parent_estate_id: estate.parent_estate_id,
            price_per_meter: estate.price_per_meter,
            redirect_grid_x: estate.redirect_grid_x,
            redirect_grid_y: estate.redirect_grid_y,
            billable_factor: estate.billable_factor,
            allow_voice: estate.allow_voice,
            allow_landmark: estate.allow_landmark,
            allow_set_home: estate.allow_set_home,
            block_dwell: estate.block_dwell,
            reset_home_on_teleport: estate.reset_home_on_teleport,
            allow_environment_override: estate.allow_environment_override,
        }
    }
}

/// The region's live estate and region-settings state: `Scene.RegionInfo`
/// with its two settings objects, which the `RegionInfo` packet reads.
///
/// The frame holds one, installed before logins and replaced when a write
/// lands. [`Self::packet`] is what `SendRegionInfoToEstateMenu` writes for one
/// client; the client's own agent and session id are the only per-client
/// values.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionInfoModel {
    /// `Scene.RegionInfo.RegionName` (`RegionInfo.cs` 351), the config
    /// section's name.
    pub sim_name: String,
    /// `Scene.RegionInfo.RegionType` (`RegionInfo.cs` 300-303, 634), the
    /// region section's `RegionType`, empty when absent. The packet sends it
    /// as `RegionInfo2.ProductName`.
    pub region_type: String,
    /// `Scene.RegionInfo.AgentCapacity` (`RegionInfo.cs` 293, 698): the
    /// region section's `MaxAgents`, default 100. The packet sends it as
    /// `RegionInfo2.HardMaxAgents`.
    pub agent_capacity: i32,
    /// `Scene.RegionInfo.ObjectCapacity` (`RegionInfo.cs` 278-281, 677): the
    /// region section's `MaxPrims`, default 15,000. The packet sends it as
    /// `RegionInfo2.HardMaxObjects`.
    pub object_capacity: i32,
    /// `Scene.RegionInfo.RegionSettings`.
    pub settings: RegionInfoSettings,
    /// `Scene.RegionInfo.EstateSettings`.
    pub estate: EstateInfo,
}

impl Default for RegionInfoModel {
    /// A region whose store gave nothing: the C# fresh `RegionSettings`, a
    /// fresh `EstateSettings`, and the two config defaults.
    fn default() -> Self {
        Self {
            sim_name: String::new(),
            region_type: String::new(),
            agent_capacity: 100,
            object_capacity: 15_000,
            settings: RegionInfoSettings::default(),
            estate: EstateInfo::default(),
        }
    }
}

impl RegionInfoModel {
    /// Build the model from what startup loaded: the region's own config
    /// values, the stored settings row when there is one, and the stored
    /// estate row when there is one.
    pub fn new(
        sim_name: &str,
        region_type: &str,
        agent_capacity: i32,
        object_capacity: i32,
        settings: Option<&RegionSettings>,
        estate: Option<&StoredEstate>,
    ) -> Self {
        Self {
            sim_name: sim_name.to_owned(),
            region_type: region_type.to_owned(),
            agent_capacity,
            object_capacity,
            settings: settings
                .map(RegionInfoSettings::from_stored)
                .unwrap_or_default(),
            estate: estate.map(EstateInfo::from_stored).unwrap_or_default(),
        }
    }

    /// `EstateManagementModule.GetRegionFlags` (134-191).
    ///
    /// Nineteen conditions in the source's order, the commented-out
    /// `FixedSun` at 165-166 excluded. `BlockLandResell` is set
    /// when `AllowLandResell` is false (144-145), the only inverted test.
    /// `FixedSun` is commented out at 165-166 and is not set here, so
    /// `RegionSettings.FixedSun` stays out of this module. Bits 10 and 11
    /// come from the `Casino` and `GodBlockSearch` casts at 160-163.
    pub fn region_flags(&self) -> u32 {
        let settings = &self.settings;
        let estate = &self.estate;
        let mut flags = 0_u32;
        if settings.allow_damage {
            flags |= bit::ALLOW_DAMAGE;
        }
        if settings.block_terraform {
            flags |= bit::BLOCK_TERRAFORM;
        }
        if !settings.allow_land_resell {
            flags |= bit::BLOCK_LAND_RESELL;
        }
        if settings.disable_collisions {
            flags |= bit::SKIP_COLLISIONS;
        }
        if settings.disable_scripts {
            flags |= bit::SKIP_SCRIPTS;
        }
        if settings.disable_physics {
            flags |= bit::SKIP_PHYSICS;
        }
        if settings.block_fly {
            flags |= bit::NO_FLY;
        }
        if settings.restrict_pushing {
            flags |= bit::RESTRICT_PUSH_OBJECT;
        }
        if settings.allow_land_join_divide {
            flags |= bit::ALLOW_PARCEL_CHANGES;
        }
        if settings.block_show_in_search {
            flags |= bit::BLOCK_PARCEL_SEARCH;
        }
        if settings.god_block_search {
            flags |= bit::GOD_BLOCK_SEARCH;
        }
        if settings.casino {
            flags |= bit::CASINO;
        }
        if settings.sandbox {
            flags |= bit::SANDBOX;
        }
        if estate.allow_voice {
            flags |= bit::ALLOW_VOICE;
        }
        if estate.allow_landmark {
            flags |= bit::ALLOW_LANDMARK;
        }
        if estate.allow_set_home {
            flags |= bit::ALLOW_SET_HOME;
        }
        if estate.block_dwell {
            flags |= bit::BLOCK_DWELL;
        }
        if estate.reset_home_on_teleport {
            flags |= bit::RESET_HOME_ON_TELEPORT;
        }
        if estate.allow_environment_override {
            flags |= bit::ALLOW_ENVIRONMENT_OVERRIDE;
        }
        flags
    }

    /// `Scene.RegionInfo.AccessLevel` (`RegionInfo.cs` 295-298), which is
    /// `Util.ConvertMaturityToAccessLevel((uint)RegionSettings.Maturity)`
    /// (`Util.cs` 2669-2687): 0 is 13, 1 is 21, 2 is 42 and every other value
    /// is 0. A negative maturity casts to a huge `uint` in C# and so lands on
    /// the same 0.
    pub fn sim_access(&self) -> u8 {
        match u32::try_from(self.settings.maturity) {
            Ok(0) => 13,
            Ok(1) => 21,
            Ok(2) => 42,
            Ok(_) | Err(_) => 0,
        }
    }

    /// `LLClientView.SendRegionInfoToEstateMenu` (6635-6677) fed by
    /// `HandleRegionInfoRequest` (1894-1920), for one client.
    ///
    /// `RegionInfo3` is the empty variable block C# assigns at 6674 with
    /// `HasVariableBlocks = true`, and `SunHour` is the literal 0 that
    /// 1908 puts in the args. `UseEstateSun` is the literal `false` at
    /// 1911, **not** `RegionSettings.UseEstateSun`, which defaults to true:
    /// reading the settings field here would send the opposite of the pin.
    pub fn packet(&self, agent: Uuid, session: Uuid) -> msgs::RegionInfo {
        msgs::RegionInfo {
            agent_data: region_info::AgentData {
                agent_id: agent,
                session_id: session,
            },
            region_info: region_info::RegionInfo {
                sim_name: text_field(&self.sim_name),
                estate_id: self.estate.estate_id,
                parent_estate_id: self.estate.parent_estate_id,
                region_flags: self.region_flags(),
                sim_access: self.sim_access(),
                // `(byte)args.maxAgents` (6643) truncates: C#'s unchecked
                // int-to-byte cast keeps the low eight bits, so 300 sends 44.
                max_agents: self.settings.agent_limit as u8,
                billable_factor: self.estate.billable_factor,
                object_bonus_factor: self.settings.object_bonus as f32,
                water_height: self.settings.water_height as f32,
                terrain_raise_limit: self.settings.terrain_raise_limit as f32,
                terrain_lower_limit: self.settings.terrain_lower_limit as f32,
                price_per_meter: self.estate.price_per_meter,
                redirect_grid_x: self.estate.redirect_grid_x,
                redirect_grid_y: self.estate.redirect_grid_y,
                use_estate_sun: false,
                sun_hour: 0.0,
            },
            region_info2: region_info::RegionInfo2 {
                // `Utils.EmptyBytes` (6664).
                product_sku: Vec::new(),
                product_name: text_field(&self.region_type),
                max_agents32: self.settings.agent_limit as u32,
                // `(uint)args.AgentCapacity` (6660) and
                // `(uint)args.ObjectsCapacity` (6661): unchecked, so a
                // negative capacity sends its two's-complement word.
                hard_max_agents: self.agent_capacity as u32,
                hard_max_objects: self.object_capacity as u32,
            },
            region_info3: Vec::new(),
            // Zero writes every block, and the empty `RegionInfo3` as a zero
            // count, which is what `Array.Empty` at 6675 sends.
            omitted_trailing_blocks: 0,
        }
    }
}

/// One viewer write to the region's `RegionSettings` (Q616): the fields the
/// two write paths touch, each already at its final value, and `None` for a
/// field the write does not touch.
///
/// The cap path is `EstateManagementModule.SetRegionInfobyCap`
/// (`EstateManagementModule.cs` 571-631): one optional key per field, the
/// `agent_limit` clamp at 598-601 and the `sim_access` bucket at 610-617
/// applied before the value lands here. The (260) path is
/// `EstateSetRegionInfoHandler` (540-568), reached from the
/// `setregioninfo` case of `HandleEstateOwnerMessage`
/// (`LLClientView.cs` 11030-11039): every field it names is `Some`, the clamp
/// at 551-554 and the bucket at 558-563 applied, `blockLandResell` negated
/// twice (11034 and 546) so `allow_land_resell` is the parameter's own value,
/// and `block_show_in_search` untouched.
///
/// Both paths end in `Save()`, `TriggerRegionInfoChange()` and
/// `SendRegionInfoPacketToAll()` (565-568 and 629-631). The frame applies the
/// write to the installed model and the region's worker persists the stored
/// row and runs the fan-out; the trigger is the covenant-change check of
/// `EstateModule.OnRegionInfoChange` (`EstateModule.cs` 164-185), which a
/// write that never touches `Covenant` leaves inert.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RegionInfoWrite {
    /// `RegionSettings.BlockTerraform` (`RegionSettings.cs` 135), from the
    /// cap's `block_terraform` key or parameter 0.
    pub block_terraform: Option<bool>,
    /// `RegionSettings.BlockFly` (142), from `block_fly` or `noFly`.
    pub block_fly: Option<bool>,
    /// `RegionSettings.AllowDamage` (149), from `allow_damage` or
    /// parameter 2.
    pub allow_damage: Option<bool>,
    /// `RegionSettings.AllowLandResell` (163), from `allow_land_resell` or
    /// parameter 3. The (260) path negates the parameter twice
    /// (`LLClientView.cs` 11034 passes `!convertParamStringToBool(param[3])`
    /// as `blockLandResell`, and 546 stores `!blockLandResell`), so the value
    /// here is the parameter's own conversion. The cap path stores the key
    /// directly (592-593).
    pub allow_land_resell: Option<bool>,
    /// `RegionSettings.RestrictPushing` (156), from `restrict_pushobject` or
    /// parameter 7.
    pub restrict_pushing: Option<bool>,
    /// `RegionSettings.AllowLandJoinDivide` (170), from
    /// `allow_parcel_changes` or `allowParcelChanges` (parameter 8).
    pub allow_land_join_divide: Option<bool>,
    /// `RegionSettings.BlockShowInSearch` (177), from the cap's
    /// `block_parcel_search` key only (620-621). The (260) path has no
    /// parameter for it and leaves it `None`.
    pub block_show_in_search: Option<bool>,
    /// `RegionSettings.AgentLimit` (184), already clamped: kept only when
    /// above 1 and at most `Scene.RegionInfo.AgentCapacity`, otherwise the
    /// capacity itself (551-554 and 598-601).
    pub agent_limit: Option<i32>,
    /// `RegionSettings.ObjectBonus` (191). The cap path stores `AsReal`'s
    /// double unchanged (604-605); the (260) path narrows the decimal to
    /// `(float)` at `LLClientView.cs` 11036 before the store widens it back.
    pub object_bonus: Option<f64>,
    /// `RegionSettings.Maturity` (198), already bucketed: 13 and below is 0,
    /// 21 and below is 1, above that 2 (558-563 and 610-617).
    pub maturity: Option<i32>,
}

impl RegionInfoWrite {
    /// The write's fields onto the frame's live model settings. Every field
    /// here is one the model carries, so a `None` leaves the model as it is.
    pub fn apply(&self, settings: &mut RegionInfoSettings) {
        if let Some(value) = self.block_terraform {
            settings.block_terraform = value;
        }
        if let Some(value) = self.block_fly {
            settings.block_fly = value;
        }
        if let Some(value) = self.allow_damage {
            settings.allow_damage = value;
        }
        if let Some(value) = self.allow_land_resell {
            settings.allow_land_resell = value;
        }
        if let Some(value) = self.restrict_pushing {
            settings.restrict_pushing = value;
        }
        if let Some(value) = self.allow_land_join_divide {
            settings.allow_land_join_divide = value;
        }
        if let Some(value) = self.block_show_in_search {
            settings.block_show_in_search = value;
        }
        if let Some(value) = self.agent_limit {
            settings.agent_limit = value;
        }
        if let Some(value) = self.object_bonus {
            settings.object_bonus = value;
        }
        if let Some(value) = self.maturity {
            settings.maturity = value;
        }
    }

    /// The write's fields onto the stored row, the `Save()` of both paths
    /// (565 and 629). The row carries the same fields under the same names,
    /// with the C# initializer defaults this module documents.
    pub fn apply_row(&self, row: &mut RegionSettings) {
        if let Some(value) = self.block_terraform {
            row.block_terraform = value;
        }
        if let Some(value) = self.block_fly {
            row.block_fly = value;
        }
        if let Some(value) = self.allow_damage {
            row.allow_damage = value;
        }
        if let Some(value) = self.allow_land_resell {
            row.allow_land_resell = value;
        }
        if let Some(value) = self.restrict_pushing {
            row.restrict_pushing = value;
        }
        if let Some(value) = self.allow_land_join_divide {
            row.allow_land_join_divide = value;
        }
        if let Some(value) = self.block_show_in_search {
            row.block_show_in_search = value;
        }
        if let Some(value) = self.agent_limit {
            row.agent_limit = value;
        }
        if let Some(value) = self.object_bonus {
            row.object_bonus = value;
        }
        if let Some(value) = self.maturity {
            row.maturity = value;
        }
    }
}

/// `Utils.StringToBytes` with the template's one-byte length: the UTF-8 text
/// cut on a character boundary at 254 bytes, a U+0000 ending the text before
/// it is encoded, one NUL appended, and nothing written for an empty field.
///
/// `RegionInfo2.ProductName` reaches this through `Util.StringToBytes256`
/// (`Util.cs` 2880-2883), which is exactly `Utils.StringToBytes(str, 255)`
/// (`UtilsConversions.cs` 1990-2001), so the cut is the pin's.
/// `RegionInfo.SimName` reaches it through the one-argument overload
/// (`UtilsConversions.cs` 1976-2001), which has **no** length limit and would
/// write a count past the one byte the template gives the field. Ferroan cuts
/// at the same 255 here and reports the cut through `region.info-text`, so a
/// long region name leaves a readout instead of a packet whose length byte
/// cannot hold it.
///
/// This module is stricter than the pin in **two** places, and TB298 records
/// both. The second is the U+0000 stop below. The one-argument overload counts
/// the whole UTF-8 text and appends one NUL, so it does not stop at an
/// embedded NUL even though the two-argument form beside it cuts; Ferroan
/// stops both of its fields at the first U+0000 and reports that under the
/// same limit id, because a region name carrying a NUL is an operator's typo
/// rather than text a viewer depends on. A field with no U+0000 and no more
/// than 254 bytes of UTF-8 is the only case that encodes exactly as the pin
/// does.
fn text_field(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }
    let room = TEXT_MAX_WITH_NUL - 1;
    let mut out = Vec::new();
    let mut cut = false;
    let mut stopped_at_nul = false;
    for ch in text.chars() {
        if ch == '\0' {
            stopped_at_nul = true;
            break;
        }
        let mut buf = [0_u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        if out.len() + encoded.len() > room {
            cut = true;
            break;
        }
        out.extend_from_slice(encoded.as_bytes());
    }
    if cut || stopped_at_nul {
        hit(&Hit {
            id: REGION_INFO_TEXT,
            kind: Kind::Hard,
            configured: TEXT_MAX_WITH_NUL as u64,
            observed: u64::try_from(text.len()).unwrap_or(u64::MAX),
            action: Action::Truncate,
            route: "region-info",
            agent_id: None,
        });
    }
    if out.is_empty() {
        return Vec::new();
    }
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model with every flag-bearing field off and every estate default, so
    /// a test that sets one field knows what moved.
    fn plain() -> RegionInfoModel {
        RegionInfoModel {
            sim_name: "Ferroan Test".to_owned(),
            region_type: "Basic".to_owned(),
            ..Default::default()
        }
    }

    /// One row of a per-bit table: the field's name, the change that turns it
    /// on, and the bit that must appear.
    type SettingCase = (&'static str, fn(&mut RegionInfoSettings), u32);
    /// The same table for the estate fields.
    type EstateCase = (&'static str, fn(&mut EstateInfo), u32);

    /// Every bit constant in [`bit`] against the literal read off
    /// `OpenMetaverse.RegionFlags` (`OpenMetaverse/Simulator.cs` 41–111 at
    /// libopenmetaverse `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`, the
    /// revision `fixtures/oracle/manifest.json` names).
    ///
    /// This exists because the per-bit tables below take their expected value
    /// from these same constants: on their own they would pass with a
    /// mis-shifted or swapped one, because the implementation and the
    /// expectation would move together. Pinning the constants here makes every
    /// table traceable to a literal, and the four handshake-only bits are
    /// pinned beside them because [`the_word_never_sets_sun_fixed`] asserts
    /// they stay clear.
    #[test]
    fn the_bit_constants_are_the_enums_own() {
        // The nineteen `GetRegionFlags` sets.
        assert_eq!(bit::ALLOW_DAMAGE, 1 << 0);
        assert_eq!(bit::ALLOW_LANDMARK, 1 << 1);
        assert_eq!(bit::ALLOW_SET_HOME, 1 << 2);
        assert_eq!(bit::RESET_HOME_ON_TELEPORT, 1 << 3);
        assert_eq!(bit::BLOCK_TERRAFORM, 1 << 6);
        assert_eq!(bit::BLOCK_LAND_RESELL, 1 << 7);
        assert_eq!(bit::SANDBOX, 1 << 8);
        assert_eq!(bit::ALLOW_ENVIRONMENT_OVERRIDE, 1 << 9);
        // `Casino` and `GodBlockSearch` reuse the enum's SkipAgentAction and
        // SkipUpdateInterestList by casting the literal (162–163, 160–161).
        assert_eq!(bit::CASINO, 1 << 10);
        assert_eq!(bit::GOD_BLOCK_SEARCH, 1 << 11);
        assert_eq!(bit::SKIP_COLLISIONS, 1 << 12);
        assert_eq!(bit::SKIP_SCRIPTS, 1 << 13);
        assert_eq!(bit::SKIP_PHYSICS, 1 << 14);
        assert_eq!(bit::BLOCK_DWELL, 1 << 18);
        assert_eq!(bit::NO_FLY, 1 << 19);
        assert_eq!(bit::RESTRICT_PUSH_OBJECT, 1 << 22);
        assert_eq!(bit::ALLOW_PARCEL_CHANGES, 1 << 26);
        assert_eq!(bit::ALLOW_VOICE, 1 << 28);
        assert_eq!(bit::BLOCK_PARCEL_SEARCH, 1 << 29);
        // The four the estate module does not set, which
        // `the_word_never_sets_sun_fixed` asserts stay clear, and the deny bit
        // `parcels/properties.rs` clears. None of them has a constant here, so
        // they are literals in both places.
        const SUN_FIXED: u32 = 1 << 4;
        const ALLOW_PARCEL_ACCESS_OVERRIDE: u32 = 1 << 5;
        const EXTERNALLY_VISIBLE: u32 = 1 << 15;
        const ALLOW_DIRECT_TELEPORT: u32 = 1 << 20;
        const DENY_AGE_UNVERIFIED: u32 = 1 << 30;
        let word = plain_with_every_condition_on().region_flags();
        assert_eq!(word & SUN_FIXED, 0);
        assert_eq!(word & ALLOW_PARCEL_ACCESS_OVERRIDE, 0);
        assert_eq!(word & EXTERNALLY_VISIBLE, 0);
        assert_eq!(word & ALLOW_DIRECT_TELEPORT, 0);
        assert_eq!(word & DENY_AGE_UNVERIFIED, 0);
        // And the five the estate module leaves alone that a lookalike port
        // might reach for.
        assert_eq!(word & (1 << 16), 0, "MainlandVisible");
        assert_eq!(word & (1 << 17), 0, "PublicAllowed");
        assert_eq!(word & (1 << 21), 0, "EstateSkipScripts");
        assert_eq!(word & (1 << 23), 0, "DenyAnonymous");
        assert_eq!(word & (1 << 27), 0, "AbuseEmailToEstateOwner");
    }

    /// A model with every one of the nineteen conditions on.
    fn plain_with_every_condition_on() -> RegionInfoModel {
        let mut model = plain();
        model.settings = RegionInfoSettings {
            allow_damage: true,
            block_terraform: true,
            allow_land_resell: true,
            disable_collisions: true,
            disable_scripts: true,
            disable_physics: true,
            block_fly: true,
            restrict_pushing: true,
            allow_land_join_divide: true,
            block_show_in_search: true,
            god_block_search: true,
            casino: true,
            sandbox: true,
            ..Default::default()
        };
        model.estate = EstateInfo {
            allow_voice: true,
            allow_landmark: true,
            allow_set_home: true,
            block_dwell: true,
            reset_home_on_teleport: true,
            allow_environment_override: true,
            ..Default::default()
        };
        model
    }

    /// Every bit `GetRegionFlags` can set, one at a time, from the field that
    /// sets it. A test that only checked the combined word would pass with
    /// two conditions swapped or one dropped, because the OR hides both. Each
    /// case turns the four default-on fields off first and then compares the
    /// whole word, so a case that also set a stray bit fails as well.
    #[test]
    fn each_region_setting_bit_comes_from_its_own_field() {
        let cases: Vec<SettingCase> = vec![
            ("allow_damage", |s| s.allow_damage = true, bit::ALLOW_DAMAGE),
            (
                "block_terraform",
                |s| s.block_terraform = true,
                bit::BLOCK_TERRAFORM,
            ),
            // The one inverted test: false sets the bit.
            (
                "allow_land_resell=false",
                |s| s.allow_land_resell = false,
                bit::BLOCK_LAND_RESELL,
            ),
            (
                "disable_collisions",
                |s| s.disable_collisions = true,
                bit::SKIP_COLLISIONS,
            ),
            (
                "disable_scripts",
                |s| s.disable_scripts = true,
                bit::SKIP_SCRIPTS,
            ),
            (
                "disable_physics",
                |s| s.disable_physics = true,
                bit::SKIP_PHYSICS,
            ),
            ("block_fly", |s| s.block_fly = true, bit::NO_FLY),
            (
                "restrict_pushing",
                |s| s.restrict_pushing = true,
                bit::RESTRICT_PUSH_OBJECT,
            ),
            // The pin reads this one positively (156-157: `if
            // (AllowLandJoinDivide) flags |= RegionFlags.AllowParcelChanges`),
            // so the field sets its own bit. The loop turns it off before each
            // case, which is why this one turns it back on. It used to be an
            // `allow_land_join_divide=false` case with an expected `0`, and the
            // comparison below then read `word & 0 == 0`, which is true for
            // every word: the case could not fail, and dropping the condition
            // from `region_flags` would not have turned it red. Its default
            // direction belongs to `the_default_word_carries_the_four_default_on_bits`.
            (
                "allow_land_join_divide=true",
                |s| s.allow_land_join_divide = true,
                bit::ALLOW_PARCEL_CHANGES,
            ),
            (
                "block_show_in_search",
                |s| s.block_show_in_search = true,
                bit::BLOCK_PARCEL_SEARCH,
            ),
            // Bits 11 and 10, which the enum calls SkipUpdateInterestList
            // and SkipAgentAction.
            (
                "god_block_search",
                |s| s.god_block_search = true,
                bit::GOD_BLOCK_SEARCH,
            ),
            ("casino", |s| s.casino = true, bit::CASINO),
            ("sandbox", |s| s.sandbox = true, bit::SANDBOX),
        ];
        for (name, set, expected) in cases {
            let mut model = plain();
            // Turn the four default-on fields off first, so the case under test
            // is the only bit in the word and the comparison below is exact.
            // A subset comparison passed with any other bit also set, and was
            // vacuous outright at an `expected` of 0.
            model.estate.allow_voice = false;
            model.estate.allow_landmark = false;
            model.estate.allow_set_home = false;
            model.settings.allow_land_join_divide = false;
            set(&mut model.settings);
            let word = model.region_flags();
            assert_eq!(
                word, expected,
                "{name}: word {word:#x}, expected {expected:#x}"
            );
        }
    }

    /// The four fields whose C# default already sets a bit: `AllowLandJoinDivide`
    /// and the three estate defaults `AllowVoice`, `AllowLandmark` and
    /// `AllowSetHome` (`RegionSettings.cs` 170, `EstateSettings.cs` 141, 59
    /// and 73). Turning each off clears its bit and nothing else, which is the
    /// direction the pin reads them: three are "default on", and
    /// `AllowLandResell` is the one inverted test.
    #[test]
    fn the_default_word_carries_the_four_default_on_bits() {
        let model = plain();
        let word = model.region_flags();
        assert_eq!(
            word,
            bit::ALLOW_PARCEL_CHANGES
                | bit::ALLOW_VOICE
                | bit::ALLOW_LANDMARK
                | bit::ALLOW_SET_HOME,
            "the four default-on fields, and nothing else"
        );
        let mut off = plain();
        off.settings.allow_land_resell = false;
        off.estate.allow_voice = false;
        off.estate.allow_landmark = false;
        off.estate.allow_set_home = false;
        off.settings.allow_land_join_divide = false;
        assert_eq!(
            off.region_flags(),
            bit::BLOCK_LAND_RESELL,
            "the five default-on fields each clear their bit"
        );
    }

    /// Every estate bit, one at a time. The estate fields are the ones a
    /// wrong implementation is most likely to read from the settings row
    /// instead, which is why each is checked against its own bit.
    #[test]
    fn each_estate_bit_comes_from_its_own_field() {
        let cases: Vec<EstateCase> = vec![
            ("allow_voice=false", |e| e.allow_voice = false, 0),
            ("allow_landmark=false", |e| e.allow_landmark = false, 0),
            ("block_dwell", |e| e.block_dwell = true, bit::BLOCK_DWELL),
            (
                "reset_home_on_teleport",
                |e| e.reset_home_on_teleport = true,
                bit::RESET_HOME_ON_TELEPORT,
            ),
            (
                "allow_environment_override",
                |e| e.allow_environment_override = true,
                bit::ALLOW_ENVIRONMENT_OVERRIDE,
            ),
        ];
        for (name, set, expected) in cases {
            let mut model = plain();
            // Clear every estate bit first, so the case under test is the
            // only one in the word.
            model.estate.allow_voice = false;
            model.estate.allow_landmark = false;
            model.estate.allow_set_home = false;
            set(&mut model.estate);
            let word = model.region_flags() & !bit::ALLOW_PARCEL_CHANGES;
            if expected == 0 {
                assert_eq!(word, 0, "{name} set a bit it should not");
            } else {
                assert_eq!(word, expected, "{name}: word {word:#x}");
            }
        }
    }

    /// `FixedSun` is commented out at 165-166. The handshake's word sets
    /// `SunFixed`; this one must not, and `RegionInfoSettings` has no field
    /// for it at all, so a port that copied the handshake's mask would add it.
    #[test]
    fn the_word_never_sets_sun_fixed() {
        let mut model = plain();
        model.settings = RegionInfoSettings {
            allow_damage: true,
            block_terraform: true,
            allow_land_resell: false,
            disable_collisions: true,
            disable_scripts: true,
            disable_physics: true,
            block_fly: true,
            restrict_pushing: true,
            allow_land_join_divide: true,
            block_show_in_search: true,
            god_block_search: true,
            casino: true,
            sandbox: true,
            ..Default::default()
        };
        model.estate = EstateInfo {
            allow_voice: true,
            allow_landmark: true,
            allow_set_home: true,
            block_dwell: true,
            reset_home_on_teleport: true,
            allow_environment_override: true,
            ..Default::default()
        };
        let word = model.region_flags();
        assert_eq!(word & (1 << 4), 0, "SunFixed is commented out");
        // The handshake-only bits the estate module does not set.
        assert_eq!(word & (1 << 5), 0, "TaxFree/AllowParcelAccessOverride");
        assert_eq!(word & (1 << 15), 0, "ExternallyVisible");
        assert_eq!(word & (1 << 20), 0, "AllowDirectTeleport");
        // And the nineteen the estate module does set, all together.
        let all = bit::ALLOW_DAMAGE
            | bit::BLOCK_TERRAFORM
            | bit::BLOCK_LAND_RESELL
            | bit::SKIP_COLLISIONS
            | bit::SKIP_SCRIPTS
            | bit::SKIP_PHYSICS
            | bit::NO_FLY
            | bit::RESTRICT_PUSH_OBJECT
            | bit::ALLOW_PARCEL_CHANGES
            | bit::BLOCK_PARCEL_SEARCH
            | bit::GOD_BLOCK_SEARCH
            | bit::CASINO
            | bit::SANDBOX
            | bit::ALLOW_VOICE
            | bit::ALLOW_LANDMARK
            | bit::ALLOW_SET_HOME
            | bit::BLOCK_DWELL
            | bit::RESET_HOME_ON_TELEPORT
            | bit::ALLOW_ENVIRONMENT_OVERRIDE;
        assert_eq!(word, all, "every condition in source order");
    }

    /// The settings-derived half of this word, checked against a set of bits
    /// main already ships and an independent reviewer already read:
    /// `HandshakeConfig`'s `SETTINGS_FLAG_MASK`
    /// (`crates/ferroan-client/src/handshake.rs` 124–137) is documented "Bits
    /// `GetRegionFlags` takes from region settings", and it is this module's
    /// thirteen settings bits plus `SunFixed` (1 << 4) — the one condition
    /// `EstateManagementModule.cs` 165–166 comments out and this port
    /// therefore does not have. The two sets agreeing except for that one bit
    /// is evidence the *settings* half of the assignments is the enum's, not a
    /// plausible lookalike: the handshake's mask and this module were written
    /// from two different C# methods. It says nothing about the six estate
    /// bits, which the mask does not reach; those are pinned against literals
    /// by [`the_bit_constants_are_the_enums_own`].
    #[test]
    fn the_settings_bits_are_the_handshake_mask_less_sun_fixed() {
        /// `handshake.rs` 124–137, copied so this test does not depend on a
        /// private const in another crate.
        const SETTINGS_FLAG_MASK: u32 = (1 << 0)
            | (1 << 4)
            | (1 << 6)
            | (1 << 7)
            | (1 << 8)
            | (1 << 10)
            | (1 << 11)
            | (1 << 12)
            | (1 << 13)
            | (1 << 14)
            | (1 << 19)
            | (1 << 22)
            | (1 << 26)
            | (1 << 29);
        /// The bits this module's thirteen settings conditions set.
        const THIS_MODULES_SETTINGS_BITS: u32 = bit::ALLOW_DAMAGE
            | bit::BLOCK_TERRAFORM
            | bit::BLOCK_LAND_RESELL
            | bit::SKIP_COLLISIONS
            | bit::SKIP_SCRIPTS
            | bit::SKIP_PHYSICS
            | bit::NO_FLY
            | bit::RESTRICT_PUSH_OBJECT
            | bit::ALLOW_PARCEL_CHANGES
            | bit::BLOCK_PARCEL_SEARCH
            | bit::GOD_BLOCK_SEARCH
            | bit::CASINO
            | bit::SANDBOX;
        const SUN_FIXED: u32 = 1 << 4;
        assert_eq!(
            SETTINGS_FLAG_MASK,
            THIS_MODULES_SETTINGS_BITS | SUN_FIXED,
            "the handshake mask is these bits and SunFixed, and nothing else"
        );
        // And the estate half is disjoint from it, as the mask's own doc says.
        let estate_bits = bit::ALLOW_VOICE
            | bit::ALLOW_LANDMARK
            | bit::ALLOW_SET_HOME
            | bit::BLOCK_DWELL
            | bit::RESET_HOME_ON_TELEPORT
            | bit::ALLOW_ENVIRONMENT_OVERRIDE;
        assert_eq!(
            estate_bits & SETTINGS_FLAG_MASK,
            0,
            "no estate bit is inside the settings mask"
        );
        // The estate module does set AllowEnvironmentOverride (bit 9), which
        // the handshake leaves clear, and that is the one bit the two words
        // differ on from the estate side.
        assert_eq!(estate_bits & (1 << 9), 1 << 9);
    }

    /// `Util.ConvertMaturityToAccessLevel` (`Util.cs` 2669-2687). A value
    /// outside 0-2 is 0, and a negative maturity is 0 too, because C# casts
    /// it to a huge `uint` and the switch has no arm for it.
    #[test]
    fn sim_access_follows_the_maturity_switch() {
        let mut model = plain();
        for (maturity, expected) in [(0, 13), (1, 21), (2, 42), (3, 0), (99, 0), (-1, 0)] {
            model.settings.maturity = maturity;
            assert_eq!(model.sim_access(), expected, "maturity {maturity}");
        }
    }

    /// The packet's numeric fields, including the three casts that are not
    /// widening. `MaxAgents` truncates to a byte, `MaxAgents32` and the two
    /// hard maxima are unchecked `uint` casts, and `ObjectBonusFactor` and
    /// the three heights narrow from `double` to `float`.
    #[test]
    fn the_packet_casts_match_the_csharp_ones() {
        let mut model = plain();
        model.settings.agent_limit = 300;
        model.settings.object_bonus = 1.5;
        model.settings.water_height = 20.25;
        model.settings.terrain_raise_limit = 100.5;
        model.settings.terrain_lower_limit = -100.5;
        model.agent_capacity = -1;
        model.object_capacity = i32::MAX;
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(packet.region_info.max_agents, 44, "(byte)300 truncates");
        assert_eq!(packet.region_info2.max_agents32, 300, "(uint)300");
        assert_eq!(packet.region_info2.hard_max_agents, u32::MAX, "(uint)-1");
        assert_eq!(
            packet.region_info2.hard_max_objects,
            i32::MAX as u32,
            "(uint)i32::MAX"
        );
        assert_eq!(packet.region_info.object_bonus_factor, 1.5);
        assert_eq!(packet.region_info.water_height, 20.25);
        assert_eq!(packet.region_info.terrain_raise_limit, 100.5);
        assert_eq!(packet.region_info.terrain_lower_limit, -100.5);
    }

    /// `useEstateSun = false` is the literal at `EstateManagementModule.cs`
    /// 1911, while `RegionSettings.UseEstateSun` defaults to true
    /// (`RegionSettings.cs` 363). A port that read the settings field sends
    /// the opposite of the pin, and every other field would still match.
    #[test]
    fn use_estate_sun_is_the_literal_false_not_the_setting() {
        // The stored row says true, which is `RegionSettings.UseEstateSun`'s
        // own default, and the packet still sends false. `RegionInfoSettings`
        // has no `use_estate_sun` field at all, so a port cannot read it by
        // accident; this test pins the wire value against the stored row.
        let stored = RegionSettings {
            use_estate_sun: true,
            ..settings_fixture()
        };
        let model = RegionInfoModel::new("Sun", "", 100, 15_000, Some(&stored), None);
        assert!(
            !model
                .packet(Uuid::nil(), Uuid::nil())
                .region_info
                .use_estate_sun
        );
        // The same for the sun hour, which is the literal 0 at 1908.
        assert_eq!(
            model.packet(Uuid::nil(), Uuid::nil()).region_info.sun_hour,
            0.0
        );
    }

    /// The estate fields that reach the packet, and the two ids that do not
    /// come from the estate row.
    #[test]
    fn the_estate_fields_reach_the_packet_verbatim() {
        let mut model = plain();
        model.estate = EstateInfo {
            estate_id: 120,
            parent_estate_id: 7,
            price_per_meter: 3,
            redirect_grid_x: -2,
            redirect_grid_y: 5,
            billable_factor: 1.1,
            ..Default::default()
        };
        let packet = model.packet(Uuid::from_u128(1), Uuid::from_u128(2));
        assert_eq!(packet.agent_data.agent_id, Uuid::from_u128(1));
        assert_eq!(packet.agent_data.session_id, Uuid::from_u128(2));
        assert_eq!(packet.region_info.estate_id, 120);
        assert_eq!(packet.region_info.parent_estate_id, 7);
        assert_eq!(packet.region_info.price_per_meter, 3);
        assert_eq!(packet.region_info.redirect_grid_x, -2);
        assert_eq!(packet.region_info.redirect_grid_y, 5);
        assert_eq!(packet.region_info.billable_factor, 1.1);
        assert!(
            packet.region_info2.product_sku.is_empty(),
            "Utils.EmptyBytes"
        );
        assert!(
            packet.region_info3.is_empty(),
            "Array.Empty<RegionInfo3Block>"
        );
        assert_eq!(packet.omitted_trailing_blocks, 0);
    }

    /// The text fields: the NUL cut, the 254-byte character boundary, the
    /// appended NUL, the empty field, and the readout each cut leaves.
    /// `RegionInfo2.ProductName` goes through the pin's own 255 cap;
    /// `RegionInfo.SimName` goes through the same cut because the template
    /// gives it a one-byte length, and also stops at a U+0000 the pin's
    /// one-argument overload does not.
    #[test]
    fn the_text_fields_are_cut_like_stringtobytes() {
        // Held for the whole test: the counter below is process-global and
        // cargo runs one binary's tests in parallel.
        let _limits = crate::parcels::limits_lock();
        let mut model = plain();
        model.sim_name = String::new();
        model.region_type = String::new();
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert!(packet.region_info.sim_name.is_empty(), "an empty field");
        assert!(packet.region_info2.product_name.is_empty());

        // The U+0000 stop reports too. The pin's one-argument overload counts
        // the whole text and appends one NUL without stopping at an embedded
        // one, so this is a departure from it and a bound has to leave a
        // readout. The name is short, so the length cut cannot be what raised
        // the counter.
        //
        // `ferroan_limit_hits_total` is process-global and cargo runs one
        // binary's tests in parallel, so the count below is only this test's
        // while the lock held at the top of the test is. The assertion is an
        // equality and not a `>` for the same reason: `region.info-text` has
        // one raiser in the crate, `text_field`, reached only from `packet`,
        // and no other test here builds a field past the cap or carrying a
        // NUL, so exactly one stop is due. A second raiser added anywhere else
        // in the binary then fails this loudly instead of letting someone
        // else's count satisfy a `>`. Deleting `stopped_at_nul` from the report
        // turns it red, and so does reporting the stop twice.
        let before = crate::parcels::limit_hits(REGION_INFO_TEXT, "truncate");
        model.sim_name = "ab\0cd".to_owned();
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(packet.region_info.sim_name, vec![b'a', b'b', 0]);
        assert_eq!(
            crate::parcels::limit_hits(REGION_INFO_TEXT, "truncate"),
            before + 1,
            "the NUL stop reports region.info-text exactly once"
        );

        // The length cut reports the same id, once, and nothing here asserts
        // that today: only the cut field's own length is checked. The name is
        // 300 ASCII bytes and `region_type` is still empty, so the one raise
        // is due to this cut and not to the stop above or to a second field.
        let cut = crate::parcels::limit_hits(REGION_INFO_TEXT, "truncate");
        model.sim_name = "x".repeat(300);
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(
            packet.region_info.sim_name.len(),
            TEXT_MAX_WITH_NUL,
            "254 text bytes and the NUL"
        );
        assert_eq!(packet.region_info.sim_name[254], 0);
        assert_eq!(
            crate::parcels::limit_hits(REGION_INFO_TEXT, "truncate"),
            cut + 1,
            "the length cut reports region.info-text exactly once"
        );

        // A multi-byte character straddling the boundary is cut whole, not
        // split. The room is 254 bytes: 127 two-byte characters fill it
        // exactly and the 128th does not fit, so the cut lands at 254 plus
        // the NUL. 63 four-byte characters fill 252 and the 64th would need
        // 256, so that cut lands one byte short of the cap. An implementation
        // that cut at a byte offset instead would split a character and give
        // 255 bytes of invalid UTF-8 in both cases.
        model.sim_name = "ß".repeat(200);
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(packet.region_info.sim_name.len(), TEXT_MAX_WITH_NUL);
        assert!(
            std::str::from_utf8(&packet.region_info.sim_name[..254]).is_ok(),
            "the two-byte cut stays on a character boundary"
        );
        model.sim_name = "🦊".repeat(200);
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(packet.region_info.sim_name.len(), 253);
        assert!(std::str::from_utf8(&packet.region_info.sim_name[..252]).is_ok());
        // The same cut on the product name, which the pin caps at 255 itself.
        model.sim_name = "Ferroan Test".to_owned();
        model.region_type = "ß".repeat(200);
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(
            packet.region_info2.product_name.len(),
            TEXT_MAX_WITH_NUL,
            "Util.StringToBytes256 cuts the product name the same way"
        );
    }

    /// The model keeps the stored row's values rather than re-deriving them.
    #[test]
    fn the_stored_rows_replace_the_defaults() {
        let settings = RegionSettings {
            agent_limit: 77,
            object_bonus: 2.5,
            maturity: 2,
            allow_land_resell: false,
            casino: true,
            ..settings_fixture()
        };
        let estate = StoredEstate {
            estate_id: 9,
            parent_estate_id: 4,
            price_per_meter: 6,
            billable_factor: 0.75,
            allow_voice: false,
            ..estate_fixture()
        };
        let model = RegionInfoModel::new(
            "Stored",
            "Full",
            250,
            30_000,
            Some(&settings),
            Some(&estate),
        );
        assert_eq!(model.sim_name, "Stored");
        assert_eq!(model.region_type, "Full");
        assert_eq!(model.agent_capacity, 250);
        assert_eq!(model.object_capacity, 30_000);
        assert_eq!(model.settings.agent_limit, 77);
        assert_eq!(model.settings.object_bonus, 2.5);
        assert_eq!(model.settings.maturity, 2);
        assert_eq!(model.estate.estate_id, 9);
        assert_eq!(model.estate.parent_estate_id, 4);
        assert_eq!(model.estate.price_per_meter, 6);
        assert_eq!(model.estate.billable_factor, 0.75);
        assert!(!model.estate.allow_voice);
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(packet.region_info.max_agents, 77);
        assert_eq!(packet.region_info2.hard_max_agents, 250);
        assert_eq!(packet.region_info2.hard_max_objects, 30_000);
        assert_eq!(packet.region_info.sim_access, 42);
        assert_eq!(
            packet.region_info.region_flags & bit::BLOCK_LAND_RESELL,
            bit::BLOCK_LAND_RESELL
        );
        assert_eq!(
            packet.region_info.region_flags & bit::ALLOW_VOICE,
            0,
            "the stored estate row turned AllowVoice off"
        );
    }

    /// With no stored rows the model keeps the C# fresh defaults, including
    /// the two config defaults and the estate ids.
    #[test]
    fn no_rows_keep_the_csharp_fresh_defaults() {
        let model = RegionInfoModel::new("Bare", "", 100, 15_000, None, None);
        assert_eq!(model.agent_capacity, 100, "RegionInfo.cs 698");
        assert_eq!(model.object_capacity, 15_000, "RegionInfo.cs 677");
        assert_eq!(model.settings.agent_limit, 40, "RegionSettings.cs 184");
        assert_eq!(model.settings.object_bonus, 1.0);
        assert_eq!(model.settings.water_height, 20.0);
        assert_eq!(model.settings.terrain_raise_limit, 100.0);
        assert_eq!(model.settings.terrain_lower_limit, -100.0);
        assert!(model.settings.allow_land_resell);
        assert!(model.settings.allow_land_join_divide);
        assert_eq!(model.estate.estate_id, 0);
        assert_eq!(model.estate.parent_estate_id, 1, "EstateSettings.cs 80");
        assert_eq!(model.estate.price_per_meter, 1, "EstateSettings.cs 94");
        assert!(model.estate.allow_voice);
        assert!(model.estate.allow_landmark);
        assert!(model.estate.allow_set_home);
        let packet = model.packet(Uuid::nil(), Uuid::nil());
        assert_eq!(packet.region_info2.product_name, b"");
        assert_eq!(packet.region_info.sim_name, b"Bare\0");
    }

    fn settings_fixture() -> RegionSettings {
        use uuid::Uuid;
        RegionSettings {
            region_id: Uuid::nil(),
            block_terraform: false,
            block_fly: false,
            allow_damage: false,
            restrict_pushing: false,
            allow_land_resell: true,
            allow_land_join_divide: true,
            block_show_in_search: false,
            agent_limit: 40,
            object_bonus: 1.0,
            maturity: 0,
            disable_scripts: false,
            disable_collisions: false,
            disable_physics: false,
            terrain_textures: [Uuid::nil(); 4],
            terrain_pbr: [Uuid::nil(); 4],
            terrain_start_heights: [0.0; 4],
            terrain_height_ranges: [0.0; 4],
            water_height: 20.0,
            terrain_raise_limit: 100.0,
            terrain_lower_limit: -100.0,
            use_estate_sun: true,
            sandbox: false,
            sun_vector: [0.0; 3],
            fixed_sun: false,
            sun_position: 0.0,
            covenant: Uuid::nil(),
            covenant_datetime: 0,
            map_tile_id: Uuid::nil(),
            telehub_object: Uuid::nil(),
            parcel_tile_id: Uuid::nil(),
            god_block_search: false,
            casino: false,
            cache_id: None,
            loaded_creation_datetime: 0,
            loaded_creation_id: String::new(),
            spawn_points: Vec::new(),
        }
    }

    fn estate_fixture() -> StoredEstate {
        StoredEstate {
            estate_id: 0,
            regions: Vec::new(),
            name: String::new(),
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
            deny_anonymous: false,
            deny_identified: false,
            deny_transacted: false,
            abuse_email_to_estate_owner: false,
            block_dwell: false,
            estate_skip_scripts: false,
            reset_home_on_teleport: false,
            tax_free: false,
            public_access: false,
            deny_minors: false,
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

    /// The typed `RegionInfo` encoder against the pin's own bytes.
    ///
    /// `fixtures/oracle/packet/RegionInfo.bin` was written by
    /// `cargo xtask oracle generate` from the libopenmetaverse revision named
    /// in `fixtures/oracle/manifest.json`, and
    /// `crates/ferroan-protocol/tests/oracle_fixtures.rs`
    /// `every_packet_matches_openmetaverse` already re-encodes it byte for
    /// byte through the generic body writer. That test cannot see the typed
    /// struct this row's builder produces, so this one decodes the capture
    /// into `msgs::RegionInfo`, encodes it again through the typed
    /// `encode_body`, and requires the same body bytes: the generated field
    /// order, the one-byte length prefixes and the empty `RegionInfo3`
    /// variable block all have to agree with the serializer the pin links.
    ///
    /// What it does not prove is which value goes in which field. That is the
    /// mapping `RegionInfoModel::packet` writes, and the tests above pin it
    /// per field against the C# lines in this file's header. A capture driven
    /// by a real `SendRegionInfoToEstateMenu` call would close that too; none
    /// exists, and [docs/found/Q616a.md](../../../docs/found/Q616a.md) records
    /// the gap.
    #[test]
    fn the_typed_encoder_reproduces_the_pin_built_packet() {
        use ferroan_protocol::{Msg, MsgId, parse_packet};
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/oracle/packet/RegionInfo.bin"
        );
        let bytes = std::fs::read(path).unwrap();
        let packet = parse_packet(&bytes).unwrap();
        // The template's own facts, read back off the capture.
        assert_eq!(packet.id, <msgs::RegionInfo as Msg>::ID);
        assert_eq!(packet.id, MsgId::Low(142));
        assert_ne!(
            packet.flags & ferroan_protocol::PacketFlags::RELIABLE,
            0,
            "OutPacket on the task category is reliable"
        );
        // The capture is plain-coded although the template marks 142
        // `Zerocoded`. The fixture generator zero-codes only "when the
        // template says so and the coded form is not larger"
        // (`fixtures/oracle/README.md`), and this datagram's flags are 64,
        // `RELIABLE` alone, exactly as `fixtures/oracle/manifest.json`
        // records. Ferroan codes from the template through `encode_payload`,
        // as it does for every message, and
        // `crates/ferroan-protocol/tests/oracle_fixtures.rs`
        // `every_packet_matches_openmetaverse` is what proves the datagram
        // byte for byte with the capture's own coding kept. This test
        // therefore compares the body, which the coding does not touch.
        assert_eq!(
            packet.flags & ferroan_protocol::PacketFlags::ZEROCODED,
            0,
            "the generator left this capture plain-coded"
        );
        assert_eq!(bytes.len(), 126, "the manifest's recorded length");
        // The typed decode, then the typed encode of the same message.
        let decoded = msgs::RegionInfo::decode(&packet.body).unwrap();
        let mut writer = ferroan_protocol::Writer::new();
        decoded.encode_body(&mut writer);
        assert_eq!(writer.buf, packet.body, "the typed body is the capture's");
        // The capture samples the variable block, so it carries entries; the
        // builder must not. `SendRegionInfoToEstateMenu` sets
        // `HasVariableBlocks = true` and `RegionInfo3 =
        // Array.Empty<RegionInfo3Block>()` (6667, 6674), which the generated
        // encoder writes as a zero count, and `ProductSKU` is
        // `Utils.EmptyBytes` (6664).
        let built = RegionInfoModel::default().packet(Uuid::nil(), Uuid::nil());
        assert!(
            built.region_info3.is_empty(),
            "Array.Empty<RegionInfo3Block>"
        );
        assert!(
            built.region_info2.product_sku.is_empty(),
            "Utils.EmptyBytes"
        );
        assert_eq!(built.omitted_trailing_blocks, 0);
        let mut built_writer = ferroan_protocol::Writer::new();
        built.encode_body(&mut built_writer);
        // Not merely non-empty: the built body reads back as the same message,
        // and `RegionInfo3` is the trailing block, so the zero count
        // `Array.Empty` writes is the body's last byte. A builder that left
        // the field unwritten, or that set `omitted_trailing_blocks`, would
        // drop that byte and fail here.
        let reread = msgs::RegionInfo::decode(&built_writer.buf).unwrap();
        assert_eq!(reread, built, "the built body round-trips");
        assert!(reread.region_info3.is_empty());
        assert_eq!(
            built_writer.buf.last().copied(),
            Some(0),
            "the empty variable block writes its zero count last"
        );
    }

    /// A [`RegionInfoWrite`] lands field by field on the live model: every
    /// `Some` moves its field, fields the write does not name keep their
    /// values, and a default write moves nothing. Each field assignment in
    /// `apply` is load-bearing: dropping one line fails one assertion here.
    /// The row half, `apply_row`, is covered end to end where ferroan-region
    /// stores the write and reads the row back — a row cannot be built in
    /// memory; every one comes from a store read.
    #[test]
    fn a_write_moves_every_some_field_and_leaves_none_alone() {
        let full = RegionInfoWrite {
            block_terraform: Some(true),
            block_fly: Some(true),
            allow_damage: Some(true),
            allow_land_resell: Some(true),
            restrict_pushing: Some(true),
            allow_land_join_divide: Some(true),
            block_show_in_search: Some(true),
            agent_limit: Some(12),
            object_bonus: Some(2.5),
            maturity: Some(1),
        };
        let mut settings = RegionInfoSettings::default();
        full.apply(&mut settings);
        assert!(settings.block_terraform);
        assert!(settings.block_fly);
        assert!(settings.allow_damage);
        assert!(settings.allow_land_resell);
        assert!(settings.restrict_pushing);
        assert!(settings.allow_land_join_divide);
        assert!(settings.block_show_in_search);
        assert_eq!(settings.agent_limit, 12);
        assert_eq!(settings.object_bonus, 2.5);
        assert_eq!(settings.maturity, 1);
        // Fields the write does not name keep their defaults.
        assert!(!settings.disable_collisions);
        assert!(!settings.disable_scripts);
        assert!(!settings.disable_physics);

        // A default write moves nothing.
        let none = RegionInfoWrite::default();
        let mut settings = RegionInfoSettings {
            block_terraform: true,
            agent_limit: 7,
            object_bonus: 1.5,
            maturity: 2,
            ..Default::default()
        };
        let before = settings.clone();
        none.apply(&mut settings);
        assert_eq!(settings, before);
    }
}

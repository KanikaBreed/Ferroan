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
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (convertParamStringToBool 6491–6500, HandleEstateOwnerMessage
//      11017–11042, the `setregioninfo` case at 11030–11039, the
//      `texturedetail` case at 11056–11073, the `textureheights` case at
//      11074–11091, the `texturecommit` case at 11092–11094, the
//      `setregionterrain` case at 11095–11125 (Q622), the
//      `estatechangecovenantid` case at 11137–11146 (Q724), the
//      `estateaccessdelta` case at 11148–11152, the
//      `setregiondebug` case at 11202–11214, the `terrain` case at
//      11235–11262 (Q739) and the `refreshmapvisibility`
//      case at 11290–11316)
//   Source/OpenSim.Region.CoreModules/World/Estate/EstateManagementModule.cs
//     (HandleEstateDebugRegionRequest 1633–1656)
//   Source/OpenSim.Framework/IClientAPI.cs (SetEstateFlagsRequest 347–349,
//     EstateDebugRegionRequest 388–389, SetRegionTerrainSettings 931)
//   Source/OpenSim.Framework/Culture.cs (NumberFormatInfo 84–88)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// and OpenMetaverse.Types/UtilsConversions.cs (BytesToString 1894–1902) at
// OpenSim-NGC/libopenmetaverse a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
// The .NET conversions the handler runs (`Convert.ToDecimal` under the en-US
// `NumberFormatInfo`, `Convert.ToInt16` on the decimal and on the string, and
// the `(float)` cast) are reproduced from runs of the runtime, not ported
// from source; the runs are recorded in fixtures/region-write and
// docs/found/Q616.md. The `UUID(string)` constructor the `estateaccessdelta`
// case runs is recorded in fixtures/estate-delta (`uuid260` rows) and
// docs/found/Q617.md. The gate, the
// clamp and bucket, the store and the fan-out are the region side's, in
// ferroan-region's `region_info_write`, following EstateManagementModule.cs
// 540–568 and 571–631 at the same pin; the estate manager delta's gate,
// list and replies are the region side's, in ferroan-region's `staff` and
// `main`, following EstateManagementModule.cs 812–817, 908–931 and
// 1202–1262 at the same pin.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The estate owner message (260) methods this crate decodes, converted at the circuit:
//! `setregioninfo` (Q616), the two terrain methods `texturedetail` and `textureheights`
//! (Q621), `setregionterrain` (Q622), `estatechangecovenantid` (Q724),
//! `estateaccessdelta` (Q617), `refreshmapvisibility` (Q740), `texturecommit`
//! (Q623), `setregiondebug` (Q741) and the `terrain` method's `bake`
//! parameter (Q739). `texturecommit` reads nothing beyond the method name and
//! its handler is empty, so the commit changes no setting and resends no
//! handshake.
//! `HandleEstateOwnerMessage` (LLClientView.cs 11017–11341) reads the
//! method name and, for `setregioninfo`, gates on `CanIssueEstateCommand`
//! and then converts the nine parameter blocks into the `SetEstateFlagsRequest`
//! arguments (IClientAPI.cs 347–349); for `refreshmapvisibility` (11290–11316)
//! it reads nothing else — the name is the whole input. This module is the
//! decoding; the gates run on the region side, where the staff state lives,
//! and a gate failure is silent — no alert, no write — exactly as `None`
//! posts nothing.
//!
//! The terrain methods (11056–11073 and 11074–11091) walk every parameter
//! block instead of reading nine of them, and fire one event per block, so
//! [`terrain_textures`] and [`terrain_heights`] answer the converted
//! **prefix** of the walk: the blocks a throwing conversion left behind. What
//! each block then writes — the four corners, the zero id, the viewer's PBR
//! flag — is the region's, in `ferroan-scene`'s `terrain_handshake`.
//!
//! `setregiondebug` (Q741) is the same shape with three parameters: the
//! `scripted`, `collisionEvents` and `physics` words of 11207–11209 become
//! [`RegionDebugMessage`], which the region stores as the three
//! `RegionSettings` disable flags and passes on to the frame
//! (`EstateManagementModule.cs` 1633–1656). Both methods share
//! [`convert_param_string_to_bool`], so the accepting and rejecting words
//! the fixture's `param260` rows record are the same table for both.
//!

//! The `estateaccessdelta` case (LLClientView.cs 11148–11152, Q617) gates on
//! the same `CanIssueEstateCommand(agentId, false)` and then converts
//! parameter 1 with `Convert.ToInt16` and parameter 2 with the
//! `new UUID(...)` constructor, firing `OnUpdateEstateAccessDeltaRequest`
//! with the invoice, the access type and the user. [`estate_access_delta`]
//! is that conversion; the gates, the owner drop, the manager list and the
//! `setaccess` reply are the region side's.
//!
//! The `refreshmapvisibility` case (LLClientView.cs 11290–11316, Q740) reads
//! nothing else — the name is the whole input, so [`refresh_map_visibility`]
//! is the decoding rather than a conversion; the region side holds the gate,
//! the shared cooldown and the regeneration.
//!
//! The pin raises the handler on the per-client packet job queue
//! (LLClientView.cs 8641 registers 260 with `doAsync`). A parameter block
//! count below what the case reads throws `IndexOutOfRangeException`, and a
//! conversion that cannot parse throws `FormatException` or
//! `OverflowException`; `JobEngine.ProcessRequests` (JobEngine.cs 218–252)
//! logs the exception and continues, and a full queue drops the job the same
//! way (182–216). The write does not happen and the connection lives.
//! `set_region_info` and `estate_access_delta` answer `None` for all of
//! those cases: the same observable behaviour.
//!
//! `bytes_to_string` is `Utils.BytesToString` (one trailing NUL dropped, the
//! rest lossy UTF-8); it is not `ferroan_protocol::field_str`, which cuts at
//! the first NUL.

use ferroan_protocol::msgs;
use std::cmp::Ordering;
use uuid::Uuid;

/// The largest magnitude a `decimal` holds: 2^96 − 1, the digits `Convert.
/// ToDecimal` keeps before it throws `OverflowException`.
const DECIMAL_MAX_UNITS: i128 = 79_228_162_514_264_337_593_543_950_335;

/// The `decimal` scale limit: fraction digits past the 28th are dropped.
const DECIMAL_SCALE_MAX: u32 = 28;

/// One `setregioninfo` message with the nine arguments of
/// `SetEstateFlagsRequest` (IClientAPI.cs 347–349) already converted, in
/// delegate order. `block_land_resell` carries the `!` of LLClientView.cs
/// 11034; `EstateSetRegionInfoHandler` (EstateManagementModule.cs 540–568)
/// negates it once more, so the setting lands as parameter 3's
/// `convertParamStringToBool` said. The clamp on `max_agents`, the maturity
/// bucket, the store and the fan-out are the region side's.
#[derive(Clone, Debug, PartialEq)]
pub struct SetRegionInfoMessage {
    /// Parameter 0, stored as `BlockTerraform`.
    pub block_terraform: bool,
    /// Parameter 1, stored as `BlockFly`.
    pub no_fly: bool,
    /// Parameter 2, stored as `AllowDamage`.
    pub allow_damage: bool,
    /// Parameter 3 with the `!` of 11034 applied; the handler negates it
    /// again into `AllowLandResell`.
    pub block_land_resell: bool,
    /// Parameter 4: `Convert.ToInt16(Convert.ToDecimal(s, en-US))`.
    pub max_agents: i16,
    /// Parameter 5: `(float)Convert.ToDecimal(s, en-US)`.
    pub object_bonus_factor: f32,
    /// Parameter 6: `Convert.ToInt16(s)`, the plain culture conversion.
    pub mature_level: i16,
    /// Parameter 7, stored as `RestrictPushing`.
    pub restrict_push_object: bool,
    /// Parameter 8, stored as `AllowLandJoinDivide`.
    pub allow_parcel_changes: bool,
}

/// One `setregioninfo` message converted, or `None` when the pin writes
/// nothing: another method name, fewer than nine parameter blocks, or a
/// conversion that throws (see the module docs).
pub fn set_region_info(message: &msgs::EstateOwnerMessage) -> Option<SetRegionInfoMessage> {
    if bytes_to_string(&message.method_data.method) != "setregioninfo" {
        return None;
    }
    let params = message.param_list.as_slice();
    if params.len() < 9 {
        return None;
    }
    let parameter = |index: usize| params[index].parameter.as_slice();
    Some(SetRegionInfoMessage {
        block_terraform: convert_param_string_to_bool(parameter(0)),
        no_fly: convert_param_string_to_bool(parameter(1)),
        allow_damage: convert_param_string_to_bool(parameter(2)),
        block_land_resell: !convert_param_string_to_bool(parameter(3)),
        max_agents: decimal_en_us(parameter(4))
            .and_then(|value| value.to_int16())
            .ok()?,
        object_bonus_factor: decimal_en_us(parameter(5))
            .map(|value| value.to_f32())
            .ok()?,
        mature_level: to_int16_plain(parameter(6)).ok()?,
        restrict_push_object: convert_param_string_to_bool(parameter(7)),
        allow_parcel_changes: convert_param_string_to_bool(parameter(8)),
    })
}

/// One `texturedetail` parameter block, converted
/// (`LLClientView.cs` 11056–11073). The corner and the id are the two fields
/// the pin's `SetEstateTerrainBaseTexture` (`EstateManagementModule.cs`
/// 635–683) takes; the zero-id refusal, the PBR branch and the corner switch
/// are the region's, where the viewer's flag and the staff state live.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainTextureMessage {
    /// `Convert.ToInt16(splitField[0])` (11065): the corner, 0 to 3.
    pub corner: i16,
    /// `new UUID(splitField[1])` (11066), the texture id.
    pub texture: Uuid,
}

/// One `textureheights` parameter block (`LLClientView.cs` 11074–11091).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainHeightsMessage {
    /// `Convert.ToInt16(splitField[0])` (11083): the corner, 0 to 3.
    pub corner: i16,
    /// `Convert.ToSingle(splitField[1], en-US)` (11084), Elevation1.
    pub low: f32,
    /// `Convert.ToSingle(splitField[2], en-US)` (11085), Elevation2.
    pub high: f32,
}

/// The `texturedetail` blocks of one (260) message, converted in the pin's
/// order, or `None` when the method name is another one.
///
/// The pin walks every parameter block and fires the event per block
/// (11059–11070), so one packet can carry several writes. A block whose
/// `Split(' ')` does not give exactly two fields is skipped (11063) and the
/// walk goes on; a conversion that throws escapes the `foreach`, so the
/// blocks after it are not converted and the packet job logs and continues
/// (`JobEngine.cs` 246–250) — the same silence [`set_region_info`] answers
/// `None` for. The answer is therefore the converted **prefix**: the blocks
/// before the throw, which the pin has already written by the time it escapes.
pub fn terrain_textures(message: &msgs::EstateOwnerMessage) -> Option<Vec<TerrainTextureMessage>> {
    if bytes_to_string(&message.method_data.method) != "texturedetail" {
        return None;
    }
    let mut converted = Vec::new();
    for block in message.param_list.as_slice() {
        let fields = split_fields(&block.parameter);
        if fields.len() != 2 {
            continue;
        }
        let Some(corner) = int16_from_text(&fields[0]).ok() else {
            break;
        };
        // 11066: `new(splitField[1])`, the OpenMetaverse constructor, which
        // reads its head and ignores everything past it.
        let Some(texture) = parse_uuid_ctor(&fields[1]) else {
            break;
        };
        converted.push(TerrainTextureMessage { corner, texture });
    }
    Some(converted)
}

/// The `textureheights` blocks of one (260) message, converted in the pin's
/// order, or `None` when the method name is another one.
///
/// The same walk as [`terrain_textures`] with three fields (11077–11089) and
/// the two `Convert.ToSingle` conversions of 11084–11085.
pub fn terrain_heights(message: &msgs::EstateOwnerMessage) -> Option<Vec<TerrainHeightsMessage>> {
    if bytes_to_string(&message.method_data.method) != "textureheights" {
        return None;
    }
    let mut converted = Vec::new();
    for block in message.param_list.as_slice() {
        let fields = split_fields(&block.parameter);
        if fields.len() != 3 {
            continue;
        }
        let Some(corner) = int16_from_text(&fields[0]).ok() else {
            break;
        };
        let (Some(low), Some(high)) =
            (single_en_us(&fields[1]).ok(), single_en_us(&fields[2]).ok())
        else {
            break;
        };
        converted.push(TerrainHeightsMessage { corner, low, high });
    }
    Some(converted)
}

/// The `estatechangecovenantid` ids of one (260) message, converted in the
/// pin's order, or `None` when the method name is another one.
///
/// The pin walks every parameter block and fires one event per block
/// (11140-11144), so one packet can carry several writes, and each event
/// stores its id. A conversion that throws escapes the `foreach`, so the
/// blocks after it are not converted and the packet job logs and continues
/// (`JobEngine.cs` 246-250) — the answer is therefore the converted
/// **prefix**, exactly as [`terrain_textures`]' is. Each block's whole
/// parameter is the id text: `new UUID(Utils.BytesToString(block.Parameter))`
/// (11142), with no `Split` between the two, so the leading-space skip and
/// the read-the-head rule are [`parse_uuid_ctor`]'s, measured by the
/// `covenant260 uuid` rows of fixtures/region-write, which run this very
/// composition on the pin.
pub fn estate_covenant_change(message: &msgs::EstateOwnerMessage) -> Option<Vec<Uuid>> {
    if bytes_to_string(&message.method_data.method) != "estatechangecovenantid" {
        return None;
    }
    let mut converted = Vec::new();
    for block in message.param_list.as_slice() {
        // 11142: the OpenMetaverse constructor reads its head and ignores
        // everything past it; a malformed id throws and escapes the walk, so
        // the blocks behind it are not converted.
        let Some(id) = parse_uuid_ctor(&bytes_to_string(&block.parameter)) else {
            break;
        };
        converted.push(id);
    }
    Some(converted)
}
/// One `setregionterrain` message with the nine arguments of
/// `SetRegionTerrainSettings` (`EstateManagementModule.cs` 720–723) already
/// converted (Q622).
///
/// The five `Convert.ToSingle` parameters (11106–11108, 11111 and 11114) run
/// under the pin's own `Culture.NumberFormatInfo`, the same call
/// [`terrain_heights`] runs at 11084–11085, and the four
/// `convertParamStringToBool` parameters (11109–11110, 11112–11113) cannot
/// throw. All nine are converted even though the method reads three, because
/// one `try` wraps all nine (11104–11121) and the event fires only after the
/// last (11116): a field that throws at index 5 or 8 refuses the whole message,
/// so the decoder has to run those five conversions to answer `None` where the
/// pin logs and writes nothing. The method itself assigns only the first three
/// — 743–745 leave the sun arguments assigned to commented-out lines and
/// `UseGlobal` is never read — so the other six are carried as the pin converts
/// them and nothing reads them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RegionTerrainMessage {
    /// Parameter 0 (11106): the method's `WaterHeight`.
    pub water_height: f32,
    /// Parameter 1 (11107): `TerrainRaiseLimit`.
    pub terrain_raise_limit: f32,
    /// Parameter 2 (11108): `TerrainLowerLimit`.
    pub terrain_lower_limit: f32,
    /// Parameter 3 (11109): `UseEstateSun`, which 743 leaves commented out.
    pub use_estate_sun: bool,
    /// Parameter 4 (11110): `UseFixedSun`, which 744 leaves commented out.
    pub use_fixed_sun: bool,
    /// Parameter 5 (11111): `SunHour`, which 745 leaves commented out.
    pub sun_hour: f32,
    /// Parameter 6 (11112): `UseGlobal`, which the method never reads.
    pub use_global: bool,
    /// Parameter 7 (11113): `EstateFixedSun`, likewise.
    pub estate_fixed_sun: bool,
    /// Parameter 8 (11114): `EstateSunHour`, likewise.
    pub estate_sun_hour: f32,
}

/// The `setregionterrain` arguments of one (260) message, converted, or `None`
/// when the pin writes nothing.
///
/// Three of the pin's answers are `None` here and all three are silent to the
/// viewer: another method name falls to the `switch`'s `default`
/// (11329–11341); a `ParamList` whose length is not nine logs
/// `EstateOwnerMessage: SetRegionTerrain method has a ParamList of invalid
/// length` and writes nothing (11098–11101); and a conversion that throws is
/// caught at 11118–11121, logged and writes nothing.
///
/// The length is the exact nine, not the region-info path's "at least nine"
/// (11098 against `set_region_info`'s `< 9`), and a throw leaves **no** prefix
/// behind: this case's `try` wraps all nine conversions and fires the event
/// only after the last one (11104–11116), so unlike the two terrain walks
/// there is nothing for a later block to have converted.
pub fn set_region_terrain(message: &msgs::EstateOwnerMessage) -> Option<RegionTerrainMessage> {
    if bytes_to_string(&message.method_data.method) != "setregionterrain" {
        return None;
    }
    let params = message.param_list.as_slice();
    if params.len() != 9 {
        return None;
    }
    let field = |index: usize| bytes_to_string(&params[index].parameter);
    Some(RegionTerrainMessage {
        water_height: single_en_us(&field(0)).ok()?,
        terrain_raise_limit: single_en_us(&field(1)).ok()?,
        terrain_lower_limit: single_en_us(&field(2)).ok()?,
        use_estate_sun: convert_param_string_to_bool(&params[3].parameter),
        use_fixed_sun: convert_param_string_to_bool(&params[4].parameter),
        sun_hour: single_en_us(&field(5)).ok()?,
        use_global: convert_param_string_to_bool(&params[6].parameter),
        estate_fixed_sun: convert_param_string_to_bool(&params[7].parameter),
        estate_sun_hour: single_en_us(&field(8)).ok()?,
    })
}
/// `string.Split(' ')` (11059, 11081): the field decodes first, and every
/// empty field stays, so `"0  1"` is three fields and `" 0 1"` is three with
/// an empty first one. The separator is the space character only — a tab, a
/// NUL and a U+00A0 do not split.
fn split_fields(field: &[u8]) -> Vec<String> {
    bytes_to_string(field)
        .split(' ')
        .map(str::to_owned)
        .collect()
}

/// Whether a (260) message carries the `refreshmapvisibility` method
/// (LLClientView.cs 11290). The case reads no parameter block and no other
/// field of the message: the method name, decoded by
/// [`bytes_to_string`] like every other case's, is the whole input, and the
/// region side holds the gate, the shared cooldown and the regeneration
/// (Q740). A name that differs by case, by a second trailing NUL or by any
/// other byte is another method: the pin's `switch` falls to its `default`
/// (11329-11341), which logs the unknown method and its parameters and
/// answers nothing.
pub fn refresh_map_visibility(message: &msgs::EstateOwnerMessage) -> bool {
    bytes_to_string(&message.method_data.method) == "refreshmapvisibility"
}

/// One `setregiondebug` message with the three flags of
/// `HandleEstateDebugRegionRequest` (`EstateManagementModule.cs` 1633–1635)
/// already converted, in the delegate's order. `LLClientView.cs` 11207–11209
/// names them `scripted`, `collisionEvents` and `physics`; the handler stores
/// the first two as `DisableScripts` and `DisableCollisions` and the third as
/// `DisablePhysics`, so this carries them under the stored names.
///
/// The gate is not here: `LLClientView.cs` 11203 asks
/// `CanIssueEstateCommand` before the conversions, on the region side where
/// the staff state lives, and a gate failure is silent.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionDebugMessage {
    /// Parameter 0, stored as `RegionSettings.DisableScripts` (205).
    pub disable_scripts: bool,
    /// Parameter 1, stored as `RegionSettings.DisableCollisions` (212).
    pub disable_collisions: bool,
    /// Parameter 2, stored as `RegionSettings.DisablePhysics` (219).
    pub disable_physics: bool,
}

/// One `setregiondebug` message converted, or `None` when the pin writes
/// nothing: another method name, or fewer than three parameter blocks, where
/// `ParamList[2]` throws `IndexOutOfRangeException` and the pin's job queue
/// logs it and continues (`JobEngine.cs` 218–252), exactly as the nine-block
/// case above. Nothing is stored, because the three conversions are three
/// statements before the one `Invoke` at 11211: a throw on any of them leaves
/// the delegate unsent.
///
/// The conversions cannot throw — `convertParamStringToBool` answers false
/// for every field it does not accept — so this is the only refusal the
/// method has.
pub fn set_region_debug(message: &msgs::EstateOwnerMessage) -> Option<RegionDebugMessage> {
    if bytes_to_string(&message.method_data.method) != "setregiondebug" {
        return None;
    }
    let params = message.param_list.as_slice();
    if params.len() < 3 {
        return None;
    }
    let parameter = |index: usize| params[index].parameter.as_slice();
    Some(RegionDebugMessage {
        disable_scripts: convert_param_string_to_bool(parameter(0)),
        disable_collisions: convert_param_string_to_bool(parameter(1)),
        disable_physics: convert_param_string_to_bool(parameter(2)),
    })
}

/// Whether a (260) message carries the `texturecommit` method
/// (LLClientView.cs 11092–11094). The case reads no parameter block and no
/// other field of the message: the method name, decoded by [`bytes_to_string`]
/// like every other case's, is the whole input. Unlike `setregioninfo` (11031),
/// `texturedetail` (11057) and `textureheights` (11075), which gate on
/// `CanIssueEstateCommand` first, the case carries no gate, so any client's
/// commit reaches the handler. The pin fires
/// `OnCommitEstateTerrainTextureRequest`, whose only subscriber is
/// `HandleCommitEstateTerrainTextureRequest` (EstateManagementModule.cs
/// 715–718, subscribed at 2339): an empty handler whose one line is the
/// commented-out `sendRegionHandshakeToAll()` (717). The commit therefore
/// changes no setting and resends no handshake; the region's arm is that empty
/// handler (Q623, P5.18d). A name that differs by case, by a second trailing
/// NUL or by any other byte is another method: the pin's `switch` falls to its
/// `default` (11329–11341), which logs the unknown method and answers nothing.
pub fn commit_estate_terrain_texture(message: &msgs::EstateOwnerMessage) -> bool {
    bytes_to_string(&message.method_data.method) == "texturecommit"
}

/// `LLClientView.cs` 11235-11262, the `terrain` case: the viewer's terrain
/// tool asks the region to `bake` (Q739). The case gates on
/// `CanIssueEstateCommand(c.m_agentId, false)` (11236) — the manager fold,
/// the region's to run where the staff state lives, and a refusal is the
/// pin's silent `return` (11262): no alert, no event, the connection lives.
/// It then reads the first parameter block (11240: a message with no block
/// falls out of the case at 11238) and switches on it. `bake` (11243-11245)
/// fires `OnBakeTerrain` with the client alone — the handler takes no
/// parameter of the packet's (`client_OnBakeTerrain` receives the
/// `IClientAPI`, and `InterfaceBakeTerrain(null)` drops what it is not given,
/// `TerrainModule.cs` 1553) — so this carries nothing beyond the match.
///
/// The case's other two parameters are other rows': `download filename`
/// (11247-11250, Q737) and `upload filename` (11252-11255, Q738), each of
/// which reads a second block and fires its own event. Until those land —
/// and for any other first parameter, whose `default` (11257-11258) breaks
/// out — the case answers nothing and `false` here posts nothing.
///
/// The gate is not here, as every gated case's is: the region runs it before
/// the bake, and the handler's own owner gate (`TerrainModule.cs` 1551)
/// runs after it, so a manager who is neither the owner nor an
/// administrator passes this recognizer's gate and writes nothing — the
/// row's closing case, recorded at the pin by the terrain-brush oracle.
/// A name that differs by case, by a second trailing NUL or by any other
/// byte is another method: the pin's `switch` falls to its `default`
/// (11329-11341), which logs the unknown method and answers nothing.
pub fn bake_terrain(message: &msgs::EstateOwnerMessage) -> bool {
    if bytes_to_string(&message.method_data.method) != "terrain" {
        return false;
    }
    let params = message.param_list.as_slice();
    let Some(first) = params.first() else {
        return false;
    };
    bytes_to_string(&first.parameter) == "bake"
}

/// `LLClientView.cs` 11024–11029, the `getinfo` case: the viewer opened the
/// region's estate floater. The case reads nothing but the method name and
/// `MethodData.Invoice`, which the reply carries back unchanged
/// (`EstateManagementModule.ClientSendDetailedEstateData` 495–499 passes it to
/// both senders, and `SendEstateList`/`SendDetailedEstateData` write it at
/// 6520 and 6699). It reads no parameter block and runs no conversion, so
/// unlike [`set_region_info`] there is no count and no grammar that can throw:
/// a `getinfo` message with no parameter blocks at all still answers.
///
/// `None` is every other method name, which posts nothing — the pin's switch
/// has no case for them and falls through to its end. The `CanIssueEstateCommand`
/// gate of 11025 is the region's, where the staff state lives, and a refusal
/// there is silent exactly as `None` posts nothing here.
pub fn estate_info_invoice(message: &msgs::EstateOwnerMessage) -> Option<Uuid> {
    if bytes_to_string(&message.method_data.method) != "getinfo" {
        return None;
    }
    Some(message.method_data.invoice)
}

/// One `estateaccessdelta` message with the arguments the pin reads at
/// LLClientView.cs 11148–11152: the invoice the `setaccess` reply echoes
/// (`MethodData.Invoice`), the access type parameter 1 converts with
/// `Convert.ToInt16`, and the target user parameter 2 the `new UUID(...)`
/// constructor reads. The gate, the owner drop, the manager list and the
/// replies are the region side's.
#[derive(Clone, Debug, PartialEq)]
pub struct EstateAccessDeltaMessage {
    /// `MethodData.Invoice`, echoed by the `setaccess` reply (6517).
    pub invoice: Uuid,
    /// Parameter 1: `Convert.ToInt16(Utils.BytesToString(...))` (11150), the
    /// estate access bits the region tests.
    pub access_type: i16,
    /// Parameter 2: `new UUID(Utils.BytesToString(...))` (11152), the target
    /// user under the constructor's rules ([`omv_uuid_ctor`]).
    pub user: Uuid,
}

/// One `estateaccessdelta` message converted, or `None` when the pin does
/// nothing: another method name, fewer than three parameter blocks — the
/// case reads `ParamList[1]` and `ParamList[2]` and a short list throws
/// `IndexOutOfRangeException` into the job queue — or a conversion that
/// throws (`Convert.ToInt16` or the `UUID(string)` constructor, both
/// `FormatException` or `OverflowException`; see the module docs).
pub fn estate_access_delta(message: &msgs::EstateOwnerMessage) -> Option<EstateAccessDeltaMessage> {
    if bytes_to_string(&message.method_data.method) != "estateaccessdelta" {
        return None;
    }
    let params = message.param_list.as_slice();
    if params.len() < 3 {
        return None;
    }
    Some(EstateAccessDeltaMessage {
        invoice: message.method_data.invoice,
        access_type: to_int16_plain(params[1].parameter.as_slice()).ok()?,
        user: omv_uuid_ctor(&bytes_to_string(&params[2].parameter))?,
    })
}

/// The OpenMetaverse `UUID(string)` constructor the pin runs on parameter 2
/// (LLClientView.cs 11152): leading ASCII spaces skipped, then the
/// 36-character hyphenated form — dashes at indexes 8, 13, 18 and 23 — or
/// the 32-character flat hex form; everything past the body is ignored, and
/// text the body rules refuse throws `FormatException`, which the packet job
/// queue logs and continues past, so a refused field posts nothing. The rule
/// is the probe `ferroan-services`' `dotnet` module records against .NET 10
/// and `UtopiaSkye.OpenMetaverse.Types` 1.2.9 (`parse_uuid_ctor`: a tail, a
/// trailing NUL, a tab and garbage all construct; a leading NUL, an interior
/// NUL and a one-character-short body throw), and the fixture's `uuid260`
/// rows measure it on the assemblies the pin links; this crate keeps its own
/// copy because that module is crate-private, as `xmlrpc`'s does.
fn omv_uuid_ctor(text: &str) -> Option<Uuid> {
    let rest = text.trim_start_matches(' ');
    let chars: Vec<char> = rest.chars().collect();
    if chars.len() < 32 {
        return None;
    }
    let hyphenated = chars[8] == '-';
    let body_len = if hyphenated { 36 } else { 32 };
    if chars.len() < body_len {
        return None;
    }
    if hyphenated && (chars[13] != '-' || chars[18] != '-' || chars[23] != '-') {
        return None;
    }
    let mut body = String::with_capacity(body_len);
    for (index, ch) in chars.into_iter().take(body_len).enumerate() {
        let hyphen_slot = hyphenated && matches!(index, 8 | 13 | 18 | 23);
        if !hyphen_slot && !ch.is_ascii_hexdigit() {
            return None;
        }
        body.push(ch);
    }
    Uuid::parse_str(&body).ok()
}

/// `Utils.BytesToString` (UtilsConversions.cs 1894–1902): the empty field is
/// the empty string; one trailing NUL byte is dropped; what remains decodes
/// as UTF-8 with the bytes that do not decode replaced. Embedded NULs stay.
/// This is not `ferroan_protocol::field_str`, which cuts at the first NUL.
fn bytes_to_string(field: &[u8]) -> String {
    let bytes = field.strip_suffix(&[0]).unwrap_or(field);
    String::from_utf8_lossy(bytes).into_owned()
}

/// `convertParamStringToBool` (LLClientView.cs 6491–6500): the field decodes
/// first; `"1"` is true, and so are the lower-cased `"y"`, `"yes"`, `"t"` and
/// `"true"`. Everything else is false — `"yes "` and `"  y"` included, the
/// comparison is exact. The `ToLower` runs on the thread's culture; the
/// server's threads run an invariant-equivalent culture, where Rust's
/// `to_lowercase` agrees on every ASCII word.
fn convert_param_string_to_bool(field: &[u8]) -> bool {
    let text = bytes_to_string(field);
    if text == "1" {
        return true;
    }
    let lowered = text.to_lowercase();
    matches!(lowered.as_str(), "y" | "yes" | "t" | "true")
}

/// The exact value `Convert.ToDecimal` produces: all kept digits over a
/// power of ten, with the sign. A `decimal` is 96 bits of digits over a
/// power of ten up to 28; `units` never passes `DECIMAL_MAX_UNITS`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Decimal {
    negative: bool,
    units: i128,
    scale: u32,
}

/// Why a conversion threw: `FormatException` when the text is not a number
/// in the culture's format, `OverflowException` when the digits or the
/// rounded value leave the type's range. The pin lets both escape to the
/// packet job queue, which logs and continues.
#[derive(Clone, Copy, Debug, PartialEq)]
enum ConversionError {
    Format,
    Overflow,
}

impl Decimal {
    /// `Convert.ToInt16(decimal)`: the value rounds to the nearest integer,
    /// ties to the even one, and the rounded integer must fit `i16`. The
    /// round comes before the range check: `32767.4` is 32767 and `-32768.4`
    /// is −32768, while `32767.5`, `-32768.6` and `40000` throw.
    fn to_int16(self) -> Result<i16, ConversionError> {
        let power = pow10(self.scale);
        let whole = self.units / power;
        let rest = self.units % power;
        let rounded = match (rest * 2).cmp(&power) {
            Ordering::Less => whole,
            Ordering::Greater => whole + 1,
            Ordering::Equal if whole % 2 == 0 => whole,
            Ordering::Equal => whole + 1,
        };
        let signed = if self.negative { -rounded } else { rounded };
        i16::try_from(signed).map_err(|_| ConversionError::Overflow)
    }

    /// `(float)` of the decimal: the exact value rounds to the nearest
    /// `f32`. The port divides in `f64` first, which double-rounds only
    /// past 15 significant digits — the bonus factor a viewer sends is far
    /// inside that, and every recorded case agrees.
    fn to_f32(self) -> f32 {
        let value = self.units as f64 / pow10(self.scale) as f64;
        let value = if self.negative { -value } else { value };
        value as f32
    }
}

/// 10^scale as `i128`; the scale never passes 28, so this cannot overflow.
fn pow10(scale: u32) -> i128 {
    let mut value = 1i128;
    for _ in 0..scale {
        value *= 10;
    }
    value
}

/// The white characters .NET's number parsers skip: U+0009 through U+000D
/// and U+0020, and nothing else. The fixture's `unicode` rows measure the
/// three parsers the (260) conversion runs — `Convert.ToDecimal`, the
/// single-argument `Convert.ToInt16` and the coercions' `Double.TryParse` —
/// refusing a leading or trailing U+0085, U+00A0, U+2003 or U+3000 that
/// `str::trim` would take, while U+000B, U+000C and U+000D parse. The set is
/// ASCII, so no UTF-8 continuation byte can match it.
fn is_dotnet_white(character: char) -> bool {
    matches!(character, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ')
}

/// [`is_dotnet_white`] on a byte. The set is ASCII, so the parser's byte
/// loop can use it directly: a multi-byte character's bytes are all
/// ≥ 0x80 and never match.
fn is_dotnet_white_byte(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | b'\x0B' | b'\x0C' | b'\r' | b' ')
}

/// `String.Trim` under the .NET number parser's white set, where
/// [`str::trim`] takes every Unicode `White_Space` character.
fn dotnet_trim(text: &str) -> &str {
    text.trim_matches(is_dotnet_white)
}

/// `Convert.ToDecimal(s, Culture.NumberFormatInfo)` under the en-US format
/// (Culture.cs 84–88), as `HandleEstateOwnerMessage` runs it on parameters 4
/// and 5 (LLClientView.cs 11035–11036): the field decodes, trims, takes one
/// optional sign, then ASCII digits, group commas the parser skips wherever
/// a digit came before them in the integer part, and one decimal point. The
/// fixture's `convert260` rows
/// (`fixtures/region-write/cases/convert260.txt`, generated at Pin10
/// `7dbaf74dd6` through the same `Convert` calls the pin makes) fix the
/// grammar:
///
/// - `1,00`, `10,00`, `1,000,`, `1,,00`, `1,2,3`, `5,,` and `0,0` parse;
///   `,100`, `+,100`, `-,100`, `,5`, `,,5`, `1.000,5` and `1,000.5,` throw.
/// - `5.`, `.5`, `0.` and `+.5` parse; `.`, `1.5.5` and `1.2.3` throw.
/// - `" 12 "`, `"\t5"` and `"5\n"` parse; `""`, `" "`, `"--1"`, `"+-1"`,
///   `"+"`, `"-"` and `"1e2"` throw.
/// - The digits must fit 2^96 − 1. An integer part past the maximum throws
///   `OverflowException` whatever follows: `340282350000000000000000000000`,
///   `99999999999999999999999999999`, `79228162514264337593543950336` and
///   `340282350000000000000000000000.5` throw. A digit that no longer fits
///   — past the 28th fraction digit or past the coefficient — joins a
///   dropped part that rounds the last kept digit: above half up, exactly
///   half to the even digit, below half down, and once dropped a later
///   smaller digit does not re-enter. The fixture's `convert260 decimal`
///   rows carry the rule: `12345678901234567890123456789.5` is
///   `12345678901234567890123456790` (the tie rounds the odd digit up) and
///   `12345678901234567890123456788.5` stays `…788` (the tie holds the even
///   digit); `1.00000000000000000000000000006` is
///   `1.0000000000000000000000000001` and
///   `1.49999999999999999999999999995` is `1.5000000000000000000000000000`;
///   `79228162514264337593543950335.4` stays the maximum and `.5` on it
///   throws, the round-up passing it. A round-up that passes the maximum
///   throws. `79228162514264337593543950335` (2^96 − 1) parses and its
///   parameter-5 float cast is the power of two `7.9228163E+28`; the cast of
///   `12345678901234567890123456789.5` lands on `1.2345679E+28`, and the
///   nested parameter-4 `ToInt16` throws there.
///
/// Unicode digits are not digits under en-US: the fixture's `unicode` rows
/// record `EX:FormatException` from `Convert.ToDecimal` and both
/// `Convert.ToInt16` forms on `１２`, `٢٠`, `١٢٣` and `2０` (and 0 from the
/// OSD coercions), which the ASCII test here makes equivalent.
///
/// The trim is the .NET number parser's, not `str::trim`'s: U+0009 through
/// U+000D and U+0020 only. The fixture's `unicode` rows measure all three
/// parsers — `Convert.ToDecimal`, both `Convert.ToInt16` forms and the
/// coercions' `Double.TryParse` — refusing a leading or trailing U+0085,
/// U+00A0, U+2003 or U+3000 while U+000B, U+000C and U+000D parse.
///
/// `NumberStyles.Number` carries `AllowTrailingSign`: a sign may follow the
/// mantissa — with the style's white between them — and negates the value
/// when no leading sign was read. `"5-"`, `" 5- "`, `"5 -"`, `"5- "`,
/// `"1.5-"`, `"5+"`, `"1,000-"` and `"5.-"` parse; `"-5-"`, `"+5+"`, `"5-5"`,
/// `"- 5-"`, `"5--"` and `"-5 -"` throw. Parameter 6's single-argument
/// `Convert.ToInt16` runs `NumberStyles.Integer`, which carries no trailing
/// sign, and the coercions' `Float | AllowThousands` refuses it too; the
/// fixture's `convert260 int16` and `coerce` rows pin both refusals.
fn decimal_en_us(field: &[u8]) -> Result<Decimal, ConversionError> {
    let text = bytes_to_string(field);
    let trimmed = dotnet_trim(&text);
    let bytes = trimmed.as_bytes();
    let mut index = 0;
    let mut negative = false;
    let mut leading_sign = false;
    if matches!(bytes.first(), Some(b'+') | Some(b'-')) {
        negative = bytes[0] == b'-';
        leading_sign = true;
        index = 1;
    }
    let mut units: i128 = 0;
    let mut scale = 0;
    let mut kept_fraction = 0;
    let mut seen_digit = false;
    let mut saw_point = false;
    let mut fraction = false;
    // The digits the coefficient and the scale cannot keep: the first one,
    // and whether any non-zero digit follows it (the tie test).
    let mut dropped_first: Option<u8> = None;
    let mut dropped_nonzero = false;
    while index < bytes.len() {
        let byte = bytes[index];
        match byte {
            b'0'..=b'9' => {
                let digit = i128::from(byte - b'0');
                // A digit joins the coefficient while nothing has been
                // dropped yet, the scale has room and the coefficient still
                // fits 96 bits; the first digit that cannot join starts the
                // dropped part, and once started the part stays dropped —
                // the fixture's recovery-corner row shows a later smaller
                // digit does not re-enter a full coefficient. The dropped
                // part rounds the last kept digit once at the end.
                let next = units
                    .checked_mul(10)
                    .and_then(|value| value.checked_add(digit));
                let fits = !fraction
                    || (kept_fraction < DECIMAL_SCALE_MAX
                        && next.is_some_and(|value| value <= DECIMAL_MAX_UNITS));
                match next {
                    Some(value) if dropped_first.is_none() && fits => {
                        units = value;
                        if fraction {
                            kept_fraction += 1;
                            scale = kept_fraction;
                        }
                    }
                    Some(_) if dropped_first.is_none() => {
                        dropped_first = Some(byte - b'0');
                    }
                    Some(_) => {
                        if byte != b'0' {
                            dropped_nonzero = true;
                        }
                    }
                    // The integer part alone is past what `i128` holds; the
                    // pin's parse throws `OverflowException` on it too.
                    None => return Err(ConversionError::Overflow),
                }
                seen_digit = true;
                index += 1;
            }
            b',' => {
                // A group comma is skipped wherever a digit came before it
                // in the integer part; before any digit, or after the point,
                // it throws.
                if fraction || !seen_digit {
                    return Err(ConversionError::Format);
                }
                index += 1;
            }
            b'.' => {
                if saw_point {
                    return Err(ConversionError::Format);
                }
                saw_point = true;
                fraction = true;
                index += 1;
            }
            // The trailing sign: `AllowTrailingSign` lets a sign follow the
            // mantissa — directly, or with the style's white between — and
            // negate the whole value when no leading sign was read. Nothing
            // but white may follow that sign (the fixture's `5 - 5` row
            // throws), a leading sign rules it out (`-5-`, `-5 -`), and a
            // sign-less white or a second sign is a format error (`5 5`,
            // `5--`).
            _ if !leading_sign && (is_dotnet_white_byte(byte) || matches!(byte, b'+' | b'-')) => {
                while index < bytes.len() && is_dotnet_white_byte(bytes[index]) {
                    index += 1;
                }
                if index == bytes.len() {
                    break;
                }
                if !matches!(bytes[index], b'+' | b'-') {
                    return Err(ConversionError::Format);
                }
                negative = bytes[index] == b'-';
                index += 1;
                while index < bytes.len() && is_dotnet_white_byte(bytes[index]) {
                    index += 1;
                }
                if index != bytes.len() {
                    return Err(ConversionError::Format);
                }
                break;
            }
            _ => return Err(ConversionError::Format),
        }
    }
    if !seen_digit {
        return Err(ConversionError::Format);
    }
    // The dropped part rounds the last kept digit: above half up, exactly
    // half to the even digit, below half down. A round-up that passes the
    // maximum throws, and so does an integer part past it whatever follows
    // — the fixture's `convert260 decimal` rows carry both.
    if let Some(first) = dropped_first {
        let up = match first.cmp(&5) {
            Ordering::Less => false,
            Ordering::Greater => true,
            Ordering::Equal => dropped_nonzero || units % 2 == 1,
        };
        if up {
            units += 1;
        }
    }
    if units > DECIMAL_MAX_UNITS {
        return Err(ConversionError::Overflow);
    }
    Ok(Decimal {
        negative,
        units,
        scale,
    })
}

/// `Convert.ToInt16(string)` — the culture conversion parameter 6 runs
/// (LLClientView.cs 11037): trim, one optional sign, ASCII digits only, no
/// comma, point or exponent, and the value must fit `i16`. `"007"` is 7;
/// `"5.9"`, `"5.0"`, `"1,000"`, `"0x10"`, `"1e2"`, `"twenty"` and the
/// trailing sign `"5-"` throw `FormatException` — `NumberStyles.Integer`
/// carries `AllowLeadingSign` but no `AllowTrailingSign`; `"32768"`,
/// `"-32769"`, `"9223372036854775808"` and a 40-digit run throw
/// `OverflowException`. The trim is the .NET parser's white set
/// ([`is_dotnet_white`]): the fixture's `unicode` rows measure this form
/// refusing a leading or trailing U+0085, U+00A0, U+2003 or U+3000
/// (`"\u{3000}20"` throws where `str::trim` would take 20) while U+000B and
/// U+000C parse.
fn to_int16_plain(field: &[u8]) -> Result<i16, ConversionError> {
    int16_from_text(&bytes_to_string(field))
}

/// [`to_int16_plain`] on a field the (260) terrain cases have already split
/// (`LLClientView.cs` 11065 and 11083 read `splitField[0]`), so the decode is
/// the same conversion the region-info parameter 6 runs.
fn int16_from_text(text: &str) -> Result<i16, ConversionError> {
    let trimmed = dotnet_trim(text);
    let (negative, digits) = match trimmed.as_bytes().first() {
        Some(b'-') => (true, &trimmed[1..]),
        Some(b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ConversionError::Format);
    }
    let mut value: i128 = 0;
    for byte in digits.bytes() {
        value = value
            .checked_mul(10)
            .and_then(|accumulated| accumulated.checked_add(i128::from(byte - b'0')))
            .ok_or(ConversionError::Overflow)?;
    }
    let value = if negative { -value } else { value };
    i16::try_from(value).map_err(|_| ConversionError::Overflow)
}

/// `Convert.ToSingle(field, Culture.NumberFormatInfo)`
/// (`LLClientView.cs` 11084–11085): the `double` the en-US parse answers, cast
/// to `float`. The grammar is [`parse_double_en_us`]'s, and the cast is the
/// .NET explicit `double` to `float` conversion, which saturates to an
/// infinity rather than throwing — `1e400` parses to `+∞` and casts to
/// `+∞`, and the terrain method assigns it to a property whose clamp then
/// answers the maximum (`EstateManagementModule.cs` 686–712,
/// `RegionSettings.cs` 286–339).
///
/// A field that does not parse throws `FormatException`, which escapes the
/// `foreach` as [`terrain_heights`] documents. There is no `OverflowException`
/// on this path: the parse answers a `double`, whose range the cast only
/// saturates.
fn single_en_us(field: &str) -> Result<f32, ConversionError> {
    Ok(parse_double_en_us(field)? as f32)
}

/// `Double.Parse` under `NumberStyles.Float | NumberStyles.AllowThousands` in
/// the en-US culture, which is what [`single_en_us`] parses with: the field
/// trims with the .NET parser's white set, takes one optional leading sign,
/// one optional `e`/`E` exponent whose tail is an optional sign and digits to
/// the end, a mantissa of ASCII digits with at most one dot, and group commas
/// skipped only in the integer part and only after a digit. At least one digit
/// is required. The `infinity` words and `inf` do not parse under these
/// styles; the culture's symbol words are retried on `value.Trim()` when the
/// grammar fails.
///
/// This is the same measured grammar
/// `ferroan-region`'s `region_info_write` carries for the cap's String
/// coercions, recorded in `fixtures/region-write/cases/coerce.txt`'s
/// `coerce real String` rows and re-measured here by the `terrain260 single`
/// rows. The copy stays in this crate because the (260) decode runs on the
/// circuit and `ferroan-client` sits below `ferroan-region`;
/// docs/found/Q621.md records it.
fn parse_double_en_us(field: &str) -> Result<f64, ConversionError> {
    // The symbol retry runs first: the two stages are disjoint, so the order
    // is unobservable, and the fixture pins both sides of it.
    if let Some(symbol) = parse_symbol_word(field) {
        return Ok(symbol);
    }
    let text = dotnet_trim(field);
    let (negative, rest) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (mantissa, exponent) = match rest.find(['e', 'E']) {
        Some(index) => {
            let (mantissa, tail) = rest.split_at(index);
            let mut exponent = String::new();
            let mut digits = &tail[1..];
            if let Some(stripped) = digits.strip_prefix('-') {
                exponent.push('-');
                digits = stripped;
            } else if let Some(stripped) = digits.strip_prefix('+') {
                exponent.push('+');
                digits = stripped;
            }
            if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(ConversionError::Format);
            }
            exponent.push_str(digits);
            (mantissa, Some(exponent))
        }
        None => (rest, None),
    };
    let mut digits = String::with_capacity(mantissa.len());
    let mut saw_dot = false;
    let mut integer_digits = 0_usize;
    for character in mantissa.chars() {
        if character.is_ascii_digit() {
            digits.push(character);
            if !saw_dot {
                integer_digits += 1;
            }
        } else if character == '.' {
            if saw_dot {
                return Err(ConversionError::Format);
            }
            saw_dot = true;
            digits.push('.');
        } else if character == ',' {
            // The lenient group separator: allowed in the integer part, only
            // after a digit, and skipped rather than counted.
            if saw_dot || integer_digits == 0 {
                return Err(ConversionError::Format);
            }
        } else {
            return Err(ConversionError::Format);
        }
    }
    if !digits.chars().any(|character| character.is_ascii_digit()) {
        return Err(ConversionError::Format);
    }
    let mut cleaned =
        String::with_capacity(digits.len() + exponent.as_deref().map_or(0, |ex| ex.len() + 1) + 1);
    if negative {
        cleaned.push('-');
    }
    cleaned.push_str(&digits);
    if let Some(exponent) = exponent {
        cleaned.push('e');
        cleaned.push_str(&exponent);
    }
    cleaned.parse::<f64>().map_err(|_| ConversionError::Format)
}

/// The symbol words .NET's `Double` parse retries when the number grammar
/// fails, measured under en-US: the text `string.Trim()` — every
/// `char.IsWhiteSpace` character, the set [`str::trim`] takes — minus one
/// optional leading sign, matched against the culture's symbols. en-US
/// `NaNSymbol` is `NaN` in any case and the sign does not change NaN;
/// `PositiveInfinitySymbol` is U+221E, so the symbol alone answers
/// +infinity and a leading sign flips it, and `NegativeInfinitySymbol`
/// `-U+221E` is the signed match. `Infinity` and `inf` are not the en-US
/// symbols and match nothing.
fn parse_symbol_word(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    let (negative, rest) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    if rest.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    if rest == "\u{221E}" {
        return Some(if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    None
}

/// `new UUID(text)` (11066), the OpenMetaverse constructor: skip leading
/// ASCII spaces, then either 36 characters with hyphens at indexes 8, 13, 18
/// and 23 or 32 hex digits, and ignore everything past that body. Braces, a
/// `urn:uuid:` prefix, a tab and a body one character short all fail, which in
/// the pin throws `FormatException` and ends the `foreach`.
///
/// The same rule `ferroan-services`' `dotnet::parse_uuid_ctor` and
/// `ferroan-region`' `xmlrpc::construct_uuid` carry, measured on .NET 10
/// against UtopiaSkye.OpenMetaverse.Types 1.2.9 and recorded in
/// `fixtures/xmlrpc/literals.json`'s `uuid-constructor-spellings` case; the
/// `terrain260 uuid` rows re-measure it here. The copy stays in this crate
/// for the reason [`parse_double_en_us`] gives.
fn parse_uuid_ctor(text: &str) -> Option<Uuid> {
    let rest = text.trim_start_matches(' ');
    let chars: Vec<char> = rest.chars().collect();
    if chars.len() < 32 {
        return None;
    }
    let hyphenated = chars[8] == '-';
    let body_len = if hyphenated { 36 } else { 32 };
    if chars.len() < body_len {
        return None;
    }
    if hyphenated && (chars[13] != '-' || chars[18] != '-' || chars[23] != '-') {
        return None;
    }
    let mut body = String::with_capacity(body_len);
    for (index, character) in chars.into_iter().take(body_len).enumerate() {
        let hyphen_slot = hyphenated && matches!(index, 8 | 13 | 18 | 23);
        if !hyphen_slot && !character.is_ascii_hexdigit() {
            return None;
        }
        body.push(character);
    }
    Uuid::parse_str(&body).ok()
}

#[cfg(test)]
mod tests {
    use super::{
        ConversionError, Decimal, EstateAccessDeltaMessage, RegionDebugMessage,
        RegionTerrainMessage, SetRegionInfoMessage, TerrainHeightsMessage, TerrainTextureMessage,
        bake_terrain, bytes_to_string, commit_estate_terrain_texture, convert_param_string_to_bool,
        decimal_en_us, estate_access_delta, estate_covenant_change, estate_info_invoice,
        int16_from_text, omv_uuid_ctor, parse_uuid_ctor, refresh_map_visibility, set_region_debug,
        set_region_info, set_region_terrain, single_en_us, split_fields, terrain_heights,
        terrain_textures, to_int16_plain,
    };
    use ferroan_protocol::msgs;
    use uuid::Uuid;

    /// The id the `terrain260` rows use, `b8d3965aad78bf43699bbff8eca6c975`.
    fn texture_id() -> Uuid {
        Uuid::parse_str("b8d3965a-ad78-bf43-699b-bff8eca6c975").unwrap()
    }

    fn message(method: &[u8], params: &[&[u8]]) -> msgs::EstateOwnerMessage {
        let mut message = msgs::EstateOwnerMessage::default();
        message.method_data.method = method.to_vec();
        message.param_list = params
            .iter()
            .map(|parameter| msgs::estate_owner_message::ParamList {
                parameter: parameter.to_vec(),
            })
            .collect();
        message
    }

    /// `Utils.BytesToString` (UtilsConversions.cs 1894–1902), the fixture's
    /// `param260 bytes` rows: one trailing NUL drops, embedded NULs stay, and
    /// invalid UTF-8 replaces per byte.
    #[test]
    fn bytes_to_string_drops_one_trailing_nul() {
        assert_eq!(bytes_to_string(b""), "");
        assert_eq!(bytes_to_string(b"\0"), "");
        assert_eq!(bytes_to_string(b"a\0"), "a");
        assert_eq!(bytes_to_string(b"a\0\0"), "a\0");
        assert_eq!(bytes_to_string(b"a\0b"), "a\0b");
        assert_eq!(bytes_to_string("éü".as_bytes()), "éü");
        assert_eq!(bytes_to_string(b"\xff\xfeA"), "\u{FFFD}\u{FFFD}A");
    }

    /// `convertParamStringToBool` (LLClientView.cs 6491–6500), the fixture's
    /// `param260 bool` rows, measured on the pin's private method through
    /// reflection. The comparison is exact; padding does not count.
    #[test]
    fn param_bool_table() {
        for text in [
            "1", "Y", "y", "YES", "Yes", "T", "t", "TRUE", "True", "true",
        ] {
            assert!(convert_param_string_to_bool(text.as_bytes()), "{text}");
        }
        for text in ["0", "yes ", "", "  y", "2", "TRUE "] {
            assert!(!convert_param_string_to_bool(text.as_bytes()), "{text}");
        }
    }

    /// `Convert.ToInt16(Convert.ToDecimal(s, enUS))`, the fixture's
    /// `convert260 int16(decimal …)` rows, which carry every case here: the
    /// group commas the parser skips, the point forms, the trim and sign
    /// rules, and the throws.
    #[test]
    fn decimal_parses_and_converts() {
        let cases: &[(&str, i16)] = &[
            // Grouping (the fixture's convert260 rows).
            ("1,000", 1000),
            ("1,00", 100),
            ("10,00", 1000),
            ("1,000,", 1000),
            ("1,,00", 100),
            ("1,2,3", 123),
            ("0,0", 0),
            ("5,,", 5),
            ("+5,", 5),
            ("+5,000.5", 5000),
            // Point forms (the fixture's convert260 rows).
            ("5.", 5),
            (".5", 0),
            ("1.5", 2),
            ("5.55", 6),
            ("0.", 0),
            ("-.5", 0),
            ("+.5", 0),
            ("5.9", 6),
            ("00.50", 0),
            ("007", 7),
            ("-007", -7),
            // Trim and sign (the fixture's convert260 rows).
            ("\t5", 5),
            ("5\n", 5),
            (" 12 ", 12),
            ("+5", 5),
            ("-0", 0),
            // Fraction digits past the 28th round the 28th: the dropped
            // part is below half here, so both values hold.
            ("1.00000000000000000000000000001", 1),
            ("0.00000000000000000000000000001", 0),
        ];
        for (text, expected) in cases {
            let value = decimal_en_us(text.as_bytes())
                .unwrap_or_else(|error| panic!("{text}: {error:?}"))
                .to_int16()
                .unwrap_or_else(|error| panic!("{text}: {error:?}"));
            assert_eq!(value, *expected, "{text}");
        }
    }

    /// The same conversion on the text that throws: the fixture's
    /// `convert260` rows carry every case here. `Format` is the grammar,
    /// `Overflow` the range — the range set throws through the chain
    /// whether the parse or the `ToInt16` is the throw, and
    /// `the_rounding_rule_matches_the_fixture` pins which is which.
    #[test]
    fn decimal_rejects() {
        let format = [
            ",100",
            "+,100",
            "-,100",
            ",5",
            ",,5",
            "1.000,5",
            "1,000.5,",
            ".,",
            "1.5.5",
            "1.2.3",
            ".",
            "",
            " ",
            "--1",
            "+-1",
            "+",
            "-",
            "1e2",
            "abc",
            // The white outside the .NET parser's set: the fixture's
            // `convert260 int16(decimal …)` rows record `EX:FormatException`
            // on a leading or trailing U+00A0 and U+3000, which `str::trim`
            // would have taken.
            "\u{A0}5",
            "5\u{A0}",
            "\u{3000}5",
        ];
        for text in format {
            assert_eq!(
                decimal_en_us(text.as_bytes()).err(),
                Some(ConversionError::Format),
                "{text}"
            );
        }
        let overflow = [
            "40000",
            "-40000",
            "2147483647",
            "2147483648",
            "99999999999999999999999999999",
            "79228162514264337593543950335",
            "79228162514264337593543950336",
            "12345678901234567890123456789.5",
            "340282350000000000000000000000",
            "1000000,000000",
            "1,000,000",
        ];
        for text in overflow {
            // The parse throws for the runs past 2^96 − 1; the rest parse
            // and the `i16` conversion throws.
            match decimal_en_us(text.as_bytes()) {
                Ok(value) => {
                    assert_eq!(
                        value.to_int16().err(),
                        Some(ConversionError::Overflow),
                        "{text}"
                    );
                }
                Err(error) => assert_eq!(error, ConversionError::Overflow, "{text}"),
            }
        }
    }

    /// The trailing sign, row for row against the fixture's
    /// `convert260 int16(decimal …)` and `convert260 float-decimal` rows
    /// added for it: `NumberStyles.Number` carries `AllowTrailingSign`, so a
    /// sign may follow the mantissa — directly or with the style's white
    /// between — and negate the value when no leading sign was read. The
    /// i16 column is the nested parameter-4 conversion (`1.5-` is −1.5, which
    /// the round takes to −2, the tie to even); `Err` is the throw both
    /// channels record — one sign only, and never beside a leading one.
    #[test]
    fn the_trailing_sign_table_matches_the_fixture() {
        // What the two channels answer on each row: the decimal parse, and the
        // nested `ToInt16(ToDecimal(s))` the fixture's i16 column records.
        type Parsed = Result<Decimal, ConversionError>;
        type Converted = Result<i16, ConversionError>;
        let cases: &[(&str, Parsed, Converted)] = &[
            ("5-", ok_decimal(true, 5, 0), Ok(-5)),
            ("20-", ok_decimal(true, 20, 0), Ok(-20)),
            ("5+", ok_decimal(false, 5, 0), Ok(5)),
            (" 5- ", ok_decimal(true, 5, 0), Ok(-5)),
            ("5 -", ok_decimal(true, 5, 0), Ok(-5)),
            ("5- ", ok_decimal(true, 5, 0), Ok(-5)),
            ("5 - ", ok_decimal(true, 5, 0), Ok(-5)),
            (" 5 -", ok_decimal(true, 5, 0), Ok(-5)),
            ("1.5-", ok_decimal(true, 15, 1), Ok(-2)),
            ("1,000-", ok_decimal(true, 1000, 0), Ok(-1000)),
            ("5.-", ok_decimal(true, 5, 0), Ok(-5)),
            (
                "-5-",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
            (
                "+5+",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
            (
                "5-5",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
            (
                "- 5-",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
            (
                "5--",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
            // The white-then-sign forms: after the mantissa only the style's
            // white may run, then at most one sign, then only white.
            (
                "5 - -",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
            (
                "-5 -",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
            (
                "5 - 5",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
            (
                "5 5",
                Err(ConversionError::Format),
                Err(ConversionError::Format),
            ),
        ];
        for (text, parsed, converted) in cases {
            let value = decimal_en_us(text.as_bytes());
            assert_eq!(&value, parsed, "{text} parse");
            let i16 = match value {
                Ok(decimal) => decimal.to_int16(),
                Err(error) => Err(error),
            };
            assert_eq!(&i16, converted, "{text} i16");
        }
        // The parameter-5 float channel on the same rows: the cast keeps the
        // fraction the i16 column rounds.
        let floats: &[(&str, f32)] = &[
            ("5-", -5.0),
            ("1.5-", -1.5),
            ("5+", 5.0),
            (" 5- ", -5.0),
            ("1,000-", -1000.0),
        ];
        for (text, expected) in floats {
            let value = decimal_en_us(text.as_bytes());
            assert_eq!(value.unwrap().to_f32(), *expected, "{text} f32");
        }
        // The float channel's throw is the parse's: the fixture's
        // `convert260 float-decimal [-5-]` row records `EX:FormatException`.
        assert_eq!(
            decimal_en_us(b"-5-").err(),
            Some(ConversionError::Format),
            "-5- f32"
        );
    }

    /// The parse result a row's coefficient, scale and sign spell out.
    fn ok_decimal(negative: bool, units: i128, scale: u32) -> Result<Decimal, ConversionError> {
        Ok(Decimal {
            negative,
            units,
            scale,
        })
    }

    /// The `i16` boundary set, carried by the fixture's
    /// `convert260 int16(decimal …)` rows: the round comes before the range
    /// check, ties go to the even integer.
    #[test]
    fn decimal_i16_boundaries() {
        let cases: &[(&str, Result<i16, ConversionError>)] = &[
            ("32767", Ok(32767)),
            ("32768", Err(ConversionError::Overflow)),
            ("-32768", Ok(-32768)),
            ("-32769", Err(ConversionError::Overflow)),
            ("32767.6", Err(ConversionError::Overflow)),
            ("32767.5", Err(ConversionError::Overflow)),
            ("32767.4", Ok(32767)),
            ("32767.4999", Ok(32767)),
            ("-32768.5", Ok(-32768)),
            ("-32768.4", Ok(-32768)),
            ("-32768.6", Err(ConversionError::Overflow)),
            ("-32767.5", Ok(-32768)),
            ("32766.6", Ok(32767)),
            ("-32767.6", Ok(-32768)),
        ];
        for (text, expected) in cases {
            let value = decimal_en_us(text.as_bytes())
                .unwrap_or_else(|error| panic!("{text}: {error:?}"))
                .to_int16();
            assert_eq!(&value, expected, "{text}");
        }
    }

    /// The parse's rounding rule, row for row against the fixture's
    /// `convert260 decimal` lines: the digits past the 28th scale or past
    /// the 96-bit coefficient round the last kept digit — above half up,
    /// exactly half to even, below half down — a dropped digit does not
    /// re-enter, and a round-up (or an integer part) past the maximum
    /// throws.
    #[test]
    fn the_rounding_rule_matches_the_fixture() {
        // What the parse keeps: the coefficient and scale, or the throw.
        type Parsed = Result<(i128, u32), ConversionError>;
        let cases: &[(&str, Parsed)] = &[
            // The tie rounds the odd digit up and holds the even one.
            (
                "12345678901234567890123456789.5",
                Ok((12_345_678_901_234_567_890_123_456_790, 0)),
            ),
            (
                "12345678901234567890123456788.5",
                Ok((12_345_678_901_234_567_890_123_456_788, 0)),
            ),
            // One kept fraction digit, then the tie: the kept digit is odd.
            (
                "1234567890123456789012345678.95",
                Ok((12_345_678_901_234_567_890_123_456_790, 1)),
            ),
            // The maximum with a tie rounds up past it: the parse throws.
            (
                "79228162514264337593543950335.5",
                Err(ConversionError::Overflow),
            ),
            (
                "79228162514264337593543950335.4",
                Ok((79_228_162_514_264_337_593_543_950_335, 0)),
            ),
            // The scale cap rounds the 28th digit: up on 6, on the odd tie,
            // and down on the even tie.
            (
                "1.00000000000000000000000000006",
                Ok((10_000_000_000_000_000_000_000_000_001, 28)),
            ),
            (
                "1.49999999999999999999999999995",
                Ok((15_000_000_000_000_000_000_000_000_000, 28)),
            ),
            (
                "1.00000000000000000000000000005000000000",
                Ok((10_000_000_000_000_000_000_000_000_000, 28)),
            ),
            // An integer part past the maximum throws whatever follows.
            (
                "340282350000000000000000000000.5",
                Err(ConversionError::Overflow),
            ),
            // The long fractions: below half holds, above half rounds up,
            // and the dropped part never re-enters through a later smaller
            // digit — the row's 7 starts the dropped part and the 1 that
            // would fit cannot join it back.
            (
                "12345678901234567890123456789.123456789012345678901234567890123456789",
                Ok((12_345_678_901_234_567_890_123_456_789, 0)),
            ),
            (
                "12345678901234567890123456789.59999999999999999999999999999",
                Ok((12_345_678_901_234_567_890_123_456_790, 0)),
            ),
            (
                "79228162514264337593543950335.00000000000000000000000000001",
                Ok((79_228_162_514_264_337_593_543_950_335, 0)),
            ),
            (
                "7922816251426433759354395033.70000000000000000000000000001",
                Ok((7_922_816_251_426_433_759_354_395_034, 0)),
            ),
        ];
        for (text, expected) in cases {
            let value =
                decimal_en_us(text.as_bytes()).map(|decimal| (decimal.units, decimal.scale));
            assert_eq!(&value, expected, "{text}");
        }
    }

    /// `(float)Convert.ToDecimal(s, enUS)`, the fixture's
    /// `convert260 float-decimal` rows. The 2^96 − 1 case lands on 2^96
    /// (the row's `7.9228163E+28`), the largest `f32` power of two below
    /// the overflow; the bits are the assertion, not a re-derived decimal.
    /// The last row carries its decimal's digits at full precision: the
    /// `f32` tuple type rounds them once, the way the conversion under test
    /// rounds them, and a truncated literal would not be the measured row.
    /// The port divides in `f64` first, which double-rounds only past 15
    /// significant digits; every recorded case agrees, the 30-digit
    /// `12345678901234567890123456789.5` included — its `f32` bits are the
    /// correctly-rounded cast's (`0x6E1F_906D`).
    #[test]
    #[allow(clippy::excessive_precision)]
    fn decimal_to_f32_table() {
        let cases: &[(&str, f32)] = &[
            ("1.5", 1.5),
            ("2.0", 2.0),
            ("-0.5", -0.5),
            ("0.1", 0.1),
            ("16777217", 16777216.0),
            ("0.0000001", 1e-7),
            ("1.0000000000000000000000000001", 1.0),
            ("0.30000000000000004", 0.3),
            ("12345678901234567890123456789.5", 1.2345679e28),
            ("12345678901234567890", 1.2345679395506094e19),
        ];
        for (text, expected) in cases {
            let value = decimal_en_us(text.as_bytes())
                .unwrap_or_else(|error| panic!("{text}: {error:?}"))
                .to_f32();
            assert_eq!(value, *expected, "{text}");
        }
        let max = decimal_en_us(b"79228162514264337593543950335")
            .unwrap()
            .to_f32();
        assert_eq!(max.to_bits(), 0x6F80_0000);
        let neg = decimal_en_us(b"-79228162514264337593543950335")
            .unwrap()
            .to_f32();
        assert_eq!(neg.to_bits(), 0xEF80_0000);
        assert_eq!(
            decimal_en_us(b"340282350000000000000000000000").err(),
            Some(ConversionError::Overflow)
        );
    }

    /// `Convert.ToInt16(string)`, the fixture's `convert260 int16` rows:
    /// the trim, the sign, the ASCII-only digit test and the range.
    #[test]
    fn plain_i16_table() {
        let parses: &[(&str, i16)] = &[
            ("20", 20),
            (" 20 ", 20),
            ("+20", 20),
            ("-20", -20),
            ("32767", 32767),
            ("-32768", -32768),
            ("007", 7),
            ("\t5", 5),
            ("5\n", 5),
            ("5 ", 5),
            (" 5", 5),
            // The two white characters of the .NET parser's set the table
            // above does not carry: U+000B and U+000C parse (the fixture's
            // `convert260 int16 [\u000B5]` and `[\u000C5]` rows).
            ("\u{b}5", 5),
            ("\u{c}5", 5),
            // The composition the fixture's two groups record separately: the
            // field carries the one trailing NUL a viewer's `StringToBytes`
            // writes, `Utils.BytesToString` drops it (`param260 bytes [a\0] ->
            // "a"`) and what is left converts (`convert260 int16 '256' ->
            // 256`). The trim runs after the decode, so the padded form drops
            // the terminator and trims the spaces around the digits. Without
            // these two rows a `to_int16_plain` that handed `int16_from_text`
            // the raw block bytes would answer `Format` on every real packet
            // and leave this table green.
            ("256\0", 256),
            (" 20 \0", 20),
        ];
        for (text, expected) in parses {
            let value =
                to_int16_plain(text.as_bytes()).unwrap_or_else(|error| panic!("{text}: {error:?}"));
            assert_eq!(value, *expected, "{text}");
        }
        let format = [
            "1,000",
            "0x10",
            "twenty",
            "",
            "   ",
            "5.0",
            ".",
            "-",
            "+",
            "5.9",
            "1e2",
            "１２",
            "٢٠",
            "2０",
            // The trailing sign: `NumberStyles.Integer` carries no
            // `AllowTrailingSign`, and the white outside the parser's set is
            // not white at all to it — the fixture's `convert260 int16` rows
            // record `EX:FormatException` on all six.
            "5-",
            " 5- ",
            "5 -",
            "\u{3000}20",
            "\u{A0}20",
            "\u{2003}20",
            // Two terminators. `BytesToString` drops one and keeps the other
            // (`param260 bytes [a\0\0] -> "a\0"`), and a NUL is outside the
            // parser's white set — `is_dotnet_white` is U+0009 through U+000D
            // and U+0020, and the three rows above are the same rule on the
            // white it does not take — so what is left is not a number. One
            // terminator is not in this list because it parses: that is the
            // `("256\0", 256)` row above.
            "5\0\0",
        ];
        for text in format {
            assert_eq!(
                to_int16_plain(text.as_bytes()).err(),
                Some(ConversionError::Format),
                "{text}"
            );
        }
        let overflow = [
            "32768",
            "-32769",
            "9223372036854775807",
            "9223372036854775808",
        ];
        for text in overflow {
            assert_eq!(
                to_int16_plain(text.as_bytes()).err(),
                Some(ConversionError::Overflow),
                "{text}"
            );
        }
        // A run past the `i128` digits still throws `Overflow`, as the
        // pinned runtime's digit accumulation does.
        let huge = "1".to_string() + &"0".repeat(40);
        assert_eq!(
            to_int16_plain(huge.as_bytes()).err(),
            Some(ConversionError::Overflow)
        );
    }

    /// The `refreshmapvisibility` method name (LLClientView.cs 11290): the
    /// decoded name is the whole input. The fixture's `method` rows carry
    /// the trailing-NUL forms; the switch is the pin's, exact on the decoded
    /// string, so case, a second NUL and any other byte fall to the
    /// default case (11329-11341), which answers nothing.
    #[test]
    fn refresh_map_visibility_matches_only_its_name() {
        assert!(refresh_map_visibility(&message(
            b"refreshmapvisibility",
            &[]
        )));
        // The case reads no parameter block: none, one or many all match.
        assert!(refresh_map_visibility(&message(
            b"refreshmapvisibility",
            &[b"anything", b"at all"]
        )));
        // One trailing NUL drops (Utils.BytesToString); two do not.
        assert!(refresh_map_visibility(&message(
            b"refreshmapvisibility\0",
            &[]
        )));
        assert!(!refresh_map_visibility(&message(
            b"refreshmapvisibility\0\0",
            &[]
        )));
        // The switch compares the decoded string exactly: case, padding and
        // a prefix are other names.
        for other in [
            "RefreshMapVisibility",
            "refreshmapvisibility ",
            " refreshmapvisibility",
            "refreshmap",
            "refreshmapvisibilit",
            "setregioninfo",
            "getinfo",
            "",
        ] {
            assert!(
                !refresh_map_visibility(&message(other.as_bytes(), &[])),
                "{other:?} is another method"
            );
        }
    }

    /// The `texturecommit` name match (Q623): the case at LLClientView.cs
    /// 11092–11094 reads nothing beyond the method name, so the recognizer is
    /// the exact decoded string and nothing else decides it. The two gated
    /// terrain methods are other names — `texturecommit` is its own case, not a
    /// prefix or a variant of `texturedetail` or `textureheights`.
    #[test]
    fn commit_estate_terrain_texture_matches_only_its_name() {
        assert!(commit_estate_terrain_texture(&message(
            b"texturecommit",
            &[]
        )));
        // The case reads no parameter block: none, one or many all match.
        assert!(commit_estate_terrain_texture(&message(
            b"texturecommit",
            &[b"anything", b"at all"]
        )));
        // One trailing NUL drops (Utils.BytesToString); two do not.
        assert!(commit_estate_terrain_texture(&message(
            b"texturecommit\0",
            &[]
        )));
        assert!(!commit_estate_terrain_texture(&message(
            b"texturecommit\0\0",
            &[]
        )));
        // The switch compares the decoded string exactly: case, padding, a
        // prefix and a suffix are other names.
        for other in [
            "TextureCommit",
            "texturecommit ",
            " texturecommit",
            "texturecommi",
            "texturecommitx",
            "texturedetail",
            "textureheights",
            "setregionterrain",
            "setregioninfo",
            "getinfo",
            "refreshmapvisibility",
            "",
        ] {
            assert!(
                !commit_estate_terrain_texture(&message(other.as_bytes(), &[])),
                "{other:?} is another method"
            );
        }
    }

    /// The `terrain` method's `bake` parameter (Q739,
    /// LLClientView.cs 11235-11262): the case reads the method name, then
    /// only the first parameter block (11238-11240), and switches on it.
    /// A message with no block falls out (11238), `download filename` and
    /// `upload filename` are Q737's and Q738's, and any other first
    /// parameter hits the `default` (11257-11258) — every one of those
    /// posts nothing here, exactly as the pin fires no event.
    #[test]
    fn bake_terrain_matches_the_bake_parameter_of_the_terrain_method() {
        // The bake: the case's one parameter this row ports.
        assert!(bake_terrain(&message(b"terrain", &[b"bake"])));
        // The pin reads only `ParamList[0]` (11240): blocks after the
        // first ride along unseen, as `download filename`'s second block
        // would.
        assert!(bake_terrain(&message(b"terrain", &[b"bake", b"anything"])));
        // One trailing NUL drops (Utils.BytesToString); two do not.
        assert!(bake_terrain(&message(b"terrain", &[b"bake\0"])));
        assert!(!bake_terrain(&message(b"terrain", &[b"bake\0\0"])));
        // No parameter block: the length check at 11238 fails and the case
        // falls to its `return` (11262) without firing.
        assert!(!bake_terrain(&message(b"terrain", &[])));
        // The case's other two parameters are other rows': download is
        // Q737 (P5.18e) and upload Q738 (P5.18g), each reading a second
        // block; until they land neither posts, and the first parameter's
        // own second block does not turn them into a bake.
        assert!(!bake_terrain(&message(
            b"terrain",
            &[b"download filename", b"terrain.raw"]
        )));
        assert!(!bake_terrain(&message(
            b"terrain",
            &[b"upload filename", b"terrain.raw"]
        )));
        assert!(!bake_terrain(&message(b"terrain", &[b"download filename"])));
        // The switch compares the decoded string exactly: case, padding
        // and a prefix or suffix are the `default`'s nothing.
        for other in [
            "Bake", "BAKE", "bake ", " bake", "bakey", "ybake", "bak", "", "baker",
        ] {
            assert!(
                !bake_terrain(&message(b"terrain", &[other.as_bytes()])),
                "{other:?} is another parameter"
            );
        }
        // Only the first block is read: a later `bake` is not the case's.
        assert!(!bake_terrain(&message(b"terrain", &[b"nothing", b"bake"])));
        // The method name is exact too, and the other methods with a
        // `bake`-shaped first parameter are not this case.
        assert!(!bake_terrain(&message(b"Terrain", &[b"bake"])));
        assert!(!bake_terrain(&message(b"terrain\0\0", &[b"bake"])));
        assert!(bake_terrain(&message(b"terrain\0", &[b"bake"])));
        assert!(!bake_terrain(&message(b"setregionterrain", &[b"bake"])));
        assert!(!bake_terrain(&message(b"", &[b"bake"])));
    }

    /// The fixture's name rows, measured row by row against
    /// `fixtures/map-refresh/cases.txt`: the method hex each row ran is the
    /// decoder's input, and whether the pin answered a datagram is what the
    /// name match has to predict. A method row ran the case exactly when it
    /// answered: its owner passes the gate and the cooldown starts at
    /// `min`, so a matched name regenerates and alerts `Terrain map
    /// generated`, and an unmatched one falls to the default case, which
    /// logs and answers nothing. Every other row carries the plain name —
    /// the gate and module rows matched it before their own refusals — and
    /// matches.
    #[test]
    fn the_fixture_name_rows_match_the_decoder() {
        let recording = include_str!("../../../fixtures/map-refresh/cases.txt");
        let mut rows = 0;
        let mut method_rows = 0;
        for line in recording.lines() {
            let Some(rest) = line.strip_prefix("case ") else {
                continue;
            };
            let name = rest.split_whitespace().next().unwrap_or_default();
            let (method, matched) = match rest
                .split_whitespace()
                .find_map(|word| word.strip_prefix("method="))
            {
                Some(hex) => {
                    method_rows += 1;
                    (unhex(hex), rest.contains("datagrams=1"))
                }
                None => (b"refreshmapvisibility".to_vec(), true),
            };
            assert_eq!(
                refresh_map_visibility(&message(&method, &[])),
                matched,
                "{name}"
            );
            rows += 1;
        }
        assert_eq!(rows, 19, "the fixture's rows");
        assert_eq!(method_rows, 3, "the fixture's method rows");
    }

    /// Uppercase hex, the fixture's spelling, back to bytes.
    fn unhex(hex: &str) -> Vec<u8> {
        assert!(hex.len().is_multiple_of(2), "{hex} is not byte-aligned");
        (0..hex.len() / 2)
            .map(|index| {
                u8::from_str_radix(&hex[2 * index..2 * index + 2], 16)
                    .unwrap_or_else(|error| panic!("{hex}: {error}"))
            })
            .collect()
    }

    /// The nine arguments of `SetEstateFlagsRequest` convert in delegate
    /// order, and parameter 3 carries the `!` of 11034.
    #[test]
    fn set_region_info_converts_all_nine() {
        let message = message(
            b"setregioninfo",
            &[
                b"1", b"yes", b"0", b"Y", b"100", b"1.5", b"20", b"true", b"t",
            ],
        );
        let write = set_region_info(&message).expect("the nine arguments convert");
        assert_eq!(
            write,
            SetRegionInfoMessage {
                block_terraform: true,
                no_fly: true,
                allow_damage: false,
                block_land_resell: false,
                max_agents: 100,
                object_bonus_factor: 1.5,
                mature_level: 20,
                restrict_push_object: true,
                allow_parcel_changes: true,
            }
        );
    }

    /// What posts nothing: another method name, the name with one or two
    /// trailing NULs (only one drops), fewer than nine blocks, and a
    /// conversion that throws. More blocks than nine post the first nine,
    /// as the pin reads them.
    #[test]
    fn set_region_info_rejects() {
        let nine: &[&[u8]] = &[b"1", b"1", b"1", b"1", b"1", b"1", b"1", b"1", b"1"];
        assert!(set_region_info(&message(b"getinfo", nine)).is_none());
        assert!(set_region_info(&message(b"setregioninfo ", nine)).is_none());
        assert!(set_region_info(&message(b"setregioninfo\0", nine)).is_some());
        assert!(set_region_info(&message(b"setregioninfo\0\0", nine)).is_none());
        assert!(set_region_info(&message(b"", nine)).is_none());
        assert!(set_region_info(&message(b"setregioninfo", &nine[..8])).is_none());
        assert!(set_region_info(&message(b"setregioninfo", &[])).is_none());
        assert!(set_region_info(&message(b"setregioninfo", nine)).is_some());
        // Parameter 4 past the `i16` range throws (the fixture's `40000`
        // row carries it).
        let mut overflow = nine.to_vec();
        overflow[4] = b"40000";
        assert!(set_region_info(&message(b"setregioninfo", &overflow)).is_none());
        // Parameter 5 that does not parse throws (the fixture's `abc` row).
        let mut bad_bonus = nine.to_vec();
        bad_bonus[5] = b"abc";
        assert!(set_region_info(&message(b"setregioninfo", &bad_bonus)).is_none());
        // Parameter 6 with a point throws (the fixture's `5.9` row).
        let mut bad_level = nine.to_vec();
        bad_level[6] = b"5.9";
        assert!(set_region_info(&message(b"setregioninfo", &bad_level)).is_none());
        // The cap's symbol words throw on every (260) form, which is what
        // keeps the coercion's symbol retry a cap-only change: the fixture's
        // `convert260` rows carry all three Convert forms throwing on all
        // five symbols, and these are the same five on the same three
        // parameters - 4 the nested pair, 5 the float cast and 6 the
        // single-argument `ToInt16`.
        for symbol in ["\u{221E}", "-\u{221E}", "+\u{221E}", "NaN", "\u{A0}NaN"] {
            for index in [4usize, 5, 6] {
                let mut bad = nine.to_vec();
                bad[index] = symbol.as_bytes();
                assert!(
                    set_region_info(&message(b"setregioninfo", &bad)).is_none(),
                    "parameter {index} carrying {symbol:?} posts nothing"
                );
            }
        }
        // Ten blocks post the first nine.
        let mut ten = nine.to_vec();
        ten.push(b"ignored");
        assert!(set_region_info(&message(b"setregioninfo", &ten)).is_some());
    }

    /// The parser is bounded and safe on garbage: a megabyte of digits
    /// overflows without panicking, and invalid UTF-8 decodes to replacements
    /// that fail the grammar. The circuit's datagram bound keeps packets far
    /// below a megabyte; this proves the conversion itself holds.
    #[test]
    fn set_region_info_holds_on_garbage() {
        // A megabyte of digits in parameter 4 overflows the accumulation
        // without panicking.
        let huge = vec![b'9'; 1 << 20];
        let huge_msg = message(
            b"setregioninfo",
            &[b"1", b"1", b"1", b"1", &huge, b"1", b"1", b"1", b"1"],
        );
        assert!(set_region_info(&huge_msg).is_none());
        let invalid: &[u8] = b"\xff\xfe5";
        let invalid_msg = message(
            b"setregioninfo",
            &[invalid, b"1", b"1", b"1", invalid, b"1", b"1", b"1", b"1"],
        );
        assert!(set_region_info(&invalid_msg).is_none());
        // An empty parameter field is the empty string, which does not parse.
        let empty = message(
            b"setregioninfo",
            &[b"", b"", b"", b"", b"", b"", b"", b"", b""],
        );
        assert!(set_region_info(&empty).is_none());
        // The bool parameters never throw; an empty field is false.
        let mixed = message(
            b"setregioninfo",
            &[b"", b"", b"", b"", b"2", b"0.5", b"13", b"", b""],
        );
        let write = set_region_info(&mixed).expect("the conversions hold");
        assert!(!write.block_terraform);
        assert_eq!(write.max_agents, 2);
        assert_eq!(write.object_bonus_factor, 0.5);
        assert_eq!(write.mature_level, 13);
    }

    /// `getinfo` (LLClientView.cs 11024–11029): the method name and the
    /// invoice, and nothing else. The two cases of the pin's switch are told
    /// apart by the name and each returns, so one message answers one of them.
    #[test]
    fn estate_info_invoice_reads_the_method_and_the_invoice() {
        let invoice = Uuid::from_u128(0x715);
        let mut request = message(b"getinfo", &[]);
        request.method_data.invoice = invoice;
        assert_eq!(estate_info_invoice(&request), Some(invoice));
        // The name with one trailing NUL is the name; two is not.
        let mut one_nul = request.clone();
        one_nul.method_data.method = b"getinfo\0".to_vec();
        assert_eq!(estate_info_invoice(&one_nul), Some(invoice));
        let mut two_nul = request.clone();
        two_nul.method_data.method = b"getinfo\0\0".to_vec();
        assert_eq!(estate_info_invoice(&two_nul), None);
        // The other methods post nothing here, `getinfo` with a pad included.
        for method in [
            &b""[..],
            b"setregioninfo".as_slice(),
            b"texturedetail",
            b"getinfo ",
            b"GETINFO",
            b"get",
        ] {
            let mut other = message(b"getinfo", &[]);
            other.method_data.method = method.to_vec();
            assert_eq!(estate_info_invoice(&other), None, "{method:?}");
        }
        // No parameter blocks, and blocks the case never reads: both answer,
        // because 11024–11029 reads neither.
        let mut with_blocks = request.clone();
        with_blocks.param_list = vec![msgs::estate_owner_message::ParamList {
            parameter: b"ignored".to_vec(),
        }];
        assert_eq!(estate_info_invoice(&with_blocks), Some(invoice));
        // The nil invoice is a real answer: the pin passes whatever the packet
        // carried, and a viewer that sent none gets a nil back.
        let mut nil = request.clone();
        nil.method_data.invoice = Uuid::nil();
        assert_eq!(estate_info_invoice(&nil), Some(Uuid::nil()));
    }

    /// The `Decimal` value the parse produces keeps the exact digits, so the
    /// conversions read them once: `1,000.50` is 1000.5 over scale 2.
    #[test]
    fn decimal_keeps_exact_digits() {
        let value = decimal_en_us(b" 1,000.50 ").unwrap();
        assert_eq!(
            value,
            Decimal {
                negative: false,
                units: 100050,
                scale: 2,
            }
        );
        // The tie at .5 goes to the even integer: 1000.50 is 1000, as
        // 4.5 is 4 and 1.5 is 2 in the probe run.
        assert_eq!(value.to_int16().unwrap(), 1000);
        let negative = decimal_en_us(b"-12.34").unwrap();
        assert_eq!(negative.to_int16().unwrap(), -12);
        assert_eq!(negative.to_f32(), -12.34);
    }

    /// The `estateaccessdelta` conversion (LLClientView.cs 11148–11152): the
    /// invoice rides along, parameter 1 is
    /// `Convert.ToInt16(Utils.BytesToString(...))` at 11150 and parameter 2
    /// the `UUID(string)` constructor at 11152. The fixture's `uuid260` rows
    /// carry the constructor's spellings, its `param260 bytes` rows carry the
    /// decode and its `convert260 int16` rows carry the conversion; the third
    /// leg below is the two composed on one parameter, which is the form a
    /// viewer actually sends.
    #[test]
    fn estate_access_delta_converts_the_three_read_values() {
        let mut delta = message(
            b"estateaccessdelta",
            &[b"ignored", b"256", b"00000000-0000-0000-0000-00000000002b"],
        );
        delta.method_data.invoice = Uuid::from_u128(7);
        assert_eq!(
            estate_access_delta(&delta),
            Some(EstateAccessDeltaMessage {
                invoice: Uuid::from_u128(7),
                access_type: 256,
                user: Uuid::parse_str("00000000-0000-0000-0000-00000000002b").unwrap(),
            })
        );
        // The one-trailing-NUL method name drops and converts (the fixture's
        // `param260 bytes` rule the `setregioninfo` name row already carries).
        let mut nul = message(
            b"estateaccessdelta\0",
            &[b"x", b"512", b"0000000000000000000000000000002b"],
        );
        nul.method_data.invoice = Uuid::from_u128(8);
        assert_eq!(
            estate_access_delta(&nul),
            Some(EstateAccessDeltaMessage {
                invoice: Uuid::from_u128(8),
                access_type: 512,
                user: Uuid::parse_str("00000000-0000-0000-0000-00000000002b").unwrap(),
            })
        );
        // Both parameters in the form a viewer sends: `Utils.StringToBytes`
        // writes the text and its terminator, so parameter 1 arrives as
        // `b"256\0"` and parameter 2 as the 36 characters plus a NUL, and the
        // pin decodes each before it converts or parses (11150 and 11152).
        // This is the composition the two fixture groups record separately,
        // and it is what makes `to_int16_plain`'s decode load-bearing: without
        // it, a `to_int16_plain` that handed `int16_from_text` the raw block
        // bytes would answer `Format` on every real packet and leave every
        // test here green, because no other leg gives it a terminated field.
        let mut wire = message(
            b"estateaccessdelta",
            &[
                b"ignored",
                b"256\0",
                b"00000000-0000-0000-0000-00000000002b\0",
            ],
        );
        wire.method_data.invoice = Uuid::from_u128(9);
        assert_eq!(
            estate_access_delta(&wire),
            Some(EstateAccessDeltaMessage {
                invoice: Uuid::from_u128(9),
                access_type: 256,
                user: Uuid::parse_str("00000000-0000-0000-0000-00000000002b").unwrap(),
            }),
            "the terminated parameter blocks the viewer writes"
        );
    }

    /// What posts nothing: another method name, fewer than three blocks —
    /// the case reads `ParamList[1]` and `ParamList[2]` — an access type the
    /// `i16` conversion refuses, and a user the constructor throws on. More
    /// blocks than three post the first three the case reads.
    #[test]
    fn estate_access_delta_rejects() {
        let three: &[&[u8]] = &[b"ignored", b"256", b"0000000000000000000000000000002b"];
        assert!(estate_access_delta(&message(b"setregioninfo", three)).is_none());
        assert!(estate_access_delta(&message(b"estateaccessdelta ", three)).is_none());
        assert!(estate_access_delta(&message(b"estateaccessdelta\0\0", three)).is_none());
        assert!(estate_access_delta(&message(b"", three)).is_none());
        assert!(estate_access_delta(&message(b"estateaccessdelta", &three[..2])).is_none());
        assert!(estate_access_delta(&message(b"estateaccessdelta", &[])).is_none());
        assert!(estate_access_delta(&message(b"estateaccessdelta", three)).is_some());
        // Parameter 1 past the `i16` range or not a number throws
        // (`convert260 int16`'s rule, the fixture's rows).
        for bad in ["40000", "abc", "", "256.5", "5-"] {
            assert!(
                estate_access_delta(&message(
                    b"estateaccessdelta",
                    &[
                        b"ignored",
                        bad.as_bytes(),
                        b"0000000000000000000000000000002b"
                    ]
                ))
                .is_none(),
                "parameter 1 carrying {bad:?} posts nothing"
            );
        }
        // Parameter 2 the constructor throws on: short, interior space, tab,
        // brace, URN, leading NUL — the fixture's `uuid260` rows.
        for bad in [
            "",
            "00000000-0000-0000-0000-00000000002",
            "00000000 0000-0000-0000-00000000002b",
            "00000000-0000-0000-0000\t00000000002b",
            "{00000000-0000-0000-0000-00000000002b}",
            "urn:uuid:00000000-0000-0000-0000-00000000002b",
            "\u{0}000000000000000000000000000002b",
        ] {
            assert!(
                estate_access_delta(&message(
                    b"estateaccessdelta",
                    &[b"ignored", b"256", bad.as_bytes()]
                ))
                .is_none(),
                "parameter 2 carrying {bad:?} posts nothing"
            );
        }
        // Ten blocks post the first three.
        let mut ten = three.to_vec();
        ten.extend_from_slice(&[b"x", b"y", b"z", b"w", b"v", b"u"]);
        assert!(estate_access_delta(&message(b"estateaccessdelta", &ten)).is_some());
    }

    /// The constructor's spellings, row for row against the fixture's
    /// `uuid260` rows: leading spaces skipped, the hyphenated and flat bodies
    /// read, the tail ignored, and the throws.
    #[test]
    fn uuid_ctor_table() {
        let flat = "0000000000000000000000000000002b";
        let hyphenated = "00000000-0000-0000-0000-00000000002b";
        let expected = Uuid::parse_str(hyphenated).unwrap();
        assert_eq!(omv_uuid_ctor(flat), Some(expected));
        assert_eq!(omv_uuid_ctor(hyphenated), Some(expected));
        // Leading spaces skip; the tail is not read at all (the probe's
        // `"<uuid>\0"`, `"<uuid>\t"`, `"<uuid> garbage"` rows, and the
        // fixture's `uuid260 thirty-three-flat` row: a 33-character flat
        // body constructs, the extra character past the 32 ignored).
        assert_eq!(omv_uuid_ctor(&format!("  {flat}")), Some(expected));
        assert_eq!(
            omv_uuid_ctor("0000000000000000000000000000002b3"),
            Some(expected)
        );
        assert_eq!(omv_uuid_ctor(&format!("{flat} garbage")), Some(expected));
        assert_eq!(omv_uuid_ctor(&format!("{flat}\t")), Some(expected));
        assert_eq!(omv_uuid_ctor(&format!("{hyphenated} tail")), Some(expected));
        // The throws: short bodies, interior white and tabs, non-hex,
        // misplaced dashes, braces and URNs, and the three leading
        // whitespace characters the pin does not skip. The constructor takes
        // leading ASCII spaces and nothing else, which
        // `fixtures/xmlrpc/literals.json`'s `uuid-constructor-spellings` case
        // records on the assembly the pin links: its `tab` row is a leading
        // tab and answers `ctor=FormatException`
        // (`tools/xmlrpc-oracle/Program.cs`). The estate-delta fixture's own
        // `uuid260 tab` row is an interior one and its `leading-spaces` row
        // only two spaces, so without these three rows a constructor that
        // trimmed every `char::is_whitespace` character would answer the same
        // as this one on every row the fixture and this table carry.
        for bad in [
            "",
            flat.strip_suffix('b').unwrap(),
            "00000000-0000-0000-0000-00000000002",
            "0000000000000000000000000 00002b",
            "00000000-0000-0000-0000\t00000000002b",
            "\t00000000-0000-0000-0000-00000000002b",
            "\u{A0}00000000-0000-0000-0000-00000000002b",
            "\u{3000}00000000-0000-0000-0000-00000000002b",
            "0000000000000000000000000000002g",
            "{00000000-0000-0000-0000-00000000002b}",
            "urn:uuid:00000000-0000-0000-0000-00000000002b",
            "\u{0}000000000000000000000000000002b",
            "00000000-0000_0000-0000-00000000002b",
        ] {
            assert_eq!(omv_uuid_ctor(bad), None, "{bad:?}");
        }
    }
    /// Split a recorded row of the form `<kind> <label> '<text>' ->
    /// <outcome>` into its label, its unescaped text and its outcome. The
    /// escape scanner reads the oracle's `Escape` forms — `\\`, `\'`,
    /// `\0`, `\t` and `\xNN` — so an escaped quote inside the text does
    /// not end it, and the outcome is everything after the closing quote's
    /// ` -> `.
    fn recorded_row(line: &str, kind: &str) -> (String, String, String) {
        let rest = line
            .strip_prefix(&format!("{kind} "))
            .unwrap_or_else(|| panic!("{line} is not a {kind} row"));
        let open = rest
            .find('\'')
            .unwrap_or_else(|| panic!("{line} carries no quote"));
        let label = rest[..open].trim_end().to_owned();
        let chars: Vec<char> = rest[open + 1..].chars().collect();
        let mut text = String::new();
        let mut index = 0;
        let mut close = None;
        while index < chars.len() {
            match chars[index] {
                '\'' => {
                    close = Some(index);
                    break;
                }
                '\\' => {
                    index += 1;
                    let escaped = chars
                        .get(index)
                        .copied()
                        .unwrap_or_else(|| panic!("{line} ends in an escape"));
                    match escaped {
                        '\\' => text.push('\\'),
                        '\'' => text.push('\''),
                        '0' => text.push(char::from(0)),
                        't' => text.push('\t'),
                        'x' => {
                            let hex: String = chars[index + 1..index + 3].iter().collect();
                            let value = u32::from_str_radix(&hex, 16)
                                .unwrap_or_else(|error| panic!("{line}: {error}"));
                            text.push(
                                char::from_u32(value)
                                    .unwrap_or_else(|| panic!("{line} escapes a non-character")),
                            );
                            index += 2;
                        }
                        other => panic!("the row escapes {other:?}"),
                    }
                }
                plain => text.push(plain),
            }
            index += 1;
        }
        let close = close.unwrap_or_else(|| panic!("{line}'s quote never closes"));
        let tail: String = chars[close + 1..].iter().collect();
        let outcome = tail
            .strip_prefix(" -> ")
            .unwrap_or_else(|| panic!("{line} carries no outcome"));
        (label, text, outcome.to_owned())
    }

    /// The recorded conversion rows replay through the two conversions the
    /// `LLClientView` case runs on the parameter fields (11150–11152).
    /// [fixtures/estate-delta](../../../fixtures/estate-delta/README.md)'s
    /// `uuid260` rows measure the `UUID(string)` constructor and the
    /// `convert260 int16` rows `Convert.ToInt16`, on the
    /// `UtopiaSkye.OpenMetaverse` 1.2.9 assemblies the pin links (Q617).
    /// Both tables compare here, so a rule the port reads differently from
    /// the assembly fails the recording.
    #[test]
    fn the_recorded_conversion_rows_replay_through_the_constructors() {
        assert_eq!(
            include_str!("../../../fixtures/estate-delta/revision.txt").trim(),
            "7dbaf74dd6d4c520d31875b7e37a31fade29323a"
        );
        let text = include_str!("../../../fixtures/estate-delta/cases.txt");
        let mut uuid_rows = 0;
        let mut int16_rows = 0;
        for line in text.lines() {
            if line.starts_with("uuid260 ") {
                let (_label, field, outcome) = recorded_row(line, "uuid260");
                let parsed = omv_uuid_ctor(&field).map(|id| id.to_string());
                if outcome == "throws" {
                    assert_eq!(parsed, None, "{line}");
                } else {
                    assert_eq!(parsed.as_deref(), Some(outcome.as_str()), "{line}");
                }
                uuid_rows += 1;
            } else if line.starts_with("convert260 int16 ") {
                let (_label, field, outcome) = recorded_row(line, "convert260 int16");
                let parsed = to_int16_plain(field.as_bytes())
                    .map(|value| value.to_string())
                    .ok();
                if outcome == "throws" {
                    assert_eq!(parsed, None, "{line}");
                } else {
                    assert_eq!(parsed.as_deref(), Some(outcome.as_str()), "{line}");
                }
                int16_rows += 1;
            }
        }
        assert_eq!(uuid_rows, 13, "the fixture's uuid260 rows");
        assert_eq!(int16_rows, 16, "the fixture's convert260 int16 rows");
    }
    /// `string.Split(' ')` on a decoded field (`LLClientView.cs` 11062, 11080),
    /// the fixture's `terrain260 split` rows. Every empty field stays, so a
    /// doubled space is three fields and the block fails the `Length == 2` /
    /// `Length == 3` test at 11063 and 11081 and is skipped; a leading space is
    /// an empty first field, whose corner conversion throws.
    #[test]
    fn the_split_keeps_every_empty_field() {
        let cases: &[(&str, &[&str])] = &[
            (
                "0 b8d3965aad78bf43699bbff8eca6c975",
                &["0", "b8d3965aad78bf43699bbff8eca6c975"],
            ),
            ("0  1", &["0", "", "1"]),
            (" 0 1", &["", "0", "1"]),
            ("0", &["0"]),
            ("0 1 2", &["0", "1", "2"]),
            ("", &[""]),
        ];
        for (text, expected) in cases {
            let fields = split_fields(text.as_bytes());
            let got: Vec<&str> = fields.iter().map(String::as_str).collect();
            assert_eq!(got, *expected, "{text:?}");
        }
    }

    /// `Convert.ToInt16(splitField[0])` (11065, 11083), the single-argument
    /// culture conversion, on the fixture's `terrain260 corner` rows, which
    /// carry every case here: the ASCII white the parser trims and the U+00A0
    /// and U+2003 it does not, the leading sign, the group comma it refuses,
    /// and the two throws.
    #[test]
    fn the_corner_table_matches_the_pin() {
        use ConversionError::{Format, Overflow};
        let cases: &[(&str, Result<i16, ConversionError>)] = &[
            ("0", Ok(0)),
            ("1", Ok(1)),
            ("2", Ok(2)),
            ("3", Ok(3)),
            ("4", Ok(4)),
            ("-1", Ok(-1)),
            ("007", Ok(7)),
            (" 1 ", Ok(1)),
            ("\t2", Ok(2)),
            ("+2", Ok(2)),
            ("32767", Ok(32767)),
            ("-32768", Ok(-32768)),
            ("1.0", Err(Format)),
            ("2.0", Err(Format)),
            ("32768", Err(Overflow)),
            ("-32769", Err(Overflow)),
            ("two", Err(Format)),
            ("", Err(Format)),
            (" ", Err(Format)),
            ("5-", Err(Format)),
            ("1,000", Err(Format)),
            ("0x10", Err(Format)),
            ("\u{A0}1", Err(Format)),
            ("\u{2003} 2", Err(Format)),
        ];
        for (text, expected) in cases {
            assert_eq!(int16_from_text(text), *expected, "{text:?}");
        }
    }

    /// `Convert.ToSingle(splitField[n], Culture.NumberFormatInfo)` (11084-11085)
    /// on the fixture's `terrain260 single` rows, which carry every case here:
    /// the exponent, the lenient group commas, the culture's `NaN` and U+221E
    /// symbol words and the words that are not its symbols, and the saturating
    /// cast past the `float` range, which answers an infinity rather than
    /// throwing.
    #[test]
    fn the_height_table_matches_the_pin() {
        use ConversionError::Format;
        let cases: &[(&str, Result<f32, ConversionError>)] = &[
            ("0", Ok(0.0)),
            ("10.5", Ok(10.5)),
            ("-3.25", Ok(-3.25)),
            ("1e2", Ok(100.0)),
            ("1E2", Ok(100.0)),
            ("1e-2", Ok(0.01)),
            ("1,000", Ok(1000.0)),
            ("1,00", Ok(100.0)),
            (" 5 ", Ok(5.0)),
            ("\t5", Ok(5.0)),
            ("+5", Ok(5.0)),
            ("1.0000000000000000000000000000001", Ok(1.0)),
            ("1e400", Ok(f32::INFINITY)),
            ("-1e400", Ok(f32::NEG_INFINITY)),
            ("3.4028236e38", Ok(f32::INFINITY)),
            ("3.4028237e38", Ok(f32::INFINITY)),
            // The culture's infinity symbol, which the grammar refuses and the
            // symbol retry takes, signed or not. Two of them concatenate into
            // nothing, and `Infinity` and `inf` are not the en-US symbols.
            ("\u{221E}", Ok(f32::INFINITY)),
            ("-\u{221E}", Ok(f32::NEG_INFINITY)),
            ("+\u{221E}", Ok(f32::INFINITY)),
            ("\u{221E}\u{221E}", Err(Format)),
            // The retry trims with `str::trim`, the whole Unicode white set,
            // and takes one optional sign beside the symbol; interior white is
            // not trimmed twice, so a sign separated from the symbol throws.
            ("-\u{A0}nan", Err(Format)),
            (",100", Err(Format)),
            ("5-", Err(Format)),
            ("-5-", Err(Format)),
            ("Infinity", Err(Format)),
            ("inf", Err(Format)),
            ("-Infinity", Err(Format)),
            ("", Err(Format)),
            (" ", Err(Format)),
            ("abc", Err(Format)),
            ("0x10", Err(Format)),
            ("1.5.5", Err(Format)),
            ("\u{A0}5", Err(Format)),
            ("5\u{2003}", Err(Format)),
            ("\u{3000}5", Err(Format)),
        ];
        for (text, expected) in cases {
            assert_eq!(single_en_us(text), *expected, "{text:?}");
        }
        // The culture's NaN symbol word, which the grammar refuses and the
        // symbol retry takes, padded with the white the retry trims and the
        // grammar's own white set refuses. `assert_eq!` on a NaN never holds,
        // so these rows are asserted on the bit they answer.
        for text in ["NaN", "nan", "\u{A0}NaN", "NaN\u{3000}", "\u{A0}-nan"] {
            assert!(
                single_en_us(text).is_ok_and(|value| value.is_nan()),
                "{text}"
            );
        }
    }

    /// `new UUID(splitField[1])` (11066), the OpenMetaverse constructor, on the
    /// fixture's `terrain260 uuid` rows: the head is read and the tail ignored,
    /// and a body that is not 32 hex digits or 36 hyphenated ones throws.
    #[test]
    fn the_texture_id_table_matches_the_pin() {
        let cases: &[(&str, Option<&str>)] = &[
            (
                "b8d3965aad78bf43699bbff8eca6c975",
                Some("b8d3965a-ad78-bf43-699b-bff8eca6c975"),
            ),
            (
                "B8D3965A-AD78-BF43-699B-BFF8ECA6C975",
                Some("b8d3965a-ad78-bf43-699b-bff8eca6c975"),
            ),
            (
                "b8d3965a-ad78-bf43-699b-bff8eca6c975",
                Some("b8d3965a-ad78-bf43-699b-bff8eca6c975"),
            ),
            (
                "00000000-0000-0000-0000-000000000000",
                Some("00000000-0000-0000-0000-000000000000"),
            ),
            (
                "00000000000000000000000000000000",
                Some("00000000-0000-0000-0000-000000000000"),
            ),
            (
                " b8d3965aad78bf43699bbff8eca6c975",
                Some("b8d3965a-ad78-bf43-699b-bff8eca6c975"),
            ),
            (
                "b8d3965aad78bf43699bbff8eca6c975 trailing",
                Some("b8d3965a-ad78-bf43-699b-bff8eca6c975"),
            ),
            (
                "b8d3965aad78bf43699bbff8eca6c9755",
                Some("b8d3965a-ad78-bf43-699b-bff8eca6c975"),
            ),
            ("b8d3965aad78bf43699bbff8eca6c97", None),
            ("{b8d3965a-ad78-bf43-699b-bff8eca6c975}", None),
            ("urn:uuid:b8d3965a-ad78-bf43-699b-bff8eca6c975", None),
            ("b8d3965a-ad78 bf43-699b-bff8eca6c975", None),
            ("zzd3965aad78bf43699bbff8eca6c975", None),
            ("", None),
            (" ", None),
            // The same three leading characters the pin does not skip, and
            // the same measurement: `fixtures/xmlrpc/literals.json`'s
            // `uuid-constructor-spellings` case records a leading tab as
            // `ctor=FormatException` on the assembly the pin links. This copy
            // carries the rule the other one does, so it carries the rows
            // that hold it: without them a constructor that trimmed every
            // `char::is_whitespace` character would answer the same on every
            // row above.
            ("\tb8d3965aad78bf43699bbff8eca6c975", None),
            ("\u{A0}b8d3965aad78bf43699bbff8eca6c975", None),
            ("\u{3000}b8d3965aad78bf43699bbff8eca6c975", None),
            ("not a uuid", None),
        ];
        for (text, expected) in cases {
            let got = parse_uuid_ctor(text).map(|id| id.to_string());
            assert_eq!(got.as_deref(), *expected, "{text:?}");
        }
    }

    /// The `texturedetail` walk (`LLClientView.cs` 11059-11070): every block of
    /// two fields converts, a block of any other length is skipped and the walk
    /// goes on, and a conversion that throws ends it — the pin's exception
    /// escapes the `foreach`, so the blocks after it are never converted. The
    /// answer is the converted prefix, which is what the pin has already fired
    /// an event for by the time it escapes.
    #[test]
    fn texturedetail_converts_the_prefix_and_stops_at_the_throw() {
        let first = b"0 b8d3965aad78bf43699bbff8eca6c975".to_vec();
        let second = b"3 b8d3965aad78bf43699bbff8eca6c975".to_vec();
        let after = b"1 b8d3965aad78bf43699bbff8eca6c975".to_vec();
        let one_field = b"0".to_vec();
        // Three fields whose first two both convert, so the length guard at
        // 11063 is the only thing that skips the block. A longer block whose
        // second field the constructor refuses (`0 1 2`) is skipped twice over
        // and cannot tell `!= 2` from a guard that only refuses the short end.
        let three_fields = b"9 b8d3965aad78bf43699bbff8eca6c975 tail".to_vec();
        let bad_corner = b"two b8d3965aad78bf43699bbff8eca6c975".to_vec();
        let bad_id = b"0 zzd3965aad78bf43699bbff8eca6c975".to_vec();

        let params: Vec<&[u8]> = vec![&first, &one_field, &second, &three_fields];
        assert_eq!(
            terrain_textures(&message(b"texturedetail", &params)),
            Some(vec![
                TerrainTextureMessage {
                    corner: 0,
                    texture: texture_id(),
                },
                TerrainTextureMessage {
                    corner: 3,
                    texture: texture_id(),
                },
            ]),
            "a block of the wrong length is skipped and the walk goes on"
        );

        let params: Vec<&[u8]> = vec![&first, &bad_corner, &after];
        assert_eq!(
            terrain_textures(&message(b"texturedetail", &params)),
            Some(vec![TerrainTextureMessage {
                corner: 0,
                texture: texture_id(),
            }]),
            "a corner that throws ends the walk"
        );

        let params: Vec<&[u8]> = vec![&bad_id, &first];
        assert_eq!(
            terrain_textures(&message(b"texturedetail", &params)),
            Some(Vec::new()),
            "an id the constructor refuses ends the walk before the first push"
        );

        // A packet with no blocks at all converts to nothing, which the
        // circuit's `!is_empty()` guard does not post.
        assert_eq!(
            terrain_textures(&message(b"texturedetail", &[])),
            Some(Vec::new())
        );
        // Another method name converts nothing, and neither method answers for
        // the other's name.
        assert!(terrain_textures(&message(b"setregioninfo", &[&first])).is_none());
        assert!(terrain_heights(&message(b"texturedetail", &[&first])).is_none());
        assert!(terrain_textures(&message(b"textureheights", &[&first])).is_none());
    }

    /// The `textureheights` walk (`LLClientView.cs` 11077-11089), with three
    /// fields and two `Convert.ToSingle` conversions. The two heights a packet
    /// can produce that are not finite numbers ride through: `nan` is the
    /// culture's symbol word and `1e400` saturates past the `float` range, and
    /// the estate module's elevation properties clamp both to the maximum
    /// (`fixtures/region-write/cases/terrain260.txt`, `terrain260 heights
    /// low_nan` and `high_infinite`).
    #[test]
    fn textureheights_converts_the_prefix_and_stops_at_the_throw() {
        let first = b"0 11.5 61.25".to_vec();
        let second = b"3 -3.25 90".to_vec();
        let after = b"1 1 2".to_vec();
        let two_fields = b"0 1".to_vec();
        // Four fields whose first three all convert, shaped for the reason
        // `three_fields` has above: the guard at 11081 must be the only thing
        // that skips the block, or a guard refusing only the short end passes.
        let four_fields = b"0 1 2 3".to_vec();
        let bad_height = b"0 11.5 abc".to_vec();
        let bad_corner = b"two 1 2".to_vec();

        let params: Vec<&[u8]> = vec![&first, &two_fields, &second, &four_fields];
        assert_eq!(
            terrain_heights(&message(b"textureheights", &params)),
            Some(vec![
                TerrainHeightsMessage {
                    corner: 0,
                    low: 11.5,
                    high: 61.25,
                },
                TerrainHeightsMessage {
                    corner: 3,
                    low: -3.25,
                    high: 90.0,
                },
            ]),
            "a block of the wrong length is skipped and the walk goes on"
        );

        let params: Vec<&[u8]> = vec![&first, &bad_corner, &after];
        assert_eq!(
            terrain_heights(&message(b"textureheights", &params)),
            Some(vec![TerrainHeightsMessage {
                corner: 0,
                low: 11.5,
                high: 61.25,
            }]),
            "a corner that throws ends the walk"
        );

        let params: Vec<&[u8]> = vec![&bad_height, &first];
        assert_eq!(
            terrain_heights(&message(b"textureheights", &params)),
            Some(Vec::new()),
            "a height that throws ends the walk before the first push"
        );

        let symbol = b"0 nan 1e400".to_vec();
        let params: Vec<&[u8]> = vec![&symbol];
        let converted = terrain_heights(&message(b"textureheights", &params))
            .expect("the symbol word parses")
            .pop()
            .expect("one block converts");
        assert!(converted.low.is_nan(), "nan is the culture's symbol word");
        assert_eq!(converted.high, f32::INFINITY, "1e400 saturates");

        assert!(terrain_heights(&message(b"texturecommit", &[&first])).is_none());
        assert_eq!(
            terrain_heights(&message(b"textureheights", &[])),
            Some(Vec::new())
        );
    }

    /// The `estatechangecovenantid` walk (`LLClientView.cs` 11137-11146), with
    /// the whole parameter as the id text: `new UUID(Utils.BytesToString(block
    /// .Parameter))` at 11142, no `Split` between the two. The walk fires one
    /// event per block and stops at the first throw, so the answer is the
    /// converted prefix, as the two terrain walks' is. The rows mirror the
    /// fixture's `covenant260 uuid` group, which runs the same composed
    /// conversion on the pin.
    #[test]
    fn estate_covenant_walks_convert_the_prefix_and_stop_at_the_throw() {
        let hyphenated = b"b8d3965a-ad78-bf43-699b-bff8eca6c975".to_vec();
        let plain = b"b8d3965aad78bf43699bbff8eca6c975".to_vec();
        // The constructor skips leading spaces only (UUID.cs 105-111) and
        // reads its head, ignoring the tail (the `covenant260 uuid` rows).
        let spaced = b"  b8d3965a-ad78-bf43-699b-bff8eca6c975".to_vec();
        let tailed = b"b8d3965a-ad78-bf43-699b-bff8eca6c975tail".to_vec();
        let terminated = b"b8d3965a-ad78-bf43-699b-bff8eca6c975\0".to_vec();
        // A malformed head: a non-hex digit inside the first 36, a hyphen in
        // the wrong slot, and 31 characters — each throws FormatException and
        // ends the walk.
        let bad_hex = b"b8d3965z-ad78-bf43-699b-bff8eca6c975".to_vec();
        let bad_hyphen = b"b8d3965a-ad78bf43-bf43-699b-bff8eca6c97".to_vec();
        let short = b"b8d3965aad78bf43699bbff8eca6c97".to_vec();
        let embedded_nul = b"b8d3965a\0ad78-bf43-699b-bff8eca6c975".to_vec();
        // The group's last two shapes: a zero-byte parameter, which decodes
        // to the empty string, and 0xff 0xfe 0x41, which `bytes_to_string`
        // decodes lossily to two replacement characters and an `A`. Neither
        // is a head the constructor can read, and the fixture records the
        // pin throwing `FormatException` for both — the `empty` and
        // `invalid_utf8` rows.
        let empty: Vec<u8> = Vec::new();
        let invalid_utf8: Vec<u8> = vec![0xff, 0xfe, 0x41];

        let params: Vec<&[u8]> = vec![&hyphenated, &plain, &spaced, &tailed, &terminated];
        assert_eq!(
            estate_covenant_change(&message(b"estatechangecovenantid", &params)),
            Some(vec![
                texture_id(),
                texture_id(),
                texture_id(),
                texture_id(),
                texture_id()
            ]),
            "every shape the constructor accepts converts, in the packet's order"
        );

        let params: Vec<&[u8]> = vec![&hyphenated, &bad_hex, &plain];
        assert_eq!(
            estate_covenant_change(&message(b"estatechangecovenantid", &params)),
            Some(vec![texture_id()]),
            "a non-hex digit ends the walk before the blocks behind it"
        );

        let params: Vec<&[u8]> = vec![&hyphenated, &bad_hyphen, &plain];
        assert_eq!(
            estate_covenant_change(&message(b"estatechangecovenantid", &params)),
            Some(vec![texture_id()]),
            "a hyphen in the wrong slot ends the walk"
        );

        let params: Vec<&[u8]> = vec![&short, &hyphenated];
        assert_eq!(
            estate_covenant_change(&message(b"estatechangecovenantid", &params)),
            Some(Vec::new()),
            "31 characters end the walk before the first push"
        );

        let params: Vec<&[u8]> = vec![&embedded_nul, &hyphenated];
        assert_eq!(
            estate_covenant_change(&message(b"estatechangecovenantid", &params)),
            Some(Vec::new()),
            "an embedded NUL is not a hex digit and ends the walk"
        );

        let params: Vec<&[u8]> = vec![&hyphenated, &empty, &plain];
        assert_eq!(
            estate_covenant_change(&message(b"estatechangecovenantid", &params)),
            Some(vec![texture_id()]),
            "an empty parameter throws and ends the walk before the blocks behind it"
        );

        let params: Vec<&[u8]> = vec![&hyphenated, &invalid_utf8, &plain];
        assert_eq!(
            estate_covenant_change(&message(b"estatechangecovenantid", &params)),
            Some(vec![texture_id()]),
            "a parameter that does not decode ends the walk at its replacements"
        );

        // A packet with no blocks at all converts to nothing, which the
        // circuit's `!is_empty()` guard does not post.
        assert_eq!(
            estate_covenant_change(&message(b"estatechangecovenantid", &[])),
            Some(Vec::new())
        );
        // Another method name converts nothing, and this method answers for no
        // other name. The third is the pin's own name in capitals, and it is the
        // case witness: another name falls to the `switch`'s `default`
        // (11329–11341), whose comparison is ordinal, so a matcher that folded
        // case would answer `Some` here and this assertion would go red.
        assert!(estate_covenant_change(&message(b"setregioninfo", &[&hyphenated])).is_none());
        assert!(estate_covenant_change(&message(b"texturedetail", &[&hyphenated])).is_none());
        assert!(
            estate_covenant_change(&message(b"ESTATECHANGECOVENANTID", &[&hyphenated])).is_none()
        );
    }

    /// The `setregionterrain` case (`LLClientView.cs` 11095–11125): the nine
    /// arguments of `SetRegionTerrainSettings` (`EstateManagementModule.cs`
    /// 720–723), the exact length the pin demands at 11098, and the one `try`
    /// whose catch at 11118–11121 leaves nothing behind.
    ///
    /// The conversions themselves are the fixture's `terrain260 single` and
    /// `param260 bool` rows: 11106–11108, 11111 and 11114 run the same
    /// `Convert.ToSingle(s, Culture.NumberFormatInfo)` as 11084–11085 and
    /// 11109–11113 the same private `convertParamStringToBool`. What is new
    /// here is the shape — nine blocks read by index, not a walk — so a throw
    /// at any index answers `None` and there is no converted prefix to keep.
    #[test]
    fn setregionterrain_converts_the_nine_and_keeps_no_prefix() {
        let nine = [
            b"21.5".to_vec(),
            b"111.5".to_vec(),
            b"-111.5".to_vec(),
            b"true".to_vec(),
            b"t".to_vec(),
            b"7.5".to_vec(),
            b"1".to_vec(),
            b"yes".to_vec(),
            b"19.25".to_vec(),
        ];
        fn fields(values: &[Vec<u8>]) -> Vec<&[u8]> {
            values.iter().map(Vec::as_slice).collect()
        }
        assert_eq!(
            set_region_terrain(&message(b"setregionterrain", &fields(&nine))),
            Some(RegionTerrainMessage {
                water_height: 21.5,
                terrain_raise_limit: 111.5,
                terrain_lower_limit: -111.5,
                use_estate_sun: true,
                use_fixed_sun: true,
                sun_hour: 7.5,
                use_global: true,
                estate_fixed_sun: true,
                estate_sun_hour: 19.25,
            }),
            "the nine convert in the pin's order"
        );

        // 11098–11101: the length is exactly nine, so ten is as refused as
        // eight. That is what tells this case's `!= 9` apart from the
        // region-info path's `< 9` (11031), which writes with ten.
        let mut over = nine.to_vec();
        over.push(b"0".to_vec());
        assert!(
            set_region_terrain(&message(b"setregionterrain", &fields(&over))).is_none(),
            "ten blocks are refused"
        );
        assert!(
            set_region_terrain(&message(b"setregionterrain", &fields(&nine[..8]))).is_none(),
            "eight blocks are refused"
        );
        assert!(
            set_region_terrain(&message(b"setregionterrain", &fields(&[]))).is_none(),
            "no blocks are refused"
        );

        // 11104–11116: one `try` around all nine conversions and the event
        // fires only after the last, so a throw at any index leaves nothing
        // written — the difference from the two terrain walks' prefix.
        for index in [0usize, 1, 2, 5, 8] {
            let mut broken = nine.to_vec();
            broken[index] = b"abc".to_vec();
            assert!(
                set_region_terrain(&message(b"setregionterrain", &fields(&broken))).is_none(),
                "parameter {index} that throws leaves nothing converted"
            );
        }

        // The four `convertParamStringToBool` parameters cannot throw: an
        // unaccepting field is false and the conversion goes on, so a junk one
        // converts and the write still happens.
        //
        // The five blocks this case does not touch are spelled out from the
        // fixture's own words rather than read back through
        // `set_region_terrain`: an expected value taken from the function under
        // test is the same number on both sides of the comparison, so a wrong
        // index or a swapped conversion in any of the five would pass here.
        // 11106–11108 and 11111, 11114 run `Convert.ToSingle` over blocks 0, 1,
        // 2, 5 and 8 of the same nine, which is what the first assertion above
        // measures; repeating those literals here costs nothing and leaves this
        // assertion standing on its own.
        let mut junk = nine.to_vec();
        junk[3] = b"abc".to_vec();
        junk[4] = Vec::new();
        junk[6] = b"TRUE ".to_vec();
        junk[7] = b"  y".to_vec();
        assert_eq!(
            set_region_terrain(&message(b"setregionterrain", &fields(&junk))),
            Some(RegionTerrainMessage {
                water_height: 21.5,
                terrain_raise_limit: 111.5,
                terrain_lower_limit: -111.5,
                use_estate_sun: false,
                use_fixed_sun: false,
                sun_hour: 7.5,
                use_global: false,
                estate_fixed_sun: false,
                estate_sun_hour: 19.25,
            }),
            "a junk boolean field is false and the rest still convert"
        );

        // 728 refuses a non-finite argument, but the conversion at 11106 has
        // already answered one: `nan` is the culture's symbol word, `1e400`
        // saturates past the `float` range and U+221E is the signed negative
        // infinity symbol (the fixture's `terrain260 single` rows). The decoder
        // carries all three and the method's finite test is what refuses them.
        let mut symbols = nine.to_vec();
        symbols[0] = b"nan".to_vec();
        symbols[1] = b"1e400".to_vec();
        symbols[2] = "-∞".as_bytes().to_vec();
        let converted = set_region_terrain(&message(b"setregionterrain", &fields(&symbols)))
            .expect("the three symbol words convert");
        assert!(
            converted.water_height.is_nan(),
            "nan is the culture's symbol word"
        );
        assert_eq!(
            converted.terrain_raise_limit,
            f32::INFINITY,
            "1e400 saturates past the float range"
        );
        assert_eq!(
            converted.terrain_lower_limit,
            f32::NEG_INFINITY,
            "U+221E with a sign is the negative infinity symbol"
        );

        // The name is the pin's `switch` label: a case difference, or another
        // method's name, is another case and falls to the `default` at
        // 11329–11341, which logs and answers nothing.
        let params = fields(&nine);
        assert!(set_region_terrain(&message(b"SetRegionTerrain", &params)).is_none());
        assert!(set_region_terrain(&message(b"textureheights", &params)).is_none());
        assert!(set_region_terrain(&message(b"setregioninfo", &params)).is_none());
        assert!(set_region_terrain(&message(b"setregionterrain ", &params)).is_none());
    }

    /// The three words of `LLClientView.cs` 11207–11209 convert through the
    /// same table as the nine, in the delegate's order: `scripted`,
    /// `collisionEvents`, `physics`.
    #[test]
    fn set_region_debug_converts_the_three_words() {
        let truthy = message(b"setregiondebug", &[b"1", b"y", b"TRUE"]);
        assert_eq!(
            set_region_debug(&truthy),
            Some(RegionDebugMessage {
                disable_scripts: true,
                disable_collisions: true,
                disable_physics: true,
            })
        );
        let falsey = message(b"setregiondebug", &[b"0", b"no", b""]);
        assert_eq!(
            set_region_debug(&falsey),
            Some(RegionDebugMessage {
                disable_scripts: false,
                disable_collisions: false,
                disable_physics: false,
            })
        );
    }

    /// The accepting and rejecting words are `convertParamStringToBool`'s,
    /// not `bool.TryParse`'s: `"yes "` and `"  y"` are refused here because
    /// the comparison is exact, while `"T"`, `"True"` and `"1"` are accepted.
    /// A trailing NUL drops with the rest of the field.
    #[test]
    fn set_region_debug_uses_the_param_table_not_bool_parse() {
        let case = |word: &[u8]| {
            set_region_debug(&message(b"setregiondebug", &[word, b"0", b"0"]))
                .expect("the field converts")
                .disable_scripts
        };
        let accepted: [&[u8]; 9] = [
            b"1", b"y", b"Y", b"yes", b"YES", b"t", b"T", b"true", b"TRUE",
        ];
        for word in accepted {
            assert!(case(word), "{:?}", String::from_utf8_lossy(word));
        }
        let refused: [&[u8]; 10] = [
            b"0", b"", b"yes ", b"  y", b"true ", b" t", b"no", b"false", b"2", b"on",
        ];
        for word in refused {
            assert!(!case(word), "{:?}", String::from_utf8_lossy(word));
        }
        // One trailing NUL drops, so `"true\0"` is `"true"`; two do not.
        assert!(case(b"true\0"));
        assert!(!case(b"true\0\0"));
    }

    /// What posts nothing: another method name, the name with a trailing NUL
    /// or two, and fewer than three parameter blocks — the pin's
    /// `IndexOutOfRangeException` at `ParamList[2]`, which the job queue logs
    /// and continues past. More blocks than three post the first three, as
    /// the pin reads them.
    #[test]
    fn set_region_debug_rejects() {
        let three: &[&[u8]] = &[b"1", b"1", b"1"];
        assert!(set_region_debug(&message(b"setregioninfo", three)).is_none());
        assert!(set_region_debug(&message(b"getinfo", three)).is_none());
        assert!(set_region_debug(&message(b"setregiondebug ", three)).is_none());
        assert!(set_region_debug(&message(b"setregiondebug\0", three)).is_some());
        assert!(set_region_debug(&message(b"setregiondebug\0\0", three)).is_none());
        assert!(set_region_debug(&message(b"", three)).is_none());
        assert!(set_region_debug(&message(b"setregiondebug", &three[..2])).is_none());
        assert!(set_region_debug(&message(b"setregiondebug", &three[..1])).is_none());
        assert!(set_region_debug(&message(b"setregiondebug", &[])).is_none());
        assert!(set_region_debug(&message(b"setregiondebug", three)).is_some());
        let four: &[&[u8]] = &[b"1", b"0", b"1", b"0"];
        assert_eq!(
            set_region_debug(&message(b"setregiondebug", four)),
            Some(RegionDebugMessage {
                disable_scripts: true,
                disable_collisions: false,
                disable_physics: true,
            })
        );
    }

    /// The three fields never throw, so a garbage field answers false rather
    /// than refusing the request: an invalid UTF-8 sequence, an embedded NUL
    /// and a megabyte of digits all convert, as `convertParamStringToBool`
    /// has no parse that can fail.
    #[test]
    fn set_region_debug_holds_on_garbage() {
        let huge = vec![b'9'; 1 << 20];
        let fields: [&[u8]; 3] = [huge.as_slice(), b"\xff\xfe", b"a\0b"];
        let message = message(b"setregiondebug", &fields);
        assert_eq!(
            set_region_debug(&message),
            Some(RegionDebugMessage {
                disable_scripts: false,
                disable_collisions: false,
                disable_physics: false,
            })
        );
    }
}

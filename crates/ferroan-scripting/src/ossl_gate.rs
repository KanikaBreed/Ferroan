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
//   Source/Phlox.ScriptEngine/OsslGate.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The OSSL permission gate (P4.16), from the pin's `OsslGate.cs`.
//!
//! That file ports `OSSL_Api.CheckThreatLevel` / `CheckThreatLevelTest`
//! (`Source/OpenSim.Region.ScriptEngine.Shared/Api/OSSL_Api.cs` 180–215,
//! 301–530) so a grid operator's `[OSSL]` settings mean the same thing on the
//! SLua host as on YEngine. Every `os*` call goes through the gate before its
//! body; a denied call throws and the script stops. No `os*` body is on this
//! row: the bodies and the call sites are the P4.F1.x rows, and they turn an
//! [`OsslError::Denied`] into the script stop.
//!
//! The keys, all from `[OSSL]`, falling back to `[InWorldz.Phlox]` when that
//! section is absent (`OsslGate.cs` 93):
//!
//! - `AllowOSFunctions` (default true) — the master switch. A value that is
//!   neither `true` nor `false` throws where the pin throws: Nini's
//!   `GetBoolean` raises, and [`OsslGate::new`] answers
//!   [`OsslConfigError::Boolean`].
//! - `OSFunctionThreatLevel` (default VeryLow) — the highest threat an
//!   ungated function may carry. An unknown word falls back to VeryLow, as
//!   the pin's switch does.
//! - `PermissionErrorToOwner` (default false) — prefixes a thrown message
//!   with `(OWNER)`.
//! - `Allow_<function>` — `true`, `false`, or a comma list of owner UUIDs
//!   and/or `PARCEL_OWNER`, `PARCEL_GROUP_MEMBER`, `ESTATE_MANAGER`,
//!   `ESTATE_OWNER`, `ACTIVE_GOD`, `GOD`, `GRID_GOD`.
//! - `Creators_<function>` — a comma list of script-creator UUIDs.
//!
//! A function with no `Allow_` or `Creators_` line uses the threat test:
//! allowed when its threat is at or below the configured maximum (VeryLow by
//! default), refused above it (`OsslGate.cs` 138–142, 208–212). With the
//! shipped `config-include/osslDefaultEnable.ini` omitted, `[OSSL]` stays
//! empty and every function takes that test at `VeryLow` — the comment in
//! `RegionServer.ini.example` that says the functions are disabled is
//! [TB160](../../../docs/TRANQUILLITY_BUGS.md).
//!
//! Estate and parcel role tokens need Phase 5 estate and parcel data, and the
//! god tokens need the scene's presence and permissions. Until then the row
//! ships [`NoWorld`], which grants no role token: a call allowed only for
//! `PARCEL_OWNER`, `PARCEL_GROUP_MEMBER`, `ESTATE_MANAGER`, `ESTATE_OWNER`,
//! `GRID_GOD`, `GOD` or `ACTIVE_GOD` is refused with the pin's text. Owner
//! UUIDs and creator UUIDs are granted from the call itself. A later row
//! passes a world backed by the scene, and the decision code below is the
//! pin's, unchanged.
//!
//! The gate bounds three sizes the pin does not. The function name stops at
//! [`OSSL_FUNCTION_BYTES`] before the `Allow_` key is built. The per-function
//! cache stops at [`OSSL_FUNCTIONS`] entries; past that the line is parsed per
//! call and not stored. One `Allow_` or `Creators_` line stops at
//! [`OSSL_LIST_ENTRIES`] comma entries; past that the entries are dropped.
//! Each reports through `ferroan-diag` and has a row in `docs/LIMITS.md`.

use std::collections::HashMap;
use std::error::Error;
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use ferroan_config::Config;
use ferroan_diag::{
    Kind, OSSL_FUNCTION_BYTES as OSSL_FUNCTION_BYTES_ID, OSSL_FUNCTIONS as OSSL_FUNCTIONS_ID,
    OSSL_LIST_ENTRIES as OSSL_LIST_ENTRIES_ID, drop_bound, refuse,
};
use uuid::Uuid;

/// The route name a gate refusal readout carries.
const ROUTE: &str = "ossl.gate";

/// The longest function name the gate accepts, in bytes (`ossl.function-bytes`).
/// The pin builds `"Allow_" + function` with no cap; Ferroan refuses first.
pub const OSSL_FUNCTION_BYTES: usize = 255;

/// Per-function entries the gate caches (`ossl.functions`). The pin's
/// dictionary has no cap; past this the line is parsed per call and not
/// stored.
pub const OSSL_FUNCTIONS: usize = 1024;

/// Comma entries one `Allow_` or `Creators_` line may hold
/// (`ossl.list-entries`). The pin splits with no cap; past this the entries
/// are dropped.
pub const OSSL_LIST_ENTRIES: usize = 256;

/// `OpenSim.Framework.PermissionMask.Modify` (`Util.cs` 54): the bit the
/// creator check reads off `TaskInventoryItem.CurrentPermissions`.
const PERMISSION_MODIFY: u32 = 1 << 14;

/// The pin's `AllowedControlFlags` (`OsslGate.cs` 62–68).
const THREATLEVEL: u32 = 1;
const ALL: u32 = 2;
const OWNER_UUID: u32 = 4;
const CREATOR_UUID: u32 = 8;
const PARCEL_OWNER: u32 = 16;
const PARCEL_GROUP_MEMBER: u32 = 32;
const ESTATE_MANAGER: u32 = 64;
const ESTATE_OWNER: u32 = 128;
const ACTIVE_GOD: u32 = 256;
const GOD: u32 = 512;
const GRID_GOD: u32 = 1024;

/// One function's threat level, from the pin's `ThreatLevel` enum
/// (`IOSSL_Api.cs` 49). The order is the pin's: a call is allowed when its
/// level is at or below the configured maximum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ThreatLevel {
    /// `NoAccess = -1`.
    NoAccess = -1,
    /// Function is no threat at all.
    None = 0,
    /// Abuse can cause a nuisance to the region operator.
    Nuisance = 1,
    /// Extreme abuse can impair region functioning.
    VeryLow = 2,
    /// Intentional abuse can cause crashes or malfunction.
    Low = 3,
    /// Intentional abuse can cause denial of service and crashes.
    Moderate = 4,
    /// Casual abuse can impair functionality or deny service.
    High = 5,
    /// Even normal use may impair the region severely.
    VeryHigh = 6,
    /// Even casual use endangers region stability.
    Severe = 7,
}

impl ThreatLevel {
    /// The pin's enum name, as a thrown message prints it.
    pub fn word(self) -> &'static str {
        match self {
            Self::NoAccess => "NoAccess",
            Self::None => "None",
            Self::Nuisance => "Nuisance",
            Self::VeryLow => "VeryLow",
            Self::Low => "Low",
            Self::Moderate => "Moderate",
            Self::High => "High",
            Self::VeryHigh => "VeryHigh",
            Self::Severe => "Severe",
        }
    }

    /// The `OSFunctionThreatLevel` word, as the pin's switch reads it
    /// (`OsslGate.cs` 97–108). An unknown word is VeryLow.
    fn from_word(word: &str) -> Self {
        match word {
            "NoAccess" => Self::NoAccess,
            "None" => Self::None,
            "VeryLow" => Self::VeryLow,
            "Low" => Self::Low,
            "Moderate" => Self::Moderate,
            "High" => Self::High,
            "VeryHigh" => Self::VeryHigh,
            "Severe" => Self::Severe,
            _ => Self::VeryLow,
        }
    }
}

impl fmt::Display for ThreatLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.word())
    }
}

/// The parcel facts the gate reads for `PARCEL_OWNER` and
/// `PARCEL_GROUP_MEMBER` (`OsslGate.cs` 219–228): one `ILandObject`'s
/// `LandData.OwnerID` and `LandData.GroupID`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LandFacts {
    /// `LandData.OwnerID`.
    pub owner_id: Uuid,
    /// `LandData.GroupID`.
    pub group_id: Uuid,
}

/// The scene facts the pin's `Test` reads through `Scene` (`OsslGate.cs`
/// 219–239): the land at the host position, the estate owner and managers,
/// and the three god checks. A row later than this one passes a world backed
/// by the scene; this row ships [`NoWorld`].
pub trait OsslWorld {
    /// `world.LandChannel.GetLandObject(host.AbsolutePosition)`, or `None`
    /// when the position holds no land.
    fn land(&self, position: [f32; 3]) -> Option<LandFacts>;

    /// `world.RegionInfo.EstateSettings.EstateOwner` (`OsslGate.cs`
    /// 229–230). A scene-backed world always answers `Some`: the pin's
    /// `RegionInfo` never lacks estate settings, and an unset estate owner
    /// is the zero UUID, compared as the pin compares it. A world with no
    /// estate to read answers `None`, so `ESTATE_OWNER` is refused for
    /// every caller; [`NoWorld`] answers `None`.
    fn estate_owner(&self) -> Option<Uuid>;

    /// `world.RegionInfo.EstateSettings.IsEstateManagerOrOwner(caller)`
    /// (`EstateSettings.cs` 376: the owner or a manager).
    fn is_estate_manager_or_owner(&self, caller: Uuid) -> bool;

    /// `world.Permissions.IsGridGod(caller)`.
    fn is_grid_god(&self, caller: Uuid) -> bool;

    /// `world.Permissions.IsAdministrator(caller)`.
    fn is_administrator(&self, caller: Uuid) -> bool;

    /// `world.GetScenePresence(caller)` is present, not deleted and a god
    /// (`OsslGate.cs` 235–239).
    fn active_god(&self, caller: Uuid) -> bool;
}

/// This row's stub: no role token is granted. Estate and parcel tokens need
/// Phase 5 data, and the god tokens need the scene's presence and
/// permissions; the row says so, and a call allowed only for a role token is
/// refused with the pin's text.
#[derive(Debug, Clone, Copy)]
pub struct NoWorld;

impl OsslWorld for NoWorld {
    fn land(&self, _position: [f32; 3]) -> Option<LandFacts> {
        None
    }

    fn estate_owner(&self) -> Option<Uuid> {
        None
    }

    fn is_estate_manager_or_owner(&self, _caller: Uuid) -> bool {
        false
    }

    fn is_grid_god(&self, _caller: Uuid) -> bool {
        false
    }

    fn is_administrator(&self, _caller: Uuid) -> bool {
        false
    }

    fn active_god(&self, _caller: Uuid) -> bool {
        false
    }
}

/// One script inventory item's facts, from the pin's `TaskInventoryItem`
/// (`OsslGate.cs` 216, 224–227, 242–245).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemFacts {
    /// `item.OwnerID`.
    pub owner_id: Uuid,
    /// `item.CreatorID`.
    pub creator_id: Uuid,
    /// `item.GroupID`.
    pub group_id: Uuid,
    /// `item.CurrentPermissions`.
    pub current_permissions: u32,
}

/// One gated call's host and item (`OsslGate.cs` 121, 216).
#[derive(Debug, Clone, Copy)]
pub struct CallContext<'a> {
    /// `host.OwnerID`. The `OWNERUUID` grant reads this, not the item owner.
    pub host_owner: Uuid,
    /// `host.AbsolutePosition`, the land lookup position.
    pub host_position: [f32; 3],
    /// The script's inventory item, or `None` when the pin has none.
    pub item: Option<&'a ItemFacts>,
}

/// The host and item facts one script's gated calls read, held by the script
/// thread for the drives of a rezzed session (Q347). The pin reads them off
/// the host prim and the item at the call itself (`OsslGate.cs` 121); the
/// thread holds them for the session instead, because the shim's drive does
/// not cross the boundary. A script whose facts the thread does not hold — a
/// restored thread, a default-script run — drives with the nil host and no
/// item, which refuses the owner and creator grants those reads would have
/// answered and leaves the threat test and the `Allow_` lines standing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateFacts {
    /// `host.OwnerID`.
    pub host_owner: Uuid,
    /// `host.AbsolutePosition`, the land lookup position.
    pub host_position: [f32; 3],
    /// The script's inventory item, or `None` when the pin has none.
    pub item: Option<ItemFacts>,
}

impl Default for GateFacts {
    fn default() -> Self {
        Self {
            host_owner: Uuid::nil(),
            host_position: [0.0; 3],
            item: None,
        }
    }
}

impl GateFacts {
    /// The call context one gated call reads.
    pub fn call_context(&self) -> CallContext<'_> {
        CallContext {
            host_owner: self.host_owner,
            host_position: self.host_position,
            item: self.item.as_ref(),
        }
    }
}

/// What a denied call carries. `Denied` holds the exact text the pin throws
/// (the `(OWNER)` prefix included, for [`OsslGate::check`] and
/// [`OsslGate::check_call`]); a later `os*` row turns it into the script stop.
/// `FunctionName` is Ferroan's own refusal of a name over
/// [`OSSL_FUNCTION_BYTES`], reported through `ferroan-diag`; the pin has no
/// such case because its names are code, and so are Ferroan's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OsslError {
    /// The pin threw; `message` is the thrown text, verbatim.
    Denied {
        /// The exact thrown text.
        message: String,
    },
    /// The function name is longer than [`OSSL_FUNCTION_BYTES`].
    FunctionName,
}

impl fmt::Display for OsslError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Denied { message } => f.write_str(message),
            Self::FunctionName => {
                write!(f, "ossl function name is over {OSSL_FUNCTION_BYTES} bytes")
            }
        }
    }
}

impl Error for OsslError {}

/// The gate constructor's structured error. Nini's `GetBoolean` raises on a
/// value that is neither `true` nor `false` (`OsslGate.cs` 94–95), and the
/// pin's constructor throws with it; Ferroan answers this instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OsslConfigError {
    /// The key holds neither `true` nor `false`, case-insensitive.
    Boolean {
        /// The section the gate reads.
        section: String,
        /// `AllowOSFunctions` or `PermissionErrorToOwner`.
        key: &'static str,
        /// The stored value.
        value: String,
    },
}

impl fmt::Display for OsslConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Boolean {
                section,
                key,
                value,
            } => {
                write!(
                    f,
                    "[{section}] {key}: expected true or false, got {value:?}"
                )
            }
        }
    }
}

impl Error for OsslConfigError {}

#[derive(Debug, Default)]
struct FunctionPerms {
    control: u32,
    owners: Vec<Uuid>,
    creators: Vec<Uuid>,
}

/// The OSSL gate for one region's resolved configuration.
///
/// [`Self::new`] picks `[OSSL]` when that section exists, even when it is
/// empty, and `[InWorldz.Phlox]` otherwise (`OsslGate.cs` 93). The gate is
/// built once and shared; the per-function table parses a line on its first
/// call and caches it, as the pin's dictionary does.
#[derive(Debug)]
pub struct OsslGate {
    section: Option<&'static str>,
    keys: Vec<(String, String)>,
    enabled: bool,
    error_to_owner: bool,
    max_threat: ThreatLevel,
    perms: Mutex<HashMap<String, Arc<FunctionPerms>>>,
}

impl OsslGate {
    /// Read the gate from a resolved configuration.
    ///
    /// An `AllowOSFunctions` or `PermissionErrorToOwner` value that is
    /// neither `true` nor `false` (case-insensitive, after the parser's
    /// trim) is [`OsslConfigError::Boolean`], where the pin's constructor
    /// throws Nini's `ArgumentException`.
    pub fn new(config: &Config) -> Result<Self, OsslConfigError> {
        let section: Option<&'static str> = if config.section_names().any(|name| name == "OSSL") {
            Some("OSSL")
        } else if config.section_names().any(|name| name == "InWorldz.Phlox") {
            Some("InWorldz.Phlox")
        } else {
            None
        };
        let keys: Vec<(String, String)> = match section {
            Some(name) => config
                .keys(name)
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .collect(),
            None => Vec::new(),
        };
        let enabled = boolean_value(&keys, section, "AllowOSFunctions", true)?;
        let error_to_owner = boolean_value(&keys, section, "PermissionErrorToOwner", false)?;
        let threat = keys
            .iter()
            .find(|(name, _)| name == "OSFunctionThreatLevel")
            .map(|(_, value)| value.as_str())
            .unwrap_or("VeryLow");
        let max_threat = ThreatLevel::from_word(threat);
        Ok(Self {
            section,
            keys,
            enabled,
            error_to_owner,
            max_threat,
            perms: Mutex::new(HashMap::new()),
        })
    }

    /// The section the gate reads: `OSSL`, `InWorldz.Phlox`, or `None`.
    pub fn used_section(&self) -> Option<&'static str> {
        self.section
    }

    /// `Enabled` (`OsslGate.cs` 111): the master switch.
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// `MaxThreatLevel` (`OsslGate.cs` 112).
    pub fn max_threat_level(&self) -> ThreatLevel {
        self.max_threat
    }

    /// The bare `Check()` (`OsslGate.cs` 115–119): the master switch only.
    /// `Err` carries the exact text the pin throws, `(OWNER)` included.
    pub fn check(&self) -> Result<(), OsslError> {
        if self.enabled {
            return Ok(());
        }
        Err(OsslError::Denied {
            message: self.prefix().to_owned()
                + "OSSL Permission Error: All unsafe OSSL funtions disabled",
        })
    }

    /// `Test` (`OsslGate.cs` 133–247): `Ok` when the script may call the
    /// function, `Err` carrying the pin's reason text verbatim.
    pub fn test(
        &self,
        level: ThreatLevel,
        function: &str,
        caller: &CallContext<'_>,
        world: &dyn OsslWorld,
    ) -> Result<(), OsslError> {
        if function.len() > OSSL_FUNCTION_BYTES {
            let observed = u64::try_from(function.len()).unwrap_or(u64::MAX);
            refuse(
                OSSL_FUNCTION_BYTES_ID,
                Kind::Hard,
                OSSL_FUNCTION_BYTES as u64,
                observed,
                ROUTE,
            );
            return Err(OsslError::FunctionName);
        }
        let perms = self.perms_for(function);
        self.decide(level, function, &perms, caller, world)
    }

    /// `Check(level, function, world, host, item)` (`OsslGate.cs` 121–128):
    /// the master switch and [`Self::test`]. `Err` carries the exact text
    /// the pin throws.
    pub fn check_call(
        &self,
        level: ThreatLevel,
        function: &str,
        caller: &CallContext<'_>,
        world: &dyn OsslWorld,
    ) -> Result<(), OsslError> {
        if !self.enabled {
            return Err(OsslError::Denied {
                message: self.prefix().to_owned()
                    + "OSSL Permission Error: All unsafe OSSL funtions disabled",
            });
        }
        match self.test(level, function, caller, world) {
            Ok(()) => Ok(()),
            Err(OsslError::Denied { message }) => Err(OsslError::Denied {
                message: self.prefix().to_owned() + "OSSL Permission Error: " + &message,
            }),
            Err(other) => Err(other),
        }
    }

    fn decide(
        &self,
        level: ThreatLevel,
        function: &str,
        perms: &FunctionPerms,
        caller: &CallContext<'_>,
        world: &dyn OsslWorld,
    ) -> Result<(), OsslError> {
        let control = perms.control;
        if control == THREATLEVEL {
            // `OsslGate.cs` 208–212.
            if level <= self.max_threat {
                return Ok(());
            }
            return Err(OsslError::Denied {
                message: format!(
                    "{function} permission denied.  Allowed threat level is {} but function threat level is {level}",
                    self.max_threat
                ),
            });
        }
        if control == 0 {
            return Err(OsslError::Denied {
                message: format!("{function} disabled in region configuration"),
            });
        }
        if control == ALL {
            return Ok(());
        }

        // `OsslGate.cs` 216: the item owner, else the host owner.
        let owner_id = match caller.item {
            Some(item) => item.owner_id,
            None => caller.host_owner,
        };
        if control & OWNER_UUID != 0 && perms.owners.contains(&caller.host_owner) {
            return Ok(());
        }
        if control & PARCEL_OWNER != 0
            && let Some(land) = world.land(caller.host_position)
            && land.owner_id == owner_id
        {
            return Ok(());
        }
        if control & PARCEL_GROUP_MEMBER != 0
            && let Some(item) = caller.item
            && let Some(land) = world.land(caller.host_position)
            && land.group_id == item.group_id
            && !land.group_id.is_nil()
        {
            return Ok(());
        }
        if control & ESTATE_OWNER != 0
            && world
                .estate_owner()
                .is_some_and(|estate| estate == owner_id)
        {
            return Ok(());
        }
        if control & ESTATE_MANAGER != 0 && world.is_estate_manager_or_owner(owner_id) {
            return Ok(());
        }
        if control & GRID_GOD != 0 && world.is_grid_god(owner_id) {
            return Ok(());
        }
        if control & GOD != 0 && world.is_administrator(owner_id) {
            return Ok(());
        }
        if control & ACTIVE_GOD != 0 && world.active_god(owner_id) {
            return Ok(());
        }
        if control & CREATOR_UUID == 0 {
            return Err(OsslError::Denied {
                message: format!("{function} permission denied"),
            });
        }
        let Some(item) = caller.item else {
            return Err(OsslError::Denied {
                message: format!(
                    "{function} permission denied. Script creator is not in the list of users allowed to execute this function and prim owner also has no permission"
                ),
            });
        };
        if !perms.creators.contains(&item.creator_id) {
            return Err(OsslError::Denied {
                message: format!(
                    "{function} permission denied. Script creator is not in the list of users allowed to execute this function and prim owner also has no permission"
                ),
            });
        }
        if item.creator_id != item.owner_id && (item.current_permissions & PERMISSION_MODIFY) != 0 {
            return Err(OsslError::Denied {
                message: format!("{function} permission denied. Script creator is not prim owner"),
            });
        }
        Ok(())
    }

    /// The cached permissions for one function, parsed on the first call.
    /// Past [`OSSL_FUNCTIONS`] entries the parse is not stored and the line
    /// is parsed per call; the verdict is the same either way.
    fn perms_for(&self, function: &str) -> Arc<FunctionPerms> {
        {
            let cache = lock(&self.perms);
            if let Some(hit) = cache.get(function) {
                return Arc::clone(hit);
            }
        }
        let parsed = self.parse_perms(function);
        let full = {
            let mut cache = lock(&self.perms);
            if let Some(hit) = cache.get(function) {
                return Arc::clone(hit);
            }
            if cache.len() >= OSSL_FUNCTIONS {
                true
            } else {
                cache.insert(function.to_owned(), Arc::clone(&parsed));
                false
            }
        };
        if full {
            // The readout runs with no gate lock held, as the other two
            // bounds do: ferroan-diag takes its own lock and may log.
            let cap = OSSL_FUNCTIONS as u64;
            drop_bound(OSSL_FUNCTIONS_ID, Kind::Soft, cap, cap + 1, ROUTE);
            return parsed;
        }
        parsed
    }

    /// `OsslGate.cs` 135–205: one function's `Allow_` and `Creators_` lines.
    fn parse_perms(&self, function: &str) -> Arc<FunctionPerms> {
        let owner_perm = self.get(&format!("Allow_{function}")).unwrap_or("");
        let creator_perm = self.get(&format!("Creators_{function}")).unwrap_or("");
        let mut perms = FunctionPerms::default();
        if is_null_or_whitespace(owner_perm) && is_null_or_whitespace(creator_perm) {
            perms.control = THREATLEVEL;
            return Arc::new(perms);
        }
        if let Some(allowed) = dotnet_bool(owner_perm) {
            // `OsslGate.cs` 146–149: a boolean line is honoured, and the
            // `Creators_` line is not parsed at all.
            if allowed {
                perms.control = ALL;
            }
            return Arc::new(perms);
        }
        if !is_null_or_whitespace(owner_perm) {
            let mut error = false;
            for (index, id) in owner_perm.split(',').enumerate() {
                if index >= OSSL_LIST_ENTRIES {
                    let cap = OSSL_LIST_ENTRIES as u64;
                    drop_bound(OSSL_LIST_ENTRIES_ID, Kind::Hard, cap, cap + 1, ROUTE);
                    break;
                }
                // `OsslGate.cs` 157: trim, then upper.
                let current = id.trim().to_uppercase();
                match current.as_str() {
                    "" => {}
                    "PARCEL_OWNER" => perms.control |= PARCEL_OWNER,
                    "PARCEL_GROUP_MEMBER" => perms.control |= PARCEL_GROUP_MEMBER,
                    "ESTATE_MANAGER" => perms.control |= ESTATE_MANAGER,
                    "ESTATE_OWNER" => perms.control |= ESTATE_OWNER,
                    "ACTIVE_GOD" => perms.control |= ACTIVE_GOD,
                    "GOD" => perms.control |= GOD,
                    "GRID_GOD" => perms.control |= GRID_GOD,
                    _ => match parse_openmetaverse_uuid(&current) {
                        Some(uuid) if !uuid.is_nil() => {
                            perms.owners.push(uuid);
                            perms.control |= OWNER_UUID;
                        }
                        // A zero UUID is skipped without an error (171–177).
                        Some(_) => {}
                        None => error = true,
                    },
                }
            }
            if error {
                tracing::warn!("[OSSLENABLE]: error parsing line Allow_{function} = {owner_perm}");
            }
        }
        if !is_null_or_whitespace(creator_perm) {
            let mut error = false;
            for (index, id) in creator_perm.split(',').enumerate() {
                if index >= OSSL_LIST_ENTRIES {
                    let cap = OSSL_LIST_ENTRIES as u64;
                    drop_bound(OSSL_LIST_ENTRIES_ID, Kind::Hard, cap, cap + 1, ROUTE);
                    break;
                }
                // `OsslGate.cs` 189: trim only, no upper.
                match parse_openmetaverse_uuid(id.trim()) {
                    Some(uuid) if !uuid.is_nil() => {
                        perms.creators.push(uuid);
                        perms.control |= CREATOR_UUID;
                    }
                    Some(_) => {}
                    None => error = true,
                }
            }
            if error {
                tracing::warn!(
                    "[OSSLENABLE]: error parsing line Creators_{function} = {creator_perm}"
                );
            }
        }
        Arc::new(perms)
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.keys
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    fn prefix(&self) -> &'static str {
        if self.error_to_owner { "(OWNER)" } else { "" }
    }
}

/// Nini's `GetBoolean` on one key: the stored value, `true`/`false`
/// case-insensitive, raises otherwise (`OsslGate.cs` 94–95).
fn boolean_value(
    keys: &[(String, String)],
    section: Option<&'static str>,
    key: &'static str,
    default: bool,
) -> Result<bool, OsslConfigError> {
    match keys
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
    {
        None => Ok(default),
        Some(value) => dotnet_bool(value).ok_or_else(|| OsslConfigError::Boolean {
            section: section.unwrap_or("").to_owned(),
            key,
            value: value.to_owned(),
        }),
    }
}

fn lock<R>(mutex: &Mutex<R>) -> MutexGuard<'_, R> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poison) => poison.into_inner(),
    }
}

/// `string.IsNullOrWhiteSpace`: trim on the Unicode whitespace set, then
/// empty.
fn is_null_or_whitespace(text: &str) -> bool {
    text.trim().is_empty()
}

/// .NET `bool.TryParse` on a stored value: trim, then `true` or `false`,
/// case-insensitive. Anything else is `None`, and the pin's list branch
/// takes it.
pub(crate) fn dotnet_bool(text: &str) -> Option<bool> {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("true") {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// OpenMetaverse `UUID.TryParse` at the pin (`UUID.cs` 851, the SSE4.2 path
/// every x64 host runs): at least 32 UTF-16 code units after leading spaces;
/// either `8-4-4-4-12` with dashes at units 8, 13, 18 and 23 and only spaces
/// after unit 35, or 32 hex digits with only spaces after unit 31; every hex
/// position one of `0-9`, `a-f`, `A-F`. Indices are UTF-16 code units, as
/// `char*` is in the pin; a surrogate pair counts as two.
fn parse_openmetaverse_uuid(text: &str) -> Option<Uuid> {
    let units: Vec<u16> = text.encode_utf16().collect();
    let mut start = 0;
    while start < units.len() && units[start] == u16::from(b' ') {
        start += 1;
    }
    let len = units.len() - start;
    if len < 32 {
        return None;
    }
    let s = &units[start..];
    let mut out = [0u8; 16];
    if s[8] == u16::from(b'-') {
        if len < 36 {
            return None;
        }
        if s[36..].iter().any(|unit| *unit != u16::from(b' ')) {
            return None;
        }
        if s[13] != u16::from(b'-') || s[18] != u16::from(b'-') || s[23] != u16::from(b'-') {
            return None;
        }
        const DASHED: [usize; 16] = [0, 2, 4, 6, 9, 11, 14, 16, 19, 21, 24, 26, 28, 30, 32, 34];
        for (index, position) in DASHED.iter().enumerate() {
            out[index] = hex_pair(s, *position)?;
        }
    } else {
        if s[32..].iter().any(|unit| *unit != u16::from(b' ')) {
            return None;
        }
        for (index, slot) in out.iter_mut().enumerate() {
            *slot = hex_pair(s, index * 2)?;
        }
    }
    Some(Uuid::from_bytes(out))
}

fn hex_pair(units: &[u16], position: usize) -> Option<u8> {
    let high = hex_nibble(units[position])?;
    let low = hex_nibble(units[position + 1])?;
    Some((high << 4) | low)
}

/// `Utils.HexNibble` (`UtilsConversions.cs` 2574): the SIMD path the pin runs
/// accepts `0-9`, `a-f` and `A-F` and rejects everything else.
fn hex_nibble(unit: u16) -> Option<u8> {
    const DIGITS: std::ops::RangeInclusive<u16> = b'0' as u16..=b'9' as u16;
    const LOWER: std::ops::RangeInclusive<u16> = b'a' as u16..=b'f' as u16;
    const UPPER: std::ops::RangeInclusive<u16> = b'A' as u16..=b'F' as u16;
    if DIGITS.contains(&unit) {
        Some(unit as u8 - b'0')
    } else if LOWER.contains(&unit) {
        Some(unit as u8 - b'a' + 10)
    } else if UPPER.contains(&unit) {
        Some(unit as u8 - b'A' + 10)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> Uuid {
        text.parse().expect("test UUID")
    }

    fn gate_from(text: &str) -> OsslGate {
        OsslGate::new(&Config::parse(text).unwrap()).unwrap()
    }

    fn caller(host_owner: Uuid) -> CallContext<'static> {
        CallContext {
            host_owner,
            host_position: [0.0; 3],
            item: None,
        }
    }

    const HOST_TEXT: &str = "00000000-0000-0000-0000-000000000001";
    const OTHER_TEXT: &str = "00000000-0000-0000-0000-000000000002";

    #[test]
    fn no_sections_read_the_defaults() {
        let gate = gate_from("[Startup]\nPhysics = ubODE\n");
        assert_eq!(gate.used_section(), None);
        assert!(gate.enabled());
        assert_eq!(gate.max_threat_level(), ThreatLevel::VeryLow);
        assert!(gate.check().is_ok());
        // The threat test: VeryLow and below pass, Low and above refuse.
        let host = id(HOST_TEXT);
        let context = caller(host);
        assert!(
            gate.test(ThreatLevel::VeryLow, "osWhatever", &context, &NoWorld)
                .is_ok()
        );
        match gate.test(ThreatLevel::Low, "osWhatever", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => assert_eq!(
                message,
                "osWhatever permission denied.  Allowed threat level is VeryLow but function threat level is Low"
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_oss_section_wins_even_when_empty() {
        // `OsslGate.cs` 93: `Configs["OSSL"] ?? Configs[engineSection]`. An
        // existing but empty [OSSL] is not null, so [InWorldz.Phlox] is not
        // read. This is the TB160 shape: the include omitted, the section
        // left behind.
        let gate = gate_from("[OSSL]\n[InWorldz.Phlox]\nAllowOSFunctions = false\n");
        assert_eq!(gate.used_section(), Some("OSSL"));
        assert!(gate.enabled());
        let context = caller(id(HOST_TEXT));
        assert!(
            gate.test(ThreatLevel::VeryLow, "osWhatever", &context, &NoWorld)
                .is_ok()
        );
    }

    #[test]
    fn the_engine_section_is_read_when_oss_is_absent() {
        let gate = gate_from(
            "[InWorldz.Phlox]\nAllowOSFunctions = false\nPermissionErrorToOwner = true\n",
        );
        assert_eq!(gate.used_section(), Some("InWorldz.Phlox"));
        assert!(!gate.enabled());
        match gate.check() {
            Err(OsslError::Denied { message }) => assert_eq!(
                message,
                "(OWNER)OSSL Permission Error: All unsafe OSSL funtions disabled"
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn section_names_are_case_sensitive() {
        // Nini's Configs lookup is ordinal; [ossl] is not [OSSL].
        let gate = gate_from("[ossl]\nAllowOSFunctions = false\n");
        assert_eq!(gate.used_section(), None);
        assert!(gate.enabled());
    }

    #[test]
    fn a_garbage_boolean_is_a_structured_error() {
        // Nini's GetBoolean raises on a value that is not true or false; the
        // pin's constructor throws with it.
        match OsslGate::new(&Config::parse("[OSSL]\nAllowOSFunctions = yes\n").unwrap()) {
            Err(OsslConfigError::Boolean {
                section,
                key,
                value,
            }) => {
                assert_eq!(section, "OSSL");
                assert_eq!(key, "AllowOSFunctions");
                assert_eq!(value, "yes");
            }
            other => panic!("{other:?}"),
        }
        match OsslGate::new(&Config::parse("[OSSL]\nPermissionErrorToOwner = 1\n").unwrap()) {
            Err(error) => assert!(matches!(
                error,
                OsslConfigError::Boolean { key, .. } if key == "PermissionErrorToOwner"
            )),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_true_line_allows_and_a_false_line_disables() {
        let gate = gate_from(
            "[OSSL]\nAllow_osTest = true\nAllow_osOff = false\nAllow_osBoth = true\nCreators_osBoth = 00000000-0000-0000-0000-000000000009\n",
        );
        let context = caller(id(OTHER_TEXT));
        // `true` allows any threat for anyone; the Creators_ line is not
        // parsed once Allow_ is a boolean (`OsslGate.cs` 146–150).
        assert!(
            gate.test(ThreatLevel::Severe, "osTest", &context, &NoWorld)
                .is_ok()
        );
        assert!(
            gate.test(ThreatLevel::Severe, "osBoth", &context, &NoWorld)
                .is_ok()
        );
        match gate.test(ThreatLevel::VeryLow, "osOff", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osOff disabled in region configuration")
            }
            other => panic!("{other:?}"),
        }
        // `false` also ignores the Creators_ line.
        let gate = gate_from(
            "[OSSL]\nAllow_osOff = false\nCreators_osOff = 00000000-0000-0000-0000-000000000009\n",
        );
        match gate.test(ThreatLevel::VeryLow, "osOff", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osOff disabled in region configuration")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_case_variant_of_true_is_honoured() {
        let gate = gate_from("[OSSL]\nAllow_osTest = TRUE\n");
        let context = caller(id(OTHER_TEXT));
        assert!(
            gate.test(ThreatLevel::Severe, "osTest", &context, &NoWorld)
                .is_ok()
        );
    }

    #[test]
    fn a_non_boolean_line_falls_to_the_list_and_a_junk_token_disables() {
        // "yes" is not a bool, so the list branch runs; "YES" is neither a
        // token nor a UUID, the line logs an error, and no flag is set:
        // control 0 is "disabled in region configuration".
        let gate = gate_from("[OSSL]\nAllow_osTest = yes\n");
        let context = caller(id(HOST_TEXT));
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osTest disabled in region configuration")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_blank_line_pair_falls_to_the_threat_test() {
        let gate = gate_from("[OSSL]\nAllow_osTest =   \n");
        let context = caller(id(HOST_TEXT));
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld)
                .is_ok()
        );
        assert!(
            gate.test(ThreatLevel::High, "osTest", &context, &NoWorld)
                .is_err()
        );
    }

    #[test]
    fn an_owner_uuid_grants_the_host_owner() {
        let gate = gate_from(
            "[OSSL]\nAllow_osTest = 00000000-0000-0000-0000-000000000001, PARCEL_OWNER\n",
        );
        // The OWNERUUID grant reads the host owner, not the item owner
        // (`OsslGate.cs` 217).
        let host = id(HOST_TEXT);
        let other = id(OTHER_TEXT);
        let item = ItemFacts {
            owner_id: other,
            creator_id: other,
            group_id: Uuid::nil(),
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: host,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld)
                .is_ok()
        );
        let context = caller(other);
        // PARCEL_OWNER with NoWorld is not granted, and the host owner is
        // not in the UUID list: refused with the plain text.
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osTest permission denied")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_zero_uuid_in_the_owner_list_sets_no_flag() {
        // `OsslGate.cs` 171–177: a zero UUID is skipped without an error and
        // without OWNERUUID, so the line leaves control 0.
        let gate = gate_from("[OSSL]\nAllow_osTest = 00000000-0000-0000-0000-000000000000\n");
        let context = caller(id(HOST_TEXT));
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osTest disabled in region configuration")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_role_token_is_not_granted_by_the_stub() {
        // The row's stub: estate and parcel tokens need Phase 5 data and god
        // tokens need the scene; none is granted, and the text is the pin's.
        for tokens in [
            "PARCEL_OWNER",
            "PARCEL_GROUP_MEMBER",
            "ESTATE_MANAGER",
            "ESTATE_OWNER",
            "ACTIVE_GOD",
            "GOD",
            "GRID_GOD",
        ] {
            let gate = gate_from(&format!("[OSSL]\nAllow_osTest = {tokens}\n"));
            let context = caller(id(HOST_TEXT));
            match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
                Err(OsslError::Denied { message }) => {
                    assert_eq!(message, "osTest permission denied", "{tokens}");
                }
                other => panic!("{tokens}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_nil_caller_is_granted_no_role_token_by_the_stub() {
        // The stub's contract is unconditional: a caller whose owner is the
        // nil UUID is refused every role token like any other. While the
        // estate answer was a bare `Uuid`, the stub's nil sentinel matched
        // the nil caller and `ESTATE_OWNER` was granted (`OsslGate.cs`
        // 229–230 compares it raw); the answer is an `Option` now.
        for tokens in [
            "PARCEL_OWNER",
            "PARCEL_GROUP_MEMBER",
            "ESTATE_MANAGER",
            "ESTATE_OWNER",
            "ACTIVE_GOD",
            "GOD",
            "GRID_GOD",
        ] {
            let gate = gate_from(&format!("[OSSL]\nAllow_osTest = {tokens}\n"));
            let context = CallContext {
                host_owner: Uuid::nil(),
                host_position: [0.0; 3],
                item: None,
            };
            match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
                Err(OsslError::Denied { message }) => {
                    assert_eq!(message, "osTest permission denied", "{tokens}");
                }
                other => panic!("{tokens}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_lower_case_token_is_upper_before_matching() {
        // `OsslGate.cs` 157 trims and upper-cases each entry.
        let gate = gate_from("[OSSL]\nAllow_osTest = parcel_owner\n");
        let context = caller(id(HOST_TEXT));
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            // PARCEL_OWNER is set, so control is not 0 and not ALL: the
            // plain refusal, not "disabled".
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osTest permission denied")
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn creators_grant_the_creator_with_the_prim_owner_checks() {
        let creator = id("00000000-0000-0000-0000-00000000000c");
        let host = id(HOST_TEXT);
        let other = id(OTHER_TEXT);
        let gate = gate_from(&format!("[OSSL]\nCreators_osTest = {creator}\n"));
        // Creator is the owner: allowed.
        let item = ItemFacts {
            owner_id: creator,
            creator_id: creator,
            group_id: Uuid::nil(),
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: other,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld)
                .is_ok()
        );
        // Creator is not the owner but holds no Modify bit: the second
        // conjunct does not fire and the call is allowed (`OsslGate.cs` 244).
        // This is the mirror of `creator-not-owner-no-modify` in the fixtures.
        let item = ItemFacts {
            owner_id: other,
            creator_id: creator,
            group_id: Uuid::nil(),
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: other,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld)
                .is_ok()
        );
        // Creator is not the owner and holds Modify: the second text.
        let item = ItemFacts {
            owner_id: other,
            creator_id: creator,
            group_id: Uuid::nil(),
            current_permissions: PERMISSION_MODIFY,
        };
        let context = CallContext {
            host_owner: other,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(
                    message,
                    "osTest permission denied. Script creator is not prim owner"
                )
            }
            other => panic!("{other:?}"),
        }
        // A creator not in the list: the first text. No item at all reads
        // the same text (`OsslGate.cs` 242).
        let item = ItemFacts {
            owner_id: other,
            creator_id: host,
            group_id: Uuid::nil(),
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: other,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => assert_eq!(
                message,
                "osTest permission denied. Script creator is not in the list of users allowed to execute this function and prim owner also has no permission"
            ),
            other => panic!("{other:?}"),
        }
        let context = caller(other);
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => assert_eq!(
                message,
                "osTest permission denied. Script creator is not in the list of users allowed to execute this function and prim owner also has no permission"
            ),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn check_call_wraps_the_reason_in_the_pin_text() {
        let gate = gate_from("[OSSL]\nAllow_osTest = false\nPermissionErrorToOwner = true\n");
        let context = caller(id(HOST_TEXT));
        match gate.check_call(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(
                    message,
                    "(OWNER)OSSL Permission Error: osTest disabled in region configuration"
                );
            }
            other => panic!("{other:?}"),
        }
        // The master switch refuses before the per-function test.
        let gate = gate_from("[OSSL]\nAllowOSFunctions = false\n");
        match gate.check_call(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(
                    message,
                    "OSSL Permission Error: All unsafe OSSL funtions disabled"
                );
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_threat_words_map_and_an_unknown_word_is_very_low() {
        // The switch at `OsslGate.cs` 97–108 has no "Nuisance" case, so that
        // word falls to the `_ => VeryLow` default even though Nuisance is a
        // ThreatLevel member. The rest map by name; case and unknown words
        // are VeryLow.
        let words = [
            ("NoAccess", ThreatLevel::NoAccess),
            ("None", ThreatLevel::None),
            ("VeryLow", ThreatLevel::VeryLow),
            ("Low", ThreatLevel::Low),
            ("Moderate", ThreatLevel::Moderate),
            ("High", ThreatLevel::High),
            ("VeryHigh", ThreatLevel::VeryHigh),
            ("Severe", ThreatLevel::Severe),
            ("Nuisance", ThreatLevel::VeryLow),
            ("verylow", ThreatLevel::VeryLow),
            ("", ThreatLevel::VeryLow),
        ];
        for (word, level) in words {
            let gate = gate_from(&format!("[OSSL]\nOSFunctionThreatLevel = {word}\n"));
            assert_eq!(gate.max_threat_level(), level, "{word}");
        }
    }

    #[test]
    fn a_long_function_name_is_refused_before_the_key_is_built() {
        let gate = gate_from("[OSSL]\n");
        let context = caller(id(HOST_TEXT));
        let long = "x".repeat(OSSL_FUNCTION_BYTES + 1);
        match gate.test(ThreatLevel::VeryLow, &long, &context, &NoWorld) {
            Err(OsslError::FunctionName) => {}
            other => panic!("{other:?}"),
        }
        // The refusal reports through ferroan-diag: deleting the readout
        // fails here, as the entry-bound test observes its own.
        assert!(
            ferroan_diag::metrics().contains(
                "ferroan_limit_hits_total{limit=\"ossl.function-bytes\",action=\"refuse\"}"
            ),
            "the name bound must report its refusal"
        );
        let at_limit = "x".repeat(OSSL_FUNCTION_BYTES);
        // At the limit the name is parsed like any other: no line, so the
        // threat test runs.
        assert!(
            gate.test(ThreatLevel::VeryLow, &at_limit, &context, &NoWorld)
                .is_ok()
        );
    }

    #[test]
    fn uuid_forms_match_the_pin_parser() {
        // The unit-level grammar; the pin's own UUID.TryParse answers for
        // the bare 32-hex-digit form and the trailing-space form are now
        // recorded and compared by the `uuid-boundaries` fixture case
        // (osBare32 and osTrailSpace: both a plain refusal, no parse
        // warning), so a divergence between the two would fail there.
        let canonical = id("11f8aa9c-b071-4242-836b-13b7abe0d489");
        // The dashed and bare forms, upper and lower hex.
        assert_eq!(
            parse_openmetaverse_uuid("11f8aa9c-b071-4242-836b-13b7abe0d489"),
            Some(canonical)
        );
        assert_eq!(
            parse_openmetaverse_uuid("11F8AA9C-B071-4242-836B-13B7ABE0D489"),
            Some(canonical)
        );
        assert_eq!(
            parse_openmetaverse_uuid("11f8aa9cb0714242836b13b7abe0d489"),
            Some(canonical)
        );
        // Leading and trailing spaces are allowed (`UUID.cs` 866–870,
        // 877–880).
        assert_eq!(
            parse_openmetaverse_uuid("  11f8aa9c-b071-4242-836b-13b7abe0d489  "),
            Some(canonical)
        );
        // Too short, a brace form, a urn prefix, an inner space, a 33rd
        // non-space unit, a non-hex digit, a trailing dash.
        assert_eq!(
            parse_openmetaverse_uuid("11f8aa9c-b071-4242-836b-13b7abe0d48"),
            None
        );
        assert_eq!(
            parse_openmetaverse_uuid("{11f8aa9c-b071-4242-836b-13b7abe0d489}"),
            None
        );
        assert_eq!(
            parse_openmetaverse_uuid("urn:uuid:11f8aa9c-b071-4242-836b-13b7abe0d489"),
            None
        );
        assert_eq!(
            parse_openmetaverse_uuid("11f8aa9c b071 4242 836b 13b7abe0d489"),
            None
        );
        assert_eq!(
            parse_openmetaverse_uuid("11f8aa9cb0714242836b13b7abe0d489x"),
            None
        );
        assert_eq!(
            parse_openmetaverse_uuid("11f8aa9cb0714242836b13b7abe0d48z"),
            None
        );
        assert_eq!(
            parse_openmetaverse_uuid("11f8aa9c-b071-4242-836b-13b7abe0d489-"),
            None
        );
        // A tab is not a space: the pin skips only `' '`.
        assert_eq!(
            parse_openmetaverse_uuid("\t11f8aa9cb0714242836b13b7abe0d489"),
            None
        );
        // A surrogate pair counts as two UTF-16 units, so the emoji shifts
        // every position: unit 8 is not `-`, and unit 32 is not a space.
        assert_eq!(
            parse_openmetaverse_uuid("🦊11f8aa9c-b071-4242-836b-13b7abe0d489"),
            None
        );
        // The zero UUID parses; the gate skips it, the parser returns it.
        assert_eq!(
            parse_openmetaverse_uuid("00000000000000000000000000000000"),
            Some(Uuid::nil())
        );
    }

    #[test]
    fn dotnet_bool_trims_and_folds_case() {
        // The trim here is defensive: the pin's Nini trims a value when it
        // reads it, so `bool.TryParse` (OsslGate.cs 146) and `GetBoolean`
        // (94) never see the padding. The end-to-end behaviour is what the
        // fixtures record: `padded-allow-boolean` (Allow_osX = " true " is
        // answered ok) and `padded-master-boolean` (AllowOSFunctions =
        // " false " disables the gate), compared through the real Nini.
        assert_eq!(dotnet_bool(" true "), Some(true));
        assert_eq!(dotnet_bool("FALSE"), Some(false));
        assert_eq!(dotnet_bool("yes"), None);
        assert_eq!(dotnet_bool(""), None);
        assert_eq!(dotnet_bool("1"), None);
    }

    #[test]
    fn the_cache_answers_a_second_call_from_the_first_parse() {
        // The pin caches per function (`OsslGate.cs` 135, 204). Two calls
        // with the same name agree, and the cache holds one entry.
        let gate = gate_from("[OSSL]\nAllow_osTest = true\n");
        let context = caller(id(HOST_TEXT));
        for _ in 0..3 {
            assert!(
                gate.test(ThreatLevel::Severe, "osTest", &context, &NoWorld)
                    .is_ok()
            );
        }
        assert_eq!(lock(&gate.perms).len(), 1);
    }

    #[test]
    fn the_cache_stops_at_its_bound_and_the_verdict_holds() {
        // Past OSSL_FUNCTIONS entries the line is parsed per call and not
        // stored; the verdict is the pin's either way.
        let mut text = String::from("[OSSL]\n");
        for index in 0..OSSL_FUNCTIONS {
            text.push_str(&format!("Allow_osFill{index} = true\n"));
        }
        text.push_str("Allow_osExtra = true\n");
        let gate = gate_from(&text);
        let context = caller(id(HOST_TEXT));
        let mut names: Vec<String> = (0..OSSL_FUNCTIONS)
            .map(|index| format!("osFill{index}"))
            .collect();
        names.push("osExtra".to_owned());
        for name in &names {
            assert!(
                gate.test(ThreatLevel::Severe, name, &context, &NoWorld)
                    .is_ok(),
                "{name}"
            );
        }
        assert_eq!(lock(&gate.perms).len(), OSSL_FUNCTIONS);
        // The bound reports its drop: deleting the readout fails here, as
        // the entry-bound test observes its own.
        assert!(
            ferroan_diag::metrics()
                .contains("ferroan_limit_hits_total{limit=\"ossl.functions\",action=\"drop\"}"),
            "the cache bound must report its drop"
        );
    }

    #[test]
    fn a_line_stops_at_its_entry_bound() {
        let context = caller(id(HOST_TEXT));
        // A granting UUID past the entry bound is dropped with it, so no
        // OWNERUUID flag is set and the line refuses with the pin's text.
        // Raising or removing the bound reads the UUID and grants instead,
        // so this observes both the bound and its readout.
        let mut past = String::new();
        for _ in 0..OSSL_LIST_ENTRIES {
            past.push_str("junk,");
        }
        past.push_str(HOST_TEXT);
        let gate = gate_from(&format!("[OSSL]\nAllow_osTest = {past}\n"));
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osTest disabled in region configuration")
            }
            other => panic!("{other:?}"),
        }
        assert!(
            ferroan_diag::metrics()
                .contains("ferroan_limit_hits_total{limit=\"ossl.list-entries\",action=\"drop\"}"),
            "the entry bound must report its drop"
        );
        // A UUID inside the bound is read and grants; trailing junk sets no
        // flag but keeps the grant.
        let gate = gate_from(&format!("[OSSL]\nAllow_osTest = {HOST_TEXT},junk,junk\n"));
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &NoWorld)
                .is_ok()
        );
    }

    #[test]
    fn an_estate_fact_is_read_from_the_world_not_the_stub() {
        // The decision code compares what the world answers; NoWorld answers
        // nothing. A fact world grants ESTATE_OWNER to its owner.
        struct FactWorld(Uuid);
        impl OsslWorld for FactWorld {
            fn land(&self, _position: [f32; 3]) -> Option<LandFacts> {
                None
            }
            fn estate_owner(&self) -> Option<Uuid> {
                Some(self.0)
            }
            fn is_estate_manager_or_owner(&self, caller: Uuid) -> bool {
                caller == self.0
            }
            fn is_grid_god(&self, _caller: Uuid) -> bool {
                false
            }
            fn is_administrator(&self, _caller: Uuid) -> bool {
                false
            }
            fn active_god(&self, _caller: Uuid) -> bool {
                false
            }
        }
        let host = id(HOST_TEXT);
        let other = id(OTHER_TEXT);
        let gate = gate_from("[OSSL]\nAllow_osTest = ESTATE_OWNER,ESTATE_MANAGER\n");
        let world = FactWorld(host);
        let context = caller(host);
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &world)
                .is_ok()
        );
        let context = caller(other);
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &world)
                .is_err()
        );
    }

    #[test]
    fn the_role_branches_read_the_item_owner_when_an_item_exists() {
        // `OsslGate.cs` 216: `ownerId = item?.OwnerID ?? host.OwnerID`, and
        // the five role branches compare that ownerId. The oracle cases
        // `*-grants-the-item-owner` and `*-refuses-the-host-owner` pin the
        // choice against the pin; this mirrors both directions for every
        // branch, so a branch reading the host owner instead answers the
        // opposite and fails here.
        struct FactWorld(Uuid);
        impl OsslWorld for FactWorld {
            fn land(&self, _position: [f32; 3]) -> Option<LandFacts> {
                None
            }
            fn estate_owner(&self) -> Option<Uuid> {
                Some(self.0)
            }
            fn is_estate_manager_or_owner(&self, caller: Uuid) -> bool {
                caller == self.0
            }
            fn is_grid_god(&self, caller: Uuid) -> bool {
                caller == self.0
            }
            fn is_administrator(&self, caller: Uuid) -> bool {
                caller == self.0
            }
            fn active_god(&self, caller: Uuid) -> bool {
                caller == self.0
            }
        }
        let host = id(HOST_TEXT);
        let other = id(OTHER_TEXT);
        let item = ItemFacts {
            owner_id: other,
            creator_id: host,
            group_id: Uuid::nil(),
            current_permissions: 0,
        };
        for token in [
            "ESTATE_OWNER",
            "ESTATE_MANAGER",
            "GRID_GOD",
            "GOD",
            "ACTIVE_GOD",
        ] {
            let gate = gate_from(&format!("[OSSL]\nAllow_osTest = {token}\n"));
            // The fact names the item owner, not the host: granted.
            let world = FactWorld(other);
            let context = CallContext {
                host_owner: host,
                host_position: [0.0; 3],
                item: Some(&item),
            };
            assert!(
                gate.test(ThreatLevel::VeryLow, "osTest", &context, &world)
                    .is_ok(),
                "{token}"
            );
            // The fact names the host and the item is someone else's:
            // refused with the plain text (no CREATOR_UUID bit is set).
            let world = FactWorld(host);
            match gate.test(ThreatLevel::VeryLow, "osTest", &context, &world) {
                Err(OsslError::Denied { message }) => {
                    assert_eq!(message, "osTest permission denied", "{token}");
                }
                other => panic!("{token}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_land_fact_grants_the_parcel_owner_and_the_group_member() {
        struct LandWorld {
            owner: Uuid,
            group: Uuid,
        }
        impl OsslWorld for LandWorld {
            fn land(&self, _position: [f32; 3]) -> Option<LandFacts> {
                Some(LandFacts {
                    owner_id: self.owner,
                    group_id: self.group,
                })
            }
            fn estate_owner(&self) -> Option<Uuid> {
                None
            }
            fn is_estate_manager_or_owner(&self, _caller: Uuid) -> bool {
                false
            }
            fn is_grid_god(&self, _caller: Uuid) -> bool {
                false
            }
            fn is_administrator(&self, _caller: Uuid) -> bool {
                false
            }
            fn active_god(&self, _caller: Uuid) -> bool {
                false
            }
        }
        let host = id(HOST_TEXT);
        let other = id(OTHER_TEXT);
        let group = id("00000000-0000-0000-0000-00000000000a");
        let gate = gate_from("[OSSL]\nAllow_osTest = PARCEL_OWNER,PARCEL_GROUP_MEMBER\n");
        let world = LandWorld { owner: host, group };
        // The parcel owner matches the host owner: allowed.
        let context = caller(host);
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &world)
                .is_ok()
        );
        // PARCEL_GROUP_MEMBER needs an item whose group is the parcel group
        // and not zero (`OsslGate.cs` 224–227). Here the parcel owner does
        // not match the item owner and the group is zero: refused.
        let item = ItemFacts {
            owner_id: other,
            creator_id: other,
            group_id: Uuid::nil(),
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: other,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &world) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osTest permission denied")
            }
            other => panic!("{other:?}"),
        }
        let item = ItemFacts {
            owner_id: host,
            creator_id: host,
            group_id: group,
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: host,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        assert!(
            gate.test(ThreatLevel::VeryLow, "osTest", &context, &world)
                .is_ok()
        );
    }

    #[test]
    fn a_zero_parcel_group_does_not_grant_the_group_member() {
        // `OsslGate.cs` 224–227: a matching group grants PARCEL_GROUP_MEMBER
        // unless the parcel's group is zero. The equality alone would grant a
        // nil group to a nil-grouped item; the guard refuses. The oracle case
        // `parcel-group-member-zero-group` pins the pin's answer.
        struct LandAtGroup(Uuid);
        impl OsslWorld for LandAtGroup {
            fn land(&self, _position: [f32; 3]) -> Option<LandFacts> {
                Some(LandFacts {
                    owner_id: Uuid::nil(),
                    group_id: self.0,
                })
            }
            fn estate_owner(&self) -> Option<Uuid> {
                None
            }
            fn is_estate_manager_or_owner(&self, _caller: Uuid) -> bool {
                false
            }
            fn is_grid_god(&self, _caller: Uuid) -> bool {
                false
            }
            fn is_administrator(&self, _caller: Uuid) -> bool {
                false
            }
            fn active_god(&self, _caller: Uuid) -> bool {
                false
            }
        }
        let host = id(HOST_TEXT);
        let group = id("00000000-0000-0000-0000-00000000000a");
        let item = ItemFacts {
            owner_id: host,
            creator_id: host,
            group_id: Uuid::nil(),
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: host,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        // The ini names only PARCEL_GROUP_MEMBER, and the item's group is
        // nil: the land's nil group matches it and the guard refuses.
        let gate = gate_from("[OSSL]\nAllow_osTest = PARCEL_GROUP_MEMBER\n");
        match gate.test(
            ThreatLevel::VeryLow,
            "osTest",
            &context,
            &LandAtGroup(Uuid::nil()),
        ) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osTest permission denied")
            }
            other => panic!("{other:?}"),
        }
        // The same item on land whose group is the item's, non-zero: granted.
        let item = ItemFacts {
            owner_id: host,
            creator_id: host,
            group_id: group,
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: host,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        assert!(
            gate.test(
                ThreatLevel::VeryLow,
                "osTest",
                &context,
                &LandAtGroup(group)
            )
            .is_ok()
        );
    }

    #[test]
    fn the_parcel_owner_choice_reads_the_item_owner_when_an_item_exists() {
        // `OsslGate.cs` 216, 222: `ownerId = item?.OwnerID ?? host.OwnerID`,
        // and PARCEL_OWNER compares the land owner against it. The oracle
        // cases `parcel-owner-item-not-host` and `parcel-owner-host-not-item`
        // pin the pin's answers; these observe both directions, where a
        // host-owner choice would answer the opposite.
        struct LandOwnedBy(Uuid);
        impl OsslWorld for LandOwnedBy {
            fn land(&self, _position: [f32; 3]) -> Option<LandFacts> {
                Some(LandFacts {
                    owner_id: self.0,
                    group_id: Uuid::nil(),
                })
            }
            fn estate_owner(&self) -> Option<Uuid> {
                None
            }
            fn is_estate_manager_or_owner(&self, _caller: Uuid) -> bool {
                false
            }
            fn is_grid_god(&self, _caller: Uuid) -> bool {
                false
            }
            fn is_administrator(&self, _caller: Uuid) -> bool {
                false
            }
            fn active_god(&self, _caller: Uuid) -> bool {
                false
            }
        }
        let host = id(HOST_TEXT);
        let other = id(OTHER_TEXT);
        let item = ItemFacts {
            owner_id: other,
            creator_id: other,
            group_id: Uuid::nil(),
            current_permissions: 0,
        };
        let context = CallContext {
            host_owner: host,
            host_position: [0.0; 3],
            item: Some(&item),
        };
        let gate = gate_from("[OSSL]\nAllow_osTest = PARCEL_OWNER\n");
        // The land belongs to the host owner and the item to someone else:
        // the item owner is read, the land does not match it, refused.
        match gate.test(ThreatLevel::VeryLow, "osTest", &context, &LandOwnedBy(host)) {
            Err(OsslError::Denied { message }) => {
                assert_eq!(message, "osTest permission denied")
            }
            other => panic!("{other:?}"),
        }
        // The land belongs to the item owner and the host is someone else:
        // the item owner matches, granted.
        assert!(
            gate.test(
                ThreatLevel::VeryLow,
                "osTest",
                &context,
                &LandOwnedBy(other)
            )
            .is_ok()
        );
    }
}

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
//   Source/OpenSim.Services.LLLoginService/LLLoginService.cs (303-352, 376-522, 524-628, 691-696, 699-914, 1173-1226, 1234-1276)
//   Source/OpenSim.Services.Interfaces/IAuthenticationService.cs (67-68)
//   Source/OpenSim.Services.Interfaces/IInventoryService.cs (53, 60)
//   Source/OpenSim.Services.Interfaces/IGridService.cs (63, 80, 104-108)
//   Source/OpenSim.Services.Interfaces/IPresenceService.cs (68)
//   Source/OpenSim.Framework/Constants.cs (109-154)
//   Source/OpenSim.Framework/Culture.cs (86-89)
//   Source/OpenSim.Framework/Util.cs (450-453)
//   Source/OpenSim.Services.AuthenticationService/PasswordAuthenticationService.cs (139)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `LLLoginService`'s admission and its continuation through the destination
//! decision, its `SetLevel` and its three console commands.
//!
//! `LLLoginService.cs` at Pin10
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`: the admission (376–522) with
//! the continuation that follows it (524–628 — the inventory gate, the HG
//! suitcase call, the skeleton fetch, the presence `LoginAgent`, the home
//! region lookup, the destination call and its null path, and the `Godlike`
//! join), `FindDestination` (701–898) with `FindAlternativeRegion` (900–914)
//! and the `URIRegex` (699), the exception path (691–696), `SetLevel`
//! (303–352), the console commands (1173–1226) and the two duplicate-presence
//! helpers (1234–1276). The constructor's reads are [`super::startup`]'s and
//! the god-kill sender is [`super::god_kill`]'s.
//!
//! The admission runs to 628 and stops there. What follows — the avatar read
//! (629–636), the launch (641–651) and `LoggedIn` (653–654) — is P1.13d, and
//! the reply a passed admission would answer is P1.13f's. So [`admit`] runs
//! the pin's whole `try` block up to 628 under the one catch at 691–696 and
//! answers either a failed reply the pin answers or [`Admitted`], which
//! carries the destination decision and no reply of its own;
//! [`LLLoginService`] does not implement [`super::service::LoginService`]
//! until P1.13d lands, and the wire layer keeps answering the way Q36a left
//! it.
//!
//! The continuation reads through [`LoginStores`], the same seam the admission
//! reads through. Three of the pin's null-service guards have no counterpart
//! in the seam and are recorded in `docs/found/Q36c.md`: the presence service
//! at 551, the grid service at 577 and 717–718, and the HG inventory service
//! at 537, which Ferroan never holds before P1.14 so the pin's `?.` is a
//! no-op here. The inventory service's own state the seam does carry —
//! [`LoginStores::inventory_configured`] mirrors the `m_InventoryService ==
//! null` test at 527 the row names.
//!
//! The call sequence is the pin's and the order is part of it: the
//! client-name rule (381–385) before allowed and denied (387–417), the mac
//! and id0 lists by `Contains` (419–437), the account (442–448), `MinLoginLevel`
//! (450–456), the services god agent refused as a user (458–462), the scope
//! rule (464–479), the `$1$` rule (484–495), the GridUser fetch (497–498) and
//! the duplicate-presence branch (500–522). The god-kill branch logs the
//! agent out **inside** [`super::god_kill`]'s sender (1272–1273) and again
//! outside at 519, and both are recorded, because the row names them.
//!
//! `realID` is the principal that authenticated: `PasswordAuthenticationService`
//! sets `realID = a.PrincipalID` (139) and the other two services reach it
//! through the same checks, so Ferroan's three-argument `authenticate` plus
//! the account's own principal answers what the pin's fourth argument carries
//! out.

use std::sync::{Arc, Mutex};

use uuid::Uuid;

use ferroan_http::XmlValue;

use crate::inventory::FolderBase;

use super::failed::FailedLoginResponse;
use super::god_kill::{self, Outcome};
use super::launch::{
    self, AgentCircuit, AttemptBudget, WireAppearance, make_agent, random_circuit_code,
    set_service_urls,
};
use super::response::Vector3;
use super::service::LoginRequest;
use super::startup::{DEFAULT_MAX_AGENT_GROUPS, Startup};
use crate::avatar::AvatarAppearance;

/// `TeleportFlags.ViaHome` (`Constants.cs` 119): the home branch's flag
/// (730).
pub const TELEPORT_VIA_HOME: u32 = 1 << 5;
/// `TeleportFlags.ViaLogin` (`Constants.cs` 123): the flag every decision
/// starts from (706).
pub const TELEPORT_VIA_LOGIN: u32 = 1 << 7;
/// `TeleportFlags.Godlike` (`Constants.cs` 125): joined at 627–628 when the
/// account's level is 200 or above.
pub const TELEPORT_GODLIKE: u32 = 1 << 9;
/// `TeleportFlags.ViaRegionID` (`Constants.cs` 141): the flag the default,
/// alternative and `uri:` branches join (737, 747, 768, 778, 777).
pub const TELEPORT_VIA_REGION_ID: u32 = 1 << 12;

/// `(int)Util.RegionToWorldLoc(1000)` (902, 908): the world coordinate
/// `FindAlternativeRegion` asks for on both axes — `1000 << 8`, or 256000
/// (`Util.cs` 450–453).
const WORLD_ALTERNATIVE_COORDINATE: i32 = 1000i32 << 8;

/// The `maxCount` the pin's `GetOnlineRegions` call passes (908).
const ONLINE_REGION_COUNT: i32 = 10;

/// `URIRegex` (699): the `uri:` start-location form. The pin compiles it
/// once and matches it under a lock at 802–803; Ferroan matches it through
/// [`ferroan_regex::captures`], which parses per call. `RegexOptions.Compiled`
/// is a performance property and not a behavioural one, and the engine's own
/// 250 ms bound ([D131], `regex.match-timeout`) applies to the search as it
/// does to the client patterns — a subject the bound refuses is the
/// exception path, as [`super::startup`]'s patterns record.
///
/// [D131]: ../../../DECISIONS.md
pub const URI_REGEX: &str =
    r"^uri:(?<region>[^&]+)&(?<x>\d+[.]?\d*)&(?<y>\d+[.]?\d*)&(?<z>\d+[.]?\d*)$";

/// `lifetime = 30` at `LLLoginService.cs` 487 and 333: the token lifetime the
/// login and `SetLevel` both ask for.
pub const TOKEN_LIFETIME: i32 = 30;

/// `Constants.servicesGodAgentID` (`Constants.cs` 88–89): the principal an
/// admission refuses as a user (458–462) and the sender of the god-kill.
pub fn services_god_agent_id() -> Uuid {
    super::god_kill::services_god_agent_id()
}

/// One store the admission reads. Every method answers a [`Failure`] rather
/// than throwing: the pin's catch at 691–696 turns any exception from any of
/// these into `LogoutAgent` then `InternalError`, and this is the same shape
/// with the exception named.
///
/// The production adapter over Ferroan's account, authentication, grid-user,
/// grid and presence services is the login service's mount, and this row does
/// not land it: the five `XxxHttp` handles keep their inner services private
/// and `auth::AuthService` is `pub(crate)`, so naming them from
/// `ferroan-robust` needs accessors those modules do not expose. `docs/found/Q36b.md`
/// records that, and [`super::open::LoginSetup::refusal`] still names the
/// module until the mount lands.
pub trait LoginStores: Send + Sync {
    /// `IUserAccountService.GetUserAccount(scopeID, firstName, lastName)` (442).
    fn user_account(
        &self,
        scope: Uuid,
        first: &str,
        last: &str,
    ) -> super::service::LoginFuture<'_, Result<Option<AccountRow>, Failure>>;

    /// `IAuthenticationService.Authenticate(principalID, passwd, 30, out realID)`
    /// (487 and 333). The pin's fourth argument carries the principal that
    /// authenticated (`PasswordAuthenticationService.cs` 139), so this
    /// answers the token and the real id together.
    fn authenticate(
        &self,
        principal: Uuid,
        passwd: &str,
        lifetime: i32,
    ) -> super::service::LoginFuture<'_, Result<AuthToken, Failure>>;

    /// `IGridUserService.GetGridUserInfo(PrincipalIDstr)` (498).
    fn grid_user_info(
        &self,
        principal: &str,
    ) -> super::service::LoginFuture<'_, Result<Option<GridUserInfoRow>, Failure>>;

    /// `IGridUserService.LoggedOut(...)` (509, 519 and inside the sender at
    /// 1272–1273). The pin passes the scope at 509 and 519 and `UUID.Zero`
    /// inside the sender, and the position and look the record already holds.
    fn logged_out(
        &self,
        principal: &str,
        scope: Uuid,
        region: Uuid,
        position: &str,
        look: &str,
    ) -> super::service::LoginFuture<'_, Result<bool, Failure>>;

    /// `IGridService.GetRegionByUUID(scopeID, regionID)` (1245).
    fn region_by_uuid(
        &self,
        scope: Uuid,
        region: Uuid,
    ) -> super::service::LoginFuture<'_, Result<Option<RegionRow>, Failure>>;

    /// `IPresenceService.GetAgents(new[] { userID })` (1238). `None` is the
    /// pin's null answer, which [`god_kill::online_flag_is_stale`] reads as
    /// not stale.
    fn presence_agents(
        &self,
        users: &[String],
    ) -> super::service::LoginFuture<'_, Result<Option<Vec<super::god_kill::Session>>, Failure>>;

    /// `IPresenceService.LogoutAgent(session)` (694), the exception path's
    /// cleanup. The pin's `?.` makes a null presence service a no-op.
    fn presence_logout(
        &self,
        session: Uuid,
    ) -> super::service::LoginFuture<'_, Result<bool, Failure>>;

    /// The inventory service's state (524–533): whether the login was
    /// configured with one at all. This is the one state query the seam
    /// carries and not a service read — the pin tests its
    /// `m_InventoryService == null` field at 527 before any call, and the
    /// gate answers `InventoryProblem` on that state alone. The pin's other
    /// null-service guards (the presence service at 551, the grid service at
    /// 577 and 717–718, the HG inventory service at 537) have no counterpart
    /// here: the seam always holds those services, and
    /// `docs/found/Q36c.md` records the divergence.
    fn inventory_configured(&self) -> bool;

    /// `IInventoryService.GetInventorySkeleton(PrincipalIDstr)` (539,
    /// `IInventoryService.cs` 53). `None` is the pin's null skeleton, which
    /// 540's test reads differently depending on `RequireInventory`.
    fn inventory_skeleton(
        &self,
        principal: Uuid,
    ) -> super::service::LoginFuture<'_, Result<Option<Vec<FolderBase>>, Failure>>;

    /// `IPresenceService.LoginAgent(PrincipalIDstr, session, secureSession)`
    /// (553, `IPresenceService.cs` 68). A `false` answers `GridProblem`
    /// (555–561).
    fn presence_login_agent(
        &self,
        principal: &str,
        session: Uuid,
        secure_session: Uuid,
    ) -> super::service::LoginFuture<'_, Result<bool, Failure>>;

    /// `IGridService.GetRegionByName(scopeID, regionName)` (820,
    /// `IGridService.cs` 80): the `uri:` form's region-name lookup.
    fn region_by_name(
        &self,
        scope: Uuid,
        name: &str,
    ) -> super::service::LoginFuture<'_, Result<Option<RegionRow>, Failure>>;

    /// `IGridService.GetDefaultRegions(scopeID)` (734, 765, 825, 883,
    /// `IGridService.cs` 104). `None` is the pin's null list; the pin's own
    /// service builds its list and never answers null, so the check at 735
    /// is defensive on both sides.
    fn default_regions(
        &self,
        scope: Uuid,
    ) -> super::service::LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>>;

    /// `IGridService.GetFallbackRegions(scopeID, x, y)` (902,
    /// `IGridService.cs` 106): the world coordinates the pin passes are
    /// `(int)Util.RegionToWorldLoc(1000)` on both axes (`Util.cs` 450–453 —
    /// `1000 << 8`, or 256000).
    fn fallback_regions(
        &self,
        scope: Uuid,
        x: i32,
        y: i32,
    ) -> super::service::LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>>;

    /// `IGridService.GetOnlineRegions(scopeID, x, y, maxCount)` (908,
    /// `IGridService.cs` 108), reached only when
    /// `AllowLoginFallbackToAnyRegion` is on (906).
    fn online_regions(
        &self,
        scope: Uuid,
        x: i32,
        y: i32,
        max_count: i32,
    ) -> super::service::LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>>;

    /// `IAvatarService.GetAppearance(account.PrincipalID)` (635,
    /// `IAvatarService.cs` 274–460 over the stored rows). `None` is the
    /// pin's null answer — the failed fetch `ToAvatarAppearance` answers on
    /// any exception — which `MakeAgent` (1072–1073) answers with a fresh
    /// default appearance. The pin's null-service guard at 633 has no
    /// counterpart: the seam always holds the avatar service, the convention
    /// `docs/found/Q36c.md` records for the other null guards.
    fn avatar_appearance(
        &self,
        principal: Uuid,
    ) -> super::service::LoginFuture<'_, Result<Option<AvatarAppearance>, Failure>>;

    /// `IUserAccountService.StoreUserAccount(account)` (1148), the write-back
    /// `SetServiceURLs` makes when any account URL is new or changed
    /// (1119, 1131, 1142, 1147). The pin stores the account object it holds;
    /// the seam names the account and carries the merged URLs, and the mount
    /// reads the account back, replaces its `ServiceURLs` and stores it. The
    /// answer is the pin's bool; a refusal throws into the catch at
    /// 691–696 like the pin's `StoreUserAccount` exception does.
    fn store_user_account(
        &self,
        account: &AccountRow,
        service_urls: &[(String, String)],
    ) -> super::service::LoginFuture<'_, Result<bool, Failure>>;

    /// `IGridUserService.LoggedIn(PrincipalIDstr)` (654,
    /// `GridUserService.cs` 233–255): marks the record online with the login
    /// timestamp and answers the updated info. The timestamp is wall clock;
    /// the recordings fold it the way they fold the session id at 367.
    fn grid_user_logged_in(
        &self,
        principal: &str,
    ) -> super::service::LoginFuture<'_, Result<GridUserInfoRow, Failure>>;
}

/// `UserAccount`, the members the admission and the continuation read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRow {
    /// `PrincipalID` (458, 487, 497).
    pub principal_id: Uuid,
    /// `ScopeID` (466–477).
    pub scope_id: Uuid,
    /// `UserLevel` (450, 454, 627).
    pub user_level: i32,
    /// `FirstName` — the home lookup's two warnings name `Name`, which the
    /// pin's `UserAccount` computes as `FirstName + " " + LastName`
    /// (`IUserAccountService.cs` 102–105).
    pub first_name: String,
    /// `LastName`, as above.
    pub last_name: String,
    /// `ServiceURLs` (`SetServiceURLs` 1099–1112): the account's stored
    /// service URLs as the row store reads the column, space-separated
    /// `UrlEncode(key)=UrlEncode(value)` pairs (`UserAccountService.cs`
    /// 231–249). `None` is the pin's null answer, which returns before the
    /// `SRV_` branch and leaves the circuit empty; the pin's loader always
    /// builds the dictionary (231, 248), so the `None` arm has no production
    /// counterpart and `docs/found/Q36d.md` records it.
    pub service_urls: Option<Vec<(String, String)>>,
}

impl AccountRow {
    /// `UserAccount.Name` (`IUserAccountService.cs` 102–105): the two names
    /// joined with one space, which the home lookup's warnings (570–575,
    /// 584–589) and `FindDestination`'s debug line (708–710) print.
    pub fn name(&self) -> String {
        format!("{} {}", self.first_name, self.last_name)
    }
}

/// The token and the `out realID` of the four-argument `Authenticate`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthToken {
    /// The token, which must parse as a UUID (489–495).
    pub token: String,
    /// `realID` (`PasswordAuthenticationService.cs` 139).
    pub real_id: Uuid,
}

/// `GridUserInfo`, the members the duplicate-presence branch and the
/// continuation read. The four positions are the grid-user service's text
/// form (Q36b's seam carries them as text because [`LoginStores::logged_out`]
/// renders them back into the call log); the continuation parses them with
/// [`crate::griduser::parse_vector`], the grid-user wire's own rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridUserInfoRow {
    /// `Online` (502, 511).
    pub online: bool,
    /// `LastRegionID` (502, 511, 509, 519, 763).
    pub last_region: Uuid,
    /// `LastPosition` (509, 519, 785, 1273).
    pub last_position: String,
    /// `LastLookAt` (509, 519, 788, 1273).
    pub last_look: String,
    /// `HomeRegionID` (573, 582, 588).
    pub home_region: Uuid,
    /// `HomePosition` (728).
    pub home_position: String,
    /// `HomeLookAt` (729).
    pub home_look: String,
}

impl GridUserInfoRow {
    /// The empty record 592–598 fabricates when the fetch answered null:
    /// `new GridUserInfo()` with `LastPosition = HomePosition =
    /// new Vector3(128, 128, 30)` (596–597). The other fields keep the
    /// struct's defaults — both region ids nil, both looks zero, `Online`
    /// false (`IGridUserService.cs` 35–51).
    pub fn fabricated() -> Self {
        Self {
            online: false,
            last_region: Uuid::nil(),
            last_position: "128, 128, 30".to_string(),
            last_look: "0, 0, 0".to_string(),
            home_region: Uuid::nil(),
            home_position: "128, 128, 30".to_string(),
            home_look: "0, 0, 0".to_string(),
        }
    }
}

/// `GridRegion`, the members the god-kill and the destination decision read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionRow {
    /// `ServerURI` (1249, 619).
    pub server_uri: String,
    /// `RegionID` (619's row, 731's return): the destination the decision
    /// carries.
    pub region_id: Uuid,
    /// `RegionName` (619, 742–743's log line names the account, not this).
    pub region_name: String,
    /// `RegionSizeX` (786): the clamp's upper bound beside 0.5.
    pub region_size_x: i32,
    /// `RegionSizeY` (787).
    pub region_size_y: i32,
    /// `RegionLocX` (IGridService.cs 213–221): the world coordinate, which
    /// P1.13d's fallback relaunch reads (995–996) and the reply's destination
    /// section carries.
    pub region_loc_x: i32,
    /// `RegionLocY`.
    pub region_loc_y: i32,
}

/// A store the admission could not read: the pin's exception, which the
/// catch at 691–696 turns into `LogoutAgent` then `InternalError`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the login service could not read its store")]
pub struct Failure;

/// What [`LLLoginService::find_destination`] answers: the pin's five `out`
/// parameters of `FindDestination` (701–704).
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    /// The destination region (731, 739, 749, 791, 822, 829, 838, 887), or
    /// `None` when the start location found none — which 607–615 refuses with
    /// `LogoutAgent` then `GridProblem`.
    pub destination: Option<RegionRow>,
    /// The gatekeeper (712). Always `None` at this pin: the only assignment
    /// that could set it is the commented-out `FindForeignRegion` (916–947),
    /// and P1.14 owns the hypergrid path.
    pub gatekeeper: Option<RegionRow>,
    /// `where` (713, 738, 748, 756, 770, 779, 828, 837, 886): `"home"` by
    /// default, `"safe"` on a default or alternative region, `"last"` on the
    /// last branch and `"url"` on the `uri:` branch.
    pub where_: String,
    /// `position` (714, 728, 785–787, 811–813).
    pub position: Vector3,
    /// `lookAt` (715, 729, 788).
    pub look_at: Vector3,
    /// `flags` (706, 730, 737, 747, 768, 777–778): the `TeleportFlags` bits
    /// as the pin's uint, before the `Godlike` join at 627–628, which the
    /// caller applies.
    pub flags: u32,
}

/// What a passed admission hands the continuation (P1.13c and P1.13d): the
/// settled state plus the circuit the launch built.
#[derive(Clone, Debug, PartialEq)]
pub struct Admitted {
    /// `session = UUID.Random()` (367).
    pub session: Uuid,
    /// `secureSession`, the token that parsed (489–495).
    pub secure_session: Uuid,
    /// `realID`, the principal that authenticated (487).
    pub real_id: Uuid,
    /// The account (442).
    pub account: AccountRow,
    /// The scope the rule at 464–479 settled on.
    pub scope_id: Uuid,
    /// The GridUser record the continuation settled on. The fetch answered
    /// `None` for the record 592–598 fabricates, so after the continuation
    /// runs this is always `Some` — the fabricated empty record included.
    pub grid_user: Option<GridUserInfoRow>,
    /// The inventory skeleton the gate let through (539–546), which the
    /// reply's inventory section carries (P1.13f).
    pub skeleton: Vec<FolderBase>,
    /// The home region the lookup at 564–598 settled on, or `None`.
    pub home: Option<RegionRow>,
    /// The destination decision (606), with the `Godlike` join at 627–628
    /// applied to its `flags`.
    pub decision: Decision,
    /// `destinationIsLocal` (625): the gatekeeper is null at this pin, so
    /// this is always `true` until P1.14 lands a gatekeeper.
    pub destination_is_local: bool,
    /// The circuit the launch built (642–643's `aCircuit`, 1061–1094), which
    /// the reply carries (673–678; P1.13f). `decision`'s destination and
    /// `where_` are the landed ones (644, 1006–1007): a fallback region that
    /// took the agent replaced them.
    pub circuit: AgentCircuit,
}

/// What the admission's `LaunchAgentAtGrid` port answers: the pin's
/// `aCircuit` or null, with its three `out`s — `where`, `reason` and `dest` —
/// as one.
#[derive(Clone, Debug, PartialEq)]
pub enum Launch {
    /// The circuit the launch succeeded with (1055–1056), the region it
    /// landed on (1054: the destination, or the fallback that answered) and
    /// `where` — `"safe"` when a fallback region took the agent (1006). The
    /// circuit is boxed for the same reason [`Admission::Admitted`] boxes
    /// its payload: it dwarfs a refusal, which would otherwise size every
    /// failed launch the same as a landed one.
    Landed {
        /// The built circuit (991–992).
        circuit: Box<AgentCircuit>,
        /// The landed region (644's `dest`).
        destination: RegionRow,
        /// The launch's `where` (968, 1006).
        where_: String,
    },
    /// The launch-failure path's reason (645–651): the text
    /// `LLFailedLoginResponse("key", reason, "false")` carries.
    Refused {
        /// The last attempt's reason (970's empty text when nothing ran).
        reason: String,
    },
}

/// What [`LLLoginService::admit`] answers.
#[derive(Clone, Debug, PartialEq)]
pub enum Admission {
    /// One of the pin's failed replies (376–522), including the launch
    /// failure path's (645–651).
    Refused(FailedLoginResponse),
    /// The admission passed; the reply is the continuation's. Boxed because
    /// `Admitted` carries the settled decision and dwarfs the two failures,
    /// which would otherwise size every refusal the same as a pass.
    Admitted(Box<Admitted>),
    /// The catch at 691–696: `LogoutAgent` ran and `InternalError` answers.
    InternalError,
}

impl Admission {
    /// The failed reply, for a caller that only answers the wire.
    pub fn refusal(&self) -> Option<FailedLoginResponse> {
        match self {
            Self::Refused(reply) => Some(reply.clone()),
            Self::InternalError => Some(FailedLoginResponse::internal_error()),
            Self::Admitted(_) => None,
        }
    }
}

/// `LLLoginService`: the constructor's reads, the stores and the three
/// senders.
pub struct LLLoginService {
    startup: Startup,
    stores: Arc<dyn LoginStores>,
    http: Arc<dyn god_kill::GodKillSender>,
    /// The launch client the continuation's `LaunchAgentDirectly` (1153–
    /// 1162) speaks the `SimulationServiceConnector` wire through: the pin's
    /// `m_RemoteSimulationService`, the `SimulationService` plugin (255–256),
    /// which in Ferroan is the built-in wire client the caller hands in.
    launch: Arc<dyn launch::LaunchSender>,
    /// `m_MinLoginLevel` (124), which `login level` and `login reset` change
    /// (1204–1215), `SetLevel` assigns (347) and the admission reads (450).
    min_login_level: Mutex<i32>,
    /// `m_WelcomeMessage` (121, 191), which `login text` changes (1218–1223).
    welcome_message: Mutex<String>,
}

impl std::fmt::Debug for LLLoginService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LLLoginService")
            .field("startup", &self.startup)
            .finish_non_exhaustive()
    }
}

impl LLLoginService {
    /// The constructor's two halves: [`super::startup::open`]'s reads and the
    /// stores and clients the admission, the god-kill and the launch need.
    /// The pin builds its client per download (180) and per send
    /// (`InstantMessageServiceConnector.cs` 56, `SimulationServiceConnector`'s
    /// own `WebUtil.GetNewGlobalHttpClient` per request); these are the
    /// caller's and carry the fixed deadlines per request, so a grid that
    /// configures nothing opens no connection. One `reqwest::Client` can back
    /// both senders: it implements [`god_kill::GodKillSender`] and
    /// [`launch::LaunchSender`] alike.
    pub fn new(
        startup: Startup,
        stores: Arc<dyn LoginStores>,
        http: Arc<dyn god_kill::GodKillSender>,
        launch: Arc<dyn launch::LaunchSender>,
    ) -> Self {
        let welcome_message = Mutex::new(startup.welcome_message.clone());
        let min_login_level = Mutex::new(startup.min_login_level);
        Self {
            startup,
            stores,
            http,
            launch,
            min_login_level,
            welcome_message,
        }
    }

    /// The admission (376–522) with its exception path (691–696), preceded by
    /// the request line the pin writes at 371–372 before any check runs.
    ///
    /// Every log line the pin writes on a refusal is written here too, with
    /// its own text; the flow oracle records the reply and the call sequence,
    /// and the log is what tells an operator which rule answered.
    pub async fn admit(&self, request: &LoginRequest) -> Admission {
        // 367: the session id, random per login.
        let session = Uuid::new_v4();
        // 371–372: the pin's request line, written before any check runs.
        // `{5}` is the address without the port, as the pin's
        // `clientIP.Address.ToString()` gives it, and the trailing space is
        // the pin's own.
        tracing::info!(
            "[LLOGIN SERVICE]: Login request for {0} {1} at {2} using viewer {3}, channel {4}, IP {5}, Mac {6}, Id0 {7} ",
            request.first,
            request.last,
            request.start_location,
            request.client_version,
            request.channel,
            request.client_ip.ip(),
            request.mac,
            request.id0
        );
        match self.admit_inner(request, session).await {
            Ok(admission) => admission,
            Err(()) => {
                // 691–696: the warning, then the presence logout, then the
                // internal error. The pin's warning carries the exception's
                // text and stack at 693's `{2} {3}`; a `Failure` is
                // structured and carries neither, so the line keeps the
                // pin's prefix and drops them. The pin's `?.` makes a null
                // presence service a no-op; a store that refuses the logout
                // itself is still the exception path, so the reply does not
                // change.
                tracing::warn!(
                    "[LLOGIN SERVICE]: Exception processing login for {0} {1}",
                    request.first,
                    request.last
                );
                let _ = self.stores.presence_logout(session).await;
                Admission::InternalError
            }
        }
    }

    async fn admit_inner(&self, request: &LoginRequest, session: Uuid) -> Result<Admission, ()> {
        // 381–385: the client name the two patterns are matched against. A
        // version with a space in it is the name on its own; otherwise the
        // channel and the version are joined with one space.
        let client_name = if request.client_version.contains(' ') {
            request.client_version.clone()
        } else {
            format!("{} {}", request.channel, request.client_version)
        };

        // 387–401: the allowed rule.
        if let Some(pattern) = &self.startup.allowed_clients {
            let allowed = pattern.is_match(&client_name).map_err(|why| {
                tracing::warn!(
                    "[LLOGIN SERVICE]: the client rule could not match {client_name}: {why}"
                )
            })?;
            if !allowed {
                tracing::info!(
                    "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: client {2} is not allowed",
                    request.first,
                    request.last,
                    client_name
                );
                return Ok(Admission::Refused(
                    FailedLoginResponse::login_blocked_problem(),
                ));
            }
        }

        // 403–417: the denied rule.
        if let Some(pattern) = &self.startup.denied_clients {
            let denied = pattern.is_match(&client_name).map_err(|why| {
                tracing::warn!(
                    "[LLOGIN SERVICE]: the client rule could not match {client_name}: {why}"
                )
            })?;
            if denied {
                tracing::info!(
                    "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: client {2} is denied",
                    request.first,
                    request.last,
                    client_name
                );
                return Ok(Admission::Refused(
                    FailedLoginResponse::login_blocked_problem(),
                ));
            }
        }

        // 419–427: the denied macs, by `Contains` over the whole list text.
        if !self.startup.denied_macs.trim().is_empty()
            && self.startup.denied_macs.contains(&request.mac)
        {
            tracing::info!(
                "[LLOGIN SERVICE]: Login failed, reason: client with mac {0} is denied",
                request.mac
            );
            return Ok(Admission::Refused(
                FailedLoginResponse::login_blocked_problem(),
            ));
        }

        // 429–437: the denied id0s, the same test over the same kind of text.
        if !self.startup.denied_id0s.trim().is_empty()
            && self.startup.denied_id0s.contains(&request.id0)
        {
            tracing::info!(
                "[LLOGIN SERVICE]: Login failed, reason: client with ido {0} is denied",
                request.id0
            );
            return Ok(Admission::Refused(
                FailedLoginResponse::login_blocked_problem(),
            ));
        }

        // 442–448: the account.
        let account = self
            .stores
            .user_account(request.scope_id, &request.first, &request.last)
            .await
            .map_err(|_| ())?;
        let Some(account) = account else {
            tracing::info!(
                "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: user not found",
                request.first,
                request.last
            );
            return Ok(Admission::Refused(FailedLoginResponse::user_problem()));
        };

        // 450–456: the minimum level.
        let min_login_level = *self
            .min_login_level
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if account.user_level < min_login_level {
            tracing::info!(
                "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: user level is {2} but minimum login level is {3}",
                request.first,
                request.last,
                account.user_level,
                min_login_level
            );
            return Ok(Admission::Refused(
                FailedLoginResponse::login_blocked_problem(),
            ));
        }

        // 458–462: the services god agent is not a user. The pin's own
        // comment on these two lines is "really?".
        if account.principal_id == services_god_agent_id() {
            return Ok(Admission::Refused(FailedLoginResponse::user_problem()));
        }

        // 464–479: the scope rule. A zero scope takes the account's, and a
        // requested scope the account is not in and is not unscoped refuses.
        let mut scope_id = request.scope_id;
        if scope_id.is_nil() {
            scope_id = account.scope_id;
        } else if account.scope_id != scope_id && !account.scope_id.is_nil() {
            tracing::info!(
                "[LLOGIN SERVICE]: Login failed, reason: user {0} {1} not found",
                request.first,
                request.last
            );
            return Ok(Admission::Refused(FailedLoginResponse::user_problem()));
        }

        // 484–495: the `$1$` rule. A clear password becomes "$1$" plus its
        // MD5, the three-character prefix comes off either way, and the token
        // must parse as a UUID.
        let mut passwd = request.passwd.clone();
        if !passwd.starts_with("$1$") {
            passwd = format!("$1${}", crate::auth::hash::md5_text(&passwd));
        }
        // 486: `Remove(0, 3)` — exactly three characters, not a repeated
        // prefix strip. A password that already carries the marker twice,
        // `$1$$1$abc`, keeps the second one here and loses it to a
        // `trim_start_matches`.
        let stripped: Vec<char> = passwd.chars().collect();
        let passwd: String = stripped.get(3..).unwrap_or(&[]).iter().collect();
        let token = self
            .stores
            .authenticate(account.principal_id, &passwd, TOKEN_LIFETIME)
            .await
            .map_err(|_| ())?;
        // 489–495: `string.IsNullOrWhiteSpace(token) || !UUID.TryParse(token,
        // out secureSession)`. One test, one reply, one log line.
        // The grammar is the pin's and not the uuid crate's: `TryParse` takes
        // the dashed and the plain 32-hex forms and refuses the braced and the
        // `urn:` forms, which `Uuid::parse_str` would accept. The recording
        // says so — `braced-token` and `urn-token` in
        // `fixtures/login/flow/admission.json` both answer `UserProblem`.
        let trimmed = token.token.trim();
        let secure_session = if trimmed.is_empty() {
            None
        } else {
            super::handlers::parse_pin_uuid(trimmed).ok()
        };
        let Some(secure_session) = secure_session else {
            tracing::info!(
                "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: authentication failed",
                request.first,
                request.last
            );
            return Ok(Admission::Refused(FailedLoginResponse::user_problem()));
        };

        // 497–498: the GridUser record.
        let principal = account.principal_id.to_string();
        let grid_user = self
            .stores
            .grid_user_info(&principal)
            .await
            .map_err(|_| ())?;

        // 500–522: the duplicate-presence branch. 502–503 is the stale-session
        // half, which clears the record and goes on; 511 is the refusal, and
        // its test is `Online && !LastRegionID.IsZero()` — both halves of it,
        // so a record online with a nil `LastRegionID` falls through to the
        // inventory gate here exactly as it falls through at the pin.
        if !self.startup.allow_duplicate_presences
            && let Some(info) = grid_user
                .as_ref()
                .filter(|info| info.online && !info.last_region.is_nil())
        {
            let sessions = self
                .stores
                .presence_agents(std::slice::from_ref(&principal))
                .await
                .map_err(|_| ())?;
            if god_kill::online_flag_is_stale(sessions.as_deref()) {
                // 503–509: nothing refuses the login. The record is
                // cleared with the pin's own text and the login goes on.
                tracing::info!(
                    "[LLOGIN SERVICE]: {0} {1} was marked online in {2} without a session (a simulator stopped without logging them out); logging in",
                    request.first,
                    request.last,
                    info.last_region
                );
                self.stores
                    .logged_out(
                        &principal,
                        scope_id,
                        info.last_region,
                        &info.last_position,
                        &info.last_look,
                    )
                    .await
                    .map_err(|_| ())?;
            } else {
                // 511–520: the god-kill, then the logout inside it, then
                // the refusal. The sender's own `LoggedOut` at 1272–1273
                // runs first and 519's runs after; both are recorded.
                self.send_agent_god_kill_to_region(scope_id, account.principal_id, info)
                    .await
                    .map_err(|_| ())?;
                self.stores
                    .logged_out(
                        &principal,
                        scope_id,
                        info.last_region,
                        &info.last_position,
                        &info.last_look,
                    )
                    .await
                    .map_err(|_| ())?;
                return Ok(Admission::Refused(
                    FailedLoginResponse::already_logged_in_problem(),
                ));
            }
        }

        // 524–533: the inventory gate. The pin's `m_InventoryService` is
        // null when the section names no plugin, and the gate answers on
        // that state alone when `RequireInventory` is on.
        if self.startup.require_inventory && !self.stores.inventory_configured() {
            tracing::warn!(
                "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: inventory service not set up",
                request.first,
                request.last
            );
            return Ok(Admission::Refused(FailedLoginResponse::inventory_problem()));
        }

        // 535–537: the HG suitcase. Recorded only — Ferroan holds no HG
        // inventory service before P1.14, so the pin's `?.` is a no-op here
        // and makes no call (`docs/found/Q36c.md`).

        // 539: the skeleton fetch. The pin's call on a null service throws
        // when `RequireInventory` is off — the gate above answered when it
        // is on — and Ferroan takes the same exception path without a call
        // the pin never made.
        if !self.stores.inventory_configured() {
            return Err(());
        }
        let skeleton = self
            .stores
            .inventory_skeleton(account.principal_id)
            .await
            .map_err(|_| ())?;
        // 540: `(RequireInventory && null) || Count == 0`, in the pin's
        // order: the null list with the flag on answers here, the null list
        // with the flag off throws on `.Count`, and an empty list answers
        // here whatever the flag says.
        let skeleton = match skeleton {
            None if self.startup.require_inventory => {
                tracing::info!(
                    "[LLOGIN SERVICE]: Login failed, for {0} {1}, reason: unable to retrieve user inventory",
                    request.first,
                    request.last
                );
                return Ok(Admission::Refused(FailedLoginResponse::inventory_problem()));
            }
            None => return Err(()),
            Some(list) if list.is_empty() => {
                tracing::info!(
                    "[LLOGIN SERVICE]: Login failed, for {0} {1}, reason: unable to retrieve user inventory",
                    request.first,
                    request.last
                );
                return Ok(Admission::Refused(FailedLoginResponse::inventory_problem()));
            }
            Some(list) => list,
        };

        // 548–562: the presence login. The seam always holds the presence
        // service (`docs/found/Q36c.md`), so the pin's 551 guard has no
        // counterpart and the read runs unconditionally.
        let principal = account.principal_id.to_string();
        let presence = self
            .stores
            .presence_login_agent(&principal, session, secure_session)
            .await
            .map_err(|_| ())?;
        if !presence {
            tracing::info!(
                "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: could not login presence",
                request.first,
                request.last
            );
            return Ok(Admission::Refused(FailedLoginResponse::grid_problem()));
        }

        // 564–598: the home region. The two missing-home warnings are the
        // pin's own text and print the account's `Name`; the fabrication at
        // 592–598 stands in for a fetch that answered null, and the record
        // it fabricates is the one the decision and the reply read.
        let mut grid_user = grid_user;
        let mut home: Option<RegionRow> = None;
        if let Some(info) = grid_user.as_ref() {
            if info.home_region.is_nil() {
                // 570–576: the first missing-home warning.
                if request.start_location == "home" {
                    tracing::warn!(
                        "User {0} tried to login to a 'home' start location but they have none set",
                        account.name()
                    );
                }
            } else {
                // 577–590: the fetch.
                home = self
                    .stores
                    .region_by_uuid(scope_id, info.home_region)
                    .await
                    .map_err(|_| ())?;
                if home.is_none() && request.start_location == "home" {
                    // 584–589: the second missing-home warning.
                    tracing::warn!(
                        "User {0} tried to login to a 'home' start location with ID {1} but this was not found.",
                        account.name(),
                        info.home_region
                    );
                }
            }
        } else {
            // 592–598: the fabrication.
            tracing::debug!("Failed to fetch GridUserInfo. Creating empty GridUserInfo as home");
            grid_user = Some(GridUserInfoRow::fabricated());
        }

        // 600–621: the destination call and its null path.
        let mut decision = self
            .find_destination(
                &account,
                scope_id,
                grid_user.as_ref(),
                &request.start_location,
                home.as_ref(),
            )
            .await
            .map_err(|_| ())?;
        if decision.destination.is_none() {
            // 607–615: the null path. The pin's 609 logout is unconditional
            // (unlike the exception path's `?.` at 694), and a refusal from
            // it throws into the catch at 691–696 like the pin's does.
            self.stores.presence_logout(session).await.map_err(|_| ())?;
            tracing::info!(
                "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: destination not found",
                request.first,
                request.last
            );
            return Ok(Admission::Refused(FailedLoginResponse::grid_problem()));
        }
        if let Some(destination) = &decision.destination {
            // 616–621: the debug line. The pin's `{1}` is
            // `destination.ExternalEndPoint` (`IGridService.cs` 473–476),
            // which the seam does not carry — the endpoint policy is
            // deferred (`docs/found/Q36e.md`) — so the server URI stands in
            // for a line nothing records.
            tracing::debug!(
                "[LLOGIN SERVICE]: Found destination {0}, endpoint {1} for {2} {3}",
                destination.region_name,
                destination.server_uri,
                request.first,
                request.last
            );
        }

        // 623–625: the gatekeeper is null at this pin, so the destination is
        // local until P1.14 lands a gatekeeper.
        let destination_is_local = decision.gatekeeper.is_none();

        // 627–628: the Godlike join.
        if account.user_level >= 200 {
            decision.flags |= TELEPORT_GODLIKE;
        }

        // 629–654: Q36d's continuation — the avatar, the launch, the failure
        // path and the login marker. The pin's try block runs to 689 and its
        // catch at 691–696 wraps all of it, so every store read below answers
        // a `Failure` and the `?`s throw into the same catch the admission's
        // reads do.

        // 632–636: the avatar. The pin's null-service guard at 633 has no
        // counterpart (the convention [`LoginStores::inventory_configured`]
        // records); the fetch's null answer is the failed fetch, which
        // `MakeAgent` (1072–1073) answers with a fresh default appearance.
        let avatar = self
            .stores
            .avatar_appearance(account.principal_id)
            .await
            .map_err(|_| ())?;
        let avatar = avatar.as_ref().map(WireAppearance::from_stored);

        // 641–643: the launch. The pin's `where`, `reason` and `dest` outs
        // are [`Launch`]'s answer, and 644's `destination = dest` reads the
        // landed row from it.
        let launch = self
            .launch_at_grid(
                &account,
                avatar.as_ref(),
                session,
                secure_session,
                request,
                &decision,
            )
            .await?;

        match launch {
            Launch::Refused { reason } => {
                // 645–651: the launch-failure path. The pin's 647 logout is
                // unconditional (unlike the exception path's `?.` at 694),
                // and a refusal from it throws into the catch at 691–696
                // like the pin's does.
                self.stores.presence_logout(session).await.map_err(|_| ())?;
                // 648: the pin's own line, with the launch's reason.
                tracing::info!(
                    "[LLOGIN SERVICE]: Login failed for {0} {1}, reason: {2}",
                    request.first,
                    request.last,
                    reason
                );
                // 649: the general constructor (89–94) with the launch's own
                // reason text; `login = "false"` is the constructor's.
                Ok(Admission::Refused(FailedLoginResponse::new("key", &reason)))
            }
            Launch::Landed {
                circuit,
                destination,
                where_: landed_where,
            } => {
                // 644: destination = dest — the landed region, a fallback's
                // when one took the agent, with 1006's "safe" beside it.
                decision.destination = Some(destination);
                decision.where_ = landed_where;
                // 653–654: only now we can assume a login. The record the
                // grid-user service answers is the updated one; its Login
                // timestamp is wall clock and the recordings fold it the way
                // they fold the session id at 367.
                let principal_id = account.principal_id.to_string();
                let grid_user = Some(
                    self.stores
                        .grid_user_logged_in(&principal_id)
                        .await
                        .map_err(|_| ())?,
                );
                // 656–689: the friends fetch and the reply are P1.13f's.
                Ok(Admission::Admitted(Box::new(Admitted {
                    session,
                    secure_session,
                    real_id: token.real_id,
                    account,
                    scope_id,
                    grid_user,
                    skeleton,
                    home,
                    decision,
                    destination_is_local,
                    circuit: *circuit,
                })))
            }
        }
    }

    /// `LaunchAgentAtGrid` (964–1059): the local branch (977–1013) — the
    /// whole of it at this pin, because the gatekeeper is always null (625)
    /// and the user-agent branch (1015–1053) is P1.14b3's, recorded only.
    ///
    /// The pin picks its connector between the local simulation service
    /// (982–983, the constructor's argument at 275) and the remote one
    /// (984–985, the `SimulationService` plugin loaded at 255–256); Ferroan's
    /// login client is the remote wire and is built in, so the selection
    /// collapses into the one sender [`LLLoginService::new`] takes, and the
    /// pin's null-connector answer (987–988) — a failed login with the empty
    /// reason, before the circuit is built — has no counterpart while a
    /// sender is always held. `docs/found/Q36d.md` records that departure and
    /// the one the `UserAgentService` config leaves: a grid that configures
    /// one gets the pin's indirect launch, which Ferroan answers with the
    /// direct one until P1.14b3 lands.
    ///
    /// The relaunch loop (995–1012) is the pin's, with Ferroan's bound:
    /// [`launch::LAUNCH_ATTEMPTS`] `LaunchAgentDirectly` attempts in total,
    /// reported under `login.launch-attempts` when the grid's list runs past
    /// it, where the pin walks uncapped.
    async fn launch_at_grid(
        &self,
        account: &AccountRow,
        avatar: Option<&WireAppearance>,
        session: Uuid,
        secure_session: Uuid,
        request: &LoginRequest,
        decision: &Decision,
    ) -> Result<Launch, ()> {
        // 968: where = currentWhere. 970: reason = string.Empty.
        let mut where_ = decision.where_.clone();
        let mut reason = String::new();
        // 964–966's destination: 607–615 refused a null one before the
        // launch runs, so the row is here; the arm keeps the pin's shape for
        // an invariant it cannot break.
        let Some(mut destination) = decision.destination.clone() else {
            return Ok(Launch::Refused { reason });
        };

        // 990: circuitCode = (uint)Random.Shared.Next().
        let circuit_code = random_circuit_code();
        // 1091 + 1096–1151: SetServiceURLs runs inside the pin's MakeAgent;
        // here the merge runs first, because its write-back (1147–1148) has
        // to precede the launch sends either way.
        let urls = set_service_urls(
            account.service_urls.as_deref(),
            &self.startup.login_keys,
            &self.startup.gatekeeper_url,
        );
        if urls.write_back {
            // 1147–1148: the grid operator overrode the defaults, so store
            // the correct ones. A refusal from it throws into the catch at
            // 691–696 like the pin's StoreUserAccount exception does.
            self.stores
                .store_user_account(account, &urls.account)
                .await
                .map_err(|_| ())?;
        }
        // 991–992: MakeAgent. The pin's `clientIP.Address.ToString()` is the
        // request's address without its port.
        let mut circuit = make_agent(
            account,
            avatar,
            session,
            secure_session,
            circuit_code,
            decision.position,
            &request.client_ip.ip().to_string(),
            &request.client_version,
            &request.channel,
            &request.mac,
            &request.id0,
            urls.circuit,
        );

        // 994: the primary attempt at the destination. The budget counts it:
        // the bound is eight LaunchAgentDirectly attempts in total.
        let mut budget = AttemptBudget::new();
        budget.spend();
        let attempt = launch::launch_agent_directly(
            &*self.launch,
            &destination,
            &mut circuit,
            decision.flags,
        )
        .await;
        let mut success = attempt.success;
        reason = attempt.reason;

        // 995–1012: the fallback relaunches. 995's grid-service null guard
        // has no counterpart: the seam always holds the grid service (the
        // convention [`LoginStores::inventory_configured`] records).
        if !success {
            // 998: the grid's fallback list, walked from the ORIGINAL
            // destination's world coordinates — the pin reads
            // destination.RegionLocX/Y, and `destination` stays the original
            // until a relaunch lands.
            let fallbacks = self
                .stores
                .fallback_regions(
                    account.scope_id,
                    destination.region_loc_x,
                    destination.region_loc_y,
                )
                .await
                .map_err(|_| ())?;
            // 999: a null list is nothing to walk.
            if let Some(fallbacks) = fallbacks {
                for region in fallbacks {
                    // docs/LIMITS.md's login.launch-attempts: the pin walks the
                    // list uncapped; Ferroan stops at the bound and reports.
                    if !budget.spend() {
                        budget.report_stop();
                        break;
                    }
                    // 1003: the relaunch carries ViaRegionID, at the same
                    // circuit — a failed CreateAgent never rotated its
                    // service session id (96–107), and the context is fresh
                    // per attempt (1155).
                    let attempt = launch::launch_agent_directly(
                        &*self.launch,
                        &region,
                        &mut circuit,
                        decision.flags | TELEPORT_VIA_REGION_ID,
                    )
                    .await;
                    success = attempt.success;
                    reason = attempt.reason;
                    if success {
                        // 1006–1008: the agent is safe, and the region that
                        // took it is the destination.
                        where_ = "safe".to_string();
                        destination = region;
                        break;
                    }
                }
            }
        }

        // 1054–1058: dest = destination; the circuit, or null.
        if success {
            Ok(Launch::Landed {
                circuit: Box::new(circuit),
                destination,
                where_,
            })
        } else {
            Ok(Launch::Refused { reason })
        }
    }

    /// `FindDestination` (701–898): the destination decision for one start
    /// location. The pin's signature carries `sessionID` (702) and its body
    /// never reads it, so the port does not; the gatekeeper is the pin's
    /// `out` (703) and is always null at this pin.
    ///
    /// The grid reads answer a [`Failure`] rather than throwing: the pin's
    /// service calls throw, `FindDestination` does not catch, and the catch
    /// at 691–696 turns any of them into `LogoutAgent` then `InternalError`
    /// — the same shape with the exception named. The `uri:` branch's parse
    /// refusal (811–813) and the clamp's ascending-order refusal (786–787)
    /// take the same path, because the pin throws there too.
    pub async fn find_destination(
        &self,
        account: &AccountRow,
        scope: Uuid,
        grid_user: Option<&GridUserInfoRow>,
        start_location: &str,
        home: Option<&RegionRow>,
    ) -> Result<Decision, Failure> {
        // 706–715: the defaults every branch starts from, held as the pin's
        // out parameters.
        let mut decision = Decision {
            destination: None,
            gatekeeper: None,
            where_: "home".to_string(),
            position: Vector3 {
                x: 128.0,
                y: 128.0,
                z: 0.0,
            },
            look_at: Vector3 {
                x: 0.0,
                y: 1.0,
                z: 0.0,
            },
            flags: TELEPORT_VIA_LOGIN,
        };
        tracing::debug!(
            "[LLOGIN SERVICE]: Finding destination matching start location {0} for {1}",
            start_location,
            account.name()
        );

        // 717–718: the pin's null grid service answers null. The seam always
        // holds one (`docs/found/Q36c.md`), so the guard has no counterpart.

        if start_location == "home" {
            // 720–752: logging into the home region.
            let Some(info) = grid_user else {
                // 723–724.
                return Ok(decision);
            };
            if let Some(home) = home {
                // 726–732: the home branch.
                decision.position = position_vector(&info.home_position)?;
                decision.look_at = position_vector(&info.home_look)?;
                decision.flags |= TELEPORT_VIA_HOME;
                decision.destination = Some(home.clone());
                return Ok(decision);
            }
            // 734–740: the default regions.
            let defaults = self.stores.default_regions(scope).await?;
            if let Some(list) = defaults.as_ref().filter(|list| !list.is_empty()) {
                decision.flags |= TELEPORT_VIA_REGION_ID;
                decision.where_ = "safe".to_string();
                decision.destination = Some(list[0].clone());
                return Ok(decision);
            }
            // 742–750: the alternative.
            tracing::warn!(
                "[LLOGIN SERVICE]: User {0} {1} does not have a valid home and this grid does not have default locations. Attempting to find random region",
                account.first_name,
                account.last_name
            );
            if let Some(region) = self.find_alternative_region(scope).await? {
                decision.flags |= TELEPORT_VIA_REGION_ID;
                decision.where_ = "safe".to_string();
                decision.destination = Some(region);
                return Ok(decision);
            }
            return Ok(decision);
        }
        if start_location == "last" {
            // 753–792: logging into the last visited region.
            decision.where_ = "last".to_string();
            let Some(info) = grid_user else {
                // 758–759.
                return Ok(decision);
            };
            // 763: the short-circuit — a nil `LastRegionID` never reaches the
            // fetch, and a fetch that answers null takes the fallback path.
            let region = if info.last_region.is_nil() {
                None
            } else {
                self.stores.region_by_uuid(scope, info.last_region).await?
            };
            let Some(region) = region else {
                // 765–781: the defaults, then the alternative.
                let defaults = self.stores.default_regions(scope).await?;
                if let Some(list) = defaults.as_ref().filter(|list| !list.is_empty()) {
                    decision.flags |= TELEPORT_VIA_REGION_ID;
                    decision.where_ = "safe".to_string();
                    decision.destination = Some(list[0].clone());
                    return Ok(decision);
                }
                tracing::info!(
                    "[LLOGIN SERVICE]: Last Region Not Found Attempting to find random region"
                );
                if let Some(region) = self.find_alternative_region(scope).await? {
                    decision.flags |= TELEPORT_VIA_REGION_ID;
                    decision.where_ = "safe".to_string();
                    decision.destination = Some(region);
                }
                // 791: the null alternative answers null with `where` still
                // "last" — the pin sets "safe" only inside the not-null test
                // at 776.
                return Ok(decision);
            };
            // 783–789: the clamp, against the region's own sizes.
            decision.position = position_vector(&info.last_position)?;
            decision.position.x =
                clamp_coordinate(decision.position.x, 0.5, region.region_size_x as f32 - 0.5)?;
            decision.position.y =
                clamp_coordinate(decision.position.y, 0.5, region.region_size_y as f32 - 0.5)?;
            decision.look_at = position_vector(&info.last_look)?;
            decision.destination = Some(region);
            return Ok(decision);
        }

        // 775–892: the `uri:` form.
        decision.flags |= TELEPORT_VIA_REGION_ID;
        decision.where_ = "url".to_string();
        // 799–803: the match. `Regex.Match` does not return null, so the
        // pin's guard at 804–808 is dead and its log line at 806 never runs;
        // a start location matching none of the three forms reaches the
        // parse below with the empty group values and throws there, which
        // the recording answers `InternalError` — the case that tells the
        // dead null guard from a real one.
        let found = ferroan_regex::captures(URI_REGEX, start_location, 0).map_err(|_| Failure)?;
        // The groups of a successful match in `Match.Groups` order: the whole
        // match, then `region`, `x`, `y` and `z` (699's declaration order).
        // A non-match answers no captures, and the empty values below are
        // what the pin's `float.Parse` throws on.
        let group = |index: usize| -> String {
            found
                .get(index)
                .map(|capture| String::from_utf16_lossy(&capture.units))
                .unwrap_or_default()
        };
        // 811–813: the parse, before the region name is read.
        decision.position = Vector3 {
            x: parse_uri_float(&group(2))?,
            y: parse_uri_float(&group(3))?,
            z: parse_uri_float(&group(4))?,
        };
        // 815–816: the region name. `Group.ToString()` never answers null and
        // the pattern's `[^&]+` makes the group participate in every
        // successful match, so the pin's `is not null` test holds on every
        // path that reaches it and its else branch at 881–891 is dead, like
        // the 804 guard. The port keeps the branch's shape so the two read
        // alike; the empty-name path below is the dead one.
        let region_name = group(1);
        if region_name.is_empty() {
            // 881–891: the dead branch — the defaults, and no alternative
            // fallback (the pin's 831–844 shape is only on the live path).
            let defaults = self.stores.default_regions(scope).await?;
            if let Some(list) = defaults.as_ref().filter(|list| !list.is_empty()) {
                decision.where_ = "safe".to_string();
                decision.destination = Some(list[0].clone());
            }
            return Ok(decision);
        }
        if region_name.contains('@') {
            // 847–851: the `@`-bearing name, answered "no longer supported".
            // The commented-out direct-HG path below it (853–878) is P1.14's.
            tracing::info!("[LLLOGIN SERVICE]: Got Custom direct HG Login URI no longer supported");
            return Ok(decision);
        }
        // 818–846: the region-name lookup, with the default and alternative
        // fallbacks.
        if let Some(region) = self.stores.region_by_name(scope, &region_name).await? {
            decision.destination = Some(region);
            return Ok(decision);
        }
        tracing::info!(
            "[LLLOGIN SERVICE]: Got Custom Login URI {0}, can't locate region {1}. Trying defaults.",
            start_location,
            region_name
        );
        let defaults = self.stores.default_regions(scope).await?;
        if let Some(list) = defaults.as_ref().filter(|list| !list.is_empty()) {
            decision.where_ = "safe".to_string();
            decision.destination = Some(list[0].clone());
            return Ok(decision);
        }
        tracing::info!("[LLOGIN SERVICE]: Last Region Not Found Attempting to find random region");
        if let Some(region) = self.find_alternative_region(scope).await? {
            decision.where_ = "safe".to_string();
            decision.destination = Some(region);
            return Ok(decision);
        }
        tracing::info!(
            "[LLLOGIN SERVICE]: Got Custom Login URI {0}, Grid does not provide default regions and no alternative found.",
            start_location
        );
        Ok(decision)
    }

    /// `FindAlternativeRegion` (900–914): the fallback regions at world
    /// (1000, 1000) — `(int)Util.RegionToWorldLoc(1000)` on both axes, or
    /// 256000 (`Util.cs` 450–453) — and then the online regions, cut at the
    /// pin's 10 (908), when `AllowLoginFallbackToAnyRegion` is on (906).
    async fn find_alternative_region(&self, scope: Uuid) -> Result<Option<RegionRow>, Failure> {
        let world = WORLD_ALTERNATIVE_COORDINATE;
        let regions = self.stores.fallback_regions(scope, world, world).await?;
        if let Some(list) = regions.as_ref().filter(|list| !list.is_empty()) {
            return Ok(Some(list[0].clone()));
        }
        if self.startup.allow_login_fallback_to_any_region {
            let regions = self
                .stores
                .online_regions(scope, world, world, ONLINE_REGION_COUNT)
                .await?;
            if let Some(list) = regions.as_ref().filter(|list| !list.is_empty()) {
                return Ok(Some(list[0].clone()));
            }
        }
        Ok(None)
    }

    /// `SendAgentGodKillToRegion` (1242–1276): the region's `ServerURI`, the
    /// `grid_instant_message` god-kill, the send whose result the pin
    /// discards (1270) and the `LoggedOut` inside it (1272–1273).
    ///
    /// A region the grid service does not know, or one with no `ServerURI`,
    /// answers false without sending (1247–1252). Neither answers anything
    /// the login changes: the caller's branch refuses `AlreadyLoggedInProblem`
    /// either way (520), and the sender's own `LoggedOut` runs only when a
    /// send was attempted.
    async fn send_agent_god_kill_to_region(
        &self,
        scope: Uuid,
        agent: Uuid,
        info: &GridUserInfoRow,
    ) -> Result<bool, ()> {
        let region = self
            .stores
            .region_by_uuid(scope, info.last_region)
            .await
            .map_err(|_| ())?;
        let Some(region) = region else {
            return Ok(false);
        };
        if region.server_uri.is_empty() {
            return Ok(false);
        }
        // 1259: the one member that reads the clock, and `(uint)` of
        // `Util.UnixTimeSinceEpoch()`, which returns an `int`
        // (`Util.cs` 1143-1147). The two agree at every epoch second the
        // `(int)` step can represent — to 2^31-1, or 19 January 2038 — and
        // past that the double-to-int conversion is outside the specified
        // range, so what the pin writes there is an artifact of the runtime's
        // instruction and not a rule. Ferroan saturates at `u32::MAX` and
        // records the departure here rather than wrapping to match an
        // unspecified value.
        let timestamp = u32::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_secs())
                .unwrap_or(0),
        )
        .unwrap_or(u32::MAX);
        let body = god_kill::god_kill_body(agent, scope, timestamp, &self.startup.message_key);
        let outcome = self.http.send(&region.server_uri, &body).await;
        match &outcome {
            Outcome::Failed(why) => {
                // 73: the connector's own error log, which the pin writes
                // and the login cannot see.
                tracing::error!(
                    "[GRID INSTANT MESSAGE]: Error sending message to {0} : {1}",
                    region.server_uri,
                    why
                );
            }
            Outcome::NoAnswer => {
                // 67: the connector's debug line for a reply with no
                // `success` key.
                tracing::debug!(
                    "[GRID INSTANT MESSAGE]: No response from {0}",
                    region.server_uri
                );
            }
            _ => {}
        }
        if outcome.delivered() {
            tracing::debug!(
                "[GRID INSTANT MESSAGE]: delivered to {0}",
                region.server_uri
            );
        }
        // 1272–1273: the logout inside the sender, with `UUID.Zero` as the
        // scope and the record's own region, position and look.
        self.stores
            .logged_out(
                &agent.to_string(),
                Uuid::nil(),
                info.last_region,
                &info.last_position,
                &info.last_look,
            )
            .await
            .map_err(|_| ())?;
        Ok(true)
    }

    /// `SetLevel` (303–352): gated by `AllowRemoteSetLoginLevel`, the reply
    /// mixes the string `"false"` at 307 with the bool `true` at 350, and the
    /// pin's own spelling of both is kept.
    pub async fn set_level(&self, first: &str, last: &str, passwd: &str, level: i32) -> XmlValue {
        let refused = || {
            XmlValue::struct_of(vec![(
                "success".to_string(),
                XmlValue::Text("false".to_string()),
            )])
        };
        if !self.startup.allow_remote_set_login_level {
            return refused();
        }
        let account = match self.stores.user_account(Uuid::nil(), first, last).await {
            Ok(Some(account)) => account,
            Ok(None) => {
                tracing::info!(
                    "[LLOGIN SERVICE]: Set Level failed, user {0} {1} not found",
                    first,
                    last
                );
                return refused();
            }
            Err(_failure) => {
                // 341–345: the pin's catch answers the same reply and logs
                // the exception's text at 343; the port's `Failure` carries
                // none, so the line keeps the pin's prefix.
                tracing::error!("[LLOGIN SERVICE]: SetLevel failed, exception");
                return refused();
            }
        };
        if account.user_level < 200 {
            tracing::info!("[LLOGIN SERVICE]: Set Level failed, reason: user level too low");
            return refused();
        }
        // 331: "We don't support clear passwords here", so the same `$1$`
        // rule the admission runs, without the prefix strip the admission
        // adds: the pin passes `passwd` as it came.
        let token = match self
            .stores
            .authenticate(account.principal_id, passwd, TOKEN_LIFETIME)
            .await
        {
            Ok(token) => token,
            Err(_failure) => {
                tracing::error!("[LLOGIN SERVICE]: SetLevel failed, exception");
                return refused();
            }
        };
        // 333–336: the empty-or-unparsable test, in the pin's order.
        // 333–336: the same grammar as 489, and the same refusal.
        if token.token.trim().is_empty()
            || super::handlers::parse_pin_uuid(token.token.trim()).is_err()
        {
            tracing::info!("[LLOGIN SERVICE]: SetLevel failed, reason: authentication failed");
            return refused();
        }
        // 347: the pin's assignment, and the only thing `SetLevel` stores — the
        // reply carries no member for it, so the recording carries the stored
        // value beside the reply and `set_level_matches_the_recording` reads it
        // back. 450 admits or refuses on this field, so what the drive leaves in
        // it is observable behaviour and not an internal.
        // The block is the whole write and nothing else, as it was under the
        // old `if let Ok`: the guard is dropped before the line below and
        // before the reply, so the critical section does not grow. It recovers
        // a poisoned lock the way the three reads in this file do (432, 816,
        // 831) and the way this crate recovers one everywhere else, because the
        // old shape skipped the write and still answered `success`, reporting a
        // change that never landed.
        {
            let mut current = self
                .min_login_level
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            *current = level;
        }
        // 348: the line the pin writes after the assignment.
        tracing::info!(
            "[LLOGIN SERVICE]: Login level set to {0} by {1} {2}",
            level,
            first,
            last
        );
        XmlValue::struct_of(vec![("success".to_string(), XmlValue::Bool(true))])
    }

    /// The three console commands (1173–1226): `login level`, `login reset`
    /// and `login text`.
    ///
    /// `ferroan-robust` has no `MainConsole`, so these take the same argv the
    /// C# handlers see — `cmd[1]` is the subcommand and `cmd[2]` its value,
    /// exactly as `HandleLoginCommand` indexes them (1194–1197) — and the
    /// lines the pin writes to the console are the outcome's.
    pub fn command(&self, argv: &[&str]) -> CommandOutcome {
        let Some(subcommand) = argv.get(1).copied() else {
            return CommandOutcome::error("login: missing subcommand");
        };
        match subcommand {
            "level" => {
                if argv.len() > 2 {
                    // 1205: Int32.TryParse, whose grammar is the runtime's
                    // and not Nini's.
                    match parse_level(argv[2]) {
                        Some(level) => {
                            {
                                let mut current = self
                                    .min_login_level
                                    .lock()
                                    .unwrap_or_else(|error| error.into_inner());
                                *current = level;
                            }
                            CommandOutcome::lines(vec![format!(
                                "Set minimum login level to {level}"
                            )])
                        }
                        None => CommandOutcome::lines(vec![format!(
                            "ERROR: {} is not a valid login level",
                            argv[2]
                        )]),
                    }
                } else {
                    CommandOutcome::lines(Vec::new())
                }
            }
            "reset" => {
                // 1210–1213: back to what the section says. The pin re-reads
                // `m_LoginServerConfig.GetInt("MinLoginLevel", 0)`; the reads
                // are the constructor's, so the configured value is the one
                // `startup::reads` answered and not a second read.
                let level = self.startup.min_login_level;
                {
                    let mut current = self
                        .min_login_level
                        .lock()
                        .unwrap_or_else(|error| error.into_inner());
                    *current = level;
                }
                CommandOutcome::lines(vec![format!("Reset min login level to {level}")])
            }
            "text" => {
                if argv.len() > 2 {
                    let text = argv[2];
                    // This arm locks the same mutex twice, so each write is
                    // its own block and the first guard is dropped before the
                    // second lock is taken; a guard left bound across both
                    // would deadlock the arm against itself. Both recover a
                    // poisoned lock as the reads do.
                    {
                        let mut current = self
                            .welcome_message
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        *current = text.to_string();
                    }
                    // 1219–1222: the pin prints the text as written and only
                    // then replaces the two-character sequence, so the console
                    // shows the spelling the operator typed.
                    let outcome = CommandOutcome::lines(vec![format!(
                        "Login welcome message set to '{text}'"
                    )]);
                    {
                        let mut current = self
                            .welcome_message
                            .lock()
                            .unwrap_or_else(|error| error.into_inner());
                        *current = current.replace("\\n", "\n");
                    }
                    outcome
                } else {
                    CommandOutcome::lines(Vec::new())
                }
            }
            _ => CommandOutcome::error("unknown login command"),
        }
    }

    /// The welcome message the reply carries, after `login text`'s
    /// replacement (1218–1223).
    pub fn welcome_message(&self) -> String {
        self.welcome_message
            .lock()
            .map(|message| message.clone())
            .unwrap_or_else(|error| error.into_inner().clone())
    }

    /// `m_MinLoginLevel` (124), which `login level` (1204–1209) and
    /// `login reset` (1210–1213) change and the admission's level rule (450)
    /// reads.
    ///
    /// A getter beside [`Self::welcome_message`] because the recording's state
    /// dump names it: a write nothing can read is a write nothing can check,
    /// and `console-commands` drives `login level`, `login reset` and the
    /// admission's own read of the same field through it.
    pub fn min_login_level(&self) -> i32 {
        self.min_login_level
            .lock()
            .map(|level| *level)
            .unwrap_or_else(|error| *error.into_inner())
    }

    /// `m_MaxAgentGroups` (198–201), for the reply's `max_agent_groups`.
    pub fn max_agent_groups(&self) -> i32 {
        self.startup.max_agent_groups
    }

    /// The default `MaxAgentGroups` the pin starts from, re-exported so the
    /// reply's own default and this one cannot drift apart.
    pub const fn default_max_agent_groups() -> i32 {
        DEFAULT_MAX_AGENT_GROUPS
    }
}

/// `Int32.TryParse` over one console argument (1205): the runtime's grammar,
/// which `ferroan_http::parse_int32` carries and Nini's does not.
fn parse_level(text: &str) -> Option<i32> {
    ferroan_http::parse_int32(text).ok()
}

/// One position text as the seam carries it, parsed with the grid-user
/// wire's own rule ([`crate::griduser::parse_vector`], which accepts the
/// angle-bracketed and the bare forms and the infinity spellings) into the
/// [`Vector3`] the pin's `Vector3` holds. A text the rule refuses is the
/// exception path: the pin's field holds three floats and cannot be
/// malformed, so a refusal is a seam fault and not a pin behaviour.
fn position_vector(text: &str) -> Result<Vector3, Failure> {
    crate::griduser::parse_vector(text)
        .map(|vector| Vector3 {
            x: vector.x,
            y: vector.y,
            z: vector.z,
        })
        .ok_or(Failure)
}

/// `float.Parse(group, Culture.NumberFormatInfo)` (811–813): en-US
/// (`Culture.cs` 86–89). The regex's grammar (699) admits only digits and at
/// most one dot, so the two parsers agree on every value the group can hold
/// except the ones past `f32::MAX`, where .NET throws `OverflowException`
/// and Rust answers infinity; the infinite result is the overflow and takes
/// the same exception path. The empty group — what a non-match leaves — is
/// the `FormatException` the recording's `InternalError` cases throw on.
fn parse_uri_float(text: &str) -> Result<f32, Failure> {
    let value: f32 = text.parse().map_err(|_| Failure)?;
    if !value.is_finite() {
        return Err(Failure);
    }
    Ok(value)
}

/// `Math.Clamp(value, 0.5f, regionSize - 0.5f)` (786–787). All three arguments
/// are `float`, so .NET binds the `Single` overload, not the generic
/// `CompareTo` one; measured on the pin's runtime that overload returns a NaN
/// value unchanged, because a NaN satisfies neither `value < min` nor
/// `value > max`, and throws `ArgumentException` when the bounds are not
/// ascending — a region smaller than one metre — which the catch answers
/// `InternalError`. The comparison is written out rather than calling Rust's
/// `clamp`, which panics where .NET throws; a NaN value then falls through both
/// comparisons to `Ok`, as .NET returns it.
fn clamp_coordinate(value: f32, min: f32, max: f32) -> Result<f32, Failure> {
    if max < min {
        return Err(Failure);
    }
    if value < min {
        Ok(min)
    } else if value > max {
        Ok(max)
    } else {
        Ok(value)
    }
}

/// The lines a console command writes, and the error a command this build
/// does not know answers. `ferroan-robust` has no `MainConsole` to write to,
/// as `account::commands` records for the same reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommandOutcome {
    /// What the pin would have written with `MainConsole.Instance.Output`.
    pub lines: Vec<String>,
    /// A command the pin never registered.
    pub error: Option<String>,
}

impl CommandOutcome {
    fn lines(lines: Vec<String>) -> Self {
        Self { lines, error: None }
    }

    fn error(message: impl Into<String>) -> Self {
        Self {
            lines: Vec::new(),
            error: Some(message.into()),
        }
    }
}
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex as StdMutex;

    use crate::login::startup::{ACCESS_CONTROL_BYTE_CAP, Startup};
    use ferroan_config::Config;

    /// One recorded call, in the order the admission made it.
    #[derive(Clone, Debug, PartialEq, Eq)]
    pub enum Call {
        UserAccount {
            scope: Uuid,
            first: String,
            last: String,
        },
        Authenticate {
            principal: Uuid,
            passwd: String,
            lifetime: i32,
        },
        GridUserInfo(String),
        LoggedOut {
            principal: String,
            scope: Uuid,
            region: Uuid,
        },
        RegionByUuid(Uuid),
        PresenceAgents(Vec<String>),
        PresenceLogout(Uuid),
        InventorySkeleton(Uuid),
        PresenceLoginAgent(String),
        RegionByName(Uuid, String),
        DefaultRegions(Uuid),
        FallbackRegions(Uuid, i32, i32),
        OnlineRegions(Uuid, i32, i32, i32),
        AvatarAppearance(Uuid),
        StoreUserAccount(Uuid, Vec<(String, String)>),
        GridUserLoggedIn(String),
    }

    /// One folder of the skeleton the gate lets through (539–546). The
    /// continuation reads the count and nothing else, so the fields are the
    /// fixture's and not a store's.
    fn folder() -> FolderBase {
        FolderBase {
            parent_id: Uuid::nil(),
            kind: 0,
            version: 0,
            name: "My Inventory".to_string(),
            owner: Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
            id: Uuid::parse_str("00000000-0000-4000-8000-000000000010").unwrap(),
        }
    }

    /// One region row, the fixture's sizes and location.
    fn region(id: Uuid, name: &str) -> RegionRow {
        RegionRow {
            server_uri: "http://127.0.0.1:9000/".to_string(),
            region_id: id,
            region_name: name.to_string(),
            region_size_x: 256,
            region_size_y: 256,
            region_loc_x: 0,
            region_loc_y: 0,
        }
    }

    /// A store that answers what a case sets and records every call.
    struct Mock {
        calls: StdMutex<Vec<Call>>,
        account: Option<AccountRow>,
        token: Result<AuthToken, Failure>,
        grid_user: Result<Option<GridUserInfoRow>, Failure>,
        agents: Result<Option<Vec<super::super::god_kill::Session>>, Failure>,
        region: Result<Option<RegionRow>, Failure>,
        account_fails: bool,
        inventory_configured: bool,
        skeleton: Result<Option<Vec<FolderBase>>, Failure>,
        login_agent: Result<bool, Failure>,
        defaults: Result<Option<Vec<RegionRow>>, Failure>,
        fallbacks: Result<Option<Vec<RegionRow>>, Failure>,
        online: Result<Option<Vec<RegionRow>>, Failure>,
        region_by_name: Result<Option<RegionRow>, Failure>,
        avatar: Result<Option<AvatarAppearance>, Failure>,
        store_account: Result<bool, Failure>,
        logged_in: Result<GridUserInfoRow, Failure>,
    }

    impl Mock {
        fn new() -> Self {
            Self {
                calls: StdMutex::new(Vec::new()),
                account: Some(AccountRow {
                    principal_id: Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
                    scope_id: Uuid::nil(),
                    user_level: 0,
                    first_name: "Fixture".to_string(),
                    last_name: "Resident".to_string(),
                    service_urls: None,
                }),
                token: Ok(AuthToken {
                    token: "00000000-0000-4000-8000-000000000002".to_string(),
                    real_id: Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
                }),
                grid_user: Ok(None),
                agents: Ok(Some(Vec::new())),
                region: Ok(None),
                account_fails: false,
                inventory_configured: true,
                skeleton: Ok(Some(vec![folder()])),
                login_agent: Ok(true),
                defaults: Ok(Some(vec![region(
                    Uuid::parse_str("00000000-0000-4000-8000-000000000030").unwrap(),
                    "Default Region",
                )])),
                fallbacks: Ok(Some(Vec::new())),
                online: Ok(Some(Vec::new())),
                region_by_name: Ok(None),
                // 635's null answer: the pin's fixture installs no avatar
                // service, so the circuit carries the fresh default.
                avatar: Ok(None),
                // 1148's answer; no case below writes URLs back.
                store_account: Ok(true),
                // 654's answer: the record marked online. The Login
                // timestamp is wall clock and the recordings fold it.
                logged_in: Ok(GridUserInfoRow {
                    online: true,
                    ..GridUserInfoRow::fabricated()
                }),
            }
        }

        fn calls(&self) -> Vec<Call> {
            self.calls.lock().unwrap().clone()
        }

        fn names(&self) -> Vec<&'static str> {
            self.calls()
                .iter()
                .map(|call| match call {
                    Call::UserAccount { .. } => "user_account",
                    Call::Authenticate { .. } => "authenticate",
                    Call::GridUserInfo(_) => "grid_user_info",
                    Call::LoggedOut { .. } => "logged_out",
                    Call::RegionByUuid(_) => "region_by_uuid",
                    Call::PresenceAgents(_) => "presence_agents",
                    Call::PresenceLogout(_) => "presence_logout",
                    Call::InventorySkeleton(_) => "inventory_skeleton",
                    Call::PresenceLoginAgent(_) => "presence_login_agent",
                    Call::RegionByName(_, _) => "region_by_name",
                    Call::DefaultRegions(_) => "default_regions",
                    Call::FallbackRegions(_, _, _) => "fallback_regions",
                    Call::OnlineRegions(_, _, _, _) => "online_regions",
                    Call::AvatarAppearance(_) => "avatar_appearance",
                    Call::StoreUserAccount(_, _) => "store_user_account",
                    Call::GridUserLoggedIn(_) => "grid_user_logged_in",
                })
                .collect()
        }
    }

    impl LoginStores for Mock {
        fn user_account(
            &self,
            scope: Uuid,
            first: &str,
            last: &str,
        ) -> super::super::service::LoginFuture<'_, Result<Option<AccountRow>, Failure>> {
            self.calls.lock().unwrap().push(Call::UserAccount {
                scope,
                first: first.to_string(),
                last: last.to_string(),
            });
            if self.account_fails {
                return Box::pin(std::future::ready(Err(Failure)));
            }
            Box::pin(std::future::ready(Ok(self.account.clone())))
        }

        fn authenticate(
            &self,
            principal: Uuid,
            passwd: &str,
            lifetime: i32,
        ) -> super::super::service::LoginFuture<'_, Result<AuthToken, Failure>> {
            self.calls.lock().unwrap().push(Call::Authenticate {
                principal,
                passwd: passwd.to_string(),
                lifetime,
            });
            Box::pin(std::future::ready(self.token.clone()))
        }

        fn grid_user_info(
            &self,
            principal: &str,
        ) -> super::super::service::LoginFuture<'_, Result<Option<GridUserInfoRow>, Failure>>
        {
            self.calls
                .lock()
                .unwrap()
                .push(Call::GridUserInfo(principal.to_string()));
            Box::pin(std::future::ready(self.grid_user.clone()))
        }

        fn logged_out(
            &self,
            principal: &str,
            scope: Uuid,
            region: Uuid,
            _position: &str,
            _look: &str,
        ) -> super::super::service::LoginFuture<'_, Result<bool, Failure>> {
            self.calls.lock().unwrap().push(Call::LoggedOut {
                principal: principal.to_string(),
                scope,
                region,
            });
            Box::pin(std::future::ready(Ok(true)))
        }

        fn region_by_uuid(
            &self,
            scope: Uuid,
            _region: Uuid,
        ) -> super::super::service::LoginFuture<'_, Result<Option<RegionRow>, Failure>> {
            self.calls.lock().unwrap().push(Call::RegionByUuid(scope));
            Box::pin(std::future::ready(self.region.clone()))
        }

        fn presence_agents(
            &self,
            users: &[String],
        ) -> super::super::service::LoginFuture<
            '_,
            Result<Option<Vec<super::super::god_kill::Session>>, Failure>,
        > {
            self.calls
                .lock()
                .unwrap()
                .push(Call::PresenceAgents(users.to_vec()));
            Box::pin(std::future::ready(self.agents.clone()))
        }

        fn presence_logout(
            &self,
            session: Uuid,
        ) -> super::super::service::LoginFuture<'_, Result<bool, Failure>> {
            self.calls
                .lock()
                .unwrap()
                .push(Call::PresenceLogout(session));
            Box::pin(std::future::ready(Ok(true)))
        }

        fn inventory_configured(&self) -> bool {
            self.inventory_configured
        }

        fn inventory_skeleton(
            &self,
            principal: Uuid,
        ) -> super::super::service::LoginFuture<'_, Result<Option<Vec<FolderBase>>, Failure>>
        {
            self.calls
                .lock()
                .unwrap()
                .push(Call::InventorySkeleton(principal));
            Box::pin(std::future::ready(self.skeleton.clone()))
        }

        fn presence_login_agent(
            &self,
            principal: &str,
            _session: Uuid,
            _secure_session: Uuid,
        ) -> super::super::service::LoginFuture<'_, Result<bool, Failure>> {
            self.calls
                .lock()
                .unwrap()
                .push(Call::PresenceLoginAgent(principal.to_string()));
            Box::pin(std::future::ready(self.login_agent))
        }

        fn region_by_name(
            &self,
            scope: Uuid,
            name: &str,
        ) -> super::super::service::LoginFuture<'_, Result<Option<RegionRow>, Failure>> {
            self.calls
                .lock()
                .unwrap()
                .push(Call::RegionByName(scope, name.to_string()));
            Box::pin(std::future::ready(self.region_by_name.clone()))
        }

        fn default_regions(
            &self,
            scope: Uuid,
        ) -> super::super::service::LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>>
        {
            self.calls.lock().unwrap().push(Call::DefaultRegions(scope));
            Box::pin(std::future::ready(self.defaults.clone()))
        }

        fn fallback_regions(
            &self,
            scope: Uuid,
            x: i32,
            y: i32,
        ) -> super::super::service::LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>>
        {
            self.calls
                .lock()
                .unwrap()
                .push(Call::FallbackRegions(scope, x, y));
            Box::pin(std::future::ready(self.fallbacks.clone()))
        }

        fn online_regions(
            &self,
            scope: Uuid,
            x: i32,
            y: i32,
            max_count: i32,
        ) -> super::super::service::LoginFuture<'_, Result<Option<Vec<RegionRow>>, Failure>>
        {
            self.calls
                .lock()
                .unwrap()
                .push(Call::OnlineRegions(scope, x, y, max_count));
            Box::pin(std::future::ready(self.online.clone()))
        }

        fn avatar_appearance(
            &self,
            principal: Uuid,
        ) -> super::super::service::LoginFuture<'_, Result<Option<AvatarAppearance>, Failure>>
        {
            self.calls
                .lock()
                .unwrap()
                .push(Call::AvatarAppearance(principal));
            Box::pin(std::future::ready(self.avatar.clone()))
        }

        fn store_user_account(
            &self,
            account: &AccountRow,
            service_urls: &[(String, String)],
        ) -> super::super::service::LoginFuture<'_, Result<bool, Failure>> {
            self.calls.lock().unwrap().push(Call::StoreUserAccount(
                account.principal_id,
                service_urls.to_vec(),
            ));
            Box::pin(std::future::ready(self.store_account))
        }

        fn grid_user_logged_in(
            &self,
            principal: &str,
        ) -> super::super::service::LoginFuture<'_, Result<GridUserInfoRow, Failure>> {
            self.calls
                .lock()
                .unwrap()
                .push(Call::GridUserLoggedIn(principal.to_string()));
            Box::pin(std::future::ready(self.logged_in.clone()))
        }
    }

    /// One launch send the recording answered, in the order the launch made
    /// it: the method, the URL, whether the body went compressed, and the
    /// body itself — the packed JSON the tests read `teleport_flags`, the
    /// service URLs and the circuit's fields off. The body is the wire's
    /// pre-compression text: the pin's gzip happens in `WebUtil` (618–628)
    /// and the recording compares the uncompressed bytes, the way the flow
    /// oracle's wire cases gunzip both sides.
    #[derive(Clone, Debug, PartialEq, Eq)]
    struct LaunchSend {
        method: launch::LaunchMethod,
        url: String,
        gzip: bool,
        body: Vec<u8>,
    }

    /// A launch transport that records the sends and answers programmed
    /// bodies, the way the flow oracle's `SimStub` answers the pin's stub.
    /// The defaults answer the access question and the create successfully —
    /// a canonical member map the client reads `success` and `reason` from —
    /// so an admission that reaches the launch lands; a case programs the
    /// failure it wants. The bodies are the wire's own shapes, so the client
    /// parses what the test programmed rather than a shortcut beside it.
    #[derive(Default)]
    struct RecordingLaunch(StdMutex<LaunchLog>);

    struct LaunchLog {
        sends: Vec<LaunchSend>,
        query_access: Vec<u8>,
        create_agent: Vec<u8>,
        create_retry: Vec<u8>,
        query_fails: bool,
        create_fails: bool,
        create_retry_fails: bool,
        /// The body the first compressed post answers, once: the relaunch
        /// loop's failure shape — the destination fails, the fallback lands —
        /// needs the two compressed posts to answer differently.
        first_create: Option<Vec<u8>>,
        create_posts: usize,
    }

    impl Default for LaunchLog {
        fn default() -> Self {
            Self {
                sends: Vec::new(),
                // 360–361's read: the member map's success and reason.
                query_access: b"{\"success\":true,\"reason\":\"\"}".to_vec(),
                create_agent: b"{\"success\":true,\"reason\":\"\"}".to_vec(),
                create_retry: b"{\"success\":true,\"reason\":\"\"}".to_vec(),
                query_fails: false,
                create_fails: false,
                create_retry_fails: false,
                first_create: None,
                create_posts: 0,
            }
        }
    }

    impl RecordingLaunch {
        /// The sends, in order.
        fn sends(&self) -> Vec<LaunchSend> {
            self.0.lock().unwrap().sends.clone()
        }

        /// The sends of one method, in order.
        fn sends_of(&self, method: launch::LaunchMethod) -> Vec<LaunchSend> {
            self.sends()
                .into_iter()
                .filter(|send| send.method == method)
                .collect()
        }

        /// Program the access question's answer: a body, or a transport
        /// failure the pin's error map takes.
        fn answer_query(&self, body: &[u8]) {
            self.0.lock().unwrap().query_access = body.to_vec();
        }

        fn fail_query(&self) {
            self.0.lock().unwrap().query_fails = true;
        }

        /// Program the compressed create post's answer.
        fn answer_create(&self, body: &[u8]) {
            self.0.lock().unwrap().create_agent = body.to_vec();
        }

        /// Program the FIRST compressed post's answer alone; the later ones
        /// take the default.
        fn answer_first_create(&self, body: &[u8]) {
            self.0.lock().unwrap().first_create = Some(body.to_vec());
        }

        fn fail_create(&self) {
            self.0.lock().unwrap().create_fails = true;
        }

        /// Program the uncompressed retry's answer.
        fn answer_create_retry(&self, body: &[u8]) {
            self.0.lock().unwrap().create_retry = body.to_vec();
        }

        fn fail_create_retry(&self) {
            self.0.lock().unwrap().create_retry_fails = true;
        }
    }

    impl launch::LaunchSender for RecordingLaunch {
        fn send<'a>(
            &'a self,
            method: launch::LaunchMethod,
            url: &'a str,
            body: &'a [u8],
            gzip: bool,
            _keepalive: bool,
        ) -> super::super::service::LoginFuture<'a, Result<launch::LaunchReply, launch::LaunchError>>
        {
            let mut log = self.0.lock().unwrap();
            log.sends.push(LaunchSend {
                method,
                url: url.to_string(),
                gzip,
                body: body.to_vec(),
            });
            let (fails, reply) = match (method, gzip) {
                (launch::LaunchMethod::QueryAccess, _) => (log.query_fails, &log.query_access),
                (launch::LaunchMethod::Post, true) => {
                    let first = log.create_posts == 0;
                    log.create_posts += 1;
                    let body = match (&log.first_create, first) {
                        (Some(first), true) => first,
                        _ => &log.create_agent,
                    };
                    (log.create_fails, body)
                }
                (launch::LaunchMethod::Post, false) => (log.create_retry_fails, &log.create_retry),
            };
            let reply = if fails {
                Err(launch::LaunchError::Transport)
            } else {
                // The programmed reply answers through the seam's bound
                // check, the way the production send's streaming read does.
                launch::settle(reply.clone())
            };
            Box::pin(std::future::ready(reply))
        }
    }

    fn launch_recorder() -> Arc<RecordingLaunch> {
        Arc::new(RecordingLaunch::default())
    }

    /// The `teleport_flags` member of one packed `CreateAgent` body (93):
    /// the pin sends the flags as the decimal text.
    fn packed_flags(body: &[u8]) -> u32 {
        let value: serde_json::Value = serde_json::from_slice(body).unwrap();
        value["teleport_flags"].as_str().unwrap().parse().unwrap()
    }

    /// The writer's member text for one of the recording's Real values:
    /// `fixtures/login/osd-numbers.json`'s `json_writer` rows carry the
    /// pin's serializer's own text beside the value's round-trip form, and a
    /// test that asserts a body's spelling reads its expected text from
    /// there rather than from a literal — the same source the launch row's
    /// table tests take, so the two cannot drift apart.
    fn writer_text(value: &str) -> String {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/login/osd-numbers.json");
        let text = std::fs::read_to_string(&path).expect("the recording");
        let recording: serde_json::Value =
            serde_json::from_str(&text).expect("osd-numbers.json is JSON");
        let rows = recording["json_writer"]
            .as_array()
            .expect("the writer rows");
        rows.iter()
            .find(|row| row["value"].as_str() == Some(value))
            .and_then(|row| row["text"].as_str())
            .unwrap_or_else(|| panic!("the recording carries no row for {value}"))
            .to_string()
    }

    /// The count of one limit's refusals, so a test reads the delta its own
    /// run made: the counter is process-wide and tests share the executable.
    fn refuse_count(snapshot: &str, limit: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"refuse\"}} ");
        snapshot
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    fn startup() -> Startup {
        let mut config = Config::default();
        config.set("LoginService", "UserAccountService", "UserAccountService");
        config.set(
            "LoginService",
            "AuthenticationService",
            "PasswordAuthenticationService",
        );
        super::super::startup::reads(&config).unwrap()
    }

    fn login_request() -> LoginRequest {
        LoginRequest {
            first: "Fixture".into(),
            last: "Resident".into(),
            passwd: "secret".into(),
            // The continuation reaches the destination decision, and the
            // empty string throws at the pin's dead null guard (804–808)
            // instead of deciding one; "last" with the fixture's nil last
            // region falls to the default regions (765).
            start_location: "last".into(),
            scope_id: Uuid::nil(),
            client_version: "Unknown".into(),
            channel: "Unknown".into(),
            mac: "Unknown".into(),
            id0: "Unknown".into(),
            client_ip: "192.0.2.10:50000".parse().unwrap(),
            viewer_source: "192.0.2.10".parse().unwrap(),
        }
    }

    /// A store nothing configures.
    fn shared(stores: Mock) -> Arc<Mock> {
        Arc::new(stores)
    }

    /// A store with the fields a case needs set before anything can hold it
    /// in an `Arc`.
    fn mock(configure: impl FnOnce(&mut Mock)) -> Arc<Mock> {
        let mut stores = Mock::new();
        configure(&mut stores);
        Arc::new(stores)
    }

    fn service(stores: Arc<Mock>) -> LLLoginService {
        service_with(stores, sender(), launch_recorder())
    }

    fn service_with(
        stores: Arc<Mock>,
        sender: Arc<RecordingSender>,
        launch: Arc<RecordingLaunch>,
    ) -> LLLoginService {
        LLLoginService::new(startup(), stores, sender, launch)
    }

    /// A transport that records what the admission posts and answers as
    /// delivered, so the god-kill is observable without a socket.
    struct RecordingSender(StdMutex<Vec<(String, String)>>);

    impl god_kill::GodKillSender for RecordingSender {
        fn send<'a>(
            &'a self,
            url: &'a str,
            body: &'a [u8],
        ) -> super::super::service::LoginFuture<'a, god_kill::Outcome> {
            self.0
                .lock()
                .unwrap()
                .push((url.to_string(), String::from_utf8_lossy(body).into_owned()));
            Box::pin(std::future::ready(god_kill::Outcome::Delivered))
        }
    }

    fn sender() -> Arc<RecordingSender> {
        Arc::new(RecordingSender(StdMutex::new(Vec::new())))
    }

    #[tokio::test]
    async fn a_clean_admission_passes_and_calls_in_the_pins_order() {
        let stores = shared(Mock::new());
        let login = service(stores.clone());
        let admission = login.admit(&login_request()).await;
        let Admission::Admitted(admitted) = admission else {
            panic!("expected the admission to pass: {admission:?}");
        };
        assert_eq!(admitted.real_id, admitted.account.principal_id);
        assert!(admitted.scope_id.is_nil());
        // 442, 487, 498: the account, the authentication, the GridUser fetch.
        // 539, 553: the skeleton and the presence login. 763 short-circuits
        // the nil last region, and 765's default regions answer the decision.
        // 635 and 654: the avatar fetch and the login marker, with the
        // launch's two sends between them — the access question and the
        // create — which the recording sender holds, not the store.
        assert_eq!(
            stores.names(),
            vec![
                "user_account",
                "authenticate",
                "grid_user_info",
                "inventory_skeleton",
                "presence_login_agent",
                "default_regions",
                "avatar_appearance",
                "grid_user_logged_in",
            ]
        );
    }

    /// The launch-failure path (645–651), mirroring the flow oracle's
    /// `godlike-flag` case: the stub-shaped create answer — the member map
    /// with success false and the empty reason the `SimStub` gives — is the
    /// attempt's, the empty fallback list gives the loop nothing to walk,
    /// and the login answers `LLFailedLoginResponse("key", reason, "false")`
    /// after the logout, with the login marker never running.
    #[tokio::test]
    async fn the_launch_failure_answers_the_pins_failed_login() {
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        launch.answer_create(b"{\"success\":false,\"reason\":\"\"}");
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", ""))
        );
        // 995–998: the failure walks the grid's fallback list — empty here,
        // so no relaunch ran — and 647 logs the agent out.
        assert_eq!(
            stores.names(),
            vec![
                "user_account",
                "authenticate",
                "grid_user_info",
                "inventory_skeleton",
                "presence_login_agent",
                "default_regions",
                "avatar_appearance",
                "fallback_regions",
                "presence_logout",
            ]
        );
        // The question and the compressed create — and the retry never ran:
        // the canonical map's top `success` is true for every 200 answer but
        // the bare `false` text (706–743), and the member map answers the
        // attempt as it stands (133–140).
        assert_eq!(launch.sends_of(launch::LaunchMethod::QueryAccess).len(), 1);
        let posts = launch.sends_of(launch::LaunchMethod::Post);
        assert_eq!(posts.len(), 1);
        assert!(posts[0].gzip);
    }

    /// 133–165: the bare `false` is one answer that earns the uncompressed
    /// retry, and the retry's own answer decides the attempt. A member map
    /// reads like any success (152–158, with the compression warning the pin
    /// logs); a bare `false` answers the lenient `Message` read the empty
    /// text (165 — the canonical map carries no `Message` member, the
    /// indexer's Unknown is not null, and the `error` arm is dead on every
    /// wire answer); a transport failure on the retry answers the same
    /// `Message` read with the error map's runtime transport text —
    /// Ferroan's fixed text [D74] keeps. The three share the first answer,
    /// so each runs its own recorder.
    ///
    /// [D74]: ../../../docs/DECISIONS.md
    #[tokio::test]
    async fn the_bare_false_answer_walks_the_pins_retry() {
        // The retry's member map answers the attempt (152–158): the landing
        // is the primary destination's, at two posts — the compressed one
        // and the uncompressed retry — and the fallback walk never runs.
        let launch = launch_recorder();
        launch.answer_first_create(b"false");
        let stores = shared(Mock::new());
        let login = service_with(stores.clone(), sender(), launch.clone());
        let Admission::Admitted(..) = login.admit(&login_request()).await else {
            panic!("the retry's member map answers the attempt");
        };
        let posts = launch.sends_of(launch::LaunchMethod::Post);
        assert_eq!(
            posts.len(),
            2,
            "the bare false earned one retry and no more (139–144)"
        );
        assert!(posts[0].gzip, "the first create post is compressed (132)");
        assert!(
            !posts[1].gzip,
            "the retry is uncompressed (WebUtil 511–520)"
        );
        assert!(
            !stores.names().contains(&"fallback_regions"),
            "the retry's member success ends the launch (994)"
        );

        // The retry's bare `false` answers the lenient `Message` read the
        // empty text (162–165): the canonical map carries no `Message`
        // member, the indexer's Unknown is not null, and the ternary's true
        // arm gives the empty text — the flow oracle's bare-`false`
        // recording confirms it (fixtures/login/flow/launch.json).
        let launch = launch_recorder();
        launch.answer_first_create(b"false");
        launch.answer_create_retry(b"false");
        let stores = shared(Mock::new());
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", "")),
            "the retry's bare false answers the empty text 165's true arm gives"
        );
        assert_eq!(
            launch.sends_of(launch::LaunchMethod::Post).len(),
            2,
            "the empty reason comes from the retry, which ran once"
        );

        // The retry's transport failure answers the error map's `Message`
        // (162–165): the pin's `ErrorResponseMap` carries no lowercase
        // `success` (869–877), the member read is skipped, and the `Message`
        // read answers the runtime transport text — Ferroan's fixed text for
        // it.
        let launch = launch_recorder();
        launch.answer_first_create(b"false");
        launch.fail_create_retry();
        let stores = shared(Mock::new());
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", launch::TRANSPORT_REASON)),
            "the retry's transport failure is the error map's Message read"
        );
    }

    /// The relaunch loop (995–1012): the bare `false` earns the retry, the
    /// retry's member failure sends the loop to the grid's fallback list,
    /// the relaunch carries `ViaRegionID` (1003) at the same circuit, and
    /// the landing answers `"safe"` (1006) with the fallback region as the
    /// destination (1007, 1054, 644). The home branch's decision (730:
    /// `ViaLogin | ViaHome`, no `ViaRegionID`) keeps the relaunch's flag
    /// join observable.
    #[tokio::test]
    async fn the_fallback_relaunch_carries_via_region_id_and_lands_safe() {
        let home = region(
            Uuid::parse_str("00000000-0000-4000-8000-000000000050").unwrap(),
            "Home Region",
        );
        let landed = region(
            Uuid::parse_str("00000000-0000-4000-8000-000000000040").unwrap(),
            "Fallback Region",
        );
        let stores = mock(|m| {
            m.grid_user = Ok(Some(GridUserInfoRow {
                online: false,
                last_region: Uuid::nil(),
                last_position: "128, 128, 30".into(),
                last_look: "0, 0, 0".into(),
                home_region: home.region_id,
                home_position: "128, 128, 30".into(),
                home_look: "0, 0, 0".into(),
            }));
            m.region = Ok(Some(home.clone()));
            m.fallbacks = Ok(Some(vec![landed.clone()]));
        });
        let launch = launch_recorder();
        // The destination's compressed post answers the bare `false`, the
        // retry's member map answers the failure the loop walks away from,
        // and the fallback's compressed create succeeds on the default body.
        launch.answer_first_create(b"false");
        launch.answer_create_retry(b"{\"success\":false,\"reason\":\"error\"}");
        let login = service_with(stores.clone(), sender(), launch.clone());
        let mut request = login_request();
        request.start_location = "home".into();
        // The run binds once: a second `admit` in the failure arm would
        // spend the recorder's scripted answers again and print a different
        // run's result than the one that failed.
        let outcome = login.admit(&request).await;
        let Admission::Admitted(admitted) = &outcome else {
            panic!("the relaunch lands: {outcome:?}");
        };
        assert_eq!(admitted.decision.where_, "safe");
        assert_eq!(admitted.decision.destination.as_ref(), Some(&landed));
        // 653–654: the marker ran after the landing.
        assert_eq!(stores.names().last(), Some(&"grid_user_logged_in"));
        assert!(admitted.grid_user.as_ref().is_some_and(|row| row.online));
        let sends = launch.sends();
        assert_eq!(sends.len(), 5);
        // The question went to the decision's home region first and the
        // relaunch's to the fallback (312, 122).
        assert!(
            sends[0]
                .url
                .contains("00000000-0000-4000-8000-000000000050")
        );
        assert!(
            sends[3]
                .url
                .contains("00000000-0000-4000-8000-000000000040")
        );
        // The flags: the home branch's 160 on the primary, the relaunch's
        // `ViaRegionID` joined (1003).
        assert_eq!(packed_flags(&sends[1].body), 160);
        assert_eq!(packed_flags(&sends[4].body), 160 | TELEPORT_VIA_REGION_ID);
    }

    /// The question's failure is the attempt's (1159): the member map's
    /// reason answers, and the create never runs.
    #[tokio::test]
    async fn the_query_access_failure_answers_its_reason_without_a_create() {
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        launch.answer_query(b"{\"success\":false,\"reason\":\"no access\"}");
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", "no access"))
        );
        assert_eq!(launch.sends().len(), 1);
        assert_eq!(launch.sends()[0].method, launch::LaunchMethod::QueryAccess);
        assert!(stores.names().contains(&"presence_logout"));
    }

    /// The legacy version's parse is the one read that can throw: a
    /// `FormatException` at 377–378 lands in the catch (437–440), which
    /// only logs, so the method answers false at 442 with the reason the
    /// member read assigned and the versions the context stood at — the
    /// question fails and the create never runs.
    #[tokio::test]
    async fn the_unparseable_version_answer_fails_the_question() {
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        launch.answer_query(b"{\"success\":true,\"version\":\"SIMULATION/x.y\"}");
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", "")),
            "the catch answers false with the member read's reason"
        );
        assert_eq!(launch.sends().len(), 1);
    }

    /// The negotiated-version branch opens on the member's presence: a null
    /// member's `TryGetValue` is true and the indexer's Unknown is not null,
    /// so the branch runs and `AsReal` zeroes both reads — the failure test
    /// fires on the zeroed inbound and the question fails with the reason
    /// the member read assigned.
    #[tokio::test]
    async fn the_null_negotiated_version_opens_the_branch_and_fails() {
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        launch.answer_query(
            b"{\"success\":true,\"reason\":\"no\",\"negotiated_inbound_version\":null}",
        );
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", "no"))
        );
        assert_eq!(launch.sends().len(), 1);
    }

    /// The negotiated context is the one the create packs: the access
    /// answer's negotiated versions and wearable count reach
    /// `CreateAgent`'s body — the write-back at 364–381 and the negotiation
    /// at 427–433 feeding the pack at 126–130 — not the fresh 0.8/0.8/-1
    /// defaults the question carries. Every other answer in this file
    /// programs no version member, so a regression that handed
    /// `create_agent` a fresh context, or that dropped the write-back,
    /// differs here and nowhere else; the two bodies' contexts are compared
    /// against each other and against the recording's own spellings, and
    /// the appearance form the negotiated outbound picks (806–843) rides
    /// with them.
    #[tokio::test]
    async fn the_create_packs_the_negotiated_context() {
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        // 0.3 in, 0.55 out: both pass the failure test at 388–412, and the
        // outbound's 0.5–0.6 band answers the wearable count 16 (427–433,
        // `LEGACY_VERSION_MAX_WEARABLES` + 1) while picking the pre-0.8
        // appearance forms.
        launch.answer_query(b"{\"success\":true,\"reason\":\"\",\"negotiated_inbound_version\":0.3,\"negotiated_outbound_version\":0.55}");
        let login = service_with(stores.clone(), sender(), launch.clone());
        let Admission::Admitted(..) = login.admit(&login_request()).await else {
            panic!("the answer's versions pass the failure test");
        };
        // The question went before the write-back (326) and carries the
        // fresh context: both maxima at the writer's widened spelling and
        // the count at -1 (34–39).
        let query = launch
            .sends_of(launch::LaunchMethod::QueryAccess)
            .into_iter()
            .next()
            .expect("the question");
        let query: serde_json::Value = serde_json::from_slice(&query.body).unwrap();
        let max = writer_text("0.800000011920929");
        assert_eq!(query["context"]["InboundVersion"].to_string(), max);
        assert_eq!(query["context"]["OutboundVersion"].to_string(), max);
        assert_eq!(query["context"]["WearablesCount"].as_i64(), Some(-1));
        // The create went after it (1161) and carries the negotiated
        // context at the writer's own spellings — the recording's
        // `json_writer` rows for `(double)0.3f` and `(double)0.55f`, the
        // widths the answer's numbers narrow to through `osd_real`.
        let create = launch
            .sends_of(launch::LaunchMethod::Post)
            .into_iter()
            .next()
            .expect("the create post");
        let value: serde_json::Value = serde_json::from_slice(&create.body).unwrap();
        assert_eq!(
            value["context"]["InboundVersion"].to_string(),
            writer_text("0.30000001192092896")
        );
        assert_eq!(
            value["context"]["OutboundVersion"].to_string(),
            writer_text("0.550000011920929")
        );
        assert_eq!(value["context"]["WearablesCount"].as_i64(), Some(16));
        // 837–843: below 0.8 the pack synthesizes the texture entry's
        // `textures` form — one face UUID per slot, 29 of them — where 0.8
        // answers `te8` (832–836), and the `wrbls8` tail (811–819) is the
        // 0.8 form alone.
        let appearance = value["packed_appearance"]
            .as_object()
            .expect("the packed appearance");
        assert!(appearance.get("te8").is_none(), "0.55 picks no te8");
        assert!(appearance.get("wrbls8").is_none(), "no 0.8 tail");
        let textures = appearance["textures"].as_array().expect("the textures");
        assert_eq!(textures.len(), 29, "one face UUID per slot");
        let first = textures[0].as_str().expect("the face id");
        assert!(
            textures.iter().all(|id| id.as_str() == Some(first)),
            "every slot carries the synthesized default entry"
        );
    }

    /// The transport failures, as the pin's error map answers them: the
    /// question's send failure leaves `has_Result` false, the failure test
    /// fires on the top read's false and assigns the error map's `Message`
    /// (403) — Ferroan's fixed [`launch::TRANSPORT_REASON`]; and the
    /// create's compressed post falls through to the uncompressed retry like
    /// the bare `false` answer (133–144), so the retry's answer decides: a
    /// member map lands the agent, and a failure of it too answers the
    /// `Message` read at 165.
    #[tokio::test]
    async fn the_transport_failures_answer_their_own_reasons() {
        // The question's failure: the attempt is the error map's Message,
        // and the create never runs (1159).
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        launch.fail_query();
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", launch::TRANSPORT_REASON))
        );
        // The failure stops the attempt: no create ran.
        assert_eq!(launch.sends().len(), 1);

        // The compressed post's failure earns the retry: its member map
        // answers the attempt and the landing runs (133–158).
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        launch.fail_create();
        let login = service_with(stores.clone(), sender(), launch.clone());
        let Admission::Admitted(..) = login.admit(&login_request()).await else {
            panic!("the retry's member map lands the agent");
        };
        let sends = launch.sends();
        assert_eq!(sends.len(), 3);
        assert!(sends[1].gzip, "the first create post is compressed (132)");
        assert!(
            !sends[2].gzip,
            "the transport failure earned the uncompressed retry (143–144)"
        );

        // Both posts failing: the retry's error map answers the `Message`
        // read at 165 — the fixed transport text.
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        launch.fail_create();
        launch.fail_create_retry();
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", launch::TRANSPORT_REASON))
        );
        assert_eq!(launch.sends().len(), 3);
    }

    /// The attempts bound (`docs/LIMITS.md`'s `login.launch-attempts`): the pin
    /// walks the grid's fallback list uncapped; Ferroan stops at eight
    /// `LaunchAgentDirectly` attempts in total, answers the last attempt's
    /// reason the way the pin's exhausted loop does, and reports the stop.
    #[tokio::test]
    async fn the_attempt_bound_stops_the_fallback_walk_and_reports() {
        let ids: Vec<Uuid> = (0..12)
            .map(|index| Uuid::from_bytes([u8::try_from(index).unwrap_or_default() + 60; 16]))
            .collect();
        let many: Vec<RegionRow> = ids
            .iter()
            .map(|id| region(*id, "Fallback Region"))
            .collect();
        let stores = mock(|m| m.fallbacks = Ok(Some(many)));
        let launch = launch_recorder();
        launch.answer_create(b"{\"success\":false,\"reason\":\"no\"}");
        let before = refuse_count(
            &ferroan_diag::metrics(),
            ferroan_diag::LOGIN_LAUNCH_ATTEMPTS,
        );
        let login = service_with(stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::new("key", "no"))
        );
        // The documented bound, pinned as the reply cap's test pins its own:
        // the counts below read the constant, so without this a bound moved
        // in code would keep the test green while drifting from
        // `docs/limits/login.launch-attempts.md`'s row and from this test's
        // own comment.
        assert_eq!(
            launch::LAUNCH_ATTEMPTS,
            8,
            "the bound the row and the comment above name"
        );
        // Eight attempts: one question and one compressed create each. The
        // member map answers, so the bare-`false` retry never runs, and the
        // walk stopped with five of the twelve regions untried: the primary
        // attempt went to the decision's destination, which the list does not
        // hold, and the seven relaunches walked the list's head.
        let questions = launch.sends_of(launch::LaunchMethod::QueryAccess);
        assert_eq!(questions.len(), launch::LAUNCH_ATTEMPTS);
        assert_eq!(
            launch.sends_of(launch::LaunchMethod::Post).len(),
            launch::LAUNCH_ATTEMPTS
        );
        // The arithmetic pinned rather than told: the questions' URLs carry
        // each region the walk asked, and the rows asked are the list's head
        // in order — the seven relaunches — so the five the comment names are
        // the rows no question reached.
        let walked: Vec<Uuid> = ids
            .iter()
            .filter(|id| {
                questions
                    .iter()
                    .any(|send| send.url.contains(&id.to_string()))
            })
            .copied()
            .collect();
        assert_eq!(
            walked,
            ids[..launch::LAUNCH_ATTEMPTS - 1].to_vec(),
            "the relaunches walk the list's head and the bound stops them"
        );
        let after = refuse_count(
            &ferroan_diag::metrics(),
            ferroan_diag::LOGIN_LAUNCH_ATTEMPTS,
        );
        assert_eq!(after, before + 1);
    }

    /// `SetServiceURLs` (1096–1151): the stored URL overridden by the config
    /// key, the write-back (1147–1148) with the merged account URLs, and the
    /// circuit carrying the override in both pack forms (233–255). The
    /// write-back precedes the launch sends in the code's order; this test
    /// verifies the call and the merged URLs it carries, not the order —
    /// no recording case runs the write-back, so nothing pins its place
    /// against the sends (`docs/found/Q36d.md`'s write-back bullet records
    /// the gap).
    #[tokio::test]
    async fn the_service_urls_write_back_and_the_circuit_carries_the_override() {
        let mut config = Config::default();
        config.set("LoginService", "UserAccountService", "UserAccountService");
        config.set(
            "LoginService",
            "AuthenticationService",
            "PasswordAuthenticationService",
        );
        config.set("LoginService", "SRV_GridURI", "http://new.example");
        let startup = super::super::startup::reads(&config).unwrap();
        let stores = mock(|m| {
            m.account = Some(AccountRow {
                principal_id: Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
                scope_id: Uuid::nil(),
                user_level: 0,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: Some(vec![(
                    "GridURI".to_string(),
                    "http://old.example".to_string(),
                )]),
            })
        });
        let launch = launch_recorder();
        let login = LLLoginService::new(startup, stores.clone(), sender(), launch.clone());
        let Admission::Admitted(admitted) = login.admit(&login_request()).await else {
            panic!("the write-back does not refuse the login");
        };
        // 1147–1148: the account written back with the merged URL — the
        // override in place, the gatekeeper not added (the config has none).
        assert!(stores.calls().contains(&Call::StoreUserAccount(
            stores.account.clone().unwrap().principal_id,
            vec![("GridURI".to_string(), "http://new.example/".to_string())],
        )));
        // 1133 + 233–255: the circuit's pack carries the override, the old
        // array form and the map form.
        let create = launch
            .sends_of(launch::LaunchMethod::Post)
            .into_iter()
            .next()
            .expect("the create post");
        let value: serde_json::Value = serde_json::from_slice(&create.body).unwrap();
        assert_eq!(
            value["serviceurls"]["GridURI"].as_str(),
            Some("http://new.example/")
        );
        let urls = value["service_urls"].as_array().expect("the array form");
        assert_eq!(urls.len(), 2);
        assert_eq!(urls[0].as_str(), Some("GridURI"));
        assert_eq!(urls[1].as_str(), Some("http://new.example/"));
        // The circuit the admission carries holds the same pairs.
        assert_eq!(
            admitted.circuit.service_urls,
            vec![("GridURI".to_string(), "http://new.example/".to_string())]
        );
    }

    /// The fetched avatar reaches the circuit (635, 1070–1078): the pack
    /// carries the record's serial and height, and the fetch ran with the
    /// account's principal.
    #[tokio::test]
    async fn the_fetched_avatar_reaches_the_circuit() {
        let avatar = AvatarAppearance {
            serial: 42,
            height: 1.85,
            ..AvatarAppearance::default()
        };
        let stores = mock(|m| m.avatar = Ok(Some(avatar)));
        let launch = launch_recorder();
        let login = service_with(stores.clone(), sender(), launch.clone());
        let Admission::Admitted(admitted) = login.admit(&login_request()).await else {
            panic!("the avatar does not refuse the login");
        };
        assert_eq!(admitted.circuit.appearance.serial, 42);
        assert_eq!(admitted.circuit.appearance.height, 1.85);
        // 635: the fetch ran with the account's principal.
        assert!(stores.calls().contains(&Call::AvatarAppearance(
            stores.account.clone().unwrap().principal_id
        )));
    }

    /// The circuit's request-side fields (991–992, 1083–1090) and the
    /// question's body (314–335): the address without its port, the viewer
    /// text the getter transforms, the two session ids, the agent, the
    /// random caps path and circuit code, and the version keys over the
    /// fresh context.
    #[tokio::test]
    async fn the_circuit_and_question_carry_the_pins_fields() {
        let stores = shared(Mock::new());
        let launch = launch_recorder();
        let login = service_with(stores.clone(), sender(), launch.clone());
        let Admission::Admitted(admitted) = login.admit(&login_request()).await else {
            panic!("the admission passes");
        };
        let create = launch
            .sends_of(launch::LaunchMethod::Post)
            .into_iter()
            .next()
            .expect("the create post");
        let value: serde_json::Value = serde_json::from_slice(&create.body).unwrap();
        // 1086: clientIP.Address.ToString() — no port.
        assert_eq!(value["client_ip"].as_str(), Some("192.0.2.10"));
        // 216: the Viewer getter — the bare version takes the channel prefix.
        assert_eq!(value["viewer"].as_str(), Some("Unknown Unknown"));
        assert_eq!(value["channel"].as_str(), Some("Unknown"));
        // 1083–1084, 1067: the session ids and the agent.
        let session = admitted.session.to_string();
        assert_eq!(value["session_id"].as_str(), Some(session.as_str()));
        let secure_session = admitted.secure_session.to_string();
        assert_eq!(
            value["secure_session_id"].as_str(),
            Some(secure_session.as_str())
        );
        let principal = admitted.account.principal_id.to_string();
        assert_eq!(value["agent_id"].as_str(), Some(principal.as_str()));
        // 1076: the caps path is `CapsUtil.GetRandomCapsObjectPath()`'s
        // text — `UUID.Random().ToString()` (CapsUtil.cs 53–57), a bare
        // canonical UUID, fresh per login — so the test fixes its shape and
        // not its value: the canonical parse is the bare-UUID shape a
        // compound or prefixed path fails, and the recording's fold keeps a
        // value's runs, so a compound would not answer the bare marker there
        // either.
        let caps = value["caps_path"].as_str().expect("the caps path");
        assert!(Uuid::parse_str(caps).is_ok());
        // 1079 + 990: the circuit code is the random draw under 2^31.
        let code: u32 = value["circuit_code"].as_str().unwrap().parse().unwrap();
        assert!(code < 0x8000_0000);
        // The question: the version keys, the fresh context, the empty
        // feature list and the null home URI (1157–1158).
        let query = launch
            .sends_of(launch::LaunchMethod::QueryAccess)
            .into_iter()
            .next()
            .expect("the question");
        let value: serde_json::Value = serde_json::from_slice(&query.body).unwrap();
        // The version members in the pin's widened spelling: C# widens the
        // f32 constants at the `OSD.FromReal` call site, so the writer
        // spells `0.3f` as `0.30000001192092896` and `0.8f` as
        // `0.800000011920929` — the form the recording carries. The
        // `my_version` text is the float's own shortest spelling: 319's
        // `String.Format` formats the float, not the widened double.
        assert_eq!(value["my_version"].as_str(), Some("SIMULATION/0.3"));
        for key in [
            "simulation_service_supported_min",
            "simulation_service_accepted_min",
        ] {
            assert_eq!(
                value[key].to_string(),
                "0.30000001192092896",
                "{key} is not the pin's widened spelling"
            );
        }
        for key in [
            "simulation_service_supported_max",
            "simulation_service_accepted_max",
        ] {
            assert_eq!(
                value[key].to_string(),
                "0.800000011920929",
                "{key} is not the pin's widened spelling"
            );
        }
        assert_eq!(value["viaTeleport"].as_bool(), Some(true));
        assert_eq!(value["position"].as_str(), Some("<128, 128, 0>"));
        assert_eq!(
            value["context"]["InboundVersion"].to_string(),
            "0.800000011920929"
        );
        assert_eq!(
            value["context"]["OutboundVersion"].to_string(),
            "0.800000011920929"
        );
        assert_eq!(value["context"]["WearablesCount"].as_i64(), Some(-1));
        assert!(
            value["features"]
                .as_array()
                .expect("the features")
                .is_empty()
        );
        assert!(value.get("agent_home_uri").is_none());
    }

    /// The continuation's store reads take the pin's exception path (691–
    /// 696) like the admission's do: the avatar fetch (635), the write-back
    /// (1148) and the login marker (654) each throw into the catch, and the
    /// catch's logout runs and `InternalError` answers.
    #[tokio::test]
    async fn the_continuation_store_failures_take_the_exception_path() {
        // 635's fetch.
        let stores = mock(|m| m.avatar = Err(Failure));
        let login = service(stores.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::internal_error())
        );
        assert_eq!(
            stores.names(),
            vec![
                "user_account",
                "authenticate",
                "grid_user_info",
                "inventory_skeleton",
                "presence_login_agent",
                "default_regions",
                "avatar_appearance",
                "presence_logout",
            ]
        );

        // 654's marker: the launch landed, and the marker's refusal is the
        // exception.
        let stores = mock(|m| m.logged_in = Err(Failure));
        let login = service(stores.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::internal_error())
        );
        let names = stores.names();
        assert_eq!(names[names.len() - 2], "grid_user_logged_in");
        assert_eq!(names[names.len() - 1], "presence_logout");

        // 1148's write-back: the config overrides a stored URL, and the
        // store's refusal is the exception before any send runs.
        let mut config = Config::default();
        config.set("LoginService", "UserAccountService", "UserAccountService");
        config.set(
            "LoginService",
            "AuthenticationService",
            "PasswordAuthenticationService",
        );
        config.set("LoginService", "SRV_GridURI", "http://new.example");
        let startup = super::super::startup::reads(&config).unwrap();
        let stores = mock(|m| {
            m.store_account = Err(Failure);
            m.account = Some(AccountRow {
                principal_id: Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap(),
                scope_id: Uuid::nil(),
                user_level: 0,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: Some(vec![(
                    "GridURI".to_string(),
                    "http://old.example".to_string(),
                )]),
            })
        });
        let launch = launch_recorder();
        let login = LLLoginService::new(startup, stores.clone(), sender(), launch.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::internal_error())
        );
        // The write-back ran and was refused; the launch never ran.
        assert!(stores.calls().contains(&Call::StoreUserAccount(
            stores.account.clone().unwrap().principal_id,
            vec![("GridURI".to_string(), "http://new.example/".to_string())],
        )));
        assert!(launch.sends().is_empty());
    }

    /// A subscriber that keeps every line at INFO and above, so the admission's
    /// own log output can be required of a run.
    struct LineStore(Arc<StdMutex<Vec<String>>>);

    impl tracing::Subscriber for LineStore {
        fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
            matches!(
                *metadata.level(),
                tracing::Level::ERROR | tracing::Level::WARN | tracing::Level::INFO
            )
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut message = String::new();
            event.record(&mut LineMessage(&mut message));
            if let Ok(mut guard) = self.0.lock() {
                guard.push(message);
            }
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    struct LineMessage<'a>(&'a mut String);

    impl tracing::field::Visit for LineMessage<'_> {
        fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
            if field.name() == "message" {
                self.0.push_str(value);
            }
        }

        fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0.push_str(&format!("{value:?}"));
            }
        }
    }

    #[tokio::test]
    async fn the_admission_logs_the_pins_request_line() {
        let stores = shared(Mock::new());
        let login = service(stores.clone());
        let lines = Arc::new(StdMutex::new(Vec::new()));
        let capture = tracing::subscriber::set_default(LineStore(Arc::clone(&lines)));
        let admission = login.admit(&login_request()).await;
        drop(capture);
        assert!(
            matches!(admission, Admission::Admitted(_)),
            "the fixture's admission passes: {admission:?}"
        );
        // Cloned out so the guard does not outlive this line, as the
        // inventory service's capture test does.
        let logged: Vec<String> = lines.lock().unwrap().clone();
        let requests: Vec<&String> = logged
            .iter()
            .filter(|message| message.starts_with("[LLOGIN SERVICE]: Login request for"))
            .collect();
        assert_eq!(
            requests.len(),
            1,
            "exactly one request line per admission, the pin's 371–372: {logged:?}"
        );
        // The pin's own text at 371–372 over this request's values. `{2}` is
        // the start location, `{5}` is the address without the port, and the
        // pin's literal ends with a space after `{7}`.
        assert_eq!(
            requests[0].as_str(),
            "[LLOGIN SERVICE]: Login request for Fixture Resident at last using viewer Unknown, channel Unknown, IP 192.0.2.10, Mac Unknown, Id0 Unknown "
        );
    }

    #[tokio::test]
    async fn the_clear_password_becomes_the_markers_md5_and_the_prefix_comes_off() {
        let stores = shared(Mock::new());
        let login = service(stores.clone());
        let _ = login.admit(&login_request()).await;
        let Call::Authenticate {
            passwd, lifetime, ..
        } = &stores.calls()[1]
        else {
            panic!("the second call is the authentication");
        };
        // 484–486: "$1$" + Md5Hash(passwd), then Remove(0, 3).
        assert_eq!(passwd, &crate::auth::hash::md5_text("secret"));
        assert_eq!(*lifetime, TOKEN_LIFETIME);
        // A password that already carries the marker keeps the text and loses
        // exactly three characters, not the repeated prefix.
        let marked = LoginRequest {
            passwd: "$1$$1$abc".into(),
            ..login_request()
        };
        let _ = login.admit(&marked).await;
        // The first admission ends at the login marker (654), after the
        // default regions (765) and the avatar fetch (635), so the second
        // one's authentication is the tenth recorded call.
        let Call::Authenticate { passwd, .. } = &stores.calls()[9] else {
            panic!("the tenth call is the second authentication");
        };
        assert_eq!(passwd, "$1$abc");
    }

    #[tokio::test]
    async fn a_wrong_password_answers_user_problem_and_nothing_else_runs() {
        let stores = mock(|m| {
            m.token = Ok(AuthToken {
                token: String::new(),
                real_id: Uuid::nil(),
            })
        });
        let login = service(stores.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::user_problem())
        );
        assert_eq!(stores.names(), vec!["user_account", "authenticate"]);
    }

    #[tokio::test]
    async fn a_token_that_is_not_a_uuid_is_the_same_refusal() {
        let stores = mock(|m| {
            m.token = Ok(AuthToken {
                token: "not-a-uuid".into(),
                real_id: Uuid::nil(),
            })
        });
        let login = service(stores);
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::user_problem())
        );
    }

    #[tokio::test]
    async fn an_unknown_account_answers_user_problem_before_the_level() {
        let stores = mock(|m| m.account = None);
        let login = service(stores.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::user_problem())
        );
        // 442–448: no authentication and no GridUser fetch follow.
        assert_eq!(stores.names(), vec!["user_account"]);
    }

    #[tokio::test]
    async fn a_low_level_answers_login_blocked() {
        let stores = mock(|m| {
            m.account = Some(AccountRow {
                principal_id: Uuid::new_v4(),
                scope_id: Uuid::nil(),
                user_level: 0,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: None,
            })
        });
        let mut config = Config::default();
        config.set("LoginService", "UserAccountService", "UserAccountService");
        config.set(
            "LoginService",
            "AuthenticationService",
            "PasswordAuthenticationService",
        );
        config.set("LoginService", "MinLoginLevel", "100");
        let mut startup = super::super::startup::reads(&config).unwrap();
        startup.min_login_level = 100;
        let login = LLLoginService::new(startup, stores.clone(), sender(), launch_recorder());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::login_blocked_problem())
        );
        assert_eq!(stores.names(), vec!["user_account"]);
    }

    #[tokio::test]
    async fn the_services_god_agent_is_refused_as_a_user() {
        let stores = mock(|m| {
            m.account = Some(AccountRow {
                principal_id: services_god_agent_id(),
                scope_id: Uuid::nil(),
                user_level: 200,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: None,
            })
        });
        let login = service(stores.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::user_problem())
        );
        // 458–462: before the authentication, with no log line of its own.
        assert_eq!(stores.names(), vec!["user_account"]);
    }

    #[tokio::test]
    async fn a_scope_the_account_is_not_in_is_refused() {
        let account_scope = Uuid::parse_str("00000000-0000-4000-8000-000000000077").unwrap();
        let stores = mock(|m| {
            m.account = Some(AccountRow {
                principal_id: Uuid::new_v4(),
                scope_id: account_scope,
                user_level: 0,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: None,
            })
        });
        let mut request = login_request();
        request.scope_id = Uuid::parse_str("00000000-0000-4000-8000-000000000099").unwrap();
        let login = service(stores.clone());
        let admission = login.admit(&request).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::user_problem())
        );
        // 464–479: the scope rule runs before the authentication.
        assert_eq!(stores.names(), vec!["user_account"]);
    }

    #[tokio::test]
    async fn a_zero_scope_takes_the_accounts_and_a_matching_one_passes() {
        let scope = Uuid::parse_str("00000000-0000-4000-8000-000000000077").unwrap();
        let stores = mock(|m| {
            m.account = Some(AccountRow {
                principal_id: Uuid::new_v4(),
                scope_id: scope,
                user_level: 0,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: None,
            })
        });
        let mut request = login_request();
        request.scope_id = Uuid::nil();
        let login = service(stores.clone());
        let Admission::Admitted(admitted) = login.admit(&request).await else {
            panic!("a zero scope takes the account's");
        };
        assert_eq!(admitted.scope_id, scope);

        let stores = mock(|m| {
            m.account = Some(AccountRow {
                principal_id: Uuid::new_v4(),
                scope_id: Uuid::nil(),
                user_level: 0,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: None,
            })
        });
        request.scope_id = scope;
        let login = service(stores);
        let Admission::Admitted(admitted) = login.admit(&request).await else {
            panic!("an account with no scope is in every scope");
        };
        assert_eq!(admitted.scope_id, scope);
    }

    #[tokio::test]
    async fn the_client_name_rule_joins_the_channel_and_version_only_without_a_space() {
        let mut config = Config::default();
        config.set("LoginService", "UserAccountService", "UserAccountService");
        config.set(
            "LoginService",
            "AuthenticationService",
            "PasswordAuthenticationService",
        );
        config.set("LoginService", "AllowedClients", "firestorm");
        let mut startup = super::super::startup::reads(&config).unwrap();
        startup.allowed_clients = super::super::startup::reads(&config)
            .unwrap()
            .allowed_clients;
        let stores = shared(Mock::new());
        let login = LLLoginService::new(startup, stores.clone(), sender(), launch_recorder());
        // 381–385: a version with a space in it is the name on its own.
        let mut request = login_request();
        request.client_version = "firestorm 7.2.0".into();
        request.channel = "Unknown".into();
        let Admission::Admitted(_) = login.admit(&request).await else {
            panic!("a spaced version is matched on its own");
        };
        // Without the space the channel and the version are joined with one.
        let mut request = login_request();
        request.client_version = "7.2.0".into();
        request.channel = "firestorm".into();
        let Admission::Admitted(_) = login.admit(&request).await else {
            panic!("the joined name matches too");
        };
        // A channel that is not the client is refused, and the joined spelling
        // is what the log names.
        let stores = shared(Mock::new());
        let login = LLLoginService::new(
            super::super::startup::reads(&config).unwrap(),
            stores.clone(),
            sender(),
            launch_recorder(),
        );
        let mut request = login_request();
        request.client_version = "7.2.0".into();
        request.channel = "phoenix".into();
        let admission = login.admit(&request).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::login_blocked_problem())
        );
        assert!(stores.calls().is_empty());
    }

    #[tokio::test]
    async fn a_denied_mac_or_id0_is_refused_by_contains_over_the_whole_text() {
        let mut config = Config::default();
        config.set("LoginService", "UserAccountService", "UserAccountService");
        config.set(
            "LoginService",
            "AuthenticationService",
            "PasswordAuthenticationService",
        );
        config.set("LoginService", "DeniedMacs", "aa:bb:cc");
        config.set("LoginService", "DeniedID0s", "zz");
        let mut startup = super::super::startup::reads(&config).unwrap();
        // A substring of the whole list text is a match: the pin's `Contains`
        // runs over the text, not over a split list, so `a:bb` and `:cc` both
        // match and so does an empty id0 against a list holding one.
        startup.denied_macs = "aa:bb:cc".into();
        startup.denied_id0s = "zz".into();
        let stores = shared(Mock::new());
        let login = LLLoginService::new(startup, stores.clone(), sender(), launch_recorder());
        let mut request = login_request();
        request.mac = "a:bb".into();
        let admission = login.admit(&request).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::login_blocked_problem())
        );
        assert!(stores.calls().is_empty(), "the mac rule runs first");

        let mut request = login_request();
        request.mac = "Unknown".into();
        // Contains runs over the whole list text, so the id0 is the
        // substring and not the list: "zz" contains "z".
        request.id0 = "z".into();
        let login = LLLoginService::new(
            {
                let mut startup = super::super::startup::reads(&config).unwrap();
                startup.denied_id0s = "zz".into();
                startup
            },
            stores.clone(),
            sender(),
            launch_recorder(),
        );
        let admission = login.admit(&request).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::login_blocked_problem())
        );
        assert!(
            stores.calls().is_empty(),
            "the id0 rule runs before the account"
        );
        let _ = ACCESS_CONTROL_BYTE_CAP;
    }

    #[tokio::test]
    async fn a_stale_online_flag_clears_the_record_and_proceeds() {
        let stores = mock(|m| {
            m.grid_user = Ok(Some(GridUserInfoRow {
                online: true,
                last_region: Uuid::parse_str("00000000-0000-4000-8000-000000000020").unwrap(),
                last_position: "128, 128, 30".into(),
                last_look: "0, 0, 0".into(),
                home_region: Uuid::nil(),
                home_position: "128, 128, 30".into(),
                home_look: "0, 0, 0".into(),
            }));
            m.agents = Ok(Some(Vec::new()))
        });
        let login = service(stores.clone());
        let Admission::Admitted(admitted) = login.admit(&login_request()).await else {
            panic!("a stale flag clears the record and the login goes on");
        };
        assert!(admitted.grid_user.is_some());
        // 502–509: the presence read, then the clear. No god-kill and no
        // refusal. 539, 553: the skeleton and the presence login. 763 is the
        // record's last region (which the fixture's grid service does not
        // know), and the default regions (765) answer the decision. 635 and
        // 654: the avatar fetch and the login marker, which the launch sits
        // between.
        assert_eq!(
            stores.names(),
            vec![
                "user_account",
                "authenticate",
                "grid_user_info",
                "presence_agents",
                "logged_out",
                "inventory_skeleton",
                "presence_login_agent",
                "region_by_uuid",
                "default_regions",
                "avatar_appearance",
                "grid_user_logged_in",
            ]
        );
        assert_eq!(
            stores.calls()[4],
            Call::LoggedOut {
                principal: stores.account.clone().unwrap().principal_id.to_string(),
                scope: Uuid::nil(),
                region: Uuid::parse_str("00000000-0000-4000-8000-000000000020").unwrap(),
            }
        );
    }

    #[tokio::test]
    async fn a_live_session_god_kills_then_refuses_and_logs_out_twice() {
        let region = Uuid::parse_str("00000000-0000-4000-8000-000000000020").unwrap();
        let stores = mock(|m| {
            m.grid_user = Ok(Some(GridUserInfoRow {
                online: true,
                last_region: region,
                last_position: "128, 128, 30".into(),
                last_look: "0, 0, 0".into(),
                home_region: Uuid::nil(),
                home_position: "128, 128, 30".into(),
                home_look: "0, 0, 0".into(),
            }));
            // A live session: presence answers one session, so the flag is
            // not stale and the god-kill branch runs.
            m.agents = Ok(Some(vec![super::super::god_kill::Session {
                user_id: "x".into(),
            }]));
            // The grid service does not know the region, so the sender
            // answers false without sending and without its own logout
            // (1247–1249).
            m.region = Ok(None);
        });
        let login = service(stores.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::already_logged_in_problem())
        );
        assert_eq!(
            stores.names(),
            vec![
                "user_account",
                "authenticate",
                "grid_user_info",
                "presence_agents",
                "region_by_uuid",
                // 519: the logout outside the sender, with the request scope.
                "logged_out"
            ]
        );
    }

    #[tokio::test]
    async fn the_god_kill_is_posted_to_the_regions_server_uri_verbatim() {
        let region = Uuid::parse_str("00000000-0000-4000-8000-000000000020").unwrap();
        let stores = mock(|m| {
            m.grid_user = Ok(Some(GridUserInfoRow {
                online: true,
                last_region: region,
                last_position: "128, 128, 30".into(),
                last_look: "0, 0, 0".into(),
                home_region: Uuid::nil(),
                home_position: "128, 128, 30".into(),
                home_look: "0, 0, 0".into(),
            }));
            // A live session, so the flag is not stale and the god-kill
            // branch runs (511–520).
            m.agents = Ok(Some(vec![super::super::god_kill::Session {
                user_id: "x".into(),
            }]));
            // Unlike the test above, the grid service knows the region and
            // the row carries a `ServerURI`, so a POST is attempted.
            m.region = Ok(Some(RegionRow {
                server_uri: "http://127.0.0.1:9000/".into(),
                region_id: region,
                region_name: "Last Region".to_string(),
                region_size_x: 256,
                region_size_y: 256,
                region_loc_x: 0,
                region_loc_y: 0,
            }));
        });
        let sender = sender();
        let login = service_with(stores.clone(), sender.clone(), launch_recorder());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::already_logged_in_problem())
        );

        // 1249: the POST goes to the row's `ServerURI` exactly as written,
        // trailing slash and all. The connector trims nothing.
        let posts = sender.0.lock().unwrap().clone();
        assert_eq!(posts.len(), 1, "one god-kill, one POST");
        assert_eq!(posts[0].0, "http://127.0.0.1:9000/");

        // The body is read back as XML rather than compared as text, so the
        // member order and the escaping are both checked on the wire.
        let call = ferroan_llsd::xml::parse(posts[0].1.as_bytes()).unwrap();
        assert_eq!(call.name, "methodCall");
        assert_eq!(
            call.child("methodName").unwrap().text(),
            "grid_instant_message"
        );
        let members = call
            .child("params")
            .unwrap()
            .child("param")
            .unwrap()
            .child("value")
            .unwrap()
            .child("struct")
            .unwrap();
        let mut recorded = Vec::new();
        let mut tags: Vec<(String, String)> = Vec::new();
        let mut timestamp = String::new();
        for member in members.elements() {
            let name = member.child("name").unwrap().text();
            // The tag is read and not assumed: the pin's serializer picks it
            // from the CLR type of the value the Hashtable holds, so sixteen
            // members are `<string>` and the connector's own `region_handle`
            // is an `<i4>`. `fixtures/login/flow/god-kill-request.xml` is the
            // captured body the tags come from.
            let leaf = member
                .child("value")
                .unwrap()
                .elements()
                .next()
                .unwrap_or_else(|| panic!("member {name} carries no value element"));
            if name == "timestamp" {
                timestamp = leaf.text();
            }
            tags.push((name.clone(), leaf.name.clone()));
            recorded.push((name, leaf.text()));
        }

        // The member list is written out by hand from the pin and not read
        // back from the builder, so dropping, adding or reordering a member
        // in `god_kill_fields` is red here and not only in the unit test
        // beside it. Sixteen members are `ConvertGridInstantMessageToXMLRPC`
        // (`InstantMessageServiceConnector.cs` 88-107, every one of them a
        // `.ToString()` text) and `region_handle` is the seventeenth, the int
        // `SendInstantMessage` adds at 51. The order is ordinal, which is
        // what `XmlRpcResponseSerializer`-side readers and the fold in
        // `god_kill_fields` both produce.
        let nil = "00000000-0000-0000-0000-000000000000".to_string();
        let account = stores.account.clone().unwrap();
        let want: Vec<(String, String)> = vec![
            // base64 of the single zero byte the pin sends (1268).
            ("binary_bucket".into(), "AA==".into()),
            // `dialog = 250, // God kick` (1262), base64 of one byte.
            ("dialog".into(), "+g==".into()),
            // `Constants.servicesAgentIDString` (Constants.cs 88), 1257.
            (
                "from_agent_id".into(),
                "6571e388-6218-4574-87db-f9379718315e".into(),
            ),
            ("from_agent_name".into(), "GRID".into()),
            ("from_agent_session".into(), nil.clone()),
            // `fromGroup = false` (1263), which the converter spells "FALSE".
            ("from_group".into(), "FALSE".into()),
            // `imSessionID = UUID.Zero.Guid` (1256).
            ("im_session_id".into(), nil.clone()),
            ("message".into(), "New login detected".into()),
            // `offline = (byte)0` (1264).
            ("offline".into(), "AA==".into()),
            // `ParentEstateID = 0` (1265).
            ("parent_estate_id".into(), "0".into()),
            // `Position = Vector3.Zero` (1266), three `.ToString()` floats.
            ("position_x".into(), "0".into()),
            ("position_y".into(), "0".into()),
            ("position_z".into(), "0".into()),
            ("region_handle".into(), "0".into()),
            // `RegionID = scopeID.Guid` (1267), and the login's scope is nil.
            ("region_id".into(), nil),
            // 1259 is the one member the clock writes, substituted below and
            // checked for range rather than for an exact second.
            ("timestamp".into(), timestamp.clone()),
            ("to_agent_id".into(), account.principal_id.to_string()),
        ];
        assert_eq!(recorded.len(), want.len(), "the member count is the pin's");
        assert_eq!(recorded, want);
        // The captured body's one integer member, and every other one a text.
        for (name, tag) in &tags {
            let expected = if name == "region_handle" {
                "i4"
            } else {
                "string"
            };
            assert_eq!(tag, expected, "the tag of {name}");
        }
        let seconds: u32 = timestamp.parse().unwrap();
        assert!(
            seconds > 1_700_000_000,
            "the timestamp is an epoch second: {seconds}"
        );

        // 519 and 1272–1273: the sender's own logout with the zero scope and
        // the agent's own id as the principal, then the caller's with the
        // request scope. Both run, in that order.
        assert_eq!(
            stores.names(),
            vec![
                "user_account",
                "authenticate",
                "grid_user_info",
                "presence_agents",
                "region_by_uuid",
                "logged_out",
                "logged_out"
            ]
        );
        assert_eq!(
            stores.calls()[5],
            Call::LoggedOut {
                principal: account.principal_id.to_string(),
                scope: Uuid::nil(),
                region,
            }
        );
        assert_eq!(
            stores.calls()[6],
            Call::LoggedOut {
                principal: account.principal_id.to_string(),
                scope: Uuid::nil(),
                region,
            }
        );
    }

    #[tokio::test]
    async fn a_store_that_refuses_takes_the_exception_path() {
        let stores = mock(|m| m.account_fails = true);
        let login = service(stores.clone());
        let admission = login.admit(&login_request()).await;
        assert_eq!(
            admission.refusal(),
            Some(FailedLoginResponse::internal_error())
        );
        // 691–696: the presence logout runs and the internal error answers.
        assert_eq!(stores.names(), vec!["user_account", "presence_logout"]);
    }

    #[tokio::test]
    async fn set_level_is_gated_and_mixes_the_pins_two_spellings() {
        let stores = shared(Mock::new());
        let mut startup = startup();
        assert!(!startup.allow_remote_set_login_level);
        let login =
            LLLoginService::new(startup.clone(), stores.clone(), sender(), launch_recorder());
        let reply = login.set_level("F", "L", "p", 5).await;
        assert_eq!(
            reply,
            XmlValue::struct_of(vec![(
                "success".to_string(),
                XmlValue::Text("false".to_string())
            )])
        );
        assert!(stores.calls().is_empty());

        startup.allow_remote_set_login_level = true;
        let stores = mock(|m| {
            m.account = Some(AccountRow {
                principal_id: Uuid::new_v4(),
                scope_id: Uuid::nil(),
                user_level: 200,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: None,
            })
        });
        let login = LLLoginService::new(startup, stores.clone(), sender(), launch_recorder());
        let reply = login.set_level("F", "L", "p", 5).await;
        // 350: the bool `true`, against 307's string `"false"`.
        assert_eq!(
            reply,
            XmlValue::struct_of(vec![("success".to_string(), XmlValue::Bool(true))])
        );
    }

    #[tokio::test]
    async fn the_console_commands_write_the_pins_own_lines() {
        let stores = shared(Mock::new());
        let login = LLLoginService::new(startup(), stores, sender(), launch_recorder());
        assert_eq!(
            login.command(&["login", "level", "50"]),
            CommandOutcome {
                lines: vec!["Set minimum login level to 50".to_string()],
                error: None
            }
        );
        assert_eq!(
            login.command(&["login", "level", "not-a-number"]),
            CommandOutcome {
                lines: vec!["ERROR: not-a-number is not a valid login level".to_string()],
                error: None
            }
        );
        assert_eq!(
            login.command(&["login", "level"]),
            CommandOutcome {
                lines: vec![],
                error: None
            }
        );
        assert_eq!(
            login.command(&["login", "reset"]),
            CommandOutcome {
                lines: vec!["Reset min login level to 0".to_string()],
                error: None
            }
        );
        // 1218–1223: the console shows the text as typed, and the replacement
        // runs after the print.
        assert_eq!(
            login.command(&["login", "text", r"a\nb"]),
            CommandOutcome {
                lines: vec!["Login welcome message set to 'a\\nb'".to_string()],
                error: None
            }
        );
        assert_eq!(login.welcome_message(), "a\nb");
        assert_eq!(
            login.command(&["login", "bogus"]),
            CommandOutcome {
                lines: vec![],
                error: Some("unknown login command".to_string())
            }
        );
    }

    /// Panic under the guard, which is the only way to reach a poisoned
    /// `Mutex` on stable Rust. The panic message reaching the test log is the
    /// helper working and not the test failing; libtest captures it with the
    /// test's own output.
    fn poison<T>(mutex: &std::sync::Mutex<T>) {
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = mutex.lock().unwrap();
            panic!("poisoned on purpose");
        }));
        assert!(
            outcome.is_err(),
            "the guard did not panic, so the mutex was not poisoned"
        );
        assert!(mutex.is_poisoned());
    }

    /// A poisoned lock must not drop the write and still report it. The old
    /// `if let Ok(…lock())` shape skipped the assignment and answered
    /// `success` or printed the console line anyway, so the operator was told
    /// a change landed that never did; the three reads in this file recover a
    /// poison with `into_inner` and so do the five writes. Each field is
    /// poisoned first, which is what makes the assertions below kill the
    /// mutation rather than merely pass: with the old shape back, the level
    /// stays where the constructor left it while the line still says 50, and
    /// `login text` is the arm that locks the same mutex twice, so a guard left
    /// bound across both writes hangs the arm against itself and this test
    /// times out instead of answering.
    #[tokio::test]
    async fn a_poisoned_lock_still_writes_and_still_reports_the_write() {
        let stores = mock(|m| {
            m.account = Some(AccountRow {
                principal_id: Uuid::new_v4(),
                scope_id: Uuid::nil(),
                user_level: 200,
                first_name: "Fixture".to_string(),
                last_name: "Resident".to_string(),
                service_urls: None,
            })
        });
        let mut config = startup();
        config.allow_remote_set_login_level = true;
        let login = LLLoginService::new(config, stores, sender(), launch_recorder());

        poison(&login.min_login_level);
        poison(&login.welcome_message);
        assert!(login.min_login_level.is_poisoned());
        assert!(login.welcome_message.is_poisoned());

        // 1204–1208: the console's level write, and the read that proves it
        // landed rather than the line that claims it did.
        let before = login.min_login_level();
        assert_eq!(
            login.command(&["login", "level", "50"]),
            CommandOutcome {
                lines: vec!["Set minimum login level to 50".to_string()],
                error: None
            }
        );
        assert_eq!(
            login.min_login_level(),
            50,
            "a poisoned lock dropped the level write while the line still said it landed"
        );

        // 1210–1213: the reset write, on the same field.
        assert_eq!(
            login.command(&["login", "reset"]),
            CommandOutcome {
                lines: vec![format!("Reset min login level to {before}")],
                error: None
            }
        );
        assert_eq!(
            login.min_login_level(),
            before,
            "the reset write did not land"
        );

        // 1218–1223: the arm that writes the same field twice, once as typed
        // and once with the two-character sequence replaced.
        assert_eq!(
            login.command(&["login", "text", r"a\nb"]),
            CommandOutcome {
                lines: vec!["Login welcome message set to 'a\\nb'".to_string()],
                error: None
            }
        );
        assert_eq!(
            login.welcome_message(),
            "a\nb",
            "the welcome-message write did not land"
        );

        // 347: `SetLevel`'s own write, which is the one that answers `success`
        // and so is the site the finding's "reports a change that never
        // landed" is strongest at.
        assert_eq!(
            login.set_level("F", "L", "p", 5).await,
            XmlValue::struct_of(vec![("success".to_string(), XmlValue::Bool(true))])
        );
        assert_eq!(login.min_login_level(), 5, "SetLevel's write did not land");
    }

    #[test]
    fn the_god_kill_message_carries_the_pins_fields() {
        let body =
            super::super::god_kill::god_kill_body(Uuid::new_v4(), Uuid::nil(), 1796000000, "");
        let text = String::from_utf8(body).unwrap();
        assert!(text.contains("<methodName>grid_instant_message</methodName>"));
        assert!(text.contains(">New login detected<"));
        assert!(text.contains(">GRID<"));
        assert!(text.contains("<name>dialog</name><value><string>+g==</string>"));
    }

    #[test]
    fn clamp_coordinate_passes_nan_through_and_clamps_a_number() {
        // Measured on the pin's runtime: .NET binds Math.Clamp's `Single`
        // overload, which returns a NaN value unchanged and clamps a number to
        // the ascending bounds. A NaN last position — which `position_vector`
        // can parse from a stored form — must therefore fall through both
        // comparisons rather than clamp to the maximum.
        assert!(
            clamp_coordinate(f32::NAN, 0.5, 255.5).unwrap().is_nan(),
            "a NaN position passes through, as .NET's Math.Clamp returns it"
        );
        assert_eq!(clamp_coordinate(300.0, 0.5, 255.5).unwrap(), 255.5);
        assert_eq!(clamp_coordinate(-3.0, 0.5, 255.5).unwrap(), 0.5);
        assert_eq!(clamp_coordinate(128.0, 0.5, 255.5).unwrap(), 128.0);
    }

    #[test]
    fn clamp_coordinate_answers_failure_when_the_bounds_are_not_ascending() {
        // A sub-metre region leaves max = size - 0.5 below min = 0.5. .NET
        // throws ArgumentException, which the catch answers InternalError, and
        // Ferroan answers Failure on the same path.
        assert!(
            clamp_coordinate(1.0, 0.5, 0.4).is_err(),
            "max < min answers Failure, where .NET throws"
        );
    }
}

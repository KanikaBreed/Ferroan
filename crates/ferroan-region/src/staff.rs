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
// Admission follows Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs,
// Source/OpenSim.Region.Framework/Scenes/{Scene,Scene.Permissions}.cs,
// Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/UserAccounts/UserAccountCache.cs,
// and Source/OpenSim.Framework/ExpiringCacheOS.cs at Tranquillity
// c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// The viewer-god flag follows Source/OpenSim.Region.Framework/Scenes/GodController.cs,
// the GodController construction and `IsViewerUIGod` in
// Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs, and the
// handler-less `IsEstateManager` default (926–938) in
// Source/OpenSim.Region.Framework/Scenes/Scene.Permissions.cs at Tranquillity
// 7dbaf74dd6d4c520d31875b7e37a31fade29323a; that file is identical at
// c401bceecd1684832ae8ba86a31b5ee01a4ded7b, where the admission row above
// cites it.
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Who may enter a full region.
//!
//! At pin `c401bceecd`, `Scene.CheckLandPositionAccess` returns true for
//! `Permissions.IsGod` and `Permissions.IsEstateManager` before the root-agent
//! count. Secure startup requires every listed module to be available (D75).
//! If the region starts without the default handler, empty callbacks admit
//! ordinary agents. Disabling server-side object permissions grants the bypass
//! to non-nil users.
//! `DefaultPermissionsModule.IsEstateManager` is
//! `EstateSettings.IsEstateManagerOrOwner`. `IsGod` is `IsAdministrator`: a
//! nil user is never an administrator; the estate owner and managers are gods
//! only when `region_owner_is_god` or `region_manager_is_god` is set; a grid
//! god is an account whose `UserLevel` is at least 200 when `allow_grid_gods`
//! is set. Presence is absent at login, so the account service is the level
//! source (`GodController.UserLevel` is that same account level once a
//! presence exists). `force_grid_gods_only` forces `allow_grid_gods` and
//! leaves the owner and manager god flags off. `implicit_gods` does not
//! affect this check.
//!
//! C# does not cap the bypass. The extra roots past `region.root-agents`
//! share one pool of one estate owner plus `Constants.MaxEstateManagers`.
//!
//! The viewer-god flag (Q386) follows `GodController` separately from the
//! admission gate: `CalcRightsGodLevel` builds the rights level from the
//! folded flags, the account level and the estate identities, and the
//! constructor's `automatic_gods` without `implicit_gods` fills the initial
//! `viewergodlevel` that `IsViewerUIGod` reads. C# fetches the account for
//! every presence, estate staff included (`ScenePresence.cs` 1208–1218), and
//! the account level applies to every agent, so the fetch gate admits estate
//! staff too. The GodController reads the config keys itself, with or
//! without the permissions module (`GodController.cs` 74–112), so the folded
//! flags and `automatic_gods`/`implicit_gods` reach this path ungated; with
//! no module registered `Permissions.IsEstateManager` finds no handler and
//! answers true for every agent (`Scene.Permissions.cs` 926–938), so
//! `region_manager_is_god` with `automatic_gods` makes every agent a viewer
//! god there, as the pin does. The frame stores the flag on the viewer's
//! link at attach; the hide checks read it there. The runtime viewer toggle,
//! the child `GodData` sync and `IsGod` stay with a GodController row.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use uuid::Uuid;

use crate::config::{RegionConfig, StaffPermissions};
use ferroan_scene::MAX_ESTATE_MANAGERS;
use tokio::time::{Duration, Instant};

/// `PermissionsModule.IsGridAdministrator` compares with this level.
pub const GOD_USER_LEVEL: i32 = 200;

/// One estate owner plus [`MAX_ESTATE_MANAGERS`]. Grid gods share the pool.
pub const ROOT_BYPASS_LIMIT: usize = MAX_ESTATE_MANAGERS + 1;

pub(crate) struct AccountLevel {
    pub level: i32,
    pub local_to_grid: bool,
}

/// Remembered account levels. A full cache still uses the level just read;
/// it only stops storing another id.
const LEVEL_CACHE: usize = ROOT_BYPASS_LIMIT + 40;

/// UserAccountCache schedules its UUID purge every five minutes while it holds accounts.
/// Advance those sweeps on access so an idle region needs no timer.
const LEVEL_SWEEP_SECS: u64 = 300;

#[derive(Default)]
struct LevelCache {
    entries: HashMap<Uuid, (i32, Instant)>,
    last_sweep: Option<Instant>,
}

impl LevelCache {
    fn purge(&mut self, now: Instant) {
        let Some(last) = self.last_sweep else { return };
        let ticks = now.duration_since(last).as_secs() / LEVEL_SWEEP_SECS;
        if ticks != 0 {
            let sweep = last + Duration::from_secs(ticks * LEVEL_SWEEP_SECS);
            self.entries.retain(|_, (_, expires)| *expires > sweep);
            self.last_sweep = (!self.entries.is_empty()).then_some(sweep);
        }
    }
}

/// Estate staff and grid-god flags used by admission.
#[derive(Clone)]
pub struct StaffGate {
    owner: Uuid,
    managers: Vec<Uuid>,
    permissions: StaffPermissions,
    allow_grid_gods: bool,
    region_owner_is_god: bool,
    region_manager_is_god: bool,
    automatic_gods: bool,
    implicit_gods: bool,
    account_uri: String,
    scope_id: Uuid,
    levels: Arc<Mutex<LevelCache>>,
}

/// The three flags after `force_grid_gods_only`, in the order
/// `allow_grid_gods`, `region_owner_is_god`, `region_manager_is_god`.
pub fn fold_god_flags(allow: bool, owner: bool, manager: bool, force: bool) -> (bool, bool, bool) {
    if force {
        (true, false, false)
    } else {
        (allow, owner, manager)
    }
}

impl StaffGate {
    pub fn from_config(config: &RegionConfig) -> Self {
        Self {
            owner: config.estate_owner,
            permissions: config.staff_permissions,
            managers: Vec::new(),
            allow_grid_gods: config.allow_grid_gods,
            region_owner_is_god: config.region_owner_is_god,
            region_manager_is_god: config.region_manager_is_god,
            automatic_gods: config.automatic_gods,
            implicit_gods: config.implicit_gods,
            account_uri: config.user_account_server_uri.clone(),
            scope_id: config.scope_id,
            levels: Arc::new(Mutex::new(LevelCache::default())),
        }
    }

    pub fn apply_store(&mut self, access: ferroan_scene::EstateAccess) {
        if let Some(owner) = access.owner {
            self.owner = owner;
        }
        self.managers = access.managers;
    }

    pub fn set_managers(&mut self, managers: Vec<Uuid>) {
        self.managers = managers
            .into_iter()
            .filter(|id| !id.is_nil())
            .take(MAX_ESTATE_MANAGERS)
            .collect();
    }

    pub fn set_allow_grid_gods(&mut self, allow: bool) {
        self.allow_grid_gods = allow;
    }

    /// Remember a local account level.
    pub fn note_level(&self, agent: Uuid, level: i32) {
        self.note_account(
            agent,
            AccountLevel {
                level,
                local_to_grid: true,
            },
        );
    }

    pub(crate) fn note_account(&self, agent: Uuid, account: AccountLevel) {
        let mut levels = self
            .levels
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let now = Instant::now();
        levels.purge(now);
        if levels.entries.len() >= LEVEL_CACHE && !levels.entries.contains_key(&agent) {
            return;
        }
        levels.last_sweep.get_or_insert(now);
        let ttl = Duration::from_secs(if account.local_to_grid { 3600 } else { 172800 });
        levels.entries.insert(agent, (account.level, now + ttl));
    }

    pub fn account_uri(&self) -> &str {
        &self.account_uri
    }

    pub fn scope_id(&self) -> Uuid {
        self.scope_id
    }

    /// A level is needed only for someone who is not already estate staff.
    pub fn needs_account_level(&self, agent: Uuid) -> bool {
        self.permissions == StaffPermissions::Enforce
            && self.allow_grid_gods
            && !agent.is_nil()
            && !self.is_estate_staff(agent)
    }

    pub fn cached_level(&self, agent: Uuid) -> Option<i32> {
        let mut cache = self
            .levels
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        cache.purge(Instant::now());
        cache.entries.get(&agent).map(|(level, _)| *level)
    }

    /// `PermissionsModule.IsAdministrator` (`PermissionsModule.cs` 617–631).
    /// Nil is never an administrator. A grid god uses the cached account
    /// level and does not open an account lookup from this call. Without the
    /// permissions module the handler's rules do not exist and this reports
    /// no administrator; admission models the handler-less
    /// `Scene.Permissions` default through [`Self::bypasses`] instead.
    pub fn is_administrator(&self, agent: Uuid) -> bool {
        if agent.is_nil() {
            return false;
        }
        self.is_god(agent, None)
    }

    /// `IsGod` or `IsEstateManager`. Either one skips the root-agent count.
    pub fn bypasses(&self, agent: Uuid, level: Option<i32>) -> bool {
        if self.permissions == StaffPermissions::NoModule {
            // ScenePermissions.IsGod has no registered handler.
            return true;
        }
        if agent.is_nil() {
            return false;
        }
        self.permissions == StaffPermissions::Bypass
            || self.is_god(agent, level)
            || self.is_estate_staff(agent)
    }

    /// `Scene.Permissions.CanIssueEstateCommand` (`Scene.Permissions.cs`
    /// 867-880) with the permissions module's handler behind it
    /// (`PermissionsModule.cs` 1548-1560). The region-info write paths and
    /// the (260) packet gates ask with `ownerCommand` false
    /// (`DispatchRegionInfo.cs` 30, `LLClientView.cs` 11031 and its sibling
    /// cases), so the chain is the bypass value, then `IsAdministrator`
    /// (617-631), then `IsEstateManager` (674-679) — each rejecting the nil
    /// UUID first. With no module the event has no handler and every caller
    /// is allowed; the module's bypass returns its value, which defaults to
    /// true (82) and only the console changes (483), unmodeled here as
    /// everywhere else. The one caller that asks with the owner flag is
    /// [`Self::can_issue_owner_estate_command`].
    pub fn can_issue_estate_command(&self, agent: Uuid) -> bool {
        match self.permissions {
            StaffPermissions::NoModule => true,
            StaffPermissions::Bypass => true,
            StaffPermissions::Enforce => {
                !agent.is_nil() && (self.is_administrator(agent) || self.is_estate_staff(agent))
            }
        }
    }

    /// The same chain with `ownerCommand` true — `CanIssueEstateCommand`'s
    /// owner arm (`PermissionsModule.cs` 1556-1557): the bypass value, then
    /// `IsAdministrator` (617-631), then
    /// `RegionInfo.EstateSettings.IsEstateOwner` (`EstateSettings.cs`
    /// 381-384, `m_EstateOwner.Equals(avatarID)`) in place of
    /// `IsEstateManager`. Q739's bake is the path that asks with it
    /// (`TerrainModule.client_OnBakeTerrain` 1551, after the packet's own
    /// false-flag gate at `LLClientView.cs` 11236).
    ///
    /// The one difference below the administrator rule is nil:
    /// `IsEstateManager` rejects the nil UUID first (674-676), and
    /// `IsEstateOwner` carries no such guard, so the pin answers
    /// `EstateOwner.Equals(nil)` — true only for an estate whose owner is
    /// unset. Ferroan's owner is a real identity from the estate store or
    /// the config, and the circuit's agent id matched the packet before
    /// either gate runs, so the nil comparison is unreachable from the
    /// wire; it is ported as written rather than guarded, and the guard the
    /// manager arm carries above is the pin's own at 619-620 and 675-676.
    pub fn can_issue_owner_estate_command(&self, agent: Uuid) -> bool {
        match self.permissions {
            StaffPermissions::NoModule => true,
            StaffPermissions::Bypass => true,
            StaffPermissions::Enforce => self.is_administrator(agent) || agent == self.owner,
        }
    }

    fn is_estate_staff(&self, agent: Uuid) -> bool {
        agent == self.owner || self.managers.contains(&agent)
    }

    fn is_god(&self, agent: Uuid, level: Option<i32>) -> bool {
        if self.permissions == StaffPermissions::NoModule {
            // These rules are the module handler's (`PermissionsModule.cs`
            // 617–631); with no module registered the handler does not exist,
            // and the viewer-god path reads the same keys on its own
            // (`GodController.cs` 74–112) without these flags.
            return false;
        }
        if self.region_owner_is_god && agent == self.owner {
            return true;
        }
        if self.region_manager_is_god && self.is_estate_staff(agent) {
            return true;
        }
        let level = level.or_else(|| self.cached_level(agent));
        self.allow_grid_gods && level.is_some_and(|value| value >= GOD_USER_LEVEL)
    }

    /// Whether this agent needs an account level for the viewer-god flag.
    /// C# fetches the account for every presence, estate staff included
    /// (`ScenePresence.cs` 1208–1218), and `CalcRightsGodLevel` applies that
    /// level to every agent (`GodController.cs` 138): the estate identities
    /// fill only the implicit paths, so a grid god who is estate staff keeps
    /// the grid level and the viewer-god flag. The gate therefore admits
    /// every non-nil candidate while grid gods are allowed, and the shared
    /// cache keeps the lookup cheap. Unlike the admission lookup
    /// ([`Self::needs_account_level`]) this does not need the permissions
    /// module: `GodController` reads the config keys directly
    /// (`GodController.cs` 74–99).
    pub fn needs_god_level(&self, agent: Uuid) -> bool {
        self.allow_grid_gods && !agent.is_nil()
    }

    /// `GodController.CalcRightsGodLevel` (`GodController.cs` 135–152). The
    /// folded `allow_grid_gods` already carries `force_grid_gods_only`, which
    /// forces the grid flag on and the estate flags off; that makes C#'s
    /// force early return equivalent to falling through with the estate flags
    /// off. The implicit levels are `ImplicitGodLevels`: region owner 220,
    /// estate manager 210. The manager check is `Permissions.IsEstateManager`
    /// (`Scene.Permissions.cs` 926–938): the module's handler answers
    /// `IsEstateManagerOrOwner` (`PermissionsModule.cs` 674–680), so it
    /// includes the owner even when `region_owner_is_god` is off, and with no
    /// module registered no handler exists and the check answers true for
    /// every agent.
    pub fn rights_god_level(&self, agent: Uuid, level: Option<i32>) -> i32 {
        let mut rights = 0;
        if self.allow_grid_gods && level.is_some_and(|value| value >= GOD_USER_LEVEL) {
            rights = level.unwrap_or_default();
        }
        if rights >= IMPLICIT_REGION_OWNER {
            return rights;
        }
        if self.region_owner_is_god && agent == self.owner {
            rights = IMPLICIT_REGION_OWNER;
        }
        if rights >= IMPLICIT_ESTATE_MANAGER {
            return rights;
        }
        // No module: `Permissions.IsEstateManager` finds no handler and
        // answers true for every agent; with the module its handler answers
        // `IsEstateManagerOrOwner`, which `is_estate_staff` models.
        let manager_answers =
            self.permissions == StaffPermissions::NoModule || self.is_estate_staff(agent);
        if self.region_manager_is_god && manager_answers {
            rights = IMPLICIT_ESTATE_MANAGER;
        }
        rights
    }

    /// The initial `ScenePresence.IsViewerUIGod` (`GodController.cs`
    /// 116–129): `viewergodlevel >= 200`. The constructor fills
    /// `viewergodlevel` from the rights level only under `automatic_gods`,
    /// and the `implicit_gods` branch suppresses it (it clears
    /// `m_forceGodModeAlwaysOn`). The runtime viewer toggle
    /// (`RequestGodlikePowers`), the child `GodData` sync and `IsGod` itself
    /// are not ported on this row; they stay with a GodController row.
    pub fn viewer_ui_god(&self, agent: Uuid, level: Option<i32>) -> bool {
        self.automatic_gods
            && !self.implicit_gods
            && self.rights_god_level(agent, level) >= GOD_USER_LEVEL
    }

    /// One account level for the viewer-god flag. The admission lookup shares
    /// this cache. A failed lookup reads as no level, as `GetUserAccount`
    /// null does at the GodController construction (`ScenePresence.cs`
    /// 1208–1218).
    pub async fn god_level(&self, agent: Uuid) -> Option<i32> {
        if !self.needs_god_level(agent) {
            return None;
        }
        if let Some(level) = self.cached_level(agent) {
            return Some(level);
        }
        let account =
            crate::grid::account_user_level(self.account_uri(), self.scope_id(), agent).await?;
        let level = account.level;
        self.note_account(agent, account);
        Some(level)
    }
}

/// `GodController.ImplicitGodLevels.EstateManager`.
const IMPLICIT_ESTATE_MANAGER: i32 = GOD_USER_LEVEL + 10;
/// `GodController.ImplicitGodLevels.RegionOwner`.
const IMPLICIT_REGION_OWNER: i32 = GOD_USER_LEVEL + 20;

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(allow: bool, owner_god: bool, manager_god: bool, force: bool) -> StaffGate {
        let (allow, owner_god, manager_god) = fold_god_flags(allow, owner_god, manager_god, force);
        let owner = Uuid::from_u128(1);
        let mut gate = StaffGate {
            owner,
            managers: vec![Uuid::from_u128(2)],
            permissions: StaffPermissions::Enforce,
            allow_grid_gods: allow,
            region_owner_is_god: owner_god,
            region_manager_is_god: manager_god,
            automatic_gods: false,
            implicit_gods: false,
            account_uri: String::new(),
            scope_id: Uuid::nil(),
            levels: Arc::new(Mutex::new(LevelCache::default())),
        };
        gate.set_managers(vec![Uuid::from_u128(2), Uuid::nil()]);
        gate
    }

    /// `CanIssueEstateCommand` with `ownerCommand` false
    /// (`PermissionsModule.cs` 1548-1560): the estate owner, an estate
    /// manager, or an administrator — and the two handler-less modes answer
    /// true for anyone, the nil UUID included (`Scene.Permissions.cs`
    /// 867-880).
    #[test]
    fn estate_commands_need_the_staff_the_owner_or_a_god() {
        let mut gate = sample(false, false, false, false);
        assert!(
            gate.can_issue_estate_command(Uuid::from_u128(1)),
            "the estate owner"
        );
        assert!(
            gate.can_issue_estate_command(Uuid::from_u128(2)),
            "an estate manager"
        );
        assert!(
            !gate.can_issue_estate_command(Uuid::from_u128(3)),
            "a stranger is neither"
        );
        assert!(
            !gate.can_issue_estate_command(Uuid::nil()),
            "IsAdministrator and IsEstateManager each reject nil first"
        );
        // No module: the event has no handler, and the default is true.
        gate.permissions = StaffPermissions::NoModule;
        assert!(gate.can_issue_estate_command(Uuid::from_u128(3)));
        assert!(gate.can_issue_estate_command(Uuid::nil()));
        // Bypass: the module returns its value, which defaults to true (82).
        gate.permissions = StaffPermissions::Bypass;
        assert!(gate.can_issue_estate_command(Uuid::from_u128(3)));
        // A grid god is an administrator (617-631 through IsGridAdministrator
        // 641-660) even outside the estate, at level 200 and above.
        let gate = sample(true, false, false, false);
        gate.note_level(Uuid::from_u128(3), GOD_USER_LEVEL);
        assert!(gate.can_issue_estate_command(Uuid::from_u128(3)));
        gate.note_level(Uuid::from_u128(3), GOD_USER_LEVEL - 1);
        assert!(!gate.can_issue_estate_command(Uuid::from_u128(3)));
        // Without grid gods allowed, the same level is nothing.
        let gate = sample(false, false, false, false);
        gate.note_level(Uuid::from_u128(3), GOD_USER_LEVEL);
        assert!(!gate.can_issue_estate_command(Uuid::from_u128(3)));
    }

    /// `CanIssueEstateCommand` with `ownerCommand` true
    /// (`PermissionsModule.cs` 1548-1560, the owner arm at 1556-1557): the
    /// estate owner or an administrator — an estate **manager** no longer
    /// answers, which is the split Q739's bake closes on (a manager passes
    /// the packet's false-flag gate and writes nothing). The two
    /// handler-less modes answer true for anyone, as the manager arm does
    /// (`Scene.Permissions.cs` 867-880), and the administrator arm is the
    /// same rule at the same level boundary.
    #[test]
    fn owner_commands_need_the_owner_or_a_god_not_the_managers() {
        let mut gate = sample(false, false, false, false);
        assert!(
            gate.can_issue_owner_estate_command(Uuid::from_u128(1)),
            "the estate owner"
        );
        assert!(
            !gate.can_issue_owner_estate_command(Uuid::from_u128(2)),
            "an estate manager is not the owner (1556-1557)"
        );
        assert!(
            !gate.can_issue_owner_estate_command(Uuid::from_u128(3)),
            "a stranger is neither"
        );
        // `IsEstateOwner` (EstateSettings.cs 381-384) carries no IsZero
        // guard, so a nil agent answers `owner.Equals(nil)` — false while
        // the estate has an owner. The manager arm's nil refusal above is
        // the pin's at 675-676; this arm has none to mirror.
        assert!(!gate.can_issue_owner_estate_command(Uuid::nil()));
        // No module: the event has no handler, and the default is true.
        gate.permissions = StaffPermissions::NoModule;
        assert!(gate.can_issue_owner_estate_command(Uuid::from_u128(3)));
        assert!(gate.can_issue_owner_estate_command(Uuid::nil()));
        // Bypass: the module returns its value, which defaults to true (82).
        gate.permissions = StaffPermissions::Bypass;
        assert!(gate.can_issue_owner_estate_command(Uuid::from_u128(3)));
        // A grid god is an administrator (617-631 through IsGridAdministrator
        // 641-660) whatever the estate: level 200 and above answers, one
        // below does not — the same boundary the manager arm measures.
        let gate = sample(true, false, false, false);
        gate.note_level(Uuid::from_u128(3), GOD_USER_LEVEL);
        assert!(gate.can_issue_owner_estate_command(Uuid::from_u128(3)));
        gate.note_level(Uuid::from_u128(3), GOD_USER_LEVEL - 1);
        assert!(!gate.can_issue_owner_estate_command(Uuid::from_u128(3)));
        // The manager gate still admits the manager the owner gate refuses:
        // the packet's 11236 gate and the handler's 1551 gate are the two
        // this row runs in that order.
        let gate = sample(false, false, false, false);
        assert!(gate.can_issue_estate_command(Uuid::from_u128(2)));
        assert!(!gate.can_issue_owner_estate_command(Uuid::from_u128(2)));
    }

    #[test]
    fn nil_is_never_staff_and_flags_do_not_enlarge_the_estate() {
        let gate = sample(false, true, true, false);
        assert!(!gate.bypasses(Uuid::nil(), Some(GOD_USER_LEVEL)));
        assert!(gate.bypasses(Uuid::from_u128(1), None));
        assert!(gate.bypasses(Uuid::from_u128(2), None));
        assert!(!gate.bypasses(Uuid::from_u128(3), Some(GOD_USER_LEVEL)));
        assert!(!gate.needs_account_level(Uuid::from_u128(1)));
        assert!(!gate.needs_account_level(Uuid::from_u128(3)));
    }

    #[tokio::test(start_paused = true)]
    async fn an_expiry_sweep_makes_room_without_removing_a_younger_account() {
        let gate = sample(true, false, false, false);
        for n in 1..LEVEL_CACHE {
            gate.note_level(Uuid::from_u128(n as u128), 200);
        }
        tokio::time::advance(Duration::from_secs(100)).await;
        let younger = Uuid::from_u128(1000);
        gate.note_level(younger, 199);
        let new = Uuid::from_u128(1001);
        gate.note_level(new, 200);
        assert_eq!(gate.cached_level(new), None);

        // The first accounts reached their lifetime at the hour mark.
        tokio::time::advance(Duration::from_secs(3501)).await;
        gate.note_level(new, 200);
        assert_eq!(gate.cached_level(new), Some(200));
        assert_eq!(gate.cached_level(Uuid::from_u128(1)), None);
        assert_eq!(gate.cached_level(younger), Some(199));
        tokio::time::advance(Duration::from_secs(200)).await;
        assert_eq!(gate.cached_level(younger), Some(199));
        tokio::time::advance(Duration::from_secs(100)).await;
        assert_eq!(gate.cached_level(younger), None);
    }

    #[test]
    fn redact_secrets_cover_the_root_and_bypass_limits() {
        let roots = crate::simulation::ROOT_AGENT_LIMIT + ROOT_BYPASS_LIMIT;
        let slots = roots * 2 * 4;
        assert_eq!(
            ferroan_log::MAX_SECRETS,
            slots,
            "log.redact-secrets does not cover {roots} roots with one overlapping login"
        );
    }

    #[test]
    fn an_administrator_is_the_god_rule_and_nil_is_not() {
        let gate = sample(true, false, false, false);
        let god = Uuid::from_u128(4);
        gate.note_level(god, GOD_USER_LEVEL);
        assert!(gate.is_administrator(god));
        assert!(!gate.is_administrator(Uuid::nil()));
        assert!(!gate.is_administrator(Uuid::from_u128(9)));
        let owner_gate = sample(false, true, false, false);
        assert!(owner_gate.is_administrator(Uuid::from_u128(1)));
        assert!(!owner_gate.is_administrator(Uuid::from_u128(2)));
        let manager_gate = sample(false, false, true, false);
        assert!(manager_gate.is_administrator(Uuid::from_u128(2)));
        assert!(!manager_gate.is_administrator(Uuid::from_u128(4)));
    }

    #[test]
    fn a_grid_god_needs_the_flag_and_level_200() {
        let mut gate = sample(true, false, false, false);
        let god = Uuid::from_u128(4);
        assert!(!gate.bypasses(god, Some(199)));
        assert!(gate.bypasses(god, Some(GOD_USER_LEVEL)));
        gate.set_allow_grid_gods(false);
        assert!(!gate.bypasses(god, Some(240)));
        let forced = sample(false, true, true, true);
        assert!(forced.allow_grid_gods);
        assert!(!forced.region_owner_is_god);
        assert!(forced.bypasses(Uuid::from_u128(1), None));
        assert!(forced.bypasses(god, Some(GOD_USER_LEVEL)));
    }

    /// `GodController.CalcRightsGodLevel`: the grid level, then the implicit
    /// estate levels 220 and 210, with the manager check covering the owner.
    #[test]
    fn rights_god_level_follows_the_controllers_implicit_levels() {
        let owner = Uuid::from_u128(1);
        let manager = Uuid::from_u128(2);
        let stranger = Uuid::from_u128(4);
        let grid = sample(true, false, false, false);
        assert_eq!(grid.rights_god_level(stranger, Some(199)), 0);
        assert_eq!(grid.rights_god_level(stranger, Some(GOD_USER_LEVEL)), 200);
        assert_eq!(grid.rights_god_level(stranger, Some(240)), 240);
        assert_eq!(grid.rights_god_level(stranger, None), 0);
        let no_grid = sample(false, false, false, false);
        assert_eq!(no_grid.rights_god_level(stranger, Some(240)), 0);
        // A grid level of 220 or more returns before the estate paths.
        assert_eq!(
            sample(true, true, true, false).rights_god_level(owner, Some(230)),
            230
        );
        // The estate paths need no account level.
        let owner_god = sample(false, true, false, false);
        assert_eq!(owner_god.rights_god_level(owner, None), 220);
        assert_eq!(owner_god.rights_god_level(manager, None), 0);
        let manager_god = sample(false, false, true, false);
        assert_eq!(manager_god.rights_god_level(manager, None), 210);
        // `IsEstateManagerOrOwner`: the owner answers the manager check too.
        assert_eq!(manager_god.rights_god_level(owner, None), 210);
        // `force_grid_gods_only` forces the grid flag on and both estate flags off.
        let forced = sample(true, true, true, true);
        assert_eq!(forced.rights_god_level(owner, None), 0);
        assert_eq!(forced.rights_god_level(stranger, Some(GOD_USER_LEVEL)), 200);
    }

    /// The initial `IsViewerUIGod`: `automatic_gods` without `implicit_gods`
    /// and a rights level of 200 or more. The lookup gate does not need the
    /// permissions module, unlike the admission one.
    #[test]
    fn viewer_ui_god_needs_automatic_gods_without_implicit_gods() {
        let owner = Uuid::from_u128(1);
        let stranger = Uuid::from_u128(4);
        let mut gate = sample(true, false, false, false);
        gate.automatic_gods = true;
        assert!(gate.viewer_ui_god(stranger, Some(GOD_USER_LEVEL)));
        assert!(!gate.viewer_ui_god(stranger, Some(199)));
        assert!(!gate.viewer_ui_god(stranger, None));
        gate.automatic_gods = false;
        assert!(!gate.viewer_ui_god(stranger, Some(240)));
        gate.automatic_gods = true;
        gate.implicit_gods = true;
        assert!(!gate.viewer_ui_god(stranger, Some(240)));
        // The estate paths fill the rights level without an account level.
        let owner_gate = sample(false, true, false, false);
        assert!(!owner_gate.viewer_ui_god(owner, None));
        let mut auto_owner = owner_gate.clone();
        auto_owner.automatic_gods = true;
        assert!(auto_owner.viewer_ui_god(owner, None));
        // The gate is the config flag and the nil agent only: C# fetches the
        // account for every presence, estate staff included, so the estate
        // owner and manager are looked up too, and a region under bypass still
        // looks a grid god up.
        assert!(gate.needs_god_level(stranger));
        assert!(gate.needs_god_level(owner));
        assert!(gate.needs_god_level(Uuid::from_u128(2)));
        assert!(!gate.needs_god_level(Uuid::nil()));
        let mut bypassed = gate.clone();
        bypassed.permissions = StaffPermissions::Bypass;
        assert!(bypassed.needs_god_level(stranger));
        let closed = sample(false, false, false, false);
        assert!(!closed.needs_god_level(stranger));
    }

    /// An estate owner or manager who is also a grid god keeps the viewer-god
    /// flag: C# fetches the account for every presence (`ScenePresence.cs`
    /// 1208–1218) and `CalcRightsGodLevel` applies the account level to every
    /// agent (`GodController.cs` 138), so the estate identities never
    /// suppress the account path. The fetch gate must admit estate staff, or
    /// the level never arrives and the flag reads false.
    #[test]
    fn an_estate_staff_grid_god_keeps_the_viewer_god_flag() {
        let owner = Uuid::from_u128(1);
        let manager = Uuid::from_u128(2);
        // The region flags are off: only the account level can fill the
        // rights level, and the gate must admit the fetch for it to arrive.
        let gate = sample(true, false, false, false);
        assert!(gate.needs_god_level(owner));
        assert!(gate.needs_god_level(manager));
        let mut auto = gate.clone();
        auto.automatic_gods = true;
        assert!(auto.viewer_ui_god(owner, Some(GOD_USER_LEVEL)));
        assert!(auto.viewer_ui_god(manager, Some(240)));
        assert!(!auto.viewer_ui_god(owner, Some(199)));
        assert!(!auto.viewer_ui_god(owner, None));
        // implicit_gods still suppresses the viewer flag for everyone.
        let mut implicit = auto.clone();
        implicit.implicit_gods = true;
        assert!(!implicit.viewer_ui_god(owner, Some(GOD_USER_LEVEL)));
        // With grid gods off no level is fetched and the flag stays off.
        let closed = sample(false, false, false, false);
        assert!(!closed.needs_god_level(owner));
        assert!(!closed.viewer_ui_god(owner, Some(GOD_USER_LEVEL)));
    }

    /// `GodController` reads the god keys itself, with or without the
    /// permissions module (`GodController.cs` 74–112), and with no module
    /// registered `Permissions.IsEstateManager` finds no handler and answers
    /// true for every agent (`Scene.Permissions.cs` 926–938). Under
    /// `NoModule` with `region_manager_is_god` and `automatic_gods`, every
    /// agent is therefore a viewer god and nobody is parcel-hidden, while the
    /// same configuration with the module registered answers through the
    /// handler and keeps a stranger out.
    #[test]
    fn a_region_without_the_module_grants_viewer_gods_like_the_pin() {
        let owner = Uuid::from_u128(1);
        let manager = Uuid::from_u128(2);
        let stranger = Uuid::from_u128(4);
        let mut gate = sample(true, false, true, false);
        gate.permissions = StaffPermissions::NoModule;
        gate.automatic_gods = true;
        // The fetch gate no longer needs the module.
        assert!(gate.needs_god_level(stranger));
        assert!(!gate.needs_god_level(Uuid::nil()));
        // The manager check answers true for every agent: the stranger
        // reaches the implicit estate manager level 210 without an account
        // level.
        assert_eq!(
            gate.rights_god_level(stranger, None),
            IMPLICIT_ESTATE_MANAGER
        );
        assert!(gate.viewer_ui_god(stranger, None));
        // A grid level still applies: 240 returns before the manager check,
        // and 200 falls through it to 210 (200 < 210), as `CalcRightsGodLevel`
        // does.
        assert_eq!(gate.rights_god_level(stranger, Some(240)), 240);
        assert!(gate.viewer_ui_god(stranger, Some(240)));
        assert_eq!(
            gate.rights_god_level(stranger, Some(GOD_USER_LEVEL)),
            IMPLICIT_ESTATE_MANAGER
        );
        // The estate owner also answers the manager check under NoModule;
        // with `region_owner_is_god` off in this configuration the owner
        // reaches 210 through it, not the 220 owner path (tested below).
        assert_eq!(gate.rights_god_level(owner, None), IMPLICIT_ESTATE_MANAGER);
        assert!(gate.viewer_ui_god(owner, None));
        // implicit_gods suppresses the viewer flag as everywhere else.
        let mut implicit = gate.clone();
        implicit.implicit_gods = true;
        assert!(!implicit.viewer_ui_god(stranger, None));
        assert!(!implicit.viewer_ui_god(stranger, Some(240)));
        // Without automatic_gods there is no viewer god; the rights level is
        // unchanged.
        let mut manual = gate.clone();
        manual.automatic_gods = false;
        assert_eq!(
            manual.rights_god_level(stranger, None),
            IMPLICIT_ESTATE_MANAGER
        );
        assert!(!manual.viewer_ui_god(stranger, None));
        // With the estate flag off the stranger has no rights, and the grid
        // path still needs the level.
        let mut estate_off = gate.clone();
        estate_off.region_manager_is_god = false;
        assert_eq!(estate_off.rights_god_level(stranger, None), 0);
        assert!(!estate_off.viewer_ui_god(stranger, None));
        assert!(estate_off.viewer_ui_god(stranger, Some(GOD_USER_LEVEL)));
        // The owner path alone still grants the owner the viewer god under
        // NoModule.
        let mut owner_god = gate.clone();
        owner_god.region_manager_is_god = false;
        owner_god.region_owner_is_god = true;
        assert_eq!(
            owner_god.rights_god_level(owner, None),
            IMPLICIT_REGION_OWNER
        );
        assert!(owner_god.viewer_ui_god(owner, None));
        assert!(!owner_god.viewer_ui_god(stranger, None));
        // With the module registered the same configuration answers through
        // the handler: the stranger is not estate staff and stays out, while
        // the manager and the owner stay in.
        let mut enforced = gate.clone();
        enforced.permissions = StaffPermissions::Enforce;
        assert_eq!(enforced.rights_god_level(stranger, None), 0);
        assert!(!enforced.viewer_ui_god(stranger, None));
        assert!(enforced.viewer_ui_god(manager, None));
        assert!(enforced.viewer_ui_god(owner, None));
        // The administrator rule models the module handler, which does not
        // exist under NoModule: the scene's administrator callback reports
        // nobody while admission still admits everybody through `bypasses`.
        assert!(!gate.is_administrator(owner));
        assert!(!gate.is_administrator(stranger));
        assert!(gate.bypasses(stranger, None));
    }

    /// The oracle records `IsViewerUIGod` from the pinned `GodController`
    /// built at the real presence construction (`ScenePresence.cs`
    /// 1208–1218). Ferroan must reach the same flag through the same two
    /// steps the attach path takes: the fetch gate decides whether the
    /// account level is asked for, and the rights fold decides the flag.
    /// Every permissions case replays here, so a gate that skips estate
    /// staff, a fold that drops the account level or a missing
    /// `automatic_gods` check fails on the recorded value.
    #[test]
    fn captured_viewer_god_matches_the_permissions_oracle() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/permissions/objects.json"))
                .unwrap();
        assert_eq!(
            fixture["revision"].as_str().unwrap(),
            "7dbaf74dd6d4c520d31875b7e37a31fade29323a"
        );
        let cases = fixture["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 88);
        let agent = Uuid::from_u128(1);
        let land_owner = Uuid::from_u128(9);
        for case in cases {
            let name = case["input"]["name"].as_str().unwrap();
            let input = &case["input"];
            let settings = &case["settings"];
            // Every case registers the module, so the replay runs the
            // handler paths; the NoModule manager check has its own unit
            // test above.
            assert_eq!(
                settings["permissionmodules"].as_str().unwrap(),
                "DefaultPermissionsModule",
                "{name}"
            );
            let (allow, owner_god, manager_god) = fold_god_flags(
                settings["allow_grid_gods"].as_bool().unwrap(),
                settings["region_owner_is_god"].as_bool().unwrap(),
                settings["region_manager_is_god"].as_bool().unwrap(),
                settings["force_grid_gods_only"].as_bool().unwrap(),
            );
            let gate = StaffGate {
                owner: if input["estateOwner"].as_bool().unwrap() {
                    agent
                } else {
                    land_owner
                },
                managers: if input["manager"].as_bool().unwrap() {
                    vec![agent]
                } else {
                    Vec::new()
                },
                permissions: if settings["serverside_object_permissions"].as_bool().unwrap() {
                    StaffPermissions::Enforce
                } else {
                    StaffPermissions::Bypass
                },
                allow_grid_gods: allow,
                region_owner_is_god: owner_god,
                region_manager_is_god: manager_god,
                automatic_gods: settings["automatic_gods"].as_bool().unwrap(),
                implicit_gods: settings["implicit_gods"].as_bool().unwrap(),
                account_uri: String::new(),
                scope_id: Uuid::nil(),
                levels: Arc::new(Mutex::new(LevelCache::default())),
            };
            // The account service answers the case's level for the case's
            // agent when Ferroan asks; C# asks for every presence.
            let level = if gate.needs_god_level(agent) {
                Some(i32::try_from(input["userLevel"].as_i64().unwrap()).unwrap())
            } else {
                None
            };
            assert_eq!(
                gate.viewer_ui_god(agent, level),
                case["expected"]["isViewerUIGod"].as_bool().unwrap(),
                "{name}: viewer UI god"
            );
        }
    }
}

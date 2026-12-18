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
use ferroan_scene::{EstateDeltaSend, EstateManagersReply, MAX_ESTATE_MANAGERS};
use tokio::time::{Duration, Instant};

/// `PermissionsModule.IsGridAdministrator` compares with this level.
pub const GOD_USER_LEVEL: i32 = 200;

/// One estate owner plus [`MAX_ESTATE_MANAGERS`]. Grid gods share the pool.
pub const ROOT_BYPASS_LIMIT: usize = MAX_ESTATE_MANAGERS + 1;

/// The owner-only gate's alert (`EstateManagementModule.cs` 1208, the loop
/// recheck's at 931): the estate manager who is not the owner or an
/// administrator is told the method failed.
const PERMISSIONS_ALERT: &str = "Method EstateAccess Failed, you don't have permissions";

/// The full-list alert (`EstateManagementModule.cs` 1219): sent at most once
/// per request, which for one manager add is the only add there is.
const MANAGERS_FULL_ALERT: &str = "Estate Managers list is full";

/// The manager bits of the estate access type: add (1212) and remove
/// (1242). The allow, group and ban bits belong to their own rows.
const MANAGER_ADD: i32 = 256;
const MANAGER_REMOVE: i32 = 512;

/// The estate identities every gate and the admission bypass read: the
/// estate owner (`EstateSettings.m_EstateOwner`, `EstateSettings.cs` 228)
/// and the manager list (`l_EstateManagers`, 251). Shared across every
/// [`StaffGate`] clone, as the level cache is, so an estate manager delta
/// (Q617) is visible to the clones admission, the caps gate and the dispatch
/// closure hold; the pin needs no sharing because every read goes through
/// the one live `EstateSettings` object.
#[derive(Clone, Debug, Default)]
struct EstateIdentities {
    owner: Uuid,
    managers: Vec<Uuid>,
}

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
    identities: Arc<Mutex<EstateIdentities>>,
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
            identities: Arc::new(Mutex::new(EstateIdentities {
                owner: config.estate_owner,
                managers: Vec::new(),
            })),
            permissions: config.staff_permissions,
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
        let mut identities = self.lock_identities();
        if let Some(owner) = access.owner {
            identities.owner = owner;
        }
        identities.managers = access.managers;
    }

    pub fn set_managers(&mut self, managers: Vec<Uuid>) {
        let mut identities = self.lock_identities();
        identities.managers = managers
            .into_iter()
            .filter(|id| !id.is_nil())
            .take(MAX_ESTATE_MANAGERS)
            .collect();
    }

    fn lock_identities(&self) -> std::sync::MutexGuard<'_, EstateIdentities> {
        self.identities
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The estate owner (`EstateSettings.EstateOwner`), the value the owner
    /// drop (816–817) and the owner-only gate (1206–1210) compare with.
    pub fn estate_owner(&self) -> Uuid {
        self.lock_identities().owner
    }

    /// The manager list (`EstateSettings.EstateManagers`), a snapshot.
    pub fn managers(&self) -> Vec<Uuid> {
        self.lock_identities().managers.clone()
    }

    /// The owner and the manager list in one snapshot, for the reads that
    /// need both without two locks.
    fn staff_snapshot(&self) -> (Uuid, Vec<Uuid>) {
        let identities = self.lock_identities();
        (identities.owner, identities.managers.clone())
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

    /// One `estateaccessdelta` manager delta (Q617), in the pin's order:
    /// the outer gate, the owner drop, the owner-only gate, the add and the
    /// remove. The answer is what the frame side sends — the alert and the
    /// `setaccess` reply — and the committed list, which the caller carries
    /// to the frame's mirror and which every later read of this gate sees:
    /// the identities are shared across the clones (Q617's reason for the
    /// `Arc<Mutex>`).
    ///
    /// The pin's loop recheck (927–933) asks the same question of the same
    /// module handlers as the outer gate (`LLClientView.cs` 11149): in
    /// enforcement it is the gate's own condition, and with no module
    /// registered the events have no subscriber and answer true for
    /// everyone, so the recheck cannot fail where either door is reachable.
    /// Bypass answers the recheck for every actor but nil —
    /// `IsGridAdministrator` returns the bypass value (641–643) while both
    /// nil checks (617–619, 674–676) come first — the unreachable-input
    /// divergence docs/found/Q617.md records, where Ferroan's bypass
    /// answers true at both of its gates and commits. The outer gate's
    /// silent drop stands in for both doors, and its alert text is the
    /// owner-only gate's (1208, the same string the recheck sends at 931).
    ///
    /// A request without the manager bits belongs to the allow, group and
    /// ban rows; the pin processes those bits and sends no manager reply,
    /// and Ferroan does nothing — the recorded divergence of
    /// docs/found/Q617.md until those rows land.
    pub fn estate_access_delta(
        &self,
        agent: Uuid,
        invoice: Uuid,
        access_type: i16,
        user: Uuid,
    ) -> EstateDeltaSend {
        // The one path the region's dispatch closure runs, with an identity
        // callback: the gates, the commit and the callback all happen inside a
        // single acquisition of the identities lock. There is no second
        // implementation for a caller to pick by accident.
        self.estate_access_delta_posted(agent, invoice, access_type, user, |send| send)
    }

    /// [`Self::estate_access_delta`] as **one ordered step**: `post` is called
    /// with the snapshot while the identities lock is still held, so the commit
    /// and the caller's hand-off of it cannot be separated by another circuit.
    ///
    /// The parcel map's estate row mirror is installed by the frame thread from
    /// the snapshot this hands over, and the pin needs no mirror because every
    /// read goes through its one live `EstateSettings`. Each login is served by
    /// its own task and the region spawns one per accepted agent, so two circuits
    /// reach this method at once; with the commit and the hand-off as two steps
    /// they can commit in one order and reach the frame queue in the other,
    /// leaving the mirror holding a list older than this gate's permanently until
    /// the next delta, and so refusing at `IsEstateManagerOrOwner` a manager the
    /// gate has just admitted. Holding the lock across the post makes the queue
    /// order the commit order.
    ///
    /// The post cannot lengthen the acquisition for long and cannot deadlock: the
    /// frame's request channel is unbounded (`std::sync::mpsc::channel`, so
    /// `Sender::send` never blocks and only fails once the frame is gone, which
    /// is the stopped-frame arm the caller warns on), and the frame thread lives
    /// in another crate and never takes this lock.
    pub fn estate_access_delta_posted<F, R>(
        &self,
        agent: Uuid,
        invoice: Uuid,
        access_type: i16,
        user: Uuid,
        post: F,
    ) -> R
    where
        F: FnOnce(EstateDeltaSend) -> R,
    {
        // The outer gate (11149): a failure is the pin's silent return. Read
        // before the lock because `can_issue_estate_command` takes the
        // identities itself, and a `std` mutex is not reentrant.
        if !self.can_issue_estate_command(agent) {
            return post(EstateDeltaSend::default());
        }
        let bits = i32::from(access_type);
        if bits & (MANAGER_ADD | MANAGER_REMOVE) == 0 {
            return post(EstateDeltaSend::default());
        }
        let mut identities = self.lock_identities();
        // The owner drop (816–817): the request never queues, whatever the
        // bits and the actor are — the estate owner is not a manager, and
        // the pin refuses to process a delta naming it.
        if user == identities.owner {
            return post(EstateDeltaSend::default());
        }
        // The owner-only gate (1206–1210): an administrator or the estate
        // owner; an estate manager who is not the owner is told it failed.
        if !self.owner_gate(agent, &identities) {
            return post(EstateDeltaSend {
                alert: Some(PERMISSIONS_ALERT.to_owned()),
                managers: None,
            });
        }
        let mut alert = None;
        let mut changed = None;
        // Manager add (1212–1242): the full list alerts once and commits
        // nothing; otherwise `AddEstateManager` (`EstateSettings.cs`
        // 362–369) runs — which ignores a zero id and a duplicate — and the
        // reply is queued either way, the list unchanged for the two.
        if bits & MANAGER_ADD != 0 {
            if identities.managers.len() >= MAX_ESTATE_MANAGERS {
                alert = Some(MANAGERS_FULL_ALERT.to_owned());
            } else {
                if !user.is_nil() && !identities.managers.contains(&user) {
                    identities.managers.push(user);
                }
                changed = Some(identities.managers.clone());
            }
        }
        // Manager remove (1244–1262): no cap and no already-there alert.
        // `List.Remove` takes the first occurrence (`EstateSettings.cs`
        // 371–374), and the add's duplicate rule keeps at most one.
        if bits & MANAGER_REMOVE != 0 {
            if let Some(position) = identities.managers.iter().position(|id| *id == user) {
                identities.managers.remove(position);
            }
            changed = Some(identities.managers.clone());
        }
        let send = EstateDeltaSend {
            alert,
            managers: changed.map(|managers| EstateManagersReply { invoice, managers }),
        };
        // Inside the acquisition, with the guard still held.
        post(send)
    }

    /// `PermissionsModule.CanIssueEstateCommand` with `ownerCommand` true
    /// (1548–1560): the administrator, else the estate owner
    /// (`IsEstateOwner` 381–384, plain equality — no nil rule of its own;
    /// the administrator arm rejects nil first). An estate manager who is
    /// not the owner fails it. The caller holds the identities lock; the
    /// administrator fold runs against the held snapshot, with the level
    /// cache's own lock behind it (a leaf lock: no path takes levels before
    /// identities, so the nesting cannot cycle).
    fn owner_gate(&self, agent: Uuid, identities: &EstateIdentities) -> bool {
        match self.permissions {
            StaffPermissions::NoModule | StaffPermissions::Bypass => true,
            StaffPermissions::Enforce => {
                self.is_administrator_snapshot(agent, identities) || identities.owner == agent
            }
        }
    }

    /// `IsAdministrator` (617–631) against a held identities snapshot: the
    /// nil rule, then [`Self::is_god`]'s arms with the identities read from
    /// the snapshot instead of re-locking.
    fn is_administrator_snapshot(&self, agent: Uuid, identities: &EstateIdentities) -> bool {
        if agent.is_nil() {
            return false;
        }
        if self.permissions == StaffPermissions::NoModule {
            // These rules are the module handler's; with no module
            // registered the handler does not exist.
            return false;
        }
        if self.region_owner_is_god && agent == identities.owner {
            return true;
        }
        if self.region_manager_is_god
            && (agent == identities.owner || identities.managers.contains(&agent))
        {
            return true;
        }
        self.allow_grid_gods
            && self
                .cached_level(agent)
                .is_some_and(|value| value >= GOD_USER_LEVEL)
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
            StaffPermissions::Enforce => {
                self.is_administrator(agent) || agent == self.estate_owner()
            }
        }
    }

    fn is_estate_staff(&self, agent: Uuid) -> bool {
        let (owner, managers) = self.staff_snapshot();
        agent == owner || managers.contains(&agent)
    }

    fn is_god(&self, agent: Uuid, level: Option<i32>) -> bool {
        if self.permissions == StaffPermissions::NoModule {
            // These rules are the module handler's (`PermissionsModule.cs`
            // 617–631); with no module registered the handler does not exist,
            // and the viewer-god path reads the same keys on its own
            // (`GodController.cs` 74–112) without these flags.
            return false;
        }
        let (owner, staff) = self.staff_snapshot();
        if self.region_owner_is_god && agent == owner {
            return true;
        }
        if self.region_manager_is_god && (agent == owner || staff.contains(&agent)) {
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
        let (owner, staff) = self.staff_snapshot();
        if self.region_owner_is_god && agent == owner {
            rights = IMPLICIT_REGION_OWNER;
        }
        if rights >= IMPLICIT_ESTATE_MANAGER {
            return rights;
        }
        // No module: `Permissions.IsEstateManager` finds no handler and
        // answers true for every agent; with the module its handler answers
        // `IsEstateManagerOrOwner`, which the snapshot's owner-or-manager
        // test models.
        let manager_answers = self.permissions == StaffPermissions::NoModule
            || agent == owner
            || staff.contains(&agent);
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
            identities: Arc::new(Mutex::new(EstateIdentities {
                owner,
                managers: Vec::new(),
            })),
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
        // The fixture seeds through `set_managers` and not by writing the list
        // itself, so the nil filter that method applies to a store-loaded estate
        // is exercised by every gate this helper builds — the thirty-eight call
        // sites below, counted rather than estimated, and thirty-nine gates at
        // run time because one of them sits in a two-iteration loop — and not
        // only by the tests that call it directly. The initializer starts empty
        // rather than carrying the answer, so a
        // `set_managers` that kept nothing would fail this assert instead of
        // matching it. The cap is the half a two-id list cannot reach;
        // `set_managers_drops_nil_ids_and_stops_at_the_cap` drives that.
        gate.set_managers(vec![Uuid::from_u128(2), Uuid::nil()]);
        assert_eq!(gate.managers(), vec![Uuid::from_u128(2)]);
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

    /// The `estateaccessdelta` manager ladder (Q617), in the pin's order: the
    /// outer gate's silent drop (`LLClientView.cs` 11149), the owner drop
    /// (816–817), the owner-only gate's alert (1206–1210), the add with the
    /// cap and the two ignores (1212–1242 through `EstateSettings.cs`
    /// 362–369), and the remove with neither (1244–1262 through
    /// `EstateSettings.cs` 371–374). The committed list is visible to every
    /// clone of the gate — the shared identities' whole reason — so the last
    /// read runs through a clone taken before the delta.
    #[test]
    fn estate_access_delta_ladders_the_owner_admin_and_manager() {
        let owner = Uuid::from_u128(1);
        let manager = Uuid::from_u128(2);
        let stranger = Uuid::from_u128(3);
        let added = Uuid::from_u128(10);
        let invoice = Uuid::from_u128(77);

        // The outer gate: a stranger's delta is the pin's silent return — no
        // alert, no list, and the list unmoved.
        let gate = sample(false, false, false, false);
        let send = gate.estate_access_delta(stranger, invoice, MANAGER_ADD as i16, added);
        assert_eq!(send, EstateDeltaSend::default());
        assert_eq!(gate.managers(), vec![manager]);

        // The owner-only gate: an estate manager who is not the owner or an
        // administrator is told the method failed, and the list is unchanged.
        let send = gate.estate_access_delta(manager, invoice, MANAGER_ADD as i16, added);
        assert_eq!(send.alert.as_deref(), Some(PERMISSIONS_ALERT));
        assert!(send.managers.is_none(), "a refused delta answers no list");
        assert_eq!(gate.managers(), vec![manager]);

        // The owner adds: no alert, the changed list answers with the
        // request's invoice, and a clone taken before the delta sees the
        // commit — the admission, caps and dispatch clones all read through
        // the same identities.
        let clone = gate.clone();
        let send = gate.estate_access_delta(owner, invoice, MANAGER_ADD as i16, added);
        assert_eq!(send.alert, None);
        let reply = send.managers.expect("the owner's add answers");
        assert_eq!(reply.invoice, invoice);
        assert_eq!(reply.managers, vec![manager, added]);
        assert_eq!(clone.managers(), vec![manager, added]);
        assert!(clone.is_estate_staff(added), "the later gate reads see it");

        // A grid god the estate does not know is an administrator, so the
        // owner-only gate passes on the administrator arm (617–631 through
        // IsGridAdministrator 641–660).
        let gate = sample(true, false, false, false);
        let god = Uuid::from_u128(4);
        gate.note_level(god, GOD_USER_LEVEL);
        let send = gate.estate_access_delta(god, invoice, MANAGER_ADD as i16, added);
        assert_eq!(send.alert, None);
        assert_eq!(
            send.managers
                .expect("the administrator's add answers")
                .managers,
            vec![manager, added]
        );

        // `region_manager_is_god` makes the estate manager an administrator,
        // so the same manager who drew the alert above now passes.
        let gate = sample(false, false, true, false);
        let send = gate.estate_access_delta(manager, invoice, MANAGER_ADD as i16, added);
        assert_eq!(send.alert, None);
        assert_eq!(
            send.managers
                .expect("the manager-as-administrator answers")
                .managers,
            vec![manager, added]
        );
    }

    /// The commit and the hand-off of it are **one ordered step** (Q617).
    ///
    /// Each login is served by its own task and the region spawns one per
    /// accepted agent, so two circuits reach the dispatch closure at once. With
    /// the commit and the frame post as two steps — what that closure ran before
    /// — they can be taken in one order and queued in the other, and the frame
    /// would then install the earlier list last: the parcel map's estate row
    /// mirror would hold a list older than the gate's until the next delta, and
    /// the parcel edits' `IsEstateManagerOrOwner` read would refuse a manager
    /// the gate had just admitted. The pin has no such window, because every one
    /// of its reads goes through the one live `EstateSettings`.
    ///
    /// Deterministic rather than a race reproduction. The first task stops
    /// inside its callback with the lock still held, so the second cannot commit
    /// at all until the test releases it; no scheduling decides the outcome.
    /// Under two steps the second task's commit would land while the first was
    /// still inside its callback, and the order assertion below would have
    /// nothing to hold.
    #[test]
    fn estate_access_delta_posted_holds_the_commit_across_the_post() {
        use std::sync::mpsc::{self, RecvTimeoutError};
        use std::time::{Duration, Instant};

        let owner = Uuid::from_u128(1);
        let already = Uuid::from_u128(2);
        let first = Uuid::from_u128(10);
        let second = Uuid::from_u128(11);
        let invoice = Uuid::from_u128(77);
        let gate = sample(false, false, false, false);
        assert_eq!(gate.managers(), vec![already], "the helper's own list");

        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (order_tx, order_rx) = mpsc::channel::<&'static str>();

        let a = gate.clone();
        let first_tx = order_tx.clone();
        let first_handle = std::thread::spawn(move || {
            a.estate_access_delta_posted(owner, invoice, MANAGER_ADD as i16, first, |send| {
                assert_eq!(
                    send.managers.expect("the owner's add answers").managers,
                    vec![already, first]
                );
                entered_tx
                    .send(())
                    .expect("the test is waiting for the post");
                release_rx.recv().expect("the test releases the first task");
                first_tx.send("A").expect("the order channel is live");
                "A"
            })
        });

        entered_rx
            .recv()
            .expect("the first task reaches its callback");

        // The second task cannot commit while the first still holds the lock.
        // It announces itself before entering, so the wait below is a wait on a
        // task that has started and is known to be inside the call rather than
        // one that has not been scheduled yet; the bound is not what makes this
        // deterministic, because the first task is inside its callback and will
        // not leave until the test lets it, so a reply here means the lock was
        // released before the hand-off.
        let (started_tx, started_rx) = mpsc::channel();
        let b = gate.clone();
        let second_tx = order_tx.clone();
        let second_handle = std::thread::spawn(move || {
            started_tx
                .send(())
                .expect("the test is watching for the second task");
            b.estate_access_delta_posted(owner, invoice, MANAGER_ADD as i16, second, |send| {
                assert_eq!(
                    send.managers.expect("the owner's add answers").managers,
                    vec![already, first, second],
                    "the second commit sees the first: the two are one ordered step"
                );
                second_tx.send("B").expect("the order channel is live");
                "B"
            })
        });
        started_rx.recv().expect("the second task enters");

        match order_rx.recv_timeout(Duration::from_millis(500)) {
            Ok(who) => panic!(
                "the {who} delta reached its callback while the first still held the \
                 identities lock, so the commit and the hand-off are two steps"
            ),
            Err(RecvTimeoutError::Timeout) => {}
            Err(other) => panic!("the order channel failed: {other:?}"),
        }
        // Still inside the call, and so not committed: it is parked on the lock
        // the first task holds. This is the reading the gate's own list cannot
        // give from here — `managers()` takes that same lock, and calling it
        // before the release below would block on the very task being waited
        // for, which is a hang and not a failure.
        assert!(
            !second_handle.is_finished(),
            "the second task returned while the first still held the identities lock"
        );

        release_tx
            .send(())
            .expect("the test releases the first task");
        let started = Instant::now();
        assert_eq!(first_handle.join().expect("the first task's callback"), "A");
        assert_eq!(
            second_handle.join().expect("the second task's callback"),
            "B"
        );
        assert!(
            started.elapsed() < Duration::from_secs(30),
            "both tasks finished"
        );

        // The hand-off order was the commit order, so the list the frame was
        // handed last is the gate's own.
        assert_eq!(order_rx.recv().expect("A's hand-off"), "A");
        assert_eq!(order_rx.recv().expect("B's hand-off"), "B");
        assert_eq!(gate.managers(), vec![already, first, second]);
    }

    /// The owner drop (816–817): a delta naming the estate owner is the
    /// pin's silent return before the request ever queues — whatever the
    /// actor and the bits — and the owner is not on the manager list to
    /// begin with, so nothing changes.
    #[test]
    fn estate_access_delta_drops_the_owner_as_target() {
        let owner = Uuid::from_u128(1);
        let gate = sample(false, false, false, false);
        let invoice = Uuid::from_u128(77);
        let send = gate.estate_access_delta(owner, invoice, MANAGER_ADD as i16, owner);
        assert_eq!(send, EstateDeltaSend::default());
        let send = gate.estate_access_delta(owner, invoice, MANAGER_REMOVE as i16, owner);
        assert_eq!(send, EstateDeltaSend::default());
        // A stranger naming the owner is dropped by the outer gate first, and
        // answers the same silence; the drop's own proof is the owner's add
        // below changing nothing.
        let send = gate.estate_access_delta(Uuid::from_u128(3), invoice, MANAGER_ADD as i16, owner);
        assert_eq!(send, EstateDeltaSend::default());
        assert_eq!(gate.managers(), vec![Uuid::from_u128(2)]);
    }

    /// The full list (`Constants.MaxEstateManagers`, `Constants.cs` 38 and
    /// 104): the add alerts "Estate Managers list is full" (1214–1221),
    /// commits nothing and answers no list — the pin queues no
    /// `sendManagers` entry, so the idle flush (886–889) has nothing to send
    /// this client — and the list stays at the cap. The remove has no cap
    /// (1244–1262) and still answers the list it leaves.
    #[test]
    fn estate_access_delta_alerts_when_the_list_is_full() {
        let owner = Uuid::from_u128(1);
        let invoice = Uuid::from_u128(77);
        let full: Vec<Uuid> = (100..100 + MAX_ESTATE_MANAGERS as u128)
            .map(Uuid::from_u128)
            .collect();
        let mut gate = sample(false, false, false, false);
        gate.set_managers(full.clone());
        let send =
            gate.estate_access_delta(owner, invoice, MANAGER_ADD as i16, Uuid::from_u128(999));
        assert_eq!(send.alert.as_deref(), Some(MANAGERS_FULL_ALERT));
        assert!(send.managers.is_none(), "the full add answers no list");
        assert_eq!(gate.managers(), full, "the list stays at the cap");

        // Both bits in one request: the full add alerts, the remove runs
        // (1244–1262 has no cap check) and the one answer carries the alert
        // and the list the remove left, as the pin's single `sendManagers`
        // entry would. A fresh gate, the case above committed nothing.
        let mut gate = sample(false, false, false, false);
        gate.set_managers(full.clone());
        let send = gate.estate_access_delta(
            owner,
            invoice,
            MANAGER_ADD as i16 | MANAGER_REMOVE as i16,
            full[0],
        );
        assert_eq!(send.alert.as_deref(), Some(MANAGERS_FULL_ALERT));
        let reply = send.managers.expect("the remove answers");
        assert_eq!(reply.managers, full[1..]);

        // The remove alone answers the list it leaves with no alert, cap or
        // absence check anywhere.
        let mut gate = sample(false, false, false, false);
        gate.set_managers(full.clone());
        let send = gate.estate_access_delta(owner, invoice, MANAGER_REMOVE as i16, full[5]);
        assert_eq!(send.alert, None);
        let mut expected = full.clone();
        expected.remove(5);
        assert_eq!(
            send.managers.expect("the remove answers").managers,
            expected
        );
    }

    /// The two bounds [`StaffGate::set_managers`] applies to a list the store
    /// handed it, which no list the delta tests above is handed can reach: the
    /// nil id a settings row can carry is dropped, and the list stops at
    /// `Constants.MaxEstateManagers` (`Constants.cs` 38,
    /// [`MAX_ESTATE_MANAGERS`]) however long what arrived is. [`sample`] seeds
    /// through the nil half with a two-id list, so this drives the cap: 22 ids
    /// in with one nil among them, 20 out in the order they arrived. The expected
    /// list is written out rather than recomputed with the same filter and `take`
    /// the implementation uses, so the test cannot agree with a broken filter by
    /// construction.
    #[test]
    fn set_managers_drops_nil_ids_and_stops_at_the_cap() {
        let mut gate = sample(false, false, false, false);
        let ids: Vec<Uuid> = (101..=121).map(Uuid::from_u128).collect();
        let mut seeded = vec![ids[0], Uuid::nil()];
        seeded.extend_from_slice(&ids[1..]);
        assert_eq!(
            seeded.len(),
            MAX_ESTATE_MANAGERS + 2,
            "the list handed in is two past the cap"
        );
        gate.set_managers(seeded);
        let want: Vec<Uuid> = (101u128..=100 + MAX_ESTATE_MANAGERS as u128)
            .map(Uuid::from_u128)
            .collect();
        assert_eq!(
            gate.managers(),
            want,
            "the nil is dropped and the list stops at the cap, in arrival order"
        );
        // The filter runs before the cap, so a nil is dropped and never occupies a
        // slot. This leg shows only that nils are never kept: every id it hands in
        // is nil, so a take-then-filter order would end empty here too. The leg
        // above is what pins the order: of 22 ids carrying one nil, this order
        // keeps 20 ending at 120 and the other keeps 19 ending at 119, measured by
        // swapping the two combinators.
        gate.set_managers(vec![Uuid::nil(); MAX_ESTATE_MANAGERS + 5]);
        assert!(gate.managers().is_empty(), "every id handed in was nil");
    }

    /// The add's two ignores (`EstateSettings.AddEstateManager` 362–369):
    /// the zero id and an id already on the list commit nothing, but the
    /// pin's add branch still queues the reply (1236–1238 run whatever
    /// `AddEstateManager` did), so the viewer gets the unchanged list.
    #[test]
    fn estate_access_delta_add_answers_the_unchanged_list_for_zero_and_duplicate() {
        let owner = Uuid::from_u128(1);
        let manager = Uuid::from_u128(2);
        let invoice = Uuid::from_u128(77);
        let gate = sample(false, false, false, false);
        let send = gate.estate_access_delta(owner, invoice, MANAGER_ADD as i16, Uuid::nil());
        assert_eq!(send.alert, None);
        assert_eq!(
            send.managers.expect("the zero add answers").managers,
            vec![manager]
        );
        assert_eq!(
            gate.managers(),
            vec![manager],
            "the zero id commits nothing"
        );
        let send = gate.estate_access_delta(owner, invoice, MANAGER_ADD as i16, manager);
        assert_eq!(send.alert, None);
        assert_eq!(
            send.managers.expect("the duplicate add answers").managers,
            vec![manager]
        );
        assert_eq!(
            gate.managers(),
            vec![manager],
            "the duplicate commits nothing"
        );
    }

    /// The remove (`EstateSettings.RemoveEstateManager` 371–374): `List.Remove`
    /// takes the first occurrence and does nothing when the id is absent, and
    /// the pin answers the list either way (1258–1260). The first-occurrence
    /// rule is only observable on a store-loaded list carrying a duplicate —
    /// the add's duplicate rule keeps at most one — so the test installs one
    /// through `set_managers`, which filters nil and the cap but not a
    /// duplicate id.
    #[test]
    fn estate_access_delta_remove_takes_the_first_and_noops_when_absent() {
        let owner = Uuid::from_u128(1);
        let absent = Uuid::from_u128(55);
        let invoice = Uuid::from_u128(77);
        let gate = sample(false, false, false, false);
        let send = gate.estate_access_delta(owner, invoice, MANAGER_REMOVE as i16, absent);
        assert_eq!(send.alert, None, "an absent id is not an error");
        assert_eq!(
            send.managers.expect("the absent remove answers").managers,
            vec![Uuid::from_u128(2)],
            "the list comes back unchanged"
        );
        let send =
            gate.estate_access_delta(owner, invoice, MANAGER_REMOVE as i16, Uuid::from_u128(2));
        assert!(
            send.managers
                .expect("the remove answers")
                .managers
                .is_empty()
        );
        assert!(gate.managers().is_empty());

        // The duplicate list: the first occurrence goes.
        let twice = Uuid::from_u128(66);
        let mut gate = sample(false, false, false, false);
        gate.set_managers(vec![twice, twice, Uuid::from_u128(2)]);
        let send = gate.estate_access_delta(owner, invoice, MANAGER_REMOVE as i16, twice);
        assert_eq!(
            send.managers.expect("the remove answers").managers,
            vec![twice, Uuid::from_u128(2)],
            "List.Remove takes the first occurrence"
        );
    }

    /// Both manager bits in one request (768): the pin adds then removes, and
    /// the client's one `sendManagers` entry answers once with the final list
    /// (1212–1262, flush 886–889). Ferroan answers each delta as it runs, and
    /// one request carrying both bits is one delta: one answer, the list
    /// after both.
    #[test]
    fn estate_access_delta_both_bits_answer_once_with_the_final_list() {
        let owner = Uuid::from_u128(1);
        let added = Uuid::from_u128(10);
        let invoice = Uuid::from_u128(77);
        let gate = sample(false, false, false, false);
        // Add then remove the same id: the list is what it was, one answer.
        let send = gate.estate_access_delta(
            owner,
            invoice,
            MANAGER_ADD as i16 | MANAGER_REMOVE as i16,
            added,
        );
        assert_eq!(send.alert, None);
        assert_eq!(
            send.managers.expect("both bits answer once").managers,
            vec![Uuid::from_u128(2)]
        );
        assert_eq!(gate.managers(), vec![Uuid::from_u128(2)]);
        // Both branches run on the one user id, as the pin's two `if`s do:
        // the add finds the manager already on the list (the duplicate rule)
        // and the remove then takes it off.
        let send = gate.estate_access_delta(
            owner,
            invoice,
            MANAGER_ADD as i16 | MANAGER_REMOVE as i16,
            Uuid::from_u128(2),
        );
        assert_eq!(send.alert, None);
        assert!(
            send.managers
                .expect("both bits answer once")
                .managers
                .is_empty()
        );
        assert!(gate.managers().is_empty());
        // The add alone, then the remove alone, on a fresh gate.
        let gate = sample(false, false, false, false);
        let send = gate.estate_access_delta(owner, invoice, MANAGER_ADD as i16, added);
        assert_eq!(
            send.managers.expect("the add answers").managers,
            vec![Uuid::from_u128(2), added]
        );
        let send =
            gate.estate_access_delta(owner, invoice, MANAGER_REMOVE as i16, Uuid::from_u128(2));
        assert_eq!(
            send.managers.expect("the remove answers").managers,
            vec![added]
        );
    }

    /// The bits this row does not carry: the pin processes the allow, group
    /// and ban bits (and the 1024 no-reply bit) on paths Ferroan has not
    /// ported, and does nothing on a request without a manager bit — the
    /// recorded divergence of docs/found/Q617.md. No owner-only refusal is
    /// owed for those bits either: the pin guards that gate with
    /// `(estateAccessType & (256 | 512)) != 0` at 1206, so a request carrying
    /// neither manager bit never reaches it, which is the pin's own words at
    /// 1203–1204 ("A request without them was handled above and gets no
    /// owner-only refusal"). The silent drop is therefore the answer for
    /// every actor, and a fixture row asserting an alert here would assert a
    /// refusal the pin does not send.
    #[test]
    fn estate_access_delta_other_bits_do_nothing() {
        let owner = Uuid::from_u128(1);
        let invoice = Uuid::from_u128(77);
        let gate = sample(false, false, false, false);
        // A negative type is not in the list: the pin's bit tests
        // (`estateAccessType & (256 | 512)`) run the same arms as 768 for
        // -1, and its `doOtherEstates` test runs the fan-out this row does
        // not port, so the value has no behaviour of its own to pin.
        for bits in [0i16, 1, 2, 3, 4, 8, 16, 32, 64, 128, 1024, 1027] {
            let send = gate.estate_access_delta(owner, invoice, bits, Uuid::from_u128(10));
            assert_eq!(send, EstateDeltaSend::default(), "bits {bits}");
        }
        assert_eq!(gate.managers(), vec![Uuid::from_u128(2)]);
    }

    /// The two handler-less modes: with no permissions module registered, or
    /// a bypassed one, the outer gate and the owner-only gate answer true for
    /// everyone (`Scene.Permissions.cs` 867–880, 926–938;
    /// `PermissionsModule.cs` 1550), so a stranger adds and removes. The
    /// owner drop is not a gate — it runs in the handler before the request
    /// queues (816–817) — and still applies.
    #[test]
    fn estate_access_delta_handler_less_modes_admit_anyone() {
        let owner = Uuid::from_u128(1);
        let manager = Uuid::from_u128(2);
        let stranger = Uuid::from_u128(3);
        let added = Uuid::from_u128(10);
        let invoice = Uuid::from_u128(77);
        for mode in [StaffPermissions::NoModule, StaffPermissions::Bypass] {
            let mut gate = sample(false, false, false, false);
            gate.permissions = mode;
            let send = gate.estate_access_delta(stranger, invoice, MANAGER_ADD as i16, added);
            assert_eq!(send.alert, None, "{mode:?} admits the stranger");
            assert_eq!(
                send.managers.expect("the stranger's add answers").managers,
                vec![manager, added]
            );
            let send = gate.estate_access_delta(stranger, invoice, MANAGER_ADD as i16, owner);
            assert_eq!(
                send,
                EstateDeltaSend::default(),
                "{mode:?} still drops the owner"
            );
        }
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
                identities: Arc::new(Mutex::new(EstateIdentities {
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
                })),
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

    /// The pin's own delta and gate rows replay through the staff gate.
    /// [fixtures/estate-delta](../../../fixtures/estate-delta/README.md)
    /// records the manager delta rows — three permission worlds against
    /// fifteen actor and bit sets, each run through the pinned
    /// `EstateManagementModule`'s handler, worker and idle flush — and the
    /// gate rows from the pinned `Scene.Permissions` calls at the delta's
    /// two doors (Q617). Every row compares here, so a gate that skips a
    /// door, a list that moves differently, an alert the pin does not send
    /// or a store the flush would not write fails the recording. One row
    /// does not compare — `delta bypass nil-adds`, where the pin's worker
    /// recheck refuses nil and Ferroan's bypass commits; the test asserts
    /// the divergence [docs/found/Q617.md](../../../docs/found/Q617.md)
    /// records instead of the match.
    #[test]
    fn the_recorded_delta_rows_replay_through_the_staff_gate() {
        assert_eq!(
            include_str!("../../../fixtures/estate-delta/revision.txt").trim(),
            "7dbaf74dd6d4c520d31875b7e37a31fade29323a"
        );
        let text = include_str!("../../../fixtures/estate-delta/cases.txt");

        fn id(text: &str) -> Uuid {
            Uuid::parse_str(text).unwrap()
        }
        fn fixture_gate(
            permissions: StaffPermissions,
            owner: Uuid,
            managers: Vec<Uuid>,
        ) -> StaffGate {
            StaffGate {
                identities: Arc::new(Mutex::new(EstateIdentities { owner, managers })),
                permissions,
                allow_grid_gods: false,
                region_owner_is_god: false,
                region_manager_is_god: false,
                automatic_gods: false,
                implicit_gods: false,
                account_uri: String::new(),
                scope_id: Uuid::nil(),
                levels: Arc::new(Mutex::new(LevelCache::default())),
            }
        }
        let owner = id("00000000-0000-0000-0000-00000000002a");
        let manager = id("00000000-0000-0000-0000-00000000002b");
        let stranger = id("00000000-0000-0000-0000-00000000002c");
        let added = id("00000000-0000-0000-0000-00000000002d");
        let invoice = id("00000000-0000-0000-0000-000000000077");
        let seeded = |index: usize| id(&format!("00000000-0000-0000-0000-{:012x}", 0x100 + index));
        let actor = |name: &str| match name {
            "owner" => owner,
            "manager" => manager,
            "stranger" => stranger,
            "nil" => Uuid::nil(),
            other => panic!("the row names no actor {other}"),
        };
        let target = |name: &str| match name {
            "added" => added,
            "manager" => manager,
            "zero" => Uuid::nil(),
            "owner" => owner,
            other => panic!("the row names no target {other}"),
        };
        let mode = |world: &str| match world {
            "enforce" => StaffPermissions::Enforce,
            "bypass" => StaffPermissions::Bypass,
            "nomodule" => StaffPermissions::NoModule,
            other => panic!("the row names no world {other}"),
        };
        // A bracketed field of a recorded result — `alerts=[…]`,
        // `lists=[…]`, `stored=[…]` — split on the pin's `|` separator;
        // empty brackets record the empty list.
        let bracketed = |result: &str, key: &str| -> Vec<String> {
            let marker = format!("{key}=[");
            let start = result
                .find(&marker)
                .unwrap_or_else(|| panic!("the result carries no {key}: {result}"))
                + marker.len();
            let end = start + result[start..].find(']').unwrap();
            let body = &result[start..end];
            if body.is_empty() {
                Vec::new()
            } else {
                body.split('|').map(str::to_owned).collect()
            }
        };
        let ids = |joined: &str| -> Vec<Uuid> {
            if joined.is_empty() {
                Vec::new()
            } else {
                joined.split(',').map(id).collect()
            }
        };
        let joined = |list: &[Uuid]| -> String {
            list.iter()
                .map(Uuid::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };

        let mut delta_rows = 0;
        let mut gate_rows = 0;
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("gate ") {
                let fields: Vec<&str> = rest.split(' ').collect();
                assert_eq!(fields.len(), 5, "{line}");
                assert_eq!(fields[3], "->", "{line}");
                let gate = fixture_gate(mode(fields[0]), owner, vec![manager]);
                let agent = actor(fields[1]);
                let answered = if fields[2] == "outer" {
                    gate.can_issue_estate_command(agent)
                } else {
                    assert_eq!(fields[2], "owner-only", "{line}");
                    let identities = gate.lock_identities();
                    gate.owner_gate(agent, &identities)
                };
                assert_eq!(answered, fields[4] == "True", "{line}");
                gate_rows += 1;
                continue;
            }
            if let Some(rest) = line.strip_prefix("delta ") {
                delta_rows += 1;
                let (head, result) = rest
                    .split_once(" -> ")
                    .unwrap_or_else(|| panic!("{line} carries no result"));
                let fields: Vec<&str> = head.split(' ').collect();
                assert_eq!(fields.len(), 6, "{line}");
                let world = mode(fields[0]);
                let case = fields[1];
                let named = |prefix: &str| -> &str {
                    fields
                        .iter()
                        .copied()
                        .find_map(|field| field.strip_prefix(prefix))
                        .unwrap_or_else(|| panic!("{line} names no {prefix}"))
                };
                let bits: i16 = named("bits=").parse().unwrap();
                let seed: usize = named("seed=").parse().unwrap();
                let seed_list: Vec<Uuid> = std::iter::once(manager)
                    .chain((0..seed).map(seeded))
                    .collect();
                let gate = fixture_gate(world, owner, seed_list.clone());
                let send = gate.estate_access_delta(
                    actor(named("actor=")),
                    invoice,
                    bits,
                    target(named("user=")),
                );
                if result == "gate=false" {
                    // The outer gate refused: the handler never ran, the
                    // list never moved.
                    assert_eq!(send, EstateDeltaSend::default(), "{line}");
                    assert_eq!(gate.managers(), seed_list, "{line}");
                    continue;
                }
                if world == StaffPermissions::Bypass && case == "nil-adds" {
                    // The recorded divergence: the pin's worker recheck
                    // refuses nil — IsAdministrator and IsEstateManager
                    // each reject the zero id before any bypass answer
                    // (617–619, 674–676) — while Ferroan's bypass answers
                    // true at both doors and commits the add. The row must
                    // still be the pin's refusal; a recording that moved
                    // makes this branch wrong, not the gate.
                    assert_eq!(
                        bracketed(result, "alerts"),
                        vec![PERMISSIONS_ALERT.to_owned()],
                        "{line}"
                    );
                    assert!(bracketed(result, "lists").is_empty(), "{line}");
                    assert!(send.alert.is_none(), "{line}");
                    let reply = send.managers.expect("the bypass commits the add");
                    assert_eq!(reply.invoice, invoice, "{line}");
                    assert_eq!(reply.managers, vec![manager, added], "{line}");
                    assert_eq!(gate.managers(), vec![manager, added], "{line}");
                    continue;
                }
                // The alert: the pin's sends are exactly the send's alert.
                let send_alerts: Vec<String> = send.alert.into_iter().collect();
                assert_eq!(bracketed(result, "alerts"), send_alerts, "{line}");
                // The list reply: one entry, the echoed invoice, code 8 and
                // the committed ids — or no entry at all.
                match &send.managers {
                    None => assert!(bracketed(result, "lists").is_empty(), "{line}"),
                    Some(reply) => {
                        let pin_lists = bracketed(result, "lists");
                        assert_eq!(pin_lists.len(), 1, "{line}");
                        let entry = &pin_lists[0];
                        let (invoice_part, rest) = entry
                            .split_once(" code=")
                            .unwrap_or_else(|| panic!("{line}"));
                        assert_eq!(invoice_part, format!("invoice={invoice}"), "{line}");
                        let (code, rest) =
                            rest.split_once(" ids=").unwrap_or_else(|| panic!("{line}"));
                        assert_eq!(code, "8", "{line}");
                        let ids_part = rest
                            .rsplit_once(" estate=")
                            .unwrap_or_else(|| panic!("{line}"))
                            .0;
                        assert_eq!(ids(ids_part), reply.managers, "{line}");
                    }
                }
                // The stored settings: the flush writes the committed list
                // when the delta changed one and nothing when it did not —
                // the recording is what the P2.0e4.w4 store swap arrives
                // against.
                match &send.managers {
                    Some(reply) => assert_eq!(
                        bracketed(result, "stored"),
                        vec![format!("managers={}", joined(&reply.managers))],
                        "{line}"
                    ),
                    None => assert!(bracketed(result, "stored").is_empty(), "{line}"),
                }
                // The live list after the call.
                assert_eq!(
                    gate.managers(),
                    ids(result.rsplit_once("managers=").unwrap().1),
                    "{line}"
                );
            }
        }
        // Three worlds against the eleven owner cases and the four actor
        // cases, and three worlds against the four actors at the two doors.
        assert_eq!(delta_rows, 45, "the fixture's delta rows");
        assert_eq!(gate_rows, 24, "the fixture's gate rows");
    }
}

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
// The check order, the four error texts and the two sleeps of [`checked`] are
// ported from Source/Phlox.ScriptEngine/LSLSystemAPI.cs, which carries a
// second notice:
//
// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
// Copyright (c) 2015, InWorldz Halcyon Developers
//
// under the same BSD-3-Clause terms (see licenses/Halcyon.txt and
// licenses/OpenSimulator-BSD-3-Clause.txt).
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//     (llRezObject 6403–6404, llRezAtRoot 6406–6407, RezObjectInternal
//      6409–6446, RezChecked 6456–6497, OwnerBlockedFromRezzing 6523–6524,
//      RezRotationIsNaN 6530–6535, FindInventoryItem 19519–19527,
//      ScriptSleep 241–250, ShoutError 658–662)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (RezObject 3336–3341 and 3343–3480, the eleven-parameter overload the
//      Phlox call at 6485–6488 matches)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs
//     (GetRezReadySceneObjects 1239–1326, CreateScriptInstances 369–387)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Permissions.cs
//     (CanRezObject 251–262, BypassPermissions 222–234,
//      PropagatePermissions 236–248)
//   Source/OpenSim.Region.Framework/Scenes/SceneGraph.cs
//     (AddNewSceneObject 400–423)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (ClearPartAttachmentData 476–490, UpdateGroupRotationR 5973–5976,
//      DieAtVoidEdge 826–836)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (UpdateRotation 5188–5199)
//   Source/OpenSim.Framework/Util.cs (GetDistanceTo 281–283)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Rez an object out of a prim's task inventory (Q450d, P4.G6.4d): the
//! `fromTaskID` non-zero path of `Scene.RezObject`, which is what
//! `llRezObject` and `llRezAtRoot` reach through `RezChecked`. Q73
//! ([`crate::inventory_rez`]) ported the agent's own-inventory half of the
//! same packet path; this is the script half, and the two differ exactly where
//! the row names: the item is read from the **prim's** task inventory, a
//! no-copy one leaves it **before** placement (`Scene.Inventory.cs`
//! 3364–3368) rather than after it through `DoPostRezWhenFromItem`, the rezzer
//! is the source part (3422–3426), `DieAtVoidEdge` follows
//! `ScriptRezzedObjectsDieAtEdge` (3448–3449), and the group's scripts start
//! with the call's parameter (3472).
//!
//! This module is the plan and nothing else. [`crate::TerrainFrame`] owns the
//! call that runs it and the stored-scene writes and the viewer offer it
//! reports; the region's script-rez worker owns the one read the frame thread
//! cannot make, the object asset (D39).
//!
//! One seam is left open on purpose and is named in docs/found/Q450d.md and in
//! that row's READY block: **the scripts of a rezzed object do not start.** The
//! pin's `group.CreateScriptInstances(param, true, DefaultScriptEngine, 3)`
//! (3472) is Q450b's. [`RezScriptItem`] is what it would start and
//! [`ScriptRezAnswer::start_parameter`] the parameter it would hand them.
//!
//! The second seam this module used to name is closed: the `object_rez` post
//! Q450c owns is made. `TerrainFrame::script_rez` offers one to every script of
//! the calling prim per rezzed group, in the order the call rezzed them, each
//! carrying that group's root key — the pin's `PostObjectRez` (6418–6423) and
//! its `OfferToOtherEngines` call inside it (3101–3127), the second of which
//! has no counterpart here because Ferroan starts no YEngine script (D125).
//! [`ScriptRezAnswer::roots`] carries the keys those posts hold.
//!
//! The LSL functions are not bound here: Q450 binds `llRezObject`,
//! `llRezAtRoot`, `llRezObjectWithParams` and `llGodLikeRezObject` onto this
//! call. `llRezObjectWithParams`'s `REZ_*` rule list (`LSLSystemAPI.cs`
//! 21270–21360) and the start string it stores at 6437 are its own, and
//! [`ScriptRezAnswer::start_parameter`] carries only the integer the two
//! plain calls pass.
//!
//! The pin's first check, `OwnerBlockedFromRezzing()` (6458–6462,
//! 6523–6524), asks the core's `IBlockedOwnerModule` and refuses a blocked
//! owner silently with [`SLEEP_MS`]. Ferroan registers no such module, so the
//! request answers null and the expression is false: the unblocked branch is
//! this row's answer, as docs/plans/PHASE4-FUNCTIONS-STAGE2.md section 1 rules
//! for a module a row names and none supplies. A Phase 5 row that supplies the
//! module adds the branch and its sleep.

use ferroan_diag::{Kind, REGION_SCRIPT_REZ_ITEM_BYTES, refuse};
use ferroan_scripting::{MAX_STRING_LEN, SceneOwner};
use ferroan_types::{PERM_COPY, PERM_SLAM};
use uuid::Uuid;

use crate::inventory_rez::{
    ITEM_FLAG_OVERWRITE_EVERYONE, ITEM_FLAG_OVERWRITE_GROUP, ITEM_FLAG_OVERWRITE_NEXT_OWNER,
    RezAsset, apply_next_owner_permissions, change_inventory_owner, objects_to_rez, reset_ids,
    set_absolute_position, set_group, trim_permissions,
};
use crate::objects::InventoryItem;
use crate::{ObjectGroup, ObjectPart};

/// `Util.GetDistanceTo(pos, m_host.AbsolutePosition) > 10f`
/// (`LSLSystemAPI.cs` 6466).
pub const DISTANCE_LIMIT: f32 = 10.0;

/// The `ScriptSleep(100)` the pin leaves on three of its answers
/// (`LSLSystemAPI.cs` 241–250, 6460, 6476 and 6496): a blocked owner, a
/// missing item and a successful rez. Every other answer costs it nothing.
pub const SLEEP_MS: u64 = 100;

/// `RezRotationIsNaN`'s text (`LSLSystemAPI.cs` 6533).
pub const ERROR_INVALID_POSITION: &str = "Unable to create requested object. Position is invalid.";

/// The 10 m rule's text (`LSLSystemAPI.cs` 6468).
pub const ERROR_DISTANCE: &str =
    "Unable to create requested object. Position exceeds 10m distance limit.";

/// `PCode.Primitive`. `ClearPartAttachmentData` zeroes every part's shape
/// state only for it, and not for a tree (`SceneObjectGroup.cs` 476–490), the
/// same test [`crate::inventory_rez`]'s placement loop runs.
const PCODE_PRIM: u8 = 9;

/// Why a script rez answered what it did. Each variant names the line that
/// produces it; [`Refusal::error`] gives the text the pin shouts on
/// DEBUG_CHANNEL 2147483647 (`ShoutError` 658–662) or `None` where it is
/// silent, and [`Refusal::sleep_ms`] the delay `ScriptSleep` leaves on the
/// call's return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// `RezRotationIsNaN` (6463, 6530–6535): a NaN component in the
    /// rotation. It runs before the distance rule and is silent about the
    /// position.
    InvalidRotation,
    /// The 10 m rule (6466–6469): the position is more than
    /// [`DISTANCE_LIMIT`] from the calling part's absolute position.
    Distance,
    /// `FindInventoryItem` answered null (6472–6477): the prim's task
    /// inventory holds no item of that name. The one refusal that sleeps.
    ItemNotFound,
    /// The item is not an `AssetType.Object` (6479–6482).
    NotAnObject,
    /// `World.RezObject` answered null or empty (6490–6495): the asset is
    /// missing or empty, the document does not read as one object,
    /// `CanRezObject` refused, or the scene cannot hold what the asset
    /// describes. The item stays.
    RezFailed,
    /// **Ferroan's own, not the pin's.** The region's script-rez queue is full
    /// or closed, so the asset was never read and nothing can be rezzed. The
    /// pin has no queue: `RezObject` runs to completion on the calling
    /// thread. Reported through [`ferroan_diag::REGION_SCRIPT_REZ_JOBS`]; the
    /// item stays and the call carries no roots.
    JobQueue,
}

impl Refusal {
    /// The text the pin shouts for this refusal, and `None` where it is
    /// silent. `item` is the call's own inventory name, `group` the calling
    /// prim's group name and `position` the requested one; the last two are
    /// quoted only by [`Refusal::RezFailed`].
    pub fn error(self, item: &str, group: &str, position: [f32; 3]) -> Option<String> {
        match self {
            Self::InvalidRotation => Some(ERROR_INVALID_POSITION.to_owned()),
            Self::Distance => Some(ERROR_DISTANCE.to_owned()),
            Self::ItemNotFound => Some(format!(
                "Unable to create requested object. Inventory item '{item}' not found."
            )),
            Self::NotAnObject => Some(format!(
                "Unable to create requested object. Inventory item '{item}' is something other than an object."
            )),
            Self::RezFailed => Some(format!(
                // 6492–6493 join `spos` with a bare comma, so the position
                // reads `<12,14,0>` and not `<12, 14, 0>`.
                "Object '{group}' is unable to create object '{item}' at <{},{},{}>. The object failed to rez",
                round_coord(position[0]),
                round_coord(position[1]),
                round_coord(position[2]),
            )),
            Self::JobQueue => None,
        }
    }

    /// The `ScriptSleep(100)` the pin leaves on this refusal
    /// (`LSLSystemAPI.cs` 6456–6497). The missing item is the only refusal
    /// that sleeps; the blocked owner's silent refusal at 6460 does too, and
    /// that branch is unreachable here (the module doc).
    pub fn sleep_ms(self) -> u64 {
        match self {
            Self::ItemNotFound => SLEEP_MS,
            Self::InvalidRotation
            | Self::Distance
            | Self::NotAnObject
            | Self::RezFailed
            | Self::JobQueue => 0,
        }
    }
}

/// `(int)Math.Round(pos.X)` of the failure text (`LSLSystemAPI.cs` 6492).
/// `Math.Round(double)` sends a midpoint to the even integer and the cast then
/// truncates toward zero. Rust's `as i32` saturates where C#'s unchecked cast
/// is undefined, and a region coordinate reaches neither edge.
fn round_coord(value: f32) -> i32 {
    f64::from(value).round_ties_even() as i32
}

/// One `llRezObject` or `llRezAtRoot` call, as the frame's internal request.
/// `caller` is the pin's `m_host`: the part the calling script lives in, by
/// UUID for a region-start session and by local id for a rezzed script's —
/// the two a [`SceneOwner`] already names.
#[derive(Clone, Debug)]
pub struct ScriptRezRequest {
    /// The part that calls. A part the scene does not hold is the pin's null
    /// host (6464) and answers [`Refusal::RezFailed`].
    pub caller: SceneOwner,
    /// The inventory item's name, compared against the part's task inventory
    /// as `FindInventoryItem` does (`LSLSystemAPI.cs` 19519–19527).
    pub item: String,
    /// `pos`, the rez position in region coordinates.
    pub position: [f32; 3],
    /// `vel`, applied as an impulse to a physical root and nowhere else
    /// (`SceneGraph.cs` 415–420).
    pub velocity: [f32; 3],
    /// `rot`, never null on the LSL path: both calls hand the engine's own
    /// quaternion through (6403–6407, 6485–6488).
    pub rotation: [f32; 4],
    /// `param`, the start parameter `CreateScriptInstances` would hand the
    /// rezzed object's scripts (3472).
    pub parameter: i32,
    /// `atRoot`: `llRezAtRoot`'s true. It moves the position only for a group
    /// of more than one prim (3376–3420), which the scene cannot add after
    /// startup, so it changes nothing here and is carried for the binding's
    /// shape.
    pub at_root: bool,
}

/// The task-inventory item the rez reads, as `FindInventoryItem` returned it:
/// the snapshot the pin carries through `GetRezReadySceneObjects` and the
/// placement, and every field this row reads off `TaskInventoryItem`.
#[derive(Clone, Debug)]
pub struct RezSourceItem {
    /// `TaskInventoryItem.ItemID`, the id the no-copy removal takes.
    pub id: Uuid,
    /// `TaskInventoryItem.AssetID`, the object asset the rez reads.
    pub asset_id: Uuid,
    /// `TaskInventoryItem.Name`, which renames the rezzed root (1277).
    pub name: String,
    /// `TaskInventoryItem.Description`, which renames the rezzed root (1278).
    pub description: String,
    /// `CurrentPermissions`: the no-copy test at 3366 and the slam test at
    /// 1284.
    pub current_permissions: u32,
    /// `NextPermissions`, under `ObjectOverwriteNextOwner`.
    pub next_permissions: u32,
    /// `EveryonePermissions`, under `ObjectOverwriteEveryone`.
    pub everyone_permissions: u32,
    /// `GroupPermissions`, under `ObjectOverwriteGroup`.
    pub group_permissions: u32,
    /// `Flags`: the slam bit at 1284 and the three overwrite bits.
    pub flags: u32,
}

impl RezSourceItem {
    /// `(item.CurrentPermissions & (uint)PermissionMask.Copy) == 0` (3366).
    fn no_copy(&self) -> bool {
        self.current_permissions & PERM_COPY == 0
    }

    /// `(item.CurrentPermissions & PermissionMask.Slam) != 0 || (item.Flags &
    /// InventoryItemFlags.ObjectSlamPerm) != 0` (1284).
    fn slam(&self) -> bool {
        self.current_permissions & PERM_SLAM != 0
            || self.flags & crate::take::ITEM_FLAG_SLAM_PERM != 0
    }
}

/// One script item of a rezzed group, as `CreateScriptInstances`
/// (`SceneObjectPartInventory.cs` 369–387) would start it: every item the
/// inventory holds in its script map, each handed the same start parameter.
/// **Q450b owns starting them.** This row names what it would start.
#[derive(Clone, Debug)]
pub struct RezScriptItem {
    /// The part that stores it.
    pub part: Uuid,
    /// `TaskInventoryItem.ItemID`.
    pub item: Uuid,
    /// `TaskInventoryItem.Name`.
    pub name: String,
    /// `TaskInventoryItem.AssetID`, the script source the region fetches.
    pub asset_id: Uuid,
    /// `TaskInventoryItem.ScriptRunning`, the running flag a start reads.
    pub running: bool,
}

/// What one call answered. `roots` is the pin's `result`:
/// `RezObjectInternal` keeps the **last** rezzed group's root key
/// (6439–6445) and posts `object_rez` once per group with it, so a successful
/// one-part rez carries exactly one and a refused one carries none.
#[derive(Clone, Debug)]
pub struct ScriptRezAnswer {
    /// Every rezzed group's root uuid, in the pin's order. Empty on a refusal.
    pub roots: Vec<Uuid>,
    /// Why the call answered what it did, and `None` on success.
    pub refusal: Option<Refusal>,
    /// The text the pin shouts for that refusal on DEBUG_CHANNEL 2147483647,
    /// and `None` where it is silent.
    pub error: Option<String>,
    /// The `ScriptSleep(100)` the pin leaves on the call's return:
    /// [`SLEEP_MS`] on a missing item and on a success, 0 on every other.
    pub sleep_ms: u64,
    /// `Scene.RezObject` 3364–3368 took the item out of the prim's inventory
    /// before placing anything. The stored-scene write is the frame's.
    pub consumed: bool,
    /// The no-copy item's id, when [`ScriptRezAnswer::consumed`] is true.
    pub consumed_id: Option<Uuid>,
    /// **Q450b's seam**: every script item of every placed group, group
    /// order then inventory order. Nothing starts them on this row.
    pub scripts: Vec<RezScriptItem>,
    /// **Q450b's seam**: the start parameter `CreateScriptInstances(param, …)`
    /// receives (3472), the integer Q508's `llGetStartParameter` would read
    /// back.
    pub start_parameter: i32,
}

impl ScriptRezAnswer {
    /// The region's script-rez queue refused the job: Ferroan's own refusal,
    /// silent, with no roots and nothing consumed.
    pub fn job_queue() -> Self {
        Self {
            roots: Vec::new(),
            refusal: Some(Refusal::JobQueue),
            error: None,
            sleep_ms: 0,
            consumed: false,
            consumed_id: None,
            scripts: Vec::new(),
            start_parameter: 0,
        }
    }

    pub(crate) fn refused(refusal: Refusal, item: &str, group: &str, position: [f32; 3]) -> Self {
        let error = refusal.error(item, group, position);
        let sleep_ms = refusal.sleep_ms();
        Self {
            roots: Vec::new(),
            refusal: Some(refusal),
            error,
            sleep_ms,
            consumed: false,
            consumed_id: None,
            scripts: Vec::new(),
            start_parameter: 0,
        }
    }

    /// Whether the call rezzed anything.
    pub fn rezzed(&self) -> bool {
        !self.roots.is_empty()
    }
}

/// What [`checked`] left for the region's worker. The asset is the one thing
/// the frame thread cannot read (D39), so a call that reaches it is a job.
#[derive(Clone, Debug)]
pub struct RezJob {
    /// The part that called, re-resolved on the frame thread when the asset
    /// comes back.
    pub caller: SceneOwner,
    /// The calling part's own uuid: `sourcePart.UUID`, the `RezzerID` a script
    /// rez stamps (3422–3426).
    pub source_part: Uuid,
    /// The item the lookup resolved. The pin carries the one
    /// `TaskInventoryItem` it found and never re-reads it, so the snapshot is
    /// the faithful copy; the frame re-resolves the *part*, and a part that
    /// left the scene in the queue's window answers [`Refusal::RezFailed`].
    pub item: RezSourceItem,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub rotation: [f32; 4],
    pub parameter: i32,
    pub at_root: bool,
    /// `m_host.OwnerID`, the `newowner` the call passes (6487).
    pub owner: Uuid,
    /// `m_host.GroupID`, the `newgroup` the call passes (6487).
    pub group: Uuid,
    /// `m_host.ParentGroup.Name`, quoted by the failure text (6493): the name of
    /// the calling part's **root**, `SceneObjectGroup.Name` being `RootPart.Name`
    /// (`SceneObjectGroup.cs` 590–598). For a one-part group that is the part's
    /// own name, and for a script in a linkset child it is the root's.
    pub group_name: String,
    /// `Permissions.BypassPermissions()` (`Scene.Permissions.cs` 222–234).
    /// **True with no handler subscribed**, which is the module-less answer and
    /// not a production one: `PermissionsModule` answers its own configured
    /// value (692–695), and under a bypass a no-copy item is never consumed.
    pub bypass: bool,
    /// `Permissions.PropagatePermissions()` (236–248). True with no handler;
    /// the module answers `m_propagatePermissions` and false under a bypass
    /// (684–690).
    pub propagate: bool,
    /// `Scene.ScriptRezzedObjectsDieAtEdge` (`Scene.cs` 269, 1172), read from
    /// `[EntityTransfer]` and false in the shipped ini
    /// (`RegionServerDefaults.ini` 1023). Ferroan reads no `[EntityTransfer]`
    /// section, so the frame's own default is the pin's.
    pub die_at_edge: bool,
}

/// What [`checked`] answered: either a final refusal or a job.
#[derive(Clone, Debug)]
pub enum Stage {
    /// `RezChecked` refused before the asset was read. The answer is final and
    /// the item stays.
    Refused(ScriptRezAnswer),
    /// Every check that reads no asset passed. The region's worker fetches
    /// [`RezJob::item`]'s asset id and hands it to [`plan`].
    Job(RezJob),
}

/// The scene's two permission answers and its edge rule, the three the plan
/// reads that the job does not carry. [`Scene::Permissions`] answers all three
/// from handlers, and Ferroan's stored scene carries the two a region sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RezConfig {
    /// `Permissions.BypassPermissions()`.
    pub bypass: bool,
    /// `Permissions.PropagatePermissions()`.
    pub propagate: bool,
    /// `Scene.ScriptRezzedObjectsDieAtEdge`.
    pub die_at_edge: bool,
}

/// `RezChecked`'s six checks in the pin's order (`LSLSystemAPI.cs` 6456–6483),
/// the ones that read no asset. `host` is the resolved calling part,
/// `root_rotation` its group's root part rotation, `source` the part's own
/// uuid, `group_name` the root part's name and `config` the scene's three
/// answers.
///
/// `group_name` is the caller's **root's** name and not the calling part's:
/// 6493 quotes `m_host.ParentGroup.Name`, and `SceneObjectGroup.Name` is
/// `RootPart.Name` (`SceneObjectGroup.cs` 590–598, whose own comment says the
/// name of an object grouping is always the same as its root part). The two
/// differ for a script living in a linkset child, and the frame resolves the
/// root the same way it resolves the rotation above.
///
/// A host the scene does not hold is the pin's null host (6464): the answer is
/// [`Refusal::RezFailed`] with the empty group name, which is what the pin's
/// null produces once `RezChecked` formats its text — a null host never
/// reaches 6493, so this row's null-host answer carries no text and the caller
/// reads the refusal alone. **Divergence recorded**: the pin returns null
/// silently at 6464 and shouts nothing, so [`Refusal::error`] is `None` for it
/// and [`Refusal::RezFailed`]'s text belongs to the 6490–6495 case alone. The
/// two share a variant because the pin shares an observable: a null `rezzed`.
pub fn checked(
    request: &ScriptRezRequest,
    host: Option<&ObjectPart>,
    root_rotation: [f32; 4],
    group_name: &str,
    source: Uuid,
    config: RezConfig,
) -> Stage {
    // `RezRotationIsNaN(rot)` (6463, 6530–6535) runs before the null-host
    // check at 6464, and reads no host: a script whose prim is gone still
    // shouts the invalid-position text for a NaN rotation. The order is the
    // pin's, so a NaN rotation answered against a null host says the same
    // thing the pin says.
    if request.rotation.iter().any(|component| component.is_nan()) {
        return Stage::Refused(ScriptRezAnswer::refused(
            Refusal::InvalidRotation,
            &request.item,
            "",
            request.position,
        ));
    }
    let Some(host) = host else {
        // `m_host == null || World == null` (6464): null, silently. The pin
        // never reaches 6493 from here, so the answer carries no text and the
        // caller reads the refusal alone.
        return Stage::Refused(ScriptRezAnswer {
            roots: Vec::new(),
            refusal: Some(Refusal::RezFailed),
            error: None,
            sleep_ms: 0,
            consumed: false,
            consumed_id: None,
            scripts: Vec::new(),
            start_parameter: 0,
        });
    };
    // `Util.GetDistanceTo(pos, m_host.AbsolutePosition)` (6466–6469). A part's
    // absolute position is its group's for a root part and the group's plus its
    // rotated offset for a child (`SceneObjectPart.cs` 1367–1374), and
    // `GroupPosition` reports the root's group position for every part of a
    // group (873–895), which is what Ferroan stores in each part's
    // `group_position`. The caller supplies the root's rotation, the only pose
    // a part alone does not carry.
    let absolute = if host.parent_id == 0 {
        host.group_position
    } else {
        let turned = crate::motion::rotate_by_quat(host.offset, root_rotation);
        [
            host.group_position[0] + turned[0],
            host.group_position[1] + turned[1],
            host.group_position[2] + turned[2],
        ]
    };
    if distance_to(request.position, absolute) > DISTANCE_LIMIT {
        return Stage::Refused(ScriptRezAnswer::refused(
            Refusal::Distance,
            &request.item,
            "",
            request.position,
        ));
    }
    // The item name is the one text a caller supplies and the job copies, so
    // it is bounded before the copy
    // (`docs/limits/region.script-rez-item-bytes.md`). Past it the answer
    // is the lookup's miss: no task-inventory row the pin's own column can
    // hold carries a name that long, and 4096 is the engine's ceiling on one
    // LSL string (`MAX_STRING_LEN`), so no LSL caller reaches it.
    if request.item.len() as u64 > ITEM_NAME_BYTES {
        refuse(
            REGION_SCRIPT_REZ_ITEM_BYTES,
            Kind::Hard,
            ITEM_NAME_BYTES,
            request.item.len() as u64,
            "script rez",
        );
        return Stage::Refused(ScriptRezAnswer::refused(
            Refusal::ItemNotFound,
            "",
            "",
            request.position,
        ));
    }
    let Some(item) = find_inventory_item(&host.items, &request.item) else {
        return Stage::Refused(ScriptRezAnswer::refused(
            Refusal::ItemNotFound,
            &request.item,
            "",
            request.position,
        ));
    };
    if item.asset_type != crate::take::ASSET_TYPE_OBJECT {
        return Stage::Refused(ScriptRezAnswer::refused(
            Refusal::NotAnObject,
            &request.item,
            "",
            request.position,
        ));
    }
    Stage::Job(RezJob {
        caller: request.caller,
        source_part: source,
        item: RezSourceItem {
            id: item.item_id,
            asset_id: item.asset_id,
            name: item.name.clone(),
            description: item.description.clone(),
            current_permissions: item.current_permissions,
            next_permissions: item.next_permissions,
            everyone_permissions: item.everyone_permissions,
            group_permissions: item.group_permissions,
            flags: item.flags,
        },
        position: request.position,
        velocity: request.velocity,
        rotation: request.rotation,
        parameter: request.parameter,
        at_root: request.at_root,
        owner: host.owner_id,
        group: host.group_id,
        group_name: group_name.to_owned(),
        bypass: config.bypass,
        propagate: config.propagate,
        die_at_edge: config.die_at_edge,
    })
}

/// The bytes one call's inventory item name may carry
/// (`docs/limits/region.script-rez-item-bytes.md`): the engine's own ceiling
/// on one LSL string, [`MAX_STRING_LEN`]. The pin caps nothing here.
pub const ITEM_NAME_BYTES: u64 = MAX_STRING_LEN as u64;

/// `FindInventoryItem(name, -1)` (`LSLSystemAPI.cs` 19519–19527): the first
/// item whose name is equal, any type, under the inventory's read lock. The
/// pin walks a `Dictionary`'s values, whose enumeration order is the insertion
/// order while no key was removed; Ferroan's is a `Vec` in stored order. The
/// first match is the same item unless two share a name, and the pin's own map
/// cannot hold one key twice.
fn find_inventory_item<'a>(items: &'a [InventoryItem], name: &str) -> Option<&'a InventoryItem> {
    items.iter().find(|item| item.name == name)
}

/// `Util.GetDistanceTo` (`Util.cs` 281–283) over OpenMetaverse's
/// `Vector3.Distance`: the f32 sum of the squared deltas, its square root
/// taken in the `double` the runtime widens to, and narrowed back as the
/// method's `double` return carries the f32.
fn distance_to(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    let squared = dx * dx + dy * dy + dz * dz;
    f64::from(squared).sqrt() as f32
}

/// The scene input the job does not carry: the parcel rule, which is the
/// region's and not the plan's to compute.
pub trait ScriptRezScene {
    /// `Permissions.CanRezObject(totalPrims, newowner, position)`
    /// (`Scene.Permissions.cs` 251–262). True with no handler subscribed; the
    /// region's handler is `PermissionsModule.CanRezObject` (1789–1820), the
    /// parcel rule.
    fn can_rez(&mut self, count: usize, owner: Uuid, position: [f32; 3]) -> bool;
}

/// One group ready for the scene: the placed group, the position
/// `AddNewSceneObject` takes and the rotation it applies.
#[derive(Clone, Debug)]
pub struct Placed {
    pub group: ObjectGroup,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
}

/// What [`plan`] produced, or `None` for the pin's null.
#[derive(Clone, Debug)]
pub struct Plan {
    /// The placed groups, in the pin's order. One entry on this row: the
    /// scene holds a post-startup object as one part.
    pub placed: Vec<Placed>,
    /// `Scene.RezObject` 3364–3368 took a no-copy item out of the prim before
    /// placing anything.
    pub consumed: bool,
    /// The id [`Plan::consumed`] names, for the frame's stored-scene write.
    pub consumed_id: Option<Uuid>,
    /// **Q450b's seam**: every script item of every placed group.
    pub scripts: Vec<RezScriptItem>,
}

/// `GetRezReadySceneObjects` (`SceneObjectPartInventory.cs` 1239–1326) then
/// `Scene.RezObject`'s per-group half (`Scene.Inventory.cs` 3357–3477), for
/// one item out of a prim's task inventory. `None` is the pin's null: the
/// asset is missing or empty, the document does not read as one object, or
/// `CanRezObject` refused.
///
/// Two refusals are Ferroan's and not the pin's, and both answer the pin's
/// null so the caller sees the failure text either way:
///
/// * A **coalesced or linked** asset. The pin walks `objlist` of any length
///   (3428–3477); the scene cannot add a linkset after startup, the same wall
///   [`crate::TerrainFrame::rez_inventory`] already reports for the agent
///   path, and the same count the region's object bound refuses.
/// * An **asset past the byte ceiling** [`crate::inventory_rez::objects_to_rez`]
///   refuses, which the pin has no ceiling for on this path.
///
/// The placement adjustment of 3376–3420 sits inside `if (totalPrims > 1)`, so
/// a single prim takes the position exactly as the call gave it and the
/// rotation exactly as `AddNewSceneObject` applies it (`SceneGraph.cs`
/// 403–408): the absolute position, then `UpdateGroupRotationR`, which for a
/// one-part group is the root's own rotation (`SceneObjectPart.cs`
/// 5188–5199).
///
/// The velocity is **not** stored. The pin applies it as an impulse to a
/// physical root actor and never writes `RootPart.Velocity` (415–420), and
/// this path has no actor, so a non-zero velocity on a physical rezzed object
/// is a seam the frame logs. A non-physical one takes no velocity at the pin
/// either, and the recording's cases are non-physical.
pub fn plan(job: &RezJob, asset: &RezAsset, scene: &mut impl ScriptRezScene) -> Option<Plan> {
    let data = match asset {
        RezAsset::Missing => return None,
        RezAsset::Data(data) if data.is_empty() => return None,
        RezAsset::Data(data) => data,
    };
    let objects = objects_to_rez(data);
    // A broken coalesced member throws in C# before any object or item
    // changes, and an oversized asset is Ferroan's own refusal the pin has no
    // ceiling for; both are the pin's null here, before the consumption.
    if objects.broken || objects.oversized {
        return None;
    }
    // `GetObjectsToRez` returns the single-object flag, and the coalesced
    // branch hands back a list the scene cannot hold after startup.
    if !objects.single || objects.groups.len() != 1 {
        return None;
    }
    let mut group = objects.groups.into_iter().next()?;
    if group.parts.len() != 1 {
        return None;
    }
    let count = group.parts.len();

    // `Permissions.CanRezObject(totalPrims, newowner, pos)` (3361). The
    // region's answer folds the object bound in as a refusal and reports it
    // through `region.objects`, as the agent path's `FrameRez::can_rez` does.
    if !scene.can_rez(count, job.owner, job.position) {
        return None;
    }

    // The no-copy consumption (3364–3368), **before** any placement and out of
    // the prim's own inventory — not the agent path's
    // `DoPostRezWhenFromItem`, which runs after it.
    let consumed = !job.bypass && job.item.no_copy();
    let consumed_id = consumed.then_some(job.item.id);

    // `GetRezReadySceneObjects`'s per-group half (1265–1322).
    prepare(&mut group, job);

    // `Scene.RezObject`'s placement loop (3428–3477), one group. `fixrot` and
    // `netRot` belong to the multi-prim branch and stay unset, so `curpos` is
    // `pos + veclist[0]` and `veclist[0]` is zero for a single object
    // (`Scene.Inventory.cs` 3175).
    let root = group.parts.first_mut()?;
    if root.shape.state != 0 {
        // 3437–3441, read before `AddNewSceneObject` moves the position.
        root.attached_pos = root.group_position;
        root.shape.last_attach_point = root.shape.state;
    }
    reset_ids(&mut group);
    set_group(&mut group, job.group);
    // `RezzerID = sourcePart.UUID` for a script rez (3422–3426), and
    // `RezStringParameter = null` (3444): Phlox stores the start string after
    // the scene does, and only for `llRezObjectWithParams`'s `REZ_PARAM_STRING`
    // (6437).
    for part in &mut group.parts {
        part.rezzer_id = job.source_part;
    }
    group.rez_parameter = None;
    if job.die_at_edge {
        // 3446–3449, under `Scene.ScriptRezzedObjectsDieAtEdge`. **Divergence
        // recorded**: the pin sets `SceneObjectGroup.DieAtVoidEdge`
        // (`SceneObjectGroup.cs` 836), the group's own flag, and its comment at
        // 3446–3448 says the stored part flag is not it because that also acts
        // at a crossing into a neighbouring region. Ferroan's stored scene
        // carries one flag per part, the `DieAtEdge` column (`objects.rs`
        // 1019), and no group-level void edge, so the row writes that one:
        // `GetDieAtEdge` (`SceneObjectPart.cs` 2595–2602) reads either, so the
        // observable Ferroan reproduces is that the object dies at the edge,
        // and the crossing distinction is not reproduced. The recording holds
        // both flags for the pin, as `rez die-at-edge` and `rez void-edge`.
        if let Some(root) = group.parts.first_mut() {
            root.die_at_edge = true;
        }
    }
    let position = job.position;
    set_absolute_position(&mut group, position);
    // `UpdateGroupRotationR(rot)` (`SceneGraph.cs` 406–407).
    if let Some(root) = group.parts.first_mut() {
        root.rotation = job.rotation;
    }
    // `ClearPartAttachmentData` runs inside `AddNewSceneObject`, after the
    // pose (`SceneGraph.cs` 411–414), and zeroes every part's shape state for
    // a prim and not for a tree.
    if group
        .parts
        .first()
        .is_some_and(|root| root.shape.pcode == PCODE_PRIM)
    {
        for part in &mut group.parts {
            part.shape.state = 0;
        }
    }
    let scripts = script_items(&group);
    Some(Plan {
        placed: vec![Placed {
            group,
            position,
            rotation: job.rotation,
        }],
        consumed,
        consumed_id,
        scripts,
    })
}

/// `GetRezReadySceneObjects`'s preparation of one group
/// (`SceneObjectPartInventory.cs` 1265–1322), in its order.
fn prepare(group: &mut ObjectGroup, job: &RezJob) {
    // `ResetIDs` (1265): every part a random uuid and no local id, link
    // numbers kept, and every task item a random id parented to its part.
    reset_ids(group);
    // The rename (1275–1279): only for the first object of a coalescence, and
    // this row adds one group.
    if let Some(root) = group.parts.first_mut() {
        root.name = job.item.name.clone();
        root.description = job.item.description.clone();
    }
    // `SetGroup(NewGroup, null)` (1281).
    set_group(group, job.group);
    let slam = job.item.slam();
    let owner_differs = group
        .parts
        .first()
        .is_some_and(|root| root.owner_id != job.owner);
    // The propagate block (1284–1301): the three overwrite masks under their
    // flags, then the group's `ApplyNextOwnerPermissions`, which is every
    // part's.
    if (owner_differs || slam) && job.propagate {
        for part in &mut group.parts {
            overwrite_masks(part, &job.item);
        }
        for part in &mut group.parts {
            apply_next_owner_permissions(part);
        }
    }
    // The owner block (1303–1319), which applies the same three masks again.
    for part in &mut group.parts {
        if part.owner_id != job.owner {
            if part.group_id != part.owner_id {
                part.last_owner_id = part.owner_id;
            }
            part.owner_id = job.owner;
            change_inventory_owner(part, job.owner);
        }
        overwrite_masks(part, &job.item);
    }
    // `rootPart.TrimPermissions()` (1321). The pin ends with
    // `InvalidateDeepEffectivePerms` (1322), which has no Ferroan counterpart:
    // the effective masks are computed from these five, not stored.
    if let Some(root) = group.parts.first_mut() {
        trim_permissions(root);
    }
}

/// The three `InventoryItemFlags.ObjectOverwrite*` masks (1291–1296,
/// 1313–1318).
fn overwrite_masks(part: &mut ObjectPart, item: &RezSourceItem) {
    if item.flags & ITEM_FLAG_OVERWRITE_EVERYONE != 0 {
        part.everyone_mask = item.everyone_permissions;
    }
    if item.flags & ITEM_FLAG_OVERWRITE_NEXT_OWNER != 0 {
        part.next_owner_mask = item.next_permissions;
    }
    if item.flags & ITEM_FLAG_OVERWRITE_GROUP != 0 {
        part.group_mask = item.group_permissions;
    }
}

/// The group's script items, the map `CreateScriptInstances` walks
/// (`SceneObjectPartInventory.cs` 369–387). Ferroan's rule for "an item the
/// engine starts" is `InventoryType.LSL`, the one the region start offers
/// (`crate::region_start::INV_TYPE_LSL`, recorded from the pin at
/// `fixtures/region-start/start.txt`). **Q450b owns starting them.**
fn script_items(group: &ObjectGroup) -> Vec<RezScriptItem> {
    let mut out = Vec::new();
    for part in &group.parts {
        for item in &part.items {
            if item.inv_type != crate::INV_TYPE_LSL {
                continue;
            }
            out.push(RezScriptItem {
                part: part.uuid,
                item: item.item_id,
                name: item.name.clone(),
                asset_id: item.asset_id,
                running: item.running,
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    //! The row's own checks, against the pin's text and its order.
    //!
    //! [`checked`] is tested without an asset: its answers are the ones
    //! `RezChecked` gives before `Scene.RezObject` reads anything, and every
    //! text below is quoted from `LSLSystemAPI.cs` 6456–6497 at Pin10.
    //!
    //! [`plan`] is tested against assets the pin's own serializer wrote. The
    //! bytes come from `fixtures/rez/cases.json`, which `tools/rez-oracle`
    //! wrote from `SceneObjectSerializer.ToOriginalXmlFormat` at the same pin
    //! (Q73), and every test names the recorded case whose asset it reads:
    //! [`pin_asset`] the `took-single` case's plain `<SceneObjectGroup>`, the
    //! form `Scene.GetObjectsToRez` takes when the root is not a
    //! `CoalescedObject` (`Scene.Inventory.cs` 3156), which is the form
    //! `AssetHelpers.CreateAsset` stores (`AssetHelpers.cs` 102–109) and
    //! `TaskInventoryHelpers.AddSceneObject` puts in a prim's inventory; the
    //! refusals read the `took-coalesced`, `linked-single` and
    //! `corrupt-no-copy` cases. Naming the case rather than the SHA-256 key the
    //! oracle files an asset under keeps the test reading the document the C#
    //! region rezzed, and a case the fixture no longer holds fails the test
    //! rather than quietly testing some other shape.

    use super::*;
    use crate::inventory_rez::RezAsset;

    const ROT: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

    fn request(item: &str, position: [f32; 3]) -> ScriptRezRequest {
        ScriptRezRequest {
            caller: SceneOwner::Part(Uuid::from_u128(0x1111)),
            item: item.to_owned(),
            position,
            velocity: [0.0; 3],
            rotation: ROT,
            parameter: 7,
            at_root: false,
        }
    }

    fn config() -> RezConfig {
        RezConfig {
            bypass: true,
            propagate: true,
            die_at_edge: false,
        }
    }

    fn task_item(name: &str, asset_type: i32, current: u32) -> InventoryItem {
        InventoryItem {
            item_id: Uuid::from_u128(0x4501),
            parent_part_id: Uuid::nil(),
            asset_id: Uuid::from_u128(0x10),
            parent_id: Uuid::nil(),
            inv_type: crate::INV_TYPE_OBJECT,
            asset_type,
            name: name.to_owned(),
            description: String::new(),
            creation_date: 0,
            creator_id: String::new(),
            xml_creator_data: None,
            owner_id: Uuid::from_u128(0x2222),
            last_owner_id: Uuid::nil(),
            group_id: Uuid::nil(),
            next_permissions: current,
            current_permissions: current,
            base_permissions: current,
            everyone_permissions: 0,
            group_permissions: 0,
            flags: 0,
            experience_id: Uuid::nil(),
            running: false,
            perms_granter: Uuid::nil(),
            perms_mask: 0,
        }
    }

    fn host(items: Vec<InventoryItem>) -> ObjectPart {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(0x1111);
        part.name = PRIM_NAME.to_owned();
        part.items = items;
        part
    }

    const PRIM_NAME: &str = "Prim";

    fn object_item() -> InventoryItem {
        task_item("box", crate::take::ASSET_TYPE_OBJECT, PERM_COPY | 0x2 | 0x4)
    }

    /// `checked` on a one-item prim, the shape every case below starts from.
    fn admit(item: &str, position: [f32; 3]) -> Stage {
        let part = host(vec![object_item()]);
        checked(
            &request(item, position),
            Some(&part),
            ROT,
            PRIM_NAME,
            part.uuid,
            config(),
        )
    }

    #[test]
    fn a_host_the_scene_does_not_hold_answers_the_pins_null_without_text() {
        // 6464: `m_host == null || World == null` returns null and shouts
        // nothing, so the answer carries the refusal and no text.
        let Stage::Refused(answer) = checked(
            &request("box", [0.0; 3]),
            None,
            ROT,
            PRIM_NAME,
            Uuid::nil(),
            config(),
        ) else {
            panic!("a null host must not reach the asset");
        };
        assert_eq!(answer.refusal, Some(Refusal::RezFailed));
        assert_eq!(answer.error, None);
        assert_eq!(answer.sleep_ms, 0);
        assert!(!answer.rezzed());
    }

    #[test]
    fn a_nan_rotation_shouts_before_the_null_host_is_considered() {
        // The pin's order: `RezRotationIsNaN` at 6463 runs before the null
        // host at 6464, and reads no host. A NaN rotation answered against a
        // part the scene does not hold must say what the pin says.
        let mut request = request("box", [0.0; 3]);
        request.rotation = [f32::NAN, 0.0, 0.0, 1.0];
        let Stage::Refused(answer) = checked(&request, None, ROT, PRIM_NAME, Uuid::nil(), config())
        else {
            panic!("a NaN rotation must be refused");
        };
        assert_eq!(answer.refusal, Some(Refusal::InvalidRotation));
        // 6533: `RezRotationIsNaN` shouts this and no delay.
        assert_eq!(
            answer.error.as_deref(),
            Some("Unable to create requested object. Position is invalid.")
        );
        assert_eq!(answer.sleep_ms, 0);
    }

    #[test]
    fn a_position_past_ten_metres_is_refused_and_ten_metres_is_not() {
        // 6466–6469: `Util.GetDistanceTo(pos, m_host.AbsolutePosition) > 10f`.
        // The rule is strict, so exactly ten metres is admitted.
        let part = host(vec![object_item()]);
        let over = checked(
            &request("box", [10.0, 0.0, 0.0]),
            Some(&part),
            ROT,
            PRIM_NAME,
            part.uuid,
            config(),
        );
        assert!(
            matches!(over, Stage::Job(_)),
            "the rule at 6466 is `> 10f`, so exactly ten metres is admitted"
        );

        let beyond = checked(
            &request("box", [10.001, 0.0, 0.0]),
            Some(&part),
            ROT,
            PRIM_NAME,
            part.uuid,
            config(),
        );
        let Stage::Refused(answer) = beyond else {
            panic!("a position past the limit must be refused");
        };
        assert_eq!(answer.refusal, Some(Refusal::Distance));
        // 6468: the 10 m rule's own text.
        assert_eq!(
            answer.error.as_deref(),
            Some("Unable to create requested object. Position exceeds 10m distance limit.")
        );
        assert_eq!(answer.sleep_ms, 0);
    }

    #[test]
    fn a_child_part_measures_from_its_rotated_offset() {
        // `SceneObjectPart.AbsolutePosition` is the group position plus the
        // rotated offset for a child (1367–1374), and `GroupPosition` reports
        // the root's for every part (873–895). The rule therefore reads the
        // child's own pose, not the group's: a prim 10 m from the root but
        // inside the limit from the child is admitted, and the reverse is not.
        let mut part = host(vec![object_item()]);
        part.parent_id = 1;
        part.offset = [5.0, 0.0, 0.0];

        // A root-pose implementation measures 12 m and refuses; the child's own
        // pose is 7 m away and admits it.
        let inside = checked(
            &request("box", [12.0, 0.0, 0.0]),
            Some(&part),
            ROT,
            PRIM_NAME,
            part.uuid,
            config(),
        );
        assert!(
            matches!(inside, Stage::Job(_)),
            "7 m from the child's pose must be admitted"
        );

        let outside = checked(
            &request("box", [16.0, 0.0, 0.0]),
            Some(&part),
            ROT,
            PRIM_NAME,
            part.uuid,
            config(),
        );
        let Stage::Refused(answer) = outside else {
            panic!("11 m from the child's pose must be refused");
        };
        assert_eq!(answer.refusal, Some(Refusal::Distance));

        // The rotation turns the offset: a quarter turn about Z carries a
        // +5 m offset to the Y axis, so the same 12 m position is now 13 m away
        // and refused. Either handedness of the turn puts the child 13 m from
        // that position, so the case does not depend on the convention.
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let quarter = [0.0, 0.0, half, half];
        let turned = checked(
            &request("box", [12.0, 0.0, 0.0]),
            Some(&part),
            quarter,
            PRIM_NAME,
            part.uuid,
            config(),
        );
        assert!(
            matches!(turned, Stage::Refused(_)),
            "the offset must turn with the root's rotation"
        );
    }

    /// The bound and the lookups it answers, in one test: the readout is a
    /// process-wide counter, so two tests charging it race — the same reason
    /// the frame's own bound tests take their `before` and their delta together.
    #[test]
    fn the_item_name_bound_reports_past_the_ceiling_and_not_at_it() {
        // Ferroan's own bound (`docs/limits/region.script-rez-item-bytes.md`),
        // answered as the lookup's miss so the caller sees one text either way.
        let before = limit_hits(REGION_SCRIPT_REZ_ITEM_BYTES);

        // The documented value, so moving the constant leaves this red rather
        // than green: `docs/limits/region.script-rez-item-bytes.md` says
        // 4096 bytes, and the inputs below are built from the constant.
        assert_eq!(ITEM_NAME_BYTES, 4096);
        // The ceiling itself is not past the bound: a name of exactly
        // `ITEM_NAME_BYTES` bytes reaches the lookup and misses it.
        let exact = "x".repeat(ITEM_NAME_BYTES as usize);
        let Stage::Refused(answer) = admit(&exact, [0.0; 3]) else {
            panic!("a name the inventory does not hold must be refused");
        };
        assert_eq!(answer.refusal, Some(Refusal::ItemNotFound));
        assert_eq!(
            limit_hits(REGION_SCRIPT_REZ_ITEM_BYTES),
            before,
            "the ceiling itself is not past the bound"
        );

        // One byte past it reports here and answers the same miss.
        let long = "x".repeat(ITEM_NAME_BYTES as usize + 1);
        let Stage::Refused(answer) = admit(&long, [0.0; 3]) else {
            panic!("a name past the bound must be refused");
        };
        assert_eq!(answer.refusal, Some(Refusal::ItemNotFound));
        assert_eq!(
            answer.error.as_deref(),
            Some("Unable to create requested object. Inventory item '' not found.")
        );
        // 6476's `ScriptSleep(100)`, read as the number the C# says: an
        // expectation taken from `SLEEP_MS` would stay green if the constant
        // moved.
        assert_eq!(answer.sleep_ms, 100);
        assert_eq!(limit_hits(REGION_SCRIPT_REZ_ITEM_BYTES), before + 1);
    }

    #[test]
    fn a_missing_item_names_itself_and_sleeps() {
        // 6472–6477: the shout carries the call's own name, and this is the one
        // refusal that sleeps.
        let Stage::Refused(answer) = admit("nowhere", [0.0; 3]) else {
            panic!("a name the prim does not hold must be refused");
        };
        assert_eq!(answer.refusal, Some(Refusal::ItemNotFound));
        assert_eq!(
            answer.error.as_deref(),
            Some("Unable to create requested object. Inventory item 'nowhere' not found.")
        );
        assert_eq!(answer.sleep_ms, 100, "6476");
    }

    #[test]
    fn an_item_that_is_not_an_object_refuses_without_sleeping() {
        // 6479–6482. A notecard in the prim is the shape this reads.
        let part = host(vec![task_item("note", 7, PERM_COPY)]);
        let Stage::Refused(answer) = checked(
            &request("note", [0.0; 3]),
            Some(&part),
            ROT,
            PRIM_NAME,
            part.uuid,
            config(),
        ) else {
            panic!("an item that is not an object must be refused");
        };
        assert_eq!(answer.refusal, Some(Refusal::NotAnObject));
        assert_eq!(
            answer.error.as_deref(),
            Some(
                "Unable to create requested object. Inventory item 'note' is something other than an object."
            )
        );
        assert_eq!(answer.sleep_ms, 0);
    }

    #[test]
    fn the_first_name_match_is_the_one_the_pin_would_take() {
        // `FindInventoryItem(name, -1)` walks any type, so a notecard named
        // `box` ahead of the object answers the not-an-object refusal rather
        // than rezzing the object behind it.
        let part = host(vec![task_item("box", 7, PERM_COPY), object_item()]);
        let Stage::Refused(answer) = checked(
            &request("box", [0.0; 3]),
            Some(&part),
            ROT,
            PRIM_NAME,
            part.uuid,
            config(),
        ) else {
            panic!("the first match must be the one taken");
        };
        assert_eq!(answer.refusal, Some(Refusal::NotAnObject));
    }

    #[test]
    fn every_check_passing_yields_a_job_carrying_the_hosts_facts() {
        let mut part = host(vec![object_item()]);
        part.owner_id = Uuid::from_u128(0x2222);
        part.group_id = Uuid::from_u128(0x3333);
        let config = RezConfig {
            bypass: false,
            propagate: false,
            die_at_edge: true,
        };
        let Stage::Job(job) = checked(
            &request("box", [1.0, 2.0, 3.0]),
            Some(&part),
            ROT,
            PRIM_NAME,
            part.uuid,
            config,
        ) else {
            panic!("a check that passes must yield a job");
        };
        assert_eq!(job.source_part, part.uuid);
        assert_eq!(job.owner, part.owner_id, "m_host.OwnerID at 6487");
        assert_eq!(job.group, part.group_id, "m_host.GroupID at 6487");
        assert_eq!(job.group_name, part.name);
        assert_eq!(job.position, [1.0, 2.0, 3.0]);
        assert_eq!(job.parameter, 7);
        assert!(!job.bypass && !job.propagate && job.die_at_edge);
        assert_eq!(job.item.name, "box");
        assert_eq!(job.item.asset_id, Uuid::from_u128(0x10));
    }

    /// `ferroan_limit_hits_total{limit="<id>",action="refuse"}`.
    fn limit_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        for line in ferroan_diag::metrics().lines() {
            if let Some(rest) = line.strip_prefix(&prefix) {
                return rest.parse().expect("the counter is a number");
            }
        }
        0
    }

    struct Allow;

    impl ScriptRezScene for Allow {
        fn can_rez(&mut self, _count: usize, _owner: Uuid, _position: [f32; 3]) -> bool {
            true
        }
    }

    struct Refuse;

    impl ScriptRezScene for Refuse {
        fn can_rez(&mut self, _count: usize, _owner: Uuid, _position: [f32; 3]) -> bool {
            false
        }
    }

    /// The bytes Q73's oracle recorded for one of its cases: the `xml` the
    /// pinned code wrote, with the NUL `Utils.StringToBytes` terminates it with
    /// when the recording flags one, so the plan reads exactly what
    /// `Utils.BytesToString` inside `GetObjectsToRez` reads on the C# side. The
    /// case is named rather than the SHA-256 key the asset is filed under.
    fn recorded_asset_bytes(name: &str) -> Vec<u8> {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/rez/cases.json"))
                .expect("the rez fixture is JSON");
        let recorded = fixture["cases"]
            .as_array()
            .expect("the fixture holds a case list")
            .iter()
            .find(|entry| entry["input"]["name"].as_str() == Some(name))
            .unwrap_or_else(|| panic!("the fixture holds no {name} case"));
        let key = recorded["expected"]["asset"]
            .as_str()
            .unwrap_or_else(|| panic!("{name} recorded no asset key"));
        let asset = &fixture["assets"][key];
        let mut data = asset["xml"]
            .as_str()
            .unwrap_or_else(|| panic!("{key}: the asset holds no xml"))
            .to_owned()
            .into_bytes();
        if asset["nul"].as_bool().expect("the asset's nul flag") {
            data.push(0);
        }
        data
    }

    /// The asset [`recorded_asset_bytes`] names, as [`plan`] takes it.
    fn recorded_asset(name: &str) -> RezAsset {
        RezAsset::Data(recorded_asset_bytes(name))
    }

    /// The pin's plain object document, from Q73's fixture: the asset the
    /// `took-single` case's C# rez read.
    fn pin_asset() -> RezAsset {
        recorded_asset("took-single")
    }

    fn job_for(item: RezSourceItem) -> RezJob {
        RezJob {
            caller: SceneOwner::Part(Uuid::from_u128(0x1111)),
            source_part: Uuid::from_u128(0x1111),
            item,
            position: [1.0, 2.0, 3.0],
            velocity: [0.0; 3],
            rotation: ROT,
            parameter: 7,
            at_root: false,
            owner: Uuid::from_u128(0x2222),
            group: Uuid::from_u128(0x3333),
            group_name: PRIM_NAME.to_owned(),
            bypass: true,
            propagate: true,
            die_at_edge: false,
        }
    }

    #[test]
    fn a_missing_asset_is_the_pins_null() {
        // `AssetService.Get` answering null, an outage included
        // (LocalAssetServiceConnector.cs 139–163), makes
        // `GetRezReadySceneObjects` return false at 1243–1254 and `RezObject`
        // return null at 3355, which `RezChecked` 6490–6495 turns into the
        // failure text. The plan answers the null.
        assert!(plan(&job_for(source_item()), &RezAsset::Missing, &mut Allow).is_none());
        assert!(
            plan(
                &job_for(source_item()),
                &RezAsset::Data(Vec::new()),
                &mut Allow
            )
            .is_none(),
            "an empty document is the pin's null too"
        );
    }

    /// Divergence 2 ([docs/found/Q450d.md](../../../docs/found/Q450d.md)), the
    /// coalesced half: the pin walks `objlist` of any length and rezzes the
    /// whole set (`Scene.RezObject` 3428–3477), and this path answers the pin's
    /// null instead because the scene cannot add a linkset after startup — the
    /// wall Q73's agent path reports for the same document.
    ///
    /// The asset is the one the `took-coalesced` case's C# rez read: a
    /// `CoalescedObject` root over two member wrappers of one part each, the
    /// form the pin writes only when the take held more than one object
    /// (`InventoryAccessModule.cs` 555–556) and reads as not-single with one
    /// group per wrapper (`Scene.Inventory.cs` 3156, 3193–3207). Both terms of
    /// the guard refuse it, so what the test kills is the guard as a whole:
    /// deleted, `plan` takes the first member and places it as a fresh single
    /// root, and the assertion goes red.
    #[test]
    fn a_coalesced_asset_is_the_pins_null() {
        let data = recorded_asset_bytes("took-coalesced");
        let objects = objects_to_rez(&data);
        assert!(
            !objects.single,
            "3156: a coalesced root reads as not single"
        );
        assert_eq!(objects.groups.len(), 2, "the pin rezzes both members");
        assert!(
            plan(&job_for(source_item()), &RezAsset::Data(data), &mut Allow).is_none(),
            "divergence 2: the scene cannot hold a coalesced asset"
        );
    }

    /// The same refusal for a linked asset, the multi-part half: one
    /// `<SceneObjectGroup>` over two parts, the asset the `linked-single` case's
    /// C# rez read and the shape Q73's README names as the one Ferroan's scene
    /// cannot hold yet.
    ///
    /// `objects_to_rez` reads it as single with one group of two parts, so the
    /// group-count guard passes and only `group.parts.len() != 1` refuses it.
    /// Deleted, `plan` places the root and silently drops the child, which is
    /// the fresh single root the review's finding names, and the assertion goes
    /// red.
    #[test]
    fn a_linked_asset_is_the_pins_null() {
        let data = recorded_asset_bytes("linked-single");
        let objects = objects_to_rez(&data);
        assert!(objects.single, "a plain root reads as single");
        assert_eq!(objects.groups.len(), 1, "one group, not a coalescence");
        assert_eq!(
            objects.groups[0].parts.len(),
            2,
            "the recording's linked case holds two parts"
        );
        assert!(
            plan(&job_for(source_item()), &RezAsset::Data(data), &mut Allow).is_none(),
            "divergence 2: the scene cannot add a linkset after startup"
        );
    }

    /// The `broken` half of the first refusal: a coalesced member whose offset
    /// does not parse. C# reads the member into `objlist` and not into
    /// `veclist`, because `Convert.ToSingle` throws at `Scene.Inventory.cs`
    /// 3206, and the per-object check then indexes past `veclist`
    /// (`InventoryAccessModule.cs` 1179–1184) before any object or item
    /// changes. Q73 recorded that corner on the agent path; the script path
    /// answers the same null.
    ///
    /// The bytes are the `took-coalesced` asset the C# region wrote with its
    /// second member's `offsetx` value replaced by a non-number, which is how a
    /// stored asset holding one reads; Q73's own test reaches the corner through
    /// Ferroan's serializer instead.
    #[test]
    fn a_broken_coalesced_member_is_the_pins_null() {
        let mut text =
            String::from_utf8(recorded_asset_bytes("took-coalesced")).expect("the asset is text");
        // `offsetx` is written only on the member wrappers, so the last one is
        // the second member's.
        let marker = "offsetx=\"";
        let at = text.rfind(marker).expect("the second member's offset");
        let start = at + marker.len();
        let end = start + text[start..].find('"').expect("the offset's close");
        text.replace_range(start..end, "not-a-number");

        let objects = objects_to_rez(text.as_bytes());
        assert!(objects.broken, "3206 threw on the member's offset");
        assert!(!objects.single, "still a coalesced document");
        assert_eq!(objects.groups.len(), 1, "the first member was read");
        assert!(
            plan(
                &job_for(source_item()),
                &RezAsset::Data(text.into_bytes()),
                &mut Allow
            )
            .is_none(),
            "the member's throw answers the pin's null"
        );
    }

    /// The `oversized` half of the first refusal, and Ferroan's own: an asset
    /// past [`crate::objects::MAX_OBJECT_XML_BYTES`] has no pin counterpart on
    /// this path — the coalesced branch reads through `XmlDocument.LoadXml`
    /// with no ceiling (`Scene.Inventory.cs` 3184) and the single-object reader
    /// stops at 10,000,000 characters — and it answers the pin's null before
    /// the consumption, so a no-copy asset this side could not read stays in
    /// the prim. Q73 pins the same refusal on the agent path.
    ///
    /// Both halves of that guard are also refused by the guard under it, which
    /// reads no groups for an oversized asset and reads not-single for a broken
    /// one, so deleting the byte-ceiling refusal alone changes nothing
    /// observable: these two tests pin the refusal, and the coalesced test above
    /// is what kills the guard under it.
    #[test]
    fn an_oversized_asset_is_the_pins_null() {
        let over =
            usize::try_from(crate::objects::MAX_OBJECT_XML_BYTES).expect("the ceiling fits") + 1;
        let data = vec![b' '; over];
        let objects = objects_to_rez(&data);
        assert!(objects.oversized, "the asset passed the byte ceiling");
        assert!(
            !objects.broken,
            "the refusal is not the broken-member corner"
        );
        assert!(objects.groups.is_empty(), "nothing was read");
        assert!(
            plan(&job_for(source_item()), &RezAsset::Data(data), &mut Allow).is_none(),
            "an asset past the ceiling is the pin's null"
        );
    }

    /// The third null [`plan`]'s own documentation names: a document that does
    /// not read as one object. The asset is the `corrupt-no-copy` case's, the
    /// 28-byte `<SceneObjectGroup><RootPart>` the oracle stored, and the pin's
    /// reader answers `g is null` for it (`Scene.Inventory.cs` 3163–3172) and
    /// returns true with an empty `objlist`, so `GetRezReadySceneObjects`
    /// refuses and `RezObject` returns null at 3355 — **before** 3364–3368's
    /// consumption, which is why the agent path's `DoPostRezWhenFromItem` still
    /// takes Q73's recorded no-copy item and the script path takes nothing.
    #[test]
    fn a_document_that_does_not_read_is_the_pins_null() {
        let data = recorded_asset_bytes("corrupt-no-copy");
        let objects = objects_to_rez(&data);
        assert!(objects.single, "a plain root reads as single");
        assert!(
            objects.groups.is_empty(),
            "3163–3172: nothing read from the truncated document"
        );
        // The item is no-copy and the bypass off, the shape Q73's case uses: the
        // null answers before 3364–3368, so nothing is taken either.
        let mut job = job_for(source_item());
        job.bypass = false;
        assert!(
            plan(&job, &RezAsset::Data(data), &mut Allow).is_none(),
            "the document answers the pin's null, and the item stays"
        );
    }

    #[test]
    fn the_plan_places_the_group_where_the_call_asked() {
        let plan = plan(&job_for(source_item()), &pin_asset(), &mut Allow)
            .expect("the pin's object document must plan");
        assert_eq!(plan.placed.len(), 1);
        let placed = &plan.placed[0];
        assert_eq!(placed.position, [1.0, 2.0, 3.0]);
        assert_eq!(placed.rotation, ROT);
        assert_eq!(placed.group.parts.len(), 1);
        let root = &placed.group.parts[0];
        assert_eq!(root.group_position, [1.0, 2.0, 3.0]);
        assert_eq!(root.rotation, ROT);
        assert_eq!(root.name, "box", "1275–1279 rename the root from the item");
        assert_eq!(root.owner_id, Uuid::from_u128(0x2222));
        assert_eq!(root.group_id, Uuid::from_u128(0x3333));
        assert_eq!(root.rezzer_id, Uuid::from_u128(0x1111), "3422–3426");
        assert_eq!(root.local_id, 0, "ResetIDs clears the local id");
    }

    #[test]
    fn a_can_rez_refusal_is_the_pins_null() {
        // `Scene.RezObject` 3361 returns null when `CanRezObject` refuses, and
        // the item stays: nothing was removed before the check.
        let item = source_item();
        assert!(plan(&job_for(item), &pin_asset(), &mut Refuse).is_none());
    }

    #[test]
    fn a_no_copy_item_is_consumed_only_when_the_scene_does_not_bypass() {
        // 3364–3368: `BypassPermissions()` true keeps the item, false takes a
        // no-copy one out before anything is placed.
        let bypassed =
            plan(&job_for(source_item()), &pin_asset(), &mut Allow).expect("the plan must place");
        assert!(!bypassed.consumed);
        assert_eq!(bypassed.consumed_id, None);

        let mut job = job_for(source_item());
        job.bypass = false;
        let taken = plan(&job, &pin_asset(), &mut Allow).expect("the plan must place");
        assert!(taken.consumed, "a no-copy item is taken when bypass is off");
        assert_eq!(taken.consumed_id, Some(Uuid::from_u128(0x4501)));

        let mut copy = source_item();
        copy.current_permissions |= PERM_COPY;
        let mut job = job_for(copy);
        job.bypass = false;
        let kept = plan(&job, &pin_asset(), &mut Allow).expect("the plan must place");
        assert!(!kept.consumed, "a copyable item stays whatever the bypass");
    }

    #[test]
    fn the_edge_rule_and_the_scripts_follow_the_job() {
        let mut job = job_for(source_item());
        job.die_at_edge = true;
        let plan = plan(&job, &pin_asset(), &mut Allow).expect("the plan must place");
        assert!(
            plan.placed[0].group.parts[0].die_at_edge,
            "3446–3449 set the part's own flag"
        );
        // The pin's stored object document carries no script at all, so the
        // plan over it is empty: the recording's three success sections each
        // hold `rez scripts 0`, counted from the group's parts' LSL inventory
        // rows. The walk's positive case is the test below, which the fixture
        // cannot supply.
        assert!(
            plan.scripts.is_empty(),
            "the pin's document carries no LSL item"
        );
    }

    /// `script_items`' three rules, which the pin's own document cannot show:
    /// `AddInventoryItem` files a row under `m_scripts` only when its `InvType`
    /// is LSL (`SceneObjectPartInventory.cs` 1088–1092), `CreateScriptInstances`
    /// walks that set (369–387), and the walk the plan copies takes the parts in
    /// group order and the rows in inventory order within each.
    #[test]
    fn the_script_walk_takes_only_lsl_items_in_part_order() {
        let scripts = script_items(&two_part_group());
        assert_eq!(
            scripts
                .iter()
                .map(|item| (item.part, item.item, item.name.as_str(), item.running))
                .collect::<Vec<_>>(),
            vec![
                (
                    Uuid::from_u128(0x7001),
                    Uuid::from_u128(0x8001),
                    "root-script",
                    true
                ),
                (
                    Uuid::from_u128(0x7002),
                    Uuid::from_u128(0x8002),
                    "child-script",
                    false
                ),
            ],
            "the two notes are not scripts, and the order is the parts' order"
        );
    }

    /// One root and one child, each holding one LSL row and one note.
    fn two_part_group() -> crate::ObjectGroup {
        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(0x7001);
        root.items = vec![script_row("root-script", 0x8001, true), note()];
        let mut child = crate::xml::blank_part();
        child.uuid = Uuid::from_u128(0x7002);
        child.parent_id = 1;
        child.items = vec![note(), script_row("child-script", 0x8002, false)];
        crate::ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        }
    }

    /// An LSL inventory row, the type `AddInventoryItem` files under `m_scripts`.
    fn script_row(name: &str, item_id: u128, running: bool) -> InventoryItem {
        let mut item = task_item(name, 0, PERM_COPY);
        item.item_id = Uuid::from_u128(item_id);
        item.asset_id = Uuid::from_u128(0x9000 + item_id);
        item.inv_type = crate::INV_TYPE_LSL;
        item.running = running;
        item
    }

    /// A row that is not a script: `INV_TYPE_OBJECT`, which the walk skips
    /// whatever its asset type, the filter being on the type and not on the
    /// asset (`SceneObjectPartInventory.cs` 1088).
    fn note() -> InventoryItem {
        task_item("a-note", crate::take::ASSET_TYPE_OBJECT, PERM_COPY)
    }

    /// The stored-scene round trip the row asks for: the group [`plan`] produces
    /// for the pin's object document, saved through the store and read back,
    /// with the state the rez wrote still on it. The subject is the production
    /// artefact, not a hand-built one, so what persists is what the rez placed.
    #[tokio::test]
    async fn the_rezzed_object_survives_the_store() {
        let placed = plan(&job_for(source_item()), &pin_asset(), &mut Allow)
            .expect("the pin's object document must plan");
        // `GetRezReadySceneObjects` 1290–1310 leaves the owner the asset carried
        // on `LastOwnerID` when the group and the new owner differ, so the value
        // the store must carry back is the plan's own and not a constant: the
        // document comes from Q73's fixture and its owner is that fixture's.
        let planned_last_owner = placed.placed[0].group.parts[0].last_owner_id;
        let group = placed.placed.into_iter().next().expect("one group").group;

        let mut edge = job_for(source_item());
        edge.die_at_edge = true;
        let edged = plan(&edge, &pin_asset(), &mut Allow)
            .expect("the pin's object document must plan")
            .placed
            .into_iter()
            .next()
            .expect("one group")
            .group;
        // The two groups must not collide in the store: `ResetIDs` gave the
        // placed parts fresh uuids, so they are already distinct.
        assert_ne!(group.parts[0].uuid, edged.parts[0].uuid);

        let dir = ferroan_testkit::TempDir::new("ferroan-script-rez-store");
        let path = dir.path().join("store.db");
        // `Pool::open` opens a store whose schema is already there: it reads a
        // `migrations` table and creates none. The copy the persist rows use is
        // the schema this crate's tests have, and the region below is one the
        // fixture holds no rows for, so nothing of the fixture is written.
        let seeded = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/persist/seeded.db");
        std::fs::copy(&seeded, &path).unwrap();
        let connection = format!("Data Source={};Version=3", path.display());
        let region = Uuid::from_u128(0x450d);
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        crate::persist::save_groups(&pool, region, &[group, edged])
            .await
            .unwrap();
        pool.close().await;

        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let reloaded = crate::objects::load_objects(&pool, region).await.unwrap();
        pool.close().await;

        assert_eq!(reloaded.len(), 2, "both rezzed objects came back");
        let plain = reloaded
            .iter()
            .find(|candidate| !candidate.parts[0].die_at_edge)
            .expect("the object without the edge rule");
        let root = &plain.parts[0];
        assert_eq!(root.name, "box", "the rename the item gave the root");
        assert_eq!(root.group_position, [1.0, 2.0, 3.0]);
        assert_eq!(root.rotation, ROT);
        assert_eq!(root.owner_id, Uuid::from_u128(0x2222));
        assert_eq!(root.group_id, Uuid::from_u128(0x3333));
        assert_eq!(root.rezzer_id, Uuid::from_u128(0x1111), "3422–3426");
        assert_eq!(root.last_owner_id, planned_last_owner);

        let marked = reloaded
            .iter()
            .find(|candidate| candidate.parts[0].die_at_edge)
            .expect("the object with the edge rule");
        assert!(
            marked.parts[0].die_at_edge,
            "3446–3449 set the part's flag and the store carries it"
        );
    }

    /// `Refusal::error` and `Refusal::sleep_ms` as one table against the pin's
    /// six answers. [`Refusal::RezFailed`] is the production path's common
    /// refusal — a missing asset, a document that does not read as one object,
    /// a `CanRezObject` refusal — and `fixtures/script-oracle/script-rez.txt`'s
    /// `noasset` section reaches it through the pin, whose shout is this text
    /// behind `ShoutError`'s own prefix (`LSLSystemAPI.cs` 658-662). The table
    /// pins the two things the recording's one position cannot: the midpoint
    /// rounding of a coordinate and the bare comma between them.
    #[test]
    fn every_refusal_carries_the_pins_text_and_its_one_sleep() {
        // 6492–6493: `(int)Math.Round(pos.X)` of each coordinate, joined with a
        // bare comma, so the position reads `<12,14,0>` and not `<12, 14, 0>`.
        // `Math.Round(double)` sends a midpoint to the even integer, so 12.5
        // rounds to 12 and 13.5 to 14, and -0.5 rounds to 0: a truncating, a
        // half-up or a spaced formatting answers one of those differently.
        assert_eq!(
            Refusal::RezFailed.error("box", "Prim", [12.5, 13.5, -0.5]),
            Some(
                "Object 'Prim' is unable to create object 'box' at <12,14,0>. The object failed to rez"
                    .to_owned()
            )
        );
        // The texts that quote the call's own name, the two constants, and the
        // one refusal the pin has no text for.
        assert_eq!(
            Refusal::ItemNotFound.error("box", "Prim", [0.0; 3]),
            Some("Unable to create requested object. Inventory item 'box' not found.".to_owned())
        );
        assert_eq!(
            Refusal::NotAnObject.error("note", "Prim", [0.0; 3]),
            Some(
                "Unable to create requested object. Inventory item 'note' is something other than an object."
                    .to_owned()
            )
        );
        assert_eq!(
            Refusal::InvalidRotation.error("box", "Prim", [0.0; 3]),
            // 6533, hardcoded: the constant is the implementation's and would
            // stay green against a wrong port of it.
            Some("Unable to create requested object. Position is invalid.".to_owned())
        );
        assert_eq!(
            Refusal::Distance.error("box", "Prim", [0.0; 3]),
            // 6468, likewise.
            Some(
                "Unable to create requested object. Position exceeds 10m distance limit."
                    .to_owned()
            )
        );
        assert_eq!(Refusal::JobQueue.error("box", "Prim", [0.0; 3]), None);

        // 6456–6497 leaves the 100 ms on the missing item alone. A placed object
        // sleeps too (6496), and that sleep is the answer's and not a refusal's.
        assert_eq!(Refusal::ItemNotFound.sleep_ms(), 100, "6476");
        assert_eq!(
            Refusal::RezFailed.sleep_ms(),
            0,
            "6490–6495 shouts and returns with no sleep"
        );
        assert_eq!(Refusal::JobQueue.sleep_ms(), 0, "Ferroan's own refusal");
    }

    /// The item the pin's own overwrite case carries (`fixtures/rez/cases.json`,
    /// case `own-overwrite-flags`: current 647168, next 8192, everyone 32768,
    /// group 524288, flags 1835008), with next and group widened by the Export
    /// bit so 1321's trim has a bit to take and the three overwrite masks are
    /// three different numbers rather than the document's own.
    fn overwrite_item() -> RezSourceItem {
        let mut item = source_item();
        // 0x9E000: the same mask the document carries, so a case whose gate is
        // shut shows the document's value untouched.
        item.current_permissions = 0x0009_E000;
        // 0x12000: the Export bit (0x10000) and `All`'s bit 13 (0x2000).
        item.next_permissions = 0x0001_2000;
        // 0x8000, `All`'s bit 15.
        item.everyone_permissions = 0x0000_8000;
        // 0x90000: bit 19 plus the Export bit, which the trim takes from group.
        item.group_permissions = 0x0009_0000;
        // 0x1C0000: the three overwrite bits and no slam bit (0x100), so 1284's
        // slam is false and the gate at 1285 turns on the owner alone.
        item.flags = ITEM_FLAG_OVERWRITE_GROUP
            | ITEM_FLAG_OVERWRITE_EVERYONE
            | ITEM_FLAG_OVERWRITE_NEXT_OWNER;
        item
    }

    /// The permission half of `GetRezReadySceneObjects` (1284–1321): the two
    /// gates and the order the masks are written in.
    ///
    /// Every expected number is derived by hand from the C# lines quoted at the
    /// assertion, over the document [`pin_asset`] reads — the pin's own
    /// `<SceneObjectGroup>`, whose root carries base 647168, owner 647168,
    /// everyone 524288, group 524288, next 548864, owner `…0001` and last owner
    /// `…0003` — and not from a call into the helpers this row composes, which
    /// is the code under test. The document carries no task items, so
    /// `ChangeInventoryOwner`'s own write (1310) has nothing to change here and
    /// is Q73's recorded helper rather than this test's.
    #[test]
    fn the_permission_half_follows_the_pins_order_and_its_two_gates() {
        let document_owner =
            Uuid::parse_str("00000000-0000-4000-8000-000000000001").expect("the document's owner");
        let document_last_owner = Uuid::parse_str("00000000-0000-4000-8000-000000000003")
            .expect("the document's last owner");
        let new_owner = Uuid::from_u128(0x2222);

        // **The gate open.** 1285's `rootPart.OwnerID != NewOwner` is true, so
        // 1287's `PropagatePermissions()` — true with no handler subscribed
        // (`Scene.Permissions.cs` 251–262), which is what `job.propagate` stands
        // for — opens the body.
        let rez = plan(&job_for(overwrite_item()), &pin_asset(), &mut Allow)
            .expect("the pin's document must plan");
        let root = &rez.placed[0].group.parts[0];
        // 1291–1296 write the item's three masks first, so 1299's
        // `ApplyNextOwnerPermissions` cuts by `next` = 0x12000: base keeps
        // `next | Export` = 0x12000 out of 0x9E000, owner keeps `next`, everyone
        // is cut to zero and group is zeroed. 1321's trim then takes
        // `All | Export` = 0x9E000 from base and owner, which leaves both at
        // 0x12000 = 73728.
        assert_eq!(root.base_mask, 73728, "1299 cut by 0x12000, 1321 keeps it");
        assert_eq!(root.owner_mask, 73728, "1299 cut by 0x12000, 1321 keeps it");
        // 1313 re-writes everyone from the item after the apply cut it: 0x8000,
        // which 1321's `All | Export` keeps = 32768.
        assert_eq!(root.everyone_mask, 32768, "1313 after 1299, then 1321");
        // 1315 re-writes next to 0x12000 and 1321's trim takes `All` alone, so
        // the Export bit goes = 8192.
        assert_eq!(root.next_owner_mask, 8192, "1315 after 1299, then 1321");
        // 1317 re-writes group to 0x90000 and the trim's `All` takes the Export
        // bit = 524288.
        assert_eq!(root.group_mask, 524288, "1317 after 1299, then 1321");
        // 1305–1310: the owner moves to the new owner, and because the group id
        // 1281 set is not the owner's, the last owner moves with it.
        assert_eq!(root.owner_id, new_owner, "1309");
        assert_eq!(root.last_owner_id, document_owner, "1307–1308");

        // **The gate shut by the owner.** The document's owner is already the new
        // owner and 1284's slam is false, so 1285 does not open: no apply step,
        // and the document's base and owner masks reach the trim untouched. The
        // three masks at 1313–1318 sit outside the gate and still run.
        let mut job = job_for(overwrite_item());
        job.owner = document_owner;
        let rez = plan(&job, &pin_asset(), &mut Allow).expect("the pin's document must plan");
        let root = &rez.placed[0].group.parts[0];
        assert_eq!(root.base_mask, 647168, "1299 never ran: the document's own");
        assert_eq!(
            root.owner_mask, 647168,
            "1299 never ran: the document's own"
        );
        assert_eq!(root.everyone_mask, 32768, "1313 runs outside the gate");
        assert_eq!(root.next_owner_mask, 8192, "1315 runs outside the gate");
        assert_eq!(root.group_mask, 524288, "1317 runs outside the gate");
        assert_eq!(root.owner_id, document_owner, "1305 did not fire");
        assert_eq!(
            root.last_owner_id, document_last_owner,
            "1307–1308 did not fire"
        );

        // **The gate shut by propagate.** The owner differs, so 1305–1318 still
        // move the owner and write the three masks, but 1287 alone is shut: no
        // apply step, and the document's base and owner survive as they did
        // above. The two shut cases differ only in the owner block, which is the
        // point: the gate at 1285 has two halves and only one of them is 1287.
        let mut job = job_for(overwrite_item());
        job.propagate = false;
        let rez = plan(&job, &pin_asset(), &mut Allow).expect("the pin's document must plan");
        let root = &rez.placed[0].group.parts[0];
        assert_eq!(root.base_mask, 647168, "1287 shut: the document's own");
        assert_eq!(root.owner_mask, 647168, "1287 shut: the document's own");
        assert_eq!(root.everyone_mask, 32768, "1313");
        assert_eq!(root.next_owner_mask, 8192, "1315");
        assert_eq!(root.group_mask, 524288, "1317");
        assert_eq!(root.owner_id, new_owner, "1309");
        assert_eq!(root.last_owner_id, document_owner, "1307–1308");
    }

    fn source_item() -> RezSourceItem {
        RezSourceItem {
            id: Uuid::from_u128(0x4501),
            asset_id: Uuid::from_u128(0x10),
            name: "box".to_owned(),
            description: String::new(),
            current_permissions: 0,
            next_permissions: 0,
            everyone_permissions: 0,
            group_permissions: 0,
            flags: 0,
        }
    }
}

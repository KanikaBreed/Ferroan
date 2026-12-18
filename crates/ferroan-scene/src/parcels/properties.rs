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
// Ported from LLClientView.SendLandProperties (6757–6893),
// LandObject.GetParcelMaxPrimCount (437) and GetSimulatorMaxPrimCount (463),
// PrimCountModule.AddObject, LandObject.UpdateGeometryValues and
// ConvertLandBitmapToBytes, and OpenMetaverse.StructuredData.LLSDxmlEncode2
// at Tranquillity c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// libopenmetaverse LLSDxmlEncode.cs uintToByteArray is lines 961–969.
//
// The parcel prim count additions follow
//   Source/OpenSim.Region.CoreModules/World/Land/PrimCountModule.cs
//   (87–90, 167–219, 279–290 and 445–480) at OpenSim-NGC/OpenSim-Tranquillity
//   7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10); the file is identical at
//   KanikaBreed/OpenSim-Tranquillity 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//   (Pin9). No C# source is copied.

// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The `ParcelProperties` event element `EndEventToBytes` returns.
//!
//! `to_xml` stays the capability serializer. This writer follows Encode2 only
//! for the types this message uses. A `ParcelPropertiesRequest` selects the
//! parcels `ClientOnParcelPropertiesRequest` would send.

use std::collections::{HashMap, HashSet};

use base64::Engine;
use ferroan_diag::{Kind, PARCEL_REPLY, PARCEL_TEXT};
use uuid::Uuid;

use super::{Parcel, ParcelMap};
use crate::height::Heightmap;
use crate::objects::ObjectGroup;

/// `OpenMetaverse.RegionFlags` bits `SendLandProperties` reads.
const RESTRICT_PUSH: u32 = 1 << 22;
const DENY_ANONYMOUS: u32 = 1 << 23;
const DENY_IDENTIFIED: u32 = 1 << 24;
const DENY_TRANSACTED: u32 = 1 << 25;
const ALLOW_ENVIRONMENT: u32 = 1 << 9;
const DENY_AGE: u32 = 1 << 30;
/// `Constants.LandUnit`. Parcel edges sit on this grid.
const LAND_UNIT: i32 = 4;
/// `LandChannel.LAND_RESULT_SINGLE` and `LAND_RESULT_MULTIPLE`.
const LAND_RESULT_SINGLE: i32 = 0;
const LAND_RESULT_MULTIPLE: i32 = 1;
/// `ParcelFlags.UseBanList` in OpenMetaverse 1.2.9.
const USE_BAN_LIST: u32 = 1024;
/// `AccessList.Ban`. The inner test compares equal to this value.
const ACCESS_BAN: u32 = 2;
/// One multi-parcel reply sends at most this many elements (D127).
const REPLY_CAP: usize = 256;
/// Bytes of parcel text allowed above the empty element for the region (D127).
const TEXT_BYTES: u64 = 8192;

/// One `ParcelPropertiesRequest` after the circuit has decoded it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropertiesRequest {
    pub west: f32,
    pub south: f32,
    pub east: f32,
    pub north: f32,
    pub sequence_id: i32,
    pub snap_selection: bool,
}

/// `PrimCounts` for one parcel.
///
/// The tally walks the groups admitted at startup and the prims rezzed since.
/// A stored group is counted even when its root pcode is 9 and `State` is
/// non-zero: `PrimCountModule` skips `IsAttachment`, and a group restored from
/// storage never has that flag; the attachment registry is the flag's writer
/// here (Q571a). A registered attachment is skipped (AddObject 169–170).
/// `TemporaryOnRez` on the root is skipped (171–172). Owner, group and other
/// follow the land owner and group (212–217), and the part count is the
/// group's length (201). Selected is that count again when any part is
/// selected or a sitting avatar holds the group (209–210;
/// `GetSittingAvatarsCount` counts every sitter on any part). An admitted
/// root's current owner and group ride the posed overlay, so a buy's
/// `SetOwner` moves the count: the pin's module keeps its tally until the
/// next taint and `SetOwner` never taints it, so the on-read recount is a
/// documented divergence (Q656). Simulator is that land owner's total on
/// every parcel they own (203, 388–411). A parcel with nothing counted stays
/// at zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrimCounts {
    pub owner: i32,
    pub group: i32,
    pub others: i32,
    pub selected: i32,
    pub total: i32,
    pub simulator: i32,
}

/// Region values `SendLandProperties` reads besides the parcel map.
///
/// The capture defaults are flags 0, tax free false, capacity 15,000 and
/// object bonus 1. [`ParcelPropertiesSend::notify`] builds that element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParcelRegion {
    /// `EstateManagementModule.GetRegionFlags`. The handshake already applies
    /// the settings bits, including `RestrictPushObject` from `RestrictPushing`.
    pub region_flags: u32,
    /// `EstateSettings.TaxFree`. The element sends the inverse.
    pub tax_free: bool,
    /// `RegionInfo.ObjectCapacity`. The fresh-region default is 15,000.
    pub object_capacity: i32,
    /// `RegionSettings.ObjectBonus`.
    pub object_bonus: f64,
}

impl Default for ParcelRegion {
    fn default() -> Self {
        Self {
            region_flags: 0,
            tax_free: false,
            object_capacity: 15_000,
            object_bonus: 1.0,
        }
    }
}

impl ParcelRegion {
    /// `AllowEnvironmentOverride` is the estate bit the handshake leaves clear.
    /// Bits 23, 24, 25 and 30 are cleared: `GetRegionFlags` never sets them
    /// (D108, TB152), even when the handshake word does.
    pub fn from_handshake(
        handshake_flags: u32,
        object_bonus: f64,
        object_capacity: i32,
        tax_free: bool,
        allow_environment: bool,
    ) -> Self {
        let mut region_flags =
            handshake_flags & !(DENY_ANONYMOUS | DENY_IDENTIFIED | DENY_TRANSACTED | DENY_AGE);
        if allow_environment {
            region_flags |= ALLOW_ENVIRONMENT;
        }
        Self {
            region_flags,
            tax_free,
            object_capacity,
            object_bonus,
        }
    }

    /// Sequence 0 for one parcel. Snap, the request result and the agent's
    /// environment version stay at the notify values.
    pub fn element(self, prims: PrimCounts) -> ParcelPropertiesSend {
        ParcelPropertiesSend {
            sequence_id: 0,
            snap_selection: false,
            request_result: 0,
            region_flags: self.region_flags,
            tax_free: self.tax_free,
            object_capacity: self.object_capacity,
            object_bonus: self.object_bonus,
            prims,
            agent_environment_version: 0,
        }
    }
}

/// What `LandObject.SendLandProperties` passes in besides the parcel map.
///
/// `region_flags` is `EstateManagementModule.GetRegionFlags`. That method does
/// not set the four deny bits this element reads (TB152, D108). The bounding
/// box is the one stored at land load, not a sample taken while encoding.
pub struct ParcelPropertiesSend {
    pub sequence_id: i32,
    pub snap_selection: bool,
    pub request_result: i32,
    pub region_flags: u32,
    /// `EstateSettings.TaxFree`. The element sends the inverse.
    pub tax_free: bool,
    /// `RegionInfo.ObjectCapacity`. The fresh-region default is 15,000.
    pub object_capacity: i32,
    /// `RegionSettings.ObjectBonus`, the double both capacity formulas use.
    pub object_bonus: f64,
    pub prims: PrimCounts,
    /// `ScenePresence.EnvironmentVersion`.
    pub agent_environment_version: i32,
}

impl ParcelPropertiesSend {
    /// Sequence 0 for one parcel, with the region values the Q61a arrival and
    /// walk elements were captured with.
    pub fn notify() -> Self {
        ParcelRegion::default().element(PrimCounts::default())
    }
}

/// `PrimFlags.TemporaryOnRez`. `PrimCountModule.AddObject` skips it on the
/// root — for the tally only: the rebuild that refills `primsOverMe`
/// (`LandManagementModule.cs` 1205-1207) drops only the deleted and the
/// attached, so `select_over` (Q705) keeps a temporary root. A stored group is
/// counted even when its root pcode is 9 and `State` is non-zero:
/// `IsAttachment` is a field a restored group never has.
const TEMPORARY_ON_REZ: u32 = 0x2000_0000;

/// One rezzed prim. `PrimCountModule.AddObject` counts it with the stored groups.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LivePrim {
    /// The root's local id: the key the sitting and attachment sets use.
    pub root: u32,
    /// The root's local id. The count ignores it; `select_over` (Q705) forces
    /// it onto a viewer.
    pub local_id: u32,
    pub position: [f32; 3],
    pub owner: Uuid,
    pub group: Uuid,
    pub parts: i32,
    pub temporary: bool,
    pub selected: bool,
}

/// An admitted root the runtime has moved, re-owned or both: what
/// `AddObject` would see at the posed position and owner. `position` lands
/// the group on the parcel it now occupies; `owner` and `group` decide the
/// owner/group/other bucket. `SceneObjectGroup.SetOwner` (3918–3944) writes
/// no taint and no recount, so Ferroan's on-read tally is the fresh one
/// (Q656).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PosedRoot {
    pub position: [f32; 3],
    pub owner: Uuid,
    pub group: Uuid,
}

/// `PrimCountModule.Recount` over admitted groups and prims rezzed since startup.
/// `shadowed` holds the roots of admitted groups the runtime set has taken
/// over through a link or a delink; those groups count through the `live`
/// records instead (Q71). `posed` overlays the position, owner and group an
/// admitted root carries in the runtime set (Q656). `sitting` holds the roots
/// a sitting avatar occupies and `attached` the roots the attachment registry
/// carries (Q571a). AddObject skips an attachment (169–170) and a
/// `TemporaryOnRez` root (171–172); a group counts into `Selected` when any
/// part is selected or a sitting avatar holds it (209–210).
#[allow(clippy::too_many_arguments)]
pub(crate) fn prim_counts(
    map: &ParcelMap,
    groups: &[ObjectGroup],
    selected: &HashSet<u32>,
    live: &[LivePrim],
    posed: &HashMap<u32, PosedRoot>,
    shadowed: &HashSet<u32>,
    sitting: &HashSet<u32>,
    attached: &HashSet<u32>,
) -> HashMap<Uuid, PrimCounts> {
    let mut counts: HashMap<Uuid, PrimCounts> = HashMap::new();
    let mut simwide: HashMap<Uuid, i32> = HashMap::new();
    for parcel in map.parcels() {
        counts.insert(parcel.id, PrimCounts::default());
        simwide.entry(parcel.owner).or_insert(0);
    }
    for group in groups {
        let Some(root) = group.parts.first() else {
            continue;
        };
        if shadowed.contains(&root.local_id) {
            continue;
        }
        if attached.contains(&root.local_id) {
            continue;
        }
        if root.flags & TEMPORARY_ON_REZ != 0 {
            continue;
        }
        let group_selected = sitting.contains(&root.local_id)
            || group
                .parts
                .iter()
                .any(|part| selected.contains(&part.local_id));
        let overlay = posed.get(&root.local_id);
        add_counted(
            map,
            &mut counts,
            &mut simwide,
            Counted {
                position: overlay
                    .map(|posed| posed.position)
                    .unwrap_or(root.group_position),
                owner: overlay.map(|posed| posed.owner).unwrap_or(root.owner_id),
                group: overlay.map(|posed| posed.group).unwrap_or(root.group_id),
                parts: i32::try_from(group.parts.len()).unwrap_or(i32::MAX),
                selected: group_selected,
            },
        );
    }
    for prim in live {
        if prim.temporary || attached.contains(&prim.root) {
            continue;
        }
        add_counted(
            map,
            &mut counts,
            &mut simwide,
            Counted {
                position: prim.position,
                owner: prim.owner,
                group: prim.group,
                parts: prim.parts,
                selected: prim.selected || sitting.contains(&prim.root),
            },
        );
    }
    for parcel in map.parcels() {
        let Some(slot) = counts.get_mut(&parcel.id) else {
            continue;
        };
        slot.total = slot
            .owner
            .saturating_add(slot.group)
            .saturating_add(slot.others);
        slot.simulator = simwide.get(&parcel.owner).copied().unwrap_or(0);
    }
    counts
}

struct Counted {
    position: [f32; 3],
    owner: Uuid,
    group: Uuid,
    parts: i32,
    selected: bool,
}

fn add_counted(
    map: &ParcelMap,
    counts: &mut HashMap<Uuid, PrimCounts>,
    simwide: &mut HashMap<Uuid, i32>,
    item: Counted,
) {
    let Some(land) = map.at_metres(item.position[0], item.position[1]) else {
        return;
    };
    if let Some(total) = simwide.get_mut(&land.owner) {
        *total = total.saturating_add(item.parts);
    }
    let Some(slot) = counts.get_mut(&land.id) else {
        return;
    };
    if item.owner == land.owner {
        slot.owner = slot.owner.saturating_add(item.parts);
    } else if !land.group.is_nil() && item.group == land.group {
        slot.group = slot.group.saturating_add(item.parts);
    } else {
        slot.others = slot.others.saturating_add(item.parts);
    }
    if item.selected {
        slot.selected = slot.selected.saturating_add(item.parts);
    }
}

/// One root prim `LandObject.SendForceObjectSelect` (`LandObject.cs`
/// 1743-1780) can force onto a viewer: the local id, owner and group it reads
/// off each `SceneObjectGroup` in `primsOverMe`, and the position the rebuild
/// (`LandManagementModule.EventManagerOnParcelPrimCountUpdate` 1195-1210) maps
/// to a parcel with `GetLandObject`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SelectRoot {
    pub local_id: u32,
    pub position: [f32; 3],
    pub owner: Uuid,
    pub group: Uuid,
}

/// The roots the rebuild would have placed on `local_id`'s parcel. The
/// rebuild (`LandManagementModule.EventManagerOnParcelPrimCountUpdate`,
/// 1195-1210) refills `primsOverMe` from the scene's entities, adding every
/// group that is present and not an attachment (1205-1207), so this walks the
/// same membership: admitted groups first (a `shadowed` root counts through
/// its live record), then the prims rezzed since startup. A `TemporaryOnRez`
/// root stays — `PrimCountModule.AddObject`'s temporary skip (171-172) is the
/// tally's and has no counterpart in the list — and an attached root is out,
/// read through `is_attachment`, the group-side `m_isAttachment` fact the
/// rebuild's filter tests. A root is on the parcel when `at_metres` answers it
/// for the root's position and that parcel's local id is the one asked for, as
/// `EventManagerOnParcelPrimCountAdd` (1136-1144) adds it to the land object
/// under `obj.AbsolutePosition`.
///
/// Each root's position is the one `prim_counts` reads for the same category, so
/// selection and the parcel tally agree on which parcel a root sits on. An
/// admitted group is an immutable startup snapshot, so it is placed by its
/// physics-posed position (`posed`, falling back to the stored `group_position`).
/// A rezzed prim is a live runtime part, not a snapshot, and `count_inputs`
/// reads its current `group_position` directly; `posed_roots` excludes
/// the runtime parts, so the two sources never overlap and a rezzed prim that
/// has moved is placed by where it is now.
///
/// The request-type filter and the `obj.LocalId > 0` test
/// (`SendForceObjectSelect` 1755) are the caller's: this hands back every root
/// on the parcel, in walk order. The pin's `primsOverMe` is an insertion-ordered
/// list whose order a rebuild reshuffles, so the caller sorts by local id for a
/// deterministic replay the way `send_land_update` walks the viewers.
pub(crate) fn select_over(
    map: &ParcelMap,
    groups: &[ObjectGroup],
    live: &[LivePrim],
    posed: &HashMap<u32, [f32; 3]>,
    shadowed: &HashSet<u32>,
    is_attachment: &dyn Fn(u32) -> bool,
    local_id: i32,
) -> Vec<SelectRoot> {
    let mut out = Vec::new();
    for group in groups {
        let Some(root) = group.parts.first() else {
            continue;
        };
        if shadowed.contains(&root.local_id) {
            continue;
        }
        if is_attachment(root.local_id) {
            continue;
        }
        push_over(
            map,
            local_id,
            SelectRoot {
                local_id: root.local_id,
                position: posed
                    .get(&root.local_id)
                    .copied()
                    .unwrap_or(root.group_position),
                owner: root.owner_id,
                group: root.group_id,
            },
            &mut out,
        );
    }
    for prim in live {
        if is_attachment(prim.local_id) {
            continue;
        }
        push_over(
            map,
            local_id,
            SelectRoot {
                local_id: prim.local_id,
                position: prim.position,
                owner: prim.owner,
                group: prim.group,
            },
            &mut out,
        );
    }
    out
}

fn push_over(map: &ParcelMap, local_id: i32, root: SelectRoot, out: &mut Vec<SelectRoot>) {
    let Some(land) = map.at_metres(root.position[0], root.position[1]) else {
        return;
    };
    if land.local_id == local_id {
        out.push(root);
    }
}

/// `LandChannel.LAND_SELECT_OBJECTS_OWNER/GROUP/OTHER` (`LandChannel.cs` 49-51)
/// and `ObjectReturnType.List` (OpenMetaverse `ParcelManager.cs` 44-58, the
/// pin's NuGet UtopiaSkye.OpenMetaverse 1.2.9). The pin widens the packet's
/// `u32` return type with `Convert.ToInt32` (`LLClientView.cs` 10948); a value
/// past `i32::MAX` throws there and selects nothing, and every type it compares
/// is small, so these four are the whole of what matches.
pub(crate) const SELECT_OWNER: u32 = 2;
pub(crate) const SELECT_GROUP: u32 = 4;
pub(crate) const SELECT_OTHER: u32 = 8;
pub(crate) const SELECT_LIST: u32 = 16;

/// `SendForceObjectSelect` (`LandObject.cs` 1755-1772): the request type picks
/// the filter and a root whose local id is 0 is never forced (`obj.LocalId > 0`,
/// 1755). The roots arrive in the order `select_over` walked them, so the
/// caller sorts before this for a deterministic replay.
///
/// - OWNER: the prim's owner is the parcel's owner.
/// - GROUP: the prim's group is the parcel's group and the parcel's group is
///   not zero (1760, `!LandData.GroupID.IsZero()`).
/// - OTHER: the prim's owner is not the requester (1764,
///   `obj.OwnerID.NotEqual(remote_client.AgentId)`).
/// - LIST: the prim's owner is in the returned list (1768).
pub(crate) fn forced_select_ids(
    roots: &[SelectRoot],
    request_type: u32,
    parcel_owner: Uuid,
    parcel_group: Uuid,
    agent: Uuid,
    return_ids: &[Uuid],
) -> Vec<u32> {
    let mut ids = Vec::new();
    for root in roots {
        if root.local_id == 0 {
            continue;
        }
        let admitted = match request_type {
            SELECT_OWNER => root.owner == parcel_owner,
            SELECT_GROUP => !parcel_group.is_nil() && root.group == parcel_group,
            SELECT_OTHER => root.owner != agent,
            SELECT_LIST => return_ids.contains(&root.owner),
            _ => false,
        };
        if admitted {
            ids.push(root.local_id);
        }
    }
    ids
}

impl ParcelMap {
    /// `LandObject.UpdateGeometryValues`, from `ForceUpdateLandInfo` when the
    /// parcel is loaded. Later encodes read the stored box.
    pub fn update_geometry(&mut self, heightmap: Option<&Heightmap>) {
        let (cells_x, cells_y) = self.cell_size();
        for index in 0..self.parcels.len() {
            let local_id = self.parcels[index].local_id;
            let (min, max) = aabb(&self.cells, cells_x, cells_y, local_id, heightmap);
            self.parcels[index].aabb_min = min;
            self.parcels[index].aabb_max = max;
        }
    }

    /// [`ParcelMap::update_geometry`]'s box for one parcel, read from the cell
    /// grid, with the Z the parcel already holds.
    ///
    /// `LandObject.SetLandBitmap` (`LandObject.cs` 1342-1346) ends in
    /// `ForceUpdateLandInfo` (1188-1192), so a parcel whose cells move is
    /// re-sampled: `Subdivide` does it to the new parcel at 1284 and to the
    /// parent at 1295. The box's X and Y are the bitmap's own
    /// (1295-1322); its Z is a `m_scene.Heightmap` sample at each corner
    /// (1306-1309, 1324-1327), and by the time an inbound divides the frame
    /// has handed its heightmap to the physics thread (`frame.rs` 3166), so
    /// none is in reach. The re-sample therefore takes the grid's X and Y and
    /// keeps the Z the load stored: exact where the box moves, and never a step
    /// back from a real sample to zero on a region with terrain.
    /// `docs/found/Q649.md` records the departure and names the row that can
    /// close it.
    pub(crate) fn refresh_box(&mut self, local_id: i32) {
        let (cells_x, cells_y) = self.cell_size();
        let Some(parcel) = self
            .parcels
            .iter_mut()
            .find(|parcel| parcel.local_id == local_id)
        else {
            return;
        };
        let (mut min, mut max) = aabb(&self.cells, cells_x, cells_y, local_id, None);
        min[2] = parcel.aabb_min[2];
        max[2] = parcel.aabb_max[2];
        parcel.aabb_min = min;
        parcel.aabb_max = max;
    }

    /// One `ParcelProperties` element, the bytes `EndEventToBytes` returns.
    pub fn parcel_properties(&self, local_id: i32, send: &ParcelPropertiesSend) -> Option<Vec<u8>> {
        let parcel = self
            .parcels
            .iter()
            .find(|parcel| parcel.local_id == local_id)?;
        let (width, height) = self.cell_size();
        let min = parcel.aabb_min;
        let max = parcel.aabb_max;
        let bitmap = land_bitmap(&self.cells, width, local_id as u32);
        let region = region_metres(width, height);
        let max_prims = if parcel.area > 0 {
            prim_capacity(
                parcel.area,
                send.object_capacity,
                send.object_bonus,
                region[0],
                region[1],
            )
        } else {
            0
        };
        let sim_prims = if parcel.simwide_area > 0 {
            prim_capacity(
                parcel.simwide_area,
                send.object_capacity,
                send.object_bonus,
                region[0],
                region[1],
            )
        } else {
            0
        };
        let bytes = encode(parcel, send, min, max, &bitmap, max_prims, sim_prims);
        if bytes.len() as u64 > self.text_limit {
            ferroan_diag::refuse(
                PARCEL_TEXT,
                Kind::Hard,
                self.text_limit,
                bytes.len() as u64,
                "parcel-properties",
            );
            return None;
        }
        Some(bytes)
    }

    fn cell_size(&self) -> (usize, usize) {
        if self.width == 0 {
            return (0, 0);
        }
        (self.width, self.cells.len() / self.width)
    }

    /// Elements for one `ParcelPropertiesRequest`, in send order.
    ///
    /// `last_sequence` is `LandObject.m_lastSeqId`, shared by every client.
    /// Snap with sequence 0 reads it. Any other request stores the sequence
    /// it sends. A scan that selects more than one parcel is capped (D127).
    /// An element past the stored text limit is not sent. Arrival, a walk and
    /// this request share that check.
    pub fn properties_request(
        &self,
        agent: Uuid,
        request: PropertiesRequest,
        now: i32,
        last_sequence: &mut HashMap<i32, i32>,
    ) -> Vec<Vec<u8>> {
        self.properties_with(agent, request, now, last_sequence, &HashMap::new())
    }

    /// `properties_request` with the prim tally. An empty map leaves the counts at zero.
    pub(crate) fn properties_with(
        &self,
        agent: Uuid,
        request: PropertiesRequest,
        now: i32,
        last_sequence: &mut HashMap<i32, i32>,
        counts: &HashMap<Uuid, PrimCounts>,
    ) -> Vec<Vec<u8>> {
        if self.parcels.is_empty() {
            return Vec::new();
        }
        let [west, south, east, north] = rounded_bounds(request);
        let [size_x, size_y] = region_metres(self.cell_size().0, self.cell_size().1);
        if west < 0 || south < 0 || east < 0 || north < 0 {
            return Vec::new();
        }
        if west >= size_x || south >= size_y || east > size_x || north > size_y {
            return Vec::new();
        }
        let (local_ids, multi) = if east - west <= LAND_UNIT && north - south <= LAND_UNIT {
            let Some(parcel) = self.at_metres(west as f32, south as f32) else {
                return Vec::new();
            };
            (vec![parcel.local_id], false)
        } else {
            (
                self.scan_request(agent, west, south, east, north, now),
                true,
            )
        };
        let mut local_ids = local_ids;
        if multi && local_ids.len() > 1 {
            let cap = reply_cap(size_x, size_y);
            if local_ids.len() > cap {
                ferroan_diag::drop_bound(
                    PARCEL_REPLY,
                    Kind::Hard,
                    cap as u64,
                    local_ids.len() as u64,
                    "parcel-properties",
                );
                local_ids.truncate(cap);
            }
        }
        if local_ids.is_empty() {
            return Vec::new();
        }
        let result = if local_ids.len() > 1 {
            LAND_RESULT_MULTIPLE
        } else {
            LAND_RESULT_SINGLE
        };
        let mut elements = Vec::with_capacity(local_ids.len());
        for local_id in local_ids {
            let sequence_id = sequence_for(last_sequence, local_id, request);
            let prims = self
                .parcels
                .iter()
                .find(|parcel| parcel.local_id == local_id)
                .and_then(|parcel| counts.get(&parcel.id).copied())
                .unwrap_or_default();
            let send = ParcelPropertiesSend {
                sequence_id,
                snap_selection: request.snap_selection,
                request_result: result,
                prims,
                ..ParcelPropertiesSend::notify()
            };
            let Some(element) = self.parcel_properties(local_id, &send) else {
                continue;
            };
            elements.push(element);
        }
        elements
    }

    /// Land units, x outer and y inner. The first sight of a local id is kept
    /// unless that agent is banned from the parcel.
    fn scan_request(
        &self,
        agent: Uuid,
        west: i32,
        south: i32,
        east: i32,
        north: i32,
        now: i32,
    ) -> Vec<i32> {
        let mut ids = Vec::new();
        let x0 = west / LAND_UNIT;
        let y0 = south / LAND_UNIT;
        let x1 = east / LAND_UNIT;
        let y1 = north / LAND_UNIT;
        for x in x0..x1 {
            for y in y0..y1 {
                let Some(parcel) = self.at_cell(x as usize, y as usize) else {
                    continue;
                };
                if ids.contains(&parcel.local_id) || self.is_banned(parcel, agent, now) {
                    continue;
                }
                ids.push(parcel.local_id);
            }
        }
        ids
    }

    /// `LandObject.IsBannedFromLand` (`LandObject.cs` 873–902).
    ///
    /// Exemptions are `TaxFree`, the installed administrator rule, the estate
    /// owner, every estate manager and the parcel owner. The first `Ban`
    /// entry for the agent decides expiry. A later entry is not read.
    fn is_banned(&self, parcel: &Parcel, agent: Uuid, now: i32) -> bool {
        if self.exempts(agent, parcel.owner) {
            return false;
        }
        if parcel.flags & USE_BAN_LIST == 0 {
            return false;
        }
        parcel
            .access
            .iter()
            .find(|entry| entry.agent == agent && entry.flags == ACCESS_BAN)
            .is_some_and(|entry| entry.expires == 0 || entry.expires > now)
    }
}

/// `MathF.Round` is midpoint-to-even, then the saturating `(int)` cast.
/// NaN becomes 0 and an infinity becomes an `i32` limit, as .NET 10 does.
fn rounded_bounds(request: PropertiesRequest) -> [i32; 4] {
    [
        round_half_to_even(request.west),
        round_half_to_even(request.south),
        round_half_to_even(request.east),
        round_half_to_even(request.north),
    ]
}

fn round_half_to_even(value: f32) -> i32 {
    value.round_ties_even() as i32
}

fn reply_cap(metres_x: i32, metres_y: i32) -> usize {
    let tiles_x = metres_x / 64;
    let tiles_y = metres_y / 64;
    if tiles_x <= 0 || tiles_y <= 0 {
        return 0;
    }
    (tiles_x as usize)
        .saturating_mul(tiles_y as usize)
        .min(REPLY_CAP)
}

fn sequence_for(
    last_sequence: &mut HashMap<i32, i32>,
    local_id: i32,
    request: PropertiesRequest,
) -> i32 {
    if request.snap_selection && request.sequence_id == 0 {
        last_sequence.get(&local_id).copied().unwrap_or(0)
    } else {
        last_sequence.insert(local_id, request.sequence_id);
        request.sequence_id
    }
}

/// `GetParcelMaxPrimCount` and `GetSimulatorMaxPrimCount`.
///
/// Both are area × object capacity × object bonus / region area + 0.5, then
/// clamped to the region capacity. The region area is an `int` product. The
/// simulator formula widens that product to `long` before the double division.
fn prim_capacity(area: i32, capacity: i32, bonus: f64, region_x: i32, region_y: i32) -> i32 {
    let region_area = i64::from(region_x.wrapping_mul(region_y));
    if region_area == 0 {
        return 0;
    }
    let raw = f64::from(area) * f64::from(capacity) * bonus / (region_area as f64) + 0.5;
    let mut value = trunc_i32(raw);
    if value > capacity {
        value = capacity;
    }
    value
}

fn trunc_i32(value: f64) -> i32 {
    if !value.is_finite() {
        return 0;
    }
    value as i32
}

/// Empty strings plus this region's bitmap, then [`TEXT_BYTES`].
/// The map stores this once, when its size is fixed.
pub(crate) fn empty_text_limit(cells_x: usize, cells_y: usize) -> u64 {
    let bitmap = vec![0u8; cells_x.saturating_mul(cells_y) / 8];
    let mut parcel = Parcel::estate_land(Uuid::nil(), 0);
    parcel.name.clear();
    parcel.media_type.clear();
    parcel.local_id = 0;
    parcel.area = 0;
    parcel.flags = 0;
    let bytes = encode(
        &parcel,
        &ParcelPropertiesSend::notify(),
        [0.0; 3],
        [0.0; 3],
        &bitmap,
        0,
        0,
    );
    bytes.len() as u64 + TEXT_BYTES
}

fn region_metres(cells_x: usize, cells_y: usize) -> [i32; 2] {
    [
        i32::try_from(cells_x.saturating_mul(4)).unwrap_or(i32::MAX),
        i32::try_from(cells_y.saturating_mul(4)).unwrap_or(i32::MAX),
    ]
}

fn flag(send: &ParcelPropertiesSend, bit: u32) -> bool {
    (send.region_flags & bit) != 0
}

fn encode(
    parcel: &Parcel,
    send: &ParcelPropertiesSend,
    min: [f32; 3],
    max: [f32; 3],
    bitmap: &[u8],
    max_prims: i32,
    sim_prims: i32,
) -> Vec<u8> {
    let mut xml = Xml::default();
    xml.push("<map><key>message</key><string>ParcelProperties</string><key>body</key><map>");
    xml.block_open("ParcelData");
    xml.integer("LocalID", parcel.local_id);
    xml.vector("AABBMax", max);
    xml.vector("AABBMin", min);
    xml.integer("Area", parcel.area);
    xml.integer("AuctionID", parcel.auction as i32);
    xml.uuid("AuthBuyerID", parcel.auth_buyer);
    xml.binary("Bitmap", bitmap);
    xml.integer("Category", parcel.category);
    xml.date("ClaimDate", parcel.claim_date);
    xml.integer("ClaimPrice", parcel.claim_price);
    xml.string("Desc", &parcel.description);
    xml.uint_binary("ParcelFlags", parcel.flags);
    xml.uuid("GroupID", parcel.group);
    xml.integer("GroupPrims", send.prims.group);
    xml.boolean("IsGroupOwned", parcel.group_owned);
    xml.integer("LandingType", i32::from(parcel.landing_type));
    xml.integer("MaxPrims", max_prims);
    xml.uuid("MediaID", parcel.media_id);
    xml.string("MediaURL", &parcel.media_url);
    xml.boolean("MediaAutoScale", parcel.media_auto_scale != 0);
    xml.string("MusicURL", &parcel.music_url);
    xml.string("Name", &parcel.name);
    xml.integer("OtherCleanTime", parcel.other_clean_time);
    xml.integer("OtherCount", 0);
    xml.integer("OtherPrims", send.prims.others);
    xml.uuid("OwnerID", parcel.owner);
    xml.integer("OwnerPrims", send.prims.owner);
    xml.real("ParcelPrimBonus", send.object_bonus as f32);
    xml.real("PassHours", parcel.pass_hours);
    xml.integer("PassPrice", parcel.pass_price);
    xml.integer("PublicCount", 0);
    xml.boolean("RegionDenyAnonymous", flag(send, DENY_ANONYMOUS));
    xml.boolean("RegionDenyIdentified", flag(send, DENY_IDENTIFIED));
    xml.boolean("RegionDenyTransacted", flag(send, DENY_TRANSACTED));
    xml.boolean("RegionPushOverride", flag(send, RESTRICT_PUSH));
    xml.integer("RentPrice", 0);
    xml.integer("RequestResult", send.request_result);
    xml.integer("SalePrice", parcel.sale_price);
    xml.integer("SelectedPrims", send.prims.selected);
    xml.integer("SelfCount", 0);
    xml.integer("SequenceID", send.sequence_id);
    xml.integer("SimWideMaxPrims", sim_prims);
    xml.integer("SimWideTotalPrims", send.prims.simulator);
    xml.boolean("SnapSelection", send.snap_selection);
    xml.uuid("SnapshotID", parcel.snapshot);
    xml.integer("Status", parcel.status);
    xml.integer("TotalPrims", send.prims.total);
    xml.vector("UserLocation", parcel.location);
    xml.vector("UserLookAt", parcel.look_at);
    xml.boolean("SeeAVs", parcel.see_avs);
    xml.boolean("AnyAVSounds", parcel.any_av_sounds);
    xml.boolean("GroupAVSounds", parcel.group_av_sounds);
    xml.block_close();

    xml.block_open("MediaData");
    xml.string("MediaDesc", &parcel.media_description);
    xml.integer("MediaHeight", parcel.media_size[1]);
    xml.integer("MediaWidth", parcel.media_size[0]);
    xml.boolean("MediaLoop", parcel.media_loop);
    xml.string("MediaType", &parcel.media_type);
    xml.boolean("ObscureMedia", false);
    xml.boolean("ObscureMusic", false);
    xml.block_close();

    xml.block_open("ParcelExtendedFlags");
    xml.uint_binary("Flags", if parcel.obscure_media { 1 } else { 0 });
    xml.block_close();

    xml.block_open("AgeVerificationBlock");
    xml.boolean("RegionDenyAgeUnverified", flag(send, DENY_AGE));
    xml.block_close();

    let allow_environment = flag(send, ALLOW_ENVIRONMENT);
    let environment_version = if allow_environment {
        if send.agent_environment_version > 0 {
            -1
        } else {
            parcel.environment_version
        }
    } else {
        -1
    };
    xml.block_open("ParcelEnvironmentBlock");
    xml.integer("ParcelEnvironmentVersion", environment_version);
    xml.boolean("RegionAllowEnvironmentOverride", allow_environment);
    xml.block_close();

    xml.block_open("RegionAllowAccessBlock");
    xml.boolean("RegionAllowAccessOverride", !send.tax_free);
    xml.block_close();
    xml.push("</map></map>");
    xml.0
}

fn aabb(
    cells: &[u32],
    cells_x: usize,
    cells_y: usize,
    local_id: i32,
    heightmap: Option<&Heightmap>,
) -> ([f32; 3], [f32; 3]) {
    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;
    let id = local_id as u32;
    for y in 0..cells_y {
        for x in 0..cells_x {
            if cells[y * cells_x + x] != id {
                continue;
            }
            let x = x as i32;
            let y = y as i32;
            min_x = min_x.min(x);
            min_y = min_y.min(y);
            max_x = max_x.max(x);
            max_y = max_y.max(y);
        }
    }
    if min_x == i32::MAX {
        return ([0.0; 3], [0.0; 3]);
    }
    let region = region_metres(cells_x, cells_y);
    let mut tx = min_x.saturating_mul(4);
    if tx >= region[0] {
        tx = region[0] - 1;
    }
    let mut ty = min_y.saturating_mul(4);
    if ty >= region[1] {
        ty = region[1] - 1;
    }
    let z_min = sample(heightmap, tx, ty);
    max_x = max_x.saturating_add(1);
    max_y = max_y.saturating_add(1);
    let mut bx = max_x.saturating_mul(4);
    if bx > region[0] {
        bx = region[0];
    }
    let mut by = max_y.saturating_mul(4);
    if by > region[1] {
        by = region[1];
    }
    let z_max = sample(heightmap, bx - 1, by - 1);
    ([tx as f32, ty as f32, z_min], [bx as f32, by as f32, z_max])
}

fn sample(heightmap: Option<&Heightmap>, x: i32, y: i32) -> f32 {
    let Some(heightmap) = heightmap else {
        return 0.0;
    };
    if x < 0 || y < 0 || x >= heightmap.width() || y >= heightmap.height() {
        return 0.0;
    }
    heightmap.cells()[(y as usize) * (heightmap.width() as usize) + (x as usize)]
}

/// `ConvertLandBitmapToBytes`: Y outer, X inner, the low bit of each byte first.
///
/// `width` is the map's cell width. The cells exist only after `terrain.edge`
/// (`ParcelMap::empty`). `parcel_properties` passes `cell_size`, which is
/// `(0, 0)` when that width is 0, and this function then returns an empty
/// bitmap. The byte length is `cells.len() / 8`.
fn land_bitmap(cells: &[u32], width: usize, local_id: u32) -> Vec<u8> {
    if width == 0 {
        return Vec::new();
    }
    let height = cells.len() / width;
    let mut bytes = vec![0u8; width.saturating_mul(height) / 8];
    let mut temp = 0u32;
    let mut mask = 1u32;
    let mut byte_num = 0usize;
    for y in 0..height {
        for x in 0..width {
            if cells[y * width + x] == local_id {
                temp |= mask;
            }
            mask <<= 1;
            if mask == 0x100 {
                mask = 1;
                if let Some(slot) = bytes.get_mut(byte_num) {
                    *slot = temp as u8;
                }
                byte_num += 1;
                temp = 0;
            }
        }
    }
    if temp != 0
        && byte_num < 512
        && let Some(slot) = bytes.get_mut(byte_num)
    {
        *slot = temp as u8;
    }
    bytes
}

#[derive(Default)]
struct Xml(Vec<u8>);

impl Xml {
    fn push(&mut self, text: &str) {
        self.0.extend_from_slice(text.as_bytes());
    }

    fn block_open(&mut self, name: &str) {
        self.push("<key>");
        self.push(name);
        self.push("</key><array><map>");
    }

    fn block_close(&mut self) {
        self.push("</map></array>");
    }

    fn key(&mut self, name: &str) {
        self.push("<key>");
        self.push(name);
        self.push("</key>");
    }

    fn integer(&mut self, name: &str, value: i32) {
        self.key(name);
        if value == 0 {
            self.push("<integer />");
        } else {
            self.push("<integer>");
            self.push(&value.to_string());
            self.push("</integer>");
        }
    }

    fn uint_binary(&mut self, name: &str, value: u32) {
        self.binary(name, &value.to_be_bytes());
    }

    fn boolean(&mut self, name: &str, value: bool) {
        self.key(name);
        self.push(if value {
            "<boolean>1</boolean>"
        } else {
            "<boolean>0</boolean>"
        });
    }

    fn real_body(&mut self, value: f32) {
        if value == 0.0 {
            self.push("<real>0</real>");
            return;
        }
        self.push("<real>");
        self.push(&format_single(value));
        self.push("</real>");
    }

    fn real(&mut self, name: &str, value: f32) {
        self.key(name);
        self.real_body(value);
    }

    fn vector(&mut self, name: &str, value: [f32; 3]) {
        self.key(name);
        self.push("<array>");
        for component in value {
            self.real_body(component);
        }
        self.push("</array>");
    }

    fn uuid(&mut self, name: &str, value: Uuid) {
        self.key(name);
        if value.is_nil() {
            self.push("<uuid />");
        } else {
            self.push("<uuid>");
            self.push(&value.to_string());
            self.push("</uuid>");
        }
    }

    fn string(&mut self, name: &str, value: &str) {
        self.key(name);
        if value.is_empty() {
            self.push("<string />");
        } else {
            self.push("<string>");
            escape(value, &mut self.0);
            self.push("</string>");
        }
    }

    fn binary(&mut self, name: &str, value: &[u8]) {
        self.key(name);
        if value.is_empty() {
            self.push("<binary />");
        } else {
            self.push("<binary>");
            let encoded = base64::engine::general_purpose::STANDARD.encode(value);
            self.push(&encoded);
            self.push("</binary>");
        }
    }

    fn date(&mut self, name: &str, unix: i32) {
        self.key(name);
        match format_unix(unix) {
            None => self.push("<date />"),
            Some(text) => {
                self.push("<date>");
                self.push(&text);
                self.push("</date>");
            }
        }
    }
}

/// `OSDParser.EscapeToXML` (`XmlLLSD.cs` 309–337). Apostrophe becomes
/// `&apos;`. A backslash is left as itself.
fn escape(value: &str, out: &mut Vec<u8>) {
    let mut text = String::new();
    ferroan_llsd::xml::escape(value, &mut text);
    out.extend_from_slice(text.as_bytes());
}

/// `float.ToString(CultureInfo.InvariantCulture)`, the general format.
///
/// Finite values take the spelling of [`crate::xml::format_f32`].
/// Encode2 writes `Infinity` and `-Infinity`, not U+221E.
fn format_single(value: f32) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".to_owned()
        } else {
            "Infinity".to_owned()
        };
    }
    crate::xml::format_f32(value)
}

/// `Util.ToDateTime` then Encode2's date text. Unix 0 is the empty epoch.
fn format_unix(seconds: i32) -> Option<String> {
    if seconds == 0 {
        return None;
    }
    let days = seconds.div_euclid(86_400);
    let tod = seconds.rem_euclid(86_400);
    let hour = tod / 3600;
    let minute = (tod % 3600) / 60;
    let second = tod % 60;
    let (year, month, day) = civil_from_days(days);
    if hour == 0 && minute == 0 && second == 0 {
        Some(format!("{year:04}-{month:02}-{day:02}"))
    } else {
        Some(format!(
            "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z"
        ))
    }
}

/// Howard Hinnant's `civil_from_days`. `days` counts from 1970-01-01.
fn civil_from_days(days: i32) -> (i32, u32, u32) {
    let z = i64::from(days) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = if month <= 2 { y + 1 } else { y };
    (year as i32, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::initial::InitialTerrain;
    use crate::objects::ObjectGroup;
    use crate::parcels::open_parcels_at;
    use crate::test_store::CopiedStore;
    use std::sync::Arc;

    const REGION: Uuid = uuid::uuid!("11111111-1111-1111-1111-111111111111");
    /// The harness estate owner. The capture's default parcel is claimed by it.
    const ESTATE: Uuid = uuid::uuid!("4f0c8d2e-7a51-4b8e-9c3d-2e6f1a0b7c55");
    /// Region start of the published capture: 2026-11-26T06:25:48Z.
    const CLAIM: i32 = 1_795_674_348;

    #[test]
    fn capacity_rounds_and_clamps_like_land_object() {
        assert_eq!(prim_capacity(65_472, 15_000, 1.0, 256, 256), 14_985);
        assert_eq!(prim_capacity(48, 15_000, 1.0, 256, 256), 11);
        assert_eq!(prim_capacity(16, 15_000, 1.0, 256, 256), 4);
        // West is 16 m². Bonus 2 on a 256 m region is 7.824, truncated to 7.
        assert_eq!(prim_capacity(16, 15_000, 2.0, 256, 256), 7);
        assert_eq!(prim_capacity(65_536, 15_000, 1.0, 256, 256), 15_000);
        assert_eq!(prim_capacity(65_536, 15_000, 2.0, 256, 256), 15_000);
        assert_eq!(prim_capacity(0, 15_000, 1.0, 256, 256), 0);
    }

    #[test]
    fn restrict_pushing_and_bonus_two_match_the_west_element() {
        let mut west = super::super::Parcel::estate_land(ESTATE, CLAIM);
        west.name = "West".into();
        let mut map = ParcelMap::empty([256, 256]).unwrap();
        map.insert(super::super::StoredParcel {
            data: west,
            bitmap: vec![1],
        });
        let local_id = map.parcels()[0].local_id;
        let region = ParcelRegion::from_handshake(1 << 22, 2.0, 15_000, false, true);
        assert_eq!(region.region_flags & (1 << 22), 1 << 22);
        assert_eq!(region.region_flags & (1 << 9), 1 << 9);
        let bytes = map
            .parcel_properties(local_id, &region.element(PrimCounts::default()))
            .unwrap();
        let xml = String::from_utf8(bytes).unwrap();
        assert!(
            xml.contains("<key>Name</key><string>West</string>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>ParcelPrimBonus</key><real>2</real>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>MaxPrims</key><integer>7</integer>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>RegionPushOverride</key><boolean>1</boolean>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>RegionAllowEnvironmentOverride</key><boolean>1</boolean>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>RegionAllowAccessOverride</key><boolean>1</boolean>"),
            "{xml}"
        );
        let taxed = ParcelRegion::from_handshake(0, 1.0, 15_000, true, false);
        let taxed = map
            .parcel_properties(local_id, &taxed.element(PrimCounts::default()))
            .unwrap();
        let taxed = String::from_utf8(taxed).unwrap();
        assert!(
            taxed.contains("<key>RegionAllowAccessOverride</key><boolean>0</boolean>"),
            "{taxed}"
        );
        assert!(
            taxed.contains("<key>RegionPushOverride</key><boolean>0</boolean>"),
            "{taxed}"
        );
        let denied = ParcelRegion::from_handshake(
            (1 << 22) | (1 << 23) | (1 << 24) | (1 << 25) | (1 << 30),
            2.0,
            15_000,
            false,
            true,
        );
        let denied = map
            .parcel_properties(local_id, &denied.element(PrimCounts::default()))
            .unwrap();
        let denied = String::from_utf8(denied).unwrap();
        assert!(
            denied.contains("<key>RegionDenyAnonymous</key><boolean>0</boolean>"),
            "{denied}"
        );
        assert!(
            denied.contains("<key>RegionDenyIdentified</key><boolean>0</boolean>"),
            "{denied}"
        );
        assert!(
            denied.contains("<key>RegionDenyTransacted</key><boolean>0</boolean>"),
            "{denied}"
        );
        assert!(
            denied.contains("<key>RegionDenyAgeUnverified</key><boolean>0</boolean>"),
            "{denied}"
        );
        assert!(
            denied.contains("<key>RegionPushOverride</key><boolean>1</boolean>"),
            "{denied}"
        );
        assert!(
            denied.contains("<key>RegionAllowEnvironmentOverride</key><boolean>1</boolean>"),
            "{denied}"
        );
    }

    #[test]
    fn admitted_groups_tally_owner_group_other_and_simwide() {
        let alice = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let bob = uuid::uuid!("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
        let group = uuid::uuid!("cccccccc-cccc-cccc-cccc-cccccccccccc");
        let mut west = super::super::Parcel::estate_land(alice, CLAIM);
        west.group = group;
        west.name = "West".into();
        let east = super::super::Parcel::estate_land(alice, CLAIM);
        let mut map = ParcelMap::empty([16, 16]).unwrap();
        map.insert(super::super::StoredParcel {
            data: west,
            bitmap: vec![0b0001],
        });
        map.insert(super::super::StoredParcel {
            data: east,
            bitmap: vec![0b0010],
        });
        let placed = |owner: Uuid,
                      group_id: Uuid,
                      position: [f32; 3],
                      parts: usize,
                      state: u8,
                      flags: u32| {
            if parts == 0 {
                return ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts: Vec::new(),
                };
            }
            let mut root = crate::xml::blank_part();
            root.owner_id = owner;
            root.group_id = group_id;
            root.group_position = position;
            root.shape.pcode = 9;
            root.shape.state = state;
            root.flags = flags;
            let mut pieces = vec![root];
            for _ in 1..parts {
                pieces.push(crate::xml::blank_part());
            }
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: pieces,
            }
        };
        let groups = vec![
            placed(alice, Uuid::nil(), [1.0, 1.0, 0.0], 2, 0, 0),
            placed(bob, group, [1.0, 1.0, 0.0], 3, 0, 0),
            placed(bob, Uuid::nil(), [1.0, 1.0, 0.0], 1, 0, 0),
            placed(alice, Uuid::nil(), [5.0, 1.0, 0.0], 4, 0, 0),
            placed(alice, Uuid::nil(), [1.0, 1.0, 0.0], 9, 1, 0),
            placed(alice, Uuid::nil(), [1.0, 1.0, 0.0], 8, 0, 0x2000_0000),
            placed(alice, Uuid::nil(), [1.0, 1.0, 0.0], 0, 0, 0),
            placed(alice, Uuid::nil(), [-1.0, 1.0, 0.0], 5, 0, 0),
        ];
        let counts = prim_counts(
            &map,
            &groups,
            &HashSet::new(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        let west_id = map.at_metres(1.0, 1.0).unwrap().id;
        let east_id = map.at_metres(5.0, 1.0).unwrap().id;
        assert_eq!(
            counts[&west_id],
            PrimCounts {
                owner: 11,
                group: 3,
                others: 1,
                selected: 0,
                total: 15,
                simulator: 19,
            }
        );
        assert_eq!(
            counts[&east_id],
            PrimCounts {
                owner: 4,
                group: 0,
                others: 0,
                selected: 0,
                total: 4,
                simulator: 19,
            }
        );
    }

    #[test]
    fn select_over_returns_the_roots_on_one_parcel() {
        let alice = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let bob = uuid::uuid!("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
        let group = uuid::uuid!("cccccccc-cccc-cccc-cccc-cccccccccccc");
        // West (local id 1) is x < 128, east (local id 2) is x >= 128.
        let map = ParcelMap::test_east_west(alice, 0);
        let root = |owner: Uuid, gid: Uuid, position: [f32; 3], local_id: u32, flags: u32| {
            let mut part = crate::xml::blank_part();
            part.owner_id = owner;
            part.group_id = gid;
            part.group_position = position;
            part.local_id = local_id;
            part.flags = flags;
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }
        };
        let groups = vec![
            root(alice, Uuid::nil(), [10.0, 10.0, 0.0], 101, 0),
            root(bob, group, [200.0, 10.0, 0.0], 201, 0),
            root(alice, Uuid::nil(), [20.0, 20.0, 0.0], 102, 0x2000_0000),
            root(alice, Uuid::nil(), [30.0, 20.0, 0.0], 103, 0),
            root(alice, Uuid::nil(), [40.0, 20.0, 0.0], 104, 0),
        ];
        let live = [
            LivePrim {
                root: 301,
                local_id: 301,
                position: [40.0, 10.0, 0.0],
                owner: bob,
                group: Uuid::nil(),
                parts: 1,
                temporary: false,
                selected: false,
            },
            LivePrim {
                root: 302,
                local_id: 302,
                position: [50.0, 10.0, 0.0],
                owner: alice,
                group: Uuid::nil(),
                parts: 1,
                temporary: true,
                selected: false,
            },
            LivePrim {
                root: 303,
                local_id: 303,
                position: [60.0, 10.0, 0.0],
                owner: alice,
                group: Uuid::nil(),
                parts: 1,
                temporary: false,
                selected: false,
            },
        ];
        let mut shadowed = HashSet::new();
        shadowed.insert(103);
        // The group-side `m_isAttachment` registry, as `is_attachment` reads
        // it: 104 is an attached stored root and 303 an attached live prim.
        let attachments: HashSet<u32> = [104, 303].into_iter().collect();
        let is_attachment = |local_id: u32| attachments.contains(&local_id);

        let west: Vec<u32> = select_over(
            &map,
            &groups,
            &live,
            &HashMap::new(),
            &shadowed,
            &is_attachment,
            1,
        )
        .iter()
        .map(|r| r.local_id)
        .collect();
        // 101 (alice), 102 (temporary — the rebuild that refills
        // `primsOverMe` keeps it, LandManagementModule.cs 1205-1207), 301
        // (the live prim, bob) and 302 (the temporary live prim) are over
        // west; 103 is shadowed, 104 and 303 are attached — the rebuild drops
        // them — and 201 is over east.
        assert_eq!(west, vec![101, 102, 301, 302]);

        let east: Vec<(u32, Uuid, Uuid)> = select_over(
            &map,
            &groups,
            &live,
            &HashMap::new(),
            &shadowed,
            &is_attachment,
            2,
        )
        .iter()
        .map(|r| (r.local_id, r.owner, r.group))
        .collect();
        assert_eq!(east, vec![(201, bob, group)]);

        // A posed root reads the posed position, not the stored one: a group
        // stored over east but posed over west selects on west.
        let mut posed = HashMap::new();
        posed.insert(201u32, [10.0, 10.0, 0.0]);
        let west_posed: Vec<u32> =
            select_over(&map, &groups, &live, &posed, &shadowed, &is_attachment, 1)
                .iter()
                .map(|r| r.local_id)
                .collect();
        // Walk order, not sorted: the groups first in their own order — 201
        // included by its posed position — then the live prims.
        assert_eq!(west_posed, vec![101, 201, 102, 301, 302]);
    }

    /// `SendForceObjectSelect` 1755-1772 over roots `select_over` would hand
    /// back: the request type picks the filter and a zero local id is never
    /// forced. The cases mirror `fixtures/parcel-select/observations.json`,
    /// which the oracle records from the pinned `LandObject`; a wrong filter,
    /// a dropped group-zero rule or an included zero id answers a different set.
    #[test]
    fn forced_select_ids_filters_the_request_type() {
        let owner = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let stranger = uuid::uuid!("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
        let manager = uuid::uuid!("cccccccc-cccc-cccc-cccc-cccccccccccc");
        let group = uuid::uuid!("dddddddd-dddd-dddd-dddd-dddddddddddd");
        let root = |local_id: u32, owner: Uuid, gid: Uuid| SelectRoot {
            local_id,
            position: [0.0, 0.0, 0.0],
            owner,
            group: gid,
        };
        let pick = |roots: &[SelectRoot],
                    kind: u32,
                    parcel_owner: Uuid,
                    parcel_group: Uuid,
                    agent: Uuid,
                    list: &[Uuid]|
         -> Vec<u32> {
            let mut ids = forced_select_ids(roots, kind, parcel_owner, parcel_group, agent, list);
            ids.sort_unstable();
            ids
        };

        // OWNER: the parcel owner's prims only.
        let prims = vec![
            root(10, owner, Uuid::nil()),
            root(11, stranger, Uuid::nil()),
        ];
        assert_eq!(
            pick(
                &prims,
                super::SELECT_OWNER,
                owner,
                Uuid::nil(),
                stranger,
                &[]
            ),
            vec![10]
        );

        // GROUP: the parcel's group when the parcel group is non-zero; a nil
        // group prim and another group's prim do not match.
        let prims = vec![
            root(20, stranger, group),
            root(21, stranger, Uuid::nil()),
            root(22, stranger, manager),
        ];
        assert_eq!(
            pick(&prims, super::SELECT_GROUP, stranger, group, stranger, &[]),
            vec![20]
        );
        // The parcel group is zero, so nothing matches even with a nil-group prim.
        assert!(
            pick(
                &prims,
                super::SELECT_GROUP,
                stranger,
                Uuid::nil(),
                stranger,
                &[]
            )
            .is_empty()
        );

        // OTHER: every prim the requester does not own.
        let prims = vec![
            root(30, owner, Uuid::nil()),
            root(31, stranger, Uuid::nil()),
            root(32, manager, Uuid::nil()),
        ];
        assert_eq!(
            pick(&prims, super::SELECT_OTHER, owner, Uuid::nil(), owner, &[]),
            vec![31, 32]
        );

        // LIST: the prims whose owner is in the returned list.
        let prims = vec![
            root(40, stranger, Uuid::nil()),
            root(41, manager, Uuid::nil()),
            root(42, owner, Uuid::nil()),
        ];
        assert_eq!(
            pick(
                &prims,
                super::SELECT_LIST,
                owner,
                Uuid::nil(),
                owner,
                &[stranger]
            ),
            vec![40]
        );

        // A zero local id is never forced, whatever the request type.
        let prims = vec![root(0, owner, Uuid::nil()), root(50, owner, Uuid::nil())];
        assert_eq!(
            pick(&prims, super::SELECT_OWNER, owner, Uuid::nil(), owner, &[]),
            vec![50]
        );

        // An unknown request type selects nothing.
        assert!(pick(&prims, 99, owner, Uuid::nil(), owner, &[]).is_empty());
    }

    #[test]
    fn a_rezzed_prim_joins_the_owner_and_the_selected_tally() {
        let alice = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let map = ParcelMap::test_cover(alice, 0);
        let mut root = crate::xml::blank_part();
        root.owner_id = alice;
        root.group_position = [10.0, 10.0, 1.0];
        root.local_id = 4;
        root.shape.pcode = 9;
        let mut child = crate::xml::blank_part();
        child.local_id = 5;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        }];
        let mut selected = HashSet::new();
        selected.insert(5);
        let live = [
            LivePrim {
                root: 100,
                local_id: 100,
                position: [20.0, 20.0, 1.0],
                owner: alice,
                group: Uuid::nil(),
                parts: 1,
                temporary: false,
                selected: true,
            },
            LivePrim {
                root: 101,
                local_id: 101,
                position: [30.0, 30.0, 1.0],
                owner: alice,
                group: Uuid::nil(),
                parts: 1,
                temporary: true,
                selected: true,
            },
        ];
        let counts = prim_counts(
            &map,
            &groups,
            &selected,
            &live,
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        let id = map.at_metres(10.0, 10.0).unwrap().id;
        assert_eq!(
            counts[&id],
            PrimCounts {
                owner: 3,
                group: 0,
                others: 0,
                selected: 3,
                total: 3,
                simulator: 3,
            }
        );
    }

    #[test]
    fn a_sitting_avatar_counts_the_group_as_selected() {
        let alice = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let map = ParcelMap::test_cover(alice, 0);
        let mut root = crate::xml::blank_part();
        root.owner_id = alice;
        root.group_position = [10.0, 10.0, 1.0];
        root.local_id = 7;
        let mut child = crate::xml::blank_part();
        child.local_id = 8;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        }];
        let live = [LivePrim {
            root: 9,
            local_id: 9,
            position: [20.0, 20.0, 1.0],
            owner: alice,
            group: Uuid::nil(),
            parts: 1,
            temporary: false,
            selected: false,
        }];
        let mut sitting = HashSet::new();
        sitting.insert(7);
        sitting.insert(9);
        let counts = prim_counts(
            &map,
            &groups,
            &HashSet::new(),
            &live,
            &HashMap::new(),
            &HashSet::new(),
            &sitting,
            &HashSet::new(),
        );
        let id = map.at_metres(10.0, 10.0).unwrap().id;
        assert_eq!(
            counts[&id],
            PrimCounts {
                owner: 3,
                group: 0,
                others: 0,
                selected: 3,
                total: 3,
                simulator: 3,
            }
        );
    }

    #[test]
    fn an_attachment_is_not_counted() {
        let alice = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let map = ParcelMap::test_cover(alice, 0);
        let mut root = crate::xml::blank_part();
        root.owner_id = alice;
        root.group_position = [10.0, 10.0, 1.0];
        root.local_id = 7;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root],
        }];
        let live = [LivePrim {
            root: 9,
            local_id: 9,
            position: [20.0, 20.0, 1.0],
            owner: alice,
            group: Uuid::nil(),
            parts: 1,
            temporary: false,
            selected: false,
        }];
        let mut attached = HashSet::new();
        attached.insert(7);
        attached.insert(9);
        let counts = prim_counts(
            &map,
            &groups,
            &HashSet::new(),
            &live,
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
            &attached,
        );
        let id = map.at_metres(10.0, 10.0).unwrap().id;
        assert_eq!(counts[&id], PrimCounts::default());
    }

    #[test]
    fn a_posed_owner_overlay_moves_the_bucket() {
        let alice = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let bob = uuid::uuid!("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
        let map = ParcelMap::test_cover(alice, 0);
        let mut root = crate::xml::blank_part();
        root.owner_id = bob;
        root.group_position = [10.0, 10.0, 1.0];
        root.local_id = 7;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root],
        }];
        let mut posed = HashMap::new();
        posed.insert(
            7,
            PosedRoot {
                position: [10.0, 10.0, 1.0],
                owner: alice,
                group: Uuid::nil(),
            },
        );
        let counts = prim_counts(
            &map,
            &groups,
            &HashSet::new(),
            &[],
            &posed,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        let id = map.at_metres(10.0, 10.0).unwrap().id;
        assert_eq!(
            counts[&id],
            PrimCounts {
                owner: 1,
                group: 0,
                others: 0,
                selected: 0,
                total: 1,
                simulator: 1,
            }
        );
    }

    /// The overlay's group column is the only thing that can fill the Group
    /// bucket here: the parcel carries a land group, the stored root a
    /// different one, and the posed root the land group's — the part must
    /// land in the group bucket; posed with a third group it must fall to
    /// others, and without an overlay the stored group decides, so reverting
    /// the read in `prim_counts` to the stored group reddens this test.
    #[test]
    fn a_posed_group_overlay_moves_the_group_bucket() {
        let alice = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let bob = uuid::uuid!("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb");
        let land_group = uuid::uuid!("cccccccc-cccc-cccc-cccc-cccccccccccc");
        let stored_group = uuid::uuid!("dddddddd-dddd-dddd-dddd-dddddddddddd");
        let third_group = uuid::uuid!("eeeeeeee-eeee-eeee-eeee-eeeeeeeeeeee");
        let mut map = ParcelMap::test_cover(alice, 0);
        map.set_group(land_group);
        let mut root = crate::xml::blank_part();
        root.owner_id = bob;
        root.group_id = stored_group;
        root.group_position = [10.0, 10.0, 1.0];
        root.local_id = 7;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root],
        }];
        let mut posed = HashMap::new();
        posed.insert(
            7,
            PosedRoot {
                position: [10.0, 10.0, 1.0],
                owner: bob,
                group: land_group,
            },
        );
        let counts = prim_counts(
            &map,
            &groups,
            &HashSet::new(),
            &[],
            &posed,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        let id = map.at_metres(10.0, 10.0).unwrap().id;
        assert_eq!(
            counts[&id],
            PrimCounts {
                owner: 0,
                group: 1,
                others: 0,
                selected: 0,
                total: 1,
                simulator: 1,
            },
            "the posed group joins the parcel's land-group bucket"
        );
        // The simwide total is the land owner's whatever the object carries,
        // so simulator stays 1 in the two runs below.
        let mut wrong = HashMap::new();
        wrong.insert(
            7,
            PosedRoot {
                position: [10.0, 10.0, 1.0],
                owner: bob,
                group: third_group,
            },
        );
        let counts = prim_counts(
            &map,
            &groups,
            &HashSet::new(),
            &[],
            &wrong,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(
            counts[&id],
            PrimCounts {
                owner: 0,
                group: 0,
                others: 1,
                selected: 0,
                total: 1,
                simulator: 1,
            },
            "a posed group the parcel does not carry falls to others"
        );
        let counts = prim_counts(
            &map,
            &groups,
            &HashSet::new(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        assert_eq!(
            counts[&id],
            PrimCounts {
                owner: 0,
                group: 0,
                others: 1,
                selected: 0,
                total: 1,
                simulator: 1,
            },
            "without an overlay the stored group decides, and it is not the land group's"
        );
    }

    #[test]
    fn a_posed_position_overlay_moves_the_count_across_the_boundary() {
        let alice = uuid::uuid!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
        let map = ParcelMap::test_east_west(alice, 0);
        let mut root = crate::xml::blank_part();
        root.owner_id = alice;
        root.group_position = [10.0, 10.0, 1.0];
        root.local_id = 7;
        let groups = vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root],
        }];
        let mut posed = HashMap::new();
        posed.insert(
            7,
            PosedRoot {
                position: [200.0, 10.0, 1.0],
                owner: alice,
                group: Uuid::nil(),
            },
        );
        let counts = prim_counts(
            &map,
            &groups,
            &HashSet::new(),
            &[],
            &posed,
            &HashSet::new(),
            &HashSet::new(),
            &HashSet::new(),
        );
        let west = map.at_metres(10.0, 10.0).unwrap().id;
        let east = map.at_metres(200.0, 10.0).unwrap().id;
        // The posed root left the west parcel and landed on the east one. Both
        // parcels are alice's, so the simwide total is 1 on either and the
        // bucket fields, not the simwide, carry the move.
        assert_eq!(counts[&west].total, 0, "the posed root left the west");
        assert_eq!(counts[&east].total, 1, "the posed root landed on the east");
        assert_eq!(counts[&east].owner, 1, "alice owns east, her bucket");
    }

    /// `fixtures/prim-count/observations.json`, relative to this crate: what
    /// the pinned `PrimCountModule` (AddObject 167–219, the getters 253–411
    /// and Recount 445–480) answered for each case's final declarative
    /// state, recorded by `cargo xtask prim-count generate` at the row's pin.
    /// Every case is rebuilt here — the parcels become the map, the objects
    /// become admitted groups in their counted state, and the selected,
    /// sitting and attached flags become the three sets keyed by the root's
    /// local id — and all six counts the module records for every parcel are
    /// compared, not a total alone.
    #[test]
    fn the_tally_matches_every_recorded_pin_case() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/prim-count/observations.json");
        let text = std::fs::read_to_string(&path).expect("the fixture reads");
        let fixture: Fixture = serde_json::from_str(&text).expect("the fixture parses");
        assert!(!fixture.cases.is_empty(), "the fixture carries cases");
        for case in &fixture.cases {
            assert!(!case.objects.is_empty(), "{} records objects", case.id);
            assert!(!case.counts.is_empty(), "{} records counts", case.id);
            assert_eq!(
                case.counts.len(),
                case.parcels.len(),
                "{} records a count for every parcel it seeds",
                case.id
            );
            let mut recorded_sides: Vec<&str> = case
                .counts
                .iter()
                .map(|recorded| recorded.side.as_str())
                .collect();
            let mut parcel_sides: Vec<&str> = case
                .parcels
                .iter()
                .map(|parcel| parcel.side.as_str())
                .collect();
            recorded_sides.sort_unstable();
            parcel_sides.sort_unstable();
            assert_eq!(
                recorded_sides, parcel_sides,
                "{} records counts for exactly its parcels",
                case.id
            );
            let map = replay_map(case);
            let (groups, selected, sitting, attached) = replay_groups(case);
            let counts = prim_counts(
                &map,
                &groups,
                &selected,
                &[],
                &HashMap::new(),
                &HashSet::new(),
                &sitting,
                &attached,
            );
            for recorded in &case.counts {
                let side = case
                    .parcels
                    .iter()
                    .find(|parcel| parcel.side == recorded.side)
                    .unwrap_or_else(|| panic!("{} records side {}", case.id, recorded.side));
                let id = fixture_uuid(&side.global_id);
                assert_eq!(
                    counts[&id],
                    PrimCounts {
                        owner: recorded.owner,
                        group: recorded.group,
                        others: recorded.others,
                        selected: recorded.selected,
                        total: recorded.total,
                        simulator: recorded.simulator,
                    },
                    "{} on {}",
                    case.id,
                    recorded.side
                );
            }
        }
    }

    /// One case of the fixture: the layout the oracle's land channel served,
    /// the parcels it seeded and the objects it added, beside the counts the
    /// module answered for each parcel.
    #[derive(serde::Deserialize)]
    struct Fixture {
        cases: Vec<RecordedCase>,
    }

    #[derive(serde::Deserialize)]
    struct RecordedCase {
        id: String,
        layout: String,
        parcels: Vec<RecordedParcel>,
        objects: Vec<RecordedObject>,
        counts: Vec<RecordedCounts>,
    }

    #[derive(serde::Deserialize)]
    struct RecordedParcel {
        side: String,
        #[serde(rename = "globalId")]
        global_id: String,
        owner: String,
        group: Option<String>,
    }

    /// The object's final state: the owner and group the parts carry, the
    /// part positions in order, and the three flags the tally reads. The
    /// local ids are the replay's own; the fixture records state, not ids.
    #[derive(serde::Deserialize)]
    struct RecordedObject {
        owner: String,
        group: Option<String>,
        parts: Vec<[f32; 3]>,
        temporary: bool,
        selected: bool,
        sitting: bool,
        attached: bool,
    }

    #[derive(serde::Deserialize)]
    struct RecordedCounts {
        side: String,
        owner: i32,
        group: i32,
        others: i32,
        selected: i32,
        total: i32,
        simulator: i32,
    }

    fn fixture_uuid(text: &str) -> Uuid {
        text.parse().expect("the fixture's uuid")
    }

    /// The case's land as a map: `cover` is one parcel over the whole region
    /// and `east-west` splits it at 128 m the way the oracle's `At` did, with
    /// the fixture's own ids, owners and groups.
    fn replay_map(case: &RecordedCase) -> ParcelMap {
        let mut map = ParcelMap::empty([256, 256]).expect("region");
        let east_west = case.layout == "east-west";
        for (index, parcel) in case.parcels.iter().enumerate() {
            let mut data = super::super::Parcel::estate_land(fixture_uuid(&parcel.owner), CLAIM);
            data.id = fixture_uuid(&parcel.global_id);
            data.group = parcel
                .group
                .as_deref()
                .map(fixture_uuid)
                .unwrap_or_else(Uuid::nil);
            data.local_id = index as i32 + 1;
            data.area = if east_west { 128 * 256 } else { 256 * 256 };
            data.simwide_area = 256 * 256;
            map.parcels.push(data);
        }
        let width = map.width;
        let height = map.cells.len() / width;
        let cells = Arc::make_mut(&mut map.cells);
        for y in 0..height {
            for x in 0..width {
                cells[y * width + x] = if east_west && x >= width / 2 { 2 } else { 1 };
            }
        }
        map
    }

    /// The case's objects as admitted groups in their counted state, beside
    /// the selected, sitting and attached sets keyed by each root's local id.
    fn replay_groups(
        case: &RecordedCase,
    ) -> (Vec<ObjectGroup>, HashSet<u32>, HashSet<u32>, HashSet<u32>) {
        let mut groups = Vec::new();
        let mut selected = HashSet::new();
        let mut sitting = HashSet::new();
        let mut attached = HashSet::new();
        let mut next = 1u32;
        for object in &case.objects {
            let owner = fixture_uuid(&object.owner);
            let group = object
                .group
                .as_deref()
                .map(fixture_uuid)
                .unwrap_or_else(Uuid::nil);
            let root = next;
            next += object.parts.len() as u32;
            let mut parts = Vec::new();
            for (index, position) in object.parts.iter().enumerate() {
                let mut part = crate::xml::blank_part();
                part.owner_id = owner;
                part.group_id = group;
                part.group_position = *position;
                part.local_id = root + index as u32;
                if index == 0 && object.temporary {
                    part.flags = TEMPORARY_ON_REZ;
                }
                parts.push(part);
            }
            groups.push(ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts,
            });
            if object.selected {
                selected.insert(root);
            }
            if object.sitting {
                sitting.insert(root);
            }
            if object.attached {
                attached.insert(root);
            }
        }
        (groups, selected, sitting, attached)
    }

    #[test]
    fn claim_dates_use_encode2() {
        assert_eq!(format_unix(0), None);
        assert_eq!(
            format_unix(1_700_000_000).as_deref(),
            Some("2023-11-14T22:13:20Z")
        );
        assert_eq!(format_unix(CLAIM).as_deref(), Some("2026-11-26T06:25:48Z"));
        assert_eq!(format_unix(86_400).as_deref(), Some("1970-01-02"));
    }

    #[test]
    fn strings_escape_apostrophe_and_reals_use_an_exponent() {
        let mut escaped = Vec::new();
        escape("Bob's Place", &mut escaped);
        assert_eq!(escaped, b"Bob&apos;s Place");
        escaped.clear();
        escape(r"C:\land", &mut escaped);
        assert_eq!(escaped, br"C:\land");
        assert_eq!(format_single(-4.371139e-8), "-4.371139E-08");
        assert_eq!(format_single(1e-5), "1E-05");
        assert_eq!(format_single(1e9), "1E+09");
        assert_eq!(format_single(f32::INFINITY), "Infinity");
        assert_eq!(format_single(f32::NEG_INFINITY), "-Infinity");
    }

    #[tokio::test]
    async fn bounding_box_heights_follow_each_metre_corner() {
        let mut map = ParcelMap::empty([32, 32]).unwrap();
        let mut bitmap = vec![0u8; 8];
        for (x, y) in [(1u32, 0u32), (2, 0), (1, 3), (2, 3)] {
            let n = y * 8 + x;
            bitmap[n as usize / 8] |= 1 << (n % 8);
        }
        map.insert(super::super::StoredParcel {
            data: super::super::Parcel::estate_land(ESTATE, CLAIM),
            bitmap,
        });
        let mut heights = vec![0.0f32; 32 * 32];
        heights[4] = 12.5;
        heights[4 * 32] = 99.0;
        heights[15 * 32 + 11] = 40.5;
        heights[11 * 32 + 15] = 7.0;
        let heightmap = super::Heightmap::from_cells(32, 32, heights);
        map.update_geometry(Some(&heightmap));
        let local_id = map.parcels()[0].local_id;
        let send = ParcelPropertiesSend {
            sequence_id: 0,
            snap_selection: false,
            request_result: 0,
            region_flags: 0,
            tax_free: false,
            object_capacity: 15_000,
            object_bonus: 1.0,
            prims: PrimCounts::default(),
            agent_environment_version: 0,
        };
        let bytes = map.parcel_properties(local_id, &send).unwrap();
        let xml = String::from_utf8(bytes).unwrap();
        assert!(
            xml.contains(
                "<key>AABBMin</key><array><real>4</real><real>0</real><real>12.5</real></array>"
            ),
            "{xml}"
        );
        assert!(
            xml.contains(
                "<key>AABBMax</key><array><real>12</real><real>16</real><real>40.5</real></array>"
            ),
            "{xml}"
        );
        assert!(!xml.contains("<real>99</real>"));
        assert!(!xml.contains("<real>7</real>"));
    }

    #[tokio::test]
    async fn parcel_element_bytes_grow_with_the_region() {
        let cases = [(2048u32, 46_750usize), (2560, 71_326), (4096, 177_823)];
        for (edge, expected) in cases {
            let mut map = open_parcels_at(None, REGION, [edge, edge], ESTATE, CLAIM)
                .await
                .unwrap();
            map.update_geometry(None);
            let local_id = map.parcels()[0].local_id;
            let send = ParcelPropertiesSend {
                sequence_id: 0,
                snap_selection: false,
                request_result: 0,
                region_flags: 0,
                tax_free: false,
                object_capacity: 15_000,
                object_bonus: 1.0,
                prims: PrimCounts::default(),
                agent_environment_version: 0,
            };
            let bytes = map.parcel_properties(local_id, &send).unwrap();
            assert_eq!(bytes.len(), expected, "{edge} m");
        }
    }

    #[tokio::test]
    async fn send_land_properties_matches_each_captured_element() {
        let copy = CopiedStore::new("regionstore/objects.db");
        let pool = ferroan_db::Pool::open(
            ferroan_db::Backend::Sqlite,
            &copy.connection(),
            &["RegionStore"],
        )
        .await
        .unwrap();
        sqlx::raw_sql(include_str!("../../../../fixtures/regionstore/parcels.sql"))
            .execute(pool.sqlite().unwrap())
            .await
            .unwrap();
        pool.close().await;
        let mut map = open_parcels_at(Some(&copy.connection()), REGION, [256, 256], ESTATE, CLAIM)
            .await
            .unwrap();
        let height = InitialTerrain::PinheadIsland.generate(256, 256).unwrap();
        map.update_geometry(Some(&height));
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/parcel-properties");
        let moments = [
            ("arrival.bin", "Your Parcel", 0, 0, "KAAgSw=="),
            ("request-cell.bin", "West", 7, 0, "gACABA=="),
            ("request-span-west.bin", "West", 8, 1, "gACABA=="),
            ("request-span-east.bin", "East", 8, 1, "gACABA=="),
            ("walk.bin", "East", 0, 0, "gACABA=="),
        ];
        let mut saw_empty_uuid = false;
        for (file, name, sequence, result, flags) in moments {
            let local_id = map
                .parcels()
                .iter()
                .find(|parcel| parcel.name == name)
                .unwrap()
                .local_id;
            let send = ParcelPropertiesSend {
                sequence_id: sequence,
                snap_selection: false,
                request_result: result,
                region_flags: 0,
                tax_free: false,
                object_capacity: 15_000,
                object_bonus: 1.0,
                prims: PrimCounts::default(),
                agent_environment_version: 0,
            };
            let got = map.parcel_properties(local_id, &send).unwrap();
            let expected = std::fs::read(root.join(file)).unwrap();
            assert_eq!(
                got,
                expected,
                "{file} first difference at {}",
                mismatch(&got, &expected)
            );
            assert!(
                got.windows(b"<integer />".len())
                    .any(|window| window == b"<integer />"),
                "{file} zero integer"
            );
            // West's buyer, group, media and snapshot ids are all set. Arrival
            // and East carry Encode2's empty uuid.
            saw_empty_uuid |= got
                .windows(b"<uuid />".len())
                .any(|window| window == b"<uuid />");
            let flags = format!("<binary>{flags}</binary>");
            assert!(
                got.windows(flags.len())
                    .any(|window| window == flags.as_bytes()),
                "{file} flags binary"
            );
            assert!(
                got.windows(b"<key>Bitmap</key><binary>".len())
                    .any(|window| window == b"<key>Bitmap</key><binary>"),
                "{file} bitmap"
            );
            assert!(
                got.windows(b"<key>AABBMax</key><array><real>".len())
                    .any(|window| window == b"<key>AABBMax</key><array><real>"),
                "{file} vector"
            );
        }
        assert!(saw_empty_uuid, "an empty uuid");

        let mut last = std::collections::HashMap::new();
        let cell = map.properties_request(
            ESTATE,
            PropertiesRequest {
                west: 5.0,
                south: 1.0,
                east: 6.0,
                north: 2.0,
                sequence_id: 7,
                snap_selection: false,
            },
            0,
            &mut last,
        );
        assert_eq!(
            cell,
            vec![std::fs::read(root.join("request-cell.bin")).unwrap()]
        );
        let span = map.properties_request(
            ESTATE,
            PropertiesRequest {
                west: 4.0,
                south: 0.0,
                east: 12.0,
                north: 4.0,
                sequence_id: 8,
                snap_selection: false,
            },
            0,
            &mut last,
        );
        assert_eq!(
            span,
            vec![
                std::fs::read(root.join("request-span-west.bin")).unwrap(),
                std::fs::read(root.join("request-span-east.bin")).unwrap(),
            ]
        );
        let west_id = map
            .parcels()
            .iter()
            .find(|parcel| parcel.name == "West")
            .unwrap()
            .local_id;
        assert_eq!(last.get(&west_id), Some(&8));
        let snap = map.properties_request(
            ESTATE,
            PropertiesRequest {
                west: 5.0,
                south: 1.0,
                east: 6.0,
                north: 2.0,
                sequence_id: 0,
                snap_selection: true,
            },
            0,
            &mut last,
        );
        let xml = String::from_utf8(snap.into_iter().next().unwrap()).unwrap();
        assert!(
            xml.contains("<key>SequenceID</key><integer>8</integer>"),
            "{xml}"
        );
        assert!(
            xml.contains("<key>SnapSelection</key><boolean>1</boolean>"),
            "{xml}"
        );
        assert_eq!(last.get(&west_id), Some(&8));
        for (west, south, east, north) in [
            (-1.0, 0.0, 4.0, 4.0),
            (0.0, -1.0, 4.0, 4.0),
            (256.0, 0.0, 260.0, 4.0),
            (0.0, 0.0, 257.0, 4.0),
            (0.0, 256.0, 4.0, 260.0),
        ] {
            assert!(
                map.properties_request(
                    ESTATE,
                    PropertiesRequest {
                        west,
                        south,
                        east,
                        north,
                        sequence_id: 1,
                        snap_selection: false,
                    },
                    0,
                    &mut last,
                )
                .is_empty(),
                "{west},{south},{east},{north}"
            );
        }
    }

    #[test]
    fn half_metres_round_to_even() {
        assert_eq!(round_half_to_even(0.5), 0);
        assert_eq!(round_half_to_even(1.5), 2);
        assert_eq!(round_half_to_even(2.5), 2);
        assert_eq!(round_half_to_even(4.5), 4);
        assert_eq!(round_half_to_even(-0.5), 0);
        assert_eq!(round_half_to_even(-1.5), -2);
        assert_eq!(round_half_to_even(5.0), 5);
        assert_eq!(round_half_to_even(f32::NAN), 0);
        assert_eq!(round_half_to_even(f32::INFINITY), i32::MAX);
        assert_eq!(round_half_to_even(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(round_half_to_even(3.0e9), i32::MAX);
        assert_ne!(round_half_to_even(0.5), 1);
    }

    /// NaN rounds to 0, so the request is the parcel at the origin.
    #[test]
    fn a_non_finite_bound_selects_the_origin_parcel() {
        let map = two_parcels(256);
        let mut last = std::collections::HashMap::new();
        let got = names(&map.properties_request(
            ESTATE,
            PropertiesRequest {
                west: f32::NAN,
                south: f32::NAN,
                east: f32::NAN,
                north: f32::NAN,
                sequence_id: 1,
                snap_selection: false,
            },
            0,
            &mut last,
        ));
        assert_eq!(got, vec!["West".to_string()]);
    }

    #[test]
    fn a_banned_parcel_is_skipped_on_a_span_and_sent_for_one_cell() {
        let mut map = two_parcels(256);
        let owner = map.parcels[0].owner;
        let banned = uuid::uuid!("00000000-0000-0000-0000-000000000012");
        map.parcels[0].access.push(super::super::LandAccess {
            agent: banned,
            flags: ACCESS_BAN,
            expires: 0,
        });
        map.parcels[0].access.push(super::super::LandAccess {
            agent: owner,
            flags: ACCESS_BAN,
            expires: 0,
        });
        let mut last = std::collections::HashMap::new();
        let span = PropertiesRequest {
            west: 0.0,
            south: 0.0,
            east: 256.0,
            north: 4.0,
            sequence_id: 8,
            snap_selection: false,
        };
        let skipped = names(&map.properties_request(banned, span, 1_700_000_000, &mut last));
        assert_eq!(skipped, vec!["East".to_string()]);
        let single = b"<key>RequestResult</key><integer />";
        assert!(
            map.properties_request(banned, span, 1_700_000_000, &mut last)[0]
                .windows(single.len())
                .any(|window| window == single)
        );
        let both = names(&map.properties_request(owner, span, 1_700_000_000, &mut last));
        assert_eq!(both, vec!["West".to_string(), "East".to_string()]);
        let estate = names(&map.properties_request(ESTATE, span, 1_700_000_000, &mut last));
        assert_eq!(estate, vec!["West".to_string(), "East".to_string()]);
        map.set_tax_free(true);
        let free = names(&map.properties_request(banned, span, 1_700_000_000, &mut last));
        assert_eq!(free, vec!["West".to_string(), "East".to_string()]);
        map.set_tax_free(false);
        map.parcels[0].access[0].expires = 1_700_000_000;
        let expired = names(&map.properties_request(banned, span, 1_700_000_000, &mut last));
        assert_eq!(expired, vec!["West".to_string(), "East".to_string()]);
        map.parcels[0].access[0].expires = 1_700_000_001;
        let still = names(&map.properties_request(banned, span, 1_700_000_000, &mut last));
        assert_eq!(still, vec!["East".to_string()]);
        map.parcels[0].access[0].flags = 3;
        let both_flag = names(&map.properties_request(banned, span, 1_700_000_000, &mut last));
        assert_eq!(both_flag, vec!["West".to_string(), "East".to_string()]);
        map.parcels[0].access[0].flags = ACCESS_BAN;
        map.parcels[0].access[0].expires = 0;
        let cell = PropertiesRequest {
            west: 0.0,
            south: 0.0,
            east: 4.0,
            north: 4.0,
            sequence_id: 7,
            snap_selection: false,
        };
        let one = names(&map.properties_request(banned, cell, 1_700_000_000, &mut last));
        assert_eq!(one, vec!["West".to_string()]);
    }

    /// The estate row's owner and a manager stay in a span when West bans them.
    /// The INI owner that `open_parcels` stored first does not. An administrator
    /// uses the installed god rule and stays as well.
    #[test]
    fn a_stored_owner_and_a_banned_manager_stay_in_the_span() {
        let mut map = two_parcels(256);
        let stored = uuid::uuid!("00000000-0000-0000-0000-0000000000aa");
        let manager = uuid::uuid!("00000000-0000-0000-0000-0000000000bb");
        let ini = ESTATE;
        map.set_estate(Some(stored), vec![manager], false);
        for agent in [stored, manager, ini] {
            map.parcels[0].access.push(super::super::LandAccess {
                agent,
                flags: ACCESS_BAN,
                expires: 0,
            });
        }
        let mut last = std::collections::HashMap::new();
        let span = PropertiesRequest {
            west: 0.0,
            south: 0.0,
            east: 256.0,
            north: 4.0,
            sequence_id: 8,
            snap_selection: false,
        };
        assert_eq!(
            names(&map.properties_request(stored, span, 0, &mut last)),
            vec!["West".to_string(), "East".to_string()]
        );
        assert_eq!(
            names(&map.properties_request(manager, span, 0, &mut last)),
            vec!["West".to_string(), "East".to_string()]
        );
        assert_eq!(
            names(&map.properties_request(ini, span, 0, &mut last)),
            vec!["East".to_string()]
        );
        let god = uuid::uuid!("00000000-0000-0000-0000-0000000000cc");
        map.parcels[0].access.push(super::super::LandAccess {
            agent: god,
            flags: ACCESS_BAN,
            expires: 0,
        });
        map.set_administrator(std::sync::Arc::new(move |agent| agent == god));
        assert_eq!(
            names(&map.properties_request(god, span, 0, &mut last)),
            vec!["West".to_string(), "East".to_string()]
        );
    }

    /// `IsBannedFromLand_inner` returns on the first Ban entry for the agent.
    #[test]
    fn the_first_ban_entry_decides_whether_it_has_expired() {
        let mut map = two_parcels(256);
        let agent = uuid::uuid!("00000000-0000-0000-0000-000000000012");
        map.parcels[0].access.push(super::super::LandAccess {
            agent,
            flags: ACCESS_BAN,
            expires: 10,
        });
        map.parcels[0].access.push(super::super::LandAccess {
            agent,
            flags: ACCESS_BAN,
            expires: 0,
        });
        let mut last = std::collections::HashMap::new();
        let span = PropertiesRequest {
            west: 0.0,
            south: 0.0,
            east: 256.0,
            north: 4.0,
            sequence_id: 4,
            snap_selection: false,
        };
        assert_eq!(
            names(&map.properties_request(agent, span, 11, &mut last)),
            vec!["West".to_string(), "East".to_string()]
        );
        map.parcels[0].access[0].expires = 0;
        map.parcels[0].access[1].expires = 10;
        assert_eq!(
            names(&map.properties_request(agent, span, 11, &mut last)),
            vec!["East".to_string()]
        );
    }

    #[test]
    fn a_multi_parcel_reply_keeps_the_prefix_and_a_long_text_is_refused() {
        let _guard = limits_lock();
        let mut narrow = two_parcels(32);
        let mut last = std::collections::HashMap::new();
        let span = |edge: f32| PropertiesRequest {
            west: 0.0,
            south: 0.0,
            east: edge,
            north: 4.0,
            sequence_id: 3,
            snap_selection: false,
        };
        let replies = hits("parcel.reply", "drop");
        let none = narrow.properties_request(ESTATE, span(32.0), 0, &mut last);
        assert!(none.is_empty());
        assert_eq!(hits("parcel.reply", "drop"), replies + 1);
        // A scan that selects one parcel stays under the multi-parcel cap, even at zero.
        let only = narrow.parcels[0].local_id as u32;
        narrow.parcels.pop();
        Arc::make_mut(&mut narrow.cells).fill(only);
        let one = narrow.properties_request(ESTATE, span(32.0), 0, &mut last);
        assert_eq!(one.len(), 1);
        assert_eq!(hits("parcel.reply", "drop"), replies + 1);

        let wide = two_parcels(64);
        let prefix = names(&wide.properties_request(ESTATE, span(64.0), 0, &mut last));
        assert_eq!(prefix, vec!["West".to_string()]);
        assert_eq!(hits("parcel.reply", "drop"), replies + 2);
        let single = b"<key>RequestResult</key><integer />";
        assert!(
            wide.properties_request(ESTATE, span(64.0), 0, &mut last)[0]
                .windows(single.len())
                .any(|window| window == single)
        );

        let mut text = two_parcels(64);
        text.parcels[0].description = "x".repeat(9_000);
        let texts = hits("parcel.text", "refuse");
        let cell = PropertiesRequest {
            west: 0.0,
            south: 0.0,
            east: 4.0,
            north: 4.0,
            sequence_id: 7,
            snap_selection: false,
        };
        assert!(
            text.properties_request(ESTATE, cell, 0, &mut last)
                .is_empty()
        );
        assert_eq!(hits("parcel.text", "refuse"), texts + 1);
        let limit = text.text_limit;
        assert!(limit > TEXT_BYTES);
        if texts == 0 {
            let rendered = ferroan_diag::render();
            assert!(
                rendered.contains(&format!("configured={limit}")),
                "{rendered}"
            );
        }
    }

    fn two_parcels(edge: u32) -> ParcelMap {
        let mut map = ParcelMap::empty([edge, edge]).unwrap();
        let cells = (edge / 4) as usize;
        let mut left = vec![0u8; cells * cells / 8];
        let mut right = vec![0u8; cells * cells / 8];
        for x in 0..cells / 2 {
            set_cell(&mut left, cells, x, 0);
            set_cell(&mut right, cells, cells / 2 + x, 0);
        }
        let mut west = super::super::Parcel::estate_land(
            uuid::uuid!("00000000-0000-0000-0000-000000000001"),
            1_700_000_000,
        );
        west.name = "West".into();
        west.flags = USE_BAN_LIST;
        let mut east = super::super::Parcel::estate_land(
            uuid::uuid!("00000000-0000-0000-0000-000000000003"),
            1_700_000_000,
        );
        east.name = "East".into();
        map.insert(super::super::StoredParcel {
            data: west,
            bitmap: left,
        });
        map.insert(super::super::StoredParcel {
            data: east,
            bitmap: right,
        });
        map.set_estate(Some(ESTATE), Vec::new(), false);
        map.update_geometry(None);
        map
    }

    /// Width 1 and height `u32::MAX`. The reported size is that many `u32`s,
    /// built before `land_bitmap`. An empty cell slice writes nothing, and a
    /// 256 m map writes `cells.len() / 8` bytes.
    #[test]
    fn f052_land_bitmap() {
        let bytes = [
            0x01, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00,
        ];
        let width = u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize;
        let height = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let local_id = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        assert_eq!((width, height, local_id), (1, u32::MAX as usize, 0));
        let reported = width
            .saturating_mul(height)
            .saturating_mul(std::mem::size_of::<u32>());
        assert_eq!(reported, 17_179_869_180);
        assert!(land_bitmap(&[], 0, local_id).is_empty());
        assert!(land_bitmap(&[], width, local_id).is_empty());
        let map = super::super::ParcelMap::empty([256, 256]).unwrap();
        let bitmap = land_bitmap(&map.cells, map.width, 1);
        assert_eq!(bitmap.len(), map.cells.len() / 8);
    }

    fn set_cell(bitmap: &mut [u8], stride: usize, x: usize, y: usize) {
        let n = y * stride + x;
        bitmap[n / 8] |= 1 << (n % 8);
    }

    fn names(elements: &[Vec<u8>]) -> Vec<String> {
        elements
            .iter()
            .map(|element| {
                let xml = String::from_utf8(element.clone()).unwrap();
                let key = "<key>Name</key><string>";
                let start = xml.find(key).unwrap() + key.len();
                let end = xml[start..].find("</string>").unwrap();
                xml[start..start + end].to_string()
            })
            .collect()
    }

    fn hits(id: &str, action: &str) -> u64 {
        super::super::limit_hits(id, action)
    }

    fn limits_lock() -> std::sync::MutexGuard<'static, ()> {
        super::super::limits_lock()
    }

    fn mismatch(got: &[u8], expected: &[u8]) -> String {
        let index = got
            .iter()
            .zip(expected.iter())
            .position(|(left, right)| left != right)
            .unwrap_or(got.len().min(expected.len()));
        let end = (index + 48).min(got.len());
        let text = String::from_utf8_lossy(&got[index..end]);
        format!("{index} ({text})")
    }
}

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
// Ported to Rust for Ferroan from:
//   Source/OpenSim.Region.CoreModules/World/Land/LandManagementModule.cs
//     (Subdivide 1229-1324, JoinDivideAllowed 1331-1336,
//      ClientOnParcelDivideRequest 1695-1698, AddLandObject 739-828,
//      UpdateLandObject 252-275, GetLandObject 1023-1053,
//      FinalizeLandPrimCountUpdate 1157-1193)
//   Source/OpenSim.Region.CoreModules/World/Land/LandObject.cs
//     (ContainsPoint 399-409, Copy 412-419, UpdateGeometryValues 1203-1331,
//      ForceUpdateLandInfo 1188-1192, SetLandBitmap 1342-1346,
//      GetSquareLandBitmap 1365-1369, ModifyLandBitmapSquare 1381-1407,
//      SendLandUpdateToClient 995-999, SendLandUpdateToAvatarsOverMe
//      1002-1005 and 1007-1026)
//   Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs
//     (CanEditParcelProperties 1405-1411,
//      GenericParcelOwnerPermission 1138-1152, IsEstateManager 674-681,
//      IsAdministrator 617-631, IsGridAdministrator 641-660)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// LandingType and GroupPowers follow OpenMetaverse at libopenmetaverse
// a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b (NuGet UtopiaSkye.OpenMetaverse
// 1.2.9), read out of the assembly, not from a viewer.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `LandManagementModule.Subdivide`: chop a proper subset of one parcel out.
//!
//! The UDP `ParcelDivide` reaches this through `HandleParcelDivide`
//! (`LLClientView.cs` 10883-10890) and `ClientOnParcelDivideRequest`
//! (1695-1698). Nothing here sends: the caller reads [`Subdivide`] and makes
//! the two `SendLandUpdateToAvatarsOverMe` calls (1320-1321) and the
//! `ForEachClient(SendParcelOverlay)` (1322) the pin makes.
//!
//! The observations behind each branch are in
//! [fixtures/parcel-divide](../../../../fixtures/parcel-divide/README.md),
//! recorded by `tools/parcel-divide-oracle` from the pinned method.

use std::collections::HashMap;
use std::sync::Arc;

use ferroan_diag::{Kind, PARCEL_DIVIDE_WALK};
use uuid::Uuid;

use crate::client_flags::PermissionMode;

use super::{Parcel, ParcelMap, edit};

/// `Constants.LandUnit` (Constants.cs 56): a parcel's cells are four metres
/// across, and every bound the pin divides by it.
pub const LAND_UNIT: i32 = 4;

/// `UpdateGeometryValues` (1329-1330): `LandData.Area = tempArea * LandUnit *
/// LandUnit`, one parcel cell worth of square metres.
const CELL_SQUARE_METRES: i32 = LAND_UNIT * LAND_UNIT;

/// `OpenMetaverse.LandingType`, read out of the 1.2.9 assembly. `Direct` is
/// **not** zero: the pin's "invalidate landing point" writes 2, and the
/// parent's own test compares against `LandingPoint`, 1
/// (`LandManagementModule.cs` 1280 and 1301).
pub mod landing {
    /// `LandingType.None`.
    pub const NONE: u8 = 0;
    /// `LandingType.LandingPoint`: the parcel carries a visitor landing point.
    pub const LANDING_POINT: u8 = 1;
    /// `LandingType.Direct`: land on the parcel's ground with no point.
    pub const DIRECT: u8 = 2;
}

/// The region's answers to the pin's two permission questions on this path.
///
/// Every field is a named C# call; the doc on each names it and its line.
pub struct DivideContext<'a> {
    /// `remote_client.AgentId`, which `ClientOnParcelDivideRequest` (1697)
    /// passes as `attempting_user_id`.
    pub agent: Uuid,
    /// `PermissionsModule.IsGroupMember` (530-544), the group term of
    /// `GenericParcelOwnerPermission` (1143-1144). `None` is no membership.
    pub memberships: &'a dyn Fn(Uuid) -> Option<u64>,
    /// `PermissionsModule.IsAdministrator(agent)` (617-631), the rule the
    /// region installs from `StaffGate`. Folded once by the caller, as
    /// [`edit::EditContext::administrator`] is.
    pub administrator: bool,
    /// The permissions module's mode. [`PermissionMode::Enforce`] keeps the
    /// folded rules; bypass and no module answer through
    /// [`edit::parcel_owner_permission`]'s mode arms and through
    /// `Scene.Permissions.cs` 911-923 and 942-953.
    pub permissions: PermissionMode,
    /// `EstateSettings.IsEstateManagerOrOwner(agent)` (376-379), read by
    /// `PermissionsModule.IsEstateManager` (674-681) — the second term of
    /// `JoinDivideAllowed`.
    pub estate_staff: bool,
    /// `RegionInfo.RegionSettings.AllowLandJoinDivide` (RegionSettings.cs
    /// 169-176), the first gate. The field initializer is true, so a missing
    /// settings row admits every caller.
    pub allow_land_join_divide: bool,
}

/// What one `Subdivide` stored, and the map that holds it.
///
/// No `Debug` or `PartialEq`: [`ParcelMap`] carries neither, and the two
/// parcels this holds are what a test and a fixture compare.
pub struct Subdivide {
    /// The parent as `UpdateLandObject` (1313) stored it: its cells less the
    /// selection, its area recounted, and its landing point reset when the
    /// point left the parent.
    pub parent: Parcel,
    /// The new parcel as `AddLandObject` (1316) stored it, carrying the local
    /// id `m_lastLandLocalID + 1` gave it and a fresh `GlobalID`.
    pub created: Parcel,
    /// The map after both writes. The cell grid moved the selection to the new
    /// local id, both areas and every `SimwideArea` are recounted, and the
    /// estate row stays shared as [`ParcelMap::replaced`] leaves it.
    pub map: ParcelMap,
}

impl ParcelMap {
    /// `LandManagementModule.Subdivide` (1229-1324).
    ///
    /// `west`, `south`, `east` and `north` are the packet's four bounds in
    /// whole metres, as `HandleParcelDivide` rounds them. The selection is
    /// `[west, east) x [south, north)` in metres and `[west/4, east/4) x
    /// [south/4, north/4)` in four-metre cells, both ends exclusive
    /// (`ModifyLandBitmapSquare` 1391-1398).
    ///
    /// `None` is every return the pin makes before it stores anything: the
    /// first gate, a parcel the caller may not edit, a selection not wholly
    /// inside the region — the pin throws on a point past the edge (1031-1038)
    /// and its `Area <= 0` guard (1288-1289) refuses the empty bitmap an empty
    /// range yields — a selection that is not a proper subset of one parcel, a
    /// selection that holds no whole cell, and a cut the grid snap grows to the
    /// parent's own area, which the metre walk inside the parcel cannot see
    /// (1288's second term; fixture case
    /// `snapped_cut_whole_parcel_returns`). The pin sends no alert on any of
    /// them, and neither does this.
    pub fn subdivided(
        &self,
        west: i32,
        south: i32,
        east: i32,
        north: i32,
        ctx: &DivideContext<'_>,
    ) -> Option<Subdivide> {
        // 1231-1232: JoinDivideAllowed (1331-1336). With the region's
        // AllowLandJoinDivide on every caller passes; with it off only an
        // estate manager or an administrator does. The viewer only greys its
        // buttons out, so scripts and other clients reach this gate too.
        if !join_divide_allowed(ctx) {
            return None;
        }

        // 1237-1239: GetLandObject(start_x, start_y). A point past the region
        // edge throws there (1031-1038) and, this call being outside the loop's
        // catch, leaves the method; nothing is stored either way. A cell no
        // parcel holds throws too: the dictionary indexer at 1048 raises
        // KeyNotFoundException and the catch at 1050-1053 takes only
        // IndexOutOfRangeException, so that too leaves the method. 1041-1042
        // answers null only for an empty land list or a null grid. Every class
        // stores nothing, which is the whole this return shares with the pin.
        let start = land_at(self, west, south)?;
        let start_id = start.local_id;

        // 1241-1242: the parcel power. `CanEditParcelProperties` drops its
        // `allowManager` argument (PermissionsModule.cs 1410, TB233), so an
        // estate manager who neither owns the parcel nor is an administrator
        // is refused here even after the first gate admitted them. The
        // LandDivideJoin bit's own closing evidence is P5.30 (Q752); the call
        // is the pin's.
        if !edit::parcel_owner_permission(
            ctx.agent,
            start,
            edit::powers::LAND_DIVIDE_JOIN,
            ctx.administrator,
            ctx.permissions,
            ctx.memberships,
            // The `true` the pin passes at 1241, which 1410 drops (TB233).
            true,
        ) {
            return None;
        }

        // 1245-1262: every point of the selection has to be in the same parcel.
        // The count is in square metres and the walk sits inside a catch, so a
        // point past the region edge — where GetLandObject throws — returns.
        //
        // The bound is established here, before the walk, and not inside it.
        // The per-point check bounds the walk only while the inner range runs:
        // a packet can send North <= South — `divide_bound` saturates +Inf to
        // `i32::MAX`, so East alone reaches 2 147 483 647 — and the empty inner
        // range would leave the outer loop counting with no region check at
        // all. The debug codegen counts all of them; the release codegen
        // happens to hoist the invariant emptiness test above the loop and skip
        // it, which is the optimiser's choice and not a bound — docs/found/
        // Q649.md carries both measurements and the mutation proof. The pin
        // stores nothing for the class either way: the empty walk leaves area 0
        // and the empty bitmap's `Area <= 0` guard (1288-1289) refuses it.
        // Resolving the region's shape once and refusing a selection not wholly
        // inside it is the same observable, and it bounds the walk by the
        // region's square metres — 16,777,216 points at the 4096 m
        // `terrain.edge` allows and 65,536 at the 256 m the fixture uses. That
        // is sixteen times a region's cells, the walk counting metres and the
        // grid counting fours. No cap of Ferroan's sits on top of the region's
        // side: a span cap would refuse divides the pin admits, and the pin
        // walks the same selection at the same cost, so `terrain.edge` is the
        // whole of the bound. The refusal itself reports `parcel.divide-walk`
        // under the rule convention — the four bounds measured, the count that
        // broke the rule — so a refused divide leaves a readout where the
        // pin's walk catch leaves silence.
        //
        // The start-point read above put west and south inside already; the
        // four terms are the whole rectangle in one predicate, counted rather
        // than short-circuited so the readout carries how many broke it.
        let (size_x, size_y) = shape(self)?;
        let outside = usize::from(i64::from(west) < 0)
            + usize::from(i64::from(south) < 0)
            + usize::from(i64::from(east) > size_x)
            + usize::from(i64::from(north) > size_y);
        if outside > 0 {
            ferroan_diag::refuse(
                PARCEL_DIVIDE_WALK,
                Kind::Hard,
                4,
                outside as u64,
                "parcel-divide",
            );
            return None;
        }

        let mut area: i64 = 0;
        for x in west..east {
            for y in south..north {
                let cell = land_at(self, x, y)?;
                if cell.local_id != start_id {
                    return None;
                }
                area += 1;
            }
        }

        // 1264-1269: a selection that is the whole parcel or larger is a
        // replace, and the pin keeps what it has.
        if area >= i64::from(start.area) {
            return None;
        }

        // 1272-1282: LandObject.Copy (412-419) takes the whole LandData, then
        // the five writes. The new parcel is the parent's in every field the
        // packet does not carry: owner, group, name, description, sale, pass,
        // media, access list and the three avatar settings.
        let mut created = start.clone();
        // UUID.Random (1275). Non-deterministic, so the fixture records its
        // shape and that it differs from the parent's, not its value.
        created.id = Uuid::new_v4();
        // 1276: dwell is the new parcel's own from here; the pin does not carry
        // the parent's over.
        created.dwell = 0.0;
        // 1278: Clear "Show in search" on the cut out parcel to prevent
        // double-charging.
        created.flags &= !edit::flags::SHOW_DIRECTORY;
        // 1280-1282: invalidate the landing point. LandingType.Direct is 2,
        // not 0 (OpenMetaverse 1.2.9).
        created.landing_type = landing::DIRECT;
        created.location = [0.0; 3];
        created.look_at = [0.0; 3];

        // 1284: SetLandBitmap(GetSquareLandBitmap(start, end)), which fills a
        // fresh bitmap over the selection and then ForceUpdateLandInfo. A
        // selection that holds no whole four-metre cell — a point, an east
        // bound west of its own start off the grid — gives a parcel of no
        // land, and 1288-1289 refuses it rather than store one.
        let selection = selection_cells(self, west, south, east, north)?;
        let created_area = CELL_SQUARE_METRES
            .checked_mul(i32::try_from(selection.len()).ok()?)
            .filter(|area| *area > 0);
        let Some(created_area) = created_area else {
            return None; // Area <= 0: a selection that holds no whole cell
        };
        // 1288's second term: `newLandData.Area >= startLandData.Area` refuses
        // a replace the walk let through. The snap is the only route to it — the
        // selection is a proper subset of the parcel, so the walk's own count
        // is short of the parent's area, the replace test at 1264-1269 having
        // just checked it — but the cut integer-divides each bound by LandUnit
        // first (LandObject.cs 1391-1394), and a walk that starts inside cell 0
        // and runs to the far edge snaps out to the parcel's whole cell span:
        // fixture case `snapped_cut_whole_parcel_returns` walks 253 x 253 =
        // 64 009 square metres over [3, 256) and snaps to all 65 536. Without
        // this term the store would move the parent's every cell and leave it a
        // parcel of no land.
        if created_area >= start.area {
            return None;
        }

        // 1291-1297: the subdivision area of the original to false. The parent
        // keeps every cell it had except the selection, so its bitmap loses
        // exactly those and ForceUpdateLandInfo recounts its area — which
        // `recount_areas` below does for both parcels from the moved grid.
        let mut parent = start.clone();

        // 1299-1311: a landing point now on the new parcel is the parent's no
        // more. The pin reads ContainsPoint (399-409) after the parent's
        // bitmap lost the selection (1295) and before UpdateLandObject
        // stores the parent (1313), so a point inside the selection no longer
        // counts as inside the parent. The comment at 1299-1300 is the reason:
        // a reset after the store was lost on restart and visitors to the
        // parent landed on the new parcel.
        if parent.landing_type == landing::LANDING_POINT {
            // (int) on a float truncates toward zero; a NaN answers 0 and an infinite
            // one saturates in both — `tools/parcel-divide-oracle/probe/round.txt` 2-4
            let x = parent.location[0] as i32;
            let y = parent.location[1] as i32;
            if !contains_after_split(self, start_id, &selection, x, y) {
                parent.landing_type = landing::DIRECT;
                parent.location = [0.0; 3];
                parent.look_at = [0.0; 3];
            }
        }

        // 1313-1316 and AddLandObject (739-828, its local id at 755).
        // `m_lastLandLocalID` is the
        // highest local id the load and every earlier add wrote, so the new
        // parcel takes `parcels.len() + 1` and is appended: the cell map
        // indexes parcels from the vector position (overlay.rs 105), so an
        // insert in the middle would mislabel every parcel after it.
        let mut parcels = self.parcels.clone();
        let index = parcels
            .iter()
            .position(|stored| stored.local_id == start_id)?;
        let new_id = parcels.len().checked_add(1)?;
        let new_id = i32::try_from(new_id).ok()?;
        created.local_id = new_id;
        parent.local_id = start_id;
        parcels[index] = parent;
        parcels.push(created);

        // The overlap check AddLandObject runs at 769-790 cannot refuse here:
        // the parent's bitmap lost the selection at 1295 before this add,
        // which is what lets the two parcels share no cell. Ferroan holds one
        // grid rather than two bitmaps, so moving the cells is the whole
        // geometry change and the grid is what both the wire bitmap
        // (properties.rs 837) and the viewer overlay (overlay.rs 84) read.
        //
        // A split is the one parcel edit that moves cells, so unlike
        // `replaced` it cannot share the grid: it takes a copy. The grid is
        // four bytes per cell, 4 MiB at the 4096 m edge `check_edge` allows,
        // and a subdivide is a viewer action, not a per-frame one.
        let mut cells = Arc::clone(&self.cells);
        let grid = Arc::make_mut(&mut cells);
        for &cell in &selection {
            if let Some(slot) = grid.get_mut(cell) {
                *slot = new_id.max(0) as u32;
            }
        }

        // ForceUpdateLandInfo (1188-1192) recounts both parcels from the grid,
        // and the TriggerParcelPrimCountUpdate SendLandUpdateToAvatarsOverMe
        // runs (1009) reaches FinalizeLandPrimCountUpdate (1157-1193), which
        // sums each owner's areas into SimwideArea. The element's
        // SimWideMaxPrims reads that sum (properties.rs 390), so both are
        // recounted here rather than left at the load's figures.
        recount_areas(grid, &mut parcels);
        recount_simwide_areas(&mut parcels);

        // AABBMin and AABBMax are the other half of UpdateGeometryValues, and
        // both parcels get a new one: the new parcel's at its SetLandBitmap
        // (1284) and the parent's at the ModifyLandBitmapSquare store
        // (1295), each of which ends in ForceUpdateLandInfo
        // (LandObject.cs 1342-1346, 1188-1192). Their X and Y are the bitmap's
        // own; their Z is a Heightmap sample at each corner (1306-1309,
        // 1324-1327) and the frame hands its heightmap to the physics thread at
        // open (frame.rs 3166), so none is in reach here. `refresh_box` takes
        // the grid's X and Y and keeps the Z the load stored, which is exact
        // where the box moves and never a step back from a real sample to zero
        // on a region with terrain. docs/found/Q649.md records the departure
        // and P5.18k (Q624), the first writer of the running heightmap, is the
        // row that can close it.
        let mut map = Self {
            width: self.width,
            cells,
            parcels,
            ban: Arc::clone(&self.ban),
            text_limit: self.text_limit,
        };
        let created_index = map.parcels.len() - 1;
        map.refresh_box(start_id);
        map.refresh_box(new_id);
        Some(Subdivide {
            parent: map.parcels[index].clone(),
            created: map.parcels[created_index].clone(),
            map,
        })
    }
}

/// `JoinDivideAllowed` (1331-1336): the region's setting, then
/// `IsEstateManager(user) || IsAdministrator(user)`.
///
/// `IsEstateManager` (674-681) answers false for a nil user and otherwise
/// `EstateSettings.IsEstateManagerOrOwner`; `IsAdministrator` (617-631) folds
/// the region's god rules through `IsGridAdministrator` (641-660), which is
/// where bypass and the handler-less `Scene.Permissions` (911-923) answer.
/// The circuit never carries a nil agent, so neither nil term is observable on
/// this path. Under bypass and with no module registered the administrator
/// term answers true and the gate admits every caller either way.
fn join_divide_allowed(ctx: &DivideContext<'_>) -> bool {
    if ctx.allow_land_join_divide {
        return true;
    }
    ctx.estate_staff
        || edit::permissions_administrator(ctx.agent, ctx.administrator, ctx.permissions)
}

/// The region's shape in the units these helpers compare: the bounds in
/// metres and the cell grid's rows, all as `i64` so a packet's coordinate
/// needs no second conversion. `None` is a map with no cells.
fn shape(map: &ParcelMap) -> Option<(i64, i64)> {
    if map.width == 0 {
        return None;
    }
    let rows = map.cells.len() / map.width;
    let width = i64::try_from(map.width).ok()?;
    let height = i64::try_from(rows).ok()?;
    Some((width * i64::from(LAND_UNIT), height * i64::from(LAND_UNIT)))
}

/// Inside the region's bounds in metres, then the four-metre cell. The pin's
/// bounds test comes first (`LandObject.ContainsPoint` 401, `GetLandObject`
/// 1031) and a point outside it is not this parcel's, whatever the grid holds.
fn cell_of(map: &ParcelMap, x: i32, y: i32) -> Option<usize> {
    let (size_x, size_y) = shape(map)?;
    if i64::from(x) < 0 || i64::from(y) < 0 || i64::from(x) >= size_x || i64::from(y) >= size_y {
        return None;
    }
    // Both coordinates are inside the region, so neither division nor
    // conversion can fail; the fallible forms are what the lints allow.
    let (Ok(column), Ok(row)) = (
        usize::try_from(x / LAND_UNIT),
        usize::try_from(y / LAND_UNIT),
    ) else {
        return None;
    };
    Some(row * map.width + column)
}

/// `GetLandObject(int x, int y)` (1023-1055): the region bounds in metres
/// first, then the four-metre cell. Outside the bounds the pin throws (1038);
/// an empty land list or a null grid answers null (1041-1042); an in-bounds
/// cell no parcel holds throws KeyNotFoundException through the dictionary
/// indexer (1048), which the catch at 1050-1053 — IndexOutOfRangeException
/// only — does not take. At the start read (1237) both throws leave the
/// method; inside the walk the walk's own `catch (Exception)` (1259-1261)
/// takes them. Every class is this return, and every class stores nothing.
fn land_at(map: &ParcelMap, x: i32, y: i32) -> Option<&Parcel> {
    let cell = cell_of(map, x, y)?;
    map.at_cell(cell % map.width, cell / map.width)
}

/// `GetSquareLandBitmap` (1365-1369) into `ModifyLandBitmapSquare`
/// (1381-1407): divide each bound by `LandUnit`, then fill `[start, end)`
/// exclusive on both axes. The cells come back in the grid's own order, x
/// outer and y inner as the C# loops run them, because `UpdateGeometryValues`
/// takes its last cell and its centre point in that order.
///
/// `None` is a bound the caller's pre-walk check cannot have passed:
/// `subdivided` refuses a selection not wholly inside the region before it
/// walks, so an east or north bound past the grid never gets here. The check
/// bounds the write rather than trusting that.
fn selection_cells(
    map: &ParcelMap,
    west: i32,
    south: i32,
    east: i32,
    north: i32,
) -> Option<Vec<usize>> {
    if map.width == 0 {
        return None;
    }
    let rows = map.cells.len() / map.width;
    let west = i64::from(west) / i64::from(LAND_UNIT);
    let east = i64::from(east) / i64::from(LAND_UNIT);
    let south = i64::from(south) / i64::from(LAND_UNIT);
    let north = i64::from(north) / i64::from(LAND_UNIT);
    let width = i64::try_from(map.width).ok()?;
    let height = i64::try_from(rows).ok()?;
    if west < 0 || south < 0 || east > width || north > height {
        return None;
    }
    let (Ok(west), Ok(south)) = (usize::try_from(west), usize::try_from(south)) else {
        return None;
    };
    let (Ok(east), Ok(north)) = (usize::try_from(east), usize::try_from(north)) else {
        return None;
    };
    let mut cells = Vec::new();
    for column in west..east {
        for row in south..north {
            cells.push(row * map.width + column);
        }
    }
    Some(cells)
}

/// `LandObject.ContainsPoint` (399-409) read through the parent's bitmap
/// *after* `ModifyLandBitmapSquare` cleared the selection (1295) and
/// before the parent is stored (1313). The region bounds come first, then the
/// cell: a cell the selection took, or one another parcel holds, is not this
/// parcel's.
fn contains_after_split(
    map: &ParcelMap,
    local_id: i32,
    selection: &[usize],
    x: i32,
    y: i32,
) -> bool {
    let Some(cell) = cell_of(map, x, y) else {
        return false;
    };
    if selection.contains(&cell) {
        return false;
    }
    map.cells
        .get(cell)
        .is_some_and(|id| *id == u32::try_from(local_id).unwrap_or(u32::MAX))
}

/// `UpdateGeometryValues` (1203-1331) over the moved grid: every parcel's
/// area is its own cells times sixteen square metres.
fn recount_areas(grid: &[u32], parcels: &mut [Parcel]) {
    for parcel in parcels.iter_mut() {
        parcel.area = 0;
    }
    for &id in grid {
        if id == 0 {
            continue;
        }
        let Some(parcel) = usize::try_from(id)
            .ok()
            .and_then(|id| parcels.get_mut(id - 1))
        else {
            continue;
        };
        parcel.area = parcel.area.saturating_add(CELL_SQUARE_METRES);
    }
}

/// `FinalizeLandPrimCountUpdate` (1157-1193) over the areas: each parcel's
/// `SimwideArea` is the sum of its owner's parcel areas.
fn recount_simwide_areas(parcels: &mut [Parcel]) {
    let mut owned: HashMap<Uuid, i32> = HashMap::new();
    for parcel in parcels.iter() {
        let total = owned.entry(parcel.owner).or_insert(0);
        *total = total.saturating_add(parcel.area);
    }
    for parcel in parcels.iter_mut() {
        parcel.simwide_area = owned.get(&parcel.owner).copied().unwrap_or(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parcels::test_parcel_cover;
    use crate::parcels::{LandAccess, edit::flags, edit::powers};
    use serde::Deserialize;

    /// `LandData`'s own default flags, the value the parcel-props fixture's
    /// cases start from (`ParcelFlags`: AllowFly, AllowOtherScripts,
    /// AllowLandmark, CreateObjects, AllowDeedToGroup,
    /// AllowAPrimitiveEntry and AllowVoiceChat).
    const BASE_FLAGS: u32 = 0x2800_204b;

    const fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    const OWNER: Uuid = id(0xa1);
    const ESTATE_OWNER: Uuid = id(0xe1);
    const MANAGER: Uuid = id(0xe2);
    const STRANGER: Uuid = id(0xb1);
    const PARCEL_GROUP: Uuid = id(0xf1);

    /// The region's answers, folded once by the caller as the frame folds them.
    struct Answers<'a> {
        /// `IsGroupMember`'s answer per group: the held powers.
        held: &'a [(Uuid, u64)],
        administrator: bool,
        estate_staff: bool,
        allow_land_join_divide: bool,
    }

    /// The region's setting on and no god rule: the caller every test that is
    /// not about a gate starts from.
    const OPEN: Answers<'static> = Answers {
        held: &[],
        administrator: false,
        estate_staff: false,
        allow_land_join_divide: true,
    };

    /// The whole 256 m region, west 0 to east 256 and south 0 to north 256.
    const ALL: (i32, i32, i32, i32) = (0, 0, 256, 256);

    /// One divide, with the region's answers folded in.
    fn divide(
        map: &ParcelMap,
        agent: Uuid,
        answers: &Answers<'_>,
        selection: (i32, i32, i32, i32),
    ) -> Option<Subdivide> {
        let (west, south, east, north) = selection;
        let memberships = |group: Uuid| {
            answers
                .held
                .iter()
                .find(|(g, _)| *g == group)
                .map(|(_, p)| *p)
        };
        map.subdivided(
            west,
            south,
            east,
            north,
            &DivideContext {
                agent,
                memberships: &memberships,
                administrator: answers.administrator,
                permissions: PermissionMode::Enforce,
                estate_staff: answers.estate_staff,
                allow_land_join_divide: answers.allow_land_join_divide,
            },
        )
    }

    fn cover() -> ParcelMap {
        test_parcel_cover(OWNER, BASE_FLAGS)
    }

    /// INFALLIBLE: 256 is inside the edge range `check_edge` accepts.
    fn east_west() -> ParcelMap {
        #[allow(clippy::expect_used)]
        let map = ParcelMap::test_east_west(OWNER, BASE_FLAGS);
        map
    }

    /// 1229-1324 on a proper subset: the parent keeps the cells the selection
    /// left and the new parcel takes the rest, with the local id
    /// `m_lastLandLocalID + 1` gave it.
    #[test]
    fn a_proper_subset_stores_a_new_parcel_and_shrinks_the_parent() {
        let map = cover();
        let outcome = divide(&map, OWNER, &OPEN, (0, 0, 128, 256))
            .expect("the west half of one parcel subdivides");
        assert_eq!(outcome.parent.local_id, 1);
        assert_eq!(outcome.parent.area, 32768, "128 m by 256 m");
        assert_eq!(outcome.created.local_id, 2);
        assert_eq!(outcome.created.area, 32768);
        assert_eq!(outcome.parent.simwide_area, 65536);
        assert_eq!(outcome.created.simwide_area, 65536);
        // The grid moved: the cut is the new parcel's and the rest is the
        // parent's, which is what the wire bitmap and the overlay both read.
        assert!(outcome.map.contains_point(2, 4, 4));
        assert!(outcome.map.contains_point(2, 124, 252));
        assert!(!outcome.map.contains_point(1, 4, 4));
        assert!(outcome.map.contains_point(1, 132, 4));
        assert_eq!(outcome.map.parcels().len(), 2);
        // The original map is untouched: the frame swaps in the new one.
        assert_eq!(map.parcels().len(), 1);
        assert!(map.contains_point(1, 4, 4));
    }

    /// The box's Z is the load's and not the grid's: `refresh_box` recomputes
    /// X and Y from the moved grid and keeps the stored Z, because the pin's Z
    /// is a `m_scene.Heightmap` sample at each corner (1309, 1327) and the
    /// frame thread holds the heightmap, which `Scene` has no door to from a
    /// divide (`docs/found/Q649.md`). The fixture cannot pin it — the oracle's
    /// scene loads no heightmap, so the pin answers 0 there and the replay
    /// compares 0 against 0 — so this seeds one, and a port that zeroed the Z,
    /// or dropped the re-sample, fails here.
    #[test]
    fn the_box_keeps_the_z_the_load_stored_while_x_and_y_move() {
        let seeded = cover();
        let mut parcel = seeded
            .by_local_id(1)
            .expect("the cover holds one parcel")
            .clone();
        parcel.aabb_min[2] = 12.5;
        parcel.aabb_max[2] = 40.0;
        let map = seeded
            .replaced(1, parcel)
            .expect("the seeded parcel replaces the cover's");

        let outcome = divide(&map, OWNER, &OPEN, (0, 0, 128, 256))
            .expect("the west half of one parcel subdivides");

        // The X and Y are the pin's own for this selection and this cover —
        // `proper_subset_west_half` records `[128, 0, 0]` to `[256, 256, 0]` for
        // the parent and `[0, 0, 0]` to `[128, 256, 0]` for the cut — with the
        // seeded Z in the third slot, which is what `refresh_box` keeps and what
        // a port that zeroed it, or dropped the re-sample, would fail.
        assert_eq!(
            outcome.parent.aabb_min,
            [128.0, 0.0, 12.5],
            "the parent's box: the grid's X and Y, the load's Z"
        );
        assert_eq!(
            outcome.parent.aabb_max,
            [256.0, 256.0, 40.0],
            "the parent's box"
        );
        assert_eq!(
            outcome.created.aabb_min,
            [0.0, 0.0, 12.5],
            "the cut's box: `Copy` carried the Z and the grid moved the rest"
        );
        assert_eq!(
            outcome.created.aabb_max,
            [128.0, 256.0, 40.0],
            "the cut's box"
        );
    }

    /// 1275-1282: a fresh `GlobalID`, dwell zero, `ShowDirectory` cleared and
    /// the landing point invalidated. `LandingType.Direct` is 2, not 0.
    #[test]
    fn the_new_parcel_takes_a_fresh_id_zero_dwell_no_directory_and_no_landing_point() {
        let mut map = cover();
        map.parcels[0].dwell = 12.5;
        map.parcels[0].flags = BASE_FLAGS | flags::SHOW_DIRECTORY;
        map.parcels[0].landing_type = landing::LANDING_POINT;
        map.parcels[0].location = [200.0, 8.0, 0.0];
        map.parcels[0].look_at = [201.0, 9.0, 0.0];
        let outcome =
            divide(&map, OWNER, &OPEN, (0, 0, 128, 256)).expect("the west half subdivides");
        let created = &outcome.created;
        assert_ne!(
            created.id, outcome.parent.id,
            "UUID.Random, not the parent's"
        );
        assert!(!created.id.is_nil());
        assert_eq!(created.dwell, 0.0);
        assert_eq!(
            created.flags & flags::SHOW_DIRECTORY,
            0,
            "cleared to stop the search charging the cut twice"
        );
        assert_eq!(created.flags, BASE_FLAGS & !flags::SHOW_DIRECTORY);
        assert_eq!(created.landing_type, landing::DIRECT);
        assert_eq!(created.location, [0.0; 3]);
        assert_eq!(created.look_at, [0.0; 3]);
        // The parent keeps its own directory bit, its dwell and its landing
        // point, which is outside the selection.
        assert_ne!(outcome.parent.flags & flags::SHOW_DIRECTORY, 0);
        assert_eq!(outcome.parent.dwell, 12.5);
        assert_eq!(outcome.parent.landing_type, landing::LANDING_POINT);
        assert_eq!(outcome.parent.location, [200.0, 8.0, 0.0]);
    }

    /// 1272-1282: `LandObject.Copy` carries every field the packet does not
    /// write, so the cut parcel is the parent's in name, owner, group, sale,
    /// pass, media and access list.
    #[test]
    fn the_new_parcel_carries_the_parents_other_fields() {
        let mut map = cover();
        map.parcels[0].name = "West Half".into();
        map.parcels[0].description = "a description".into();
        map.parcels[0].sale_price = 500;
        map.parcels[0].pass_price = 25;
        map.parcels[0].pass_hours = 48.0;
        map.parcels[0].music_url = "https://example.test/music".into();
        map.parcels[0].other_clean_time = 900;
        map.parcels[0].access.push(LandAccess {
            agent: STRANGER,
            flags: 2,
            expires: 0,
        });
        let outcome =
            divide(&map, OWNER, &OPEN, (0, 0, 128, 256)).expect("the west half subdivides");
        let created = &outcome.created;
        assert_eq!(created.name, "West Half");
        assert_eq!(created.description, "a description");
        assert_eq!(created.owner, OWNER);
        assert_eq!(created.sale_price, 500);
        assert_eq!(created.pass_price, 25);
        assert_eq!(created.pass_hours, 48.0);
        assert_eq!(created.music_url, "https://example.test/music");
        assert_eq!(created.other_clean_time, 900);
        assert_eq!(created.access.len(), 1);
        assert_eq!(created.access[0].agent, STRANGER);
    }

    /// 1264-1269: a selection that is the whole parcel is a replace, and the
    /// pin keeps what it has.
    #[test]
    fn a_selection_that_is_the_whole_parcel_stores_nothing() {
        let map = cover();
        assert!(divide(&map, OWNER, &OPEN, ALL).is_none());
        // One cell short of the whole parcel still subdivides.
        assert!(divide(&map, OWNER, &OPEN, (0, 0, 252, 256)).is_some());
    }

    /// 1245-1262: a selection that crosses into another parcel returns, with no
    /// alert and nothing stored.
    #[test]
    fn a_selection_that_crosses_a_border_stores_nothing() {
        let map = east_west();
        // Serialises this test's pre-walk refusal against the readout test's
        // exact counter delta.
        let _limits = crate::parcels::limits_lock();
        // West of x=128 is local id 1 and east is local id 2, so a selection
        // over both is not a proper subset of one parcel.
        assert!(divide(&map, OWNER, &OPEN, (64, 0, 192, 256)).is_none());
        // A strip inside each half subdivides. Each half is itself a whole
        // parcel of 32768 square metres, so 0..128 is a replace, not a cut.
        assert!(divide(&map, OWNER, &OPEN, (0, 0, 64, 256)).is_some());
        assert!(divide(&map, OWNER, &OPEN, (192, 0, 256, 256)).is_some());
        assert!(divide(&map, OWNER, &OPEN, (0, 0, 128, 256)).is_none());
        // A point past the region edge is where GetLandObject throws in the
        // pin (1031-1038); nothing is stored either way.
        assert!(divide(&map, OWNER, &OPEN, (0, 0, 300, 256)).is_none());
        assert!(divide(&map, OWNER, &OPEN, (-4, 0, 64, 256)).is_none());
    }

    /// 1284-1289: a selection that holds no whole four-metre cell — a point, an
    /// east bound west of its own start off the grid — gives a parcel of no
    /// land, and the pin refuses to store one.
    #[test]
    fn a_selection_with_no_whole_cell_stores_nothing() {
        let map = cover();
        // x from 1 to 3 and y from 0 to 4: eight square metres, and the cell
        // range 1/4..3/4 is empty.
        assert!(divide(&map, OWNER, &OPEN, (1, 0, 3, 4)).is_none());
        // A single point, and an empty selection, are the same return.
        assert!(divide(&map, OWNER, &OPEN, (8, 8, 9, 9)).is_none());
        assert!(divide(&map, OWNER, &OPEN, (64, 64, 32, 32)).is_none());
        assert_eq!(map.parcels().len(), 1, "nothing was stored");
    }

    /// The walk's bound is established before the walk, not inside it: the
    /// per-point `land_at` refusal only bounds the outer loop while the inner
    /// range runs, and `divide_bound` saturates a packet's +Inf East at
    /// `i32::MAX`, so `North <= South` with that East would leave the outer
    /// loop counting 2 147 483 647 times with no region check at all — the
    /// debug codegen counts all of them, and the release codegen's hoisted
    /// emptiness guard is no contract (docs/found/Q649.md measures both).
    /// The pin stores nothing for the class — the empty walk leaves area 0 and
    /// the `Area <= 0` guard at 1288-1289 refuses the empty bitmap — so the
    /// pre-check's refusal is the same observable. The dropped pre-check's
    /// witness is the diag-counter test beside this one, not a clock: the
    /// walk path reports nothing — `land_at` is a pure lookup and the one
    /// `refuse` site is the pre-check — so removing the pre-check leaves the
    /// `parcel.divide-walk` counter unmoved, deterministically in every
    /// profile. The wall-clock bound this test carried until the ninth merge
    /// round's self-review measured the gate host's scheduler rather than the
    /// code, and the release codegen masked the mutant anyway — its hoisted
    /// emptiness guard makes the mutant's walk cost µs there too. Two outcome
    /// assertions carry the clip-only mutant in every profile: `(0, 0, 257, 4)`,
    /// east one metre past the edge, refuses where a port that clipped only the
    /// walk to the region would divide it, its
    /// `selection_cells` accepting east one cell over, and the pin refuses it
    /// because the point at 256 throws (1031-1038); `(0, 0, 300, 4)` is the
    /// non-degenerate member of the class, an inner range that runs with the
    /// east bound past the edge. The positive case below is the other edge:
    /// east exactly at the exclusive bound must still divide, which a `>=`
    /// off-by-one refuses.
    #[test]
    fn a_selection_not_wholly_inside_the_region_refuses_without_walking() {
        let map = cover();
        // Serialises these five pre-walk refusals against the readout test's
        // exact counter delta.
        let _limits = crate::parcels::limits_lock();
        for selection in [
            // North equal to South: the inner range is empty and the outer
            // count is the packet's alone.
            (0, 0, i32::MAX, 0),
            // North below South, both bounds inside the region.
            (0, 100, i32::MAX, 50),
            // The same with the start away from the corner.
            (200, 200, i32::MAX, 0),
            // The non-degenerate half: the inner range runs and the east
            // bound is past the edge — 300 wide, and one metre past it.
            (0, 0, 300, 4),
            (0, 0, 257, 4),
        ] {
            assert!(
                divide(&map, OWNER, &OPEN, selection).is_none(),
                "{selection:?} stores nothing, as the pin does"
            );
        }
        assert_eq!(map.parcels().len(), 1, "nothing was stored");
        // East exactly at the region edge is inside: the exclusive end stops
        // the walk one metre short, and the strip divides — 256 m by 4 m is
        // 1024 square metres, 64 cells of sixteen, all in row 0.
        let outcome =
            divide(&map, OWNER, &OPEN, (0, 0, 256, 4)).expect("the edge strip subdivides");
        assert_eq!(outcome.created.area, 1024);
        assert!(
            outcome.map.contains_point(2, 2, 2),
            "the strip's cell is cut's"
        );
        assert!(
            outcome.map.contains_point(1, 2, 250),
            "the rest stays the parent's"
        );
    }

    /// The pre-walk bound's readout: the refusal moves the
    /// `parcel.divide-walk` counter by one and an admissible divide moves it
    /// by none. That is what kills a dropped report — the outcome assertions
    /// cannot, because the walk-only bound and the pre-check answer `None` for
    /// every input of the class. The same counter is the dropped pre-check's
    /// witness: the walk path reports nothing, so a mutant that walks instead
    /// leaves it unmoved in every profile. The configured and observed numbers
    /// reach the log ring, which has no reader, so they are documentation no test can
    /// hold; the LIMITS row's `physics.prim-finite` records the same boundary.
    /// The lock keeps the delta exact: every test that fires the id holds it
    /// while it does.
    #[test]
    fn the_walk_refusal_reports_the_limit_and_an_admissible_divide_does_not() {
        let _limits = crate::parcels::limits_lock();
        let map = cover();
        let before = crate::parcels::limit_hits("parcel.divide-walk", "refuse");
        // East one metre past the edge: the pre-walk check refuses it.
        assert!(
            divide(&map, OWNER, &OPEN, (0, 0, 257, 4)).is_none(),
            "a selection not wholly inside the region stores nothing"
        );
        assert_eq!(
            crate::parcels::limit_hits("parcel.divide-walk", "refuse"),
            before + 1,
            "the refusal reports under its own id"
        );
        // East exactly at the edge is inside: the strip divides, and nothing
        // is reported.
        let outcome =
            divide(&map, OWNER, &OPEN, (0, 0, 256, 4)).expect("the edge strip subdivides");
        assert_eq!(outcome.created.area, 1024, "256 m by 4 m");
        assert_eq!(
            crate::parcels::limit_hits("parcel.divide-walk", "refuse"),
            before + 1,
            "an admissible divide reports nothing"
        );
    }

    /// The 1288 guard's second term, which the metre walk cannot see: the walk
    /// is strictly inside the parcel, so its own count is short of the parent's
    /// area, but the snap integer-divides each bound by LandUnit first
    /// (`LandObject.cs` 1391-1394), and a walk that starts inside cell 0 and
    /// runs to the far edge snaps out to the parcel's whole cell span.
    /// [3, 256) x [3, 256) walks 253 x 253 = 64 009 square metres and passes
    /// the replace test, then snaps to all 65 536 — a replace, which 1288's
    /// second term refuses. Fixture case `snapped_cut_whole_parcel_returns`
    /// records the pin refusing the same input; this is the branch's proof —
    /// delete the branch and the 4 096 moved cells would leave the parent a
    /// parcel of no land, and the test reddens on the store.
    #[test]
    fn the_snapped_cut_growing_to_the_whole_parcel_stores_nothing() {
        let map = cover();
        let outcome = divide(&map, OWNER, &OPEN, (3, 3, 256, 256));
        assert!(
            outcome.is_none(),
            "the snapped cut stores nothing, as the pin's second term refuses"
        );
        assert_eq!(map.parcels().len(), 1, "the parent is untouched");
    }

    /// 1299-1311: a landing point the selection took is the parent's no more,
    /// and the parent is reset before it is stored.
    #[test]
    fn the_parent_loses_its_landing_point_when_the_selection_took_it() {
        let mut map = cover();
        map.parcels[0].landing_type = landing::LANDING_POINT;
        map.parcels[0].location = [8.0, 8.0, 20.0];
        map.parcels[0].look_at = [9.0, 9.0, 20.0];
        let outcome =
            divide(&map, OWNER, &OPEN, (0, 0, 128, 256)).expect("the west half subdivides");
        assert_eq!(outcome.parent.landing_type, landing::DIRECT);
        assert_eq!(outcome.parent.location, [0.0; 3]);
        assert_eq!(outcome.parent.look_at, [0.0; 3]);
    }

    /// The same branch the other way: a landing point the selection left stays
    /// the parent's. A `Direct` parcel is not tested at all — 1301 compares
    /// against `LandingPoint`, 1, and `Direct` is 2.
    #[test]
    fn the_parent_keeps_a_landing_point_the_selection_left() {
        let mut map = cover();
        map.parcels[0].landing_type = landing::LANDING_POINT;
        map.parcels[0].location = [200.0, 8.0, 20.0];
        let outcome =
            divide(&map, OWNER, &OPEN, (0, 0, 128, 256)).expect("the west half subdivides");
        assert_eq!(outcome.parent.landing_type, landing::LANDING_POINT);
        assert_eq!(outcome.parent.location, [200.0, 8.0, 20.0]);

        let mut map = cover();
        map.parcels[0].landing_type = landing::DIRECT;
        map.parcels[0].location = [8.0, 8.0, 0.0];
        let outcome =
            divide(&map, OWNER, &OPEN, (0, 0, 128, 256)).expect("the west half subdivides");
        assert_eq!(outcome.parent.landing_type, landing::DIRECT);
        assert_eq!(
            outcome.parent.location,
            [8.0, 8.0, 0.0],
            "a Direct parcel's stored point is not a landing point to clear"
        );
    }

    /// 1231-1232 and 1331-1336: with the region's `AllowLandJoinDivide` off
    /// only an estate manager or an administrator passes the first gate — and
    /// an ordinary parcel owner, who is neither, is refused by it even though
    /// the second gate would admit them.
    #[test]
    fn the_first_gate_admits_an_estate_manager_and_an_administrator_when_the_setting_is_off() {
        let map = cover();
        let shut = Answers {
            allow_land_join_divide: false,
            ..OPEN
        };
        // The estate manager, who owns nothing here: admitted by the estate
        // term, then refused by the parcel power because they neither own the
        // parcel nor administer it.
        assert!(
            divide(
                &map,
                MANAGER,
                &Answers {
                    estate_staff: true,
                    ..shut
                },
                (0, 0, 128, 256)
            )
            .is_none()
        );
        // The same agent as an administrator passes both gates.
        assert!(
            divide(
                &map,
                MANAGER,
                &Answers {
                    administrator: true,
                    ..shut
                },
                (0, 0, 128, 256)
            )
            .is_some()
        );
        // A parcel owner who is not estate staff is refused by the first gate.
        assert!(divide(&map, OWNER, &shut, (0, 0, 128, 256)).is_none());
        // The estate owner is estate staff, and an estate owner who is not the
        // parcel's owner is still refused by the second gate.
        assert!(
            divide(
                &map,
                ESTATE_OWNER,
                &Answers {
                    estate_staff: true,
                    ..shut
                },
                (0, 0, 128, 256)
            )
            .is_none()
        );
        // With the setting on every caller reaches the second gate, and a
        // stranger is refused there while the owner is admitted.
        assert!(divide(&map, STRANGER, &OPEN, (0, 0, 128, 256)).is_none());
        assert!(divide(&map, OWNER, &OPEN, (0, 0, 128, 256)).is_some());
    }

    /// 1241-1242 and TB233: `CanEditParcelProperties` drops its
    /// `allowManager` argument, so an estate manager who neither owns the
    /// parcel nor administers it is refused. A group member of a group-owned
    /// parcel holding the bit is admitted.
    #[test]
    fn the_parcel_power_admits_the_owner_an_administrator_and_a_member_with_the_bit() {
        let map = cover();
        // An administrator is admitted whatever the parcel.
        assert!(
            divide(
                &map,
                STRANGER,
                &Answers {
                    administrator: true,
                    ..OPEN
                },
                (0, 0, 128, 256)
            )
            .is_some()
        );
        // TB233: the estate manager the first gate admitted is refused here.
        assert!(
            divide(
                &map,
                MANAGER,
                &Answers {
                    estate_staff: true,
                    ..OPEN
                },
                (0, 0, 128, 256)
            )
            .is_none()
        );

        let mut group = cover();
        group.parcels[0].owner = PARCEL_GROUP;
        group.parcels[0].group = PARCEL_GROUP;
        group.parcels[0].group_owned = true;
        let member = [(PARCEL_GROUP, powers::LAND_DIVIDE_JOIN)];
        let other = [(PARCEL_GROUP, powers::LAND_SET_SALE)];
        // A member holding LandDivideJoin subdivides the group's parcel; the
        // same member without the bit does not (P5.30 closes on that).
        assert!(
            divide(
                &group,
                STRANGER,
                &Answers {
                    held: &member,
                    ..OPEN
                },
                (0, 0, 128, 256)
            )
            .is_some()
        );
        assert!(
            divide(
                &group,
                STRANGER,
                &Answers {
                    held: &other,
                    ..OPEN
                },
                (0, 0, 128, 256)
            )
            .is_none()
        );
        // A group-owned parcel stores the group as its owner, so the group id
        // itself passes the owner term; an agent who is neither the group nor a
        // member holding the bit is refused by the same gate.
        assert!(divide(&group, PARCEL_GROUP, &OPEN, (0, 0, 128, 256)).is_some());
        assert!(divide(&group, STRANGER, &OPEN, (0, 0, 128, 256)).is_none());
    }

    /// Bypass and no module answer the permission questions differently
    /// (`PermissionsModule.cs` 1408, `Scene.Permissions.cs` 911-953), and
    /// the first gate reads them too.
    #[test]
    fn bypass_and_no_module_admit_every_caller() {
        let map = cover();
        for permissions in [PermissionMode::Bypass, PermissionMode::NoModule] {
            let memberships = |_: Uuid| None;
            let outcome = map.subdivided(
                0,
                0,
                128,
                256,
                &DivideContext {
                    agent: STRANGER,
                    memberships: &memberships,
                    administrator: false,
                    permissions,
                    estate_staff: false,
                    allow_land_join_divide: false,
                },
            );
            assert!(outcome.is_some(), "{permissions:?} admits a stranger");
        }
    }

    /// The bounds are metres and the cells are four metres, so a selection of
    /// whole cells is `[west/4, east/4)` on each axis and the area is counted
    /// in square metres before the cells are.
    #[test]
    fn the_selection_is_measured_in_metres_and_divided_by_four() {
        let map = cover();
        // One cell: 4 m by 4 m is 16 square metres and one cell of land.
        let outcome = divide(&map, OWNER, &OPEN, (4, 4, 8, 8)).expect("one cell subdivides");
        assert_eq!(outcome.created.area, 16);
        assert_eq!(outcome.parent.area, 65536 - 16);
        assert!(outcome.map.contains_point(2, 4, 4));
        assert!(!outcome.map.contains_point(1, 4, 4));
        // Four cells: 4 m to 12 m is columns and rows 1 and 2, both ends
        // exclusive after the division by four.
        let outcome =
            divide(&map, OWNER, &OPEN, (4, 4, 12, 12)).expect("a four-cell selection subdivides");
        assert_eq!(outcome.created.area, 64);
        assert!(outcome.map.contains_point(2, 4, 4));
        assert!(outcome.map.contains_point(2, 8, 8));
        assert!(!outcome.map.contains_point(1, 4, 4));

        // The pin's arithmetic quirk, recorded rather than fixed: the walk
        // counts square metres over whole metre points, while the bitmap cuts
        // cells after dividing each bound by four. 2 m to 6 m walks cells 0
        // and 1 but cuts cell 0 alone.
        let outcome = divide(&map, OWNER, &OPEN, (2, 2, 6, 6)).expect("an off-grid selection");
        assert_eq!(outcome.created.area, 16);
        assert!(outcome.map.contains_point(2, 0, 0), "cell 0 is the cut");
        assert!(
            !outcome.map.contains_point(2, 4, 4),
            "cell 1 was walked but not cut"
        );
        assert!(outcome.map.contains_point(1, 4, 4));
    }

    /// The parcels of a split share one owner, so
    /// `FinalizeLandPrimCountUpdate` gives each the owner's whole total.
    #[test]
    fn the_simwide_area_of_every_parcel_of_one_owner_is_recounted() {
        let mut map = east_west();
        map.parcels[0].area = 128 * 256;
        map.parcels[1].simwide_area = 128 * 256;
        let outcome = divide(&map, OWNER, &OPEN, (0, 0, 64, 256))
            .expect("a strip of the west parcel subdivides");
        // Three parcels now, all OWNER's: 65536 square metres between them,
        // and each carries the total.
        assert_eq!(outcome.map.parcels().len(), 3);
        for parcel in outcome.map.parcels() {
            assert_eq!(parcel.simwide_area, 65536, "{}", parcel.name);
        }
        let total: i32 = outcome.map.parcels().iter().map(|parcel| parcel.area).sum();
        assert_eq!(total, 256 * 256, "the areas still cover the region once");
    }

    /// `fixtures/parcel-divide/observations.json`, relative to this crate: what
    /// the pinned `LandManagementModule.Subdivide` (1229-1324) stored and
    /// answered for each input, recorded by `cargo xtask parcel-divide
    /// generate` at the row's pin. The suite runs every case in the file, so a
    /// regenerated fixture moves these cases with it.
    fn divide_fixture_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/parcel-divide/observations.json")
    }

    fn divide_fixture() -> Fixture {
        let text = std::fs::read_to_string(divide_fixture_path()).expect("the fixture reads");
        serde_json::from_str(&text).expect("the fixture parses")
    }

    fn uuid(text: &str) -> Uuid {
        text.parse()
            .unwrap_or_else(|error| panic!("the fixture's {text} parses: {error}"))
    }

    /// The oracle's `Id(tail)`: the short parcel id a case names, expanded the
    /// way the C# pads it into a `UUID` before `LandData` takes it.
    fn parcel_id(tail: &str) -> Uuid {
        uuid(&format!("00000000-0000-4000-8000-{tail:0>12}"))
    }

    #[derive(Deserialize)]
    struct Fixture {
        #[serde(rename = "regionSize")]
        region_size: i32,
        #[serde(rename = "objectCapacity")]
        object_capacity: i32,
        /// `OpenMetaverse.GroupPowers.LandDivideJoin`, read out of the
        /// `UtopiaSkye.OpenMetaverse` assembly the oracle resolves: the bit
        /// `Subdivide` (LandManagementModule.cs 1241) asks for, pinned by an
        /// observation rather than by the constant under test.
        #[serde(rename = "landDivideJoin")]
        land_divide_join: u64,
        users: Users,
        settings: Settings,
        cases: Vec<Row>,
    }

    #[derive(Deserialize)]
    struct Users {
        #[serde(rename = "estateOwner")]
        estate_owner: String,
        manager: String,
        #[serde(rename = "parcelOwner")]
        parcel_owner: String,
        stranger: String,
        /// The second recording client for the cases whose actor *is* the
        /// stranger: `Scene.SeatClient` keys by agent id, so a case seated the
        /// same id twice would leave the actor's recorder hearing nothing.
        #[serde(rename = "otherViewer")]
        other_viewer: String,
    }

    /// The five permission settings every case runs under, which the fixture
    /// records from the oracle's own defaults rather than the port repeating
    /// them. `IsGridAdministrator` (PermissionsModule.cs 641-660) reads the god
    /// keys and `CanEditParcelProperties` (1405-1411) the mode.
    #[derive(Deserialize)]
    struct Settings {
        #[serde(rename = "serversideObjectPermissions")]
        serverside_object_permissions: bool,
        #[serde(rename = "allowGridGods")]
        allow_grid_gods: bool,
        #[serde(rename = "regionOwnerIsGod")]
        region_owner_is_god: bool,
        #[serde(rename = "regionManagerIsGod")]
        region_manager_is_god: bool,
        #[serde(rename = "forceGridGodsOnly")]
        force_grid_gods_only: bool,
    }

    #[derive(Deserialize)]
    struct Row {
        input: Input,
        observed: Observed,
    }

    /// One parcel of the region before the divide: a rectangle in whole metres,
    /// east and north exclusive, and the `LandData` the case stores in it.
    #[derive(Deserialize)]
    struct Start {
        west: i32,
        south: i32,
        east: i32,
        north: i32,
        id: String,
        #[serde(rename = "ownerId")]
        owner_id: String,
        #[serde(rename = "groupId")]
        group_id: Option<String>,
        #[serde(rename = "groupOwned")]
        group_owned: bool,
        flags: u32,
        dwell: f32,
        #[serde(rename = "landingType")]
        landing_type: u8,
        location: Option<[f32; 3]>,
        #[serde(rename = "lookAt")]
        look_at: Option<[f32; 3]>,
        name: String,
        #[serde(rename = "salePrice")]
        sale_price: i32,
        #[serde(rename = "passPrice")]
        pass_price: i32,
        #[serde(rename = "passHours")]
        pass_hours: f32,
        #[serde(rename = "musicUrl")]
        music_url: Option<String>,
        #[serde(rename = "otherCleanTime")]
        other_clean_time: i32,
    }

    /// The fields this suite reads. The case's parcels, its actor and its
    /// selection are all the input carries; the region's answers fold from it.
    #[derive(Deserialize)]
    struct Input {
        id: String,
        actor: String,
        member: bool,
        powers: u64,
        #[serde(rename = "userLevel")]
        user_level: i32,
        #[serde(rename = "noPermissionsModule")]
        no_permissions_module: bool,
        #[serde(rename = "allowLandJoinDivide")]
        allow_land_join_divide: bool,
        #[serde(rename = "estateManagers")]
        estate_managers: bool,
        parcels: Option<Vec<Start>>,
        west: i32,
        south: i32,
        east: i32,
        north: i32,
    }

    /// One stored parcel as the oracle recorded it.
    #[derive(Deserialize)]
    struct Land {
        #[serde(rename = "localId")]
        local_id: i32,
        #[serde(rename = "globalId")]
        global_id: String,
        name: String,
        description: String,
        #[serde(rename = "ownerId")]
        owner_id: String,
        #[serde(rename = "groupId")]
        group_id: String,
        #[serde(rename = "isGroupOwned")]
        is_group_owned: bool,
        flags: u32,
        area: i32,
        #[serde(rename = "aabbMin")]
        aabb_min: [f32; 3],
        #[serde(rename = "aabbMax")]
        aabb_max: [f32; 3],
        #[serde(rename = "simwideArea")]
        simwide_area: i32,
        dwell: f32,
        #[serde(rename = "landingType")]
        landing_type: u8,
        #[serde(rename = "userLocation")]
        user_location: [f32; 3],
        #[serde(rename = "userLookAt")]
        user_look_at: [f32; 3],
        #[serde(rename = "salePrice")]
        sale_price: i32,
        #[serde(rename = "passPrice")]
        pass_price: i32,
        #[serde(rename = "passHours")]
        pass_hours: f32,
        #[serde(rename = "musicUrl")]
        music_url: String,
        #[serde(rename = "otherCleanTime")]
        other_clean_time: i32,
        #[serde(rename = "seeAvs")]
        see_avs: bool,
        #[serde(rename = "anyAvSounds")]
        any_av_sounds: bool,
        #[serde(rename = "groupAvSounds")]
        group_av_sounds: bool,
        category: i32,
    }

    #[derive(Deserialize)]
    struct Observed {
        id: String,
        selection: [i32; 4],
        stored: bool,
        #[serde(rename = "lastLocalId")]
        last_local_id: i32,
        threw: Option<String>,
        #[serde(rename = "threwMessage")]
        threw_message: Option<String>,
        #[serde(rename = "localIds")]
        local_ids: Vec<i32>,
        parcels: Vec<Land>,
        /// The cell map after the divide, run-length encoded in row-major
        /// order as `[local id, count]` pairs.
        #[serde(rename = "gridRuns")]
        grid_runs: Vec<[i32; 2]>,
        /// One entry per seated recording client, in seating order: the actor's
        /// and then the stranger's, or the second viewer's when the actor is the
        /// stranger. A refused divide reaches no send, so its entries are empty.
        overlay: Vec<Overlay>,
        /// What `SendLandProperties(0, false, 0, client)` answers for every
        /// parcel the divide left in `m_landList`, in local id order. The oracle
        /// makes that call itself — the root loop it stands in for has no root to
        /// walk here — so it covers the stored parcels whether or not the divide
        /// stored.
        properties: Vec<Send>,
    }

    /// One client's overlay packets, each digest over the pin's own 1,024-byte
    /// `byteArray` (`LandManagementModule.cs` 1439, 1464).
    #[derive(Deserialize)]
    struct Overlay {
        packets: Vec<Packet>,
    }

    #[derive(Deserialize)]
    struct Packet {
        sequence: i32,
        sha256: String,
    }

    /// One `SendLandProperties` argument list (`LandObject.cs` 995-999 passes
    /// the first three; the rest are the region's and the prim count module's).
    #[derive(Deserialize)]
    struct Send {
        #[serde(rename = "sequenceId")]
        sequence_id: i32,
        #[serde(rename = "snapSelection")]
        snap_selection: bool,
        #[serde(rename = "requestResult")]
        request_result: i32,
        #[serde(rename = "localId")]
        local_id: i32,
        #[serde(rename = "objectBonus")]
        object_bonus: f32,
        #[serde(rename = "maxPrims")]
        max_prims: i32,
        #[serde(rename = "simMaxPrims")]
        sim_max_prims: i32,
        #[serde(rename = "regionFlags")]
        region_flags: u32,
    }

    /// Every fixture case: the port stores what the pin stored, leaves the same
    /// cell map behind, and refuses exactly what the pin refused.
    #[test]
    fn every_case_matches_the_pin() {
        // The past-edge cases' pre-walk refusals move the parcel.divide-walk
        // counter; the lock keeps the readout test's delta exact.
        let _limits = crate::parcels::limits_lock();
        let fixture = divide_fixture();
        assert!(
            fixture.cases.len() >= 29,
            "the fixture carries {} cases",
            fixture.cases.len()
        );
        // The bit the powers table names, read out of the assembly it comes
        // from rather than restated here. The two group cases carry the same
        // fact — a member holding 32768 is admitted and one holding 16384 is
        // refused, and the pin's gate asks for the enum's own bit, so the
        // requested mask is a subset of 32768 that is not a subset of 16384,
        // which leaves 32768 — but those cases were written from the constant,
        // so this is the assertion that would notice a wrong one.
        assert_eq!(
            powers::LAND_DIVIDE_JOIN,
            fixture.land_divide_join,
            "the powers table's LandDivideJoin bit"
        );
        for row in &fixture.cases {
            check_case(&fixture, row);
        }
    }

    fn check_case(fixture: &Fixture, row: &Row) {
        let case = &row.input.id;
        assert_eq!(case, &row.observed.id, "the row's two halves agree");
        assert_eq!(
            row.observed.selection,
            [
                row.input.west,
                row.input.south,
                row.input.east,
                row.input.north
            ],
            "{case}: the selection"
        );
        let starts: &[Start] = row
            .input
            .parcels
            .as_deref()
            .unwrap_or_else(|| panic!("{case}: the fixture carries no parcels"));
        let actor = match row.input.actor.as_str() {
            "owner" => uuid(&fixture.users.parcel_owner),
            "estate-owner" => uuid(&fixture.users.estate_owner),
            "manager" => uuid(&fixture.users.manager),
            "stranger" | "admin" | "member" => uuid(&fixture.users.stranger),
            other => panic!("{case}: unknown actor {other}"),
        };
        let map = map_from(starts);
        let folded = fold(fixture, row, actor);
        let memberships = |group: Uuid| -> Option<u64> {
            (row.input.member && folded.groups.contains(&group)).then_some(row.input.powers)
        };
        let ctx = DivideContext {
            agent: actor,
            memberships: &memberships,
            administrator: folded.administrator,
            permissions: folded.permissions,
            estate_staff: folded.estate_staff,
            allow_land_join_divide: row.input.allow_land_join_divide,
        };

        let outcome = map.subdivided(
            row.input.west,
            row.input.south,
            row.input.east,
            row.input.north,
            &ctx,
        );

        // The pin answers a start outside the region by throwing out of
        // GetLandObject (1031-1038), before the loop's own catch, so the
        // exception leaves Subdivide and the caller; the port refuses. Neither
        // stores anything, which is the whole observable the two share, and the
        // record names the exception so the difference is visible.
        if let Some(threw) = &row.observed.threw {
            assert!(
                outcome.is_none(),
                "{case}: the pin threw {threw} and stored nothing, the port stored a parcel"
            );
            assert!(
                row.observed.threw_message.is_some(),
                "{case}: a recorded throw names its exception"
            );
        }
        assert_eq!(outcome.is_some(), row.observed.stored, "{case}: stored");
        if let Some(outcome) = &outcome {
            // `UUID.Random()` at 1275, over `Copy`'s carry of the parent's.
            assert_ne!(
                outcome.parent.id, outcome.created.id,
                "{case}: the new parcel's global id is its own"
            );
        }

        let after = outcome.as_ref().map_or(&map, |outcome| &outcome.map);
        let mut local_ids: Vec<i32> = after
            .parcels()
            .iter()
            .map(|parcel| parcel.local_id)
            .collect();
        local_ids.sort_unstable();
        assert_eq!(local_ids, row.observed.local_ids, "{case}: local ids");
        assert_eq!(
            local_ids.last().copied().unwrap_or(-1),
            row.observed.last_local_id,
            "{case}: last local id"
        );

        let mut stored: Vec<&Parcel> = after.parcels().iter().collect();
        stored.sort_by_key(|parcel| parcel.local_id);
        assert_eq!(
            stored.len(),
            row.observed.parcels.len(),
            "{case}: the parcel count"
        );
        for (parcel, record) in stored.iter().zip(&row.observed.parcels) {
            assert_record(case, parcel, record, starts);
        }

        // The cell map: the one thing a parcel's fields do not carry, and what
        // both the wire bitmap and the viewer overlay read.
        let runs: i64 = row
            .observed
            .grid_runs
            .iter()
            .map(|run| i64::from(run[1]))
            .sum();
        assert_eq!(
            usize::try_from(runs).unwrap_or(usize::MAX),
            after.cells.len(),
            "{case}: the runs cover the grid once"
        );
        let mut cells: Vec<i32> = Vec::new();
        for run in &row.observed.grid_runs {
            assert!(run[1] >= 0, "{case}: a run of {} cells", run[1]);
            cells.extend(std::iter::repeat_n(run[0], run[1] as usize));
        }
        let expected: Vec<i32> = after.cells.iter().map(|cell| *cell as i32).collect();
        assert_eq!(cells, expected, "{case}: the cell map");

        // The two sends the divide makes after it stores. `SendLandUpdateToAvatarsOverMe`
        // (1320-1321) reaches `SendLandUpdateToClient` (995-999), whose call is
        // `SendLandProperties(0, false, 0, client)`; the oracle makes that call
        // for every parcel in `m_landList`, so the elements cover the stored
        // parcels whether or not the divide stored, and the three arguments the
        // call fixes are the pin's own.
        assert_eq!(
            row.observed
                .properties
                .iter()
                .map(|send| send.local_id)
                .collect::<Vec<_>>(),
            local_ids,
            "{case}: the property sends cover the parcels in the list"
        );
        for send in &row.observed.properties {
            assert_eq!(send.sequence_id, 0, "{case}: sequence id");
            assert!(!send.snap_selection, "{case}: snap selection");
            assert_eq!(send.request_result, 0, "{case}: request result");
        }
        // The two the region answers rather than the parcel: one value across a
        // case's elements, so a send that read a parcel field would show.
        let mut bonuses = row.observed.properties.iter().map(|send| send.object_bonus);
        let bonus = bonuses.next().unwrap_or_default();
        for other in bonuses {
            assert_eq!(other, bonus, "{case}: the region's bonus is one value");
        }
        let mut flags = row.observed.properties.iter().map(|send| send.region_flags);
        if let Some(first) = flags.next() {
            for other in flags {
                assert_eq!(other, first, "{case}: the region's flags are one value");
            }
        }

        // The two prim counts, against the pin's own arithmetic. Both scale a
        // recorded area by the region's capacity and bonus over the region's
        // area, round half up and clamp to the capacity:
        // `GetParcelMaxPrimCount` (446-457) over the parcel's `Area`,
        // `GetSimulatorMaxPrimCount` (472-482) over its `SimwideArea`. The
        // sim-wide figure is the one the divide moves, because
        // `FinalizeLandPrimCountUpdate` (1157-1193) recounts `SimwideArea`
        // through the trigger `SendLandUpdateToAvatarsOverMe` fires at 1009 and
        // a divide the method refuses fires nothing. Ferroan keeps no per-parcel
        // prim count, so this is the one place the recording's prim figures are
        // read: the comparison is the pin's formula over the areas the same
        // record carries, not a count Ferroan holds.
        let capacity = f64::from(fixture.object_capacity);
        let side = f64::from(fixture.region_size) * f64::from(fixture.region_size);
        for send in &row.observed.properties {
            let record = row
                .observed
                .parcels
                .iter()
                .find(|land| land.local_id == send.local_id)
                .unwrap_or_else(|| {
                    panic!("{case}: element {} names no stored parcel", send.local_id)
                });
            assert_eq!(
                send.max_prims,
                prim_count(record.area, bonus, capacity, side),
                "{case}: parcel {}'s max prims",
                send.local_id
            );
            assert_eq!(
                send.sim_max_prims,
                prim_count(record.simwide_area, bonus, capacity, side),
                "{case}: the sim-wide max prims"
            );
        }

        // The overlay: `ForEachClient(SendParcelOverlay)` (1322), which a refused
        // divide never reaches and a stored one sends to every client the scene
        // holds. Each digest is over the bytes `ParcelMap::overlay` encodes, so
        // the comparison is against the pin's own packets and not against a
        // transcription of them.
        let recipients = [
            actor,
            if actor == uuid(&fixture.users.stranger) {
                uuid(&fixture.users.other_viewer)
            } else {
                uuid(&fixture.users.stranger)
            },
        ];
        assert_eq!(
            row.observed.overlay.len(),
            recipients.len(),
            "{case}: one recording per seated client"
        );
        for (index, requester) in recipients.into_iter().enumerate() {
            let computed: Vec<(i32, String)> = after
                .overlay(requester, |group| {
                    row.input.member && folded.groups.contains(&group)
                })
                .map(|packet| (packet.sequence_id, upper_hex(&packet.data)))
                .collect();
            let recorded: Vec<(i32, String)> = row.observed.overlay[index]
                .packets
                .iter()
                .map(|packet| (packet.sequence, packet.sha256.clone()))
                .collect();
            if row.observed.stored {
                assert!(
                    !computed.is_empty(),
                    "{case}: a stored divide sends an overlay"
                );
                assert_eq!(recorded, computed, "{case}: client {index}'s overlay");
            } else {
                assert!(
                    recorded.is_empty(),
                    "{case}: a refused divide reaches no send at 1322"
                );
            }
        }
    }

    /// `LandObject.cs` 446-457 and 472-482: a quantity's area scaled by the
    /// region's capacity and bonus over the region's area in square metres,
    /// rounded half up by the `+ 0.5` the pin adds before its `(int)`, and
    /// clamped to the capacity. Every recorded figure is non-negative, so the
    /// truncating cast and Rust's saturating one agree.
    fn prim_count(quantity: i32, bonus: f32, capacity: f64, side: f64) -> i32 {
        let scaled = f64::from(quantity) * capacity * f64::from(bonus) / side + 0.5;
        (scaled as i32).min(capacity as i32)
    }

    /// The recorded digest's own spelling: `Convert.ToHexString` over the pin's
    /// packet bytes, upper case and no separator.
    fn upper_hex(bytes: &[u8; 1024]) -> String {
        use sha2::{Digest, Sha256};
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        let mut out = String::with_capacity(64);
        for byte in Sha256::digest(bytes) {
            out.push(HEX[usize::from(byte >> 4)] as char);
            out.push(HEX[usize::from(byte & 15)] as char);
        }
        out
    }

    /// Every recorded field, against the parcel the port stored.
    ///
    /// Two the record does not carry are not compared: `SimwidePrims`, for
    /// which Ferroan keeps no per-parcel prim count, and the media details, the
    /// claim, the auction and the access list, which the oracle leaves at their
    /// `LandData` defaults on both sides.
    fn assert_record(case: &str, parcel: &Parcel, record: &Land, starts: &[Start]) {
        assert_eq!(parcel.local_id, record.local_id, "{case}: local id");
        assert_eq!(parcel.owner, uuid(&record.owner_id), "{case}: owner");
        assert_eq!(parcel.group, uuid(&record.group_id), "{case}: group");
        assert_eq!(
            parcel.group_owned, record.is_group_owned,
            "{case}: group owned"
        );
        assert_eq!(parcel.name, record.name, "{case}: name");
        assert_eq!(
            parcel.description, record.description,
            "{case}: description"
        );
        assert_eq!(parcel.flags, record.flags, "{case}: flags");
        assert_eq!(parcel.area, record.area, "{case}: area");
        assert_eq!(parcel.aabb_min, record.aabb_min, "{case}: box minimum");
        assert_eq!(parcel.aabb_max, record.aabb_max, "{case}: box maximum");
        assert_eq!(
            parcel.simwide_area, record.simwide_area,
            "{case}: simwide area"
        );
        assert_eq!(parcel.dwell, record.dwell, "{case}: dwell");
        assert_eq!(
            parcel.landing_type, record.landing_type,
            "{case}: landing type"
        );
        assert_eq!(
            parcel.location, record.user_location,
            "{case}: landing point"
        );
        assert_eq!(parcel.look_at, record.user_look_at, "{case}: look at");
        assert_eq!(parcel.sale_price, record.sale_price, "{case}: sale price");
        assert_eq!(parcel.pass_price, record.pass_price, "{case}: pass price");
        assert_eq!(parcel.pass_hours, record.pass_hours, "{case}: pass hours");
        assert_eq!(parcel.music_url, record.music_url, "{case}: music url");
        assert_eq!(
            parcel.other_clean_time, record.other_clean_time,
            "{case}: clean time"
        );
        assert_eq!(parcel.see_avs, record.see_avs, "{case}: see avatars");
        assert_eq!(
            parcel.any_av_sounds, record.any_av_sounds,
            "{case}: any av sounds"
        );
        assert_eq!(
            parcel.group_av_sounds, record.group_av_sounds,
            "{case}: group av sounds"
        );
        assert_eq!(parcel.category, record.category, "{case}: category");

        // The GlobalID. `AddLandObject` gives every parcel the local id its
        // position in the case's list has, so a parcel the case started with
        // carries the id the case named and the record repeats it. The new one
        // carries `UUID.Random()` (1275): the record names the pin's own draw,
        // which no replay can repeat, so what it has is that it holds one and
        // that it is not the parent's (`check_case` reads the pair).
        let named = usize::try_from(record.local_id)
            .ok()
            .and_then(|id| id.checked_sub(1))
            .and_then(|index| starts.get(index));
        match named {
            Some(start) => {
                assert_eq!(
                    parcel_id(&start.id),
                    uuid(&record.global_id),
                    "{case}: the record's id is the case's"
                );
                assert_eq!(
                    parcel.id,
                    uuid(&record.global_id),
                    "{case}: the started parcel keeps its global id"
                );
            }
            None => {
                assert!(
                    !parcel.id.is_nil(),
                    "{case}: the new parcel takes a fresh global id"
                );
            }
        }
    }

    /// The region's parcels before the divide, built the way the oracle builds
    /// them: `AddLandObject` (739-828) over the rectangles the case's bitmap
    /// covers, then `ForceUpdateLandInfo` (1188-1192) for the area and the box.
    /// `update_geometry(None)` stands in for the oracle scene's absent
    /// `Heightmap`, which is what makes the recorded box's Z zero on both sides.
    fn map_from(starts: &[Start]) -> ParcelMap {
        // INFALLIBLE: 256 is inside the edge range `check_edge` accepts.
        let mut map = ParcelMap::empty([256, 256]).expect("region");
        let side = map.width as i32;
        for start in starts {
            let mut parcel = Parcel::estate_land(uuid(&start.owner_id), 1);
            parcel.id = parcel_id(&start.id);
            parcel.name = start.name.clone();
            parcel.flags = start.flags;
            parcel.dwell = start.dwell;
            parcel.landing_type = start.landing_type;
            parcel.sale_price = start.sale_price;
            parcel.pass_price = start.pass_price;
            parcel.pass_hours = start.pass_hours;
            parcel.music_url = start.music_url.clone().unwrap_or_default();
            parcel.other_clean_time = start.other_clean_time;
            if let Some(group) = start.group_id.as_deref() {
                parcel.group = uuid(group);
            }
            parcel.group_owned = start.group_owned;
            if let Some(location) = start.location {
                parcel.location = location;
            }
            if let Some(look_at) = start.look_at {
                parcel.look_at = look_at;
            }
            parcel.local_id = map.parcels.len() as i32 + 1;
            let id = parcel.local_id as u32;

            // The oracle's bitmap helper: each bound divided by the land unit,
            // clamped to the grid, east and north exclusive.
            let cell = |metres: i32| (metres / LAND_UNIT).clamp(0, side);
            let (west, east) = (cell(start.west), cell(start.east));
            let (south, north) = (cell(start.south), cell(start.north));
            let mut area = 0;
            {
                let cells = Arc::make_mut(&mut map.cells);
                for y in south..north {
                    for x in west..east {
                        cells[(y * side + x) as usize] = id;
                        area += 16;
                    }
                }
            }
            parcel.area = area;
            map.parcels.push(parcel);
        }
        map.update_geometry(None);
        map
    }

    /// The region's folded answers and the groups the membership rule reads.
    struct Folded {
        administrator: bool,
        permissions: PermissionMode,
        estate_staff: bool,
        groups: Vec<Uuid>,
    }

    /// The region's answers, folded as the frame folds them: `IsGridAdministrator`
    /// (PermissionsModule.cs 641-660) over the case's user level, the estate rule
    /// (`IsEstateManagerOrOwner`, EstateSettings.cs 376-379), and the mode the
    /// module's absence answers (`Scene.Permissions.cs` 911-923, 942-953).
    fn fold(fixture: &Fixture, row: &Row, actor: Uuid) -> Folded {
        let settings = &fixture.settings;
        let input = &row.input;
        let allow_grid_admins = settings.force_grid_gods_only || settings.allow_grid_gods;
        let region_owner_is_admin = !settings.force_grid_gods_only && settings.region_owner_is_god;
        let region_manager_is_admin =
            !settings.force_grid_gods_only && settings.region_manager_is_god;
        let estate_staff = actor == uuid(&fixture.users.estate_owner)
            || (input.estate_managers && actor == uuid(&fixture.users.manager));
        let grid_admin = allow_grid_admins && input.user_level >= 200;
        let administrator = !input.no_permissions_module
            && !actor.is_nil()
            && ((region_owner_is_admin && actor == uuid(&fixture.users.estate_owner))
                || (region_manager_is_admin && estate_staff)
                || grid_admin);
        let permissions = if input.no_permissions_module {
            PermissionMode::NoModule
        } else if settings.serverside_object_permissions {
            PermissionMode::Enforce
        } else {
            PermissionMode::Bypass
        };
        // The groups proxy answers a membership for a group the case's parcels
        // carry (`MemberOf`), and the case's `member` flag stands in for the
        // membership row's existence, which is all `IsGroupMember`
        // (PermissionsModule.cs 530-544) reads of it.
        let groups: Vec<Uuid> = input
            .parcels
            .iter()
            .flatten()
            .filter_map(|start| start.group_id.as_deref())
            .map(uuid)
            .collect();
        Folded {
            administrator,
            permissions,
            estate_staff,
            groups,
        }
    }
}

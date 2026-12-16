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
//   Source/OpenSim.Data.SQLite/SQLiteSimulationData.cs
//   Source/OpenSim.Framework/{LandData,ViewerDaycycle,ViewerEnvironment,ViewerSky,ViewerWater}.cs
//   Source/OpenSim.Region.CoreModules/World/Land/{LandObject,LandManagementModule}.cs
//   Source/OpenSim.Data.MySQL/MySQLSimulationData.cs (LoadLandObjects, BuildLandData)
//   Source/OpenSim.Data.PGSQL/PGSQLSimulationData.cs (LoadLandObjects, BuildLandData)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
//   MySQL and PostgreSQL land load: OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Land rows and the immutable region parcel map, in four-metre cells.
//!
//! SQLite reads `Desc`. MySQL and PostgreSQL read `Description`
//! (`MySQLSimulationData.BuildLandData`, `PGSQLSimulationData.BuildLandData`).
//! Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`.

pub mod buy;
pub mod cap_body;
pub mod edit;
pub mod info;
pub mod oar;
mod overlay;
mod properties;
pub mod returning;
pub(crate) mod vector_text;

pub use oar::{OarParcel, OarParcelError, ParcelLoad, ParcelOptions, load_parcels};
pub use overlay::OverlayPacket;
pub(crate) use properties::{LivePrim, forced_select_ids, prim_counts, select_over};
pub use properties::{ParcelPropertiesSend, ParcelRegion, PrimCounts, PropertiesRequest};

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use ferroan_db::{Backend, Pool};
use ferroan_diag::{Kind, REGION_PARCEL_ACCESS, REGION_PARCEL_BYTES, REGION_PARCELS};
use ferroan_llsd::Llsd;

use crate::objects::ObjectStoreKind;
use crate::row_cell::{Cell, CellRow};
use futures_util::TryStreamExt;
use serde_json::Value;
use sqlx::{Row, SqliteConnection, SqlitePool, sqlite::SqliteRow};
use uuid::Uuid;

const MAX_PARCELS: i64 = 65_536;
const MAX_ACCESS: i64 = 65_536;
const MAX_BYTES: i64 = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ParcelError {
    #[error("parcel store: {0}")]
    Store(#[from] ferroan_db::DbError),
    #[error("parcel query: {0}")]
    Query(#[from] sqlx::Error),
    #[error("invalid parcel column {0}")]
    Column(&'static str),
    #[error("parcel store exceeds {0}")]
    Limit(&'static str),
    #[error(transparent)]
    Size(#[from] crate::TerrainError),
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(serde::Deserialize))]
pub struct LandAccess {
    pub agent: Uuid,
    pub flags: u32,
    pub expires: i32,
}

/// The `music_url` field's test-only reader: the JSON text into one shared
/// allocation, the type the field carries.
#[cfg(test)]
fn music_url_from_json<'de, D>(deserializer: D) -> Result<Arc<str>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(Arc::from(
        <String as serde::Deserialize>::deserialize(deserializer)?.as_str(),
    ))
}

#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(test, derive(serde::Deserialize))]
pub struct Parcel {
    pub id: Uuid,
    pub local_id: i32,
    pub owner: Uuid,
    pub group: Uuid,
    pub group_owned: bool,
    pub name: String,
    pub description: String,
    pub area: i32,
    #[cfg_attr(test, serde(default))]
    pub simwide_area: i32,
    pub auction: u32,
    pub category: i32,
    pub claim_date: i32,
    pub claim_price: i32,
    pub sale_price: i32,
    pub status: i32,
    pub flags: u32,
    pub landing_type: u8,
    pub media_auto_scale: u8,
    pub media_id: Uuid,
    pub media_url: String,
    /// The music URL. A reset writes one shared allocation to every parcel of
    /// the region, the way the pin assigns one `string` reference to every
    /// `LandData` (`RemoteAdminPlugin.cs` 2276-2281, 2296-2297;
    /// docs/found/Q696.md), so the stored text does not scale with the parcel
    /// count the way a per-parcel copy would.
    #[cfg_attr(test, serde(deserialize_with = "music_url_from_json"))]
    pub music_url: Arc<str>,
    pub pass_hours: f32,
    pub pass_price: i32,
    pub snapshot: Uuid,
    pub dwell: f32,
    pub media_type: String,
    pub media_description: String,
    pub media_size: [i32; 2],
    pub media_loop: bool,
    pub obscure_media: bool,
    pub obscure_music: bool,
    pub see_avs: bool,
    pub any_av_sounds: bool,
    pub group_av_sounds: bool,
    pub location: [f32; 3],
    pub look_at: [f32; 3],
    /// Bounding box from `LandObject.UpdateGeometryValues`, stored when the
    /// land is loaded. A later encode reads these samples.
    #[cfg_attr(test, serde(default))]
    pub aabb_min: [f32; 3],
    #[cfg_attr(test, serde(default))]
    pub aabb_max: [f32; 3],
    pub auth_buyer: Uuid,
    pub other_clean_time: i32,
    #[cfg_attr(test, serde(skip))]
    /// The persisted LLSD text of the loaded viewer environment.
    pub environment: Option<String>,
    pub environment_version: i32,
    pub access: Vec<LandAccess>,
}

impl Parcel {
    /// LandData constructor, then CreateDefaultParcel's estate owner and claim time.
    fn estate_land(owner: Uuid, claim_date: i32) -> Self {
        Self {
            id: Uuid::new_v4(),
            owner,
            claim_date,
            name: "Your Parcel".into(),
            landing_type: 2,
            flags: 1 | 2 | 8 | 64 | (1 << 13) | (1 << 27) | (1 << 29),
            media_type: "none/none".into(),
            see_avs: true,
            any_av_sounds: true,
            group_av_sounds: true,
            environment_version: -1,
            local_id: 0,
            group: Uuid::nil(),
            group_owned: false,
            description: String::new(),
            area: 0,
            simwide_area: 0,
            auction: 0,
            category: 0,
            claim_price: 0,
            sale_price: 0,
            status: 0,
            media_auto_scale: 0,
            media_id: Uuid::nil(),
            media_url: String::new(),
            music_url: Arc::from(""),
            pass_hours: 0.0,
            pass_price: 0,
            snapshot: Uuid::nil(),
            dwell: 0.0,
            media_description: String::new(),
            media_size: [0; 2],
            media_loop: false,
            obscure_media: false,
            obscure_music: false,
            location: [0.0; 3],
            look_at: [0.0; 3],
            aabb_min: [0.0; 3],
            aabb_max: [0.0; 3],
            auth_buyer: Uuid::nil(),
            other_clean_time: 0,
            environment: None,
            access: Vec::new(),
        }
    }
}

struct StoredParcel {
    data: Parcel,
    bitmap: Vec<u8>,
}

/// `PermissionsModule.IsAdministrator`, supplied by the region. The default
/// answers false. The region installs `StaffGate`'s god rule.
pub type Administrator = Arc<dyn Fn(Uuid) -> bool + Send + Sync>;

/// The three estate flags a parcel edit reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EstateFlags {
    /// `EstateSettings.TaxFree`: the pass and access flags stay out of the
    /// delta when it is set (`LandObject.cs` 661).
    pub tax_free: bool,
    /// `EstateSettings.DenyMinors`, forced onto the parcel's flags (688-693).
    pub deny_minors: bool,
    /// `EstateSettings.DenyAnonymous`, forced onto the parcel's flags (694-699).
    pub deny_anonymous: bool,
}

struct EstateBan {
    /// `EstateSettings.EstateOwner`. Absent from the row keeps the INI owner.
    owner: Uuid,
    /// `EstateSettings.l_EstateManagers`.
    managers: Vec<Uuid>,
    /// `EstateSettings.TaxFree`. Region access control is the only check then.
    tax_free: bool,
    /// `EstateSettings.DenyMinors`, whose getter is `DoDenyMinors &&
    /// m_DenyMinors` and `DoDenyMinors` is a public field defaulting to true
    /// (`EstateSettings.cs` 236-239, 307). `LandObject.UpdateLandProperties`
    /// forces it onto the parcel's flags (688-693).
    deny_minors: bool,
    /// `EstateSettings.DenyAnonymous`, the same shape (156-159, 308). Forced
    /// onto the parcel's flags at 694-699.
    deny_anonymous: bool,
    administrator: Administrator,
}

impl EstateBan {
    fn fresh(owner: Uuid) -> Self {
        Self {
            owner,
            managers: Vec::new(),
            tax_free: false,
            deny_minors: false,
            deny_anonymous: false,
            administrator: Arc::new(|_| false),
        }
    }
}

/// One `XmlRpcResetLand` request's three optional writes
/// (`RemoteAdminPlugin.cs` 2265-2309, Pin10 `7dbaf74dd6`), each parsed by the
/// remote-admin listener before it reaches the frame. A field is `Some` only
/// when the request carried the member and its text parsed: `group` is the
/// `UUID.TryParse` result (2274-2275), `music` the member's text however it
/// came (2276-2281 — an empty or all-whitespace member's text never arrives:
/// the reader captures none for it, the deserializer boxes the null the guard
/// skips, which `reset-land.json` records; `Some("")` stays representable
/// because the pin's setter stores the text any caller hands it), and `flags`
/// the `UInt32.TryParse` result (2283-2284).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetLand {
    /// `LandData.GroupID` (LandData.cs 350-360), which the pin writes whether
    /// or not the parcel is group-owned.
    pub group: Option<Uuid>,
    /// `LandData.MusicURL` (LandData.cs 543-553).
    pub music: Option<String>,
    /// `LandData.Flags` (LandData.cs 410-420), with no masking: the pin's
    /// setter stores the `uint` as it arrives.
    pub flags: Option<u32>,
}

impl ResetLand {
    /// Whether the request asked for any write at all. The pin still calls
    /// `UpdateLandObject` for every parcel when it asked for none (2302), but
    /// that swaps each `LandData` for an identical copy and fires the event a
    /// production region's subscriptions hold — re-storing the same row, which
    /// no caller of this map can read apart — so a request with all three
    /// fields `None` changes nothing a caller can read here
    /// (docs/found/Q696.md records the difference).
    pub fn is_empty(&self) -> bool {
        self.group.is_none() && self.music.is_none() && self.flags.is_none()
    }
}

pub struct ParcelMap {
    width: usize,
    /// Shared between a map and every copy [`Self::replaced`] hands out, which
    /// is why an edit costs a parcel vector and not the grid: no edit moves a
    /// parcel's cells, and [`Self::insert`] — the only writer — runs while the
    /// map is under construction and holds the grid alone.
    cells: Arc<[u32]>,
    parcels: Vec<Parcel>,
    /// Shared so a later estate read updates every holder of this map.
    ban: Arc<Mutex<EstateBan>>,
    /// Empty element for this region plus 8192 bytes. Fixed with the map size.
    text_limit: u64,
}

impl ParcelMap {
    pub fn parcels(&self) -> &[Parcel] {
        &self.parcels
    }

    /// Parcel at a four-metre cell, with (0, 0) in the southwest.
    pub fn at_cell(&self, x: usize, y: usize) -> Option<&Parcel> {
        if x >= self.width || y >= self.cells.len() / self.width {
            return None;
        }
        let id = self.cells[y * self.width + x];
        self.parcels.get(id.checked_sub(1)? as usize)
    }

    /// `GetLandObject(float, float)`: truncate to an integer metre, return
    /// nothing outside the region, then index the 4 m cell. An empty land
    /// list is nothing, including inside the region.
    pub fn at_metres(&self, x: f32, y: f32) -> Option<&Parcel> {
        if self.width == 0 || !x.is_finite() || !y.is_finite() {
            return None;
        }
        let x = x as i32;
        let y = y as i32;
        let height = self.cells.len() / self.width;
        let size_x = (self.width * 4) as i32;
        let size_y = (height * 4) as i32;
        if x < 0 || y < 0 || x >= size_x || y >= size_y {
            return None;
        }
        self.at_cell((x / 4) as usize, (y / 4) as usize)
    }

    /// `GetLandObjectClippedXY`, `LandManagementModule.cs` 985-1018 at Pin10:
    /// round each axis to a whole metre, clamp it into the region, then index
    /// the four-metre cell. This is the round-and-clamp form the
    /// `RemoteParcelRequest` cap uses; [`Self::at_metres`] is the truncating
    /// `GetLandObject` and refuses a point outside the region, so a point just
    /// past a border or between cells resolves differently here.
    pub fn at_metres_clipped(&self, x: f32, y: f32) -> Option<&Parcel> {
        if self.width == 0 {
            return None;
        }
        let height = self.cells.len() / self.width;
        let (cx, cy) =
            crate::land_id::clipped_cell(x, y, (self.width * 4) as i32, (height * 4) as i32);
        self.at_cell(cx, cy)
    }

    /// A parcel's `LandData.FakeID`. `LandObject.UpdateGeometryValues`
    /// (`LandObject.cs` 1203-1292 at Pin10) walks the parcel's cells x outer,
    /// y inner, keeps the last marked cell and packs `lastX * LandUnit`,
    /// `lastY * LandUnit` with the region handle. Nothing for a parcel with no
    /// cell, which a lookup-reached parcel never is.
    pub fn parcel_fake_id(&self, region_handle: u64, local_id: i32) -> Option<Uuid> {
        if self.width == 0 {
            return None;
        }
        let height = self.cells.len() / self.width;
        let (lx, ly) = crate::land_id::last_cell(&self.cells, self.width, height, local_id)?;
        Some(crate::land_id::build_fake_parcel_id(
            region_handle,
            (lx * 4) as u32,
            (ly * 4) as u32,
        ))
    }

    /// `m_landList.TryGetValue(localID)`: the stored parcel by its local id.
    /// The UDP parcel packets address the map by this id
    /// (`LandManagementModule.cs` 1687, 2379).
    pub fn by_local_id(&self, local_id: i32) -> Option<&Parcel> {
        self.parcels
            .iter()
            .find(|parcel| parcel.local_id == local_id)
    }

    /// The only constructor: an empty map over `size` metres, with no parcel
    /// and the estate's default ban list. Crate-visible because a frame test
    /// outside this module builds one to install an administrator rule.
    pub(crate) fn empty(size: [u32; 2]) -> Result<Self, ParcelError> {
        for side in size {
            crate::height::check_edge(i32::try_from(side).unwrap_or(i32::MAX))?;
        }
        let width = size[0] as usize / 4;
        let count = width * (size[1] as usize / 4);
        let cells_y = count.checked_div(width).unwrap_or(0);
        Ok(Self {
            width,
            cells: Arc::from(vec![0; count]),
            parcels: Vec::new(),
            ban: Arc::new(Mutex::new(EstateBan::fresh(Uuid::nil()))),
            text_limit: properties::empty_text_limit(width, cells_y),
        })
    }

    #[cfg(test)]
    pub(crate) fn set_description(&mut self, local_id: i32, description: String) {
        if let Some(parcel) = self
            .parcels
            .iter_mut()
            .find(|parcel| parcel.local_id == local_id)
        {
            parcel.description = description;
        }
    }

    /// The stored estate row. `owner` of `None` keeps the owner already stored,
    /// which is `[Estates] DefaultEstateOwnerUUID` until this runs.
    pub fn set_estate(&self, owner: Option<Uuid>, managers: Vec<Uuid>, tax_free: bool) {
        let mut ban = self.ban.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(owner) = owner {
            ban.owner = owner;
        }
        ban.managers = managers;
        ban.tax_free = tax_free;
    }

    /// `IsAdministrator`. The region passes the permissions god rule.
    pub fn set_administrator(&self, administrator: Administrator) {
        self.ban
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .administrator = administrator;
    }

    /// The installed administrator rule. The lock is released before the call.
    pub fn is_administrator(&self, agent: Uuid) -> bool {
        let administrator = {
            let ban = self.ban.lock().unwrap_or_else(|poison| poison.into_inner());
            Arc::clone(&ban.administrator)
        };
        administrator(agent)
    }

    #[cfg(test)]
    pub(crate) fn set_tax_free(&self, tax_free: bool) {
        self.ban
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .tax_free = tax_free;
    }

    /// `EstateSettings.DenyMinors` and `EstateSettings.DenyAnonymous`. The
    /// region installs them from the estate row, as it installs the owner, the
    /// managers and `TaxFree`.
    pub fn set_estate_deny(&self, deny_minors: bool, deny_anonymous: bool) {
        let mut ban = self.ban.lock().unwrap_or_else(|poison| poison.into_inner());
        ban.deny_minors = deny_minors;
        ban.deny_anonymous = deny_anonymous;
    }

    /// `EstateSettings.TaxFree`, `DenyMinors` and `DenyAnonymous`, the three
    /// estate flags `LandObject.UpdateLandProperties` reads (661, 688-699).
    pub fn estate_flags(&self) -> EstateFlags {
        let ban = self.ban.lock().unwrap_or_else(|poison| poison.into_inner());
        EstateFlags {
            tax_free: ban.tax_free,
            deny_minors: ban.deny_minors,
            deny_anonymous: ban.deny_anonymous,
        }
    }

    /// `EstateSettings.IsEstateManagerOrOwner` (`EstateSettings.cs` 376-379):
    /// the estate owner or one of its managers. `PermissionsModule.IsEstateManager`
    /// (674-681) and `LandObject.CanResell` (738-743) read it. `TaxFree` and
    /// the parcel owner are not part of it; [`Self::exempts`] is the wider ban
    /// exemption that includes them.
    pub fn is_estate_staff(&self, agent: Uuid) -> bool {
        let (owner, managers) = {
            let ban = self.ban.lock().unwrap_or_else(|poison| poison.into_inner());
            (ban.owner, ban.managers.clone())
        };
        agent == owner || managers.contains(&agent)
    }

    /// `LandObject.ContainsPoint` (399-409): the region bounds first, then the
    /// 4 m cell. A cell another parcel holds is not this parcel's, which is
    /// what the parcel's own bitmap says on a multi-parcel region.
    pub fn contains_point(&self, local_id: i32, x: i32, y: i32) -> bool {
        if self.width == 0 {
            return false;
        }
        let height = self.cells.len() / self.width;
        let size_x = (self.width * 4) as i32;
        let size_y = (height * 4) as i32;
        if x < 0 || y < 0 || x >= size_x || y >= size_y {
            return false;
        }
        // The bounds above keep both coordinates non-negative, so neither
        // conversion can fail; the fallible form is what the lints allow.
        let (Ok(row), Ok(col)) = (usize::try_from(y / 4), usize::try_from(x / 4)) else {
            return false;
        };
        let cell = row * self.width + col;
        self.cells
            .get(cell)
            .is_some_and(|id| *id == u32::try_from(local_id).unwrap_or(u32::MAX))
    }

    /// `LandChannel.UpdateLandObject` (`LandObject.cs` 714), the one stored
    /// parcel replaced.
    ///
    /// The frame holds the map behind an `Arc` and the region holds a reference
    /// into it, so an edit is applied to a copy and the caller swaps the copy
    /// in. The estate row stays shared, as [`Self::set_estate`] requires, and
    /// the cell grid, the width and the text bound carry over unchanged: an
    /// edit stores fields, it never moves a parcel, and the grid is therefore
    /// shared with the copy rather than copied — a whole-region grid is 4 MiB
    /// at the 4096 m edge [`crate::height::check_edge`] allows, and the pin's
    /// `UpdateLandObject` replaces one dictionary entry. Nothing is stored for
    /// an unknown local id.
    ///
    /// The lookup is by value, the way the pin's dictionary is keyed and the
    /// way [`Self::by_local_id`] reads it, and not by position: the caller
    /// found this parcel through that accessor and gated the edit on it, so a
    /// positional index here could answer `None` for a parcel it had just
    /// changed and drop both the edit and the send fan-out without a word.
    /// The load path builds the vector in local-id order — `insert` and
    /// `fill_unclaimed` each assign `parcels.len() + 1` and push — so the two
    /// agree today; this is what keeps them from being able to disagree.
    pub fn replaced(&self, local_id: i32, parcel: Parcel) -> Option<ParcelMap> {
        if parcel.local_id != local_id {
            return None;
        }
        let index = self
            .parcels
            .iter()
            .position(|stored| stored.local_id == local_id)?;
        let mut parcels = self.parcels.clone();
        parcels[index] = parcel;
        Some(Self {
            width: self.width,
            cells: Arc::clone(&self.cells),
            parcels,
            ban: Arc::clone(&self.ban),
            text_limit: self.text_limit,
        })
    }

    /// `XmlRpcResetLand`'s parcel loop (`RemoteAdminPlugin.cs` 2291-2305):
    /// every parcel of the region takes the request's writes, in the pin's
    /// field order — music, then group, then flags — and none of the three is
    /// gated on a permission, an estate or the parcel's owner. The result is
    /// the map the frame then holds, the way the pin's `UpdateLandObject`
    /// (LandManagementModule.cs 252-275) leaves each land object holding the
    /// written `LandData`; the pin swaps each `LandData` for a copy of itself
    /// here, which reads the same to every caller but this map.
    pub fn reset_land(&self, reset: &ResetLand) -> ParcelMap {
        // One allocation for the whole region's write, the way the pin assigns
        // one `string` reference to every `LandData` (2296-2297): the stored
        // text is not multiplied by the parcel count (docs/found/Q696.md).
        let music = reset.music.as_deref().map(Arc::from);
        let mut parcels = self.parcels.clone();
        for parcel in &mut parcels {
            if let Some(shared) = &music {
                parcel.music_url = Arc::clone(shared);
            }
            if let Some(group) = reset.group {
                parcel.group = group;
            }
            if let Some(flags) = reset.flags {
                parcel.flags = flags;
            }
        }
        ParcelMap {
            width: self.width,
            cells: Arc::clone(&self.cells),
            parcels,
            ban: Arc::clone(&self.ban),
            text_limit: self.text_limit,
        }
    }

    /// `IsBannedFromLand`'s exemptions (`LandObject.cs` 873–885): `TaxFree`,
    /// `IsAdministrator`, `IsEstateManagerOrOwner`, then the parcel owner.
    pub(crate) fn exempts(&self, agent: Uuid, parcel_owner: Uuid) -> bool {
        let (tax_free, owner, managers, administrator) = {
            let ban = self.ban.lock().unwrap_or_else(|poison| poison.into_inner());
            (
                ban.tax_free,
                ban.owner,
                ban.managers.clone(),
                Arc::clone(&ban.administrator),
            )
        };
        tax_free
            || administrator(agent)
            || agent == owner
            || managers.contains(&agent)
            || agent == parcel_owner
    }

    fn insert(&mut self, StoredParcel { mut data, bitmap }: StoredParcel) {
        let indices = bitmap_cells(&bitmap, self.width, self.cells.len());
        if indices.clone().any(|i| self.cells[i] != 0) {
            log::warn!("ignoring overlapping parcel {}", data.id);
            return;
        }
        data.local_id = self.parcels.len() as i32 + 1;
        if data.group_owned {
            data.group = data.owner;
        }
        data.area = 0;
        // The map is under construction here and no replaced copy holds the
        // grid, so `make_mut` writes in place; were one to hold it, the grid
        // would be cloned once rather than written through under it.
        let cells = Arc::make_mut(&mut self.cells);
        for i in indices {
            cells[i] = data.local_id as u32;
            data.area += 16;
        }
        self.parcels.push(data);
    }

    fn fill_unclaimed(&mut self, estate: Uuid, now: i32) {
        let unclaimed = self.cells.iter().filter(|id| **id == 0).count();
        if unclaimed > 0 {
            let id = if self.parcels.len() == 1 {
                // D80: the area and the final live cell map agree.
                self.parcels[0].area = (self.cells.len() * 16) as i32;
                1
            } else {
                let mut parcel = Parcel::estate_land(estate, now);
                parcel.local_id = self.parcels.len() as i32 + 1;
                parcel.area = (16 * unclaimed) as i32;
                let id = parcel.local_id as u32;
                self.parcels.push(parcel);
                id
            };
            for cell in Arc::make_mut(&mut self.cells) {
                if *cell == 0 {
                    *cell = id;
                }
            }
        }
        let mut owned_area = HashMap::new();
        for parcel in &self.parcels {
            *owned_area.entry(parcel.owner).or_insert(0) += parcel.area;
        }
        for parcel in &mut self.parcels {
            parcel.simwide_area = owned_area[&parcel.owner];
        }
    }
}

/// One parcel covering a 256 m region, whose owner may rez on it: `flags`
/// replaces the estate defaults. Region tests compile this crate as a
/// dependency and build frames with it, so `cfg(test)` would hide the
/// constructor — the reason [`TerrainFrame::reprioritize_settings`] is
/// exported the same way. This is a test fixture builder, not a region
/// input: the live parcel map comes from the parcel store at startup.
#[doc(hidden)]
pub fn test_parcel_cover(owner: Uuid, flags: u32) -> ParcelMap {
    // INFALLIBLE: 256 is inside the edge range `check_edge` accepts.
    #[allow(clippy::expect_used)]
    let mut map = ParcelMap::empty([256, 256]).expect("region");
    let mut parcel = Parcel::estate_land(owner, 1);
    parcel.flags = flags;
    parcel.local_id = 1;
    parcel.area = 256 * 256;
    parcel.simwide_area = parcel.area;
    map.parcels.push(parcel);
    Arc::make_mut(&mut map.cells).fill(1);
    map.set_estate(Some(owner), Vec::new(), false);
    map
}

/// One parcel covering a 256 m region at a `LandData.Dwell`, exported the
/// way [`test_parcel_cover`] is: the Q654 dwell wire replay (ferroan-client's
/// circuit test) compiles this crate as a dependency and builds its frame
/// with it, so `cfg(test)` would hide the constructor. This is a test fixture
/// builder, not a region input: the live parcel map comes from the parcel
/// store at startup, and no viewer edit moves `Dwell`.
#[doc(hidden)]
pub fn test_parcel_dwell(owner: Uuid, dwell: f32) -> ParcelMap {
    // INFALLIBLE: 256 is inside the edge range `check_edge` accepts.
    #[allow(clippy::expect_used)]
    let mut map = ParcelMap::empty([256, 256]).expect("region");
    let mut parcel = Parcel::estate_land(owner, 1);
    parcel.local_id = 1;
    parcel.area = 256 * 256;
    parcel.simwide_area = parcel.area;
    parcel.dwell = dwell;
    map.parcels.push(parcel);
    Arc::make_mut(&mut map.cells).fill(1);
    map.set_estate(Some(owner), Vec::new(), false);
    map
}

/// One parcel of the Q654 dwell replay: its local id, its `LandData.Dwell`
/// and the cell rectangles its bitmap marks, in cell coordinates
/// (inclusive `(x0, y0, x1, y1)` pairs over the 4 m grid).
#[cfg(test)]
pub struct DwellCase {
    /// The parcel's `LocalID`, which the map's cell grid stores.
    pub local_id: i32,
    /// The parcel's `LandData.Dwell`, sent in the reply as the packet's
    /// float.
    pub dwell: f32,
    /// The marked cells, as inclusive cell-coordinate rectangles.
    pub rects: Vec<(i32, i32, i32, i32)>,
}

/// The Q654 dwell replay's region map: the fixture's case parcels over a
/// 256 m region, each marking its rectangles and carrying its dwell.
/// `cfg(test)` like [`test_parcel_bands`]: the replay lives in this crate's
/// frame tests, and a fixture builder that writes into `map.cells` stays out
/// of the production library.
#[cfg(test)]
pub fn test_dwell_map(parcels: &[DwellCase]) -> ParcelMap {
    // INFALLIBLE: 256 is inside the edge range `check_edge` accepts.
    #[allow(clippy::expect_used)]
    let mut map = ParcelMap::empty([256, 256]).expect("region");
    for case in parcels {
        let mut parcel = Parcel::estate_land(Uuid::nil(), 1);
        parcel.local_id = case.local_id;
        parcel.dwell = case.dwell;
        map.parcels.push(parcel);
        let width = map.width as i32;
        let cells = Arc::make_mut(&mut map.cells);
        for &(x0, y0, x1, y1) in &case.rects {
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let index = (y * width + x) as usize;
                    cells[index] = case.local_id as u32;
                }
            }
        }
    }
    map.set_estate(Some(Uuid::nil()), Vec::new(), false);
    map
}

/// One band of parcels for [`test_parcel_bands`]: the integer-metre X range a
/// parcel covers across every Y, and the `LandData` values its row carries.
///
/// Exported the way [`test_parcel_cover`] is, because a region's tests compile
/// this crate as a dependency and build frames with it: Q696's reset-land
/// fixture mirror builds its three parcels through it. The band fields are the
/// ones the reset writes carry per parcel; a field they do not hold, the music
/// URL among them, a region's test sets through [`ParcelMap::replaced`] after
/// the build.
pub struct ParcelBand {
    /// Inclusive lower bound in integer metres.
    pub min_x: i32,
    /// Exclusive upper bound in integer metres.
    pub max_x: i32,
    /// `LandData.OwnerID`.
    pub owner: Uuid,
    /// `LandData.GroupID`.
    pub group: Uuid,
    /// `LandData.Flags`.
    pub flags: u32,
    /// `LandData.Name`.
    pub name: String,
}

/// A test fixture builder, not a region input: a region covered by bands of
/// parcels, each covering `[min_x, max_x)` in integer metres across every Y,
/// with nothing outside the bands — so a lookup past the last band answers no
/// parcel, which is the branch `llScriptDanger`'s `parcel == null` reads
/// (`LSLSystemAPI.cs` 11102-11103 at Pin10 `7dbaf74dd6`). The live parcel map
/// comes from the parcel store at startup. This is what the region identity
/// replay (Q459) builds its parcels from, and what Q696's reset-land fixture
/// mirror builds its three-parcel world with; it is exported the way
/// [`test_parcel_cover`] is, for the region tests that compile this crate as a
/// dependency.
pub fn test_parcel_bands(bands: &[ParcelBand]) -> ParcelMap {
    // INFALLIBLE: 256 is inside the edge range `check_edge` accepts.
    #[allow(clippy::expect_used)]
    let mut map = ParcelMap::empty([256, 256]).expect("region");
    let rows = map.cells.len() / map.width;
    for (index, band) in bands.iter().enumerate() {
        // The cell index the map stores is one past the parcel's position, and
        // zero means no parcel (`at_cell` subtracts one and refuses zero).
        let id = (index + 1) as u32;
        let mut parcel = Parcel::estate_land(Uuid::nil(), 1);
        parcel.local_id = id as i32;
        parcel.owner = band.owner;
        parcel.group = band.group;
        parcel.flags = band.flags;
        parcel.name = band.name.clone();
        map.parcels.push(parcel);
        let first = (band.min_x / 4).max(0) as usize;
        let last = ((band.max_x - 1) / 4).clamp(0, map.width as i32 - 1) as usize;
        // The cells are shared through an `Arc` since Q647's row: write them
        // through `make_mut`, the way `test_parcel_cover` does, so the builder
        // works on the unique map it just created and never on a shared copy.
        let cells = Arc::make_mut(&mut map.cells);
        for row in 0..rows {
            for column in first..=last {
                cells[row * map.width + column] = id;
            }
        }
    }
    map.set_estate(Some(Uuid::nil()), Vec::new(), false);
    map
}

#[cfg(test)]
impl ParcelMap {
    /// One parcel covering a 256 m region. `flags` replaces the estate defaults.
    pub(crate) fn test_cover(owner: Uuid, flags: u32) -> Self {
        test_parcel_cover(owner, flags)
    }

    /// The single parcel from [`Self::test_cover`] belongs to this group.
    pub(crate) fn set_group(&mut self, group: Uuid) {
        if let Some(parcel) = self.parcels.first_mut() {
            parcel.group = group;
        }
    }

    /// A 256 m region whose east half holds no parcel: local id 1 covers
    /// x < 128 and the east cells are unmarked. The `ParcelInfoRequest`
    /// gap-cell path (Q701b) needs it: the pin's clipped lookup throws on an
    /// unmarked cell (`m_landList[0]`, a `KeyNotFoundException` its catch does
    /// not take), so a request for the east half answers nothing and caches
    /// nothing.
    pub(crate) fn test_west_only(owner: Uuid) -> Self {
        let mut map = Self::test_east_west(owner, 0);
        let width = map.width;
        let height = map.cells.len() / width;
        let cells = Arc::make_mut(&mut map.cells);
        for y in 0..height {
            for x in width / 2..width {
                cells[y * width + x] = 0;
            }
        }
        map
    }

    /// `AnyAVSounds` and `GroupAVSounds` on the single parcel from
    /// [`Self::test_cover`], which `LandData` loads as true and true
    /// (`ScenePresence.ParcelAllowThisAvatarSounds` reads both).
    pub(crate) fn set_avatar_sounds(&mut self, any: bool, group: bool) {
        if let Some(parcel) = self.parcels.first_mut() {
            parcel.any_av_sounds = any;
            parcel.group_av_sounds = group;
        }
    }

    /// West of x=128 is local id 1. East is local id 2. Both use `flags`.
    pub(crate) fn test_east_west(owner: Uuid, flags: u32) -> Self {
        let mut map = Self::empty([256, 256]).expect("region");
        let mut west = Parcel::estate_land(owner, 1);
        west.flags = flags;
        west.local_id = 1;
        west.area = 128 * 256;
        west.simwide_area = 256 * 256;
        let mut east = Parcel::estate_land(owner, 1);
        east.id = Uuid::from_u128(2);
        east.flags = flags;
        east.local_id = 2;
        east.area = 128 * 256;
        east.simwide_area = 256 * 256;
        map.parcels.push(west);
        map.parcels.push(east);
        let width = map.width;
        let height = map.cells.len() / width;
        let cells = Arc::make_mut(&mut map.cells);
        for y in 0..height {
            for x in 0..width {
                cells[y * width + x] = if x < width / 2 { 1 } else { 2 };
            }
        }
        map.set_estate(Some(owner), Vec::new(), false);
        map
    }
}

#[cfg(test)]
pub(crate) fn limit_hits(id: &str, action: &str) -> u64 {
    let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"{action}\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&needle)?.parse().ok())
        .unwrap_or(0)
}

#[cfg(test)]
pub(crate) fn limits_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// ConvertBytesToLandBitmap clips the input first. A resulting 512 bytes
/// has the legacy 64-cell stride even in a larger or rectangular region.
///
/// `width` is the map's cell width. [`ParcelMap::empty`] builds that map
/// only after `terrain.edge`, so the width is 4..=1024. The stride is then
/// never zero, and `n / stride * width` fits in `usize`. The only caller is
/// [`ParcelMap::insert`], which passes `self.width` and `self.cells.len()`.
fn bitmap_cells(
    bytes: &[u8],
    width: usize,
    count: usize,
) -> impl Iterator<Item = usize> + Clone + '_ {
    let len = bytes.len().min(count / 8);
    let stride = if len == 512 { 64 } else { width };
    debug_assert!(len == 0 || width != 0);
    bytes[..len]
        .iter()
        .enumerate()
        .filter(|(_, byte)| **byte != 0)
        .flat_map(move |(i, byte)| {
            (0..8).filter_map(move |bit| {
                let n = i * 8 + bit;
                let x = n % stride;
                let cell = n / stride * width + x;
                (byte & (1 << bit) != 0 && x < width && cell < count).then_some(cell)
            })
        })
}

/// Load just this SQLite region. A missing file or absent store has no parcels.
/// When the file has no land row, the generated default still exists only in
/// this map. `store_default_parcel_if_absent` writes that parcel once.
/// Its claim time is the unix seconds of this call.
pub async fn open_parcels(
    connection: Option<&str>,
    region: Uuid,
    size: [u32; 2],
    estate: Uuid,
) -> Result<ParcelMap, ParcelError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i32;
    open_parcels_at(connection, region, size, estate, now).await
}

/// [`open_parcels`] with the default parcel's claim time supplied by the caller.
pub async fn open_parcels_at(
    connection: Option<&str>,
    region: Uuid,
    size: [u32; 2],
    estate: Uuid,
    now: i32,
) -> Result<ParcelMap, ParcelError> {
    open_stored_parcels_at(
        connection,
        ObjectStoreKind::Sqlite,
        region,
        size,
        estate,
        now,
    )
    .await
}

/// Load this region's land on SQLite, MySQL or PostgreSQL.
/// A missing file, or an absent store, has no parcels. The generated default
/// exists only in memory. MySQL and PostgreSQL do not insert a row.
pub async fn open_stored_parcels(
    connection: Option<&str>,
    kind: ObjectStoreKind,
    region: Uuid,
    size: [u32; 2],
    estate: Uuid,
) -> Result<ParcelMap, ParcelError> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i32;
    open_stored_parcels_at(connection, kind, region, size, estate, now).await
}

/// [`open_stored_parcels`] with the default parcel's claim time supplied by the caller.
pub async fn open_stored_parcels_at(
    connection: Option<&str>,
    kind: ObjectStoreKind,
    region: Uuid,
    size: [u32; 2],
    estate: Uuid,
    now: i32,
) -> Result<ParcelMap, ParcelError> {
    let mut map = ParcelMap::empty(size)?;
    map.set_estate(Some(estate), Vec::new(), false);
    if let Some(connection) = connection {
        match kind {
            ObjectStoreKind::Sqlite => {
                if ferroan_db::sqlite_filename(connection)?
                    .try_exists()
                    .map_err(sqlx::Error::Io)?
                {
                    let pool = Pool::open(Backend::Sqlite, connection, &["RegionStore"]).await?;
                    let result = match pool.sqlite() {
                        Some(sqlite) => {
                            load_rows(sqlite, region, map.cells.len() / 8, |row| map.insert(row))
                                .await
                        }
                        None => Err(ParcelError::Column("SQLite provider")),
                    };
                    pool.close().await;
                    result?;
                }
            }
            ObjectStoreKind::Mysql | ObjectStoreKind::Postgres => {
                let backend = match kind {
                    ObjectStoreKind::Mysql => Backend::Mysql,
                    ObjectStoreKind::Postgres => Backend::Postgres,
                    ObjectStoreKind::Sqlite => Backend::Sqlite,
                };
                let pool = Pool::open(backend, connection, &["RegionStore"]).await?;
                let result = load_remote_rows(&pool, kind, region, map.cells.len() / 8, |row| {
                    map.insert(row)
                })
                .await;
                pool.close().await;
                result?;
            }
        }
    }
    map.fill_unclaimed(estate, now);
    Ok(map)
}

const LAND_COLUMNS: &str = "UUID,LocalLandID,Name,Desc,OwnerUUID,IsGroupOwned,Area,AuctionID,Category,ClaimDate,ClaimPrice,GroupUUID,SalePrice,LandStatus,LandFlags,LandingType,MediaAutoScale,MediaTextureUUID,MediaURL,MusicURL,PassHours,PassPrice,SnapshotUUID,Dwell,MediaType,MediaDescription,MediaSize,MediaLoop,ObscureMedia,ObscureMusic,SeeAVs,AnyAVSounds,GroupAVSounds,UserLocationX,UserLocationY,UserLocationZ,UserLookAtX,UserLookAtY,UserLookAtZ,AuthbuyerID,OtherCleanTime,environment";
const REGION_LAND: &str = "FROM land WHERE RegionUUID = ? COLLATE NOCASE";
const REGION_ACCESS: &str = "FROM landaccesslist AS a JOIN land AS l ON a.LandUUID = l.UUID COLLATE NOCASE WHERE l.RegionUUID = ? COLLATE NOCASE";

fn check_limit(id: &'static str, max: i64, observed: i64) -> Result<(), ParcelError> {
    if observed > max {
        ferroan_diag::refuse(id, Kind::Hard, max as u64, observed as u64, "land");
        return Err(ParcelError::Limit(id));
    }
    Ok(())
}

/// Measure only the selected cells, before sqlx materialises their contents.
/// Both preflights and reads see the same SQLite snapshot.
async fn row_budget(
    conn: &mut SqliteConnection,
    columns: &str,
    from: &str,
    region: &str,
    id: &'static str,
    max: i64,
) -> Result<i64, ParcelError> {
    let lengths = columns
        .split(',')
        .map(|column| format!("coalesce(length(CAST({column} AS BLOB)),0)"))
        .collect::<Vec<_>>()
        .join("+");
    let query = format!(
        "SELECT count(*), coalesce(sum(bytes),0) FROM (SELECT {lengths} AS bytes {from} LIMIT {})",
        max + 1
    );
    let (count, bytes): (i64, i64) = sqlx::query_as(&query).bind(region).fetch_one(conn).await?;
    check_limit(id, max, count)?;
    Ok(bytes)
}

async fn load_rows(
    pool: &SqlitePool,
    region: Uuid,
    bitmap_bytes: usize,
    mut visit: impl FnMut(StoredParcel),
) -> Result<(), ParcelError> {
    let region = region.to_string();
    let mut tx = pool.begin().await?;
    let land_bytes = row_budget(
        &mut tx,
        LAND_COLUMNS,
        REGION_LAND,
        &region,
        REGION_PARCELS,
        MAX_PARCELS,
    )
    .await?;
    let access_bytes = row_budget(
        &mut tx,
        "a.LandUUID,a.AccessUUID,a.Flags",
        REGION_ACCESS,
        &region,
        REGION_PARCEL_ACCESS,
        MAX_ACCESS,
    )
    .await?;
    check_limit(REGION_PARCEL_BYTES, MAX_BYTES, land_bytes + access_bytes)?;

    let mut access = HashMap::<Uuid, Vec<LandAccess>>::new();
    {
        let query = format!(
            "SELECT a.LandUUID,a.AccessUUID,a.Flags {REGION_ACCESS} GROUP BY a.LandUUID,a.AccessUUID,a.Flags ORDER BY min(a.rowid)"
        );
        let mut stream = sqlx::query(&query).bind(&region).fetch(&mut *tx);
        while let Some(row) = stream.try_next().await? {
            access
                .entry(uuid(&row, "LandUUID")?)
                .or_default()
                .push(LandAccess {
                    agent: uuid(&row, "AccessUUID")?,
                    flags: integer(&row, "Flags")?,
                    expires: 0,
                });
        }
    }
    {
        // SQLite substr on an empty blob returns NULL. Preserve the empty
        // bitmap and keep a real NULL subject to the required-column check.
        let query = format!(
            "SELECT {LAND_COLUMNS}, CASE WHEN length(Bitmap)=0 THEN Bitmap ELSE substr(Bitmap,1,?) END AS Bitmap {REGION_LAND} ORDER BY rowid"
        );
        let mut stream = sqlx::query(&query)
            .bind(bitmap_bytes as i64)
            .bind(&region)
            .fetch(&mut *tx);
        while let Some(row) = stream.try_next().await? {
            let mut data = build_land_data(&row)?;
            data.access = access.remove(&data.id).unwrap_or_default();
            visit(StoredParcel {
                data,
                bitmap: required(&row, "Bitmap")?,
            });
        }
    }
    tx.commit().await?;
    Ok(())
}

fn required<'r, T: sqlx::Decode<'r, sqlx::Sqlite> + sqlx::Type<sqlx::Sqlite>>(
    row: &'r SqliteRow,
    key: &'static str,
) -> Result<T, ParcelError> {
    row.try_get::<Option<T>, _>(key)?
        .ok_or(ParcelError::Column(key))
}

fn uuid(row: &SqliteRow, key: &'static str) -> Result<Uuid, ParcelError> {
    Uuid::parse_str(required::<&str>(row, key)?.trim()).map_err(|_| ParcelError::Column(key))
}

fn integer<T: TryFrom<i64>>(row: &SqliteRow, key: &'static str) -> Result<T, ParcelError> {
    T::try_from(required::<i64>(row, key)?).map_err(|_| ParcelError::Column(key))
}

fn boolean(row: &SqliteRow, key: &'static str) -> Result<bool, ParcelError> {
    match required::<i64>(row, key) {
        Ok(i) => Ok(i != 0),
        Err(ParcelError::Query(sqlx::Error::ColumnDecode { .. })) => {
            let word: &str = required(row, key)?;
            if word.eq_ignore_ascii_case("true") {
                Ok(true)
            } else if word.eq_ignore_ascii_case("false") {
                Ok(false)
            } else {
                Err(ParcelError::Column(key))
            }
        }
        Err(e) => Err(e),
    }
}

fn media_size(text: &str) -> Result<[i32; 2], ParcelError> {
    let mut parts = text.split(',');
    let (Some(w), Some(h)) = (parts.next(), parts.next()) else {
        return Ok([0, 0]);
    };
    let parse = |s: &str| {
        s.trim()
            .parse()
            .map_err(|_| ParcelError::Column("MediaSize"))
    };
    Ok([parse(w)?, parse(h)?])
}

/// Borrow the same day-cycle containers from either stored encoding.
trait EnvironmentNode: Sized {
    fn field(&self, key: &str) -> &Self;
    fn values(&self) -> Option<impl Iterator<Item = &Self>>;
    fn elements(&self) -> &[Self];
    fn string_value(&self) -> Option<&str>;
    fn is_type(&self, name: &str) -> bool {
        self.string_value() == Some(name)
    }
}

impl EnvironmentNode for Llsd {
    fn is_type(&self, name: &str) -> bool {
        self.as_str() == name
    }
    fn field(&self, key: &str) -> &Self {
        self.get(key)
    }
    fn values(&self) -> Option<impl Iterator<Item = &Self>> {
        self.as_map().map(|m| m.values())
    }
    fn elements(&self) -> &[Self] {
        self.as_array()
    }
    fn string_value(&self) -> Option<&str> {
        if let Llsd::String(s) = self {
            Some(s)
        } else {
            None
        }
    }
}

impl EnvironmentNode for Value {
    fn field(&self, key: &str) -> &Self {
        &self[key]
    }
    fn values(&self) -> Option<impl Iterator<Item = &Self>> {
        self.as_object().map(|m| m.values())
    }
    fn elements(&self) -> &[Self] {
        self.as_array().map(Vec::as_slice).unwrap_or_default()
    }
    fn string_value(&self) -> Option<&str> {
        // Empty JSON strings deserialize as an undefined OSD.
        self.as_str().filter(|s| !s.is_empty())
    }
}

fn valid_vectors(node: &impl EnvironmentNode, fields: &[(&str, vector_text::Components)]) -> bool {
    fields.iter().all(|(key, kind)| {
        node.field(key)
            .string_value()
            .is_none_or(|s| vector_text::accepts(s, *kind))
    })
}

/// DayCycle.FromOSD reads every frame and the water track plus four sky tracks.
/// It skips missing or differently typed containers and requires map entries
/// inside the containers it reads. String values for vector and quaternion
/// fields must pass OpenMetaverse's Vector2, Vector3 or Quaternion parser.
/// An empty JSON string is undefined and skips parsing.
fn valid_day_cycle(env: &impl EnvironmentNode) -> bool {
    use vector_text::Components::{Pair, Rotation, Triple};
    let cycle = env.field("day_cycle");
    if let Some(frames) = cycle.field("frames").values() {
        for frame in frames {
            if frame.values().is_none() {
                return false;
            }
            let kind = frame.field("type");
            if kind.is_type("water")
                && !valid_vectors(
                    frame,
                    &[
                        ("normal_scale", Triple),
                        ("water_fog_color", Triple),
                        ("wave1_direction", Pair),
                        ("wave2_direction", Pair),
                    ],
                )
            {
                return false;
            }
            if kind.is_type("sky") {
                if !valid_vectors(
                    frame,
                    &[
                        ("glow", Triple),
                        ("cloud_color", Triple),
                        ("cloud_pos_density1", Triple),
                        ("cloud_pos_density2", Triple),
                        ("cloud_scroll_rate", Pair),
                        ("moon_rotation", Rotation),
                        ("sun_rotation", Rotation),
                    ],
                ) || !valid_vectors(
                    frame.field("legacy_haze"),
                    &[
                        ("ambient", Triple),
                        ("blue_density", Triple),
                        ("blue_horizon", Triple),
                    ],
                ) {
                    return false;
                }
                // SkyData reads the first two absorption layers and one layer
                // each for Mie and Rayleigh scattering, when supplied.
                for (key, count) in [
                    ("absorption_config", 2),
                    ("mie_config", 1),
                    ("rayleigh_config", 1),
                ] {
                    if frame
                        .field(key)
                        .elements()
                        .iter()
                        .take(count)
                        .any(|v| v.values().is_none())
                    {
                        return false;
                    }
                }
            }
        }
    }
    cycle
        .field("tracks")
        .elements()
        .iter()
        .take(5)
        .flat_map(|track| track.elements())
        .all(|entry| entry.values().is_some())
}

fn environment_version(text: &str) -> Option<i32> {
    if text.is_empty() {
        return None;
    }
    let prefix = text.as_bytes();
    let starts = |s: &[u8]| {
        prefix
            .get(..s.len())
            .is_some_and(|v| v.eq_ignore_ascii_case(s))
    };
    let osd = if starts(b"<? llsd/notation") {
        ferroan_llsd::from_notation(prefix).ok()?
    } else if starts(b"<? llsd/binary") {
        ferroan_llsd::from_binary(prefix).ok()?.0
    } else if starts(b"<llsd") || starts(b"<?xml") || starts(b"<? llsd/xml") {
        ferroan_llsd::from_xml(prefix).ok()?
    } else {
        let json: serde_json::Value = serde_json::from_str(text).ok()?;
        if !valid_day_cycle(&json) {
            return None;
        }
        let map = match json {
            Value::Object(map) => map,
            Value::Array(_) | Value::Number(_) => return Some(0),
            _ => return None,
        };
        return Some(match map.get("env_version") {
            None => 1,
            Some(Value::Number(n)) => n
                .as_i64()
                .map(|i| i as i32)
                .unwrap_or_else(|| n.as_f64().unwrap_or_default().round_ties_even() as i32),
            Some(Value::Bool(b)) => i32::from(*b),
            Some(Value::String(s)) => version_from_string(s),
            _ => 0,
        });
    };
    if !valid_day_cycle(&osd) {
        return None;
    }
    Some(if !osd.is_map() {
        0
    } else if osd.has("env_version") {
        match osd.get("env_version") {
            ferroan_llsd::Llsd::Real(r) => r.round_ties_even() as i32,
            ferroan_llsd::Llsd::String(s) => version_from_string(s),
            value => value.as_i32(),
        }
    } else {
        1
    })
}

fn version_from_string(text: &str) -> i32 {
    text.trim()
        .parse::<f64>()
        .map(|n| n.floor() as i32)
        .unwrap_or(0)
}

fn build_land_data(row: &SqliteRow) -> Result<Parcel, ParcelError> {
    let vector = |keys: [&str; 3]| -> Result<Option<[f32; 3]>, sqlx::Error> {
        let mut values = [0.0; 3];
        for (out, key) in values.iter_mut().zip(keys) {
            let Some(v) = row.try_get::<Option<f64>, _>(key)? else {
                return Ok(None);
            };
            *out = v as f32;
        }
        Ok(Some(values))
    };
    let (location, look_at) = vector(["UserLocationX", "UserLocationY", "UserLocationZ"])?
        .zip(vector(["UserLookAtX", "UserLookAtY", "UserLookAtZ"])?)
        .unwrap_or_default();
    let env: Option<String> = row.try_get("environment")?;
    let version = env.as_deref().and_then(environment_version);
    Ok(Parcel {
        id: uuid(row, "UUID")?,
        local_id: integer(row, "LocalLandID")?,
        name: required(row, "Name")?,
        description: required(row, "Desc")?,
        owner: uuid(row, "OwnerUUID")?,
        group_owned: boolean(row, "IsGroupOwned")?,
        area: integer(row, "Area")?,
        auction: integer(row, "AuctionID")?,
        category: i32::from(integer::<i32>(row, "Category")? as i8),
        claim_date: integer(row, "ClaimDate")?,
        claim_price: integer(row, "ClaimPrice")?,
        group: uuid(row, "GroupUUID")?,
        sale_price: integer(row, "SalePrice")?,
        status: i32::from(integer::<i32>(row, "LandStatus")? as i8),
        flags: integer(row, "LandFlags")?,
        landing_type: integer(row, "LandingType")?,
        media_auto_scale: integer(row, "MediaAutoScale")?,
        media_id: uuid(row, "MediaTextureUUID")?,
        media_url: required(row, "MediaURL")?,
        music_url: Arc::from(required::<String>(row, "MusicURL")?.as_str()),
        pass_hours: required::<f64>(row, "PassHours")? as f32,
        pass_price: integer(row, "PassPrice")?,
        snapshot: uuid(row, "SnapshotUUID")?,
        dwell: integer::<i32>(row, "Dwell")? as f32,
        media_type: required(row, "MediaType")?,
        media_description: required(row, "MediaDescription")?,
        media_size: media_size(required(row, "MediaSize")?)?,
        media_loop: boolean(row, "MediaLoop")?,
        obscure_media: boolean(row, "ObscureMedia")?,
        obscure_music: boolean(row, "ObscureMusic")?,
        see_avs: boolean(row, "SeeAVs")?,
        any_av_sounds: boolean(row, "AnyAVSounds")?,
        group_av_sounds: boolean(row, "GroupAVSounds")?,
        location,
        look_at,
        aabb_min: [0.0; 3],
        aabb_max: [0.0; 3],
        auth_buyer: Uuid::parse_str(required::<&str>(row, "AuthbuyerID")?.trim())
            .unwrap_or_default(),
        other_clean_time: integer(row, "OtherCleanTime")?,
        environment: env.filter(|_| version.is_some()),
        environment_version: version.unwrap_or(-1),
        simwide_area: 0,
        access: Vec::new(),
    })
}

async fn load_remote_rows(
    pool: &Pool,
    kind: ObjectStoreKind,
    region: Uuid,
    bitmap_bytes: usize,
    mut visit: impl FnMut(StoredParcel),
) -> Result<(), ParcelError> {
    let clip = i64::try_from(bitmap_bytes).unwrap_or(i64::MAX);
    let limit = MAX_PARCELS + 1;
    let (land_count, land_bytes, access_count, access_bytes) = match kind {
        ObjectStoreKind::Mysql => {
            let mysql = pool.mysql().ok_or(ParcelError::Column("MySQL provider"))?;
            let region = region.as_hyphenated().to_string();
            let (count, bytes): (i64, i64) = sqlx::query_as(MYSQL_LAND_BUDGET)
                .bind(clip)
                .bind(&region)
                .bind(limit)
                .fetch_one(mysql)
                .await?;
            let (access_count, access_bytes): (i64, i64) = sqlx::query_as(MYSQL_ACCESS_BUDGET)
                .bind(&region)
                .bind(MAX_ACCESS + 1)
                .fetch_one(mysql)
                .await?;
            (count, bytes, access_count, access_bytes)
        }
        ObjectStoreKind::Postgres => {
            let postgres = pool
                .postgres()
                .ok_or(ParcelError::Column("PostgreSQL provider"))?;
            let (count, bytes): (i64, i64) = sqlx::query_as(POSTGRES_LAND_BUDGET)
                .bind(clip)
                .bind(region)
                .bind(limit)
                .fetch_one(postgres)
                .await?;
            let (access_count, access_bytes): (i64, i64) = sqlx::query_as(POSTGRES_ACCESS_BUDGET)
                .bind(region)
                .bind(MAX_ACCESS + 1)
                .fetch_one(postgres)
                .await?;
            (count, bytes, access_count, access_bytes)
        }
        ObjectStoreKind::Sqlite => {
            return Err(ParcelError::Column("SQLite provider"));
        }
    };
    check_limit(REGION_PARCELS, MAX_PARCELS, land_count)?;
    check_limit(REGION_PARCEL_ACCESS, MAX_ACCESS, access_count)?;
    check_limit(REGION_PARCEL_BYTES, MAX_BYTES, land_bytes + access_bytes)?;

    let mut access: HashMap<Uuid, Vec<LandAccess>> = HashMap::new();
    match kind {
        ObjectStoreKind::Mysql => {
            let mysql = pool.mysql().ok_or(ParcelError::Column("MySQL provider"))?;
            let region = region.as_hyphenated().to_string();
            let rows = sqlx::query(MYSQL_ACCESS_SQL)
                .bind(&region)
                .bind(MAX_ACCESS)
                .fetch_all(mysql)
                .await?;
            for row in &rows {
                push_access(&mut access, row)?;
            }
            let parcels = sqlx::query(MYSQL_LAND_SQL)
                .bind(clip)
                .bind(&region)
                .bind(MAX_PARCELS)
                .fetch_all(mysql)
                .await?;
            for row in &parcels {
                visit(remote_parcel(row, &mut access)?);
            }
        }
        ObjectStoreKind::Postgres => {
            let postgres = pool
                .postgres()
                .ok_or(ParcelError::Column("PostgreSQL provider"))?;
            let rows = sqlx::query(POSTGRES_ACCESS_SQL)
                .bind(region)
                .bind(MAX_ACCESS)
                .fetch_all(postgres)
                .await?;
            for row in &rows {
                push_access(&mut access, row)?;
            }
            let parcels = sqlx::query(POSTGRES_LAND_SQL)
                .bind(clip)
                .bind(region)
                .bind(MAX_PARCELS)
                .fetch_all(postgres)
                .await?;
            for row in &parcels {
                visit(remote_parcel(row, &mut access)?);
            }
        }
        ObjectStoreKind::Sqlite => return Err(ParcelError::Column("SQLite provider")),
    }
    Ok(())
}

const MYSQL_LAND_BUDGET: &str = "SELECT COUNT(*), CAST(COALESCE(SUM(bytes),0) AS SIGNED) FROM (SELECT COALESCE(LENGTH(Name),0)+COALESCE(LENGTH(Description),0)+COALESCE(LENGTH(UUID),0)+COALESCE(LENGTH(RegionUUID),0)+COALESCE(LENGTH(OwnerUUID),0)+COALESCE(LENGTH(GroupUUID),0)+COALESCE(LENGTH(MediaTextureUUID),0)+COALESCE(LENGTH(MediaURL),0)+COALESCE(LENGTH(MusicURL),0)+COALESCE(LENGTH(SnapshotUUID),0)+COALESCE(LENGTH(AuthbuyerID),0)+COALESCE(LENGTH(MediaType),0)+COALESCE(LENGTH(MediaDescription),0)+COALESCE(LENGTH(MediaSize),0)+COALESCE(LENGTH(environment),0)+LEAST(COALESCE(LENGTH(Bitmap),0), ?) AS bytes FROM land WHERE RegionUUID = ? LIMIT ?) AS sized";

const MYSQL_ACCESS_BUDGET: &str = "SELECT COUNT(*), CAST(COALESCE(SUM(bytes),0) AS SIGNED) FROM (SELECT COALESCE(LENGTH(a.LandUUID),0)+COALESCE(LENGTH(a.AccessUUID),0)+16 AS bytes FROM landaccesslist AS a JOIN land AS l ON a.LandUUID = l.UUID WHERE l.RegionUUID = ? LIMIT ?) AS sized";

const MYSQL_LAND_SQL: &str = "SELECT UUID, LocalLandID, Name, Description, OwnerUUID, IsGroupOwned, Area, AuctionID, Category, ClaimDate, ClaimPrice, GroupUUID, SalePrice, LandStatus, LandFlags, LandingType, MediaAutoScale, MediaTextureUUID, MediaURL, MusicURL, PassHours, PassPrice, SnapshotUUID, UserLocationX, UserLocationY, UserLocationZ, UserLookAtX, UserLookAtY, UserLookAtZ, AuthbuyerID, OtherCleanTime, Dwell, MediaType, MediaDescription, MediaSize, MediaLoop, ObscureMedia, ObscureMusic, SeeAVs, AnyAVSounds, GroupAVSounds, environment, SUBSTRING(Bitmap, 1, ?) AS Bitmap FROM land WHERE RegionUUID = ? LIMIT ?";

const MYSQL_ACCESS_SQL: &str = "SELECT a.LandUUID, a.AccessUUID, a.Flags, a.Expires FROM landaccesslist AS a JOIN land AS l ON a.LandUUID = l.UUID WHERE l.RegionUUID = ? LIMIT ?";

const POSTGRES_LAND_BUDGET: &str = "SELECT COUNT(*)::bigint, COALESCE(SUM(bytes),0)::bigint FROM (SELECT COALESCE(octet_length(\"Name\"),0)+COALESCE(octet_length(\"Description\"),0)+COALESCE(octet_length(\"MediaURL\"),0)+COALESCE(octet_length(\"MusicURL\"),0)+COALESCE(octet_length(\"MediaType\"),0)+COALESCE(octet_length(\"MediaDescription\"),0)+COALESCE(octet_length(\"MediaSize\"),0)+COALESCE(octet_length(environment),0)+LEAST(COALESCE(octet_length(\"Bitmap\"),0), $1)+128 AS bytes FROM land WHERE \"RegionUUID\" = $2 LIMIT $3) AS sized";

const POSTGRES_ACCESS_BUDGET: &str = "SELECT COUNT(*)::bigint, COALESCE(SUM(32),0)::bigint FROM (SELECT 1 FROM landaccesslist AS a JOIN land AS l ON a.\"LandUUID\" = l.\"UUID\" WHERE l.\"RegionUUID\" = $1 LIMIT $2) AS sized";

const POSTGRES_LAND_SQL: &str = "SELECT \"UUID\", \"LocalLandID\", \"Name\", \"Description\", \"OwnerUUID\", \"IsGroupOwned\", \"Area\", \"AuctionID\", \"Category\", \"ClaimDate\", \"ClaimPrice\", \"GroupUUID\", \"SalePrice\", \"LandStatus\", \"LandFlags\", \"LandingType\", \"MediaAutoScale\", \"MediaTextureUUID\", \"MediaURL\", \"MusicURL\", \"PassHours\", \"PassPrice\", \"SnapshotUUID\", \"UserLocationX\", \"UserLocationY\", \"UserLocationZ\", \"UserLookAtX\", \"UserLookAtY\", \"UserLookAtZ\", \"AuthbuyerID\", \"OtherCleanTime\", \"Dwell\", \"MediaType\", \"MediaDescription\", \"MediaSize\", \"MediaLoop\", \"ObscureMedia\", \"ObscureMusic\", \"SeeAVs\", \"AnyAVSounds\", \"GroupAVSounds\", environment, substring(\"Bitmap\" from 1 for CAST($1 AS integer)) AS \"Bitmap\" FROM land WHERE \"RegionUUID\" = $2 LIMIT $3";

const POSTGRES_ACCESS_SQL: &str = "SELECT a.\"LandUUID\", a.\"AccessUUID\", a.\"Flags\", a.\"Expires\" FROM landaccesslist AS a JOIN land AS l ON a.\"LandUUID\" = l.\"UUID\" WHERE l.\"RegionUUID\" = $1 LIMIT $2";

fn push_access(
    access: &mut HashMap<Uuid, Vec<LandAccess>>,
    row: &impl CellRow,
) -> Result<(), ParcelError> {
    let land = remote_uuid(row, "LandUUID")?;
    access.entry(land).or_default().push(LandAccess {
        agent: remote_uuid(row, "AccessUUID")?,
        flags: u32::try_from(remote_i64(row, "Flags")?)
            .map_err(|_| ParcelError::Column("Flags"))?,
        expires: i32::try_from(remote_i64(row, "Expires")?).unwrap_or(0),
    });
    Ok(())
}

fn remote_parcel(
    row: &impl CellRow,
    access: &mut HashMap<Uuid, Vec<LandAccess>>,
) -> Result<StoredParcel, ParcelError> {
    let id = remote_uuid(row, "UUID")?;
    let env = match row.read_cell("environment").map_err(stored_cell)? {
        Cell::Null | Cell::Missing => None,
        Cell::Text(text) => Some(text),
        _ => return Err(ParcelError::Column("environment")),
    };
    let version = env.as_deref().and_then(environment_version);
    let (location, look_at) = remote_vectors(row)?;
    Ok(StoredParcel {
        data: Parcel {
            id,
            local_id: remote_i32(row, "LocalLandID")?,
            name: remote_text(row, "Name")?,
            description: remote_text(row, "Description")?,
            owner: remote_uuid(row, "OwnerUUID")?,
            group_owned: remote_flag(row, "IsGroupOwned")?,
            area: remote_i32(row, "Area")?,
            auction: u32::try_from(remote_i64(row, "AuctionID")?)
                .map_err(|_| ParcelError::Column("AuctionID"))?,
            category: i32::from(remote_i32(row, "Category")? as i8),
            claim_date: remote_i32(row, "ClaimDate")?,
            claim_price: remote_i32(row, "ClaimPrice")?,
            group: remote_uuid(row, "GroupUUID")?,
            sale_price: remote_i32(row, "SalePrice")?,
            status: i32::from(remote_i32(row, "LandStatus")? as i8),
            flags: u32::try_from(remote_i64(row, "LandFlags")?)
                .map_err(|_| ParcelError::Column("LandFlags"))?,
            landing_type: u8::try_from(remote_i64(row, "LandingType")?)
                .map_err(|_| ParcelError::Column("LandingType"))?,
            media_auto_scale: u8::try_from(remote_i64(row, "MediaAutoScale")?)
                .map_err(|_| ParcelError::Column("MediaAutoScale"))?,
            media_id: remote_uuid(row, "MediaTextureUUID")?,
            media_url: remote_text(row, "MediaURL")?,
            music_url: Arc::from(remote_text(row, "MusicURL")?.as_str()),
            pass_hours: remote_f32(row, "PassHours")?,
            pass_price: remote_i32(row, "PassPrice")?,
            snapshot: remote_uuid(row, "SnapshotUUID")?,
            dwell: remote_f32(row, "Dwell")?,
            media_type: remote_text(row, "MediaType")?,
            media_description: remote_text(row, "MediaDescription")?,
            media_size: media_size(&remote_text(row, "MediaSize")?)?,
            media_loop: remote_flag(row, "MediaLoop")?,
            obscure_media: remote_flag(row, "ObscureMedia")?,
            obscure_music: remote_flag(row, "ObscureMusic")?,
            see_avs: remote_flag_or_false(row, "SeeAVs")?,
            any_av_sounds: remote_flag_or_false(row, "AnyAVSounds")?,
            group_av_sounds: remote_flag_or_false(row, "GroupAVSounds")?,
            location,
            look_at,
            aabb_min: [0.0; 3],
            aabb_max: [0.0; 3],
            auth_buyer: remote_uuid_or_nil(row, "AuthbuyerID")?,
            other_clean_time: remote_i32(row, "OtherCleanTime")?,
            environment: env.filter(|_| version.is_some()),
            environment_version: version.unwrap_or(-1),
            simwide_area: 0,
            access: access.remove(&id).unwrap_or_default(),
        },
        bitmap: remote_bytes(row, "Bitmap")?,
    })
}

fn remote_vectors(row: &impl CellRow) -> Result<([f32; 3], [f32; 3]), ParcelError> {
    let keys = [
        "UserLocationX",
        "UserLocationY",
        "UserLocationZ",
        "UserLookAtX",
        "UserLookAtY",
        "UserLookAtZ",
    ];
    let mut values = [None; 6];
    for (out, key) in values.iter_mut().zip(keys) {
        *out = match row.read_cell(key).map_err(stored_cell)? {
            Cell::Null => None,
            Cell::Int(value) => Some(value as f32),
            Cell::Float(value) => Some(value as f32),
            Cell::Missing => return Err(ParcelError::Column("UserLocation")),
            _ => return Err(ParcelError::Column("UserLocation")),
        };
    }
    if values.iter().any(Option::is_none) {
        return Ok(([0.0; 3], [0.0; 3]));
    }
    let numbers = values.map(|value| value.unwrap_or(0.0));
    Ok((
        [numbers[0], numbers[1], numbers[2]],
        [numbers[3], numbers[4], numbers[5]],
    ))
}

fn remote_text(row: &impl CellRow, name: &'static str) -> Result<String, ParcelError> {
    match row.read_cell(name).map_err(stored_cell)? {
        Cell::Text(text) => Ok(text),
        _ => Err(ParcelError::Column(name)),
    }
}

fn remote_uuid(row: &impl CellRow, name: &'static str) -> Result<Uuid, ParcelError> {
    match row.read_cell(name).map_err(stored_cell)? {
        Cell::Text(text) => Uuid::parse_str(text.trim()).map_err(|_| ParcelError::Column(name)),
        _ => Err(ParcelError::Column(name)),
    }
}

fn remote_uuid_or_nil(row: &impl CellRow, name: &'static str) -> Result<Uuid, ParcelError> {
    match row.read_cell(name).map_err(stored_cell)? {
        Cell::Null => Ok(Uuid::nil()),
        Cell::Text(text) => Ok(text.trim().parse().unwrap_or_else(|_| Uuid::nil())),
        _ => Err(ParcelError::Column(name)),
    }
}

fn remote_i64(row: &impl CellRow, name: &'static str) -> Result<i64, ParcelError> {
    match row.read_cell(name).map_err(stored_cell)? {
        Cell::Int(value) => Ok(value),
        Cell::Float(value) if value.fract() == 0.0 => Ok(value as i64),
        Cell::Bool(value) => Ok(i64::from(value)),
        _ => Err(ParcelError::Column(name)),
    }
}

fn remote_i32(row: &impl CellRow, name: &'static str) -> Result<i32, ParcelError> {
    i32::try_from(remote_i64(row, name)?).map_err(|_| ParcelError::Column(name))
}

fn remote_f32(row: &impl CellRow, name: &'static str) -> Result<f32, ParcelError> {
    let value = match row.read_cell(name).map_err(stored_cell)? {
        Cell::Int(value) => value as f64,
        Cell::Float(value) => value,
        Cell::Bool(value) => f64::from(u8::from(value)),
        _ => return Err(ParcelError::Column(name)),
    };
    let narrow = value as f32;
    if narrow.is_finite() {
        Ok(narrow)
    } else {
        Err(ParcelError::Column(name))
    }
}

fn remote_flag(row: &impl CellRow, name: &'static str) -> Result<bool, ParcelError> {
    match row.read_cell(name).map_err(stored_cell)? {
        Cell::Int(value) => Ok(value != 0),
        Cell::Float(value) => Ok(value != 0.0),
        Cell::Bool(value) => Ok(value),
        Cell::Text(text) if text.eq_ignore_ascii_case("true") || text == "1" => Ok(true),
        Cell::Text(text) if text.eq_ignore_ascii_case("false") || text == "0" => Ok(false),
        _ => Err(ParcelError::Column(name)),
    }
}

fn remote_flag_or_false(row: &impl CellRow, name: &'static str) -> Result<bool, ParcelError> {
    match row.read_cell(name).map_err(stored_cell)? {
        Cell::Null => Ok(false),
        _ => remote_flag(row, name),
    }
}

fn stored_cell(error: String) -> ParcelError {
    ParcelError::Store(ferroan_db::DbError::Input(error))
}

fn remote_bytes(row: &impl CellRow, name: &'static str) -> Result<Vec<u8>, ParcelError> {
    match row.read_cell(name).map_err(stored_cell)? {
        Cell::Bytes(bytes) => Ok(bytes),
        Cell::Text(text) => Ok(text.into_bytes()),
        _ => Err(ParcelError::Column(name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_store::CopiedStore;

    const SEED: &str = include_str!("../../../fixtures/regionstore/parcels.sql");
    const DUMP: &str = include_str!("../../../fixtures/regionstore/parcels.json");

    /// A replacement resolves the parcel by its local id and not by its
    /// position, the way [`ParcelMap::by_local_id`] reads the map and the way
    /// the pin's dictionary is keyed. The load path builds the vector in
    /// local-id order — `insert` and `fill_unclaimed` each assign
    /// `parcels.len() + 1` and push — so no reachable state has it otherwise,
    /// and reversing it is the state a positional lookup would miss: the
    /// caller found the parcel through the scan and gated the edit on it, so
    /// a `None` here drops both the edit and the send fan-out without a word.
    #[test]
    fn a_replacement_resolves_by_local_id_and_not_by_position() {
        let mut map = ParcelMap::test_east_west(Uuid::from_u128(3), 0);
        map.parcels.reverse();
        assert_ne!(map.parcels[0].local_id, 1, "the fixture's order is broken");
        let stored = map.by_local_id(1).cloned().expect("the scan finds it");
        let mut updated = stored.clone();
        updated.name = "Renamed out of order".to_string();
        let next = map
            .replaced(1, updated)
            .expect("the replacement finds what the scan found");
        assert_eq!(
            next.by_local_id(1).expect("stored").name,
            "Renamed out of order"
        );
        assert_eq!(next.parcels.len(), 2, "the other parcel is untouched");
        assert_eq!(
            next.by_local_id(2).expect("untouched").name,
            map.by_local_id(2).expect("untouched").name
        );
    }

    /// A replacement shares the cell grid with the map it came from instead of
    /// copying it: an edit stores fields and never moves a parcel's cells, and
    /// at the 4096 m edge [`crate::height::check_edge`] allows the grid is
    /// 4 MiB, which the pin's one dictionary entry does not cost.
    #[test]
    fn a_replacement_shares_the_cell_grid() {
        let map = ParcelMap::test_east_west(Uuid::from_u128(4), 0);
        let stored = map.by_local_id(1).cloned().expect("the fixture holds it");
        let mut updated = stored.clone();
        updated.name = "Renamed".to_string();
        let next = map.replaced(1, updated).expect("the replacement stores");
        assert!(Arc::ptr_eq(&map.cells, &next.cells), "the grid is shared");
        assert_eq!(next.cells.len(), map.cells.len());
        assert_eq!(next.cells[0], 1, "the west half still reads as parcel 1");
        assert_eq!(
            next.parcels[0].name, "Renamed",
            "and the edit wrote the copied vector"
        );
        assert_ne!(next.parcels[0].name, stored.name);
    }

    #[tokio::test]
    async fn regionstore_parcels_match_pin8_load_and_access_entries() {
        let oracle_db = std::env::var_os("FERROAN_PARCEL_ORACLE_DB");
        let copy = oracle_db
            .is_none()
            .then(|| CopiedStore::new("regionstore/objects.db"));
        let connection = match &copy {
            Some(copy) => copy.connection(),
            None => format!(
                "Data Source={};Version=3",
                std::path::PathBuf::from(oracle_db.unwrap()).display()
            ),
        };
        let pool = Pool::open(Backend::Sqlite, &connection, &["RegionStore"])
            .await
            .unwrap();
        let sqlite = pool.sqlite().unwrap();
        if copy.is_some() {
            sqlx::raw_sql(SEED).execute(sqlite).await.unwrap();
        }
        let dump: serde_json::Value = serde_json::from_str(DUMP).unwrap();
        // Exercise the same row decoder as a normal load, including clearing
        // the stored text and setting version -1 after a failed parse.
        let update_env =
            format!("UPDATE land SET environment=? WHERE Name='West' RETURNING {LAND_COLUMNS}");
        let mut tx = sqlite.begin().await.unwrap();
        for probe in dump["environments"].as_array().unwrap() {
            let text = probe["text"].as_str().unwrap();
            let version: Option<i32> = serde_json::from_value(probe["version"].clone()).unwrap();
            let row = sqlx::query(&update_env)
                .bind(text)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
            let parcel = build_land_data(&row).unwrap();
            assert_eq!(
                parcel.environment.as_deref(),
                version.map(|_| text),
                "{text}"
            );
            assert_eq!(parcel.environment_version, version.unwrap_or(-1), "{text}");
        }
        tx.rollback().await.unwrap();
        let region = dump["region"].as_str().unwrap().parse().unwrap();
        let mut rows = Vec::new();
        load_rows(sqlite, region, 4, |row| rows.push(row))
            .await
            .unwrap();
        let expected = dump["parcels"].as_array().unwrap();
        assert_eq!(rows.len(), expected.len());
        for (i, (row, json)) in rows.into_iter().zip(expected).enumerate() {
            let reference: Parcel = serde_json::from_value(json.clone()).unwrap();
            let mut parcel = row.data;
            let env = parcel.environment.take();
            assert_eq!(
                env.as_deref(),
                (i == 0).then_some("<? llsd/notation ?>{\"env_version\":i7}")
            );
            assert_eq!(parcel, reference);
            let hex: String = row
                .bitmap
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect();
            assert_eq!(hex, json["bitmap"].as_str().unwrap());
        }

        let map = open_parcels(Some(&connection), region, [32, 16], Uuid::nil())
            .await
            .unwrap();
        assert_eq!(map.parcels().len(), 3);
        assert_eq!(map.at_cell(1, 0).unwrap().name, "West");
        assert_eq!(map.at_cell(7, 0).unwrap().name, "West");
        assert_eq!(map.at_cell(0, 1).unwrap().name, "West");
        assert_eq!(map.at_cell(2, 0).unwrap().name, "East");
        assert_eq!(map.at_cell(1, 1).unwrap().name, "Your Parcel");
        assert_eq!(map.at_cell(2, 0).unwrap().local_id, 2);
        assert_eq!(map.at_cell(0, 1).unwrap().area, 48);
        assert!(map.at_cell(8, 0).is_none());
        assert!(map.at_cell(0, 4).is_none());

        let owner = Uuid::from_u128(0xab);
        let empty = open_parcels(Some(&connection), Uuid::nil(), [32, 16], owner)
            .await
            .unwrap();
        assert_eq!(empty.parcels().len(), 1);
        let mut default = empty.parcels.into_iter().next().unwrap();
        assert_eq!(
            (
                default.local_id,
                default.owner,
                default.area,
                default.simwide_area
            ),
            (1, owner, 512, 512)
        );
        assert!(!default.id.is_nil());
        assert!(default.claim_date > 0);
        // Compare every other constructor field with an actual Pin8 LandData.
        default.id = Uuid::nil();
        default.local_id = 0;
        default.owner = Uuid::nil();
        default.area = 0;
        default.simwide_area = 0;
        default.claim_date = 0;
        assert_eq!(
            default,
            serde_json::from_value(dump["defaults"].clone()).unwrap()
        );
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM land")
            .fetch_one(sqlite)
            .await
            .unwrap();
        assert_eq!(count, 3);
        pool.close().await;
    }

    fn assemble(
        size: [u32; 2],
        estate: Uuid,
        now: i32,
        rows: Vec<StoredParcel>,
    ) -> Result<ParcelMap, ParcelError> {
        let mut map = ParcelMap::empty(size)?;
        for row in rows {
            map.insert(row);
        }
        map.fill_unclaimed(estate, now);
        Ok(map)
    }

    fn stored(name: &str, bitmap: Vec<u8>) -> StoredParcel {
        let data = Parcel {
            name: name.into(),
            ..Parcel::estate_land(Uuid::nil(), 1)
        };
        StoredParcel { data, bitmap }
    }

    #[tokio::test]
    async fn a_malformed_owner_stops_the_load() {
        let copy = CopiedStore::new("regionstore/objects.db");
        let pool = Pool::open(Backend::Sqlite, &copy.connection(), &["RegionStore"])
            .await
            .unwrap();
        let sqlite = pool.sqlite().unwrap();
        sqlx::raw_sql(SEED).execute(sqlite).await.unwrap();
        sqlx::query("UPDATE land SET OwnerUUID = 'broken' WHERE Name = 'West'")
            .execute(sqlite)
            .await
            .unwrap();
        let region = "11111111-1111-1111-1111-111111111111".parse().unwrap();
        assert!(matches!(
            load_rows(sqlite, region, 4, |_| {}).await,
            Err(ParcelError::Column("OwnerUUID"))
        ));
        pool.close().await;
    }

    #[tokio::test]
    async fn parcel_budgets_count_only_matching_rows_and_measure_bytes_past_nul() {
        let copy = CopiedStore::new("regionstore/objects.db");
        let pool = Pool::open(Backend::Sqlite, &copy.connection(), &["RegionStore"])
            .await
            .unwrap();
        let sqlite = pool.sqlite().unwrap();
        sqlx::raw_sql(SEED).execute(sqlite).await.unwrap();
        let mut tx = sqlite.begin().await.unwrap();
        let region = "11111111-1111-1111-1111-111111111111";
        for (columns, from, limit, id) in [
            ("UUID", REGION_LAND, 1, REGION_PARCELS),
            ("a.AccessUUID", REGION_ACCESS, 2, REGION_PARCEL_ACCESS),
        ] {
            assert!(
                matches!(row_budget(&mut tx, columns, from, region, id, limit).await,
                Err(ParcelError::Limit(actual)) if actual == id)
            );
        }
        sqlx::query("UPDATE land SET Name = CAST(x'61006263' AS TEXT) WHERE Name = 'West'")
            .execute(&mut *tx)
            .await
            .unwrap();
        // Four bytes for West (including the embedded NUL), four for East.
        let bytes = row_budget(&mut tx, "Name", REGION_LAND, region, REGION_PARCELS, 2)
            .await
            .unwrap();
        assert_eq!(bytes, 8);
        assert!(matches!(
            check_limit(REGION_PARCEL_BYTES, 7, bytes),
            Err(ParcelError::Limit(REGION_PARCEL_BYTES))
        ));
        tx.rollback().await.unwrap();
        pool.close().await;
    }

    #[tokio::test]
    async fn large_region_loads_513_parcels_with_region_sized_bitmaps() {
        let copy = CopiedStore::new("regionstore/objects.db");
        let connection = copy.connection();
        let pool = Pool::open(Backend::Sqlite, &connection, &["RegionStore"])
            .await
            .unwrap();
        let sqlite = pool.sqlite().unwrap();
        sqlx::raw_sql(SEED).execute(sqlite).await.unwrap();
        let region = Uuid::from_u128(513);
        let bitmap_bytes = 1024 * 1024 / 8;
        // Each parcel owns the first cell of a different byte. Its remaining
        // zero bits are stored too, just as in C#'s full region-sized bitmap.
        let fields = LAND_COLUMNS.strip_prefix("UUID,").unwrap();
        let insert = format!(
            "WITH RECURSIVE parcels(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM parcels WHERE n<512)
             INSERT INTO land ({LAND_COLUMNS},RegionUUID,Bitmap)
             SELECT printf('00000000-0000-4000-8000-%012x',n),{fields},?,
                    CAST(zeroblob(n) || x'01' || zeroblob(?-n-1) AS BLOB)
             FROM parcels CROSS JOIN land WHERE land.Name='West'"
        );
        sqlx::query(&insert)
            .bind(region.to_string())
            .bind(bitmap_bytes)
            .execute(sqlite)
            .await
            .unwrap();
        pool.close().await;
        let map = open_parcels(Some(&connection), region, [4096, 4096], Uuid::nil())
            .await
            .unwrap();
        assert_eq!(map.parcels().len(), 514);
        for n in 0..513 {
            let parcel = map.at_cell(n * 8 % 1024, n * 8 / 1024).unwrap();
            assert_eq!(
                parcel.id,
                Uuid::from_u128(0x00000000_0000_4000_8000_000000000000 + n as u128)
            );
            assert_eq!(parcel.area, 16);
        }
        let rest = map.at_cell(1023, 1023).unwrap();
        assert_eq!(
            (rest.name.as_str(), rest.area),
            ("Your Parcel", 4096 * 4096 - 513 * 16)
        );
    }

    #[tokio::test]
    async fn sqlite_returns_only_the_bitmap_prefix_and_preserves_empty_blobs() {
        let copy = CopiedStore::new("regionstore/objects.db");
        let pool = Pool::open(Backend::Sqlite, &copy.connection(), &["RegionStore"])
            .await
            .unwrap();
        let sqlite = pool.sqlite().unwrap();
        sqlx::raw_sql(SEED).execute(sqlite).await.unwrap();
        sqlx::query(
            "UPDATE land SET Bitmap = CASE Name WHEN 'West' THEN x'820102030405' ELSE x'' END",
        )
        .execute(sqlite)
        .await
        .unwrap();
        let region = "11111111-1111-1111-1111-111111111111".parse().unwrap();
        let mut bitmaps = Vec::new();
        load_rows(sqlite, region, 4, |row| bitmaps.push(row.bitmap))
            .await
            .unwrap();
        assert_eq!(bitmaps, [vec![0x82, 1, 2, 3], vec![]]);
        pool.close().await;
    }

    #[test]
    fn clipped_512_byte_bitmap_keeps_its_legacy_stride() {
        let mut bitmap = vec![0; 512];
        bitmap[8] = 1;
        bitmap[511] = 0x80;
        let map = assemble(
            [512, 256],
            Uuid::nil(),
            42,
            vec![stored("legacy", bitmap.clone()), stored("other", vec![1])],
        )
        .unwrap();
        assert_eq!(map.at_cell(0, 1).unwrap().name, "legacy");
        assert_eq!(map.at_cell(63, 63).unwrap().name, "legacy");
        assert_eq!(map.at_cell(64, 0).unwrap().name, "Your Parcel");
        // A longer stored bitmap clipped to 512 bytes also uses the legacy width.
        bitmap.push(0xff);
        let cells: Vec<_> = bitmap_cells(&bitmap, 128, 4096).collect();
        assert_eq!(cells, [128]);
    }

    #[test]
    fn one_parcel_expands_and_multiple_parcels_leave_the_remainder_to_the_estate() {
        let owner = Uuid::from_u128(17);
        let one = assemble([16, 16], owner, 42, vec![stored("one", vec![1])]).unwrap();
        assert_eq!(one.parcels().len(), 1);
        assert_eq!(one.at_cell(3, 3).unwrap().name, "one");
        assert_eq!(
            (one.parcels()[0].area, one.parcels()[0].simwide_area),
            (256, 256)
        );
        let multi = assemble(
            [16, 16],
            owner,
            42,
            vec![
                stored("one", vec![1]),
                stored("overlaps", vec![3]),
                stored("two", vec![2]),
            ],
        )
        .unwrap();
        assert_eq!(multi.parcels().len(), 3);
        assert_eq!(multi.at_cell(1, 0).unwrap().local_id, 2);
        let estate = multi.at_cell(3, 3).unwrap();
        assert_eq!(
            (estate.owner, estate.area, estate.claim_date),
            (owner, 14 * 16, 42)
        );
    }

    /// Width 0 and a non-empty clipped bitmap. `empty` refuses that region
    /// size. A 256 m map reads the same bytes with its own width.
    #[test]
    fn f093_bitmap_cells() {
        let bytes = include_bytes!("../tests/findings/f093.bin");
        assert_eq!(bytes.len(), 4096);
        let width = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        let count = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
        let bitmap = &bytes[12..];
        assert_eq!(width, 0);
        assert_ne!(count, 0);
        assert!(
            std::panic::catch_unwind(|| {
                bitmap_cells(bitmap, width, count).for_each(drop);
            })
            .is_err()
        );
        let _guard = limits_lock();
        assert!(ParcelMap::empty([0, 0]).is_err());
        let map = ParcelMap::empty([256, 256]).unwrap();
        assert_ne!(map.width, 0);
        let cells: Vec<_> = bitmap_cells(bitmap, map.width, map.cells.len()).collect();
        assert!(cells.iter().all(|cell| *cell < map.cells.len()));
    }

    /// A 512-byte bitmap with a width that does not fit in a region edge.
    /// The legacy stride is 64, so `n / stride * width` does not fit in `u64`
    /// for a non-zero byte. Checked arithmetic reports that in both profiles.
    /// A map from `empty` keeps the width at or below 1024, and that product
    /// fits.
    #[test]
    fn f105_bitmap_cells() {
        let bytes = include_bytes!("../tests/findings/f105.bin");
        assert_eq!(bytes.len(), 528);
        let width = u64::from_le_bytes(bytes[0..8].try_into().unwrap());
        let count = u64::from_le_bytes(bytes[8..16].try_into().unwrap());
        let bitmap = &bytes[16..];
        assert_eq!(bitmap.len(), 512);
        assert_ne!(count, 0);
        let _guard = limits_lock();
        assert!(ParcelMap::empty([0, 0]).is_err());
        let map = ParcelMap::empty([4096, 4096]).unwrap();
        assert!(map.width <= 1024);
        let cells: Vec<_> = bitmap_cells(bitmap, map.width, map.cells.len()).collect();
        assert!(cells.iter().all(|cell| *cell < map.cells.len()));
        let stride = 64u64;
        let overflows = bitmap.iter().enumerate().any(|(i, byte)| {
            if *byte == 0 {
                return false;
            }
            (0..8).any(|bit| {
                let n = (i * 8 + bit) as u64;
                let x = n % stride;
                (n / stride)
                    .checked_mul(width)
                    .and_then(|cell| cell.checked_add(x))
                    .is_none()
            })
        });
        assert!(overflows);
    }

    /// The three X bands the Q696 reset-land fixture mirror builds, as the
    /// pin's world seeds them: West at flags `0x101`, Middle at `0x202`, East
    /// (two columns wide there, one band here) at `0x404`, each with its own
    /// owner, group and name. The music URL is not a band field, so
    /// [`test_bands_with_music`] sets it through [`ParcelMap::replaced`] after
    /// the build, the way a region edit does.
    fn test_reset_bands() -> [ParcelBand; 3] {
        [
            ParcelBand {
                min_x: 0,
                max_x: 4,
                owner: Uuid::from_u128(0xa1),
                group: Uuid::from_u128(0xb1),
                flags: 0x101,
                name: "West Band".to_owned(),
            },
            ParcelBand {
                min_x: 4,
                max_x: 8,
                owner: Uuid::from_u128(0xa2),
                group: Uuid::from_u128(0xb2),
                flags: 0x202,
                name: "Middle Band".to_owned(),
            },
            ParcelBand {
                min_x: 8,
                max_x: 16,
                owner: Uuid::from_u128(0xa3),
                group: Uuid::from_u128(0xb3),
                flags: 0x404,
                name: "East Band".to_owned(),
            },
        ]
    }

    /// The bands with the fixture's music URLs written through `replaced`.
    fn test_bands_with_music() -> ParcelMap {
        let mut map = test_parcel_bands(&test_reset_bands());
        for (index, music) in ["http://west.test/stream", "http://middle.test/stream", ""]
            .into_iter()
            .enumerate()
        {
            let mut parcel = map.parcels()[index].clone();
            parcel.music_url = Arc::from(music);
            map = map
                .replaced(parcel.local_id, parcel)
                .expect("the band parcel");
        }
        map
    }

    /// [`ParcelMap::reset_land`] (P5.76b, Q696): the pin's loop writes the
    /// request's parsed fields onto every parcel of the region
    /// (`RemoteAdminPlugin.cs` 2296-2302, through `UpdateLandObject`), so all
    /// three parcels keep them, and a field the request did not parse keeps
    /// the seed's own value. The writes carry no other field: the owners,
    /// names and local ids stand, and the cell grid and the estate ban are
    /// shared with the map the reset started from, not rewritten.
    #[test]
    fn reset_land_writes_the_parsed_fields_onto_every_parcel() {
        let map = test_bands_with_music();
        assert_eq!(map.parcels().len(), 3);

        // All three fields parsed: every parcel keeps them.
        let group = Uuid::from_u128(0xc1);
        let next = map.reset_land(&ResetLand {
            group: Some(group),
            music: Some("http://reset.test/stream".to_owned()),
            flags: Some(305419896),
        });
        for parcel in next.parcels() {
            assert_eq!(parcel.group, group);
            assert_eq!(&*parcel.music_url, "http://reset.test/stream");
            assert_eq!(parcel.flags, 305419896);
        }
        // Everything the request does not carry stands, per parcel.
        let owners: Vec<u128> = next
            .parcels()
            .iter()
            .map(|parcel| parcel.owner.as_u128())
            .collect();
        assert_eq!(owners, vec![0xa1, 0xa2, 0xa3]);
        let names: Vec<&str> = next
            .parcels()
            .iter()
            .map(|parcel| parcel.name.as_str())
            .collect();
        assert_eq!(names, ["West Band", "Middle Band", "East Band"]);
        let local_ids: Vec<i32> = next.parcels().iter().map(|p| p.local_id).collect();
        assert_eq!(local_ids, vec![1, 2, 3]);
        // The grid is shared, not rewritten: a cell reads the parcel the band
        // covers before and after the reset.
        assert!(std::sync::Arc::ptr_eq(&next.cells, &map.cells));
        assert!(std::sync::Arc::ptr_eq(&next.ban, &map.ban));
        assert_eq!(next.at_cell(0, 0).unwrap().local_id, 1);
        assert_eq!(next.at_cell(1, 0).unwrap().local_id, 2);
        assert_eq!(next.at_cell(2, 0).unwrap().local_id, 3);
        // The map the reset started from is untouched: the writes go into a
        // new parcel vector.
        assert_eq!(map.parcels()[0].group, Uuid::from_u128(0xb1));
        assert_eq!(&*map.parcels()[0].music_url, "http://west.test/stream");
        assert_eq!(map.parcels()[2].flags, 0x404);

        // One field alone: the music write lands, and the group and flags the
        // request did not parse keep each parcel's own seed. An empty write is
        // a write like any other at this level — it overwrites the URL with
        // the empty text — though the reset body never hands one out from an
        // empty member: the deserializer boxes those as null and the guard
        // skips them (docs/found/Q696.md).
        let only_music = map.reset_land(&ResetLand {
            group: None,
            music: Some(String::new()),
            flags: None,
        });
        let seeded_groups: Vec<u128> = only_music
            .parcels()
            .iter()
            .map(|parcel| parcel.group.as_u128())
            .collect();
        assert_eq!(seeded_groups, vec![0xb1, 0xb2, 0xb3]);
        let seeded_flags: Vec<u32> = only_music.parcels().iter().map(|p| p.flags).collect();
        assert_eq!(seeded_flags, vec![0x101, 0x202, 0x404]);
        for parcel in only_music.parcels() {
            assert_eq!(&*parcel.music_url, "");
        }

        // An empty reset reads the same everywhere: the pin swaps each
        // `LandData` for an identical copy here (which no caller can read),
        // and Ferroan's frame skips the rebuild; either way the map agrees.
        let none = map.reset_land(&ResetLand {
            group: None,
            music: None,
            flags: None,
        });
        assert!(
            none.parcels()
                .iter()
                .zip(map.parcels())
                .all(|(left, right)| left == right)
        );
        assert!(
            ResetLand {
                group: None,
                music: None,
                flags: None,
            }
            .is_empty()
        );
        assert!(
            !ResetLand {
                group: Some(Uuid::nil()),
                music: None,
                flags: None,
            }
            .is_empty()
        );
        assert!(
            !ResetLand {
                group: None,
                music: Some(String::new()),
                flags: None,
            }
            .is_empty()
        );
    }
}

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
//   Source/OpenSim.Services.GridService/GridService.cs (RegisterRegion 235–400,
//     RegionString 401, DeregisterRegion 414, GetNeighbours 446,
//     GetRegionByUUID 483, GetRegionByHandle 492, GetRegionByPosition 505,
//     RegionInfo2RegionData 745, RegionData2RegionInfo 760, ParseFlags
//     1074)
//   Source/OpenSim.Framework/Constants.cs (MaximumRegionSize 49)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The grid service: registration, deregistration and the id lookups over the
//! regions store.
//!
//! `RegisterRegion` keeps the pin's order and its answer shapes: the zero-UUID
//! and 4096 refusals, the overlap box, the reservation and authentication
//! rules, the duplicate-name search, the move rules with their swallowed
//! delete, the `viewerLocalAddress` clearing, the configured flags, and the
//! store call whose exception the pin catches and answers as success anyway.
//! A refusal is `Ok(Refused(message))`; a store refusal or a row whose cells
//! the pin's `Convert.ToInt32` would throw on is `Err`, which the handler
//! answers as the bare failure document, as the pin's exception does.
//!
//! The pin loads an `IAuthenticationService` from `[GridService]
//! AuthenticationService`. This build has no in-process authentication plugin,
//! so a non-empty value refuses at open (`open.rs`) and a registration that
//! reaches the authenticate branch answers `No authentication possible`, as
//! the pin does when its configured service is absent.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use uuid::Uuid;

use crate::dotnet::convert_i32;
use crate::regions::{RegionData, RegionFlag, RegionStore, RegionStoreError};

use super::wire::{
    GridRegion, escape_for_like, handle_to_position, parse_flags, region_fields,
    region_to_world_loc, uints_to_long, world_to_region_loc,
};

/// `Constants.MaximumRegionSize` (`Constants.cs` 49), the position bound and
/// the search widening the store applies.
pub const MAXIMUM_REGION_SIZE: i32 = 4096;

/// The clock `last_seen` reads, as a trait so a replay can fix it.
pub trait GridClock: Send + Sync {
    /// `Util.UnixTimeSinceEpoch`: whole seconds since the Unix epoch.
    fn unix_time(&self) -> i32;
}

#[derive(Clone, Copy, Default)]
pub struct SystemClock;

impl GridClock for SystemClock {
    fn unix_time(&self) -> i32 {
        let Ok(elapsed) = SystemTime::now().duration_since(UNIX_EPOCH) else {
            return 0;
        };
        i32::try_from(elapsed.as_secs()).unwrap_or(i32::MAX)
    }
}

/// What `RegisterRegion` answers: the pin returns the empty string on success
/// and a message on refusal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegisterOutcome {
    Success,
    Refused(String),
}

/// The failure shapes that reach `ProcessRequest`'s catch as the bare
/// failure document: a store refusal and a row cell the pin's conversions
/// throw on.
#[derive(Debug, thiserror::Error)]
pub enum GridServiceError {
    #[error("regions store: {0}")]
    Store(#[from] RegionStoreError),
    #[error(transparent)]
    Region(#[from] crate::grid::wire::GridRegionError),
    #[error("the stored flags cell at {field} is not an integer")]
    Flags { field: &'static str },
    #[error("the stored row has no {field} cell")]
    MissingCell { field: &'static str },
}

/// The `[GridService]` settings `RegisterRegion` and `DeregisterRegion` read.
/// The pin reads them from the config on every call; the values never change
/// after load, so the service holds them.
#[derive(Clone, Debug)]
pub struct GridSettings {
    /// `DeleteOnUnregister`, true by default.
    pub delete_on_unregister: bool,
    /// `AllowDuplicateNames`, false by default.
    pub allow_duplicate_names: bool,
    /// `DefaultRegionFlags`, empty by default.
    pub default_region_flags: String,
    /// `Region_<name>` and `Region_<id>` flag lines, keyed by the suffix.
    pub region_flags: Vec<(String, String)>,
}

impl Default for GridSettings {
    /// The pin's `GetBoolean` defaults (`GridService.cs` 71–73): deletion on,
    /// duplicate names off.
    fn default() -> Self {
        Self {
            delete_on_unregister: true,
            allow_duplicate_names: false,
            default_region_flags: String::new(),
            region_flags: Vec::new(),
        }
    }
}

impl GridSettings {
    /// The flag spec for a registering row: `Region_<trimmed name with spaces
    /// replaced>` first, and `Region_<id>` only when that line is absent or
    /// empty (`GridService.cs` 368–377).
    fn flag_spec(&self, name: Option<&str>, region_id: Uuid) -> String {
        let Some(name) = name else {
            return String::new();
        };
        let trimmed = name.trim().replace(' ', "_");
        let by_name = self
            .region_flags
            .iter()
            .find(|(key, _)| key == &format!("Region_{trimmed}"))
            .map(|(_, value)| value.as_str())
            .unwrap_or("");
        if !by_name.is_empty() {
            return by_name.to_owned();
        }
        self.region_flags
            .iter()
            .find(|(key, _)| key == &format!("Region_{region_id}"))
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    }
}

pub struct GridService<D: RegionStore + ?Sized, C: GridClock> {
    store: Arc<D>,
    clock: Arc<C>,
    settings: GridSettings,
}

impl<D: RegionStore + ?Sized, C: GridClock> GridService<D, C> {
    pub fn new(store: Arc<D>, clock: Arc<C>, settings: GridSettings) -> Self {
        Self {
            store,
            clock,
            settings,
        }
    }

    pub fn store(&self) -> &Arc<D> {
        &self.store
    }

    /// `RegisterRegion` (`GridService.cs` 235–400).
    pub async fn register_region(
        &self,
        scope: Uuid,
        region: &GridRegion,
    ) -> Result<RegisterOutcome, GridServiceError> {
        if region.region_id.is_nil() {
            return Ok(RegisterOutcome::Refused(
                "Invalid RegionID - cannot be zero UUID".to_owned(),
            ));
        }

        if region.region_loc_y <= MAXIMUM_REGION_SIZE {
            return Ok(RegisterOutcome::Refused(format!(
                "Region location reserved for HG links coord Y must be higher than {}",
                MAXIMUM_REGION_SIZE / 256
            )));
        }

        const OVERLAP: &str = "Region overlaps another region";
        let rdatas = self
            .store
            .get_range(
                region.region_loc_x,
                region.region_loc_y,
                region
                    .region_loc_x
                    .wrapping_add(region.region_size_x)
                    .wrapping_sub(1),
                region
                    .region_loc_y
                    .wrapping_add(region.region_size_y)
                    .wrapping_sub(1),
                scope,
            )
            .await?;
        if rdatas.len() > 1 {
            tracing::warn!(
                "grid: register region {scope} overlaps with {} regions",
                rdatas.len()
            );
            return Ok(RegisterOutcome::Refused(OVERLAP.to_owned()));
        }
        let existing = rdatas.first().map(Arc::clone);
        if let Some(row) = &existing {
            if row.region_id() != region.region_id {
                tracing::warn!("grid: register region conflict in scope {scope}");
                return Ok(RegisterOutcome::Refused(OVERLAP.to_owned()));
            }

            // The reservation and authentication rules, 270–304. The flags
            // cell of a row this service stored is always present and an
            // integer; a hand-built row that is not reaches the pin's
            // KeyNotFoundException, FormatException or OverflowException here,
            // which the handler answers as the bare failure.
            let mut flags = row_flags(row, "flags")?;
            if flags & RegionFlag::Reservation.as_bits() != 0 {
                // Regions reserved for the null key cannot be taken. The cell
                // is read as the pin casts it: a null cell compares unequal to
                // the zero string and falls into the authentication branch.
                let principal = match row.data().get("PrincipalID") {
                    Some(cell) => cell.clone(),
                    None => {
                        return Err(GridServiceError::MissingCell {
                            field: "PrincipalID",
                        });
                    }
                };
                if principal.as_deref() == Some("00000000-0000-0000-0000-000000000000") {
                    return Ok(RegisterOutcome::Refused(
                        "Region location is reserved".to_owned(),
                    ));
                }
                // Treat it as an auth request. This build loads no
                // authentication service, so the branch always answers the
                // pin's no-service refusal.
                flags |= RegionFlag::Authenticate.as_bits();
            }
            if flags & RegionFlag::Authenticate.as_bits() != 0 {
                return Ok(RegisterOutcome::Refused(
                    "No authentication possible".to_owned(),
                ));
            }
        }

        // The duplicate-name search, 308–323. The name is escaped for LIKE and
        // the search is case-folded by both providers (D163).
        if !self.settings.allow_duplicate_names {
            let name = region.region_name.as_deref().unwrap_or("");
            let dupe = self
                .store
                .get_by_name(&escape_for_like(name), scope)
                .await?;
            if let Some(rows) = dupe {
                for row in rows {
                    if row.region_id() != region.region_id {
                        tracing::warn!(
                            "grid: region tried to register using a duplicate name: {} ({}) against {} ({})",
                            name,
                            region.region_id,
                            row.region_name(),
                            row.region_id()
                        );
                        return Ok(RegisterOutcome::Refused("Duplicate region name".to_owned()));
                    }
                }
            }
        }

        // An old record for the same id elsewhere, 325–348. The pin deletes it
        // inside a try/catch that swallows the failure and carries on.
        let moved = self.store.get_by_id(region.region_id, scope).await?;
        if let Some(row) = &moved {
            // The guard ends with the block: a `MutexGuard` is not `Send`, so
            // none may be live across the `delete` below.
            let elsewhere = {
                let fields = row.fields();
                fields.pos_x != region.region_loc_x || fields.pos_y != region.region_loc_y
            };
            if elsewhere {
                let flags = row_flags(row, "flags")?;
                if flags & RegionFlag::NoMove.as_bits() != 0 {
                    return Ok(RegisterOutcome::Refused(
                        "Can't move this region".to_owned(),
                    ));
                }
                if flags & RegionFlag::LockedOut.as_bits() != 0 {
                    return Ok(RegisterOutcome::Refused("Region locked out".to_owned()));
                }
                if let Err(error) = self.store.delete(region.region_id).await {
                    // GridService.cs 340–347 catches and logs at debug.
                    tracing::debug!("grid: database exception deleting the old entry: {error}");
                }
            }
        }

        // Everything is ok, let's register, 350–397.
        let mut data = region_fields(region)?;
        data.insert(
            "regionHandle".to_owned(),
            Some(uints_to_long(region.region_loc_x, region.region_loc_y).to_string()),
        );
        data.insert(
            "owner_uuid".to_owned(),
            Some(region.estate_owner.to_string()),
        );

        // A region that no longer registers a local address clears the one
        // stored for it, 354–359.
        let clear_local = moved.is_some()
            && !data.contains_key("viewerLocalAddress")
            && moved.as_ref().is_some_and(|row| {
                row.data()
                    .get("viewerLocalAddress")
                    .and_then(|cell| cell.as_deref())
                    .is_some_and(|text| !text.is_empty())
            });
        if clear_local {
            data.insert("viewerLocalAddress".to_owned(), Some(String::new()));
        }

        let mut region_flags = 0;
        if let Some(row) = &moved {
            region_flags = row_flags(row, "flags")?;
            region_flags &= !RegionFlag::Reservation.as_bits();
        }

        if let Some(name) = region.region_name.as_deref()
            && !name.is_empty()
        {
            let mut warn = |part: &str| {
                tracing::warn!("grid: Error in flag specification: {part}");
            };
            region_flags =
                parse_flags(region_flags, &self.settings.default_region_flags, &mut warn);
            let spec = self.settings.flag_spec(Some(name), region.region_id);
            region_flags = parse_flags(region_flags, &spec, &mut warn);
        }

        region_flags |= RegionFlag::RegionOnline.as_bits();
        data.insert("flags".to_owned(), Some(region_flags.to_string()));

        // The name cell: the pin assigns `RegionName` from the constructor's
        // value, which the HTTP form always makes a string; the empty default
        // covers a null only if one ever arrives here.
        let row = RegionData::new(
            region.region_id,
            scope,
            region.region_name.clone().unwrap_or_default(),
            region.region_loc_x,
            region.region_loc_y,
            region.region_size_x,
            region.region_size_y,
            data,
        );
        row.fields().data.insert(
            "last_seen".to_owned(),
            Some(self.clock.unix_time().to_string()),
        );

        // GridService.cs 382–390 catches the store's exception and answers
        // success anyway.
        if let Err(error) = self.store.store(Arc::new(row)).await {
            tracing::debug!("grid: database exception storing the region: {error}");
        }

        Ok(RegisterOutcome::Success)
    }

    /// `DeregisterRegion` (`GridService.cs` 414–444). The lookup is under the
    /// zero scope, as the pin's is.
    pub async fn deregister_region(&self, region_id: Uuid) -> Result<bool, GridServiceError> {
        let Some(row) = self.store.get_by_id(region_id, Uuid::nil()).await? else {
            return Ok(false);
        };

        let mut flags = row_flags(&row, "flags")?;

        if !self.settings.delete_on_unregister || flags & RegionFlag::Persistent.as_bits() != 0 {
            flags &= !RegionFlag::RegionOnline.as_bits();
            {
                let mut fields = row.fields();
                fields
                    .data
                    .insert("flags".to_owned(), Some(flags.to_string()));
                fields.data.insert(
                    "last_seen".to_owned(),
                    Some(self.clock.unix_time().to_string()),
                );
            }
            // GridService.cs 431–438 catches the store's exception.
            if let Err(error) = self.store.store(Arc::clone(&row)).await {
                tracing::debug!(
                    "grid: database exception storing the deregistered region: {error}"
                );
            }
            return Ok(true);
        }

        // The pin's delete is not wrapped here: a store refusal escapes to the
        // handler's catch, as the pin's exception does.
        Ok(self.store.delete(region_id).await?)
    }

    /// `GetNeighbours` (`GridService.cs` 446–481): the ring one unit wider
    /// than the region, minus the region itself and minus hyperlinks.
    pub async fn get_neighbours(
        &self,
        scope: Uuid,
        region_id: Uuid,
    ) -> Result<Vec<GridRegion>, GridServiceError> {
        let mut regions = Vec::new();
        let Some(region) = self.store.get_by_id(region_id, scope).await? else {
            tracing::warn!(
                "grid: GetNeighbours() called for scope {scope}, region {region_id} but no such region found"
            );
            return Ok(regions);
        };

        let (pos_x, pos_y, size_x, size_y) = {
            let fields = region.fields();
            (fields.pos_x, fields.pos_y, fields.size_x, fields.size_y)
        };
        let rdatas = self
            .store
            .get_range(
                pos_x.wrapping_sub(1),
                pos_y.wrapping_sub(1),
                pos_x.wrapping_add(size_x).wrapping_add(1),
                pos_y.wrapping_add(size_y).wrapping_add(1),
                scope,
            )
            .await?;

        for rdata in rdatas {
            if rdata.region_id() != region_id {
                let flags = row_flags(&rdata, "flags")?;
                // No hyperlinks as neighbours.
                if flags & RegionFlag::Hyperlink.as_bits() == 0 {
                    regions.push(GridRegion::from_row(&rdata)?);
                }
            }
        }

        Ok(regions)
    }

    /// `GetRegionByUUID` (`GridService.cs` 483–490).
    pub async fn get_region_by_uuid(
        &self,
        scope: Uuid,
        region_id: Uuid,
    ) -> Result<Option<GridRegion>, GridServiceError> {
        match self.store.get_by_id(region_id, scope).await? {
            Some(row) => Ok(Some(GridRegion::from_row(&row)?)),
            None => Ok(None),
        }
    }

    /// `GetRegionByHandle` (`GridService.cs` 492–497): the handle's two
    /// halves, truncated to `int`, read as a position.
    pub async fn get_region_by_handle(
        &self,
        scope: Uuid,
        handle: u64,
    ) -> Result<Option<GridRegion>, GridServiceError> {
        let (x, y) = handle_to_position(handle);
        self.get_region_by_position(scope, x, y).await
    }

    /// `GetRegionByPosition` (`GridService.cs` 505–525): the position snapped
    /// down to the region grid, with the `uint` cast wrapping a negative
    /// coordinate.
    pub async fn get_region_by_position(
        &self,
        scope: Uuid,
        x: i32,
        y: i32,
    ) -> Result<Option<GridRegion>, GridServiceError> {
        let snap_x = region_to_world_loc(world_to_region_loc(x)) as i32;
        let snap_y = region_to_world_loc(world_to_region_loc(y)) as i32;
        match self.store.get_at(snap_x, snap_y, scope).await? {
            Some(row) => Ok(Some(GridRegion::from_row(&row)?)),
            None => Ok(None),
        }
    }
}

/// `Convert.ToInt32(row.Data["flags"])` at the pin's read sites: a missing
/// cell is the pin's `KeyNotFoundException` and one that does not convert is
/// its `FormatException` or `OverflowException`, all of which reach the
/// handler's catch as the bare failure. D161's folding applies to the store's
/// five flag lists, not to these reads. The conversion runs through
/// `crate::dotnet::convert_i32`, the probed `Convert.ToInt32`, and not Rust's
/// `trim().parse()`: `str::trim` strips the Unicode whitespace the parser
/// refuses and keeps the trailing NUL it accepts, so a migrated row's cell
/// would read where the pin throws and throw where the pin answers.
fn row_flags(row: &RegionData, field: &'static str) -> Result<i32, GridServiceError> {
    match row.data().get(field) {
        None => Err(GridServiceError::MissingCell { field }),
        Some(None) => Ok(0),
        Some(Some(text)) => match convert_i32(text) {
            Ok(value) => Ok(value),
            Err(_) => Err(GridServiceError::Flags { field }),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::regions::NullRegionData;
    use std::collections::BTreeMap;

    fn data(pairs: &[(&str, Option<&str>)]) -> BTreeMap<String, Option<String>> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.map(str::to_owned)))
            .collect()
    }

    fn row(
        id: u8,
        x: i32,
        y: i32,
        size: i32,
        flags: &str,
        cells: &[(&str, Option<&str>)],
    ) -> RegionData {
        let mut data = data(cells);
        data.insert("flags".to_owned(), Some(flags.to_owned()));
        RegionData::new(
            Uuid::from_u128(u128::from(id)),
            Uuid::nil(),
            format!("Region {id}"),
            x,
            y,
            size,
            size,
            data,
        )
    }

    fn svc(settings: GridSettings) -> GridService<NullRegionData, SystemClock> {
        GridService::new(
            Arc::new(NullRegionData::local()),
            Arc::new(SystemClock),
            settings,
        )
    }

    fn registering(id: u8, x: i32, y: i32) -> GridRegion {
        GridRegion::from_cells(&data(&[
            ("uuid", Some(&Uuid::from_u128(u128::from(id)).to_string())),
            ("locX", Some(&x.to_string())),
            ("locY", Some(&y.to_string())),
            ("sizeX", Some("256")),
            ("sizeY", Some("256")),
            ("regionName", Some(&format!("Region {id}"))),
            ("serverIP", Some("10.0.0.1")),
            ("serverPort", Some("8002")),
            ("serverHttpPort", Some("9000")),
        ]))
        .unwrap()
    }

    #[tokio::test]
    async fn the_zero_uuid_and_the_position_bound_refuse_first() {
        let service = svc(GridSettings::default());
        let mut region = registering(1, 1024, 4352 + 256);
        region.region_id = Uuid::nil();
        assert_eq!(
            service.register_region(Uuid::nil(), &region).await.unwrap(),
            RegisterOutcome::Refused("Invalid RegionID - cannot be zero UUID".to_owned())
        );

        // The bound is `<=`: 4096 refuses and 4352 passes. The message carries
        // 4096/256.
        region.region_id = Uuid::from_u128(2);
        region.region_loc_y = 4096;
        assert_eq!(
            service.register_region(Uuid::nil(), &region).await.unwrap(),
            RegisterOutcome::Refused(
                "Region location reserved for HG links coord Y must be higher than 16".to_owned()
            )
        );
        region.region_loc_y = 4352;
        assert_eq!(
            service.register_region(Uuid::nil(), &region).await.unwrap(),
            RegisterOutcome::Success
        );
    }

    #[tokio::test]
    async fn the_overlap_box_refuses_a_different_id_and_allows_the_same() {
        let service = svc(GridSettings::default());
        // A region at 4352,4352 256x256.
        service
            .register_region(Uuid::nil(), &registering(1, 4352, 4352))
            .await
            .unwrap();
        // A different id whose box overlaps refuses.
        assert_eq!(
            service
                .register_region(Uuid::nil(), &registering(2, 4352 + 128, 4352))
                .await
                .unwrap(),
            RegisterOutcome::Refused("Region overlaps another region".to_owned())
        );
        // The same id re-registering at its own place succeeds.
        assert_eq!(
            service
                .register_region(Uuid::nil(), &registering(1, 4352, 4352))
                .await
                .unwrap(),
            RegisterOutcome::Success
        );
        // Adjacent, not overlapping: the box ends at locX+sizeX-1.
        assert_eq!(
            service
                .register_region(Uuid::nil(), &registering(3, 4352 + 256, 4352))
                .await
                .unwrap(),
            RegisterOutcome::Success
        );
    }

    #[tokio::test]
    async fn the_reservation_rules_answer_as_the_pin_does() {
        let service = svc(GridSettings::default());
        // A reserved row with the null key refuses even its own id's take:
        // a different id would have answered the overlap refusal first
        // (GridService.cs 264–270).
        service
            .store()
            .store(Arc::new(row(
                4,
                4352,
                4608,
                256,
                &(128 | 4).to_string(),
                &[("PrincipalID", Some("00000000-0000-0000-0000-000000000000"))],
            )))
            .await
            .unwrap();
        assert_eq!(
            service
                .register_region(Uuid::nil(), &registering(4, 4352, 4608))
                .await
                .unwrap(),
            RegisterOutcome::Refused("Region location is reserved".to_owned())
        );
        // A reserved row with a real key, and a plain authenticate row, both
        // reach the no-authentication-service branch.
        service
            .store()
            .store(Arc::new(row(
                6,
                4352,
                4864,
                256,
                &128.to_string(),
                &[("PrincipalID", Some("6ba7b810-9dad-11d1-80b4-00c04fd430c8"))],
            )))
            .await
            .unwrap();
        assert_eq!(
            service
                .register_region(Uuid::nil(), &registering(6, 4352, 4864))
                .await
                .unwrap(),
            RegisterOutcome::Refused("No authentication possible".to_owned())
        );
        service
            .store()
            .store(Arc::new(row(8, 4352, 5120, 256, &256.to_string(), &[])))
            .await
            .unwrap();
        assert_eq!(
            service
                .register_region(Uuid::nil(), &registering(8, 4352, 5120))
                .await
                .unwrap(),
            RegisterOutcome::Refused("No authentication possible".to_owned())
        );
        // A hand-built row whose flags cell is missing or not an integer
        // errors, as the pin's exception does.
        service
            .store()
            .store(Arc::new(RegionData::new(
                Uuid::from_u128(10),
                Uuid::nil(),
                "No Flags".into(),
                4352,
                5376,
                256,
                256,
                data(&[]),
            )))
            .await
            .unwrap();
        assert!(matches!(
            service
                .register_region(Uuid::nil(), &registering(10, 4352, 5376))
                .await,
            Err(GridServiceError::MissingCell { field: "flags" })
        ));
    }

    #[test]
    fn the_flags_cell_carries_the_probed_conversion_edges() {
        // Convert.ToInt32's probed edges (dotnet.rs): only the U+0009-U+000D
        // and U+0020 whitespace, a trailing NUL after the digits converts, and
        // no thousands separator - where Rust's trim().parse() strips the
        // Unicode whitespace the parser refuses and keeps the NUL it accepts,
        // answering the opposite in both directions.
        let cell = |text: &str| {
            RegionData::new(
                Uuid::from_u128(31),
                Uuid::nil(),
                "Flags Edge".into(),
                4352,
                5376,
                256,
                256,
                data(&[("flags", Some(text))]),
            )
        };
        for accepted in ["4", " 4 ", "+4", "0004", "4\0"] {
            assert!(
                matches!(row_flags(&cell(accepted), "flags"), Ok(4)),
                "{accepted:?}"
            );
        }
        for refused in ["\u{a0}4", "4\0 ", "3000000000", "1,024", "4x", ""] {
            assert!(
                matches!(
                    row_flags(&cell(refused), "flags"),
                    Err(GridServiceError::Flags { field: "flags" })
                ),
                "{refused:?}"
            );
        }
    }

    #[tokio::test]
    async fn the_duplicate_name_search_refuses_another_id() {
        let service = svc(GridSettings::default());
        service
            .register_region(Uuid::nil(), &registering(12, 4352, 5632))
            .await
            .unwrap();
        let mut same_name = registering(13, 4352, 5888);
        same_name.region_name = Some("Region 12".to_owned());
        assert_eq!(
            service
                .register_region(Uuid::nil(), &same_name)
                .await
                .unwrap(),
            RegisterOutcome::Refused("Duplicate region name".to_owned())
        );
        // The same id under the same name is its own row, not a duplicate.
        let mut own_name = registering(12, 4352, 6144);
        own_name.region_name = Some("Region 12".to_owned());
        assert_eq!(
            service
                .register_region(Uuid::nil(), &own_name)
                .await
                .unwrap(),
            RegisterOutcome::Success
        );
        // With the flag on, the duplicate answers success.
        let service = svc(GridSettings {
            allow_duplicate_names: true,
            ..GridSettings::default()
        });
        service
            .register_region(Uuid::nil(), &registering(14, 4352, 6400))
            .await
            .unwrap();
        let mut duplicate = registering(15, 4352, 6656);
        duplicate.region_name = Some("Region 14".to_owned());
        assert_eq!(
            service
                .register_region(Uuid::nil(), &duplicate)
                .await
                .unwrap(),
            RegisterOutcome::Success
        );
    }

    #[tokio::test]
    async fn the_move_rules_refuse_and_the_clean_move_replaces() {
        let service = svc(GridSettings::default());
        service
            .store()
            .store(Arc::new(row(16, 4352, 6912, 256, &64.to_string(), &[])))
            .await
            .unwrap();
        assert_eq!(
            service
                .register_region(Uuid::nil(), &registering(16, 4608, 6912))
                .await
                .unwrap(),
            RegisterOutcome::Refused("Can't move this region".to_owned())
        );
        service
            .store()
            .store(Arc::new(row(17, 4352, 7168, 256, &32.to_string(), &[])))
            .await
            .unwrap();
        assert_eq!(
            service
                .register_region(Uuid::nil(), &registering(17, 4608, 7168))
                .await
                .unwrap(),
            RegisterOutcome::Refused("Region locked out".to_owned())
        );
        // A clean move deletes the old row: the position lookup at the old
        // place answers nothing afterwards.
        service
            .register_region(Uuid::nil(), &registering(18, 4352, 7424))
            .await
            .unwrap();
        assert!(
            service
                .get_region_by_position(Uuid::nil(), 4352, 7424)
                .await
                .unwrap()
                .is_some()
        );
        service
            .register_region(Uuid::nil(), &registering(18, 4608, 7424))
            .await
            .unwrap();
        assert!(
            service
                .get_region_by_position(Uuid::nil(), 4352, 7424)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            service
                .get_region_by_position(Uuid::nil(), 4608, 7424)
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn the_stored_row_carries_the_online_flag_and_the_clock() {
        let service = svc(GridSettings::default());
        service
            .register_region(Uuid::nil(), &registering(19, 4352, 7680))
            .await
            .unwrap();
        let stored = service
            .store()
            .get_by_id(Uuid::from_u128(19), Uuid::nil())
            .await
            .unwrap()
            .unwrap();
        {
            let fields = stored.fields();
            assert_eq!(
                fields.data.get("flags").and_then(|c| c.as_deref()),
                Some("4")
            );
            assert!(fields.data.contains_key("last_seen"));
            assert_eq!(
                fields.data.get("regionHandle").and_then(|c| c.as_deref()),
                // The pin's own packing, spelled out rather than read
                // through the code under test: `Util.UIntsToLong`
                // (`Util.cs` 398-401) is `((ulong)X << 32) | (ulong)Y`.
                Some(
                    ((4352u32 as u64) << 32 | 7680u32 as u64)
                        .to_string()
                        .as_str()
                )
            );
        }
        // The configured flags apply: a default plus a by-name line.
        let service = svc(GridSettings {
            default_region_flags: "DefaultRegion".to_owned(),
            region_flags: vec![("Region_Region_20".to_owned(), "FallbackRegion".to_owned())],
            ..GridSettings::default()
        });
        let mut region = registering(20, 4352, 7936);
        region.region_name = Some("Region 20".to_owned());
        service.register_region(Uuid::nil(), &region).await.unwrap();
        let stored = service
            .store()
            .get_by_id(Uuid::from_u128(20), Uuid::nil())
            .await
            .unwrap()
            .unwrap();
        // 1 | 2 | 4 = 7, and the by-id line applies when the by-name one is
        // absent... it is present here, so the id line does not run.
        assert_eq!(
            stored.fields().data.get("flags").and_then(|c| c.as_deref()),
            Some("7")
        );
    }

    #[tokio::test]
    async fn the_by_id_line_composes_when_the_by_name_one_is_absent() {
        // The pin's else branch (`GridService.cs` 375–376): with no
        // `Region_<name>` line the composition reads `Region_<id>` instead.
        // "Region 30" trims and underscores to a by-name key that no line
        // carries, so the by-id line is the only spec that applies and the
        // value is the same 1 | 2 | 4 = 7 the by-name test composes.
        let service = svc(GridSettings {
            default_region_flags: "DefaultRegion".to_owned(),
            region_flags: vec![(
                format!("Region_{}", Uuid::from_u128(30)),
                "FallbackRegion".to_owned(),
            )],
            ..GridSettings::default()
        });
        let mut region = registering(30, 4352, 8448);
        region.region_name = Some("Region 30".to_owned());
        service.register_region(Uuid::nil(), &region).await.unwrap();
        let stored = service
            .store()
            .get_by_id(Uuid::from_u128(30), Uuid::nil())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored.fields().data.get("flags").and_then(|c| c.as_deref()),
            Some("7")
        );
    }

    #[tokio::test]
    async fn an_empty_by_name_line_falls_through_to_the_by_id_one() {
        // The pin's guard is `IsNullOrEmpty` (`GridService.cs` 373–376): a
        // by-name line that is present but empty reads as absent, so the
        // by-id line still applies and composes the same 7.
        let service = svc(GridSettings {
            default_region_flags: "DefaultRegion".to_owned(),
            region_flags: vec![
                ("Region_Region_32".to_owned(), String::new()),
                (
                    format!("Region_{}", Uuid::from_u128(32)),
                    "FallbackRegion".to_owned(),
                ),
            ],
            ..GridSettings::default()
        });
        let mut region = registering(32, 4352, 8704);
        region.region_name = Some("Region 32".to_owned());
        service.register_region(Uuid::nil(), &region).await.unwrap();
        let stored = service
            .store()
            .get_by_id(Uuid::from_u128(32), Uuid::nil())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored.fields().data.get("flags").and_then(|c| c.as_deref()),
            Some("7")
        );
    }

    #[tokio::test]
    async fn the_deregister_keeps_a_persistent_row_and_deletes_the_rest() {
        let service = svc(GridSettings::default());
        service
            .register_region(Uuid::nil(), &registering(21, 4352, 8192))
            .await
            .unwrap();
        assert!(
            service
                .deregister_region(Uuid::from_u128(21))
                .await
                .unwrap()
        );
        assert!(
            service
                .get_region_by_uuid(Uuid::nil(), Uuid::from_u128(21))
                .await
                .unwrap()
                .is_none()
        );
        // An unknown id answers false.
        assert!(
            !service
                .deregister_region(Uuid::from_u128(22))
                .await
                .unwrap()
        );

        // A persistent row stays, offline.
        service
            .store()
            .store(Arc::new(row(
                23,
                4352,
                8448,
                256,
                &(16 | 4).to_string(),
                &[],
            )))
            .await
            .unwrap();
        assert!(
            service
                .deregister_region(Uuid::from_u128(23))
                .await
                .unwrap()
        );
        let kept = service
            .get_region_by_uuid(Uuid::nil(), Uuid::from_u128(23))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kept.region_flags, Some(16));

        // With DeleteOnUnregister off, every row stays.
        let service = svc(GridSettings {
            delete_on_unregister: false,
            ..GridSettings::default()
        });
        service
            .register_region(Uuid::nil(), &registering(24, 4352, 8704))
            .await
            .unwrap();
        assert!(
            service
                .deregister_region(Uuid::from_u128(24))
                .await
                .unwrap()
        );
        let kept = service
            .get_region_by_uuid(Uuid::nil(), Uuid::from_u128(24))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(kept.region_flags, Some(0));
    }

    #[tokio::test]
    async fn the_neighbours_skip_the_region_and_the_hyperlinks() {
        let service = svc(GridSettings::default());
        // The centre at 4352,4352 with neighbours east, west and a hyperlink
        // to the south.
        service
            .register_region(Uuid::nil(), &registering(25, 4352, 4352))
            .await
            .unwrap();
        service
            .register_region(Uuid::nil(), &registering(26, 4352 + 256, 4352))
            .await
            .unwrap();
        service
            .register_region(Uuid::nil(), &registering(27, 4352 - 256, 4352))
            .await
            .unwrap();
        service
            .store()
            .store(Arc::new(row(
                28,
                4352,
                4352 + 256,
                256,
                &512.to_string(),
                &[],
            )))
            .await
            .unwrap();
        // Far away, outside the one-unit ring.
        service
            .register_region(Uuid::nil(), &registering(29, 4352 + 512, 4352))
            .await
            .unwrap();

        let neighbours = service
            .get_neighbours(Uuid::nil(), Uuid::from_u128(25))
            .await
            .unwrap();
        let ids: Vec<u128> = neighbours.iter().map(|r| r.region_id.as_u128()).collect();
        assert_eq!(ids, vec![26u128, 27u128]);

        // An unknown region answers the empty list.
        assert!(
            service
                .get_neighbours(Uuid::nil(), Uuid::from_u128(30))
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn the_position_lookup_snaps_and_the_handle_halves() {
        let service = svc(GridSettings::default());
        service
            .register_region(Uuid::nil(), &registering(31, 4352, 4352))
            .await
            .unwrap();
        // Any point inside the region snaps to its base.
        for (x, y) in [(4352, 4352), (4400, 4500), (4607, 4607)] {
            let found = service
                .get_region_by_position(Uuid::nil(), x, y)
                .await
                .unwrap();
            assert_eq!(
                found.map(|r| r.region_id),
                Some(Uuid::from_u128(31)),
                "at {x},{y}"
            );
        }
        assert!(
            service
                .get_region_by_position(Uuid::nil(), 4608, 4352)
                .await
                .unwrap()
                .is_none()
        );
        // The handle is the two positions packed.
        let handle = uints_to_long(4352, 4352);
        assert_eq!(
            service
                .get_region_by_handle(Uuid::nil(), handle)
                .await
                .unwrap()
                .map(|r| r.region_id),
            Some(Uuid::from_u128(31))
        );
        // A negative coordinate wraps through the uint cast: -1 is 0xffffffff,
        // its region cell 0x00ffffff, snapped back 0xffffff00 as an int is -256.
        let wrapped = service
            .get_region_by_position(Uuid::nil(), -1, -1)
            .await
            .unwrap();
        assert!(wrapped.is_none());
    }

    #[tokio::test]
    async fn the_viewer_local_address_clears_when_a_reregistration_omits_it() {
        let service = svc(GridSettings::default());
        let mut region = registering(32, 4352, 8960);
        region.viewer_local_address = Some("10.9.8.7".to_owned());
        service.register_region(Uuid::nil(), &region).await.unwrap();
        let stored = service
            .get_region_by_uuid(Uuid::nil(), Uuid::from_u128(32))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(stored.viewer_local_address.as_deref(), Some("10.9.8.7"));

        // The same registration without the cell clears the stored one.
        let mut again = registering(32, 4352, 8960);
        again.viewer_local_address = None;
        service.register_region(Uuid::nil(), &again).await.unwrap();
        let stored = service
            .store()
            .get_by_id(Uuid::from_u128(32), Uuid::nil())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            stored
                .fields()
                .data
                .get("viewerLocalAddress")
                .and_then(|c| c.as_deref()),
            Some("")
        );
        // And the reply omits the emptied key.
        let read = service
            .get_region_by_uuid(Uuid::nil(), Uuid::from_u128(32))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(read.viewer_local_address, None);
    }
}

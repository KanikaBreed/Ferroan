/*
 * Copyright (c) Contributors, http://opensimulator.org/
 * See CONTRIBUTORS.TXT for a full list of copyright holders.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *     * Redistributions of source code must retain the above copyright
 *       notice, this list of conditions and the following disclaimer.
 *     * Redistributions in binary form must reproduce the above copyright
 *       notice, this list of conditions and the following disclaimer in the
 *       documentation and/or other materials provided with the distribution.
 *     * Neither the name of the OpenSimulator Project nor the
 *       names of its contributors may be used to endorse or promote products
 *       derived from this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
 * EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
 * WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
 * DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
 * DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
 * (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
 * LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
 * ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
 * (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
 * SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
 */

// Ported to Rust for Ferroan from
//   Source/OpenSim.Data/IRegionData.cs
//   Source/OpenSim.Data.Null/NullRegionData.cs
//   Source/OpenSim.Data.MySQL/MySQLRegionData.cs
//   Source/OpenSim.Data/DBGuids.cs
//   Source/OpenSim.Framework/RegionFlags.cs
//   Source/OpenSim.Framework/Constants.cs (MaximumRegionSize)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `regions` grid store: the row, the operations `IRegionData` names, and
//! the Null, MySQL and PostgreSQL providers.
//!
//! The MySQL provider reads and writes the `GridStore` version 11 `regions`
//! table and the PostgreSQL provider the version 10 one. Neither runs the
//! migration; the pinned plugin's constructor does, as it does for Presence.
//! `SetDataItem` (`MySQLRegionData.cs` 351, `PGSQLRegionData.cs` 372) has no
//! production caller at the pin and is left out; see
//! [docs/found/Q29a.md](../../../docs/found/Q29a.md) and
//! [docs/found/Q29b.md](../../../docs/found/Q29b.md). There is no SQLite
//! regions store at the pin either.
//!
//! One shape differs between the providers, and the recording keeps it:
//! `Get(string regionName, UUID scopeID)` answers `null` when nothing matches
//! on Null (`NullRegionData.cs` 134) and an empty list on MySQL
//! (`MySQLRegionData.cs` 80) and PostgreSQL (`PGSQLRegionData.cs` 96–112), so
//! [`RegionStore::get_by_name`] returns an [`Option`] of a list. That is the
//! only difference of shape. The box search, [`RegionStore::get_range`], and
//! the flag lists answer an empty list on every provider where nothing
//! matched.
//!
//! `Store` mutates the caller's row on MySQL: it removes the nine reserved
//! keys from the field map and truncates an over-long name to 128 UTF-16 code
//! units on the object it was given (`MySQLRegionData.cs` 293–304). The
//! PostgreSQL provider removes the nine reserved keys and truncates nothing
//! (`PGSQLRegionData.cs` 295–303), and its `Store` swallows a failed statement
//! and still answers `true` (340–369). The Null provider keeps the very object
//! its caller passed and truncates nothing (`NullRegionData.cs` 226), so
//! [`RegionStore::store`] takes an [`Arc`] and [`RegionData::fields`] hands
//! out the row the way C#'s public fields do: a change a caller makes after a
//! store is visible to a later read.

mod mysql;
mod pgsql;

pub use mysql::MySqlRegionData;
pub use pgsql::PgsqlRegionData;

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use ferroan_diag::{
    Kind, REGIONS_FIELDS, REGIONS_NULL_REGIONS, REGIONS_RESULTS, REGIONS_ROW_BYTES,
};
use uuid::Uuid;

/// [`Constants.MaximumRegionSize`], which widens a position search.
pub const MAXIMUM_REGION_SIZE: i32 = 4096;

/// The `regionName` column is `varchar(128)`, and `Store` cuts a longer name.
pub const MAX_REGION_NAME_UNITS: usize = 128;

const MAX_RESULTS: usize = 1024;
const MAX_FIELDS: usize = 64;
const MAX_ROW_BYTES: usize = 16 * 1024;
const MAX_NULL_REGIONS: usize = 4096;

/// The keys `MySQLRegionData.Store` removes from the caller's field map
/// before it builds its statement (`MySQLRegionData.cs` 293–301). The
/// comparison is ordinal, as `Dictionary.Remove` is.
const RESERVED_FIELDS: [&str; 9] = [
    "uuid",
    "ScopeID",
    "regionName",
    "posX",
    "posY",
    "sizeX",
    "sizeY",
    "locX",
    "locY",
];

/// `RegionFlags` (`Source/OpenSim.Framework/RegionFlags.cs`). The five lists
/// the store serves read `DefaultRegion`, `FallbackRegion`, `RegionOnline`,
/// `Hyperlink` and `DefaultHGRegion`; the rest are recorded so the value of
/// each name cannot be guessed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum RegionFlag {
    DefaultRegion = 1,
    FallbackRegion = 2,
    RegionOnline = 4,
    NoDirectLogin = 8,
    Persistent = 16,
    LockedOut = 32,
    NoMove = 64,
    Reservation = 128,
    Authenticate = 256,
    Hyperlink = 512,
    DefaultHgRegion = 1024,
}

impl RegionFlag {
    pub fn as_bits(self) -> i32 {
        self as i32
    }
}

/// One `regions` row. C#'s `RegionData` is a class with public fields and the
/// Null provider keeps the caller's object, so a change made after a store is
/// visible to a later read. [`RegionData::fields`] hands out that view; the two
/// parts `MySQLRegionData.Store` rewrites on the object it was handed are
/// `region_name` and `data`.
#[derive(Debug)]
pub struct RegionData {
    fields: Mutex<Fields>,
}

/// The columns of one `regions` row that the store reads into a struct. The
/// rest of the table lives in [`Fields::data`].
#[derive(Debug)]
pub struct Fields {
    pub region_id: Uuid,
    pub scope_id: Uuid,
    pub region_name: String,
    pub pos_x: i32,
    pub pos_y: i32,
    pub size_x: i32,
    pub size_y: i32,
    pub data: BTreeMap<String, Option<String>>,
}

impl RegionData {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        region_id: Uuid,
        scope_id: Uuid,
        region_name: String,
        pos_x: i32,
        pos_y: i32,
        size_x: i32,
        size_y: i32,
        data: BTreeMap<String, Option<String>>,
    ) -> Self {
        Self {
            fields: Mutex::new(Fields {
                region_id,
                scope_id,
                region_name,
                pos_x,
                pos_y,
                size_x,
                size_y,
                data,
            }),
        }
    }

    /// The row's fields. The Null provider keeps the caller's object, so a
    /// change made through this guard is what the next read sees. Drop the guard
    /// before a `store`: the provider reads the row's id and validates it, which
    /// locks these same fields, and `std::sync::Mutex` does not re-enter, so a
    /// thread still holding the guard would deadlock itself.
    pub fn fields(&self) -> MutexGuard<'_, Fields> {
        lock(&self.fields)
    }

    pub fn region_id(&self) -> Uuid {
        lock(&self.fields).region_id
    }

    pub fn scope_id(&self) -> Uuid {
        lock(&self.fields).scope_id
    }

    pub fn region_name(&self) -> String {
        lock(&self.fields).region_name.clone()
    }

    pub fn pos_x(&self) -> i32 {
        lock(&self.fields).pos_x
    }

    pub fn pos_y(&self) -> i32 {
        lock(&self.fields).pos_y
    }

    pub fn size_x(&self) -> i32 {
        lock(&self.fields).size_x
    }

    pub fn size_y(&self) -> i32 {
        lock(&self.fields).size_y
    }

    pub fn data(&self) -> BTreeMap<String, Option<String>> {
        lock(&self.fields).data.clone()
    }

    /// `RegionData.coordX`, which is `(int)Util.WorldToRegionLoc((uint)posX)`.
    /// The cast to `uint` comes first, so a negative position wraps.
    pub fn coord_x(&self) -> i32 {
        (lock(&self.fields).pos_x as u32 >> 8) as i32
    }

    /// `RegionData.coordY`.
    pub fn coord_y(&self) -> i32 {
        (lock(&self.fields).pos_y as u32 >> 8) as i32
    }

    fn validate(&self) -> Result<(), RegionLimit> {
        let fields = lock(&self.fields);
        check(REGIONS_FIELDS, MAX_FIELDS, fields.data.len())?;
        let bytes = fields
            .region_name
            .len()
            .saturating_add(72)
            .saturating_add(fields.region_id.to_string().len())
            .saturating_add(fields.scope_id.to_string().len());
        let bytes = fields.data.iter().fold(bytes, |total, (key, value)| {
            total
                .saturating_add(key.len())
                .saturating_add(value.as_ref().map_or(0, String::len))
        });
        check(REGIONS_ROW_BYTES, MAX_ROW_BYTES, bytes)
    }

    /// `MySQLRegionData.Store` 293–301: drop the reserved keys from the
    /// caller's map. The comparison is ordinal and exact.
    fn remove_reserved_fields(&self) {
        let mut fields = lock(&self.fields);
        for key in RESERVED_FIELDS {
            fields.data.remove(key);
        }
    }

    /// `MySQLRegionData.Store` 303–304: `Substring(0, 128)` counts UTF-16 code
    /// units, so an astral name keeps whole characters only.
    fn truncate_region_name(&self) {
        let mut fields = lock(&self.fields);
        let mut units = 0;
        for (index, character) in fields.region_name.char_indices() {
            let width = character.len_utf16();
            if units + width > MAX_REGION_NAME_UNITS {
                fields.region_name.truncate(index);
                return;
            }
            units += width;
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("regions exceeds {id} ({observed} > {maximum})")]
pub struct RegionLimit {
    pub id: &'static str,
    pub maximum: usize,
    pub observed: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum RegionStoreError {
    #[error("region table name is not one SQL identifier of at most 64 ASCII characters")]
    Realm,
    #[error(transparent)]
    Limit(#[from] RegionLimit),
    #[error("a region field name is not one SQL identifier")]
    Field,
    #[error("the Null regions provider has no process instance for its flag lists")]
    NoNullInstance,
    #[error("region row is not readable")]
    Row,
    #[error("region database: {0}")]
    Database(#[from] sqlx::Error),
}

pub type RegionFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, RegionStoreError>> + Send + 'a>>;

/// The `IRegionData` operations the regions store serves. `SetDataItem`
/// (`IRegionData.cs` 79) has no production caller at the pin and is not here.
pub trait RegionStore: Send + Sync {
    /// `Store`. `Ok(true)` means the row is stored. The Null provider answers
    /// `true` once the row passes its bounds. MySQL answers `true` when a
    /// statement matched a row, and since MySqlConnector and sqlx both report
    /// found rows rather than changed ones, a re-store of an unchanged row
    /// answers `true` there as well (`MySQLRegionData.cs` 291–349), which is
    /// what the pinned plugin records.
    fn store(&self, data: Arc<RegionData>) -> RegionFuture<'_, bool>;

    /// `Get(UUID regionID, UUID ScopeID)` (`MySQLRegionData.cs` 147).
    fn get_by_id(&self, region_id: Uuid, scope: Uuid) -> RegionFuture<'_, Option<Arc<RegionData>>>;

    /// `Get(string regionName, UUID ScopeID)` (`MySQLRegionData.cs` 63). The
    /// pattern reaches the server as it is: `Util.EscapeForLike` output with
    /// optional surrounding `%`, escaped with a backslash by `ESCAPE x'5C'`.
    /// Null answers `None` where nothing matched; MySQL answers an empty list.
    fn get_by_name<'a>(
        &'a self,
        pattern: &'a str,
        scope: Uuid,
    ) -> RegionFuture<'a, Option<Vec<Arc<RegionData>>>>;

    /// `GetSpecific` (`MySQLRegionData.cs` 84), an equality comparison.
    fn get_specific<'a>(
        &'a self,
        name: &'a str,
        scope: Uuid,
    ) -> RegionFuture<'a, Option<Arc<RegionData>>>;

    /// `Get(int posX, int posY, UUID ScopeID)` (`MySQLRegionData.cs` 105). The
    /// search is widened down by [`MAXIMUM_REGION_SIZE`] and the first row
    /// that contains the point wins.
    fn get_at(
        &self,
        pos_x: i32,
        pos_y: i32,
        scope: Uuid,
    ) -> RegionFuture<'_, Option<Arc<RegionData>>>;

    /// `Get(int startX, int startY, int endX, int endY, UUID ScopeID)`
    /// (`MySQLRegionData.cs` 166). Both providers keep the rows that overlap
    /// the box and answer an empty list where nothing matched; the SQL providers
    /// widen the query down by [`MAXIMUM_REGION_SIZE`] and let the same filter
    /// drop the rest, which the Null provider need not do because it visits
    /// every row anyway.
    fn get_range(
        &self,
        start_x: i32,
        start_y: i32,
        end_x: i32,
        end_y: i32,
        scope: Uuid,
    ) -> RegionFuture<'_, Vec<Arc<RegionData>>>;

    /// `Delete(UUID regionID)` (`MySQLRegionData.cs` 365).
    fn delete(&self, region_id: Uuid) -> RegionFuture<'_, bool>;

    /// The private `Get(int regionFlags, UUID scopeID)`
    /// (`MySQLRegionData.cs` 403), which the five lists below all call.
    fn get_flagged(&self, flag: RegionFlag, scope: Uuid) -> RegionFuture<'_, Vec<Arc<RegionData>>>;

    fn get_default_regions(&self, scope: Uuid) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        self.get_flagged(RegionFlag::DefaultRegion, scope)
    }

    fn get_default_hypergrid_regions(&self, scope: Uuid) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        self.get_flagged(RegionFlag::DefaultHgRegion, scope)
    }

    fn get_fallback_regions(&self, scope: Uuid) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        self.get_flagged(RegionFlag::FallbackRegion, scope)
    }

    fn get_hyperlinks(&self, scope: Uuid) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        self.get_flagged(RegionFlag::Hyperlink, scope)
    }

    fn get_online_regions(&self, scope: Uuid) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        self.get_flagged(RegionFlag::RegionOnline, scope)
    }
}

fn check(id: &'static str, maximum: usize, observed: usize) -> Result<(), RegionLimit> {
    if observed <= maximum {
        return Ok(());
    }
    ferroan_diag::refuse(id, Kind::Hard, maximum as u64, observed as u64, "regions");
    Err(RegionLimit {
        id,
        maximum,
        observed,
    })
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// `RegionDataDistanceCompare` (`IRegionData.cs` 95–118). The distances are
/// `float`, as in C#, and .NET's `Single.CompareTo` orders NaN above every
/// other value, which `f32::partial_cmp` does not do.
pub fn distance_compare(
    origin_x: i32,
    origin_y: i32,
) -> impl Fn(&RegionData, &RegionData) -> Ordering {
    let origin_x = origin_x as f32;
    let origin_y = origin_y as f32;
    move |a: &RegionData, b: &RegionData| {
        let da = squared_distance(origin_x, origin_y, a);
        let db = squared_distance(origin_x, origin_y, b);
        compare_floats(da, db)
    }
}

fn squared_distance(origin_x: f32, origin_y: f32, region: &RegionData) -> f32 {
    let fields = region.fields();
    let mut dx = fields.pos_x as f32 - origin_x;
    if dx < 0.0 {
        dx += fields.size_x.wrapping_sub(1) as f32;
    }
    let mut dy = fields.pos_y as f32 - origin_y;
    if dy < 0.0 {
        dy += fields.size_y.wrapping_sub(1) as f32;
    }
    dx * dx + dy * dy
}

/// `float.CompareTo`: NaN is greater than every number, and equal to itself.
fn compare_floats(a: f32, b: f32) -> Ordering {
    if a.is_nan() {
        return if b.is_nan() {
            Ordering::Equal
        } else {
            Ordering::Greater
        };
    }
    if b.is_nan() {
        return Ordering::Less;
    }
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

/// Dictionary enumeration follows slot order: replacing a key keeps its slot,
/// and an insert after a removal reuses the last slot freed
/// (`NullRegionData.cs` 47 and 226).
#[derive(Default)]
struct Regions {
    index: HashMap<Uuid, usize>,
    slots: Vec<Option<Arc<RegionData>>>,
    free: Vec<usize>,
}

impl Regions {
    fn insert(&mut self, row: Arc<RegionData>) -> Result<(), RegionLimit> {
        let id = row.region_id();
        if let Some(&i) = self.index.get(&id) {
            self.slots[i] = Some(row);
            return Ok(());
        }
        check(REGIONS_NULL_REGIONS, MAX_NULL_REGIONS, self.index.len() + 1)?;
        let i = if let Some(i) = self.free.pop() {
            self.slots[i] = Some(row);
            i
        } else {
            self.slots.push(Some(row));
            self.slots.len() - 1
        };
        self.index.insert(id, i);
        Ok(())
    }

    fn remove(&mut self, id: Uuid) -> bool {
        let Some(&i) = self.index.get(&id) else {
            return false;
        };
        self.index.remove(&id);
        self.slots[i] = None;
        self.free.push(i);
        true
    }

    fn rows(&self) -> impl Iterator<Item = &Arc<RegionData>> {
        self.slots.iter().flatten()
    }
}

static PROCESS_REGIONS: OnceLock<Mutex<Option<Arc<Mutex<Regions>>>>> = OnceLock::new();

fn process_regions() -> Option<Arc<Mutex<Regions>>> {
    PROCESS_REGIONS.get().and_then(|slot| lock(slot).clone())
}

/// `NullRegionData.cs` 59–62: the first instance built without the `"!static"`
/// connection string becomes the process-wide `Instance`.
fn install_process_regions(regions: &Arc<Mutex<Regions>>) {
    let slot = PROCESS_REGIONS.get_or_init(|| Mutex::new(None));
    let mut guard = lock(slot);
    if guard.is_none() {
        *guard = Some(Arc::clone(regions));
    }
}

#[derive(Clone, Default)]
pub struct NullRegionData {
    regions: Arc<Mutex<Regions>>,
    /// `false` for the `"!static"` connection string, which keeps its own map.
    uses_static_instance: bool,
    /// Whether this instance became the process-wide `Instance`.
    is_process: bool,
}

impl NullRegionData {
    /// One instance per process, as `NullRegionData` is on its own.
    pub fn shared() -> Self {
        let regions = Arc::new(Mutex::new(Regions::default()));
        install_process_regions(&regions);
        Self {
            is_process: process_regions().is_some_and(|p| Arc::ptr_eq(&p, &regions)),
            regions,
            uses_static_instance: true,
        }
    }

    /// The `"!static"` connection string: its own map, and never the process
    /// `Instance` (`NullRegionData.cs` 54–60).
    pub fn local() -> Self {
        Self {
            regions: Arc::new(Mutex::new(Regions::default())),
            uses_static_instance: false,
            is_process: false,
        }
    }

    /// The map this instance reads and writes. Every public operation starts
    /// with `if (m_useStaticInstance && Instance != this)` in C#.
    fn target(&self) -> Arc<Mutex<Regions>> {
        if self.uses_static_instance && !self.is_process {
            return process_regions().unwrap_or_else(|| Arc::clone(&self.regions));
        }
        Arc::clone(&self.regions)
    }
}

/// A LIKE pattern the way `NullRegionData.Get(string, UUID)` reads it: the
/// text is lower-cased, one leading `%` and one trailing unescaped `%` are
/// wildcards, and a backslash escapes the character after it
/// (`NullRegionData.cs` 91–116, 137–160). The pin lower-cases with `ToLower()`
/// under the process culture; this uses Rust's Unicode lowercase, which agrees
/// with it on ASCII and not outside it (D163).
fn like_matcher(pattern: &str) -> impl Fn(&str) -> bool {
    let lower = pattern.to_lowercase();
    let (wildcard_prefix, rest) = match lower.strip_prefix('%') {
        Some(rest) => (true, rest),
        None => (false, lower.as_str()),
    };
    let (wildcard_suffix, rest) = match rest.strip_suffix('%') {
        // A trailing `%` preceded by an odd number of backslashes is literal.
        Some(rest) if !follows_odd_backslashes(rest) => (true, rest),
        _ => (false, rest),
    };
    let clean = unescape_like(rest);
    move |name: &str| {
        let name = name.to_lowercase();
        match (wildcard_prefix, wildcard_suffix) {
            (true, true) => name.contains(&clean),
            (false, true) => name.starts_with(&clean),
            (true, false) => name.ends_with(&clean),
            (false, false) => name == clean,
        }
    }
}

fn follows_odd_backslashes(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut backslashes = 0;
    let mut index = bytes.len();
    while index > 0 && bytes[index - 1] == b'\\' {
        backslashes += 1;
        index -= 1;
    }
    backslashes % 2 == 1
}

/// `NullRegionData.UnescapeLike`: a backslash drops itself and keeps the
/// character after it. A trailing backslash with nothing after it stays.
fn unescape_like(pattern: &str) -> String {
    if !pattern.contains('\\') {
        return pattern.to_owned();
    }
    let mut out = String::with_capacity(pattern.len());
    let mut characters = pattern.chars();
    while let Some(character) = characters.next() {
        if character == '\\'
            && let Some(next) = characters.next()
        {
            out.push(next);
            continue;
        }
        out.push(character);
    }
    out
}

impl RegionStore for NullRegionData {
    /// `NullRegionData.Store` 216–230: keep the caller's object under its
    /// region id, copy nothing and truncate nothing.
    fn store(&self, data: Arc<RegionData>) -> RegionFuture<'_, bool> {
        Box::pin(async move {
            data.validate()?;
            let store = self.target();
            let mut regions = lock(&store);
            regions.insert(data)?;
            Ok(true)
        })
    }

    fn get_by_id(
        &self,
        region_id: Uuid,
        _scope: Uuid,
    ) -> RegionFuture<'_, Option<Arc<RegionData>>> {
        // The scope is not read: the map is keyed by region id alone.
        Box::pin(async move {
            let store = self.target();
            let regions = lock(&store);
            Ok(regions
                .index
                .get(&region_id)
                .and_then(|&i| regions.slots[i].clone()))
        })
    }

    fn get_by_name<'a>(
        &'a self,
        pattern: &'a str,
        _scope: Uuid,
    ) -> RegionFuture<'a, Option<Vec<Arc<RegionData>>>> {
        Box::pin(async move {
            check(REGIONS_ROW_BYTES, MAX_ROW_BYTES, pattern.len())?;
            let matches = like_matcher(pattern);
            let store = self.target();
            let regions = lock(&store);
            let mut result = Vec::new();
            for row in regions.rows() {
                // The bound counts the rows this lookup answers, not the rows it
                // visits: a store with the cap matching and further rows the
                // pattern refuses still answers the cap.
                if matches(&row.region_name()) {
                    check(REGIONS_RESULTS, MAX_RESULTS, result.len() + 1)?;
                    result.push(Arc::clone(row));
                }
            }
            // NullRegionData.cs 131–134 answers null, not an empty list.
            Ok((!result.is_empty()).then_some(result))
        })
    }

    fn get_specific<'a>(
        &'a self,
        name: &'a str,
        _scope: Uuid,
    ) -> RegionFuture<'a, Option<Arc<RegionData>>> {
        Box::pin(async move {
            check(REGIONS_ROW_BYTES, MAX_ROW_BYTES, name.len())?;
            let store = self.target();
            let regions = lock(&store);
            // NullRegionData.cs 76 compares with InvariantCultureIgnoreCase. This
            // lowercases both sides instead, which agrees with it on ASCII and not
            // outside it (D163).
            let folded = name.to_lowercase();
            Ok(regions
                .rows()
                .find(|row| row.region_name().to_lowercase() == folded)
                .cloned())
        })
    }

    fn get_at(
        &self,
        pos_x: i32,
        pos_y: i32,
        _scope: Uuid,
    ) -> RegionFuture<'_, Option<Arc<RegionData>>> {
        Box::pin(async move {
            let store = self.target();
            let regions = lock(&store);
            Ok(regions
                .rows()
                .find(|row| contains(row, pos_x, pos_y))
                .cloned())
        })
    }

    fn get_range(
        &self,
        start_x: i32,
        start_y: i32,
        end_x: i32,
        end_y: i32,
        _scope: Uuid,
    ) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        Box::pin(async move {
            let store = self.target();
            let regions = lock(&store);
            let mut result = Vec::new();
            for row in regions.rows() {
                // As in the name search: the cap counts the rows the box answers.
                if overlaps(row, start_x, start_y, end_x, end_y) {
                    check(REGIONS_RESULTS, MAX_RESULTS, result.len() + 1)?;
                    result.push(Arc::clone(row));
                }
            }
            Ok(result)
        })
    }

    fn delete(&self, region_id: Uuid) -> RegionFuture<'_, bool> {
        Box::pin(async move {
            let store = self.target();
            let mut regions = lock(&store);
            Ok(regions.remove(region_id))
        })
    }

    fn get_flagged(
        &self,
        flag: RegionFlag,
        _scope: Uuid,
    ) -> RegionFuture<'_, Vec<Arc<RegionData>>> {
        Box::pin(async move {
            // NullRegionData.cs 286–289 tests `Instance != this` with no
            // m_useStaticInstance guard, so a local instance hands its flag
            // lists to the process instance, and to nothing at all when there
            // is none. C# throws a NullReferenceException there.
            let regions = if self.uses_static_instance {
                self.target()
            } else {
                process_regions().ok_or(RegionStoreError::NoNullInstance)?
            };
            let regions = lock(&regions);
            let mut result = Vec::new();
            for row in regions.rows() {
                // As in the name search: the cap counts the rows the flag answers.
                if flagged(row, flag) {
                    check(REGIONS_RESULTS, MAX_RESULTS, result.len() + 1)?;
                    result.push(Arc::clone(row));
                }
            }
            Ok(result)
        })
    }
}

/// `Convert.ToInt32(r.Data["flags"]) & regionFlags` on Null, where a missing
/// `flags` cell throws `KeyNotFoundException` and one present but not an
/// integer throws `FormatException` or `OverflowException` (TB268). Ferroan
/// reads a missing or unparseable cell as zero, the column default, and masks
/// one that parses outside `i32` as `i64` bits; D161 records the difference.
fn flagged(row: &RegionData, flag: RegionFlag) -> bool {
    let bits = row
        .fields()
        .data
        .get("flags")
        .and_then(|value| value.as_deref())
        .and_then(|value| value.trim().parse::<i64>().ok())
        .unwrap_or(0);
    bits & i64::from(flag.as_bits()) != 0
}

/// `MySQLRegionData.cs` 136–137 and `NullRegionData.cs` 173–174.
fn contains(row: &RegionData, pos_x: i32, pos_y: i32) -> bool {
    let fields = row.fields();
    pos_x >= fields.pos_x
        && pos_x < fields.pos_x.wrapping_add(fields.size_x)
        && pos_y >= fields.pos_y
        && pos_y < fields.pos_y.wrapping_add(fields.size_y)
}

/// `MySQLRegionData.cs` 210–211 and `NullRegionData.cs` 207–208.
fn overlaps(row: &RegionData, start_x: i32, start_y: i32, end_x: i32, end_y: i32) -> bool {
    let fields = row.fields();
    fields.pos_x.wrapping_add(fields.size_x) > start_x
        && fields.pos_x <= end_x
        && fields.pos_y.wrapping_add(fields.size_y) > start_y
        && fields.pos_y <= end_y
}

#[cfg(test)]
mod mysql_tests;
#[cfg(test)]
mod pgsql_tests;
#[cfg(test)]
mod tests;

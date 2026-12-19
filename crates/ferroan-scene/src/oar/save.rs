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
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveWriteRequest.cs
//     (MAX_MAJOR_VERSION, MultiRegionFormat, SaveAssets,
//      ArchiveRegion, CreateControlFile, WriteRegionsManifest, WriteRegionInfo,
//      Save)
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveScenesGroup.cs
//     (AddScene, CalcSceneLocations, ForEachScene, GetRegionDir)
//   Source/OpenSim.Framework.Serialization/ArchiveConstants.cs
//     (the archive paths, CreateOarLandDataPath, CreateOarObjectFilename,
//      CreateOarObjectPath)
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveHelpers.cs
//     (CreateObjectPath)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `save oar`: the control file, the member layout and the archive writer.
//!
//! [`save_oar`] is `ArchiveWriteRequest.ArchiveRegion`. It writes
//! [`CONTROL_FILE_PATH`] first so a loader finds it as soon as it can, then one
//! group of members per region in `ForEachScene` order, rows from south to north
//! and within a row west to east. Each member's path is the region's directory
//! under `regions/` when `--all` is set and the bare path otherwise. A single
//! region is control-file version 0.8; `--all` is version 1.0 and writes the
//! `<regions>` manifest, an empty `<row />` for a grid row with no region and an
//! empty `<region />` for a hole inside a row. `assets_included` follows
//! `SaveAssets`, which `--noassets` clears.
//!
//! The member bodies are not this row's. `settings/` and `landdata/` are P5.66's,
//! `terrains/` and `objects/` are P5.64's and `assets/` is P5.65's; [`save_oar`]
//! takes a body for each planned member from the caller and writes the member
//! only when one arrives, so the layout and the writer are complete here and each
//! later row supplies its own bodies. [`member_plan`] is the layout on its own:
//! the paths and their order, which is what a reference archive of the same scene
//! is compared with.
//!
//! `ArchiveWriteRequest` reads a `Scene`. The save reads [`SaveRegion`], the six
//! fields it takes from one, plus the parcels and the groups its members name.
//! The member count, one member path and one member body are bounded before a
//! header is written, under `oar.save-members`, `oar.save-path-bytes` and
//! `oar.save-member-bytes`; each carries the figure this crate's reader already
//! enforces, so an archive Ferroan writes is one Ferroan reads back. The pin
//! caps none of the three.
//!
//! The gzip container is `flate2`'s, not .NET's `GZipStream`, so the compressed
//! bytes are not the pin's. The tar stream inside is, member for member.

use std::collections::{BTreeMap, HashMap};
use std::error::Error;
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use flate2::Compression;
use flate2::write::GzEncoder;
use uuid::Uuid;

use ferroan_diag::{
    Kind, OAR_SAVE_ASSET_BYTES, OAR_SAVE_ASSET_MEMBERS, OAR_SAVE_BYTES, OAR_SAVE_CONTROL_BYTES,
    OAR_SAVE_MEMBER_BYTES, OAR_SAVE_MEMBERS, OAR_SAVE_PATH_BYTES,
};

use super::save_console::SaveOarOptions;
use super::tar_writer::TarWriter;

/// `ArchiveConstants.CONTROL_FILE_PATH`.
pub const CONTROL_FILE_PATH: &str = "archive.xml";
/// `ArchiveConstants.ASSETS_PATH`. The `assets/` members are P5.65.
pub const ASSETS_PATH: &str = "assets/";
/// `ArchiveConstants.REGIONS_PATH`.
pub const REGIONS_PATH: &str = "regions/";
/// `ArchiveConstants.OBJECTS_PATH`.
pub const OBJECTS_PATH: &str = "objects/";
/// `ArchiveConstants.TERRAINS_PATH`.
pub const TERRAINS_PATH: &str = "terrains/";
/// `ArchiveConstants.SETTINGS_PATH`.
pub const SETTINGS_PATH: &str = "settings/";
/// `ArchiveConstants.LANDDATA_PATH`.
pub const LANDDATA_PATH: &str = "landdata/";

/// `ArchiveWriteRequest.MAX_MAJOR_VERSION`. `--all` writes it with minor 0.
const MAX_MAJOR_VERSION: i32 = 1;
/// The single-region control file keeps the old format, 0.8.
const SINGLE_MAJOR_VERSION: i32 = 0;
const SINGLE_MINOR_VERSION: i32 = 8;

/// 262,144 members in one saved OAR. The same figure as `oar.members`, so a
/// saved archive stays inside the count this crate's reader accepts.
const MAX_SAVE_MEMBERS: u64 = 262_144;
/// 1024 bytes in one member path. The same figure as `oar.path-bytes`. The pin
/// writes a GNU long name for a path over 100 UTF-16 units and caps nothing.
const MAX_SAVE_PATH_BYTES: u64 = 1024;
/// 1,610,612,736 bytes in one member body. The same figure as `oar.member-bytes`
/// and the widest body the writer's `int` size field holds. Charged before the
/// body is written (`check_body`), and — the same figure at the earlier point
/// where a body is first read — bounded on one fetched asset body in
/// `save_assets::get_asset_uuids` before it is scanned or decoded, so the
/// bodies the gather fetches and discards are not read and decoded without a
/// bound in front of them.
pub(super) const MAX_SAVE_MEMBER_BYTES: u64 = 1_610_612_736;
/// 8 MiB in the `archive.xml` control file of a saved OAR. The same figure as
/// `oar.control-bytes`, the read side's cap on a kept `archive.xml`, so a control
/// file Ferroan writes is one Ferroan's own reader accepts. The pin caps nothing:
/// `CreateControlFile` returns the whole `StringWriter` whatever the manifest
/// spans, and a multi-region manifest is quadratic in the regions it holds because
/// every row it writes walks the whole column span.
const MAX_SAVE_CONTROL_BYTES: u64 = 8 * 1024 * 1024;
/// 262,144 `assets/` members in one saved OAR. The same figure as
/// `oar.save-members` and `oar.members`: the gathered ids become members, so
/// the asset bound is the member bound, and an archive Ferroan writes is one
/// Ferroan's own reader accepts. The gatherer enforces the figure as ids are
/// admitted (`save_assets.rs`), and [`check_plan`] counts the gathered ids
/// again over the caller's whole plan, which a multi-region save may merge
/// from more than one gather.
pub(super) const MAX_SAVE_ASSET_MEMBERS: u64 = 262_144;
/// 4 GiB in one saved OAR, every member body and the control file added
/// together. The pin caps nothing: `TarArchiveWriter` declares each member's
/// size and `ArchiveWriteRequest.Save` writes every body it is given, while
/// `AssetsRequest.Execute` streams — it fetches one asset (140), writes it at
/// once through `m_assetsArchiver.WriteAsset` (171) and forces a collection
/// every 10,000 assets (172–176) — so the pin holds one body at a time and
/// adds none together. This is the bound `oar.save-member-bytes` waits for — a
/// total only means something once the asset members are in the archive — and
/// it is charged as each body is written, so the members before the one that
/// would carry the total past are already in the stream, as they would be in
/// the pin's on any failure after the first header.
///
/// Charged at the write, this bound cannot bound the memory the fetch took.
/// Ferroan's writer takes each planned member's body from the caller, so
/// `save_assets::request_assets` holds every fetched asset until `save_oar`
/// runs and the first charge here is after all of it is resident.
/// [`MAX_SAVE_ASSET_BYTES`] is the same figure charged at that earlier point,
/// under `oar.save-asset-bytes`.
const MAX_SAVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// The bytes one fetch pass retains, under `oar.save-asset-bytes`. The same
/// figure as [`MAX_SAVE_BYTES`] at the earlier of the two points where a save's
/// bytes are charged, and a narrower quantity: this counts the asset bodies one
/// fetch pass holds, that counts every member body of one archive, so neither
/// implies the other — a save carrying 3.9 GiB of assets and 1 GiB of terrain
/// passes this and is refused at the write. What the shared figure buys is that
/// this never refuses a save the stream would accept, the bytes it counts being
/// part of the archive's total so a pass over the cap carries the archive over
/// its own too, and that it refuses where the memory is taken rather than after.
pub(super) const MAX_SAVE_ASSET_BYTES: u64 = MAX_SAVE_BYTES;

pub(super) const OAR_ROUTE: &str = "oar";

/// One region the save writes: what `ArchiveWriteRequest` reads from a `Scene`.
#[derive(Clone, Debug)]
pub struct SaveRegion {
    /// `RegionInfo.RegionID`.
    pub id: Uuid,
    /// `RegionInfo.RegionName`. The settings and terrain member names and the
    /// manifest's `<dir>` come from it.
    pub name: String,
    /// `RegionInfo.RegionLocX`, a grid cell.
    pub loc_x: u32,
    /// `RegionInfo.RegionLocY`, a grid cell.
    pub loc_y: u32,
    /// `RegionInfo.RegionSizeX`, in metres.
    pub size_x: u32,
    /// `RegionInfo.RegionSizeY`, in metres.
    pub size_y: u32,
    /// `LandChannel.AllParcels()` in order, each one's `LandData.GlobalID`.
    pub parcels: Vec<Uuid>,
    /// The groups `ArchiveOneRegion` keeps, in `GetEntities()` order. Each is
    /// one member whose name comes from [`object_path`].
    pub objects: Vec<SaveObject>,
}

/// One scene object the save names a member for.
#[derive(Clone, Debug)]
pub struct SaveObject {
    /// `SceneObjectGroup.Name`.
    pub name: String,
    /// `SceneObjectGroup.UUID`, the group's, not a part's.
    pub id: Uuid,
    /// `SceneObjectGroup.AbsolutePosition`.
    pub position: [f32; 3],
}

/// What one member of the archive is. P5.64, P5.65 and P5.66 attach a body to
/// each kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    /// `archive.xml`, always the first member.
    Control,
    /// `settings/<region name>.xml`, P5.66.
    Settings,
    /// `landdata/<parcel global id>.xml`, one per parcel, P5.66.
    LandData,
    /// `terrains/<region name>.r32`, P5.64.
    Terrain,
    /// `objects/<name>_<x>-<y>-<z>__<uuid>.xml`, one per group, P5.64.
    Object,
    /// `assets/<uuid>_<extension>`, P5.65.
    Asset,
}

/// One member of the archive, in the order [`member_plan`] lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveMember {
    /// The path inside the archive.
    pub path: String,
    /// What the member is, which is what a body is looked up by.
    pub kind: MemberKind,
}

/// `ArchiveScenesGroup`: the regions arranged in a rectangle, possibly with
/// holes, and the subdirectory each one is stored under.
#[derive(Clone, Debug, Default)]
pub struct ScenesGroup<'a> {
    scenes: Vec<&'a SaveRegion>,
    /// Row (Y) to column (X) to the index in `scenes`.
    rows: BTreeMap<u32, BTreeMap<u32, usize>>,
    /// The bounding rectangle's edges, as `SKRect`'s `Left`, `Top`, `Right` and
    /// `Bottom`. Zero until [`ScenesGroup::calc_scene_locations`] runs.
    left: u32,
    top: u32,
    right: u32,
    bottom: u32,
    calculated: bool,
    dirs: HashMap<Uuid, String>,
}

impl<'a> ScenesGroup<'a> {
    /// An empty group. `CalcSceneLocations` leaves it at a zero rectangle.
    pub fn new() -> Self {
        Self::default()
    }

    /// `AddScene`. A second region at the same cell replaces the first, as the
    /// dictionary assignment does.
    pub fn add_scene(&mut self, scene: &'a SaveRegion) {
        let index = self.scenes.len();
        self.scenes.push(scene);
        self.rows
            .entry(scene.loc_y)
            .or_default()
            .insert(scene.loc_x, index);
    }

    /// `CalcSceneLocations`: the bounding rectangle, then each region's
    /// subdirectory. An empty group keeps the zero rectangle and no directories.
    pub fn calc_scene_locations(&mut self) {
        self.dirs.clear();
        self.calculated = false;
        let Some(first_y) = self.rows.keys().next().copied() else {
            return;
        };
        let Some(last_y) = self.rows.keys().next_back().copied() else {
            return;
        };
        let mut first_x: Option<u32> = None;
        let mut last_x: Option<u32> = None;
        for row in self.rows.values() {
            let Some(low) = row.keys().next().copied() else {
                continue;
            };
            let Some(high) = row.keys().next_back().copied() else {
                continue;
            };
            first_x = Some(first_x.map_or(low, |held: u32| held.min(low)));
            last_x = Some(last_x.map_or(high, |held: u32| held.max(high)));
        }
        let (Some(first_x), Some(last_x)) = (first_x, last_x) else {
            return;
        };
        self.left = first_x;
        self.top = first_y;
        // `SKRect.Create(left, top, width, height)` puts `Right` at `left + width`
        // and `Bottom` at `top + height`, so both are one past the last cell.
        self.right = last_x.wrapping_add(1);
        self.bottom = last_y.wrapping_add(1);

        for scene in &self.scenes {
            self.dirs.insert(
                scene.id,
                format!(
                    "{}_{}_{}",
                    scene.loc_x.wrapping_sub(self.left).wrapping_add(1),
                    scene.loc_y.wrapping_sub(self.top).wrapping_add(1),
                    scene.name.replace(' ', "_")
                ),
            );
        }
        self.calculated = true;
    }

    /// `ForEachScene`: rows from south to north, and within a row west to east.
    pub fn for_each_scene(&self, mut action: impl FnMut(&'a SaveRegion)) {
        for row in self.rows.values() {
            for index in row.values() {
                action(self.scenes[*index]);
            }
        }
    }

    /// `GetRegionDir`. `None` before [`ScenesGroup::calc_scene_locations`] and
    /// for a region the group does not hold, where the pin throws.
    pub fn region_dir(&self, id: Uuid) -> Option<&str> {
        self.dirs.get(&id).map(String::as_str)
    }

    /// The regions in `ForEachScene` order: rows from south to north, and
    /// within a row west to east.
    pub fn scenes(&self) -> Vec<&'a SaveRegion> {
        let mut ordered = Vec::new();
        for row in self.rows.values() {
            for index in row.values() {
                ordered.push(self.scenes[*index]);
            }
        }
        ordered
    }

    /// One manifest row, by grid Y.
    pub fn row(&self, y: u32) -> Option<&BTreeMap<u32, usize>> {
        self.rows.get(&y)
    }

    /// The region one row's column index names.
    pub fn region(&self, index: usize) -> &'a SaveRegion {
        self.scenes[index]
    }

    /// The manifest's row range, `Rect.Top` up to but not including `Rect.Bottom`.
    pub fn rows_range(&self) -> (u32, u32) {
        (self.top, self.bottom)
    }

    /// The manifest's column range, `Rect.Left` up to but not including
    /// `Rect.Right`.
    pub fn columns_range(&self) -> (u32, u32) {
        (self.left, self.right)
    }

    /// Whether [`ScenesGroup::calc_scene_locations`] has run.
    pub fn is_calculated(&self) -> bool {
        self.calculated
    }
}

/// `ArchiveConstants.CreateOarLandDataPath`: `landdata/<global id>.xml`.
pub fn land_data_path(global_id: Uuid) -> String {
    format!("{LANDDATA_PATH}{global_id}.xml")
}

/// `ArchiveConstants.CreateOarObjectFilename`: the object template with the
/// position rounded to whole metres, ties to even as `MathF.Round` does.
pub fn object_filename(name: &str, id: Uuid, position: [f32; 3]) -> String {
    format!(
        "{}_{}-{}-{}__{}.xml",
        name,
        format_hash_zeros(position[0]),
        format_hash_zeros(position[1]),
        format_hash_zeros(position[2]),
        id
    )
}

/// `ArchiveConstants.CreateOarObjectPath`, which `ArchiveHelpers.CreateObjectPath`
/// calls: the filename under `objects/`.
pub fn object_path(name: &str, id: Uuid, position: [f32; 3]) -> String {
    format!("{OBJECTS_PATH}{}", object_filename(name, id, position))
}

/// `string.Format("{0:#000}", value)` after `MathF.Round`: the digits with at
/// least three of them and the sign in front. A non-finite position keeps the
/// spelling .NET's format gives it.
fn format_hash_zeros(value: f32) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "Infinity".to_owned()
        } else {
            "-Infinity".to_owned()
        };
    }
    let rounded = value.round_ties_even();
    let magnitude = rounded.abs();
    if magnitude.fract() != 0.0 || magnitude > i64::MAX as f32 {
        // A value the integer spelling cannot hold keeps .NET's own digits.
        return format!("{rounded}");
    }
    let digits = format!("{:03}", magnitude as i64);
    if rounded.is_sign_negative() {
        format!("-{digits}")
    } else {
        digits
    }
}

/// `CreateControlFile`: the `archive.xml` text.
///
/// `created` is the archive's `<datetime>`, whole seconds since the epoch, which
/// the pin takes from `DateTime.UtcNow`. `XmlTextWriter` over a `StringWriter`
/// declares `utf-16`, indents with two spaces per level, separates with a line
/// feed and writes an element with no content as `<name />`. The document has no
/// trailing line feed.
///
/// The text stops at `oar.save-control-bytes`, the cap this crate's reader
/// already puts on a kept `archive.xml`. The pin puts none there: a
/// multi-region manifest is quadratic in the regions it holds, because every row
/// it writes walks the whole column span and writes a placeholder in each cell
/// it has no region in, so 64 regions a thousand columns apart reach 65 MiB of
/// `archive.xml` — an archive Ferroan would then refuse to load.
pub fn create_control_file(
    group: &ScenesGroup<'_>,
    root: &SaveRegion,
    multi_region: bool,
    save_assets: bool,
    created: i64,
) -> Result<String, SaveError> {
    let (major, minor) = if multi_region {
        (MAX_MAJOR_VERSION, 0)
    } else {
        (SINGLE_MAJOR_VERSION, SINGLE_MINOR_VERSION)
    };
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"utf-16\"?>\n");
    out.push_str(&format!(
        "<archive major_version=\"{major}\" minor_version=\"{minor}\">\n"
    ));
    open(&mut out, 1, "creation_info")?;
    element(&mut out, 2, "datetime", &created.to_string())?;
    if !multi_region {
        element(&mut out, 2, "id", &root.id.to_string())?;
    }
    close(&mut out, 1, "creation_info")?;
    element(
        &mut out,
        1,
        "assets_included",
        if save_assets { "True" } else { "False" },
    )?;
    if multi_region {
        write_regions_manifest(group, &mut out)?;
    } else {
        open(&mut out, 1, "region_info")?;
        write_region_info(root, &mut out, 2)?;
        close(&mut out, 1, "region_info")?;
    }
    close_archive(&mut out)?;
    Ok(out)
}

/// `</archive>`, the document's last element, counted like every other append.
///
/// The four writers below bound each element before it is built, and this is the
/// append after them, so an unchecked one here is the whole of the gap left in
/// `oar.save-control-bytes`: a document whose last element lands inside the cap
/// grows past it by the closing tag's length, `save_oar` writes that length as
/// the `archive.xml` member's declared size, and this crate's own loader refuses
/// it before it reads the body (`oar/mod.rs` 349–351, `kept_limit`). The cap is
/// Ferroan's and not the pin's — `CreateControlFile` ends with `WriteEndElement`
/// (`ArchiveWriteRequest.cs` 514), flushes (516) and returns the whole
/// `StringWriter` whatever the manifest spans (519–522) — so counting it changes
/// nothing the pin writes inside the cap and only refuses a document the pin
/// would write over it.
///
/// No indent and no trailing line feed, as `XmlTextWriter` writes it at the
/// document's own level, so the depth is 0.
fn close_archive(out: &mut String) -> Result<(), SaveError> {
    // `<`, `/`, the name and `>`.
    check_room(out, 0, "</archive>".len() as u64)?;
    out.push_str("</archive>");
    Ok(())
}

/// `WriteRegionsManifest`: the rows from south to north, each an empty `<row />`
/// when the grid has no region in it, and each cell an empty `<region />` when
/// the row has a hole.
///
/// Every element goes through [`check_room`], so a span wider than the cap is
/// refused at the element that would carry it past rather than grown to the size
/// the span implies.
fn write_regions_manifest(group: &ScenesGroup<'_>, out: &mut String) -> Result<(), SaveError> {
    let (top, bottom) = group.rows_range();
    let (left, right) = group.columns_range();
    if top >= bottom {
        // `WriteStartElement` with nothing written inside it ends as `<name />`.
        empty(out, 1, "regions")?;
        return Ok(());
    }
    open(out, 1, "regions")?;
    for y in top..bottom {
        // A row the grid holds no region in, and a row whose column span is
        // empty. `WriteStartElement` with nothing written inside it ends as
        // `<name />`, which the recorded `multi-empty` control file shows for
        // `<regions />`; a row of no cells ends the same way. The span is empty
        // only when `Right` wrapped to 0, which is a region at `u32::MAX` and
        // the `+ 1` `CalcSceneLocations` gives it.
        let Some(row) = group.row(y).filter(|_| left < right) else {
            empty(out, 2, "row")?;
            continue;
        };
        open(out, 2, "row")?;
        for x in left..right {
            match row.get(&x).copied().map(|index| group.region(index)) {
                Some(scene) => {
                    let dir = group
                        .region_dir(scene.id)
                        .ok_or(SaveError::MissingRegionDir(scene.id))?;
                    open(out, 3, "region")?;
                    element(out, 4, "id", &scene.id.to_string())?;
                    element(out, 4, "dir", dir)?;
                    write_region_info(scene, out, 4)?;
                    close(out, 3, "region")?;
                }
                None => empty(out, 3, "region")?,
            }
        }
        close(out, 2, "row")?;
    }
    close(out, 1, "regions")?;
    Ok(())
}

/// `WriteRegionInfo`: the region's edge lengths, as a `Vector2` of the two sizes.
fn write_region_info(region: &SaveRegion, out: &mut String, depth: u32) -> Result<(), SaveError> {
    element(
        out,
        depth,
        "size_in_meters",
        &format!("{},{}", region.size_x, region.size_y),
    )
}

/// Refuse before `out` grows by `depth` levels of indent and `added` bytes past
/// `oar.save-control-bytes`.
///
/// `added` is counted from lengths and never from a formatted string, so the
/// control file stops at the cap: the element that would carry it past is
/// refused before it is built. `observed` is the length that element would have
/// reached, which is what the readout reports. The `room_appends` test keeps
/// those counted lengths equal to the bytes the four writers below and
/// `close_archive` push, so no append in a control file is left uncounted.
fn check_room(out: &str, depth: u32, added: u64) -> Result<(), SaveError> {
    let observed = out.len() as u64 + u64::from(depth) * 2 + added;
    if observed > MAX_SAVE_CONTROL_BYTES {
        ferroan_diag::refuse(
            OAR_SAVE_CONTROL_BYTES,
            Kind::Hard,
            MAX_SAVE_CONTROL_BYTES,
            observed,
            OAR_ROUTE,
        );
        return Err(SaveError::ControlBytes { observed });
    }
    Ok(())
}

/// `<name>` at `depth`, as `WriteStartElement` writes it.
fn open(out: &mut String, depth: u32, name: &str) -> Result<(), SaveError> {
    // `<`, the name, `>` and the line feed.
    check_room(out, depth, name.len() as u64 + 3)?;
    indent(out, depth);
    out.push_str(&format!("<{name}>\n"));
    Ok(())
}

/// `</name>` at `depth`, as `WriteEndElement` writes it.
fn close(out: &mut String, depth: u32, name: &str) -> Result<(), SaveError> {
    // `</`, the name, `>` and the line feed.
    check_room(out, depth, name.len() as u64 + 4)?;
    indent(out, depth);
    out.push_str(&format!("</{name}>\n"));
    Ok(())
}

/// An element `WriteElementString` writes with no content: `<name />`.
fn empty(out: &mut String, depth: u32, name: &str) -> Result<(), SaveError> {
    // `<`, the name, ` />` and the line feed.
    check_room(out, depth, name.len() as u64 + 5)?;
    indent(out, depth);
    out.push_str(&format!("<{name} />\n"));
    Ok(())
}

/// `<name>text</name>` at `depth`, as `WriteElementString` writes it.
fn element(out: &mut String, depth: u32, name: &str, text: &str) -> Result<(), SaveError> {
    // `<`, the name, `>`, the text, `</`, the name, `>` and the line feed.
    check_room(out, depth, 2 * name.len() as u64 + text.len() as u64 + 6)?;
    indent(out, depth);
    out.push_str(&format!("<{name}>{text}</{name}>\n"));
    Ok(())
}

fn indent(out: &mut String, depth: u32) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

/// The members `ArchiveRegion` writes, in order: the control file, then each
/// region's settings, its parcels, its terrain and its objects, then the
/// assets.
///
/// `assets` is what [`crate::oar::save_assets::UuidGatherer`] gathered, in gather
/// order, each id carrying the type its member is named by — the
/// [`crate::oar::save_assets::asset_naming`] list, not the gather's own, because
/// `AssetsArchiver.WriteData` (120–140) takes the extension from the type the
/// asset service answered (125) and not from the one the gatherer assumed. The
/// `assets/` members go last because `ArchiveWriteRequest.Save` writes them
/// after `ForEachScene` has written every region's members (168–200). An empty
/// `assets` is the whole of `--noassets`'s effect on the layout:
/// `ArchiveOneRegion` gathers only inside `if (SaveAssets)` (250), so nothing
/// is gathered and nothing is named here. `assets_included` in the control file
/// follows `SaveAssets` either way.
pub fn member_plan(
    group: &ScenesGroup<'_>,
    multi_region: bool,
    assets: &[(Uuid, i8)],
) -> Result<Vec<SaveMember>, SaveError> {
    let mut plan = vec![SaveMember {
        path: CONTROL_FILE_PATH.to_owned(),
        kind: MemberKind::Control,
    }];
    for scene in group.scenes() {
        let dir = match multi_region.then(|| group.region_dir(scene.id)) {
            Some(Some(dir)) => Some(dir),
            Some(None) => return Err(SaveError::MissingRegionDir(scene.id)),
            None => None,
        };
        let prefix = match dir {
            Some(dir) if !dir.is_empty() => format!("{REGIONS_PATH}{dir}/"),
            _ => String::new(),
        };
        plan.push(SaveMember {
            path: format!("{prefix}{SETTINGS_PATH}{}.xml", scene.name),
            kind: MemberKind::Settings,
        });
        for global_id in &scene.parcels {
            plan.push(SaveMember {
                path: format!("{prefix}{}", land_data_path(*global_id)),
                kind: MemberKind::LandData,
            });
        }
        plan.push(SaveMember {
            path: format!("{prefix}{TERRAINS_PATH}{}.r32", scene.name),
            kind: MemberKind::Terrain,
        });
        for object in &scene.objects {
            plan.push(SaveMember {
                path: format!(
                    "{prefix}{}",
                    object_path(&object.name, object.id, object.position)
                ),
                kind: MemberKind::Object,
            });
        }
    }
    // `AssetsArchiver.WriteData` (127, 133) names every asset member at the
    // top of the archive, with no region directory in front of it, so the
    // `--all` prefix the region members carry does not reach these. The type
    // each name comes from is the one the asset service answered: `assets` is
    // the [`crate::oar::save_assets::asset_naming`] list, not the gather's own.
    for (id, type_code) in assets {
        let (path, _recognized) = crate::oar::save_assets::asset_member_path(*id, *type_code);
        plan.push(SaveMember {
            path,
            kind: MemberKind::Asset,
        });
    }
    Ok(plan)
}

/// What one [`save_oar`] produced.
#[derive(Clone, Debug)]
pub struct SaveReport {
    /// Every member the layout lists, in order.
    pub plan: Vec<SaveMember>,
    /// The members written, in order: the control file plus every planned member
    /// the body source supplied. A planned member with no body is not written.
    pub written: Vec<SaveMember>,
    /// The `archive.xml` text, which is the first member written.
    pub control_file: String,
    /// The `assets/` members the body source answered no bytes for, which is
    /// the pin's `m_notFoundAssetUuids` (AssetsRequest.cs 79, 146–150): the
    /// gatherer named them, the asset service held no asset, and the save
    /// records them and goes on rather than stopping. Empty under `--noassets`,
    /// where nothing was gathered.
    pub assets_missing: Vec<Uuid>,
    /// The bytes this archive charged against `oar.save-bytes`: the control
    /// file's own length plus every member body the writer wrote. Ferroan's own
    /// number rather than the pin's — the pin counts nothing — and on the write
    /// side what [`crate::oar::save_assets::AssetWrite::retained_bytes`] is on
    /// the fetch side: the witness that the charge happens in the write loop
    /// and not only in its helper. A writer that charged nothing would leave
    /// the field at 0, and one that charged only some of the members would
    /// leave it short by exactly those.
    pub bytes: u64,
}

/// Why a save did not write an archive.
#[derive(Debug)]
pub enum SaveError {
    /// There is no region to archive, and the pin always has a root scene.
    NoRegion,
    /// The member count passed `oar.save-members`.
    Members { observed: u64 },
    /// A member path passed `oar.save-path-bytes`.
    PathBytes { observed: u64 },
    /// A member body passed `oar.save-member-bytes`.
    MemberBytes { observed: u64 },
    /// The `archive.xml` control file passed `oar.save-control-bytes`.
    ControlBytes { observed: u64 },
    /// The gathered `assets/` members passed `oar.save-asset-members`.
    AssetMembers { observed: u64 },
    /// One saved OAR's bodies passed `oar.save-bytes`.
    SaveBytes { observed: u64 },
    /// The bytes one fetch pass retained passed `oar.save-asset-bytes`.
    SaveAssetBytes { observed: u64 },
    /// The layout names a region directory the group does not hold, where the
    /// pin's `GetRegionDir` throws.
    MissingRegionDir(Uuid),
    /// The file or the stream failed.
    Io(io::Error),
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoRegion => write!(f, "save oar: no region to archive"),
            Self::Members { observed } => {
                write!(f, "oar limit {OAR_SAVE_MEMBERS}: {observed} members")
            }
            Self::PathBytes { observed } => {
                write!(f, "oar limit {OAR_SAVE_PATH_BYTES}: {observed} path bytes")
            }
            Self::MemberBytes { observed } => {
                write!(
                    f,
                    "oar limit {OAR_SAVE_MEMBER_BYTES}: {observed} body bytes"
                )
            }
            Self::ControlBytes { observed } => write!(
                f,
                "oar limit {OAR_SAVE_CONTROL_BYTES}: {observed} control-file bytes"
            ),
            Self::AssetMembers { observed } => {
                write!(
                    f,
                    "oar limit {OAR_SAVE_ASSET_MEMBERS}: {observed} asset members"
                )
            }
            Self::SaveBytes { observed } => {
                write!(f, "oar limit {OAR_SAVE_BYTES}: {observed} archive bytes")
            }
            Self::SaveAssetBytes { observed } => write!(
                f,
                "oar limit {OAR_SAVE_ASSET_BYTES}: {observed} retained asset bytes"
            ),
            Self::MissingRegionDir(id) => write!(f, "save oar: no region directory for {id}"),
            Self::Io(error) => write!(f, "save oar: {error}"),
        }
    }
}

impl Error for SaveError {}

impl From<io::Error> for SaveError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Write one archive to `out`, which is the stream the gzip container is written
/// to. `body_of` supplies one member's bytes; a planned member it answers `None`
/// for is not written, and for an `assets/` member that is recorded in
/// `assets_missing`.
///
/// `regions` are the scenes the pin would archive: with `--all` every one of
/// them, and without it the first alone, which is the root scene.
///
/// `assets` is the gather's ids **with the type each `assets/` member is named
/// by**, which is the type the asset service answered and not the one the
/// gatherer assumed: `AssetsRequest.Execute` (`AssetsRequest.cs` 163–168)
/// overwrites `asset.Type` only when the gathered type is `Unknown`, and
/// `AssetsArchiver.WriteData` (`AssetsArchiver.cs` 120–140) takes the
/// extension from that field (125). Build it with
/// [`crate::oar::save_assets::asset_naming`] over [`crate::oar::save_assets::request_assets`]'s
/// output; passing the gather's own list names a member by a type the pin does
/// not use. Empty under `--noassets`, where nothing was gathered.
pub fn save_oar<W, F>(
    out: W,
    options: &SaveOarOptions,
    regions: &[SaveRegion],
    created: i64,
    assets: &[(Uuid, i8)],
    body_of: F,
) -> Result<SaveReport, SaveError>
where
    W: Write,
    F: FnMut(&SaveMember) -> Option<Vec<u8>>,
{
    save_oar_at_cap(
        out,
        options,
        regions,
        created,
        assets,
        body_of,
        MAX_SAVE_BYTES,
    )
}

/// [`save_oar`]'s write loop, with the `oar.save-bytes` cap as a parameter.
///
/// Production passes [`MAX_SAVE_BYTES`] and nothing else reaches this. The
/// figure is a parameter for the same reason [`super::save_assets::charge_asset_bytes`]'s
/// is: the cap is 4 GiB, no test allocates one, and the test that drives the
/// real write loop past the cap — the loop `save_oar` runs, and not a copy of
/// it — needs a cap it can reach. A test that reddens in that loop reddens on
/// the production path.
fn save_oar_at_cap<W, F>(
    out: W,
    options: &SaveOarOptions,
    regions: &[SaveRegion],
    created: i64,
    assets: &[(Uuid, i8)],
    mut body_of: F,
    cap: u64,
) -> Result<SaveReport, SaveError>
where
    W: Write,
    F: FnMut(&SaveMember) -> Option<Vec<u8>>,
{
    let multi_region = options.all;
    let save_assets = !options.no_assets;
    let root = regions.first().ok_or(SaveError::NoRegion)?;

    // `ArchiveWriteRequest.Save` (186–202): the asset members are written only
    // under `SaveAssets`, and the else branch says so. `ArchiveOneRegion`
    // gathers only inside the same test (250), so a caller running `--noassets`
    // gathers nothing and passes an empty list; this is the test that makes a
    // non-empty one unreachable rather than written.
    let assets: &[(Uuid, i8)] = if save_assets {
        assets
    } else {
        tracing::debug!("[ARCHIVER]: Not saving assets since --noassets was specified");
        &[]
    };

    let mut group = ScenesGroup::new();
    if multi_region {
        for scene in regions {
            group.add_scene(scene);
        }
    } else {
        group.add_scene(root);
    }
    group.calc_scene_locations();

    let control = create_control_file(&group, root, multi_region, save_assets, created)?;
    let plan = member_plan(&group, multi_region, assets)?;
    check_plan(&plan, assets)?;

    let mut encoder = GzEncoder::new(out, Compression::default());
    let mut tar = TarWriter::new(&mut encoder);
    let mut written = Vec::new();
    let mut assets_missing = Vec::new();
    // `oar.save-bytes`, charged as each body is written. The control file is
    // the first member and is charged here with the rest. The running total is
    // the figure the report carries back as [`SaveReport::bytes`], so the loop
    // is witnessed as the place the charge happens and not only the helper.
    let mut total_bytes = 0u64;

    // `archive.xml` is written first, "so that it will be found ASAP when
    // loading the file", and its body is the control file itself.
    check_body(control.len())?;
    charge_bytes(&mut total_bytes, control.len() as u64, cap)?;
    tar.write_file(CONTROL_FILE_PATH, control.as_bytes())?;
    written.push(plan.first().cloned().ok_or(SaveError::NoRegion)?);

    for member in plan.iter().skip(1) {
        let Some(body) = body_of(member) else {
            // A planned member with no body is not written. For an `assets/`
            // member that is the pin's null asset (AssetsRequest.cs 146–150):
            // recorded in `m_notFoundAssetUuids` and logged, and the save goes
            // on with the members after it.
            if member.kind == MemberKind::Asset
                && let Some(id) = crate::oar::save_assets::asset_member_id(&member.path)
            {
                assets_missing.push(id);
            }
            continue;
        };
        check_body(body.len())?;
        charge_bytes(&mut total_bytes, body.len() as u64, cap)?;
        tar.write_file(&member.path, &body)?;
        written.push(member.clone());
    }

    tar.close()?;
    encoder.try_finish()?;
    Ok(SaveReport {
        plan,
        written,
        control_file: control,
        assets_missing,
        bytes: total_bytes,
    })
}

/// `oar.save-bytes`: the running total of one saved OAR's bodies, charged
/// before each member is written.
///
/// The pin caps nothing here, so this is Ferroan's bound and not a ported one.
/// It is charged after `check_body`, which refuses a single body over
/// `oar.save-member-bytes` first, so the more specific limit is the one that
/// reports.
///
/// The cap is a parameter so a test can trip the refusal without a 4 GiB
/// archive, which is the shape [`super::save_assets::charge_asset_bytes`] takes
/// for `oar.save-asset-bytes`; [`save_oar_at_cap`] passes [`MAX_SAVE_BYTES`].
/// What the running total is reported back as is [`SaveReport::bytes`], and the
/// test that drives the write loop is
/// `a_write_past_the_cap_is_refused_by_the_writer`.
fn charge_bytes(total: &mut u64, added: u64, cap: u64) -> Result<(), SaveError> {
    let observed = total.saturating_add(added);
    *total = observed;
    if observed > cap {
        ferroan_diag::refuse(OAR_SAVE_BYTES, Kind::Hard, cap, observed, OAR_ROUTE);
        return Err(SaveError::SaveBytes { observed });
    }
    Ok(())
}

/// Write one archive to the path `save oar` resolved, creating or truncating it.
///
/// The pin opens `FileMode.Create` and wraps it in a `GZipStream`, so a failed
/// save leaves the truncated file behind.
pub fn save_oar_to_file<F>(
    path: &str,
    options: &SaveOarOptions,
    regions: &[SaveRegion],
    created: i64,
    assets: &[(Uuid, i8)],
    body_of: F,
) -> Result<SaveReport, SaveError>
where
    F: FnMut(&SaveMember) -> Option<Vec<u8>>,
{
    let file = File::create(Path::new(path))?;
    save_oar(file, options, regions, created, assets, body_of)
}

/// The member count, the gathered asset count and every member path, before a
/// header is written.
fn check_plan(plan: &[SaveMember], assets: &[(Uuid, i8)]) -> Result<(), SaveError> {
    // `oar.save-asset-members` first: the plan carries the control file plus
    // every gathered id's `assets/` member, so a gathered count over the cap
    // carries the plan over its own too, and the gathered figure is the
    // specific cause the readout names. The gatherer enforces the same cap as
    // ids are admitted (`save_assets.rs`), so one gather answers at most the
    // cap; this gate is the second one, for a caller that merges more than
    // one gather's ids — the pin's `ArchiveWriteRequest.Save` gathers every
    // region into one shared dictionary (176–181, 250–290) — and it runs
    // before the first header is written, so a refused save writes nothing.
    let asset_count = assets.len() as u64;
    if asset_count > MAX_SAVE_ASSET_MEMBERS {
        ferroan_diag::refuse(
            OAR_SAVE_ASSET_MEMBERS,
            Kind::Hard,
            MAX_SAVE_ASSET_MEMBERS,
            asset_count,
            OAR_ROUTE,
        );
        return Err(SaveError::AssetMembers {
            observed: asset_count,
        });
    }
    let count = plan.len() as u64;
    if count > MAX_SAVE_MEMBERS {
        ferroan_diag::refuse(
            OAR_SAVE_MEMBERS,
            Kind::Hard,
            MAX_SAVE_MEMBERS,
            count,
            OAR_ROUTE,
        );
        return Err(SaveError::Members { observed: count });
    }
    for member in plan {
        let len = member.path.len() as u64;
        if len > MAX_SAVE_PATH_BYTES {
            ferroan_diag::refuse(
                OAR_SAVE_PATH_BYTES,
                Kind::Hard,
                MAX_SAVE_PATH_BYTES,
                len,
                OAR_ROUTE,
            );
            return Err(SaveError::PathBytes { observed: len });
        }
    }
    Ok(())
}

fn check_body(len: usize) -> Result<(), SaveError> {
    let observed = len as u64;
    if observed > MAX_SAVE_MEMBER_BYTES {
        ferroan_diag::refuse(
            OAR_SAVE_MEMBER_BYTES,
            Kind::Hard,
            MAX_SAVE_MEMBER_BYTES,
            observed,
            OAR_ROUTE,
        );
        return Err(SaveError::MemberBytes { observed });
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;
    use crate::oar::save_console::{SaveOarParse, parse_save_oar};

    fn region(id: &str, name: &str, x: u32, y: u32, size: u32) -> SaveRegion {
        SaveRegion {
            id: Uuid::parse_str(id).unwrap(),
            name: name.to_owned(),
            loc_x: x,
            loc_y: y,
            size_x: size,
            size_y: size,
            parcels: Vec::new(),
            objects: Vec::new(),
        }
    }

    /// The `archive.xml` member of an archive the pinned `TarArchiveWriter` and
    /// `CreateControlFile` wrote, from [fixtures/oar-control](../../../../fixtures/oar-control/README.md).
    /// That fixture is generated at Pin10, and its scene is the oar oracle's
    /// `HomeSave()` and `MultiControl()`.
    fn control_member(archive: &str) -> String {
        let raw = fixture_tar(archive);
        let mut offset = 0usize;
        while offset + 512 <= raw.len() {
            let header = &raw[offset..offset + 512];
            if header.iter().all(|byte| *byte == 0) {
                break;
            }
            let end = header[..100]
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(100);
            let name = String::from_utf8_lossy(&header[..end]).into_owned();
            let size =
                usize::from_str_radix(std::str::from_utf8(&header[124..135]).unwrap().trim(), 8)
                    .unwrap();
            offset += 512;
            if name == CONTROL_FILE_PATH {
                return String::from_utf8(raw[offset..offset + size].to_vec()).unwrap();
            }
            offset += size.div_ceil(512) * 512;
        }
        panic!("no {CONTROL_FILE_PATH} member in {archive}");
    }

    /// The uncompressed tar stream of an archive in
    /// [fixtures/oar-control](../../../../fixtures/oar-control/README.md), which
    /// the pinned `TarArchiveWriter` wrote under a `GZipStream`.
    fn fixture_tar(archive: &str) -> Vec<u8> {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/oar-control")
            .join(archive);
        let bytes =
            std::fs::read(&dir).unwrap_or_else(|error| panic!("read {}: {error}", dir.display()));
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(bytes.as_slice())
            .read_to_end(&mut raw)
            .unwrap_or_else(|error| panic!("inflate {}: {error}", dir.display()));
        raw
    }

    #[test]
    fn the_writer_reproduces_the_pinned_archive_byte_for_byte() {
        // `SingleFirst` in tools/oar-oracle/Program.cs: the control file, a
        // directory, a short text member, a 130-character name that needs the
        // GNU long name, three binary bytes and one more text member.
        let home = region("11111111-1111-1111-1111-111111111111", "Home", 4, 5, 256);
        let mut group = ScenesGroup::new();
        group.add_scene(&home);
        group.calc_scene_locations();
        let control = create_control_file(&group, &home, false, true, 1_700_000_000).unwrap();

        let mut out = Vec::new();
        {
            let mut tar = TarWriter::new(&mut out);
            tar.write_file(CONTROL_FILE_PATH, control.as_bytes())
                .unwrap();
            // `WriteDir` is `WriteFile` with a trailing slash and no body, which
            // is what the type flag for a directory comes from.
            tar.write_file("notes/", &[]).unwrap();
            tar.write_file("notes/short.txt", b"pin8").unwrap();
            tar.write_file(&format!("notes/{}.txt", "n".repeat(120)), b"long")
                .unwrap();
            tar.write_file("shared/foo.bin", &[1, 2, 3]).unwrap();
            tar.write_file("Regions/Nope.txt", b"case").unwrap();
            tar.close().unwrap();
        }
        assert_eq!(out, fixture_tar("single-first.oar"));
    }

    #[test]
    fn the_single_region_control_file_is_the_pinned_writer_s() {
        // `Place(SaveHome, "Home", 4, 5, 256)` in tools/oar-oracle/Program.cs.
        let home = region("11111111-1111-1111-1111-111111111111", "Home", 4, 5, 256);
        let mut group = ScenesGroup::new();
        group.add_scene(&home);
        group.calc_scene_locations();
        let text = create_control_file(&group, &home, false, true, 1_700_000_000).unwrap();
        assert_eq!(text, control_member("single-first.oar"));
        assert!(text.contains("major_version=\"0\" minor_version=\"8\""));
    }

    #[test]
    fn the_multi_region_manifest_is_the_pinned_writer_s() {
        // `MultiControl()` in tools/oar-oracle/Program.cs: a hole at (11, 20),
        // an empty row at y = 21 and two holes after the region at (10, 22).
        let west = region("11111111-1111-1111-1111-111111111111", "West", 10, 20, 256);
        let east = region(
            "22222222-2222-2222-2222-222222222222",
            "East Isle",
            12,
            20,
            512,
        );
        let north = region("33333333-3333-3333-3333-333333333333", "North", 10, 22, 256);
        let mut group = ScenesGroup::new();
        for scene in [&west, &east, &north] {
            group.add_scene(scene);
        }
        group.calc_scene_locations();
        let text = create_control_file(&group, &west, true, true, 1_700_000_000).unwrap();
        assert_eq!(text, control_member("multi-offset.oar"));
        assert!(text.contains("major_version=\"1\" minor_version=\"0\""));
        // A hole inside a row and a row with no region at all.
        assert!(text.contains("      <region />\n"));
        assert!(text.contains("    <row />\n"));
        // `creation_info` carries no `<id>` in the multi-region document; the
        // `<id>` elements that remain are the manifest's.
        assert!(
            !text.contains("    <id>11111111-1111-1111-1111-111111111111</id>\n  </creation_info>")
        );
        assert!(text.contains("        <id>11111111-1111-1111-1111-111111111111</id>\n"));
    }

    #[test]
    fn assets_included_follows_save_assets() {
        let home = region("11111111-1111-1111-1111-111111111111", "Home", 4, 5, 256);
        let mut group = ScenesGroup::new();
        group.add_scene(&home);
        group.calc_scene_locations();
        let text = create_control_file(&group, &home, false, false, 0).unwrap();
        assert!(text.contains("<assets_included>False</assets_included>"));
        assert!(!text.contains("True"));
    }

    #[test]
    fn a_group_with_no_region_writes_an_empty_regions_element() {
        let group = ScenesGroup::new();
        let home = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        let text = create_control_file(&group, &home, true, true, 0).unwrap();
        assert!(text.contains("<regions />\n"), "{text}");
        assert!(!text.contains("</regions>"));
    }

    #[test]
    fn the_region_directory_is_the_offset_plus_one_and_the_name_with_underscores() {
        let west = region("11111111-1111-1111-1111-111111111111", "West", 10, 20, 256);
        let east = region(
            "22222222-2222-2222-2222-222222222222",
            "East Isle",
            12,
            20,
            512,
        );
        let mut group = ScenesGroup::new();
        group.add_scene(&west);
        group.add_scene(&east);
        group.calc_scene_locations();
        assert_eq!(group.region_dir(west.id), Some("1_1_West"));
        assert_eq!(group.region_dir(east.id), Some("3_1_East_Isle"));
        assert_eq!(group.region_dir(Uuid::nil()), None);
        // A name with two consecutive spaces keeps two underscores.
        let twin = region("44444444-4444-4444-4444-444444444444", "A  B", 11, 20, 256);
        let mut group = ScenesGroup::new();
        group.add_scene(&twin);
        group.calc_scene_locations();
        assert_eq!(group.region_dir(twin.id), Some("1_1_A__B"));
    }

    #[test]
    fn for_each_scene_walks_rows_south_to_north_and_within_a_row_west_to_east() {
        let north = region("33333333-3333-3333-3333-333333333333", "North", 11, 22, 256);
        let west = region("11111111-1111-1111-1111-111111111111", "West", 10, 20, 256);
        let east = region("22222222-2222-2222-2222-222222222222", "East", 12, 20, 256);
        let mut group = ScenesGroup::new();
        // Added out of order on purpose.
        group.add_scene(&north);
        group.add_scene(&east);
        group.add_scene(&west);
        group.calc_scene_locations();
        let mut walked = Vec::new();
        group.for_each_scene(|scene| walked.push(scene.name.clone()));
        assert_eq!(walked, ["West", "East", "North"]);
        let order: Vec<&str> = group.scenes().iter().map(|s| s.name.as_str()).collect();
        assert_eq!(order, ["West", "East", "North"]);
    }

    #[test]
    fn the_member_plan_is_the_pin_s_paths_in_the_pin_s_order() {
        let mut scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        scene.parcels = vec![Uuid::parse_str("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa").unwrap()];
        scene.objects = vec![SaveObject {
            name: "Box".to_owned(),
            id: Uuid::parse_str("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb").unwrap(),
            position: [128.0, 64.5, 0.0],
        }];
        let mut group = ScenesGroup::new();
        group.add_scene(&scene);
        group.calc_scene_locations();
        let plan = member_plan(&group, false, &[]).unwrap();
        let paths: Vec<&str> = plan.iter().map(|member| member.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "archive.xml",
                "settings/Home.xml",
                "landdata/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa.xml",
                "terrains/Home.r32",
                "objects/Box_128-064-000__bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb.xml",
            ]
        );
        let kinds: Vec<MemberKind> = plan.iter().map(|member| member.kind).collect();
        assert_eq!(
            kinds,
            [
                MemberKind::Control,
                MemberKind::Settings,
                MemberKind::LandData,
                MemberKind::Terrain,
                MemberKind::Object,
            ]
        );
    }

    #[test]
    fn every_member_of_a_multi_region_archive_sits_under_its_region_directory() {
        let west = region("11111111-1111-1111-1111-111111111111", "West", 0, 0, 256);
        let east = region("22222222-2222-2222-2222-222222222222", "East", 1, 0, 256);
        let mut group = ScenesGroup::new();
        group.add_scene(&west);
        group.add_scene(&east);
        group.calc_scene_locations();
        let plan = member_plan(&group, true, &[]).unwrap();
        let paths: Vec<&str> = plan.iter().map(|member| member.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "archive.xml",
                "regions/1_1_West/settings/West.xml",
                "regions/1_1_West/terrains/West.r32",
                "regions/2_1_East/settings/East.xml",
                "regions/2_1_East/terrains/East.r32",
            ]
        );
        // Without `--all` the group holds the root scene alone, so the same
        // region takes no prefix.
        let mut single = ScenesGroup::new();
        single.add_scene(&west);
        single.calc_scene_locations();
        let plan = member_plan(&single, false, &[]).unwrap();
        let paths: Vec<&str> = plan.iter().map(|member| member.path.as_str()).collect();
        assert_eq!(
            paths,
            ["archive.xml", "settings/West.xml", "terrains/West.r32",]
        );
    }

    #[test]
    fn a_tie_in_the_position_rounds_to_even_as_mathf_round_does() {
        assert_eq!(format_hash_zeros(0.5), "000");
        assert_eq!(format_hash_zeros(1.5), "002");
        assert_eq!(format_hash_zeros(2.5), "002");
        assert_eq!(format_hash_zeros(-0.5), "-000");
        assert_eq!(format_hash_zeros(-2.5), "-002");
        assert_eq!(format_hash_zeros(128.4), "128");
        assert_eq!(format_hash_zeros(128.6), "129");
        assert_eq!(format_hash_zeros(1000.0), "1000");
        assert_eq!(format_hash_zeros(-5.0), "-005");
        assert_eq!(format_hash_zeros(0.0), "000");
        assert_eq!(format_hash_zeros(f32::NAN), "NaN");
        assert_eq!(format_hash_zeros(f32::INFINITY), "Infinity");
        assert_eq!(format_hash_zeros(f32::NEG_INFINITY), "-Infinity");
    }

    #[test]
    fn a_member_body_over_the_member_cap_is_refused() {
        let error = check_body(MAX_SAVE_MEMBER_BYTES as usize + 1).unwrap_err();
        assert!(
            matches!(error, SaveError::MemberBytes { observed }
                if observed == MAX_SAVE_MEMBER_BYTES + 1),
            "{error}"
        );
        assert!(check_body(MAX_SAVE_MEMBER_BYTES as usize).is_ok());
    }

    #[test]
    fn a_member_path_over_the_path_cap_is_refused() {
        let long = "x".repeat(MAX_SAVE_PATH_BYTES as usize + 1);
        let scene = region("11111111-1111-1111-1111-111111111111", &long, 0, 0, 256);
        let mut group = ScenesGroup::new();
        group.add_scene(&scene);
        group.calc_scene_locations();
        let plan = member_plan(&group, false, &[]).unwrap();
        let error = check_plan(&plan, &[]).unwrap_err();
        // `settings/` is the first member the long name reaches, and `.xml`
        // follows it.
        let expected = long.len() as u64 + SETTINGS_PATH.len() as u64 + ".xml".len() as u64;
        assert!(
            matches!(error, SaveError::PathBytes { observed } if observed == expected),
            "{error}"
        );
    }

    #[test]
    fn a_plan_over_the_member_cap_is_refused() {
        // One scene whose parcels alone carry the plan past the cap: the control
        // file, the settings member, the terrain member and 262,142 `landdata/`
        // members, so the plan holds one member more than `oar.save-members`
        // admits.
        let mut scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        scene.parcels = (1..=MAX_SAVE_MEMBERS as u128 - 2)
            .map(Uuid::from_u128)
            .collect();
        {
            let mut group = ScenesGroup::new();
            group.add_scene(&scene);
            group.calc_scene_locations();
            let plan = member_plan(&group, false, &[]).unwrap();
            assert_eq!(plan.len() as u64, MAX_SAVE_MEMBERS + 1);
            let before = limit_hits(OAR_SAVE_MEMBERS);
            let error = check_plan(&plan, &[]).unwrap_err();
            let reports = limit_hits(OAR_SAVE_MEMBERS) - before;
            assert!(
                matches!(error, SaveError::Members { observed }
                    if observed == MAX_SAVE_MEMBERS + 1),
                "{error}"
            );
            assert!(error.to_string().contains(OAR_SAVE_MEMBERS), "{error}");
            // Reported once for the plan, not once per member it holds: a
            // dropped refusal reports nothing and a per-member one reports
            // 262,145 times. The ceiling is a range rather than exactly 1 for
            // the reason `one_row_of_placeholders_is_refused_one_element_past_the_cap`
            // gives: libtest runs tests together in parallel threads.
            assert!(
                (1..1000).contains(&reports),
                "{reports} reports for one refusal"
            );
        }

        // The production entry point refuses the same plan through the same
        // check, and writes nothing: `save_oar` checks the whole plan before it
        // builds the gzip container, so the stream stays empty past the cap.
        let options = SaveOarOptions {
            path: "region.oar".to_owned(),
            home: None,
            no_assets: false,
            wipe_owners: None,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        let mut out = Vec::new();
        let error = save_oar(
            &mut out,
            &options,
            std::slice::from_ref(&scene),
            0,
            &[],
            |_| None,
        )
        .unwrap_err();
        assert!(
            matches!(error, SaveError::Members { observed }
                if observed == MAX_SAVE_MEMBERS + 1),
            "{error}"
        );
        assert!(out.is_empty(), "a refused save wrote {} bytes", out.len());

        // Exactly at the cap passes: the bound is `>` and not `>=`, so one
        // parcel fewer than the plan above is a save, not a refusal.
        scene.parcels.pop();
        let mut group = ScenesGroup::new();
        group.add_scene(&scene);
        group.calc_scene_locations();
        let plan = member_plan(&group, false, &[]).unwrap();
        assert_eq!(plan.len() as u64, MAX_SAVE_MEMBERS);
        assert!(check_plan(&plan, &[]).is_ok());
    }

    /// The refusals this process has reported for one limit id, read the way
    /// `oar/assets.rs` and `oar/tar.rs` read theirs: a counter per
    /// `limit` and `action`, which `ferroan_diag` increments on every hit and
    /// suppresses in the log only after the first.
    fn limit_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    /// A `--all` control file over `count` regions, each `step` columns east of
    /// the last and one row north of the last.
    ///
    /// `WriteRegionsManifest` gives every row it writes the whole column span and
    /// a placeholder in each cell it has no region in, so the manifest is
    /// `count - 1` rows of `step * (count - 1) + 1` cells.
    fn scattered_control_file(step: u32, count: u32) -> Result<String, SaveError> {
        let scenes: Vec<SaveRegion> = (0..count)
            .map(|i| {
                region(
                    &format!("{i:08x}-1111-1111-1111-111111111111"),
                    "R",
                    i * step,
                    i,
                    256,
                )
            })
            .collect();
        let mut group = ScenesGroup::new();
        for scene in &scenes {
            group.add_scene(scene);
        }
        group.calc_scene_locations();
        create_control_file(&group, &scenes[0], true, true, 0)
    }

    #[test]
    fn a_manifest_wider_than_the_control_cap_is_refused() {
        // 63 rows of 63,001 cells: 3,969,063 placeholders, and the pin writes all
        // of them, measured at 68,556,045 bytes of `archive.xml` from 64 regions.
        // `oar.control-bytes` already refuses a kept `archive.xml` over 8 MiB, so
        // an unbounded manifest writes an archive Ferroan will not load.
        let error = scattered_control_file(1000, 64).unwrap_err();
        assert!(
            matches!(error, SaveError::ControlBytes { observed }
                // Refused at the element that carries it past the cap, not at the
                // end of the span: the overshoot is one element.
                if observed > MAX_SAVE_CONTROL_BYTES
                    && observed < MAX_SAVE_CONTROL_BYTES + 256),
            "{error}"
        );
        assert!(
            error.to_string().contains(OAR_SAVE_CONTROL_BYTES),
            "{error}"
        );
    }

    #[test]
    fn a_manifest_inside_the_control_cap_is_still_written() {
        // 31 rows of 6,201 cells, about 3 MiB of manifest: the cap above does not
        // reach an archive a grid can make, and every placeholder is still there.
        let text = scattered_control_file(200, 32).unwrap();
        assert!(
            (text.len() as u64) <= MAX_SAVE_CONTROL_BYTES,
            "{} bytes",
            text.len()
        );
        assert!(text.contains("<row>\n"), "{}", &text[..120]);
        assert!(text.contains("<region />\n"), "{}", &text[..120]);
        assert!(text.contains("</regions>\n</archive>"), "{text}");
    }

    #[test]
    fn one_row_of_placeholders_is_refused_one_element_past_the_cap() {
        // Two regions 600,000 columns apart put 600,000 placeholders in the one
        // row the grid holds, 10 MiB of them on their own, so the element that
        // carries the control file past the cap is a placeholder and not a row's
        // open or its close. Without this shape a dropped refusal on a placeholder
        // is invisible: the row's own `open` trips the cap first and reports the
        // same bound, which is how the mutation battery's
        // `the-manifest-ignores-the-refusal` passed eight of nine.
        let west = region("11111111-1111-1111-1111-111111111111", "West", 0, 0, 256);
        let far = region(
            "22222222-2222-2222-2222-222222222222",
            "Far",
            600_000,
            0,
            256,
        );
        let mut group = ScenesGroup::new();
        group.add_scene(&west);
        group.add_scene(&far);
        group.calc_scene_locations();
        let before = limit_hits(OAR_SAVE_CONTROL_BYTES);
        let error = create_control_file(&group, &west, true, true, 0).unwrap_err();
        let reports = limit_hits(OAR_SAVE_CONTROL_BYTES) - before;
        assert!(
            matches!(error, SaveError::ControlBytes { observed }
                if observed > MAX_SAVE_CONTROL_BYTES && observed < MAX_SAVE_CONTROL_BYTES + 64),
            "{error}"
        );
        // Reported for the refusal, not for every cell the row still holds after
        // it. A placeholder's refusal that a caller discards keeps the walk going
        // and reports each of the 106,552 left in this row, which inflates the
        // counter the readout is made of while the log suppresses them; the
        // control file and the error are the same either way, so the counter is
        // the only thing that tells the two apart. The ceiling is 1,000 rather
        // than 1 because `a_manifest_wider_than_the_control_cap_is_refused`
        // raises the same id in another thread and libtest runs the two together,
        // and a mutant is two orders of magnitude past either.
        assert!(
            (1..1000).contains(&reports),
            "{reports} reports for one refusal"
        );
    }

    #[test]
    fn a_row_with_no_column_span_is_the_self_closing_form() {
        // `CalcSceneLocations` stores `Right` one past the last cell, so a region
        // at `u32::MAX` wraps it to 0 and every row's column span is empty. The
        // pin's column loop then writes nothing inside the row. What
        // `XmlTextWriter` writes for that was measured on the runtime this oracle
        // builds against rather than inferred from the recording: a
        // `WriteStartElement("row")` followed by `WriteEndElement()` gives
        // `<row />` at the indent, the same form as `WriteElementString("row",
        // "")` and the one the recorded `multi-empty` control file shows for
        // `<regions />`.
        let west = region("11111111-1111-1111-1111-111111111111", "West", 0, 0, 256);
        let far = region(
            "22222222-2222-2222-2222-222222222222",
            "Far",
            u32::MAX,
            0,
            256,
        );
        let mut group = ScenesGroup::new();
        group.add_scene(&west);
        group.add_scene(&far);
        group.calc_scene_locations();
        // The directory still comes out the way the pin's own formula wraps it.
        assert_eq!(group.region_dir(far.id), Some("0_1_Far"));
        let text = create_control_file(&group, &west, true, true, 0).unwrap();
        assert!(text.contains("<row />\n"), "{text}");
        assert!(!text.contains("<row>\n"), "{text}");
        assert!(text.contains("</regions>\n</archive>"), "{text}");
    }

    /// One manifest row: a region at column 0, `holes` placeholders east of it
    /// and a far region whose name is the document's 1-byte knob.
    ///
    /// The placeholders are what a real grid's layout reaches, since
    /// `WriteRegionsManifest` gives every row the whole column span, and each
    /// character of the far region's name adds one byte to its `<dir>` element
    /// and to no other. The pair walks the control file's length one byte at a
    /// time up to the cap.
    fn capped_row(holes: u32, name: &str) -> Result<String, SaveError> {
        let west = region("11111111-1111-1111-1111-111111111111", "West", 0, 0, 256);
        let far = region(
            "22222222-2222-2222-2222-222222222222",
            name,
            holes + 1,
            0,
            256,
        );
        let mut group = ScenesGroup::new();
        group.add_scene(&west);
        group.add_scene(&far);
        group.calc_scene_locations();
        create_control_file(&group, &west, true, true, 0)
    }

    #[test]
    fn the_closing_tag_is_counted_against_the_control_cap() {
        // `create_control_file`'s last append is `</archive>`, and an unchecked
        // append there was the whole of the gap left in `oar.save-control-bytes`:
        // a document whose last element lands inside the cap grows past it by the
        // closing tag's length, `save_oar` writes that length as the member's
        // declared size, and this crate's own loader refuses it before it reads
        // the body (`oar/mod.rs` 349–351, `kept_limit`). So the largest control
        // file the cap admits is exactly the cap, and the document one byte
        // longer is refused rather than written.
        //
        // The row's length is measured, not taken from the writers' own
        // formulas: two cheap documents give the per-placeholder cost, and the
        // name length is then corrected against the document the hole count
        // produced. Every assertion is absolute — the whole control file against
        // the cap constant — so a writer that stops costing what it says it
        // costs fails here instead of passing.
        let closing = "</archive>";
        let cap = MAX_SAVE_CONTROL_BYTES;
        let base = capped_row(0, "F").unwrap();
        let measured = capped_row(1_000, "F").unwrap();
        let base_len = base.len() as u64;
        let per_hole = (measured.len() as u64 - base_len) / 1_000;
        assert!(per_hole > 0, "{per_hole} bytes per placeholder");
        // Held 64 placeholders short of the estimate, which is a kilobyte of
        // slack: the far region's column gains digits as the hole count grows,
        // and those digits are in the document the estimate was taken from.
        let holes = (((cap - base_len) / per_hole).saturating_sub(64)) as u32;

        // The name length is corrected against the document the hole count
        // produced rather than against a model, so what is asserted stays
        // absolute. Both documents carry the closing tag, which cancels in the
        // difference: a character of the far region's name is one byte of the
        // control file and of nothing else.
        let short = capped_row(holes, "F").unwrap();
        let name_len = (cap - short.len() as u64 + 1) as usize;
        let text = capped_row(holes, &"F".repeat(name_len)).unwrap();
        assert_eq!(
            text.len() as u64,
            cap,
            "the whole control file, closing tag included"
        );
        assert!(
            text.ends_with(closing),
            "the document ends {:?}",
            &text[text.len().saturating_sub(40)..]
        );

        let before = limit_hits(OAR_SAVE_CONTROL_BYTES);
        let longer = capped_row(holes, &"F".repeat(name_len + 1));
        let reports = limit_hits(OAR_SAVE_CONTROL_BYTES) - before;
        let error = match longer {
            // Not `unwrap_err`, which would print the whole control file.
            Ok(text) => panic!(
                "a control file one byte past the cap was written: {} bytes",
                text.len()
            ),
            Err(error) => error,
        };
        // Refused at the closing tag, which is the only append left: the
        // overshoot is the tag's own length, and a document one byte shorter of
        // the cap is the one above. The ceiling is not 1 because a sibling test
        // raises the same id in another thread and libtest runs the two together.
        assert!(
            matches!(error, SaveError::ControlBytes { observed }
                if observed > MAX_SAVE_CONTROL_BYTES
                    && observed <= MAX_SAVE_CONTROL_BYTES + closing.len() as u64),
            "{error}"
        );
        assert!(
            error.to_string().contains(OAR_SAVE_CONTROL_BYTES),
            "{error}"
        );
        assert!((1..1000).contains(&reports), "{reports} reports");
    }

    #[test]
    fn room_appends() {
        // `check_room` counts each writer's bytes from lengths, and a count that
        // drifts from the text the writer pushes is a bound that does not bound:
        // one byte short and a control file is carried past the cap, one byte over
        // and a file inside it is refused. Every writer is measured against its
        // own formula, then driven to exactly the cap and to one byte past it.
        // The closing tag is driven the same way at the end: it is the document's
        // last append, and so the only one a control file could grow past the cap
        // with.
        type Writer = fn(&mut String, u32, &str) -> Result<(), SaveError>;
        let writers: [(&str, Writer, u64); 3] =
            [("open", open, 3), ("close", close, 4), ("empty", empty, 5)];
        for (label, write, tag) in writers {
            for depth in [0, 3, 33] {
                for name in ["", "row", "size_in_meters"] {
                    let mut out = String::new();
                    write(&mut out, depth, name).unwrap();
                    let added = u64::from(depth) * 2 + name.len() as u64 + tag;
                    assert_eq!(out.len() as u64, added, "{label} at depth {depth}");
                    assert!(out.starts_with(&" ".repeat(depth as usize * 2)), "{label}");
                    assert!(out.ends_with('\n'), "{label}");
                    let room = (MAX_SAVE_CONTROL_BYTES - added) as usize;
                    let mut to_cap = "x".repeat(room);
                    write(&mut to_cap, depth, name).unwrap();
                    assert_eq!(to_cap.len() as u64, MAX_SAVE_CONTROL_BYTES, "{label}");
                    let mut past = "x".repeat(room + 1);
                    assert!(write(&mut past, depth, name).is_err(), "{label}");
                }
            }
        }
        for depth in [0, 4] {
            for (name, text) in [
                ("id", ""),
                ("dir", "1_1_SaveOar"),
                ("size_in_meters", "-1,0"),
            ] {
                let mut out = String::new();
                element(&mut out, depth, name, text).unwrap();
                let added = u64::from(depth) * 2 + 2 * name.len() as u64 + text.len() as u64 + 6;
                assert_eq!(out.len() as u64, added, "element at depth {depth}");
                let room = (MAX_SAVE_CONTROL_BYTES - added) as usize;
                let mut to_cap = "x".repeat(room);
                element(&mut to_cap, depth, name, text).unwrap();
                assert_eq!(to_cap.len() as u64, MAX_SAVE_CONTROL_BYTES);
                let mut past = "x".repeat(room + 1);
                assert!(element(&mut past, depth, name, text).is_err());
            }
        }
        // The four texts the writers build, spelled out so the counts above are
        // tied to strings and not to themselves.
        let mut out = String::new();
        open(&mut out, 1, "row").unwrap();
        element(&mut out, 2, "id", "abc").unwrap();
        empty(&mut out, 2, "region").unwrap();
        close(&mut out, 1, "row").unwrap();
        assert_eq!(
            out, "  <row>\n    <id>abc</id>\n    <region />\n  </row>\n",
            "{out:?}"
        );
        // The document's last append, which is not a writer: `</archive>` at no
        // indent and no line feed, so depth 0 and the tag's own length. Driven to
        // the cap minus that length it ends the whole control file exactly on the
        // cap, and driven to the cap it is refused and appends nothing — a check
        // that ran after the push, or that was dropped, fails one of the two.
        // `the_closing_tag_is_counted_against_the_control_cap` reaches the same
        // pair of documents through `create_control_file`.
        let closing = "</archive>";
        let room = (MAX_SAVE_CONTROL_BYTES - closing.len() as u64) as usize;
        let mut to_cap = "x".repeat(room);
        close_archive(&mut to_cap).unwrap();
        assert_eq!(to_cap.len() as u64, MAX_SAVE_CONTROL_BYTES, "to the cap");
        assert!(
            to_cap.ends_with(closing),
            "the document ends {:?}",
            &to_cap[to_cap.len().saturating_sub(40)..]
        );
        let mut at_cap = "x".repeat(MAX_SAVE_CONTROL_BYTES as usize);
        assert!(close_archive(&mut at_cap).is_err(), "at the cap");
        assert_eq!(
            at_cap.len() as u64,
            MAX_SAVE_CONTROL_BYTES,
            "a refused closing tag appends nothing"
        );
    }

    #[test]
    fn a_save_with_no_region_is_refused() {
        let options = SaveOarOptions {
            path: "region.oar".to_owned(),
            home: None,
            no_assets: false,
            wipe_owners: None,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        let error = save_oar(Vec::new(), &options, &[], 0, &[], |_| None).unwrap_err();
        assert!(matches!(error, SaveError::NoRegion), "{error}");
    }

    #[test]
    fn a_save_writes_the_control_file_first_and_the_bodies_after_it() {
        let mut scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        scene.parcels = vec![Uuid::parse_str("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa").unwrap()];
        let options = SaveOarOptions {
            path: "region.oar".to_owned(),
            home: None,
            no_assets: true,
            wipe_owners: None,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        let mut out = Vec::new();
        let report =
            save_oar(
                &mut out,
                &options,
                &[scene],
                1_700_000_000,
                &[],
                |member| match member.kind {
                    MemberKind::Settings => Some(b"<RegionSettings/>".to_vec()),
                    MemberKind::LandData => Some(b"<LandData/>".to_vec()),
                    MemberKind::Terrain => Some(vec![0u8; 1024]),
                    _ => None,
                },
            )
            .unwrap();
        assert_eq!(
            report
                .plan
                .iter()
                .map(|m| m.path.clone())
                .collect::<Vec<_>>(),
            vec![
                "archive.xml",
                "settings/Home.xml",
                "landdata/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa.xml",
                "terrains/Home.r32",
            ]
        );
        // The terrain body is supplied, so all four members are written.
        assert_eq!(report.written.len(), 4);
        assert!(
            report
                .control_file
                .starts_with("<?xml version=\"1.0\" encoding=\"utf-16\"?>\n")
        );

        // Read the archive back: gzip, then the tar members in order.
        assert_eq!(&out[..2], &[0x1f, 0x8b]);
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(out.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        let names = tar_names(&raw);
        assert_eq!(
            names,
            [
                "archive.xml",
                "settings/Home.xml",
                "landdata/aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa.xml",
                "terrains/Home.r32",
            ]
        );
        // The trailer is the two zero blocks the writer closes with.
        assert_eq!(&raw[raw.len() - 1024..], &[0u8; 1024]);
    }

    #[test]
    fn a_planned_member_with_no_body_is_not_written() {
        let scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        let options = SaveOarOptions {
            path: "region.oar".to_owned(),
            home: None,
            no_assets: false,
            wipe_owners: None,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        let mut out = Vec::new();
        let report = save_oar(&mut out, &options, &[scene], 0, &[], |_| None).unwrap();
        // No parcels on this scene: the control file, the settings and the terrain.
        assert_eq!(report.plan.len(), 3);
        // Only the control file: `assets_included` still says True.
        assert_eq!(report.written.len(), 1);
        assert!(
            report
                .control_file
                .contains("<assets_included>True</assets_included>")
        );
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(out.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(tar_names(&raw), ["archive.xml"]);
    }

    /// The save observation the pin made, from
    /// [fixtures/oar-save](../../../../fixtures/oar-save/README.md): seven console
    /// lines run against an in-process scene, six control files, nine member
    /// names, and — since Q679 — the `assets` group's two save lines over a
    /// seeded two-prim scene. `cargo xtask oar-save generate` rewrites it and
    /// `verify` requires the same bytes, and the Linux live workflow runs
    /// `verify`.
    ///
    /// The header is read here and not only written by the oracle: a fixture
    /// labelled with a revision it was not recorded at, or copied in from
    /// another oracle, would otherwise satisfy every test below.
    fn save_fixture() -> serde_json::Value {
        let document: serde_json::Value =
            serde_json::from_str(include_str!("../../../../fixtures/oar-save/save.json")).unwrap();
        let references = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/REFERENCES.md"),
        )
        .unwrap();
        let pin = document["pin"].as_str().unwrap();
        assert!(
            references.contains(&format!("`{pin}`")),
            "{pin} missing from REFERENCES.md"
        );
        let sources = document["sources"].as_array().unwrap();
        for expected in [
            "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiverModule.cs",
            "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveWriteRequest.cs",
            "Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveScenesGroup.cs",
            "Source/OpenSim.Framework.Serialization/ArchiveConstants.cs",
            "Source/OpenSim.Region.Framework/Scenes/UuidGatherer.cs",
            "Source/OpenSim.Region.CoreModules/World/Archiver/AssetsArchiver.cs",
            "Source/OpenSim.Region.CoreModules/World/Archiver/AssetsRequest.cs",
            "Source/OpenSim.Framework/ViewerEnvironment.cs",
            "Source/OpenSim.Framework/ViewerDaycycle.cs",
            "Source/OpenSim.Framework/ViewerSky.cs",
            "Source/OpenSim.Framework/ViewerWater.cs",
            "Source/OpenSim.Framework/RegionSettings.cs",
            "Source/OpenSim.Framework/Util.cs",
            "Source/OpenSim.Framework/LandData.cs",
        ] {
            assert!(
                sources
                    .iter()
                    .any(|source| source.as_str() == Some(expected)),
                "{expected} missing from the fixture's sources"
            );
        }
        document
    }

    /// One recorded scene block as a [`SaveRegion`]. Its parcels and objects are
    /// empty; the saves take theirs from [`recorded_scene`].
    fn recorded_region(scene: &serde_json::Value) -> SaveRegion {
        SaveRegion {
            id: Uuid::parse_str(scene["id"].as_str().unwrap()).unwrap(),
            name: scene["name"].as_str().unwrap().to_owned(),
            loc_x: scene["loc_x"].as_u64().unwrap() as u32,
            loc_y: scene["loc_y"].as_u64().unwrap() as u32,
            size_x: scene["size_x"].as_u64().unwrap() as u32,
            size_y: scene["size_y"].as_u64().unwrap() as u32,
            parcels: Vec::new(),
            objects: Vec::new(),
        }
    }

    /// The one scene every recorded save runs against: the fixture's `scene`
    /// block, its two parcels in the order the fixture lists them, and — for
    /// `with-prim` — the part the pin's own test helper put in it.
    fn recorded_scene(document: &serde_json::Value, with_prim: bool) -> SaveRegion {
        let mut scene = recorded_region(&document["scene"]);
        scene.parcels = document["parcels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|parcel| Uuid::parse_str(parcel.as_str().unwrap()).unwrap())
            .collect();
        if with_prim {
            let prim = &document["prim"];
            assert_eq!(
                prim["added"].as_bool(),
                Some(true),
                "the fixture's prim was not added to the scene"
            );
            let position = prim["position"].as_array().unwrap();
            let component = |index: usize| position[index].as_f64().unwrap() as f32;
            scene.objects.push(SaveObject {
                name: prim["name"].as_str().unwrap().to_owned(),
                id: Uuid::parse_str(prim["id"].as_str().unwrap()).unwrap(),
                position: [component(0), component(1), component(2)],
            });
        }
        scene
    }

    /// The recorded archive of one console line, written again through
    /// [`save_oar`] and compared member for member: the plan, the names that
    /// come out of the gzip container and the tar headers, and the control file
    /// the archive carries.
    #[test]
    fn the_recorded_saves_are_what_the_port_writes() {
        let document = save_fixture();
        let stamp = document["stamp"].as_str().unwrap().parse::<i64>().unwrap();
        let cases = document["saves"].as_array().unwrap();
        assert_eq!(cases.len(), 7, "the fixture's console cases");
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let at = |what: &str| format!("{name}: {what}");
            assert!(
                case["thrown"].is_null(),
                "{}: the pin threw {}",
                at("result"),
                case["thrown"]
            );
            assert_eq!(case["exists"].as_bool(), Some(true), "{}", at("archive"));

            let args: Vec<&str> = case["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap())
                .collect();
            let options = match parse_save_oar(&args) {
                SaveOarParse::Ready(options) => options,
                SaveOarParse::Option { message, notices } => {
                    panic!(
                        "{}: the line did not parse: {message} {notices:?}",
                        at("parse")
                    )
                }
            };
            // `-profile isle` leaves `isle` out of the positional list, so the
            // default name is the one written; the recorded file says so.
            assert_eq!(
                options.path,
                case["written"].as_str().unwrap(),
                "{}",
                at("path")
            );

            let scene = recorded_scene(&document, name == "with-prim");
            let mut out = Vec::new();
            let report = save_oar(&mut out, &options, &[scene], stamp, &[], |_| {
                Some(Vec::new())
            })
            .unwrap();

            let expected: Vec<String> = case["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|member| member["path"].as_str().unwrap().to_owned())
                .collect();
            let planned: Vec<&str> = report
                .plan
                .iter()
                .map(|member| member.path.as_str())
                .collect();
            assert_eq!(planned, expected, "{}", at("member plan"));
            let written: Vec<&str> = report
                .written
                .iter()
                .map(|member| member.path.as_str())
                .collect();
            assert_eq!(written, expected, "{}", at("written members"));

            // The names above are the plan's; these are the ones the writer put
            // in the archive, read back out of the gzip container and the tar
            // headers.
            let mut raw = Vec::new();
            flate2::read::MultiGzDecoder::new(out.as_slice())
                .read_to_end(&mut raw)
                .unwrap_or_else(|error| panic!("{}: inflate: {error}", at("archive")));
            assert_eq!(tar_names(&raw), expected, "{}", at("archive members"));

            let recorded = case["members"]
                .as_array()
                .unwrap()
                .iter()
                .find(|member| member["path"].as_str() == Some(CONTROL_FILE_PATH))
                .unwrap_or_else(|| panic!("{}", at("control member")));
            assert_eq!(
                report.control_file,
                recorded["control"].as_str().unwrap(),
                "{}",
                at("control file")
            );
        }
    }

    /// The recorded `assets/` members replayed: the fixture's seeded scene —
    /// the two prims the oracle seeded and kept, every other group deleted
    /// first so their shape-default plywood texture is in neither gather —
    /// gathered through the live pass (`AddForInspection(sceneObject)`,
    /// `UuidGatherer.cs` 361–476), fetched through a source that answers
    /// exactly the ids the oracle's scripted asset service seeded — the two
    /// seeds with their bytes and null for everything else, which is the pin's
    /// null asset (`AssetsRequest.cs` 146–150) — and written by [`save_oar`].
    /// The comparison is the recording's, member for member: the whole member
    /// list of both saves, the control file each carries, the order the pin's
    /// asset service was asked in, and for every `assets/` member the size and
    /// the SHA-256 of the bytes the archive itself holds. The skip-listed
    /// texture must be asked for by neither, and the null asset must be
    /// recorded as missing without stopping the save.
    #[test]
    fn the_recorded_asset_saves_are_what_the_port_writes() {
        use crate::oar::save_assets::{AssetData, UuidGatherer, asset_member_id, request_assets};
        use sha2::{Digest as _, Sha256};

        let document = save_fixture();
        let stamp = document["stamp"].as_str().unwrap().parse::<i64>().unwrap();
        let assets = &document["assets"];
        assert!(
            assets["seed_error"].is_null(),
            "the oracle could not seed the scene: {}",
            assets["seed_error"]
        );
        let texture = Uuid::parse_str(assets["texture"].as_str().unwrap()).unwrap();
        let sound = Uuid::parse_str(assets["sound"].as_str().unwrap()).unwrap();
        let missing = Uuid::parse_str(assets["missing"].as_str().unwrap()).unwrap();
        let skipped = Uuid::parse_str(assets["skipped"].as_str().unwrap()).unwrap();
        // The legacy materials the placed part's `DynAttrs` store carries, and
        // the id in the decoy store beside it that the pin never opens.
        let norm_map = Uuid::parse_str(assets["norm_map"].as_str().unwrap()).unwrap();
        let spec_map = Uuid::parse_str(assets["spec_map"].as_str().unwrap()).unwrap();
        let decoy = Uuid::parse_str(assets["decoy"].as_str().unwrap()).unwrap();
        let seeded = assets["seeded"].as_array().unwrap();
        assert_eq!(seeded.len(), 2, "the fixture's seeded prims");
        // The replay rebuilds the two seeded prims and nothing else, so the
        // recording has to say the scene holds exactly those two after the
        // oracle deleted the groups the rows above placed — their plywood
        // default texture (`PrimitiveBaseShape.cs` 81, 236) would otherwise
        // join every gather.
        assert!(
            assets["removed_error"].is_null(),
            "the oracle could not isolate the scene: {}",
            assets["removed_error"]
        );
        assert_eq!(
            assets["remaining_groups"].as_u64(),
            Some(seeded.len() as u64),
            "the recorded scene is not the seeded prims the replay rebuilds"
        );

        // The recording's scene: the fixture's region and its parcels, and the
        // two seeded prims in the order the fixture lists them, positions and
        // all, because the `objects/` member names carry them.
        let mut scene = recorded_region(&document["scene"]);
        scene.parcels = document["parcels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|parcel| Uuid::parse_str(parcel.as_str().unwrap()).unwrap())
            .collect();
        let mut groups = Vec::new();
        for prim in seeded {
            let position = prim["position"].as_array().unwrap();
            let component = |index: usize| position[index].as_f64().unwrap() as f32;
            scene.objects.push(SaveObject {
                name: prim["name"].as_str().unwrap().to_owned(),
                id: Uuid::parse_str(prim["id"].as_str().unwrap()).unwrap(),
                position: [component(0), component(1), component(2)],
            });
            // The part the gatherer reads: the seeded texture entry, sound and
            // collision sound, left at the blank part's own zero where the
            // fixture records none.
            let mut part = crate::xml::blank_part();
            let seeded_texture = Uuid::parse_str(prim["texture"].as_str().unwrap()).unwrap();
            if !seeded_texture.is_nil() {
                part.shape.texture = ferroan_types::TextureEntry::new(seeded_texture).to_bytes();
            }
            let seeded_sound = Uuid::parse_str(prim["sound"].as_str().unwrap()).unwrap();
            if !seeded_sound.is_nil() {
                part.sound = seeded_sound;
            }
            let seeded_collision =
                Uuid::parse_str(prim["collision_sound"].as_str().unwrap()).unwrap();
            if !seeded_collision.is_nil() {
                part.collision_sound = seeded_collision;
            }
            // The part's own `DynAttrs` document, read through the parser the
            // column and the OAR object reader use (`parse_dyn_attrs`,
            // `payloads.rs` 310–326) rather than rebuilt here, so the gather
            // sees the shape the pin's `DAMap.ToXml()` stored — the namespace
            // map, the store map and the array — and the decoy store beside it.
            // Null where the fixture records no document.
            match prim["dyn_attrs_xml"].as_str() {
                Some(text) => {
                    part.dyn_attrs =
                        Some(crate::payloads::parse_dyn_attrs(text).unwrap_or_else(|()| {
                            panic!("the recorded DynAttrs did not parse: {text}")
                        }));
                }
                None => assert!(
                    prim["dyn_attrs_xml"].is_null(),
                    "the fixture's DynAttrs document is neither text nor null"
                ),
            }
            groups.push(crate::objects::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            });
        }

        // The gather and the fetch, in the order the pin's own runs: the live
        // pass records the ids, then `AssetsRequest.Execute` fetches every
        // gathered id in gather order (134).
        let mut gatherer = UuidGatherer::new();
        for group in &groups {
            gatherer.add_for_scene_object(group);
        }
        let mut asked = Vec::new();
        let mut source = |queried: Uuid| {
            asked.push(queried.to_string());
            match queried {
                x if x == texture => Some(AssetData {
                    type_code: crate::oar::save_assets::TEXTURE,
                    data: b"texture-bytes".to_vec(),
                }),
                x if x == sound => Some(AssetData {
                    type_code: crate::oar::save_assets::SOUND,
                    data: b"sound-bytes".to_vec(),
                }),
                // The scripted service seeds the two material maps as textures
                // and the decoy's id as one too, so a gather that reached it
                // would answer and the member list would carry it.
                x if x == norm_map => Some(AssetData {
                    type_code: crate::oar::save_assets::TEXTURE,
                    data: b"norm-map-bytes".to_vec(),
                }),
                x if x == spec_map => Some(AssetData {
                    type_code: crate::oar::save_assets::TEXTURE,
                    data: b"spec-map-bytes".to_vec(),
                }),
                x if x == decoy => Some(AssetData {
                    type_code: crate::oar::save_assets::TEXTURE,
                    data: b"decoy-bytes".to_vec(),
                }),
                _ => None,
            }
        };
        gatherer.gather_all(&mut source);
        let gathered = gatherer.gathered().to_vec();
        let (members, write) =
            request_assets(&gathered, gatherer.failed_count() as u64, &mut source)
                .expect("a two-prim scene's gather is under every cap");
        // The naming list the writer takes: every gathered id with the type the
        // service answered, which is the type the pin names the member by.
        let naming = crate::oar::save_assets::asset_naming(&gathered, &members);

        let recorded_asked: Vec<String> = assets["asked"]
            .as_array()
            .unwrap()
            .iter()
            .map(|id| id.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(asked, recorded_asked, "the gather's fetch order");
        assert!(
            !asked.contains(&skipped.to_string()),
            "the skip-listed texture was asked for: {asked:?}"
        );
        // The ids the recording's own `assets/` members name, in the order the
        // pin's writer wrote them. The fetch answered exactly those and no
        // others, and the `--noassets` case records none, so the list is the
        // assets save's alone.
        let recorded_assets: Vec<Uuid> = assets["saves"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|case| case["members"].as_array().unwrap())
            .filter_map(|member| asset_member_id(member["path"].as_str().unwrap()))
            .collect();
        assert_eq!(write.found, recorded_assets, "the found ids");
        assert_eq!(write.not_found, vec![missing], "the null asset");
        assert_eq!(
            members.len(),
            recorded_assets.len(),
            "the members the fetch answered"
        );
        // The two legacy materials the placed part's store carries are asked for
        // and written as members, and the decoy store's id is in neither list:
        // the pin opens the store by name (`TryGetStore("OpenSim", "Materials")`,
        // UuidGatherer.cs 717), so a gather that took any `Materials` array it
        // met would carry the decoy's ask and its member here.
        for (field, id) in [("norm_map", norm_map), ("spec_map", spec_map)] {
            assert!(
                asked.contains(&id.to_string()),
                "the {field} id was not asked for: {asked:?}"
            );
            assert!(
                recorded_assets.contains(&id),
                "the recording names no `assets/` member for the {field} id"
            );
        }
        assert!(
            !asked.contains(&decoy.to_string()),
            "the decoy store was gathered: {asked:?}"
        );
        // The document the gather read is the part's own and carries both
        // stores and all three ids, so the decoy's absence above is a fact about
        // the walk and not about a document that never held it.
        let document = seeded
            .iter()
            .find_map(|prim| prim["dyn_attrs_xml"].as_str())
            .expect("the fixture records the placed prim's DynAttrs document");
        for (what, needle) in [
            ("the decoy store", assets["decoy_store"].as_str().unwrap()),
            ("the decoy id", &decoy.to_string()),
            ("the normal map id", &norm_map.to_string()),
            ("the specular map id", &spec_map.to_string()),
        ] {
            assert!(
                document.contains(needle),
                "the recorded DynAttrs document does not carry {what} \
                 ({needle}): {document}"
            );
        }

        // The bodies the writer is asked for: the fetched bytes for an
        // `assets/` member and the empty body the other recorded saves' replay
        // supplies, so a member whose id the source answered with null is the
        // one recorded missing.
        let bodies: std::collections::HashMap<Uuid, Vec<u8>> = members
            .iter()
            .map(|member| (member.id, member.data.clone()))
            .collect();
        let body_of = |member: &SaveMember| match asset_member_id(&member.path) {
            Some(id) => bodies.get(&id).cloned(),
            None => Some(Vec::new()),
        };

        for case in assets["saves"].as_array().unwrap() {
            let name = case["name"].as_str().unwrap();
            let at = |what: &str| format!("assets {name}: {what}");
            assert!(
                case["thrown"].is_null(),
                "{}: the pin threw {}",
                at("result"),
                case["thrown"]
            );
            assert_eq!(case["exists"].as_bool(), Some(true), "{}", at("archive"));

            let args: Vec<&str> = case["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap())
                .collect();
            let options = match parse_save_oar(&args) {
                SaveOarParse::Ready(options) => options,
                SaveOarParse::Option { message, notices } => {
                    panic!(
                        "{}: the line did not parse: {message} {notices:?}",
                        at("parse")
                    )
                }
            };
            assert_eq!(
                options.path,
                case["written"].as_str().unwrap(),
                "{}",
                at("path")
            );

            // `--noassets` gathers nothing, so its replay passes the empty
            // list; the assets save passes the naming list, which carries the
            // type the pin names each member by.
            let with_assets = !options.no_assets;
            let mut out = Vec::new();
            let report = save_oar(
                &mut out,
                &options,
                std::slice::from_ref(&scene),
                stamp,
                if with_assets { &naming } else { &[] },
                body_of,
            )
            .unwrap();
            if with_assets {
                assert_eq!(
                    report.assets_missing,
                    vec![missing],
                    "{}",
                    at("assets_missing")
                );
            } else {
                assert!(report.assets_missing.is_empty(), "{}", at("assets_missing"));
            }

            let expected: Vec<String> = case["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|member| member["path"].as_str().unwrap().to_owned())
                .collect();
            let planned: Vec<&str> = report
                .plan
                .iter()
                .map(|member| member.path.as_str())
                .collect();
            // The plan carries every gathered id's member, the missing one
            // among them: the gather named it, the body source answered no
            // bytes, and the writer skips it — `assets_missing` names it. The
            // archive holds what was written, and that is the recording's.
            // The plan's `assets/` names are the recording's wherever it has
            // one: a gathered id the pin wrote a member for must plan exactly
            // that name, and the only gathered id without a recorded member is
            // the null-answered one, whose name the pin never wrote and so the
            // gatherer's rule supplies alone.
            let split = expected
                .iter()
                .position(|path| path.starts_with("assets/"))
                .unwrap_or(expected.len());
            let mut plan_expected: Vec<String> = expected[..split].to_vec();
            if with_assets {
                for (id, type_code) in &naming {
                    let name = crate::oar::save_assets::asset_member_path(*id, *type_code).0;
                    let recorded = expected[split..]
                        .iter()
                        .find(|path| crate::oar::save_assets::asset_member_id(path) == Some(*id));
                    match recorded {
                        Some(recorded) => {
                            assert_eq!(&name, recorded, "the planned name for {id}");
                        }
                        None => assert_eq!(
                            *id, missing,
                            "a gathered id the recording never named: {id}"
                        ),
                    }
                    plan_expected.push(name);
                }
            }
            let plan_expected: Vec<&str> = plan_expected.iter().map(String::as_str).collect();
            assert_eq!(planned, plan_expected, "{}", at("member plan"));
            let written: Vec<&str> = report
                .written
                .iter()
                .map(|member| member.path.as_str())
                .collect();
            assert_eq!(written, expected, "{}", at("written members"));

            let mut raw = Vec::new();
            flate2::read::MultiGzDecoder::new(out.as_slice())
                .read_to_end(&mut raw)
                .unwrap_or_else(|error| panic!("{}: inflate: {error}", at("archive")));
            let in_archive = tar_members(&raw);
            let names: Vec<String> = in_archive
                .iter()
                .map(|(member, _)| member.clone())
                .collect();
            assert_eq!(names, expected, "{}", at("archive members"));

            let recorded = case["members"].as_array().unwrap();
            let control = recorded
                .iter()
                .find(|member| member["path"].as_str() == Some(CONTROL_FILE_PATH))
                .unwrap_or_else(|| panic!("{}", at("control member")));
            assert_eq!(
                report.control_file,
                control["control"].as_str().unwrap(),
                "{}",
                at("control file")
            );

            // Every `assets/` member the recording carries: the size and the
            // digest of the bytes this archive holds for it. The name lists
            // above already fixed the archive's `assets/` members to exactly
            // these, so comparing each recorded digest against the archive's
            // bytes compares both directions.
            for member in recorded {
                let Some(digest) = member["digest"].as_str() else {
                    continue;
                };
                let path = member["path"].as_str().unwrap();
                let (_, body) = in_archive
                    .iter()
                    .find(|(name, _)| name == path)
                    .unwrap_or_else(|| panic!("{}: {path} is not in the archive", at("member")));
                assert_eq!(
                    body.len() as u64,
                    member["size"].as_u64().unwrap(),
                    "{}: {path} size",
                    at("member")
                );
                assert_eq!(
                    format!("{:x}", Sha256::digest(body)),
                    digest,
                    "{}: {path} digest",
                    at("member")
                );
            }
        }
    }

    /// The three saves of the `region_assets` group replayed: the same seeded
    /// scene Q679's group leaves — the two prims, rebuilt from that group's
    /// recording, names, positions and `DynAttrs` documents included — with
    /// the region block's inputs read from this group's own recording, and
    /// every id the block adds gathered through [`gather_region_assets`]
    /// before the fetch and the writer run. Three cases: `region-defaults`
    /// over the scene before the change, where every input sits at its
    /// default, the block adds nothing and the asked list is the Q679 asset
    /// baseline itself; `region-differ` after `TerrainTexture1`,
    /// `TerrainTexture3`, `TerrainPBR2`, the region environment and parcel
    /// A's environment and `MediaID` are set; and `region-differ-noassets`,
    /// which witnesses that the block is not inside `SaveAssets` — the pin
    /// still fetches the PBR id through the block's own `GatherAll`
    /// (`ArchiveWriteRequest.cs` 326) and records that one ask, while the
    /// archive carries no `assets/` member at all.
    ///
    /// The comparison is the recording's, in order: the whole asked list per
    /// case — the gather phase's asks first, then the fetch phase's, which is
    /// the gather order itself, the pin's dictionary enumeration — the member
    /// plan, the written names, the tar names, the control file and every
    /// recorded size and SHA-256. The port's `ViewerEnvironment::gather_assets`
    /// is compared against the pin's direct `GatherAssets` observation of each
    /// document, entry for entry. The recording's witnesses are asserted by
    /// name: the default bloom — a `UuidGatherer.ToSkip` literal — is asked
    /// for and gathered once despite both sky frames defaulting it, the
    /// fetched PBR id is the gather phase's first and only ask and its member
    /// is named by the type the service answered (`_material.xml`), the nil
    /// `transparent_texture` of the parcel environment is skipped, and the
    /// differ case's asked order is the pin's insertion order and not a
    /// sorted one.
    #[test]
    fn the_recorded_region_asset_saves_are_what_the_port_writes() {
        use crate::oar::save_assets::{
            AssetData, OS_MATERIAL, SOUND, TEXTURE, UuidGatherer, asset_member_id,
            asset_member_path, asset_naming, request_assets,
        };
        use crate::oar::{ParcelAssets, RegionAssets, gather_region_assets};
        use sha2::{Digest as _, Sha256};

        let document = save_fixture();
        let stamp = document["stamp"].as_str().unwrap().parse::<i64>().unwrap();
        let region = &document["region_assets"];
        let assets = &document["assets"];
        assert!(
            region["change_error"].is_null(),
            "the oracle could not change the region: {}",
            region["change_error"]
        );
        assert!(
            region["region_environment"]["error"].is_null(),
            "the pin's FromOSDString answered null for the region document: {}",
            region["region_environment"]["error"]
        );
        assert!(
            region["parcel_environment"]["error"].is_null(),
            "the pin's FromOSDString answered null for the parcel document: {}",
            region["parcel_environment"]["error"]
        );

        // The two environments through the store's own load path, the one the
        // pin's `FromOSDString` ran.
        let region_env = crate::ViewerEnvironment::from_osd_string(
            region["region_environment"]["document"].as_str().unwrap(),
        )
        .expect("the recorded region environment parses");
        let parcel_env = crate::ViewerEnvironment::from_osd_string(
            region["parcel_environment"]["document"].as_str().unwrap(),
        )
        .expect("the recorded parcel environment parses");

        // The direct observation: the port's `gather_assets` over each
        // document enumerates exactly what the pin's own `GatherAssets`
        // wrote, in the pin's order, every entry a texture — the environment
        // path consults no skip list and fails no id.
        let bloom = crate::SkyData::default().bloom_id;
        for (what, environment, recorded) in [
            (
                "region",
                &region_env,
                region["region_environment"]["gathered"].as_array().unwrap(),
            ),
            (
                "parcel",
                &parcel_env,
                region["parcel_environment"]["gathered"].as_array().unwrap(),
            ),
        ] {
            let mut gatherer = UuidGatherer::new();
            environment.gather_assets(&mut gatherer);
            let observed: Vec<(String, i8)> = gatherer
                .gathered()
                .iter()
                .map(|(id, type_code)| (id.to_string(), *type_code))
                .collect();
            let expected: Vec<(String, i8)> = recorded
                .iter()
                .map(|entry| {
                    (
                        entry["id"].as_str().unwrap().to_owned(),
                        entry["type"].as_i64().unwrap() as i8,
                    )
                })
                .collect();
            assert_eq!(observed, expected, "the {what} environment's gather");
            assert!(
                observed.iter().all(|(_, type_code)| *type_code == TEXTURE),
                "the {what} environment gathered a non-texture id"
            );
        }
        // The default bloom is one of the gatherer's `ToSkip` literals and
        // both sky frames leave it at the default: `Util.AddToGatheredIds`
        // checks nothing but zero, so the pin gathered it — once, at the
        // first sky frame's position, the dictionary holding one entry. The
        // parcel environment's `transparent_texture` is nil and was skipped:
        // its observation is the water frame's one id alone.
        let region_gathered: Vec<String> = region["region_environment"]["gathered"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| entry["id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            region_gathered
                .iter()
                .filter(|id| *id == &bloom.to_string())
                .count(),
            1,
            "the default bloom is gathered once, not once per sky frame"
        );
        assert_eq!(
            region["parcel_environment"]["gathered"]
                .as_array()
                .unwrap()
                .len(),
            1,
            "the parcel environment gathered one id"
        );

        // The seeded scene: the two prims of Q679's group, rebuilt from that
        // group's recording — this group's `seeded` list carries the ids and
        // types the scripted service answers, not the parts' shapes. The
        // defaults case's two `objects/` members below prove the scene still
        // holds exactly these two when the region group ran.
        let mut scene = recorded_region(&document["scene"]);
        scene.parcels = document["parcels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|parcel| Uuid::parse_str(parcel.as_str().unwrap()).unwrap())
            .collect();
        let mut groups = Vec::new();
        for prim in assets["seeded"].as_array().unwrap() {
            let position = prim["position"].as_array().unwrap();
            let component = |index: usize| position[index].as_f64().unwrap() as f32;
            scene.objects.push(SaveObject {
                name: prim["name"].as_str().unwrap().to_owned(),
                id: Uuid::parse_str(prim["id"].as_str().unwrap()).unwrap(),
                position: [component(0), component(1), component(2)],
            });
            let mut part = crate::xml::blank_part();
            let seeded_texture = Uuid::parse_str(prim["texture"].as_str().unwrap()).unwrap();
            if !seeded_texture.is_nil() {
                part.shape.texture = ferroan_types::TextureEntry::new(seeded_texture).to_bytes();
            }
            let seeded_sound = Uuid::parse_str(prim["sound"].as_str().unwrap()).unwrap();
            if !seeded_sound.is_nil() {
                part.sound = seeded_sound;
            }
            let seeded_collision =
                Uuid::parse_str(prim["collision_sound"].as_str().unwrap()).unwrap();
            if !seeded_collision.is_nil() {
                part.collision_sound = seeded_collision;
            }
            match prim["dyn_attrs_xml"].as_str() {
                Some(text) => {
                    part.dyn_attrs =
                        Some(crate::payloads::parse_dyn_attrs(text).unwrap_or_else(|()| {
                            panic!("the recorded DynAttrs did not parse: {text}")
                        }));
                }
                None => assert!(
                    prim["dyn_attrs_xml"].is_null(),
                    "the fixture's DynAttrs document is neither text nor null"
                ),
            }
            groups.push(crate::objects::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            });
        }

        // The bytes the oracle's scripted service seeds, the same four ids
        // and literals Q679's service used and this row's eight, in the
        // recording's own `seeded` order — the table is required to equal
        // that list below, and the digest comparisons bind the literals to
        // the recording: a table that drifted from the oracle cannot answer
        // the bytes the members' digests name. Every id the recording does
        // not list here the service seeded with nothing, so the block's
        // not-found paths are recorded rather than described.
        let seeded_table: Vec<(Uuid, i8, Vec<u8>)> = [
            (
                "aaaaaaaa-0000-4000-8000-0000000000a1",
                TEXTURE,
                "texture-bytes",
            ),
            ("aaaaaaaa-0000-4000-8000-0000000000a2", SOUND, "sound-bytes"),
            (
                "aaaaaaaa-0000-4000-8000-0000000000a4",
                TEXTURE,
                "norm-map-bytes",
            ),
            (
                "aaaaaaaa-0000-4000-8000-0000000000a5",
                TEXTURE,
                "spec-map-bytes",
            ),
            (
                "68000001-0000-4000-8000-000000000001",
                TEXTURE,
                "terrain-texture-one",
            ),
            (
                "68000002-0000-4000-8000-000000000002",
                OS_MATERIAL,
                "terrain-pbr-two",
            ),
            (
                "68000010-0000-4000-8000-000000000010",
                TEXTURE,
                "env-water-normal",
            ),
            (
                "68000012-0000-4000-8000-000000000012",
                TEXTURE,
                "env-zsky-cloud",
            ),
            (
                "68000016-0000-4000-8000-000000000016",
                TEXTURE,
                "env-zsky-sun",
            ),
            (
                "68000017-0000-4000-8000-000000000017",
                TEXTURE,
                "env-bsky-cloud",
            ),
            (
                "68000020-0000-4000-8000-000000000020",
                TEXTURE,
                "env-parcel-normal",
            ),
            (
                "68000021-0000-4000-8000-000000000021",
                TEXTURE,
                "parcel-media",
            ),
        ]
        .iter()
        .map(|(id, type_code, bytes)| {
            (
                Uuid::parse_str(id).unwrap(),
                *type_code,
                bytes.as_bytes().to_vec(),
            )
        })
        .collect();
        let table_seeded: Vec<(String, i8)> = seeded_table
            .iter()
            .map(|(id, type_code, _)| (id.to_string(), *type_code))
            .collect();
        let recorded_seeded: Vec<(String, i8)> = region["seeded"]
            .as_array()
            .unwrap()
            .iter()
            .map(|entry| {
                (
                    entry["id"].as_str().unwrap().to_owned(),
                    entry["type"].as_i64().unwrap() as i8,
                )
            })
            .collect();
        assert_eq!(table_seeded, recorded_seeded, "the seeded table");
        let pbr = seeded_table
            .iter()
            .find(|(_, type_code, _)| *type_code == OS_MATERIAL)
            .expect("the table seeds one OSMaterial")
            .0;
        let missing_id = Uuid::parse_str(assets["missing"].as_str().unwrap()).unwrap();

        // The region's own inputs, read from the recording: the settings the
        // pin held before the change and after it.
        let ids = |block: &serde_json::Value, field: &str| -> [Uuid; 4] {
            block[field]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| Uuid::parse_str(id.as_str().unwrap()).unwrap())
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        };
        let before_textures = ids(&region["settings_before"], "terrain_textures");
        let before_pbr = ids(&region["settings_before"], "terrain_pbr");
        let changed_textures = ids(&region["settings"], "terrain_textures");
        let changed_pbr = ids(&region["settings"], "terrain_pbr");
        let added_textures: Vec<Uuid> = changed_textures
            .iter()
            .filter(|id| !before_textures.contains(id))
            .copied()
            .collect();

        // The parcels the change left, in the recording's order, which is the
        // scene's own: parcel A carries the environment and the media id, and
        // parcel B stays at both defaults. The defaults case runs before the
        // change, where the recording's asked list — no environment id and no
        // media id in it — proves parcel A carried neither.
        let after_ids: Vec<String> = region["parcels_after"]
            .as_array()
            .unwrap()
            .iter()
            .map(|parcel| parcel["global_id"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            after_ids,
            scene
                .parcels
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            "the recording's parcels are the scene's, in order"
        );
        let changed_parcels: Vec<ParcelAssets> = region["parcels_after"]
            .as_array()
            .unwrap()
            .iter()
            .map(|parcel| ParcelAssets {
                environment: parcel["environment_set"]
                    .as_bool()
                    .unwrap()
                    .then_some(&parcel_env),
                media_id: Uuid::parse_str(parcel["media_id"].as_str().unwrap()).unwrap(),
            })
            .collect();
        let default_parcels: Vec<ParcelAssets> = scene
            .parcels
            .iter()
            .map(|_| ParcelAssets {
                environment: None,
                media_id: Uuid::nil(),
            })
            .collect();

        let cases: [(&str, &serde_json::Value, bool); 3] = [
            ("region-defaults", &region["defaults"], false),
            ("region-differ", &region["differ"], true),
            ("region-differ-noassets", &region["differ_noassets"], true),
        ];
        for (name, case, changed) in cases {
            let at = |what: &str| format!("region assets {name}: {what}");
            assert!(
                case["thrown"].is_null(),
                "{}: the pin threw {}",
                at("result"),
                case["thrown"]
            );
            assert_eq!(case["exists"].as_bool(), Some(true), "{}", at("archive"));
            assert_eq!(case["name"].as_str().unwrap(), name, "{}", at("name"));

            let args: Vec<&str> = case["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap())
                .collect();
            let options = match parse_save_oar(&args) {
                SaveOarParse::Ready(options) => options,
                SaveOarParse::Option { message, notices } => {
                    panic!(
                        "{}: the line did not parse: {message} {notices:?}",
                        at("parse")
                    )
                }
            };
            assert_eq!(
                options.path,
                case["written"].as_str().unwrap(),
                "{}",
                at("path")
            );

            // One gather per save, as the pin runs one `ArchiveWriteRequest`
            // per console line: the walk under its own `SaveAssets` gate
            // (256), then the region block under neither gate, then — when
            // `SaveAssets` holds — the fetch. The asked list spans the
            // block's own `GatherAll` ask and the fetch phase's, in that
            // order.
            let mut asked: Vec<String> = Vec::new();
            let mut source = |queried: Uuid| {
                asked.push(queried.to_string());
                seeded_table
                    .iter()
                    .find(|(id, _, _)| *id == queried)
                    .map(|(_, type_code, data)| AssetData {
                        type_code: *type_code,
                        data: data.clone(),
                    })
            };
            let with_assets = !options.no_assets;
            let mut gatherer = UuidGatherer::new();
            if with_assets {
                for group in &groups {
                    gatherer.add_for_scene_object(group);
                }
            }
            let inputs = RegionAssets {
                terrain_textures: if changed {
                    changed_textures
                } else {
                    before_textures
                },
                terrain_pbr: if changed { changed_pbr } else { before_pbr },
                region_environment: changed.then_some(&region_env),
                parcels: if changed {
                    &changed_parcels
                } else {
                    &default_parcels
                },
            };
            gather_region_assets(&mut gatherer, &mut source, &inputs);
            let gathered = gatherer.gathered().to_vec();
            let gathered_ids: Vec<String> = gathered.iter().map(|(id, _)| id.to_string()).collect();

            // The recording's member ids and the gathered ids the recording
            // never named: the fetch's not-found set, which the writer skips
            // and `assets_missing` carries.
            let recorded_member_ids: Vec<Uuid> = case["members"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|member| asset_member_id(member["path"].as_str().unwrap()))
                .collect();
            let expected_missing: Vec<Uuid> = gathered
                .iter()
                .map(|(id, _)| *id)
                .filter(|id| !recorded_member_ids.contains(id))
                .collect();

            let mut naming = Vec::new();
            let mut bodies = std::collections::HashMap::new();
            if with_assets {
                let (members, write) =
                    request_assets(&gathered, gatherer.failed_count() as u64, &mut source)
                        .expect("the region block's gather is under every cap");
                // The fetch phase asks every gathered id in gather order —
                // the pin's dictionary enumeration — after the gather phase's
                // own asks.
                assert_eq!(
                    &asked[if changed { 1 } else { 0 }..],
                    &gathered_ids[..],
                    "{}",
                    at("the fetch order is the gather order")
                );
                assert_eq!(write.found, recorded_member_ids, "{}", at("found ids"));
                assert_eq!(write.not_found, expected_missing, "{}", at("not found"));
                naming = asset_naming(&gathered, &members);
                bodies = members
                    .iter()
                    .map(|member| (member.id, member.data.clone()))
                    .collect();
            }

            let recorded_asked: Vec<String> = case["asked"]
                .as_array()
                .unwrap()
                .iter()
                .map(|id| id.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(asked, recorded_asked, "{}", at("asked order"));
            if name == "region-defaults" {
                // The block added nothing over the default scene: the asked
                // list is the Q679 asset baseline itself.
                let baseline: Vec<String> = assets["asked"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| id.as_str().unwrap().to_owned())
                    .collect();
                assert_eq!(recorded_asked, baseline, "{}", at("the baseline"));
            }
            if !with_assets {
                // The block is not inside `SaveAssets`: the noassets save ran
                // the block's `GatherAll` and nothing else asked.
                assert_eq!(
                    asked,
                    vec![pbr.to_string()],
                    "{}",
                    at("the gather-phase ask is the whole list")
                );
            }
            if changed && with_assets {
                assert_eq!(
                    recorded_asked.first().map(String::as_str),
                    Some(pbr.to_string().as_str()),
                    "{}: the block's GatherAll asks the PBR id first",
                    at("asked")
                );
                assert!(
                    recorded_asked.contains(&bloom.to_string()),
                    "{}: the ToSkip-literal bloom was not asked for",
                    at("bloom")
                );
                let mut sorted = recorded_asked.clone();
                sorted.sort();
                assert_ne!(
                    sorted,
                    recorded_asked,
                    "{}: the order is the pin's insertion order, not a sorted one",
                    at("asked")
                );
                assert!(
                    expected_missing.contains(&missing_id),
                    "{}: the collision id the service answers null for is missing",
                    at("missing")
                );
                assert!(
                    expected_missing.contains(&bloom),
                    "{}: the never-seeded bloom is missing",
                    at("missing")
                );
                for id in &added_textures {
                    let seeded = seeded_table.iter().any(|(seeded_id, _, _)| seeded_id == id);
                    if seeded {
                        assert!(
                            recorded_member_ids.contains(id),
                            "{}: the seeded terrain texture {id} has no member",
                            at("terrain")
                        );
                    } else {
                        assert!(
                            expected_missing.contains(id),
                            "{}: the unseeded terrain texture {id} is missing",
                            at("terrain")
                        );
                    }
                }
                let pbr_member = case["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|member| asset_member_id(member["path"].as_str().unwrap()) == Some(pbr))
                    .expect("the recording names the PBR id's member");
                assert!(
                    pbr_member["path"]
                        .as_str()
                        .unwrap()
                        .ends_with("_material.xml"),
                    "{}: the PBR member is not named by the type the service answered",
                    at("pbr member")
                );
                let (_, pbr_type) = naming
                    .iter()
                    .find(|(id, _)| *id == pbr)
                    .expect("the naming carries the PBR id");
                assert_eq!(
                    *pbr_type,
                    OS_MATERIAL,
                    "{}: the port named the PBR member by another type",
                    at("pbr naming")
                );
            }

            let body_of = |member: &SaveMember| match asset_member_id(&member.path) {
                Some(id) => bodies.get(&id).cloned(),
                None => Some(Vec::new()),
            };
            let mut out = Vec::new();
            let report = save_oar(
                &mut out,
                &options,
                std::slice::from_ref(&scene),
                stamp,
                if with_assets { &naming } else { &[] },
                body_of,
            )
            .unwrap();
            if with_assets {
                assert_eq!(
                    report.assets_missing,
                    expected_missing,
                    "{}",
                    at("assets_missing")
                );
            } else {
                assert!(report.assets_missing.is_empty(), "{}", at("assets_missing"));
            }

            let expected: Vec<String> = case["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|member| member["path"].as_str().unwrap().to_owned())
                .collect();
            let planned: Vec<&str> = report
                .plan
                .iter()
                .map(|member| member.path.as_str())
                .collect();
            // The plan carries every gathered id's member, the missing ones
            // among them; the archive holds what was written, and that is the
            // recording's. A planned name the recording carries must be the
            // recording's, and a gathered id the recording never named must
            // be one the fetch answered null for.
            let split = expected
                .iter()
                .position(|path| path.starts_with("assets/"))
                .unwrap_or(expected.len());
            let mut plan_expected: Vec<String> = expected[..split].to_vec();
            if with_assets {
                for (id, type_code) in &naming {
                    let name = asset_member_path(*id, *type_code).0;
                    let recorded = expected[split..]
                        .iter()
                        .find(|path| asset_member_id(path) == Some(*id));
                    match recorded {
                        Some(recorded) => {
                            assert_eq!(&name, recorded, "the planned name for {id}");
                        }
                        None => assert!(
                            expected_missing.contains(id),
                            "a gathered id the recording never named: {id}"
                        ),
                    }
                    plan_expected.push(name);
                }
            }
            let plan_expected: Vec<&str> = plan_expected.iter().map(String::as_str).collect();
            assert_eq!(planned, plan_expected, "{}", at("member plan"));
            let written: Vec<&str> = report
                .written
                .iter()
                .map(|member| member.path.as_str())
                .collect();
            assert_eq!(written, expected, "{}", at("written members"));

            let mut raw = Vec::new();
            flate2::read::MultiGzDecoder::new(out.as_slice())
                .read_to_end(&mut raw)
                .unwrap_or_else(|error| panic!("{}: inflate: {error}", at("archive")));
            let in_archive = tar_members(&raw);
            let names: Vec<String> = in_archive
                .iter()
                .map(|(member, _)| member.clone())
                .collect();
            assert_eq!(names, expected, "{}", at("archive members"));

            let recorded = case["members"].as_array().unwrap();
            let control = recorded
                .iter()
                .find(|member| member["path"].as_str() == Some(CONTROL_FILE_PATH))
                .unwrap_or_else(|| panic!("{}", at("control member")));
            assert_eq!(
                report.control_file,
                control["control"].as_str().unwrap(),
                "{}",
                at("control file")
            );

            for member in recorded {
                let Some(digest) = member["digest"].as_str() else {
                    continue;
                };
                let path = member["path"].as_str().unwrap();
                let (_, body) = in_archive
                    .iter()
                    .find(|(name, _)| name == path)
                    .unwrap_or_else(|| panic!("{}: {path} is not in the archive", at("member")));
                assert_eq!(
                    body.len() as u64,
                    member["size"].as_u64().unwrap(),
                    "{}: {path} size",
                    at("member")
                );
                assert_eq!(
                    format!("{:x}", Sha256::digest(body)),
                    digest,
                    "{}: {path} digest",
                    at("member")
                );
            }
        }
    }

    /// The grammar the seven recorded console lines never use, recorded twice
    /// per line: through the pin's own `NDesk.Options` parse over the handler's
    /// registrations copied verbatim, and through `HandleSaveOarConsoleCommand`
    /// itself. [`parse_save_oar`] must answer what the parse answered — the
    /// positional list resolves the path, the delegate dictionary fills the
    /// option fields key by key, and the console text is each notice plus the
    /// platform's line feed — and the command must have written what the
    /// positional list resolved to, whatever that name looks like.
    #[test]
    fn the_recorded_grammar_cases_are_what_the_parser_answers() {
        let document = save_fixture();
        let cases = document["grammar"].as_array().unwrap();
        assert_eq!(cases.len(), 19, "the fixture's grammar cases");

        // Each notice is one `Console.WriteLine` of the literal, and
        // `WriteLine` appends the platform's line feed; the oracle runs on
        // Linux, which is what the recorded console text carries.
        let console_of = |notices: &[String]| -> String {
            let mut console = String::new();
            for notice in notices {
                console.push_str(notice);
                console.push('\n');
            }
            console
        };

        for case in cases {
            let name = case["name"].as_str().unwrap();
            let at = |what: &str| format!("{name}: {what}");
            let args: Vec<&str> = case["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap())
                .collect();
            let parse = &case["parse"];
            let command = &case["command"];

            match parse["thrown"].as_str() {
                None => {
                    assert!(
                        command["thrown"].is_null(),
                        "{}: the command threw {}",
                        at("command"),
                        command["thrown"]
                    );
                    let main_params: Vec<&str> = parse["main_params"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|piece| piece.as_str().unwrap())
                        .collect();
                    // `ArchiverModule.cs` 292–296: the third piece is the path
                    // and the default name is what only two pieces leave.
                    let derived = if main_params.len() > 2 {
                        main_params[2]
                    } else {
                        "region.oar"
                    };
                    let options = match parse_save_oar(&args) {
                        SaveOarParse::Ready(options) => options,
                        SaveOarParse::Option { message, notices } => {
                            panic!(
                                "{}: the line did not parse: {message} {notices:?}",
                                at("parse")
                            )
                        }
                    };
                    assert_eq!(options.path, derived, "{}", at("path"));
                    // The command wrote what the parse resolved, in a directory
                    // of its own, whatever the resolved name looks like.
                    assert!(
                        command["exists"].as_bool().unwrap(),
                        "{}: the command wrote nothing",
                        at("command")
                    );
                    assert_eq!(
                        command["written"].as_str().unwrap(),
                        derived,
                        "{}",
                        at("written")
                    );

                    // The delegate dictionary, key by key: a recorded value is
                    // the field the parser fills, and an absent key — or a null
                    // one, which a `-` suffix on a value option leaves — is the
                    // field's `None`.
                    let recorded = parse["options"].as_object().unwrap();
                    match recorded.get("home") {
                        Some(value) => {
                            assert_eq!(options.home.as_deref(), value.as_str(), "{}", at("home"))
                        }
                        None => assert_eq!(options.home, None, "{}", at("home")),
                    }
                    match recorded.get("checkPermissions") {
                        Some(value) => assert_eq!(
                            options.check_permissions.as_deref(),
                            value.as_str(),
                            "{}",
                            at("checkPermissions")
                        ),
                        None => {
                            assert_eq!(
                                options.check_permissions,
                                None,
                                "{}",
                                at("checkPermissions")
                            )
                        }
                    }
                    // `wipe-owners` is the one flag whose field keeps both halves
                    // of the dictionary's answer, because the pin's eleven reads of
                    // it are all `ContainsKey` and none reads the value: an absent
                    // key is `None` and a present one is `Some` of what the handler
                    // stored. `--publish-` stores `false` there, which is the state
                    // the grammar case `publish-minus` records, so a parser that
                    // collapsed that form to an absent key goes red on it.
                    match recorded.get("wipe-owners") {
                        Some(value) => {
                            let was = value.as_bool();
                            assert!(
                                was.is_some(),
                                "{name}: the pin stored a non-boolean wipe-owners"
                            );
                            assert_eq!(options.wipe_owners, was, "{name}: wipe-owners");
                        }
                        None => {
                            assert_eq!(options.wipe_owners, None, "{name}: wipe-owners")
                        }
                    }
                    // The other two flags are read by `ArchiveWriteRequest.cs` 136
                    // and 140 as `ContainsKey(key) && (bool)options[key]`, presence
                    // and value together, which a plain `bool` already carries: an
                    // absent key and a `-` suffix both leave them false.
                    for (key, filled) in [("noassets", options.no_assets), ("all", options.all)] {
                        match recorded.get(key).and_then(|value| value.as_bool()) {
                            Some(was) => assert_eq!(filled, was, "{name}: {key}"),
                            None => assert!(!filled, "{name}: {key}"),
                        }
                    }
                    assert_eq!(
                        command["console"].as_str().unwrap(),
                        console_of(&options.notices),
                        "{}",
                        at("console")
                    );
                    assert_eq!(
                        parse["console"].as_str().unwrap(),
                        command["console"].as_str().unwrap(),
                        "{}",
                        at("parse console")
                    );
                }
                Some(thrown) => {
                    assert!(
                        thrown.starts_with("NDesk.Options.OptionException: "),
                        "{}: {thrown}",
                        at("thrown")
                    );
                    assert_eq!(
                        command["thrown"].as_str().unwrap(),
                        thrown,
                        "{}: the command threw something else",
                        at("command")
                    );
                    assert!(
                        !command["exists"].as_bool().unwrap(),
                        "{}: the command wrote {} past the exception",
                        at("command"),
                        command["written"]
                    );
                    let expected = thrown.split_once(": ").unwrap().1;
                    match parse_save_oar(&args) {
                        SaveOarParse::Option { message, notices } => {
                            assert_eq!(message, expected, "{}", at("message"));
                            assert_eq!(
                                command["console"].as_str().unwrap(),
                                console_of(&notices),
                                "{}",
                                at("console")
                            );
                        }
                        SaveOarParse::Ready(options) => {
                            panic!("{}: expected {thrown}, got {options:?}", at("parse"))
                        }
                    }
                }
            }
        }
    }

    /// The recorded control files, each one rebuilt from the scenes its case
    /// lists and compared byte for byte, together with the subdirectory
    /// `CalcSceneLocations` gave each of them.
    #[test]
    fn the_recorded_control_files_are_what_the_port_writes() {
        let document = save_fixture();
        let stamp = document["stamp"].as_str().unwrap().parse::<i64>().unwrap();
        let cases = document["controls"].as_array().unwrap();
        assert_eq!(cases.len(), 6, "the fixture's control cases");
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let at = |what: &str| format!("{name}: {what}");
            let scenes = case["scenes"].as_array().unwrap();
            let regions: Vec<SaveRegion> = scenes.iter().map(recorded_region).collect();
            let mut group = ScenesGroup::new();
            for region in &regions {
                group.add_scene(region);
            }
            group.calc_scene_locations();
            for (region, recorded) in regions.iter().zip(scenes) {
                assert_eq!(
                    group.region_dir(region.id),
                    recorded["dir"].as_str(),
                    "{}",
                    at("region directory")
                );
            }
            // `CreateControlFile` reads the root scene only in the
            // single-region form, and the empty case had no scene to take one
            // from, so the oracle passed a placeholder there. The recorded text
            // is what decides: it carries no `<id>` and no `<region_info>`.
            let root = regions.first().cloned().unwrap_or_else(|| SaveRegion {
                id: Uuid::nil(),
                name: "Root".to_owned(),
                loc_x: 0,
                loc_y: 0,
                size_x: 256,
                size_y: 256,
                parcels: Vec::new(),
                objects: Vec::new(),
            });
            let text = create_control_file(
                &group,
                &root,
                case["multi_region"].as_bool().unwrap(),
                case["save_assets"].as_bool().unwrap(),
                stamp,
            )
            .unwrap();
            assert_eq!(
                text,
                case["control"].as_str().unwrap(),
                "{}",
                at("control file")
            );
        }
    }

    /// The member names the pinned `ArchiveConstants` built, over the fixed ids,
    /// names and positions the fixture lists: the tie that rounds to even, the
    /// negative zero that keeps its sign, a coordinate past the three-digit
    /// field, a name that is not ASCII and the empty name.
    #[test]
    fn the_recorded_member_names_are_what_the_port_builds() {
        let document = save_fixture();
        let cases = document["names"].as_array().unwrap();
        assert_eq!(cases.len(), 9, "the fixture's name cases");
        let mut objects = 0;
        for case in cases {
            match case["kind"].as_str().unwrap() {
                "object" => {
                    objects += 1;
                    let name = case["object_name"].as_str().unwrap();
                    let id = Uuid::parse_str(case["id"].as_str().unwrap()).unwrap();
                    let position = case["position"].as_array().unwrap();
                    let component = |index: usize| position[index].as_f64().unwrap() as f32;
                    let position = [component(0), component(1), component(2)];
                    assert_eq!(
                        object_filename(name, id, position),
                        case["filename"].as_str().unwrap(),
                        "{name:?} at {position:?}: filename"
                    );
                    assert_eq!(
                        object_path(name, id, position),
                        case["path"].as_str().unwrap(),
                        "{name:?} at {position:?}: path"
                    );
                }
                "landdata" => {
                    let id = Uuid::parse_str(case["id"].as_str().unwrap()).unwrap();
                    assert_eq!(
                        land_data_path(id),
                        case["path"].as_str().unwrap(),
                        "{id}: landdata path"
                    );
                }
                other => panic!("unknown name kind {other}"),
            }
        }
        assert_eq!(objects, 7, "the fixture's object names");
    }

    /// What the seven recorded console lines tell apart, so that agreeing with
    /// the fixture is not agreement with one behaviour seen seven times. Each
    /// clause the row names has its own case and its own answer: the default
    /// name, an explicit one, `-profile` warning and not setting the name,
    /// `--noassets` clearing `assets_included`, `--all` writing version 1.0 with
    /// the manifest under `regions/`, and `archive.xml` first in every archive.
    #[test]
    fn the_recorded_lines_tell_the_behaviours_apart() {
        let document = save_fixture();
        let cases = document["saves"].as_array().unwrap();
        let control_of = |case: &serde_json::Value| -> String {
            case["members"]
                .as_array()
                .unwrap()
                .iter()
                .find(|member| member["path"].as_str() == Some(CONTROL_FILE_PATH))
                .unwrap_or_else(|| panic!("{}: no control member", case["name"]))["control"]
                .as_str()
                .unwrap()
                .to_owned()
        };

        let names: Vec<&str> = cases
            .iter()
            .map(|case| case["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "default",
                "noassets",
                "explicit-path",
                "profile-warns",
                "publish-and-perm",
                "all",
                "with-prim",
            ],
            "the fixture's console cases"
        );

        // `save oar` with no path writes `region.oar`; an explicit third piece
        // writes that name; `-profile isle` consumes `isle` as its own value and
        // still writes the default.
        let written = |name: &str| -> String {
            cases
                .iter()
                .find(|case| case["name"].as_str() == Some(name))
                .unwrap_or_else(|| panic!("no {name} case"))["written"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(written("default"), "region.oar");
        assert_eq!(written("explicit-path"), "isle.oar");
        assert_eq!(written("profile-warns"), "region.oar");

        // `-profile` writes its warning and nothing else does.
        let console = |name: &str| -> String {
            cases
                .iter()
                .find(|case| case["name"].as_str() == Some(name))
                .unwrap_or_else(|| panic!("no {name} case"))["console"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        // The warning text is written out here rather than taken from
        // `save_console::PROFILE_WARN`, so the assertion compares the recording
        // against the line `ArchiverModule.cs` 281 writes and not against the
        // port's own copy of it. The string literal that line passes ends in one
        // line feed and `Console.WriteLine` appends the platform's, so the
        // console carries two; `notices` holds the literal alone, which is the
        // platform-independent half.
        assert_eq!(
            console("profile-warns"),
            "\n WARNING: -profile option is obsolete and it will not work. Use -home instead.\n\n"
        );
        for name in [
            "default",
            "noassets",
            "explicit-path",
            "publish-and-perm",
            "all",
            "with-prim",
        ] {
            assert_eq!(console(name), "", "{name}: console");
        }

        // `assets_included` follows `SaveAssets`, which `--noassets` clears.
        assert!(control_of(&cases[0]).contains("<assets_included>True</assets_included>"));
        for index in 1..cases.len() {
            assert!(
                control_of(&cases[index]).contains("<assets_included>False</assets_included>"),
                "{}: assets_included",
                names[index]
            );
        }

        // A single region is version 0.8 and `--all` is version 1.0 with the
        // manifest; the empty `<row />` and `<region />` placeholders are the
        // control cases' to show, and the `--all` save shows the `regions/`
        // prefix every member sits under.
        assert!(
            control_of(&cases[0]).contains("<archive major_version=\"0\" minor_version=\"8\">")
        );
        assert!(control_of(&cases[0]).contains("<region_info>"));
        assert!(!control_of(&cases[0]).contains("<regions"));
        let all = control_of(&cases[5]);
        assert!(all.contains("<archive major_version=\"1\" minor_version=\"0\">"));
        assert!(all.contains("<regions>"));
        assert!(!all.contains("<region_info>"));
        assert!(all.contains("<dir>1_1_SaveOar</dir>"));
        for case in cases
            .iter()
            .filter(|case| case["name"].as_str() != Some("all"))
        {
            assert!(
                case["members"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|member| !member["path"]
                        .as_str()
                        .unwrap_or_default()
                        .starts_with("regions/")),
                "{}: a non --all member is under regions/",
                case["name"]
            );
        }
    }

    /// The member layout the recorded archives hold: `archive.xml` first in
    /// every one, every member of the `--all` save under the region directory
    /// its manifest names, one member per parcel in the fixture's order, the
    /// `settings/` and `terrains/` members named after the region, and the one
    /// object member the name pattern allows.
    #[test]
    fn the_recorded_member_layout_is_the_one_the_row_names() {
        let document = save_fixture();
        let cases = document["saves"].as_array().unwrap();
        let members_of = |index: usize| -> Vec<String> {
            cases[index]["members"]
                .as_array()
                .unwrap()
                .iter()
                .map(|member| member["path"].as_str().unwrap().to_owned())
                .collect()
        };

        for (index, case) in cases.iter().enumerate() {
            let members = members_of(index);
            assert_eq!(
                members.first().map(String::as_str),
                Some(CONTROL_FILE_PATH),
                "{}: first member",
                case["name"]
            );
        }

        // The `--all` save's members all sit under the region directory.
        let all = members_of(5);
        assert!(
            all[1..]
                .iter()
                .all(|path| path.starts_with("regions/1_1_SaveOar/")),
            "{all:?}"
        );

        // The object member is the one `ArchiveConstants.CreateOarObjectPath`
        // builds for the part the pin's own helper placed, and it is the only
        // `objects/` member that save wrote.
        let object: Vec<String> = members_of(6)
            .iter()
            .filter(|path| path.starts_with("objects/"))
            .cloned()
            .collect();
        assert_eq!(
            object,
            vec!["objects/BoxPart1_000-000-000__00000000-0000-0000-0000-00000000000b.xml"]
        );

        // The two parcels are two `landdata/` members, in the fixture's order.
        let landdata: Vec<String> = members_of(0)
            .into_iter()
            .filter(|path| path.starts_with("landdata/"))
            .collect();
        assert_eq!(landdata.len(), 2, "{landdata:?}");
        for (path, parcel) in landdata.iter().zip(document["parcels"].as_array().unwrap()) {
            assert_eq!(
                path,
                &format!("landdata/{}.xml", parcel.as_str().unwrap()),
                "parcel order"
            );
        }

        // `settings/` and `terrains/` take their name from the region, which is
        // the only thing either name is a function of.
        let single = members_of(0);
        assert!(
            single.contains(&"settings/SaveOar.xml".to_owned()),
            "{single:?}"
        );
        assert!(
            single.contains(&"terrains/SaveOar.r32".to_owned()),
            "{single:?}"
        );
    }

    /// Every member name in a tar stream, in order, stopping at the trailer.
    fn tar_names(raw: &[u8]) -> Vec<String> {
        let mut names = Vec::new();
        let mut offset = 0usize;
        while offset + 512 <= raw.len() {
            let header = &raw[offset..offset + 512];
            if header.iter().all(|byte| *byte == 0) {
                break;
            }
            let end = header[..100]
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(100);
            let name = String::from_utf8_lossy(&header[..end]).into_owned();
            let size =
                usize::from_str_radix(std::str::from_utf8(&header[124..135]).unwrap().trim(), 8)
                    .unwrap();
            names.push(name);
            offset += 512 + size.div_ceil(512) * 512;
        }
        names
    }

    /// The archive's members as `(name, body)` pairs, the same walk `tar_names`
    /// does and keeping each body's bytes for the digest comparison.
    fn tar_members(raw: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut members = Vec::new();
        let mut offset = 0usize;
        while offset + 512 <= raw.len() {
            let header = &raw[offset..offset + 512];
            if header.iter().all(|byte| *byte == 0) {
                break;
            }
            let end = header[..100]
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(100);
            let name = String::from_utf8_lossy(&header[..end]).into_owned();
            let size =
                usize::from_str_radix(std::str::from_utf8(&header[124..135]).unwrap().trim(), 8)
                    .unwrap();
            let body = raw[offset + 512..offset + 512 + size].to_vec();
            members.push((name, body));
            offset += 512 + size.div_ceil(512) * 512;
        }
        members
    }

    fn options(no_assets: bool) -> SaveOarOptions {
        SaveOarOptions {
            path: "region.oar".to_owned(),
            home: None,
            no_assets,
            wipe_owners: None,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        }
    }

    fn asset_id(byte: u8) -> Uuid {
        Uuid::from_u128(u128::from(byte) * 0x0101_0101_0101_0101)
    }

    /// `ArchiveWriteRequest.Save` (168–200) writes every region's members
    /// first and the assets last, and `AssetsArchiver.WriteData` (127, 133)
    /// names an asset member at the top of the archive with no region
    /// directory in front of it.
    #[test]
    fn the_asset_members_come_last_and_take_no_region_prefix() {
        let west = region("11111111-1111-1111-1111-111111111111", "West", 0, 0, 256);
        let east = region("22222222-2222-2222-2222-222222222222", "East", 1, 0, 256);
        let mut group = ScenesGroup::new();
        group.add_scene(&west);
        group.add_scene(&east);
        group.calc_scene_locations();
        let assets = [
            (asset_id(0x11), crate::oar::save_assets::TEXTURE),
            (asset_id(0x22), crate::oar::save_assets::OBJECT),
        ];
        let plan = member_plan(&group, true, &assets).unwrap();
        let paths: Vec<&str> = plan.iter().map(|member| member.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "archive.xml",
                "regions/1_1_West/settings/West.xml",
                "regions/1_1_West/terrains/West.r32",
                "regions/2_1_East/settings/East.xml",
                "regions/2_1_East/terrains/East.r32",
                format!("assets/{}_texture.jp2", asset_id(0x11)).as_str(),
                format!("assets/{}_object.xml", asset_id(0x22)).as_str(),
            ]
        );
        let kinds: Vec<MemberKind> = plan.iter().map(|member| member.kind).collect();
        assert_eq!(
            kinds[kinds.len() - 2..],
            [MemberKind::Asset, MemberKind::Asset]
        );
    }

    /// `ArchiveWriteRequest.Save` (186–202): `--noassets` writes no asset
    /// member and the control file says so. A caller that gathered anyway is
    /// answered with the empty list, because the pin's gather sits behind the
    /// same test (`ArchiveOneRegion` 250).
    #[test]
    fn noassets_names_no_asset_member_and_the_control_file_says_so() {
        let scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        let assets = [(asset_id(0x11), crate::oar::save_assets::TEXTURE)];
        let mut out = Vec::new();
        let report = save_oar(
            &mut out,
            &options(true),
            &[scene],
            0,
            &assets,
            |member| match member.kind {
                MemberKind::Settings => Some(b"<RegionSettings/>".to_vec()),
                MemberKind::Terrain => Some(vec![0u8; 1024]),
                MemberKind::Asset => Some(vec![1u8; 36]),
                _ => None,
            },
        )
        .unwrap();
        assert!(!report.plan.iter().any(|m| m.kind == MemberKind::Asset));
        assert!(!report.written.iter().any(|m| m.path.starts_with("assets/")));
        assert!(
            report
                .control_file
                .contains("<assets_included>False</assets_included>")
        );
        assert!(report.assets_missing.is_empty());
    }

    /// With assets on, every gathered id the body source answers is a member
    /// (`AssetsArchiver.WriteData` 127), and one it answers nothing for is
    /// recorded in `m_notFoundAssetUuids` (AssetsRequest.cs 146–150) without
    /// stopping the members after it.
    #[test]
    fn a_gathered_id_is_a_member_and_a_missing_one_is_recorded() {
        let scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        let held = asset_id(0x11);
        let missing = asset_id(0x22);
        let assets = [
            (held, crate::oar::save_assets::TEXTURE),
            (missing, crate::oar::save_assets::LSL_TEXT),
        ];
        let mut out = Vec::new();
        let report = save_oar(
            &mut out,
            &options(false),
            &[scene],
            0,
            &assets,
            |member| match member.kind {
                MemberKind::Settings => Some(b"<RegionSettings/>".to_vec()),
                MemberKind::Terrain => Some(vec![0u8; 1024]),
                MemberKind::Asset => crate::oar::save_assets::asset_member_id(&member.path)
                    .filter(|id| *id == held)
                    .map(|_| b"script".to_vec()),
                _ => None,
            },
        )
        .unwrap();
        assert!(
            report
                .control_file
                .contains("<assets_included>True</assets_included>")
        );
        assert_eq!(report.assets_missing, vec![missing]);
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(out.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        let names = tar_names(&raw);
        assert!(
            names.contains(&format!("assets/{held}_texture.jp2")),
            "{names:?}"
        );
        assert!(
            !names.iter().any(|name| name.contains(&missing.to_string())),
            "{names:?}"
        );
        // The save went on: the members before and after the missing one are
        // both in the archive.
        assert!(
            names.contains(&"settings/Home.xml".to_string()),
            "{names:?}"
        );
        assert!(
            names.contains(&"terrains/Home.r32".to_string()),
            "{names:?}"
        );
    }

    /// The `assets/` member's name comes from the type the asset service
    /// answered, and the writer has to be handed that name.
    /// `AssetsRequest.Execute` (`AssetsRequest.cs` 163–168) keeps `asset.Type`
    /// unless the gathered type is `Unknown`, `AssetsArchiver.WriteData` (125)
    /// takes the extension from that field, and
    /// [`crate::oar::save_assets::asset_naming`] is the list that carries it
    /// into [`member_plan`]. The gatherer holds this id as a texture — a stored
    /// object's `SculptTexture` names one — and the service answers a sound, so
    /// the gather's own list and the fetch's name two different members, and
    /// only the naming list puts the pin's in the archive.
    #[test]
    fn the_writer_names_the_member_by_the_type_the_service_answered() {
        use crate::oar::save_assets::{
            AssetData, UuidGatherer, asset_member_id, asset_naming, request_assets,
        };

        let scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        let id = asset_id(0x33);

        let mut gatherer = UuidGatherer::new();
        assert!(gatherer.add_gathered(id, crate::oar::save_assets::TEXTURE));
        let gathered = gatherer.gathered().to_vec();
        let mut source = |_queried: Uuid| {
            Some(AssetData {
                type_code: crate::oar::save_assets::SOUND,
                data: b"sound-bytes".to_vec(),
            })
        };
        let (members, _write) =
            request_assets(&gathered, gatherer.failed_count() as u64, &mut source)
                .expect("a gathered id the service answers is under every cap");
        let naming = asset_naming(&gathered, &members);

        let mut out = Vec::new();
        let report = save_oar(
            &mut out,
            &options(false),
            &[scene],
            0,
            &naming,
            |member| match member.kind {
                MemberKind::Settings => Some(b"<RegionSettings/>".to_vec()),
                MemberKind::Terrain => Some(vec![0u8; 1024]),
                MemberKind::Asset => members
                    .iter()
                    .find(|asset| asset_member_id(&member.path) == Some(asset.id))
                    .map(|asset| asset.data.clone()),
                _ => None,
            },
        )
        .unwrap();

        let expected = format!("assets/{id}_sound.ogg");
        // The id was answered, so nothing is recorded missing (AssetsRequest.cs
        // 146–150), and the plan carries the one name the fetch produced.
        assert!(
            report.assets_missing.is_empty(),
            "{:?}",
            report.assets_missing
        );
        assert!(
            report.plan.iter().any(|member| member.path == expected),
            "{:?}",
            report.plan
        );
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(out.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        let names = tar_names(&raw);
        assert!(
            names.contains(&expected),
            "the archive holds {names:?} where the pin's WriteData (125) names \
             the member by the fetched type: {expected}"
        );
        // The gather's own list names a different member, which is why the
        // writer takes the naming list: handed the gather's, it writes this one
        // instead, and the two rules must differ on this id for the test to say
        // anything.
        let assumed =
            crate::oar::save_assets::asset_member_path(id, crate::oar::save_assets::TEXTURE).0;
        assert_ne!(assumed, expected, "the two naming rules must differ here");
        assert!(
            !names.contains(&assumed),
            "the archive holds the assumed name {assumed}: {names:?}"
        );
    }

    /// `oar.save-asset-members`: the gathered ids are counted before the first
    /// header is written, so a refused save writes nothing.
    #[test]
    fn a_gather_over_the_asset_cap_is_refused_before_a_header() {
        let assets: Vec<(Uuid, i8)> = (0..=MAX_SAVE_ASSET_MEMBERS)
            .map(|index| {
                (
                    Uuid::from_u128(u128::from(index) + 1),
                    crate::oar::save_assets::TEXTURE,
                )
            })
            .collect();
        let error = check_plan(&[], &assets).unwrap_err();
        assert!(
            matches!(error, SaveError::AssetMembers { observed } if observed == MAX_SAVE_ASSET_MEMBERS + 1),
            "{error}"
        );
        assert!(ferroan_diag::metrics().contains("oar.save-asset-members"));
    }

    /// The gathered-asset cap reports before the member cap when a plan is
    /// over both: the plan carries the control file plus every gathered id's
    /// member, so the gathered figure is the specific cause and the readout
    /// names it. The gatherer's own admission gate keeps one gather at or
    /// under the cap; a caller that merges more than one gather's ids — the
    /// pin gathers every region into one shared dictionary
    /// (`ArchiveWriteRequest.cs` 176–181, 250–290) — reaches this gate.
    #[test]
    fn the_asset_cap_reports_before_the_member_cap_when_both_are_over() {
        let mut scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        scene.parcels = (1..=MAX_SAVE_MEMBERS as u128 - 2)
            .map(Uuid::from_u128)
            .collect();
        let assets: Vec<(Uuid, i8)> = (0..=MAX_SAVE_ASSET_MEMBERS)
            .map(|index| {
                (
                    Uuid::from_u128(u128::from(index) + 1),
                    crate::oar::save_assets::TEXTURE,
                )
            })
            .collect();
        let mut group = ScenesGroup::new();
        group.add_scene(&scene);
        group.calc_scene_locations();
        let plan = member_plan(&group, false, &assets).unwrap();
        let error = check_plan(&plan, &assets).unwrap_err();
        assert!(
            matches!(error, SaveError::AssetMembers { observed } if observed == MAX_SAVE_ASSET_MEMBERS + 1),
            "{error}"
        );
        assert!(
            error.to_string().contains(OAR_SAVE_ASSET_MEMBERS),
            "{error}"
        );
    }

    /// `oar.save-bytes`, the bound `oar.save-member-bytes` waits for. A 4 GiB
    /// archive is not built here; the charge itself is, and with it the
    /// refusal and its readout. The cap is a parameter — the shape
    /// `charge_asset_bytes` takes for `oar.save-asset-bytes` — and this drives
    /// it at the production figure, which is pure arithmetic and costs no
    /// allocation. What the *writer* does with the refusal is
    /// `a_write_past_the_cap_is_refused_by_the_writer`'s, and what the loop
    /// charges is `the_write_charges_every_body_it_writes`'s.
    #[test]
    fn the_archive_byte_total_is_refused_at_its_cap() {
        let mut total = 0u64;
        charge_bytes(&mut total, MAX_SAVE_BYTES, MAX_SAVE_BYTES).unwrap();
        assert_eq!(total, MAX_SAVE_BYTES);
        let error = charge_bytes(&mut total, 1, MAX_SAVE_BYTES).unwrap_err();
        assert!(
            matches!(error, SaveError::SaveBytes { observed } if observed == MAX_SAVE_BYTES + 1),
            "{error}"
        );
        // The message names this bound and not `oar.save-asset-bytes`, which is
        // charged at the fetch for the same bytes.
        assert!(error.to_string().contains(OAR_SAVE_BYTES), "{error}");
        assert!(ferroan_diag::metrics().contains(OAR_SAVE_BYTES));
        // The refused figure is the one the total carries, so a readout and a
        // later charge agree.
        assert_eq!(total, MAX_SAVE_BYTES + 1);
        // One member past its own cap is reported as that cap, not as the
        // total: `check_body` runs first.
        let body_error = check_body(MAX_SAVE_MEMBER_BYTES as usize + 1).unwrap_err();
        assert!(
            matches!(body_error, SaveError::MemberBytes { .. }),
            "{body_error}"
        );
    }

    /// `oar.save-bytes`, and the half of it a test can reach on the write side:
    /// the loop charges the control file and every member body it writes, and
    /// reports the figure it charged. `bytes` is the witness that the charge
    /// happens in the loop and not only in the helper — a writer that charged
    /// nothing would leave the field at 0, and one that charged only some of
    /// the members would leave it short by exactly those. This is the write
    /// side's `the_fetch_charges_every_body_it_retains`.
    ///
    /// The figure is then taken a second time out of the archive rather than
    /// out of the report: the member bodies read back through the gzip and tar
    /// decoders have to add up to the same total, and the `archive.xml` member
    /// has to be the control text the report carries. So the control half of
    /// the expected total is checked against bytes the writer put in the
    /// stream, not only against the field it reports beside them.
    #[test]
    fn the_write_charges_every_body_it_writes() {
        let mut scene = region("11111111-1111-1111-1111-111111111111", "Home", 0, 0, 256);
        scene.parcels = vec![Uuid::parse_str("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa").unwrap()];
        let options = SaveOarOptions {
            path: "region.oar".to_owned(),
            home: None,
            no_assets: true,
            wipe_owners: None,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        // Three different lengths, so a charge that added one body twice, or
        // only some of them, reads differently from one that added each.
        let mut out = Vec::new();
        let report =
            save_oar(
                &mut out,
                &options,
                &[scene],
                1_700_000_000,
                &[],
                |member| match member.kind {
                    MemberKind::Settings => Some(vec![b's'; 7]),
                    MemberKind::LandData => Some(vec![b'l'; 19]),
                    MemberKind::Terrain => Some(vec![b't'; 23]),
                    _ => None,
                },
            )
            .expect("three small bodies are under every cap");

        assert_eq!(report.written.len(), 4, "the control file plus three");
        // The control file's own length plus the three bodies. The control
        // figure is the text the report carries, which is the same string the
        // loop charged, so a charge that skipped the control file leaves
        // `bytes` short by exactly this and reddens.
        let expected = report.control_file.len() as u64 + 7 + 19 + 23;
        assert_eq!(
            report.bytes, expected,
            "the archive carries {expected} bytes but charged {}",
            report.bytes
        );
        // Not zero by default: a writer that never charged would leave the
        // field at 0 and the assertion above is the one that reddens.
        assert_ne!(report.bytes, 0);

        // The same figure taken out of the archive instead of out of the
        // report: inflate the stream the writer produced, walk the tar, and
        // add up the member bodies actually in it. This is the half of the
        // expected total the writer does not hand back — the report's own
        // control text — so a charge that counted one control file and wrote
        // another, or counted a body it did not write, reddens here and not
        // only in the assertion above.
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(out.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        let members = tar_members(&raw);
        let in_archive: u64 = members.iter().map(|(_, body)| body.len() as u64).sum();
        assert_eq!(
            report.bytes, in_archive,
            "the archive holds {in_archive} member bytes and the writer charged {}",
            report.bytes
        );
        let written_control = members
            .iter()
            .find(|(name, _)| name == CONTROL_FILE_PATH)
            .map(|(_, body)| body.len())
            .expect("the archive holds the control file first");
        assert_eq!(
            written_control,
            report.control_file.len(),
            "the control member the archive holds is not the text the report carries"
        );
    }

    /// The refusal itself, from the writer and not from the helper: at a cap a
    /// test can reach, the real write loop — the one `save_oar` runs, and not a
    /// copy of it — answers `SaveError::SaveBytes`. It is driven twice, once
    /// under the control file so the control-file charge is the one that bites
    /// and once at the control file so the loop's per-member charge is, because
    /// the two are separate calls in separate places and either one deleted
    /// would otherwise leave the bound unenforced by the writer. The production
    /// cap is 4 GiB and no test allocates one, which is why [`save_oar_at_cap`]
    /// takes the figure as a parameter.
    #[test]
    fn a_write_past_the_cap_is_refused_by_the_writer() {
        let scenes = [region(
            "11111111-1111-1111-1111-111111111111",
            "Home",
            0,
            0,
            256,
        )];
        let options = SaveOarOptions {
            path: "region.oar".to_owned(),
            home: None,
            no_assets: true,
            wipe_owners: None,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        // The control file's own length, which is what the first charge adds.
        // Read from a save that is not refused, so the figure is the writer's
        // and not a constant of this test.
        let control_len = save_oar_at_cap(
            Vec::new(),
            &options,
            &scenes,
            0,
            &[],
            |_| None,
            MAX_SAVE_BYTES,
        )
        .expect("the production cap admits an archive this small")
        .control_file
        .len() as u64;
        assert!(control_len > 1, "the control file is the first member");

        // Under the control file: the control-file charge is the one that
        // bites, and the observed figure is the control file's own length.
        let error = save_oar_at_cap(
            Vec::new(),
            &options,
            &scenes,
            0,
            &[],
            |_| None,
            control_len - 1,
        )
        .unwrap_err();
        assert!(
            matches!(error, SaveError::SaveBytes { observed } if observed == control_len),
            "{error}"
        );
        assert!(error.to_string().contains(OAR_SAVE_BYTES), "{error}");

        // At the control file: it passes, and the first member body's charge is
        // the one that bites, so the loop's per-member call is witnessed too.
        let error = save_oar_at_cap(
            Vec::new(),
            &options,
            &scenes,
            0,
            &[],
            |member| match member.kind {
                MemberKind::Settings => Some(vec![b'x'; 5]),
                _ => None,
            },
            control_len,
        )
        .unwrap_err();
        assert!(
            matches!(error, SaveError::SaveBytes { observed } if observed == control_len + 5),
            "{error}"
        );
        assert!(error.to_string().contains(OAR_SAVE_BYTES), "{error}");
        // The refusals reached the readout and not only the error. Another test
        // of the same id may run beside this one, so this is a presence check
        // and the figures above are the exact ones.
        assert!(ferroan_diag::metrics().contains(OAR_SAVE_BYTES));
    }
}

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
    Kind, OAR_SAVE_CONTROL_BYTES, OAR_SAVE_MEMBER_BYTES, OAR_SAVE_MEMBERS, OAR_SAVE_PATH_BYTES,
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
/// and the widest body the writer's `int` size field holds.
const MAX_SAVE_MEMBER_BYTES: u64 = 1_610_612_736;
/// 8 MiB in the `archive.xml` control file of a saved OAR. The same figure as
/// `oar.control-bytes`, the read side's cap on a kept `archive.xml`, so a control
/// file Ferroan writes is one Ferroan's own reader accepts. The pin caps nothing:
/// `CreateControlFile` returns the whole `StringWriter` whatever the manifest
/// spans, and a multi-region manifest is quadratic in the regions it holds because
/// every row it writes walks the whole column span.
const MAX_SAVE_CONTROL_BYTES: u64 = 8 * 1024 * 1024;

const OAR_ROUTE: &str = "oar";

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
/// region's settings, its parcels, its terrain and its objects.
///
/// `assets/` members are not in this list. `UuidGatherer` collects the ids and
/// `AssetsRequest` writes them, and that is P5.65; `assets_included` in the
/// control file still follows `SaveAssets`.
pub fn member_plan(
    group: &ScenesGroup<'_>,
    multi_region: bool,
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
/// for is not written.
///
/// `regions` are the scenes the pin would archive: with `--all` every one of
/// them, and without it the first alone, which is the root scene.
pub fn save_oar<W, F>(
    out: W,
    options: &SaveOarOptions,
    regions: &[SaveRegion],
    created: i64,
    mut body_of: F,
) -> Result<SaveReport, SaveError>
where
    W: Write,
    F: FnMut(&SaveMember) -> Option<Vec<u8>>,
{
    let multi_region = options.all;
    let save_assets = !options.no_assets;
    let root = regions.first().ok_or(SaveError::NoRegion)?;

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
    let plan = member_plan(&group, multi_region)?;
    check_plan(&plan)?;

    let mut encoder = GzEncoder::new(out, Compression::default());
    let mut tar = TarWriter::new(&mut encoder);
    let mut written = Vec::new();

    // `archive.xml` is written first, "so that it will be found ASAP when
    // loading the file", and its body is the control file itself.
    check_body(control.len())?;
    tar.write_file(CONTROL_FILE_PATH, control.as_bytes())?;
    written.push(plan.first().cloned().ok_or(SaveError::NoRegion)?);

    for member in plan.iter().skip(1) {
        let Some(body) = body_of(member) else {
            continue;
        };
        check_body(body.len())?;
        tar.write_file(&member.path, &body)?;
        written.push(member.clone());
    }

    tar.close()?;
    encoder.try_finish()?;
    Ok(SaveReport {
        plan,
        written,
        control_file: control,
    })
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
    body_of: F,
) -> Result<SaveReport, SaveError>
where
    F: FnMut(&SaveMember) -> Option<Vec<u8>>,
{
    let file = File::create(Path::new(path))?;
    save_oar(file, options, regions, created, body_of)
}

/// The member count and every member path, before a header is written.
fn check_plan(plan: &[SaveMember]) -> Result<(), SaveError> {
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
        let plan = member_plan(&group, false).unwrap();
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
        let plan = member_plan(&group, true).unwrap();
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
        let plan = member_plan(&single, false).unwrap();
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
        let plan = member_plan(&group, false).unwrap();
        let error = check_plan(&plan).unwrap_err();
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
            let plan = member_plan(&group, false).unwrap();
            assert_eq!(plan.len() as u64, MAX_SAVE_MEMBERS + 1);
            let before = limit_hits(OAR_SAVE_MEMBERS);
            let error = check_plan(&plan).unwrap_err();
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
            wipe_owners: false,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        let mut out = Vec::new();
        let error = save_oar(&mut out, &options, std::slice::from_ref(&scene), 0, |_| {
            None
        })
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
        let plan = member_plan(&group, false).unwrap();
        assert_eq!(plan.len() as u64, MAX_SAVE_MEMBERS);
        assert!(check_plan(&plan).is_ok());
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
            wipe_owners: false,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        let error = save_oar(Vec::new(), &options, &[], 0, |_| None).unwrap_err();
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
            wipe_owners: false,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        let mut out = Vec::new();
        let report = save_oar(
            &mut out,
            &options,
            &[scene],
            1_700_000_000,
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
            wipe_owners: false,
            check_permissions: None,
            all: false,
            notices: Vec::new(),
        };
        let mut out = Vec::new();
        let report = save_oar(&mut out, &options, &[scene], 0, |_| None).unwrap();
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
    /// lines run against an in-process scene, six control files and nine member
    /// names. `cargo xtask oar-save generate` rewrites it and `verify` requires
    /// the same bytes, and the Linux live workflow runs `verify`.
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
            let report =
                save_oar(&mut out, &options, &[scene], stamp, |_| Some(Vec::new())).unwrap();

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
        assert_eq!(cases.len(), 18, "the fixture's grammar cases");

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
                    for (key, filled) in [
                        ("noassets", options.no_assets),
                        ("wipe-owners", options.wipe_owners),
                        ("all", options.all),
                    ] {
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
}

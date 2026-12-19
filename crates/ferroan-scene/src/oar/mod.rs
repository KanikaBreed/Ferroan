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
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveReadRequest.cs
//     (FindAndLoadControlFile, the region-path gate in DearchiveRegion)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveReadRequest.cs
//     (scene resolution 458–461, terrains/ member 498–501, LoadTerrain 1271–1284)
//   Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs
//     (LoadFromStream 480–493, UpdateBakedMap 752–758)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs (SaveBakedTerrain 2291–2294)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! OAR control file, the region a path belongs to, and the archive a save writes.
//!
//! `load_oar` is `FindAndLoadControlFile` plus the `GetRegionFromPath` test
//! `DearchiveRegion` applies to every later member. The walk decides from the
//! path and the declared size, then reads or skips. `load_oar` keeps no member
//! body after the control file. Objects and parcels stay with their own rows.
//! [`load_oar_assets`] uploads `assets/` members and [`load_oar_settings`]
//! applies the `settings/` members a non-merge load reaches. A
//! `terrains/` `.r32` or `.f32` member the walk will read is refused above
//! 75,759,615 bytes before the body is read (`oar.terrain-member`). A member
//! Pin9 skips is skipped first, and the load completes. [`load_oar_terrain`]
//! merges a member that passes that cap. [`load_oar_terrain_baked`] stores
//! each resolved scene’s baked row before the next header and leaves its live
//! row for the deferred tick. A throw reports an empty scene list. The regions
//! parsed before a throw that happens after the control file stay on the
//! report.
//!
//! [`save_oar`] is the other direction: `ArchiveWriteRequest.ArchiveRegion`, the
//! control file, the member layout and the tar and gzip writer. The bodies of
//! the `settings/`, `landdata/` and `objects/` members belong to P5.64 and
//! P5.66, so the writer takes each one from the caller and [`member_plan`] is
//! the layout on its own. The `assets/` members are P5.65:
//! [`UuidGatherer`] collects the ids the archived objects reach and
//! [`request_assets`] fetches them, and [`member_plan`] names the members last,
//! after every region's, as `ArchiveWriteRequest.Save` does.

// The IAR load shares this module's object-asset reader: the pin calls the
// same `SceneObjectSerializer.ModifySerializedObject` from both archive reads
// (`InventoryArchiveReadRequest.cs` 536 and `ArchiveReadRequest.cs` 1151), and
// only the modifier each read hands it differs.
pub(crate) mod assets;
pub(crate) mod console;
mod control;
mod save;
mod save_assets;
mod save_bodies;
mod save_console;
mod settings;
pub(crate) mod tar;
pub(crate) mod tar_writer;
mod xml_text;

pub use assets::{
    AssetExistence, AssetLoad, AssetMember, AssetOptions, StoredAsset, load_asset_files,
    load_oar_assets,
};
pub use console::{LoadOarOptions, LoadOarParse, LoadOarRegion, parse_load_oar};
pub use save::{
    ASSETS_PATH, CONTROL_FILE_PATH, LANDDATA_PATH, MemberKind, OBJECTS_PATH, REGIONS_PATH,
    SETTINGS_PATH, SaveError, SaveMember, SaveObject, SaveRegion, SaveReport, ScenesGroup,
    TERRAINS_PATH, create_control_file, land_data_path, member_plan, object_filename, object_path,
    save_oar, save_oar_to_file,
};
pub use save_assets::{
    AssetData, AssetReport, AssetWrite, ParcelAssets, RegionAssets, SavedAsset, UuidGatherer,
    asset_member_id, asset_member_path, asset_naming, gather_region_assets, request_assets,
};
pub use save_bodies::{
    ArchiveCandidate, ArchivePermissions, PermissionClass, archivable, can_archive_object,
    object_body, save_object, terrain_body,
};
pub use save_console::{SaveOarOptions, SaveOarParse, parse_save_oar};
pub use settings::{
    OarEstateWrite, OarSceneSettings, OarSettings, OarSettingsLoad, OarSettingsOutcome,
    load_oar_settings,
};

use std::collections::HashMap;
use std::io::{Cursor, Read};

use flate2::read::MultiGzDecoder;
use uuid::Uuid;

use control::LoadedControl;
use tar::TYPE_DIRECTORY;

const CONTROL_FILE: &str = "archive.xml";
const SEEK_ERROR: &str = "[ARCHIVER]: Error reading archive: control file wasn't the first file, and the input stream doesn't allow seeking";
const MISSING_CONTROL: &str = "[ARCHIVER]: Control file not found";

/// One simulator region the load can match. `loc_x` and `loc_y` are grid cells.
#[derive(Clone, Copy, Debug)]
pub struct SimulatorRegion {
    pub id: Uuid,
    pub loc_x: u32,
    pub loc_y: u32,
}

/// Where the archive bytes came from. A late control file seeks or reopens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OarSource {
    /// Gzip member. A late control file decompresses the same bytes again.
    /// Concatenated gzip members are one archive, as `GZipStream` reads them.
    GzipPath,
    /// Uncompressed tar that can be read from the start again.
    TarSeek,
    /// Uncompressed tar that cannot be read from the start again.
    TarNoSeek,
}

/// One archived region after the control file and the simulator match.
#[derive(Clone, Debug)]
pub struct ArchivedRegion {
    pub directory: String,
    pub original_id: String,
    pub loc_x: i32,
    pub loc_y: i32,
    pub size_bits: [i32; 3],
    pub scene_id: Option<Uuid>,
}

/// One tar member after the control file has been loaded.
#[derive(Clone, Debug)]
pub struct OarEntry {
    pub path: String,
    pub kind: &'static str,
    /// `GetRegionFromPath`'s return. Directories are skipped before that call.
    pub use_entry: bool,
    pub scene_id: Option<Uuid>,
    pub relative: String,
    /// Bytes the caller asked to keep. A skipped member stores nothing.
    pub body: Vec<u8>,
}

/// The control file, the matched regions, and the path decision for each member.
#[derive(Clone, Debug)]
pub struct OarReport {
    pub error: Option<String>,
    pub creation_time: i32,
    pub default_original_id: String,
    pub multi_region: bool,
    pub control_loaded: bool,
    pub incoming_size_bits: [i32; 3],
    pub scene_count: i32,
    pub loaded_scenes: Vec<Uuid>,
    pub regions: Vec<ArchivedRegion>,
    pub entries: Vec<OarEntry>,
}

/// Merge flags the console already parsed. The walk does not read the command line.
///
/// `merge` with `merge_terrain` clear skips every `terrains/` member after the
/// path decision, before the raw-member cap.
#[derive(Clone, Debug)]
pub struct OarTerrain {
    pub merge: bool,
    pub merge_terrain: bool,
    pub displacement: [f32; 3],
    pub rotation_degrees: f32,
    pub bounding_origin: [f32; 2],
    pub bounding_size: [f32; 2],
    /// Live terrain keyed by simulator scene ID, supplied by the caller.
    pub maps: HashMap<Uuid, crate::Heightmap>,
    /// Trimmed edge of the last successfully decoded and merged raw member.
    pub decoded_edge: Option<i32>,
}

/// Load the control file and map every later member the way Pin8 does.
/// No member body after the control file is kept, so `oar.terrain-member`
/// does not apply.
pub fn load_oar(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
) -> OarReport {
    load_oar_with(root, scenes, bytes, source, |_, _, _, _, _| false)
}

/// [`load_oar`] with a keep callback, for a later row that reads selected
/// members. `keep` is the archive path, the tar type, the declared size, the
/// region-relative path and `use_entry`. It runs before the body is read.
pub fn load_oar_with<K>(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
    keep: K,
) -> OarReport
where
    K: FnMut(&str, &str, i32, &str, bool) -> bool,
{
    finish_in_memory(open_archive(root, scenes, bytes, source), keep, None)
}

/// [`load_oar`] that also merges each selected raw terrain member into the resolved scene’s live map.
///
/// The walk does not parse the console line. `terrain.merge` skips `terrains/`
/// members unless `terrain.merge_terrain` is set, and that skip happens before
/// `oar.terrain-member`. Terrain for an unmatched region is skipped the same way.
/// A raw member this load will read is refused above 75,759,615 bytes before
/// the body is read.
pub fn load_oar_terrain(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
    terrain: &mut OarTerrain,
) -> OarReport {
    finish_in_memory(
        open_archive(root, scenes, bytes, source),
        |_, _, _, _, _| false,
        Some(terrain),
    )
}

/// Merge and bake each terrain member in its resolved scene before reading the
/// next header (Pin9 `TerrainModule.UpdateBakedMap`). The caller retains each
/// tainted live map for `save_terrain_on_tick`.
pub async fn load_oar_terrain_baked(
    pool: &ferroan_db::Pool,
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
    terrain: &mut OarTerrain,
) -> Result<OarReport, crate::error::TerrainError> {
    let mut archive = match open_archive(root, scenes, bytes, source) {
        Ok(archive) => archive,
        Err(report) => return Ok(*report),
    };
    loop {
        match archive.next_merge(&mut |_, _, _, _, _| false, Some(terrain)) {
            Ok(Some((scene, map))) => {
                crate::store::store_loaded_baked_terrain(pool, scene, map).await?
            }
            Ok(None) => return Ok(archive.finish(None)),
            Err(error) => return Ok(archive.finish(Some(error))),
        }
    }
}

struct Archive<R> {
    session: tar::Session<R>,
    scenes: control::Scenes,
    incoming: [i32; 3],
    entries: Vec<OarEntry>,
}

fn open_archive<'a>(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &'a [u8],
    source: OarSource,
) -> Result<Archive<Box<dyn Read + Send + 'a>>, Box<OarReport>> {
    let open = || {
        let reader: Box<dyn Read + Send> = match source {
            OarSource::GzipPath => Box::new(MultiGzDecoder::new(bytes)),
            OarSource::TarSeek | OarSource::TarNoSeek => Box::new(Cursor::new(bytes)),
        };
        tar::Session::new(reader)
    };
    open_from(root, scenes, open(), source != OarSource::TarNoSeek, open)
}

fn open_from<R: Read>(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    mut session: tar::Session<R>,
    can_reopen: bool,
    reopen: impl FnOnce() -> tar::Session<R>,
) -> Result<Archive<R>, Box<OarReport>> {
    let mut incoming = control::default_size_bits();
    let found = find_control(&mut session).map_err(|error| Box::new(empty_report(Some(error))))?;
    let control_body = found
        .body
        .ok_or_else(|| Box::new(empty_report(Some(MISSING_CONTROL.to_string()))))?;
    let mut state = control::fresh_scenes();
    control::load_control(&control_body, &mut state, &mut incoming)
        .map_err(|error| Box::new(control_failure(error, incoming)))?;
    state.match_simulator(root, scenes);
    if found.late {
        if !can_reopen {
            return Err(Box::new(report_of(
                state.finish(Some(SEEK_ERROR.to_string()), true, incoming),
                Vec::new(),
            )));
        }
        session = reopen();
    }
    Ok(Archive {
        session,
        scenes: state,
        incoming,
        entries: Vec::new(),
    })
}

fn finish_in_memory<R: Read, K>(
    archive: Result<Archive<R>, Box<OarReport>>,
    mut keep: K,
    mut terrain: Option<&mut OarTerrain>,
) -> OarReport
where
    K: FnMut(&str, &str, i32, &str, bool) -> bool,
{
    let mut archive = match archive {
        Ok(archive) => archive,
        Err(report) => return *report,
    };
    loop {
        match archive.next_merge(&mut keep, terrain.as_deref_mut()) {
            Ok(Some(_)) => continue,
            Ok(None) => return archive.finish(None),
            Err(error) => return archive.finish(Some(error)),
        }
    }
}

struct Found {
    body: Option<Vec<u8>>,
    late: bool,
}

fn find_control<R: Read>(session: &mut tar::Session<R>) -> Result<Found, String> {
    let mut saw_file = false;
    loop {
        let Some(member) = session.next_member()? else {
            return Ok(Found {
                body: None,
                late: false,
            });
        };
        if member.kind == TYPE_DIRECTORY {
            session.skip_body()?;
            continue;
        }
        if member.path == CONTROL_FILE {
            tar::member_limit(member.size)?;
            tar::kept_limit(CONTROL_FILE, member.size)?;
            let body = session.read_body()?;
            return Ok(Found {
                body: Some(body),
                late: saw_file,
            });
        }
        session.skip_body()?;
        saw_file = true;
    }
}

/// `keep` sees the archive path, the tar type, the declared size, the
/// region-relative path and `use_entry`. It does not see the body. A directory
/// is skipped and is not offered to `keep`.
enum TerrainAction {
    /// `--merge` without `--merge-terrain`. The body is not loaded.
    Skip,
    /// Decode and `merge_with_bounding`.
    Merge,
    /// The keep callback decides, as `load_oar` does.
    Defer,
}

fn terrain_action(relative: &str, use_entry: bool, job: Option<&OarTerrain>) -> TerrainAction {
    let Some(job) = job else {
        return TerrainAction::Defer;
    };
    if !relative.starts_with("terrains/") {
        return TerrainAction::Defer;
    }
    if job.merge && !job.merge_terrain {
        return TerrainAction::Skip;
    }
    if use_entry && crate::is_raw32_name(relative) {
        return TerrainAction::Merge;
    }
    TerrainAction::Defer
}

fn merge_raw_member<'a>(
    job: &'a mut OarTerrain,
    scene: Uuid,
    body: &[u8],
) -> Result<&'a crate::Heightmap, String> {
    let map = job
        .maps
        .get_mut(&scene)
        .ok_or_else(|| format!("no live terrain map for scene {scene}"))?;
    let incoming = crate::load_raw32(body).map_err(|error| error.to_string())?;
    let (size_x, size_y) = crate::clip_bounding_size(
        map.width(),
        map.height(),
        job.bounding_size[0],
        job.bounding_size[1],
    );
    crate::merge_with_bounding(
        map,
        &incoming,
        job.displacement,
        job.rotation_degrees,
        job.bounding_origin,
        [size_x, size_y],
    )
    .map_err(|error| error.to_string())?;
    job.decoded_edge = Some(incoming.width());
    Ok(map)
}

impl<R: Read> Archive<R> {
    fn finish(self, error: Option<String>) -> OarReport {
        report_of(self.scenes.finish(error, true, self.incoming), self.entries)
    }

    /// Stop at each successful merge so the caller can persist this exact map
    /// before another member can change it or fail.
    fn next_merge<'a, K>(
        &mut self,
        keep: &mut K,
        terrain: Option<&'a mut OarTerrain>,
    ) -> Result<Option<(Uuid, &'a crate::Heightmap)>, String>
    where
        K: FnMut(&str, &str, i32, &str, bool) -> bool,
    {
        while let Some(member) = self.session.next_member()? {
            tar::member_limit(member.size)?;
            if member.kind == TYPE_DIRECTORY {
                self.session.skip_body()?;
                self.entries.push(OarEntry {
                    relative: member.path.clone(),
                    path: member.path,
                    kind: member.kind,
                    use_entry: false,
                    scene_id: None,
                    body: Vec::new(),
                });
                continue;
            }
            let (use_entry, scene_id, relative) = self.scenes.region_from_path(&member.path);
            let mut entry = OarEntry {
                path: member.path,
                kind: member.kind,
                use_entry,
                scene_id,
                relative,
                body: Vec::new(),
            };
            let action = terrain_action(&entry.relative, use_entry, terrain.as_deref());
            let read = match action {
                TerrainAction::Skip => false,
                TerrainAction::Merge => true,
                TerrainAction::Defer => keep(
                    &entry.path,
                    entry.kind,
                    member.size,
                    &entry.relative,
                    use_entry,
                ),
            };
            if read {
                tar::terrain_member_limit(&entry.relative, member.size)?;
                if entry.relative.starts_with("assets/") {
                    tar::asset_bytes(member.size)?;
                }
                tar::kept_limit(&entry.relative, member.size)?;
                let body = self.session.read_body()?;
                if let TerrainAction::Merge = action {
                    let scene = scene_id.ok_or_else(|| {
                        format!("terrain member {} has no destination scene", entry.path)
                    })?;
                    let job = terrain.ok_or("terrain merge was requested without maps")?;
                    let map = merge_raw_member(job, scene, &body)?;
                    self.entries.push(entry);
                    return Ok(Some((scene, map)));
                }
                entry.body = body;
            } else {
                self.session.skip_body()?;
            }
            self.entries.push(entry);
        }
        Ok(None)
    }
}

fn report_of(loaded: LoadedControl, entries: Vec<OarEntry>) -> OarReport {
    let failed = loaded.error.is_some();
    OarReport {
        error: loaded.error,
        creation_time: loaded.creation_time,
        default_original_id: loaded.default_original_id,
        multi_region: loaded.multi_region,
        control_loaded: loaded.control_loaded,
        incoming_size_bits: loaded.incoming_size_bits,
        scene_count: i32::try_from(loaded.regions.len()).unwrap_or(i32::MAX),
        loaded_scenes: if failed { Vec::new() } else { loaded.loaded },
        regions: loaded.regions.into_iter().map(archived).collect(),
        entries,
    }
}

/// A control-file throw leaves the out arguments unset. The size already
/// written to the request is the one field that survives.
fn control_failure(error: String, incoming: [i32; 3]) -> OarReport {
    OarReport {
        error: Some(error),
        creation_time: 0,
        default_original_id: String::new(),
        multi_region: false,
        control_loaded: false,
        incoming_size_bits: incoming,
        scene_count: 0,
        loaded_scenes: Vec::new(),
        regions: Vec::new(),
        entries: Vec::new(),
    }
}

fn archived(region: control::RegionRow) -> ArchivedRegion {
    ArchivedRegion {
        directory: region.directory,
        original_id: region.original_id,
        loc_x: region.loc_x,
        loc_y: region.loc_y,
        size_bits: region.size_bits,
        scene_id: region.scene_id,
    }
}

fn empty_report(error: Option<String>) -> OarReport {
    OarReport {
        error,
        creation_time: 0,
        default_original_id: String::new(),
        multi_region: false,
        control_loaded: false,
        incoming_size_bits: control::default_size_bits(),
        scene_count: 0,
        loaded_scenes: Vec::new(),
        regions: Vec::new(),
        entries: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;
    use std::io::{Cursor, Read};
    use std::path::Path;

    #[test]
    fn pin8_load_oar_control_matches_the_recorded_regions() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oar-control");
        let document: Value =
            serde_json::from_slice(&fs::read(root.join("load.json")).unwrap()).unwrap();
        let references = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/REFERENCES.md"),
        )
        .unwrap();
        let pin = document["pin"].as_str().unwrap();
        assert!(references.contains(&format!("`{pin}`")));
        let cases = document["cases"].as_array().unwrap();
        assert!(!cases.is_empty());
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let bytes = fs::read(root.join(case["archive"].as_str().unwrap())).unwrap();
            let report = load_oar(
                &region_of(&case["root"]),
                &case["scenes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(region_of)
                    .collect::<Vec<_>>(),
                &bytes,
                source_of(case["source"].as_str().unwrap()),
            );
            assert_eq!(report_value(&report), expected(case), "{name}");
            assert_event(case, &report, name);
        }
    }

    #[test]
    fn the_last_scene_registered_at_a_cell_wins() {
        let xml = b"<?xml version=\"1.0\" encoding=\"utf-16\"?>\n\
            <archive major_version=\"0\" minor_version=\"8\">\n\
            <creation_info><datetime>1700000000</datetime>\n\
            <id>11111111-1111-1111-1111-111111111111</id></creation_info>\n\
            <region_info><size_in_meters>256,256</size_in_meters></region_info>\n\
            </archive>";
        let bytes = tar_file("archive.xml", xml);
        let first = Uuid::from_u128(1);
        let second = Uuid::from_u128(2);
        let root = SimulatorRegion {
            id: second,
            loc_x: 4,
            loc_y: 5,
        };
        let scenes = [
            SimulatorRegion {
                id: first,
                loc_x: 4,
                loc_y: 5,
            },
            SimulatorRegion {
                id: second,
                loc_x: 4,
                loc_y: 5,
            },
        ];
        let report = load_oar(&root, &scenes, &bytes, OarSource::TarSeek);
        assert!(report.error.is_none());
        assert_eq!(report.loaded_scenes, vec![second]);
        assert_eq!(report.regions[0].scene_id, Some(second));
    }

    #[test]
    fn a_second_directory_loads_the_scene_once() {
        let xml = b"<archive major_version=\"1\" minor_version=\"0\">\n\
            <regions><row><region>\n\
            <id>11111111-1111-1111-1111-111111111111</id>\n\
            <dir>west</dir><dir>alias</dir>\n\
            <size_in_meters>256,256</size_in_meters>\n\
            </region></row></regions></archive>";
        let bytes = tar_file("archive.xml", xml);
        let scene = Uuid::from_u128(0xaaaa);
        let root = SimulatorRegion {
            id: scene,
            loc_x: 10,
            loc_y: 10,
        };
        let report = load_oar(&root, &[root], &bytes, OarSource::TarSeek);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(report.scene_count, 2);
        assert_eq!(report.regions[0].directory, "west");
        assert_eq!(report.regions[1].directory, "alias");
        assert_eq!(report.regions[0].scene_id, Some(scene));
        assert_eq!(report.regions[1].scene_id, Some(scene));
        assert_eq!(report.regions[0].original_id, report.regions[1].original_id);
        assert_eq!(report.loaded_scenes, vec![scene]);
    }

    #[test]
    fn a_nan_size_keeps_pin8s_sign_and_infinity_does_not_parse() {
        let nan = load_size("NaN,256");
        assert_eq!(nan.incoming_size_bits[0], -4_194_304);
        assert_eq!(nan.incoming_size_bits[1], 256.0f32.to_bits() as i32);
        assert_eq!(nan.incoming_size_bits[2], 0);
        let infinity = load_size("Infinity,256");
        assert_eq!(infinity.incoming_size_bits, control::default_size_bits());
        assert_eq!(infinity.regions[0].size_bits, control::default_size_bits());
    }

    fn load_size(text: &str) -> OarReport {
        let xml = format!(
            "<archive major_version=\"0\" minor_version=\"8\">\n\
             <size_in_meters>{text}</size_in_meters></archive>"
        );
        let bytes = tar_file("archive.xml", xml.as_bytes());
        let root = SimulatorRegion {
            id: Uuid::nil(),
            loc_x: 0,
            loc_y: 0,
        };
        load_oar(&root, &[root], &bytes, OarSource::TarSeek)
    }

    fn limit_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    fn header_only(path: &str, size: i32) -> Vec<u8> {
        let mut header = vec![0u8; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        let field = format!("{size:011o}");
        header[124..135].copy_from_slice(field.as_bytes());
        header[156] = b'0';
        header
    }

    fn tar_member(path: &str, data: &[u8]) -> Vec<u8> {
        let mut bytes = header_only(path, i32::try_from(data.len()).unwrap());
        bytes.extend(data);
        if !data.len().is_multiple_of(512) {
            bytes.extend(vec![0u8; 512 - (data.len() % 512)]);
        }
        bytes
    }

    /// Reads the bytes it was given. The next read panics, so a cap that is
    /// checked after the body starts fails the test.
    struct PanicAfter {
        data: Vec<u8>,
        at: usize,
    }

    impl PanicAfter {
        fn new(data: Vec<u8>) -> Self {
            Self { data, at: 0 }
        }
    }

    impl Read for PanicAfter {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.at >= self.data.len() {
                panic!("read past the provided header");
            }
            let n = (self.data.len() - self.at).min(buf.len());
            buf[..n].copy_from_slice(&self.data[self.at..self.at + n]);
            self.at += n;
            Ok(n)
        }
    }

    fn control_xml() -> &'static [u8] {
        b"<archive major_version=\"0\" minor_version=\"8\">\n\
          <id>11111111-1111-1111-1111-111111111111</id>\n\
          <size_in_meters>256,256</size_in_meters></archive>"
    }

    fn load_bytes<R, K>(bytes: R, keep: K) -> OarReport
    where
        R: Read,
        K: FnMut(&str, &str, i32, &str, bool) -> bool,
    {
        let root = SimulatorRegion {
            id: Uuid::nil(),
            loc_x: 0,
            loc_y: 0,
        };
        finish_in_memory(
            open_from(&root, &[root], tar::Session::new(bytes), false, || {
                panic!("reopen")
            }),
            keep,
            None,
        )
    }

    fn load_merging<R>(bytes: R, terrain: &mut OarTerrain) -> OarReport
    where
        R: Read,
    {
        let root = SimulatorRegion {
            id: Uuid::nil(),
            loc_x: 0,
            loc_y: 0,
        };
        finish_in_memory(
            open_from(&root, &[root], tar::Session::new(bytes), false, || {
                panic!("reopen")
            }),
            |_, _, _, _, _| false,
            Some(terrain),
        )
    }

    fn flat_job(merge: bool, merge_terrain: bool) -> OarTerrain {
        OarTerrain {
            merge,
            merge_terrain,
            displacement: [0.0, 0.0, 0.0],
            rotation_degrees: 0.0,
            bounding_origin: [0.0, 0.0],
            bounding_size: [256.0, 256.0],
            maps: HashMap::from([(
                one_region().id,
                crate::InitialTerrain::Flat.generate(256, 256).unwrap(),
            )]),
            decoded_edge: None,
        }
    }

    /// Header bytes, then `zeros` zero bytes, then EOF.
    struct ZeroAfter {
        prefix: Vec<u8>,
        zeros: u64,
        at: u64,
    }

    impl Read for ZeroAfter {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let prefix_len = self.prefix.len() as u64;
            if self.at < prefix_len {
                let start = self.at as usize;
                let n = (self.prefix.len() - start).min(buf.len());
                buf[..n].copy_from_slice(&self.prefix[start..start + n]);
                self.at += n as u64;
                return Ok(n);
            }
            let body_at = self.at - prefix_len;
            if body_at >= self.zeros {
                return Ok(0);
            }
            let n = ((self.zeros - body_at) as usize).min(buf.len());
            buf[..n].fill(0);
            self.at += n as u64;
            Ok(n)
        }
    }

    fn recorded_terrain_edge() -> i32 {
        let text = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/terrain-member/cases.txt"
        ))
        .unwrap();
        assert!(
            text.starts_with("pin 7dbaf74dd6d4c520d31875b7e37a31fade29323a\n"),
            "{text}"
        );
        let line = text.lines().find(|line| line.starts_with("edge ")).unwrap();
        line["edge ".len()..].parse().unwrap()
    }

    #[test]
    fn a_kept_member_past_its_class_cap_is_refused_before_the_body() {
        let mut bytes = tar_member("archive.xml", control_xml());
        let declared = i32::try_from(tar::MAX_TERRAIN_BYTES).unwrap() + 1;
        bytes.extend(header_only("terrains/notes.txt", declared));
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_BYTES);
        let report = load_bytes(PanicAfter::new(bytes), |path, _, _, _, _| {
            path.starts_with("terrains/")
        });
        let error = report.error.expect("class cap");
        assert!(error.contains(ferroan_diag::OAR_TERRAIN_BYTES), "{error}");
        assert!(!error.contains(ferroan_diag::OAR_MEMBER_BYTES), "{error}");
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_BYTES), before + 1);
    }

    #[test]
    fn a_kept_settings_member_past_its_cap_is_refused_before_the_body() {
        // `oar.settings-bytes` is the bound `oar/settings.rs` cites for the
        // spawn list, the sky and water frames and the embedded environment
        // document. Each of those is parsed from a body this walk reads, so
        // the refusal has to land before the read, not after it.
        let mut bytes = tar_member("archive.xml", control_xml());
        let declared = i32::try_from(tar::MAX_SETTINGS_BYTES).unwrap() + 1;
        bytes.extend(header_only("settings/a.ini", declared));
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_SETTINGS_BYTES);
        // `PanicAfter` ends the archive after the header, so a cap checked
        // once the body is being read panics instead of refusing.
        let report = load_bytes(PanicAfter::new(bytes), |_, _, _, relative, _| {
            relative.starts_with("settings/")
        });
        let error = report.error.expect("settings class cap");
        assert!(error.contains(ferroan_diag::OAR_SETTINGS_BYTES), "{error}");
        assert!(!error.contains(ferroan_diag::OAR_MEMBER_BYTES), "{error}");
        assert_eq!(limit_hits(ferroan_diag::OAR_SETTINGS_BYTES), before + 1);
        assert!(
            report
                .entries
                .iter()
                .all(|entry| entry.path != "settings/a.ini"),
            "the refused member was retained"
        );
    }

    #[test]
    fn a_skipped_member_past_its_class_cap_is_not_a_class_hit() {
        let mut bytes = tar_member("archive.xml", control_xml());
        let declared = i32::try_from(tar::MAX_TERRAIN_BYTES).unwrap() + 1;
        bytes.extend(header_only("terrains/notes.txt", declared));
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_BYTES);
        let report = load_bytes(Cursor::new(bytes), |_, _, _, _, _| false);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_BYTES), before);
        let terrain = report
            .entries
            .iter()
            .find(|entry| entry.path == "terrains/notes.txt")
            .unwrap();
        assert!(terrain.body.is_empty());
    }

    #[test]
    fn member_bytes_is_checked_before_the_class_cap() {
        let mut bytes = tar_member("archive.xml", control_xml());
        let declared = i32::try_from(tar::MAX_MEMBER_BYTES).unwrap() + 1;
        bytes.extend(header_only("terrains/r.r32", declared));
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_MEMBER_BYTES);
        let class_before = limit_hits(ferroan_diag::OAR_TERRAIN_BYTES);
        let member_before = limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER);
        let report = load_bytes(PanicAfter::new(bytes), |_, _, _, _, _| true);
        let error = report.error.expect("member cap");
        assert!(error.contains(ferroan_diag::OAR_MEMBER_BYTES), "{error}");
        assert!(!error.contains(ferroan_diag::OAR_TERRAIN_BYTES), "{error}");
        assert!(!error.contains(ferroan_diag::OAR_TERRAIN_MEMBER), "{error}");
        assert_eq!(limit_hits(ferroan_diag::OAR_MEMBER_BYTES), before + 1);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_BYTES), class_before);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), member_before);
    }

    fn refuse_raw(path: &str) {
        let declared = i32::try_from(tar::MAX_TERRAIN_MEMBER_BYTES).unwrap() + 1;
        let mut bytes = tar_member("archive.xml", control_xml());
        bytes.extend(header_only(path, declared));
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER);
        let class_before = limit_hits(ferroan_diag::OAR_TERRAIN_BYTES);
        let report = load_bytes(PanicAfter::new(bytes), |_, _, _, _, _| true);
        let error = report.error.expect("terrain member cap");
        assert!(
            error.contains(ferroan_diag::OAR_TERRAIN_MEMBER),
            "{path}: {error}"
        );
        assert!(!error.contains(ferroan_diag::OAR_TERRAIN_BYTES), "{error}");
        assert!(!error.contains(ferroan_diag::OAR_MEMBER_BYTES), "{error}");
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before + 1);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_BYTES), class_before);
    }

    #[test]
    fn an_oversized_raw_member_is_refused_before_the_body() {
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        refuse_raw("terrains/r.r32");
        refuse_raw("terrains/r.f32");
    }

    /// `load_oar_terrain` reads a raw member on `TerrainAction::Merge`.
    /// Changing `Merge => true` to `false` makes this read the body.
    fn refuse_merging(merge: bool, merge_terrain: bool) {
        let declared = i32::try_from(tar::MAX_TERRAIN_MEMBER_BYTES).unwrap() + 1;
        let mut bytes = tar_member("archive.xml", control_xml());
        bytes.extend(header_only("terrains/r.r32", declared));
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER);
        let class_before = limit_hits(ferroan_diag::OAR_TERRAIN_BYTES);
        let mut job = flat_job(merge, merge_terrain);
        let report = load_merging(PanicAfter::new(bytes), &mut job);
        let error = report.error.expect("terrain member cap");
        assert!(
            error.contains(ferroan_diag::OAR_TERRAIN_MEMBER),
            "merge={merge} merge_terrain={merge_terrain}: {error}"
        );
        assert!(!error.contains(ferroan_diag::OAR_TERRAIN_BYTES), "{error}");
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before + 1);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_BYTES), class_before);
        assert!(job.decoded_edge.is_none());
    }

    #[test]
    fn an_oversized_member_on_the_merge_path_is_refused_before_the_body() {
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        refuse_merging(false, false);
    }

    #[test]
    fn an_oversized_member_merged_with_terrain_is_refused_before_the_body() {
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        refuse_merging(true, true);
    }

    #[test]
    fn a_merge_without_merge_terrain_skips_an_oversized_member() {
        let declared = i32::try_from(tar::MAX_TERRAIN_MEMBER_BYTES).unwrap() + 1;
        let mut bytes = tar_member("archive.xml", control_xml());
        bytes.extend(header_only("terrains/r.r32", declared));
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER);
        let mut job = flat_job(true, false);
        let report = load_merging(Cursor::new(bytes), &mut job);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before);
        assert_eq!(job.maps[&one_region().id].cells()[0], 21.0);
        assert!(job.decoded_edge.is_none());
    }

    const TWO_REGIONS: &[u8] = b"<archive major_version=\"1\" minor_version=\"0\">\n\
            <regions><row><region>\n\
            <id>11111111-1111-1111-1111-111111111111</id>\n\
            <dir>west</dir>\n\
            <size_in_meters>256,256</size_in_meters>\n\
            </region><region>\n\
            <id>22222222-2222-2222-2222-222222222222</id>\n\
            <dir>east</dir>\n\
            <size_in_meters>256,256</size_in_meters>\n\
            </region></row></regions></archive>";

    #[test]
    fn another_regions_oversized_terrain_is_skipped_before_the_cap() {
        let declared = i32::try_from(tar::MAX_TERRAIN_MEMBER_BYTES).unwrap() + 1;
        let mut bytes = tar_member("archive.xml", TWO_REGIONS);
        bytes.extend(header_only("regions/east/terrains/r.r32", declared));
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER);
        let mut job = flat_job(false, false);
        let report = load_merging(Cursor::new(bytes), &mut job);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before);
        assert!(job.decoded_edge.is_none());
        assert_eq!(job.maps[&one_region().id].cells()[0], 21.0);
    }

    #[test]
    fn the_terrain_member_cap_uses_an_ordinal_suffix() {
        let declared = i32::try_from(tar::MAX_TERRAIN_MEMBER_BYTES).unwrap() + 1;
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER);
        for path in [
            "terrains/a.r32\u{200b}",
            "terrains/a.r\u{ad}32",
            "terrains/a.r32\u{0}",
            "terrains/a.R32",
        ] {
            assert!(tar::terrain_member_limit(path, declared).is_ok(), "{path}");
        }
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before);
        assert!(tar::terrain_member_limit("terrains/a.r32", declared).is_err());
        assert!(tar::terrain_member_limit("terrains/a.f32", declared).is_err());
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before + 2);

        let mut bytes = tar_member("archive.xml", control_xml());
        bytes.extend(header_only("terrains/a.R32", declared));
        let report = load_bytes(Cursor::new(bytes), |_, _, _, _, _| false);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before + 2);
    }

    fn small_raw(name: &str) -> Vec<u8> {
        let body = vec![0u8; 256 * 256 * 4];
        let mut bytes = tar_member("archive.xml", control_xml());
        bytes.extend(tar_member(name, &body));
        bytes
    }

    fn one_region() -> SimulatorRegion {
        SimulatorRegion {
            id: Uuid::nil(),
            loc_x: 0,
            loc_y: 0,
        }
    }

    #[test]
    fn a_raw_member_under_the_cap_is_merged() {
        for (name, merge, merge_terrain) in [
            ("terrains/h.r32", false, false),
            ("terrains/h.f32", true, true),
        ] {
            let bytes = small_raw(name);
            let mut job = flat_job(merge, merge_terrain);
            let root = one_region();
            let report = load_oar_terrain(&root, &[root], &bytes, OarSource::TarNoSeek, &mut job);
            assert!(report.error.is_none(), "{name}: {:?}", report.error);
            assert_eq!(job.decoded_edge, Some(256), "{name}");
            assert_eq!(job.maps[&one_region().id].cells()[0], 0.0, "{name}");
            let kept = report
                .entries
                .iter()
                .find(|entry| entry.path == name)
                .unwrap();
            assert!(kept.body.is_empty(), "{name}");
        }
    }

    async fn open_region_store() -> (ferroan_testkit::TempDir, String, ferroan_db::Pool) {
        let dir = ferroan_testkit::TempDir::new("ferroan-oar-baked");
        let path = dir.path().join("RegionStore.db");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/db/sqlite/RegionStore.db");
        std::fs::copy(&fixture, &path).unwrap();
        let connection = format!("URI=file:{};UseUTF16Encoding=True", path.display());
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        (dir, connection, pool)
    }

    #[tokio::test]
    async fn each_member_bakes_its_resolved_scene_before_the_walk_advances() {
        let (_dir, _, pool) = open_region_store().await;
        let db = pool.sqlite().unwrap();
        sqlx::query("CREATE TABLE writes (region TEXT, revision INTEGER, heightfield BLOB)")
            .execute(db)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TRIGGER observe_bake AFTER INSERT ON bakedterrain BEGIN
                INSERT INTO writes VALUES (NEW.RegionUUID, NEW.Revision, NEW.Heightfield); END",
        )
        .execute(db)
        .await
        .unwrap();
        let west = SimulatorRegion {
            id: Uuid::from_u128(1),
            loc_x: 0,
            loc_y: 0,
        };
        let east = SimulatorRegion {
            id: Uuid::from_u128(2),
            loc_x: 1,
            loc_y: 0,
        };
        let scenes = [west, east];
        let mut job = flat_job(false, false);
        job.maps.clear();
        for scene in scenes {
            job.maps.insert(
                scene.id,
                crate::InitialTerrain::Flat.generate(256, 256).unwrap(),
            );
        }
        let control = tar_member("archive.xml", TWO_REGIONS);
        let mut archive = control.clone();
        for (dir, height) in [("west", 1f32), ("east", 2.0), ("west", 3.0)] {
            archive.extend(tar_member(
                &format!("regions/{dir}/terrains/r.r32"),
                &height.to_le_bytes().repeat(256 * 256),
            ));
        }
        // Reuse the maps for the control-only load to catch stale merge state.
        for bytes in [&archive, &control] {
            let report = load_oar_terrain_baked(
                &pool,
                &west,
                &scenes,
                bytes,
                OarSource::TarNoSeek,
                &mut job,
            )
            .await
            .unwrap();
            assert!(report.error.is_none(), "{:?}", report.error);
            let writes: Vec<(String, i32, Vec<u8>)> =
                sqlx::query_as("SELECT region, revision, heightfield FROM writes ORDER BY rowid")
                    .fetch_all(db)
                    .await
                    .unwrap();
            let mut trace = Vec::new();
            for (id, revision, blob) in writes {
                let name = match Uuid::parse_str(&id).unwrap() {
                    id if id == west.id => "west",
                    id if id == east.id => "east",
                    id => panic!("unexpected destination {id}"),
                };
                let map = crate::Heightmap::from_blob(revision, &blob, 256, 256).unwrap();
                trace.push(format!("baked {name} {}", map.cells()[0]));
            }
            let pin = include_str!("../../../../fixtures/terrain-member/cases.txt");
            assert_eq!(
                trace,
                pin.lines()
                    .filter(|s| s.starts_with("baked "))
                    .collect::<Vec<_>>()
            );
            for (id, height) in [(west.id, 3.0), (east.id, 2.0)] {
                let baked = crate::store::read_baked_terrain(&pool, id, 256, 256)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!(baked.cells()[0], height);
                assert_eq!(job.maps[&id].cells()[0], height);
                assert!(
                    crate::store::read_terrain(&pool, id, 256, 256)
                        .await
                        .unwrap()
                        .is_none()
                );
            }
        }
        // A failed east write must stop the walk before the second west merge.
        sqlx::query(&format!(
            "CREATE TRIGGER fail_east BEFORE INSERT ON bakedterrain
                WHEN NEW.RegionUUID = '{}' BEGIN SELECT RAISE(ABORT, 'east write failed'); END",
            east.id
        ))
        .execute(db)
        .await
        .unwrap();
        let error = load_oar_terrain_baked(
            &pool,
            &west,
            &scenes,
            &archive,
            OarSource::TarNoSeek,
            &mut job,
        )
        .await
        .unwrap_err();
        assert!(error.to_string().contains("east write failed"), "{error}");
        assert_eq!(job.maps[&west.id].cells()[0], 1.0);
        let baked = crate::store::read_baked_terrain(&pool, west.id, 256, 256)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(baked.cells()[0], 1.0);
        pool.close().await;
    }

    #[tokio::test]
    async fn a_successful_merge_stores_the_baked_row_and_leaves_the_live_row() {
        let (_dir, connection, pool) = open_region_store().await;
        let region = one_region().id;
        let mut job = flat_job(false, false);
        crate::store::store_terrain(&pool, region, &job.maps[&region])
            .await
            .unwrap();
        let bytes = small_raw("terrains/h.r32");
        let root = one_region();
        let report = load_oar_terrain_baked(
            &pool,
            &root,
            &[root],
            &bytes,
            OarSource::TarNoSeek,
            &mut job,
        )
        .await
        .unwrap();
        assert!(report.error.is_none(), "{:?}", report.error);
        assert!(job.maps[&one_region().id].any_patch_tainted());
        let baked = crate::store::read_baked_terrain(&pool, region, 256, 256)
            .await
            .unwrap()
            .unwrap();
        assert!(baked.taints_are_clear());
        assert!(baked.cells().iter().all(|cell| *cell == 0.0));
        let live = crate::store::read_terrain(&pool, region, 256, 256)
            .await
            .unwrap()
            .unwrap();
        assert!(live.cells().iter().all(|cell| *cell == 21.0));
        assert!(
            !crate::store::save_terrain_on_tick(&pool, region, job.maps.get_mut(&region).unwrap())
                .await
                .unwrap()
        );
        let still = crate::store::read_terrain(&pool, region, 256, 256)
            .await
            .unwrap()
            .unwrap();
        assert!(still.cells().iter().all(|cell| *cell == 21.0));

        pool.close().await;
        let reopened =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let baked = crate::store::read_baked_terrain(&reopened, region, 256, 256)
            .await
            .unwrap()
            .unwrap();
        assert!(baked.cells().iter().all(|cell| *cell == 0.0));
        let live = crate::store::read_terrain(&reopened, region, 256, 256)
            .await
            .unwrap()
            .unwrap();
        assert!(live.cells().iter().all(|cell| *cell == 21.0));

        job.maps.get_mut(&region).unwrap().check_terrain_updates();
        assert!(
            crate::store::save_terrain_on_tick(
                &reopened,
                region,
                job.maps.get_mut(&region).unwrap()
            )
            .await
            .unwrap()
        );
        let written = crate::store::read_terrain(&reopened, region, 256, 256)
            .await
            .unwrap()
            .unwrap();
        assert!(written.cells().iter().all(|cell| *cell == 0.0));
        let baked = crate::store::read_baked_terrain(&reopened, region, 256, 256)
            .await
            .unwrap()
            .unwrap();
        assert!(baked.cells().iter().all(|cell| *cell == 0.0));
        reopened.close().await;
    }

    #[test]
    fn a_merge_without_merge_terrain_skips_a_small_raw_member() {
        let bytes = small_raw("terrains/h.r32");
        let mut job = flat_job(true, false);
        let root = one_region();
        let report = load_oar_terrain(&root, &[root], &bytes, OarSource::TarNoSeek, &mut job);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert!(job.decoded_edge.is_none());
        assert_eq!(job.maps[&one_region().id].cells()[0], 21.0);
    }

    #[test]
    fn a_raw_member_at_the_cap_is_decoded_and_merged() {
        let declared = i32::try_from(tar::MAX_TERRAIN_MEMBER_BYTES).unwrap();
        let mut prefix = tar_member("archive.xml", control_xml());
        prefix.extend(header_only("terrains/edge.r32", declared));
        let reader = ZeroAfter {
            prefix,
            zeros: u64::from(declared as u32),
            at: 0,
        };
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER);
        let mut job = flat_job(false, false);
        let report = load_merging(reader, &mut job);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before);
        let recorded = recorded_terrain_edge();
        assert_eq!(recorded, 4096);
        assert_eq!(job.decoded_edge, Some(recorded));
        assert_eq!(job.maps[&one_region().id].width(), 256);
        assert_eq!(job.maps[&one_region().id].cells()[0], 0.0);
        let kept = report
            .entries
            .iter()
            .find(|entry| entry.path == "terrains/edge.r32")
            .unwrap();
        assert!(kept.body.is_empty());
    }

    #[test]
    fn a_control_file_past_its_cap_is_refused_before_the_body() {
        let declared = i32::try_from(tar::MAX_CONTROL_BYTES).unwrap() + 1;
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_CONTROL_BYTES);
        let report = load_bytes(
            PanicAfter::new(header_only("archive.xml", declared)),
            |_, _, _, _, _| true,
        );
        let error = report.error.expect("control cap");
        assert!(error.contains(ferroan_diag::OAR_CONTROL_BYTES), "{error}");
        assert_eq!(limit_hits(ferroan_diag::OAR_CONTROL_BYTES), before + 1);
    }

    #[test]
    fn a_keep_callback_stores_only_the_member_it_names() {
        let mut bytes = tar_member("archive.xml", control_xml());
        bytes.extend(tar_member("notes/a.txt", b"hello"));
        bytes.extend(tar_member("notes/b.txt", b"world"));
        let report = load_bytes(Cursor::new(bytes), |path, _, _, _, _| {
            path.ends_with("b.txt")
        });
        assert!(report.error.is_none(), "{:?}", report.error);
        let body = |path: &str| {
            report
                .entries
                .iter()
                .find(|entry| entry.path == path)
                .unwrap()
                .body
                .clone()
        };
        assert!(body("notes/a.txt").is_empty());
        assert_eq!(body("notes/b.txt"), b"world");
    }

    #[test]
    fn keep_sees_the_region_relative_path_and_use_entry() {
        let mut bytes = tar_member("archive.xml", control_xml());
        bytes.extend(tar_member("notes/b.txt", b"world"));
        let report = load_bytes(
            Cursor::new(bytes),
            |_path, _kind, _size, relative, use_entry| {
                assert_eq!(relative, "notes/b.txt");
                assert!(use_entry);
                true
            },
        );
        assert!(report.error.is_none(), "{:?}", report.error);
        let kept = report
            .entries
            .iter()
            .find(|entry| entry.path == "notes/b.txt")
            .unwrap();
        assert_eq!(kept.body, b"world");
        assert_eq!(kept.relative, "notes/b.txt");
        assert!(kept.use_entry);
    }

    fn tar_file(path: &str, data: &[u8]) -> Vec<u8> {
        let mut header = vec![0u8; 512];
        header[..path.len()].copy_from_slice(path.as_bytes());
        let size = format!("{:011o}", data.len());
        header[124..135].copy_from_slice(size.as_bytes());
        header[156] = b'0';
        header.extend(data);
        if !data.len().is_multiple_of(512) {
            header.extend(vec![0u8; 512 - (data.len() % 512)]);
        }
        header.extend(vec![0u8; 1024]);
        header
    }

    fn region_of(value: &Value) -> SimulatorRegion {
        SimulatorRegion {
            id: Uuid::parse_str(value["id"].as_str().unwrap()).unwrap(),
            loc_x: value["loc_x"].as_u64().unwrap() as u32,
            loc_y: value["loc_y"].as_u64().unwrap() as u32,
        }
    }

    fn source_of(name: &str) -> OarSource {
        match name {
            "gzip-path" => OarSource::GzipPath,
            "tar-seek" => OarSource::TarSeek,
            "tar-noseek" => OarSource::TarNoSeek,
            other => panic!("unknown oar source {other}"),
        }
    }

    fn report_value(report: &OarReport) -> Value {
        json!({
            "error": report.error,
            "creation_time": report.creation_time,
            "default_original_id": report.default_original_id,
            "multi_region": report.multi_region,
            "control_loaded": report.control_loaded,
            "incoming_size_bits": report.incoming_size_bits,
            "scene_count": report.scene_count,
            "loaded_scenes": report.loaded_scenes.iter().map(Uuid::to_string).collect::<Vec<_>>(),
            "regions": report.regions.iter().map(region_value).collect::<Vec<_>>(),
            "entries": report.entries.iter().map(entry_value).collect::<Vec<_>>(),
        })
    }

    fn region_value(region: &ArchivedRegion) -> Value {
        json!({
            "directory": region.directory,
            "original_id": region.original_id,
            "loc_x": region.loc_x,
            "loc_y": region.loc_y,
            "size_bits": region.size_bits,
            "scene_id": region.scene_id.map(|id| id.to_string()),
        })
    }

    fn entry_value(entry: &OarEntry) -> Value {
        json!({
            "path": entry.path,
            "type": entry.kind,
            "use": entry.use_entry,
            "scene_id": entry.scene_id.map(|id| id.to_string()),
            "relative": entry.relative,
        })
    }

    /// Pin8's record, adjusted where Ferroan deliberately differs.
    /// A throw carries the event's empty scene list (`OarFileLoaded`). Compact XML that
    /// skips the next element is loaded (D132). A culture-sensitive region
    /// prefix is compared ordinally (D133, TB196). Where both sides refuse a
    /// third-review control file, the error text stays Ferroan's (D146).
    fn expected(case: &Value) -> Value {
        let mut value = case.clone();
        let object = value.as_object_mut().unwrap();
        for key in [
            "name",
            "archive",
            "source",
            "root",
            "scenes",
            "dearchive_fired",
            "dearchive_scenes",
            "dearchive_error",
            "dearchive_thrown",
        ] {
            object.remove(key);
        }
        if !case["error"].is_null() {
            let error = case["name"]
                .as_str()
                .and_then(recorded_error)
                .map(Value::from)
                .unwrap_or_else(|| case["dearchive_error"].clone());
            object.insert("error".to_string(), error);
            object.insert("loaded_scenes".to_string(), json!([]));
        }
        match case["name"].as_str() {
            Some("compact-skip") => {
                let id = json!("11111111-1111-1111-1111-111111111111");
                object.insert("default_original_id".to_string(), id.clone());
                object["regions"][0]["original_id"] = id;
            }
            Some("rv-compact-multi") => {
                object.insert("scene_count".to_string(), json!(3));
                object.insert(
                    "loaded_scenes".to_string(),
                    json!([
                        "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa",
                        "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb"
                    ]),
                );
                object.insert(
                    "regions".to_string(),
                    json!([
                        region_row(
                            "1_1_West",
                            "11111111-1111-1111-1111-111111111111",
                            0,
                            0,
                            256.0,
                            Some("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa")
                        ),
                        region_row(
                            "3_1_East_Isle",
                            "22222222-2222-2222-2222-222222222222",
                            2,
                            0,
                            512.0,
                            Some("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb")
                        ),
                        region_row(
                            "1_3_North",
                            "33333333-3333-3333-3333-333333333333",
                            0,
                            2,
                            256.0,
                            None
                        ),
                    ]),
                );
                object["entries"][1]["use"] = json!(true);
                object["entries"][1]["scene_id"] = json!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
            }
            Some("rv-two-dirs") => {
                let mut alias = object["regions"][0].clone();
                alias["directory"] = json!("alias");
                object["regions"].as_array_mut().unwrap().insert(1, alias);
                object.insert("scene_count".to_string(), json!(4));
                object["entries"][1]["use"] = json!(true);
                object["entries"][1]["scene_id"] = json!("aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa");
            }
            Some("rv-ignorable-path") => {
                let path = object["entries"][1]["path"].clone();
                object["entries"][1]["scene_id"] = Value::Null;
                object["entries"][1]["relative"] = path;
            }
            _ => {}
        }
        value
    }

    fn region_row(
        directory: &str,
        original_id: &str,
        loc_x: i32,
        loc_y: i32,
        metres: f32,
        scene_id: Option<&str>,
    ) -> Value {
        json!({
            "directory": directory,
            "original_id": original_id,
            "loc_x": loc_x,
            "loc_y": loc_y,
            "size_bits": [net_component(metres), net_component(metres), 0],
            "scene_id": scene_id,
        })
    }

    fn net_component(value: f32) -> i32 {
        value.to_bits() as i32
    }

    /// Every source fires the loaded event. A throw's scene list is empty.
    fn assert_event(case: &Value, report: &OarReport, name: &str) {
        assert!(case["dearchive_fired"].as_bool().unwrap(), "{name}");
        assert!(case["dearchive_thrown"].is_null(), "{name}");
        if case["error"].is_null() {
            return;
        }
        assert!(
            case["dearchive_scenes"].as_array().unwrap().is_empty(),
            "{name}"
        );
        assert!(report.loaded_scenes.is_empty(), "{name}");
        assert_eq!(
            report.error.as_deref(),
            recorded_error(name).or_else(|| case["dearchive_error"].as_str()),
            "{name}"
        );
    }

    /// D146. Both sides refuse these archives. The text is Ferroan's.
    fn recorded_error(name: &str) -> Option<&'static str> {
        match name {
            "p3-attr-lt" => Some("The input string '8<' was not in a correct format."),
            "p3-attr-entity" => Some("Reference to undeclared entity 'foo'. Line 2, position 44."),
            "p3-cdata-root" => Some("Data at the root level is invalid. Line 2, position 10."),
            "p3-comment-unclosed" => Some(
                "Unexpected end of file has occurred. The following elements are not closed: \
                 archive. Line 11, position 10.",
            ),
            "p3-lone-cr" => Some("Data at the root level is invalid. Line 1, position 340."),
            "p3-end-attr" => Some(
                "Unexpected end of file has occurred. The following elements are not closed: \
                 creation_info, archive. Line 6, position 19.",
            ),
            "p3-cut-attr" => Some("Unexpected end of file has occurred. Line 2, position 44."),
            "p3-cut-name" => Some(
                "Unexpected end of file has occurred. The following elements are not closed: \
                 archive. Line 3, position 8.",
            ),
            _ => None,
        }
    }
}

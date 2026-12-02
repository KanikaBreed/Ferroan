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
//     (terrains/ member 498–501, LoadTerrain MergeWithBounding 1276–1281)
//   Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs
//     (LoadFromStream 480–493)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! OAR control file and the region a path belongs to.
//!
//! `load_oar` is `FindAndLoadControlFile` plus the `GetRegionFromPath` test
//! `DearchiveRegion` applies to every later member. The walk decides from the
//! path and the declared size, then reads or skips. `load_oar` keeps no member
//! body after the control file. Objects, parcels, settings and assets stay
//! with their own rows. A `terrains/` `.r32` or `.f32` member the walk will
//! read is refused above 75,759,615 bytes before the body is read
//! (`oar.terrain-member`). A member Pin9 skips is skipped first, and the load
//! completes. [`load_oar_terrain`] merges a member that passes that cap.
//! [`load_oar_terrain_baked`] then stores the baked row and leaves the live
//! row for the deferred tick. A throw reports
//! an empty scene list. The regions parsed before a throw that happens after
//! the control file stay on the report.

mod console;
mod control;
mod tar;
mod xml_text;

pub use console::{LoadOarOptions, LoadOarParse, LoadOarRegion, parse_load_oar};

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
/// raw-member cap. A raw member that is loaded is decoded and merged into `map`.
#[derive(Clone, Debug)]
pub struct OarTerrain {
    pub merge: bool,
    pub merge_terrain: bool,
    pub displacement: [f32; 3],
    pub rotation_degrees: f32,
    pub bounding_origin: [f32; 2],
    pub bounding_size: [f32; 2],
    pub map: crate::Heightmap,
    /// Trimmed edge of the last raw member this walk decoded.
    pub decoded_edge: Option<i32>,
    /// Successful merges this walk. [`load_oar_terrain_baked`] stores the
    /// baked row once this is non-zero. The live row is not written here.
    pub merges: u32,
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
    load_sourced(root, scenes, bytes, source, keep, None)
}

/// [`load_oar`] that also merges each selected raw terrain member into `terrain.map`.
///
/// The walk does not parse the console line. `terrain.merge` skips `terrains/`
/// members unless `terrain.merge_terrain` is set, and that skip happens before
/// `oar.terrain-member`. Another region's terrain is skipped the same way.
/// A raw member this load will read is refused above 75,759,615 bytes before
/// the body is read.
pub fn load_oar_terrain(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
    terrain: &mut OarTerrain,
) -> OarReport {
    load_sourced(
        root,
        scenes,
        bytes,
        source,
        |_, _, _, _, _| false,
        Some(terrain),
    )
}

/// [`load_oar_terrain`], then `store_loaded_baked_terrain` when a raw member
/// merged. Pin9 calls `UpdateBakedMap` immediately after `MergeWithBounding`
/// (`TerrainModule.cs` 491–493, 752–758). The live `terrain` row stays for
/// `save_terrain_on_tick`.
pub async fn load_oar_terrain_baked(
    pool: &ferroan_db::Pool,
    region: Uuid,
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
    terrain: &mut OarTerrain,
) -> Result<OarReport, crate::error::TerrainError> {
    let report = load_oar_terrain(root, scenes, bytes, source, terrain);
    if terrain.merges > 0 {
        crate::store::store_loaded_baked_terrain(pool, region, &terrain.map).await?;
    }
    Ok(report)
}

fn load_sourced<K>(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
    keep: K,
    terrain: Option<&mut OarTerrain>,
) -> OarReport
where
    K: FnMut(&str, &str, i32, &str, bool) -> bool,
{
    match source {
        OarSource::GzipPath => load_from(
            root,
            scenes,
            tar::Session::new(MultiGzDecoder::new(bytes)),
            true,
            || tar::Session::new(MultiGzDecoder::new(bytes)),
            keep,
            terrain,
        ),
        OarSource::TarSeek => load_from(
            root,
            scenes,
            tar::Session::new(Cursor::new(bytes)),
            true,
            || tar::Session::new(Cursor::new(bytes)),
            keep,
            terrain,
        ),
        OarSource::TarNoSeek => load_from(
            root,
            scenes,
            tar::Session::new(Cursor::new(bytes)),
            false,
            || tar::Session::new(Cursor::new(bytes)),
            keep,
            terrain,
        ),
    }
}

fn load_from<R, F, K>(
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    mut session: tar::Session<R>,
    can_reopen: bool,
    reopen: F,
    mut keep: K,
    terrain: Option<&mut OarTerrain>,
) -> OarReport
where
    R: Read,
    F: FnOnce() -> tar::Session<R>,
    K: FnMut(&str, &str, i32, &str, bool) -> bool,
{
    let mut incoming = control::default_size_bits();
    let found = match find_control(&mut session) {
        Ok(found) => found,
        Err(error) => return empty_report(Some(error)),
    };
    let Some(control_body) = found.body else {
        return empty_report(Some(MISSING_CONTROL.to_string()));
    };
    let mut state = control::fresh_scenes();
    if let Err(error) = control::load_control(&control_body, &mut state, &mut incoming) {
        return control_failure(error, incoming);
    }
    state.match_simulator(root, scenes);
    if found.late {
        if !can_reopen {
            return report_of(
                state.finish(Some(SEEK_ERROR.to_string()), true, incoming),
                Vec::new(),
            );
        }
        session = reopen();
    }
    let (entries, error) = walk(&mut session, &state, &mut keep, terrain);
    report_of(state.finish(error, true, incoming), entries)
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

fn merge_raw_member(job: &mut OarTerrain, body: &[u8]) -> Result<(), String> {
    let incoming = crate::load_raw32(body).map_err(|error| error.to_string())?;
    let (size_x, size_y) = crate::clip_bounding_size(
        job.map.width(),
        job.map.height(),
        job.bounding_size[0],
        job.bounding_size[1],
    );
    crate::merge_with_bounding(
        &mut job.map,
        &incoming,
        job.displacement,
        job.rotation_degrees,
        job.bounding_origin,
        [size_x, size_y],
    )
    .map_err(|error| error.to_string())?;
    job.decoded_edge = Some(incoming.width());
    // Pin9 `UpdateBakedMap` runs here, before the next member. The live map
    // stays tainted. [`load_oar_terrain_baked`] writes the baked row.
    job.merges = job.merges.saturating_add(1);
    Ok(())
}

fn walk<R, K>(
    session: &mut tar::Session<R>,
    state: &control::Scenes,
    keep: &mut K,
    mut terrain: Option<&mut OarTerrain>,
) -> (Vec<OarEntry>, Option<String>)
where
    R: Read,
    K: FnMut(&str, &str, i32, &str, bool) -> bool,
{
    let mut entries = Vec::new();
    loop {
        let member = match session.next_member() {
            Ok(Some(member)) => member,
            Ok(None) => return (entries, None),
            Err(error) => return (entries, Some(error)),
        };
        if let Err(error) = tar::member_limit(member.size) {
            return (entries, Some(error));
        }
        if member.kind == TYPE_DIRECTORY {
            if let Err(error) = session.skip_body() {
                return (entries, Some(error));
            }
            entries.push(OarEntry {
                path: member.path.clone(),
                kind: member.kind,
                use_entry: false,
                scene_id: None,
                relative: member.path,
                body: Vec::new(),
            });
            continue;
        }
        let (use_entry, scene_id, relative) = state.region_from_path(&member.path);
        let action = terrain_action(&relative, use_entry, terrain.as_deref());
        // Cap only a raw member this walk will read. Pin9 skips another
        // region's terrain, and `--merge` without `--merge-terrain`, and
        // those loads complete.
        let will_read = match action {
            TerrainAction::Skip => false,
            TerrainAction::Merge => true,
            TerrainAction::Defer => {
                keep(&member.path, member.kind, member.size, &relative, use_entry)
            }
        };
        if will_read && let Err(error) = tar::terrain_member_limit(&relative, member.size) {
            return (entries, Some(error));
        }
        let body = match action {
            TerrainAction::Skip => match session.skip_body() {
                Ok(()) => Vec::new(),
                Err(error) => return (entries, Some(error)),
            },
            TerrainAction::Merge => {
                if let Err(error) = tar::kept_limit(&relative, member.size) {
                    return (entries, Some(error));
                }
                let body = match session.read_body() {
                    Ok(body) => body,
                    Err(error) => return (entries, Some(error)),
                };
                let Some(job) = terrain.as_deref_mut() else {
                    return (
                        entries,
                        Some("terrain merge was requested without a map".to_string()),
                    );
                };
                if let Err(error) = merge_raw_member(job, &body) {
                    return (entries, Some(error));
                }
                Vec::new()
            }
            TerrainAction::Defer => {
                if will_read {
                    if let Err(error) = tar::kept_limit(&relative, member.size) {
                        return (entries, Some(error));
                    }
                    match session.read_body() {
                        Ok(body) => body,
                        Err(error) => return (entries, Some(error)),
                    }
                } else {
                    match session.skip_body() {
                        Ok(()) => Vec::new(),
                        Err(error) => return (entries, Some(error)),
                    }
                }
            }
        };
        entries.push(OarEntry {
            path: member.path,
            kind: member.kind,
            use_entry,
            scene_id,
            relative,
            body,
        });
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
        load_from(
            &root,
            &[root],
            tar::Session::new(bytes),
            false,
            || panic!("reopen"),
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
        load_from(
            &root,
            &[root],
            tar::Session::new(bytes),
            false,
            || panic!("reopen"),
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
            map: crate::InitialTerrain::Flat.generate(256, 256).unwrap(),
            decoded_edge: None,
            merges: 0,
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
            text.starts_with("pin 41f18f983bb2bfc82e033fed410d361ba57d5aa4\n"),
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
        assert_eq!(job.map.cells()[0], 21.0);
        assert!(job.decoded_edge.is_none());
    }

    #[test]
    fn another_regions_oversized_terrain_is_skipped_before_the_cap() {
        let xml = b"<archive major_version=\"1\" minor_version=\"0\">\n\
            <regions><row><region>\n\
            <id>11111111-1111-1111-1111-111111111111</id>\n\
            <dir>west</dir>\n\
            <size_in_meters>256,256</size_in_meters>\n\
            </region><region>\n\
            <id>22222222-2222-2222-2222-222222222222</id>\n\
            <dir>east</dir>\n\
            <size_in_meters>256,256</size_in_meters>\n\
            </region></row></regions></archive>";
        let declared = i32::try_from(tar::MAX_TERRAIN_MEMBER_BYTES).unwrap() + 1;
        let mut bytes = tar_member("archive.xml", xml);
        bytes.extend(header_only("regions/east/terrains/r.r32", declared));
        let _guard = tar::LIMIT_TEST.lock().unwrap();
        let before = limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER);
        let mut job = flat_job(false, false);
        let report = load_merging(Cursor::new(bytes), &mut job);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(limit_hits(ferroan_diag::OAR_TERRAIN_MEMBER), before);
        assert!(job.decoded_edge.is_none());
        assert_eq!(job.map.cells()[0], 21.0);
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
            assert_eq!(job.map.cells()[0], 0.0, "{name}");
            let kept = report
                .entries
                .iter()
                .find(|entry| entry.path == name)
                .unwrap();
            assert!(kept.body.is_empty(), "{name}");
        }
    }

    #[tokio::test]
    async fn a_successful_merge_stores_the_baked_row_and_leaves_the_live_row() {
        let dir = std::env::temp_dir().join(format!(
            "ferroan-oar-baked-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("RegionStore.db");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/db/sqlite/RegionStore.db");
        std::fs::copy(&fixture, &path).unwrap();
        let connection = format!("URI=file:{};UseUTF16Encoding=True", path.display());
        let region = Uuid::from_u128(0x216b);
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let mut job = flat_job(false, false);
        crate::store::store_terrain(&pool, region, &job.map)
            .await
            .unwrap();
        let bytes = small_raw("terrains/h.r32");
        let root = one_region();
        let report = load_oar_terrain_baked(
            &pool,
            region,
            &root,
            &[root],
            &bytes,
            OarSource::TarNoSeek,
            &mut job,
        )
        .await
        .unwrap();
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(job.merges, 1);
        assert!(job.map.any_patch_tainted());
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
            !crate::store::save_terrain_on_tick(&pool, region, &mut job.map)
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

        job.map.check_terrain_updates();
        assert!(
            crate::store::save_terrain_on_tick(&reopened, region, &mut job.map)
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
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_merge_without_merge_terrain_skips_a_small_raw_member() {
        let bytes = small_raw("terrains/h.r32");
        let mut job = flat_job(true, false);
        let root = one_region();
        let report = load_oar_terrain(&root, &[root], &bytes, OarSource::TarNoSeek, &mut job);
        assert!(report.error.is_none(), "{:?}", report.error);
        assert!(job.decoded_edge.is_none());
        assert_eq!(job.map.cells()[0], 21.0);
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
        assert_eq!(job.map.width(), 256);
        assert_eq!(job.map.cells()[0], 0.0);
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

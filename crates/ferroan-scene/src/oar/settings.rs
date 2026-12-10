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
//   Source/OpenSim.Framework.Serialization/External/RegionSettingsSerializer.cs
//     (Deserialize, and the Serialize member format)
//   Source/OpenSim.Framework/RegionSettings.cs (field defaults, the property
//     setters, SpawnPoint.Parse and SpawnPoint.ToString)
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveReadRequest.cs
//     (the settings/ branch of DearchiveRegion, LoadRegionSettings)
//   Source/OpenSim.Region.CoreModules/World/Archiver/DearchiveScenesGroup.cs
//     (GetRegionFromPath, GetOriginalRegionID)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse.Types/Utils.cs (Clamp)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The `settings/` member of an OAR: its parse, the load it applies and the
//! signals it leaves for the console row.
//!
//! [`load_oar_settings`] keeps every `settings/` member a non-`--merge` load
//! reaches, and `oar.settings-bytes` (4 MiB, `docs/LIMITS.md`) bounds each
//! kept member: the walk in `oar/mod.rs` calls `tar::kept_limit` before
//! `read_body`, so a larger declared size is refused before any of it is
//! copied and `ascii_bytes` and `parse_member` only ever see a capped body.
//! The load then applies the members in archive order the way
//! `DearchiveRegion`'s settings branch does:
//! `RegionSettingsSerializer.Deserialize` followed by `LoadRegionSettings`. A
//! walk that completes runs the archive's tail for every scene a member
//! resolved to; this loader models the settings-visible half of it —
//! `LoadObjects`' last check zeroes a live telehub that no loaded object
//! matched and clears its spawn points, with no save. A walk that errors
//! applies the retained members the walk read before the error, in order —
//! the pin applies each member inline in the walk loop, so the earlier ones
//! are stored by the time a later member throws — keeps the walk error as
//! the report's error, and skips the tail, as the pin's catch returns.
//!
//! The parser reproduces the reader sequence of `Deserialize` over the raw
//! node stream, quirks included. Comments and processing instructions are
//! nodes of that stream: `Read` returns each as its own node, the section
//! loops step over them one `Read` at a time, and `ReadStartElement` and
//! `IsStartElement` step over them too — a comment directly after a content
//! read therefore costs the pin one `Read` and keeps the element after it,
//! so a loop that never saw the comment would skip that element instead.
//! `ReadStartElement` leaves the cursor after
//! the matched start tag, so a compact member skips its first child element
//! and ends that section early. A section loop ends at the first end element
//! and `ReadEndElement` consumes whatever it finds there without checking the
//! name, which turns an unknown paired element into a parse failure inside
//! `General`, `GroundTextures` or `Terrain`, and into a truncated member past
//! them. The three optional sections are three sequential `IsStartElement`
//! checks — Telehub, Environment, Estate: each skips XML whitespace (#x20,
//! #x9, #xA and #xD only), comments and processing instructions, stops
//! at the first visible node and leaves it there even when the check does not
//! match, and only the check whose name matches the node fires; a CDATA
//! section, text that is not all XML whitespace — `&#160;` among them, which
//! Rust's `trim` would call blank — an end element or any other element stops
//! all three. The
//! checks run once each, in order, so a section that appears after a
//! later-checked one is never parsed: `<Estate>` before `<Environment>`
//! leaves the Environment element unread, and so does `<Environment/>`
//! before `<Telehub>`. `Close` fails only when the stream ended with
//! elements open; trailing content after the root, including a second root,
//! is never read. Member bytes go through `Encoding.ASCII`, so every byte at
//! or above 0x80 — a `∞` symbol from the writer's UTF-8, a UTF-16 file —
//! reaches the parsers as `?`.
//!
//! The scalars follow the pinned runtime's en-US behaviour, measured against
//! the assemblies it runs: `bool.Parse` accepts only `true`/`false`
//! case-insensitively, trimmed; `int.Parse` only an optional sign and digits;
//! `double.Parse` and `float.Parse` accept the `∞` and `NaN` symbols (the
//! word `Infinity` throws) and thousands separators between digits, leniently
//! — "1,,000" is 1000 and "1," is 1, while ",000" and any comma after the
//! decimal point throw. A parsed elevation, water height or limit passes the
//! property setter's clamp, `Utils.Clamp` of OpenMetaverse.Types, whose
//! comparison ranks a NaN above every value and so stores the maximum. A zero
//! classic texture takes the shipped default at parse time; the PBR setters
//! do not substitute. `FixedSun` and `SunPosition` parse and are discarded —
//! their setters are no-ops — but a malformed value still fails the member.
//! `UUID.Parse` is the lenient form: it skips leading spaces and ignores
//! whatever follows the fixed 36- or 32-character part. `UUID.TryParse`,
//! which `viewer_environment::parse_uuid` models, accepts only spaces there;
//! the serializer calls `Parse` for every UUID field.
//!
//! [`LoadRegionSettings`] then runs in its recorded order: the environment
//! store (`EnvironmentModule.StoreOnRegion`, whose caught failures leave the
//! member applied and its `WindlightRefresh(0)` still signalled), the copy
//! list onto the live settings, `ClearSpawnPoints` plus the adds in order, the
//! creation date and id from the control file, a fresh cache id, the settings
//! save and the estate write. A save or estate database failure is not
//! caught: the walk aborts with `[ARCHIVER]: Aborting load with error in
//! archive file ...` and the remaining members are not applied. A parse
//! failure fails that member only and the walk continues, and so does the
//! null scene `GetRegionFromPath` can pass through — the `NullReferenceException`
//! it raises inside `LoadRegionSettings` is caught by its own `try`. The
//! estate merge mutates the live estate during the parse, so a later parse
//! failure leaves the partial merge in memory exactly as C# does, and nothing
//! is written for it.
//!
//! `WindlightRefresh(0)` and `sendRegionHandshakeToAll` are signals on
//! [`OarSettingsOutcome`]; the console row turns them into the viewer packets.
//! The caller seeds [`OarSceneSettings`] per loaded scene from startup: the
//! live region settings, the estate from `estate_map` when there is one, and
//! the environment module's version counter from `RegionLoaded`. A kept
//! member whose scene has no seeded state aborts the walk, a state C# cannot
//! represent. A parse-failure subject on the outcome is either the reader's
//! own -- the pin's `XmlException` texts, recorded in
//! `fixtures/oar-control/load.json`, unbounded because all they carry is what
//! `oar.settings-bytes` lets a member hold -- or a description this file
//! raises. The latter are Ferroan's own and bound every quote in them: element
//! text and an element name to 80 characters through `quoted`, and a member
//! path to `oar.path-bytes` on the way in. The spawn list is bounded by the
//! kept-member cap on the way in and by `region.spawn-points` on the write, as
//! every other path.

use std::collections::HashMap;

use ferroan_db::Pool;
use uuid::Uuid;

use super::control::ascii_bytes;
use super::xml_text::{Event, StartEl, XmlText};
use super::{OarEntry, OarReport, OarSource, SimulatorRegion, load_oar_with};
use crate::environment::{StoreOnRegionOutcome, store_on_region};
use crate::estate::EstateError;
use crate::estate_store::{StoredEstate, write_estate};
use crate::settings::{
    DEFAULT_TEXTURES, RegionSettings, SpawnPoint, clamp_csharp, store_region_settings,
};
use crate::viewer_environment::{ViewerEnvironment, parse_uuid_ignoring_tail};

/// `Constants.MinTerrainHeightmap` and `MaxTerrainHeightmap` (`Constants.cs`),
/// which the elevation setters take as doubles.
const MIN_TERRAIN: f64 = -100.0;
const MAX_TERRAIN: f64 = 4000.0;
const MIN_WATER: f64 = 0.0;
const MAX_WATER: f64 = 8000.0;
const RAISE_MIN: f64 = 0.0;
const RAISE_MAX: f64 = 200.0;
const LOWER_MIN: f64 = -200.0;
const LOWER_MAX: f64 = 0.0;

/// The caller's live-scene state for a settings load, seeded at region
/// startup. [`load_oar_settings`] mutates it and writes the store.
#[derive(Clone, Debug, Default)]
pub struct OarSettings {
    /// `--merge`: the walk skips every `settings/` member, as `!m_merge`
    /// does.
    pub merge: bool,
    /// One entry per loaded scene. A kept member whose scene is missing
    /// aborts the walk.
    pub scenes: HashMap<Uuid, OarSceneSettings>,
}

/// One scene's live state during a settings load.
#[derive(Clone, Debug)]
pub struct OarSceneSettings {
    /// The live region settings the copy list writes onto.
    pub settings: RegionSettings,
    /// The live estate the `Estate` section merges into, when the region has
    /// an `estate_map` row. `None` records the write as skipped.
    pub estate: Option<StoredEstate>,
    /// The environment module's version counter, the startup `RegionLoaded`
    /// result. `StoreOnRegion` continues from it and the outcome replaces it.
    pub environment_version: i32,
}

/// The walk result: the control-file report plus one outcome per kept member.
#[derive(Debug)]
pub struct OarSettingsLoad {
    /// `load_oar_with`'s report. `error` carries a walk abort, including the
    /// `[ARCHIVER]: Aborting load...` of a failed save or estate write.
    pub report: OarReport,
    /// One outcome per kept `settings/` member, in archive order, stopping at
    /// the member that aborted the walk.
    pub outcomes: Vec<OarSettingsOutcome>,
}

/// What one kept member did.
#[derive(Debug)]
pub struct OarSettingsOutcome {
    /// The tar member path.
    pub path: String,
    /// The live scene the member resolved to. `None` is the null scene the
    /// path gate can pass through; the member fails as the caught
    /// `NullReferenceException` does.
    pub scene: Option<Uuid>,
    /// The full load ran: parse, environment store, copy, save, estate write
    /// and both signals. `LoadRegionSettings` returns this as `true`.
    pub applied: bool,
    /// The parse failure, the subject of C#'s `Could not parse region
    /// settings file` log line. `None` when the parse succeeded.
    pub parse_error: Option<String>,
    /// The environment module result after `StoreOnRegion`: the counter, the
    /// stored text or removal, and the caught failure.
    pub environment: Option<StoreOnRegionOutcome>,
    /// `WindlightRefresh(0)` ran.
    pub environment_refresh: bool,
    /// What the estate write did. `None` when the parse failed before the
    /// write, or the walk aborted before it.
    pub estate: Option<OarEstateWrite>,
    /// `sendRegionHandshakeToAll` ran.
    pub handshake: bool,
}

/// The estate write behind `EstateDataServiceSafe.StoreEstateSettings`.
#[derive(Clone, Debug, PartialEq)]
pub enum OarEstateWrite {
    /// The scene has no `estate_map` row; there is no live estate to merge
    /// into and nothing is written. C# would write its default in-memory
    /// estate — a no-op update on SQLite and PostgreSQL, an id-0 insert on
    /// MySQL, which [`crate::write_estate`] refuses (recorded, not
    /// reproduced).
    Skipped,
    /// The estate row was written.
    Written,
    /// SQLite or PostgreSQL updated no row; C#'s update is the same silent
    /// no-op and its lists were still replaced.
    NoRow,
    /// The write failed. A database error aborts the walk; the other variants
    /// cannot occur for an estate this load read and leave the walk running.
    Failed(String),
}

/// `DearchiveRegion`'s settings branch for one archive: keep every
/// `settings/` member a non-merge load reaches, then apply them in archive
/// order. `state.merge` skips the members entirely, as `--merge` does. A
/// walk that completes runs the tail's settings-visible half: for each
/// scene a member resolved to, a live telehub that no loaded object matched
/// is zeroed and its spawn points cleared, with no save.
///
/// A walk error does not discard the members the walk read before it. The
/// pin calls `LoadRegionSettings` inline in the walk loop
/// (`ArchiveReadRequest.cs` 503-506), so by the time a later member throws,
/// an earlier settings member has stored its environment, saved the region
/// settings, written the estate and sent the handshake; the walk's catch
/// logs "Aborting load…" and returns (524-530), which skips the tail. The
/// retained members before the error are therefore applied in order, the
/// walk error stays the report's error, and the tail is skipped — the same
/// applied-before-the-abort rule `load_oar_assets` models for its batches.
pub async fn load_oar_settings(
    pool: &Pool,
    root: &SimulatorRegion,
    scenes: &[SimulatorRegion],
    bytes: &[u8],
    source: OarSource,
    state: &mut OarSettings,
) -> OarSettingsLoad {
    let report = load_oar_with(
        root,
        scenes,
        bytes,
        source,
        |_, _, _, relative, use_entry| {
            use_entry && !state.merge && relative.starts_with("settings/")
        },
    );
    let mut outcomes = Vec::new();
    let mut report = report;
    // The keep predicate decided retention during the walk; the same
    // predicate over the entries picks the members out again, in order. The
    // entries stop at the walk error, so this loop applies exactly the
    // members the pin applied before its catch returned.
    let retained: Vec<usize> = report
        .entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| {
            entry.use_entry && !state.merge && entry.relative.starts_with("settings/")
        })
        .map(|(index, _)| index)
        .collect();
    let mut abort: Option<String> = None;
    for index in retained {
        let outcome =
            process_member(pool, state, &report.entries[index], &report, &mut abort).await;
        outcomes.push(outcome);
        if abort.is_some() {
            break;
        }
    }
    // The DearchiveRegion tail: one context per scene any member resolved
    // to, created at dispatch before the member ran, `--merge` included,
    // and skipped by a walk abort or a walk error — the pin's catch returns
    // before the tail either way. The tail loads the scene's parcels and
    // objects — none in an archive this loader keeps — and `LoadObjects`'
    // last check then finds the live telehub missing when it is not the
    // zero UUID: it logs a warning, zeroes the telehub and clears the spawn
    // points, with no `Save`, so the stored row keeps what the member
    // saved. The objects branch that could find a telehub among the loaded
    // objects and skip the reset belongs to another item; a settings load
    // matches C# for archives without objects.
    if abort.is_none() && report.error.is_none() {
        let mut scenes: Vec<Uuid> = Vec::new();
        for entry in &report.entries {
            if let Some(scene) = entry.scene_id
                && !scenes.contains(&scene)
            {
                scenes.push(scene);
            }
        }
        for scene in scenes {
            // The caller seeds a live scene for every scene the walk can
            // match; a missing entry cannot occur.
            if let Some(live) = state.scenes.get_mut(&scene)
                && live.settings.telehub_object != Uuid::nil()
            {
                live.settings.telehub_object = Uuid::nil();
                live.settings.spawn_points.clear();
            }
        }
    }
    if let Some(error) = abort {
        report.error = Some(error);
    }
    OarSettingsLoad { report, outcomes }
}

/// `LoadRegionSettings` for one kept member. The estate merge mutates
/// `state` during the parse, so a parse failure leaves the partial merge in
/// place exactly as C# does.
async fn process_member(
    pool: &Pool,
    state: &mut OarSettings,
    entry: &OarEntry,
    report: &OarReport,
    abort: &mut Option<String>,
) -> OarSettingsOutcome {
    let mut outcome = OarSettingsOutcome {
        path: entry.path.clone(),
        scene: entry.scene_id,
        applied: false,
        parse_error: None,
        environment: None,
        environment_refresh: false,
        estate: None,
        handshake: false,
    };
    // The null scene: `LoadRegionSettings(null, ...)` dereferences the scene
    // inside its own `try`, so the member fails and the walk continues.
    let Some(scene) = entry.scene_id else {
        outcome.parse_error = Some(format!(
            "Object reference not set to an instance of an object. ({} resolved to no scene)",
            entry.path
        ));
        return outcome;
    };
    let Some(live) = state.scenes.get_mut(&scene) else {
        // C# cannot represent this state: a matched scene always has its
        // RegionInfo and settings. A caller that did not seed the scene is
        // an internal error; stop the walk as an uncaught throw would.
        *abort = Some(format!(
            "[ARCHIVER]: Aborting load with error in archive file {}: the load has no live \
             settings for scene {scene}",
            entry.path
        ));
        return outcome;
    };
    let mut parsed = match parse_member(&entry.body, &mut live.estate) {
        Ok(parsed) => parsed,
        Err(error) => {
            outcome.parse_error = Some(error);
            return outcome;
        }
    };
    // `mEnv.StoreOnRegion(regionEnv)` then `mEnv.WindlightRefresh(0)`.
    let environment = store_on_region(
        pool,
        scene,
        parsed.environment.as_mut(),
        live.environment_version,
    )
    .await;
    live.environment_version = environment.version;
    outcome.environment = Some(environment);
    outcome.environment_refresh = true;
    // The copy list, the creation fields, the fresh cache id and `Save()`.
    copy_into(
        &mut live.settings,
        parsed.settings,
        report.creation_time,
        original_id(report, scene),
    );
    if let Err(error) = store_region_settings(pool, &live.settings).await {
        *abort = Some(format!(
            "[ARCHIVER]: Aborting load with error in archive file {}: {error}",
            entry.path
        ));
        return outcome;
    }
    // `scene.EstateDataServiceSafe?.StoreEstateSettings(...)`.
    if let Some(estate) = live.estate.as_ref() {
        match write_estate(pool, estate).await {
            Ok(()) => outcome.estate = Some(OarEstateWrite::Written),
            Err(EstateError::Missing) => outcome.estate = Some(OarEstateWrite::NoRow),
            Err(EstateError::Database(error)) => {
                outcome.estate = Some(OarEstateWrite::Failed(error.to_string()));
                *abort = Some(format!(
                    "[ARCHIVER]: Aborting load with error in archive file {}: {error}",
                    entry.path
                ));
                return outcome;
            }
            Err(error) => outcome.estate = Some(OarEstateWrite::Failed(error.to_string())),
        }
    } else {
        outcome.estate = Some(OarEstateWrite::Skipped);
    }
    // `estateModule.sendRegionHandshakeToAll()` and the `true` return.
    outcome.applied = true;
    outcome.handshake = true;
    outcome
}

/// `dearchivedScenes.GetOriginalRegionID(scene.RegionInfo.RegionID)`: the
/// matched region's archived id, and the control file's default when the map
/// has no entry.
fn original_id(report: &OarReport, scene: Uuid) -> String {
    report
        .regions
        .iter()
        .find(|region| region.scene_id == Some(scene))
        .map_or_else(
            || report.default_original_id.clone(),
            |region| region.original_id.clone(),
        )
}

/// The copy list of `LoadRegionSettings`, through the property setters: the
/// elevation, water and limit setters clamp, the classic texture setter takes
/// the shipped default for a zero, and the `FixedSun` and `SunPosition`
/// setters are no-ops, so those two copies change nothing. `Maturity` is not
/// in the list and keeps its live value.
fn copy_into(
    live: &mut RegionSettings,
    parsed: RegionSettings,
    creation_time: i32,
    creation_id: String,
) {
    live.agent_limit = parsed.agent_limit;
    live.allow_damage = parsed.allow_damage;
    live.allow_land_join_divide = parsed.allow_land_join_divide;
    live.allow_land_resell = parsed.allow_land_resell;
    live.block_fly = parsed.block_fly;
    live.block_show_in_search = parsed.block_show_in_search;
    live.block_terraform = parsed.block_terraform;
    live.disable_collisions = parsed.disable_collisions;
    live.disable_physics = parsed.disable_physics;
    live.disable_scripts = parsed.disable_scripts;
    for index in 0..4 {
        live.terrain_start_heights[index] = clamp_csharp(
            parsed.terrain_start_heights[index],
            MIN_TERRAIN,
            MAX_TERRAIN,
        );
        live.terrain_height_ranges[index] = clamp_csharp(
            parsed.terrain_height_ranges[index],
            MIN_TERRAIN,
            MAX_TERRAIN,
        );
        live.terrain_textures[index] = if parsed.terrain_textures[index].is_nil() {
            Uuid::from_u128(DEFAULT_TEXTURES[index])
        } else {
            parsed.terrain_textures[index]
        };
        live.terrain_pbr[index] = parsed.terrain_pbr[index];
    }
    live.water_height = clamp_csharp(parsed.water_height, MIN_WATER, MAX_WATER);
    live.terrain_raise_limit = clamp_csharp(parsed.terrain_raise_limit, RAISE_MIN, RAISE_MAX);
    live.terrain_lower_limit = clamp_csharp(parsed.terrain_lower_limit, LOWER_MIN, LOWER_MAX);
    live.use_estate_sun = parsed.use_estate_sun;
    live.object_bonus = parsed.object_bonus;
    live.restrict_pushing = parsed.restrict_pushing;
    live.telehub_object = parsed.telehub_object;
    // FixedSun and SunPosition: the setters discard the value. SunVector and
    // the rest of the list's absences are not copied at all.
    // `ClearSpawnPoints()` then `AddSpawnPoint` each, in order.
    live.spawn_points = parsed.spawn_points;
    live.loaded_creation_datetime = creation_time;
    live.loaded_creation_id = creation_id;
    // `CacheID = UUID.Random()`.
    live.cache_id = Some(Uuid::new_v4());
}

/// What one member's parse produced: the deserialized `RegionSettings` — the
/// C# property values with the setter semantics applied — and the `regionEnv`
/// the serializer's out parameter carries.
struct Parsed {
    settings: RegionSettings,
    environment: Option<ViewerEnvironment>,
}

impl std::fmt::Debug for Parsed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parsed")
            .field("settings", &self.settings)
            .field("environment", &self.environment.as_ref().map(|_| ()))
            .finish()
    }
}

/// `new RegionSettings()`: the field initializers of `RegionSettings.cs`.
/// `RegionUUID` is `UUID.Zero`. The constructor's `CacheID = UUID.Random()`
/// and the creation fields are not observable: the copy list never reads
/// them and the load replaces them on the live settings.
fn fresh_settings() -> RegionSettings {
    RegionSettings {
        region_id: Uuid::nil(),
        block_terraform: false,
        block_fly: false,
        allow_damage: false,
        restrict_pushing: false,
        allow_land_resell: true,
        allow_land_join_divide: true,
        block_show_in_search: false,
        agent_limit: 40,
        object_bonus: 1.0,
        maturity: 0,
        disable_scripts: false,
        disable_collisions: false,
        disable_physics: false,
        terrain_textures: [Uuid::nil(); 4],
        terrain_pbr: [Uuid::nil(); 4],
        terrain_start_heights: [10.0; 4],
        terrain_height_ranges: [60.0; 4],
        water_height: 20.0,
        terrain_raise_limit: 100.0,
        terrain_lower_limit: -100.0,
        use_estate_sun: true,
        sandbox: false,
        sun_vector: [0.0; 3],
        fixed_sun: false,
        sun_position: 0.0,
        covenant: Uuid::nil(),
        covenant_datetime: 0,
        map_tile_id: Uuid::nil(),
        telehub_object: Uuid::nil(),
        parcel_tile_id: Uuid::nil(),
        god_block_search: false,
        casino: false,
        cache_id: None,
        loaded_creation_datetime: 0,
        loaded_creation_id: String::new(),
        spawn_points: Vec::new(),
    }
}

/// `RegionSettingsSerializer.Deserialize` over one member's bytes. A
/// `Err` is the exception C# catches and logs; the estate mutations already
/// made stay, as they do on the C# object.
fn parse_member(body: &[u8], estate: &mut Option<StoredEstate>) -> Result<Parsed, String> {
    let mut settings = fresh_settings();
    let mut environment = None;
    let mut cursor = Cursor {
        reader: XmlText::new(ascii_bytes(body)),
        current: None,
        eof: false,
    };
    cursor.read_start_element("RegionSettings")?;
    cursor.read_start_element("General")?;
    cursor.general_section(&mut settings)?;
    cursor.read_start_element("GroundTextures")?;
    cursor.ground_section(&mut settings)?;
    cursor.read_start_element("Terrain")?;
    cursor.terrain_section(&mut settings)?;
    cursor.optional_sections(&mut settings, &mut environment, estate)?;
    Ok(Parsed {
        settings,
        environment,
    })
}

/// `XmlTextReader`'s state the serializer's call sequence depends on: the
/// node `Read` last returned (`current`), which sits after the byte cursor
/// of the underlying reader. Each C# call is one step here: `Read` returns
/// the next node — comments and processing instructions included, each its
/// own node; `ReadStartElement` consumes a matched start tag — the current
/// node when it already is one — stepping whitespace text, comments and
/// processing instructions over, and advances, so a section loop's first
/// read steps over the element's first node; `ReadElementContentAsString`
/// consumes an element and leaves the node after its end tag current;
/// `ReadEndElement` advances past the end the loop stopped at;
/// `IsStartElement` checks the current node after the scan skips whitespace
/// text, comments and processing instructions.
struct Cursor {
    reader: XmlText,
    current: Option<Event>,
    /// The stream ended: a `Read` returned `None`. The first call has no
    /// current node either, and only this tells the two apart.
    eof: bool,
}

impl Cursor {
    /// `Read`: the next node becomes the current one. At the end of the
    /// stream an unclosed element is an error and an empty stack is `None`.
    fn read(&mut self) -> Result<(), String> {
        self.current = self.reader.next_event()?;
        self.eof = self.current.is_none();
        Ok(())
    }

    /// `ReadStartElement(name)`: a start element that is current is checked
    /// immediately, matched or not; whitespace text, comments and processing
    /// instructions are stepped over to the next node, as the pin's reader
    /// steps over all three; a non-whitespace text node, a CDATA section, an
    /// end element, a differently named start element or the end of the
    /// stream throws. The match consumes the start tag and advances, so the
    /// caller's first read lands after the element's first node.
    fn read_start_element(&mut self, name: &str) -> Result<(), String> {
        loop {
            match self.current.take() {
                Some(Event::Start(element)) if element.name == name => return self.read(),
                // `name` is one of the deserializer's literals. The found
                // name is the archive's, so it is bounded like every other
                // quote this file raises: a member can be four megabytes and
                // a name can be most of one.
                Some(Event::Start(element)) => {
                    return Err(format!(
                        "Element '{name}' was not found (found '{}').",
                        quoted(&element.name)
                    ));
                }
                Some(Event::End) => return Err(invalid_node("EndElement")),
                Some(Event::Text(text)) if is_xml_whitespace(&text) => self.read()?,
                Some(Event::Text(_)) => return Err(invalid_node("Text")),
                Some(Event::Cdata) => return Err(invalid_node("Text")),
                Some(Event::Comment) | Some(Event::ProcessingInstruction) => self.read()?,
                None if !self.eof => self.read()?,
                None => return Err(invalid_node("None")),
            }
        }
    }

    /// One `while (xtr.Read() && xtr.NodeType != XmlNodeType.EndElement)`
    /// loop. `true` stopped at the section's end element; `false` is the end
    /// of the stream, which `ReadEndElement` rejects. `known` sees every
    /// start element; a section's match ignores the ones it does not read.
    /// Text, CDATA, comments and processing instructions carry no case in
    /// the pin's switch — a comment's `Name` is empty and neither node kind
    /// is an element — so the loop steps over all four and reads on; a
    /// comment after a content read therefore costs the pin one `Read` and
    /// keeps the element after it, which is the parity this loop models.
    fn section_loop(
        &mut self,
        mut known: impl FnMut(&mut Self, &StartEl) -> Result<(), String>,
    ) -> Result<bool, String> {
        loop {
            self.read()?;
            match self.current.take() {
                None => return Ok(false),
                Some(Event::End) => return Ok(true),
                Some(Event::Text(_))
                | Some(Event::Cdata)
                | Some(Event::Comment)
                | Some(Event::ProcessingInstruction) => {}
                Some(Event::Start(element)) => known(self, &element)?,
            }
        }
    }

    /// `ReadElementContentAsString` for a dispatched element: the content,
    /// and the node after the end tag as the new current one.
    fn content(&mut self, element: &StartEl) -> Result<String, String> {
        let text = self.reader.read_content(element)?;
        self.read()?;
        Ok(text)
    }

    /// `ReadEndElement` after a section loop: the end the loop stopped at is
    /// consumed and the reader advances; the end of the stream is the `None`
    /// node the call rejects.
    fn read_end(&mut self, ended: bool) -> Result<(), String> {
        if ended {
            self.read()
        } else {
            Err(invalid_node("None"))
        }
    }

    fn general_section(&mut self, settings: &mut RegionSettings) -> Result<(), String> {
        let ended = self.section_loop(|cursor, element| {
            match element.name.as_str() {
                "AllowDamage" => settings.allow_damage = cursor.content_bool(element)?,
                "AllowLandResell" => settings.allow_land_resell = cursor.content_bool(element)?,
                "AllowLandJoinDivide" => {
                    settings.allow_land_join_divide = cursor.content_bool(element)?
                }
                "BlockFly" => settings.block_fly = cursor.content_bool(element)?,
                "BlockLandShowInSearch" => {
                    settings.block_show_in_search = cursor.content_bool(element)?
                }
                "BlockTerraform" => settings.block_terraform = cursor.content_bool(element)?,
                "DisableCollisions" => {
                    settings.disable_collisions = cursor.content_bool(element)?
                }
                "DisablePhysics" => settings.disable_physics = cursor.content_bool(element)?,
                "DisableScripts" => settings.disable_scripts = cursor.content_bool(element)?,
                "MaturityRating" => settings.maturity = cursor.content_int(element)?,
                "RestrictPushing" => settings.restrict_pushing = cursor.content_bool(element)?,
                "AgentLimit" => settings.agent_limit = cursor.content_int(element)?,
                "ObjectBonus" => settings.object_bonus = cursor.content_real(element)?,
                _ => {}
            }
            Ok(())
        })?;
        self.read_end(ended)
    }

    fn ground_section(&mut self, settings: &mut RegionSettings) -> Result<(), String> {
        let ended = self.section_loop(|cursor, element| {
            match element.name.as_str() {
                "Texture1" => settings.terrain_textures[0] = cursor.content_texture(element, 0)?,
                "Texture2" => settings.terrain_textures[1] = cursor.content_texture(element, 1)?,
                "Texture3" => settings.terrain_textures[2] = cursor.content_texture(element, 2)?,
                "Texture4" => settings.terrain_textures[3] = cursor.content_texture(element, 3)?,
                "PBR1" => settings.terrain_pbr[0] = cursor.content_uuid(element)?,
                "PBR2" => settings.terrain_pbr[1] = cursor.content_uuid(element)?,
                "PBR3" => settings.terrain_pbr[2] = cursor.content_uuid(element)?,
                "PBR4" => settings.terrain_pbr[3] = cursor.content_uuid(element)?,
                "ElevationLowSW" => {
                    settings.terrain_start_heights[0] =
                        cursor.content_clamped(element, MIN_TERRAIN, MAX_TERRAIN)?
                }
                "ElevationLowNW" => {
                    settings.terrain_start_heights[1] =
                        cursor.content_clamped(element, MIN_TERRAIN, MAX_TERRAIN)?
                }
                "ElevationLowSE" => {
                    settings.terrain_start_heights[2] =
                        cursor.content_clamped(element, MIN_TERRAIN, MAX_TERRAIN)?
                }
                "ElevationLowNE" => {
                    settings.terrain_start_heights[3] =
                        cursor.content_clamped(element, MIN_TERRAIN, MAX_TERRAIN)?
                }
                "ElevationHighSW" => {
                    settings.terrain_height_ranges[0] =
                        cursor.content_clamped(element, MIN_TERRAIN, MAX_TERRAIN)?
                }
                "ElevationHighNW" => {
                    settings.terrain_height_ranges[1] =
                        cursor.content_clamped(element, MIN_TERRAIN, MAX_TERRAIN)?
                }
                "ElevationHighSE" => {
                    settings.terrain_height_ranges[2] =
                        cursor.content_clamped(element, MIN_TERRAIN, MAX_TERRAIN)?
                }
                "ElevationHighNE" => {
                    settings.terrain_height_ranges[3] =
                        cursor.content_clamped(element, MIN_TERRAIN, MAX_TERRAIN)?
                }
                _ => {}
            }
            Ok(())
        })?;
        self.read_end(ended)
    }

    fn terrain_section(&mut self, settings: &mut RegionSettings) -> Result<(), String> {
        let ended = self.section_loop(|cursor, element| {
            match element.name.as_str() {
                "WaterHeight" => {
                    settings.water_height = cursor.content_clamped(element, MIN_WATER, MAX_WATER)?
                }
                "TerrainRaiseLimit" => {
                    settings.terrain_raise_limit =
                        cursor.content_clamped(element, RAISE_MIN, RAISE_MAX)?
                }
                "TerrainLowerLimit" => {
                    settings.terrain_lower_limit =
                        cursor.content_clamped(element, LOWER_MIN, LOWER_MAX)?
                }
                "UseEstateSun" => settings.use_estate_sun = cursor.content_bool(element)?,
                // The setters are no-ops: the value parses and is discarded,
                // but a malformed one still fails the member.
                "FixedSun" => {
                    cursor.content_bool(element)?;
                }
                "SunPosition" => {
                    cursor.content_real(element)?;
                }
                _ => {}
            }
            Ok(())
        })?;
        self.read_end(ended)
    }

    /// The three optional sections, as the serializer's three sequential
    /// `IsStartElement` checks. Each check sees the first visible node and
    /// leaves the reader there even on a mismatch, so at most the section
    /// whose name matches the node fires; the checks run once each, in order,
    /// and a section that appears after a later-checked one is never parsed.
    /// A self-closing match is skipped by a single read and the next check
    /// sees the node after it; otherwise the section's loop runs to its end
    /// element. `Close` itself needs no step: it fails only at the end of the
    /// stream with elements open, which the reads above already turned into
    /// errors.
    fn optional_sections(
        &mut self,
        settings: &mut RegionSettings,
        environment: &mut Option<ViewerEnvironment>,
        estate: &mut Option<StoredEstate>,
    ) -> Result<(), String> {
        self.skip_whitespace_text()?;
        if self.at_start_element("Telehub") {
            if self.current_is_empty_element() {
                self.read()?;
            } else {
                self.telehub_section(settings)?;
            }
        }
        self.skip_whitespace_text()?;
        if self.at_start_element("Environment") {
            if self.current_is_empty_element() {
                self.read()?;
            } else {
                self.environment_section(environment)?;
            }
        }
        self.skip_whitespace_text()?;
        if self.at_start_element("Estate") {
            if self.current_is_empty_element() {
                self.read()?;
            } else {
                self.estate_section(estate)?;
            }
        }
        Ok(())
    }

    /// `IsStartElement`'s scan: whitespace text, comments and processing
    /// instructions are skipped past; the first other node stays current,
    /// matched or not. A text node that is not all XML whitespace — `&#160;`
    /// among its characters — stops the scan there, so the three optional
    /// checks all answer false and their sections stay unloaded, as the
    /// pin's reader answers them at that node.
    fn skip_whitespace_text(&mut self) -> Result<(), String> {
        loop {
            let skip = match &self.current {
                Some(Event::Text(text)) if is_xml_whitespace(text) => true,
                Some(Event::Comment) | Some(Event::ProcessingInstruction) => true,
                _ => false,
            };
            if !skip {
                return Ok(());
            }
            self.read()?;
        }
    }

    fn at_start_element(&self, name: &str) -> bool {
        matches!(&self.current, Some(Event::Start(element)) if element.name == name)
    }

    fn current_is_empty_element(&self) -> bool {
        matches!(&self.current, Some(Event::Start(element)) if element.empty)
    }

    fn telehub_section(&mut self, settings: &mut RegionSettings) -> Result<(), String> {
        // `ReadStartElement` on the matched current start: consume, advance.
        self.read()?;
        let ended = self.section_loop(|cursor, element| {
            match element.name.as_str() {
                "TelehubObject" => settings.telehub_object = cursor.content_uuid(element)?,
                "SpawnPoint" => {
                    let text = cursor.content(element)?;
                    settings.spawn_points.push(
                        parse_spawn(&text).ok_or_else(|| invalid_text(&text, "spawn point"))?,
                    );
                }
                _ => {}
            }
            Ok(())
        })?;
        self.read_end(ended)
    }

    fn environment_section(
        &mut self,
        environment: &mut Option<ViewerEnvironment>,
    ) -> Result<(), String> {
        self.read()?;
        let ended = self.section_loop(|cursor, element| {
            if element.name == "data" {
                // `regionEnv = ViewerEnvironment.FromOSDString(...)`: an
                // unparseable document assigns null, and a later data
                // element overwrites an earlier one.
                let text = cursor.content(element)?;
                *environment = ViewerEnvironment::from_osd_string(&text);
            }
            Ok(())
        })?;
        self.read_end(ended)
    }

    fn estate_section(&mut self, estate: &mut Option<StoredEstate>) -> Result<(), String> {
        self.read()?;
        let ended = self.section_loop(|cursor, element| {
            match element.name.as_str() {
                "AllowDirectTeleport" => {
                    let value = cursor.content_bool(element)?;
                    if let Some(estate) = estate {
                        estate.allow_direct_teleport = value;
                    }
                }
                "AllowEnvironmentOverride" => {
                    let value = cursor.content_bool(element)?;
                    if let Some(estate) = estate {
                        estate.allow_environment_override = value;
                    }
                }
                _ => {}
            }
            Ok(())
        })?;
        self.read_end(ended)
    }

    fn content_bool(&mut self, element: &StartEl) -> Result<bool, String> {
        let text = self.content(element)?;
        parse_bool(&text).ok_or_else(|| invalid_text(&text, "boolean"))
    }

    fn content_int(&mut self, element: &StartEl) -> Result<i32, String> {
        let text = self.content(element)?;
        parse_int(&text).ok_or_else(|| invalid_text(&text, "integer"))
    }

    fn content_real(&mut self, element: &StartEl) -> Result<f64, String> {
        let text = self.content(element)?;
        parse_real(&text).ok_or_else(|| invalid_text(&text, "number"))
    }

    fn content_clamped(&mut self, element: &StartEl, min: f64, max: f64) -> Result<f64, String> {
        let value = self.content_real(element)?;
        // The property setter's clamp; the copy applies it again, idempotently.
        Ok(clamp_csharp(value, min, max))
    }

    fn content_uuid(&mut self, element: &StartEl) -> Result<Uuid, String> {
        let text = self.content(element)?;
        parse_uuid_ignoring_tail(&text).ok_or_else(|| invalid_text(&text, "UUID"))
    }

    fn content_texture(&mut self, element: &StartEl, index: usize) -> Result<Uuid, String> {
        let value = self.content_uuid(element)?;
        // The classic texture setter: a zero takes the shipped default. The
        // PBR setters do not, so PBR content stays the parsed value.
        Ok(if value.is_nil() {
            Uuid::from_u128(DEFAULT_TEXTURES[index])
        } else {
            value
        })
    }
}

fn invalid_node(node: &str) -> String {
    format!("'{node}' is an invalid XmlNodeType.")
}

/// XML whitespace: #x20, #x9, #xA and #xD, and nothing else.
///
/// `XmlTextReader` classifies a text node by these four characters: a run
/// containing any other character is a `Text` node, not `Whitespace`, even
/// when Rust's `trim` would call the whole run blank. `&#160;` is the case
/// that matters — probed at net10.0, `</Terrain>&#160;<Telehub>` leaves the
/// reader on a `Text` node, `ReadStartElement` throws "'Text' is an invalid
/// XmlNodeType." on it before a required section, and `IsStartElement`
/// answers false on it, so the optional sections after it stay unloaded.
fn is_xml_whitespace(text: &str) -> bool {
    text.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r'))
}

/// The first 80 characters of `text`, with an ellipsis when there is more.
///
/// A parse-failure subject quotes what came out of a member, and a member can
/// be four megabytes, so every quote this file raises is bounded here rather
/// than at each call site. The slice is by `char` and never by byte, so a
/// multibyte quote cannot be cut in half. The reader's own messages are not
/// bounded by this: they reproduce the pin's `XmlException` texts, which
/// `fixtures/oar-control/load.json` records, and only carry what the member
/// that holds them carries.
fn quoted(text: &str) -> String {
    let shown: String = text.chars().take(80).collect();
    if text.chars().count() > 80 {
        format!("{shown}…")
    } else {
        shown
    }
}

/// A parse-failure subject. C# exception messages carry the whole element
/// text; a member can be four megabytes, so the quoted text is bounded.
fn invalid_text(text: &str, expected: &str) -> String {
    format!("the {expected} value '{}' is not valid", quoted(text))
}

/// `bool.Parse`: `true` or `false`, any case, trimmed. `None` is the
/// `FormatException`.
fn parse_bool(text: &str) -> Option<bool> {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("true") {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
    }
}

/// `int.Parse`: an optional sign and digits in `i32` range. A comma, a
/// decimal point, an exponent or a hex prefix throws, as does an overflow.
fn parse_int(text: &str) -> Option<i32> {
    let trimmed = text.trim();
    let digits = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    trimmed.parse().ok()
}

/// `double.Parse` under the pinned runtime's en-US culture, which the
/// single-argument and `NumberFormatInfo` overloads share: the `∞` and `NaN`
/// symbols, an optional sign, and [`number_shape`]'s number. `None` is the
/// `FormatException`.
fn parse_real(text: &str) -> Option<f64> {
    let (negative, rest) = split_sign(text.trim());
    if rest == "∞" {
        return Some(if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        });
    }
    if rest.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    number_shape(rest).and_then(|clean| {
        let clean = if negative { format!("-{clean}") } else { clean };
        clean.parse().ok()
    })
}

/// `float.Parse`, the same grammar at f32 width. `SpawnPoint.Parse` reads its
/// parts through it.
fn parse_f32(text: &str) -> Option<f32> {
    let (negative, rest) = split_sign(text.trim());
    if rest == "∞" {
        return Some(if negative {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        });
    }
    if rest.eq_ignore_ascii_case("nan") {
        return Some(f32::NAN);
    }
    number_shape(rest).and_then(|clean| {
        let clean = if negative { format!("-{clean}") } else { clean };
        clean.parse().ok()
    })
}

fn split_sign(text: &str) -> (bool, &str) {
    match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    }
}

/// The en-US number grammar, measured against the pinned runtime: at least
/// one digit; thousands separators only between digits of the integer part
/// and only after the first digit ("1,,000" and "1," are 1000 and 1, ",000"
/// throws); at most one decimal point, digits on either side of it allowed;
/// one optional exponent `e`/`E` with an optional sign and at least one
/// digit, and nothing after it. The separators are dropped; the rest parses
/// as a Rust number, which accepts exactly this shape. `None` is the
/// `FormatException`.
fn number_shape(rest: &str) -> Option<String> {
    let bytes = rest.as_bytes();
    let mut index = 0;
    let mut digits = 0;
    let mut saw_point = false;
    let mut saw_exponent = false;
    let mut exponent_digits = 0;
    let mut seen_digit = false;
    let mut out = String::with_capacity(bytes.len());
    while index < bytes.len() {
        let byte = bytes[index];
        if saw_exponent {
            if !byte.is_ascii_digit() {
                return None;
            }
            exponent_digits += 1;
            out.push(byte as char);
            index += 1;
            continue;
        }
        match byte {
            b'0'..=b'9' => {
                digits += 1;
                seen_digit = true;
                out.push(byte as char);
            }
            // A separator: dropped, and only between digits before the point.
            b',' if seen_digit && !saw_point => {}
            b'.' if !saw_point => {
                saw_point = true;
                out.push('.');
            }
            b'e' | b'E' => {
                saw_exponent = true;
                out.push('e');
                index += 1;
                if bytes.get(index) == Some(&b'+') || bytes.get(index) == Some(&b'-') {
                    out.push(*bytes.get(index)? as char);
                    index += 1;
                }
                continue;
            }
            _ => return None,
        }
        index += 1;
    }
    if digits == 0 || (saw_exponent && exponent_digits == 0) {
        return None;
    }
    Some(out)
}

/// `SpawnPoint.Parse`: exactly three comma-separated parts, each a
/// `float.Parse` — Yaw, Pitch, Distance. `None` is the `ArgumentException`
/// or the `FormatException`.
fn parse_spawn(text: &str) -> Option<SpawnPoint> {
    let parts: Vec<&str> = text.split(',').collect();
    let [yaw, pitch, distance] = parts.as_slice() else {
        return None;
    };
    Some(SpawnPoint {
        yaw: parse_f32(yaw)?,
        pitch: parse_f32(pitch)?,
        distance: parse_f32(distance)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(sections: &str) -> Vec<u8> {
        format!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<RegionSettings>\n{sections}</RegionSettings>"
        )
        .into_bytes()
    }

    fn general(inner: &str) -> String {
        format!("  <General>\n{inner}  </General>\n")
    }

    fn ground(inner: &str) -> String {
        format!("  <GroundTextures>\n{inner}  </GroundTextures>\n")
    }

    fn terrain(inner: &str) -> String {
        format!("  <Terrain>\n{inner}  </Terrain>\n")
    }

    fn scalar(name: &str, text: &str) -> String {
        format!("    <{name}>{text}</{name}>\n")
    }

    fn no_estate(body: &[u8]) -> Result<Parsed, String> {
        parse_member(body, &mut None)
    }

    #[test]
    fn canonical_member_parses_every_field() {
        let body = member(&format!(
            "{}{}{}{}{}{}{}",
            general(&format!(
                "{}{}{}{}{}{}{}{}{}{}{}{}{}",
                scalar("AllowDamage", "true"),
                scalar("AllowLandResell", "false"),
                scalar("AllowLandJoinDivide", "false"),
                scalar("BlockFly", "true"),
                scalar("BlockLandShowInSearch", "true"),
                scalar("BlockTerraform", "true"),
                scalar("DisableCollisions", "true"),
                scalar("DisablePhysics", "true"),
                scalar("DisableScripts", "true"),
                scalar("MaturityRating", "3"),
                scalar("RestrictPushing", "true"),
                scalar("AgentLimit", "55"),
                scalar("ObjectBonus", "2.5"),
            )),
            ground(&format!(
                "{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}{}",
                scalar("Texture1", "12345678-90ab-cdef-1234-567890abcdef"),
                scalar("Texture2", "12345678-90ab-cdef-1234-567890abcdea"),
                scalar("Texture3", "12345678-90ab-cdef-1234-567890abcdef"),
                scalar("Texture4", "12345678-90ab-cdef-1234-567890abcdea"),
                scalar("PBR1", "abcdef01-2345-6789-abcd-ef0123456789"),
                scalar("PBR2", "abcdef01-2345-6789-abcd-ef012345678a"),
                scalar("PBR3", "abcdef01-2345-6789-abcd-ef012345678b"),
                scalar("PBR4", "abcdef01-2345-6789-abcd-ef012345678c"),
                scalar("ElevationLowSW", "12.5"),
                scalar("ElevationLowNW", "13.5"),
                scalar("ElevationLowSE", "14.5"),
                scalar("ElevationLowNE", "15.5"),
                scalar("ElevationHighSW", "62.5"),
                scalar("ElevationHighNW", "63.5"),
                scalar("ElevationHighSE", "64.5"),
                scalar("ElevationHighNE", "65.5"),
            )),
            terrain(&format!(
                "{}{}{}{}{}{}",
                scalar("WaterHeight", "30"),
                scalar("TerrainRaiseLimit", "120"),
                scalar("TerrainLowerLimit", "-120"),
                scalar("UseEstateSun", "false"),
                scalar("FixedSun", "true"),
                scalar("SunPosition", "1.25"),
            )),
            "  <Telehub>\n",
            "    <TelehubObject>abcdef01-2345-6789-abcd-ef0123456789</TelehubObject>\n    \
             <SpawnPoint>128,0,10</SpawnPoint>\n    <SpawnPoint>1,2,3</SpawnPoint>\n  </Telehub>\n",
            "  <Environment>\n    <data>&lt;? llsd/notation ?&gt;{'day_length':i9001}</data>\n  </Environment>\n",
            "  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n    \
             <AllowEnvironmentOverride>false</AllowEnvironmentOverride>\n  </Estate>\n",
        ));
        let mut holder = Some(StoredEstate {
            allow_direct_teleport: false,
            allow_environment_override: true,
            ..test_estate()
        });
        let parsed = parse_member(&body, &mut holder).unwrap();
        let estate = holder.as_ref().unwrap();
        let settings = parsed.settings;
        assert!(settings.allow_damage);
        assert!(!settings.allow_land_resell);
        assert!(!settings.allow_land_join_divide);
        assert!(settings.block_fly);
        assert!(settings.block_show_in_search);
        assert!(settings.block_terraform);
        assert!(settings.disable_collisions);
        assert!(settings.disable_physics);
        assert!(settings.disable_scripts);
        assert!(settings.restrict_pushing);
        assert_eq!(settings.agent_limit, 55);
        assert_eq!(settings.object_bonus, 2.5);
        // Maturity parses but the copy list never reads it.
        assert_eq!(settings.maturity, 3);
        // FixedSun and SunPosition parsed and were discarded.
        assert!(!settings.fixed_sun);
        assert_eq!(settings.sun_position, 0.0);
        assert_eq!(
            settings.terrain_textures[0].to_string(),
            "12345678-90ab-cdef-1234-567890abcdef"
        );
        assert_eq!(
            settings.terrain_pbr[3].to_string(),
            "abcdef01-2345-6789-abcd-ef012345678c"
        );
        assert_eq!(settings.terrain_start_heights, [12.5, 13.5, 14.5, 15.5]);
        assert_eq!(settings.terrain_height_ranges, [62.5, 63.5, 64.5, 65.5]);
        assert_eq!(settings.water_height, 30.0);
        assert_eq!(settings.terrain_raise_limit, 120.0);
        assert_eq!(settings.terrain_lower_limit, -120.0);
        assert!(!settings.use_estate_sun);
        assert_eq!(
            settings.telehub_object.to_string(),
            "abcdef01-2345-6789-abcd-ef0123456789"
        );
        assert_eq!(settings.spawn_points.len(), 2);
        assert_eq!(settings.spawn_points[0].yaw, 128.0);
        assert_eq!(settings.spawn_points[1].distance, 3.0);
        let environment = parsed.environment.unwrap();
        // A value the default does not carry, in a document that is a map.
        // Both halves matter. `ViewerEnvironment::new()` sets `day_length`
        // 14400, so asserting that number held whether or not the section was
        // ever read. And the payload used to be the brace-less
        // `'day_length':i14400`, which is not an LLSD map at all: the pin's
        // `FromOSD` returns at its `osd is not OSDMap map` guard
        // (`ViewerEnvironment.cs` 333-334) and Ferroan's `apply_osd` at its
        // `Osd::Map` let-else, so the environment kept every default and the
        // assertion could not fail. Measured through `from_osd_string`: the
        // brace-less form answers `day_length` 14400 and the braced one 9001.
        assert_eq!(environment.day_length, 9001);
        assert!(estate.allow_direct_teleport);
        assert!(!estate.allow_environment_override);
    }

    fn test_estate() -> StoredEstate {
        StoredEstate {
            estate_id: 1,
            regions: Vec::new(),
            name: "test".to_owned(),
            owner: Uuid::nil(),
            abuse_email: String::new(),
            parent_estate_id: 0,
            price_per_meter: 0,
            redirect_grid_x: 0,
            redirect_grid_y: 0,
            billable_factor: 0.0,
            sun_position: 0.0,
            allow_landmark: false,
            allow_parcel_changes: false,
            allow_set_home: false,
            use_global_time: false,
            fixed_sun: false,
            allow_voice: false,
            allow_direct_teleport: false,
            deny_anonymous: false,
            deny_identified: false,
            deny_transacted: false,
            abuse_email_to_estate_owner: false,
            block_dwell: false,
            estate_skip_scripts: false,
            reset_home_on_teleport: false,
            tax_free: false,
            public_access: false,
            deny_minors: false,
            allow_environment_override: false,
            managers: Vec::new(),
            users: Vec::new(),
            groups: Vec::new(),
            allowed_experiences: Vec::new(),
            key_experiences: Vec::new(),
            blocked_experiences: Vec::new(),
            bans: Vec::new(),
        }
    }

    #[test]
    fn fresh_defaults_are_the_csharp_field_initializers() {
        let settings = fresh_settings();
        assert!(settings.allow_land_resell);
        assert!(settings.allow_land_join_divide);
        assert!(settings.use_estate_sun);
        assert!(!settings.allow_damage);
        assert!(!settings.block_fly);
        assert_eq!(settings.agent_limit, 40);
        assert_eq!(settings.object_bonus, 1.0);
        assert_eq!(settings.maturity, 0);
        assert!(settings.terrain_textures.iter().all(Uuid::is_nil));
        assert!(settings.terrain_pbr.iter().all(Uuid::is_nil));
        assert_eq!(settings.terrain_start_heights, [10.0; 4]);
        assert_eq!(settings.terrain_height_ranges, [60.0; 4]);
        assert_eq!(settings.water_height, 20.0);
        assert_eq!(settings.terrain_raise_limit, 100.0);
        assert_eq!(settings.terrain_lower_limit, -100.0);
        assert!(!settings.sandbox);
        assert!(!settings.fixed_sun);
        assert_eq!(settings.sun_position, 0.0);
        assert!(settings.covenant.is_nil());
        assert!(settings.telehub_object.is_nil());
        assert!(settings.spawn_points.is_empty());
        assert!(settings.cache_id.is_none());
    }

    #[test]
    fn a_compact_member_skips_its_first_child() {
        // ReadStartElement consumes the matched start tag and advances, so
        // the loop's first Read steps over the first child. With one child
        // its end element ends the section early and the next check rejects
        // the root's end tag; with two, the section ends after the first and
        // the next required section is looked for where the second sits.
        let single = b"<RegionSettings><General><AllowDamage>true</AllowDamage></General><GroundTextures></GroundTextures><Terrain></Terrain></RegionSettings>".to_vec();
        let error = no_estate(&single).unwrap_err();
        assert!(error.contains("EndElement"), "{error}");
        let multiple = b"<RegionSettings><General><AllowDamage>true</AllowDamage><AgentLimit>55</AgentLimit></General><GroundTextures></GroundTextures><Terrain></Terrain></RegionSettings>".to_vec();
        let error = no_estate(&multiple).unwrap_err();
        assert!(error.contains("GroundTextures"), "{error}");
        assert!(error.contains("AgentLimit"), "{error}");
    }

    #[test]
    fn junk_text_between_required_sections_fails() {
        let body = member(&format!(
            "{}junk\n{}{}",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            terrain("")
        ));
        let error = no_estate(&body).unwrap_err();
        assert!(error.contains("invalid XmlNodeType"), "{error}");
    }

    #[test]
    fn junk_between_terrain_and_telehub_truncates_the_optional_sections() {
        let body = member(&format!(
            "{}{}{}junk\n  <Telehub>\n    <TelehubObject>abcdef01-2345-6789-abcd-ef0123456789</TelehubObject>\n  </Telehub>\n  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n  </Estate>\n",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            terrain("")
        ));
        let mut holder = Some(test_estate());
        let parsed = parse_member(&body, &mut holder).unwrap();
        assert!(parsed.settings.allow_damage);
        assert!(parsed.environment.is_none());
        assert!(parsed.settings.telehub_object.is_nil());
        // The merge never ran: the checks stopped at the junk text.
        assert!(!holder.unwrap().allow_direct_teleport);
    }

    #[test]
    fn an_unknown_self_closing_element_is_invisible() {
        let body = member(&format!(
            "  <General>\n    <Foo/>\n{}\n  </General>\n{}{}{}",
            scalar("AllowDamage", "true"),
            ground(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
    }

    #[test]
    fn an_unknown_paired_element_in_a_required_section_fails() {
        let body = member(&format!(
            "  <General>\n    <AllowDamage>true</AllowDamage>\n    <Foo>x</Foo>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let error = no_estate(&body).unwrap_err();
        assert!(error.contains("EndElement"), "{error}");
        // A nested unknown pair ends the loop at the inner end element.
        let nested = member(&format!(
            "  <General>\n    <Foo><Bar/></Foo>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let error = no_estate(&nested).unwrap_err();
        assert!(error.contains("EndElement"), "{error}");
    }

    #[test]
    fn an_unknown_paired_element_in_terrain_truncates_the_optional_sections() {
        // The `<data>` document parses to a real environment:
        // `canonical_member_parses_every_field` reads a `day_length` out of
        // the same shape of text and asserts one the default does not carry. That is what makes the `is_none()` below an assertion
        // about the truncation rather than about the payload -- an unparseable
        // body such as `abc` answers null whether or not the walk ever reaches
        // the element, so it cannot fail for the quirk this test names.
        let body = member(&format!(
            "{}{}  <Terrain>\n{}\n    <Foo>x</Foo>\n  </Terrain>\n  <Environment>\n    <data>&lt;? llsd/notation ?&gt;{{'day_length':i14400}}</data>\n  </Environment>\n",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            scalar("WaterHeight", "30"),
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        assert_eq!(parsed.settings.water_height, 30.0);
        assert!(
            parsed.environment.is_none(),
            "the truncation let the walk reach <data>"
        );
    }

    #[test]
    fn an_empty_known_element_fails_its_scalar_parse() {
        let body = member(&format!(
            "  <General>\n    <AllowDamage/>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let error = no_estate(&body).unwrap_err();
        assert!(error.contains("boolean"), "{error}");
    }

    #[test]
    fn a_known_element_with_children_fails() {
        let body = member(&format!(
            "  <General>\n    <ObjectBonus><b/></ObjectBonus>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let error = no_estate(&body).unwrap_err();
        assert!(error.contains("child elements"), "{error}");
    }

    #[test]
    fn an_unknown_element_in_environment_skips_the_data_after_it() {
        // `section_loop` stops at the first end element it meets, so the
        // unknown `<Foo>` pair ends the section at `</Foo>` and the `<data>`
        // below is never read. The document parses --
        // `canonical_member_parses_every_field` reads a `day_length` out of
        // the same shape of text and asserts one the default does not carry -- and that is what makes `is_none()` an assertion
        // about the early stop rather than about the payload: an unparseable
        // body such as `abc` answers null either way, so it cannot fail for the
        // quirk this test names.
        let body = member(&format!(
            "{}{}{}  <Environment>\n    <Foo>x</Foo>\n    <data>&lt;? llsd/notation ?&gt;{{'day_length':i14400}}</data>\n  </Environment>\n",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            terrain("")
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        assert!(
            parsed.environment.is_none(),
            "the section loop ran past </Foo> and read <data>"
        );
    }

    #[test]
    fn a_self_closing_optional_section_is_skipped_and_the_next_fires() {
        let body = member(&format!(
            "{}{}{}  <Environment/>\n  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n  </Estate>\n",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            terrain("")
        ));
        let mut holder = Some(test_estate());
        let parsed = parse_member(&body, &mut holder).unwrap();
        assert!(parsed.environment.is_none());
        assert!(holder.unwrap().allow_direct_teleport);
    }

    #[test]
    fn data_with_children_fails() {
        let body = member(&format!(
            "{}{}{}  <Environment>\n    <data><a/></data>\n  </Environment>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let error = no_estate(&body).unwrap_err();
        assert!(error.contains("child elements"), "{error}");
    }

    #[test]
    fn estate_before_environment_never_runs_the_environment() {
        let body = member(&format!(
            "{}{}{}  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n  </Estate>\n  <Environment>\n    <data>&lt;? llsd/notation ?&gt;{{'day_length':i14400}}</data>\n  </Environment>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let mut holder = Some(test_estate());
        let parsed = parse_member(&body, &mut holder).unwrap();
        assert!(holder.as_ref().unwrap().allow_direct_teleport);
        // The Environment check already ran at the Estate element: the data
        // is never parsed, so the environment stays null and the row removed.
        assert!(parsed.environment.is_none());
    }

    #[test]
    fn a_section_after_a_later_checked_section_is_never_parsed() {
        // Estate before Telehub: the Telehub check already ran at the Estate
        // element, so the Telehub element is never read. Close succeeds on
        // the visible node and the load keeps the defaults.
        let body = member(&format!(
            "{}{}{}  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n  </Estate>\n  <Telehub>\n    <TelehubObject>abcdef01-2345-6789-abcd-ef0123456789</TelehubObject>\n  </Telehub>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let mut holder = Some(test_estate());
        let parsed = parse_member(&body, &mut holder).unwrap();
        assert!(holder.unwrap().allow_direct_teleport);
        assert!(parsed.settings.telehub_object.is_nil());
        // A self-closing Environment skip does not reopen the Telehub check.
        let body = member(&format!(
            "{}{}{}  <Environment/>\n  <Telehub>\n    <TelehubObject>abcdef01-2345-6789-abcd-ef0123456789</TelehubObject>\n  </Telehub>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.environment.is_none());
        assert!(parsed.settings.telehub_object.is_nil());
    }

    #[test]
    fn trailing_content_after_the_root_is_never_read() {
        // A trailing element, trailing text, a second root: `Close` finds the
        // reader on a node and succeeds with whatever parsed.
        let tail = member(&format!("{}{}{}", general(""), ground(""), terrain("")))
            .into_iter()
            .chain(b"\n<extra/>".iter().copied())
            .collect::<Vec<u8>>();
        assert!(no_estate(&tail).is_ok());
        let text = member(&format!("{}{}{}", general(""), ground(""), terrain("")))
            .into_iter()
            .chain(b"trailing".iter().copied())
            .collect::<Vec<u8>>();
        assert!(no_estate(&text).is_ok());
        let second = member(&format!("{}{}{}", general(""), ground(""), terrain("")))
            .into_iter()
            .chain(b"<extra/>".iter().copied())
            .collect::<Vec<u8>>();
        assert!(no_estate(&second).is_ok());
    }

    #[test]
    fn an_unclosed_root_fails_the_close_check() {
        // Close validates only at the end of the stream. A whitespace skip
        // inside a check reads to the EOF and the unclosed root throws there;
        // a member that stopped on the text after the last section fired
        // never reads that far, and Close succeeds on the stopped reader.
        let closed_tail = member(&format!("{}{}{}", general(""), ground(""), terrain("")));
        assert!(no_estate(&closed_tail).is_ok());
        let unclosed: Vec<u8> = closed_tail
            .iter()
            .copied()
            .take(closed_tail.len() - "</RegionSettings>".len())
            .collect();
        let error = no_estate(&unclosed).unwrap_err();
        assert!(error.contains("not closed"), "{error}");
        // An optional section fired last: the reader stopped on the text
        // after `</Estate>`, which is not the end of the stream. Truncating
        // that text away reaches the EOF instead and throws.
        let with_section = member(&format!(
            "{}{}{}  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n  </Estate>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let cut: Vec<u8> = with_section
            .iter()
            .copied()
            .take(with_section.len() - "</RegionSettings>".len())
            .collect();
        assert!(no_estate(&cut).is_ok());
        let no_tail: Vec<u8> = cut.iter().copied().take(cut.len() - 1).collect();
        let error = no_estate(&no_tail).unwrap_err();
        assert!(error.contains("not closed"), "{error}");
    }

    #[test]
    fn a_missing_root_and_a_late_declaration_fail() {
        assert_eq!(no_estate(b"").unwrap_err(), "Root element is missing.");
        let late = b"<?xml version=\"1.0\"?>\n<?xml version=\"1.0\"?>\n<RegionSettings/>".to_vec();
        assert!(no_estate(&late).is_err());
        let junk = b"junk\n<?xml version=\"1.0\"?>\n<RegionSettings/>".to_vec();
        assert!(no_estate(&junk).is_err());
    }

    #[test]
    fn text_inside_a_section_between_elements_is_harmless() {
        let body = member(&format!(
            "  <General>\n    <AllowDamage>true</AllowDamage>\n    some text\n    <AgentLimit>55</AgentLimit>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        assert_eq!(parsed.settings.agent_limit, 55);
    }

    #[test]
    fn cdata_is_content_but_blocks_the_optional_checks() {
        let body = member(&format!(
            "  <General>\n    <AllowDamage><![CDATA[true]]></AllowDamage>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        // Whitespace CDATA is not whitespace text: the checks stop at it.
        let truncated = member(&format!(
            "{}{}{}  <![CDATA[ ]]>\n  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n  </Estate>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let mut holder = Some(test_estate());
        parse_member(&truncated, &mut holder).unwrap();
        assert!(!holder.unwrap().allow_direct_teleport);
    }

    #[test]
    fn a_doctype_and_comments_between_sections_are_skipped() {
        let mut body =
            b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<!DOCTYPE RegionSettings SYSTEM \"x.dtd\">\n".to_vec();
        body.extend_from_slice(
            format!(
                "<RegionSettings>\n{}<!-- c -->\n{}{}{}\n</RegionSettings>",
                general(""),
                ground(""),
                terrain(""),
                ""
            )
            .as_bytes(),
        );
        assert!(no_estate(&body).is_ok());
    }

    // The node-stream cases the review round recorded against the pin. Each
    // shape is one the fixture records too (`comment-between-cases`,
    // `comment-before-section-end`, `nbsp-before-telehub`,
    // `comment-before-telehub`, `pi-before-telehub`,
    // `nbsp-before-required-section`); these are the parse-level mirrors.

    #[test]
    fn a_comment_between_two_cases_keeps_the_next_element() {
        // The comment directly after a case's end tag costs the pin's loop
        // one `Read` and it parses the element after the comment. A stream
        // that hid the comment steps over that element instead.
        let body = member(&format!(
            "  <General>\n{}    <!--x-->{}  </General>\n{}{}{}",
            scalar("AllowDamage", "true"),
            scalar("BlockFly", "true"),
            ground(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        assert!(parsed.settings.block_fly);
    }

    #[test]
    fn a_comment_before_a_section_end_tag_keeps_the_section() {
        // The comment after the last case's end tag, before `</General>`:
        // the pin's loop still stops at General's end element. A stream
        // that hid the comment steps over that end and runs the loop into
        // the next section, which fails the member.
        let body = member(&format!(
            "  <General>\n{}    <!--x-->\n  </General>\n{}{}{}",
            scalar("AllowDamage", "true"),
            ground(&scalar("Texture1", "12345678-90ab-cdef-1234-567890abcdef")),
            terrain(&scalar("WaterHeight", "30")),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        assert_eq!(parsed.settings.water_height, 30.0);
    }

    #[test]
    fn a_comment_right_after_a_section_start_tag_is_stepped_over() {
        let body = member(&format!(
            "  <General>\n    <!--x-->\n{}{}  </General>\n{}{}{}",
            scalar("AllowDamage", "true"),
            scalar("BlockFly", "true"),
            ground(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        assert!(parsed.settings.block_fly);
    }

    #[test]
    fn a_comment_between_sections_is_stepped_over_by_read_start_element() {
        let body = member(&format!(
            "{}<!--x-->\n{}{}{}",
            general(&scalar("AllowDamage", "true")),
            ground(&scalar("Texture1", "12345678-90ab-cdef-1234-567890abcdef")),
            terrain(&scalar("WaterHeight", "30")),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        assert_eq!(parsed.settings.water_height, 30.0);
    }

    #[test]
    fn a_nbsp_text_node_stops_the_optional_checks() {
        // `&#160;` is a `Text` node to `XmlTextReader`, not whitespace: all
        // three optional checks answer false at it and the Telehub stays
        // unloaded, while Rust's `trim` would call the run blank and skip it.
        let body = member(&format!(
            "{}{}{}  &#160;\n  <Telehub>\n    <TelehubObject>abcdef01-2345-6789-abcd-ef0123456789</TelehubObject>\n  </Telehub>\n",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            terrain("")
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.allow_damage);
        assert!(parsed.settings.telehub_object.is_nil());
    }

    #[test]
    fn a_nbsp_text_node_throws_before_a_required_section() {
        let body = member(&format!(
            "  &#160;\n{}{}{}",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            terrain("")
        ));
        let error = no_estate(&body).unwrap_err();
        assert!(
            error.contains("'Text' is an invalid XmlNodeType."),
            "{error}"
        );
    }

    #[test]
    fn a_comment_before_telehub_is_stepped_over_by_the_checks() {
        let body = member(&format!(
            "{}{}{}  <!--x-->\n  <Telehub>\n    <TelehubObject>abcdef01-2345-6789-abcd-ef0123456789</TelehubObject>\n  </Telehub>\n",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            terrain("")
        ));
        let parsed = no_estate(&body).unwrap();
        assert_eq!(
            parsed.settings.telehub_object.to_string(),
            "abcdef01-2345-6789-abcd-ef0123456789"
        );
    }

    #[test]
    fn a_pi_before_telehub_is_stepped_over_by_the_checks() {
        let body = member(&format!(
            "{}{}{}  <?pi d?>\n  <Telehub>\n    <TelehubObject>abcdef01-2345-6789-abcd-ef0123456789</TelehubObject>\n  </Telehub>\n",
            general(&scalar("AllowDamage", "true")),
            ground(""),
            terrain("")
        ));
        let parsed = no_estate(&body).unwrap();
        assert_eq!(
            parsed.settings.telehub_object.to_string(),
            "abcdef01-2345-6789-abcd-ef0123456789"
        );
    }

    #[test]
    fn section_names_are_case_sensitive() {
        let body = member(&format!(
            "  <general>\n    <AllowDamage>true</AllowDamage>\n  </general>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let error = no_estate(&body).unwrap_err();
        assert!(error.contains("General"), "{error}");
    }

    #[test]
    fn a_missing_required_section_fails() {
        let body = member(&format!("{}{}{}", general(""), terrain(""), ""));
        let error = no_estate(&body).unwrap_err();
        assert!(error.contains("GroundTextures"), "{error}");
    }

    #[test]
    fn a_duplicate_known_element_last_wins() {
        let body = member(&format!(
            "  <General>\n    <AllowDamage>true</AllowDamage>\n    <AllowDamage>false</AllowDamage>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(!parsed.settings.allow_damage);
    }

    #[test]
    fn the_last_data_element_wins_including_a_null() {
        let body = member(&format!(
            "{}{}{}  <Environment>\n    <data>&lt;? llsd/notation ?&gt;{{'day_length':i14400}}</data>\n    <data>nonsense</data>\n  </Environment>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let parsed = no_estate(&body).unwrap();
        // `nonsense` throws inside FromOSDString, which returns null: the
        // second assignment overwrites the first.
        assert!(parsed.environment.is_none());
    }

    #[test]
    fn empty_and_array_data_assign_the_documented_environments() {
        let body = |data: &str| {
            member(&format!(
                "{}{}{}  <Environment>\n    <data>{data}</data>\n  </Environment>\n",
                general(""),
                ground(""),
                terrain("")
            ))
        };
        // Empty content: a valid document whose day-cycle name is null.
        let parsed = no_estate(&body("")).unwrap();
        let environment = parsed.environment.unwrap();
        assert_eq!(environment.version, 0);
        assert!(environment.cycle.name.is_none());
        // An array document is not a map: the fields keep their defaults.
        let parsed = no_estate(&body("&lt;? llsd/notation ?&gt;[i1,i2,i3]")).unwrap();
        let environment = parsed.environment.unwrap();
        assert_eq!(environment.version, 0);
        // An unparseable document assigns null, and the row is removed.
        let parsed = no_estate(&body("nonsense")).unwrap();
        assert!(parsed.environment.is_none());
    }

    #[test]
    fn the_estate_merge_survives_a_later_parse_failure() {
        let body = member(&format!(
            "{}{}{}  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n    <AllowEnvironmentOverride>maybe</AllowEnvironmentOverride>\n  </Estate>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let mut holder = Some(test_estate());
        let error = parse_member(&body, &mut holder).unwrap_err();
        assert!(error.contains("boolean"), "{error}");
        // The first merge already happened; the second did not.
        let estate = holder.unwrap();
        assert!(estate.allow_direct_teleport);
        assert!(!estate.allow_environment_override);
    }

    #[test]
    fn a_long_element_name_is_bounded_in_the_parse_failure_subject() {
        // The found name comes out of the member and a member can be four
        // megabytes, so the subject this file keeps quotes it bounded, with
        // the same 80 characters `invalid_text` applies. The reader's own
        // messages are deliberately not bounded: they reproduce the pin's
        // `XmlException` texts, which `fixtures/oar-control/load.json`
        // records, and carry only what the member that holds them carries.
        // Removing the bound turns this red -- the subject then runs to the
        // length of the name, past 400 characters.
        let long = "x".repeat(400);
        let body = member(&format!("  <{long}/>\n"));
        let error = no_estate(&body).unwrap_err();
        assert!(error.contains("was not found"), "{error}");
        assert!(error.contains(&"x".repeat(80)), "{error}");
        assert!(error.contains('…'), "{error}");
        assert!(
            error.chars().count() < 200,
            "the subject kept {} characters: {error}",
            error.chars().count()
        );
    }

    #[test]
    fn quoted_bounds_a_quote_without_cutting_a_character() {
        // `invalid_text` quotes element text, which is UTF-8 and can be
        // multibyte, so the bound has to count characters. Byte 80 of this
        // string is the second byte of a two-byte character: `&text[..80]`
        // panics on that boundary, and a lossy byte slice answers a replacement
        // character and so 80 characters rather than 81. Either way this is the
        // red, and the lossy form is the one tried. The element name the reader
        // quotes cannot be multibyte -- `is_name` accepts only ASCII -- but the
        // helper is shared, so both are covered here.
        let wide = format!("{}é{}", "a".repeat(79), "b".repeat(200));
        let shown = quoted(&wide);
        assert_eq!(shown.chars().count(), 81, "{shown}");
        assert_eq!(
            shown,
            format!("{}…", wide.chars().take(80).collect::<String>())
        );
        // At the bound there is no ellipsis; one past it there is; empty stays
        // empty, so a missing value cannot read as a truncated one.
        let exact = "a".repeat(80);
        assert_eq!(quoted(&exact), exact);
        assert_eq!(quoted(&format!("{exact}b")), format!("{exact}…"));
        assert_eq!(quoted(""), "");
    }

    #[test]
    fn the_estate_section_without_a_live_estate_is_harmless() {
        let body = member(&format!(
            "{}{}{}  <Estate>\n    <AllowDirectTeleport>true</AllowDirectTeleport>\n  </Estate>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        assert!(no_estate(&body).is_ok());
    }

    #[test]
    fn spawn_points_keep_their_order_and_form() {
        let body = member(&format!(
            "{}{}{}  <Telehub>\n    <SpawnPoint>128,0,10</SpawnPoint>\n    <SpawnPoint>-1.5,2,3e2</SpawnPoint>\n    <SpawnPoint> 4 , 5 , 6 </SpawnPoint>\n  </Telehub>\n",
            general(""),
            ground(""),
            terrain("")
        ));
        let parsed = no_estate(&body).unwrap();
        let points = &parsed.settings.spawn_points;
        assert_eq!(points.len(), 3);
        assert_eq!(
            (points[0].yaw, points[0].pitch, points[0].distance),
            (128.0, 0.0, 10.0)
        );
        assert_eq!(
            (points[1].yaw, points[1].pitch, points[1].distance),
            (-1.5, 2.0, 300.0)
        );
        assert_eq!(
            (points[2].yaw, points[2].pitch, points[2].distance),
            (4.0, 5.0, 6.0)
        );
        for bad in ["128,0", "", "a,b,c", "1,2,3,4", "1,2"] {
            let body = member(&format!(
                "{}{}{}  <Telehub>\n    <SpawnPoint>{bad}</SpawnPoint>\n  </Telehub>\n",
                general(""),
                ground(""),
                terrain("")
            ));
            assert!(no_estate(&body).is_err(), "{bad:?} parsed");
        }
    }

    #[test]
    fn a_zero_classic_texture_takes_the_default_and_pbr_does_not() {
        let zero = Uuid::nil().to_string();
        let body = member(&format!(
            "{}  <GroundTextures>\n    <Texture1>{zero}</Texture1>\n    <PBR1>{zero}</PBR1>\n  </GroundTextures>\n{}{}",
            general(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert_eq!(
            parsed.settings.terrain_textures[0],
            Uuid::from_u128(DEFAULT_TEXTURES[0])
        );
        assert!(parsed.settings.terrain_pbr[0].is_nil());
        // An absent texture stays zero in the parsed object; the copy
        // substitutes it.
        let body = member(&format!("{}{}{}", general(""), ground(""), terrain("")));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.terrain_textures[0].is_nil());
    }

    #[test]
    fn clamped_values_follow_the_setters() {
        // ASCII only: the writer's UTF-8 infinity signs decode to `???`,
        // which no scalar accepts (the non-ASCII test covers that). An out
        // of range value clamps through the setter, and a NaN ranks above
        // every value: the maximum.
        let body = member(&format!(
            "{}{}{}",
            general(""),
            ground(&format!(
                "{}{}",
                scalar("ElevationLowSW", "-5000"),
                scalar("ElevationHighNE", "99999"),
            )),
            terrain(&format!(
                "{}{}{}",
                scalar("WaterHeight", "NaN"),
                scalar("TerrainRaiseLimit", "99999"),
                scalar("TerrainLowerLimit", "-99999"),
            )),
        ));
        let parsed = no_estate(&body).unwrap();
        // The bounds are written out rather than read from the constants this
        // file defines. An expectation taken from the implementation moves with
        // it: with `MIN_TERRAIN` at -101.0 the assertion below stayed green.
        // These are the pin's own numbers at Pin10 `7dbaf74d` -- `Constants.cs`
        // 60, 61 and 63 for the terrain and water bounds, which the eight
        // elevation setters and the water setter reach at `RegionSettings.cs`
        // 290-346, and the two literals in the raise and lower limit setters at
        // `RegionSettings.cs` 353 and 360.
        assert_eq!(parsed.settings.terrain_start_heights[0], -100.0);
        assert_eq!(parsed.settings.terrain_height_ranges[3], 4000.0);
        assert_eq!(parsed.settings.water_height, 8000.0);
        assert_eq!(parsed.settings.terrain_raise_limit, 200.0);
        // A value below the minimum takes the minimum: the clamp's comparison
        // ranks NaN above every value, and a too-low finite value below them.
        assert_eq!(parsed.settings.terrain_lower_limit, -200.0);
    }

    #[test]
    fn object_bonus_keeps_what_the_parse_produces() {
        let body = member(&format!(
            "  <General>\n    <ObjectBonus>NaN</ObjectBonus>\n    <ObjectBonus>1,250.5</ObjectBonus>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert_eq!(parsed.settings.object_bonus, 1250.5);
        let body = member(&format!(
            "  <General>\n    <ObjectBonus>NaN</ObjectBonus>\n  </General>\n{}{}{}",
            ground(""),
            terrain(""),
            ""
        ));
        let parsed = no_estate(&body).unwrap();
        assert!(parsed.settings.object_bonus.is_nan());
    }

    #[test]
    fn non_ascii_bytes_reach_the_parsers_as_questions() {
        // The writer's UTF-8 `∞` (E2 88 9E) decodes to `???`, which no
        // scalar accepts; `NaN` is pure ASCII and parses.
        let infinity = member(&format!(
            "{}{}  <Terrain>\n    <WaterHeight>∞</WaterHeight>\n  </Terrain>\n",
            general(""),
            ground("")
        ));
        assert!(no_estate(&infinity).is_err());
        let nan = member(&format!(
            "{}{}  <Terrain>\n    <WaterHeight>NaN</WaterHeight>\n  </Terrain>\n",
            general(""),
            ground("")
        ));
        let parsed = no_estate(&nan).unwrap();
        assert_eq!(parsed.settings.water_height, MAX_WATER);
    }

    #[test]
    fn the_copy_list_applies_the_setters_and_leaves_the_rest() {
        let mut live = fresh_settings();
        live.maturity = 3;
        live.fixed_sun = true;
        live.sun_position = 5.5;
        live.use_estate_sun = true;
        live.telehub_object = Uuid::new_v4();
        let old_cache = Uuid::new_v4();
        live.cache_id = Some(old_cache);
        live.spawn_points = vec![SpawnPoint {
            yaw: 9.0,
            pitch: 9.0,
            distance: 9.0,
        }];
        let mut parsed = fresh_settings();
        parsed.use_estate_sun = false;
        parsed.agent_limit = 55;
        parsed.allow_damage = true;
        parsed.maturity = 7;
        parsed.fixed_sun = true;
        parsed.sun_position = 9.0;
        parsed.object_bonus = 2.5;
        parsed.water_height = 30.0;
        parsed.telehub_object = Uuid::from_u128(0xabcd);
        parsed.spawn_points = vec![
            SpawnPoint {
                yaw: 1.0,
                pitch: 2.0,
                distance: 3.0,
            },
            SpawnPoint {
                yaw: 4.0,
                pitch: 5.0,
                distance: 6.0,
            },
        ];
        copy_into(&mut live, parsed, 1700000000, "abc".to_owned());
        assert_eq!(live.agent_limit, 55);
        assert!(live.allow_damage);
        assert_eq!(live.object_bonus, 2.5);
        assert_eq!(live.water_height, 30.0);
        // Maturity, FixedSun and SunPosition keep their live values.
        assert_eq!(live.maturity, 3);
        assert!(live.fixed_sun);
        assert_eq!(live.sun_position, 5.5);
        assert!(!live.use_estate_sun);
        assert_eq!(live.telehub_object, Uuid::from_u128(0xabcd));
        assert_eq!(live.spawn_points.len(), 2);
        assert_eq!(live.loaded_creation_datetime, 1700000000);
        assert_eq!(live.loaded_creation_id, "abc");
        assert!(live.cache_id.is_some_and(|id| id != old_cache));
        // A zero classic texture took the shipped default; PBR did not.
        assert_eq!(
            live.terrain_textures[0],
            Uuid::from_u128(DEFAULT_TEXTURES[0])
        );
        assert!(live.terrain_pbr[0].is_nil());
    }

    #[test]
    fn bool_parse_accepts_only_the_two_words() {
        // The C# `bool.Parse` answers, written out so the expectations do
        // not recompute the predicate under test: the two words in any
        // case with surrounding whitespace, nothing else.
        for (input, expected) in [
            ("true", Some(true)),
            ("TRUE", Some(true)),
            (" true ", Some(true)),
            ("False", Some(false)),
            ("fAlSe", Some(false)),
        ] {
            assert_eq!(parse_bool(input), expected, "{input:?}");
        }
        for bad in ["1", "0", "", "yes", "tru", "true false", "t\0rue"] {
            assert_eq!(parse_bool(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn int_parse_rejects_commas_points_and_exponents() {
        for good in ["5", " 5 ", "+5", "-0", "2147483647", "-2147483648", "007"] {
            assert!(parse_int(good).is_some(), "{good:?}");
        }
        for bad in [
            "1,000",
            "5.0",
            "1e2",
            "0x10",
            "",
            "--1",
            "++1",
            "1-2",
            "2147483648",
            "-2147483649",
            "99999999999999999999",
            "1 2",
            "5.",
            ".5",
            "Infinity",
            "∞",
        ] {
            assert_eq!(parse_int(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn real_parse_follows_the_en_us_grammar() {
        // Measured against the pinned runtime's assemblies.
        let good: &[(&str, f64)] = &[
            ("1,000", 1000.0),
            ("1,000.5", 1000.5),
            ("1,,000", 1000.0),
            ("1,", 1.0),
            ("1,00", 100.0),
            ("1,0000", 10000.0),
            ("5", 5.0),
            ("  7  ", 7.0),
            ("5.", 5.0),
            (".5", 0.5),
            ("1e5", 100000.0),
            ("1E5", 100000.0),
            ("1e+5", 100000.0),
            ("0.1e-1", 0.01),
            ("5,000.25e-2", 50.0025),
            ("1,234567.89", 1234567.89),
            ("-0", -0.0),
            ("+3.5", 3.5),
            // Overflow and underflow saturate to the limits, as the pinned
            // runtime's assemblies do; a Rust parse gives the same values.
            ("1e400", f64::INFINITY),
            ("-1e400", f64::NEG_INFINITY),
            ("1e309", f64::INFINITY),
            ("1e-400", 0.0),
            ("0e400", 0.0),
            ("1.7976931348623158e308", f64::MAX),
        ];
        for (text, expected) in good {
            let parsed = parse_real(text).unwrap_or_else(|| panic!("{text:?} did not parse"));
            assert_eq!(parsed.to_bits(), expected.to_bits(), "{text:?}");
        }
        assert!(parse_real("∞").is_some_and(|v| v == f64::INFINITY));
        assert!(parse_real("-∞").is_some_and(|v| v == f64::NEG_INFINITY));
        // A negative underflow keeps its sign: -0.
        assert!(parse_real("-1e-400").is_some_and(|v| v == 0.0 && v.is_sign_negative()));
        assert!(parse_real("∞").is_some_and(|v| v.is_infinite()));
        for text in ["NaN", "nan", "NAN", "-NaN"] {
            assert!(parse_real(text).is_some_and(|v| v.is_nan()), "{text:?}");
        }
        for bad in [
            "Infinity",
            "-Infinity",
            ",000",
            "1.000,5",
            "1,000.5,5",
            "0x10",
            "1_000",
            "1 2",
            "",
            "--1",
            "++1",
            "1-2",
            "1.5.5",
            "5..5",
            "e5",
            ".e5",
            "1e",
            "1e+",
            "1.5e",
            "1e5.5",
            "١٢٣",
            ".",
            "e",
            "+",
            "-",
            "1..",
            "∞5",
            "5∞",
            "NaN5",
            "1e5e5",
        ] {
            assert_eq!(parse_real(bad), None, "{bad:?} parsed");
        }
    }

    #[test]
    fn float_parse_matches_the_double_grammar_at_f32_width() {
        assert_eq!(parse_f32("123.456"), Some(123.456));
        assert_eq!(parse_f32("1,000"), Some(1000.0));
        assert!(parse_f32("∞").is_some_and(|v| v == f32::INFINITY));
        assert!(parse_f32("-∞").is_some_and(|v| v == f32::NEG_INFINITY));
        assert!(parse_f32("nan").is_some_and(|v| v.is_nan()));
        assert_eq!(parse_f32("Infinity"), None);
        assert_eq!(parse_f32("1,000.5,5"), None);
        // The f32 overflow and underflow limits, as the runtime reports them.
        assert!(parse_f32("1e40").is_some_and(|v| v == f32::INFINITY));
        assert!(parse_f32("3.4028236e38").is_some_and(|v| v == f32::INFINITY));
        assert_eq!(parse_f32("1e-50"), Some(0.0));
    }

    #[test]
    fn spawn_parse_needs_exactly_three_numeric_parts() {
        let point = parse_spawn("1,2,3").unwrap();
        assert_eq!((point.yaw, point.pitch, point.distance), (1.0, 2.0, 3.0));
        assert_eq!(parse_spawn("1,∞,3").unwrap().pitch, f32::INFINITY);
        for bad in ["", "1", "1,2", "1,2,3,4", "a,b,c", "1,2,", "1,,3"] {
            assert_eq!(parse_spawn(bad), None, "{bad:?} parsed");
        }
    }

    #[test]
    fn uuid_parse_ignores_the_tail_after_the_fixed_part() {
        // `UUID.Parse`, as the serializer calls it: the tail after the fixed
        // part is ignored, so trailing spaces and garbage after 36 (or 32)
        // characters are accepted; the fixed part must still be exact.
        assert_eq!(
            parse_uuid_ignoring_tail("12345678-90ab-cdef-1234-567890abcdef"),
            Uuid::parse_str("12345678-90ab-cdef-1234-567890abcdef").ok()
        );
        assert!(parse_uuid_ignoring_tail("12345678-90ab-cdef-1234-567890abcdef ").is_some());
        assert!(parse_uuid_ignoring_tail("12345678-90ab-cdef-1234-567890abcdefxyz").is_some());
        assert!(parse_uuid_ignoring_tail("1234567890abcdef1234567890abcdef").is_some());
        assert!(parse_uuid_ignoring_tail("").is_none());
        assert!(parse_uuid_ignoring_tail("garbage").is_none());
        assert!(parse_uuid_ignoring_tail("12345678-90ab-cdef-1234-567890abcdeg").is_none());
    }

    // ---- The Pin10 fixture observations ----
    //
    // `tools/oar-settings-oracle` runs the C# load over seeded scratch stores
    // and records what the live object, the stored row, the environment row
    // and the estate row become. This drives `load_oar_settings` over the same
    // archive bytes and compares. The cache id is `UUID.Random()` on every
    // load, so it folds to the recorded "changed from the seeded decoy"
    // booleans instead of a value.

    use crate::environment::{load_region_environment, store_region_environment};
    use crate::estate_store::{link_region, load_estate};
    use crate::settings::read_stored_settings;
    use serde_json::{Value, json};

    /// The estate tables the region-store fixture does not carry: the same
    /// schema as the estate_store tests, minus the migrations, which the
    /// fixture has its own of and only gains the `EstateStore` row.
    const ESTATE_TABLES: &[&str] = &[
        "CREATE TABLE estate_map (RegionID TEXT, EstateID INTEGER)",
        "CREATE UNIQUE INDEX estate_map_region_id ON estate_map(RegionID)",
        "CREATE TABLE estate_settings (
            EstateID INTEGER PRIMARY KEY,
            EstateName TEXT,
            AllowLandmark INTEGER,
            AllowParcelChanges INTEGER,
            AllowSetHome INTEGER,
            ParentEstateID INTEGER,
            BillableFactor REAL,
            PricePerMeter INTEGER,
            RedirectGridX INTEGER,
            RedirectGridY INTEGER,
            UseGlobalTime INTEGER,
            FixedSun INTEGER,
            SunPosition REAL,
            AllowVoice INTEGER,
            AllowDirectTeleport INTEGER,
            DenyAnonymous INTEGER,
            DenyIdentified INTEGER,
            DenyTransacted INTEGER,
            AbuseEmailToEstateOwner INTEGER,
            BlockDwell INTEGER,
            EstateSkipScripts INTEGER,
            ResetHomeOnTeleport INTEGER,
            TaxFree INTEGER,
            PublicAccess INTEGER,
            AbuseEmail TEXT,
            EstateOwner TEXT,
            DenyMinors INTEGER,
            AllowEnviromentOverride INTEGER
        )",
        "CREATE TABLE estate_managers (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_users (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_groups (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_allowed_experiences (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_key_experiences (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estate_blocked_experiences (EstateID INTEGER, uuid TEXT)",
        "CREATE TABLE estateban (
            EstateID INTEGER,
            bannedUUID TEXT,
            bannedIp TEXT,
            bannedIpHostMask TEXT,
            bannedNameMask TEXT,
            banningUUID TEXT,
            banTime INTEGER
        )",
    ];

    /// One case's store: the region fixture copy plus the estate tables.
    async fn settings_store() -> (ferroan_testkit::TempDir, ferroan_db::Pool) {
        let dir = ferroan_testkit::TempDir::new("ferroan-oar-settings-fixture");
        let path = dir.path().join("RegionStore.db");
        let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/db/sqlite/RegionStore.db");
        std::fs::copy(&fixture, &path).unwrap();
        let connection = format!("URI=file:{};UseUTF16Encoding=True", path.display());
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let db = pool.sqlite().unwrap();
        sqlx::query("INSERT INTO migrations (name, version) VALUES ('EstateStore', 13)")
            .execute(db)
            .await
            .unwrap();
        for statement in ESTATE_TABLES {
            sqlx::query(statement).execute(db).await.unwrap();
        }
        (dir, pool)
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

    /// The oracle's decoy row: `DecoySettings()` over the same
    /// `new RegionSettings()` base as [`fresh_settings`]. Every case checks
    /// this mirror against the fixture's own seed dump.
    fn decoy(region: Uuid) -> RegionSettings {
        let mut settings = fresh_settings();
        settings.region_id = region;
        settings.agent_limit = 91;
        settings.maturity = 3;
        settings.object_bonus = 0.75;
        settings.water_height = 25.0;
        settings.terrain_start_heights[0] = 11.0;
        settings.terrain_height_ranges[0] = 61.0;
        settings.terrain_textures = [
            "00000000-0000-0000-0000-0000000000e1",
            "00000000-0000-0000-0000-0000000000e2",
            "00000000-0000-0000-0000-0000000000e3",
            "00000000-0000-0000-0000-0000000000e4",
        ]
        .map(|text| Uuid::parse_str(text).unwrap());
        settings.terrain_pbr = [
            "00000000-0000-0000-0000-0000000000e5",
            "00000000-0000-0000-0000-0000000000e6",
            "00000000-0000-0000-0000-0000000000e7",
            "00000000-0000-0000-0000-0000000000e8",
        ]
        .map(|text| Uuid::parse_str(text).unwrap());
        settings.telehub_object = Uuid::parse_str("00000000-0000-0000-0000-0000000000d2").unwrap();
        settings.sandbox = true;
        settings.god_block_search = true;
        settings.casino = true;
        settings.covenant_datetime = 1234567;
        settings.cache_id = Some(Uuid::new_v4());
        settings.spawn_points = vec![SpawnPoint {
            yaw: 9.0,
            pitch: 8.0,
            distance: 7.0,
        }];
        settings
    }

    /// The oracle's seeded estate: `LoadEstateSettings(regionId, true)` creates
    /// the first estate (id 101), then three fields are set before the store.
    /// The fields the dump does not record keep plausible defaults; the row
    /// comparison only reads the four it records.
    fn seed_estate(region: Uuid) -> StoredEstate {
        StoredEstate {
            estate_id: 101,
            regions: vec![region],
            name: "seeded estate".to_owned(),
            owner: Uuid::nil(),
            abuse_email: String::new(),
            parent_estate_id: 0,
            price_per_meter: 0,
            redirect_grid_x: 0,
            redirect_grid_y: 0,
            billable_factor: 1.0,
            sun_position: 0.0,
            allow_landmark: true,
            allow_parcel_changes: true,
            allow_set_home: true,
            use_global_time: false,
            fixed_sun: false,
            allow_voice: true,
            allow_direct_teleport: false,
            deny_anonymous: false,
            deny_identified: false,
            deny_transacted: false,
            abuse_email_to_estate_owner: false,
            block_dwell: false,
            estate_skip_scripts: false,
            reset_home_on_teleport: false,
            tax_free: false,
            public_access: true,
            deny_minors: false,
            allow_environment_override: false,
            managers: Vec::new(),
            users: Vec::new(),
            groups: Vec::new(),
            allowed_experiences: Vec::new(),
            key_experiences: Vec::new(),
            blocked_experiences: Vec::new(),
            bans: Vec::new(),
        }
    }

    /// The oracle's `SettingsDump`, key for key. The sun fields are the inert
    /// getters' constants, as C# dumps them. One insert per key: a single
    /// `json!` of this width exceeds the macro recursion limit.
    #[allow(clippy::too_many_lines)]
    fn settings_json(settings: &RegionSettings) -> Value {
        let mut map = serde_json::Map::new();
        map.insert("regionUuid".into(), json!(settings.region_id.to_string()));
        map.insert("agentLimit".into(), json!(settings.agent_limit));
        map.insert("allowDamage".into(), json!(settings.allow_damage));
        map.insert(
            "allowLandJoinDivide".into(),
            json!(settings.allow_land_join_divide),
        );
        map.insert("allowLandResell".into(), json!(settings.allow_land_resell));
        map.insert("blockFly".into(), json!(settings.block_fly));
        map.insert(
            "blockLandShowInSearch".into(),
            json!(settings.block_show_in_search),
        );
        map.insert("blockTerraform".into(), json!(settings.block_terraform));
        map.insert(
            "disableCollisions".into(),
            json!(settings.disable_collisions),
        );
        map.insert("disablePhysics".into(), json!(settings.disable_physics));
        map.insert("disableScripts".into(), json!(settings.disable_scripts));
        map.insert("maturity".into(), json!(settings.maturity));
        map.insert("restrictPushing".into(), json!(settings.restrict_pushing));
        map.insert("objectBonus".into(), json!(settings.object_bonus));
        map.insert(
            "elevation1Sw".into(),
            json!(settings.terrain_start_heights[0]),
        );
        map.insert(
            "elevation1Nw".into(),
            json!(settings.terrain_start_heights[1]),
        );
        map.insert(
            "elevation1Se".into(),
            json!(settings.terrain_start_heights[2]),
        );
        map.insert(
            "elevation1Ne".into(),
            json!(settings.terrain_start_heights[3]),
        );
        map.insert(
            "elevation2Sw".into(),
            json!(settings.terrain_height_ranges[0]),
        );
        map.insert(
            "elevation2Nw".into(),
            json!(settings.terrain_height_ranges[1]),
        );
        map.insert(
            "elevation2Se".into(),
            json!(settings.terrain_height_ranges[2]),
        );
        map.insert(
            "elevation2Ne".into(),
            json!(settings.terrain_height_ranges[3]),
        );
        map.insert("waterHeight".into(), json!(settings.water_height));
        map.insert(
            "terrainRaiseLimit".into(),
            json!(settings.terrain_raise_limit),
        );
        map.insert(
            "terrainLowerLimit".into(),
            json!(settings.terrain_lower_limit),
        );
        map.insert("useEstateSun".into(), json!(settings.use_estate_sun));
        map.insert("sandbox".into(), json!(settings.sandbox));
        map.insert("fixedSun".into(), json!(settings.fixed_sun));
        map.insert("sunPosition".into(), json!(settings.sun_position));
        map.insert(
            "telehubObject".into(),
            json!(settings.telehub_object.to_string()),
        );
        map.insert(
            "terrainTexture1".into(),
            json!(settings.terrain_textures[0].to_string()),
        );
        map.insert(
            "terrainTexture2".into(),
            json!(settings.terrain_textures[1].to_string()),
        );
        map.insert(
            "terrainTexture3".into(),
            json!(settings.terrain_textures[2].to_string()),
        );
        map.insert(
            "terrainTexture4".into(),
            json!(settings.terrain_textures[3].to_string()),
        );
        map.insert(
            "terrainPbr1".into(),
            json!(settings.terrain_pbr[0].to_string()),
        );
        map.insert(
            "terrainPbr2".into(),
            json!(settings.terrain_pbr[1].to_string()),
        );
        map.insert(
            "terrainPbr3".into(),
            json!(settings.terrain_pbr[2].to_string()),
        );
        map.insert(
            "terrainPbr4".into(),
            json!(settings.terrain_pbr[3].to_string()),
        );
        map.insert("covenant".into(), json!(settings.covenant.to_string()));
        map.insert(
            "covenantChangedDateTime".into(),
            json!(settings.covenant_datetime),
        );
        map.insert(
            "terrainImageId".into(),
            json!(settings.map_tile_id.to_string()),
        );
        map.insert(
            "parcelImageId".into(),
            json!(settings.parcel_tile_id.to_string()),
        );
        map.insert("godBlockSearch".into(), json!(settings.god_block_search));
        map.insert("casino".into(), json!(settings.casino));
        map.insert(
            "loadedCreationDateTime".into(),
            json!(settings.loaded_creation_datetime),
        );
        map.insert(
            "loadedCreationId".into(),
            json!(settings.loaded_creation_id),
        );
        map.insert(
            "spawnPoints".into(),
            json!(
                settings
                    .spawn_points
                    .iter()
                    .map(|point| {
                        json!({
                            "yaw": f64::from(point.yaw),
                            "pitch": f64::from(point.pitch),
                            "distance": f64::from(point.distance),
                        })
                    })
                    .collect::<Vec<_>>()
            ),
        );
        Value::Object(map)
    }

    /// The oracle's `EstateDump`: the four recorded estate fields.
    fn estate_json(estate: &StoredEstate) -> Value {
        json!({
            "estateId": estate.estate_id,
            "name": estate.name,
            "allowDirectTeleport": estate.allow_direct_teleport,
            "allowEnvironmentOverride": estate.allow_environment_override,
        })
    }

    /// C#'s `LoadedCreationID` is a null string until the copy list sets it,
    /// and the SQLite settings table has no column for it — the boundary
    /// [`crate::settings`] records: a missing or NULL cell loads as the empty
    /// string here. Fold the fixture's nulls so the comparison covers the
    /// fields where both models agree; the copy list itself always writes a
    /// real id, which both models carry.
    fn fold_loaded_creation_id(value: &mut Value) {
        if let Some(object) = value.as_object_mut()
            && let Some(field) = object.get_mut("loadedCreationId")
            && field.is_null()
        {
            *field = json!("");
        }
    }

    /// A recursive compare that treats numbers as numbers: the fixture holds
    /// C# `float` fields in their shortest round-trip form and Rust widens
    /// them to f64, so `9` and `9.0` must compare equal.
    fn assert_same(actual: &Value, expected: &Value, path: &str) {
        match (actual, expected) {
            (Value::Number(one), Value::Number(other)) => {
                let (one, other) = (one.as_f64().unwrap(), other.as_f64().unwrap());
                assert!(
                    one == other || (one.is_nan() && other.is_nan()),
                    "{path}: {actual} != {expected}"
                );
            }
            (Value::Array(one), Value::Array(other)) => {
                assert_eq!(one.len(), other.len(), "{path}: length differs");
                for (index, (a, b)) in one.iter().zip(other).enumerate() {
                    assert_same(a, b, &format!("{path}[{index}]"));
                }
            }
            (Value::Object(one), Value::Object(other)) => {
                assert_eq!(one.len(), other.len(), "{path}: key count differs");
                for (key, value) in one {
                    let expected_value = other
                        .get(key)
                        .unwrap_or_else(|| panic!("{path}: missing key {key}"));
                    assert_same(value, expected_value, &format!("{path}.{key}"));
                }
            }
            _ => assert_eq!(actual, expected, "{path}"),
        }
    }

    /// A kept member whose scene the caller did not seed stops the walk at
    /// that member, as an uncaught throw would: C# cannot represent the state
    /// (a matched scene always carries its RegionInfo and settings), so the
    /// abort is Ferroan's own and the pin records no observation for it.
    ///
    /// The `--merge` leg is what makes the assertions below evidence about the
    /// abort rather than about the archive: the same bytes walk cleanly and keep
    /// no member, so an archive the control or the tar reader rejected could not
    /// reach here. Dropping the `*abort` assignment reddens the outcome count,
    /// the message and the missing second member together.
    #[tokio::test]
    async fn a_member_whose_scene_is_not_seeded_aborts_the_walk_at_that_member() {
        let control = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
            "<archive major_version=\"0\" minor_version=\"3\">\n",
            "<datetime>1700000000</datetime>\n",
            "<id>11111111-2222-4333-8444-555555555555</id>\n",
            "</archive>\n",
        );
        // The body never parses: the walk stops before `process_member` reads
        // it, and a body that parsed would let a seeded leg apply it, which is
        // not what this test is about.
        let body =
            b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<RegionSettings>\n</RegionSettings>\n";
        let mut bytes = tar_member("archive.xml", control.as_bytes());
        bytes.extend(tar_member("settings/first.xml", body));
        bytes.extend(tar_member("settings/second.xml", body));
        bytes.extend(vec![0u8; 1024]);

        let (_dir, pool) = settings_store().await;
        let root = SimulatorRegion {
            id: Uuid::parse_str("11111111-2222-4333-8444-555555555555").unwrap(),
            loc_x: 0,
            loc_y: 0,
        };

        let mut merged = OarSettings {
            merge: true,
            ..OarSettings::default()
        };
        let merge = load_oar_settings(
            &pool,
            &root,
            &[root],
            &bytes,
            OarSource::TarNoSeek,
            &mut merged,
        )
        .await;
        assert!(
            merge.report.error.is_none(),
            "the archive itself did not walk: {:?}",
            merge.report.error
        );
        assert!(merge.outcomes.is_empty(), "{:?}", merge.outcomes);

        let mut state = OarSettings::default();
        let abort = load_oar_settings(
            &pool,
            &root,
            &[root],
            &bytes,
            OarSource::TarNoSeek,
            &mut state,
        )
        .await;
        let paths: Vec<&str> = abort
            .outcomes
            .iter()
            .map(|outcome| outcome.path.as_str())
            .collect();
        assert_eq!(paths, ["settings/first.xml"], "the walk stopped late");
        let outcome = &abort.outcomes[0];
        assert!(
            outcome.scene.is_some(),
            "the member resolved to a scene, so the abort is the unseeded-scene one"
        );
        assert!(!outcome.applied);
        assert!(outcome.parse_error.is_none());
        assert!(outcome.environment.is_none());
        assert!(outcome.estate.is_none());
        assert!(!outcome.handshake);
        let error = abort
            .report
            .error
            .as_deref()
            .expect("the walk aborted, so the report carries the abort");
        assert!(
            error.starts_with(
                "[ARCHIVER]: Aborting load with error in archive file settings/first.xml"
            ),
            "{error}"
        );
        assert!(
            error.contains("the load has no live settings for scene "),
            "{error}"
        );
    }

    /// A settings save the database refuses aborts the walk the same way, at the
    /// member whose write failed, and the outcome keeps the environment write
    /// that already ran. C# lets the throw out of `RegionSettings.Save()` escape
    /// the member loop and logs the same `[ARCHIVER]: Aborting load...` line, so
    /// the observable is the abort and the stop, not a caught failure.
    ///
    /// The walk reads no settings row before it writes one, so dropping the table
    /// fails the save and nothing else; the scene is read from the first walk's
    /// own report rather than hardcoded, which keeps the test honest if the
    /// control's resolved scene ever changes.
    #[tokio::test]
    async fn a_settings_save_the_database_refuses_aborts_the_walk() {
        let control = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
            "<archive major_version=\"0\" minor_version=\"3\">\n",
            "<datetime>1700000000</datetime>\n",
            "<id>11111111-2222-4333-8444-555555555555</id>\n",
            "</archive>\n",
        );
        let body = member(&format!("{}{}{}", general(""), ground(""), terrain("")));
        let mut bytes = tar_member("archive.xml", control.as_bytes());
        bytes.extend(tar_member("settings/first.xml", &body));
        bytes.extend(tar_member("settings/second.xml", &body));
        bytes.extend(vec![0u8; 1024]);

        let (_dir, pool) = settings_store().await;
        sqlx::query("DROP TABLE regionsettings")
            .execute(pool.sqlite().unwrap())
            .await
            .unwrap();
        let root = SimulatorRegion {
            id: Uuid::parse_str("11111111-2222-4333-8444-555555555555").unwrap(),
            loc_x: 0,
            loc_y: 0,
        };

        // The probe walk stops at the unseeded scene before it writes anything,
        // and its report carries the scene the control resolved to.
        let mut probe = OarSettings::default();
        let looked = load_oar_settings(
            &pool,
            &root,
            &[root],
            &bytes,
            OarSource::TarNoSeek,
            &mut probe,
        )
        .await;
        let scene = looked
            .report
            .entries
            .iter()
            .find(|entry| entry.path == "settings/first.xml")
            .and_then(|entry| entry.scene_id)
            .expect("the control resolved a scene");

        let mut state = OarSettings::default();
        state.scenes.insert(
            scene,
            OarSceneSettings {
                settings: fresh_settings(),
                estate: None,
                environment_version: 0,
            },
        );
        let abort = load_oar_settings(
            &pool,
            &root,
            &[root],
            &bytes,
            OarSource::TarNoSeek,
            &mut state,
        )
        .await;
        let paths: Vec<&str> = abort
            .outcomes
            .iter()
            .map(|outcome| outcome.path.as_str())
            .collect();
        assert_eq!(paths, ["settings/first.xml"], "the walk stopped late");
        let outcome = &abort.outcomes[0];
        assert!(
            outcome.parse_error.is_none(),
            "the member parsed; the save failed: {:?}",
            outcome.parse_error
        );
        assert!(
            outcome.environment.is_some(),
            "the environment write ran before the settings save"
        );
        assert!(!outcome.applied);
        assert!(outcome.estate.is_none());
        assert!(!outcome.handshake);
        let error = abort
            .report
            .error
            .as_deref()
            .expect("the walk aborted, so the report carries the abort");
        assert!(
            error.starts_with(
                "[ARCHIVER]: Aborting load with error in archive file settings/first.xml"
            ),
            "{error}"
        );
    }

    /// The third abort: an estate write the database refuses. It is the same
    /// shape as the settings save's -- C# lets the throw out of
    /// `EstateDataServiceSafe.StoreEstateSettings` escape the member loop -- and
    /// it is worth its own test because the two branches differ in what the
    /// outcome records: the estate variant keeps `OarEstateWrite::Failed`, which
    /// the settings variant never reaches.
    ///
    /// Only `estate_settings` is dropped, so the settings save succeeds and the
    /// walk gets as far as the estate; `write_sqlite` reads that table first
    /// (`estate_store.rs` 278-282), so its absence surfaces as
    /// `EstateError::Database` rather than as a missing row.
    #[tokio::test]
    async fn an_estate_write_the_database_refuses_aborts_the_walk() {
        let control = concat!(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
            "<archive major_version=\"0\" minor_version=\"3\">\n",
            "<datetime>1700000000</datetime>\n",
            "<id>11111111-2222-4333-8444-555555555555</id>\n",
            "</archive>\n",
        );
        let body = member(&format!("{}{}{}", general(""), ground(""), terrain("")));
        let mut bytes = tar_member("archive.xml", control.as_bytes());
        bytes.extend(tar_member("settings/first.xml", &body));
        bytes.extend(tar_member("settings/second.xml", &body));
        bytes.extend(vec![0u8; 1024]);

        let (_dir, pool) = settings_store().await;
        sqlx::query("DROP TABLE estate_settings")
            .execute(pool.sqlite().unwrap())
            .await
            .unwrap();
        let root = SimulatorRegion {
            id: Uuid::parse_str("11111111-2222-4333-8444-555555555555").unwrap(),
            loc_x: 0,
            loc_y: 0,
        };

        let mut probe = OarSettings::default();
        let looked = load_oar_settings(
            &pool,
            &root,
            &[root],
            &bytes,
            OarSource::TarNoSeek,
            &mut probe,
        )
        .await;
        let scene = looked
            .report
            .entries
            .iter()
            .find(|entry| entry.path == "settings/first.xml")
            .and_then(|entry| entry.scene_id)
            .expect("the control resolved a scene");

        let mut state = OarSettings::default();
        state.scenes.insert(
            scene,
            OarSceneSettings {
                settings: fresh_settings(),
                estate: Some(seed_estate(scene)),
                environment_version: 0,
            },
        );
        let abort = load_oar_settings(
            &pool,
            &root,
            &[root],
            &bytes,
            OarSource::TarNoSeek,
            &mut state,
        )
        .await;
        let paths: Vec<&str> = abort
            .outcomes
            .iter()
            .map(|outcome| outcome.path.as_str())
            .collect();
        assert_eq!(paths, ["settings/first.xml"], "the walk stopped late");
        let outcome = &abort.outcomes[0];
        assert!(
            outcome.parse_error.is_none(),
            "the member parsed; the estate write failed: {:?}",
            outcome.parse_error
        );
        assert!(
            matches!(outcome.estate, Some(OarEstateWrite::Failed(_))),
            "the estate write ran and failed: {:?}",
            outcome.estate
        );
        assert!(!outcome.applied);
        let error = abort
            .report
            .error
            .as_deref()
            .expect("the walk aborted, so the report carries the abort");
        assert!(
            error.starts_with(
                "[ARCHIVER]: Aborting load with error in archive file settings/first.xml"
            ),
            "{error}"
        );
    }

    #[tokio::test]
    #[allow(clippy::too_many_lines)]
    async fn pin10_settings_loads_match_the_recorded_observations() {
        let document: Value =
            serde_json::from_str(include_str!("../../../../fixtures/oar-settings/load.json"))
                .unwrap();
        let references = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/REFERENCES.md"),
        )
        .unwrap();
        let revision = document["revision"].as_str().unwrap();
        assert!(
            references.contains(&format!("`{revision}`")),
            "{revision} missing from REFERENCES.md"
        );
        let cases = document["cases"].as_array().unwrap();
        assert!(cases.len() >= 20, "only {} cases", cases.len());
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let seed = &case["seed"];
            let post = &case["post"];
            let region = Uuid::parse_str(seed["settings"]["regionUuid"].as_str().unwrap()).unwrap();
            let at = |what: &str| format!("{name}: {what}");

            let (_dir, pool) = settings_store().await;

            // Seed the way the oracle does: the decoy row, the environment row
            // and the created estate.
            let decoy = decoy(region);
            let mut expected = seed["settings"].clone();
            fold_loaded_creation_id(&mut expected);
            assert_same(&settings_json(&decoy), &expected, &at("seed decoy"));
            store_region_settings(&pool, &decoy).await.unwrap();
            let env_seed = seed["environment"].as_str();
            if let Some(text) = env_seed {
                store_region_environment(&pool, region, text).await.unwrap();
            }
            let seeded_estate = seed["estate"].as_bool().unwrap();
            let mut estate_seed = None;
            if seeded_estate {
                let estate = seed_estate(region);
                let db = pool.sqlite().unwrap();
                sqlx::query("INSERT INTO estate_settings (EstateID) VALUES (?1)")
                    .bind(i64::from(estate.estate_id))
                    .execute(db)
                    .await
                    .unwrap();
                write_estate(&pool, &estate).await.unwrap();
                link_region(&pool, region, estate.estate_id).await.unwrap();
                estate_seed = Some(estate);
            }

            let mut state = OarSettings {
                merge: case["merge"].as_bool().unwrap(),
                ..OarSettings::default()
            };
            state.scenes.insert(
                region,
                OarSceneSettings {
                    settings: decoy.clone(),
                    estate: estate_seed,
                    environment_version: seed["envVersion"].as_i64().unwrap() as i32,
                },
            );

            // The same archive bytes the C# loader read: control first, then
            // the members, then the two zero blocks the writer appends — or,
            // for a `tarCut` case, the 100 bytes of the next member's header
            // the writer kept before the stream was cut there.
            let root = SimulatorRegion {
                id: region,
                loc_x: 0,
                loc_y: 0,
            };
            let mut bytes = tar_member("archive.xml", case["control"].as_str().unwrap().as_bytes());
            for member in case["members"].as_array().unwrap() {
                let body: Vec<u8> = match member["text"].as_str() {
                    Some(text) => text.as_bytes().to_vec(),
                    None => member["bytes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|byte| byte.as_u64().unwrap() as u8)
                        .collect(),
                };
                bytes.extend(tar_member(member["path"].as_str().unwrap(), &body));
            }
            match case["tarCut"].as_i64() {
                Some(cut) => {
                    // The oracle's stub: a 512-byte header for
                    // `assets/cut.bin` whose first 100 bytes are the name
                    // over zeros, kept to the recorded cut. Its own fields
                    // past byte 100 never reach either reader.
                    bytes.extend(header_only("assets/cut.bin", 0));
                    let cut = usize::try_from(cut).expect("the recorded tar cut");
                    assert!(
                        cut > bytes.len() - 512 && cut <= bytes.len(),
                        "the cut {cut} does not land in the stub header"
                    );
                    bytes.truncate(cut);
                }
                None => bytes.extend(vec![0u8; 1024]),
            }

            let load = load_oar_settings(
                &pool,
                &root,
                &[root],
                &bytes,
                OarSource::TarNoSeek,
                &mut state,
            )
            .await;

            // Nothing escaped the C# walk, and the walk's own outcome matches.
            assert!(
                post["threw"].is_null(),
                "{}: the C# walk threw {post}",
                at("no escape")
            );
            assert_eq!(
                load.report.error.is_some(),
                post["abortLogged"].as_bool().unwrap(),
                "{}: abort",
                at("walk")
            );
            assert_eq!(
                load.report.error.is_none(),
                post["completedLogged"].as_bool().unwrap(),
                "{}: completion",
                at("walk")
            );
            let members = case["members"].as_array().unwrap();
            assert_eq!(
                load.outcomes.len(),
                if state.merge { 0 } else { members.len() },
                "{}: outcome count",
                at("walk")
            );
            assert_eq!(
                load.outcomes
                    .iter()
                    .any(|outcome| outcome.parse_error.is_some()),
                post["parseLogged"].as_bool().unwrap(),
                "{}: parse failure",
                at("walk")
            );
            // The tail ran for every scene any member resolved to, and the
            // object clear only on a non-merge load — both only when the
            // walk completed: the pin's catch returns before the tail, so a
            // walk error skips it exactly as an abort does. The telehub
            // reset the tail's LoadObjects performs shows up in the memory
            // dump below.
            let contexts = load
                .report
                .entries
                .iter()
                .any(|entry| entry.scene_id.is_some());
            let completed = load.report.error.is_none();
            assert_eq!(
                completed && contexts,
                post["tailLogged"].as_bool().unwrap(),
                "{}: tail",
                at("walk")
            );
            assert_eq!(
                completed && contexts && !state.merge,
                post["clearingLogged"].as_bool().unwrap(),
                "{}: clearing",
                at("walk")
            );

            // One handshake per viewer per applied member.
            let applied = load
                .outcomes
                .iter()
                .filter(|outcome| outcome.applied)
                .count();
            let handshakes = post["handshakes"].as_array().unwrap();
            assert_eq!(handshakes.len(), 2, "{}: viewers", at("handshake"));
            assert_eq!(
                handshakes[0],
                handshakes[1],
                "{}: viewers disagree",
                at("handshake")
            );
            assert_eq!(
                handshakes[0].as_u64().unwrap(),
                applied as u64,
                "{}: count",
                at("handshake")
            );
            assert_eq!(
                load.outcomes
                    .iter()
                    .filter(|outcome| outcome.handshake)
                    .count(),
                applied,
                "{}: flags",
                at("handshake")
            );

            // The live object and the stored row, field by field.
            let live = &state.scenes[&region].settings;
            let mut expected = post["memory"].clone();
            fold_loaded_creation_id(&mut expected);
            assert_same(&settings_json(live), &expected, &at("memory"));
            // The stored row as the C# readback instance reads it: the store's
            // raw row, without the `Scene.Init` terrain fill that
            // `open_region_settings` applies.
            let stored = read_stored_settings(&pool, region)
                .await
                .unwrap()
                .unwrap_or_else(|| panic!("{}", at("stored row missing")));
            let mut expected = post["stored"].clone();
            fold_loaded_creation_id(&mut expected);
            assert_same(&settings_json(&stored), &expected, &at("stored"));
            // The fold the C# records: `CacheID != decoy.CacheID &&
            // CacheID != UUID.Zero` — the zero exclusion keeps a nil cache
            // id from passing as "changed".
            assert_eq!(
                live.cache_id != decoy.cache_id && live.cache_id != Some(Uuid::nil()),
                post["memoryCacheIdChanged"].as_bool().unwrap(),
                "{}: memory cache id",
                at("cache")
            );
            assert_eq!(
                stored.cache_id != decoy.cache_id && stored.cache_id != Some(Uuid::nil()),
                post["storedCacheIdChanged"].as_bool().unwrap(),
                "{}: stored cache id",
                at("cache")
            );

            // The environment row: text, version and removal.
            let env_row = load_region_environment(&pool, region).await.unwrap();
            assert_eq!(
                env_row,
                post["environmentRow"].as_str().unwrap_or(""),
                "{}: environment row",
                at("environment")
            );
            let last_environment = load
                .outcomes
                .iter()
                .filter_map(|outcome| outcome.environment.as_ref())
                .next_back();
            match (post["environmentRow"].as_str(), last_environment) {
                (Some(text), Some(environment)) => {
                    assert_eq!(
                        environment.stored.as_deref(),
                        Some(text),
                        "{}: written text",
                        at("environment")
                    );
                    assert!(
                        environment.error.is_none(),
                        "{}: store error {:?}",
                        at("environment"),
                        environment.error
                    );
                }
                (Some(text), None) => {
                    // Nothing stored an environment: the seeded row stands.
                    assert_eq!(
                        text,
                        env_seed.unwrap(),
                        "{}: seeded row stands",
                        at("environment")
                    );
                }
                (None, Some(environment)) => {
                    assert!(environment.removed, "{}: removal", at("environment"));
                    assert_eq!(environment.version, -1, "{}: version", at("environment"));
                    assert!(
                        post["regionEnvironmentVersion"].is_null(),
                        "{}: version dump",
                        at("environment")
                    );
                }
                (None, None) => panic!("{}: no environment anywhere", at("environment")),
            }
            // The counter the next load continues from: the recorded version
            // while an environment stands, -1 once the row is removed.
            let version = state.scenes[&region].environment_version;
            match post["regionEnvironmentVersion"].as_i64() {
                Some(recorded) => {
                    assert_eq!(version as i64, recorded, "{}: counter", at("environment"))
                }
                None => assert_eq!(version, -1, "{}: counter", at("environment")),
            }

            // The estate row and the in-memory merge. Without a seeded estate
            // there is no row to read and no in-memory object: C# merges into
            // a default it then fails to store, the recorded `Skipped`.
            let estate_row = load_estate(&pool, region).await.unwrap();
            if seeded_estate {
                let row = estate_row.unwrap_or_else(|| panic!("{}", at("seeded estate gone")));
                assert_same(&estate_json(&row), &post["estateRow"], &at("estate row"));
                let memory = state.scenes[&region].estate.as_ref().unwrap();
                assert_eq!(
                    memory.allow_direct_teleport,
                    post["memoryEstate"]["allowDirectTeleport"]
                        .as_bool()
                        .unwrap(),
                    "{}: memory teleport",
                    at("estate")
                );
                assert_eq!(
                    memory.allow_environment_override,
                    post["memoryEstate"]["allowEnvironmentOverride"]
                        .as_bool()
                        .unwrap(),
                    "{}: memory override",
                    at("estate")
                );
                for outcome in &load.outcomes {
                    if let Some(write) = &outcome.estate {
                        assert!(
                            matches!(write, OarEstateWrite::Written),
                            "{}: estate write {write:?}",
                            at("estate")
                        );
                    }
                }
            } else {
                assert!(
                    estate_row.is_none(),
                    "{}: unexpected estate row",
                    at("estate")
                );
            }

            pool.close().await;
        }
    }
}

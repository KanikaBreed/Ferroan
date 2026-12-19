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
// Ported to Rust for Ferroan from
//   Source/OpenSim.Framework/ViewerEnvironment.cs (FromOSD, ToOSD,
//     FromOSDString, ToOSDString, SortAltitudes, GatherAssets)
//   Source/OpenSim.Framework/ViewerDaycycle.cs (FromOSD, ToOSD, GatherAssets)
//   Source/OpenSim.Framework/ViewerSky.cs (FromOSD, ToOSD)
//   Source/OpenSim.Framework/ViewerWater.cs (FromOSD, ToOSD)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse.StructuredData/StructuredData.cs (AsString, AsUUID,
//     AsVector2, AsVector3, AsVector4, AsQuaternion, the implicit conversions)
//   OpenMetaverse.Types/UUID.cs (TryParse)
//   OpenMetaverse.Types/Quaternion.cs, Vector3.cs and Utils.cs (Slerp, Dot,
//     Normalize, Vector3.Normalize, Clamp, ApproxEqual, TWO_PI) — taken from
//     the UtopiaSkye.OpenMetaverse.Types 1.2.9 package the pin builds against
//     (Directory.Build.props 31), not from the source checkout below: the
//     package's `Slerp` is a different function, its transcendentals being
//     `MathF`'s and its dot product an SSE one, and every figure this module
//     records for those five was measured against the package on .NET 10.0.15.
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `ViewerEnvironment` model behind an OAR settings member's
//! `<Environment><data>` element and the `regionenvironment` row
//! [`crate::store_on_region`] writes (Q222).
//!
//! `FromOSDString` is the C# shape exactly: it deserializes with the
//! auto-detecting parser (`deserialize_document`), runs `FromOSD`, and
//! answers `null` for every failure — an unparsable document, a frames or
//! track entry that is not a map, a string component that will not parse. An
//! empty or whitespace body deserializes to the undefined OSD and keeps the
//! fresh defaults, so it is a valid environment: the notation writer records
//! a null day-cycle name as the empty string (the Pin10 fixture stores
//! `'name':''` for the default cycle), and [`ViewerEnvironment::to_osd_string`]
//! — the C# `ToOSDString` — answers that notation for every environment,
//! parsed or fresh.
//!
//! The `Osd` representation folds a parsed UUID into its hyphenated string
//! and a date, uri or binary into undefined, so `AsString` of those C# forms
//! answers the empty string here instead of their formatted text. No member
//! shape the fixtures name produces one. The C# span scans count UTF-16
//! units; the scans here count `char`s, which differs only for astral
//! characters inside a component.
//!
//! Three fields the pin writes and no observable step reads are not modelled:
//! `ViewerEnvironment.IsLegacy` (86, assigned `false` at 366, read nowhere in
//! the pinned tree), `ViewerEnvironment.DayCycleName` (87, never assigned or
//! read anywhere) and `ViewerDaycycle.IsStaticDayCycle` (55, assigned at 114
//! from a sky track of exactly one keyframe at `-1f`, read nowhere). No
//! serialized form carries any of the three, so a port that modelled them would
//! carry a field no observable step can reach. `docs/found/Q569b.md` records
//! the scan.
//!
//! The two `Name` fields are a different case, and this file's earlier draft
//! put them in the same class and was wrong: both are reachable and `docs/found/
//! Q569b.md` records the correction. `SkyData.Name` (153, default `"DefaultSky"`)
//! is written into the frame map by `ToWLOSD` 254, so `crate::sky::SkyData::name`
//! exists to reproduce that byte; `ToOSD` 262 does not write it. `WaterData.Name`
//! (`ViewerWater.cs` 49) is written by neither of its serializers but read by
//! `ViewerEnvironment.FromLightShare` 259-260, which keys the water frames and
//! the water track by it. Neither is read back out of a document: `FromWLOSD`
//! 227 and `FromOSD` 451 take the sky name from their argument, which
//! `ViewerDaycycle` supplies from the frame's own dictionary key.

use std::cmp::Ordering;
use std::collections::HashMap;

use ferroan_diag::{
    Action, Hit, Kind, REGION_ENVIRONMENT_ALTITUDES, REGION_ENVIRONMENT_FRAME_ENTRIES,
    REGION_ENVIRONMENT_TRACK_ENTRIES, hit, refuse,
};
use ferroan_llsd::{Llsd, Map, format_real, to_notation_full};
use uuid::Uuid;

use crate::environment::{
    Osd, as_integer, as_real, deserialize_document, osd_from_llsd, osd_to_llsd,
};
use crate::sky::{FrameError, GatheredAssets};

/// A model call the C# would answer with an exception: a frames or track
/// entry that is not a map, or a string component that will not parse. The
/// message never surfaces — `FromOSDString` turns every failure into `null`.
#[derive(Debug)]
struct Failed;

type Modelled<T = ()> = Result<T, Failed>;

/// `DayCycle.TrackEntry`: one keyframe.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackEntry {
    /// `time`, widened from the member's real.
    pub time: f32,
    /// `frameName`, the `AsString` of the member's value.
    pub frame_name: String,
}

/// `DayCycle`. The frames keep their dictionary order: water frames first,
/// then sky frames, each in insertion order.
#[derive(Clone, Debug, PartialEq)]
pub struct DayCycle {
    /// `waterTrack`, sorted by time.
    pub water_track: Vec<TrackEntry>,
    /// `skyTrack0`, sorted by time.
    pub sky_track0: Vec<TrackEntry>,
    /// `skyTracks`, three slots that stay `None` unless a member fills them.
    pub sky_tracks: [Option<Vec<TrackEntry>>; 3],
    /// `waterframes`, insertion order.
    pub water_frames: Vec<(String, crate::water::WaterData)>,
    /// `skyframes`, insertion order.
    pub sky_frames: Vec<(String, crate::sky::SkyData)>,
    /// `Name`. A fresh cycle is null; `FromOSD` always sets one — the `name`
    /// key's value, or `DayCycle` when the cycle carries no `name` — and the
    /// notation writer records the null as the empty string (Pin10 fixture).
    pub name: Option<String>,
}

impl DayCycle {
    fn new() -> Self {
        Self {
            water_track: Vec::new(),
            sky_track0: Vec::new(),
            sky_tracks: [None, None, None],
            water_frames: Vec::new(),
            sky_frames: Vec::new(),
            // The C# `Name` is a plain field, null until `FromOSD` finds a
            // `name` key; `None` is that null. The notation writer records a
            // null name as the empty string: the Pin10 fixture stores the
            // default cycle as `'name':''`, both for the seeded environment
            // and for a parsed member without a `day_cycle`.
            name: None,
        }
    }

    fn apply_osd(&mut self, map: &[(String, Osd)]) -> Modelled {
        if let Some(Osd::Map(frames)) = field(map, "frames") {
            // The bound counts what the cell stores, not what the document
            // carries: the pin stores an entry only when its `type` reads
            // `water` or `sky` (`ViewerDaycycle.cs` 203-219) and skips every
            // other one, so a document dense in skipped entries — `'a':{}` is
            // 6 bytes, 7 with the map's separator — parses here and stores
            // nothing exactly as the pin does. The check is per entry and
            // before its frame struct is built, so a refused document has
            // built at most the bound's worth.
            //
            // Pin10 assigns every stored entry into one of two `Dictionary`s
            // (`ViewerDaycycle.cs` 60-61, assigned at 210 and 216), so finding
            // a key's place is O(1) and a repeated key keeps the place its
            // first assignment gave it. Indexing the frames by key keeps that
            // shape. Rescanning the vector per entry instead made the parse
            // quadratic in the frame count. `region.environment-frames` is
            // counted later, in `store_on_region`, at a far lower 2,048, and
            // the row beside it in `docs/LIMITS.md` records why the parse does
            // not refuse at that number. The two indices start empty because
            // the only caller replaces the cycle with a fresh one first
            // (`ViewerEnvironment::apply_osd`).
            let mut water_at: HashMap<&str, usize> = HashMap::new();
            let mut sky_at: HashMap<&str, usize> = HashMap::new();
            for (key, value) in frames {
                // A frames entry that is not a map is the C# `NullReference
                // Exception` on `v.TryGetValue`.
                let Osd::Map(frame) = value else {
                    return Err(Failed);
                };
                let Some(kind) = field(frame, "type") else {
                    continue;
                };
                let kind = as_string(kind);
                if kind == "water" {
                    // A repeated key keeps its place and adds no entry, so it
                    // cannot grow the dictionary past the bound; only a key
                    // the dictionary does not hold yet is counted.
                    if !water_at.contains_key(key.as_str())
                        && !admit_entries(
                            self.water_frames.len() + 1,
                            REGION_ENVIRONMENT_FRAME_ENTRIES,
                        )
                    {
                        return Err(Failed);
                    }
                    let mut water = crate::water::WaterData::default();
                    water
                        .from_osd(key, &osd_to_llsd(value))
                        .map_err(|_| Failed)?;
                    set_entry(&mut self.water_frames, &mut water_at, key, water);
                } else if kind == "sky" {
                    if !sky_at.contains_key(key.as_str())
                        && !admit_entries(
                            self.sky_frames.len() + 1,
                            REGION_ENVIRONMENT_FRAME_ENTRIES,
                        )
                    {
                        return Err(Failed);
                    }
                    let mut sky = crate::sky::SkyData::default();
                    sky.from_osd(key, &osd_to_llsd(value)).map_err(|_| Failed)?;
                    set_entry(&mut self.sky_frames, &mut sky_at, key, sky);
                }
            }
        }
        self.name = match field(map, "name") {
            Some(value) => Some(as_string(value)),
            None => Some("DayCycle".to_owned()),
        };
        if let Some(Osd::Array(tracks)) = field(map, "tracks") {
            // The pin stores an element only when it carries both keys
            // (`ViewerDaycycle.cs` 239, 241), so the bound counts what the
            // cell stores and checks before each push: a document dense in
            // elements the pin skips — `{}` is 2 bytes, 3 with the array's
            // separator — parses here and stores nothing exactly as the pin
            // does, and no list grows past the bound.
            if let Some(Osd::Array(first)) = tracks.first()
                && !first.is_empty()
            {
                for element in first {
                    let Osd::Map(element) = element else {
                        return Err(Failed);
                    };
                    if let Some(entry) = track_entry(element)? {
                        if !admit_entries(
                            self.water_track.len() + 1,
                            REGION_ENVIRONMENT_TRACK_ENTRIES,
                        ) {
                            return Err(Failed);
                        }
                        self.water_track.push(entry);
                    }
                }
                sort_tracks(&mut self.water_track);
            }
            if let Some(Osd::Array(second)) = tracks.get(1)
                && !second.is_empty()
            {
                for element in second {
                    let Osd::Map(element) = element else {
                        return Err(Failed);
                    };
                    if let Some(entry) = track_entry(element)? {
                        if !admit_entries(
                            self.sky_track0.len() + 1,
                            REGION_ENVIRONMENT_TRACK_ENTRIES,
                        ) {
                            return Err(Failed);
                        }
                        self.sky_track0.push(entry);
                    }
                }
                sort_tracks(&mut self.sky_track0);
            }
            for (index, slot) in self.sky_tracks.iter_mut().enumerate() {
                let Some(Osd::Array(track)) = tracks.get(2 + index) else {
                    continue;
                };
                if track.is_empty() {
                    continue;
                }
                // `Vec::new()`, not `with_capacity(track.len())`: the
                // document's count is not the stored count, and a list dense
                // in elements the pin skips would allocate the whole document
                // count for nothing. The list grows one stored entry at a
                // time and the check before each push bounds what it holds.
                let mut entries = Vec::new();
                for element in track {
                    let Osd::Map(element) = element else {
                        return Err(Failed);
                    };
                    if let Some(entry) = track_entry(element)? {
                        if !admit_entries(entries.len() + 1, REGION_ENVIRONMENT_TRACK_ENTRIES) {
                            return Err(Failed);
                        }
                        entries.push(entry);
                    }
                }
                sort_tracks(&mut entries);
                *slot = Some(entries);
            }
        }
        Ok(())
    }

    fn to_osd(&self) -> Llsd {
        let mut frames = Map::new();
        for (key, water) in &self.water_frames {
            frames.insert(key.clone(), water.to_osd());
        }
        for (key, sky) in &self.sky_frames {
            frames.insert(key.clone(), sky.to_osd());
        }
        let mut cycle = Map::new();
        cycle.insert("frames".to_owned(), Llsd::Map(frames));
        // The C# `Name` is a plain field: its null — like an empty string —
        // records as the empty string, which the Pin10 fixture shows for the
        // default cycle.
        cycle.insert(
            "name".to_owned(),
            Llsd::String(self.name.clone().unwrap_or_default()),
        );
        let mut tracks = Vec::with_capacity(5);
        tracks.push(track_array(&self.water_track));
        tracks.push(track_array(&self.sky_track0));
        for slot in &self.sky_tracks {
            tracks.push(match slot {
                Some(entries) => track_array(entries),
                None => Llsd::Array(Vec::new()),
            });
        }
        cycle.insert("tracks".to_owned(), Llsd::Array(tracks));
        cycle.insert("type".to_owned(), Llsd::String("daycycle".to_owned()));
        Llsd::Map(cycle)
    }

    /// `DayCycle.FromWLOSD`, 65-115: a legacy WindLight array.
    ///
    /// The three slots are read by index and each is optional. Slot 1 is the
    /// sky track (71-85), slot 2 the sky frames (88-98) and slot 3 the water
    /// (102-105); a slot that is absent or of another shape is left alone,
    /// which is what the pin's `as` casts answer (measured: a map, a string and
    /// an integer all cast to null). An entry of slot 1 that is not an array is
    /// skipped at 77-78, and one that is an array but holds fewer than two
    /// elements is [`FrameError::ShortTrackEntry`], because 80 indexes `[0]`
    /// and `[1]` with no count check and the pin throws there.
    ///
    /// The frames go to [`crate::sky::SkyData::from_wlosd`] and
    /// [`crate::water::WaterData::from_wlosd`], whose refusal is the same
    /// throw. A frame that will not parse answers `Err` with whatever the
    /// cycle already held: the pin's exception leaves `skyTrack0` holding the
    /// entries read before it and `Name`, `waterframes` and `waterTrack`
    /// untouched, and this stops at the same point.
    ///
    /// The water is the exception to "left alone". A default `WaterData` is
    /// stored under `"WLWater"` at 107 and a `-1f` keyframe added at 108-109
    /// whatever slot 3 held, and `Name` becomes `"WLDaycycle"` unconditionally
    /// at 111.
    ///
    /// 113-114's `IsStaticDayCycle` is not modelled; the module docs say why.
    ///
    /// The name follows this file's [`Self::apply_osd`], the pin's `FromOSD` on
    /// a day cycle: a pin `From*` that mutates the receiver is an `apply_*`
    /// here, and the pin's own name survives on [`ViewerEnvironment::from_wlosd`],
    /// which is the crate's public entry.
    fn apply_wlosd(&mut self, array: &[Osd]) -> Result<(), FrameError> {
        if let Some(Osd::Array(sky_tracks)) = array.get(1) {
            // The pin skips an entry that is not an array (77-78's cast
            // answers null for it) and stores every entry that is one, so the
            // bound counts the pushes and checks before each: a slot dense in
            // non-array entries parses here and stores nothing exactly as the
            // pin does, and an entry that is an array but holds fewer than two
            // elements throws at 80 before the bound of a later entry matters.
            for setting in sky_tracks {
                let Osd::Array(inner) = setting else {
                    continue;
                };
                let (Some(time), Some(name)) = (inner.first(), inner.get(1)) else {
                    return Err(FrameError::ShortTrackEntry);
                };
                if !admit_entries(self.sky_track0.len() + 1, REGION_ENVIRONMENT_TRACK_ENTRIES) {
                    return Err(FrameError::TooManyEntries {
                        what: "keyframes in the WindLight sky track",
                        maximum: MAX_CELL_ENTRIES as u64,
                        observed: (self.sky_track0.len() + 1) as u64,
                    });
                }
                self.sky_track0.push(TrackEntry {
                    time: as_real(time) as f32,
                    frame_name: as_string(name),
                });
            }
            // 79: `skyTrack0.Sort(cte)` with `CompareTrackEntries`, which
            // compares `time` alone.
            sort_tracks(&mut self.sky_track0);
        }
        let mut sky_at: HashMap<&str, usize> = HashMap::new();
        if let Some(Osd::Map(frames)) = array.get(2) {
            for (key, value) in frames {
                // The pin stores every entry of slot 2 (90-98), so each entry
                // is counted before its frame is built; a repeated key keeps
                // its place and adds no entry, so only a key the dictionary
                // does not hold yet is counted.
                if !sky_at.contains_key(key.as_str())
                    && !admit_entries(self.sky_frames.len() + 1, REGION_ENVIRONMENT_FRAME_ENTRIES)
                {
                    return Err(FrameError::TooManyEntries {
                        what: "entries in the WindLight sky frames",
                        maximum: MAX_CELL_ENTRIES as u64,
                        observed: (self.sky_frames.len() + 1) as u64,
                    });
                }
                let mut sky = crate::sky::SkyData::default();
                sky.from_wlosd(key, &osd_to_llsd(value))?;
                set_entry(&mut self.sky_frames, &mut sky_at, key, sky);
            }
        }
        let mut water = crate::water::WaterData::default();
        if let Some(slot) = array.get(3)
            && matches!(slot, Osd::Map(_))
        {
            water.from_wlosd("WLWater", &osd_to_llsd(slot))?;
        }
        let mut water_at: HashMap<&str, usize> = HashMap::new();
        set_entry(&mut self.water_frames, &mut water_at, "WLWater", water);
        self.water_track.push(TrackEntry {
            time: -1.0,
            frame_name: "WLWater".to_owned(),
        });
        self.name = Some("WLDaycycle".to_owned());
        Ok(())
    }

    /// `DayCycle.ToWLOSD`, 117-137, writing slots 1 to 3 of the array its
    /// caller built. Slot 0 is the caller's message-and-region map, and a slot
    /// the pin leaves alone stays whatever the caller put there.
    ///
    /// The one case where the pin leaves a slot null is 129-136: a non-empty
    /// `waterTrack` whose first entry names a frame the dictionary does not hold
    /// falls out of the `if` at 132-133 without an `else`, so slot 3 keeps the
    /// null `ViewerEnvironment.cs` 125 initialized it to. This refuses with
    /// [`FrameError::MissingWaterFrame`] rather than model that null as a value,
    /// because every serializer the pin has throws on such an array. The
    /// `orphan-water` case of `fixtures/regionstore/environment-cell.json`
    /// records the measurement: the array's four slots with slot 3 `null`, and
    /// each of the six serializers' `NullReferenceException`. The variant's own
    /// doc carries the figures and the `ToCapWLBytes` path the throw reaches.
    fn write_wlosd(&self, array: &mut [Llsd; 4]) -> Result<(), FrameError> {
        let mut track = Vec::with_capacity(self.sky_track0.len());
        for entry in &self.sky_track0 {
            track.push(Llsd::Array(vec![
                real(entry.time),
                Llsd::String(entry.frame_name.clone()),
            ]));
        }
        array[1] = Llsd::Array(track);

        let mut frames = Map::new();
        for (key, sky) in &self.sky_frames {
            frames.insert(key.clone(), sky.to_wlosd());
        }
        array[2] = Llsd::Map(frames);

        array[3] = match self.water_track.first().and_then(|entry| {
            self.water_frames
                .iter()
                .find(|(key, _)| *key == entry.frame_name)
                .map(|(_, water)| water.to_wlosd())
        }) {
            Some(water) => water,
            // 136: an empty water track writes an empty map.
            None if self.water_track.is_empty() => Llsd::Map(Map::new()),
            // The third case leaves a C# null in the slot ViewerEnvironment.cs
            // 125 builds, and every serializer the pin has throws on it. The
            // variant's own doc carries the measurement.
            None => return Err(FrameError::MissingWaterFrame),
        };
        Ok(())
    }

    /// `ViewerDaycycle.GatherAssets`, 377-388: every water frame's assets,
    /// then every sky frame's, each dictionary in its own order. The frames
    /// here keep that order — the Vecs are the pin's dictionaries' insertion
    /// order — so the ids reach [`GatheredAssets`] in the order the pin's
    /// dictionary sees them, which is the order an archive's `assets/` members
    /// and a fetch pass follow.
    pub fn gather_assets<S: GatheredAssets + ?Sized>(&self, gathered: &mut S) {
        for (_, water) in &self.water_frames {
            water.gather_assets(gathered);
        }
        for (_, sky) in &self.sky_frames {
            sky.gather_assets(gathered);
        }
    }
}

/// One keyframe entry of a track: both `key_keyframe` and `key_name` must be
/// present or the C# skips the element (`Ok(None)`).
fn track_entry(element: &[(String, Osd)]) -> Modelled<Option<TrackEntry>> {
    let (Some(time), Some(name)) = (field(element, "key_keyframe"), field(element, "key_name"))
    else {
        return Ok(None);
    };
    Ok(Some(TrackEntry {
        time: as_real(time) as f32,
        frame_name: as_string(name),
    }))
}

fn track_array(entries: &[TrackEntry]) -> Llsd {
    Llsd::Array(
        entries
            .iter()
            .map(|entry| {
                let mut item = Map::new();
                item.insert(
                    "key_keyframe".to_owned(),
                    real(if entry.time < 0.0 { 0.0 } else { entry.time }),
                );
                item.insert(
                    "key_name".to_owned(),
                    Llsd::String(entry.frame_name.clone()),
                );
                Llsd::Map(item)
            })
            .collect(),
    )
}

/// `ViewerEnvironment`: the day cycle, the day scalars and the altitude
/// track an OAR settings member carries, in the shape `ToOSD` stores.
#[derive(Clone, Debug, PartialEq)]
pub struct ViewerEnvironment {
    /// `Cycle`.
    pub cycle: DayCycle,
    /// `DayLength`.
    pub day_length: i32,
    /// `DayOffset`.
    pub day_offset: i32,
    /// `Flags`.
    pub flags: i32,
    /// `Altitudes`, sorted by `SortAltitudes` when a member supplies them.
    pub altitudes: [f32; 3],
    /// `version`. `StoreOnRegion` overwrites it with the module counter.
    pub version: i32,
}

impl ViewerEnvironment {
    /// A fresh `ViewerEnvironment`: the C# field initializers.
    pub fn new() -> Self {
        Self {
            cycle: DayCycle::new(),
            day_length: 14400,
            day_offset: 57600,
            flags: 0,
            altitudes: [1000.0, 2000.0, 3000.0],
            version: 0,
        }
    }

    /// `ViewerEnvironment.FromOSDString`: the auto-detecting deserialize
    /// plus `FromOSD`, with the C# catch-all — every failure is `None`.
    pub fn from_osd_string(text: &str) -> Option<Self> {
        let body = deserialize_document(text).ok()?;
        let mut environment = Self::new();
        environment.apply_osd(&body).ok()?;
        Some(environment)
    }

    /// `ViewerEnvironment.FromOSD`, 331-368: the cell's document read on a
    /// fresh environment — the pin's two steps at 178 and 187 (`new()` then
    /// `FromOSD`), folded into the constructor the `from_*` convention asks
    /// for. The environment module's stored-row load calls it for the map
    /// branch, after branching on the body's shape (179); `FromOSDString`
    /// above folds the same read into its `None`.
    ///
    /// The `Err` is the pin's throw: `DayCycle.FromOSD` reads every frame and
    /// track entry, and a frame body whose vector or rotation slots refuse
    /// OpenMetaverse's parsers raises there, which the module's `try` catches
    /// (192-197). The marker carries no message because the port's failure
    /// has none to carry; the module's log line records that gap.
    pub(crate) fn from_osd(body: &Osd) -> Result<Self, ()> {
        let mut environment = Self::new();
        environment.apply_osd(body).map_err(|_| ())?;
        Ok(environment)
    }

    /// `ViewerEnvironment.FromWLOSD`, 111-121: a legacy WindLight array.
    ///
    /// 114 tests the **cast result**, not the parameter, which is what ENV-1
    /// (96-109) records: a body that is not an array leaves the cell alone, and
    /// one that is replaces `Cycle` with a fresh day cycle read through
    /// [`DayCycle::apply_wlosd`] at 117. The replacement happens at 116, before
    /// the read, so a body that refuses leaves the fresh cycle in place with
    /// whatever the track loop reached — the same state the pin's throw leaves.
    ///
    /// The argument is folded through [`osd_from_llsd`] first, which is the
    /// same fold `FromOSDString` pays: a date, uri or binary inside a frame
    /// body reads as undefined here exactly as it does when the array arrives
    /// as a serialized document, and a uuid reads as its hyphenated text,
    /// which the frame ports parse back to the same uuid.
    ///
    /// 120's `InvalidateCaches()` is not modelled — the cell carries no cached
    /// bytes yet — and the pin skips it when the read throws, since the
    /// exception leaves the method before 120.
    pub fn from_wlosd(&mut self, osd: &Llsd) -> Result<(), FrameError> {
        let body = osd_from_llsd(osd);
        let Osd::Array(array) = &body else {
            return Ok(());
        };
        self.cycle = DayCycle::new();
        self.cycle.apply_wlosd(array)
    }

    /// `ViewerEnvironment.CycleFromOSD`, 390-405: the default day asset's read.
    ///
    /// The asset's document is a day cycle, not a cell: the method takes the
    /// map's own `type` — `AsString`, so a non-string type reads as text that
    /// is not `daycycle` — replaces `Cycle` with a fresh [`DayCycle`] read
    /// through its `FromOSD`, and answers `false` without touching the cycle
    /// for anything else. `EnvironmentModule.cs` 160-161 ignores the flag:
    /// `m_DefaultEnv` is a fresh environment either way, so a `false` answer
    /// leaves the default at the field initializers and only the `true`
    /// answer's cycle is observable.
    ///
    /// The `Err` is the pin's throw from `Cycle.FromOSD` — a frame body whose
    /// slots refuse the parsers raises, and 163-167 of the module catches it,
    /// nulls the default and logs the decode warning. The marker carries no
    /// message for the reason [`Self::from_osd`] gives.
    ///
    /// 403's `InvalidateCaches()` is not modelled — the environment carries no
    /// cached bytes yet, which is what Q569b records for the same call in
    /// `FromWLOSD` — so it changes no observable answer here.
    pub(crate) fn cycle_from_osd(&mut self, osd: &Osd) -> Result<bool, ()> {
        let Osd::Map(map) = osd else {
            return Ok(false);
        };
        let Some(tmp) = field(map, "type") else {
            return Ok(false);
        };
        if as_string(tmp) != "daycycle" {
            return Ok(false);
        }
        self.cycle = DayCycle::new();
        self.cycle.apply_osd(map).map_err(|_| ())?;
        Ok(true)
    }

    /// `ViewerEnvironment.ToWLOSD`, 123-129: the legacy WindLight array, with
    /// slot 0 the message and region map the caller supplies and slots 1 to 3
    /// the day cycle's.
    ///
    /// `Cycle` is a private field of the C# class with no accessor, so this is
    /// the only way a caller outside the class reads the cycle, and
    /// `EnvironmentModule.cs` 703 is what sends it: `ToCapWLBytes` 494-511
    /// serializes the result and caches it.
    ///
    /// The `Err` is the case where the pin's own array cannot be serialized: a
    /// water track whose first entry names a frame the dictionary does not hold
    /// leaves a C# `null` in slot 3, and every serializer raises
    /// `NullReferenceException` on it. `ToWLOSD` itself does not throw — it
    /// returns the array with the null in it — so the refusal belongs here, at
    /// the point where the pin's caller would have hit the throw.
    pub fn to_wlosd(&self, message: Uuid, region: Uuid) -> Result<Llsd, FrameError> {
        let mut header = Map::new();
        header.insert("messageID".to_owned(), Llsd::Uuid(message));
        header.insert("regionID".to_owned(), Llsd::Uuid(region));
        let mut array = [Llsd::Map(header), Llsd::Undef, Llsd::Undef, Llsd::Undef];
        self.cycle.write_wlosd(&mut array)?;
        Ok(Llsd::Array(array.to_vec()))
    }

    fn apply_osd(&mut self, body: &Osd) -> Modelled {
        let Osd::Map(map) = body else {
            return Ok(());
        };
        if let Some(Osd::Map(cycle)) = field(map, "day_cycle") {
            self.cycle = DayCycle::new();
            self.cycle.apply_osd(cycle)?;
        }
        if let Some(value) = field(map, "day_length") {
            self.day_length = as_integer(value);
        }
        if let Some(value) = field(map, "day_offset") {
            self.day_offset = as_integer(value);
        }
        if let Some(value) = field(map, "flags") {
            self.flags = as_integer(value);
        }
        match field(map, "env_version") {
            Some(value) => self.version = as_integer(value),
            None => self.version += 1,
        }
        if let Some(Osd::Array(items)) = field(map, "track_altitudes") {
            // 360 copies at most three, and this reads at most three with it.
            // Past that the pin truncates silently, so the truncation is the
            // only thing worth reporting and the answer stays the pin's.
            if items.len() > MAX_TRACK_ALTITUDES {
                hit(&Hit {
                    id: REGION_ENVIRONMENT_ALTITUDES,
                    kind: Kind::Hard,
                    configured: MAX_TRACK_ALTITUDES as u64,
                    observed: items.len() as u64,
                    action: Action::Truncate,
                    route: "region",
                    agent_id: None,
                });
            }
            for (index, item) in items.iter().take(MAX_TRACK_ALTITUDES).enumerate() {
                self.altitudes[index] = as_real(item) as f32;
            }
            self.sort_altitudes();
        }
        Ok(())
    }

    /// `ViewerEnvironment.SortAltitudes`, including the swap of the day
    /// cycle's sky-track lists it performs beside each altitude swap.
    fn sort_altitudes(&mut self) {
        for index in 0..2 {
            let mut height = self.altitudes[index];
            for other in (index + 1)..3 {
                if height > self.altitudes[other] {
                    self.altitudes[index] = self.altitudes[other];
                    self.altitudes[other] = height;
                    self.cycle.sky_tracks.swap(index, other);
                    height = self.altitudes[index];
                }
            }
        }
    }

    /// The day-cycle frames this environment carries, water and sky together.
    ///
    /// `environment::MAX_ENVIRONMENT_FRAMES` bounds this before the notation
    /// is built: a frame serializes to its full field map whatever the parsed
    /// entry held, so the count, not the length of the document that produced
    /// it, is what bounds the value this would write.
    pub fn frame_count(&self) -> usize {
        self.cycle.water_frames.len() + self.cycle.sky_frames.len()
    }

    /// `ToOSD` plus `SerializeLLSDNotationFull`. Every value serializes: the
    /// C# day-cycle name is a plain field whose null the writer records as
    /// the empty string (the Pin10 fixture stores `'name':''` for the
    /// default cycle), so nothing on this path fails.
    pub fn to_osd_string(&self) -> String {
        let mut map = Map::new();
        map.insert("day_cycle".to_owned(), self.cycle.to_osd());
        map.insert("day_length".to_owned(), Llsd::Integer(self.day_length));
        map.insert("day_offset".to_owned(), Llsd::Integer(self.day_offset));
        map.insert("flags".to_owned(), Llsd::Integer(self.flags));
        map.insert("env_version".to_owned(), Llsd::Integer(self.version));
        map.insert(
            "track_altitudes".to_owned(),
            Llsd::Array(
                self.altitudes
                    .map(|altitude| Llsd::Real(f64::from(altitude)))
                    .to_vec(),
            ),
        );
        to_notation_full(&Llsd::Map(map))
    }

    /// `ViewerEnvironment.GatherAssets`, 812-815: `Cycle?.GatherAssets(uuids)`.
    /// `Cycle` is a field every constructor and read initializes — `FromOSD`
    /// even answers `Cycle ??= new DayCycle()` when the member carries no
    /// day-cycle — so the C# null-conditional never skips here and the call is
    /// unconditional.
    pub fn gather_assets<S: GatheredAssets + ?Sized>(&self, gathered: &mut S) {
        self.cycle.gather_assets(gathered);
    }
}

impl Default for ViewerEnvironment {
    fn default() -> Self {
        Self::new()
    }
}

/// The four `ViewerEnvironment.cs` statics the row's geometry half reads, and
/// the OpenMetaverse helpers beside them. They are declared by
/// `ViewerEnvironment.cs` 131-210 and live here because that is their class's
/// module; `crate::sky` imports the two its WindLight forms call, as
/// `docs/found/Q569a.md`'s scope-overlap entry asks rather than keeping a copy.
/// `OpenMetaverse.Utils.TWO_PI`, `0x40c90fdb`.
pub(crate) const TWO_PI: f32 = std::f32::consts::TAU;

/// The tolerance `ViewerEnvironment.AzAlToRot` 133 and 139 pass to
/// `Utils.ApproxEqual`.
pub(crate) const ANGLE_TOLERANCE: f32 = 1e-3;

/// The smallest squared length `Vector3.Normalize` and `Quaternion.Normalize`
/// divide by. Measured against the pinned OpenMetaverse: a squared length of
/// `1e-6` exactly is left alone and one float above it is divided, so the test
/// is strict. See [`normalize3`] and [`normalize_quat`].
pub(crate) const NORMALISE_MIN_SQ: f32 = 1e-6;

/// The most keyframes one of the five track lists holds and the most entries
/// one of the two frame dictionaries holds. The count is of what the cell
/// stores, checked before each push or frame build — never of what the document
/// carries — so a document dense in the elements and entries the pin skips
/// (`{}` is 3 bytes with the array's separator, and `ViewerDaycycle.cs`
/// 227-269 and 203-219 store nothing for it) parses here and stores nothing
/// exactly as the pin does.
///
/// The bound is above every byte-capped input's stored count. The cheapest
/// form the cell stores is not a `FromOSD` form at all but a WindLight slot-1
/// element: a two-element array of bare booleans, `[0,0]` at 5 bytes, 6 with
/// the array's separator — the notation reads a bare `0` or `1` as a boolean,
/// and `AsReal` and `AsString` convert one (`AsReal(false)` is `0`,
/// `AsString(false)` is `"0"`; measured against OpenMetaverse 1.2.9 and the
/// pin's framework at Pin10, and `docs/found/Q569b.md` records the rows).
/// `ViewerDaycycle.cs` 75-83 stores every such element with no counter and no
/// cap, so a 16,777,215-byte body dense in that form holds at most
/// `floor(16,777,215 / 6)` = 2,796,202 of them, an 8 MiB cap body 1,398,101
/// and a 4 MiB OAR member 699,050. Every other stored form costs more per
/// entry: a slot-2 map entry, `'x':{}` at 7 with the map's separator, gives
/// 2,396,745 and the distinctness its keys require keeps the true count lower
/// still; a `FromOSD` keyframe, `{'key_keyframe':r0,'key_name':''}` at 34
/// with the separator, gives 493,447; a frames entry, `'a':{'type':'sky'}` at
/// 19, gives 883,011 — all below 2,796,202. What the bound reaches is a
/// document with no byte count at all, which is the case a count bound exists
/// for: it refuses only a document that would store past the bound, where the
/// pin — having no cap — would store it. `region.environment-frames` (2,048) is
/// counted later, in `store_on_region`, on the finished cell, and the row
/// beside it at `docs/LIMITS.md` records why the parse does not refuse at
/// *that* number.
///
/// The first drafts of this comment and of both `docs/LIMITS.md` rows counted
/// the document's entries before any element was examined, and the bound then
/// sat below five of the six worst-case counts the byte caps reach: a document
/// dense in empty elements was refused here where the pin accepts it. The
/// first-pass review of 11 December 2026 named that divergence, and the count
/// moved to the stored entries. A self-review pass the same day named the
/// second divergence the stored count still carried: the derivation took the
/// smallest form from the `FromOSD` paths only, and a WindLight slot-1 body
/// dense in `[0,0]` entries was refused at its 1,048,577th, which the pin was
/// measured storing — the count bound now covers the cheapest form any stored
/// path carries. The check sits before each push, and the three altitude slots
/// grow from `Vec::new()` rather than a reserve at the document's count, so no
/// allocation grows past the bound and a refused document has built at most
/// the bound's worth.
pub(crate) const MAX_CELL_ENTRIES: usize = 2_796_202;

/// The most `track_altitudes` entries the cell reads. `ViewerEnvironment.cs`
/// 356-364 copies at most three (`for(int i = 0; i < alt.Count && i < 3; ++i)`)
/// and `SortAltitudes` 370-388 sorts those three, so the count the cell
/// allocates is fixed and no refusal is added for it: a document carrying more
/// is read exactly as the pin reads it, and the truncation is reported.
pub(crate) const MAX_TRACK_ALTITUDES: usize = 3;

/// Admit one more keyframe into a track list or one more entry into a frame
/// dictionary, before the push or the frame build that would store it.
/// `false` is the refusal, reported.
///
/// The bound is admitted, not refused: a list of exactly [`MAX_CELL_ENTRIES`]
/// is let through and the one above it is not, which is the convention
/// `environment.rs` uses for `MAX_ENVIRONMENT_FRAMES` and the reading both
/// `docs/LIMITS.md` rows and the `maximum` this reports take. Refusing the
/// bound itself would leave a list one entry shorter than every document and
/// readout calls the limit. The `held` a caller passes is the count the list
/// would reach with the new entry — its `len() + 1` — because the count is of
/// what the cell stores, and the refusal's `observed` is that same number.
fn admit_entries(held: usize, id: &'static str) -> bool {
    if held <= MAX_CELL_ENTRIES {
        return true;
    }
    refuse(
        id,
        Kind::Hard,
        MAX_CELL_ENTRIES as u64,
        held as u64,
        "region",
    );
    false
}

/// The `NaN` bits `MathF.Asin` answers outside its domain.
pub(crate) const NET_ASIN_NAN: f32 = f32::from_bits(0x7fc0_0000);
/// `ViewerEnvironment.AzAlToRot`, 131-155.
pub(crate) fn az_al_to_rot(az: f32, al: f32) -> [f32; 4] {
    if approx_equal(al, 0.0, ANGLE_TOLERANCE) || approx_equal(al.abs(), TWO_PI, ANGLE_TOLERANCE) {
        let half = az * 0.5;
        return [0.0, 0.0, half.sin(), half.cos()];
    }
    if approx_equal(az, 0.0, ANGLE_TOLERANCE) || approx_equal(az.abs(), TWO_PI, ANGLE_TOLERANCE) {
        let half = al * 0.5;
        return [0.0, -half.sin(), 0.0, half.cos()];
    }
    let az_half = az * 0.5;
    let sin_az = az_half.sin();
    let cos_az = az_half.cos();
    let al_half = al * 0.5;
    let sin_al = al_half.sin();
    let cos_al = al_half.cos();
    let mut rot = [
        sin_al * sin_az,
        -(sin_al * cos_az),
        cos_al * sin_az,
        cos_al * cos_az,
    ];
    normalize_quat(&mut rot);
    rot
}

/// `ViewerEnvironment.convertFromAngles`, 157-164.
pub(crate) fn convert_from_angles(sky: &mut crate::sky::SkyData, sun_angle: f32, east_angle: f32) {
    let az = -east_angle;
    let al = sun_angle;
    sky.sun_rotation = az_al_to_rot(az, al);
    sky.moon_rotation = az_al_to_rot(az, al + std::f32::consts::PI);
}

/// `ViewerEnvironment.Xrot`, 166-172.
pub(crate) fn x_rot(rot: &[f32; 4]) -> [f32; 3] {
    let mut rot = *rot;
    normalize_quat(&mut rot);
    let (x, y, z, w) = (rot[0], rot[1], rot[2], rot[3]);
    [
        2.0 * (x * x + w * w) - 1.0,
        2.0 * (x * y + z * w),
        2.0 * (x * z - y * w),
    ]
}

/// `ViewerEnvironment.convertToAngles`, 174-210, returning `sun_angle`,
/// `east_angle` and `lightnorm`. The commented block at 197-204 is not code.
///
/// `lightnorm` has three arms on the normalised `Xrot` direction's Z, and the
/// recording reaches each: `v[2] >= 0` answers `(v[1], v[2], v[0], 1)` at
/// 178-179, `-0.12 < v[2] < 0` answers the rescaled pair with a zero second at
/// 180-184, and `v[2] <= -0.12` negates all three at 186-187. The third is the
/// one no frame or recorded body reached until `sky_below_horizon`, whose
/// `sun_rotation` is `(1, 2, 3, 4)`: `Xrot` normalises it first, so the
/// direction is exactly `(2/15, 14/15, -1/3)` and `v[2]` is a third below the
/// horizon.
///
/// The middle arm's threshold is compared in `f64`, not `f32`. `ViewerEnvironment.cs`
/// 180 is `else if (v.Z > -0.12)` where `v.Z` is a `float` and `-0.12` is a C#
/// `double` literal, so the pin widens the float before comparing. At
/// `v[2] == -0.12f32` the widened value is `-0.119999997317790985107421875`,
/// which is above the `double` `-0.12`, so the pin takes the middle arm; an
/// `f32` comparison takes the third and negates all three components. Measured
/// against the assembly: `float z = -0.12f; z > -0.12` is `true` and
/// `z > (float)(-0.12)` is `false`. The first arm's `0` is an `int` literal,
/// which C# promotes to `float` beside a `float`, so that test stays in `f32`.
pub(crate) fn convert_to_angles(sky: &crate::sky::SkyData) -> (f32, f32, [f32; 4]) {
    let v = normalize3(x_rot(&sky.sun_rotation));
    let lightnorm = if v[2] >= 0.0 {
        [v[1], v[2], v[0], 1.0]
    } else if f64::from(v[2]) > -0.12 {
        let m = v[1] * v[1] + v[2] * v[2];
        let m = 1.0 / m.sqrt();
        [v[1] * m, 0.0, v[0] * m, 1.0]
    } else {
        [-v[1], -v[2], -v[0], 1.0]
    };
    let mut sun_angle = dotnet_asin(v[2]);
    let mut east_angle = -(v[1].atan2(v[0]));
    if east_angle.abs() < 1e-6 {
        east_angle = 0.0;
    } else if east_angle < 0.0 {
        east_angle += TWO_PI;
    }
    if sun_angle.abs() < 1e-6 {
        sun_angle = 0.0;
    } else if sun_angle < 0.0 {
        sun_angle += TWO_PI;
    }
    (sun_angle, east_angle, lightnorm)
}

/// `Utils.ApproxEqual(a, b, tolerance)`, the three-argument form
/// `AzAlToRot` 133 and 139 call. The pin's overload takes a fourth
/// `reltolerance` argument defaulting to `1E-45`, and measured against
/// `OpenMetaverse.Types` 1.2.9 the three-argument call is **two clauses**:
/// `|a - b| <= tolerance || |a - b| <= max(|a|, |b|) * reltolerance`. Its
/// 48-byte body calls `MathF.Abs` three times, and over the fourteen pairs
/// recorded in `docs/found/Q569b.md` that expression is the pin on every one
/// where the absolute clause alone is not.
///
/// The two clauses part company at an infinite operand and this port answers
/// only the first. `|a - b|` is infinite for `(+inf, 0.0)` and for
/// `(+inf, -inf)`, and so is `max(|a|, |b|) * 1E-45`, so `inf <= inf` answers
/// **true** there and the pin takes `AzAlToRot`'s first arm; the absolute
/// clause answers `inf <= 1e-3`, false, and this port falls to the generic arm
/// and answers NaN components. A `NaN` difference answers false on both, and so
/// does `(+inf, +inf)`, whose difference is `NaN` — the row
/// `approx_equal_is_the_absolute_form` asserts, and one of the fourteen where
/// the two clauses agree. The divergence is the one `docs/found/Q569b.md`
/// records under the review's first DISCUSS: closing it moves `AzAlToRot`,
/// `convertFromAngles` and every WindLight frame's rotation at once and needs a
/// row of its own with its own recording, so the port keeps the absolute clause
/// and this comment now says which clause it keeps and which one the pin answers.
pub(crate) fn approx_equal(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

/// `MathF.Asin`. Measured against `OpenMetaverse.Types` 1.2.9 over 4139
/// inputs: inside `[-1, 1]` Rust's and .NET's agree on every one, and outside
/// it .NET answers a positive `NaN` for a finite argument and for either
/// infinity while libm answers a negative one. A `NaN` argument comes back
/// unchanged on both.
pub(crate) fn dotnet_asin(value: f32) -> f32 {
    let result = value.asin();
    if result.is_nan() && !value.is_nan() {
        return NET_ASIN_NAN;
    }
    result
}

/// OpenMetaverse `Vector3.Normalize`, as `Xrot` 168 and `convertToAngles` 177
/// call it: divide each component by the length when the squared length is
/// above `1e-6`, and zero the vector when it is not. Measured against
/// `OpenMetaverse.Types` 1.2.9: a squared length of `1e-6` exactly is left
/// alone, one float above it is divided, `NaN` is zeroed, and an infinity
/// divides into `NaN` and zeros.
pub(crate) fn normalize3(value: [f32; 3]) -> [f32; 3] {
    let squared = value[0] * value[0] + value[1] * value[1] + value[2] * value[2];
    if squared > NORMALISE_MIN_SQ {
        let length = squared.sqrt();
        [value[0] / length, value[1] / length, value[2] / length]
    } else {
        [0.0, 0.0, 0.0]
    }
}

/// OpenMetaverse `Quaternion.Normalize`, as `AzAlToRot` 153 and `Xrot` 168
/// call it: the same squared-length test, dividing into `X, Y, Z, W`, and the
/// identity `(0, 0, 0, 1)` when the length is not above it.
///
/// The squared length is summed **pairwise**, `(x²+y²)+(z²+w²)`. The 1.2.9
/// assembly the pin loads takes its `Sse41.IsSupported` path on any x86-64
/// host, where `Sse41.DotProduct(v, v, 0xFF)` is a DPPS over all four lanes and
/// sums them `(x²+y²)+(z²+w²)`; a left-to-right sum is a different function on
/// inputs whose four squares do not associate. Measured against
/// `OpenMetaverse.Types` 1.2.9 (`.NET` 10.0.15, `Sse41.IsSupported` true) over
/// 20,000 generic quaternions with all four components non-zero and a squared
/// length above [`NORMALISE_MIN_SQ`]: the pin answered the pairwise sum on
/// 20,000 and the left-to-right sum on 17,619, so the two orders answer
/// differently on 2,381 — and [`x_rot`] answers differently on 2,262 of them.
/// On the review's worked example, bits
/// `(3f2bc682, 3ef1a21e, 3eadcdce, bec477e0)`, the pin's `Xrot` answers
/// `(3e8e0bb8, 3ecc0e9b, 3f5fca3a)` and the left-to-right sum answers
/// `(3e8e0bb0, 3ecc0e98, 3f5fca38)`.
///
/// [`normalize3`] is unaffected and stays left to right: a three-component
/// vector has no fourth square to associate, and measured over 20,000 generic
/// vectors the pin answered plain left-to-right on every one.
pub(crate) fn normalize_quat(value: &mut [f32; 4]) {
    let squared =
        (value[0] * value[0] + value[1] * value[1]) + (value[2] * value[2] + value[3] * value[3]);
    if squared > NORMALISE_MIN_SQ {
        let length = squared.sqrt();
        value[0] /= length;
        value[1] /= length;
        value[2] /= length;
        value[3] /= length;
    } else {
        *value = [0.0, 0.0, 0.0, 1.0];
    }
}

/// The dot product `Quaternion.Slerp` lerps above. Measured against
/// `OpenMetaverse.Types` 1.2.9 by bisecting the angle between two unit
/// quaternions at a fixed `t`: a dot of `0.95f` exactly still blends
/// spherical, and the next float above it answers `1 - t` and `t` exactly, so
/// the test is strict and the constant is `0.95` — not the `1 - 1e-6` a
/// slerp usually carries. Every one of the 24 lerp-arm rows the exact-weight
/// harness measured reproduced `1 - t` and `t` bit for bit.
pub(crate) const LERP_DOT_MIN: f32 = 0.95;

/// `Utils.Clamp(value, min, max)`.
///
/// Measured against `OpenMetaverse.Types` 1.2.9. `FindSkies` 664 calls it as
/// `Clamp(dayfrac, 0, 1f)`, where the `0` is an `int` literal the pin promotes
/// to a `+0.0`, and the row's closing clause names the sign of a zero, so the
/// two cases that decide it are measured rather than derived:
///
/// * a `NaN` comes back as the **maximum** — `Clamp(NaN, 0, 1)` is `1f`, which
///   is `Math.Max(Math.Min(NaN, max), min)` with `Min` answering its second
///   operand when the first is `NaN`;
/// * a negative zero comes back as the **minimum** — `Clamp(-0.0, 0, 1)` is
///   `+0.0`, because `Math.Max` answers its second operand when the two compare
///   equal and the pin's minimum is a `+0.0`, while `Math.Max(-0.0, -0.0)`
///   stays `-0.0`.
///
/// Both halves agree with the pin on all twelve values that reach it and on
/// 200,000 random ones in `[-2, 2]`; the two half-orders `Max(Min(v, max), min)`
/// and `Min(Max(v, min), max)` differ from it on `NaN`, so neither is the whole
/// story and the `NaN` arm is written out.
pub(crate) fn clamp(value: f32, min: f32, max: f32) -> f32 {
    if value.is_nan() {
        return max;
    }
    let lowered = if value > max { max } else { value };
    if lowered < min {
        return min;
    }
    // Equal operands: the pin's `Max` answers `min`, whose zero keeps its sign.
    if lowered == min {
        return min;
    }
    lowered
}

/// OpenMetaverse `Quaternion.Slerp(from, to, t)`, as `ViewerEnvironment` 692,
/// 695, 717, 739, 760, 782 and 806 call it.
///
/// Measured against `OpenMetaverse.Types` 1.2.9 (`.NET` 10.0.15) in three
/// rounds. The structure round used the exact-weight harness, which builds
/// `a = (1, 0, 2^20, 0)` and `b = (D, 2^20, 0, 0)`, whose dot is exactly `D`
/// and whose two big components never meet, so `output.Y` and `output.Z` are
/// each one exact product by a power of two and the pin's own weights come out
/// bit for bit.
///
/// The route round superseded the residual the first two rounds recorded. It
/// swept 30,000 random unit-quaternion pairs, at a `t` in `[0, 1]` — the range
/// [`ViewerEnvironment::find_skies`] clamps `dayfrac` into — and at a `t` in
/// `[-1, 2]`, and compared both candidate `sin` routes against the pin's own
/// answer: the f32 route reproduced **30,000 of 30,000** vectors and every
/// component of each in both ranges, while the f64 route reproduced 28,915 and
/// 29,138. A 160,015-argument sweep says why. `MathF.Sin` equals Rust's
/// `f32::sin` on every one and differs from `(float)Math.Sin((double)x)` on
/// 1,883, 531 of those inside `|x| <= pi/2`, the range `theta` and the two
/// weight arguments reach; the smallest disagreeing argument was `0.0388`.
/// `MathF.Acos` equals `(float)Math.Acos` on 200,000 inputs and both Rust
/// routes equal it on all 200,000, so `acos` stays where it was and only `sin`
/// moves. With the f32 route all nine vectors the fixture records come out bit
/// for bit, including the one the f64 route left 512 ulps off in `Z`.
///
/// What the harness settled, and what a reading of the source does not:
///
/// * the dot is associated **pairwise**, `(a.X*b.X + a.Y*b.Y) + (a.Z*b.Z +
///   a.W*b.W)`. Left to right it answers 6155 of 9000 pairs against 8813.
/// * a negative dot negates the **first** operand and then re-signs the dot.
///   Negating the answer instead is a different function and matches nothing.
/// * the lerp arm is `dot > 0.95` ([`LERP_DOT_MIN`]), not `1 - 1e-6`.
/// * the weights are a **float** `acos`, a **float** `sin`, and a multiply by
///   the float reciprocal `1 / sin(theta)`. Dividing by `sin(theta)` instead
///   matches 73 of 153; a double `acos` 48; the numerator `theta - t * theta`
///   99; a double `(1 - t)` 147. The reciprocal is what wins, and by a wide
///   margin, which is why it is written as a multiply here.
/// * the inputs are **not** normalised: the same dot at three scales answers
///   the same weights, and the answer scales with the operands.
/// * there is a **third arm**, and only a NaN dot reaches it.
///
/// The outermost test is the pin's `num + 1f > 0.05f`, written below as the
/// positive test with the two arms the other way round, so a NaN dot falls to
/// the arm rather than the blend. After the sign flip the dot is never below
/// zero, so every finite dot satisfies it and the arm is reachable only from a
/// component in either frame, which LLSD binary or XML carries and
/// `SkyData.FromOSD` stores. That arm never reads `to`: it answers `first`
/// scaled by `sin(pi * (0.5 - t))` and `sin(pi * t)` about Z and W, all in
/// float arithmetic, `MathF.PI` being `0x40490fdb` — the bits
/// `std::f32::consts::PI` carries. Measured over 4,210 values of `t` against
/// the pin, that expression reproduces every answer bit for bit; a double
/// `Math.PI` product rounded once answers 2,164 of them and
/// `MathF.PI * 0.5f - MathF.PI * t` 2,815. `first` is the sign-flipped operand,
/// which is `from` itself whenever the arm is reachable, because a NaN dot
/// fails the `dot < 0.0` test above.
///
/// There is no early out. `t = 0` answers `from` and `t = 1` answers `to`
/// exactly, but as a consequence of the formula and not a branch: `t = -1` and
/// `t = 2` are computed too, and a zero component comes out `-0.0` when the
/// weight multiplying it is negative.
pub(crate) fn slerp(from: [f32; 4], to: [f32; 4], t: f32) -> [f32; 4] {
    let mut dot = (from[0] * to[0] + from[1] * to[1]) + (from[2] * to[2] + from[3] * to[3]);
    let mut first = from;
    if dot < 0.0 {
        first = [-first[0], -first[1], -first[2], -first[3]];
        dot = -dot;
    }
    // The pin's test is `!(num + 1f > 0.05f)`. Written as the positive test with
    // the two arms the other way round, which is the same function and not the
    // same expression: a NaN dot fails `>` and falls to the arm exactly as the
    // pin's negation sends it there, while `dot + 1.0 <= 0.05` would send it to
    // the blend, because every comparison with a NaN is false.
    if dot + 1.0 > 0.05 {
        let (w1, w2);
        if dot > LERP_DOT_MIN {
            w1 = 1.0 - t;
            w2 = t;
        } else {
            // `sin` is f32 because `MathF.Sin` is: measured equal to Rust's
            // `f32::sin` on 160,015 arguments and unequal to the f64 route's on
            // 1,883. `acos` stays in f64, where both routes measured equal to
            // `MathF.Acos` on 200,000 inputs.
            let theta = (f64::from(dot)).acos() as f32;
            let sine = theta.sin();
            let reciprocal = 1.0 / sine;
            w1 = ((1.0 - t) * theta).sin() * reciprocal;
            w2 = (t * theta).sin() * reciprocal;
        }
        [
            w1 * first[0] + w2 * to[0],
            w1 * first[1] + w2 * to[1],
            w1 * first[2] + w2 * to[2],
            w1 * first[3] + w2 * to[3],
        ]
    } else {
        // The pin's third arm, and it never reads `to`.
        let pi = std::f32::consts::PI;
        let scale = (pi * (0.5 - t)).sin();
        let inverse_scale = (pi * t).sin();
        [
            first[0] * scale - first[1] * inverse_scale,
            first[1] * scale + first[0] * inverse_scale,
            first[2] * scale - first[3] * inverse_scale,
            first[3] * scale + first[2] * inverse_scale,
        ]
    }
}

/// What [`ViewerEnvironment::find_skies`] answers: the day fraction the pin's
/// `out skyfrac` carries, and the one or two sky frames the track names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skies<'a> {
    /// `skyfrac`, which is the caller's `dayfrac` itself on the single-frame
    /// arms and the clamped blend on the last.
    pub skyfrac: f32,
    /// `sky1`. On the arm at 650-652 the pin assigns `sky2` to it and nulls
    /// `sky2`, so the two are the same frame.
    pub sky1: &'a crate::sky::SkyData,
    /// `sky2`, null whenever the track names one frame or both times are equal.
    pub sky2: Option<&'a crate::sky::SkyData>,
}

/// The four outputs `getPositions` answers together, 668-698.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Positions {
    /// `sundir`, `Vector3.Zero` until a track answers.
    pub sun_dir: [f32; 3],
    /// `moondir`.
    pub moon_dir: [f32; 3],
    /// `sunrot`, `Quaternion.Identity` until a track answers.
    pub sun_rot: [f32; 4],
    /// `moonrot`.
    pub moon_rot: [f32; 4],
}

impl ViewerEnvironment {
    /// `ViewerEnvironment.FindTrack`, 573-593: the sky-track list for an
    /// altitude.
    ///
    /// The pin's two loops are reproduced step for step, including the shape
    /// that matters: the `for` leaves `altindx` at the first index whose
    /// altitude is above the query, or at 3 when none is, and the `while` then
    /// walks **down** from `altindx - 1` to 0 and answers the first non-empty
    /// list it finds — or `skyTracks[0]` when every slot on the way down is
    /// empty or absent, because the last assignment stands. An altitude below
    /// `Altitudes[0]` answers `skyTrack0` before either loop.
    pub fn find_track(&self, altitude: f32) -> Option<&[TrackEntry]> {
        if altitude < self.altitudes[0] {
            return Some(&self.cycle.sky_track0);
        }
        let mut index = 1;
        while index < self.altitudes.len() {
            if self.altitudes[index] > altitude {
                break;
            }
            index += 1;
        }
        let mut track: Option<&[TrackEntry]> = None;
        let mut slot = index;
        while slot > 0 {
            slot -= 1;
            track = self.cycle.sky_tracks[slot].as_deref();
            match track {
                Some(entries) if !entries.is_empty() => break,
                _ => {}
            }
        }
        track
    }

    /// `ViewerEnvironment.FindSkies`, 596-666: the sky frames a track names at
    /// a day fraction, and the fraction between them.
    ///
    /// Two arms answer a single frame and leave `skyfrac` at the caller's own
    /// `dayfrac`: a track of one entry or one whose first time is negative (602,
    /// the static-day-cycle shape), and the arm at 645-653 where only the second
    /// frame is in the dictionary, which assigns `sky2` to `sky1` and nulls
    /// `sky2`. The last arm blends: it drops the first time from both, divides
    /// by the difference and clamps through [`clamp`], which is where a negative
    /// day fraction becomes a `+0.0`.
    ///
    /// An empty track answers `None`. The pin reads `track.Count` at 602 and
    /// then `track[0]` on the same line with no guard, so an empty track throws
    /// `ArgumentOutOfRangeException` there and a null one throws
    /// `NullReferenceException` on the property read. Every caller it has
    /// refuses both first — 677, 705, 727, 748 and 770 each test
    /// `track is null || track.Count == 0` — so neither throw is reachable from
    /// them, and the recording's throws are all the null case.
    pub fn find_skies(&self, track: &[TrackEntry], dayfrac: f32) -> Option<Skies<'_>> {
        let first_entry = track.first()?;
        if track.len() == 1 || first_entry.time < 0.0 {
            let sky = self
                .cycle
                .sky_frames
                .iter()
                .find_map(|(name, sky)| (*name == first_entry.frame_name).then_some(sky))?;
            return Some(Skies {
                skyfrac: dayfrac,
                sky1: sky,
                sky2: None,
            });
        }

        let mut index = 0;
        while index < track.len() {
            if track[index].time > dayfrac {
                break;
            }
            index += 1;
        }

        let (first_frac, first, second_frac, second);
        if index == 0 || index == track.len() {
            let last = track.len() - 1;
            first_frac = track[last].time;
            first = &track[last].frame_name;
            second_frac = track[0].time + 1.0;
            second = &track[0].frame_name;
        } else {
            second_frac = track[index].time;
            second = &track[index].frame_name;
            index -= 1;
            first_frac = track[index].time;
            first = &track[index].frame_name;
        }

        let lookup = |name: &str| {
            self.cycle
                .sky_frames
                .iter()
                .find_map(|(key, sky)| (*key == name).then_some(sky))
        };
        let sky1 = lookup(first);
        let sky2 = lookup(second);
        // A frame the dictionary does not name takes its time to -1, which is
        // how the pin's `firstFrac < 0` and `secondFrac < 0` tests see it.
        let first_frac = if sky1.is_some() { first_frac } else { -1.0 };
        let second_frac = if sky2.is_some() { second_frac } else { -1.0 };

        if first_frac < 0.0 {
            if second_frac < 0.0 {
                return None;
            }
            // 650-652: the second frame stands in for the first, and there is
            // nothing to blend towards.
            return Some(Skies {
                skyfrac: dayfrac,
                sky1: sky2?,
                sky2: None,
            });
        }

        let sky1 = sky1?;
        if second_frac < 0.0 || second_frac == first_frac {
            return Some(Skies {
                skyfrac: dayfrac,
                sky1,
                sky2: None,
            });
        }
        let sky2 = sky2?;

        let dayfrac = dayfrac - first_frac;
        let span = second_frac - first_frac;
        Some(Skies {
            skyfrac: clamp(dayfrac / span, 0.0, 1.0),
            sky1,
            sky2: Some(sky2),
        })
    }

    /// The frames and the fraction the three geometry entries all start from:
    /// `FindTrack` then `FindSkies`, each refusal answering `None`.
    fn skies_at(
        &self,
        altitude: f32,
        dayfrac: f32,
    ) -> Option<(f32, &crate::sky::SkyData, Option<&crate::sky::SkyData>)> {
        let track = self.find_track(altitude)?;
        if track.is_empty() {
            return None;
        }
        let skies = self.find_skies(track, dayfrac)?;
        Some((skies.skyfrac, skies.sky1, skies.sky2))
    }

    /// `ViewerEnvironment.getPositions`, 668-698: all four at once.
    ///
    /// The pin sets both directions to `Vector3.Zero` and both rotations to
    /// `Quaternion.Identity` before it looks for a track, so a refusal leaves
    /// those in its `out` parameters. Rust's `None` stands for them: a refusal
    /// carries no value, and every caller the pin has tests the flag first, so
    /// the defaults are unreachable where a flag is honoured and unrepresentable
    /// where it is not.
    pub fn get_positions(&self, altitude: f32, dayfrac: f32) -> Option<Positions> {
        let (dayfrac, sky1, sky2) = self.skies_at(altitude, dayfrac)?;
        match sky2 {
            None => Some(Positions {
                sun_dir: x_rot(&sky1.sun_rotation),
                moon_dir: x_rot(&sky1.moon_rotation),
                sun_rot: sky1.sun_rotation,
                moon_rot: sky1.moon_rotation,
            }),
            Some(sky2) => {
                let moon_rot = slerp(sky1.moon_rotation, sky2.moon_rotation, dayfrac);
                let sun_rot = slerp(sky1.sun_rotation, sky2.sun_rotation, dayfrac);
                Some(Positions {
                    sun_dir: x_rot(&sun_rot),
                    moon_dir: x_rot(&moon_rot),
                    sun_rot,
                    moon_rot,
                })
            }
        }
    }

    /// `ViewerEnvironment.getPositions_sundir`, 700-720. The pin computes no
    /// moon value here, and nothing it computes has a side effect, so the
    /// shared path answers the same `sundir`.
    pub fn get_positions_sundir(&self, altitude: f32, dayfrac: f32) -> Option<[f32; 3]> {
        Some(self.get_positions(altitude, dayfrac)?.sun_dir)
    }

    /// `ViewerEnvironment.getPositions_sunrot`, 722-741.
    pub fn get_positions_sunrot(&self, altitude: f32, dayfrac: f32) -> Option<[f32; 4]> {
        Some(self.get_positions(altitude, dayfrac)?.sun_rot)
    }

    /// `ViewerEnvironment.getPositions_moondir`, 743-763.
    pub fn get_positions_moondir(&self, altitude: f32, dayfrac: f32) -> Option<[f32; 3]> {
        Some(self.get_positions(altitude, dayfrac)?.moon_dir)
    }

    /// `ViewerEnvironment.getPositions_moonrot`, 765-784.
    ///
    /// `getWLPositions` 787-809 is inside the pin's own `/* not needed for wl
    /// viewers */` comment block and is not compiled, so it is not ported.
    pub fn get_positions_moonrot(&self, altitude: f32, dayfrac: f32) -> Option<[f32; 4]> {
        Some(self.get_positions(altitude, dayfrac)?.moon_rot)
    }
}

/// `List<TrackEntry>.Sort` with `x.time.CompareTo(y.time)`. The C# sort is
/// unstable, so equal times can come out in any order there; the stable sort
/// keeps document order for ties (docs/found/Q222.md).
fn sort_tracks(entries: &mut [TrackEntry]) {
    entries.sort_by(|left, right| compare_times(left.time, right.time));
}

/// `Single.CompareTo`: NaN sorts below every value, two NaNs are equal, and
/// `+0.0` and `-0.0` compare equal.
fn compare_times(left: f32, right: f32) -> Ordering {
    if left.is_nan() {
        return if right.is_nan() {
            Ordering::Equal
        } else {
            Ordering::Less
        };
    }
    if right.is_nan() {
        return Ordering::Greater;
    }
    match left.partial_cmp(&right) {
        Some(order) => order,
        // Only NaN reaches this, and both NaN cases are handled above.
        None => Ordering::Equal,
    }
}

/// The C# `Dictionary` indexer assignment: an existing key keeps its place
/// and takes the new value; a new key is appended. `at` indexes `entries` by
/// key so neither branch rescans the list, which is what keeps a member with
/// many frames linear rather than quadratic. Every position `at` holds was
/// this function's own `entries.len()` taken immediately before the push that
/// created it, so the index is never out of range and never stale. The repeat
/// branch is unreachable from a parsed document -- `Llsd::Map` is an
/// `IndexMap`, so the parsers collapse a repeated key before `Osd::Map` is
/// built -- and `set_entry_keeps_the_first_place_and_takes_the_last_value`
/// drives it directly.
fn set_entry<'a, T>(
    entries: &mut Vec<(String, T)>,
    at: &mut HashMap<&'a str, usize>,
    key: &'a str,
    value: T,
) {
    match at.get(key) {
        Some(&index) => entries[index].1 = value,
        None => {
            at.insert(key, entries.len());
            entries.push((key.to_owned(), value));
        }
    }
}

/// `OSDMap.TryGetValue`.
fn field<'a>(map: &'a [(String, Osd)], key: &str) -> Option<&'a Osd> {
    map.iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

/// `OSD.AsString`. The `Osd` representation has already folded a parsed UUID
/// into its string; a date, uri or binary reached as undefined answers the
/// C# default, the empty string (module docs).
fn as_string(value: &Osd) -> String {
    match value {
        Osd::Bool(true) => "1".to_owned(),
        Osd::Bool(false) => "0".to_owned(),
        Osd::Int(number) => number.to_string(),
        Osd::Long(number) => number.to_string(),
        Osd::Real(number) => format_real(*number),
        Osd::String(text) => text.clone(),
        Osd::Undef | Osd::Array(_) | Osd::Map(_) => String::new(),
    }
}

/// `UUID.Parse` as `RegionSettingsSerializer` calls it: the tail after the
/// fixed part is ignored. `None` is the `FormatException`, which the
/// serializer lets fail the whole settings parse.
///
/// The `UUID.TryParse` form — the tail must be spaces, which is what
/// `OSD.AsUUID` calls — is [`crate::objects::omv_uuid`], the one the frame
/// ports route their string ids through; this file no longer carries a second
/// copy of it, because the frame reader that called it moved to `crate::sky`.
pub(crate) fn parse_uuid_ignoring_tail(text: &str) -> Option<Uuid> {
    parse_uuid_tail(text)
}

/// The acceptance: at least 32 characters, leading spaces skipped while at
/// least 32 remain, then either the hyphenated 36-character form (dashes at
/// 8, 13, 18 and 23) or 32 hex digits. The result is the uuid the hex spells.
fn parse_uuid_tail(text: &str) -> Option<Uuid> {
    let units: Vec<char> = text.chars().collect();
    let mut start = 0usize;
    let mut len = units.len();
    // The C# skips spaces in a do-while that re-checks the length after each.
    while len >= 32 && units.get(start) == Some(&' ') {
        start += 1;
        len -= 1;
    }
    if len < 32 {
        return None;
    }
    let hyphenated = units[start + 8] == '-';
    let fixed = if hyphenated { 36 } else { 32 };
    if len < fixed {
        return None;
    }
    if hyphenated
        && (units[start + 13] != '-' || units[start + 18] != '-' || units[start + 23] != '-')
    {
        return None;
    }
    let mut simple = String::with_capacity(32);
    for index in 0..32 {
        let position = if hyphenated {
            match index {
                0..=7 => index,
                8..=11 => index + 1,
                12..=15 => index + 2,
                16..=19 => index + 3,
                _ => index + 4,
            }
        } else {
            index
        };
        let c = units[start + position];
        if !c.is_ascii_hexdigit() {
            return None;
        }
        simple.push(c.to_ascii_lowercase());
    }
    Uuid::parse_str(&simple).ok()
}

/// A C# float field initializer as an LLSD real: `f32` widens exactly.
fn real(value: f32) -> Llsd {
    Llsd::Real(f64::from(value))
}

#[cfg(test)]
mod tests {
    use super::{
        DayCycle, FrameError, HashMap, LERP_DOT_MIN, MAX_CELL_ENTRIES, Osd, TrackEntry,
        ViewerEnvironment, admit_entries, approx_equal, as_string, clamp, compare_times,
        convert_to_angles, dotnet_asin, normalize_quat, normalize3, parse_uuid_ignoring_tail,
        slerp, x_rot,
    };
    use ferroan_llsd::{Llsd, Map};

    #[test]
    fn a_fresh_environment_carries_the_csharp_defaults() {
        let environment = ViewerEnvironment::new();
        assert_eq!(environment.day_length, 14400);
        assert_eq!(environment.day_offset, 57600);
        assert_eq!(environment.flags, 0);
        assert_eq!(environment.altitudes, [1000.0, 2000.0, 3000.0]);
        assert_eq!(environment.version, 0);
        assert_eq!(environment.cycle.name, None);
        assert!(environment.cycle.water_frames.is_empty());
        assert!(environment.cycle.sky_frames.is_empty());
        assert_eq!(environment.cycle.sky_tracks, [None, None, None]);
        assert!(environment.cycle.water_track.is_empty());
        assert!(environment.cycle.sky_track0.is_empty());
    }

    /// `ViewerEnvironment.GatherAssets` 812-815 on a fresh environment: the
    /// new cycle holds no frame entries, so the pin's gather adds nothing.
    /// This is the Q680 fixture's `region-defaults` case — a region carrying
    /// the default environment writes no asset members of its own.
    #[test]
    fn a_fresh_environment_gathers_no_assets() {
        let environment = ViewerEnvironment::new();
        let mut gatherer = crate::oar::UuidGatherer::new();
        environment.gather_assets(&mut gatherer);
        assert!(gatherer.gathered().is_empty());
    }

    /// `ViewerDaycycle.GatherAssets` 377-388 through
    /// `ViewerEnvironment.GatherAssets`: the water frames first, then the sky
    /// frames, each in insertion order; inside a frame the water ids read
    /// normal_map then transparent_texture (`ViewerWater.cs` `GatherAssets`)
    /// and the sky ids read bloom, cloud, halo, moon, rainbow, sun. A zero id
    /// is skipped and every other id lands as a texture even when it is one
    /// of the gatherer's `ToSkip` literals — this path never consults the
    /// skip list, only `Util.AddToGatheredIds`' zero check.
    #[test]
    fn the_gather_walks_water_frames_then_sky_frames() {
        let mut environment = ViewerEnvironment::new();
        let water = crate::water::WaterData {
            normal_map: uuid::Uuid::parse_str("68000010-0000-4000-8000-000000000010").unwrap(),
            transp_texture: uuid::Uuid::parse_str("68000011-0000-4000-8000-000000000011").unwrap(),
            ..Default::default()
        };
        let sky = crate::sky::SkyData {
            cloud_id: uuid::Uuid::parse_str("68000012-0000-4000-8000-000000000012").unwrap(),
            // The nil sun is the default's own, and set here to name the skip.
            sun_id: uuid::Uuid::nil(),
            ..Default::default()
        };
        environment.cycle.water_frames = vec![("pwater".to_owned(), water)];
        environment.cycle.sky_frames = vec![("zsky".to_owned(), sky)];

        let mut gatherer = crate::oar::UuidGatherer::new();
        environment.gather_assets(&mut gatherer);

        let texture = |id: &str| {
            (
                uuid::Uuid::parse_str(id).unwrap(),
                crate::sky::ASSET_TYPE_TEXTURE,
            )
        };
        assert_eq!(
            gatherer.gathered(),
            [
                texture("68000010-0000-4000-8000-000000000010"),
                texture("68000011-0000-4000-8000-000000000011"),
                // The default bloom — a `ToSkip` literal the environment path
                // still gathers — then the set cloud, and the halo, moon and
                // rainbow defaults. The nil sun is skipped.
                texture("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef"),
                texture("68000012-0000-4000-8000-000000000012"),
                texture("12149143-f599-91a7-77ac-b52a3c0f59cd"),
                texture("ec4b9f0b-d008-45c6-96a4-01dd947ac621"),
                texture("11b4c57c-56b3-04ed-1f82-2004363882e4"),
            ]
        );
    }

    /// A JSON integer past `i32` inside a frame body reaches the sky field at
    /// the value the pin answers, not a wrapped one.
    ///
    /// Measured against OpenMetaverse 1.2.9 rather than read: the pin's
    /// `OSDParser.DeserializeJson` types `2147483648`, `4294967296`,
    /// `4294967297`, `-2147483649` and `9223372036854775807` all as
    /// `OSDType.Long`, and answers each from `AsReal()` and from the implicit
    /// `(float)` cast at its exact value — `4.2949673E+09` for `4294967297` —
    /// while `2147483647` stays `OSDType.Integer` and answers itself.
    /// `ViewerSky.cs` 348-349 assigns `cloud_scale` from that cast
    /// (`if (map.TryGetValue("cloud_scale", out otmp)) cloud_scale = otmp;`), so
    /// the cell holds `4294967296.0` after the `f32` rounding. The fold that carries the
    /// body into the frame reader used to wrap it into `Llsd::Integer`, the
    /// only integer `Llsd` holds, and the cell held `1.0`.
    #[test]
    fn a_json_integer_past_i32_reaches_the_sky_field_at_its_own_value() {
        let cloud_scale = |body: &str| {
            let environment = ViewerEnvironment::from_osd_string(body).expect("the cell parses");
            environment
                .cycle
                .sky_frames
                .iter()
                .find(|(key, _)| key == "f")
                .map(|(_, frame)| frame.cloud_scale)
                .expect("the sky frame is stored")
        };
        // The frames live under `day_cycle`, which is the key
        // `ViewerEnvironment::apply_osd` 566 reads; a frame at the top level is
        // never reached and stores nothing.
        let frame = |value: &str| {
            r#"{"day_cycle": {"frames": {"f": {"type": "sky", "cloud_scale": VALUE}}}}"#
                .replace("VALUE", value)
        };
        // `i32::MAX` is typed `Integer` by the pin and answers itself, so this
        // end holds before and after the fold changed.
        assert_eq!(
            cloud_scale(&frame("2147483647")),
            2147483647.0,
            "i32::MAX is exact"
        );
        // One above it is where the two paths part. The pin answers the exact
        // value; the fold answered `1`, because `4294967297i64 as i32` is `1`.
        assert_eq!(
            cloud_scale(&frame("2147483648")),
            2147483648.0,
            "i32::MAX + 1 is exact, not wrapped"
        );
        assert_eq!(
            cloud_scale(&frame("4294967297")),
            4294967296.0,
            "2^32 + 1 rounds to 2^32 as the pin's float cast does"
        );
        assert_eq!(
            cloud_scale(&frame("-2147483649")),
            -2147483648.0,
            "i32::MIN - 1 rounds down, not up to i32::MAX"
        );
        assert_eq!(
            cloud_scale(&frame("9223372036854775807")),
            9223372036854775808.0,
            "i64::MAX reaches 2^63, not -1"
        );
    }

    #[test]
    fn from_osd_string_answers_null_only_where_csharp_throws() {
        // The C# deserialize of "nonsense" throws a JsonException and the
        // catch-all answers null.
        assert!(ViewerEnvironment::from_osd_string("nonsense").is_none());
        // An empty or whitespace body deserializes to the undefined OSD
        // (verified against the pin's OpenMetaverse.dll): FromOSD keeps the
        // fresh defaults, so it is a valid environment, not a failure. Its
        // null day-cycle name records as the empty string at serialization.
        for empty in ["", "   "] {
            let environment = ViewerEnvironment::from_osd_string(empty);
            assert_eq!(environment.as_ref().map(|a| a.version), Some(0));
            assert_eq!(
                environment.as_ref().map(|a| a.cycle.name.is_none()),
                Some(true)
            );
        }
        // An array body is not a map: FromOSD keeps the fresh defaults and
        // version 0 — a valid environment, not a failure.
        let array = ViewerEnvironment::from_osd_string("<? llsd/notation ?>[i1,i2,i3]");
        assert_eq!(array.map(|a| a.version), Some(0));
        // A frames entry that is not a map is the C# NullReferenceException.
        assert!(
            ViewerEnvironment::from_osd_string(
                "<? llsd/notation ?>{'day_cycle':{'frames':{'broken':'x'}}}"
            )
            .is_none()
        );
        // A track entry that is not a map is the same.
        assert!(
            ViewerEnvironment::from_osd_string(
                "<? llsd/notation ?>{'day_cycle':{'tracks':[['x']]}}"
            )
            .is_none()
        );
        // A sky frame whose absorption element is not a map is the same.
        assert!(ViewerEnvironment::from_osd_string(
            "<? llsd/notation ?>{'day_cycle':{'frames':{'s':{'type':'sky','absorption_config':['x']}}}}"
        )
        .is_none());
    }

    #[test]
    fn the_member_env_version_is_kept_until_the_counter_overwrites_it() {
        // FromOSD copies env_version; StoreOnRegion then replaces it with
        // the module counter (store_on_region does that part).
        let text = "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{},'tracks':[[],[],[],[],[]]},'env_version':i99}";
        let environment = ViewerEnvironment::from_osd_string(text);
        assert_eq!(environment.map(|a| a.version), Some(99));
        // Absent: the fresh version increments once.
        let text =
            "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{},'tracks':[[],[],[],[],[]]}}";
        let environment = ViewerEnvironment::from_osd_string(text);
        assert_eq!(environment.map(|a| a.version), Some(1));
    }

    #[test]
    fn to_osd_string_records_a_null_name_as_the_empty_string() {
        // A fresh environment has the C# null name, and the notation writer
        // records it as the empty string: the Pin10 fixture stores the
        // seeded environment's cycle as `'name':''`, and a parsed member
        // without a `day_cycle` stores the same shape.
        let environment = ViewerEnvironment::new();
        let text = environment.to_osd_string();
        assert!(text.contains("'name':''"), "{text}");
        // A parsed member whose day_cycle carried a name keeps it.
        let named = ViewerEnvironment::from_osd_string(
            "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{},'tracks':[[],[],[],[],[]]}}",
        )
        .expect("the named cycle parses");
        assert!(named.to_osd_string().contains("'name':'n'"));
    }

    #[test]
    fn the_serialized_form_round_trips_unchanged() {
        // ToOSD normalizes once; re-parsing its own text keeps every field,
        // including the env_version it wrote.
        let text = "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{},'tracks':[[],[],[],[],[]]},'day_length':i14400,'day_offset':i57600,'flags':i1,'env_version':i7,'track_altitudes':[r1100,r2200,r3300]}";
        let once = ViewerEnvironment::from_osd_string(text);
        let first = once.as_ref().map(|a| a.to_osd_string());
        let Some(first_text) = first.as_deref() else {
            panic!("the test text did not parse");
        };
        let twice = ViewerEnvironment::from_osd_string(first_text);
        let second = twice.as_ref().map(|a| a.to_osd_string());
        assert_eq!(first, second);
        assert_eq!(twice.as_ref().map(|a| a.version), Some(7));
        assert_eq!(
            twice.as_ref().map(|a| a.altitudes),
            once.as_ref().map(|a| a.altitudes)
        );
    }

    #[test]
    fn sort_altitudes_carries_the_sky_track_lists_with_it() {
        // SortAltitudes on [3000, 2000, 1000] ends [1000, 2000, 3000] and
        // reverses the three sky-track slots beside it.
        let entry = |name: &str| format!("{{'key_keyframe':i1,'key_name':'{name}'}}");
        let text = format!(
            "<? llsd/notation ?>{{'day_cycle':{{'name':'n','frames':{{}},'tracks':[[],[],[{a}],[{b}],[{c}]]}},'track_altitudes':[r3000,r2000,r1000]}}",
            a = entry("a"),
            b = entry("b"),
            c = entry("c"),
        );
        let environment = ViewerEnvironment::from_osd_string(&text);
        assert_eq!(
            environment.as_ref().map(|a| a.altitudes.to_vec()),
            Some(vec![1000.0, 2000.0, 3000.0])
        );
        let names = environment.map(|a| {
            a.cycle
                .sky_tracks
                .map(|slot| {
                    slot.map(|entries| {
                        entries
                            .iter()
                            .map(|e| e.frame_name.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                })
                .to_vec()
        });
        assert_eq!(
            names,
            Some(vec![
                vec!["c".to_owned()],
                vec!["b".to_owned()],
                vec!["a".to_owned()]
            ])
        );
    }

    #[test]
    fn tracks_sort_by_time_and_drop_incomplete_entries() {
        let text = "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{},'tracks':[[{'key_keyframe':i2,'key_name':'late'},{'key_keyframe':i1,'key_name':'early'},{'key_name':'no-time'},{'key_keyframe':i3}]]}}";
        let environment = ViewerEnvironment::from_osd_string(text);
        let track = environment.map(|a| a.cycle.water_track.clone());
        assert_eq!(
            track,
            Some(vec![
                TrackEntry {
                    time: 1.0,
                    frame_name: "early".to_owned()
                },
                TrackEntry {
                    time: 2.0,
                    frame_name: "late".to_owned()
                },
            ])
        );
    }

    #[test]
    fn negative_track_times_serialize_as_zero() {
        let text = "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{},'tracks':[[{'key_keyframe':i-5,'key_name':'below'}]]}}";
        let environment = ViewerEnvironment::from_osd_string(text).expect("the member parses");
        assert_eq!(environment.cycle.water_track[0].time, -5.0);
        let serialized = environment.to_osd_string();
        assert!(serialized.contains("'key_keyframe':r0"), "{serialized}");
    }

    #[test]
    fn frames_keep_water_first_then_sky_in_insertion_order() {
        let text = "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{'w1':{'type':'water'},'s1':{'type':'sky'},'w2':{'type':'water'},'ignored':{'type':'land'}},'tracks':[[],[],[],[],[]]}}";
        let environment = ViewerEnvironment::from_osd_string(text).expect("the member parses");
        let water: Vec<_> = environment
            .cycle
            .water_frames
            .iter()
            .map(|(k, _)| k.clone())
            .collect();
        assert_eq!(water, vec!["w1".to_owned(), "w2".to_owned()]);
        let sky: Vec<_> = environment
            .cycle
            .sky_frames
            .iter()
            .map(|(k, _)| k.clone())
            .collect();
        assert_eq!(sky, vec!["s1".to_owned()]);
    }

    #[test]
    fn set_entry_keeps_the_first_place_and_takes_the_last_value() {
        // The C# `Dictionary` indexer (`ViewerDaycycle.cs` 210, 216): a key
        // seen again keeps the place its first assignment gave it and replaces
        // the value, so the count does not grow.
        //
        // This drives the helper directly, and the reason is worth recording:
        // no parsed document can reach that branch. `Llsd::Map` is an
        // `IndexMap`, so all three parsers collapse a repeated key before
        // `Osd::Map` is built -- pinned by
        // `repeated_map_keys_give_back_what_they_replace` in `notation.rs` and
        // `binary.rs`, and by `a_repeated_key_keeps_its_first_position` -- and
        // a document-level frames test therefore only ever exercises the
        // append branch. A document carrying one key twice parses to a single
        // frame whichever way this helper answers: appending instead of
        // replacing in place was tried as a mutation, left the document-level
        // frame tests green and turned this one red on its keys.
        let mut entries: Vec<(String, u32)> = Vec::new();
        let mut at: HashMap<&str, usize> = HashMap::new();
        super::set_entry(&mut entries, &mut at, "a", 1);
        super::set_entry(&mut entries, &mut at, "b", 2);
        // The repeat: same place, new value, no growth.
        super::set_entry(&mut entries, &mut at, "a", 3);
        super::set_entry(&mut entries, &mut at, "c", 4);
        let keys: Vec<&str> = entries.iter().map(|(key, _)| key.as_str()).collect();
        assert_eq!(keys, ["a", "b", "c"]);
        // The first place holds the repeat's value, not the first one's, and
        // the list did not grow.
        let values: Vec<u32> = entries.iter().map(|(_, value)| *value).collect();
        assert_eq!(values, [3, 2, 4]);
    }

    #[test]
    fn parse_uuid_follows_parse_acceptance_and_try_parse_is_omv_uuid() {
        // `UUID.Parse`, which `RegionSettingsSerializer` calls: the tail after
        // the fixed part is ignored.
        assert!(parse_uuid_ignoring_tail("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3befx").is_some());
        // The acceptance both forms share: the length gate, the leading
        // spaces, the dash positions and strict hex.
        assert!(parse_uuid_ignoring_tail("3c59f7fe9dc847f98aafa9dd1fbc3bef").is_some());
        assert!(parse_uuid_ignoring_tail("   3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef").is_some());
        assert!(parse_uuid_ignoring_tail("3c59f7fe9dc847f98aafa9dd1fbc3be").is_none());
        assert!(parse_uuid_ignoring_tail("3C59F7FE9DC847F98AAF A9DD1FBC3BEF").is_none());
        assert!(parse_uuid_ignoring_tail("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3beg").is_none());
        assert!(parse_uuid_ignoring_tail("12345678-90ab-cdef-1234-567890abcdef").is_some());
        assert!(parse_uuid_ignoring_tail("12345678-90ab-cdef-1234-567890abcdefc").is_some());
        // A dash at index 8 with a misplaced later dash fails the form.
        assert!(parse_uuid_ignoring_tail("1234567890ab-cdef-1234-567890abcdef").is_none());
        // Uppercase hex takes the same value as lowercase.
        let upper = parse_uuid_ignoring_tail("3C59F7FE-9DC8-47F9-8AAF-A9DD1FBC3BEF");
        let lower = parse_uuid_ignoring_tail("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef");
        assert_eq!(upper, lower);
        assert_eq!(
            lower.map(|id| id.to_string()),
            Some("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef".to_owned())
        );
        // The `UUID.TryParse` form the frames' string ids go through is
        // `objects::omv_uuid`, and the two differ on the tail: Parse ignores
        // it, TryParse requires spaces there and answers the zero uuid for
        // anything else. This file no longer carries a second copy of that
        // rule, so the difference is asserted here rather than left to the
        // two readers to agree on by accident.
        assert_eq!(
            crate::objects::omv_uuid("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3befx"),
            uuid::Uuid::nil()
        );
        assert_eq!(
            crate::objects::omv_uuid("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef   "),
            lower.unwrap()
        );
        assert_ne!(
            crate::objects::omv_uuid("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3befx"),
            parse_uuid_ignoring_tail("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3befx").unwrap()
        );
    }

    #[test]
    fn as_string_matches_the_osd_forms_the_load_path_reaches() {
        use super::Osd;
        assert_eq!(as_string(&Osd::Bool(true)), "1");
        assert_eq!(as_string(&Osd::Bool(false)), "0");
        assert_eq!(as_string(&Osd::Int(-7)), "-7");
        assert_eq!(as_string(&Osd::Real(2.5)), "2.5");
        assert_eq!(as_string(&Osd::Real(0.00045)), "0.00045");
        assert_eq!(as_string(&Osd::String("x".to_owned())), "x");
        assert_eq!(as_string(&Osd::Undef), "");
        assert_eq!(as_string(&Osd::Array(vec![])), "");
    }

    #[test]
    fn compare_times_orders_like_single_compareto() {
        assert_eq!(compare_times(1.0, 2.0), std::cmp::Ordering::Less);
        assert_eq!(compare_times(f32::NAN, 1.0), std::cmp::Ordering::Less);
        assert_eq!(compare_times(1.0, f32::NAN), std::cmp::Ordering::Greater);
        assert_eq!(compare_times(f32::NAN, f32::NAN), std::cmp::Ordering::Equal);
        assert_eq!(compare_times(0.0, -0.0), std::cmp::Ordering::Equal);
    }

    #[test]
    fn approx_equal_is_the_absolute_form() {
        assert!(approx_equal(1.0, 1.0, 1e-3));
        assert!(approx_equal(0.0, 1e-4, 1e-3));
        // The boundary itself. `(0.0 - 1e-3f32).abs()` is `1e-3f32` exactly, so
        // `<=` answers true where `<` answers false, and `Utils.ApproxEqual` is
        // the inclusive form — measured against the 1.2.9 assembly. Without
        // this line nothing in the test tells the two operators apart.
        assert!(approx_equal(0.0, 1e-3, 1e-3));
        // 1 + 0.001f rounds above the tolerance, which is what the pin does too.
        assert!(!approx_equal(1.0, 1.0 + 0.001, 1e-3));
        assert!(approx_equal(3.0, 3.0 + 0.001, 1e-3));
        assert!(!approx_equal(f32::NAN, 0.0, 1e-3));
        assert!(!approx_equal(f32::INFINITY, f32::INFINITY, 1e-3));
    }

    #[test]
    fn asin_answers_a_positive_nan_outside_its_domain() {
        // The literal, not `NET_ASIN_NAN`. Comparing the shim against the
        // constant it returns cannot fail when the constant's sign changes, and
        // the sign is the whole observation: outside the domain .NET answers
        // `0x7fc00000` where libm answers `0xffc00000`. Measured against the
        // pinned OpenMetaverse's `MathF`; `docs/found/Q569a.md` records it.
        const DOTNET_NAN: u32 = 0x7fc0_0000;
        assert_eq!(dotnet_asin(2.0).to_bits(), DOTNET_NAN);
        assert_eq!(dotnet_asin(-2.0).to_bits(), DOTNET_NAN);
        assert_eq!(dotnet_asin(f32::INFINITY).to_bits(), DOTNET_NAN);
        assert_eq!(dotnet_asin(f32::NEG_INFINITY).to_bits(), DOTNET_NAN);
        assert_eq!(dotnet_asin(0.5), 0.5f32.asin());
        // A NaN argument is not replaced: .NET hands back the bits it was given,
        // and so does libm, so the guard must leave it alone.
        assert_eq!(
            dotnet_asin(f32::from_bits(0xffc0_0000)).to_bits(),
            0xffc0_0000
        );
    }

    #[test]
    fn normalise_keeps_the_squared_length_test_strict() {
        // The pair that makes this test strict rather than `>=`. `(1e-3, 0, 0)`
        // squares to `1.0000001e-6`, one float above `1e-6f`, so it divides;
        // `(0.0008, 0.0006, 0)` squares to `1e-6f` **exactly**, so it is zeroed.
        // A vector merely below the boundary, such as `(9.999999e-4, 0, 0)`,
        // answers the same under both rules and proves nothing. Measured against
        // the pinned OpenMetaverse; `docs/found/Q569a.md` records it.
        assert_eq!(normalize3([1e-3, 0.0, 0.0]), [1.0, 0.0, 0.0]);
        assert_eq!(normalize3([0.0008, 0.0006, 0.0]), [0.0, 0.0, 0.0]);
        assert_eq!(normalize3([9.999999e-4, 0.0, 0.0]), [0.0, 0.0, 0.0]);
        assert_eq!(normalize3([0.0; 3]), [0.0, 0.0, 0.0]);
        assert_eq!(normalize3([f32::NAN, 0.0, 0.0]), [0.0, 0.0, 0.0]);
        // The same boundary on the quaternion side: `[0.0008, 0.0006, 0, 0]`
        // squares to `1e-6f` exactly, so the strict test takes the identity and
        // a `>=` would divide it to `(0.8, 0.6, 0, 0)`.
        let mut at_boundary = [0.0008, 0.0006, 0.0, 0.0];
        normalize_quat(&mut at_boundary);
        assert_eq!(at_boundary, [0.0, 0.0, 0.0, 1.0]);
        let mut zero = [0.0, 0.0, 0.0, 0.0];
        normalize_quat(&mut zero);
        assert_eq!(zero, [0.0, 0.0, 0.0, 1.0]);
        let mut two = [2.0, 0.0, 0.0, 0.0];
        normalize_quat(&mut two);
        assert_eq!(two, [1.0, 0.0, 0.0, 0.0]);
    }

    /// `Quaternion.Normalize`'s squared length is summed **pairwise**,
    /// `(x²+y²)+(z²+w²)`, because the 1.2.9 assembly the pin loads takes its
    /// `Sse41.IsSupported` path on any x86-64 host, where
    /// `Sse41.DotProduct(v, v, 0xFF)` is a DPPS over all four lanes. The input is
    /// the worked example and both answers are the pin's, measured from
    /// `OpenMetaverse.Types` 1.2.9 on .NET 10.0.15 with `Sse41.IsSupported`
    /// true: the normalised quaternion `(3f319a87, 3ef9d4e9, 3eb3b371,
    /// becb225f)` and `Xrot` 168's `(3e8e0bb8, 3ecc0e9b, 3f5fca3a)`.
    ///
    /// The last two asserts are what make the test fail on the left-to-right sum
    /// instead of merely agreeing with it: on this input the two associations
    /// give different squared lengths, and `Xrot` answers
    /// `(3e8e0bb0, 3ecc0e98, 3f5fca38)` from the left-to-right one. Both figures
    /// were computed here as well as read from the pin, so neither rests on the
    /// port. Over 20,000 generic quaternions the pin answered the pairwise sum on
    /// every one and the left-to-right sum on 17,619.
    #[test]
    fn normalise_quat_sums_the_squares_pairwise_as_the_pin_does() {
        let worked = [
            f32::from_bits(0x3f2b_c682),
            f32::from_bits(0x3ef1_a21e),
            f32::from_bits(0x3ead_cdce),
            f32::from_bits(0xbec4_77e0),
        ];
        let mut pairwise = worked;
        normalize_quat(&mut pairwise);
        assert_eq!(
            pairwise.map(f32::to_bits),
            [0x3f31_9a87, 0x3ef9_d4e9, 0x3eb3_b371, 0xbecb_225f],
            "the pin's normalised quaternion"
        );
        assert_eq!(
            x_rot(&worked).map(f32::to_bits),
            [0x3e8e_0bb8, 0x3ecc_0e9b, 0x3f5f_ca3a],
            "the pin's direction, which is what all four outputs carry"
        );

        // The input is one where the association matters. `Xrot` over the
        // left-to-right quaternion answers `(3e8e0bb0, 3ecc0e98, 3f5fca38)`, one
        // ulp off in three components; that figure is computed from the pin's own
        // formula rather than from the port, and the two asserts above are what
        // go red when the sum changes. `x_rot` normalises what it is given, so
        // the gap is shown on the quaternion instead of by normalising twice.
        let left_to_right = (worked[0] * worked[0] + worked[1] * worked[1] + worked[2] * worked[2])
            + worked[3] * worked[3];
        let paired = (worked[0] * worked[0] + worked[1] * worked[1])
            + (worked[2] * worked[2] + worked[3] * worked[3]);
        assert_ne!(
            left_to_right.to_bits(),
            paired.to_bits(),
            "the worked example must separate the two sums"
        );
        let length = left_to_right.sqrt();
        let other = [
            worked[0] / length,
            worked[1] / length,
            worked[2] / length,
            worked[3] / length,
        ];
        assert_ne!(
            other.map(f32::to_bits),
            pairwise.map(f32::to_bits),
            "the two associations must reach the output"
        );
    }

    #[test]
    fn the_middle_lightnorm_arm_compares_in_a_double() {
        // `ViewerEnvironment.cs` 180 is `else if (v.Z > -0.12)` where `v.Z` is
        // a `float` and `-0.12` a C# `double` literal, so the pin widens the
        // float before comparing. This rotation is the input that tells the
        // two widths apart: `Xrot` normalises `(0, 0.060217574, 0, 1)` to
        // `(0, 0.060108695, 0, 0.9981919)`, the direction it gives is
        // `(0.9927739, 0, -0.12)`, and `normalize3` then divides by a length
        // of exactly one, so `v[2]` is `-0.12f32` — `0xbdf5c28f`, which as a
        // `double` is `-0.119999997317790985107421875`, above the `double`
        // `-0.12`. The pin takes the middle arm; an `f32` comparison takes the
        // third at 186-187 and answers `(-v.Y, -v.Z, -v.X, 1)`, which is
        // `(0, 0.12, -0.9927739, 1)` — a different value in three of the four
        // components, so this case cannot pass on the wrong arm. Measured
        // against the assembly: `float z = -0.12f; z > -0.12` is `true` and
        // `z > (float)(-0.12)` is `false`. The literals are the pin's own,
        // which `sky_lightnorm_boundary` in `fixtures/skywater/frames.json`
        // records through `ToWLOSD`; a float one step either side of the
        // boundary answers the same arm under both rules and would prove
        // nothing.
        let sky = crate::sky::SkyData {
            sun_rotation: [0.0, 0.060217574, 0.0, 1.0],
            ..Default::default()
        };
        let v = normalize3(x_rot(&sky.sun_rotation));
        assert_eq!(
            v[2].to_bits(),
            0xbdf5_c28f,
            "the input is not at the boundary"
        );
        assert_eq!(f64::from(v[2]), -0.119_999_997_317_790_99);
        assert!(f64::from(v[2]) > -0.12, "the pin's widened comparison");
        assert!(
            v[2] <= -0.12f32,
            "an f32 comparison would take the third arm"
        );

        let (_sun_angle, east_angle, lightnorm) = convert_to_angles(&sky);
        // `0x41045eaf` is the pin's `8.273116111755371`, the widening of the
        // `f32` `1 / sqrt(v.Y² + v.Z²) · v.X` the middle arm rescales to.
        assert_eq!(lightnorm, [0.0, 0.0, f32::from_bits(0x4104_5eaf), 1.0]);
        assert_eq!(east_angle, 0.0);
    }

    /// The ten vectors the pin answered, recorded by the oracle in the fixture's
    /// `slerp` section from OpenMetaverse's `Quaternion.Slerp` — the call
    /// `ViewerEnvironment.cs` 692, 695, 717, 739, 760, 782 and 806 make — against
    /// the OpenMetaverse.Types 1.2.9 the framework references, and compared bit
    /// for bit. They cover the structure the measurements settled: the blend, the
    /// lerp arm from both sides of `0.95`, a negative dot, the antipode, a `t`
    /// outside `[0, 1]` with no early out, the cancellation pair that showed the
    /// `sin` route was wrong, and the NaN dot that reaches the pin's third arm.
    ///
    /// No row carries a tolerance. The ninth did, while the port ran its `sin` in
    /// f64 and rounded down: the recorded bound was 1, 0, 512 and 4 ulps, and the
    /// f32 route the pin's `MathF.Sin` actually is reproduces it exactly, so the
    /// bound is gone rather than kept at a number the implementation now meets
    /// inside. A bound already met cannot fail, which is the shape
    /// `docs/found/Q569b.md` records twice before. The literals this test carried
    /// before came from a scratch probe that is not committed — the gap the same
    /// file records for the item's scratch harnesses — and the fixture's `want`
    /// rows are the recording, so the whole section is re-runnable from the
    /// committed oracle.
    ///
    /// Those bits are linux-x64's, so the bit-for-bit claim is gated to that host
    /// the way [D150](../../../docs/DECISIONS.md) gates the physics recordings,
    /// and the gate is not a tolerance. `MathF.Sin` and `MathF.Acos` are
    /// `InternalCall` and not managed IL, and on linux-x64 they answer as the
    /// platform libm does: measured in one process against
    /// `DllImport("libm.so.6")`, `MathF.Sin` differs from libm's `sinf` on none
    /// of 2,153,946 arguments spanning `[-8, 8]` and `MathF.Acos` on none of
    /// 200,001 over `[-1, 1]`, while the first differs from the double route on
    /// 14,777 of the same arguments. Rust's `f32::sin` is that same libm call,
    /// which is why the port and the pin agree on the host the oracle ran on —
    /// one function and not two that happen to match — and why neither can answer
    /// a recording made on another host. At this row's `t * theta` (`0xbe25fdf7`)
    /// libm answers `0xbe25441c` where the correctly rounded value is
    /// `0xbe25441b` and `MathF.Sin` answers `0xbe25441c` with the error, while
    /// the CRT's `sinf` on Windows answers `0xbe25441b`; the row then lands 1, 0,
    /// 512 and 4 ulps from the recording, the same four numbers the deleted bound
    /// carried, which is this row's cancellation amplifying one ulp of `sin` and
    /// not a second defect.
    ///
    /// Two rows reach the lerp arm and carry no transcendental at all: the
    /// antipode's `dot` of `-1`, which the sign flip turns into `1`, and the
    /// 18 degree pair's `0.9511`. Their weights are `1 - t` and `t` and their dot
    /// is plain f32 multiplication and addition, which IEEE-754 fixes, so their
    /// bits are every host's and they are compared on every host. The other
    /// eight are compared everywhere for the one property no libm can change —
    /// finite exactly where the pin's is finite — which still catches the port
    /// entering its slerp arm on a NaN dot and answering `acos(NaN)`.
    #[test]
    fn the_recorded_slerp_vectors_come_out_bit_for_bit() {
        let dump = cell_fixture();
        let rows = dump["slerp"].as_array().expect("the slerp rows");
        assert_eq!(rows.len(), 10, "the ten recorded vectors");
        let exact_host = cfg!(all(target_os = "linux", target_arch = "x86_64"));
        let mut compared = 0;
        for row in rows {
            let label = recorded_str(&row["label"], "the vector label");
            let from = recorded_vec4(&row["from"], "from");
            let to = recorded_vec4(&row["to"], "to");
            let t = f32::from_bits(recorded(&row["t"], "t"));
            let want = recorded_vec4(&row["want"], "want").map(f32::to_bits);
            let got = slerp(from, to, t).map(f32::to_bits);
            // The arm this row takes, read the way `slerp` reads it: the sign
            // flip first, then the pin's `num + 1f > 0.05f` and the lerp test.
            // A NaN dot fails `>` and answers `false` here as it takes the
            // third arm there.
            let mut dot = (from[0] * to[0] + from[1] * to[1]) + (from[2] * to[2] + from[3] * to[3]);
            if dot < 0.0 {
                dot = -dot;
            }
            let lerp_arm = dot + 1.0 > 0.05 && dot > LERP_DOT_MIN;
            if exact_host || lerp_arm {
                assert_eq!(
                    got, want,
                    "{label}: the pin's bits, recorded from OpenMetaverse.Types 1.2.9"
                );
                compared += 1;
            } else {
                for (index, (got_part, want_part)) in got.iter().zip(want.iter()).enumerate() {
                    let got_finite = f32::from_bits(*got_part).is_finite();
                    let want_finite = f32::from_bits(*want_part).is_finite();
                    assert_eq!(
                        got_finite, want_finite,
                        "{label}: component {index} answers finite {got_finite} where the pin's recording holds finite {want_finite}, and a host's own `sinf` turns neither into the other"
                    );
                }
            }
        }
        // Both lerp-arm rows are in the recording, so a gate that compared
        // neither would leave this host proving nothing bit for bit.
        assert!(
            compared >= 2,
            "{compared} rows compared bit for bit; the recording's two lerp-arm rows must be among them"
        );
    }

    /// The pin's third arm, and the only way to reach it. `Slerp` 1.2.9 tests
    /// `num + 1f > 0.05f` and, when that fails, answers a quaternion built from
    /// the first operand and `t` alone — it never reads `to`. After the sign flip
    /// the dot is never below zero, so a NaN component in either frame is the
    /// only route there, and LLSD binary or XML carries one that `SkyData`
    /// stores. The port that entered its slerp arm answered `acos(NaN)`: four
    /// NaNs where the pin answers finite components, and `llGetSunRotation` and
    /// the four directions differ from it.
    ///
    /// The fixture's tenth row is the recorded answer for one such pair; what
    /// these asserts add is the two properties a single row cannot carry — that
    /// the answer stays finite, and that the arm really ignores `to`.
    #[test]
    fn a_nan_dot_takes_the_pins_third_arm_and_never_reads_to() {
        let from = [0.1f32, -0.2, 0.3, 1.0];
        let mut to = [0.0f32, 0.0, 0.0, 1.0];
        to[0] = f32::NAN;
        let got = slerp(from, to, 0.25);
        for (index, component) in got.iter().enumerate() {
            assert!(
                component.is_finite(),
                "component {index} is {component}, where the pin answers a finite one"
            );
        }
        // A NaN elsewhere in `to`, with different finite components, is the same
        // dot and the same answer: the arm reads neither.
        let mut elsewhere = [0.0f32, 5.0, 0.0, -7.5];
        elsewhere[2] = f32::NAN;
        assert_eq!(
            slerp(from, elsewhere, 0.25),
            got,
            "the arm must ignore `to`"
        );

        // The constant the arm's two sines are multiplied by is the pin's
        // `MathF.PI`, and the arm's arithmetic is float throughout: a double
        // product rounded once answers 2,164 of 4,210 measured `t` values
        // against the pin where this answers all of them.
        assert_eq!(std::f32::consts::PI.to_bits(), 0x4049_0fdb);

        // A finite dot never reaches the arm, which is the one arm that ignores
        // `to`: with the same `from` and `t`, two different finite `to` must
        // answer differently or the arm ran when it should not have.
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let near = [0.0f32, 0.0, half, half];
        let far = [0.0f32, 0.0, 1.0, 0.0];
        assert_ne!(
            slerp(from, near, 0.25),
            slerp(from, far, 0.25),
            "a finite dot must not take the arm"
        );
    }

    /// `Utils.Clamp`, the twelve values that reach `FindSkies` 664. The two that
    /// decide the sign of a zero are the first and the sixth: a `-0.0` comes
    /// back as the minimum's `+0.0`, and a `NaN` as the maximum.
    #[test]
    fn clamp_answers_the_pin_on_every_value_that_reaches_it() {
        const CASES: &[(u32, u32)] = &[
            (0x8000_0000, 0x0000_0000), // -0.0 -> +0.0
            (0x0000_0000, 0x0000_0000),
            (0x3f80_0000, 0x3f80_0000), // 1
            (0xbf80_0000, 0x0000_0000), // -1 -> +0.0
            (0x3f00_0000, 0x3f00_0000), // 0.5
            (0xffc0_0000, 0x3f80_0000), // NaN -> the maximum
            (0x7f80_0000, 0x3f80_0000), // +inf
            (0xff80_0000, 0x0000_0000), // -inf -> +0.0
            (0x4000_0000, 0x3f80_0000), // 2
            (0xc000_0000, 0x0000_0000), // -2
            (0x0000_0001, 0x0000_0001), // the smallest denormal, kept
            (0x8000_0001, 0x0000_0000), // -1e-45 -> +0.0
        ];
        for (input, want) in CASES {
            assert_eq!(
                clamp(f32::from_bits(*input), 0.0, 1.0).to_bits(),
                *want,
                "Clamp({:#x}, 0, 1)",
                input
            );
        }
        // A minimum of -0.0 keeps its own sign, which is what makes the rule
        // above about the operands and not about zero.
        assert_eq!(clamp(-0.0, -0.0, 1.0).to_bits(), 0x8000_0000);
    }

    /// The lerp arm's threshold, from both sides. At a dot of `0.95f` exactly
    /// the pin still blends; at the next float above it the answer is `1 - t`
    /// and `t` applied to the operands, which is computable here without going
    /// through the port.
    #[test]
    fn the_slerp_leaps_to_the_lerp_arm_at_a_dot_of_ninety_five_hundredths() {
        let first = [1.0f32, 0.0, 0.0, 0.0];
        let t = 0.37f32;
        // A dot of 0.95f exactly still blends, and the next float above it is
        // the lerp arm. Both are measured: the bisect put the switch between
        // them, and the recorded 18-degree vector is on the lerp side.
        for (bits, is_lerp) in [(0x3f73_3333u32, false), (0x3f73_3334u32, true)] {
            let dot = f32::from_bits(bits);
            let span = (1.0 - dot * dot).sqrt();
            let second = [dot, span, 0.0, 0.0];
            let got = slerp(first, second, t);
            let lerped = [
                (1.0 - t) * first[0] + t * second[0],
                (1.0 - t) * first[1] + t * second[1],
                (1.0 - t) * first[2] + t * second[2],
                (1.0 - t) * first[3] + t * second[3],
            ];
            let same = got.map(f32::to_bits) == lerped.map(f32::to_bits);
            assert_eq!(
                same,
                is_lerp,
                "dot {:#x}: the arm is not the one the measurement says",
                dot.to_bits()
            );
        }
        assert_eq!(LERP_DOT_MIN.to_bits(), 0x3f73_3333);
    }

    /// A negative dot negates the **first** operand. Negating the answer instead
    /// is a different function: `-(w1 a + w2 b)` is not `w1 (-a) + w2 b`. So
    /// `slerp(a, b, t)` and `slerp(-a, b, t)` agree on every pair whose dot is
    /// negative, and disagree with the negated answer.
    ///
    /// This is a property test and not an answer test: both sides are the port's
    /// own, and what the pair discriminates is the two candidate functions the
    /// measurement rules between — an implementation that negated the answer
    /// would answer `+X` where this one answers `-X`, and the first assertion
    /// fails on it. The property is the pin's, measured against
    /// OpenMetaverse.Types 1.2.9 rather than assumed, and the answers are pinned
    /// separately by `the_recorded_slerp_vectors_come_out_bit_for_bit`, whose
    /// rows compare the pin's recorded bits. Recording the scaled and negated
    /// answers as fixture rows would anchor this one too, and
    /// `docs/found/Q569b.md` names that harness as the open item.
    #[test]
    fn a_negative_dot_negates_the_first_operand_and_not_the_answer() {
        let pairs: [[f32; 4]; 4] = [
            [0.6, 0.8, 0.0, 0.0],
            [0.1, -0.2, 0.97, 0.05],
            [-0.3, 0.4, -0.5, 0.7],
            [0.0, 0.0, 0.0, 1.0],
        ];
        for first in pairs {
            for second in pairs {
                let dot = (first[0] * second[0] + first[1] * second[1])
                    + (first[2] * second[2] + first[3] * second[3]);
                if dot >= 0.0 {
                    continue;
                }
                let negated = [-first[0], -first[1], -first[2], -first[3]];
                for t in [0.25f32, 0.5, 0.75] {
                    let via_first = slerp(first, second, t);
                    let negated_first = slerp(negated, second, t);
                    assert_eq!(
                        via_first.map(f32::to_bits),
                        negated_first.map(f32::to_bits),
                        "dot {dot} t {t}: negating the first operand"
                    );
                    let flipped = via_first.map(|v| -v);
                    assert_ne!(
                        via_first.map(f32::to_bits),
                        flipped.map(f32::to_bits),
                        "dot {dot} t {t}: the answer must not simply be negated"
                    );
                }
            }
        }
    }

    /// The pin does not normalise its operands: the same pair scaled by a power
    /// of two answers the same weights and scales with them. A normalising port
    /// would answer the unit blend at every scale.
    ///
    /// As with the negation test above, this is a property and not an answer: a
    /// normalising implementation fails it, because `unit / scale` is not
    /// `unit`, and the assertion is exact rather than approximate because
    /// scaling by a power of two is exact. The answers are pinned separately by
    /// `the_recorded_slerp_vectors_come_out_bit_for_bit`.
    #[test]
    fn the_slerp_does_not_normalise_its_operands() {
        let first = [0.6f32, 0.8, 0.0, 0.0];
        let second = [0.0f32, 0.0, 0.6, 0.8];
        let t = 0.41f32;
        let unit = slerp(first, second, t);
        for scale in [1048576.0f32, 1.0 / 1048576.0] {
            let scaled = slerp(
                [
                    first[0] * scale,
                    first[1] * scale,
                    first[2] * scale,
                    first[3] * scale,
                ],
                [
                    second[0] * scale,
                    second[1] * scale,
                    second[2] * scale,
                    second[3] * scale,
                ],
                t,
            );
            for (got, want) in scaled.iter().zip(unit.iter()) {
                // Scaling by a power of two is exact, so the ratio is the scale
                // and the mantissas are the unit answer's.
                assert_eq!(
                    (f64::from(*got) / f64::from(scale)).to_bits(),
                    f64::from(*want).to_bits(),
                    "the answer moved with the scale"
                );
            }
        }
    }

    /// `FindTrack` 573-593: the `while (--altindx >= 0)` walk answers the first
    /// non-empty slot on the way down, and when every slot on the way down is
    /// empty or absent the **last assignment stands**, which is `skyTracks[0]`.
    #[test]
    fn find_track_keeps_the_last_assignment_when_no_slot_is_good() {
        let mut environment = ViewerEnvironment::new();
        // Altitudes 1000, 2000, 3000 and a query of 5000 puts altindx at 3, so
        // the walk visits slots 2, 1 and 0.
        environment.cycle.sky_tracks = [
            None,
            Some(Vec::new()),
            Some(vec![TrackEntry {
                time: 0.0,
                frame_name: "last".to_owned(),
            }]),
        ];
        assert_eq!(
            environment.find_track(5000.0).map(<[TrackEntry]>::len),
            Some(1),
            "slot 2 is good and the walk starts there"
        );

        environment.cycle.sky_tracks = [Some(Vec::new()), Some(Vec::new()), Some(Vec::new())];
        let track = environment.find_track(5000.0);
        assert!(track.is_some(), "the last assignment stands, even empty");
        assert_eq!(track.map(<[TrackEntry]>::len), Some(0));

        environment.cycle.sky_tracks = [None, None, None];
        assert!(
            environment.find_track(5000.0).is_none(),
            "every slot absent answers the pin's null"
        );

        // An altitude below Altitudes[0] answers skyTrack0 before either loop.
        environment.cycle.sky_track0 = vec![TrackEntry {
            time: -1.0,
            frame_name: "static".to_owned(),
        }];
        environment.cycle.sky_tracks = [None, None, None];
        assert_eq!(
            environment.find_track(500.0).map(<[TrackEntry]>::len),
            Some(1)
        );
    }

    /// `FindSkies` 602: a track whose first time is negative is the
    /// static-day-cycle shape, and answers one frame with `skyfrac` left at the
    /// caller's own `dayfrac`.
    #[test]
    fn find_skies_answers_one_frame_for_a_static_track() {
        let mut environment = ViewerEnvironment::new();
        environment.cycle.sky_frames = vec![("static".to_owned(), crate::sky::SkyData::default())];
        let track = [TrackEntry {
            time: -1.0,
            frame_name: "static".to_owned(),
        }];
        let skies = environment
            .find_skies(&track, 0.42)
            .expect("the frame is there");
        assert_eq!(
            skies.skyfrac.to_bits(),
            0x3ed7_0a3d,
            "0.42 is kept, not clamped"
        );
        assert_eq!(skies.sky1.name, "DefaultSky", "the pin's SkyData default");
        assert!(skies.sky2.is_none());

        // A frame the dictionary does not name answers nothing.
        let missing = [TrackEntry {
            time: -1.0,
            frame_name: "absent".to_owned(),
        }];
        assert!(environment.find_skies(&missing, 0.42).is_none());
        // An empty track would index `track[0]` at 604 and throw in the pin.
        assert!(environment.find_skies(&[], 0.42).is_none());
    }

    /// `FindSkies` 661-664: a day fraction below the first keyframe goes
    /// negative and comes back through `Utils.Clamp` as the minimum's `+0.0`,
    /// not a `-0.0`. That is the sign of a zero the row names.
    #[test]
    fn find_skies_clamps_a_day_fraction_below_the_first_keyframe_to_a_positive_zero() {
        let mut environment = ViewerEnvironment::new();
        let frame = crate::sky::SkyData::default();
        environment.cycle.sky_frames = vec![
            ("early".to_owned(), frame.clone()),
            ("late".to_owned(), frame),
        ];
        let track = [
            TrackEntry {
                time: 0.5,
                frame_name: "early".to_owned(),
            },
            TrackEntry {
                time: 0.75,
                frame_name: "late".to_owned(),
            },
        ];
        let skies = environment
            .find_skies(&track, 0.1)
            .expect("both frames resolve");
        assert_eq!(
            skies.skyfrac.to_bits(),
            0x0000_0000,
            "a negative blend is the minimum's +0.0, not -0.0"
        );
        assert!(skies.sky2.is_some());

        // Past the last keyframe the pin wraps: the second time becomes the
        // first frame's plus a whole day, so 0.9 between 0.5 and 0.75 blends
        // 0.15 of 0.75, which is 0.2.
        let wrapped = environment
            .find_skies(&track, 0.9)
            .expect("both frames resolve");
        // 0x3e4ccccb is the pin's own answer, recorded from the float arithmetic
        // at 661-664: 0.9 - 0.75 is 0.14999998, not 0.15, and the quotient is
        // 0.19999997 rather than the 0.2 a hand computation gives.
        assert_eq!(
            wrapped.skyfrac.to_bits(),
            0x3e4c_cccb,
            "the pin's wrap answer"
        );
        assert!(
            wrapped.sky2.is_some(),
            "the wrap names the first frame as the second"
        );

        // Inside the track the fraction is the plain ratio: 0.625 between 0.5
        // and 0.75 is half way, 0x3f000000.
        let inside = environment.find_skies(&track, 0.625).expect("both resolve");
        assert_eq!(inside.skyfrac.to_bits(), 0x3f00_0000, "0.5");

        // A day fraction of -0.0 falls below the first keyframe and takes the
        // wrap arm at `index == 0` — the last keyframe against the first plus a
        // day — so the quotient is (-0.0 - 0.75) / 0.75 = -1.0, and the clamp
        // answers the minimum's +0.0. This is the sign of a zero the row names,
        // and the only place in the geometry half where one can appear.
        let negative_zero = environment
            .find_skies(&track, -0.0)
            .expect("both frames resolve");
        assert_eq!(negative_zero.skyfrac.to_bits(), 0x0000_0000);
        assert!(!negative_zero.skyfrac.is_sign_negative());
    }

    /// The four blend-path arms the fixture's first two cases never reach, and
    /// the both-absent refusal, recorded by the oracle's third case: a cell
    /// whose tracks name frames the dictionary does not hold, and whose slot-2
    /// track spans exactly one day. The stand-in (a first frame the dictionary
    /// does not hold, answered by the second frame standing in), the
    /// second-frame-absent, the repeated-time (the wrap arm of a one-day track,
    /// where `second_frac` equals `firstFrac`) and the both-absent refusal are
    /// each recorded at least once; every raw arm keeps the caller's dayfrac —
    /// sign of a zero and values outside `[0, 1]` included — where the blend
    /// arm's clamp answers `+0.0` for `-0.0`; and the pin's own answer is the
    /// expected value in every row.
    ///
    /// The oracle labels each row with the arm the pin's branch structure took
    /// (`ViewerEnvironment.cs` 602-666) and cross-checks the label against the
    /// result it recorded, so a mislabelled row cannot be committed. The
    /// literals this test carried before came from a scratch probe that is not
    /// committed — the gap `docs/found/Q569b.md` records for the item's scratch
    /// harnesses — and the fixture now carries the same arms from the pin. The
    /// stand-in arm is recorded through the wrap branch; the pin's arm branch
    /// at 645-652 reads the same `firstFrac`/`secondFrac` whichever selection
    /// branch produced them, and the else branch's selection is recorded by the
    /// second-absent rows and the fixed case's blend rows.
    #[test]
    fn find_skies_missing_frame_arms_answer_the_pins_raw_dayfrac() {
        let dump = cell_fixture();
        let case = dump["cases"]
            .as_array()
            .expect("the cases")
            .iter()
            .find(|one| one["name"].as_str() == Some("missing-frames"))
            .expect("the missing-frames case");
        let environment = fixture_cell(case);
        let rows = case["geometry"].as_array().expect("the geometry rows");
        assert!(!rows.is_empty(), "the recording holds rows");
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut signed_zero = 0;
        for row in rows {
            let altitude = f32::from_bits(recorded(&row["altitude"], "an altitude"));
            let dayfrac = f32::from_bits(recorded(&row["dayfrac"], "a day fraction"));
            let arm = recorded_str(&row["arm"], "the arm label");
            *seen.entry(arm).or_insert(0) += 1;
            let track = environment.find_track(altitude);
            let skies = track.and_then(|entries| environment.find_skies(entries, dayfrac));
            match recorded_str(&row["find_skies"], "the FindSkies outcome") {
                "false" => assert!(
                    skies.is_none(),
                    "{arm}: the pin refused the row and the port must answer None"
                ),
                "true" => {
                    let skies = skies.unwrap_or_else(|| panic!("{arm}: FindSkies answered"));
                    assert_eq!(
                        skies.skyfrac.to_bits(),
                        recorded(&row["skyfrac"], "skyfrac"),
                        "{arm} at {altitude}, {dayfrac}: skyfrac"
                    );
                    assert_eq!(
                        skies.sky1.name,
                        recorded_str(&row["sky1"]["name"], "sky1"),
                        "{arm}: sky1"
                    );
                    match row["sky2"].is_null() {
                        true => assert!(skies.sky2.is_none(), "{arm}: sky2 is absent"),
                        false => {
                            let sky2 = skies
                                .sky2
                                .unwrap_or_else(|| panic!("{arm}: sky2 is present"));
                            assert_eq!(
                                sky2.name,
                                recorded_str(&row["sky2"]["name"], "sky2"),
                                "{arm}: sky2"
                            );
                        }
                    }
                    if arm == "blend" {
                        // The clamp arm answers the quotient, not the dayfrac;
                        // its recorded skyfrac is asserted above like any row's.
                        continue;
                    }
                    // Every raw arm keeps the caller's dayfrac unclamped, and
                    // `-0.0` keeps its sign: the blend arm answers the
                    // minimum's `+0.0` where these answer `-0.0`, which is the
                    // sign of a zero the row names.
                    assert_eq!(
                        skies.skyfrac.to_bits(),
                        dayfrac.to_bits(),
                        "{arm}: the raw dayfrac, unclamped"
                    );
                    if dayfrac.to_bits() == 0x8000_0000 {
                        signed_zero += 1;
                        assert!(skies.skyfrac.is_sign_negative(), "{arm}: -0.0");
                    }
                }
                other => panic!("{arm}: unrecorded FindSkies outcome {other}"),
            }
        }
        for arm in ["stand_in", "second_absent", "both_absent", "equal_times"] {
            assert!(
                seen.get(arm).copied().unwrap_or(0) > 0,
                "the recording reaches the {arm} arm"
            );
        }
        assert!(
            signed_zero >= 2,
            "the sign of a zero through the raw arms, {signed_zero} rows"
        );
    }

    /// A legacy WindLight array in the shape `ViewerEnvironment.ToWLOSD`
    /// writes: slot 0 the message and region map, slot 1 the sky track, slot 2
    /// the sky frames and slot 3 the water.
    ///
    /// Built from LLSD literals rather than from `SkyData::to_wlosd`, because a
    /// round trip through this crate's own writer proves nothing about the
    /// reader; the pin's own bytes come from the oracle fixture.
    fn windlight_array() -> Llsd {
        let mut body = Map::new();
        body.insert(
            "cloud_scale".to_owned(),
            Llsd::Array(vec![
                Llsd::Real(3.5),
                Llsd::Real(0.0),
                Llsd::Real(0.0),
                Llsd::Real(1.0),
            ]),
        );
        let mut frames = Map::new();
        frames.insert("Dawn".to_owned(), Llsd::Map(body));
        Llsd::Array(vec![
            Llsd::Undef,
            Llsd::Array(vec![
                Llsd::Array(vec![Llsd::Real(0.75), Llsd::String("Sunset".to_owned())]),
                Llsd::Array(vec![Llsd::Real(0.25), Llsd::String("Dawn".to_owned())]),
                // Not an array: 77's cast answers null and 78 skips it.
                Llsd::Real(0.5),
            ]),
            Llsd::Map(frames),
            Llsd::Map(Map::new()),
        ])
    }

    #[test]
    fn a_windlight_array_builds_the_cell_the_text_forms_then_reproduce() {
        let mut environment = ViewerEnvironment::new();
        environment
            .from_wlosd(&windlight_array())
            .expect("the array reads");

        // 111: the name is unconditional.
        assert_eq!(environment.cycle.name.as_deref(), Some("WLDaycycle"));
        // 75-84: the two array entries become keyframes, the sort at 84 puts
        // 0.25 ahead of 0.75, and the lone real is skipped at 77-78.
        assert_eq!(
            environment.cycle.sky_track0,
            vec![
                TrackEntry {
                    time: 0.25,
                    frame_name: "Dawn".to_owned()
                },
                TrackEntry {
                    time: 0.75,
                    frame_name: "Sunset".to_owned()
                },
            ]
        );
        // Slot 2 went through `SkyData::from_wlosd`, where `cloud_scale` is the
        // four-wide cast's first component (`ViewerSky.cs` 194-195).
        assert_eq!(environment.cycle.sky_frames.len(), 1);
        assert_eq!(environment.cycle.sky_frames[0].0, "Dawn");
        assert_eq!(environment.cycle.sky_frames[0].1.cloud_scale, 3.5);
        // 107-109: the water is stored whatever slot 3 held, under the name the
        // pin passes to `FromWLOSD` at 105.
        assert_eq!(environment.cycle.water_frames.len(), 1);
        assert_eq!(environment.cycle.water_frames[0].0, "WLWater");
        assert_eq!(
            environment.cycle.water_track,
            vec![TrackEntry {
                time: -1.0,
                frame_name: "WLWater".to_owned()
            }]
        );
        // `FromWLOSD` never touches the three altitude tracks.
        assert_eq!(environment.cycle.sky_tracks, [None, None, None]);
        // 111-121 never touch the cell's own scalars either.
        assert_eq!(environment.day_length, 14400);
        assert_eq!(environment.day_offset, 57600);
        assert_eq!(environment.flags, 0);
        assert_eq!(environment.version, 0);
        assert_eq!(environment.altitudes, [1000.0, 2000.0, 3000.0]);

        // The acceptance's round trip: `ToOSDString`, then `FromOSDString`,
        // then `ToOSDString` again.
        let once = environment.to_osd_string();
        let back = ViewerEnvironment::from_osd_string(&once).expect("the notation parses");
        assert_eq!(back.cycle.name.as_deref(), Some("WLDaycycle"));
        assert_eq!(back.cycle.sky_track0, environment.cycle.sky_track0);
        // The water track does NOT come back the same, and the pin loses it
        // too: 330-333, 343-346 and 360-363 each write `0f` for a keyframe
        // time below zero, so the `-1f` the static water keyframe carries at
        // 108 is stored as `r0` and reads back as `0`. `track_array` reproduces
        // the clamp and `negative_track_times_serialize_as_zero` pins it.
        // `docs/found/Q569b.md` records what it costs.
        assert_eq!(
            back.cycle.water_track,
            vec![TrackEntry {
                time: 0.0,
                frame_name: "WLWater".to_owned()
            }]
        );
        assert_eq!(back.cycle.sky_frames.len(), 1);
        assert_eq!(back.cycle.water_frames.len(), 1);
        assert_eq!(back.cycle.sky_frames[0].1.cloud_scale, 3.5);

        // The first re-parse is not a fixed point, and neither is the pin's.
        // `ViewerSky.cs` 335 reads the *second* element of `absorption_config`
        // into `abscoef_a` again, so `abscoef_a` comes back holding
        // `abscoef_b`'s value and `abscoef_b` keeps the one it had; `to_osd`
        // then writes that pair twice. `SkyData::from_osd` reproduces the
        // defect and names the line, and this is the first time the WindLight
        // path reaches it, because a cycle built by `FromWLOSD` carries the
        // field initialisers and nothing else.
        assert_eq!(
            back.cycle.sky_frames[0].1.abscoef_a, environment.cycle.sky_frames[0].1.abscoef_b,
            "335 reads the second element into abscoef_a"
        );
        let twice = back.to_osd_string();
        assert_ne!(twice, once, "the defect must show in the text");
        // From the second pass on it is a fixed point: both coefficients hold
        // the same value, so reading either element back changes nothing.
        let third = ViewerEnvironment::from_osd_string(&twice)
            .expect("the notation parses")
            .to_osd_string();
        assert_eq!(third, twice);
    }

    #[test]
    fn a_body_that_is_not_an_array_leaves_the_cell_alone() {
        let mut environment = ViewerEnvironment::from_osd_string(
            "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{},'tracks':[[],[],[],[],[]]},'day_length':i9001}",
        )
        .expect("the member parses");
        let before = environment.to_osd_string();
        // 114 tests the cast result, not the parameter, which is what ENV-1
        // (96-109) records. Measured: a map, a string and an integer all cast
        // to null, and the method does nothing but invalidate the caches at
        // 120.
        for body in [
            Llsd::Map(Map::new()),
            Llsd::String("text".to_owned()),
            Llsd::Integer(7),
            Llsd::Undef,
            Llsd::Boolean(true),
        ] {
            environment
                .from_wlosd(&body)
                .expect("a null cast is not a failure");
            assert_eq!(environment.to_osd_string(), before);
        }
        // A cell the array did replace stays replaced: the fresh cycle at 116
        // is assigned before the read at 117, so a later non-array body cannot
        // undo it.
        let mut replaced = ViewerEnvironment::new();
        replaced
            .from_wlosd(&windlight_array())
            .expect("the array reads");
        replaced
            .from_wlosd(&Llsd::Integer(7))
            .expect("the cast is null");
        assert_eq!(replaced.cycle.name.as_deref(), Some("WLDaycycle"));
    }

    #[test]
    fn a_short_track_entry_refuses_and_keeps_what_the_loop_reached() {
        let array = Llsd::Array(vec![
            Llsd::Undef,
            Llsd::Array(vec![
                Llsd::Array(vec![Llsd::Real(0.5), Llsd::String("A".to_owned())]),
                Llsd::Array(Vec::new()),
            ]),
            Llsd::Map(Map::new()),
            Llsd::Map(Map::new()),
        ]);
        let mut environment = ViewerEnvironment::new();
        let error = environment
            .from_wlosd(&array)
            .expect_err("80 indexes [0] and [1] with no count check");
        assert!(matches!(error, FrameError::ShortTrackEntry), "{error:?}");
        // The pin's throw leaves `Cycle` the fresh one holding the entries read
        // before it: the sort at 84 never ran, and 107-111 never ran either.
        assert_eq!(
            environment.cycle.sky_track0,
            vec![TrackEntry {
                time: 0.5,
                frame_name: "A".to_owned()
            }]
        );
        assert_eq!(environment.cycle.name, None);
        assert!(environment.cycle.water_frames.is_empty());
        assert!(environment.cycle.water_track.is_empty());
    }

    #[test]
    fn a_slot_of_another_shape_is_left_alone() {
        // 71, 88 and 102 each test `Count` before the index, and each slot's
        // `as` cast answers null for a shape it is not.
        let array = Llsd::Array(vec![
            Llsd::Undef,
            Llsd::Map(Map::new()),
            Llsd::Array(Vec::new()),
            Llsd::String("water".to_owned()),
        ]);
        let mut environment = ViewerEnvironment::new();
        environment
            .from_wlosd(&array)
            .expect("every slot is optional");
        assert!(environment.cycle.sky_track0.is_empty());
        assert!(environment.cycle.sky_frames.is_empty());
        assert_eq!(environment.cycle.water_frames.len(), 1);
        assert_eq!(environment.cycle.water_frames[0].0, "WLWater");
        assert_eq!(
            environment.cycle.water_track,
            vec![TrackEntry {
                time: -1.0,
                frame_name: "WLWater".to_owned()
            }]
        );
        assert_eq!(environment.cycle.name.as_deref(), Some("WLDaycycle"));

        // Two elements: all three `Count` tests fail, and the water is still
        // stored.
        let short = Llsd::Array(vec![
            Llsd::Undef,
            Llsd::Array(vec![Llsd::Array(vec![
                Llsd::Real(0.25),
                Llsd::String("Only".to_owned()),
            ])]),
        ]);
        let mut environment = ViewerEnvironment::new();
        environment.from_wlosd(&short).expect("a short array reads");
        assert_eq!(
            environment.cycle.sky_track0,
            vec![TrackEntry {
                time: 0.25,
                frame_name: "Only".to_owned()
            }]
        );
        assert!(environment.cycle.sky_frames.is_empty());
        assert_eq!(environment.cycle.water_frames.len(), 1);
    }

    #[test]
    fn a_sky_frame_body_that_is_not_a_map_refuses() {
        let mut frames = Map::new();
        frames.insert("Dawn".to_owned(), Llsd::Real(1.0));
        let array = Llsd::Array(vec![
            Llsd::Undef,
            Llsd::Array(Vec::new()),
            Llsd::Map(frames),
            Llsd::Map(Map::new()),
        ]);
        let mut environment = ViewerEnvironment::new();
        let error = environment
            .from_wlosd(&array)
            .expect_err("95 indexes the body the dictionary gave it");
        assert!(matches!(error, FrameError::NotAMap), "{error:?}");
        // The refusal lands inside slot 2, so the track read at 75-84 completed
        // and nothing after 95 ran.
        assert!(environment.cycle.sky_track0.is_empty());
        assert_eq!(environment.cycle.name, None);
        assert!(environment.cycle.water_frames.is_empty());
    }
    /// One element past the bound the cell's counts are checked against.
    ///
    /// The bound is 2,796,202 — `floor(16,777,215 / 6)`, the cheapest form the
    /// cell stores at six bytes an entry, a WindLight slot-1 `[0,0]` — because
    /// that keeps every byte-capped document under it, so a test at the real
    /// value has to build the value the bound exists for: a document with no
    /// byte count at all. The elements are forms the cell *stores*, because the
    /// check counts what would be stored and not what the document carries — a
    /// document dense in the elements the pin skips no longer reaches the
    /// bound, and
    /// `a_document_dense_in_the_elements_the_pin_skips_is_accepted` pins that;
    /// the cheapest stored form of all is pinned by
    /// `a_windlight_slot_dense_in_the_cheapest_stored_form_is_accepted`.
    fn past_the_bound() -> usize {
        MAX_CELL_ENTRIES + 1
    }

    /// A track-list element the pin stores: both keys, the cheapest form,
    /// `{'key_keyframe':r0,'key_name':''}` at 33 bytes, 34 with the array's
    /// separator.
    fn stored_keyframe() -> Osd {
        Osd::Map(vec![
            ("key_keyframe".to_owned(), Osd::Real(0.0)),
            ("key_name".to_owned(), Osd::String(String::new())),
        ])
    }

    fn over_long_list() -> Vec<Osd> {
        (0..past_the_bound()).map(|_| stored_keyframe()).collect()
    }

    /// A frames-map entry the pin stores: `type` `water`, the cheaper of the
    /// two frame structs. The keys are distinct because a repeated key keeps
    /// its place and adds no entry, so it cannot reach the bound.
    fn over_long_frames() -> Vec<(String, Osd)> {
        (0..past_the_bound())
            .map(|index| {
                (
                    format!("f{index}"),
                    Osd::Map(vec![("type".to_owned(), Osd::String("water".to_owned()))]),
                )
            })
            .collect()
    }

    /// A WindLight slot-1 entry the pin stores: an array of two elements, the
    /// form 80-81 builds a `TrackEntry` from.
    fn over_long_wl_track() -> Vec<Osd> {
        (0..past_the_bound())
            .map(|_| Osd::Array(vec![Osd::Real(0.5), Osd::String(String::new())]))
            .collect()
    }

    /// A `tracks` document whose element `hot` holds the over-long list. Slot 0
    /// is the water track, slot 1 `skyTrack0` and slots 2 to 4 the three
    /// altitude lists.
    fn tracks_document(hot: usize) -> Vec<(String, Osd)> {
        let mut slots: Vec<Osd> = (0..5).map(|_| Osd::Array(Vec::new())).collect();
        slots[hot] = Osd::Array(over_long_list());
        vec![("tracks".to_owned(), Osd::Array(slots))]
    }

    /// The bound this file admits and the bound `docs/LIMITS.md` and the
    /// readout state have to be the same number, so both ends are pinned here:
    /// the largest count admitted and the smallest refused, with the refusal
    /// reporting `MAX_CELL_ENTRIES` as its maximum. A comparison nudged either
    /// way — `<` or `<=` against `MAX_CELL_ENTRIES - 1` — moves one end off the
    /// number the row states, and one of the two assertions below fails.
    #[test]
    fn the_count_bound_admits_at_it_and_refuses_above() {
        let _limits = crate::parcels::limits_lock();
        let hits =
            || crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES, "refuse");
        let before = hits();
        assert!(
            admit_entries(
                MAX_CELL_ENTRIES,
                ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES
            ),
            "the bound itself is admitted"
        );
        assert_eq!(hits(), before, "the bound itself must not report");
        assert!(
            !admit_entries(
                past_the_bound(),
                ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES
            ),
            "one above the bound is refused"
        );
        assert_eq!(hits() - before, 1, "the refusal reports the id once");
    }

    /// The bound counts what the cell stores and checks before each push, so
    /// a list past the bound holds exactly the bound's worth of keyframes when
    /// the element past it is refused, and no other list is touched. The
    /// elements are the cheapest the pin stores, because a document dense in
    /// the elements it skips never reaches the bound —
    /// `a_document_dense_in_the_elements_the_pin_skips_is_accepted` pins that
    /// half, and this test the other.
    #[test]
    fn each_of_the_five_track_lists_is_refused_past_the_bound() {
        let _limits = crate::parcels::limits_lock();
        for hot in 0..5 {
            let before = crate::parcels::limit_hits(
                ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES,
                "refuse",
            );
            let mut cycle = DayCycle::new();
            assert!(
                cycle.apply_osd(&tracks_document(hot)).is_err(),
                "the list at slot {hot} is past the bound"
            );
            // Slots 0 and 1 push onto fields the cycle holds, so the bound's
            // worth is observable there. Slots 2 to 4 fill a local list the
            // refusal discards before the slot is assigned, so the slot stays
            // `None` and reads as zero. Either way nothing past the bound is
            // stored.
            let counts = [
                cycle.water_track.len(),
                cycle.sky_track0.len(),
                cycle.sky_tracks[0]
                    .as_deref()
                    .map_or(0, <[TrackEntry]>::len),
                cycle.sky_tracks[1]
                    .as_deref()
                    .map_or(0, <[TrackEntry]>::len),
                cycle.sky_tracks[2]
                    .as_deref()
                    .map_or(0, <[TrackEntry]>::len),
            ];
            for (index, count) in counts.iter().enumerate() {
                if index == hot && index < 2 {
                    assert_eq!(
                        *count, MAX_CELL_ENTRIES,
                        "slot {index} stored exactly the bound's worth"
                    );
                } else {
                    assert_eq!(*count, 0, "slot {index} stored nothing");
                }
            }
            assert_eq!(
                crate::parcels::limit_hits(
                    ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES,
                    "refuse"
                ) - before,
                1,
                "the list at slot {hot} reports the id once"
            );
        }
    }

    #[test]
    fn the_windlight_track_and_frames_are_refused_past_the_bound() {
        let _limits = crate::parcels::limits_lock();
        let before =
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES, "refuse");
        let mut cycle = DayCycle::new();
        // Slot 1 stores every entry that casts to an array (77-81), so the hot
        // list is past_the_bound() two-element arrays.
        let array = vec![
            Osd::Undef,
            Osd::Array(over_long_wl_track()),
            Osd::Map(Vec::new()),
            Osd::Map(Vec::new()),
        ];
        let error = cycle
            .apply_wlosd(&array)
            .expect_err("slot 1 is past the bound");
        assert!(
            matches!(
                error,
                FrameError::TooManyEntries {
                    observed,
                    maximum,
                    ..
                } if observed == MAX_CELL_ENTRIES as u64 + 1 && maximum == MAX_CELL_ENTRIES as u64
            ),
            "{error:?}"
        );
        assert_eq!(
            cycle.sky_track0.len(),
            MAX_CELL_ENTRIES,
            "slot 1 stored exactly the bound's worth"
        );
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES, "refuse")
                - before,
            1,
            "slot 1 reports the id once"
        );

        let before =
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_FRAME_ENTRIES, "refuse");
        let mut cycle = DayCycle::new();
        // Slot 2 stores every entry of the map (90-98), so the hot map is
        // past_the_bound() entries the pin stores.
        let array = vec![
            Osd::Undef,
            Osd::Array(Vec::new()),
            Osd::Map(over_long_frames()),
            Osd::Map(Vec::new()),
        ];
        let error = cycle
            .apply_wlosd(&array)
            .expect_err("slot 2 is past the bound");
        assert!(
            matches!(
                error,
                FrameError::TooManyEntries {
                    observed,
                    maximum,
                    ..
                } if observed == MAX_CELL_ENTRIES as u64 + 1 && maximum == MAX_CELL_ENTRIES as u64
            ),
            "{error:?}"
        );
        assert_eq!(
            cycle.sky_frames.len(),
            MAX_CELL_ENTRIES,
            "slot 2 stored exactly the bound's worth"
        );
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_FRAME_ENTRIES, "refuse")
                - before,
            1,
            "slot 2 reports the id once"
        );
    }

    /// The acceptance half of the bound's history: the WindLight sky track at
    /// the bound's own worth, dense in the cheapest form the cell stores.
    ///
    /// `ViewerDaycycle.cs` 75-83 stores every element of slot 1 that casts to
    /// an array, with no counter and no cap, and the cheapest such element is
    /// a two-element array of bare booleans — `[0,0]` is 5 bytes, 6 with the
    /// array's separator, because the notation reads a bare `0` or `1` as a
    /// boolean and `AsString` answers `"0"` or `"1"` for one (measured against
    /// OpenMetaverse 1.2.9 and the pin's framework; `docs/found/Q569b.md`
    /// records the rows). A 16,777,215-byte body dense in that form holds at
    /// most `floor(16,777,215 / 6)` = 2,796,202 stored entries, so the bound
    /// has to admit them. The count below is that number as a literal, not
    /// `MAX_CELL_ENTRIES`: a test derived from the constant it checks cannot
    /// fail when the constant moves, and this one exists to fail at the old
    /// bound — 1,048,576, which refused the 1,048,577th entry the pin was
    /// measured storing without blinking. The refusal half is
    /// `the_windlight_track_and_frames_are_refused_past_the_bound`.
    #[test]
    fn a_windlight_slot_dense_in_the_cheapest_stored_form_is_accepted() {
        const BOUND_WORTH: usize = 2_796_202; // floor(16,777,215 / 6)
        let _limits = crate::parcels::limits_lock();
        let before =
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES, "refuse");
        let entries: Vec<Osd> = (0..BOUND_WORTH)
            .map(|_| Osd::Array(vec![Osd::Bool(false), Osd::Bool(false)]))
            .collect();
        let array = vec![
            Osd::Undef,
            Osd::Array(entries),
            Osd::Map(Vec::new()),
            Osd::Map(Vec::new()),
        ];
        let mut cycle = DayCycle::new();
        cycle
            .apply_wlosd(&array)
            .expect("the pin stores every element of slot 1 that casts to an array");
        assert_eq!(
            cycle.sky_track0.len(),
            BOUND_WORTH,
            "the bound's worth is stored"
        );
        assert_eq!(cycle.sky_track0.len(), MAX_CELL_ENTRIES, "and is the bound");
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES, "refuse")
                - before,
            0,
            "nothing was refused"
        );
        // The stored entry is the pin's conversion of the form: `AsReal` of the
        // boolean is its number and `AsString` of it is `"0"` (80).
        assert_eq!(cycle.sky_track0[0].time, 0.0);
        assert_eq!(cycle.sky_track0[0].frame_name, "0");
    }

    /// The frames bound fires on what the cell would store: the check is per
    /// entry and before its frame struct is built, so the dictionary holds
    /// exactly the bound's worth when the entry past it is refused, and the
    /// refusal reports the id once. The entries are water-typed, the cheaper
    /// of the two frame structs, and distinct-keyed, because a repeated key
    /// keeps its place and adds no entry.
    #[test]
    fn the_frame_dictionary_is_refused_at_the_bound_and_stores_exactly_the_bound() {
        let _limits = crate::parcels::limits_lock();
        let before =
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_FRAME_ENTRIES, "refuse");
        let mut cycle = DayCycle::new();
        let document = vec![("frames".to_owned(), Osd::Map(over_long_frames()))];
        assert!(
            cycle.apply_osd(&document).is_err(),
            "the frames dictionary is past the bound"
        );
        // The entry past [`MAX_CELL_ENTRIES`] is the refusal: the bound's worth
        // of water frames was built and stored before it, and it built nothing.
        // The comment named 1,048,577 while the bound was that, and went stale
        // when the bound moved to the cheapest stored form; it names the
        // constant now so it cannot.
        assert_eq!(
            cycle.water_frames.len(),
            MAX_CELL_ENTRIES,
            "the bound's worth is stored"
        );
        assert!(cycle.sky_frames.is_empty(), "no sky frame was built");
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_FRAME_ENTRIES, "refuse")
                - before,
            1,
            "the frames dictionary reports the id once"
        );
    }

    /// A `tracks` document whose element `hot` holds `past_the_bound()` empty
    /// maps — `{}`, the cheapest element a notation document carries in a track
    /// list (2 bytes, 3 with the array's separator) and one the pin skips for
    /// want of `key_name` at `ViewerDaycycle.cs` 239 and 241, storing nothing.
    fn skipped_tracks_document(hot: usize) -> Vec<(String, Osd)> {
        let mut slots: Vec<Osd> = (0..5).map(|_| Osd::Array(Vec::new())).collect();
        slots[hot] = Osd::Array(
            (0..past_the_bound())
                .map(|_| Osd::Map(Vec::new()))
                .collect(),
        );
        vec![("tracks".to_owned(), Osd::Array(slots))]
    }

    /// The pin skips every element it does not store and accepts the document:
    /// a track-list element is stored only when it carries both `key_keyframe`
    /// and `key_name` (`ViewerDaycycle.cs` 239, 241), a frames entry only when
    /// its `type` reads `water` or `sky` (203-219), and a WindLight sky-track
    /// entry only when it casts to an array (77-78). A document dense in the
    /// skipped form therefore parses, stores nothing and is accepted — so the
    /// bound counts what the cell stores and refuses none of them. The counts
    /// the documents carry are past the bound — 2,796,203 elements apiece,
    /// where 16,777,215 bytes hold at most 5,592,405 `{}` elements — and the
    /// frames map is past the byte cap itself at 7 bytes an entry, which is the
    /// point: the bound exists for documents with no byte count at all, so
    /// these are worth building at the real value and not at a scaled one, and
    /// a document-count check reintroduced would fail here.
    #[test]
    fn a_document_dense_in_the_elements_the_pin_skips_is_accepted() {
        let _limits = crate::parcels::limits_lock();
        let tracks_before =
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES, "refuse");
        let frames_before =
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_FRAME_ENTRIES, "refuse");

        // The five track lists, each dense in empty-map elements. The pin
        // assigns an altitude slot's list before filling it (282), so a slot
        // whose every element is skipped holds an empty list, not a null; the
        // two field lists simply stay empty.
        for hot in 0..5 {
            let mut cycle = DayCycle::new();
            let document = skipped_tracks_document(hot);
            assert!(
                cycle.apply_osd(&document).is_ok(),
                "slot {hot}: the pin parses a list dense in skipped elements and accepts it"
            );
            assert!(
                cycle.water_track.is_empty(),
                "slot {hot} stored no water keyframe"
            );
            assert!(
                cycle.sky_track0.is_empty(),
                "slot {hot} stored no sky keyframe"
            );
            assert!(
                cycle
                    .sky_tracks
                    .iter()
                    .all(|slot| slot.as_deref().is_none_or(<[TrackEntry]>::is_empty)),
                "slot {hot} stored no altitude keyframe"
            );
            if hot >= 2 {
                assert!(
                    cycle.sky_tracks[hot - 2]
                        .as_deref()
                        .is_some_and(<[TrackEntry]>::is_empty),
                    "slot {hot} holds the empty list 282 assigns"
                );
            }
        }

        // The frames map, dense in entries with no `type` and in entries whose
        // type the pin does not know. Neither form is stored (203-219), so
        // neither dictionary grows and the bound is never reached.
        let mut cycle = DayCycle::new();
        let frames: Vec<(String, Osd)> = (0..past_the_bound())
            .map(|index| {
                let value = if index % 2 == 0 {
                    Osd::Map(Vec::new())
                } else {
                    Osd::Map(vec![("type".to_owned(), Osd::String("ground".to_owned()))])
                };
                (format!("f{index}"), value)
            })
            .collect();
        let document = vec![("frames".to_owned(), Osd::Map(frames))];
        assert!(
            cycle.apply_osd(&document).is_ok(),
            "the pin parses a frames map dense in skipped entries and accepts it"
        );
        assert!(cycle.sky_frames.is_empty(), "no sky frame was built");
        assert!(cycle.water_frames.is_empty(), "no water frame was built");

        // The WindLight sky-track slot, dense in entries that are not arrays:
        // 77-78's cast answers null for each and the loop skips it.
        let mut cycle = DayCycle::new();
        let array = vec![
            Osd::Undef,
            Osd::Array((0..past_the_bound()).map(|_| Osd::Real(0.5)).collect()),
            Osd::Map(Vec::new()),
            Osd::Map(Vec::new()),
        ];
        assert!(
            cycle.apply_wlosd(&array).is_ok(),
            "the pin skips every non-array entry of slot 1 and accepts the array"
        );
        assert!(cycle.sky_track0.is_empty(), "slot 1 stored no keyframe");

        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_TRACK_ENTRIES, "refuse")
                - tracks_before,
            0,
            "no skipped element reports the track bound"
        );
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_FRAME_ENTRIES, "refuse")
                - frames_before,
            0,
            "no skipped entry reports the frame bound"
        );
    }

    #[test]
    fn a_fourth_altitude_is_read_as_the_pin_reads_it_and_reports() {
        let _limits = crate::parcels::limits_lock();
        let before =
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_ALTITUDES, "truncate");
        let mut environment = ViewerEnvironment::new();
        let body = Osd::Map(vec![(
            "track_altitudes".to_owned(),
            Osd::Array(vec![
                Osd::Real(3300.0),
                Osd::Real(1100.0),
                Osd::Real(2200.0),
                Osd::Real(4400.0),
            ]),
        )]);
        environment.apply_osd(&body).expect("the document reads");
        // 356-364 copies three and 370-388 sorts them, so the fourth is
        // dropped and the answer is the pin's. Only the report is new.
        assert_eq!(
            environment.altitudes,
            [1100.0, 2200.0, 3300.0],
            "the fourth altitude is dropped and the three sorted"
        );
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_ALTITUDES, "truncate")
                - before,
            1,
            "the truncation reports the id once"
        );
        // Three is the bound, so a document that carries exactly three does
        // not report.
        let before =
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_ALTITUDES, "truncate");
        let mut environment = ViewerEnvironment::new();
        let body = Osd::Map(vec![(
            "track_altitudes".to_owned(),
            Osd::Array(vec![
                Osd::Real(3300.0),
                Osd::Real(1100.0),
                Osd::Real(2200.0),
            ]),
        )]);
        environment.apply_osd(&body).expect("the document reads");
        assert_eq!(
            environment.altitudes,
            [1100.0, 2200.0, 3300.0],
            "three altitudes read the same"
        );
        assert_eq!(
            crate::parcels::limit_hits(ferroan_diag::REGION_ENVIRONMENT_ALTITUDES, "truncate"),
            before,
            "three altitudes do not report"
        );
    }
    /// The Pin10 recording of the cell's own observations, written by
    /// `cargo xtask regionstore environment-cell` from
    /// `tools/regionstore-oracle/Program.cs`'s `EnvironmentCell`.
    ///
    /// A second fixture beside `fixtures/regionstore/environment-apply.json`,
    /// which stays at Pin9 because `stored_environment_matches_the_pin9_apply_fixture`
    /// in `environment.rs` asserts that pin and a Pin10 regeneration would fail
    /// the DONE tests in that file. The row records that disposition and asks
    /// the manager only whether the Pin9 file eventually moves.
    fn cell_fixture() -> serde_json::Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/regionstore/environment-cell.json");
        let text = std::fs::read_to_string(&path).expect("the fixture reads");
        serde_json::from_str(&text).expect("the fixture parses")
    }

    /// One recorded float as eight hex digits, the form the oracle writes.
    fn bits(value: f32) -> String {
        format!("{:08x}", value.to_bits())
    }

    /// A recorded float's bits, or a panic naming the field.
    fn recorded(value: &serde_json::Value, what: &str) -> u32 {
        let text = value
            .as_str()
            .unwrap_or_else(|| panic!("{what} is not a string"));
        u32::from_str_radix(text, 16).unwrap_or_else(|error| panic!("{what} is not hex: {error}"))
    }

    /// A run of floats as its bits, in the order the oracle writes them.
    fn bits_run<const N: usize>(values: [f32; N]) -> Vec<u32> {
        values.iter().map(|part| part.to_bits()).collect()
    }

    /// A recorded run of floats as bits.
    fn recorded_run(value: &serde_json::Value, what: &str) -> Vec<u32> {
        value
            .as_array()
            .unwrap_or_else(|| panic!("{what} is not an array"))
            .iter()
            .enumerate()
            .map(|(index, one)| recorded(one, &format!("{what}[{index}]")))
            .collect()
    }

    /// A recorded `[f32; 3]`, the two direction forms `getPositions` returns.
    fn recorded_vec3(value: &serde_json::Value, what: &str) -> [f32; 3] {
        let parts = recorded_run(value, what);
        assert_eq!(parts.len(), 3, "{what} holds three floats");
        [
            f32::from_bits(parts[0]),
            f32::from_bits(parts[1]),
            f32::from_bits(parts[2]),
        ]
    }

    /// A recorded `[f32; 4]`, the two rotation forms `getPositions` returns.
    fn recorded_vec4(value: &serde_json::Value, what: &str) -> [f32; 4] {
        let parts = recorded_run(value, what);
        assert_eq!(parts.len(), 4, "{what} holds four floats");
        [
            f32::from_bits(parts[0]),
            f32::from_bits(parts[1]),
            f32::from_bits(parts[2]),
            f32::from_bits(parts[3]),
        ]
    }

    /// The five track lists in `ToOSD`'s order: water, skyTrack0, then the
    /// three altitude slots. `DayCycle` holds the slots as `Option`s, so a slot
    /// the pin left null reads as an empty list here and the oracle's
    /// `CellTrackList` records it the same way; the `find_track` rows' `null`
    /// flag is what tells a null slot from an empty one.
    fn five_tracks(cycle: &DayCycle) -> [Vec<TrackEntry>; 5] {
        [
            cycle.water_track.clone(),
            cycle.sky_track0.clone(),
            cycle.sky_tracks[0].clone().unwrap_or_default(),
            cycle.sky_tracks[1].clone().unwrap_or_default(),
            cycle.sky_tracks[2].clone().unwrap_or_default(),
        ]
    }

    /// One recorded run of five tracks against the five a cell holds.
    fn assert_tracks(want: &[serde_json::Value], held: &[Vec<TrackEntry>], name: &str, what: &str) {
        assert_eq!(want.len(), 5, "{name} {what}: five tracks");
        for (index, one) in want.iter().enumerate() {
            let want = one
                .as_array()
                .unwrap_or_else(|| panic!("{name} {what}: track {index}"));
            let held = &held[index];
            assert_eq!(held.len(), want.len(), "{name} {what}: track {index}");
            for (entry, keyframe) in held.iter().zip(want) {
                assert_eq!(
                    bits(entry.time),
                    recorded_str(&keyframe["time"], "a keyframe time"),
                    "{name} {what}: track {index} time"
                );
                assert_eq!(
                    entry.frame_name,
                    recorded_str(&keyframe["name"], "a keyframe name"),
                    "{name} {what}: track {index} name"
                );
            }
        }
    }

    fn recorded_str<'a>(value: &'a serde_json::Value, what: &str) -> &'a str {
        value
            .as_str()
            .unwrap_or_else(|| panic!("{what} is not a string"))
    }

    /// Build the cell the recording describes. The `fixed` and `missing-frames`
    /// cases go through `FromOSDString`, which is the shape a stored cell
    /// arrives in; the `windlight` case goes through `FromWLOSD`, which is the
    /// only way a cell carries a legacy array's shape.
    fn fixture_cell(case: &serde_json::Value) -> ViewerEnvironment {
        let name = recorded_str(&case["name"], "the case name");
        let input = recorded_str(&case["input"], "the recorded input");
        if name == "windlight" {
            let body =
                ferroan_llsd::from_notation(input.as_bytes()).expect("the recorded array parses");
            let mut environment = ViewerEnvironment::new();
            environment
                .from_wlosd(&body)
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            environment
        } else {
            ViewerEnvironment::from_osd_string(input)
                .unwrap_or_else(|| panic!("{name}: the recorded document parses"))
        }
    }

    #[test]
    fn the_cell_is_the_bytes_the_pin_wrote() {
        let dump = cell_fixture();
        let pin = recorded_str(&dump["pin"], "the fixture pin");
        assert!(pin.starts_with("7dbaf74dd6"), "the fixture is at {pin}");
        let cases = dump["cases"].as_array().expect("the cases");
        assert_eq!(cases.len(), 5, "the four observation cases and the refusal");

        for case in cases {
            let name = recorded_str(&case["name"], "the case name");
            if name == "orphan-water" {
                // The refusal case carries no observations: the pin cannot
                // serialize this cell, so there is no text to compare. The
                // dedicated test below consumes it.
                continue;
            }
            let environment = fixture_cell(case);
            let want = recorded_str(&case["text"], "the recorded text");

            // The acceptance clause, first half: `ToOSDString` of the cell is
            // byte-identical to the pin's, for the fixed environment, the
            // missing-frames cell, the generic-frame cell and the WindLight array
            // alike.
            let text = environment.to_osd_string();
            assert_eq!(text, want, "{name}: ToOSDString");

            // Then `FromOSDString` and `ToOSDString` again. The recording says
            // the two texts differ for all four observation cases, and the reason
            // is the pin's:
            // `ViewerSky.cs` 335 reads the second element of `absorption_config`
            // into `abscoef_a` again, so a cell carrying sky frames is not a
            // fixed point of its own text form. The test asserts the recorded
            // answer, not a stability the pin does not have.
            let back = ViewerEnvironment::from_osd_string(&text)
                .unwrap_or_else(|| panic!("{name}: the recorded text parses back"));
            let twice = back.to_osd_string();
            assert_eq!(
                twice,
                recorded_str(&case["round_trip_text"], "the round trip"),
                "{name}: FromOSDString then ToOSDString"
            );
            assert_eq!(
                case["stable"].as_bool(),
                Some(twice == text),
                "{name}: the stability flag"
            );
            assert!(!case["stable"].as_bool().expect("a flag"), "{name}");

            // The scalars, which `FromWLOSD` leaves at the fresh defaults and
            // `FromOSD` reads from the document.
            assert_eq!(
                environment.version,
                case["version"].as_i64().expect("version") as i32
            );
            assert_eq!(
                environment.day_length,
                case["day_length"].as_i64().expect("day_length") as i32
            );
            assert_eq!(
                environment.day_offset,
                case["day_offset"].as_i64().expect("day_offset") as i32
            );
            assert_eq!(
                environment.flags,
                case["flags"].as_i64().expect("flags") as i32
            );
            assert_eq!(
                bits_run(environment.altitudes),
                recorded_run(&case["altitudes"], "the altitudes"),
                "{name}: the altitudes, sorted by SortAltitudes"
            );
            assert_eq!(
                environment.cycle.name.as_deref(),
                Some(recorded_str(&case["cycle_name"], "the cycle name")),
                "{name}: the cycle name"
            );
            let frames: Vec<&str> = case["frames"]
                .as_array()
                .expect("the frame names")
                .iter()
                .map(|one| recorded_str(one, "a frame name"))
                .collect();
            let held: Vec<&str> = environment
                .cycle
                .water_frames
                .iter()
                .map(|(key, _)| key.as_str())
                .chain(
                    environment
                        .cycle
                        .sky_frames
                        .iter()
                        .map(|(key, _)| key.as_str()),
                )
                .collect();
            assert_eq!(held, frames, "{name}: the frames, water first then sky");

            // The five tracks the cell holds, in the order `ToOSD` writes them
            // and in the order `CompareTrackEntries` left each one. The two
            // recorded lists differ exactly where 330-333, 343-346 and 360-363
            // write `0f` for a keyframe time below zero: the windlight case's
            // water marker is `-1f` in the field, because 108 builds it that
            // way, and `0f` once the cell has been through its own text form.
            // Comparing both lists is what makes that clamp observable rather
            // than assumed.
            assert_tracks(
                case["field_tracks"].as_array().expect("the field tracks"),
                &five_tracks(&environment.cycle),
                name,
                "the cell's fields",
            );
            assert_tracks(
                case["tracks"].as_array().expect("the written tracks"),
                &five_tracks(&back.cycle),
                name,
                "FromOSDString of ToOSDString",
            );
        }
    }

    #[test]
    fn find_track_answers_the_track_the_pin_answers() {
        let dump = cell_fixture();
        for case in dump["cases"].as_array().expect("the cases") {
            let name = recorded_str(&case["name"], "the case name");
            if name == "orphan-water" {
                // The refusal case carries no observations: the pin cannot
                // serialize this cell, so the recording holds none.
                continue;
            }
            let environment = fixture_cell(case);
            let want = case["find_track"].as_array().expect("the find_track rows");
            assert!(!want.is_empty(), "{name}: the recording holds rows");
            for row in want {
                let altitude = f32::from_bits(recorded(&row["altitude"], "an altitude"));
                let got = environment.find_track(altitude);
                // `null` and empty are different answers: 677-678 refuses a
                // null track and `FindSkies` 602 dereferences an empty one, so
                // a port that folds the two cannot tell them apart.
                assert_eq!(
                    got.is_some(),
                    !row["null"].as_bool().expect("the null flag"),
                    "{name} at {altitude}: FindTrack"
                );
                let got = got.unwrap_or(&[]);
                let want_track = row["track"].as_array().expect("the track");
                assert_eq!(
                    got.len(),
                    want_track.len(),
                    "{name} at {altitude}: the count"
                );
                for (entry, one) in got.iter().zip(want_track) {
                    assert_eq!(
                        bits(entry.time),
                        recorded_str(&one["time"], "a keyframe time"),
                        "{name} at {altitude}: the time"
                    );
                    assert_eq!(
                        entry.frame_name,
                        recorded_str(&one["name"], "a keyframe name"),
                        "{name} at {altitude}: the name"
                    );
                }
            }
        }
    }

    #[test]
    fn the_sun_and_moon_are_the_pins_bit_for_bit() {
        let dump = cell_fixture();
        let mut rows = 0;
        let mut refused = 0;
        let mut thrown = 0;
        for case in dump["cases"].as_array().expect("the cases") {
            let name = recorded_str(&case["name"], "the case name");
            if name == "orphan-water" {
                // The refusal case carries no observations: the pin cannot
                // serialize this cell, so the recording holds none.
                continue;
            }
            let environment = fixture_cell(case);
            let want = case["geometry"].as_array().expect("the geometry rows");
            assert!(!want.is_empty(), "{name}: the recording holds rows");
            for row in want {
                let altitude = f32::from_bits(recorded(&row["altitude"], "an altitude"));
                let dayfrac = f32::from_bits(recorded(&row["dayfrac"], "a day fraction"));
                rows += 1;

                // `FindSkies` 602 indexes `track[0]` with no count check, so a
                // null or empty track throws there. The recording names the
                // exception and the port answers `None`.
                let track = environment.find_track(altitude);
                let outcome = recorded_str(&row["find_skies"], "the FindSkies outcome");
                let skies = track.and_then(|entries| environment.find_skies(entries, dayfrac));
                match outcome {
                    "threw:NullReferenceException" => {
                        thrown += 1;
                        assert!(
                            track.is_none() || track.is_some_and(<[TrackEntry]>::is_empty),
                            "{name} at {altitude}, {dayfrac}: the pin threw on a track the port holds"
                        );
                        assert!(skies.is_none(), "{name}: a refused FindSkies answers None");
                    }
                    "false" => {
                        // The both-absent refusal, 647-648: neither frame the
                        // track names is in the dictionary, and the pin
                        // answers `false` with `sky1` and `sky2` left null.
                        assert!(
                            skies.is_none(),
                            "{name} at {altitude}, {dayfrac}: the pin refused and the port must answer None"
                        );
                    }
                    "true" => {
                        let skies = skies.unwrap_or_else(|| {
                            panic!("{name} at {altitude}, {dayfrac}: FindSkies answered")
                        });
                        assert_eq!(
                            skies.skyfrac.to_bits(),
                            recorded(&row["skyfrac"], "skyfrac"),
                            "{name} at {altitude}, {dayfrac}: skyfrac"
                        );
                        assert_eq!(
                            skies.sky1.name,
                            recorded_str(&row["sky1"]["name"], "sky1"),
                            "{name}: sky1"
                        );
                        assert_eq!(
                            bits_run(skies.sky1.sun_rotation),
                            recorded_run(&row["sky1"]["sun_rotation"], "sky1 sun_rotation"),
                            "{name}: sky1 sun_rotation"
                        );
                        match row["sky2"].is_null() {
                            true => assert!(skies.sky2.is_none(), "{name}: sky2 is absent"),
                            false => {
                                let sky2 = skies
                                    .sky2
                                    .unwrap_or_else(|| panic!("{name}: sky2 is present"));
                                assert_eq!(
                                    sky2.name,
                                    recorded_str(&row["sky2"]["name"], "sky2"),
                                    "{name}: sky2"
                                );
                            }
                        }
                    }
                    other => panic!("{name}: unrecorded FindSkies outcome {other}"),
                }

                // `getPositions` 668-674 presets the four outs and 677-678
                // refuses before touching them, so a refused row records
                // `Vector3.Zero` and `Quaternion.Identity` rather than nothing.
                let positions = environment.get_positions(altitude, dayfrac);
                let answered = row["positions"].as_bool().expect("positions");
                assert_eq!(
                    positions.is_some(),
                    answered,
                    "{name} at {altitude}, {dayfrac}"
                );
                if !answered {
                    refused += 1;
                    for key in ["sundir", "moondir"] {
                        assert!(
                            recorded_run(&row[key], key).iter().all(|part| *part == 0),
                            "{name}: the refused {key} is Vector3.Zero"
                        );
                    }
                    for key in ["sunrot", "moonrot"] {
                        assert_eq!(
                            recorded_run(&row[key], key),
                            vec![0, 0, 0, 0x3f80_0000],
                            "{name}: the refused {key} is Quaternion.Identity"
                        );
                    }
                    continue;
                }
                let positions = positions.expect("the row answered");
                for (key, got) in [
                    ("sundir", positions.sun_dir),
                    ("moondir", positions.moon_dir),
                ] {
                    assert_eq!(
                        bits_run(got),
                        recorded_run(&row[key], key),
                        "{name} at {altitude}, {dayfrac}: {key}"
                    );
                }
                for (key, got) in [
                    ("sunrot", positions.sun_rot),
                    ("moonrot", positions.moon_rot),
                ] {
                    assert_eq!(
                        bits_run(got),
                        recorded_run(&row[key], key),
                        "{name} at {altitude}, {dayfrac}: {key}"
                    );
                }
                // The four narrow forms answer the same four values, and
                // 700-785 is where a port can drop one of them.
                assert_eq!(
                    environment.get_positions_sundir(altitude, dayfrac),
                    Some(positions.sun_dir)
                );
                assert_eq!(
                    environment.get_positions_sunrot(altitude, dayfrac),
                    Some(positions.sun_rot)
                );
                assert_eq!(
                    environment.get_positions_moondir(altitude, dayfrac),
                    Some(positions.moon_dir)
                );
                assert_eq!(
                    environment.get_positions_moonrot(altitude, dayfrac),
                    Some(positions.moon_rot)
                );
                for (key, got, want) in [
                    (
                        "narrow_sundir",
                        environment.get_positions_sundir(altitude, dayfrac),
                        recorded_vec3(&row["narrow_sundir"], "narrow_sundir"),
                    ),
                    (
                        "narrow_moondir",
                        environment.get_positions_moondir(altitude, dayfrac),
                        recorded_vec3(&row["narrow_moondir"], "narrow_moondir"),
                    ),
                ] {
                    assert_eq!(got, Some(want), "{name} at {altitude}, {dayfrac}: {key}");
                }
                for (key, got, want) in [
                    (
                        "narrow_sunrot",
                        environment.get_positions_sunrot(altitude, dayfrac),
                        recorded_vec4(&row["narrow_sunrot"], "narrow_sunrot"),
                    ),
                    (
                        "narrow_moonrot",
                        environment.get_positions_moonrot(altitude, dayfrac),
                        recorded_vec4(&row["narrow_moonrot"], "narrow_moonrot"),
                    ),
                ] {
                    assert_eq!(got, Some(want), "{name} at {altitude}, {dayfrac}: {key}");
                }
            }
        }
        // Each case sweeps four query altitudes against four day fractions,
        // and the recording holds every combination of the two.
        assert!(rows >= 48, "only {rows} geometry rows recorded");
        assert!(refused > 0, "no refused row recorded");
        assert!(thrown > 0, "no FindSkies throw recorded");
    }

    #[test]
    fn the_windlight_array_round_trips_through_to_wlosd() {
        let dump = cell_fixture();
        let case = dump["cases"]
            .as_array()
            .expect("the cases")
            .iter()
            .find(|one| one["name"].as_str() == Some("windlight"))
            .expect("the windlight case");
        let environment = fixture_cell(case);
        let message =
            uuid::Uuid::parse_str("22222222-2222-2222-2222-222222222222").expect("a uuid");
        let region = uuid::Uuid::parse_str("11111111-1111-1111-1111-111111111111").expect("a uuid");
        // `ToCapWLBytes` 494-511 serializes this and caches it, so the bytes
        // are what a viewer is sent.
        assert_eq!(
            ferroan_llsd::to_notation_full(
                &environment
                    .to_wlosd(message, region)
                    .expect("the recorded case pairs its water track with a frame")
            ),
            recorded_str(&case["wlosd_text"], "the recorded array"),
            "the WindLight array"
        );
    }

    /// The two arms of slot 3 the fixture's windlight case does not reach.
    ///
    /// The recorded case has a water track whose first entry names a frame the
    /// dictionary holds, so it exercises the first arm only. `ViewerDaycycle.cs`
    /// 129-137 has three outcomes and `ViewerEnvironment.cs` 125 builds the
    /// array as `new() { null, null, null, null }`, so the other two are an
    /// empty track, which writes the empty map 136 assigns, and a non-empty
    /// track naming a frame the dictionary lacks, which leaves a C# `null` in
    /// the slot for every serializer to throw on. The fixture's orphan-water
    /// case records that refusal from the pin, and the test after this one
    /// replays it.
    #[test]
    fn a_water_track_naming_a_missing_frame_refuses_and_an_empty_one_writes_a_map() {
        let message =
            uuid::Uuid::parse_str("22222222-2222-2222-2222-222222222222").expect("a uuid");
        let region = uuid::Uuid::parse_str("11111111-1111-1111-1111-111111111111").expect("a uuid");

        // A fresh cell: the empty-track arm, which is not a refusal.
        let fresh = ViewerEnvironment::new();
        assert!(
            fresh.cycle.water_track.is_empty(),
            "a fresh cell has no water track"
        );
        assert!(fresh.cycle.water_frames.is_empty(), "and no water frame");
        let array = fresh
            .to_wlosd(message, region)
            .expect("an empty water track writes the empty map, not a refusal");
        let Llsd::Array(slots) = &array else {
            panic!("the array is four slots, got {array:?}");
        };
        assert_eq!(slots.len(), 4, "the array keeps its four slots");
        assert_eq!(
            slots[3],
            Llsd::Map(Map::new()),
            "slot 3 is the empty map ViewerDaycycle.cs 136 assigns"
        );

        // The state `FromOSD` can reach: ViewerDaycycle.cs 227-269 pushes every
        // element of the document's first track list and 197-220 fills
        // `waterframes` from the `frames` map, so a track naming a frame the map
        // lacks leaves the two apart.
        let mut orphan = ViewerEnvironment::new();
        orphan.cycle.water_track.push(TrackEntry {
            time: -1.0,
            frame_name: "WLWater".to_owned(),
        });
        assert!(
            orphan.cycle.water_frames.is_empty(),
            "the frame the track names is absent"
        );
        let error = orphan
            .to_wlosd(message, region)
            .expect_err("the pin leaves a null in slot 3 and every serializer throws");
        assert!(matches!(error, FrameError::MissingWaterFrame), "{error:?}");

        // The same track with the frame present takes the first arm, so the
        // refusal is the missing frame and not the track.
        let mut paired = orphan;
        paired
            .cycle
            .water_frames
            .push(("WLWater".to_owned(), crate::water::WaterData::default()));
        let array = paired
            .to_wlosd(message, region)
            .expect("a track naming a held frame writes that frame");
        let Llsd::Array(slots) = &array else {
            panic!("the array is four slots, got {array:?}");
        };
        assert_ne!(
            slots[3],
            Llsd::Map(Map::new()),
            "slot 3 is the frame, not the empty map"
        );
    }

    /// The recorded orphan-water case, and the origin the refusal above now
    /// has.
    ///
    /// The fixture's fourth case is a cell whose `tracks[0]` names a frame
    /// `frames` does not hold. The pin's `FromOSD` accepts it — the state
    /// comment above says why — and `ToWLOSD` answers the array with slot 3
    /// still the `null` `ViewerEnvironment.cs` 125 initialized it to, because
    /// `ViewerDaycycle.cs` 129-137 assigns nothing when the lookup at 132
    /// misses, and every serializer the pin has throws on that array. The row
    /// records the array's shape and each serializer's answer, so the port's
    /// `MissingWaterFrame` refusal is an answer to a recording rather than to
    /// the port itself: the measurement it rests on used to live only in an
    /// uncommitted scratch probe, which the self-review of 11 December 2026
    /// named, and `docs/found/Q569b.md` records the move.
    #[test]
    fn the_recorded_orphan_water_cell_refuses_as_every_pin_serializer_refuses() {
        let dump = cell_fixture();
        let case = dump["cases"]
            .as_array()
            .expect("the cases")
            .iter()
            .find(|one| one["name"].as_str() == Some("orphan-water"))
            .expect("the fixture carries the orphan-water case");
        let environment =
            ViewerEnvironment::from_osd_string(recorded_str(&case["input"], "the recorded input"))
                .expect("the pin's FromOSD accepts the document, so the port's must");
        // The state the document leaves behind: a water track naming a frame
        // the cell holds none of.
        assert_eq!(
            environment.cycle.water_track.len(),
            1,
            "the track's one element"
        );
        assert_eq!(
            environment.cycle.water_track[0].frame_name, "WLWater",
            "naming WLWater"
        );
        assert!(
            environment.cycle.water_frames.is_empty(),
            "and the cell holding no frame"
        );
        // The pin's array: four slots, slot 3 the null.
        assert_eq!(
            case["to_wlosd_array_count"].as_i64(),
            Some(4),
            "the array is four slots"
        );
        assert_eq!(
            recorded_str(&case["to_wlosd_slot3"], "the slot"),
            "null",
            "slot 3 is the C# null"
        );
        // Every serializer the pin has threw on it — all six of the recording.
        for field in [
            "serialize_llsd_notation",
            "serialize_llsd_notation_full",
            "serialize_llsd_xml_to_bytes",
            "serialize_llsd_xml_string",
            "serialize_json_string",
            "serialize_llsd_binary",
        ] {
            let answer = recorded_str(&case[field], field);
            assert!(
                answer.starts_with("threw NullReferenceException"),
                "{field}: the pin's serializer answered {answer}"
            );
        }
        // The port refuses at the same point: writing this array is what the
        // pin cannot do, and `MissingWaterFrame` is the port's name for it.
        let message =
            uuid::Uuid::parse_str("22222222-2222-2222-2222-222222222222").expect("a uuid");
        let region = uuid::Uuid::parse_str("11111111-1111-1111-1111-111111111111").expect("a uuid");
        let error = environment
            .to_wlosd(message, region)
            .expect_err("the recorded cell is one the pin cannot serialize");
        assert!(matches!(error, FrameError::MissingWaterFrame), "{error:?}");
    }
}

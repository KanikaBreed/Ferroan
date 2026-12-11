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
//     FromOSDString, ToOSDString, SortAltitudes)
//   Source/OpenSim.Framework/ViewerDaycycle.cs (FromOSD, ToOSD)
//   Source/OpenSim.Framework/ViewerSky.cs (FromOSD, ToOSD)
//   Source/OpenSim.Framework/ViewerWater.cs (FromOSD, ToOSD)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenMetaverse.StructuredData/StructuredData.cs (AsString, AsUUID,
//     AsVector2, AsVector3, AsVector4, AsQuaternion, the implicit conversions)
//   OpenMetaverse.Types/UUID.cs (TryParse)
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
//! `SkyData.Name` and `WaterData.Name` exist in the C# but no observable step
//! of the load path reads them (`ToOSD` writes the frames under their
//! dictionary keys), so the fields are not modelled.

use std::cmp::Ordering;
use std::collections::HashMap;

use ferroan_llsd::{Llsd, Map, format_real, to_notation};
use uuid::Uuid;

use crate::environment::{Osd, as_integer, as_real, deserialize_document, osd_to_llsd};

/// The notation header `SerializeLLSDNotationFull` writes before the element.
const NOTATION_HEADER: &str = "<? llsd/notation ?>";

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
            // Pin10 assigns every entry into one of two `Dictionary`s
            // (`ViewerDaycycle.cs` 60-61, assigned at 210 and 216), so finding
            // a key's place is O(1) and a repeated key keeps the place its
            // first assignment gave it. Indexing the frames by key keeps that
            // shape. Rescanning the vector per entry instead made the parse
            // quadratic in the frame count, and nothing on the parse side
            // bounds that count: `region.environment-frames` is counted later,
            // in `store_on_region`, the 4 MiB `oar.settings-bytes` member cap
            // admits far more frames than that, and `llsd.parsed-bytes` only
            // refuses past about 60,000. The two indices start empty because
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
                    let mut water = crate::water::WaterData::default();
                    water
                        .from_osd(key, &osd_to_llsd(value))
                        .map_err(|_| Failed)?;
                    set_entry(&mut self.water_frames, &mut water_at, key, water);
                } else if kind == "sky" {
                    let mut sky = crate::sky::SkyData::default();
                    sky.from_osd(key, &osd_to_llsd(value))
                        .map_err(|_| Failed)?;
                    set_entry(&mut self.sky_frames, &mut sky_at, key, sky);
                }
            }
        }
        self.name = match field(map, "name") {
            Some(value) => Some(as_string(value)),
            None => Some("DayCycle".to_owned()),
        };
        if let Some(Osd::Array(tracks)) = field(map, "tracks") {
            if let Some(Osd::Array(first)) = tracks.first()
                && !first.is_empty()
            {
                for element in first {
                    let Osd::Map(element) = element else {
                        return Err(Failed);
                    };
                    if let Some(entry) = track_entry(element)? {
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
                let mut entries = Vec::with_capacity(track.len());
                for element in track {
                    let Osd::Map(element) = element else {
                        return Err(Failed);
                    };
                    if let Some(entry) = track_entry(element)? {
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
            for (index, item) in items.iter().take(3).enumerate() {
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
        format!("{NOTATION_HEADER}{}", to_notation(&Llsd::Map(map)))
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
/// `reltolerance` argument defaulting to `1E-45`; measured against
/// `OpenMetaverse.Types` 1.2.9 the three-argument form is `|a - b| <=
/// tolerance`, and a `NaN` or an infinite difference compares false.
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
pub(crate) fn normalize_quat(value: &mut [f32; 4]) {
    let squared =
        value[0] * value[0] + value[1] * value[1] + value[2] * value[2] + value[3] * value[3];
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
        HashMap, TrackEntry, ViewerEnvironment, approx_equal, as_string, compare_times,
        convert_to_angles, dotnet_asin, normalize_quat, normalize3, parse_uuid_ignoring_tail,
        x_rot,
    };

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
}

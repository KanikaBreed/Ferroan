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

use crate::environment::{Osd, as_integer, as_real, deserialize_document};
use crate::parcels::vector_text;

/// The notation header `SerializeLLSDNotationFull` writes before the element.
const NOTATION_HEADER: &str = "<? llsd/notation ?>";

/// A model call the C# would answer with an exception: a frames or track
/// entry that is not a map, or a string component that will not parse. The
/// message never surfaces — `FromOSDString` turns every failure into `null`.
#[derive(Debug)]
struct Failed;

type Modelled<T = ()> = Result<T, Failed>;

/// `ViewerSky.AbsCoefData`: five floats in the fixed key order its `ToOSD`
/// writes. The C# constructor takes them `(float w, float expt, float exps,
/// float lin, float cons)` — width first, constant_term last — not in that
/// key order; the initializers below cite the constructor's arguments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AbsCoefData {
    /// `constant_term`.
    pub constant_term: f32,
    /// `exp_scale`.
    pub exp_scale: f32,
    /// `exp_term`.
    pub exp_term: f32,
    /// `linear_term`.
    pub linear_term: f32,
    /// `width`.
    pub width: f32,
}

impl AbsCoefData {
    /// The `SkyData` field initializer `new(25000f, 0, 0, 0, 0)`.
    fn absorption_a() -> Self {
        Self {
            constant_term: 0.0,
            exp_scale: 0.0,
            exp_term: 0.0,
            linear_term: 0.0,
            width: 25000.0,
        }
    }

    /// The `SkyData` field initializer `new(0, 0, 0, -6.6666667e-5f, 1f)`.
    // The literal keeps the C#'s digits; the f32 parse rounds it the same
    // way the C# `f` suffix does.
    #[allow(clippy::excessive_precision)]
    fn absorption_b() -> Self {
        Self {
            constant_term: 1.0,
            exp_scale: 0.0,
            exp_term: 0.0,
            linear_term: -6.6666667e-5,
            width: 0.0,
        }
    }

    /// The `SkyData` field initializer `new(0, 1, -1.25e-4f, 0, 0)`.
    fn rayleigh() -> Self {
        Self {
            constant_term: 0.0,
            exp_scale: -1.25e-4,
            exp_term: 1.0,
            linear_term: 0.0,
            width: 0.0,
        }
    }

    fn apply_osd(&mut self, map: &[(String, Osd)]) {
        self.constant_term = as_real_of(field(map, "constant_term"));
        self.exp_scale = as_real_of(field(map, "exp_scale"));
        self.exp_term = as_real_of(field(map, "exp_term"));
        self.linear_term = as_real_of(field(map, "linear_term"));
        self.width = as_real_of(field(map, "width"));
    }

    fn to_osd(self) -> Llsd {
        let mut map = Map::new();
        map.insert("constant_term".to_owned(), real(self.constant_term));
        map.insert("exp_scale".to_owned(), real(self.exp_scale));
        map.insert("exp_term".to_owned(), real(self.exp_term));
        map.insert("linear_term".to_owned(), real(self.linear_term));
        map.insert("width".to_owned(), real(self.width));
        Llsd::Map(map)
    }
}

/// `ViewerSky.mCoefData`: the Mie coefficients, `anisotropy` first. The C#
/// constructor takes them `(float w, float expt, float exps, float lin,
/// float cons, float ani)`; the initializer below cites those arguments.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MCoefData {
    /// `anisotropy`.
    pub anisotropy: f32,
    /// `constant_term`.
    pub constant_term: f32,
    /// `exp_scale`.
    pub exp_scale: f32,
    /// `exp_term`.
    pub exp_term: f32,
    /// `linear_term`.
    pub linear_term: f32,
    /// `width`.
    pub width: f32,
}

impl MCoefData {
    /// The `SkyData` field initializer `new(0, 1f, -8.333333e-4f, 0, 0, 0.8f)`.
    fn mie() -> Self {
        Self {
            anisotropy: 0.8,
            constant_term: 0.0,
            exp_scale: -8.333333e-4,
            exp_term: 1.0,
            linear_term: 0.0,
            width: 0.0,
        }
    }

    fn apply_osd(&mut self, map: &[(String, Osd)]) {
        self.anisotropy = as_real_of(field(map, "anisotropy"));
        self.constant_term = as_real_of(field(map, "constant_term"));
        self.exp_scale = as_real_of(field(map, "exp_scale"));
        self.exp_term = as_real_of(field(map, "exp_term"));
        self.linear_term = as_real_of(field(map, "linear_term"));
        self.width = as_real_of(field(map, "width"));
    }

    fn to_osd(self) -> Llsd {
        let mut map = Map::new();
        map.insert("anisotropy".to_owned(), real(self.anisotropy));
        map.insert("constant_term".to_owned(), real(self.constant_term));
        map.insert("exp_scale".to_owned(), real(self.exp_scale));
        map.insert("exp_term".to_owned(), real(self.exp_term));
        map.insert("linear_term".to_owned(), real(self.linear_term));
        map.insert("width".to_owned(), real(self.width));
        Llsd::Map(map)
    }
}

/// `ViewerSky.SkyData`. Every field starts at the C# field initializer; a
/// member supplies a subset and the rest keep their defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct SkyData {
    /// `abscoefA`.
    pub abscoef_a: AbsCoefData,
    /// `abscoefB`. `FromOSD` never parses it — see `SkyData::from_osd`.
    pub abscoef_b: AbsCoefData,
    /// `rayleigh_config`.
    pub rayleigh_config: AbsCoefData,
    /// `mieconf`.
    pub mie_config: MCoefData,
    /// `bloom_id`.
    pub bloom_id: Uuid,
    /// `cloud_id`.
    pub cloud_id: Uuid,
    /// `halo_id`.
    pub halo_id: Uuid,
    /// `moon_id`.
    pub moon_id: Uuid,
    /// `rainbow_id`.
    pub rainbow_id: Uuid,
    /// `sun_id`.
    pub sun_id: Uuid,
    /// `ambient`.
    pub ambient: [f32; 3],
    /// `blue_density`.
    pub blue_density: [f32; 3],
    /// `blue_horizon`.
    pub blue_horizon: [f32; 3],
    /// `cloud_color`.
    pub cloud_color: [f32; 3],
    /// `cloud_pos_density1`.
    pub cloud_pos_density1: [f32; 3],
    /// `cloud_pos_density2`.
    pub cloud_pos_density2: [f32; 3],
    /// `cloud_scale`.
    pub cloud_scale: f32,
    /// `cloud_scroll_rate`.
    pub cloud_scroll_rate: [f32; 2],
    /// `cloud_shadow`.
    pub cloud_shadow: f32,
    /// `density_multiplier`.
    pub density_multiplier: f32,
    /// `distance_multiplier`.
    pub distance_multiplier: f32,
    /// `gamma`.
    pub gamma: f32,
    /// `glow`.
    pub glow: [f32; 3],
    /// `haze_density`.
    pub haze_density: f32,
    /// `haze_horizon`.
    pub haze_horizon: f32,
    /// `max_y`.
    pub max_y: f32,
    /// `star_brightness`.
    pub star_brightness: f32,
    /// `sunlight_color`, a vector4 because viewers expect one.
    pub sunlight_color: [f32; 4],
    /// `cloud_variance`.
    pub cloud_variance: f32,
    /// `dome_offset`.
    pub dome_offset: f32,
    /// `dome_radius`.
    pub dome_radius: f32,
    /// `droplet_radius`.
    pub droplet_radius: f32,
    /// `ice_level`.
    pub ice_level: f32,
    /// `HasRefProbe`; set when the member carries
    /// `reflection_probe_ambiance`, which makes `ToOSD` write that key.
    pub has_ref_probe: bool,
    /// `reflectionProbeAmbiance`.
    pub reflection_probe_ambiance: f32,
    /// `moisture_level`.
    pub moisture_level: f32,
    /// `sky_bottom_radius`.
    pub sky_bottom_radius: f32,
    /// `sky_top_radius`.
    pub sky_top_radius: f32,
    /// `sun_arc_radians`.
    pub sun_arc_radians: f32,
    /// `sun_rotation`.
    pub sun_rotation: [f32; 4],
    /// `sun_scale`.
    pub sun_scale: f32,
    /// `moon_brightness`.
    pub moon_brightness: f32,
    /// `moon_rotation`.
    pub moon_rotation: [f32; 4],
    /// `moon_scale`.
    pub moon_scale: f32,
    /// `planet_radius`.
    pub planet_radius: f32,
}

impl SkyData {
    fn new() -> Self {
        Self {
            abscoef_a: AbsCoefData::absorption_a(),
            abscoef_b: AbsCoefData::absorption_b(),
            rayleigh_config: AbsCoefData::rayleigh(),
            mie_config: MCoefData::mie(),
            bloom_id: default_uuid("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef"),
            cloud_id: default_uuid("1dc1368f-e8fe-f02d-a08d-9d9f11c1af6b"),
            halo_id: default_uuid("12149143-f599-91a7-77ac-b52a3c0f59cd"),
            moon_id: default_uuid("ec4b9f0b-d008-45c6-96a4-01dd947ac621"),
            rainbow_id: default_uuid("11b4c57c-56b3-04ed-1f82-2004363882e4"),
            sun_id: Uuid::nil(),
            ambient: [1.047, 1.047, 1.047],
            blue_density: [0.2447, 0.4487, 0.76],
            blue_horizon: [0.4954, 0.4954, 0.64],
            cloud_color: [0.41, 0.41, 0.41],
            cloud_pos_density1: [1.0, 0.5260, 1.0],
            cloud_pos_density2: [1.0, 0.5260, 0.12],
            cloud_scale: 0.42,
            cloud_scroll_rate: [0.2, 0.011],
            cloud_shadow: 0.27,
            density_multiplier: 0.00018,
            distance_multiplier: 0.8,
            gamma: 1.0,
            glow: [5.0, 0.0010, -0.48],
            haze_density: 0.7,
            haze_horizon: 0.19,
            max_y: 1605.0,
            star_brightness: 0.0,
            sunlight_color: [0.7342, 0.7815, 0.9, 0.3],
            cloud_variance: 0.0,
            dome_offset: 0.96,
            dome_radius: 15000.0,
            droplet_radius: 800.0,
            ice_level: 0.0,
            has_ref_probe: false,
            reflection_probe_ambiance: 0.0,
            moisture_level: 0.0,
            sky_bottom_radius: 6360.0,
            sky_top_radius: 6420.0,
            sun_arc_radians: 0.00045,
            sun_rotation: [0.0, -0.3824995, 0.0, 0.9239557],
            sun_scale: 1.0,
            moon_brightness: 0.5,
            moon_rotation: [0.0, 0.9239557, 0.0, 0.3824995],
            moon_scale: 1.0,
            planet_radius: 6360.0,
        }
    }

    /// `SkyData.FromOSD`. `name` is the frames dictionary key; the C# stores
    /// it in `Name`, which no observable step of the load path reads.
    fn apply_osd(&mut self, map: &[(String, Osd)]) -> Modelled {
        // The C# parses `absorption_config[0]` and `[1]` both into
        // `abscoefA`; `abscoefB` keeps its default whatever the member says.
        // The double parse is reproduced as found (docs/found/Q222.md).
        if let Some(Osd::Array(items)) = field(map, "absorption_config")
            && let Some(first) = items.first()
        {
            let Osd::Map(first) = first else {
                return Err(Failed);
            };
            self.abscoef_a.apply_osd(first);
            if items.len() > 1 {
                let Osd::Map(second) = &items[1] else {
                    return Err(Failed);
                };
                self.abscoef_a.apply_osd(second);
            }
        }
        if let Some(value) = field(map, "bloom_id") {
            self.bloom_id = as_uuid(value);
        }
        if let Some(value) = field(map, "cloud_color") {
            self.cloud_color = as_vector3(value)?;
        }
        if let Some(value) = field(map, "cloud_id") {
            self.cloud_id = as_uuid(value);
        }
        if let Some(value) = field(map, "cloud_pos_density1") {
            self.cloud_pos_density1 = as_vector3(value)?;
        }
        if let Some(value) = field(map, "cloud_pos_density2") {
            self.cloud_pos_density2 = as_vector3(value)?;
        }
        if let Some(value) = field(map, "cloud_scale") {
            self.cloud_scale = as_real(value) as f32;
        }
        if let Some(value) = field(map, "cloud_scroll_rate") {
            self.cloud_scroll_rate = as_vector2(value)?;
        }
        if let Some(value) = field(map, "cloud_shadow") {
            self.cloud_shadow = as_real(value) as f32;
        }
        if let Some(value) = field(map, "cloud_variance") {
            self.cloud_variance = as_real(value) as f32;
        }
        if let Some(value) = field(map, "dome_offset") {
            self.dome_offset = as_real(value) as f32;
        }
        if let Some(value) = field(map, "dome_radius") {
            self.dome_radius = as_real(value) as f32;
        }
        if let Some(value) = field(map, "droplet_radius") {
            self.droplet_radius = as_real(value) as f32;
        }
        if let Some(value) = field(map, "gamma") {
            self.gamma = as_real(value) as f32;
        }
        if let Some(value) = field(map, "glow") {
            self.glow = as_vector3(value)?;
        }
        if let Some(value) = field(map, "halo_id") {
            self.halo_id = as_uuid(value);
        }
        if let Some(value) = field(map, "ice_level") {
            self.ice_level = as_real(value) as f32;
        }
        if let Some(value) = field(map, "reflection_probe_ambiance") {
            self.reflection_probe_ambiance = as_real(value) as f32;
            self.has_ref_probe = true;
        }
        if let Some(Osd::Map(haze)) = field(map, "legacy_haze") {
            if let Some(value) = field(haze, "ambient") {
                self.ambient = as_vector3(value)?;
            }
            if let Some(value) = field(haze, "blue_density") {
                self.blue_density = as_vector3(value)?;
            }
            if let Some(value) = field(haze, "blue_horizon") {
                self.blue_horizon = as_vector3(value)?;
            }
            if let Some(value) = field(haze, "density_multiplier") {
                self.density_multiplier = as_real(value) as f32;
            }
            if let Some(value) = field(haze, "distance_multiplier") {
                self.distance_multiplier = as_real(value) as f32;
            }
            if let Some(value) = field(haze, "haze_density") {
                self.haze_density = as_real(value) as f32;
            }
            if let Some(value) = field(haze, "haze_horizon") {
                self.haze_horizon = as_real(value) as f32;
            }
        }
        if let Some(value) = field(map, "max_y") {
            self.max_y = as_real(value) as f32;
        }
        if let Some(Osd::Array(items)) = field(map, "mie_config")
            && let Some(first) = items.first()
        {
            let Osd::Map(first) = first else {
                return Err(Failed);
            };
            self.mie_config.apply_osd(first);
        }
        if let Some(value) = field(map, "moisture_level") {
            self.moisture_level = as_real(value) as f32;
        }
        if let Some(value) = field(map, "moon_brightness") {
            self.moon_brightness = as_real(value) as f32;
        }
        if let Some(value) = field(map, "moon_id") {
            self.moon_id = as_uuid(value);
        }
        if let Some(value) = field(map, "moon_rotation") {
            self.moon_rotation = as_quaternion(value)?;
        }
        if let Some(value) = field(map, "moon_scale") {
            self.moon_scale = as_real(value) as f32;
        }
        if let Some(value) = field(map, "planet_radius") {
            self.planet_radius = as_real(value) as f32;
        }
        if let Some(value) = field(map, "rainbow_id") {
            self.rainbow_id = as_uuid(value);
        }
        if let Some(Osd::Array(items)) = field(map, "rayleigh_config")
            && let Some(first) = items.first()
        {
            let Osd::Map(first) = first else {
                return Err(Failed);
            };
            self.rayleigh_config.apply_osd(first);
        }
        if let Some(value) = field(map, "sky_bottom_radius") {
            self.sky_bottom_radius = as_real(value) as f32;
        }
        if let Some(value) = field(map, "sky_top_radius") {
            self.sky_top_radius = as_real(value) as f32;
        }
        if let Some(value) = field(map, "star_brightness") {
            self.star_brightness = as_real(value) as f32;
        }
        if let Some(value) = field(map, "sun_arc_radians") {
            self.sun_arc_radians = as_real(value) as f32;
        }
        if let Some(value) = field(map, "sun_id") {
            self.sun_id = as_uuid(value);
        }
        if let Some(value) = field(map, "sun_rotation") {
            self.sun_rotation = as_quaternion(value)?;
        }
        if let Some(value) = field(map, "sun_scale") {
            self.sun_scale = as_real(value) as f32;
        }
        // `sunlight_color` is read only when it is an array: four components
        // take it whole, three fill a vector4 whose W stays 0, any other
        // length becomes the zero vector4.
        if let Some(Osd::Array(items)) = field(map, "sunlight_color") {
            self.sunlight_color = if items.len() == 4 {
                [
                    as_real(&items[0]) as f32,
                    as_real(&items[1]) as f32,
                    as_real(&items[2]) as f32,
                    as_real(&items[3]) as f32,
                ]
            } else if items.len() == 3 {
                [
                    as_real(&items[0]) as f32,
                    as_real(&items[1]) as f32,
                    as_real(&items[2]) as f32,
                    0.0,
                ]
            } else {
                [0.0, 0.0, 0.0, 0.0]
            };
        }
        Ok(())
    }

    fn to_osd(&self) -> Llsd {
        let mut map = Map::new();
        map.insert(
            "absorption_config".to_owned(),
            Llsd::Array(vec![self.abscoef_a.to_osd(), self.abscoef_b.to_osd()]),
        );
        map.insert("bloom_id".to_owned(), Llsd::Uuid(self.bloom_id));
        map.insert("cloud_color".to_owned(), vector3_osd(self.cloud_color));
        map.insert("cloud_id".to_owned(), Llsd::Uuid(self.cloud_id));
        map.insert(
            "cloud_pos_density1".to_owned(),
            vector3_osd(self.cloud_pos_density1),
        );
        map.insert(
            "cloud_pos_density2".to_owned(),
            vector3_osd(self.cloud_pos_density2),
        );
        map.insert("cloud_scale".to_owned(), real(self.cloud_scale));
        map.insert(
            "cloud_scroll_rate".to_owned(),
            vector2_osd(self.cloud_scroll_rate),
        );
        map.insert("cloud_shadow".to_owned(), real(self.cloud_shadow));
        map.insert("cloud_variance".to_owned(), real(self.cloud_variance));
        map.insert("dome_offset".to_owned(), real(self.dome_offset));
        map.insert("dome_radius".to_owned(), real(self.dome_radius));
        map.insert("droplet_radius".to_owned(), real(self.droplet_radius));
        map.insert("gamma".to_owned(), real(self.gamma));
        map.insert("glow".to_owned(), vector3_osd(self.glow));
        map.insert("halo_id".to_owned(), Llsd::Uuid(self.halo_id));
        map.insert("ice_level".to_owned(), real(self.ice_level));
        let mut haze = Map::new();
        haze.insert("ambient".to_owned(), vector3_osd(self.ambient));
        haze.insert("blue_density".to_owned(), vector3_osd(self.blue_density));
        haze.insert("blue_horizon".to_owned(), vector3_osd(self.blue_horizon));
        haze.insert(
            "density_multiplier".to_owned(),
            real(self.density_multiplier),
        );
        haze.insert(
            "distance_multiplier".to_owned(),
            real(self.distance_multiplier),
        );
        haze.insert("haze_density".to_owned(), real(self.haze_density));
        haze.insert("haze_horizon".to_owned(), real(self.haze_horizon));
        map.insert("legacy_haze".to_owned(), Llsd::Map(haze));
        map.insert("max_y".to_owned(), real(self.max_y));
        map.insert("moisture_level".to_owned(), real(self.moisture_level));
        map.insert("moon_brightness".to_owned(), real(self.moon_brightness));
        map.insert("moon_id".to_owned(), Llsd::Uuid(self.moon_id));
        map.insert("moon_rotation".to_owned(), vector4_osd(self.moon_rotation));
        map.insert("moon_scale".to_owned(), real(self.moon_scale));
        map.insert("planet_radius".to_owned(), real(self.planet_radius));
        map.insert("rainbow_id".to_owned(), Llsd::Uuid(self.rainbow_id));
        map.insert("sky_bottom_radius".to_owned(), real(self.sky_bottom_radius));
        map.insert("sky_top_radius".to_owned(), real(self.sky_top_radius));
        map.insert("star_brightness".to_owned(), real(self.star_brightness));
        map.insert("sun_arc_radians".to_owned(), real(self.sun_arc_radians));
        map.insert("sun_id".to_owned(), Llsd::Uuid(self.sun_id));
        map.insert("sun_rotation".to_owned(), vector4_osd(self.sun_rotation));
        map.insert("sun_scale".to_owned(), real(self.sun_scale));
        map.insert(
            "sunlight_color".to_owned(),
            vector4_osd(self.sunlight_color),
        );
        map.insert(
            "mie_config".to_owned(),
            Llsd::Array(vec![self.mie_config.to_osd()]),
        );
        map.insert(
            "rayleigh_config".to_owned(),
            Llsd::Array(vec![self.rayleigh_config.to_osd()]),
        );
        map.insert("type".to_owned(), Llsd::String("sky".to_owned()));
        if self.has_ref_probe {
            map.insert(
                "reflection_probe_ambiance".to_owned(),
                real(self.reflection_probe_ambiance),
            );
        }
        Llsd::Map(map)
    }
}

/// `ViewerWater.WaterData`. Every field starts at the C# field initializer.
#[derive(Clone, Debug, PartialEq)]
pub struct WaterData {
    /// `normalMap`.
    pub normal_map: Uuid,
    /// `transpTexture`.
    pub transp_texture: Uuid,
    /// `blurMultiplier`.
    pub blur_multiplier: f32,
    /// `fresnelOffset`.
    pub fresnel_offset: f32,
    /// `fresnelScale`.
    pub fresnel_scale: f32,
    /// `normScale`.
    pub normal_scale: [f32; 3],
    /// `scaleAbove`.
    pub scale_above: f32,
    /// `scaleBelow`.
    pub scale_below: f32,
    /// `underWaterFogMod`.
    pub under_water_fog_mod: f32,
    /// `waterFogColor`.
    pub water_fog_color: [f32; 3],
    /// `waterFogDensity`.
    pub water_fog_density: f32,
    /// `wave1Dir`.
    pub wave1_direction: [f32; 2],
    /// `wave2Dir`.
    pub wave2_direction: [f32; 2],
}

impl WaterData {
    fn new() -> Self {
        Self {
            normal_map: default_uuid("822ded49-9a6c-f61c-cb89-6df54f42cdf4"),
            transp_texture: default_uuid("2bfd3884-7e27-69b9-ba3a-3e673f680004"),
            blur_multiplier: 0.04,
            fresnel_offset: 0.5,
            fresnel_scale: 0.4,
            normal_scale: [2.0, 2.0, 2.0],
            scale_above: 0.03,
            scale_below: 0.2,
            under_water_fog_mod: 0.25,
            water_fog_color: [0.0156, 0.149, 0.2509],
            water_fog_density: 10.0,
            wave1_direction: [1.05, -0.42],
            wave2_direction: [1.11, -1.16],
        }
    }

    fn apply_osd(&mut self, map: &[(String, Osd)]) -> Modelled {
        if let Some(value) = field(map, "blur_multiplier") {
            self.blur_multiplier = as_real(value) as f32;
        }
        if let Some(value) = field(map, "fresnel_offset") {
            self.fresnel_offset = as_real(value) as f32;
        }
        if let Some(value) = field(map, "fresnel_scale") {
            self.fresnel_scale = as_real(value) as f32;
        }
        if let Some(value) = field(map, "normal_scale") {
            self.normal_scale = as_vector3(value)?;
        }
        if let Some(value) = field(map, "normal_map") {
            self.normal_map = as_uuid(value);
        }
        if let Some(value) = field(map, "scale_above") {
            self.scale_above = as_real(value) as f32;
        }
        if let Some(value) = field(map, "scale_below") {
            self.scale_below = as_real(value) as f32;
        }
        if let Some(value) = field(map, "underwater_fog_mod") {
            self.under_water_fog_mod = as_real(value) as f32;
        }
        if let Some(value) = field(map, "water_fog_color") {
            self.water_fog_color = as_vector3(value)?;
        }
        if let Some(value) = field(map, "water_fog_density") {
            self.water_fog_density = as_real(value) as f32;
        }
        if let Some(value) = field(map, "wave1_direction") {
            self.wave1_direction = as_vector2(value)?;
        }
        if let Some(value) = field(map, "wave2_direction") {
            self.wave2_direction = as_vector2(value)?;
        }
        if let Some(value) = field(map, "transparent_texture") {
            self.transp_texture = as_uuid(value);
        }
        Ok(())
    }

    fn to_osd(&self) -> Llsd {
        let mut map = Map::new();
        map.insert("blur_multiplier".to_owned(), real(self.blur_multiplier));
        map.insert("fresnel_offset".to_owned(), real(self.fresnel_offset));
        map.insert("fresnel_scale".to_owned(), real(self.fresnel_scale));
        map.insert("normal_scale".to_owned(), vector3_osd(self.normal_scale));
        map.insert("normal_map".to_owned(), Llsd::Uuid(self.normal_map));
        map.insert("scale_above".to_owned(), real(self.scale_above));
        map.insert("scale_below".to_owned(), real(self.scale_below));
        map.insert(
            "underwater_fog_mod".to_owned(),
            real(self.under_water_fog_mod),
        );
        map.insert(
            "water_fog_color".to_owned(),
            vector3_osd(self.water_fog_color),
        );
        map.insert("water_fog_density".to_owned(), real(self.water_fog_density));
        map.insert(
            "wave1_direction".to_owned(),
            vector2_osd(self.wave1_direction),
        );
        map.insert(
            "wave2_direction".to_owned(),
            vector2_osd(self.wave2_direction),
        );
        map.insert(
            "transparent_texture".to_owned(),
            Llsd::Uuid(self.transp_texture),
        );
        map.insert("type".to_owned(), Llsd::String("water".to_owned()));
        Llsd::Map(map)
    }
}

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
    pub water_frames: Vec<(String, WaterData)>,
    /// `skyframes`, insertion order.
    pub sky_frames: Vec<(String, SkyData)>,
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
                    let mut water = WaterData::new();
                    water.apply_osd(frame)?;
                    set_entry(&mut self.water_frames, &mut water_at, key, water);
                } else if kind == "sky" {
                    let mut sky = SkyData::new();
                    sky.apply_osd(frame)?;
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

fn as_real_of(value: Option<&Osd>) -> f32 {
    value.map_or(0.0, as_real) as f32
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

/// `OSD.AsUUID`: the string form through `UUID.TryParse`, anything else the
/// zero uuid.
fn as_uuid(value: &Osd) -> Uuid {
    match value {
        Osd::String(text) => parse_uuid(text).unwrap_or(Uuid::nil()),
        _ => Uuid::nil(),
    }
}

/// What follows the fixed part: `UUID.TryParse` requires only spaces there,
/// `UUID.Parse` — which the settings serializer uses — ignores the tail.
#[derive(Clone, Copy, PartialEq)]
enum Tail {
    Spaces,
    Ignored,
}

/// `UUID.TryParse` as `OSD.AsUUID` calls it: the tail after the fixed part
/// must be spaces. `None` is the C# `UUID.Zero`.
pub(crate) fn parse_uuid(text: &str) -> Option<Uuid> {
    parse_uuid_tail(text, Tail::Spaces)
}

/// `UUID.Parse` as `RegionSettingsSerializer` calls it: the tail after the
/// fixed part is ignored. `None` is the `FormatException`, which the
/// serializer lets fail the whole settings parse.
pub(crate) fn parse_uuid_ignoring_tail(text: &str) -> Option<Uuid> {
    parse_uuid_tail(text, Tail::Ignored)
}

/// The shared acceptance: at least 32 characters, leading spaces skipped
/// while at least 32 remain, then either the hyphenated 36-character form
/// (dashes at 8, 13, 18 and 23) or 32 hex digits. The result is the uuid the
/// hex spells.
fn parse_uuid_tail(text: &str, tail: Tail) -> Option<Uuid> {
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
    if tail == Tail::Spaces && units[start + fixed..start + len].iter().any(|&c| c != ' ') {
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

/// `OSD.AsVector2`: a string parses (and a bad one throws), an array of
/// exactly two takes its reals, anything else is the zero vector.
fn as_vector2(value: &Osd) -> Modelled<[f32; 2]> {
    match value {
        Osd::String(text) => vector_text::vector2(text).ok_or(Failed),
        Osd::Array(items) if items.len() == 2 => {
            Ok([as_real(&items[0]) as f32, as_real(&items[1]) as f32])
        }
        _ => Ok([0.0, 0.0]),
    }
}

/// `OSD.AsVector3`: a string parses (and a bad one throws), an array of
/// exactly three takes its reals, anything else is the zero vector.
fn as_vector3(value: &Osd) -> Modelled<[f32; 3]> {
    match value {
        Osd::String(text) => vector_text::vector3(text).ok_or(Failed),
        Osd::Array(items) if items.len() == 3 => Ok([
            as_real(&items[0]) as f32,
            as_real(&items[1]) as f32,
            as_real(&items[2]) as f32,
        ]),
        _ => Ok([0.0, 0.0, 0.0]),
    }
}

/// `OSD.AsQuaternion`: a string parses through `Quaternion.Parse` (and a bad
/// one throws), an array of exactly four takes its reals, anything else is
/// the identity.
fn as_quaternion(value: &Osd) -> Modelled<[f32; 4]> {
    match value {
        Osd::String(text) => vector_text::quaternion(text).ok_or(Failed),
        Osd::Array(items) if items.len() == 4 => Ok([
            as_real(&items[0]) as f32,
            as_real(&items[1]) as f32,
            as_real(&items[2]) as f32,
            as_real(&items[3]) as f32,
        ]),
        _ => Ok([0.0, 0.0, 0.0, 1.0]),
    }
}

/// A C# float field initializer as an LLSD real: `f32` widens exactly.
fn real(value: f32) -> Llsd {
    Llsd::Real(f64::from(value))
}

fn vector2_osd(value: [f32; 2]) -> Llsd {
    Llsd::Array(
        value
            .map(|component| Llsd::Real(f64::from(component)))
            .to_vec(),
    )
}

fn vector3_osd(value: [f32; 3]) -> Llsd {
    Llsd::Array(
        value
            .map(|component| Llsd::Real(f64::from(component)))
            .to_vec(),
    )
}

fn vector4_osd(value: [f32; 4]) -> Llsd {
    Llsd::Array(
        value
            .map(|component| Llsd::Real(f64::from(component)))
            .to_vec(),
    )
}

/// A default uuid constant. The parser accepts every hyphenated form the C#
/// literals use, so the fallback cannot trigger; a typo would surface as the
/// zero uuid and the pinned-default test below fails.
fn default_uuid(text: &str) -> Uuid {
    parse_uuid_ignoring_tail(text).unwrap_or(Uuid::nil())
}

#[cfg(test)]
mod tests {
    use super::{
        HashMap, TrackEntry, ViewerEnvironment, approx_equal, as_string, compare_times,
        convert_to_angles, dotnet_asin, normalize_quat, normalize3, parse_uuid,
        parse_uuid_ignoring_tail, x_rot,
    };
    use uuid::Uuid;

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
    fn the_default_uuids_match_the_csharp_literals() {
        // Every literal in ViewerSky.cs / ViewerWater.cs, spelled as the C#
        // writes it. A typo in a constant would parse to the zero uuid and
        // fail here rather than slip into a stored row.
        let sky = super::SkyData::new();
        assert_eq!(
            sky.bloom_id.to_string(),
            "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef"
        );
        assert_eq!(
            sky.cloud_id.to_string(),
            "1dc1368f-e8fe-f02d-a08d-9d9f11c1af6b"
        );
        assert_eq!(
            sky.halo_id.to_string(),
            "12149143-f599-91a7-77ac-b52a3c0f59cd"
        );
        assert_eq!(
            sky.moon_id.to_string(),
            "ec4b9f0b-d008-45c6-96a4-01dd947ac621"
        );
        assert_eq!(
            sky.rainbow_id.to_string(),
            "11b4c57c-56b3-04ed-1f82-2004363882e4"
        );
        assert_eq!(sky.sun_id, Uuid::nil());
        assert_eq!(sky.sunlight_color, [0.7342, 0.7815, 0.9, 0.3]);
        assert_eq!(sky.sun_rotation, [0.0, -0.3824995, 0.0, 0.9239557]);
        assert_eq!(sky.moon_rotation, [0.0, 0.9239557, 0.0, 0.3824995]);
        assert_eq!(sky.abscoef_a.width, 25000.0);
        #[allow(clippy::excessive_precision)]
        let absorption_b_linear = -6.6666667e-5;
        assert_eq!(sky.abscoef_b.linear_term, absorption_b_linear);
        assert_eq!(sky.abscoef_b.constant_term, 1.0);
        assert_eq!(sky.rayleigh_config.exp_scale, -1.25e-4);
        assert_eq!(sky.mie_config.anisotropy, 0.8);
        let water = super::WaterData::new();
        assert_eq!(
            water.normal_map.to_string(),
            "822ded49-9a6c-f61c-cb89-6df54f42cdf4"
        );
        assert_eq!(
            water.transp_texture.to_string(),
            "2bfd3884-7e27-69b9-ba3a-3e673f680004"
        );
        assert_eq!(water.water_fog_density, 10.0);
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
    fn a_string_vector_component_parses_like_the_csharp_parse() {
        // `OSD.AsVector2` and `OSD.AsQuaternion` reach a string component
        // through `Vector2.Parse` and `Quaternion.Parse`, and the pin's
        // recorded environment rows carry only the array form, so nothing else
        // in the fixture exercises this branch. Measured by calling both on
        // the OpenMetaverse assembly the pin ships (NuGet
        // UtopiaSkye.OpenMetaverse 1.2.9): a pair takes two components with or
        // without the angle brackets, a quaternion takes exactly four. Every
        // value below is distinct from the C# default the field already
        // carries and exactly representable as an `f32`, so each assertion
        // shows the string was parsed and stored rather than the default
        // surviving. docs/found/Q222.md records the measured table.
        let text = concat!(
            "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{",
            "'s':{'type':'sky','cloud_scroll_rate':'<3,-4>','sun_rotation':'0,0,0,1',",
            "'moon_rotation':'1,0,0,0'},",
            "'w':{'type':'water','wave1_direction':'0.5,0.25','wave2_direction':'-1.25,2.5'}",
            "}},'tracks':[[],[],[],[],[]]}}",
        );
        let environment =
            ViewerEnvironment::from_osd_string(text).expect("the measured strings all parse");
        let sky = environment
            .cycle
            .sky_frames
            .iter()
            .find(|(key, _)| key == "s")
            .map(|(_, frame)| frame)
            .expect("the sky frame");
        assert_eq!(sky.cloud_scroll_rate, [3.0, -4.0]);
        assert_eq!(sky.sun_rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(sky.moon_rotation, [1.0, 0.0, 0.0, 0.0]);
        let water = environment
            .cycle
            .water_frames
            .iter()
            .find(|(key, _)| key == "w")
            .map(|(_, frame)| frame)
            .expect("the water frame");
        assert_eq!(water.wave1_direction, [0.5, 0.25]);
        assert_eq!(water.wave2_direction, [-1.25, 2.5]);
    }

    #[test]
    fn a_string_vector_component_that_cannot_parse_fails_the_document() {
        // The rejecting side of the same measurement: a pair throws on a
        // non-number, on one component and on three or more, and a quaternion
        // throws on anything but exactly four. The `FormatException` reaches
        // `FromOSDString`'s catch-all, so the whole document answers null and
        // the field keeps no default -- which is what `as_vector2` and
        // `as_quaternion` turn into `Failed`.
        let cases = [
            ("sky", "cloud_scroll_rate", "a,b"),
            ("sky", "cloud_scroll_rate", "0.5"),
            ("sky", "cloud_scroll_rate", "0,0,0,1"),
            ("sky", "sun_rotation", "0,0"),
            ("sky", "sun_rotation", "0.5,0.25"),
            ("sky", "sun_rotation", "1,2,3"),
            ("water", "wave1_direction", "a,b"),
            ("water", "wave1_direction", "0,0,0,1"),
            ("water", "wave2_direction", "0.5"),
        ];
        for (kind, field, value) in cases {
            let text = format!(
                "<? llsd/notation ?>{{'day_cycle':{{'name':'n','frames':{{'f':{{'type':'{kind}','{field}':'{value}'}}}},'tracks':[[],[],[],[],[]]}}}}"
            );
            assert!(
                ViewerEnvironment::from_osd_string(&text).is_none(),
                "{field} = {value} throws in the pinned Parse, so the document is null"
            );
        }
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
    fn the_absorption_config_double_parse_keeps_abscoef_b_at_its_default() {
        // The C# reads absorption_config[0] AND [1] both into abscoefA;
        // abscoefB keeps its field-initializer default whatever the member
        // says. Reproduced as found (docs/found/Q222.md).
        let sky_map = |elements: &str| {
            format!(
                "<? llsd/notation ?>{{'day_cycle':{{'name':'n','frames':{{'s':{{'type':'sky','absorption_config':[{elements}]}}}},'tracks':[[],[],[],[],[]]}}}}"
            )
        };
        let text = sky_map(
            "{'constant_term':r9,'exp_scale':r9,'exp_term':r9,'linear_term':r9,'width':r9},{'constant_term':r8,'exp_scale':r8,'exp_term':r8,'linear_term':r8,'width':r8}",
        );
        let environment = ViewerEnvironment::from_osd_string(&text);
        let sky = environment.and_then(|a| a.cycle.sky_frames.first().map(|(_, sky)| sky.clone()));
        let sky = sky.as_ref();
        assert_eq!(sky.map(|s| s.abscoef_a.constant_term), Some(8.0));
        assert_eq!(sky.map(|s| s.abscoef_a.width), Some(8.0));
        assert_eq!(sky.map(|s| s.abscoef_b.constant_term), Some(1.0));
        #[allow(clippy::excessive_precision)]
        let expected = Some(-6.6666667e-5);
        assert_eq!(sky.map(|s| s.abscoef_b.linear_term), expected);
        // One element fills abscoefA alone.
        let text = sky_map(
            "{'constant_term':r7,'exp_scale':r7,'exp_term':r7,'linear_term':r7,'width':r7}",
        );
        let environment = ViewerEnvironment::from_osd_string(&text);
        let sky = environment.and_then(|a| a.cycle.sky_frames.first().map(|(_, sky)| sky.clone()));
        assert_eq!(sky.map(|s| s.abscoef_a.constant_term), Some(7.0));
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
    fn sunlight_color_takes_four_three_or_nothing() {
        let sky_map = |value: &str| {
            format!(
                "<? llsd/notation ?>{{'day_cycle':{{'name':'n','frames':{{'s':{{'type':'sky','sunlight_color':{value}}}}},'tracks':[[],[],[],[],[]]}}}}"
            )
        };
        // Four components take the array whole.
        let environment = ViewerEnvironment::from_osd_string(&sky_map("[r0.1,r0.2,r0.3,r0.4]"));
        let sky = environment.and_then(|a| {
            a.cycle
                .sky_frames
                .first()
                .map(|(_, sky)| sky.sunlight_color)
        });
        assert_eq!(sky, Some([0.1, 0.2, 0.3, 0.4]));
        // Three fill a vector4 whose W stays 0.
        let environment = ViewerEnvironment::from_osd_string(&sky_map("[r0.1,r0.2,r0.3]"));
        let sky = environment.and_then(|a| {
            a.cycle
                .sky_frames
                .first()
                .map(|(_, sky)| sky.sunlight_color)
        });
        assert_eq!(sky, Some([0.1, 0.2, 0.3, 0.0]));
        // Any other length is the zero vector4.
        let environment = ViewerEnvironment::from_osd_string(&sky_map("[r0.1,r0.2]"));
        let sky = environment.and_then(|a| {
            a.cycle
                .sky_frames
                .first()
                .map(|(_, sky)| sky.sunlight_color)
        });
        assert_eq!(sky, Some([0.0, 0.0, 0.0, 0.0]));
        // A string never reaches the conversion: the default stays.
        let environment = ViewerEnvironment::from_osd_string(&sky_map("'0.1,0.2,0.3,0.4'"));
        let sky = environment.and_then(|a| {
            a.cycle
                .sky_frames
                .first()
                .map(|(_, sky)| sky.sunlight_color)
        });
        assert_eq!(sky, Some([0.7342, 0.7815, 0.9, 0.3]));
    }

    #[test]
    fn a_present_reflection_probe_ambiance_sets_the_flag_and_the_key() {
        // The flag comes from the key's presence, not its value: a string
        // reads 0 and still makes ToOSD write the key.
        let text = "<? llsd/notation ?>{'day_cycle':{'name':'n','frames':{'s':{'type':'sky','reflection_probe_ambiance':'x'}},'tracks':[[],[],[],[],[]]}}";
        let environment = ViewerEnvironment::from_osd_string(text).expect("the member parses");
        assert_eq!(
            (
                environment.cycle.sky_frames[0].1.has_ref_probe,
                environment.cycle.sky_frames[0].1.reflection_probe_ambiance
            ),
            (true, 0.0)
        );
        let serialized = environment.to_osd_string();
        assert!(
            serialized.contains("'reflection_probe_ambiance':r0"),
            "{serialized}"
        );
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
    fn as_uuid_falls_back_to_zero_and_never_throws() {
        use super::Osd;
        assert_eq!(
            super::as_uuid(&Osd::String(
                "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef".to_owned()
            ))
            .to_string(),
            "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef"
        );
        assert_eq!(
            super::as_uuid(&Osd::String("not-a-uuid".to_owned())),
            Uuid::nil()
        );
        assert_eq!(super::as_uuid(&Osd::Int(7)), Uuid::nil());
        assert_eq!(super::as_uuid(&Osd::Undef), Uuid::nil());
    }

    #[test]
    fn parse_uuid_follows_try_parse_and_parse_acceptance() {
        // TryParse: the tail after the fixed part must be spaces.
        assert!(parse_uuid("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef").is_some());
        assert!(parse_uuid("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef   ").is_some());
        assert!(parse_uuid("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3befx").is_none());
        // Parse ignores the tail entirely.
        assert!(parse_uuid_ignoring_tail("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3befx").is_some());
        // Both: the length gate, the leading spaces, the dash positions and
        // strict hex.
        assert!(parse_uuid("3c59f7fe9dc847f98aafa9dd1fbc3bef").is_some());
        assert!(parse_uuid("   3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef").is_some());
        assert!(parse_uuid("3c59f7fe9dc847f98aafa9dd1fbc3be").is_none());
        assert!(parse_uuid("3C59F7FE9DC847F98AAF A9DD1FBC3BEF").is_none());
        assert!(parse_uuid_ignoring_tail("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3beg").is_none());
        // The hyphenated form: the dash positions decide the path, and an
        // extra tail character is fine for Parse but refused by TryParse.
        assert!(parse_uuid_ignoring_tail("12345678-90ab-cdef-1234-567890abcdef").is_some());
        assert!(parse_uuid("12345678-90ab-cdef-1234-567890abcdef   ").is_some());
        assert!(parse_uuid_ignoring_tail("12345678-90ab-cdef-1234-567890abcdefc").is_some());
        assert!(parse_uuid("12345678-90ab-cdef-1234-567890abcdefc").is_none());
        // A dash at index 8 with a misplaced later dash fails the form.
        assert!(parse_uuid_ignoring_tail("1234567890ab-cdef-1234-567890abcdef").is_none());
        // Uppercase hex takes the same value as lowercase.
        let upper = parse_uuid("3C59F7FE-9DC8-47F9-8AAF-A9DD1FBC3BEF");
        let lower = parse_uuid("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef");
        assert_eq!(upper, lower);
        assert_eq!(
            lower.map(|id| id.to_string()),
            Some("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef".to_owned())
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

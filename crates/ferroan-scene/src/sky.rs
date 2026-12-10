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
//   Source/OpenSim.Framework/ViewerSky.cs
//   Source/OpenSim.Framework/ViewerEnvironment.cs (AzAlToRot 131-155,
//     convertFromAngles 157-164, Xrot 166-172, convertToAngles 174-210)
//   Source/OpenSim.Framework/Util.cs (AddToGatheredIds 3704-3709)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! One sky frame: `SkyData` and its two coefficient structs.
//!
//! `ViewerSky.cs` 33-463 at Pin10 `7dbaf74dd6`. `SkyData` carries the 36
//! public fields at 133-175, the six texture ids at 126-131 and the four
//! coefficient sets at 119-124. `AbsCoefData` 35-73 and `mCoefData` 75-117
//! (Rust `MCoefData`) each carry `ToOSD` and `FromOSD`. `FromWLOSD` 177-228
//! and `ToWLOSD` 230-260 are the legacy WindLight forms; `ToOSD` 262-324 and
//! `FromOSD` 326-452 are the asset form; `GatherAssets` 454-462 lists the
//! frame's textures.
//!
//! Both `From*OSD` take the frame name as an argument. It is the key the day
//! cycle stores the frame under (P5.80b, Q569b), not a map entry: `ToOSD`
//! writes no `name` key and `FromOSD` ignores any it finds, while `ToWLOSD`
//! writes the name the frame holds and `FromWLOSD` overwrites it with the
//! argument.
//!
//! The four `ViewerEnvironment` statics the WindLight forms call live here
//! because `SkyData` is their only caller at this pin. Q569b ports the rest of
//! `ViewerEnvironment.cs` and should move them to that class's module rather
//! than copy them.
//!
//! The frames are decoded from a stored cell and from asset bytes. Neither
//! bound is stated here: the cell and the asset read are bounded by P5.80b
//! (`region.environment-bytes`, `http.asset-body`, `asset.remote-body`) and the
//! nesting by `llsd.parsed-bytes`, `llsd.binary-depth`, `llsd.xml-depth` and
//! `llsd.notation-depth`. A frame holds the pin's own fixed 36 and 14 fields,
//! so this part adds no count bound and `docs/LIMITS.md` is unchanged.

use std::collections::BTreeMap;

use ferroan_llsd::Llsd;
use thiserror::Error;
use uuid::Uuid;

use crate::parcels::vector_text;

/// `OpenMetaverse.AssetType.Texture` as an `sbyte`, which is what
/// `Util.AddToGatheredIds` stores. The enum is in the `UtopiaSkye.OpenMetaverse.Types`
/// 1.2.9 package and not in the pin's tree, so the value is measured from the
/// pin through `tools/skywater-oracle`, which records it beside the frames.
pub const ASSET_TYPE_TEXTURE: i8 = 0;

/// `OpenMetaverse.Utils.TWO_PI`, `0x40c90fdb`.
const TWO_PI: f32 = std::f32::consts::TAU;

/// The tolerance `ViewerEnvironment.AzAlToRot` 133 and 139 pass to
/// `Utils.ApproxEqual`.
const ANGLE_TOLERANCE: f32 = 1e-3;

/// The smallest squared length `Vector3.Normalize` and `Quaternion.Normalize`
/// divide by. Measured against the pinned OpenMetaverse: a squared length of
/// `1e-6` exactly is left alone and one float above it is divided, so the test
/// is strict. See [`normalize3`] and [`normalize_quat`].
const NORMALISE_MIN_SQ: f32 = 1e-6;

/// The `NaN` bits `MathF.Asin` answers outside its domain.
const NET_ASIN_NAN: f32 = f32::from_bits(0x7fc0_0000);

/// What a frame read refuses.
///
/// Both variants are a C# throw the pin lets reach its caller: `SkyData` and
/// `WaterData` index whatever `osd as OSDMap` gave them without a null check,
/// and OpenMetaverse raises on a vector or rotation cast of a string its
/// `Parse` cannot read. Ferroan answers them instead of panicking, so the
/// caller that stores a cell can refuse the write the way `RegionLoaded` does.
#[derive(Clone, Debug, PartialEq, Eq, Error)]
pub enum FrameError {
    /// `ViewerSky.cs` 180 and `ViewerWater.cs` 54 cast the body to an
    /// `OSDMap` and index it, so a body that is not a map throws
    /// `NullReferenceException`.
    #[error("the environment frame body is not a map")]
    NotAMap,
    /// A string the pin's vector or rotation cast refuses. The cast is
    /// OpenMetaverse's implicit `OSD` operator, which for `OSDType.String`
    /// calls `Vector2.Parse`, `Vector3.Parse`, `Vector4.Parse` or
    /// `Quaternion.Parse` and throws `FormatException` (`Invalid Vector3`,
    /// `Invalid Vector4`, `Invalid Vector2`, `Invalid Quaternion`) only on
    /// text those reject; a well-formed string is the vector it names, so
    /// `<0.5, 0.5, 0.5>` in `cloud_color` reads as that vector and is not
    /// refused. `field` names the key and `kind` the cast.
    ///
    /// The pin raises `ArgumentOutOfRangeException` rather than
    /// `FormatException` on a text that ends immediately after the last
    /// separator it consumed (`"0.5,"` in a `Vector2` slot). Both refuse the
    /// frame and `ViewerDaycycle.cs` 172-175 catches everything, so the port
    /// answers this variant for either; the measurement is in
    /// `docs/found/Q569a.md`.
    #[error("{field} is a string the {kind} cast refuses")]
    InvalidVector {
        field: &'static str,
        kind: &'static str,
    },
}

/// `SkyData.AbsCoefData`, `ViewerSky.cs` 35-73.
///
/// The fields are declared in the pin's order, which is not the constructor's:
/// `AbsCoefData(w, expt, exps, lin, cons)` at 43 assigns `width`, `exp_term`,
/// `exp_scale`, `linear_term` and `constant_term` from those arguments in that
/// order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AbsCoefData {
    pub constant_term: f32,
    pub exp_scale: f32,
    pub exp_term: f32,
    pub linear_term: f32,
    pub width: f32,
}

/// `SkyData.mCoefData`, `ViewerSky.cs` 75-117.
///
/// The constructor at 84 is `mCoefData(w, expt, exps, lin, cons, ani)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MCoefData {
    pub anisotropy: f32,
    pub constant_term: f32,
    pub exp_scale: f32,
    pub exp_term: f32,
    pub linear_term: f32,
    pub width: f32,
}

impl AbsCoefData {
    /// `ToOSD`, 52-63: the five keys in the pin's order.
    fn to_osd(self) -> Llsd {
        let mut map = Llsd::new_map();
        map.insert("constant_term", self.constant_term);
        map.insert("exp_scale", self.exp_scale);
        map.insert("exp_term", self.exp_term);
        map.insert("linear_term", self.linear_term);
        map.insert("width", self.width);
        map
    }

    /// `FromOSD`, 65-72. The pin indexes the map directly, so a key it does
    /// not have reads as `OSDType.Unknown` and converts to `0`.
    ///
    /// The name is the pin's: `AbsCoefData.FromOSD` mutates the receiver, so
    /// this is not the constructor `from_*` usually names.
    #[allow(clippy::wrong_self_convention)]
    fn from_osd(&mut self, value: &Llsd) -> Result<(), FrameError> {
        let Some(map) = value.as_map() else {
            return Err(FrameError::NotAMap);
        };
        self.constant_term = indexed_f32(map, "constant_term");
        self.exp_scale = indexed_f32(map, "exp_scale");
        self.exp_term = indexed_f32(map, "exp_term");
        self.linear_term = indexed_f32(map, "linear_term");
        self.width = indexed_f32(map, "width");
        Ok(())
    }
}

impl MCoefData {
    /// `ToOSD`, 94-106: the six keys in the pin's order.
    fn to_osd(self) -> Llsd {
        let mut map = Llsd::new_map();
        map.insert("anisotropy", self.anisotropy);
        map.insert("constant_term", self.constant_term);
        map.insert("exp_scale", self.exp_scale);
        map.insert("exp_term", self.exp_term);
        map.insert("linear_term", self.linear_term);
        map.insert("width", self.width);
        map
    }

    /// `FromOSD`, 108-116, and the pin's name for the same mutator.
    #[allow(clippy::wrong_self_convention)]
    fn from_osd(&mut self, value: &Llsd) -> Result<(), FrameError> {
        let Some(map) = value.as_map() else {
            return Err(FrameError::NotAMap);
        };
        self.anisotropy = indexed_f32(map, "anisotropy");
        self.constant_term = indexed_f32(map, "constant_term");
        self.exp_scale = indexed_f32(map, "exp_scale");
        self.exp_term = indexed_f32(map, "exp_term");
        self.linear_term = indexed_f32(map, "linear_term");
        self.width = indexed_f32(map, "width");
        Ok(())
    }
}

/// `SkyData`, `ViewerSky.cs` 33-463.
///
/// A vector is `[f32; 3]`, `[f32; 2]` or `[f32; 4]` and a rotation is
/// `[f32; 4]` in OpenMetaverse's `X, Y, Z, W` order. `sunlight_color` is a
/// `Vector4` in the pin and stays one: the comment at 151 keeps it four wide
/// because every viewer expects four, and `FromOSD` 441-450 pads a three-wide
/// entry with a zero `W`.
#[derive(Clone, Debug, PartialEq)]
pub struct SkyData {
    // ViewerSky.cs 119-124.
    pub abscoef_a: AbsCoefData,
    pub abscoef_b: AbsCoefData,
    pub rayleigh_config: AbsCoefData,
    pub mie_config: MCoefData,
    // 126-131, the six texture ids.
    pub bloom_id: Uuid,
    pub cloud_id: Uuid,
    pub halo_id: Uuid,
    pub moon_id: Uuid,
    pub rainbow_id: Uuid,
    pub sun_id: Uuid,
    // 133-175, the 36 public fields.
    pub ambient: [f32; 3],
    pub blue_density: [f32; 3],
    pub blue_horizon: [f32; 3],
    pub cloud_color: [f32; 3],
    pub cloud_pos_density1: [f32; 3],
    pub cloud_pos_density2: [f32; 3],
    pub cloud_scale: f32,
    pub cloud_scroll_rate: [f32; 2],
    pub cloud_shadow: f32,
    pub density_multiplier: f32,
    pub distance_multiplier: f32,
    pub gamma: f32,
    pub glow: [f32; 3],
    pub haze_density: f32,
    pub haze_horizon: f32,
    pub max_y: f32,
    pub star_brightness: f32,
    pub sunlight_color: [f32; 4],
    pub name: String,
    pub cloud_variance: f32,
    pub dome_offset: f32,
    pub dome_radius: f32,
    pub droplet_radius: f32,
    pub ice_level: f32,
    pub has_ref_probe: bool,
    pub reflection_probe_ambiance: f32,
    pub moisture_level: f32,
    pub sky_bottom_radius: f32,
    pub sky_top_radius: f32,
    pub sun_arc_radians: f32,
    pub sun_rotation: [f32; 4],
    pub sun_scale: f32,
    pub moon_brightness: f32,
    pub moon_rotation: [f32; 4],
    pub moon_scale: f32,
    pub planet_radius: f32,
}

impl Default for SkyData {
    // `-6.6666667e-5` is the pin's own literal at `ViewerSky.cs` 121. Clippy
    // asks for seven digits, which is a different text; both name the same
    // `f32`, and the port keeps the pin's.
    #[allow(clippy::excessive_precision)]
    /// The field initialisers at `ViewerSky.cs` 119-175. The three
    /// `AbsCoefData` and the one `mCoefData` are built there through their own
    /// constructors, whose argument order is not the field order.
    fn default() -> Self {
        Self {
            // new(25000f, 0, 0, 0, 0)
            abscoef_a: AbsCoefData {
                constant_term: 0.0,
                exp_scale: 0.0,
                exp_term: 0.0,
                linear_term: 0.0,
                width: 25000.0,
            },
            // new(0, 0, 0, -6.6666667e-5f, 1f)
            abscoef_b: AbsCoefData {
                constant_term: 1.0,
                exp_scale: 0.0,
                exp_term: 0.0,
                linear_term: -6.6666667e-5,
                width: 0.0,
            },
            // new(0, 1, -1.25e-4f, 0, 0)
            rayleigh_config: AbsCoefData {
                constant_term: 0.0,
                exp_scale: -1.25e-4,
                exp_term: 1.0,
                linear_term: 0.0,
                width: 0.0,
            },
            // new(0, 1f, -8.333333e-4f, 0, 0, 0.8f)
            mie_config: MCoefData {
                anisotropy: 0.8,
                constant_term: 0.0,
                exp_scale: -8.333333e-4,
                exp_term: 1.0,
                linear_term: 0.0,
                width: 0.0,
            },
            bloom_id: uuid::uuid!("3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef"),
            cloud_id: uuid::uuid!("1dc1368f-e8fe-f02d-a08d-9d9f11c1af6b"),
            halo_id: uuid::uuid!("12149143-f599-91a7-77ac-b52a3c0f59cd"),
            moon_id: uuid::uuid!("ec4b9f0b-d008-45c6-96a4-01dd947ac621"),
            rainbow_id: uuid::uuid!("11b4c57c-56b3-04ed-1f82-2004363882e4"),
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
            name: "DefaultSky".to_owned(),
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
}

impl SkyData {
    /// `ToOSD`, 262-324. The keys are in the pin's order, which is alphabetical
    /// only up to `sunlight_color`: `mie_config`, `rayleigh_config` and `type`
    /// follow it. `reflection_probe_ambiance` is written only when
    /// `HasRefProbe` is set, at 320-321.
    pub fn to_osd(&self) -> Llsd {
        let mut haze = Llsd::new_map();
        haze.insert("ambient", vec3_to_osd(self.ambient));
        haze.insert("blue_density", vec3_to_osd(self.blue_density));
        haze.insert("blue_horizon", vec3_to_osd(self.blue_horizon));
        haze.insert("density_multiplier", self.density_multiplier);
        haze.insert("distance_multiplier", self.distance_multiplier);
        haze.insert("haze_density", self.haze_density);
        haze.insert("haze_horizon", self.haze_horizon);

        let mut map = Llsd::new_map();
        map.insert(
            "absorption_config",
            Llsd::Array(vec![self.abscoef_a.to_osd(), self.abscoef_b.to_osd()]),
        );
        map.insert("bloom_id", self.bloom_id);
        map.insert("cloud_color", vec3_to_osd(self.cloud_color));
        map.insert("cloud_id", self.cloud_id);
        map.insert("cloud_pos_density1", vec3_to_osd(self.cloud_pos_density1));
        map.insert("cloud_pos_density2", vec3_to_osd(self.cloud_pos_density2));
        map.insert("cloud_scale", self.cloud_scale);
        map.insert("cloud_scroll_rate", vec2_to_osd(self.cloud_scroll_rate));
        map.insert("cloud_shadow", self.cloud_shadow);
        map.insert("cloud_variance", self.cloud_variance);
        map.insert("dome_offset", self.dome_offset);
        map.insert("dome_radius", self.dome_radius);
        map.insert("droplet_radius", self.droplet_radius);
        map.insert("gamma", self.gamma);
        map.insert("glow", vec3_to_osd(self.glow));
        map.insert("halo_id", self.halo_id);
        map.insert("ice_level", self.ice_level);
        map.insert("legacy_haze", haze);
        map.insert("max_y", self.max_y);
        map.insert("moisture_level", self.moisture_level);
        map.insert("moon_brightness", self.moon_brightness);
        map.insert("moon_id", self.moon_id);
        map.insert("moon_rotation", vec4_to_osd(self.moon_rotation));
        map.insert("moon_scale", self.moon_scale);
        map.insert("planet_radius", self.planet_radius);
        map.insert("rainbow_id", self.rainbow_id);
        map.insert("sky_bottom_radius", self.sky_bottom_radius);
        map.insert("sky_top_radius", self.sky_top_radius);
        map.insert("star_brightness", self.star_brightness);
        map.insert("sun_arc_radians", self.sun_arc_radians);
        map.insert("sun_id", self.sun_id);
        map.insert("sun_rotation", vec4_to_osd(self.sun_rotation));
        map.insert("sun_scale", self.sun_scale);
        map.insert("sunlight_color", vec4_to_osd(self.sunlight_color));
        map.insert("mie_config", Llsd::Array(vec![self.mie_config.to_osd()]));
        map.insert(
            "rayleigh_config",
            Llsd::Array(vec![self.rayleigh_config.to_osd()]),
        );
        map.insert("type", "sky");
        if self.has_ref_probe {
            map.insert("reflection_probe_ambiance", self.reflection_probe_ambiance);
        }
        map
    }

    /// `FromOSD`, 326-452. Every key is read through `TryGetValue`, so an
    /// absent key leaves the field it would have written alone, while a key
    /// present with a value of another type writes what that value converts
    /// to.
    ///
    /// `absorption_config` 329-337 is the pin's defect and is reproduced: the
    /// second element of the array is read into `abscoef_a` again at 335, so
    /// `abscoef_b` keeps whatever it held. `mie_config` and `rayleigh_config`
    /// read only their first element. `sunlight_color` 441-450 takes a
    /// four-wide entry as it stands and any other array as a three-wide one
    /// with a zero `W`.
    pub fn from_osd(&mut self, name: &str, map: &Llsd) -> Result<(), FrameError> {
        let Some(entries) = map.as_map() else {
            return Err(FrameError::NotAMap);
        };
        if let Some(Llsd::Array(absorption)) = entries.get("absorption_config")
            && let Some(first) = absorption.first()
        {
            self.abscoef_a.from_osd(first)?;
            if absorption.len() > 1 {
                self.abscoef_a.from_osd(&absorption[1])?;
            }
        }
        if entries.contains_key("bloom_id") {
            self.bloom_id = osd_uuid(Some(&entries["bloom_id"]));
        }
        if entries.contains_key("cloud_color") {
            self.cloud_color =
                vec3_from_osd(Some(&entries["cloud_color"]), "cloud_color", "Vector3")?;
        }
        if entries.contains_key("cloud_id") {
            self.cloud_id = osd_uuid(Some(&entries["cloud_id"]));
        }
        if entries.contains_key("cloud_pos_density1") {
            self.cloud_pos_density1 = vec3_from_osd(
                Some(&entries["cloud_pos_density1"]),
                "cloud_pos_density1",
                "Vector3",
            )?;
        }
        if entries.contains_key("cloud_pos_density2") {
            self.cloud_pos_density2 = vec3_from_osd(
                Some(&entries["cloud_pos_density2"]),
                "cloud_pos_density2",
                "Vector3",
            )?;
        }
        if entries.contains_key("cloud_scale") {
            self.cloud_scale = entries["cloud_scale"].as_f32();
        }
        if entries.contains_key("cloud_scroll_rate") {
            self.cloud_scroll_rate = vec2_from_osd(
                Some(&entries["cloud_scroll_rate"]),
                "cloud_scroll_rate",
                "Vector2",
            )?;
        }
        if entries.contains_key("cloud_shadow") {
            self.cloud_shadow = entries["cloud_shadow"].as_f32();
        }
        if entries.contains_key("cloud_variance") {
            self.cloud_variance = entries["cloud_variance"].as_f32();
        }
        if entries.contains_key("dome_offset") {
            self.dome_offset = entries["dome_offset"].as_f32();
        }
        if entries.contains_key("dome_radius") {
            self.dome_radius = entries["dome_radius"].as_f32();
        }
        if entries.contains_key("droplet_radius") {
            self.droplet_radius = entries["droplet_radius"].as_f32();
        }
        if entries.contains_key("gamma") {
            self.gamma = entries["gamma"].as_f32();
        }
        if entries.contains_key("glow") {
            self.glow = vec3_from_osd(Some(&entries["glow"]), "glow", "Vector3")?;
        }
        if entries.contains_key("halo_id") {
            self.halo_id = osd_uuid(Some(&entries["halo_id"]));
        }
        if entries.contains_key("ice_level") {
            self.ice_level = entries["ice_level"].as_f32();
        }
        // 371-375 sets HasRefProbe and never clears it.
        if entries.contains_key("reflection_probe_ambiance") {
            self.reflection_probe_ambiance = entries["reflection_probe_ambiance"].as_f32();
            self.has_ref_probe = true;
        }
        if let Some(Llsd::Map(haze)) = entries.get("legacy_haze") {
            if haze.contains_key("ambient") {
                self.ambient = vec3_from_osd(Some(&haze["ambient"]), "ambient", "Vector3")?;
            }
            if haze.contains_key("blue_density") {
                self.blue_density =
                    vec3_from_osd(Some(&haze["blue_density"]), "blue_density", "Vector3")?;
            }
            if haze.contains_key("blue_horizon") {
                self.blue_horizon =
                    vec3_from_osd(Some(&haze["blue_horizon"]), "blue_horizon", "Vector3")?;
            }
            if haze.contains_key("density_multiplier") {
                self.density_multiplier = haze["density_multiplier"].as_f32();
            }
            if haze.contains_key("distance_multiplier") {
                self.distance_multiplier = haze["distance_multiplier"].as_f32();
            }
            if haze.contains_key("haze_density") {
                self.haze_density = haze["haze_density"].as_f32();
            }
            if haze.contains_key("haze_horizon") {
                self.haze_horizon = haze["haze_horizon"].as_f32();
            }
        }
        if entries.contains_key("max_y") {
            self.max_y = entries["max_y"].as_f32();
        }
        if let Some(Llsd::Array(mie)) = entries.get("mie_config")
            && let Some(first) = mie.first()
        {
            self.mie_config.from_osd(first)?;
        }
        if entries.contains_key("moisture_level") {
            self.moisture_level = entries["moisture_level"].as_f32();
        }
        if entries.contains_key("moon_brightness") {
            self.moon_brightness = entries["moon_brightness"].as_f32();
        }
        if entries.contains_key("moon_id") {
            self.moon_id = osd_uuid(Some(&entries["moon_id"]));
        }
        if entries.contains_key("moon_rotation") {
            self.moon_rotation = quat_from_osd(
                Some(&entries["moon_rotation"]),
                "moon_rotation",
                "Quaternion",
            )?;
        }
        if entries.contains_key("moon_scale") {
            self.moon_scale = entries["moon_scale"].as_f32();
        }
        if entries.contains_key("planet_radius") {
            self.planet_radius = entries["planet_radius"].as_f32();
        }
        if entries.contains_key("rainbow_id") {
            self.rainbow_id = osd_uuid(Some(&entries["rainbow_id"]));
        }
        if let Some(Llsd::Array(rayleigh)) = entries.get("rayleigh_config")
            && let Some(first) = rayleigh.first()
        {
            self.rayleigh_config.from_osd(first)?;
        }
        if entries.contains_key("sky_bottom_radius") {
            self.sky_bottom_radius = entries["sky_bottom_radius"].as_f32();
        }
        if entries.contains_key("sky_top_radius") {
            self.sky_top_radius = entries["sky_top_radius"].as_f32();
        }
        if entries.contains_key("star_brightness") {
            self.star_brightness = entries["star_brightness"].as_f32();
        }
        if entries.contains_key("sun_arc_radians") {
            self.sun_arc_radians = entries["sun_arc_radians"].as_f32();
        }
        if entries.contains_key("sun_id") {
            self.sun_id = osd_uuid(Some(&entries["sun_id"]));
        }
        if entries.contains_key("sun_rotation") {
            self.sun_rotation =
                quat_from_osd(Some(&entries["sun_rotation"]), "sun_rotation", "Quaternion")?;
        }
        if entries.contains_key("sun_scale") {
            self.sun_scale = entries["sun_scale"].as_f32();
        }
        if let Some(Llsd::Array(sunlight)) = entries.get("sunlight_color") {
            if sunlight.len() == 4 {
                self.sunlight_color =
                    vec4_from_osd(Some(&entries["sunlight_color"]), "sunlight_color")?;
            } else {
                let three = vec3_from_osd(
                    Some(&entries["sunlight_color"]),
                    "sunlight_color",
                    "Vector3",
                )?;
                self.sunlight_color = [three[0], three[1], three[2], 0.0];
            }
        }
        self.name = name.to_owned();
        Ok(())
    }

    /// `ToWLOSD`, 230-260. The legacy WindLight body: the seven `Vector3`s
    /// travel as `new Vector4(…, 1)` and the eight bare scalars —
    /// `cloud_scale`, `cloud_shadow`, `density_multiplier`,
    /// `distance_multiplier`, `gamma`, `haze_density`, `haze_horizon` and
    /// `max_y` — as `new Vector4(value, 0, 0, 1)`, while `cloud_scroll_rate`
    /// carries the ten the viewer's form adds as a two-wide entry at 242.
    /// `east_angle`, `sun_angle` and `lightnorm` come from
    /// [`convert_to_angles`]; `star_brightness` is divided by 250 at 255; and
    /// the name is written here and nowhere in [`Self::to_osd`].
    pub fn to_wlosd(&self) -> Llsd {
        let (sun_angle, east_angle, lightnorm) = convert_to_angles(self);
        let mut map = Llsd::new_map();
        map.insert("ambient", vec4_of(self.ambient, 1.0));
        map.insert("blue_density", vec4_of(self.blue_density, 1.0));
        map.insert("blue_horizon", vec4_of(self.blue_horizon, 1.0));
        map.insert("cloud_color", vec4_of(self.cloud_color, 1.0));
        map.insert("cloud_pos_density1", vec4_of(self.cloud_pos_density1, 1.0));
        map.insert("cloud_pos_density2", vec4_of(self.cloud_pos_density2, 1.0));
        map.insert("cloud_scale", vec4_of([self.cloud_scale, 0.0, 0.0], 1.0));
        map.insert(
            "cloud_scroll_rate",
            vec2_to_osd([
                self.cloud_scroll_rate[0] + 10.0,
                self.cloud_scroll_rate[1] + 10.0,
            ]),
        );
        map.insert("cloud_shadow", vec4_of([self.cloud_shadow, 0.0, 0.0], 1.0));
        map.insert(
            "density_multiplier",
            vec4_of([self.density_multiplier, 0.0, 0.0], 1.0),
        );
        map.insert(
            "distance_multiplier",
            vec4_of([self.distance_multiplier, 0.0, 0.0], 1.0),
        );
        map.insert("east_angle", east_angle);
        map.insert(
            "enable_cloud_scroll",
            Llsd::Array(vec![
                Llsd::from(self.cloud_scroll_rate[0] != 0.0),
                Llsd::from(self.cloud_scroll_rate[1] != 0.0),
            ]),
        );
        map.insert("gamma", vec4_of([self.gamma, 0.0, 0.0], 1.0));
        map.insert("glow", vec4_of(self.glow, 1.0));
        map.insert("haze_density", vec4_of([self.haze_density, 0.0, 0.0], 1.0));
        map.insert("haze_horizon", vec4_of([self.haze_horizon, 0.0, 0.0], 1.0));
        map.insert("lightnorm", vec4_to_osd(lightnorm));
        map.insert("max_y", vec4_of([self.max_y, 0.0, 0.0], 1.0));
        map.insert("name", self.name.as_str());
        map.insert("star_brightness", self.star_brightness / 250.0);
        map.insert("sun_angle", sun_angle);
        map.insert("sunlight_color", vec4_to_osd(self.sunlight_color));
        map
    }

    /// `FromWLOSD`, 177-228. The pin indexes the body directly, so a key it
    /// does not have reads as `OSDType.Unknown` and converts to zero, and a
    /// body that is not a map is a null it dereferences. Sixteen of the body's
    /// eighteen vector slots go through the four-wide `Vector4` cast — the
    /// fifteen `v4tmp` reads at 182-221 and `sunlight_color` at 224 — so a
    /// three-wide entry converts to zeros rather than to its own components.
    /// The other two are `Vector2`: `cloud_scroll_rate` at 196 and
    /// `enable_cloud_scroll` at 206. Every WindLight body the recording holds
    /// carries both, and `scroll-off-x` and `scroll-off-both` turn one or both
    /// components off through the booleans at 207-210, and the recording's
    /// `enable-cloud-scroll-string` is the one body that puts a string in a
    /// `Vector2` slot. `cloud_scroll_rate` loses the ten at 197-198 before
    /// `enable_cloud_scroll` can zero a component, and `star_brightness` gains
    /// the 250 at 222. `lightnorm` is the one slot [`Self::to_wlosd`] writes
    /// that this never reads: 219 is commented out, so a round trip recomputes
    /// it from the angles rather than carrying it across.
    pub fn from_wlosd(&mut self, name: &str, osd: &Llsd) -> Result<(), FrameError> {
        let Some(map) = osd.as_map() else {
            return Err(FrameError::NotAMap);
        };
        self.ambient = wl_vec3(map.get("ambient"), "ambient")?;
        self.blue_density = wl_vec3(map.get("blue_density"), "blue_density")?;
        self.blue_horizon = wl_vec3(map.get("blue_horizon"), "blue_horizon")?;
        self.cloud_color = wl_vec3(map.get("cloud_color"), "cloud_color")?;
        self.cloud_pos_density1 = wl_vec3(map.get("cloud_pos_density1"), "cloud_pos_density1")?;
        self.cloud_pos_density2 = wl_vec3(map.get("cloud_pos_density2"), "cloud_pos_density2")?;
        self.cloud_scale = wl_vec4(map.get("cloud_scale"), "cloud_scale")?[0];
        self.cloud_scroll_rate =
            vec2_from_osd(map.get("cloud_scroll_rate"), "cloud_scroll_rate", "Vector2")?;
        self.cloud_scroll_rate[0] -= 10.0;
        self.cloud_scroll_rate[1] -= 10.0;
        self.cloud_shadow = wl_vec4(map.get("cloud_shadow"), "cloud_shadow")?[0];
        self.density_multiplier = wl_vec4(map.get("density_multiplier"), "density_multiplier")?[0];
        self.distance_multiplier =
            wl_vec4(map.get("distance_multiplier"), "distance_multiplier")?[0];
        let enable = vec2_from_osd(
            map.get("enable_cloud_scroll"),
            "enable_cloud_scroll",
            "Vector2",
        )?;
        if enable[0] == 0.0 {
            self.cloud_scroll_rate[0] = 0.0;
        }
        if enable[1] == 0.0 {
            self.cloud_scroll_rate[1] = 0.0;
        }
        self.gamma = wl_vec4(map.get("gamma"), "gamma")?[0];
        self.glow = wl_vec3(map.get("glow"), "glow")?;
        self.haze_density = wl_vec4(map.get("haze_density"), "haze_density")?[0];
        self.haze_horizon = wl_vec4(map.get("haze_horizon"), "haze_horizon")?[0];
        self.max_y = wl_vec4(map.get("max_y"), "max_y")?[0];
        self.star_brightness = indexed_f32(map, "star_brightness") * 250.0;
        self.sunlight_color = wl_vec4(map.get("sunlight_color"), "sunlight_color")?;
        convert_from_angles(
            self,
            indexed_f32(map, "sun_angle"),
            indexed_f32(map, "east_angle"),
        );
        self.name = name.to_owned();
        Ok(())
    }

    /// `GatherAssets`, 454-462, through `Util.AddToGatheredIds`
    /// (`Util.cs` 3704-3709): a zero id is skipped and every other id is
    /// written with its type, replacing what the collection already held.
    pub fn gather_assets(&self, gathered: &mut BTreeMap<Uuid, i8>) {
        add_to_gathered(gathered, self.bloom_id);
        add_to_gathered(gathered, self.cloud_id);
        add_to_gathered(gathered, self.halo_id);
        add_to_gathered(gathered, self.moon_id);
        add_to_gathered(gathered, self.rainbow_id);
        add_to_gathered(gathered, self.sun_id);
    }
}

/// `Util.AddToGatheredIds`, `Util.cs` 3704-3709.
pub(crate) fn add_to_gathered(gathered: &mut BTreeMap<Uuid, i8>, id: Uuid) {
    if id.is_nil() {
        return;
    }
    gathered.insert(id, ASSET_TYPE_TEXTURE);
}

/// `ViewerEnvironment.AzAlToRot`, 131-155.
fn az_al_to_rot(az: f32, al: f32) -> [f32; 4] {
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
fn convert_from_angles(sky: &mut SkyData, sun_angle: f32, east_angle: f32) {
    let az = -east_angle;
    let al = sun_angle;
    sky.sun_rotation = az_al_to_rot(az, al);
    sky.moon_rotation = az_al_to_rot(az, al + std::f32::consts::PI);
}

/// `ViewerEnvironment.Xrot`, 166-172.
fn x_rot(rot: &[f32; 4]) -> [f32; 3] {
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
fn convert_to_angles(sky: &SkyData) -> (f32, f32, [f32; 4]) {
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
fn approx_equal(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

/// `MathF.Asin`. Measured against `OpenMetaverse.Types` 1.2.9 over 4139
/// inputs: inside `[-1, 1]` Rust's and .NET's agree on every one, and outside
/// it .NET answers a positive `NaN` for a finite argument and for either
/// infinity while libm answers a negative one. A `NaN` argument comes back
/// unchanged on both.
fn dotnet_asin(value: f32) -> f32 {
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
fn normalize3(value: [f32; 3]) -> [f32; 3] {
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
fn normalize_quat(value: &mut [f32; 4]) {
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

/// An `OSD` read as OpenMetaverse's `Vector3` by the asset form's direct
/// assignment: an array of exactly three, each component a float, and
/// `<0, 0, 0>` for any other value. A string is not refused outright: the
/// implicit cast reaches `OSD.AsVector3`, which for `OSDType.String` calls
/// `Vector3.Parse`, so the text reads as the vector it names and is refused
/// only where the pin's `Parse` throws.
pub(crate) fn vec3_from_osd(
    value: Option<&Llsd>,
    field: &'static str,
    kind: &'static str,
) -> Result<[f32; 3], FrameError> {
    match value {
        None => Ok([0.0, 0.0, 0.0]),
        Some(Llsd::String(text)) => {
            vector_text::vector3(text).ok_or(FrameError::InvalidVector { field, kind })
        }
        Some(Llsd::Array(entries)) if entries.len() == 3 => Ok([
            entries[0].as_f32(),
            entries[1].as_f32(),
            entries[2].as_f32(),
        ]),
        _ => Ok([0.0, 0.0, 0.0]),
    }
}

/// The `Vector4` form of [`vec3_from_osd`]: an array of exactly four, and
/// `<0, 0, 0, 0>` otherwise. A string goes through `Vector4.Parse`, which
/// takes exactly four components.
pub(crate) fn vec4_from_osd(
    value: Option<&Llsd>,
    field: &'static str,
) -> Result<[f32; 4], FrameError> {
    match value {
        None => Ok([0.0, 0.0, 0.0, 0.0]),
        Some(Llsd::String(text)) => vector_text::vector4(text).ok_or(FrameError::InvalidVector {
            field,
            kind: "Vector4",
        }),
        Some(Llsd::Array(entries)) if entries.len() == 4 => Ok([
            entries[0].as_f32(),
            entries[1].as_f32(),
            entries[2].as_f32(),
            entries[3].as_f32(),
        ]),
        _ => Ok([0.0, 0.0, 0.0, 0.0]),
    }
}

/// The `Vector2` form: an array of exactly two, and `<0, 0>` otherwise. A
/// string goes through `Vector2.Parse`, the one cast that does not stop its
/// last component at an ASCII space.
pub(crate) fn vec2_from_osd(
    value: Option<&Llsd>,
    field: &'static str,
    kind: &'static str,
) -> Result<[f32; 2], FrameError> {
    match value {
        None => Ok([0.0, 0.0]),
        Some(Llsd::String(text)) => {
            vector_text::vector2(text).ok_or(FrameError::InvalidVector { field, kind })
        }
        Some(Llsd::Array(entries)) if entries.len() == 2 => {
            Ok([entries[0].as_f32(), entries[1].as_f32()])
        }
        _ => Ok([0.0, 0.0]),
    }
}

/// OpenMetaverse's `Quaternion` cast: an array of exactly four read as
/// `X, Y, Z, W`, and the identity `(0, 0, 0, 1)` for any other value. A
/// four-wide array of non-numbers reads as four zeros, which is what the pin
/// does, not the identity. A string goes through `Quaternion.Parse`, which
/// takes at most four components and derives a `W` of its own from the three
/// when the text closes the third with a `>`.
pub(crate) fn quat_from_osd(
    value: Option<&Llsd>,
    field: &'static str,
    kind: &'static str,
) -> Result<[f32; 4], FrameError> {
    match value {
        None => Ok([0.0, 0.0, 0.0, 1.0]),
        Some(Llsd::String(text)) => {
            vector_text::quaternion(text).ok_or(FrameError::InvalidVector { field, kind })
        }
        Some(Llsd::Array(entries)) if entries.len() == 4 => Ok([
            entries[0].as_f32(),
            entries[1].as_f32(),
            entries[2].as_f32(),
            entries[3].as_f32(),
        ]),
        _ => Ok([0.0, 0.0, 0.0, 1.0]),
    }
}

/// The WindLight body's four-wide read, `Vector4 v4tmp = map[key]` at
/// `ViewerSky.cs` 182-221 and the implicit `sunlight_color` cast at 224: an
/// array of exactly four, `<0, 0, 0, 0>` for any other value, and
/// [`FrameError::InvalidVector`] for a string `Vector4.Parse` refuses.
pub(crate) fn wl_vec4(value: Option<&Llsd>, field: &'static str) -> Result<[f32; 4], FrameError> {
    vec4_from_osd(value, field)
}

/// The same read with the `W` dropped, which is what `new Vector3(v4tmp.X,
/// v4tmp.Y, v4tmp.Z)` at 183, 185, 187, 189, 191, 193 and 214 does.
fn wl_vec3(value: Option<&Llsd>, field: &'static str) -> Result<[f32; 3], FrameError> {
    let four = wl_vec4(value, field)?;
    Ok([four[0], four[1], four[2]])
}

/// The pin's `map[key]` for a scalar: a key the map does not have reads as
/// `OSDType.Unknown`, which converts to `0`.
pub(crate) fn indexed_f32(map: &ferroan_llsd::Map, key: &str) -> f32 {
    map.get(key).map_or(0.0, ferroan_llsd::Llsd::as_f32)
}

/// An `OSD` read as OpenMetaverse's `UUID` by a frame's id field. Two forms
/// have an answer of their own and every other form is nil:
///
/// * a uuid is itself, and a string goes through [`crate::objects::omv_uuid`],
///   which is the `UUID.TryParse` rule Q33a measured — dashed or compact hex
///   with ASCII space padding, and nil for a brace, a `urn:uuid:` prefix, a tab
///   or any other length. [`Llsd::as_uuid`] accepts the braced and upper-case
///   spellings the pin refuses, so the string form is narrowed here.
/// * **everything else is nil, and the binary form is the one that matters.**
///   Measured against OpenMetaverse 1.2.9's `OSD`-to-`UUID` operator, which
///   `ViewerSky.cs` 339, 343, 367, 409, 417 and 435 and `ViewerWater.cs` 119
///   each run by writing `bloom_id = otmp;` with `otmp` an `OSD`: an integer, a
///   real, a boolean, a date, a uri, an array and a map all answer `UUID.Zero`,
///   and so does a binary — including sixteen bytes that are a uuid's own in
///   big-endian order. [`Llsd::as_uuid`] parses those bytes with
///   `Uuid::from_slice`, so deferring to it would read an id the pin refuses.
///   The forms are named here rather than left to a shared crate's fallback,
///   which no other caller of this function can afford to change.
///
/// `None` is the WindLight form's `map[key]` on a key the body does not carry,
/// which the pin answers `UUID.Zero` for too; `ViewerWater.cs` 59 is the one
/// read that can reach it. `fixtures/skywater/frames.json` records all of it
/// across `uuid-forms`, `id-forms-binary`, `id-forms-other` and
/// `transparent-texture-binary` on the sky side, `windlight-one-key` on the
/// water side, and `docs/found/Q569a.md` records the divergence.
pub(crate) fn osd_uuid(value: Option<&Llsd>) -> Uuid {
    match value {
        Some(Llsd::String(text)) => crate::objects::omv_uuid(text),
        Some(Llsd::Uuid(uuid)) => *uuid,
        _ => Uuid::nil(),
    }
}

pub(crate) fn vec3_to_osd(value: [f32; 3]) -> Llsd {
    Llsd::Array(value.into_iter().map(Llsd::from).collect())
}

pub(crate) fn vec2_to_osd(value: [f32; 2]) -> Llsd {
    Llsd::Array(value.into_iter().map(Llsd::from).collect())
}

pub(crate) fn vec4_to_osd(value: [f32; 4]) -> Llsd {
    Llsd::Array(value.into_iter().map(Llsd::from).collect())
}

/// A three-wide vector written as the four-wide form the WindLight body uses,
/// with the pin's `1` in `W`.
pub(crate) fn vec4_of(value: [f32; 3], w: f32) -> Llsd {
    vec4_to_osd([value[0], value[1], value[2], w])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[allow(clippy::excessive_precision)]
    fn the_defaults_are_the_pins_field_initialisers() {
        // ViewerSky.cs 119-175. `fixtures/skywater/frames.json` records the
        // pin's own defaults; this test pins the literals the port writes.
        let sky = SkyData::default();
        assert_eq!(sky.abscoef_a.width, 25000.0);
        assert_eq!(sky.abscoef_b.constant_term, 1.0);
        assert_eq!(
            sky.abscoef_b.linear_term.to_bits(),
            (-6.6666667e-5f32).to_bits()
        );
        assert_eq!(sky.rayleigh_config.exp_scale, -1.25e-4);
        assert_eq!(sky.rayleigh_config.exp_term, 1.0);
        assert_eq!(sky.mie_config.anisotropy, 0.8);
        assert_eq!(sky.mie_config.exp_scale, -8.333333e-4);
        assert_eq!(
            sky.bloom_id.to_string(),
            "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef"
        );
        assert_eq!(sky.sun_id, Uuid::nil());
        assert_eq!(sky.sunlight_color, [0.7342, 0.7815, 0.9, 0.3]);
        assert_eq!(sky.name, "DefaultSky");
        assert_eq!(sky.sun_rotation, [0.0, -0.3824995, 0.0, 0.9239557]);
        assert_eq!(sky.moon_rotation, [0.0, 0.9239557, 0.0, 0.3824995]);
        assert!(!sky.has_ref_probe);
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
        let sky = SkyData {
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

    #[test]
    fn a_string_where_a_vector_belongs_is_refused_only_where_the_parse_throws() {
        let mut sky = SkyData::default();
        let value = Llsd::Map(ferroan_llsd::Map::from_iter([(
            "cloud_color".to_owned(),
            Llsd::from("not a vector"),
        )]));
        assert_eq!(
            sky.from_osd("S", &value),
            Err(FrameError::InvalidVector {
                field: "cloud_color",
                kind: "Vector3"
            })
        );
        // The other side of the same cast. The implicit `OSD` operators reach
        // `Vector3.Parse` and its siblings for a string, so well-formed text
        // is the vector it names and `docs/found/Q569a.md` records the
        // measurement. `fixtures/skywater/frames.json` carries the pin's own
        // answer for each of these through a full read; the literals here are
        // the ones the recording holds.
        let well_formed = Llsd::Map(ferroan_llsd::Map::from_iter([
            ("cloud_color".to_owned(), Llsd::from("<0.5, 0.5, 0.5>")),
            (
                "cloud_pos_density1".to_owned(),
                Llsd::from("0.25, 0.5, 0.75"),
            ),
            ("sun_rotation".to_owned(), Llsd::from("<0, 0, 0>")),
            ("moon_rotation".to_owned(), Llsd::from("<0.5, 0.5, 0.5>")),
            ("cloud_scroll_rate".to_owned(), Llsd::from("<3, -4>")),
        ]));
        sky.from_osd("S", &well_formed)
            .expect("every string parses");
        assert_eq!(sky.cloud_color, [0.5, 0.5, 0.5]);
        assert_eq!(sky.cloud_pos_density1, [0.25, 0.5, 0.75]);
        // A three-component rotation derives its `W`: `1 - X*X - Y*Y - Z*Z`
        // subtracted in that order, `sqrt` of it above `1e-6f` and `0` at or
        // below. `<2, 0, 0>` is the clamp and `<0, 0, 0>` the identity.
        assert_eq!(sky.sun_rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(sky.moon_rotation, [0.5, 0.5, 0.5, 0.5]);
        assert_eq!(sky.cloud_scroll_rate, [3.0, -4.0]);

        let mut windlight = SkyData::default();
        let four_wide = Llsd::Map(ferroan_llsd::Map::from_iter([(
            "ambient".to_owned(),
            Llsd::from("<1, 1, 1, 1>"),
        )]));
        windlight
            .from_wlosd("S", &four_wide)
            .expect("Vector4.Parse reads it");
        // The WindLight form drops the `W` into a three-wide field.
        assert_eq!(windlight.ambient, [1.0, 1.0, 1.0]);
        let three_wide = Llsd::Map(ferroan_llsd::Map::from_iter([(
            "ambient".to_owned(),
            Llsd::from("<1, 2, 3>"),
        )]));
        assert_eq!(
            windlight.from_wlosd("S", &three_wide),
            Err(FrameError::InvalidVector {
                field: "ambient",
                kind: "Vector4"
            })
        );
        assert_eq!(
            sky.from_wlosd("S", &Llsd::from(1)),
            Err(FrameError::NotAMap)
        );
    }

    /// A divergence from the pin, pinned where the code is so it cannot be
    /// forgotten. `ViewerSky.cs` 349, 363 and 430 assign `cloud_scale`, `gamma`
    /// and `star_brightness` straight from the OSD, and the pin coerces the OSD
    /// with .NET's `float.TryParse` under the server's culture while the port
    /// reads every scalar float slot through `Llsd::as_f32`, whose String arm is a
    /// Rust parse. Over the fourteen texts `docs/found/Q569a.md`'s scalar float
    /// bullet records, the port agrees on eight; the first four rows here are the
    /// divergences and the last two are agreements, so the test is not only ever
    /// asserting a failure. [D177](../../../docs/DECISIONS.md) records why the
    /// coercion is not landed and what landing it needs.
    ///
    /// What this test checks is the port's column, so a change on the port's side
    /// turns it red. The pin's column is not read by the assertion: it is the
    /// answer measured through `SkyData.FromOSD` against the assemblies the pin
    /// ships, written down here and in `docs/found/Q569a.md`, and re-measuring it
    /// means running that C# again, which no test in this tree does. A change on
    /// the pin's side would therefore not turn this red.
    #[test]
    fn a_scalar_float_slot_diverges_from_the_pin_as_d177_records() {
        // The text, the bits the port answers, the bits the pin answers and what
        // the row is. Both columns were measured through the same slot — the
        // pin's through `SkyData.FromOSD`, the port's through `Llsd::as_f32` over
        // the texts the cast was measured on — and the assertion below reads only
        // the port's. The pin's is carried for the message and is the recorded
        // answer, not a re-read one.
        let rows: [(&str, u32, u32, &str); 6] = [
            (
                "NaN",
                0x7fc0_0000,
                0xffc0_0000,
                "Rust's NaN is positive and .NET's carries its sign",
            ),
            (
                "Infinity",
                0x7f80_0000,
                0x0000_0000,
                "the pin refuses the word and answers zero",
            ),
            (
                "-Infinity",
                0xff80_0000,
                0x0000_0000,
                "and so does the other sign of it",
            ),
            (
                "1,5",
                0x0000_0000,
                0x4170_0000,
                "the pin reads the current culture's group separator as fifteen",
            ),
            ("301.5", 0x4396_c000, 0x4396_c000, "a numeric string agrees"),
            (" 42 ", 0x4228_0000, 0x4228_0000, "and a padded one does"),
        ];
        for (text, port, pin, what) in rows {
            let mut sky = SkyData::default();
            let value = Llsd::Map(ferroan_llsd::Map::from_iter([(
                "cloud_scale".to_owned(),
                Llsd::from(text),
            )]));
            sky.from_osd("S", &value).unwrap();
            assert_eq!(
                sky.cloud_scale.to_bits(),
                port,
                "{text}: {what}, and the pin answers {pin:#010x} — the divergence D177 records"
            );
        }
    }
}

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
//   Source/OpenSim.Framework/ViewerWater.cs
//   Source/OpenSim.Framework/Util.cs (AddToGatheredIds 3704-3709)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! One water frame: `WaterData`.
//!
//! `ViewerWater.cs` 33-150 at Pin10 `7dbaf74dd6`. The fourteen fields are at
//! 35-49, `FromWLOSD` 51-69, `ToWLOSD` 71-89, `FromOSD` 91-122, `ToOSD` 124-143
//! and `GatherAssets` 145-149.
//!
//! The two forms use different keys and different widths. The asset form
//! (`ToOSD`/`FromOSD`) spells the keys in snake case and writes `water_fog_color`
//! three wide; the WindLight form writes `waterFogColor` four wide and adds no
//! `type` key and no `transparent_texture`. Neither form writes the name, and
//! `Name` at 49 is a field the pin never initialises, so a fresh frame holds
//! `null` and [`WaterData::name`] is an `Option`.
//!
//! The bounds are the cell's and the asset read's, stated by P5.80b, and the
//! nesting bounds `llsd.parsed-bytes`, `llsd.binary-depth`, `llsd.xml-depth`
//! and `llsd.notation-depth`. A frame holds the pin's own fixed 14 fields, so
//! this part adds no count bound and `docs/LIMITS.md` is unchanged.

use ferroan_llsd::Llsd;
use uuid::Uuid;

use crate::sky::{
    ASSET_TYPE_TEXTURE, FrameError, GatheredAssets, indexed_f32, osd_uuid, vec2_from_osd,
    vec2_to_osd, vec3_from_osd, vec3_to_osd, vec4_of, wl_vec4,
};

/// `WaterData`, `ViewerWater.cs` 33-150.
///
/// A vector is `[f32; 3]` or `[f32; 2]`. The casts the two forms share are the
/// OpenMetaverse ones `crate::sky` documents: an array of exactly the right
/// count, zeros for any other value, and a string read through
/// `Vector2.Parse` or `Vector3.Parse`, which answers the vector it names and
/// gives a [`FrameError::InvalidVector`] only where the pin's `Parse` throws.
#[derive(Clone, Debug, PartialEq)]
pub struct WaterData {
    // ViewerWater.cs 35-36, the two texture ids.
    pub normal_map: Uuid,
    pub transp_texture: Uuid,
    // 38-48.
    pub blur_multiplier: f32,
    pub fresnel_offset: f32,
    pub fresnel_scale: f32,
    pub norm_scale: [f32; 3],
    pub scale_above: f32,
    pub scale_below: f32,
    pub under_water_fog_mod: f32,
    pub water_fog_color: [f32; 3],
    pub water_fog_density: f32,
    pub wave1_dir: [f32; 2],
    pub wave2_dir: [f32; 2],
    /// 49, `public string Name;` with no initialiser.
    pub name: Option<String>,
}

impl Default for WaterData {
    /// The field initialisers at `ViewerWater.cs` 35-48. `Name` has none, so
    /// it stays `None` as the pin's `null` does.
    fn default() -> Self {
        Self {
            normal_map: uuid::uuid!("822ded49-9a6c-f61c-cb89-6df54f42cdf4"),
            transp_texture: uuid::uuid!("2bfd3884-7e27-69b9-ba3a-3e673f680004"),
            blur_multiplier: 0.04,
            fresnel_offset: 0.5,
            fresnel_scale: 0.4,
            norm_scale: [2.0, 2.0, 2.0],
            scale_above: 0.03,
            scale_below: 0.2,
            under_water_fog_mod: 0.25,
            water_fog_color: [0.0156, 0.149, 0.2509],
            water_fog_density: 10.0,
            wave1_dir: [1.05, -0.42],
            wave2_dir: [1.11, -1.16],
            name: None,
        }
    }
}

impl WaterData {
    /// `ToWLOSD`, 71-89. The commented `MathF.Pow` at 85 is not code. No
    /// `name` and no `type` key.
    pub fn to_wlosd(&self) -> Llsd {
        let mut map = Llsd::new_map();
        map.insert("blurMultiplier", self.blur_multiplier);
        map.insert("fresnelOffset", self.fresnel_offset);
        map.insert("fresnelScale", self.fresnel_scale);
        map.insert("normScale", vec3_to_osd(self.norm_scale));
        map.insert("normalMap", self.normal_map);
        map.insert("scaleAbove", self.scale_above);
        map.insert("scaleBelow", self.scale_below);
        map.insert("underWaterFogMod", self.under_water_fog_mod);
        map.insert("waterFogColor", vec4_of(self.water_fog_color, 1.0));
        map.insert("waterFogDensity", self.water_fog_density);
        map.insert("wave1Dir", vec2_to_osd(self.wave1_dir));
        map.insert("wave2Dir", vec2_to_osd(self.wave2_dir));
        map
    }

    /// `FromWLOSD`, 51-69. The pin indexes the body directly, so a key it does
    /// not have reads as `OSDType.Unknown` and converts to zero, and a body
    /// that is not a map is a null it dereferences. `waterFogColor` is the
    /// four-wide read with the `W` dropped, at 63-64.
    pub fn from_wlosd(&mut self, name: &str, osd: &Llsd) -> Result<(), FrameError> {
        let Some(map) = osd.as_map() else {
            return Err(FrameError::NotAMap);
        };
        self.blur_multiplier = indexed_f32(map, "blurMultiplier");
        self.fresnel_offset = indexed_f32(map, "fresnelOffset");
        self.fresnel_scale = indexed_f32(map, "fresnelScale");
        self.norm_scale = vec3_from_osd(map.get("normScale"), "normScale", "Vector3")?;
        self.normal_map = osd_uuid(map.get("normalMap"));
        self.scale_above = indexed_f32(map, "scaleAbove");
        self.scale_below = indexed_f32(map, "scaleBelow");
        self.under_water_fog_mod = indexed_f32(map, "underWaterFogMod");
        let fog = wl_vec4(map.get("waterFogColor"), "waterFogColor")?;
        self.water_fog_color = [fog[0], fog[1], fog[2]];
        self.water_fog_density = indexed_f32(map, "waterFogDensity");
        self.wave1_dir = vec2_from_osd(map.get("wave1Dir"), "wave1Dir", "Vector2")?;
        self.wave2_dir = vec2_from_osd(map.get("wave2Dir"), "wave2Dir", "Vector2")?;
        self.name = Some(name.to_owned());
        Ok(())
    }

    /// `ToOSD`, 124-143. Snake case, `water_fog_color` three wide, and the
    /// `type` key the sky frame also writes.
    pub fn to_osd(&self) -> Llsd {
        let mut map = Llsd::new_map();
        map.insert("blur_multiplier", self.blur_multiplier);
        map.insert("fresnel_offset", self.fresnel_offset);
        map.insert("fresnel_scale", self.fresnel_scale);
        map.insert("normal_scale", vec3_to_osd(self.norm_scale));
        map.insert("normal_map", self.normal_map);
        map.insert("scale_above", self.scale_above);
        map.insert("scale_below", self.scale_below);
        map.insert("underwater_fog_mod", self.under_water_fog_mod);
        map.insert("water_fog_color", vec3_to_osd(self.water_fog_color));
        map.insert("water_fog_density", self.water_fog_density);
        map.insert("wave1_direction", vec2_to_osd(self.wave1_dir));
        map.insert("wave2_direction", vec2_to_osd(self.wave2_dir));
        map.insert("transparent_texture", self.transp_texture);
        map.insert("type", "water");
        map
    }

    /// `FromOSD`, 91-122. Every key is read through `TryGetValue`, so an
    /// absent key leaves the field it would have written alone. The keys are
    /// the snake-case asset names, not the WindLight ones.
    pub fn from_osd(&mut self, name: &str, map: &Llsd) -> Result<(), FrameError> {
        let Some(entries) = map.as_map() else {
            return Err(FrameError::NotAMap);
        };
        if entries.contains_key("blur_multiplier") {
            self.blur_multiplier = entries["blur_multiplier"].as_f32();
        }
        if entries.contains_key("fresnel_offset") {
            self.fresnel_offset = entries["fresnel_offset"].as_f32();
        }
        if entries.contains_key("fresnel_scale") {
            self.fresnel_scale = entries["fresnel_scale"].as_f32();
        }
        if entries.contains_key("normal_scale") {
            self.norm_scale =
                vec3_from_osd(Some(&entries["normal_scale"]), "normal_scale", "Vector3")?;
        }
        if entries.contains_key("normal_map") {
            self.normal_map = osd_uuid(Some(&entries["normal_map"]));
        }
        if entries.contains_key("scale_above") {
            self.scale_above = entries["scale_above"].as_f32();
        }
        if entries.contains_key("scale_below") {
            self.scale_below = entries["scale_below"].as_f32();
        }
        if entries.contains_key("underwater_fog_mod") {
            self.under_water_fog_mod = entries["underwater_fog_mod"].as_f32();
        }
        if entries.contains_key("water_fog_color") {
            self.water_fog_color = vec3_from_osd(
                Some(&entries["water_fog_color"]),
                "water_fog_color",
                "Vector3",
            )?;
        }
        if entries.contains_key("water_fog_density") {
            self.water_fog_density = entries["water_fog_density"].as_f32();
        }
        if entries.contains_key("wave1_direction") {
            self.wave1_dir = vec2_from_osd(
                Some(&entries["wave1_direction"]),
                "wave1_direction",
                "Vector2",
            )?;
        }
        if entries.contains_key("wave2_direction") {
            self.wave2_dir = vec2_from_osd(
                Some(&entries["wave2_direction"]),
                "wave2_direction",
                "Vector2",
            )?;
        }
        if entries.contains_key("transparent_texture") {
            self.transp_texture = osd_uuid(Some(&entries["transparent_texture"]));
        }
        self.name = Some(name.to_owned());
        Ok(())
    }

    /// `GatherAssets`, 145-149, through [`GatheredAssets::add_to_gathered`],
    /// which is `Util.AddToGatheredIds` (`Util.cs` 3704-3709): a zero id is
    /// skipped and every other id is written with its type. The two ids go in
    /// the pin's field order — normal map, then transparency.
    pub fn gather_assets<S: GatheredAssets + ?Sized>(&self, gathered: &mut S) {
        gathered.add_to_gathered(self.normal_map, ASSET_TYPE_TEXTURE);
        gathered.add_to_gathered(self.transp_texture, ASSET_TYPE_TEXTURE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_pins_field_initialisers() {
        // ViewerWater.cs 35-49. `fixtures/skywater/frames.json` records the
        // pin's own defaults; this test pins the literals the port writes.
        let water = WaterData::default();
        assert_eq!(
            water.normal_map.to_string(),
            "822ded49-9a6c-f61c-cb89-6df54f42cdf4"
        );
        assert_eq!(
            water.transp_texture.to_string(),
            "2bfd3884-7e27-69b9-ba3a-3e673f680004"
        );
        assert_eq!(water.blur_multiplier, 0.04);
        assert_eq!(water.water_fog_density, 10.0);
        assert_eq!(water.norm_scale, [2.0, 2.0, 2.0]);
        assert_eq!(water.water_fog_color, [0.0156, 0.149, 0.2509]);
        assert_eq!(water.wave1_dir, [1.05, -0.42]);
        assert_eq!(water.wave2_dir, [1.11, -1.16]);
        assert_eq!(water.name, None);
    }

    #[test]
    fn a_fresh_frame_writes_no_name_and_no_windlight_type() {
        let water = WaterData::default();
        let osd = water.to_osd();
        assert_eq!(osd["type"], Llsd::from("water"));
        assert!(!osd.as_map().unwrap().contains_key("name"));
        let wl = water.to_wlosd();
        assert!(!wl.as_map().unwrap().contains_key("name"));
        assert!(!wl.as_map().unwrap().contains_key("type"));
        assert_eq!(wl.as_map().unwrap().len(), 12);
    }

    #[test]
    fn a_string_where_a_vector_belongs_is_refused() {
        let mut water = WaterData::default();
        let value = Llsd::Map(ferroan_llsd::Map::from_iter([(
            "normal_scale".to_owned(),
            Llsd::from("not a vector"),
        )]));
        assert_eq!(
            water.from_osd("W", &value),
            Err(FrameError::InvalidVector {
                field: "normal_scale",
                kind: "Vector3"
            })
        );
        // The WindLight form spells the same field `normScale` and reads it at
        // `ViewerWater.cs` 58, a direct `Vector3` cast into the field; the
        // four-wide `v4tmp` at 63-64 is `waterFogColor`'s alone.
        let windlight = Llsd::Map(ferroan_llsd::Map::from_iter([(
            "normScale".to_owned(),
            Llsd::from("not a vector"),
        )]));
        assert_eq!(
            water.from_wlosd("W", &windlight),
            Err(FrameError::InvalidVector {
                field: "normScale",
                kind: "Vector3"
            })
        );
        assert_eq!(
            water.from_wlosd("W", &Llsd::from(1)),
            Err(FrameError::NotAMap)
        );
    }

    /// The divergence `sky.rs` pins, on the water side: `ViewerWater.cs` 91-122
    /// assigns `blur_multiplier` and six more straight from the OSD and the port
    /// reads them through `Llsd::as_f32` too. [D177](../../../docs/DECISIONS.md)
    /// records the measurement. As in `sky.rs` the assertion reads only the
    /// port's column, so a change on the port's side turns this red and a change
    /// on the pin's side would not; the pin's is the recorded answer.
    #[test]
    fn a_scalar_float_slot_diverges_from_the_pin_as_d177_records() {
        // The text, the bits the port answers and the bits the pin answers. The
        // pin's column is the measurement D177 records, carried for the message;
        // nothing here re-reads the pin.
        let rows: [(&str, u32, u32); 3] = [
            ("NaN", 0x7fc0_0000, 0xffc0_0000),
            ("1,5", 0x0000_0000, 0x4170_0000),
            ("301.5", 0x4396_c000, 0x4396_c000),
        ];
        for (text, port, pin) in rows {
            let mut water = WaterData::default();
            let value = Llsd::Map(ferroan_llsd::Map::from_iter([(
                "blur_multiplier".to_owned(),
                Llsd::from(text),
            )]));
            water.from_osd("W", &value).unwrap();
            assert_eq!(
                water.blur_multiplier.to_bits(),
                port,
                "{text}: the port answers this and the pin answers {pin:#010x}, which is the divergence D177 records"
            );
        }
    }
}

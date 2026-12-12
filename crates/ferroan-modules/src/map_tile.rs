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
//   Source/OpenSim.Region.CoreModules/World/LegacyMap/MapImageModule.cs
//     (CreateMapTile, the terrain half of it)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `MapImageModule.CreateMapTile`'s terrain half: size the bitmap to the
//! heightmap, pick the renderer from `TextureOnMapTile`, and draw.
//!
//! Two parts of `CreateMapTile` are not here and are not missing. The prim pass
//! at 130-132 (`DrawObjectVolume`, whenever the scene has entities) is P5.57a,
//! Q673. The JPEG 2000 encode at 146-154 belongs to `WriteJpeg2000Image`, which
//! no caller in `Source/` invokes, and storing a tile as a texture asset is
//! P5.58, Q674.

use std::borrow::Cow;
use std::fmt;

use uuid::Uuid;

use crate::bitmap::Bitmap;
use crate::colour::{ColourError, Rgba, html_to_rgba};
use crate::{shaded, textured};

/// The terrain a tile is drawn from.
///
/// `cells` is the heightmap in `TerrainData`'s order, Y outer and X inner —
/// `y * width + x`, the layout `ferroan_scene::Heightmap::cells`
/// (`crates/ferroan-scene/src/height.rs` 81–86, 148) hands over and what
/// `hm[x, y]` indexes. The four elevation pairs and the water
/// height are `RegionSettings`' doubles, widened from the row the same way the
/// pin widens them: `(float)settings.Elevation1NE` at
/// `TexturedMapTileRenderer.cs` 322-332.
///
/// `terrain_textures` is `settings.TerrainTexture1` to `_4`. They are the ids the
/// textured renderer fetches and averages; the shaded renderer does not read them.
#[derive(Clone, Debug)]
pub struct Terrain<'a> {
    pub cells: Cow<'a, [f32]>,
    pub width: i32,
    pub height: i32,
    pub water_height: f64,
    /// Elevation1, in wire order: SW, NW, SE, NE.
    pub start_heights: [f64; 4],
    /// Elevation2, in the same order. It is not Elevation2 minus Elevation1.
    pub height_ranges: [f64; 4],
    pub terrain_textures: [Uuid; 4],
}

impl Terrain<'_> {
    /// Whether `cells` holds the grid `width` and `height` name.
    ///
    /// The three are public fields and nothing ties them together, so a `Terrain`
    /// can be built whose buffer is shorter than the grid. `cell` then reads the
    /// cells the buffer does not hold as 0, which is under every water height in
    /// a sane region, and the tile comes out water where the heightmap was never
    /// short: a wrong answer with no error, and the reason every public entry
    /// point that draws refuses the mismatch instead. That is `create_map_tile`,
    /// `shaded::render` and `textured::Renderer::render`, each of which answers
    /// `TileFailure::Dimensions` carrying the grid it was asked for. A grid of no
    /// cells at all is not a mismatch and is left to the renderers, which refuse
    /// it in their own words.
    pub fn holds_its_grid(&self) -> bool {
        let declared = (self.width.max(0) as u64) * (self.height.max(0) as u64);
        declared == 0 || self.cells.len() as u64 == declared
    }

    /// One cell, `hm[x, y]`. An index outside the map is 0, which is the value
    /// the pin's own comparison height starts at (`ShadedMapTileRenderer.cs`
    /// 143). A cell the buffer does not hold reads as 0 too, so `cell` cannot
    /// run past the end of `cells`; [`holds_its_grid`](Self::holds_its_grid) is
    /// what the drawing entry points test, and each of them refuses a `Terrain`
    /// whose three fields disagree rather than drawing the missing cells as water.
    pub fn cell(&self, x: i32, y: i32) -> f32 {
        match self.index(x, y) {
            Some(index) => self.cells[index],
            None => 0.0,
        }
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return None;
        }
        let index = (y as usize) * (self.width as usize) + (x as usize);
        // `cells`, `width` and `height` are three public fields and nothing
        // ties them together. `render` is public too, so a `Terrain` whose
        // buffer is shorter than the grid it names reaches this offset without
        // the check `create_map_tile` makes; the buffer is checked as well as
        // the grid, and a cell it does not hold reads as 0.
        if index >= self.cells.len() {
            return None;
        }
        Some(index)
    }
}

/// The five colour keys, with the defaults section 1 of
/// [PHASE5-REGION-FEATURES.md](../../../docs/plans/PHASE5-REGION-FEATURES.md)
/// records: `MapColorWater` `#1D475F` (`TexturedMapTileRenderer.cs` 159,
/// `ShadedMapTileRenderer.cs` 54) and `MapColor1` to `MapColor4` `#A58976`,
/// `#455931`, `#A29A8D` and `#C8C8C8` (`TexturedMapTileRenderer.cs` 160-163).
#[derive(Clone, Debug, PartialEq)]
pub struct MapColours {
    pub water: Rgba,
    /// `MapColor1` to `MapColor4`, in that order.
    pub land: [Rgba; 4],
}

impl MapColours {
    /// The shipped defaults, as the five keys read with no `[Map]` or `[Startup]`
    /// entry. Both renderers' `HtmlToSKColor` accepts each of them.
    pub fn defaults() -> MapColours {
        MapColours {
            water: Rgba::rgb(0x1D, 0x47, 0x5F),
            land: [
                Rgba::rgb(0xA5, 0x89, 0x76),
                Rgba::rgb(0x45, 0x59, 0x31),
                Rgba::rgb(0xA2, 0x9A, 0x8D),
                Rgba::rgb(0xC8, 0xC8, 0xC8),
            ],
        }
    }

    /// The five keys as text, each already resolved through
    /// `Util.GetConfigVarFromSections` over `["Map", "Startup"]` with the
    /// default above. A key the pin's `byte.Parse` refuses is an error, because
    /// the pin throws there and `CreateMapTile` answers null.
    ///
    /// That justification holds for a key the renderer drawing the tile reads,
    /// and the two renderers do not read the same number of them:
    /// `ShadedMapTileRenderer.Initialise` 48-56 makes one read, at 54, for
    /// `MapColorWater`, while `MapColor1` to `MapColor4` are read only by
    /// `TexturedMapTileRenderer.Initialise` 159-163. This function is given no
    /// profile, so it parses all five whichever renderer is selected, and a
    /// region setting `MapColor1` to a value `byte.Parse` refuses gets a shaded
    /// tile at the pin and an error here. The divergence is not closed here
    /// because nothing outside `crates/ferroan-modules` can reach it — no other
    /// `.rs` file in the workspace names `from_keys`, `create_map_tile`,
    /// `TextureOnMapTile` or any of the five keys — and narrowing the parse to
    /// the water key for a shaded tile would change a contract with no caller
    /// to contract with. Resolving the six ini keys is P5.58 (Q674)'s, and this
    /// paragraph is what that row inherits. D205 records the divergence and
    /// `docs/found/Q672.md` its measurement.
    pub fn from_keys(water: &str, land: [&str; 4]) -> Result<MapColours, TileFailure> {
        let parse = |key: &str| {
            html_to_rgba(key).map_err(|error: ColourError| TileFailure::Colour { key: error.value })
        };
        Ok(MapColours {
            water: parse(water)?,
            land: [
                parse(land[0])?,
                parse(land[1])?,
                parse(land[2])?,
                parse(land[3])?,
            ],
        })
    }
}

/// Why a tile was not drawn. Each variant is a thing the pin does at the same
/// point: it throws, and `MapImageModule.CreateMapTile`'s `catch (Exception)` at
/// 137-141 turns the throw into a null tile with one log line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TileFailure {
    /// A colour key that is `#` plus seven characters but not six hex digits.
    /// `ShadedMapTileRenderer.cs` 66-68 and `TexturedMapTileRenderer.cs` 181-183.
    Colour { key: String },
    /// The heightmap cannot size a bitmap: a side that is not positive or is
    /// past `MAX_EDGE`, a one-cell map where the textured renderer's
    /// `x / (hm.Width - 1)` would divide by zero
    /// (`TexturedMapTileRenderer.cs` 338 and 341), or a `Terrain` whose buffer
    /// does not hold the grid its dimensions name.
    Dimensions { width: i32, height: i32 },
    /// `m_scene.AssetService` threw. That call sits outside `fetchTexture`'s try
    /// (`TexturedMapTileRenderer.cs` 199), so the throw leaves the renderer.
    AssetService { id: Uuid },
    /// A terrain texture decodes to more samples than `maptile.texture-samples`
    /// allows. The pin has no bound here; see `docs/LIMITS.md`.
    TextureSamples { configured: u64, observed: u64 },
}

impl fmt::Display for TileFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TileFailure::Colour { key } => {
                write!(formatter, "map colour key {key:?} is not #RRGGBB")
            }
            TileFailure::Dimensions { width, height } => {
                write!(formatter, "map tile {width} by {height} cannot be drawn")
            }
            TileFailure::AssetService { id } => {
                write!(formatter, "the asset service refused terrain texture {id}")
            }
            TileFailure::TextureSamples {
                configured,
                observed,
            } => {
                write!(
                    formatter,
                    "terrain texture decodes to {observed} samples past the {configured} cap"
                )
            }
        }
    }
}

impl std::error::Error for TileFailure {}

/// Reads one terrain texture's bytes. `Err` is the pin's `AssetService.Get`
/// throwing; `Ok(None)` is a missing asset or one with no data, which
/// `fetchTexture` answers with a log line and the renderer's default colour.
pub type Fetch<'f> = &'f (dyn Fn(Uuid) -> Result<Option<Vec<u8>>, TileFailure> + 'f);

/// `MapImageModule.CreateMapTile`, 104-142, minus the prim pass at 130-132.
///
/// `texture_on_map_tile` is the `TextureOnMapTile` key read at 120-121 with the
/// code default false: false selects `ShadedMapTileRenderer`, true selects
/// `TexturedMapTileRenderer`. The pin builds a new renderer on every call
/// (122-126), so the textured one's texture-to-colour mapping starts empty each
/// time and `fetch` is called once per distinct texture id per tile.
///
/// There is no size check here, because each renderer already answers one.
/// `Bitmap::new` refuses a side that is not positive or is past `MAX_EDGE`, and
/// the textured renderer refuses fewer than two per side first, where its
/// `x / (hm.Width - 1)` would divide by zero. A check here would say the same
/// thing a third time and no test could tell it from either.
pub fn create_map_tile(
    terrain: &Terrain,
    texture_on_map_tile: bool,
    colours: &MapColours,
    fetch: Fetch<'_>,
) -> Result<Bitmap, TileFailure> {
    // `cells`, `width` and `height` are three public fields and nothing ties
    // them together. A buffer shorter than the grid would draw the cells it
    // does not hold as 0, which is under every water height in a sane region,
    // and answer an all-water tile for a heightmap that was never short. The
    // tile fails instead, with the variant that already means the heightmap
    // cannot size a bitmap. Both renderers test the same predicate for callers
    // that reach them directly, so this is the first of the three rather than
    // the only one. A grid of no cells at all is left to the renderers, which
    // refuse it in their own words.
    if !terrain.holds_its_grid() {
        return Err(TileFailure::Dimensions {
            width: terrain.width,
            height: terrain.height,
        });
    }
    if texture_on_map_tile {
        textured::Renderer::new(colours, fetch).render(terrain)
    } else {
        shaded::render(terrain, colours.water)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_five_keys_section_one_records() {
        let colours = MapColours::defaults();
        assert_eq!(colours.water, Rgba::rgb(0x1D, 0x47, 0x5F));
        assert_eq!(colours.land[0], Rgba::rgb(0xA5, 0x89, 0x76));
        assert_eq!(colours.land[1], Rgba::rgb(0x45, 0x59, 0x31));
        assert_eq!(colours.land[2], Rgba::rgb(0xA2, 0x9A, 0x8D));
        assert_eq!(colours.land[3], Rgba::rgb(0xC8, 0xC8, 0xC8));
        // The same five read as keys, which is how the region reaches them.
        assert_eq!(
            MapColours::from_keys("#1D475F", ["#A58976", "#455931", "#A29A8D", "#C8C8C8"]).unwrap(),
            colours
        );
    }

    #[test]
    fn a_key_the_pin_cannot_parse_fails_the_tile() {
        // "nope" is not `#` plus six characters, so the pin's own fallback
        // answers opaque black and there is nothing to report. "#A5897G" is
        // seven characters and its last pair is not hex, so `byte.Parse` throws.
        //
        // The second assertion is the one that diverges. A malformed *land* key
        // is a key the shaded renderer never reads, so the pin draws a tile
        // there and this errs; under the textured profile the pin throws too and
        // the two agree. The test pins the divergence rather than endorsing it,
        // which is why `from_keys`'s doc now says so, and why a fixture case
        // cannot carry it: the fixture records the bitmap the pin answered, and
        // the pin answers one here.
        assert_eq!(
            MapColours::from_keys("nope", ["#A58976", "#455931", "#A29A8D", "#C8C8C8"]).unwrap(),
            MapColours {
                water: Rgba::BLACK,
                land: [
                    Rgba::rgb(0xA5, 0x89, 0x76),
                    Rgba::rgb(0x45, 0x59, 0x31),
                    Rgba::rgb(0xA2, 0x9A, 0x8D),
                    Rgba::rgb(0xC8, 0xC8, 0xC8),
                ],
            }
        );
        assert_eq!(
            MapColours::from_keys("#1D475F", ["#A58976", "#455931", "#A5897G", "#C8C8C8"]).err(),
            Some(TileFailure::Colour {
                key: "#A5897G".to_string()
            })
        );
        assert!(
            MapColours::from_keys("#ZZZZZZ", ["#A58976", "#455931", "#A29A8D", "#C8C8C8"]).is_err()
        );
    }

    #[test]
    fn a_cell_read_is_y_outer_and_x_inner() {
        let cells = vec![1.0f32, 2.0, 3.0, 4.0];
        let terrain = Terrain {
            cells: Cow::Borrowed(&cells),
            width: 2,
            height: 2,
            water_height: 0.0,
            start_heights: [0.0; 4],
            height_ranges: [0.0; 4],
            terrain_textures: [Uuid::nil(); 4],
        };
        assert_eq!(terrain.cell(0, 0), 1.0);
        assert_eq!(terrain.cell(1, 0), 2.0);
        assert_eq!(terrain.cell(0, 1), 3.0);
        assert_eq!(terrain.cell(1, 1), 4.0);
        // Out of range is 0, the pin's own comparison height.
        assert_eq!(terrain.cell(2, 0), 0.0);
        assert_eq!(terrain.cell(0, -1), 0.0);
    }

    #[test]
    fn a_terrain_whose_buffer_is_shorter_than_its_grid_is_refused_and_cannot_panic() {
        // `cells`, `width` and `height` are three public fields and nothing ties
        // them together, so a four-cell buffer named as a 4 by 2 grid is a
        // `Terrain` the type cannot refuse at construction. `cell` indexes
        // `cells` at an offset bounded by the grid alone, which without the
        // buffer check runs past the end and panics.
        let cells = vec![30.0f32; 4];
        let short = Terrain {
            cells: Cow::Borrowed(&cells),
            width: 4,
            height: 2,
            water_height: 20.0,
            start_heights: [10.0; 4],
            height_ranges: [60.0; 4],
            terrain_textures: [Uuid::nil(); 4],
        };
        let fetch = |_: Uuid| -> Result<Option<Vec<u8>>, TileFailure> { Ok(None) };

        // The four cells the buffer holds read as themselves and the other four
        // read as 0. Each of these panics without the bound in `index`.
        assert_eq!(short.cell(0, 0), 30.0);
        assert_eq!(short.cell(3, 0), 30.0);
        assert_eq!(short.cell(0, 1), 0.0);
        assert_eq!(short.cell(3, 1), 0.0);

        // `create_map_tile` refuses the mismatch rather than letting the missing
        // cells draw as 0, which is under every water height in a sane region.
        let expected = Some(TileFailure::Dimensions {
            width: 4,
            height: 2,
        });
        assert_eq!(
            create_map_tile(&short, false, &MapColours::defaults(), &fetch).err(),
            expected,
            "the shaded renderer's path"
        );
        assert_eq!(
            create_map_tile(&short, true, &MapColours::defaults(), &fetch).err(),
            expected,
            "the textured renderer's path"
        );

        // Both renderers are public too, and refuse the same `Terrain` rather
        // than drawing the cells the buffer does not hold as water. `create_map_tile`
        // is not the only way in, so it is not the only one that has to say so.
        assert_eq!(
            textured::Renderer::new(&MapColours::defaults(), &fetch)
                .render(&short)
                .err(),
            expected,
            "the textured renderer reached directly"
        );
        assert_eq!(
            shaded::render(&short, MapColours::defaults().water).err(),
            expected,
            "the shaded renderer reached directly"
        );

        // The refusal is the mismatch and not the size: a buffer that holds the
        // grid it names still draws.
        let whole = Terrain {
            cells: Cow::Borrowed(&cells),
            width: 2,
            height: 2,
            water_height: 20.0,
            start_heights: [10.0; 4],
            height_ranges: [60.0; 4],
            terrain_textures: [Uuid::nil(); 4],
        };
        assert!(
            whole.holds_its_grid(),
            "a buffer that holds the grid is no mismatch"
        );
        let drawn = shaded::render(&whole, MapColours::defaults().water).unwrap();
        assert_eq!((drawn.width(), drawn.height()), (2, 2));
    }

    #[test]
    fn a_tile_is_sized_from_the_heightmap_and_a_bad_key_fails_it() {
        let cells = vec![30.0f32; 4];
        let terrain = Terrain {
            cells: Cow::Borrowed(&cells),
            width: 2,
            height: 2,
            water_height: 20.0,
            start_heights: [10.0; 4],
            height_ranges: [60.0; 4],
            terrain_textures: [Uuid::nil(); 4],
        };
        let fetch = |_: Uuid| -> Result<Option<Vec<u8>>, TileFailure> { Ok(None) };
        let map = create_map_tile(&terrain, false, &MapColours::defaults(), &fetch).unwrap();
        assert_eq!((map.width(), map.height()), (2, 2));
        assert_eq!(map.get_pixel(0, 0), Some(Rgba::rgb(30, 100, 30)));

        let bad = MapColours::from_keys("#1D475F", ["#A58976", "#455931", "#A29A8D", "#GGGGGG"])
            .err()
            .unwrap();
        assert!(matches!(bad, TileFailure::Colour { .. }));

        let empty = Terrain {
            cells: Cow::Borrowed(&[]),
            width: 0,
            height: 0,
            water_height: 20.0,
            start_heights: [10.0; 4],
            height_ranges: [60.0; 4],
            terrain_textures: [Uuid::nil(); 4],
        };
        assert_eq!(
            create_map_tile(&empty, false, &MapColours::defaults(), &fetch).err(),
            Some(TileFailure::Dimensions {
                width: 0,
                height: 0
            })
        );
    }
}

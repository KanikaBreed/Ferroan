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
//   Source/OpenSim.Region.CoreModules/World/LegacyMap/TexturedMapTileRenderer.cs
//     (HSV, Initialise, HtmlToSKColor, fetchTexture, computeAverageColor, S,
//      interpolateHSV, getHeight, TerrainToBitmap)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `TexturedMapTileRenderer.TerrainToBitmap`: the renderer `TextureOnMapTile`
//! true selects. Land is interpolated in HSV between the average colours of the
//! four terrain textures, picked by a bilinear noise-modified height against the
//! region's eight elevation levels. Water is the `MapColorWater` key.
//!
//! Four things here are not what a reader of the C# would first assume:
//!
//! * `columnRatio` and `rowRatio` (338, 341) are **integer** divisions. Both
//!   operands are `int`, so the ratio is 0 for every column but the last and 0
//!   for every row but the last, where it is 1. Almost the whole tile therefore
//!   takes its elevation levels from the south-west corner alone.
//! * `interpolateHSV` takes `ref HSV c1` and shifts `c1`'s hue by 360 in place
//!   (279-280). The shift is load-bearing: the returned hue is
//!   `c1.h * (1 - ratio) + c2.h * ratio`, so moving `c1.h` by 360 moves the
//!   result by `360 * (1 - ratio)` and generally lands `toColor` in another
//!   sector. A port that passed `c2` by value and dropped the shift answers a
//!   different tile wherever it fires. `textured-keys-16` and
//!   `textured-branches-16` share the five keys `#123456`, `#AA0000`, `#00AA00`,
//!   `#0000AA` and `#AAAAAA`, whose four land hues are 0, 120, 240 and 0, so the
//!   three branches' differences are 120, 120 and 240 and only the last is past
//!   180: `textured-branches-16` puts cells in all three branches and so carries
//!   the shifted hue, and `textured-keys-16` tops out near 40.5 and reaches no
//!   third-branch cell, so dropping the shift leaves its recorded bitmap alone
//!   and the run's first failure is `textured-branches-16`'s, the twelfth
//!   matching and the six after it unmeasured. With the section 1 defaults the
//!   three differences are 65.7, 52.9 and 37.1 and it never fires at all.
//! * **Carrying the four hues across cells is observable. This module doc said it
//!   was not, until the thirty-first self-review's mutation refuted it.** Each of
//!   `hsv1` to `hsv3` is the first argument at exactly one of the three call
//!   sites (390-392) and `hsv4` at none, but `hsv3` is also the *second* argument
//!   at the `hsv2` site and `hsv2` at the `hsv1` one, and `c2` is read by value
//!   on every call, so a hue the third branch moved is read back as a partner by
//!   an earlier branch's call in a later cell. A third-branch cell moves `hsv3`
//!   from 240 to -120; a later second-branch cell then reads `c1.h - c2.h` as
//!   `120 - (-120) = 240`, past 180, and moves `hsv2` to -240 as well. The
//!   argument this doc used to give — that `HSV(SKColor)` folds `h` into
//!   `[0, 360)` (69), so a first difference over 180 lies in `(180, 360)` and the
//!   shift leaves one difference in `(-180, 0)` and the other in `(0, 180)`, and
//!   neither test can then fire on the moved hue — considered the hue only as the
//!   first argument, and the second test does fire on it as the second.
//!   **Measured, not argued:** rebuilding the four from `terrain.terrain_textures`
//!   per cell, the shape the old claim called equivalent, fails
//!   `every_recorded_bitmap_matches_the_pin` on `textured-branches-16` and at its
//!   **bitmap** assertion rather than the heightmap one above it, so the terrain
//!   rebuild agrees with the pin's and only the rendering differs. The twelve
//!   cases before it in fixture order agree and the run stops at the thirteenth,
//!   so the remaining six are not measured. All 53 library tests pass under the
//!   mutant, which is why only the fixture can tell the two shapes apart.
//! * The water branch's depth (426-434) is computed and never used. Line 436
//!   writes `m_color_water` whatever the depth is.
//! * `fetchTexture`'s `m_scene.AssetService.Get` (199) sits **outside** its try
//!   (208-218), so a service that throws leaves the renderer and fails the whole
//!   tile, while a missing asset, an empty one and an undecodable one each answer
//!   the default colour.
//!
//! The JPEG 2000 decode is `pnj2k` where the pin uses CoreJ2K (211-212). A
//! codestream pnj2k cannot read answers the default colour, as CoreJ2K's throw
//! does. A codestream that decodes to more than `maptile.texture-samples`
//! samples is refused instead: the pin has no bound, and past 2048 on a side its
//! own `int` accumulator in `computeAverageColor` (229-242) wraps, so there is
//! no correct number to reproduce. `docs/LIMITS.md` records the deviation.

use std::collections::HashMap;

use uuid::Uuid;

use crate::bitmap::Bitmap;
use crate::colour::{
    BLANK_TEXTURE_UUID, DEFAULT_TERRAIN_TEXTURE_1, DEFAULT_TERRAIN_TEXTURE_2,
    DEFAULT_TERRAIN_TEXTURE_3, DEFAULT_TERRAIN_TEXTURE_4, Hsv, Rgba,
};
use crate::map_tile::{Fetch, MapColours, Terrain, TileFailure};
use crate::noise::interpolated_noise;

/// The most samples one terrain texture may decode to. The pin sums each
/// channel into a C# `int` (`TexturedMapTileRenderer.cs` 229-238), so the
/// sum leaves the `int` past 2³¹ / 255 = 8,421,504 samples: 255 ×
/// 8,421,504 is 2,147,483,520 and 255 × 8,421,505 is 2,147,483,775. The
/// largest square that stays exact is 2901 by 2901, 8,415,801 samples summing
/// to 2,146,029,255. 2048 by 2048 is the largest power-of-two side: 4,194,304
/// samples, whose sum is 1,069,547,520, under half the wrap point. A
/// non-square image of the same area sums the same and is admitted.
pub const MAX_TEXTURE_SAMPLES: u64 = 2048 * 2048;

/// The renderer `TextureOnMapTile` true selects.
///
/// `mapping` is the pin's `m_mapping` (149): a texture id to its average colour,
/// seeded in `Initialise` (165-170) with the four hardcoded SL 1.20 terrain
/// textures at the four config colours and `Util.BLANK_TEXTURE_UUID` at white.
/// A fresh renderer is built per tile (`MapImageModule.cs` 122-126), so the
/// cache lives for one tile and `fetch` runs once per distinct id in it.
pub struct Renderer<'f> {
    water: Rgba,
    land: [Rgba; 4],
    mapping: HashMap<Uuid, Rgba>,
    fetch: Fetch<'f>,
}

impl<'f> Renderer<'f> {
    /// `TexturedMapTileRenderer.Initialise` (152-171), with the five colours
    /// already read from their keys.
    pub fn new(colours: &MapColours, fetch: Fetch<'f>) -> Renderer<'f> {
        let mut mapping = HashMap::with_capacity(5);
        mapping.insert(DEFAULT_TERRAIN_TEXTURE_1, colours.land[0]);
        mapping.insert(DEFAULT_TERRAIN_TEXTURE_2, colours.land[1]);
        mapping.insert(DEFAULT_TERRAIN_TEXTURE_3, colours.land[2]);
        mapping.insert(DEFAULT_TERRAIN_TEXTURE_4, colours.land[3]);
        mapping.insert(BLANK_TEXTURE_UUID, Rgba::WHITE);
        Renderer {
            water: colours.water,
            land: colours.land,
            mapping,
            fetch,
        }
    }

    /// `TexturedMapTileRenderer.TerrainToBitmap` (297-442).
    pub fn render(&mut self, terrain: &Terrain) -> Result<Bitmap, TileFailure> {
        // The mismatch `create_map_tile` refuses, for a caller that reaches the
        // renderer directly. `cells`, `width` and `height` are three public
        // fields and nothing ties them together, and a buffer shorter than the
        // grid would draw the cells it does not hold as 0, which is under every
        // water height in a sane region, instead of answering an error.
        if !terrain.holds_its_grid() {
            return Err(TileFailure::Dimensions {
                width: terrain.width,
                height: terrain.height,
            });
        }
        let width = terrain.width;
        let height = terrain.height;
        // `x / (hm.Width - 1)` and `y / (hm.Height - 1)` are integer divisions
        // (338, 341), so a one-cell map divides by zero. C# throws
        // DivideByZeroException out of the renderer and `CreateMapTile` answers
        // null; Ferroan reports the same outcome.
        if width < 2 || height < 2 {
            return Err(TileFailure::Dimensions { width, height });
        }
        let mut map =
            Bitmap::new(width, height).ok_or(TileFailure::Dimensions { width, height })?;

        // The four texture colours as HSVs (317-320), in the pin's order, so the
        // fetch sequence matches. The first three are mutable locals of this
        // method exactly as `hsv1` to `hsv3` are in the pin, because
        // `interpolateHSV` shifts its first argument in place (279-280), and the
        // shift persists into later cells. **Rebuilding the four per cell would
        // not answer the same bitmap**: a hue the third branch moved is read back
        // as `c2` by an earlier branch's call in a later cell, and the module doc
        // records the mutation that measures it. The shape is the pin's, and
        // `hsv4` takes no `mut` because 392 is the one call site that never
        // passes it first.
        let land = self.land;
        let mut hsv1 = Hsv::from_rgba(self.average_colour(terrain.terrain_textures[0], land[0])?);
        let mut hsv2 = Hsv::from_rgba(self.average_colour(terrain.terrain_textures[1], land[1])?);
        let mut hsv3 = Hsv::from_rgba(self.average_colour(terrain.terrain_textures[2], land[2])?);
        let hsv4 = Hsv::from_rgba(self.average_colour(terrain.terrain_textures[3], land[3])?);

        // `(float)settings.Elevation1NE` and its seven siblings (322-332).
        // `terrain_start_heights` is Elevation1 and `terrain_height_ranges` is
        // Elevation2, both in wire order SW, NW, SE, NE.
        let start = terrain.start_heights.map(|level| level as f32);
        let range = terrain.height_ranges.map(|level| level as f32);

        // `(float)settings.WaterHeight` (334).
        let water_height = terrain.water_height as f32;

        for x in 0..width {
            let column_ratio = (x / (width - 1)) as f32;
            for y in 0..height {
                let row_ratio = (y / (height - 1)) as f32;

                // Y flip the coordinates for the bitmap: hf origin is lower
                // left, bm origin is upper left (343-344).
                let yr = (height - 1) - y;

                let raw = get_height(terrain, x, y);
                let heightvalue = if raw.is_infinite() || raw.is_nan() {
                    0.0
                } else {
                    raw
                };

                if heightvalue > water_height {
                    // A large-scale noise for the patches and a small-scale one
                    // for the variation (352-361), both from
                    // `TerrainUtil.InterpolatedNoise`. The pin's own
                    // parenthesisation is kept: the sum is left associative and
                    // each product binds tighter.
                    let patches = smooth(smooth(
                        (interpolated_noise(f64::from(x) / 8.0, f64::from(y) / 8.0) as f32) * 0.5
                            + 0.5,
                    ));
                    let variation = interpolated_noise(f64::from(x + 33), f64::from(y + 43)) as f32;
                    let hmod = ((heightvalue + variation * 1.5) + 1.5) + patches * 10.0;

                    // The low and high levels for this point, interpolated
                    // bilinearly over the four corners (363-372). With the
                    // integer ratios above, every cell but the last row and
                    // column takes the south-west corner's pair.
                    let low = bilinear(start, row_ratio, column_ratio);
                    let high = bilinear(range, row_ratio, column_ratio);
                    // Someone tried to fool us: high should be higher than low
                    // every time (373-379).
                    let (mut low, mut high) = (low, high);
                    if high < low {
                        std::mem::swap(&mut low, &mut high);
                    }

                    let mut chosen = if hmod <= low {
                        hsv1
                    } else if hmod >= high {
                        hsv4
                    } else {
                        // Rescale to 0.0 - 1.0, then split at a third (386-393).
                        let ratio = (hmod - low) / (high - low);
                        if ratio < 1.0f32 / 3.0f32 {
                            interpolate_hsv(&mut hsv1, hsv2, ratio * 3.0)
                        } else if ratio < 2.0f32 / 3.0f32 {
                            interpolate_hsv(&mut hsv2, hsv3, (ratio * 3.0) - 1.0)
                        } else {
                            interpolate_hsv(&mut hsv3, hsv4, (ratio * 3.0) - 2.0)
                        }
                    };

                    // Shade the terrain for shadows (395-419).
                    if x < width - 1 && y < height - 1 {
                        let compare = get_height(terrain, x + 1, y + 1);
                        let compare = if compare.is_infinite() || compare.is_nan() {
                            0.0
                        } else {
                            compare
                        };
                        let mut hfdiff = heightvalue - compare;
                        // Some random factor so "it looks good" (403).
                        hfdiff *= 0.06;
                        let highlightfactor = 0.18f32;
                        if hfdiff > 0.02 {
                            // The north-east is lower: desaturate and lighten.
                            chosen.s = if chosen.s - (hfdiff * highlightfactor) > 0.0 {
                                chosen.s - (hfdiff * highlightfactor)
                            } else {
                                0.0
                            };
                            chosen.v = if chosen.v + (hfdiff * highlightfactor) < 1.0 {
                                chosen.v + (hfdiff * highlightfactor)
                            } else {
                                1.0
                            };
                        } else if hfdiff < -0.02 {
                            // Here is lower than the north-east: desaturate and
                            // blacken.
                            chosen.s = if chosen.s + hfdiff > 0.0 {
                                chosen.s + hfdiff
                            } else {
                                0.0
                            };
                            chosen.v = if chosen.v + hfdiff > 0.0 {
                                chosen.v + hfdiff
                            } else {
                                0.0
                            };
                        }
                    }

                    map.set_pixel(x, yr, chosen.to_rgba());
                } else {
                    // Under the water level: paint water. The pin's depth
                    // computation above this line (426-434) is dead.
                    map.set_pixel(x, yr, self.water);
                }
            }
        }

        Ok(map)
    }

    /// `computeAverageColor(UUID textureID, SKColor defaultColor)` (247-261).
    /// A zero id answers the default without being cached; a known id answers
    /// from the mapping; anything else is fetched, averaged or defaulted, and
    /// cached.
    fn average_colour(&mut self, id: Uuid, default: Rgba) -> Result<Rgba, TileFailure> {
        if id.is_nil() {
            return Ok(default);
        }
        if let Some(colour) = self.mapping.get(&id) {
            return Ok(*colour);
        }
        let colour = match (self.fetch)(id)? {
            None => default,
            Some(bytes) => decode_average_colour(&bytes)?.unwrap_or(default),
        };
        self.mapping.insert(id, colour);
        Ok(colour)
    }
}

/// `getHeight(ITerrainChannel hm, int x, int y)` (289-294).
///
/// The average of a cell and its three north-east neighbours, weighted .444,
/// .222, .222 and .112, to smooth the jumps a heightmap can have. The pin
/// computes the products in `double`, because `.444` and its siblings are double
/// literals and a `float` operand promotes, then casts the sum back to `float`.
///
/// One term is not promoted: `(hm[x + 1, y] + hm[x, y + 1])` is a sum of two
/// `float`s and so rounds to `float` before the `.222` multiplies it. Adding the
/// same two cells as doubles instead changes the last bits of the sum, and a
/// `hmod` that straddles one of the low/high thresholds changes colour on it.
fn get_height(terrain: &Terrain, x: i32, y: i32) -> f32 {
    if x < terrain.width - 1 && y < terrain.height - 1 {
        let middle = terrain.cell(x + 1, y) + terrain.cell(x, y + 1);
        (f64::from(terrain.cell(x, y)) * 0.444
            + f64::from(middle) * 0.222
            + f64::from(terrain.cell(x + 1, y + 1)) * 0.112) as f32
    } else {
        // `(float)hm[x, y]`, which is the value itself.
        terrain.cell(x, y)
    }
}

/// `S(float v)` (267-269): the smoothstep `3x² - 2x³`.
fn smooth(v: f32) -> f32 {
    v * v * (3.0 - 2.0 * v)
}

/// One elevation level interpolated over the tile (363-372), the textured
/// renderer's `low` and `high`.
///
/// `levels` is in the pin's `Elevation1SW`, `_NW`, `_SE`, `_NE` order, and the
/// sum is the pin's: left associative over four products, each of three factors,
/// in `float`.
///
/// The grouping is not observable today. `row_ratio` and `column_ratio` are
/// integer divisions cast to `float`, so each is 0 or 1, each product is exactly
/// 0 or exactly its level, and four such terms sum exactly in any order. It is
/// written as the pin writes it because a ratio that became fractional — a tile
/// drawn at a size the heightmap does not divide — would make `((A + B) + C) + D`
/// and `(A + B) + (C + D)` differ in the last bits, and a `hmod` near the low or
/// high threshold would change colour on them.
fn bilinear(levels: [f32; 4], row_ratio: f32, column_ratio: f32) -> f32 {
    let (south_west, north_west, south_east, north_east) =
        (levels[0], levels[1], levels[2], levels[3]);
    (south_west * (1.0 - row_ratio)) * (1.0 - column_ratio)
        + (south_east * (1.0 - row_ratio)) * column_ratio
        + (north_west * row_ratio) * (1.0 - column_ratio)
        + (north_east * row_ratio) * column_ratio
}

/// `interpolateHSV(ref HSV c1, ref HSV c2, float ratio)` (272-285).
///
/// `c1` is shifted by 360 in place so the two hues are on the same side of the
/// circle. `c2` is never shifted. A ratio at or below 0 answers `c1` and at or
/// above 1 answers `c2`, both before the shift.
///
/// The shift does persist into later cells — `hsv1` to `hsv3` are mutable
/// locals of `render`, as they are in the pin — and **the persistence changes the
/// bitmap**, which the module doc records the mutation that measures. Each of the
/// three is the first argument at exactly one call site, but `hsv3` is also the
/// second argument at the middle one and `hsv2` at the first, and `c2` is read by
/// value, so a hue the third branch moved is a partner an earlier branch reads
/// back and shifts in its turn. What the shift changes is the hue it returns, by
/// `360 * (1 - ratio)`, and with that generally the `toColor` sector.
fn interpolate_hsv(c1: &mut Hsv, c2: Hsv, ratio: f32) -> Hsv {
    if ratio <= 0.0 {
        return *c1;
    }
    if ratio >= 1.0 {
        return c2;
    }
    if c1.h - c2.h > 180.0 {
        c1.h -= 360.0;
    } else if c2.h - c1.h > 180.0 {
        c1.h += 360.0;
    }
    Hsv {
        h: c1.h * (1.0 - ratio) + c2.h * ratio,
        s: c1.s * (1.0 - ratio) + c2.s * ratio,
        v: c1.v * (1.0 - ratio) + c2.v * ratio,
    }
}

/// `fetchTexture` plus `computeAverageColor(SKBitmap)` (197-243): decode a
/// JPEG 2000 terrain texture and take the mean of its three channels.
///
/// `Ok(None)` is what the pin answers when CoreJ2K throws (214-218) or the asset
/// is missing or empty (202-206): the caller then uses its default colour. An
/// error is a Ferroan bound the pin does not have.
fn decode_average_colour(bytes: &[u8]) -> Result<Option<Rgba>, TileFailure> {
    use pnj2k::{Codestream, DecodeRequest, Decoder, Limits, Mode, decode::PixelFormat};

    // `probe` reads the main header and allocates nothing, so the declared size
    // is known before any pixel is. A codestream pnj2k cannot probe at all is
    // the same case as one CoreJ2K cannot decode.
    let info = match pnj2k::probe(bytes) {
        Ok(info) => info,
        Err(_) => return Ok(None),
    };
    let samples = u64::from(info.width) * u64::from(info.height);
    if samples > MAX_TEXTURE_SAMPLES {
        return Err(refuse_samples(samples));
    }

    let limits = Limits::default()
        .max_width(MAX_TEXTURE_SAMPLES as u32)
        .max_height(MAX_TEXTURE_SAMPLES as u32)
        .max_area(MAX_TEXTURE_SAMPLES);
    let codestream = match Codestream::parse_with_limits(bytes, Mode::Lenient, limits) {
        Ok(codestream) => codestream,
        Err(_) => return Ok(None),
    };
    let mut decoder = Decoder::new();
    let request = DecodeRequest::new().format(PixelFormat::Rgb8);
    let image = match decoder.decode(&codestream, bytes, &request) {
        Ok(image) => image,
        Err(_) => return Ok(None),
    };
    let pixels = match image.as_u8() {
        Some(pixels) => pixels,
        None => return Ok(None),
    };
    // The bound above measures the size the codestream *declares*; the divisor
    // `average_colour` divides by is the area of the image the decode
    // *answered*. `Limits` caps what `pnj2k` will allocate, but that is the
    // decoder's bound and not this row's, so the same figure is applied to the
    // second measurement rather than assumed from the first.
    //
    // It runs before anything is computed from the two dimensions. Both are
    // `u32`, so their product is at most 18,446,744,065,119,617,025 and cannot
    // itself overflow `u64`, but the `* 3` below does: a product past
    // 6,148,914,691,236,517,205 — `u64::MAX / 3`, reached by two sides of
    // 3,000,000,000 — overflows, which is a panic under `-C overflow-checks=on`
    // and a wrap in release. A bound six lines further down protects neither.
    let area = u64::from(image.width()) * u64::from(image.height());
    if area > MAX_TEXTURE_SAMPLES {
        return Err(refuse_samples(area));
    }
    // With the bound above, `area` is at most `MAX_TEXTURE_SAMPLES` and
    // `area * 3` at most 12,582,912, so neither multiply needs a checked form
    // and a checked one would only add an arm that answers the default colour
    // where an overflow should be loud. `usize::try_from` stays: it is the
    // conversion this code has always used and the one a 32-bit target needs.
    //
    // A buffer that is not exactly the image's own pixel count is a decode the
    // pin's CoreJ2K would not have answered with a bitmap either, so it takes
    // the default colour rather than averaging what is there.
    let expected = usize::try_from(area * 3);
    match expected {
        Ok(expected) if pixels.len() == expected => {}
        _ => return Ok(None),
    }
    Ok(Some(average_colour(pixels, image.width(), image.height())?))
}

/// The one sample bound, reported through `maptile.texture-samples`, from both
/// places a size that comes from outside is measured against it: the size the
/// codestream declares, before anything is allocated, and the area the decoded
/// image answers, before it is divided.
fn refuse_samples(samples: u64) -> TileFailure {
    ferroan_diag::refuse(
        ferroan_diag::MAPTILE_TEXTURE_SAMPLES,
        ferroan_diag::Kind::Hard,
        MAX_TEXTURE_SAMPLES,
        samples,
        "maptile",
    );
    TileFailure::TextureSamples {
        configured: MAX_TEXTURE_SAMPLES,
        observed: samples,
    }
}

/// `computeAverageColor(SKBitmap bmp)` (224-243).
///
/// The three sums are C# `int`s, so they wrap rather than saturate, and the
/// division truncates toward zero. The final `(byte)` keeps the low eight bits.
fn average_colour(pixels: &[u8], width: u32, height: u32) -> Result<Rgba, TileFailure> {
    let count = u64::from(width) * u64::from(height);
    if count == 0 {
        // `pixels` is `bmp.Width * bmp.Height`, so a zero-size image divides by
        // zero in the pin, outside `fetchTexture`'s try, and fails the tile.
        return Err(TileFailure::Dimensions {
            width: width as i32,
            height: height as i32,
        });
    }
    let mut red: i32 = 0;
    let mut green: i32 = 0;
    let mut blue: i32 = 0;
    for &[red_byte, green_byte, blue_byte] in pixels.as_chunks::<3>().0 {
        red = red.wrapping_add(i32::from(red_byte) & 0xff);
        green = green.wrapping_add(i32::from(green_byte) & 0xff);
        blue = blue.wrapping_add(i32::from(blue_byte) & 0xff);
    }
    // The divisor is a C# `int`. A sample count past `i32::MAX` is refused
    // through the same limit id rather than narrowed: `as i32` wraps it, a wrap
    // to 0 divides by zero and a wrap to negative divides by a negative. The
    // caller bounds the decoded area to `MAX_TEXTURE_SAMPLES`, so this is the
    // function's own boundary and not a path a codestream reaches today.
    let count = match i32::try_from(count) {
        Ok(value) => value,
        Err(_) => return Err(refuse_samples(count)),
    };
    Ok(Rgba::rgb(
        (red / count) as u8,
        (green / count) as u8,
        (blue / count) as u8,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map_tile::create_map_tile;
    use std::borrow::Cow;

    fn terrain(cells: Vec<f32>, width: i32, height: i32, water: f64) -> Terrain<'static> {
        Terrain {
            cells: Cow::Owned(cells),
            width,
            height,
            water_height: water,
            start_heights: [10.0; 4],
            height_ranges: [60.0; 4],
            terrain_textures: [Uuid::nil(); 4],
        }
    }

    /// A renderer whose fetch answers nothing, so every texture takes its
    /// default colour: the four config colours, which is what a stock region
    /// with no terrain assets in the store gets.
    fn no_fetch(id: Uuid) -> Result<Option<Vec<u8>>, TileFailure> {
        let _ = id;
        Ok(None)
    }

    #[test]
    fn a_flat_region_above_water_is_land_and_never_water() {
        // Every cell is 30, above the water level of 20, and all four elevation
        // corners are the same, so low is 10 and high is 60 everywhere. The
        // noise puts hmod between about 31.5 and 44.5, inside that range, so no
        // cell answers land 1 or land 4 exactly and none is water.
        let cells = vec![30.0f32; 4];
        let mut renderer = Renderer::new(&MapColours::defaults(), &no_fetch);
        let map = renderer.render(&terrain(cells, 2, 2, 20.0)).unwrap();
        assert_eq!((map.width(), map.height()), (2, 2));
        let water = MapColours::defaults().water;
        let land_one = Hsv::from_rgba(default_land(0)).to_rgba();
        let land_four = Hsv::from_rgba(default_land(3)).to_rgba();
        for y in 0..2 {
            for x in 0..2 {
                let pixel = map.get_pixel(x, y).unwrap();
                assert_ne!(pixel, water, "({x}, {y})");
                assert_ne!(pixel, land_one, "({x}, {y})");
                assert_ne!(pixel, land_four, "({x}, {y})");
            }
        }
    }

    #[test]
    fn water_is_the_key_whatever_the_depth() {
        let cells = vec![0.0f32, 19.0, 19.9, 0.0];
        let water = Rgba::rgb(0x1D, 0x47, 0x5F);
        let mut renderer = Renderer::new(&MapColours::defaults(), &no_fetch);
        let map = renderer.render(&terrain(cells, 2, 2, 20.0)).unwrap();
        for y in 0..2 {
            for x in 0..2 {
                assert_eq!(map.get_pixel(x, y), Some(water));
            }
        }
    }

    #[test]
    fn the_heightmap_is_flipped_in_y() {
        // One high cell at the heightmap's (0, 0), the south-west corner, and
        // water everywhere else. The corner is the last bitmap row.
        let cells = vec![100.0f32, 0.0, 0.0, 0.0];
        let water = MapColours::defaults().water;
        let mut renderer = Renderer::new(&MapColours::defaults(), &no_fetch);
        let map = renderer.render(&terrain(cells, 2, 2, 5.0)).unwrap();
        assert_ne!(map.get_pixel(0, 1), Some(water));
        assert_eq!(map.get_pixel(1, 1), Some(water));
        assert_eq!(map.get_pixel(0, 0), Some(water));
        assert_eq!(map.get_pixel(1, 0), Some(water));
    }

    #[test]
    fn the_integer_column_ratio_leaves_only_the_last_column_at_the_east_corner() {
        // `x / (hm.Width - 1)` and `y / (hm.Height - 1)` are integer divisions
        // (338, 341), so in a 4-wide region columns 0 to 2 all take the
        // south-west elevation pair and only column 3 takes the south-east one.
        // A float ratio would blend across the tile and column 1 would take a
        // third of the way to the east pair.
        //
        // The east, north and west corners are set at 999 so that a cell taking
        // them is above every height the noise can produce and answers land 1
        // exactly, while a cell taking the south-west pair at 10 to 60 is
        // interpolated. The terrain is flat at 35, so `getHeight` of the
        // north-east neighbour is the cell itself and no shadow runs.
        let width = 4i32;
        let mut renderer = Renderer::new(&MapColours::defaults(), &no_fetch);
        let terrain = Terrain {
            cells: Cow::Owned(vec![35.0f32; (width * 2) as usize]),
            width,
            height: 2,
            water_height: 5.0,
            start_heights: [10.0, 999.0, 999.0, 999.0],
            height_ranges: [60.0, 999.0, 999.0, 999.0],
            terrain_textures: [Uuid::nil(); 4],
        };
        let map = renderer.render(&terrain).unwrap();
        let land_one = Hsv::from_rgba(default_land(0)).to_rgba();
        // Column 3, row 0: the south-east pair is 999 to 999, every height is
        // at or below its low, so the colour is land 1 and nothing else.
        assert_eq!(map.get_pixel(3, 1), Some(land_one));
        // Column 1, row 0: the south-west pair is 10 to 60 and the height is
        // above both, so the colour is an interpolation. A float column ratio
        // of 1/3 would put the low at 339.7 and answer land 1 here too.
        assert_ne!(map.get_pixel(1, 1), Some(land_one));
        assert_ne!(map.get_pixel(0, 1), Some(land_one));
        assert_ne!(map.get_pixel(2, 1), Some(land_one));
    }

    /// The hue shift at 279-280, measured rather than argued.
    ///
    /// `#0000AA` and `#AAAAAA` are the third branch's two colours in the five
    /// keys `textured-keys-16` and `textured-branches-16` share: hue 240 against
    /// hue 0, so the difference is 240 and the shift fires. Only
    /// `textured-branches-16` puts a cell in that branch, and it is the recorded
    /// case that carries this: dropping the shift changes its bitmap and leaves
    /// `textured-keys-16`'s alone. Every figure below was computed from
    /// `TexturedMapTileRenderer.cs` 49-118 and 272-285 by an independent model of
    /// C#'s `float` rounding and its truncated `float` to `int` cast, not from
    /// this file.
    #[test]
    fn the_hue_shift_changes_the_colour_and_fires_at_most_once() {
        let mut three = Hsv::from_rgba(Rgba::rgb(0x00, 0x00, 0xAA));
        let four = Hsv::from_rgba(Rgba::rgb(0xAA, 0xAA, 0xAA));

        // `HSV(SKColor)` at 57-75: hue 240 with saturation 1 and value 170/255,
        // and grey, so hue 0 with saturation 0 and the same value.
        assert_eq!((three.h, three.s, three.v), (240.0, 1.0, 170.0 / 255.0));
        assert_eq!((four.h, four.s, four.v), (0.0, 0.0, 170.0 / 255.0));
        assert!(three.h - four.h > 180.0, "the shift must fire here");

        // Ratio 0.5: `c1.h` becomes -120, and the returned hue is
        // `-120 * 0.5 + 0 * 0.5`. Without the shift it would be `240 * 0.5`,
        // hue 120, sector 2, `(pi, vi, ti)` — a green. With it the hue is -60,
        // `(int)(-1.0) % 6` is -1 in C#'s truncated remainder, and `toColor`
        // answers from its `default` arm at 115-116, `(vi, pi, qi)` — a
        // magenta. The two are nothing alike, so a port that dropped the shift
        // cannot reproduce a tile that reached this branch.
        let blended = interpolate_hsv(&mut three, four, 0.5);
        assert_eq!(
            three.h, -120.0,
            "the shift must have moved the caller's hue"
        );
        assert_eq!(blended.h, -60.0);
        assert_eq!(blended.s, 0.5);
        assert_eq!(blended.to_rgba(), Rgba::rgb(170, 85, 170));

        // The shift does persist into later cells, because `hsv1` to `hsv3` are
        // mutable locals of `render` as they are in the pin. For *this* pair the
        // second call cannot shift again, since `-120 - 0` and `0 - (-120)` are
        // both within 180, and that is what the two assertions below pin. It is
        // **not** true that persistence is unobservable in `render`: the comment
        // here used to claim it was, and rebuilding the four hues per cell fails
        // `every_recorded_bitmap_matches_the_pin` on `textured-branches-16`. The
        // pair this test holds is (240 shifted to -120, 0); the case the fixture
        // catches needs the shifted hue read back as `c2` at an earlier branch's
        // site, and this call site is the third branch's own.
        let again = interpolate_hsv(&mut three, four, 0.5);
        assert_eq!(three.h, -120.0, "a second call must not shift again");
        assert_eq!(again, blended);

        // The two early returns at 273-276 run before the shift, so a cell at a
        // threshold leaves the caller's hue alone.
        let mut untouched = Hsv::from_rgba(Rgba::rgb(0x00, 0x00, 0xAA));
        assert_eq!(interpolate_hsv(&mut untouched, four, 0.0), untouched);
        assert_eq!(untouched.h, 240.0);
        let mut crossed = Hsv::from_rgba(Rgba::rgb(0x00, 0x00, 0xAA));
        assert_eq!(interpolate_hsv(&mut crossed, four, 1.0), four);
        assert_eq!(crossed.h, 240.0);
    }

    /// `getHeight` (289-294): the two middle cells are added as `float`s.
    ///
    /// `0.444`, `.222` and `.112` are `double` literals, so each product promotes
    /// its `float` cell to `double` first — except `(hm[x + 1, y] + hm[x, y + 1])`,
    /// which is a sum of two `float`s and rounds to `float` before `.222`
    /// multiplies it. These four cells are a pair the two orders part on. The
    /// float sum is 555.4334716796875 and the double sum is 555.4334411621094, and
    /// after the closing `as float` the two heights are adjacent floats:
    /// `0x432BEEE4` and `0x432BEEE3`, one ULP apart at 171.93316650390625.
    ///
    /// The difference reaches a bitmap only when `hmod` lands within about 1e-4 of
    /// a branch threshold or a shadow's `0.3f`, so no recorded case can be relied
    /// on to expose it and the decision is pinned here instead. The four inputs
    /// are 89.51083374023438, 317.48004150390625, 237.95339965820312 and
    /// 79.32249450683594; the bits are what round-trip exactly.
    #[test]
    fn get_height_sums_the_two_middle_cells_as_floats() {
        let cell = |bits: u32| f32::from_bits(bits);
        let map = terrain(
            vec![
                cell(0x42B3_058C), // (x, y)
                cell(0x439E_BD72), // (x + 1, y)
                cell(0x436D_F412), // (x, y + 1)
                cell(0x429E_A51E), // (x + 1, y + 1)
            ],
            2,
            2,
            5.0,
        );
        let height = get_height(&map, 0, 0);
        assert_eq!(height.to_bits(), 0x432B_EEE4);
        // The same float written short. 171.93317 is the nearest `f32` to the
        // exact 171.93316650390625 and carries those bits; the `to_bits` line
        // above is what pins it, and a longer literal would only promise the
        // precision an `f32` does not have.
        assert_eq!(height, 171.93317f32);

        // What the double order would answer, for the record: the same expression
        // with the middle summed in `double` is one ULP below.
        let middle = f64::from(cell(0x439E_BD72)) + f64::from(cell(0x436D_F412));
        let other = (f64::from(cell(0x42B3_058C)) * 0.444
            + middle * 0.222
            + f64::from(cell(0x429E_A51E)) * 0.112) as f32;
        assert_eq!(other.to_bits(), 0x432B_EEE3);
        assert_ne!(height, other);
    }

    /// The counter `ferroan_diag::metrics()` carries for one limit id, or 0 when
    /// no row carries it. `refuse` keys the counter by `(id, action)` and this
    /// id has only the refuse action, so the first row is the one.
    fn limit_hits(id: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\"");
        for line in ferroan_diag::metrics().lines() {
            if let Some(rest) = line.strip_prefix(&prefix) {
                let (_, count) = rest.split_once("} ").expect("a metrics row");
                return count.parse().expect("a metrics count");
            }
        }
        0
    }

    /// The guard the two tests that raise `maptile.texture-samples` take in turn.
    ///
    /// `limit_hits` reads a counter `ferroan_diag` carries for the whole process,
    /// and cargo runs one binary's tests on parallel threads, so an exact delta
    /// is sound only where no other test raises the id between the two reads. Two
    /// tests raise it: the one that refuses a codestream past the bound on its
    /// declared size, and the one that refuses a sample count no `int` holds.
    ///
    /// The pattern is the synchronous form of the shared-resource guard
    /// `crates/ferroan-region/src/groups.rs` uses for its column bytes.
    static SAMPLE_REFUSAL_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Take the guard above, recovering one a panic in the test that held it left
    /// poisoned, so a failing assertion cannot wedge the other.
    fn serialise_sample_refusals() -> std::sync::MutexGuard<'static, ()> {
        match SAMPLE_REFUSAL_SERIAL.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    /// `maptile.texture-samples` is the one refusal Ferroan makes that the pin
    /// does not, so it is exercised here rather than only written down.
    ///
    /// The codestream is a real 2 by 2 `pnj2k` encode with its SIZ reference
    /// grid widened. `probe` reads the main header and allocates nothing, so the
    /// refusal happens on the declared size and the tile data below it is never
    /// read; encoding 8192 by 1024 for real would cost 24 MiB of pixels and
    /// prove the same thing.
    #[test]
    fn a_codestream_past_the_sample_bound_is_refused_on_its_declared_size() {
        let _serial = serialise_sample_refusals();
        let id = Uuid::parse_str("11111111-2222-3333-4444-555555555558").unwrap();
        let (width, height) = (8192u32, 1024u32);
        let mut bytes = solid_codestream(1, 2, 3);
        // SOC at 0, SIZ at 2. Inside the segment Lsiz is at 4, Rsiz at 6, the
        // reference grid Xsiz and Ysiz at 8 and 12, the image offsets at 16 and
        // 20, and the one tile's XTsiz and YTsiz at 24 and 28. Only the four
        // declared sizes are touched, so the COD and the tile data stay the
        // encoder's own and only the declared size is not.
        for (offset, value) in [(8, width), (12, height), (24, width), (28, height)] {
            bytes[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
        }

        // The patch is proved rather than assumed: `probe` reads the same header
        // the refusal does, and it now reports the declared size.
        let info = pnj2k::probe(&bytes).expect("a widened main header probes");
        assert_eq!((info.width, info.height), (width, height));
        let samples = u64::from(info.width) * u64::from(info.height);
        assert!(
            samples > MAX_TEXTURE_SAMPLES,
            "{samples} must cross the bound"
        );

        let before = limit_hits(ferroan_diag::MAPTILE_TEXTURE_SAMPLES);
        let cells = [30.0f32; 4];
        let terrain = Terrain {
            cells: Cow::Borrowed(&cells),
            width: 2,
            height: 2,
            water_height: 20.0,
            start_heights: [10.0; 4],
            height_ranges: [60.0; 4],
            terrain_textures: [id; 4],
        };
        let fetch = |_: Uuid| -> Result<Option<Vec<u8>>, TileFailure> { Ok(Some(bytes.clone())) };
        assert_eq!(
            create_map_tile(&terrain, true, &MapColours::defaults(), &fetch).err(),
            Some(TileFailure::TextureSamples {
                configured: MAX_TEXTURE_SAMPLES,
                observed: samples,
            }),
            "the refusal has to name the bound and the size that crossed it"
        );
        // A delta of one is sound because the guard above is held across both
        // reads and these are the only two tests in the crate that raise this
        // id. Cargo runs one binary's tests on parallel threads, so without the
        // guard the other test's two refusals could land between them.
        assert_eq!(
            limit_hits(ferroan_diag::MAPTILE_TEXTURE_SAMPLES) - before,
            1,
            "a limit hit has to leave a readout"
        );
    }

    #[test]
    fn a_one_cell_map_is_refused_rather_than_dividing_by_zero() {
        let mut renderer = Renderer::new(&MapColours::defaults(), &no_fetch);
        let error = renderer
            .render(&terrain(vec![30.0f32], 1, 1, 5.0))
            .err()
            .unwrap();
        assert_eq!(
            error,
            TileFailure::Dimensions {
                width: 1,
                height: 1
            }
        );
    }

    #[test]
    fn a_zero_texture_id_takes_its_default_and_is_not_fetched() {
        let seen = std::cell::RefCell::new(Vec::new());
        let fetch = |id: Uuid| {
            seen.borrow_mut().push(id);
            Ok(None)
        };
        let mut renderer = Renderer::new(&MapColours::defaults(), &fetch);
        let colour = renderer
            .average_colour(Uuid::nil(), Rgba::rgb(1, 2, 3))
            .unwrap();
        assert_eq!(colour, Rgba::rgb(1, 2, 3));
        assert!(
            seen.borrow().is_empty(),
            "a zero id must not reach the asset service"
        );
    }

    #[test]
    fn the_five_seeded_ids_answer_without_a_fetch() {
        let colours = MapColours::defaults();
        let fetch = |_id: Uuid| -> Result<Option<Vec<u8>>, TileFailure> {
            Err(TileFailure::AssetService { id: Uuid::nil() })
        };
        let mut renderer = Renderer::new(&colours, &fetch);
        for (id, expected) in [
            (DEFAULT_TERRAIN_TEXTURE_1, colours.land[0]),
            (DEFAULT_TERRAIN_TEXTURE_2, colours.land[1]),
            (DEFAULT_TERRAIN_TEXTURE_3, colours.land[2]),
            (DEFAULT_TERRAIN_TEXTURE_4, colours.land[3]),
            (BLANK_TEXTURE_UUID, Rgba::WHITE),
        ] {
            assert_eq!(
                renderer.average_colour(id, Rgba::rgb(9, 9, 9)).unwrap(),
                expected
            );
        }
    }

    #[test]
    fn an_unknown_id_is_fetched_once_and_then_cached() {
        let id = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
        let calls = std::cell::Cell::new(0usize);
        let fetch = |_: Uuid| -> Result<Option<Vec<u8>>, TileFailure> {
            calls.set(calls.get() + 1);
            Ok(Some(solid_codestream(40, 80, 120)))
        };
        let mut renderer = Renderer::new(&MapColours::defaults(), &fetch);
        let first = renderer.average_colour(id, Rgba::rgb(9, 9, 9)).unwrap();
        let second = renderer.average_colour(id, Rgba::rgb(9, 9, 9)).unwrap();
        // A lossless codestream of one colour, so the mean is that colour.
        assert_eq!(first, Rgba::rgb(40, 80, 120));
        assert_eq!(first, second);
        assert_eq!(calls.get(), 1, "the pin caches the average it computed");
    }

    #[test]
    fn a_missing_asset_answers_the_default_and_is_cached() {
        let id = Uuid::parse_str("11111111-2222-3333-4444-555555555556").unwrap();
        let default = Rgba::rgb(7, 8, 9);
        let calls = std::cell::Cell::new(0usize);
        let fetch = |_: Uuid| -> Result<Option<Vec<u8>>, TileFailure> {
            calls.set(calls.get() + 1);
            Ok(None)
        };
        let mut renderer = Renderer::new(&MapColours::defaults(), &fetch);
        assert_eq!(renderer.average_colour(id, default).unwrap(), default);
        assert_eq!(
            renderer.average_colour(id, Rgba::rgb(1, 1, 1)).unwrap(),
            default
        );
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn an_undecodable_asset_answers_the_default_rather_than_failing_the_tile() {
        let id = Uuid::parse_str("11111111-2222-3333-4444-555555555557").unwrap();
        let default = Rgba::rgb(7, 8, 9);
        let fetch =
            |_: Uuid| -> Result<Option<Vec<u8>>, TileFailure> { Ok(Some(vec![0x99u8; 64])) };
        let mut renderer = Renderer::new(&MapColours::defaults(), &fetch);
        assert_eq!(renderer.average_colour(id, default).unwrap(), default);
    }

    #[test]
    fn a_service_that_throws_fails_the_tile() {
        let id = Uuid::parse_str("11111111-2222-3333-4444-555555555558").unwrap();
        let fetch = |_: Uuid| -> Result<Option<Vec<u8>>, TileFailure> {
            Err(TileFailure::AssetService { id })
        };
        let mut renderer = Renderer::new(&MapColours::defaults(), &fetch);
        let error = renderer
            .average_colour(
                Uuid::parse_str("99999999-9999-9999-9999-999999999999").unwrap(),
                Rgba::BLACK,
            )
            .err()
            .unwrap();
        assert!(matches!(error, TileFailure::AssetService { .. }));
    }

    #[test]
    fn the_average_of_a_known_texture_is_the_mean_of_its_channels() {
        // Two red and two blue pixels: the mean is (127, 0, 127).
        let pixels = [255u8, 0, 0, 255, 0, 0, 0, 0, 255, 0, 0, 255];
        let colour = average_colour(&pixels, 2, 2).unwrap();
        assert_eq!(colour, Rgba::rgb(127, 0, 127));
        // A zero-size image divides by zero in the pin.
        assert!(average_colour(&[], 0, 0).is_err());
    }

    #[test]
    fn a_sample_count_no_int_holds_is_refused_rather_than_narrowed() {
        // This test raises the id twice, so it takes the same guard the test
        // above holds across its own two reads.
        let _serial = serialise_sample_refusals();
        // `average_colour` divides by the sample count as a C# `int`. 2^32
        // narrows to 0 and divides by zero; 2^31 narrows to `i32::MIN` and
        // divides by a negative, which answers a mean of zero rather than
        // refusing. Both go through `maptile.texture-samples`, the id the
        // declared size goes through, so the readout exists whichever of the two
        // measurements is past the bound.
        assert_eq!(
            average_colour(&[], 65536, 65536),
            Err(TileFailure::TextureSamples {
                configured: MAX_TEXTURE_SAMPLES,
                observed: 4294967296,
            }),
            "65536 by 65536 is 2^32 samples"
        );
        assert_eq!(
            average_colour(&[], 65536, 32768),
            Err(TileFailure::TextureSamples {
                configured: MAX_TEXTURE_SAMPLES,
                observed: 2147483648,
            }),
            "65536 by 32768 is 2^31 samples"
        );
        // The bound is not the narrowing: a count inside it divides, and one
        // sample of a known value answers that value.
        assert_eq!(average_colour(&[7, 8, 9], 1, 1), Ok(Rgba::rgb(7, 8, 9)));
    }

    fn default_land(index: usize) -> Rgba {
        MapColours::defaults().land[index]
    }

    /// A lossless 2 by 2 JPEG 2000 codestream of one colour, encoded by `pnj2k`
    /// itself. This test is about the renderer's cache and about a decode that
    /// round trips; the decoder's parity with the pin's CoreJ2K is proved by
    /// `fixtures/maptile`, which the C# oracle decodes on its own side.
    fn solid_codestream(red: u8, green: u8, blue: u8) -> Vec<u8> {
        use pnj2k::{EncodeParams, Encoder, ImageRef};
        let params = EncodeParams::builder()
            .reversible(true)
            .build()
            .expect("a reversible Part 1 profile builds");
        let pixels = [
            red, green, blue, red, green, blue, red, green, blue, red, green, blue,
        ];
        Encoder::new(params)
            .encode(&ImageRef::new(&pixels, 2, 2, 6, 3))
            .expect("a lossless 2 by 2 encodes")
    }
}
#[cfg(test)]
mod fixtures {
    use pnj2k::{EncodeParams, Encoder, ImageRef};
    use sha2::{Digest, Sha256};

    /// The two committed patterns, re-encoded. `fixtures/maptile/textures.txt`
    /// holds pnj2k 0.3.0's reversible (5/3) codestream of each, and the map tile
    /// oracle decodes those same bytes with the pin's CoreJ2K, so a re-encode
    /// that differs means the fixture is no longer what this decoder produced.
    #[test]
    fn the_committed_textures_are_the_pin_s_patterns() {
        let mut a = Vec::new();
        for _ in 0..8 {
            a.extend_from_slice(&[200u8, 100, 50]);
        }
        for _ in 0..8 {
            a.extend_from_slice(&[100u8, 200, 50]);
        }
        let mut b = Vec::new();
        for _ in 0..16 {
            b.extend_from_slice(&[17u8, 231, 99]);
        }
        let committed = committed_textures();
        assert_eq!(committed.len(), 3);
        assert_eq!(encode(&a, 4, 4), committed[0].2, "pattern A");
        assert_eq!(encode(&b, 4, 4), committed[1].2, "pattern B");
        // The third is not a codestream: 64 bytes that are not one at all.
        assert_eq!(committed[2].2, vec![0x99u8; 64]);
        // Each line's digest is over the bytes on that line.
        for (id, digest, bytes) in &committed {
            assert_eq!(
                hex(&Sha256::digest(bytes)[..]),
                *digest,
                "{id} does not match its own digest"
            );
        }
    }

    /// `fixtures/maptile/textures.txt`: id, SHA-256 of the bytes, bytes.
    fn committed_textures() -> Vec<(String, String, Vec<u8>)> {
        let text = include_str!("../../../fixtures/maptile/textures.txt");
        text.lines()
            .filter(|line| !line.starts_with('#') && !line.trim().is_empty())
            .map(|line| {
                let mut fields = line.split(' ');
                let id = fields.next().unwrap_or_default().to_string();
                let digest = fields.next().unwrap_or_default().to_string();
                let hexed = fields.next().unwrap_or_default();
                let bytes: Vec<u8> = (0..hexed.len() / 2)
                    .map(|index| u8::from_str_radix(&hexed[index * 2..index * 2 + 2], 16).unwrap())
                    .collect();
                (id, digest, bytes)
            })
            .collect()
    }

    fn encode(pixels: &[u8], width: u32, height: u32) -> Vec<u8> {
        let params = EncodeParams::builder()
            .reversible(true)
            .build()
            .expect("a reversible Part 1 profile builds");
        Encoder::new(params)
            .encode(&ImageRef::new(pixels, width, height, width as usize * 3, 3))
            .expect("the pattern encodes")
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}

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
//   Source/OpenSim.Region.CoreModules/World/LegacyMap/ShadedMapTileRenderer.cs
//     (TerrainToBitmap)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `ShadedMapTileRenderer.TerrainToBitmap`: the renderer `TextureOnMapTile`
//! false selects. Land is green by height, water is the `MapColorWater` key,
//! and a cell that is higher than the one to its north-east darkens that
//! neighbour.
//!
//! Three things in the pin have no effect on the output and are not carried
//! over, each recorded here so a reader of the C# can see it was read. The
//! fourth bullet below is not one of them and is not something the port drops:
//! `ShadowDebugContinue` does change the output, and the port carries it.
//!
//! * `low` and `high` (92-104) are computed over the whole heightmap and never
//!   used. The comment at 120-121 works out that the scale they were meant for
//!   cancels.
//! * The highlight arm (184-201) builds a lightened `SKColor` from
//!   `hfdiffihighlight` and never writes it back, so that whole term is dead.
//!   Only the darken arm (202-225) reaches the bitmap.
//! * The water branch's depth (244-252) is computed and never used. Line 256
//!   writes `m_color_water` whatever the depth is, so the tile carries no
//!   shading under water.
//! * `ShadowDebugContinue` (88) is a local of one `TerrainToBitmap` call, true
//!   until the `catch (OverflowException)` at 178 runs, and the port carries it
//!   as `shadow_debug_continue` because that catch **can** run. The conversion
//!   at 164 is unchecked and saturates in both directions from .NET 9 on x64,
//!   and only its negative half reaches the catch: a magnitude past `2^31` gives
//!   `int.MinValue`, and `Math.Abs(int.MinValue)` throws in every compilation
//!   setting because it is an explicit guard in the base class library and not a
//!   checked arithmetic operation, so the project's lack of
//!   `CheckForOverflowUnderflow` does not prevent it. The same magnitude in the
//!   positive direction gives `int.MaxValue`, whose `Math.Abs` is itself and
//!   whose `+ 1` wraps to `int.MinValue` under the project's unchecked
//!   arithmetic and does **not** throw, so a tile whose first overflowing cell
//!   is a tall one goes on darkening after it. `shadow_term` answers `None` for
//!   the negative case alone, the term stays at the 0 the pin initialised it to
//!   at 157, and the flag then gates the darken arm at 209 for the rest of the
//!   tile. Both `catch (ArgumentException)` arms (228 and 258) are unreachable,
//!   because SkiaSharp refuses only an index outside the bitmap and every index
//!   here comes from the heightmap's own dimensions.
//!
//! The integer arithmetic below uses Rust's `wrapping_` forms, so the bits match
//! the pin's unchecked arithmetic and `-C overflow-checks=on` cannot turn a wrap
//! into a panic.

use crate::bitmap::Bitmap;
use crate::colour::{Rgba, f32_to_i32};
use crate::map_tile::{Terrain, TileFailure};

/// `ShadedMapTileRenderer.TerrainToBitmap`.
///
/// `water` is the `MapColorWater` key, already parsed. The bitmap is sized from
/// the heightmap's own dimensions, as `MapImageModule.CreateMapTile` does at
/// 110-113; the pin logs a mismatch with the bitmap it was handed (82-86) and
/// carries on, so there is nothing to report here.
pub fn render(terrain: &Terrain, water: Rgba) -> Result<Bitmap, TileFailure> {
    // The mismatch `create_map_tile` refuses, for a caller that reaches the
    // renderer directly. `cells`, `width` and `height` are three public fields
    // and nothing ties them together, and a buffer shorter than the grid would
    // draw the cells it does not hold as 0 — under every water height in a sane
    // region — instead of answering an error.
    if !terrain.holds_its_grid() {
        return Err(TileFailure::Dimensions {
            width: terrain.width,
            height: terrain.height,
        });
    }
    let width = terrain.width;
    let height = terrain.height;
    let mut map = Bitmap::new(width, height).ok_or(TileFailure::Dimensions { width, height })?;
    // `(float)m_scene.RegionInfo.RegionSettings.WaterHeight` (106).
    let water_height = terrain.water_height as f32;
    // The pin's `ShadowDebugContinue` (88), a local of this one call: a cell
    // whose shadow term threw stops every later cell darkening, and nothing sets
    // it back. It is declared outside both loops for that reason.
    let mut shadow_debug_continue = true;

    for x in 0..width {
        for y in 0..height {
            // Y flip the coordinates for the bitmap: the heightmap's origin is
            // the lower left, the bitmap's is the upper left (112-113).
            let yr = (height - 1) - y;
            let heightvalue = terrain.cell(x, y);

            if heightvalue > water_height {
                let land = clamp_land(heightvalue);
                map.set_pixel(x, yr, Rgba::rgb(land as u8, 100, land as u8));

                if x < width - 1 && yr < height - 1 {
                    // Light from the north-east: compare with the cell one step
                    // up and to the right in heightmap terms (139-147). The
                    // outer test bounds `x` and leaves `y` free to be the last
                    // row, so the pin's own inner test (145) decides whether
                    // there is a north-east cell at all; without one the
                    // comparison height stays 0, as at 143.
                    let hfvalue = finite(terrain.cell(x, y));
                    let hfvaluecompare = if x + 1 < width && y + 1 < height {
                        finite(terrain.cell(x + 1, y + 1))
                    } else {
                        0.0
                    };
                    let hfdiff = hfvalue - hfvaluecompare;

                    // `Math.Abs((int)(hfdiff * 4.5f)) + 1` (164), plus the
                    // fraction term only when the difference has one (165-169).
                    // The pin runs both inside one `try`, so when the first
                    // term's `Abs` throws the second never runs and `hfdiffi`
                    // keeps the 0 it was initialised to at 157.
                    let hfdiffi = match shadow_term(hfdiff) {
                        Some(term) => term.wrapping_add(if hfdiff % 1.0 != 0.0 {
                            f32_to_i32((hfdiff % 1.0) * 5.0)
                                .wrapping_sub(1)
                                .wrapping_abs()
                        } else {
                            0
                        }),
                        None => {
                            shadow_debug_continue = false;
                            0
                        }
                    };

                    if hfdiff < -0.3f32 && shadow_debug_continue {
                        // This cell is lower than the north-east one, so the
                        // neighbour already drawn to its left and below is
                        // blackened (211-223) — unless an earlier cell's
                        // `OverflowException` set the pin's flag false, which
                        // gates this arm at 209 for the rest of the tile.
                        darken_neighbour(&mut map, x, yr, height, hfdiffi);
                    }
                }
            } else {
                // Under the water level: paint the water colour. The pin's
                // depth computation above it is dead (244-252).
                map.set_pixel(x, yr, water);
            }
        }
    }

    Ok(map)
}

/// `(float)hm[x, y]` with the pin's three guards (123-128): a non-finite height
/// is 0, and the value is clamped to 0..255 before it becomes a byte.
///
/// This is not `f32::clamp`. `clamp` answers NaN with NaN, and the pin answers
/// it with 0 (123-124), so the two differ on a heightmap that holds one.
///
/// The guards run **after** the water comparison, at 117 before 123, not before
/// it, so a cell above the water height that holds +infinity is land painted 0
/// and a cell holding NaN is water. The pin's textured renderer guards first
/// (347-348) and answers water for the same cell, so the two renderers differ on
/// a non-finite height and this port carries both as written.
fn clamp_land(heightvalue: f32) -> f32 {
    if heightvalue.is_infinite() || heightvalue.is_nan() {
        return 0.0;
    }
    if heightvalue > 255.0 {
        return 255.0;
    }
    if heightvalue < 0.0 {
        return 0.0;
    }
    heightvalue
}

/// Blacken the neighbour the pin blackens (211-223): the pixel one column left
/// and one row below, which the loop has already drawn.
///
/// The pin's own tests are `x - 1 > 0`, not `x - 1 >= 0`, so column 0 is never
/// darkened, and `yr + 1 < hm.Height`, so the last row reaches nothing. Both are
/// kept as written.
///
/// Only the first can decide. Every call comes from inside `x < width - 1 &&
/// yr < height - 1` (140), and `yr < height - 1` is the same inequality on
/// integers as `yr + 1 < height`, so the second is true at every call in the pin
/// and in the port and no terrain makes it the refusal. The test for the clause
/// that does decide is `column_zero_is_never_darkened`, in the tests below;
/// nothing can test this one, and the test after it says so rather than claiming
/// that it does.
fn darken_neighbour(map: &mut Bitmap, x: i32, yr: i32, height: i32, delta: i32) {
    if !(x - 1 > 0 && yr + 1 < height) {
        return;
    }
    let Some(neighbour) = map.get_pixel(x - 1, yr + 1) else {
        return;
    };
    let r = darken(neighbour.red as i32, delta);
    let g = darken(neighbour.green as i32, delta);
    let b = darken(neighbour.blue as i32, delta);
    map.set_pixel(x - 1, yr + 1, Rgba::rgb(r, g, b));
}

/// The same non-finite guard the pin applies to the two shadow heights (149-153).
fn finite(value: f32) -> f32 {
    if value.is_infinite() || value.is_nan() {
        0.0
    } else {
        value
    }
}

/// `Math.Abs((int)(value * 4.5f)) + 1` (164, 171), or `None` for the
/// `OverflowException` the pin's `catch` at 178 takes.
///
/// The conversion saturates in both directions from .NET 9 on x64, so only the
/// negative one throws. A height difference past about 477,218,589 metres,
/// `2^31 / 4.5`, saturates `(int)` to `int.MinValue`, and `Math.Abs(int.MinValue)`
/// has no representable negative and the base class library guards it explicitly
/// rather than leaving it to `CheckForOverflowUnderflow` — so the project's
/// setting does not prevent the throw. The same difference in the positive
/// direction saturates to `int.MaxValue`, whose `Math.Abs` is itself and whose
/// `+ 1` wraps to `int.MinValue` in the project's unchecked arithmetic and does
/// not throw, so a tile whose first overflowing cell is a tall one goes on
/// darkening after it. That is the half an earlier revision of `f32_to_i32` got
/// wrong, and `a_positive_overflow_first_keeps_darkening_the_tile` below and the
/// `shaded-positive-overflow-16` oracle case both record it.
///
/// `i32::MIN` is therefore the negative-saturation answer alone: a positive
/// magnitude past `2^31` answers `i32::MAX` and cannot reach the arm below. That
/// is what makes `None` the whole catch.
///
/// The pin's other two terms cannot throw either. The fraction term at 168 is
/// `(hfdiff % 1f) * 5f - 1`, inside −6..4. The highlight term at 171 scales
/// `hfdiff` by 0.18 before the same 4.5, so it saturates only past about 2.65e9,
/// where 164 saturated long before, and it is inside the same `try`: a negative
/// `hfdiff` that threw at 164 never reaches it, and a positive one that
/// saturated at 164 leaves it saturating too, which wraps and does not throw.
fn shadow_term(value: f32) -> Option<i32> {
    match f32_to_i32(value * 4.5f32) {
        // The pin's throw, `Math.Abs(int.MinValue)`, and reachable only from a
        // negative magnitude: a positive one saturates to `i32::MAX`.
        i32::MIN => None,
        // `Math.Abs(int.MaxValue) + 1` wraps to `int.MinValue` and does not
        // throw, so the positive saturation is an ordinary term here.
        scaled => Some(scaled.wrapping_abs().wrapping_add(1)),
    }
}

/// `(byte)((component - delta > 0) ? component - delta : 0)` (217-220). The
/// difference is an `int` that can overflow, so it wraps as the pin's does, the
/// test is on the wrapped value, and the cast keeps the low eight bits: a
/// difference past 255 does not clamp to 255, it wraps round.
fn darken(component: i32, delta: i32) -> u8 {
    let difference = component.wrapping_sub(delta);
    if difference > 0 { difference as u8 } else { 0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::borrow::Cow;

    const WATER: Rgba = Rgba {
        red: 0x1D,
        green: 0x47,
        blue: 0x5F,
        alpha: 255,
    };

    /// A 4 by 4 terrain of `value` at every cell.
    fn flat(value: f32) -> Vec<f32> {
        vec![value; 16]
    }

    fn terrain(cells: Vec<f32>, water: f64) -> Terrain<'static> {
        Terrain {
            cells: Cow::Owned(cells),
            width: 4,
            height: 4,
            water_height: water,
            start_heights: [10.0; 4],
            height_ranges: [60.0; 4],
            terrain_textures: [uuid::Uuid::nil(); 4],
        }
    }

    /// A 4 by 4 terrain of one height with `(x, y, height)` edits applied.
    fn terrain_of(edits: &[(i32, i32, f32)], water: f64) -> Terrain<'static> {
        let mut cells = flat(20.0);
        for &(x, y, height) in edits {
            cells[(y * 4 + x) as usize] = height;
        }
        terrain(cells, water)
    }

    #[test]
    fn a_flat_region_above_water_is_one_green_and_below_water_is_the_key() {
        // Every cell is land at 20 and every neighbour is level, so no shadow
        // runs and all sixteen pixels are the one colour.
        let map = render(&terrain_of(&[], 10.0), WATER).unwrap();
        for y in 0..4 {
            for x in 0..4 {
                assert_eq!(map.get_pixel(x, y), Some(Rgba::rgb(20, 100, 20)));
            }
        }

        // The same terrain under a water level of 30 is all water, and one at
        // exactly 20 is water too, because the test is `>`.
        for water in [20.0f64, 30.0] {
            let map = render(&terrain_of(&[], water), WATER).unwrap();
            for y in 0..4 {
                for x in 0..4 {
                    assert_eq!(map.get_pixel(x, y), Some(WATER), "water {water}");
                }
            }
        }
    }

    #[test]
    fn a_cell_exactly_at_the_water_level_is_water() {
        // The test is `heightvalue > waterHeight`, so equality is water.
        let map = render(&terrain_of(&[], 20.0), WATER).unwrap();
        assert_eq!(map.get_pixel(0, 0), Some(WATER));
        let map = render(&terrain_of(&[(0, 0, 20.5)], 20.0), WATER).unwrap();
        assert_eq!(map.get_pixel(0, 3), Some(Rgba::rgb(20, 100, 20)));
    }

    #[test]
    fn the_heightmap_is_flipped_in_y() {
        // Row 0 of the heightmap is the south edge, so it lands on the last
        // bitmap row. A renderer that kept the order would put the high row at
        // the top.
        let map = render(&terrain_of(&[(0, 0, 200.0)], 5.0), WATER).unwrap();
        assert_eq!(map.get_pixel(0, 3), Some(Rgba::rgb(200, 100, 200)));
        assert_eq!(map.get_pixel(0, 0), Some(Rgba::rgb(20, 100, 20)));
    }

    #[test]
    fn a_cell_higher_than_its_north_east_darkens_that_neighbour() {
        // (2, 1) at 20 against (3, 2) at 30: hfdiff is -10, past -0.3, so the
        // pixel to the left and below it in the bitmap is blackened by
        // `Math.Abs((int)(-10 * 4.5)) + 1`, which is 46. `-10 % 1` is 0, so the
        // fraction term is absent. That pixel is (1, 3), drawn from (1, 0).
        let map = render(&terrain_of(&[(3, 2, 30.0)], 5.0), WATER).unwrap();
        assert_eq!(map.get_pixel(1, 3), Some(Rgba::rgb(0, 54, 0)));
        // The cell that caused it keeps its own height, and its north-east
        // neighbour is drawn at 30.
        assert_eq!(map.get_pixel(2, 2), Some(Rgba::rgb(20, 100, 20)));
        assert_eq!(map.get_pixel(3, 1), Some(Rgba::rgb(30, 100, 30)));
    }

    #[test]
    fn a_fractional_difference_adds_the_fraction_term() {
        // (2, 1) at 20 against (3, 2) at 21.5: hfdiff is -1.5.
        // `Math.Abs((int)(-1.5 * 4.5)) + 1` is 7, and `-1.5 % 1` is -0.5, so
        // `Math.Abs((int)(-0.5 * 5) - 1)` is 3 and the delta is 10.
        let map = render(&terrain_of(&[(3, 2, 21.5)], 5.0), WATER).unwrap();
        assert_eq!(map.get_pixel(1, 3), Some(Rgba::rgb(10, 90, 10)));
    }

    #[test]
    fn a_difference_inside_the_dead_band_changes_nothing() {
        // hfdiff of -0.2 is not past -0.3, so neither arm runs. -0.31 is, and
        // gives `Math.Abs((int)(-0.31 * 4.5)) + 1` = 2 plus the fraction term
        // `Math.Abs((int)(-0.31 % 1 * 5) - 1)` = `Math.Abs((int)(-1.55) - 1)`
        // = 2, so 4.
        let map = render(&terrain_of(&[(3, 2, 20.2)], 5.0), WATER).unwrap();
        assert_eq!(map.get_pixel(1, 3), Some(Rgba::rgb(20, 100, 20)));
        let map = render(&terrain_of(&[(3, 2, 20.31)], 5.0), WATER).unwrap();
        assert_eq!(map.get_pixel(1, 3), Some(Rgba::rgb(16, 96, 16)));
    }

    #[test]
    fn a_higher_cell_never_lightens_anything() {
        // (2, 1) at 30 against (3, 2) at 20: hfdiff is +10, past +0.3, so the
        // pin builds a lightened colour and writes nothing. Every pixel keeps
        // its own height, including the one the highlight arm would have raised.
        let map = render(&terrain_of(&[(2, 1, 30.0)], 5.0), WATER).unwrap();
        for y in 0..4 {
            for x in 0..4 {
                let expected = if (x, y) == (2, 2) { 30 } else { 20 };
                assert_eq!(
                    map.get_pixel(x, y),
                    Some(Rgba::rgb(expected, 100, expected))
                );
            }
        }
    }

    #[test]
    fn column_zero_is_never_darkened() {
        // The pin's test is `x - 1 > 0`, so the cell at (1, 1) against (2, 2)
        // would darken (0, 3) and does not. Were the test `x - 1 >= 0`, that
        // pixel would be 0 rather than 20.
        let map = render(&terrain_of(&[(2, 2, 30.0)], 5.0), WATER).unwrap();
        assert_eq!(map.get_pixel(0, 3), Some(Rgba::rgb(20, 100, 20)));
    }

    #[test]
    fn the_last_row_is_drawn_and_nothing_past_the_bitmap_is_written() {
        // This does **not** pin `darken_neighbour`'s `yr + 1 < height`. That
        // clause is the caller's own `yr < height - 1` on integers — the pin has
        // 140 before 211 and the port the same — so it is true at every call and
        // no terrain can make it the refusal that decides. The clause that can
        // decide is `x - 1 > 0`, and `column_zero_is_never_darkened` above is
        // the test that pins it. What this one pins is the shape of the tile the
        // last row produces: (2, 1) at 30 against (3, 2) at 20 gives `hfdiff`
        // +10, past +0.3, so the highlight arm builds a colour and writes
        // nothing and the row below keeps its own height.
        let map = render(&terrain_of(&[(2, 1, 30.0)], 5.0), WATER).unwrap();
        assert_eq!(map.as_bytes().len(), 4 * 4 * 4);
        assert_eq!(map.get_pixel(0, 3), Some(Rgba::rgb(20, 100, 20)));
    }

    // A height difference past `i32` range is the pin's `OverflowException`, and
    // it stops the rest of the tile darkening.
    #[test]
    fn a_difference_past_int_range_stops_the_rest_of_the_tile_darkening() {
        // `Math.Abs(int.MinValue)` throws in every compilation setting, so the
        // catch at 178 runs for a cell whose difference reaches `2^31 / 4.5`,
        // about 477,218,589 metres, and `ShadowDebugContinue` is false for the
        // rest of the call. (2, 1) at 10 against (3, 2) at 1e9 gives a
        // difference of about −1e9: the term is left at the 0 the pin
        // initialised it to at 157 and the pixel at (1, 3) keeps the land colour
        // it already had, where a wrapped `abs` would have written 0. (2, 2) at
        // 10 against (3, 3) at 30 is an ordinary darkening by 91 one cell later
        // in the same call, and it is skipped too — which is the half a per-cell
        // reset would get wrong, since that pixel would be (0, 9, 0) rather than
        // the (20, 100, 20) both cells were painted.
        let map = render(
            &terrain_of(
                &[(2, 1, 10.0), (3, 2, 1.0e9), (2, 2, 10.0), (3, 3, 30.0)],
                5.0,
            ),
            WATER,
        )
        .unwrap();
        assert_eq!(map.get_pixel(1, 3), Some(Rgba::rgb(20, 100, 20)));
        assert_eq!(map.get_pixel(1, 2), Some(Rgba::rgb(20, 100, 20)));
    }

    /// The positive half of the same saturation, which an earlier revision of
    /// `colour::f32_to_i32` answered `i32::MIN` for and so sent this cell's term
    /// down the pin's `OverflowException` branch. .NET 10.0.15 x64 Release
    /// measures `(int)(6e8f * 4.5f)` at `2147483647`, so `Math.Abs` of it is
    /// itself and the `+ 1` at 164 wraps to `int.MinValue` without throwing: the
    /// catch at 178 does not run, `ShadowDebugContinue` stays true, and the
    /// darkening one cell later in the same call happens.
    ///
    /// The terrain is the one the review measured and transcribed into a .NET 10
    /// program: 4 by 4 at 20, water at 5, a 6e8 metre cell at (0, 1) and a 30
    /// metre cell at (3, 2). The tall cell is the tile's only overflow, in either
    /// direction: a negative one would need a cell whose north-east neighbour is
    /// it, and that neighbour is one column to the left, so it would have to sit
    /// at x = −1. The positive one is therefore the first, and the existing
    /// `shaded-overflow-16` fixture case cannot tell the two models apart
    /// because its block puts a negative overflow at x = 2 before any positive
    /// one.
    ///
    /// (2, 1) at 20 against (3, 2) at 30 is then a difference of −10 and a
    /// darkening by 46 of the pixel (1, 3), which the cell (1, 0) painted
    /// (20, 100, 20): (0, 54, 0). Under the wrong model the flag is already false
    /// and that pixel keeps the colour it had. The second assertion is the
    /// neighbour's own column, which the pin's `x - 1 > 0` leaves alone.
    ///
    /// This test is 4 by 4 because `Terrain` is Ferroan's own buffer and nothing
    /// bounds it. The oracle case of the same shape is 16 by 16, because the
    /// pin's `TerrainChannel` is not: its taint array is `SizeX / 16 * SizeY / 16`
    /// bits (`TerrainData.cs` 459–460 and 478, `Constants.TerrainPatchSize` 16),
    /// so a 4 by 4 channel leaves that array empty and the pin's own
    /// `TerrainData.set_Item` throws `IndexOutOfRangeException` from
    /// `TerrainTaintsArray.Set` before a single pixel is drawn. The same two
    /// cells and the same darkening, at (1, 15) instead of (1, 3).
    #[test]
    fn a_positive_overflow_first_keeps_darkening_the_tile() {
        let map = render(&terrain_of(&[(0, 1, 6.0e8), (3, 2, 30.0)], 5.0), WATER).unwrap();
        assert_eq!(map.get_pixel(1, 3), Some(Rgba::rgb(0, 54, 0)));
        assert_eq!(map.get_pixel(0, 3), Some(Rgba::rgb(20, 100, 20)));
    }

    #[test]
    fn the_water_colour_is_written_whatever_the_depth() {
        // A cell at the surface and one at the floor both take the key, because
        // the pin computes a depth and drops it.
        let map = render(&terrain_of(&[(0, 0, 19.9), (1, 0, 0.0)], 20.0), WATER).unwrap();
        assert_eq!(map.get_pixel(0, 3), Some(WATER));
        assert_eq!(map.get_pixel(1, 3), Some(WATER));
    }

    /// The two renderers of the pin answer a non-finite height differently, and
    /// this is the shaded one's half: it compares at 117 and guards inside the
    /// land branch at 123-128, so +infinity is land. The textured renderer guards
    /// at 347-348 before it compares at 350 and answers water for the same cell.
    /// `docs/found/Q672.md` records the asymmetry.
    #[test]
    fn a_non_finite_height_is_water_or_land_at_zero_and_a_huge_one_clamps() {
        let mut cells = flat(20.0);
        cells[0] = f32::NAN;
        cells[1] = 1.0e30;
        cells[4] = f32::INFINITY;
        let map = render(&terrain(cells, 20.0), WATER).unwrap();
        // `cells` is `y * width + x` on a 4 by 4 map and `yr` is `height - 1 - y`,
        // so heightmap (0, 0), (1, 0) and (0, 1) are NaN, 1e30 and +infinity, and
        // they land on bitmap (0, 3), (1, 3) and (0, 2).
        //
        // NaN is water, because `NaN > 20` is false at 117 just as it is here.
        // +infinity is **not**: `INFINITY > 20` is true, so the cell takes the
        // land branch and the guard at 123-128 then sets it to 0, which paints
        // `(0, 100, 0)`. 1e30 is land clamped to 255 at 125-126. None of the four
        // cells darkens a neighbour that is asserted: the infinity cell's
        // neighbour is column -1, which `set_pixel` ignores, and the three flat
        // 20.0 cells are not above the water height so they take no shadow arm.
        assert_eq!(map.get_pixel(0, 3), Some(WATER), "heightmap (0, 0) is NaN");
        assert_eq!(
            map.get_pixel(0, 2),
            Some(Rgba::rgb(0, 100, 0)),
            "heightmap (0, 1) is +infinity, which is land at 0"
        );
        assert_eq!(
            map.get_pixel(1, 3),
            Some(Rgba::rgb(255, 100, 255)),
            "heightmap (1, 0) is 1e30"
        );
        // Heightmap (1, 1) is the flat 20.0, exactly the water height, so the
        // comparison at 117 is false and the cell is water. That boundary is what
        // this pixel pins; the +infinity case is the one above.
        assert_eq!(
            map.get_pixel(1, 2),
            Some(WATER),
            "heightmap (1, 1) is the water height"
        );
    }

    #[test]
    fn darken_keeps_the_low_eight_bits_and_refuses_a_non_positive_difference() {
        assert_eq!(darken(255, 1), 254);
        assert_eq!(darken(1, 1), 0);
        assert_eq!(darken(0, 1), 0);
        // The cast keeps the low byte rather than clamping, so a difference past
        // 255 wraps. The renderer cannot reach that, because a land channel is
        // at most 255 and a delta is at least 1.
        assert_eq!(darken(300, 0), 44);
        assert_eq!(darken(-701, 0), 0);
    }
}

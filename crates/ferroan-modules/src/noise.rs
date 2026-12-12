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
//   Source/OpenSim.Region.Framework/Scenes/TerrainUtil.cs
//     (Noise, SmoothedNoise1, Interpolate, InterpolatedNoise)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `TerrainUtil.InterpolatedNoise`, the large-scale noise the textured renderer
//! adds to a cell's height before it picks a land colour.
//!
//! The pin's integer arithmetic is unchecked, so every product and sum that can
//! pass `i32`'s range wraps. Each of those operations is written with Rust's
//! `wrapping_` form here: the same bits, and no panic under
//! `-C overflow-checks=on`. `PerlinNoise2D` (TerrainUtil.cs 110-122) is not
//! ported. No map tile caller uses it.

/// `TerrainUtil.InterpolatedNoise`. Bilinear over four `SmoothedNoise1` values
/// at the integer corners around `(x, y)`.
///
/// `(int) x` truncates toward zero, as C#'s cast does, so a negative coordinate
/// rounds up. The renderer only ever passes `x + 33`, `y + 43`, `x / 8.0` and
/// `y / 8.0` from a non-negative cell index, and `Noise` itself steps one cell
/// below zero, which is why the truncation matters at all.
pub fn interpolated_noise(x: f64, y: f64) -> f64 {
    // `(int) (x)` and `(int) y`. C#'s cast saturates where it overflows and
    // answers 0 for a NaN, which Rust's `as` does for NaN and for the positive
    // side; the renderer's own inputs are cell indices of at most 4096, so the
    // two agree on everything that reaches here.
    let integer_x = x as i32;
    let fractional_x = x - f64::from(integer_x);

    let integer_y = y as i32;
    let fractional_y = y - f64::from(integer_y);

    // `SmoothedNoise1(integer_X + 1, integer_Y)` and its siblings: `int` sums,
    // unchecked in the pin, so wrapping here.
    let v1 = smoothed_noise1(integer_x, integer_y);
    let v2 = smoothed_noise1(integer_x.wrapping_add(1), integer_y);
    let v3 = smoothed_noise1(integer_x, integer_y.wrapping_add(1));
    let v4 = smoothed_noise1(integer_x.wrapping_add(1), integer_y.wrapping_add(1));

    let i1 = interpolate(v1, v2, fractional_x);
    let i2 = interpolate(v3, v4, fractional_x);

    interpolate(i1, i2, fractional_y)
}

/// `SmoothedNoise1`: the four diagonal corners at a sixteenth, the four sides at
/// an eighth and the centre at a quarter.
///
/// The corner order is the pin's — `(x-1,y-1)`, `(x+1,y-1)`, `(x-1,y+1)`,
/// `(x+1,y+1)`. It is not observable: every `Noise` value is `1 − k/2³⁰` for an
/// integer `k`, a dyadic rational with at most thirty fractional bits, so four
/// of them sum exactly in any order and the sixteenths, eighths and quarters are
/// exact too. Every cell from −4 to 399 on both axes was compared against the
/// transposed order and none differs. The order is kept because it is the pin's,
/// and because a hash that stopped being dyadic would make it matter.
fn smoothed_noise1(x: i32, y: i32) -> f64 {
    let corners = (noise(x.wrapping_sub(1), y.wrapping_sub(1))
        + noise(x.wrapping_add(1), y.wrapping_sub(1))
        + noise(x.wrapping_sub(1), y.wrapping_add(1))
        + noise(x.wrapping_add(1), y.wrapping_add(1)))
        / 16.0;
    let sides = (noise(x.wrapping_sub(1), y)
        + noise(x.wrapping_add(1), y)
        + noise(x, y.wrapping_sub(1))
        + noise(x, y.wrapping_add(1)))
        / 8.0;
    let center = noise(x, y) / 4.0;
    corners + sides + center
}

/// `Noise`: one hashed value in `[-1, 1]`.
///
/// `int n = (int) x + (int) (y * 749)` is the pin's, and so is the overflow. The
/// hash polynomial passes `i32`'s range for most inputs, so `n * n * 15731` and
/// the rest of the line wrap exactly as C#'s unchecked arithmetic wraps; the
/// `& 0x7fffffff` then drops the sign bit, which is what makes the result
/// non-negative however it wrapped.
fn noise(x: i32, y: i32) -> f64 {
    // `(int) x + (int) (y * 749)`. `x` is already the pin's `int` here, so its
    // cast is a no-op; `y * 749` is a `double` product, as the pin's parameter
    // is a `double`, and the cast truncates toward zero. The sum is an `int`
    // that can itself overflow, so it wraps. `as i32` saturates where C#
    // overflows, but `y` is a cell index of at most 4096 plus one, so
    // `y * 749` stays near 3.1 million and the two agree on every input the
    // renderer can produce.
    let mut n: i32 = x.wrapping_add(((f64::from(y)) * 749.0) as i32);
    n = n.wrapping_shl(13) ^ n;
    // `n * (n * n * 15731 + 789221) + 1376312589`, every step wrapping.
    let inner = n.wrapping_mul(n).wrapping_mul(15731).wrapping_add(789221);
    let hashed = n.wrapping_mul(inner).wrapping_add(1376312589);
    1.0 - ((hashed & 0x7fff_ffff) as f64) / 1073741824.0
}

/// `Interpolate`: `x` at weight `1 - z` and `y` at weight `z`.
fn interpolate(x: f64, y: f64, z: f64) -> f64 {
    (x * (1.0 - z)) + (y * z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_noise_is_bounded_and_never_zero_everywhere() {
        // `1.0 - (masked value / 2^30)` is in [-1, 1], and the hash is not
        // constant: a renderer that returned a fixed noise would still draw
        // land, so this is what tells the two apart.
        let mut seen = std::collections::BTreeSet::new();
        for x in 0..64 {
            for y in 0..64 {
                let value = interpolated_noise(x as f64, y as f64);
                assert!((-1.0..=1.0).contains(&value), "{x} {y} {value}");
                seen.insert(value.to_bits());
            }
        }
        assert!(seen.len() > 1000, "only {} distinct values", seen.len());
    }

    #[test]
    fn the_noise_is_continuous_across_a_corner() {
        // Bilinear over the same four corners from either side, so the value at
        // an integer coordinate is the same whichever side approaches it. A
        // renderer that floored the fraction instead would jump here.
        for coordinate in [1.0f64, 8.0, 33.0, 43.0] {
            let below = interpolated_noise(coordinate - 1.0e-9, coordinate);
            let at = interpolated_noise(coordinate, coordinate);
            let above = interpolated_noise(coordinate + 1.0e-9, coordinate);
            assert!((below - at).abs() < 1.0e-6, "{coordinate}");
            assert!((above - at).abs() < 1.0e-6, "{coordinate}");
        }
    }

    #[test]
    fn the_hash_and_the_two_renderer_calls_are_the_pin_s_values() {
        // Every figure below was computed from `TerrainUtil.cs` 71-108 by an
        // independent model of C#'s unchecked `int` arithmetic, not from this
        // file, so a changed hash or a reordered sum shows here before the
        // bitmap digest moves. `interpolated_noise(16, 16)` and
        // `interpolated_noise(161, 171)` are the renderer's own two calls at the
        // middle cell of a 256 metre region: `x / 8.0` and `x + 33`, `y + 43`.
        assert_eq!(noise(0, 0), -0.2817909838631749f64);
        assert_eq!(noise(-1, -1), 0.4997153291478753f64);
        assert_eq!(noise(33, 43), -0.8643619390204549f64);
        assert_eq!(interpolated_noise(0.0, 0.0), 0.19023774843662977f64);
        assert_eq!(interpolated_noise(1.0, 0.0), 0.22487370483577251f64);
        assert_eq!(interpolated_noise(16.0, 16.0), -0.02280063647776842f64);
        assert_eq!(interpolated_noise(161.0, 171.0), 0.22319938521832228f64);
        assert_eq!(interpolated_noise(33.0, 43.0), -0.457322102971375f64);
        assert_eq!(interpolated_noise(128.0, 128.0), -0.04142261762171984f64);
        assert_eq!(interpolated_noise(255.0, 255.0), 0.15695913787931204f64);
        assert_eq!(interpolated_noise(288.0, 299.0), 0.06687376648187637f64);
    }
}

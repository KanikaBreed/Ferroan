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
//     (HtmlToSKColor, the HSV struct, defaultTerrainTexture1 to 4)
//   Source/OpenSim.Framework/Util.cs (BLANK_TEXTURE_UUID)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Colours: the HTML key form both renderers read, and the HSV round trip the
//! textured renderer interpolates land colours through.
//!
//! Both files carry the pin's own `HtmlToSKColor`, byte for byte the same, so
//! one Rust copy serves both.

use std::fmt;

use uuid::Uuid;

/// One `SKColor`: eight bits a channel, in that order, as `SetPixel` stores it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Rgba {
    /// `new SKColor(r, g, b, 255)`, the only constructor either renderer uses.
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Rgba {
        Rgba {
            red,
            green,
            blue,
            alpha: 255,
        }
    }

    /// `SKColors.White`, the colour the blank texture maps to.
    pub const WHITE: Rgba = Rgba {
        red: 255,
        green: 255,
        blue: 255,
        alpha: 255,
    };

    /// `SKColors.Black`, the colour a corrupted-terrain warning writes.
    pub const BLACK: Rgba = Rgba {
        red: 0,
        green: 0,
        blue: 0,
        alpha: 255,
    };
}

/// `MapImageModule`'s `HtmlToSKColor` and `TexturedMapTileRenderer`'s, which
/// are the same method.
///
/// A value that is not `#` followed by exactly six characters is opaque black,
/// as the pin's own fallback at 72. A value that is, but whose pairs are not one
/// or two hex digits with at most one white unit at either end, is an error:
/// C#'s `byte.Parse(..., NumberStyles.HexNumber)` throws `FormatException`, and
/// neither renderer catches it, so the throw reaches `MapImageModule.CreateMapTile`'s
/// `catch (Exception)` and the whole tile comes back null. Ferroan reports it
/// instead of drawing a black tile. The white the parser trims is measured, not
/// assumed — see `is_hex_leading_white` and `is_hex_trailing_white`, which are
/// not the same set, U+0000 being white at the back and refused at the front —
/// and a key with one in it draws at the pin, so a space beside the `#` is not
/// an error.
///
/// The length test counts **UTF-16 code units**, because C#'s `string.Length`
/// does (`ShadedMapTileRenderer.cs` 64, `htmlColor.StartsWith("#") &&
/// htmlColor.Length == 7`) and not bytes. The two differ on a key outside ASCII,
/// and the key is configuration text: `#A589é` is six units over seven bytes, so
/// the pin answers opaque black and so does this, where a byte count would have
/// taken it for a well-formed key; `#A589€6` is seven units over nine bytes, so
/// the pin reaches `byte.Parse` on `€6` and throws, and an emoji is two units, so
/// a seven-unit key ending in one reaches it on a surrogate half. Both are errors
/// here, which is the null tile there.
pub fn html_to_rgba(text: &str) -> Result<Rgba, ColourError> {
    // `string.Length`, and the three `Substring` calls beside it, both count code
    // units. A key is a few bytes of configuration, so the units are collected
    // rather than indexed into.
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.first() == Some(&u16::from(b'#')) && units.len() == 7 {
        let red = hex_pair(&units[1..3]).ok_or_else(|| bad(text))?;
        let green = hex_pair(&units[3..5]).ok_or_else(|| bad(text))?;
        let blue = hex_pair(&units[5..7]).ok_or_else(|| bad(text))?;
        return Ok(Rgba::rgb(red, green, blue));
    }
    Ok(Rgba::BLACK)
}

/// The key as it was read. It is configuration text, not a secret, and an
/// operator needs to know which of the five it is.
fn bad(text: &str) -> ColourError {
    ColourError {
        value: text.to_string(),
    }
}

/// A colour key the pin's `byte.Parse` refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColourError {
    /// The key as it was read, which is configuration text and not a secret.
    pub value: String,
}

impl fmt::Display for ColourError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "map colour {:?} is not #RRGGBB", self.value)
    }
}

impl std::error::Error for ColourError {}

/// Two UTF-16 code units, as `byte.Parse` with `NumberStyles.HexNumber` reads
/// the two-character substring the pin takes.
///
/// That style is `AllowLeadingWhite | AllowTrailingWhite | AllowHexSpecifier`,
/// 0x203, measured on .NET 10 rather than recalled, so the parser trims white
/// from both ends before it reads the digits. The two ends are **not the same
/// set**: U+0000 is white at the back and refused at the front, so there are
/// two predicates and a two-unit substring holds either two digits, one digit
/// and one white unit at either end, or nothing the pin can read. A sign, a
/// `0x` prefix and a code point outside those sets all throw at the pin and are
/// errors here.
///
/// A surrogate half is a non-digit, which is what makes an emoji key an error
/// rather than a black tile: `#A589€6` is seven units over nine bytes, so the
/// pin reaches `byte.Parse` on `€6` and throws.
fn hex_pair(pair: &[u16]) -> Option<u8> {
    let mut start = 0usize;
    let mut end = pair.len();
    while start < end && is_hex_leading_white(pair[start]) {
        start += 1;
    }
    while end > start && is_hex_trailing_white(pair[end - 1]) {
        end -= 1;
    }
    let digits = &pair[start..end];
    if digits.is_empty() || digits.len() > 2 {
        return None;
    }
    let mut value: u8 = 0;
    for &unit in digits {
        // The three ASCII ranges as code units: `'0'..='9'` is 0x30..=0x39,
        // `'a'..='f'` is 0x61..=0x66 and `'A'..='F'` is 0x41..=0x46. A pattern
        // cannot hold `b'0' as u16`, which is a cast and not a constant
        // expression, so the numbers are written out and named here.
        let nibble: u16 = match unit {
            0x30..=0x39 => unit - 0x30,
            0x61..=0x66 => unit - 0x61 + 10,
            0x41..=0x46 => unit - 0x41 + 10,
            _ => return None,
        };
        value = value.wrapping_mul(16).wrapping_add(nibble as u8);
    }
    Some(value)
}

/// The white `byte.Parse` trims under `AllowLeadingWhite`, measured on .NET 10
/// by parsing `c + "1"` for every code point from U+0000 to U+FFFF: exactly
/// U+0009, U+000A, U+000B, U+000C, U+000D and U+0020. Every other
/// `char::is_whitespace` code point in that range throws — U+0085, U+00A0,
/// U+1680, U+2000 to U+200A, U+2028, U+2029, U+202F, U+205F and U+3000 among
/// them — so this is the measured set and not Rust's wider one, which would
/// draw a tile the pin refuses. `0x09..=0x0D` is the five ASCII controls tab,
/// line feed, vertical tab, form feed and carriage return.
fn is_hex_leading_white(unit: u16) -> bool {
    matches!(unit, 0x09..=0x0D | 0x20)
}

/// The white it trims under `AllowTrailingWhite`, measured by parsing
/// `"1" + c` over the same range: the six above **and U+0000**, which the front
/// refuses. `"F\0"` answers 0x0F at the pin and `"\0F"` throws, so one predicate
/// for both ends is wrong in one direction or the other. A NUL as the second
/// unit of a pair is reachable inside a seven-unit key — `"#F\0FFF"` is one, as
/// are `"#FFF\0FF"` and `"#FFFFF\0"` — and draws a tile there while this crate
/// refused the whole key.
///
/// The asymmetry is measured on two-unit substrings, which is all the pin's
/// three `Substring(…, 2)` calls ever hand the parser. Over longer strings the
/// trailing run does not simply repeat — `"FF\0"` and `"FF \0"` both answer
/// 0xFF and `"FF\0 \0"` throws — and none of that is reachable from a key.
fn is_hex_trailing_white(unit: u16) -> bool {
    matches!(unit, 0x00 | 0x09..=0x0D | 0x20)
}

/// `TexturedMapTileRenderer`'s `HSV`: hue, saturation and value, the space the
/// renderer interpolates the four land colours in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    pub h: f32,
    pub s: f32,
    pub v: f32,
}

impl Hsv {
    /// `new HSV(SKColor c)`. Every figure is the pin's, including the order of
    /// the `max == r`, `max == g` tests and the `h += 360` fold.
    pub fn from_rgba(colour: Rgba) -> Hsv {
        let r = colour.red as f32 / 255.0;
        let g = colour.green as f32 / 255.0;
        let b = colour.blue as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let diff = max - min;

        let mut h = if max == min {
            0.0
        } else if max == r {
            (g - b) / diff * 60.0
        } else if max == g {
            (b - r) / diff * 60.0 + 120.0
        } else {
            (r - g) / diff * 60.0 + 240.0
        };
        if h < 0.0 {
            h += 360.0;
        }

        let s = if max == 0.0 { 0.0 } else { diff / max };

        Hsv { h, s, v: max }
    }

    /// `HSV.toColor()`.
    ///
    /// The sector is `(int)f % 6` on a truncated hue, so a negative hue takes
    /// C#'s truncated remainder and lands in the `default` arm, which is not
    /// the same colour as any of arms 0 to 4 in order. The pin reaches a
    /// negative hue because `interpolateHSV` shifts one side's hue by 360 and
    /// the renderer never re-folds it. Rust's `%` on `i32` truncates the same
    /// way, so the arms line up without a correction.
    ///
    /// The four components are clamped to 0..255 before they become bytes, which
    /// is the pin's order — 94-101 before the casts at 106-116 — and `clamp_byte`
    /// cites those lines. An out-of-range `s` or `v` therefore answers 0 or 255
    /// rather than wrapping, which is what `toColor` logs at 81-84 and then
    /// clamps rather than refuses.
    pub fn to_rgba(self) -> Rgba {
        let mut f = self.h / 60.0;
        let sector = f32_to_i32(f) % 6;
        f -= f32_to_i32(f) as f32;
        let pi = clamp_byte(f32_to_i32(self.v * (1.0 - self.s) * 255.0));
        let qi = clamp_byte(f32_to_i32(self.v * (1.0 - self.s * f) * 255.0));
        let ti = clamp_byte(f32_to_i32(self.v * (1.0 - (1.0 - f) * self.s) * 255.0));
        let vi = clamp_byte(f32_to_i32(self.v * 255.0));

        let (red, green, blue) = match sector {
            0 => (vi, ti, pi),
            1 => (qi, vi, pi),
            2 => (pi, vi, ti),
            3 => (pi, qi, vi),
            4 => (ti, pi, vi),
            _ => (vi, pi, qi),
        };
        Rgba::rgb(red, green, blue)
    }
}

/// C#'s unchecked `float` to `int` conversion, which **saturates in both
/// directions** from .NET 9 on x64: NaN is 0, the value truncates toward zero,
/// and a magnitude past `i32`'s range answers `i32::MAX` or `i32::MIN`. Rust's
/// own `as i32` is that same rule, so the conversion is the cast and nothing
/// else. An earlier revision of this file answered `i32::MIN` for a positive
/// magnitude too, modelling the pre-.NET 9 x64 "integer indefinite value"; that
/// is not what the pinned runtime does and it changed a rendered tile.
///
/// Both halves were measured on .NET 10.0.15 x64, Release, and on the workspace
/// toolchain: `(int)(1e9f * 4.5f)` is `2147483647` and `(int)(-1e9f * 4.5f)` is
/// `-2147483648`; NaN is `0`, `+infinity` is `2147483647` and `-infinity` is
/// `-2147483648` on both sides. `docs/found/Q672.md` carries the two probes.
///
/// `toColor` never reaches the saturation: its four components are clamped to
/// 0..255 before they are scaled, so the largest value is 255.
/// `shaded::shadow_term` does, and there the two directions differ: a negative
/// magnitude past `2^31` gives `int.MinValue`, whose `Math.Abs` throws, and a
/// positive one gives `int.MaxValue`, whose `Math.Abs` is itself and whose `+ 1`
/// wraps in the project's unchecked arithmetic.
pub(crate) fn f32_to_i32(value: f32) -> i32 {
    value as i32
}

/// `toColor`'s eight clamp lines: `if (pi < 0) pi = 0;` and its seven siblings,
/// `TexturedMapTileRenderer.cs` 94-101. They run **before** the `(byte)` casts at
/// 106-116, so the cast sees an `int` already inside 0..255 and cannot truncate
/// whatever `v * 255` came to.
///
/// This is not a second reading of `shaded::darken`'s cast, which is a different
/// line in a different file: `ShadedMapTileRenderer.cs` 217-219 casts
/// `(byte)((r - hfdiffi > 0) ? r - hfdiffi : 0)` with no clamp at all, so a
/// difference past 255 wraps there and clamps here. The pin has both behaviours
/// and this file ports each where the pin has it.
fn clamp_byte(value: i32) -> u8 {
    if value < 0 {
        0
    } else if value > 255 {
        255
    } else {
        value as u8
    }
}

/// The four hardcoded terrain UUIDs the textured renderer seeds its mapping
/// with, "some hardcoded terrain UUIDs that work with SL 1.20 (the four default
/// textures and `Blank`)" (`TexturedMapTileRenderer.cs` 128-133). They are not
/// the same four as `RegionSettings.DEFAULT_TERRAIN_TEXTURE_1` to `_4`, which
/// is what a region row holds when its column is zero, so a stock region's
/// textures are fetched and averaged and only these four take a config colour
/// without a fetch.
pub const DEFAULT_TERRAIN_TEXTURE_1: Uuid = uuid::uuid!("0bc58228-74a0-7e83-89bc-5c23464bcec5");
pub const DEFAULT_TERRAIN_TEXTURE_2: Uuid = uuid::uuid!("63338ede-0037-c4fd-855b-015d77112fc8");
pub const DEFAULT_TERRAIN_TEXTURE_3: Uuid = uuid::uuid!("303cd381-8560-7579-23f1-f0a880799740");
pub const DEFAULT_TERRAIN_TEXTURE_4: Uuid = uuid::uuid!("53a2f406-4895-1d13-d541-d2e3b86bc19c");

/// `Util.BLANK_TEXTURE_UUID` (`Util.cs` 271), which the mapping seeds to white.
pub const BLANK_TEXTURE_UUID: Uuid = uuid::uuid!("5748decc-f629-461c-9a36-a35a221fe21f");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_well_formed_key_reads_three_hex_pairs() {
        assert_eq!(
            html_to_rgba("#1D475F").unwrap(),
            Rgba::rgb(0x1D, 0x47, 0x5F)
        );
        assert_eq!(
            html_to_rgba("#A58976").unwrap(),
            Rgba::rgb(0xA5, 0x89, 0x76)
        );
        assert_eq!(
            html_to_rgba("#a58976").unwrap(),
            html_to_rgba("#A58976").unwrap()
        );
        // The pin's own fallback: anything else is opaque black, not an error.
        assert_eq!(html_to_rgba("").unwrap(), Rgba::BLACK);
        assert_eq!(html_to_rgba("#1D475").unwrap(), Rgba::BLACK);
        assert_eq!(html_to_rgba("#1D475FF").unwrap(), Rgba::BLACK);
        assert_eq!(html_to_rgba("1D475F").unwrap(), Rgba::BLACK);
        assert_eq!(html_to_rgba("black").unwrap(), Rgba::BLACK);
    }

    #[test]
    fn a_non_digit_pair_is_the_exception_the_pin_throws() {
        // `byte.Parse` with HexNumber takes one or two digits and, at either end
        // of the pair, one of the white code points the two predicates measure.
        // A sign, a `0x` prefix and a non-digit are what it refuses; the white
        // cases moved to the tests below, which assert them as accepts and as
        // refusals, U+0000 being one on one side only.
        assert!(html_to_rgba("#GGGGGG").is_err());
        assert!(html_to_rgba("#-1FFFF").is_err());
        assert!(html_to_rgba("#0x1FFF").is_err());
        assert_eq!(html_to_rgba("#000000").unwrap(), Rgba::rgb(0, 0, 0));
        assert_eq!(html_to_rgba("#FFFFFF").unwrap(), Rgba::rgb(255, 255, 255));
    }

    /// A white unit beside the digit is configuration text Nini preserves, and
    /// the pin draws the tile rather than throwing. This is the accept side the
    /// test above used to assert as a refusal, and every figure in it comes from
    /// parsing the same substrings on .NET 10 rather than from this model:
    /// `byte.Parse(" 1", NumberStyles.HexNumber)` answers 1 and
    /// `byte.Parse("1 ", …)` answers 1, because `HexNumber` is
    /// `AllowLeadingWhite | AllowTrailingWhite | AllowHexSpecifier`.
    #[test]
    fn a_white_unit_beside_the_digit_is_read_as_the_pin_reads_it() {
        // "# 1FFFF" is the pair " 1" and "#1 FFFF" is "1 ", the same digit at the
        // other end; both are #01FFFF at the pin, and so is a tab or a carriage
        // return in the same place.
        assert_eq!(html_to_rgba("# 1FFFF").unwrap(), Rgba::rgb(1, 255, 255));
        assert_eq!(html_to_rgba("#1 FFFF").unwrap(), Rgba::rgb(1, 255, 255));
        assert_eq!(html_to_rgba("#\t1FFFF").unwrap(), Rgba::rgb(1, 255, 255));
        assert_eq!(html_to_rgba("#1\rFFFF").unwrap(), Rgba::rgb(1, 255, 255));
        // Two units white leave no digit, which the pin throws on.
        assert!(html_to_rgba("#FF  FF").is_err());
        // A space beside the whole key is not a pair at all: `string.Length` is
        // eight, so the pin's shape test fails and it answers opaque black.
        assert_eq!(html_to_rgba("#1D475F ").unwrap(), Rgba::BLACK);
        // The other `char::is_whitespace` code points are outside the measured
        // set, and a key the pin refuses must not be drawn here. Rust's own
        // `char::is_whitespace` would accept all four.
        assert!(html_to_rgba("#\u{0085}1FFFF").is_err());
        assert!(html_to_rgba("#\u{00a0}1FFFF").is_err());
        assert!(html_to_rgba("#1\u{2000}FFFF").is_err());
        assert!(html_to_rgba("#\u{3000}1FFFF").is_err());
    }

    /// The two ends of a pair are not the same white set: U+0000 is white at the
    /// back and refused at the front. Every answer asserted here is the pin's own
    /// `HtmlToSKColor` — the `Length == 7` test and the three
    /// `Substring(…, 2)` calls at `ShadedMapTileRenderer.cs` 61–74 — run over the
    /// key, and not this crate's answer to it.
    #[test]
    fn a_nul_at_the_back_of_a_pair_is_white_and_at_the_front_is_not() {
        // A NUL as the second unit of a pair, in each of the three positions a
        // seven-unit key allows, draws a tile at the pin.
        assert_eq!(html_to_rgba("#F\0FFFF").unwrap(), Rgba::rgb(15, 255, 255));
        assert_eq!(html_to_rgba("#FFF\0FF").unwrap(), Rgba::rgb(255, 15, 255));
        assert_eq!(html_to_rgba("#FFFFF\0").unwrap(), Rgba::rgb(255, 255, 15));
        assert_eq!(html_to_rgba("#1\0FFFF").unwrap(), Rgba::rgb(1, 255, 255));
        // The same unit as the first unit of a pair throws at the pin, in each of
        // those positions, and so does a pair of nothing but NULs and a NUL
        // beside a space. One set used at both ends answers the four accepts
        // above wrong; a wider set at the front answers the first three
        // refusals after it wrong.
        assert!(html_to_rgba("#\0FFFFF").is_err());
        assert!(html_to_rgba("#FF\0FFF").is_err());
        assert!(html_to_rgba("#FFFF\0F").is_err());
        assert!(html_to_rgba("#\0\0FFFF").is_err());
        assert!(html_to_rgba("#\0 FFFF").is_err());
    }

    /// The length test counts UTF-16 code units, as `string.Length` does at
    /// `ShadedMapTileRenderer.cs` 64, and not bytes. A key is configuration text
    /// and can hold either, so the two counts are asserted beside the answer each
    /// one gives: a byte count takes the first of these three for a well-formed
    /// key and reads `é`'s two bytes as the blue pair, and misses the other two.
    #[test]
    fn a_key_outside_ascii_is_counted_in_code_units_not_bytes() {
        // Six units over seven bytes: the pin's `Length == 7` fails, so it answers
        // opaque black at 72 and so does this.
        assert_eq!("#A589é".len(), 7, "the example must be seven bytes");
        assert_eq!("#A589é".encode_utf16().count(), 6, "...and six code units");
        assert_eq!(html_to_rgba("#A589é").unwrap(), Rgba::BLACK);

        // Seven units over nine bytes: the pin reaches `byte.Parse` on `€6` and
        // throws, which `CreateMapTile`'s catch turns into a null tile.
        assert_eq!("#A589€6".len(), 9);
        assert_eq!("#A589€6".encode_utf16().count(), 7);
        assert!(html_to_rgba("#A589€6").is_err());

        // An emoji is one character and two code units, so this is seven units and
        // the blue pair is a surrogate half, which `byte.Parse` also refuses.
        assert_eq!("#A589😀".len(), 9);
        assert_eq!("#A589😀".encode_utf16().count(), 7);
        assert!(html_to_rgba("#A589😀").is_err());

        // The section 1 default still reads, and reads the same as before.
        assert_eq!(
            html_to_rgba("#A58976").unwrap(),
            Rgba::rgb(0xA5, 0x89, 0x76)
        );
    }

    #[test]
    fn the_six_hue_arms_come_out_in_the_pin_s_order() {
        // Each arm of `toColor`'s switch, at full saturation and value, so a
        // swapped arm or a wrong sector shows as the wrong primary. These are
        // exact: every product is a whole number of 255ths and truncates
        // nowhere.
        let arms = [
            (0.0f32, Rgba::rgb(255, 0, 0)),
            (60.0, Rgba::rgb(255, 255, 0)),
            (120.0, Rgba::rgb(0, 255, 0)),
            (180.0, Rgba::rgb(0, 255, 255)),
            (240.0, Rgba::rgb(0, 0, 255)),
            (300.0, Rgba::rgb(255, 0, 255)),
        ];
        for (hue, expected) in arms {
            let hsv = Hsv {
                h: hue,
                s: 1.0,
                v: 1.0,
            };
            assert_eq!(hsv.to_rgba(), expected, "hue {hue}");
        }
        // The default arm is sector 5's arm, and a hue of -60 truncates to
        // sector -1 with a fraction of 0, which is the same colour sector 5
        // gives at a fraction of 0. A hue of 350 is *not* that colour, because
        // its fraction is 0.8333 and feeds qi and ti.
        assert_eq!(
            Hsv {
                h: -60.0,
                s: 1.0,
                v: 1.0
            }
            .to_rgba(),
            arms[5].1
        );
        assert_eq!(
            Hsv {
                h: 350.0,
                s: 1.0,
                v: 1.0
            }
            .to_rgba(),
            Rgba::rgb(255, 0, 42)
        );
    }

    #[test]
    fn a_negative_hue_truncates_to_a_negative_sector_and_takes_the_default_arm() {
        // `interpolateHSV` adds 360 to one side's hue and the renderer never
        // re-folds it, so a negative hue reaches `toColor`. `(int)(-1.5)` is
        // -1, `-1 % 6` is -1, and the switch's default arm is sector 5's.
        let hsv = Hsv {
            h: -90.0,
            s: 1.0,
            v: 1.0,
        };
        assert_eq!(hsv.to_rgba(), Rgba::rgb(255, 0, 255));
        // The same hue folded into range is a different colour, because the
        // fraction that feeds pi, qi and ti is not the same.
        assert_ne!(
            hsv.to_rgba(),
            Hsv {
                h: 270.0,
                s: 1.0,
                v: 1.0
            }
            .to_rgba()
        );
    }

    #[test]
    fn saturation_and_value_scale_the_four_components() {
        // `v * (1 - s) * 255`, `v * (1 - s * f) * 255`, `v * (1 - (1 - f) * s) * 255`
        // and `v * 255`, each truncated toward zero. At hue 0 the fraction is 0,
        // so these four are 63, 127, 63 and 127, and arm 0 reads them as
        // (vi, ti, pi), which is 127, 63, 63.
        let hsv = Hsv {
            h: 0.0,
            s: 0.5,
            v: 0.5,
        };
        assert_eq!(hsv.to_rgba(), Rgba::rgb(127, 63, 63));
        assert_eq!(
            Hsv {
                h: 0.0,
                s: 0.0,
                v: 1.0
            }
            .to_rgba(),
            Rgba::WHITE
        );
        assert_eq!(
            Hsv {
                h: 0.0,
                s: 1.0,
                v: 0.0
            }
            .to_rgba(),
            Rgba::BLACK
        );
    }

    #[test]
    fn an_out_of_range_component_is_clamped_before_it_becomes_a_byte() {
        // The pin clamps at 94-101 and casts at 106-116, so these two cases are
        // where a truncating cast — `ShadedMapTileRenderer.cs` 217-219's, which
        // has no clamp — gives a different answer. Both are asserted against the
        // number the truncation would give, so the test names the reading it
        // rules out instead of only the one it keeps.
        //
        // `v: 3.0, s: 0.0` makes all four components `(int)(3 * 255)` = 765, which
        // clamps to 255 and truncates to 253. Arm 0 reads them as (vi, ti, pi).
        let over = Hsv {
            h: 0.0,
            s: 0.0,
            v: 3.0,
        };
        assert_eq!(over.to_rgba(), Rgba::rgb(255, 255, 255));
        assert_ne!(over.to_rgba(), Rgba::rgb(253, 253, 253), "765 truncated");
        // `s: 2.0, v: 1.0` at hue 0: pi and ti are `(int)(1 * (1 - 2) * 255)` =
        // -255 and qi and vi are 255. -255 clamps to 0 and truncates to 1.
        let under = Hsv {
            h: 0.0,
            s: 2.0,
            v: 1.0,
        };
        assert_eq!(under.to_rgba(), Rgba::rgb(255, 0, 0));
        assert_ne!(under.to_rgba(), Rgba::rgb(255, 1, 1), "-255 truncated");
        // The four components themselves, so a mutation shows on the helper and
        // not only on the arm that happened to be taken.
        assert_eq!(clamp_byte(f32_to_i32(765.0)), 255);
        assert_eq!(clamp_byte(f32_to_i32(-255.0)), 0);
        // The bounds themselves: 255 and 0 are in range and stay, 256 and -1 do not.
        assert_eq!(clamp_byte(255), 255);
        assert_eq!(clamp_byte(256), 255);
        assert_eq!(clamp_byte(0), 0);
        assert_eq!(clamp_byte(-1), 0);
    }

    #[test]
    fn a_grey_colour_has_no_hue_and_no_saturation() {
        let grey = Rgba::rgb(10, 10, 10);
        let hsv = Hsv::from_rgba(grey);
        assert_eq!(hsv.h, 0.0f32);
        assert_eq!(hsv.s, 0.0f32);
        assert_eq!(hsv.v, 10.0f32 / 255.0f32);
        // s is 0, so pi, qi and ti are all `v * 255` and every arm gives grey.
        assert!((hsv.to_rgba().red as i32 - 10).unsigned_abs() <= 1);
        assert!((hsv.to_rgba().green as i32 - 10).unsigned_abs() <= 1);
        assert!((hsv.to_rgba().blue as i32 - 10).unsigned_abs() <= 1);
    }

    /// The cast is the whole conversion, in both directions. The four saturation
    /// rows are the ones .NET 10.0.15 x64 Release was measured on, together with
    /// the two infinities and NaN, and Rust's `as i32` answers each the same.
    ///
    /// The positive rows are the ones an earlier revision had backwards: it
    /// answered `i32::MIN` for a magnitude past `2^31` on both sides, the
    /// pre-.NET 9 hardware value, and `shaded::shadow_term` then took its
    /// `OverflowException` branch where the pin does not.
    #[test]
    fn the_conversion_matches_the_pinned_saturating_cast_in_both_directions() {
        assert_eq!(f32_to_i32(f32::NAN), 0);
        assert_eq!(f32_to_i32(-1.9), -1);
        assert_eq!(f32_to_i32(1.9), 1);
        assert_eq!(f32_to_i32(1e9f32 * 4.5f32), i32::MAX);
        assert_eq!(f32_to_i32(-1e9f32 * 4.5f32), i32::MIN);
        assert_eq!(f32_to_i32(2147483648.0f32), i32::MAX);
        assert_eq!(f32_to_i32(-2147483649.0f32), i32::MIN);
        assert_eq!(f32_to_i32(f32::INFINITY), i32::MAX);
        assert_eq!(f32_to_i32(f32::NEG_INFINITY), i32::MIN);
        // 2147483647 is not an f32: the spacing below 2^31 is 128, so the
        // literal rounds to 2^31 and both C# and this helper answer
        // int.MaxValue. The largest f32 below 2^31 is 2147483520, which
        // converts and stays itself.
        assert_eq!(f32_to_i32(2147483647.0f32), i32::MAX);
        assert_eq!(f32_to_i32(2147483520.0f32), 2147483520);
    }
}

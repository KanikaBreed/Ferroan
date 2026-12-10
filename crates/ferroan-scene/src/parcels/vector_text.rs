/*
 * Copyright (c) 2006-2016, openmetaverse.co
 * All rights reserved.
 *
 * - Redistribution and use in source and binary forms, with or without
 *   modification, are permitted provided that the following conditions are met:
 *
 * - Redistributions of source code must retain the above copyright notice, this
 *   list of conditions and the following disclaimer.
 * - Neither the name of the openmetaverse.co nor the names
 *   of its contributors may be used to endorse or promote products derived from
 *   this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */
// Ported from OpenMetaverse.Types/{Vector2,Vector3,Vector4,Quaternion}.cs at
// OpenSim-NGC/libopenmetaverse a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
// `Vector4`'s acceptance and its derived `W` were measured against that
// revision's build — the NuGet `UtopiaSkye.OpenMetaverse` 1.2.9 assemblies the
// pin ships — because no libopenmetaverse checkout is on this host; the
// battery and the measured table are in `docs/found/Q569a.md`.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Acceptance and values of the string components consumed by the parcel
//! environment, the OAR parcel reader (`Vector3.Parse`), the viewer
//! environment conversions (`Vector2`/`Quaternion` `Parse`, Q222) and the sky
//! and water frames (`Vector2`/`Vector3`/`Vector4`/`Quaternion` `Parse`,
//! Q569a), which reach the same four through OpenMetaverse's implicit `OSD`
//! casts.

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Components {
    Pair,
    Triple,
    Quad,
    Rotation,
}

/// One `NumberStyles.Float` component in the en-US culture. `∞` and `NaN` are
/// accepted. The word `Infinity` is not the en-US infinity symbol.
pub(crate) fn parse_f32(component: &str) -> Option<f32> {
    number(component)
}

pub(super) fn number(component: &str) -> Option<f32> {
    // NumberStyles.Float uses the en-US infinity symbol and NaN. The special
    // symbols accept Unicode whitespace, ordinary numbers use ASCII space.
    let symbol = component.trim();
    let unsigned = symbol.strip_prefix(['+', '-']).unwrap_or(symbol);
    if unsigned == "∞" {
        return Some(if symbol.starts_with('-') {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        });
    }
    if unsigned.eq_ignore_ascii_case("nan") {
        return Some(f32::NAN);
    }
    let value = component
        .trim_end_matches('\0')
        .trim_matches(|c| matches!(c, ' ' | '\t'..='\r'));
    if !value.bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<f32>().ok()
}

pub(super) fn accepts(text: &str, kind: Components) -> bool {
    components(text, kind).is_some()
}

/// `Vector3.Parse`. `None` is the `FormatException`.
pub(crate) fn vector3(text: &str) -> Option<[f32; 3]> {
    let [x, y, z, _] = components(text, Components::Triple)?;
    Some([x, y, z])
}

/// `Vector2.Parse`. `None` is the `FormatException`.
pub(crate) fn vector2(text: &str) -> Option<[f32; 2]> {
    let [x, y, ..] = components(text, Components::Pair)?;
    Some([x, y])
}

/// `Vector4.Parse`. `None` is the `FormatException`. Measured against the
/// 1.2.9 assembly: it takes exactly four components, needs the same seven
/// `UTF-16` units `Quaternion.Parse` needs, and stops its last component at a
/// `>` or an ASCII space exactly as `Vector3.Parse` does.
pub(crate) fn vector4(text: &str) -> Option<[f32; 4]> {
    components(text, Components::Quad)
}

/// `Quaternion.Parse`. `None` is the `FormatException`.
pub(crate) fn quaternion(text: &str) -> Option<[f32; 4]> {
    components(text, Components::Rotation)
}

/// The `1e-6f` the pin puts under a `W` it derives, the same threshold
/// `Vector3.Normalize` and `Quaternion.Normalize` divide by and that
/// `sky.rs`'s `NORMALISE_MIN_SQ` records for those, strict in both. Measured
/// against the pinned OpenMetaverse 1.2.9: `t = 9.999999974752427e-7`, which
/// is `1e-6f` exactly, answers `0` on four independent texts, one float below
/// it answers `0`, and one float above it, `1.0000001111620804e-6`, answers
/// `sqrt(t)`.
const DERIVED_W_MIN: f32 = 1e-6;

/// The `W` of a three-component rotation string. The pin subtracts in order,
/// so this is `((1 - X*X) - Y*Y) - Z*Z` and not `1 - (X*X + Y*Y + Z*Z)`; the
/// two differ in the last bits and the recorded values tell them apart.
fn derived_w(x: f32, y: f32, z: f32) -> f32 {
    let squared = 1.0 - x * x - y * y - z * z;
    if squared > DERIVED_W_MIN {
        squared.sqrt()
    } else {
        0.0
    }
}

/// The components `Parse` reads, in order. A pair fills two, a triple three,
/// a quad and a rotation four; a rotation reads at most three and derives the
/// fourth when the third is closed by a `>`.
fn components(text: &str, kind: Components) -> Option<[f32; 4]> {
    let minimum = match kind {
        Components::Pair => 3,
        Components::Triple => 5,
        Components::Quad | Components::Rotation => 7,
    };
    if text.encode_utf16().take(minimum).count() < minimum {
        return None;
    }
    let mut out = [0.0; 4];
    let mut filled = 0;
    // The first opening bracket can be preceded by arbitrary text. Without a
    // bracket, parsing starts at the beginning of the string.
    let mut rest = match text.find(['<', ',']) {
        Some(i) if text.as_bytes()[i] == b'<' => &text[i + 1..],
        Some(_) => text,
        None => return None,
    };
    let commas = match kind {
        Components::Pair => 1,
        Components::Triple => 2,
        Components::Quad => 3,
        Components::Rotation => 2,
    };
    for _ in 0..commas {
        let (component, next) = rest.split_once(',')?;
        out[filled] = number(component)?;
        filled += 1;
        rest = next;
    }
    if kind == Components::Rotation {
        let i = rest.find([',', '>'])?;
        out[filled] = number(&rest[..i])?;
        filled += 1;
        if rest.as_bytes()[i] == b'>' {
            // Three components and a closing bracket: the pin derives the W
            // it was not given. A comma instead continues to a fourth, and
            // neither throws, which is why `<1, 2, 3` is refused above.
            out[3] = derived_w(out[0], out[1], out[2]);
            return Some(out);
        }
        rest = &rest[i + 1..];
    }
    // The original search starts one character into the last component.
    // Everything but the pair also stops at an ASCII space.
    let end = rest
        .char_indices()
        .skip(1)
        .find(|(_, c)| *c == '>' || (kind != Components::Pair && *c == ' '))
        .map_or(rest.len(), |(i, _)| i);
    out[filled] = number(&rest[..end])?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::quaternion;

    /// A text, the four bit patterns the pinned OpenMetaverse 1.2.9 returned
    /// for it, and what the row pins.
    type Row = (&'static str, [u32; 3], u32, &'static str);

    /// The derived `W` bit for bit, including the two ends of the clamp and
    /// the order the subtraction runs in. Every answer here was measured
    /// against the 1.2.9 assemblies, not read from a summary: `t` is
    /// recomputed from the parsed components in this module's order, and the
    /// `W` is the one the pin gave. All six texts are recorded reads too, in
    /// `fixtures/skywater/frames.json` under the `derived-w` names, and each
    /// records the same `W` bits, so `cargo xtask skywater generate`
    /// reproduces this table rather than leaving it hand-copied.
    #[test]
    fn the_derived_w_is_the_pin_s_to_the_bit() {
        let rows: [Row; 6] = [
            (
                "<0.99999857, 0.0013641932, 0>",
                [0x3f7f_ffe8, 0x3ab2_ceba, 0x0000_0000],
                0x0000_0000,
                "t is 1e-6f exactly (0x3586_37bd), so the strict clamp answers 0",
            ),
            (
                "<0.9999991, 0.0008877721, 0>",
                [0x3f7f_fff1, 0x3a68_b961, 0x0000_0000],
                0x0000_0000,
                "a second text at t = 1e-6f exactly, so the equality is not an artefact",
            ),
            (
                "<0.99999905, 0.0009525485, 0>",
                [0x3f7f_fff0, 0x3a79_b473, 0x0000_0000],
                0x0000_0000,
                "t is one float below 1e-6f (0x3586_37bc), so it answers 0",
            ),
            (
                "<0.99999774, 0.0018788169, 0>",
                [0x3f7f_ffda, 0x3af6_42a2, 0x0000_0000],
                0x3a83_126f,
                "t is one float above 1e-6f (0x3586_37be), so it answers sqrt(t)",
            ),
            (
                "<0.99999905, 0, 0>",
                [0x3f7f_fff0, 0x0000_0000, 0x0000_0000],
                0x3ab5_04f3,
                "t is 2^-19, well above the clamp, so it answers sqrt(t)",
            ),
            (
                "<0.9, 0.1, 0.1>",
                [0x3f66_6666, 0x3dcc_cccd, 0x3dcc_cccd],
                0x3ed3_1a61,
                "t is 0.17000005 subtracted in order; summing the squares first \
                 gives 0.17000008 and a W one ulp different",
            ),
        ];
        for (text, components, w, label) in rows {
            let want = [
                f32::from_bits(components[0]),
                f32::from_bits(components[1]),
                f32::from_bits(components[2]),
                f32::from_bits(w),
            ];
            assert_eq!(
                quaternion(text).map(|v| v.map(f32::to_bits)),
                Some(want.map(f32::to_bits)),
                "{label}: {text}"
            );
        }
    }
}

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

/// The three kinds [`components`] reads, named after the width each fills. A
/// quad is not one of them: `Vector4.Parse` is a different rule, measured
/// separately, and [`vector4`] reads it without going through here.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Components {
    Pair,
    Triple,
    Rotation,
}

/// One `NumberStyles.Float` component in the en-US culture. `∞` and `NaN` are
/// accepted. The word `Infinity` is not the en-US infinity symbol.
pub(crate) fn parse_f32(component: &str) -> Option<f32> {
    number(component)
}

/// .NET's `NaN`, whose sign bit is set: `float.NaN` and `float.Parse("NaN")`
/// both answer `0xffc00000` in the 1.2.9 assemblies the pin ships, where Rust's
/// `f32::NAN` is `0x7fc00000`. Measured, not assumed: every `NaN` spelling the
/// four casts accept answers `0xffc00000`, each on the texts that reach it, and
/// `<nan, 0, 0, 0>` through `Quaternion.Parse` is the row that shows it.
const NET_NAN_BITS: u32 = 0xffc0_0000;

pub(super) fn number(component: &str) -> Option<f32> {
    // NumberStyles.Float uses the en-US infinity symbol and NaN. The special
    // symbols accept Unicode whitespace, ordinary numbers use ASCII space.
    // The `NaN` it answers carries .NET's sign bit, above.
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
        return Some(f32::from_bits(NET_NAN_BITS));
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
/// 1.2.9 assembly over 2,015 texts, [`quad`] answers every one of them; it is
/// not `Vector3.Parse` with a fourth component.
pub(crate) fn vector4(text: &str) -> Option<[f32; 4]> {
    quad(text)
}

/// `Quaternion.Parse`. `None` is the `FormatException`.
pub(crate) fn quaternion(text: &str) -> Option<[f32; 4]> {
    components(text, Components::Rotation)
}

/// The `1e-6f` the pin puts under a `W` it derives, the same threshold
/// `Vector3.Normalize` and `Quaternion.Normalize` divide by and that
/// `viewer_environment.rs`'s `NORMALISE_MIN_SQ` records for those, strict in both. Measured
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

/// `Vector4.Parse`, measured against the pinned OpenMetaverse 1.2.9 over 2,015
/// texts and answering every one of them. It is a different rule from the three
/// [`components`] reads, not a fourth width of the same one: the text after the
/// first `<` loses everything from the first `>` on, the remainder is split on
/// `,` and has to be **exactly** four parts, and each part is a trimmed .NET
/// float. Two consequences the shared rule got wrong and the measurement shows:
/// the last component is not stopped at an ASCII space, so `<1,  2,  3,  4>` is
/// that vector where `Vector3.Parse`'s rule refuses it, and a fifth component is
/// refused rather than dropped, so `<1 , 2 , 3 , 4 , 5>` throws. The seven
/// `UTF-16` units are the shortest text that can carry four parts, so the split
/// implies the guard; it is kept because the pin has it.
fn quad(text: &str) -> Option<[f32; 4]> {
    if text.encode_utf16().take(7).count() < 7 {
        return None;
    }
    // The first opening bracket can be preceded by arbitrary text. Without a
    // bracket, parsing starts at the beginning of the string.
    let mut rest = match text.find(['<', ',']) {
        Some(i) if text.as_bytes()[i] == b'<' => &text[i + 1..],
        Some(_) => text,
        None => return None,
    };
    if let Some(end) = rest.find('>') {
        rest = &rest[..end];
    }
    let mut parts = rest.split(',');
    let first = parts.next()?;
    let second = parts.next()?;
    let third = parts.next()?;
    let fourth = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    Some([
        number(first)?,
        number(second)?,
        number(third)?,
        number(fourth)?,
    ])
}

/// The components `Parse` reads, in order. A pair fills two, a triple three and
/// a rotation four; a rotation reads at most three and derives the fourth when
/// the third is closed by a `>`. A quad is not one of the three: `Vector4.Parse`
/// is a different rule, [`quad`], and does not come through here.
fn components(text: &str, kind: Components) -> Option<[f32; 4]> {
    let minimum = match kind {
        Components::Pair => 3,
        Components::Triple => 5,
        Components::Rotation => 7,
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
    use super::{NET_NAN_BITS, derived_w, quaternion, vector2, vector3, vector4};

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

    /// A four-component rotation text whose `W` is not the one the derived rule
    /// answers, so the recording decides the question instead of the port:
    /// `derived_w(0.5, 0.5, 0.5)` is `sqrt(0.25)` = `0.5` = `0x3f000000`, and
    /// the text supplies `0.25` = `0x3e800000`. The pin keeps the `0.25`. Every
    /// value here was measured against the 1.2.9 assemblies, as were two
    /// batteries of 4,000 random four-component rotations, every one of which
    /// kept its own `W`: 8,000 texts between them and no refusal in either. The
    /// two recorded reads `sun-rotation-four-supplied-w` and
    /// `moon-rotation-four-supplied-w` say the same thing through `ViewerSky.cs`
    /// 437 and 411. The closing loop is what keeps the rows from going vacuous,
    /// and the second battery is why it is not decoration: 405 of its 4,000
    /// carried a `W` equal to the derived value, against none in the first, so a
    /// row whose supplied `W` is the derived one is common enough in a real draw.
    /// The loop fails if a row's supplied `W` ever equals the derived one, which
    /// is how `<0, 0, 0, 1>` and `<1, 0, 0, 0>` — Q222's two — would pass a
    /// parser that overwrote a `W` it was given.
    #[test]
    fn a_four_component_rotation_keeps_the_w_the_text_supplies() {
        let rows: [(&str, [u32; 4]); 6] = [
            (
                "<0.5, 0.5, 0.5, 0.25>",
                [0x3f00_0000, 0x3f00_0000, 0x3f00_0000, 0x3e80_0000],
            ),
            (
                "<0.5,0.5,0.5,0.25>",
                [0x3f00_0000, 0x3f00_0000, 0x3f00_0000, 0x3e80_0000],
            ),
            (
                "<0.5, 0.5, 0.5, -0.25>",
                [0x3f00_0000, 0x3f00_0000, 0x3f00_0000, 0xbe80_0000],
            ),
            (
                "<0.5, 0.5, 0.5, 0>",
                [0x3f00_0000, 0x3f00_0000, 0x3f00_0000, 0x0000_0000],
            ),
            (
                "<0.5, 0.5, 0.5, 1>",
                [0x3f00_0000, 0x3f00_0000, 0x3f00_0000, 0x3f80_0000],
            ),
            (
                "<0, 0, 0, 0.25>",
                [0x0000_0000, 0x0000_0000, 0x0000_0000, 0x3e80_0000],
            ),
        ];
        for (text, want) in rows {
            assert_eq!(
                quaternion(text).map(|v| v.map(f32::to_bits)),
                Some(want),
                "{text}"
            );
            let derived = derived_w(
                f32::from_bits(want[0]),
                f32::from_bits(want[1]),
                f32::from_bits(want[2]),
            )
            .to_bits();
            assert_ne!(
                derived, want[3],
                "{text}: the derived W equals the supplied one"
            );
        }
        // The same three components without the fourth still derive, and derive
        // the 0.5 the four-component rows refuse to write over.
        assert_eq!(
            quaternion("<0.5, 0.5, 0.5>").map(|v| v.map(f32::to_bits)),
            Some([0x3f00_0000, 0x3f00_0000, 0x3f00_0000, 0x3f00_0000])
        );
    }

    /// `Vector4.Parse` is not `Vector3.Parse` with a fourth component. Measured
    /// against the 1.2.9 assemblies over 2,015 texts: the rule below explains
    /// every one of the pin's 2,015 answers but three rows, the two `-nan`
    /// spellings its own number reader refuses and the pin reads as a `NaN`. The
    /// rule: the text after the first `<` loses everything from the first `>` on,
    /// the remainder has to split on `,` into exactly four parts, and each part
    /// is a trimmed float. So the last component is **not** stopped at
    /// an ASCII space, which is what `<1,  2,  3,  4>` measures, and a fifth
    /// component is refused rather than dropped, which is what
    /// `<1 , 2 , 3 , 4 , 5>` measures. The three `Vector3` rows at the end are
    /// the control: that cast does stop at a space and does refuse a fourth
    /// component, and the recording's `glow-spaced` and `cloud-pos-density2-four`
    /// pin it. `ambient-four-spaced` and `sunlight-color-five-string` are
    /// the recorded reads.
    #[test]
    fn the_vector4_rule_is_exactly_four_parts_and_stops_nowhere() {
        let four = [0x3f80_0000, 0x4000_0000, 0x4040_0000, 0x4080_0000];
        for text in [
            "<1, 2, 3, 4>",
            "<1,2,3,4>",
            "1, 2, 3, 4",
            "<1,  2,  3,  4>",
            "<1, 2, 3,  4>",
            "<  1  ,  2  ,  3  ,  4  >",
            "<1, 2, 3, 4> tail",
            "<1, 2, 3, 4>5>",
            "<1, 2, 3, 4>>",
        ] {
            assert_eq!(
                vector4(text).map(|v| v.map(f32::to_bits)),
                Some(four),
                "{text}"
            );
        }
        for text in [
            "<1, 2, 3, 4, 5>",
            "<1 , 2 , 3 , 4 , 5>",
            "<1, 2, 3, 4 , 5>",
            "<1, 2, 3, 4 5>",
            "<1, 2, 3>",
            "<1, 2>",
        ] {
            assert_eq!(vector4(text), None, "{text}");
        }
        assert_eq!(
            vector4("<0.5, 0.5, 0.5, 0.25>").map(|v| v.map(f32::to_bits)),
            Some([0x3f00_0000, 0x3f00_0000, 0x3f00_0000, 0x3e80_0000])
        );
        assert_eq!(
            vector4("<1,000, 2,000>").map(|v| v.map(f32::to_bits)),
            Some([0x3f80_0000, 0x0000_0000, 0x4000_0000, 0x0000_0000])
        );
        // The control, measured on the same runs.
        assert_eq!(
            vector3("<1, 2, 3 4>").map(|v| v.map(f32::to_bits)),
            Some([0x3f80_0000, 0x4000_0000, 0x4040_0000])
        );
        assert_eq!(vector3("<1,  2,  3>"), None);
        assert_eq!(vector3("<1, 2, 3, 4>"), None);
    }

    /// .NET's `NaN` carries its sign bit. Measured against the 1.2.9 assemblies:
    /// `Quaternion.Parse("<nan, 0, 0, 0>")` answers `X` `0xffc00000`, and so do
    /// `<NaN, …>`, `<-nan, …>`, `<-NaN, …>` and `<NAN, …>`, as does
    /// `Vector4.Parse`, `Vector3.Parse` and `Vector2.Parse` on the texts that
    /// reach them. Rust's `f32::NAN` is `0x7fc00000`, so the port had one bit
    /// wrong in all four casts. The last assertion is what makes the rows say
    /// something: it fails if Rust's own `NaN` ever becomes the pin's.
    #[test]
    fn a_nan_component_carries_the_sign_bit_the_pin_sets() {
        assert_eq!(
            quaternion("<nan, 0, 0, 0>").map(|v| v.map(f32::to_bits)),
            Some([0xffc0_0000, 0x0000_0000, 0x0000_0000, 0x0000_0000])
        );
        for text in [
            "<NaN, 0, 0, 0>",
            "<-nan, 0, 0, 0>",
            "<-NaN, 0, 0, 0>",
            "<NAN, 0, 0, 0>",
        ] {
            assert_eq!(
                quaternion(text).map(|v| v[0].to_bits()),
                Some(NET_NAN_BITS),
                "{text}"
            );
        }
        assert_eq!(
            vector4("<0.5, nan, 0.5, 0.25>").map(|v| v.map(f32::to_bits)),
            Some([0x3f00_0000, 0xffc0_0000, 0x3f00_0000, 0x3e80_0000])
        );
        assert_eq!(
            vector3("<0, 0, nan>").map(|v| v.map(f32::to_bits)),
            Some([0x0000_0000, 0x0000_0000, 0xffc0_0000])
        );
        assert_eq!(
            vector2("<nan, 0>").map(|v| v.map(f32::to_bits)),
            Some([0xffc0_0000, 0x0000_0000])
        );
        // A `NaN` in the third component makes `t` a `NaN`, the clamp is strict,
        // so the derived arm is not reached and the three-component form answers
        // the `0` the pin answers rather than a `NaN` of its own.
        assert_eq!(
            quaternion("<0.5, 0.5, nan>").map(|v| v.map(f32::to_bits)),
            Some([0x3f00_0000, 0x3f00_0000, 0xffc0_0000, 0x0000_0000])
        );
        assert_ne!(
            f32::NAN.to_bits(),
            NET_NAN_BITS,
            "this row only says something while Rust's NaN differs from .NET's"
        );
    }
}

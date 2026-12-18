// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
//
// Ported from LSL_Api.cs
// Massively adapted by InWorldz, LLC in March 2011
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite LSLSystemAPI.cs 1-7 and the 2015 notice at 9-37. The full Halcyon terms
// are in licenses/Halcyon.txt. NOTICE.md splits the two trees this file ports
// from: LSLSystemAPI.cs carries that Halcyon BSD-3-Clause grant, and
// Encoding.cs is Apache-2.0 from HalcyonGrid/phlox, licenses/Phlox.txt.
//
// From HalcyonGrid/phlox (Source/Halcyon.Phlox/Util/Encoding.cs, commit e805a56).
// Licence: Apache License 2.0, see ThirdPartyLicenses/Phlox.txt and licenses/Phlox.txt.
// Modified 2026 by Legion Builds.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs 13884-13910 and 13934
//     (Q432d's four at 13886-13910 — osDrawLine's two forms at 13886 and
//     13888, OsslPolygon at 13900-13906, osDrawFilledPolygon at 13908 and
//     osDrawPolygon at 13910 — and Q522's seven: osMovePen at 13884,
//     osDrawText at 13890, osDrawEllipse at 13892, osDrawFilledEllipse at
//     13894, osDrawRectangle at 13896, osDrawFilledRectangle at 13898 and
//     osDrawImage at 13934)
//   Source/InWorldz.Phlox/Util/Encoding.cs 128-165
//     (Fixed at 128-133, the six-digit vector and rotation texts at 151-160
//     and FloatToStringWith6FractionalDigits at 162-165 — the fixed-six rule
//     lsl_float_text and the two wrappers reproduce)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Following, not copied (NOTICE.md names them):
//   Source/InWorldz.Phlox/Types/LSLList.cs 437-464 (GetLSLStringItem's
//     per-kind rendering, which polygon_item crosses one for one over the
//     codec's element kinds), Apache-2.0, from HalcyonGrid/phlox
// This file was changed: it keeps the eleven bodies' concatenation, the
// polygon's refusal order and the fixed-six rule those sources write, with
// the pin's own renderings at the lines named. Ferroan changes:
// Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! P4.G16.1's (Q522) eleven draw bodies: the four Q432d shipped as its need
//! 2 worked example — both `osDrawLine` forms and the two polygon calls,
//! and with them the pure path's first list-carrying bindings — and the
//! seven this row completes: `osMovePen`, `osDrawText`, the four sized
//! shapes and `osDrawImage`.
//!
//! The pin's bodies are `LSLSystemAPI.cs` 13884-13910 and 13934 at Pin10
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`. Each opens with the bare
//! `OsslCheck()` — the master switch alone (`OsslGate.cs` 115-119), which
//! [`crate::executor::ossl_pure_gate_check`] runs and a denial answers as
//! the pin's throw stop — then builds the answer by string concatenation:
//!
//! - `osMovePen` (13884): `drawList + "MoveTo " + x + "," + y + ";"` — the
//!   one draw body whose answer carries no trailing space after its
//!   semicolon, the five-argument `osDrawLine` beside it ending the same
//!   move with `"; "`.
//! - `osDrawLine` (13886, five arguments): `drawList + "MoveTo " + startX +
//!   "," + startY + "; LineTo " + endX + "," + endY + "; "`.
//! - `osDrawLine` (13888, three arguments): `drawList + "LineTo " + endX +
//!   "," + endY + "; "`.
//! - `osDrawText` (13890): `drawList + "Text " + text + "; "`, the text
//!   carried as itself.
//! - The four sized shapes (13892-13898): `drawList + "Keyword " + width +
//!   "," + height + "; "` for `Ellipse`, `FillEllipse`, `Rectangle` and
//!   `FillRectangle` — the pin's four one-line bodies differ only in the
//!   keyword, so [`ossl_shape`] builds all four behind the one gate line
//!   each opens with, as the two polygon bodies share the polygon walk.
//! - `osDrawImage` (13934): `drawList + "Image " + width + "," + height +
//!   "," + imageUrl + "; "` — the URL crosses as itself; the renderer that
//!   would read it is Phase 5 (P5.60a).
//! - `OsslPolygon` (13900-13906), behind `osDrawFilledPolygon` (13908,
//!   keyword "FillPolygon") and `osDrawPolygon` (13910, keyword "Polygon"):
//!   mismatched lengths or fewer than three points answer the empty string
//!   with no draw list and no keyword; else the draw list, the keyword, a
//!   space, the first point pair, every later pair as `,x,y`, and `"; "`,
//!   each element through the Phlox list's `GetLSLStringItem`
//!   (`InWorldz.Phlox/Types/LSLList.cs` 437-464: the string as itself, the
//!   float through the fixed-six rule below, the vector and the rotation
//!   through their own fixed-six wrappers, and every other member through
//!   its own `ToString()`). A nested list or a null element is what this
//!   bridge refuses: the pin renders the nested list through
//!   `LSLList.ToString()` (212-225) — a second float renderer, .NET's own,
//!   with its scientific notations and infinity spellings beside the
//!   fixed-six rule — and stops the null with a `NullReferenceException`;
//!   Ferroan answers both with the throw below, and
//!   `docs/found/Q432d.md` records the split.
//!
//! The integers render as C#'s `int.ToString()` answers under the harness
//! culture — the plain decimal with the ASCII minus, which Rust's `i32`
//! Display gives. The float element renders through the pin's fixed-six
//! rule (`Encoding.cs` 128-138 and 162-165): the value widened to double,
//! six fractional digits under the invariant culture, and the sign dropped
//! from a value that rounds to all zeros — which [`lsl_float_text`]
//! reproduces. The recording's `float` case pins the rule (`2.5` answers
//! `2.500000`, not a shortest form) and the pin's own comment pins the
//! widening (`2147483520.0` must not print `2147484000`).
//!
//! The recording is `fixtures/script-oracle/draw.txt`, written by
//! `tools/script-oracle` from the pin's engine — its `line` and `polygon`
//! sections Q432d's, its `shapes` section this row's — and
//! `crates/ferroan-scripting/tests/draw_replay.rs` replays every section's
//! script on the patched engine: the said lines the whole compare, every
//! case's own return value spoken beside its name.

use crate::executor::{Outcome, ossl_pure_gate_check};
use crate::scene::ListValue;

/// `osDrawLine`'s five-argument form (LSLSystemAPI.cs 13886): the move and
/// the line as one command, on the carried draw list.
pub(crate) fn os_draw_line(
    draw_list: &[u8],
    start_x: i32,
    start_y: i32,
    end_x: i32,
    end_y: i32,
) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    let mut out = draw_list.to_vec();
    out.extend_from_slice(b"MoveTo ");
    push_int(&mut out, start_x);
    out.push(b',');
    push_int(&mut out, start_y);
    out.extend_from_slice(b"; LineTo ");
    push_int(&mut out, end_x);
    out.push(b',');
    push_int(&mut out, end_y);
    out.extend_from_slice(b"; ");
    Outcome::Str(out)
}

/// `osDrawLine`'s three-argument form (LSLSystemAPI.cs 13888): the line to
/// the pen's current point, on the carried draw list.
pub(crate) fn os_draw_line_to(draw_list: &[u8], end_x: i32, end_y: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    let mut out = draw_list.to_vec();
    out.extend_from_slice(b"LineTo ");
    push_int(&mut out, end_x);
    out.push(b',');
    push_int(&mut out, end_y);
    out.extend_from_slice(b"; ");
    Outcome::Str(out)
}

/// `osMovePen` (LSLSystemAPI.cs 13884): the pen's move on the carried draw
/// list, and the one draw body whose answer carries no trailing space after
/// its semicolon — the five-argument `osDrawLine` beside it ends the same
/// move with `"; "`.
pub(crate) fn os_move_pen(draw_list: &[u8], x: i32, y: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    let mut out = draw_list.to_vec();
    out.extend_from_slice(b"MoveTo ");
    push_int(&mut out, x);
    out.push(b',');
    push_int(&mut out, y);
    out.extend_from_slice(b";");
    Outcome::Str(out)
}

/// `osDrawText` (LSLSystemAPI.cs 13890): the text command on the carried
/// draw list, the text carried as itself between the keyword and the
/// terminator.
pub(crate) fn os_draw_text(draw_list: &[u8], text: &[u8]) -> Outcome {
    if let Err(stop) = ossl_pure_gate_check() {
        return Outcome::Kill(stop.into());
    }
    let mut out = draw_list.to_vec();
    out.extend_from_slice(b"Text ");
    out.extend_from_slice(text);
    out.extend_from_slice(b"; ");
    Outcome::Str(out)
}

/// `osDrawEllipse` (LSLSystemAPI.cs 13892): the ellipse keyword over the
/// two sizes.
pub(crate) fn os_draw_ellipse(draw_list: &[u8], width: i32, height: i32) -> Outcome {
    ossl_shape("Ellipse", draw_list, width, height)
}

/// `osDrawFilledEllipse` (LSLSystemAPI.cs 13894): the fill keyword over the
/// two sizes.
pub(crate) fn os_draw_filled_ellipse(draw_list: &[u8], width: i32, height: i32) -> Outcome {
    ossl_shape("FillEllipse", draw_list, width, height)
}

/// `osDrawRectangle` (LSLSystemAPI.cs 13896): the rectangle keyword over
/// the two sizes.
pub(crate) fn os_draw_rectangle(draw_list: &[u8], width: i32, height: i32) -> Outcome {
    ossl_shape("Rectangle", draw_list, width, height)
}

/// `osDrawFilledRectangle` (LSLSystemAPI.cs 13898): the fill keyword over
/// the two sizes.
pub(crate) fn os_draw_filled_rectangle(draw_list: &[u8], width: i32, height: i32) -> Outcome {
    ossl_shape("FillRectangle", draw_list, width, height)
}

/// The four sized shapes' shared body (LSLSystemAPI.cs 13892-13898): the
/// pin's four one-line bodies differ only in the keyword — `drawList +
/// "Keyword " + width + "," + height + "; "` — so the four share one build
/// behind the one gate line each opens with, as the two polygon bodies
/// share the polygon walk.
fn ossl_shape(keyword: &str, draw_list: &[u8], width: i32, height: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    let mut out = draw_list.to_vec();
    out.extend_from_slice(keyword.as_bytes());
    out.push(b' ');
    push_int(&mut out, width);
    out.push(b',');
    push_int(&mut out, height);
    out.extend_from_slice(b"; ");
    Outcome::Str(out)
}

/// `osDrawImage` (LSLSystemAPI.cs 13934): the image command — the two sizes
/// and the URL as one comma-separated triple. The URL crosses as itself;
/// nothing validates or fetches it, the renderer being Phase 5 (P5.60a).
pub(crate) fn os_draw_image(
    draw_list: &[u8],
    width: i32,
    height: i32,
    image_url: &[u8],
) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    let mut out = draw_list.to_vec();
    out.extend_from_slice(b"Image ");
    push_int(&mut out, width);
    out.push(b',');
    push_int(&mut out, height);
    out.push(b',');
    out.extend_from_slice(image_url);
    out.extend_from_slice(b"; ");
    Outcome::Str(out)
}

/// `osDrawPolygon` (LSLSystemAPI.cs 13910): the polygon keyword over the
/// point lists.
pub(crate) fn os_draw_polygon(draw_list: &[u8], x: &[ListValue], y: &[ListValue]) -> Outcome {
    ossl_polygon("Polygon", draw_list, x, y)
}

/// `osDrawFilledPolygon` (LSLSystemAPI.cs 13908): the fill keyword over the
/// point lists.
pub(crate) fn os_draw_filled_polygon(
    draw_list: &[u8],
    x: &[ListValue],
    y: &[ListValue],
) -> Outcome {
    ossl_polygon("FillPolygon", draw_list, x, y)
}

/// `OsslPolygon` (LSLSystemAPI.cs 13900-13906) for both keywords: the
/// refusal first — mismatched lengths or fewer than three points answer the
/// empty string with no draw list and no keyword, the pin's own order — then
/// the pairs. The pin reads element `i` through `GetLSLStringItem`, which
/// the codec's element kinds cross one for one: the integer and the float
/// as their renderings, the vector and the rotation through their fixed-six
/// wrappers, the string and the key as their text. The nested list and the
/// null are the shapes this bridge does not cross into text (the module doc
/// names the split); they ride the throw as the AES entries' internal case
/// does, the shim raising the text alike.
fn ossl_polygon(keyword: &str, draw_list: &[u8], x: &[ListValue], y: &[ListValue]) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    if x.len() != y.len() || x.len() < 3 {
        return Outcome::Str(Vec::new());
    }
    let mut out = draw_list.to_vec();
    out.extend_from_slice(keyword.as_bytes());
    out.push(b' ');
    for (index, (x_item, y_item)) in x.iter().zip(y).enumerate() {
        if index > 0 {
            out.push(b',');
        }
        match polygon_item(x_item) {
            Some(text) => out.extend_from_slice(&text),
            None => return polygon_unsupported(),
        }
        out.push(b',');
        match polygon_item(y_item) {
            Some(text) => out.extend_from_slice(&text),
            None => return polygon_unsupported(),
        }
    }
    out.extend_from_slice(b"; ");
    Outcome::Str(out)
}

/// One point element's text, as `GetLSLStringItem` renders it
/// (`InWorldz.Phlox/Types/LSLList.cs` 437-464): the string as itself, the
/// float through [`lsl_float_text`], the vector and the rotation through
/// their wrappers below, and every other member — the integer, the key —
/// through its own `ToString()`, which the plain decimal and the canonical
/// UUID text are.
fn polygon_item(value: &ListValue) -> Option<Vec<u8>> {
    match value {
        ListValue::Int(int) => Some(int.to_string().into_bytes()),
        ListValue::Float(float) => Some(lsl_float_text(*float).into_bytes()),
        ListValue::Text(text) => Some(text.clone()),
        // The walk crosses a key as its canonical UUID text, the form the
        // pin's key renders through.
        ListValue::Key(key) => Some(key.clone()),
        ListValue::Vector(components) => Some(lsl_vector_text(components).into_bytes()),
        ListValue::Rotation(components) => Some(lsl_rotation_text(components).into_bytes()),
        _ => None,
    }
}

/// `FloatToStringWith6FractionalDigits`
/// (`InWorldz.Phlox/Util/Encoding.cs` 128-138, 162-165), the pin's float
/// text rule: the value widened to double — exact, and what keeps .NET's
/// seven-significant-digit float formatting out of the digits, the comment
/// at 120-127's `2147483520.0` example — then fixed six fractional digits
/// under the invariant culture, then the sign dropped from a value that
/// rounds to all zeros, as Halcyon wrote it and .NET Core 3.0+ does not
/// (`-0.0` answers `-0.000000` there and `0.000000` here). Rust's fixed
/// format rounds half to even, and the host runtime's `F6` does the same —
/// `0.0078125` answers `0.007812` and `0.0234375` `0.023438` on both — so
/// the two agree on every value, ties included; the invariant's
/// `Infinity`, `-Infinity` and `NaN` ride the non-finite arms, where Rust's
/// own spellings differ.
fn lsl_float_text(float: f32) -> String {
    let widened = f64::from(float);
    if widened.is_nan() {
        return "NaN".to_owned();
    }
    if widened.is_infinite() {
        return if widened > 0.0 {
            "Infinity".to_owned()
        } else {
            "-Infinity".to_owned()
        };
    }
    let mut text = format!("{widened:.6}");
    if text.starts_with('-') && !text[1..].chars().any(|c| c.is_ascii_digit() && c != '0') {
        text.remove(0);
    }
    text
}

/// `Vector3ToStringWith6FractionalDigits`
/// (`InWorldz.Phlox/Util/Encoding.cs` 151-154): `<x, y, z>`, each component
/// through the float's own rule.
fn lsl_vector_text(components: &[f32; 3]) -> String {
    format!(
        "<{}, {}, {}>",
        lsl_float_text(components[0]),
        lsl_float_text(components[1]),
        lsl_float_text(components[2])
    )
}

/// `QuaternionToStringWith6FractionalDigits` (`Encoding.cs` 156-159):
/// `<x, y, z, w>`, each component through the float's own rule.
fn lsl_rotation_text(components: &[f32; 4]) -> String {
    format!(
        "<{}, {}, {}, {}>",
        lsl_float_text(components[0]),
        lsl_float_text(components[1]),
        lsl_float_text(components[2]),
        lsl_float_text(components[3])
    )
}

fn polygon_unsupported() -> Outcome {
    Outcome::Throw("the draw polygon was handed a nested list or a null as a point element".into())
}

/// One integer as C#'s `int.ToString()` answers under the harness culture.
fn push_int(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(value.to_string().as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The five-argument form's text, the pin's own spacing: the move and
    /// the line, and the trailing space after the last semicolon.
    #[test]
    fn the_five_argument_form_builds_the_move_and_the_line() {
        match os_draw_line(b"", 0, 0, 10, 20) {
            Outcome::Str(text) => assert_eq!(text, b"MoveTo 0,0; LineTo 10,20; "),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The three-argument form carries the draw list through and says only
    /// the line (13888).
    #[test]
    fn the_three_argument_form_appends_only_its_line() {
        match os_draw_line_to(b"base ", 5, 6) {
            Outcome::Str(text) => assert_eq!(text, b"base LineTo 5,6; "),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// `osMovePen`'s text (13884): the move on the carried list, and the
    /// pin's one missing trailing space — the byte the five-argument
    /// `osDrawLine` spends on `"; "` and this body answers `";"` for. The
    /// recording's shapes section pins the same byte through the engine.
    #[test]
    fn the_move_pen_carries_no_trailing_space() {
        match os_move_pen(b"", 0, 0) {
            Outcome::Str(text) => assert_eq!(text, b"MoveTo 0,0;"),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_move_pen(b"base ", -12, -34) {
            Outcome::Str(text) => assert_eq!(text, b"base MoveTo -12,-34;"),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_move_pen(b"", i32::MAX, -i32::MAX) {
            Outcome::Str(text) => assert_eq!(text, b"MoveTo 2147483647,-2147483647;"),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The text command (13890) carries the text as itself between the
    /// keyword and the terminator, on a carried list too.
    #[test]
    fn the_text_command_carries_its_text() {
        match os_draw_text(b"", b"hello") {
            Outcome::Str(text) => assert_eq!(text, b"Text hello; "),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_draw_text(b"base ", b"pen at 5,6") {
            Outcome::Str(text) => assert_eq!(text, b"base Text pen at 5,6; "),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The four sized shapes (13892-13898): each keyword over its two
    /// sizes, the bodies' only difference being the keyword, with the
    /// negative and large integers and the carried list.
    #[test]
    fn the_four_sized_shapes_build_their_keywords() {
        match os_draw_ellipse(b"", 10, 20) {
            Outcome::Str(text) => assert_eq!(text, b"Ellipse 10,20; "),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_draw_filled_ellipse(b"D ", -10, -20) {
            Outcome::Str(text) => assert_eq!(text, b"D FillEllipse -10,-20; "),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_draw_rectangle(b"", i32::MAX, 1_000_000) {
            Outcome::Str(text) => assert_eq!(text, b"Rectangle 2147483647,1000000; "),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_draw_filled_rectangle(b"", -i32::MAX, -1_000_000) {
            Outcome::Str(text) => assert_eq!(text, b"FillRectangle -2147483647,-1000000; "),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The image command (13934): the two sizes and the URL as the pin's
    /// triple, in the pin's order — width, height, url — with the negative
    /// and large integers and the carried list.
    #[test]
    fn the_image_command_builds_its_triple() {
        match os_draw_image(b"", 10, 20, b"http://example.test/a.png") {
            Outcome::Str(text) => assert_eq!(text, b"Image 10,20,http://example.test/a.png; "),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_draw_image(b"base ", -1, -2, b"b.png") {
            Outcome::Str(text) => assert_eq!(text, b"base Image -1,-2,b.png; "),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_draw_image(b"", i32::MAX, -i32::MAX, b"c.png") {
            Outcome::Str(text) => assert_eq!(text, b"Image 2147483647,-2147483647,c.png; "),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The negative and large integers render as the pin's decimal texts.
    #[test]
    fn the_integers_render_negative_and_large() {
        match os_draw_line(b"", -12, -34, -56, -78) {
            Outcome::Str(text) => assert_eq!(text, b"MoveTo -12,-34; LineTo -56,-78; "),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_draw_line(b"", i32::MAX, -i32::MAX, 1_000_000, 2_000_000) {
            Outcome::Str(text) => assert_eq!(
                text,
                b"MoveTo 2147483647,-2147483647; LineTo 1000000,2000000; "
            ),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The polygon's happy paths: the keyword, the space, the first pair and
    /// every later pair with its leading comma, and the trailing `"; "`.
    #[test]
    fn the_polygon_builds_its_pairs() {
        let x = [ListValue::Int(0), ListValue::Int(10), ListValue::Int(20)];
        let y = [ListValue::Int(0), ListValue::Int(10), ListValue::Int(0)];
        match os_draw_polygon(b"P ", &x, &y) {
            Outcome::Str(text) => assert_eq!(text, b"P Polygon 0,0,10,10,20,0; "),
            _ => panic!("the answer is not the text this body builds"),
        }
        let x: Vec<ListValue> = (1..=4).map(ListValue::Int).collect();
        let y: Vec<ListValue> = (5..=8).map(ListValue::Int).collect();
        match os_draw_filled_polygon(b"", &x, &y) {
            Outcome::Str(text) => assert_eq!(text, b"FillPolygon 1,5,2,6,3,7,4,8; "),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The float element renders through the pin's fixed-six rule, and the
    /// mixed list crosses element kinds one for one.
    #[test]
    fn the_float_element_renders_as_the_pin_does() {
        let x = [
            ListValue::Int(1),
            ListValue::Float(2.5),
            ListValue::Float(0.125),
        ];
        let y = [ListValue::Float(0.5), ListValue::Int(1), ListValue::Int(2)];
        match os_draw_polygon(b"", &x, &y) {
            Outcome::Str(text) => assert_eq!(text, b"Polygon 1,0.500000,2.500000,1,0.125000,2; "),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The fixed-six rule's own edges, each a fact the pin's comment or the
    /// recording carries: the widening's seven-significant-digit trap, the
    /// ties rounding half to even on both runtimes, the signless zero the
    /// Halcyon rule keeps, the underflow to all zeros, the full expansion
    /// of the huge value, and the invariant's non-finite spellings.
    #[test]
    fn the_float_rule_holds_its_edges() {
        let cases: &[(f32, &str)] = &[
            (2147483520.0, "2147483520.000000"),
            (0.5, "0.500000"),
            (0.0078125, "0.007812"),
            (0.0234375, "0.023438"),
            (-0.0078125, "-0.007812"),
            (-0.0, "0.000000"),
            (0.0000004, "0.000000"),
            (-0.0000004, "0.000000"),
            // f32's nearest value to 1e20 is 100000002004087734272 exactly;
            // the pin prints that value's full expansion, not the literal's.
            (1e20, "100000002004087734272.000000"),
            (f32::INFINITY, "Infinity"),
            (f32::NEG_INFINITY, "-Infinity"),
            (f32::NAN, "NaN"),
        ];
        for (float, want) in cases {
            assert_eq!(&lsl_float_text(*float), want, "the float {float}");
        }
    }

    /// The pin's two refusals (13902): the empty string with no draw list
    /// and no keyword, for the mismatched lengths and for fewer than three
    /// points alike.
    #[test]
    fn the_polygon_refusals_answer_the_empty_string() {
        let two = [ListValue::Int(1), ListValue::Int(2)];
        let three = [ListValue::Int(1), ListValue::Int(2), ListValue::Int(3)];
        match os_draw_polygon(b"D ", &two, &three) {
            Outcome::Str(text) => assert!(text.is_empty(), "the mismatch answered {text:?}"),
            _ => panic!("the answer is not the text this body builds"),
        }
        match os_draw_filled_polygon(b"D ", &two, &two) {
            Outcome::Str(text) => assert!(text.is_empty(), "the short list answered {text:?}"),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The vector and the rotation elements render through the pin's own
    /// fixed-six wrappers (`Encoding.cs` 151-159): the negative zero's sign
    /// dropped and the huge value's full expansion riding the float rule
    /// inside each component.
    #[test]
    fn the_vector_and_rotation_elements_render_as_the_pin_does() {
        let x = [
            ListValue::Vector([1.0, 2.0, 3.0]),
            ListValue::Rotation([0.0, 0.0, 0.0, 1.0]),
            ListValue::Vector([-0.0, 0.5, 1e20]),
        ];
        let y = [
            ListValue::Int(0),
            ListValue::Vector([0.0, 0.0, -0.0]),
            ListValue::Int(2),
        ];
        match os_draw_polygon(b"", &x, &y) {
            Outcome::Str(text) => assert_eq!(
                text,
                b"Polygon <1.000000, 2.000000, 3.000000>,0,<0.000000, 0.000000, 0.000000, 1.000000>,<0.000000, 0.000000, 0.000000>,<0.000000, 0.500000, 100000002004087734272.000000>,2; "
            ),
            _ => panic!("the answer is not the text this body builds"),
        }
    }

    /// The two shapes this bridge refuses ride the throw, not a panic: the
    /// nested list and the null. The pin renders the nested list through
    /// `LSLList.ToString()` and stops the null with its own exception; the
    /// module doc and `docs/found/Q432d.md` name the split, and the shim
    /// raises the text alike (the AES entries' internal case).
    #[test]
    fn the_unsupported_element_throws() {
        let y = [ListValue::Int(1), ListValue::Int(2), ListValue::Int(3)];
        let nested = [
            ListValue::List(vec![ListValue::Int(1)]),
            ListValue::Int(2),
            ListValue::Int(3),
        ];
        match os_draw_polygon(b"", &nested, &y) {
            Outcome::Throw(text) => assert!(
                text.contains("nested list or a null"),
                "the throw text is {text:?}"
            ),
            _ => panic!("the answer is not the text this body builds"),
        }
        let x = [ListValue::Null, ListValue::Int(2), ListValue::Int(3)];
        match os_draw_polygon(b"", &x, &y) {
            Outcome::Throw(text) => assert!(
                text.contains("nested list or a null"),
                "the throw text is {text:?}"
            ),
            _ => panic!("the answer is not the text this body builds"),
        }
    }
}

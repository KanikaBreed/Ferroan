// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The extra parameters of a draw command.
//!
//! `VectorRenderModule.Draw` (294–429 at Pin10) walks a comma-separated string
//! of `name:value` pairs and sets the width, the height, the alpha, the
//! background colour and the draw-list delimiter from it. This is that walk.
//!
//! Four of its shapes are worth naming because they are not what a reader
//! expects, and the recording in
//! [fixtures/vector-render](../../../../fixtures/vector-render/README.md) holds
//! the pin's own answer for each:
//!
//! * `parseIntParam` answers `-1` both for text .NET refuses and for text that
//!   parses to `-1` itself, and every caller tests `temp != -1`. So `width:-1`
//!   leaves the width at its default instead of clamping it to 1, and
//!   `alpha:-1` leaves the alpha at 255.
//! * A pair with more than one colon has no value at all: 320–323 reads the
//!   second part only when the split yields exactly two, so `width:16:8`
//!   parses an empty string and leaves the width alone.
//! * The `default` arm (403–427) parses the *name*, not the value, so a bare
//!   integer sets both edges and is clamped to 128..1024 rather than to
//!   1..2048.
//! * `alpha:false` (381–383) sets the sentinel 256, which means "a bitmap
//!   without an alpha component", and 439–440 then takes the background's own
//!   alpha when that background is not opaque.

use ferroan_diag::{DRAW_PARAMS_BYTES, Kind, refuse};

use super::colour::SkColor;
use super::dotnet;
use super::named_colours;

/// The route name a parameter refusal readout carries.
const ROUTE: &str = "vector-render.draw-params";

/// The most bytes one extra-parameters string may hold
/// (`modules.draw-params-bytes`). The pin caps nothing here; the bound is
/// Ferroan's, and it runs before the string is walked or copied.
pub const PARAMS_BYTES: usize = 64 * 1024;

/// `width` and `height` start here (294–295).
pub const DEFAULT_EDGE: u32 = 256;

/// The lower edge `width` and `height` are clamped to (331–334, 349–352).
pub const MIN_EDGE: i32 = 1;

/// The upper edge they are clamped to (335–338, 353–356).
pub const MAX_EDGE: i32 = 2048;

/// The lower edge the legacy bare-integer form clamps to (420–421).
pub const LEGACY_MIN_EDGE: i32 = 128;

/// The upper edge it clamps to (417–418).
pub const LEGACY_MAX_EDGE: i32 = 1024;

/// `alpha` starts here (296).
pub const DEFAULT_ALPHA: u16 = 255;

/// The sentinel `alpha:false` sets (382): a bitmap without an alpha component,
/// whose clear is the background colour as it stands.
pub const ALPHA_NO_COMPONENT: u16 = 256;

/// `altDataDelim` starts here (298).
pub const DEFAULT_ALT_DATA_DELIM: char = ';';

/// What `Draw`'s parameter walk left behind: the size of the bitmap, the colour
/// it is cleared with, and the delimiter its draw list is split on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawParams {
    /// The clamped width, 1 through [`MAX_EDGE`].
    pub width: u32,
    /// The clamped height, 1 through [`MAX_EDGE`].
    pub height: u32,
    /// 0 through 255, or [`ALPHA_NO_COMPONENT`] when the parameter asked for a
    /// bitmap without an alpha component and the background is opaque.
    pub alpha: u16,
    /// The background colour, by hex or by name, defaulting to
    /// [`SkColor::WHITE`].
    pub bg_color: SkColor,
    /// The character a draw list is split into command lines on.
    pub alt_data_delim: char,
}

impl DrawParams {
    /// The colour `Draw` clears the bitmap with (439–453): the background as it
    /// stands when the alpha component was asked away and the background is
    /// opaque, and otherwise the background's three colour components under the
    /// parameter's alpha.
    #[must_use]
    pub fn clear_color(&self) -> SkColor {
        if self.alpha == ALPHA_NO_COMPONENT {
            self.bg_color
        } else {
            self.bg_color.with_alpha(self.alpha as u8)
        }
    }
}

/// Why a parameter string could not be walked.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParamError {
    /// The string is longer than [`PARAMS_BYTES`]. The pin walks any length;
    /// Ferroan refuses before it copies or splits, and reports
    /// `modules.draw-params-bytes`.
    #[error("the draw parameters are {observed} bytes, past the {configured} byte limit")]
    TooLong { configured: usize, observed: usize },
    /// `altdatadelim:` with no character after the colon (398). The pin reads
    /// `value.ToCharArray()[0]` and throws `IndexOutOfRangeException`, which
    /// leaves `Draw` and reaches its caller; Ferroan returns this instead of
    /// unwinding, and the draw list is not built.
    #[error("the altdatadelim parameter carries no character")]
    EmptyAltDataDelim,
}

/// The parameter walk of `Draw` (294–429) and of the alpha adjustment at
/// 439–440.
///
/// `extra` is the caller's string; nothing is copied from it before the length
/// bound runs.
pub fn parse(extra: &str) -> Result<DrawParams, ParamError> {
    if extra.len() > PARAMS_BYTES {
        refuse(
            DRAW_PARAMS_BYTES,
            Kind::Hard,
            PARAMS_BYTES as u64,
            extra.len() as u64,
            ROUTE,
        );
        return Err(ParamError::TooLong {
            configured: PARAMS_BYTES,
            observed: extra.len(),
        });
    }

    let mut width = DEFAULT_EDGE;
    let mut height = DEFAULT_EDGE;
    let mut alpha = DEFAULT_ALPHA;
    let mut bg_color = SkColor::WHITE;
    let mut alt_data_delim = DEFAULT_ALT_DATA_DELIM;

    // 303–304: trim, then lowercase, before anything is split.
    let text = dotnet::to_lower(dotnet::trim(extra));

    for pair in text.split(',') {
        let parts: Vec<&str> = pair.split(':').collect();
        // 315–323. `nvp[0] != null` is always true — `string.Split` never
        // yields a null element — so the name is the first part trimmed, and
        // the value is the second only when the pair holds exactly one colon.
        let name = dotnet::trim(parts[0]);
        let value = if parts.len() == 2 {
            dotnet::trim(parts[1])
        } else {
            ""
        };

        match name {
            "width" => {
                if let Some(temp) = dotnet::int_param(value) {
                    width = clamp_edge(temp);
                }
            }
            "height" => {
                if let Some(temp) = dotnet::int_param(value) {
                    height = clamp_edge(temp);
                }
            }
            "alpha" => {
                if let Some(temp) = dotnet::int_param(value) {
                    alpha = clamp_alpha(temp);
                } else if dotnet::to_lower(value) == "false" {
                    alpha = ALPHA_NO_COMPONENT;
                }
            }
            "bgcolor" | "bgcolour" => {
                bg_color = parse_color(value, SkColor::WHITE);
            }
            "altdatadelim" => {
                // 398. C# reads the first UTF-16 code unit, so a delimiter
                // outside the basic plane arrives as its high surrogate there
                // and as the whole character here. A script does not name one
                // and the recording does not exercise it; the choice is pinned
                // by `a_delimiter_outside_the_basic_plane_is_the_whole_character_here`
                // below rather than left to this comment.
                match value.chars().next() {
                    Some(first) => alt_data_delim = first,
                    None => return Err(ParamError::EmptyAltDataDelim),
                }
            }
            // 400–402: a blank pair does nothing and keeps the defaults.
            "" => {}
            // 403–427: the backwards-compatible forms.
            _ => {
                if name == "setalpha" {
                    alpha = 0;
                } else if let Some(temp) = dotnet::int_param(name) {
                    let legacy = clamp_legacy_edge(temp);
                    width = legacy;
                    height = legacy;
                }
            }
        }
    }

    // 439–440.
    if alpha == ALPHA_NO_COMPONENT && bg_color.alpha() != 255 {
        alpha = u16::from(bg_color.alpha());
    }

    Ok(DrawParams {
        width,
        height,
        alpha,
        bg_color,
        alt_data_delim,
    })
}

/// 331–338 and 349–356: the same clamp for both edges. The third arm is only
/// reached with `temp` already inside 1..=`MAX_EDGE`, so the cast is exact.
fn clamp_edge(temp: i32) -> u32 {
    if temp < MIN_EDGE {
        MIN_EDGE as u32
    } else if temp > MAX_EDGE {
        MAX_EDGE as u32
    } else {
        temp as u32
    }
}

/// 417–421: the legacy bare-integer clamp, which is 128..1024 and not
/// 1..2048. Its third arm is only reached inside that range.
fn clamp_legacy_edge(temp: i32) -> u32 {
    if temp > LEGACY_MAX_EDGE {
        LEGACY_MAX_EDGE as u32
    } else if temp < LEGACY_MIN_EDGE {
        LEGACY_MIN_EDGE as u32
    } else {
        temp as u32
    }
}

/// 367–378: the alpha clamp. Its third arm is only reached inside 0..=255.
fn clamp_alpha(temp: i32) -> u16 {
    if temp < 0 {
        0
    } else if temp > 255 {
        255
    } else {
        temp as u16
    }
}

/// `ParseColor` (190–203): hex first, then the name table ignoring case, then
/// the caller's default.
///
/// `pub(super)` so the recording test can compare it with the pin's own answers
/// for both defaults the module passes: `SKColors.White` at 394 and
/// `SKColors.Black` at 914.
pub(super) fn parse_color(value: &str, default: SkColor) -> SkColor {
    if let Some(hex) = dotnet::try_parse_hex_i32(value) {
        return SkColor(hex as u32);
    }
    named_colours::lookup(dotnet::trim(value)).unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_pins_field_initialisers() {
        let params = parse("").expect("an empty parameter string walks");
        assert_eq!(params.width, 256);
        assert_eq!(params.height, 256);
        assert_eq!(params.alpha, 255);
        assert_eq!(params.bg_color, SkColor::WHITE);
        assert_eq!(params.alt_data_delim, ';');
        assert_eq!(params.clear_color(), SkColor::WHITE);
    }

    #[test]
    fn the_edges_clamp_at_one_and_at_two_thousand_and_forty_eight() {
        assert_eq!(parse("width:1").unwrap().width, 1);
        assert_eq!(parse("width:0").unwrap().width, 1);
        assert_eq!(parse("width:-5").unwrap().width, 1);
        assert_eq!(parse("width:2048").unwrap().width, 2048);
        assert_eq!(parse("width:5000").unwrap().width, 2048);
        assert_eq!(parse("height:1").unwrap().height, 1);
        assert_eq!(parse("height:99999").unwrap().height, 2048);
        // -1 is the sentinel, not a value, so neither edge moves.
        assert_eq!(parse("width:-1").unwrap().width, 256);
        assert_eq!(parse("height:-1").unwrap().height, 256);
    }

    #[test]
    fn a_pair_with_two_colons_has_no_value() {
        assert_eq!(parse("width:16:8").unwrap().width, 256);
        assert_eq!(parse("width:16:8,height:12").unwrap().height, 12);
    }

    #[test]
    fn the_legacy_form_sets_both_edges_and_uses_the_other_clamp() {
        assert_eq!(parse("512").unwrap().width, 512);
        assert_eq!(parse("512").unwrap().height, 512);
        assert_eq!(parse("50").unwrap().width, 128);
        assert_eq!(parse("5000").unwrap().width, 1024);
        assert_eq!(parse("128").unwrap().width, 128);
        assert_eq!(parse("1024").unwrap().width, 1024);
        assert_eq!(parse("0").unwrap().width, 128);
        // A pair that sets the legacy form and then a named one keeps both.
        assert_eq!(parse("512,width:16").unwrap().width, 16);
        assert_eq!(parse("width:16,512").unwrap().width, 512);
    }

    #[test]
    fn the_alpha_clamp_and_the_no_component_form() {
        assert_eq!(parse("alpha:128").unwrap().alpha, 128);
        assert_eq!(parse("alpha:0").unwrap().alpha, 0);
        assert_eq!(parse("alpha:-5").unwrap().alpha, 0);
        assert_eq!(parse("alpha:300").unwrap().alpha, 255);
        assert_eq!(parse("alpha:abc").unwrap().alpha, 255);
        assert_eq!(parse("alpha:-1").unwrap().alpha, 255);
        assert_eq!(parse("alpha:false").unwrap().alpha, ALPHA_NO_COMPONENT);
        assert_eq!(parse("alpha:FALSE").unwrap().alpha, ALPHA_NO_COMPONENT);
        // 439–440: the sentinel yields to a non-opaque background.
        let translucent = parse("alpha:false,bgcolor:80FF0000").unwrap();
        assert_eq!(translucent.alpha, 128);
        assert_eq!(translucent.bg_color, SkColor(0x80FF0000));
        let opaque = parse("alpha:false,bgcolor:FFFF0000").unwrap();
        assert_eq!(opaque.alpha, ALPHA_NO_COMPONENT);
        assert_eq!(opaque.clear_color(), SkColor(0xFFFF0000));
    }

    #[test]
    fn setalpha_makes_the_background_transparent() {
        let params = parse("setalpha").unwrap();
        assert_eq!(params.alpha, 0);
        assert_eq!(params.clear_color(), SkColor::from_rgba(0, 255, 255, 255));
    }

    #[test]
    fn the_background_reads_hex_and_names_and_falls_back_to_white() {
        // The hex form carries no alpha, so 390's `new SKColor((uint)hex)`
        // leaves it transparent; 451 then rebuilds it under the parameter's
        // alpha, which is 255 by default, so the clear is opaque red.
        assert_eq!(
            parse("bgcolor:FF0000").unwrap().bg_color,
            SkColor(0x00FF0000)
        );
        assert_eq!(
            parse("bgcolor:FF0000").unwrap().clear_color(),
            SkColor::from_rgba(255, 255, 0, 0)
        );
        assert_eq!(
            parse("bgcolor:FFFF0000").unwrap().bg_color,
            SkColor(0xFFFF0000)
        );
        assert_eq!(parse("bgcolor:red").unwrap().bg_color, SkColor(0xFFFF0000));
        assert_eq!(parse("bgcolor:RED").unwrap().bg_color, SkColor(0xFFFF0000));
        assert_eq!(
            parse("bgcolour:blue").unwrap().bg_color,
            SkColor(0xFF0000FF)
        );
        assert_eq!(parse("bgcolor:notacolor").unwrap().bg_color, SkColor::WHITE);
        assert_eq!(parse("bgcolor:").unwrap().bg_color, SkColor::WHITE);
    }

    #[test]
    fn the_delimiter_is_taken_and_an_empty_one_is_refused() {
        assert_eq!(parse("altdatadelim:|").unwrap().alt_data_delim, '|');
        assert_eq!(parse("ALTDATADELIM:|").unwrap().alt_data_delim, '|');
        assert_eq!(parse("").unwrap().alt_data_delim, ';');
        assert_eq!(parse("altdatadelim:"), Err(ParamError::EmptyAltDataDelim));
        // The outer trim at 303 removes the trailing space, so this pair has an
        // empty value and the pin throws on it too.
        assert_eq!(parse("altdatadelim: "), Err(ParamError::EmptyAltDataDelim));
    }

    /// 398 reads `value.ToCharArray()[0]`, the first UTF-16 code unit, and a
    /// delimiter outside the basic plane arrives there as a lone high surrogate
    /// that this crate's `char` cannot hold, so the two sides cannot agree on
    /// such a delimiter however the walk is written. Ferroan keeps the whole
    /// character. The divergence can reach nothing yet: the pin's only use of
    /// the delimiter is 454, passing it to `GDIDraw`, which is unported, and no
    /// recorded case names one. This test is the one that has to change with
    /// that loop, and the comment at the 398 arm is the record of why.
    #[test]
    fn a_delimiter_outside_the_basic_plane_is_the_whole_character_here() {
        let parsed = parse("altdatadelim:\u{1F600}").expect("the walk answers");
        assert_eq!(
            parsed.alt_data_delim, '\u{1F600}',
            "the walk keeps the whole character where the pin keeps a code unit"
        );
        // The unit the pin reads is the first of that pair, and it is not a
        // Rust `char`, which is what the field is.
        assert_eq!(
            "\u{1F600}".encode_utf16().next(),
            Some(0xD83Du16),
            "the unit the pin reads is not the character this field holds"
        );
    }

    #[test]
    fn case_and_whitespace_around_the_pairs_do_not_matter() {
        assert_eq!(parse("WIDTH:16").unwrap().width, 16);
        assert_eq!(parse("  width:16 , height:12  ").unwrap().width, 16);
        assert_eq!(parse("  width:16 , height:12  ").unwrap().height, 12);
        assert_eq!(parse(",,",).unwrap().height, 256);
        assert_eq!(parse("foo:bar").unwrap().width, 256);
        assert_eq!(parse(":16").unwrap().width, 256);
        assert_eq!(parse("setalpha").unwrap().alpha, 0);
        assert_eq!(parse("SETALPHA").unwrap().alpha, 0);
    }

    #[test]
    fn a_long_parameter_string_is_refused_before_it_is_walked() {
        let long = "width:16,".repeat(PARAMS_BYTES);
        assert!(long.len() > PARAMS_BYTES);
        assert_eq!(
            parse(&long),
            Err(ParamError::TooLong {
                configured: PARAMS_BYTES,
                observed: long.len(),
            })
        );
        // Seven bytes under the bound still walks, so the bound is the length
        // and not the content.
        let at_bound = "width:16,".repeat(PARAMS_BYTES / 9);
        assert_eq!(at_bound.len(), PARAMS_BYTES - 7);
        assert!(parse(&at_bound).is_ok());
    }
}

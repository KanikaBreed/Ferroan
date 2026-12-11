// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The .NET text rules `Draw`'s parameter walk reaches.
//!
//! `VectorRenderModule.Draw` (294–429 at Pin10) trims with `string.Trim`,
//! lowercases with `string.ToLower`, reads its integers with
//! `Convert.ToInt32` inside a `try`, and reads its colours with
//! `Int32.TryParse(value, NumberStyles.HexNumber, CultureInfo.InvariantCulture)`.
//! Rust's defaults differ from each of those four, so the rules are spelled out
//! here rather than approximated:
//!
//! * `string.Trim` with no argument trims `Char.IsWhiteSpace`, which is Unicode's
//!   White_Space property: U+0009–U+000D, U+0020, U+0085, U+00A0, U+1680,
//!   U+2000–U+200A, U+2028, U+2029, U+202F, U+205F and U+3000. It is written out
//!   rather than left to `char::is_whitespace`, which counts the same set, so
//!   that what this crate relies on is visible; the two agree. **U+FEFF and
//!   U+200B are not in it**, and the pin's own answers are what settles that: a
//!   pair spelled with a leading or trailing U+FEFF or U+200B answers the 256
//!   default from the compiled `ConvertData`, because the pair no longer starts
//!   with `width`, while the same pair with U+0085 answers 16; and `ParseColor`'s
//!   name path at 199 answers the default for U+FEFF and U+200B around `red` and
//!   Red for U+0085 and U+3000. The set is *wider* than the whitespace the
//!   integer parsers below allow, and the two are kept apart: a value the walk's
//!   `Trim` leaves stripped can still be one `Convert.ToInt32` refuses.
//! * `Convert.ToInt32(string)` throws `FormatException` for text that is not
//!   sign and digits, and `OverflowException` past the range. The edges .NET 10
//!   allows are the ones `crates/ferroan-services/src/dotnet.rs` probed on the
//!   runtime the pin ships: U+0009–U+000D and U+0020 as whitespace, trailing
//!   NULs only after that whitespace, and no group separators. The same rules
//!   are restated here because this crate does not depend on that one; the
//!   fixture in [fixtures/vector-render](../../../../fixtures/vector-render/README.md)
//!   records the pin's own answers for both, through the reflected
//!   `parseIntParam`, so neither copy is taken on trust.
//! * `Int32.TryParse` with `NumberStyles.HexNumber` reads hex digits only.
//! * `string.ToLower` is the current culture's, and the recording names the
//!   culture it ran under: the empty name, which is `CultureInfo.InvariantCulture`,
//!   because the build host has no culture configured. For the ASCII names and
//!   values a draw list carries and for the Latin-1 letters that is the simple
//!   lowercase this uses, and the recording holds the pin's answer for all of
//!   them. [D184](../../../../docs/DECISIONS.md) records the one code point where
//!   the two rules part company: U+0130, which .NET leaves alone under the
//!   invariant culture and folds to `i` under en-US, and which Rust expands to
//!   two code points under every culture.

/// `Char.IsWhiteSpace`: Unicode's White_Space property, and nothing added to it.
///
/// U+FEFF and U+200B are deliberately absent. This set carried U+FEFF on a
/// reading of the function rather than a measurement, and the pin disproves it:
/// `ConvertData` answers the 256 default for a pair spelled with a U+FEFF or a
/// U+200B on either edge and 16 for one with U+0085, and `ParseColor` answers the
/// default for `red` carrying either. `crates/ferroan-services/src/dotnet.rs`
/// 114-118 states the opposite about `char::is_whitespace`; that comment is wrong
/// about Rust's function as well, and `docs/found/Q602.md` records it.
fn is_dotnet_whitespace(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n'
            | '\u{0b}'
            | '\u{0c}'
            | '\r'
            | ' '
            | '\u{85}'
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

/// `string.Trim()` with no argument.
pub fn trim(raw: &str) -> &str {
    raw.trim_matches(is_dotnet_whitespace)
}

/// `string.ToLower()` under the culture the recording names.
///
/// **Rust's lowercase is not the simple Unicode mapping, and this is not a
/// culture-independent restatement of .NET's.** `str::to_lowercase` applies the
/// full special casing, so U+0130 becomes U+0069 U+0307 — nine code points where
/// .NET's `TextInfo.ToLower` gives eight under every culture it was measured
/// under — and `char::to_lowercase` does the same per character. What the two
/// agree on is the observable. The recording runs under the invariant culture,
/// whose `ToLower` leaves U+0130 alone, and a name carrying it goes unmatched on
/// this side either way, so `WİDTH:16` answers the 256 default on each and
/// `every_recorded_parameter_string_walks_what_the_pin_walked` compares them.
/// Under en-US .NET folds it to `i` and would honour the name; that divergence
/// is [D184](../../../../docs/DECISIONS.md) and is not reproduced here.
pub fn to_lower(raw: &str) -> String {
    raw.to_lowercase()
}

/// `Convert.ToInt32(string)`. `Err(Format)` is .NET's `FormatException` and
/// `Err(Overflow)` its `OverflowException`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertError {
    Format,
    Overflow,
}

pub fn convert_i32(raw: &str) -> Result<i32, ConvertError> {
    let text = strip_integer_edges(raw);
    if !looks_like_integer(text) {
        return Err(ConvertError::Format);
    }
    text.parse::<i32>().map_err(|_| ConvertError::Overflow)
}

/// The whitespace .NET 10's *integer* parsers allow: U+0009 through U+000D and
/// U+0020, and nothing else. This is not [`is_dotnet_whitespace`], which is
/// `Char.IsWhiteSpace` and is the right set for `string.Trim`: `Convert.ToInt32`
/// and `Int32.TryParse` refuse U+0085, U+00A0 and the rest, so `"\u{a0}7"` is a
/// `FormatException` there and `7` after a `Trim`. `crates/ferroan-services/src/
/// dotnet.rs` probed both sets on the runtime the pin ships; the restatement
/// here has to carry the same line between them.
fn is_dotnet_integer_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ')
}

/// The edges .NET 10's integer parsers strip and no others: leading whitespace,
/// then trailing NULs, then trailing whitespace again. A NUL is accepted only
/// at the end and only after that whitespace.
fn strip_integer_edges(raw: &str) -> &str {
    let head = raw.trim_start_matches(is_dotnet_integer_ws);
    head.trim_end_matches('\0')
        .trim_end_matches(is_dotnet_integer_ws)
}

/// A string of ASCII digits with an optional sign, which is what .NET accepts
/// before it can report an overflow rather than a format error.
fn looks_like_integer(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// `parseIntParam` (491–506): `Convert.ToInt32` inside a `try`, and `-1` for
/// every exception it catches.
///
/// The `-1` is a sentinel and not a value, so `None` covers both routes to it:
/// text .NET refuses, and text that parses to `-1` itself. The callers at
/// 328–343, 346–361, 364–379 and 414–425 all test `temp != -1`, so
/// `width:-1` leaves the width at its default rather than clamping it to 1,
/// and `alpha:-1` leaves the alpha at 255.
pub fn int_param(raw: &str) -> Option<i32> {
    match convert_i32(raw) {
        Ok(value) if value != -1 => Some(value),
        _ => None,
    }
}

/// `Int32.TryParse(value, NumberStyles.HexNumber, CultureInfo.InvariantCulture,
/// out hex)`, the form `Draw`'s `bgcolor` branch (388) and `ParseColor` (193)
/// use.
///
/// `NumberStyles.HexNumber` is leading and trailing whitespace plus hex
/// specifier: no sign, no `0x` prefix and no separator. The digits accumulate
/// as an unsigned 32-bit value and are then read as the signed integer
/// `new SKColor((uint)hex)` casts back, so `"FFFFFFFF"` is `-1` and
/// `"80000000"` is `-2147483648`, while a ninth digit overflows and answers
/// false.
pub fn try_parse_hex_i32(raw: &str) -> Option<i32> {
    // `NumberStyles.HexNumber` is `AllowLeadingWhite | AllowTrailingWhite |
    // AllowHexSpecifier`. The recording settles the one edge that is not
    // whitespace: `ParseColor("ff\0", White)` answers `0x000000FF`, so the
    // trailing NUL the integer parsers strip is stripped here too and the same
    // [`strip_integer_edges`] runs. A leading NUL is not stripped by either.
    let text = strip_integer_edges(raw);
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    // The digits accumulate as an unsigned 32-bit value and `new SKColor((uint)
    // hex)` reads it back, so "FFFFFFFF" is -1 and "80000000" is i32::MIN.
    // Leading zeros do not count against the width, and a value past 32 bits
    // is refused rather than wrapped.
    let mut value: u64 = 0;
    for b in text.bytes() {
        let digit = if b.is_ascii_digit() {
            u64::from(b - b'0')
        } else {
            u64::from(b.to_ascii_lowercase() - b'a' + 10)
        };
        value = value * 16 + digit;
        if value > u64::from(u32::MAX) {
            return None;
        }
    }
    Some(value as u32 as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The first five are Unicode's White_Space property and the last three are
    /// the format characters that are not. Each of the six the pin answers for:
    /// `ConvertData` returns the clamped size for a pair carrying U+0085, U+00A0
    /// or U+2007 and the 256 default for one carrying U+FEFF or U+200B, and
    /// `ParseColor` returns Red for `red` carrying U+0085 or U+3000 and the
    /// default for either format character.
    #[test]
    fn trim_counts_the_dotnet_whitespace_set_and_nothing_else() {
        assert_eq!(trim("  width:16  "), "width:16");
        assert_eq!(trim("\u{0085}width\u{0085}"), "width");
        assert_eq!(trim("\u{00a0}7\u{00a0}"), "7");
        assert_eq!(trim("\u{2007}7"), "7");
        assert_eq!(trim("\u{3000}7"), "7");
        assert_eq!(trim("\u{feff}width\u{feff}"), "\u{feff}width\u{feff}");
        assert_eq!(trim("\u{200b}7"), "\u{200b}7");
        assert_eq!(trim(""), "");
    }

    #[test]
    fn the_integer_rules_are_the_ones_net_answers() {
        assert_eq!(convert_i32("256"), Ok(256));
        assert_eq!(convert_i32("+7"), Ok(7));
        assert_eq!(convert_i32("-0"), Ok(0));
        assert_eq!(convert_i32(" 7 "), Ok(7));
        assert_eq!(convert_i32("7\u{0}"), Ok(7));
        assert_eq!(convert_i32("7\u{0} "), Err(ConvertError::Format));
        assert_eq!(convert_i32("\u{0}7"), Err(ConvertError::Format));
        assert_eq!(convert_i32(""), Err(ConvertError::Format));
        assert_eq!(convert_i32("abc"), Err(ConvertError::Format));
        assert_eq!(convert_i32("1,024"), Err(ConvertError::Format));
        assert_eq!(convert_i32("1.5"), Err(ConvertError::Format));
        assert_eq!(convert_i32("0x10"), Err(ConvertError::Format));
        assert_eq!(convert_i32("2147483648"), Err(ConvertError::Overflow));
        assert_eq!(convert_i32("-2147483649"), Err(ConvertError::Overflow));
    }

    /// The two whitespace sets are not the same set, and the integer parsers are
    /// the narrow one. A `Trim` removes U+00A0 and `Convert.ToInt32` refuses it,
    /// so a parameter value that survives the walk's trim can still be refused
    /// here; the six below are the ones a reader is most likely to reach for.
    #[test]
    fn the_integer_parsers_refuse_the_whitespace_a_trim_removes() {
        // The narrow set, which both parsers do allow.
        assert_eq!(convert_i32("\u{0b}7"), Ok(7));
        assert_eq!(convert_i32("\u{0c}7"), Ok(7));
        // `Char.IsWhiteSpace` but not an integer parser's whitespace.
        assert_eq!(convert_i32("\u{a0}7"), Err(ConvertError::Format));
        assert_eq!(convert_i32("7\u{a0}"), Err(ConvertError::Format));
        assert_eq!(convert_i32("\u{85}7"), Err(ConvertError::Format));
        assert_eq!(convert_i32("\u{2007}7"), Err(ConvertError::Format));
        assert_eq!(convert_i32("\u{2028}7"), Err(ConvertError::Format));
        assert_eq!(convert_i32("\u{3000}7"), Err(ConvertError::Format));
        assert_eq!(convert_i32("\u{feff}7"), Err(ConvertError::Format));
        // The same edge on the hex route, which uses the same `NumberStyles`
        // whitespace.
        assert_eq!(try_parse_hex_i32("\u{a0}ff"), None);
        assert_eq!(try_parse_hex_i32("ff\u{85}"), None);
        assert_eq!(try_parse_hex_i32("\u{0b}ff"), Some(255));
        // And the trim the walk does is still the wide one, so the two really do
        // differ on the same character rather than one of them being unused.
        assert_eq!(trim("\u{a0}7\u{a0}"), "7");
    }

    #[test]
    fn the_sentinel_covers_both_routes_to_minus_one() {
        assert_eq!(int_param("-1"), None);
        assert_eq!(int_param("abc"), None);
        assert_eq!(int_param(""), None);
        assert_eq!(int_param("2147483648"), None);
        assert_eq!(int_param("512"), Some(512));
        assert_eq!(int_param("0"), Some(0));
    }

    #[test]
    fn the_hex_rule_wraps_at_thirty_two_bits_and_refuses_a_sign() {
        assert_eq!(try_parse_hex_i32("FF0000"), Some(0x00FF0000));
        assert_eq!(try_parse_hex_i32("ffffffff"), Some(-1));
        assert_eq!(try_parse_hex_i32("80000000"), Some(i32::MIN));
        assert_eq!(try_parse_hex_i32("  ff  "), Some(255));
        assert_eq!(try_parse_hex_i32("ff\0"), Some(255));
        assert_eq!(try_parse_hex_i32("00000000ff"), Some(255));
        assert_eq!(try_parse_hex_i32("\0ff"), None);
        assert_eq!(try_parse_hex_i32("FFFFFFFFF"), None);
        assert_eq!(try_parse_hex_i32("100000000"), None);
        assert_eq!(try_parse_hex_i32("-FF"), None);
        assert_eq!(try_parse_hex_i32("+FF"), None);
        assert_eq!(try_parse_hex_i32("0x10"), None);
        assert_eq!(try_parse_hex_i32(""), None);
        assert_eq!(try_parse_hex_i32("g"), None);
    }
}

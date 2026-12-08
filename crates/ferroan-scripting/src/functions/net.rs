// From HalcyonGrid/phlox (Source/Halcyon.Phlox/Util/Encoding.cs, commit e805a56).
// Licence: Apache License 2.0, see ThirdPartyLicenses/Phlox.txt and licenses/Phlox.txt.
// Modified 2026 by Legion Builds.
//
// Source/InWorldz.Phlox/Util/LslConvert.cs 1-6 carries (c) 2026 Legion Builds
// under the Mozilla Public License, v. 2.0 (licenses/MPL-2.0.txt in the pin);
// the port keeps its notice:
//
// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
//
// Ported to Rust for Ferroan from
//   Source/InWorldz.Phlox/Util/Encoding.cs 45-83 (CastToInt), 128-138 (Fixed)
//   Source/InWorldz.Phlox/Util/LslConvert.cs 20-28 (FloatToInteger)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The .NET 10 rules below the ported code — the culture-aware IndexOf, the
// float and int parse grammars — were probed against that pin's runtime and
// are behaviour, not copied code; docs/found/Q362.md records the probes.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The .NET rules [`super::iw_parse_string2_list`] leans on: the
//! culture-aware `string.IndexOf` the delimiter search makes
//! (`LSLSystemAPI.cs` 16530), the `F6` text `llList2String` and the element
//! display read (`Encoding.Fixed`), the `int.TryParse` and `float.TryParse`
//! inside `AutoCastString`, the regex `Encoding.CastToInt` reads through, and
//! `LslConvert.FloatToInteger` under `GetLSLIntegerItem`.
//!
//! Every rule here was probed against .NET 10 with the invariant culture the
//! pin's harness sets (`.scratch/probe`, `.scratch/probe2`, results in
//! docs/found/Q362.md). The harness culture is the reason [`try_parse_float`]
//! accepts the words "nan" and "infinity": the same call under en-US rejects
//! "Infinity" (probe1), and `AutoCastString` runs under the current culture.

use std::cmp::Ordering;

/// The completely ignorable characters of the culture-aware `IndexOf`, probed
/// at Q362 (probe2, probe3): each code point below was placed between "a" and
/// "b" and `"a{c}b".IndexOf("ab")` answered 0, so the pin's .NET 10 skips it
/// on both sides of the comparison. The probe also answers -1 (not skipped)
/// for U+0009, U+0020, U+08E3, U+101FD, U+1D164, U+2065, U+E0000 and U+E0002,
/// which is why the tag block is not one range here. Code points the probe
/// did not reach default to not ignorable; docs/found/Q362.md records the
/// open question.
const IGNORABLE: &[(u32, u32)] = &[
    (0x00AD, 0x00AD),
    (0x034F, 0x034F),
    (0x0600, 0x0605),
    (0x061C, 0x061C),
    (0x06DD, 0x06DD),
    (0x070F, 0x070F),
    (0x0890, 0x0891),
    (0x08E1, 0x08E2),
    (0x17B4, 0x17B5),
    (0x180B, 0x180E),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x2064),
    (0x2066, 0x206B),
    (0x206F, 0x206F),
    (0xFE00, 0xFE01),
    (0xFEFF, 0xFEFF),
    (0x110BD, 0x110BD),
    (0x110CD, 0x110CD),
    (0x1BCA0, 0x1BCA0),
    (0x1BCA3, 0x1BCA3),
    (0x1D16D, 0x1D16D),
    (0x1D173, 0x1D173),
    (0xE0001, 0xE0001),
    (0xE0020, 0xE0020),
    (0xE0040, 0xE0040),
    (0xE007F, 0xE007F),
];

fn is_ignorable(c: char) -> bool {
    let u = c as u32;
    // The predicate compares the element with the target: a range below u is
    // Less, a range above u is Greater.
    IGNORABLE
        .binary_search_by(|&(lo, hi)| {
            if hi < u {
                Ordering::Less
            } else if lo > u {
                Ordering::Greater
            } else {
                Ordering::Equal
            }
        })
        .is_ok()
}

/// The culture-aware `string.IndexOf(ds)` the delimiter search makes
/// (`LSLSystemAPI.cs` 16530), as the pin's .NET 10 answers it: a completely
/// ignorable character (the probed set) is skipped on either side, a match
/// starts at a non-ignorable source character, and an all-ignorable `ds`
/// matches vacuously at the first non-ignorable source position (probe2:
/// `"axb".IndexOf("\u{200B}")` is 0). The search is case-sensitive (probe1).
///
/// The C# call indexes UTF-16 code units; this walks `char`s, which is one
/// unit per character below the astral planes and two above them. Every case
/// the recording carries is below the planes; docs/found/Q362.md records the
/// difference. An empty `source` answers `Some(0)` for an all-ignorable `ds`
/// and `None` otherwise, as C# answers 0 and -1 (the review probe); the walk
/// reaches that call only mid-walk, when a previous delimiter consumed the
/// source (16456 returns before an empty entry source), and the vacuous
/// match then walks into the out-of-range Substring the walk surfaces as
/// [`super::IwParseError::SubstringOutOfRange`].
pub fn culture_index_of(source: &[char], ds: &[char]) -> Option<usize> {
    if source.is_empty() {
        // C# answers 0 for an all-ignorable ds on an empty source and -1 for
        // any ds with a character it does not skip (probe). An empty ds never
        // reaches this call (16529 skips it), and "" would answer 0 there too.
        return ds.iter().all(|c| is_ignorable(*c)).then_some(0);
    }
    for (start, &c) in source.iter().enumerate() {
        if is_ignorable(c) {
            continue;
        }
        let mut j = 0;
        let mut k = start;
        let mut matched = true;
        while j < ds.len() {
            if is_ignorable(ds[j]) {
                j += 1;
                continue;
            }
            if k >= source.len() {
                matched = false;
                break;
            }
            if is_ignorable(source[k]) {
                k += 1;
                continue;
            }
            if source[k] != ds[j] {
                matched = false;
                break;
            }
            j += 1;
            k += 1;
        }
        if matched {
            return Some(start);
        }
    }
    None
}

/// `Encoding.Fixed(f, "F6")` (128-138) and its callers
/// `FloatToStringWith6FractionalDigits` (162), `Vector3ToStringWith6FractionalDigits`
/// (151) and `QuaternionToStringWith6FractionalDigits` (156) use for one
/// component: the value widened to double, `F6`, then a leading '-' dropped
/// when the text holds no non-zero digit ('1'..'9', 'I', 'N'), Halcyon's -0
/// rule. The invariant culture writes "NaN", "Infinity" and "-Infinity".
/// Rust's `{:.6}` rounds the same way, ties to even included (probe1:
/// 0.0078125 -> "0.007812", 123456.7890625 -> "123456.789062").
///
/// Test-gated for now: the recording comparison renders elements with it,
/// and the engine row that wires `llList2String` lifts the gate.
#[cfg(test)]
pub fn fixed_six(f: f32) -> String {
    let d = f64::from(f);
    let s = if d.is_nan() {
        "NaN".to_string()
    } else if d.is_infinite() {
        if d > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
    } else {
        format!("{d:.6}")
    };
    if s.len() > 1
        && s.starts_with('-')
        && !s
            .chars()
            .any(|c| (c.is_ascii_digit() && c != '0') || c == 'I' || c == 'N')
    {
        s[1..].to_string()
    } else {
        s
    }
}

/// `int.TryParse(text, out i)` as `AutoCastString` 16603 calls it:
/// NumberStyles.Integer under the current culture. Unicode whitespace trims
/// at both ends, one leading sign, then ASCII digits only — the probe rejects
/// U+0663 digits and full-width digits — and the value must fit `i32`, where
/// the magnitude 2147483648 counts only under a sign (probe1: "2147483648"
/// false, "-2147483648" true, "-2147483649" false).
pub fn try_parse_integer(text: &str) -> Option<i32> {
    let t = text.trim();
    let bytes = t.as_bytes();
    let mut i = 0;
    let mut neg = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        neg = bytes[i] == b'-';
        i += 1;
    }
    let digits = &bytes[i..];
    if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // Leading zeros carry no value, so the significant length decides the
    // overflow before any accumulation.
    let mut start = 0;
    while start + 1 < digits.len() && digits[start] == b'0' {
        start += 1;
    }
    let significant = &digits[start..];
    if significant.len() > 10 {
        return None;
    }
    let mut value: i64 = 0;
    for &b in significant {
        value = value * 10 + i64::from(b - b'0');
    }
    if neg {
        // The magnitude 2147483648 is the one value whose negation does not
        // fit the positive side, so it takes i32::MIN directly.
        match value {
            v if v > 2147483648 => None,
            2147483648 => Some(i32::MIN),
            v => Some(-(v as i32)),
        }
    } else if value <= 2147483647 {
        Some(value as i32)
    } else {
        None
    }
}

/// `float.TryParse(text, out f)` as `AutoCastString` 16602 calls it, under
/// the invariant culture the pin's harness sets: the default styles (Float
/// and AllowThousands), so the integer part may carry ',' grouping that is
/// ignored without validation (probe2: "1,234.5" 1234.5, "1,,2" 12, "1," 1,
/// ",1" false), one fractional part of digits only (probe2: "1.234,56e7"
/// false), an optional exponent with at least one digit (probe1: "1e" false),
/// at least one digit overall, and the words "nan" and "infinity"
/// case-insensitively with an optional sign (probe1/probe2: "NaN" true,
/// "inf" false, "+Infinity" true; en-US rejects "Infinity", which is why this
/// is the invariant shape). An overflow answers the infinity (probe1: "1e39"
/// Infinity), as Rust's parse does too.
///
/// The trim is Rust's Unicode whitespace where .NET trims its own; the probe
/// agrees on the characters it carries ("\t5" 5, " 5.5 " 5.5).
pub fn try_parse_float(text: &str) -> Option<f32> {
    parse_float(text, true, true)
}

/// The component parse the OpenMetaverse `TryParse` walkers make
/// (`Vector3.cs` 956 and friends, `Quaternion.cs` 1225 and friends):
/// NumberStyles.Float under `Utils.EnUsCulture`, so no grouping and no words
/// — the probe shows en-US rejecting "Infinity" even under the default
/// styles, and the component path was not probed for words; a word component
/// is outside the recording and documented in docs/found/Q362.md.
pub fn try_parse_float_component(text: &str) -> Option<f32> {
    parse_float(text, false, false)
}

fn parse_float(text: &str, allow_thousands: bool, words: bool) -> Option<f32> {
    let t = text.trim();
    let bytes = t.as_bytes();
    let mut i = 0;
    let mut neg = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        neg = bytes[i] == b'-';
        i += 1;
    }
    let rest = &t[i..];
    let rb = rest.as_bytes();
    if words {
        let lower = rest.to_ascii_lowercase();
        if lower == "nan" {
            return Some(f32::NAN);
        }
        if lower == "infinity" {
            return Some(if neg {
                f32::NEG_INFINITY
            } else {
                f32::INFINITY
            });
        }
    }
    if rb.is_empty() {
        return None;
    }
    let mut j = 0;
    if rb[0] == b'.' {
        j += 1;
        let frac = j;
        while j < rb.len() && rb[j].is_ascii_digit() {
            j += 1;
        }
        if j == frac {
            return None;
        }
    } else {
        if !rb[0].is_ascii_digit() {
            return None;
        }
        j += 1;
        while j < rb.len() && (rb[j].is_ascii_digit() || (allow_thousands && rb[j] == b',')) {
            j += 1;
        }
        if j < rb.len() && rb[j] == b'.' {
            j += 1;
            while j < rb.len() && rb[j].is_ascii_digit() {
                j += 1;
            }
        }
    }
    if j < rb.len() && (rb[j] == b'e' || rb[j] == b'E') {
        j += 1;
        if j < rb.len() && (rb[j] == b'+' || rb[j] == b'-') {
            j += 1;
        }
        let exp = j;
        while j < rb.len() && rb[j].is_ascii_digit() {
            j += 1;
        }
        if j == exp {
            return None;
        }
    }
    if j != rb.len() {
        return None;
    }
    // The grouping commas carry no value; the rest goes to Rust's correctly
    // rounded f32 parse, which answers the same infinity on overflow.
    let mut norm = String::with_capacity(rest.len() + 1);
    if neg {
        norm.push('-');
    }
    for &b in &rb[..j] {
        if b != b',' {
            norm.push(b as char);
        }
    }
    if norm.ends_with('.') {
        norm.push('0');
    }
    norm.parse::<f32>().ok()
}

/// What `int.Parse` answered: the value, the overflow the C# catches into -1,
/// or the format the C# does not catch (Encoding.cs 45-83 catches only
/// `OverflowException`).
enum Parsed {
    Value(i32),
    Overflow,
    Format,
}

/// `Encoding.CastToInt` (45-83): strip one leading '+', then the regex
/// `(^[ ]*0[xX][0-9A-Fa-f][0-9A-Fa-f]*)|(^[ ]*-?[0-9][0-9]*)` — the hex arm
/// first — and no match reads as 0. A hex match parses `v[2..]` as
/// NumberStyles.HexNumber; the misalignment the leading spaces cause throws a
/// `FormatException` the C# does not catch, so the scheduler stops the script
/// (probe1: " 0x1F" throws). The `Err` field is the substring .NET tried;
/// docs/found/Q362.md records the bug.
pub fn cast_to_int(text: &str) -> Result<i32, String> {
    let s = text.strip_prefix('+').unwrap_or(text);
    let Some(v) = hex_arm(s).or_else(|| decimal_arm(s)) else {
        return Ok(0);
    };
    if v.contains('x') || v.contains('X') {
        let sub = &v[2..];
        match parse_hex(sub) {
            Parsed::Value(value) => Ok(value),
            Parsed::Overflow => Ok(-1),
            Parsed::Format => Err(sub.to_string()),
        }
    } else {
        match parse_decimal(v) {
            Parsed::Value(value) => Ok(value),
            Parsed::Overflow => Ok(-1),
            // The regex arm cannot produce a string NumberStyles.Integer
            // rejects; C# would throw here too, so the same shape keeps the
            // port honest if that ever changes.
            Parsed::Format => Err(v.to_string()),
        }
    }
}

/// The hex regex arm: `[ ]*0[xX][0-9A-Fa-f][0-9A-Fa-f]*` at the start. The
/// greedy space run needs no backtracking, since a space is never '0'.
fn hex_arm(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i] == b' ' {
        i += 1;
    }
    if i >= b.len() || b[i] != b'0' {
        return None;
    }
    i += 1;
    if i >= b.len() || (b[i] != b'x' && b[i] != b'X') {
        return None;
    }
    i += 1;
    let first = i;
    while i < b.len() && b[i].is_ascii_hexdigit() {
        i += 1;
    }
    if i == first {
        return None;
    }
    Some(&s[..i])
}

/// The decimal regex arm: `[ ]*-?[0-9][0-9]*` at the start.
fn decimal_arm(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i] == b' ' {
        i += 1;
    }
    if i < b.len() && b[i] == b'-' {
        i += 1;
    }
    if i >= b.len() || !b[i].is_ascii_digit() {
        return None;
    }
    i += 1;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    Some(&s[..i])
}

/// `int.Parse(sub, NumberStyles.HexNumber)`: white at both ends, hex digits
/// only, no sign, and a value above `i32::MAX` overflows (probe1:
/// "99999999999999" decimal overflows into -1; "FFFFFFFF" hex does the same).
fn parse_hex(sub: &str) -> Parsed {
    let t = sub.trim();
    if t.is_empty() {
        return Parsed::Format;
    }
    let mut value: u64 = 0;
    for &b in t.as_bytes() {
        let Some(d) = hex_value(b) else {
            return Parsed::Format;
        };
        value = value.saturating_mul(16).saturating_add(d);
    }
    if value > 0x7FFF_FFFF {
        Parsed::Overflow
    } else {
        Parsed::Value(value as i32)
    }
}

fn hex_value(b: u8) -> Option<u64> {
    match b {
        b'0'..=b'9' => Some(u64::from(b - b'0')),
        b'a'..=b'f' => Some(u64::from(b - b'a') + 10),
        b'A'..=b'F' => Some(u64::from(b - b'A') + 10),
        _ => None,
    }
}

/// `int.Parse(v, NumberStyles.Integer)` on the decimal regex arm: white at
/// both ends, one sign, digits, and the `i32` range as [`try_parse_integer`].
fn parse_decimal(v: &str) -> Parsed {
    let t = v.trim();
    let bytes = t.as_bytes();
    let mut i = 0;
    let mut neg = false;
    if !bytes.is_empty() && (bytes[0] == b'+' || bytes[0] == b'-') {
        neg = bytes[0] == b'-';
        i = 1;
    }
    let digits = &bytes[i..];
    if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) {
        return Parsed::Format;
    }
    let mut start = 0;
    while start + 1 < digits.len() && digits[start] == b'0' {
        start += 1;
    }
    let significant = &digits[start..];
    if significant.len() > 10 {
        return Parsed::Overflow;
    }
    let mut value: i64 = 0;
    for &b in significant {
        value = value * 10 + i64::from(b - b'0');
    }
    if neg {
        match value {
            v if v > 2147483648 => Parsed::Overflow,
            2147483648 => Parsed::Value(i32::MIN),
            v => Parsed::Value(-(v as i32)),
        }
    } else if value > 2147483647 {
        Parsed::Overflow
    } else {
        Parsed::Value(value as i32)
    }
}

/// `LslConvert.FloatToInteger` (LslConvert.cs 20-28): NaN or a value outside
/// the LSL integer limits is `int.MinValue`, the cast truncates toward zero,
/// and the float widens to double exactly as C# does.
pub fn float_to_integer(f: f32) -> i32 {
    let d = f64::from(f);
    if d.is_nan() || d >= 2147483648.0 || d <= -2147483649.0 {
        return i32::MIN;
    }
    d as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// probe1 and the Q362 review probe, invariant and en-US alike: the
    /// culture-aware IndexOf answers, including the delimiter shapes whose
    /// ignorable characters run past the end of the source and the empty
    /// source the walk reaches mid-walk.
    #[test]
    fn the_index_of_probes_answer_the_same() {
        let chars = |s: &str| s.chars().collect::<Vec<char>>();
        let cases: &[(&str, &str, Option<usize>)] = &[
            ("a\u{200B}b", "ab", Some(0)),
            ("a\u{200B}b", "ab", Some(0)),
            ("xxa\u{200B}bxx", "ab", Some(2)),
            ("\u{200B}ab", "ab", Some(1)),
            ("a\u{200B}\u{200B}b", "ab", Some(0)),
            ("ab", "a\u{200B}b", Some(0)),
            ("a\u{200D}b", "ab", Some(0)),
            ("a\u{200C}b", "ab", Some(0)),
            ("a\u{FEFF}b", "ab", Some(0)),
            ("a\u{00A0}b", "ab", None),
            ("a\u{0301}b", "ab", None),
            ("aB", "ab", None),
            ("AB", "ab", None),
            ("aXb", "ab", None),
            ("abc", "", Some(0)),
            ("a\u{200B}b", "a b", None),
            ("a b", "a\u{200B}b", None),
            ("axb", "\u{200B}", Some(0)),
            ("abc", "\u{FEFF}a", Some(0)),
            ("a\u{200B}bXab", "ab", Some(0)),
            ("ab\u{200B}cd", "ab", Some(0)),
            ("xx", "a\u{200B}b", None),
            // The review probe: the delimiter's ignorable characters can run
            // past the end of the source, and an empty source matches an
            // all-ignorable delimiter vacuously.
            ("ab", "ab\u{200B}", Some(0)),
            ("ab", "ab\u{FEFF}", Some(0)),
            ("a", "\u{200B}\u{200B}", Some(0)),
            ("axb", "\u{200B}\u{200B}", Some(0)),
            ("", "\u{200B}", Some(0)),
            ("", "ab", None),
            ("", "a\u{200B}b", None),
            ("", "a\u{FEFF}b", None),
        ];
        for (src, ds, want) in cases {
            assert_eq!(
                culture_index_of(&chars(src), &chars(ds)),
                *want,
                "src {src:?} ds {ds:?}"
            );
        }
    }

    /// probe2/probe3: every probed ignorable code point is skipped between
    /// "a" and "b", every probed non-ignorable one stops the match.
    #[test]
    fn the_probed_ignorable_set_is_the_one_implemented() {
        // The binary search needs the ranges sorted and disjoint; 0x110BD is
        // above 0x206F even though it reads shorter.
        for pair in IGNORABLE.windows(2) {
            assert!(pair[0].1 < pair[1].0, "the ranges are sorted and disjoint");
        }
        let chars = |s: String| s.chars().collect::<Vec<char>>();
        let ignorable: &[u32] = &[
            0x00AD, 0x034F, 0x0600, 0x0601, 0x0602, 0x0603, 0x0604, 0x0605, 0x061C, 0x06DD, 0x070F,
            0x0890, 0x0891, 0x08E1, 0x08E2, 0x110BD, 0x110CD, 0x17B4, 0x17B5, 0x180B, 0x180C,
            0x180D, 0x180E, 0x200B, 0x200C, 0x200D, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C, 0x202D,
            0x202E, 0x2060, 0x2061, 0x2062, 0x2063, 0x2064, 0x2066, 0x2067, 0x2068, 0x2069, 0x206A,
            0x206B, 0x206F, 0x1BCA0, 0x1BCA3, 0x1D16D, 0x1D173, 0xE0001, 0xE0020, 0xE0040, 0xE007F,
            0xFE00, 0xFE01, 0xFEFF,
        ];
        for &c in ignorable {
            let src = chars(format!("a{}b", char::from_u32(c).expect("a code point")));
            assert_eq!(
                culture_index_of(&src, &chars("ab".into())),
                Some(0),
                "U+{c:05X}"
            );
        }
        let not: &[u32] = &[
            0x0009, 0x0020, 0x08E3, 0x101FD, 0x1D164, 0x2065, 0xE0000, 0xE0002,
        ];
        for &c in not {
            let src = chars(format!("a{}b", char::from_u32(c).expect("a code point")));
            assert_eq!(
                culture_index_of(&src, &chars("ab".into())),
                None,
                "U+{c:05X}"
            );
        }
    }

    /// probe1: the F6 forms, the -0 rule and the special values. The probe
    /// values are written as the text the probe printed, so the table keeps
    /// their exact digits; parsing gives the same f32 the literals did.
    #[test]
    fn the_fixed_six_probes_answer_the_same() {
        let cases: &[(&str, &str)] = &[
            ("1.5", "1.500000"),
            ("-2.25", "-2.250000"),
            ("3.14159265", "3.141593"),
            ("0.0078125", "0.007812"),
            ("-0.0", "0.000000"),
            ("NaN", "NaN"),
            ("Infinity", "Infinity"),
            ("-Infinity", "-Infinity"),
            ("1e-7", "0.000000"),
            ("-1e-7", "0.000000"),
            ("123456.789", "123456.789062"),
            ("2.675", "2.675000"),
            ("0.5", "0.500000"),
            ("-0.5", "-0.500000"),
            ("16777216", "16777216.000000"),
        ];
        for (text, want) in cases {
            let value: f32 = text.parse().expect("the probe value");
            assert_eq!(fixed_six(value), *want, "value {text}");
        }
    }

    /// probe1/probe2: the int.TryParse answers.
    #[test]
    fn the_integer_parse_probes_answer_the_same() {
        let cases: &[(&str, Option<i32>)] = &[
            (" 5 ", Some(5)),
            ("+5", Some(5)),
            ("007", Some(7)),
            ("5.0", None),
            ("1e5", None),
            ("", None),
            ("2147483648", None),
            ("-2147483648", Some(-2147483648)),
            ("-2147483649", None),
            ("0x1F", None),
            ("1_000", None),
            ("five", None),
            ("9", Some(9)),
            ("-0", Some(0)),
            ("+0", Some(0)),
            ("  +42  ", Some(42)),
            ("١٢٣", None),
            ("１２３", None),
            (" ٥ ", None),
            ("5٣", None),
            ("+٣", None),
            ("000000000000000000005", Some(5)),
        ];
        for (text, want) in cases {
            assert_eq!(try_parse_integer(text), *want, "text {text:?}");
        }
    }

    /// probe1/probe2: the float.TryParse answers under the default styles.
    #[test]
    fn the_float_parse_probes_answer_the_same() {
        let cases: &[(&str, Option<f32>)] = &[
            ("1e39", Some(f32::INFINITY)),
            ("-1e39", Some(f32::NEG_INFINITY)),
            (" 5.5 ", Some(5.5)),
            ("1,234.5", Some(1234.5)),
            ("1,23", Some(123.0)),
            ("12,345", Some(12345.0)),
            ("1,,2", Some(12.0)),
            ("1,2,3", Some(123.0)),
            (",1", None),
            (",1,", None),
            ("1,", Some(1.0)),
            ("1 2", None),
            ("\t5", Some(5.0)),
            ("1,234,567,890", Some(1234567890.0)),
            ("1.234,56e7", None),
            ("1.2.3", None),
            ("infinity", Some(f32::INFINITY)),
            ("INF", None),
            ("+Infinity", Some(f32::INFINITY)),
            ("-Infinity", Some(f32::NEG_INFINITY)),
            ("NaN", Some(f32::NAN)),
            ("nan", Some(f32::NAN)),
            ("inf", None),
            (".e5", None),
            ("5.", Some(5.0)),
            ("1.5e+3", Some(1500.0)),
            ("1.5E-3", Some(0.0015)),
            ("١٢٣", None),
            ("0x1p3", None),
            ("1_000", None),
            ("  12  ", Some(12.0)),
            ("+.5", Some(0.5)),
            ("-.5", Some(-0.5)),
            ("1,234.5.6", None),
            ("+1.5", Some(1.5)),
            ("1e", None),
            ("", None),
            ("0x10", None),
            ("5", Some(5.0)),
            ("1.5e10", Some(1.5e10)),
            ("3.4e38", Some(3.4e38)),
            ("0.0078125", Some(0.0078125)),
            ("1e-7", Some(1e-7)),
            ("  ", None),
            ("--1", None),
            (".5", Some(0.5)),
            ("1.", Some(1.0)),
        ];
        for (text, want) in cases {
            let got = try_parse_float(text);
            match (got, *want) {
                (Some(a), Some(b)) if a == b || (a.is_nan() && b.is_nan()) => {}
                (Some(a), Some(b)) => assert!(
                    (a - b).abs() <= f32::EPSILON * a.abs().max(b.abs()) + 1e-30,
                    "text {text:?}: {a} != {b}"
                ),
                (a, b) => assert_eq!(
                    a.map(|v| v.to_bits()),
                    b.map(|v| v.to_bits()),
                    "text {text:?}"
                ),
            }
        }
    }

    /// The component grammar: no grouping, no words.
    #[test]
    fn the_component_parse_takes_numbers_only() {
        assert_eq!(try_parse_float_component("1"), Some(1.0));
        assert_eq!(try_parse_float_component(" 2"), Some(2.0));
        assert_eq!(try_parse_float_component(" 3"), Some(3.0));
        assert_eq!(try_parse_float_component("-2.25"), Some(-2.25));
        assert_eq!(try_parse_float_component("1e3"), Some(1000.0));
        assert_eq!(try_parse_float_component(".5"), Some(0.5));
        assert_eq!(try_parse_float_component("1,234.5"), None);
        assert_eq!(try_parse_float_component("NaN"), None);
        assert_eq!(try_parse_float_component("Infinity"), None);
    }

    /// probe1: the CastToInt answers, including the throw.
    #[test]
    fn the_cast_to_int_probes_answer_the_same() {
        let cases: &[(&str, Result<i32, String>)] = &[
            (" 0x1F", Err("x1F".to_string())),
            ("   0x1F", Err(" 0x1F".to_string())),
            ("+0x10", Ok(16)),
            ("-42", Ok(-42)),
            ("+7", Ok(7)),
            ("abc", Ok(0)),
            ("99999999999999", Ok(-1)),
            ("0x", Ok(0)),
            ("  12", Ok(12)),
            ("12 ", Ok(12)),
            ("- 5", Ok(0)),
            ("0X1f", Ok(31)),
            ("0xZZ", Ok(0)),
            ("", Ok(0)),
            ("0x1F", Ok(31)),
            ("-2147483649", Ok(-1)),
            ("0xffffffff", Ok(-1)),
            ("0x80000000", Ok(-1)),
            ("0x7fffffff", Ok(2147483647)),
            ("000000000000000000005", Ok(5)),
            ("-0", Ok(0)),
        ];
        for (text, want) in cases {
            assert_eq!(&cast_to_int(text), want, "text {text:?}");
        }
    }

    /// LslConvert.FloatToInteger: NaN and out of range are int.MinValue, the
    /// cast truncates toward zero.
    #[test]
    fn the_float_to_integer_answers() {
        assert_eq!(float_to_integer(f32::NAN), i32::MIN);
        assert_eq!(float_to_integer(f32::INFINITY), i32::MIN);
        assert_eq!(float_to_integer(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(float_to_integer(2147483648.0), i32::MIN);
        assert_eq!(float_to_integer(-2147483649.0), i32::MIN);
        assert_eq!(float_to_integer(-2147483648.0), i32::MIN);
        assert_eq!(float_to_integer(5.7), 5);
        assert_eq!(float_to_integer(-5.7), -5);
        assert_eq!(float_to_integer(0.0), 0);
        assert_eq!(float_to_integer(2147483520.0), 2147483520);
    }
}

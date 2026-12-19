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
// MIT-licensed work.
//
// Ported to Rust for Ferroan from
//   Source/InWorldz.Phlox/Util/Encoding.cs 45-83 (CastToInt), 85-118
//     (CastToFloat), 128-164 (Fixed and the five- and six-digit float,
//     vector and rotation forms), 172-227 (SplitLslTuple, TryParseLslVector,
//     TryParseLslRotation, TryParseFrameworkSingle)
//   Source/InWorldz.Phlox/Util/LslConvert.cs 20-28 (FloatToInteger)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The .NET 10 rules below the ported code — the culture-aware IndexOf, the
// float and int parse grammars — were probed against that pin's runtime and
// are behaviour, not copied code; the recorded tables live in dotnet_tables.rs
// beside this file and docs/found/Q362.md records the probes.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The .NET rules [`super::iw_parse_string2_list`] leans on, and the value
//! conversions the P4.F2.1 list accessors (Q354) read through the D123
//! bridge: the culture-aware `string.IndexOf` the delimiter search makes
//! (`LSLSystemAPI.cs` 16530), the `F6` text `llList2String` and the element
//! display read (`Encoding.Fixed`), the `int.TryParse` and `float.TryParse`
//! inside `AutoCastString`, the regex `Encoding.CastToInt` reads through,
//! `LslConvert.FloatToInteger` under `GetLSLIntegerItem`, and the
//! `Encoding.CastToFloat`, tuple-split and `TryParseFrameworkSingle` grammars
//! the getters' string elements answer through (`LSLList.cs` 391-463).
//!
//! Every rule here was probed against .NET 10 under the en-US culture the
//! recording's harness sets for this row — the culture the pin region runs
//! (`Culture.cs` 84, applied by `ProcessSetupService.cs` 32,35; the plan's
//! question 5). The first probes ran under the invariant culture the harness
//! carried then (`.scratch/probe`, `.scratch/probe2`); the en-US round
//! (`.scratch/q362-enus-probe`) re-ran the full scans and found the search
//! sets identical and the case maps differing at exactly U+0130 and U+0131,
//! with the results in docs/found/Q362.md. `AutoCastString` runs under the
//! current culture: under en-US [`try_parse_float`] accepts the words "nan"
//! and "∞" (signed) and rejects "Infinity" — the invariant column of the
//! probe tables is what recorded that rejection.

use std::cmp::Ordering;

use super::dotnet_tables::{
    CASE_LO, CASE_UP, IGNORABLE, REJECT_AFTER, case_map, decompose, in_ranges,
};

/// The code point at a unit offset, and the units it spans. An unpaired
/// surrogate stands for itself: the runtime's search never matches one, the
/// tables carry none, and the acceptance below treats it as a starter — as
/// it treats the unpaired unit a mid-pair `Substring` cut can leave (the
/// lone-surrogate shape docs/found/Q362.md records).
pub(crate) fn decode_at(units: &[u16], at: usize) -> (u32, usize) {
    let u = units[at];
    if (0xD800..=0xDBFF).contains(&u)
        && at + 1 < units.len()
        && (0xDC00..=0xDFFF).contains(&units[at + 1])
    {
        let lo = units[at + 1];
        (
            0x10000 + ((u as u32 - 0xD800) << 10) + (lo as u32 - 0xDC00),
            2,
        )
    } else {
        (u as u32, 1)
    }
}

/// One delimiter entry's search target: its code points decoded, the
/// completely ignorable ones dropped, and every other one canonically
/// decomposed ([`decompose`]). The walk builds each entry's target once,
/// before the walk, as the C# builds the delimiter array once (16516-16518)
/// and searches the strings in place; the per-pass cost of an entry is then
/// the scan alone, and the build is bounded by `script.parse-delimiter-units`,
/// the bound that capped the texts.
pub fn culture_target(ds: &[u16]) -> Vec<u32> {
    // The target: ignorables out, every code point canonically decomposed.
    let mut target: Vec<u32> = Vec::new();
    let mut buf: Vec<u32> = Vec::new();
    let mut at = 0usize;
    while at < ds.len() {
        let (cp, width) = decode_at(ds, at);
        at += width;
        if in_ranges(IGNORABLE, cp) {
            continue;
        }
        decompose(cp, &mut buf);
        target.extend_from_slice(&buf);
    }
    target
}

/// The scan half of the culture-aware `string.IndexOf` the delimiter search
/// makes (`LSLSystemAPI.cs` 16530), as the pin's .NET 10 answers it on the
/// en-US culture the recording's harness sets — the full scans answered the
/// same ignorable and reject-after sets under both cultures: the unit offset
/// at which `target` — one entry's decoded, ignorable-free, canonically
/// decomposed code points — first matches `source`, or `None`. Both arguments
/// are UTF-16 code units, the C# string's own indexing, and the answer is a
/// unit offset.
///
/// The probed rules (docs/found/Q362.md records every probe and its
/// answers):
///
/// - The 962 ignorable code points ([`super::dotnet_tables::IGNORABLE`]) are
///   skipped on both sides — [`culture_target`] drops them from the entry's
///   code points, and the scan skips them in the source — and an
///   all-ignorable `target` matches vacuously at the first non-ignorable
///   source code point (`"".IndexOf("\u{200B}")` is 0,
///   `"axb".IndexOf("\u{200B}")` is 0). A source of nothing but ignorables
///   answers `None`, as the port answered before the UTF-16 walk; only the
///   walk's own `Substring` reaches that shape.
/// - Every other code point is compared canonically decomposed
///   ([`super::dotnet_tables::decompose`]): `"a\u{E9}z".IndexOf("e\u{301}")`
///   is 1 and `"ae\u{301}z".IndexOf("\u{E9}")` is 1, while a reordered mark
///   pair does not match itself and a ligature does not match its letters.
/// - The comparison is case-sensitive and tertiary: `"aB".IndexOf("ab")` is
///   None, and `"a\u{E9}z".IndexOf("e")` is None because the decomposed é
///   runs past the plain target.
/// - A match may not end with the last source code point's decomposition
///   unconsumed, nor with one of the 1793 code points the
///   [`REJECT_AFTER`](super::dotnet_tables::REJECT_AFTER) scan answers -1
///   for following it: `"ae\u{301}z".IndexOf("e")` is None while
///   `"ae\u{200B}z".IndexOf("e")` is 1, the ignorable not rejecting.
///
/// An empty `source` answers `Some(0)` for an all-ignorable `target` and
/// `None` otherwise, as C# answers 0 and -1; the walk reaches that shape
/// only mid-walk, when a previous delimiter consumed the source (16456
/// returns before an empty entry source), and the vacuous match then walks
/// into the out-of-range Substring the walk surfaces as
/// [`super::IwParseError::SubstringOutOfRange`].
///
/// `steps` is the running work total one parse walk shares across every
/// delimiter and every pass: every step the scan takes — each source position
/// examined, each comparison, each refetch of a code point's decomposition,
/// each ignorable the vacuous or trailing scan skips — adds one. When `cap`
/// is finite the scan stops the moment the total passes it and answers
/// `None`, the same answer as "no match", so a caller that passes a finite
/// cap must read `*steps` after the call and treat `*steps > cap` as the
/// `script.parse-search-steps` bound being hit; the walk does exactly that.
/// A `u64::MAX` cap cannot be reached: every counted step is one loop
/// iteration whose cursors are monotone within an attempt, so a scan counts
/// at most a few times `source.len()` squared steps, far below `u64::MAX`
/// for any input that fits in memory.
pub fn culture_search(source: &[u16], target: &[u32], steps: &mut u64, cap: u64) -> Option<usize> {
    if target.is_empty() {
        if source.is_empty() {
            return Some(0);
        }
        let mut at = 0usize;
        while at < source.len() {
            let (cp, width) = decode_at(source, at);
            *steps += 1;
            if *steps > cap {
                return None;
            }
            if !in_ranges(IGNORABLE, cp) {
                return Some(at);
            }
            at += width;
        }
        return None;
    }

    // The window state: `cur` holds the current code point's decomposition,
    // `ci` its consumed prefix, `cursor` the next unit to read.
    let mut cur: Vec<u32> = Vec::new();
    let mut start_at = 0usize;
    while start_at < source.len() {
        let (start_cp, start_width) = decode_at(source, start_at);
        *steps += 1;
        if *steps > cap {
            return None;
        }
        if in_ranges(IGNORABLE, start_cp) {
            start_at += start_width;
            continue;
        }
        let start = start_at;
        let mut ti = 0usize;
        let mut cursor = start;
        let mut ci = 0usize;
        cur.clear();
        let mut failed = false;
        while ti < target.len() {
            *steps += 1;
            if *steps > cap {
                return None;
            }
            if ci >= cur.len() {
                // Fetch the next non-ignorable code point's decomposition.
                loop {
                    if cursor >= source.len() {
                        failed = true;
                        break;
                    }
                    let (cp, width) = decode_at(source, cursor);
                    cursor += width;
                    *steps += 1;
                    if *steps > cap {
                        return None;
                    }
                    if !in_ranges(IGNORABLE, cp) {
                        decompose(cp, &mut cur);
                        ci = 0;
                        break;
                    }
                }
                if failed {
                    break;
                }
            }
            if cur[ci] != target[ti] {
                failed = true;
                break;
            }
            ci += 1;
            ti += 1;
        }
        if failed || ci < cur.len() {
            // No match, or the target ended inside the code point's own
            // decomposition ("a\u{E9}z".IndexOf("e") is None): the runtime
            // keeps a combining mark with its base.
            start_at += start_width;
            continue;
        }
        // The target is consumed whole. A code point that rejects a match
        // before it may not follow; ignorables do not reject.
        let mut rejected = false;
        while cursor < source.len() {
            let (cp, width) = decode_at(source, cursor);
            cursor += width;
            *steps += 1;
            if *steps > cap {
                return None;
            }
            if in_ranges(IGNORABLE, cp) {
                continue;
            }
            rejected = in_ranges(REJECT_AFTER, cp);
            break;
        }
        if !rejected {
            return Some(start);
        }
        start_at += start_width;
    }
    None
}

/// `String.ToUpper()` under the en-US culture the recording's harness sets
/// (`ParseString2ListApply`, 16592; `Culture.cs` 84): the probed
/// per-code-point mapping in [`CASE_UP`](super::dotnet_tables::CASE_UP). The
/// runtime's mapping is the simple one: ß stays ß, ﬁ stays ﬁ, U+0130 stays
/// U+0130, and U+0131 uppercases to "I" — the one place the full scan found
/// en-US differing from the invariant culture's table. Rust's full case
/// mapping expands ß to "SS" and maps İ and ﬁ differently, which is why this
/// is not `str::to_uppercase` (docs/found/Q362.md).
pub fn to_upper(text: &str) -> String {
    text.chars()
        .map(|c| char::from_u32(case_map(CASE_UP, c as u32)).unwrap_or(c))
        .collect()
}

/// `String.ToLower()` under the en-US culture: the [`CASE_LO`] mapping, with
/// the same notes as [`to_upper`] — U+0130 lowercases to a plain "i" (the
/// scan found no combining dot in the answer) and U+0131 stays itself.
pub fn to_lower(text: &str) -> String {
    text.chars()
        .map(|c| char::from_u32(case_map(CASE_LO, c as u32)).unwrap_or(c))
        .collect()
}

/// Whether `text` equals the already-lowercase `target` under the en-US
/// `ToLower`, without building the lowered copy. The mapping is the simple
/// per-code-point one ([`CASE_LO`]), so comparing the mapped code points is
/// exactly comparing the lowered strings.
pub fn to_lower_is(text: &str, target: &str) -> bool {
    text.chars()
        .map(|c| match char::from_u32(case_map(CASE_LO, c as u32)) {
            Some(mapped) => mapped as u32,
            None => c as u32,
        })
        .eq(target.chars().map(|c| c as u32))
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
/// The gate this comment named is lifted: the P4.F2.1 accessors (Q354) are
/// the engine row that wires `llList2String`, and its bridge answers the
/// float, vector and rotation texts with this function and the joins built
/// on it ([`vector_fixed_six`] and [`quaternion_fixed_six`]).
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

/// `Single.CompareTo`, the order `llSortListStrided`'s float arm uses
/// (`LSLSystemAPI.cs` 16353).
///
/// .NET 10 orders a float with NaN below every value and equal to itself, and
/// the two zeros equal (Q357's probe: `NaN.CompareTo(NaN)` 0, `NaN.CompareTo(1)`
/// -1, `1.CompareTo(NaN)` 1, `(-0f).CompareTo(0f)` 0). Rust's `partial_cmp`
/// answers `None` for a NaN and `Equal` for the two zeros, so the NaN cases are
/// settled here and the rest is `partial_cmp`.
pub fn compare_to_f32(left: f32, right: f32) -> Ordering {
    if left.is_nan() {
        return if right.is_nan() {
            Ordering::Equal
        } else {
            Ordering::Less
        };
    }
    if right.is_nan() {
        return Ordering::Greater;
    }
    match left.partial_cmp(&right) {
        Some(order) => order,
        // Unreachable with neither side NaN, and answering Equal keeps the
        // comparator reflexive rather than panicking inside a sort.
        None => Ordering::Equal,
    }
}

/// `Double.CompareTo`, the order `llListSort`'s numeric branch answers
/// (`LSLSystemAPI.cs` 16180, `da.CompareTo(db)`) and `llSortListStrided`'s
/// double arm would (16354). The same rule as [`compare_to_f32`] at the wider
/// width; the probe answered the same table for both.
pub fn compare_to_f64(left: f64, right: f64) -> Ordering {
    if left.is_nan() {
        return if right.is_nan() {
            Ordering::Equal
        } else {
            Ordering::Less
        };
    }
    if right.is_nan() {
        return Ordering::Greater;
    }
    match left.partial_cmp(&right) {
        Some(order) => order,
        None => Ordering::Equal,
    }
}

/// The largest decimal exponent `Single.ToString()` writes in fixed notation.
/// Above it the text goes scientific, and `Double.ToString()` uses 17 in the
/// same place — the type's own count of significant digits. Q357's probe swept
/// both widths over every exponent and found the switch on the exponent alone.
const FLOAT_MAX_FIXED_EXPONENT: i32 = 9;

/// `Single.ToString()` with no format under the en-US culture: the shortest
/// text that reads back as the same float, in fixed or scientific notation by
/// the decimal exponent, and the culture's own names for the three specials.
///
/// This is the key text `llListSort` compares (`LSLSystemAPI.cs` 16175-16176,
/// `a[0]?.ToString()`), and the text `llSortListStrided`'s ordinal fall-through
/// renders for a float element and for the OpenMetaverse components inside a
/// vector or rotation (16355, `Vector3.cs` and `Quaternion.cs`'s overrides).
/// Q357's probe ran it on .NET 10.0.15 under `CultureInfo("en-US", false)`,
/// the culture the pin's region sets (`Culture.cs` 84) and the one the
/// recording's harness sets. The rules it answers:
///
/// * NaN is "NaN", +infinity "∞" (U+221E) and -infinity "-∞": the en-US
///   `PositiveInfinitySymbol` and `NegativeInfinitySymbol`, not the invariant
///   words `fixed_six` writes. `double.TryParse` takes all three back, so a
///   float element still decides its order in the numeric branch.
/// * A negative zero keeps its sign: "-0". `Encoding.Fixed`'s -0 rule drops the
///   sign, and the two are different rules for different calls.
/// * Otherwise the shortest round-tripping digits — the digits Rust's `Display`
///   and `{:e}` write — placed by the decimal exponent `e` of the leading
///   digit: fixed when `-4 <= e < 9`, scientific when `e < -4` or `e >= 9`. The
///   probe swept -7 to 10 with a one-digit and a nine-digit mantissa at every
///   exponent, so the switch is on the exponent and not on the digit count:
///   1e8 is "100000000" and 1e9 is "1E+09"; 9.999999e-4 is "0.0009999999" and
///   9.999999e-5 is "9.999999E-05".
/// * The scientific form writes "E", a sign, and the exponent with at least two
///   digits and no padding past that: "1E+09", "1E-05", "1E+100", "1E-300". The
///   mantissa keeps its decimal point only when it holds more than one digit.
pub fn float_text(value: f32) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 {
            "\u{221E}".to_string()
        } else {
            "-\u{221E}".to_string()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    // Rust's `{:e}` writes the shortest round-tripping digits with one of them
    // before the point, so its exponent is the decimal exponent of the leading
    // digit and its mantissa is the digits .NET writes.
    let scientific = format!("{:e}", value.abs());
    let Some((mantissa, exponent_text)) = scientific.split_once('e') else {
        // `{:e}` always writes an exponent for a non-zero finite float, so the
        // fallback is unreachable; it answers the fixed form rather than panic.
        return value.to_string();
    };
    let Ok(exponent) = exponent_text.parse::<i32>() else {
        return value.to_string();
    };
    if (-4..FLOAT_MAX_FIXED_EXPONENT).contains(&exponent) {
        // Rust's Display is the plain decimal of the same shortest digits,
        // which is the fixed form .NET writes across this whole range.
        return value.to_string();
    }
    let sign = if value.is_sign_negative() { "-" } else { "" };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let mantissa_text = match digits.split_at(1) {
        (first, "") => first.to_string(),
        (first, rest) => format!("{first}.{rest}"),
    };
    format!(
        "{sign}{mantissa_text}E{}{:02}",
        if exponent < 0 { '-' } else { '+' },
        exponent.abs()
    )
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
/// the en-US culture the recording's harness sets (the pin region's,
/// `Culture.cs` 84): the default styles (Float and AllowThousands), so the
/// integer part may carry ',' grouping that is ignored without validation
/// (probe2: "1,234.5" 1234.5, "1,,2" 12, "1," 1, ",1" false — the en-US
/// probe answers the same rows), one fractional part of digits only (probe2:
/// "1.234,56e7" false), an optional exponent with at least one digit
/// (probe1: "1e" false), at least one digit overall, and the culture's
/// special symbols: the word "nan" case-insensitively, and the infinity
/// symbol "∞" (U+221E) with an optional sign (en-US probe: "NaN" true,
/// "∞"/"+∞"/"-∞" true, "Inf" false — and the word "Infinity" is false under
/// en-US, the invariant column of the probe table being what recorded that
/// rejection). An overflow answers the infinity (probe1: "1e39" Infinity),
/// as Rust's parse does too.
///
/// The trim is Rust's Unicode whitespace where .NET trims its own; the probe
/// agrees on the characters it carries ("\t5" 5, " 5.5 " 5.5), and on the one
/// it does not: NBSP is not white to the parser (" 5" false under both
/// cultures, docs/found/Q362.md records the divergence).
pub fn try_parse_float(text: &str) -> Option<f32> {
    parse_float(text, true, true)
}

/// `double.TryParse(text, out d)` under the same en-US culture and the same
/// styles, which is what `llListSort`'s comparator calls on the text of each
/// chunk's first element (`LSLSystemAPI.cs` 16179). Q357's probe ran the
/// two-argument overload and the explicit `NumberStyles.Float |
/// NumberStyles.AllowThousands` overload over the same inputs and they agreed
/// on every row, including the ones that differ from Rust's `parse`: "1,000"
/// 1000, "1,,2" 12, "1," 1, ",1" false, "1.234,56e7" false, "1e" false,
/// "0x10" false, "NaN"/"nan"/"NAN" NaN, "Infinity"/"-Infinity"/"inf" false,
/// "∞"/"+∞"/"-∞" the two infinities, "1e400" Infinity, "1e-400" 0, "-0" -0,
/// NBSP and the full-width and Arabic-Indic digits false.
///
/// The width is the reason this is not [`try_parse_float`]: the comparator
/// answers `da.CompareTo(db)` on two doubles, so a key whose digits need more
/// than f32's 24-bit significand must not be narrowed first. "16777217" and
/// "16777216" compare unequal here and equal as floats.
///
/// One divergence is recorded and not fixed, the way Q362 recorded NBSP:
/// .NET 10 answers 5 for `"5\0"`, for `"5\0\0"` and for `"5 \0"`, where this
/// grammar answers `None` because a NUL is not a digit and not whitespace.
/// So a key text carrying a trailing NUL takes the ordinal branch here and the
/// numeric branch there. The probe that found it also found `" 5\0 "` false and
/// `"\05"` false, so the rule is not a plain trailing trim; the recorded cases
/// carry no NUL, and no LSL path the row delivers puts one in a list element.
pub fn try_parse_double(text: &str) -> Option<f64> {
    match parse_number(text, true, true)? {
        NumberText::Nan => Some(f64::NAN),
        NumberText::Infinity { negative } => Some(if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        }),
        NumberText::Digits { text } => text.parse::<f64>().ok(),
    }
}

/// The component parse the OpenMetaverse `TryParse` walkers make
/// (`Vector3.cs` 956 and friends, `Quaternion.cs` 1225 and friends):
/// NumberStyles.Float under `Utils.EnUsCulture`, so no grouping. The probe
/// shows en-US accepting "NaN" and the "∞" symbols even under NumberStyles.Float,
/// so a word component answers a float in C# and `None` here; that divergence
/// is recorded, not fixed (docs/found/Q362.md), and the recording carries no
/// word component.
pub fn try_parse_float_component(text: &str) -> Option<f32> {
    parse_float(text, false, false)
}

/// What the en-US grammar accepted, in the width the caller asks for.
enum NumberText {
    /// The word "nan", case-insensitively.
    Nan,
    /// The en-US infinity symbol, "∞" (U+221E), with the sign already consumed.
    Infinity { negative: bool },
    /// The digits with the grouping commas removed and the sign applied, ready
    /// for the runtime's own correctly rounded parse. Overflow answers the
    /// infinity and underflow zero there, as the probe found for both widths.
    Digits { text: String },
}

fn parse_number(text: &str, allow_thousands: bool, words: bool) -> Option<NumberText> {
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
            return Some(NumberText::Nan);
        }
        // The en-US PositiveInfinitySymbol is "∞" (U+221E), and the sign
        // above is already consumed: "∞", "+∞" and "-∞" answer the two
        // infinities. The word "infinity" is not a symbol under en-US and
        // .NET rejects it (the en-US probe; the invariant shape kept the
        // word until the recording's culture moved).
        if rest == "\u{221E}" {
            return Some(NumberText::Infinity { negative: neg });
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
    Some(NumberText::Digits { text: norm })
}

fn parse_float(text: &str, allow_thousands: bool, words: bool) -> Option<f32> {
    match parse_number(text, allow_thousands, words)? {
        NumberText::Nan => Some(f32::NAN),
        NumberText::Infinity { negative } => Some(if negative {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        }),
        NumberText::Digits { text } => text.parse::<f32>().ok(),
    }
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

/// The `CastToFloat` regex arm: `^ *(\+|-)?([0-9]+\.?[0-9]*|\.[0-9]+)([eE](\+|-)?[0-9]+)?`
/// at the start. The digit-first alternative wins when it matches, the
/// dot-first one otherwise, and the exponent group participates only when
/// its sign and at least one digit follow, so "1e" matches "1" alone and
/// "1.2.3" matches "1.2" — the .NET regex's own answers, which the walk
/// below reads as its `Groups[0]`.
fn float_arm(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() && b[i] == b' ' {
        i += 1;
    }
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    // The digit-first alternative `[0-9]+\.?[0-9]*`: it needs the leading
    // digit, and once it starts it takes every digit, one optional dot and
    // the digits after it.
    if i < b.len() && b[i].is_ascii_digit() {
        let mut j = i;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j < b.len() && b[j] == b'.' {
            j += 1;
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
        }
        i = j;
    } else if i < b.len() && b[i] == b'.' {
        // The dot-first alternative `\.[0-9]+`: a digit must follow the dot,
        // or this alternative fails and, the sign having nothing to match,
        // so does the whole regex.
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j == i + 1 {
            return None;
        }
        i = j;
    } else {
        // No digit and no dot-digit: neither alternative matches, and the
        // optional sign has nothing to carry.
        return None;
    }
    // The optional exponent `([eE](\+|-)?[0-9]+)?`: it participates only
    // when it fully matches, so a bare "e" or an "e" with no digit leaves
    // the match at the mantissa.
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let exp = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp {
            i = j;
        }
    }
    Some(&s[..i])
}

/// The two dot shapes Rust's float parse refuses but the C# parser takes: a
/// '.' with no digit before it, and a mantissa '.' with no digit after it
/// before the exponent or the end. The zero is inserted after the sign (or
/// after the dot), which changes no value.
fn normalize_float_text(text: &str) -> String {
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'+') | Some(b'-') => (&text[..1], &text[1..]),
        _ => ("", text),
    };
    let mut out = String::with_capacity(text.len() + 1);
    out.push_str(sign);
    if rest.starts_with('.') {
        out.push('0');
        out.push_str(rest);
        return out;
    }
    if let Some(dot) = rest.find('.') {
        let end = rest.find(['e', 'E']).unwrap_or(rest.len());
        if dot + 1 == end {
            out.push_str(&rest[..=dot]);
            out.push('0');
            out.push_str(&rest[end..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// `Encoding.CastToFloat` (85-118): the `CastToInt` leading-`+` strip, then
/// the regex [`float_arm`] states and no match reads as `0.0` (the empty
/// `Groups[0]` becomes "0.0"). The match is trimmed; a text with neither '.'
/// nor 'e' gains ".0" and one ending '.' gains "0" (the C#'s own appends at
/// 103-109), and the result parses under `NumberStyles.Float` and the en-US
/// culture `_cultureInfo` is (19) — the adjusted text carries only the
/// grammar's ASCII characters, so the culture reads no symbol. On .NET 10
/// `float.Parse` answers the infinity on overflow instead of throwing, so
/// the `catch (OverflowException)` at 111-116 that stores `+infinity` does
/// not run: "1e39" is +infinity and "-1e39" is -infinity
/// (PHASE4-FUNCTIONS-PURE.md section 1), and Rust's `f32` parse answers the
/// same two infinities. `GetLSLFloatItem` (LSLList.cs 405-408) reads a
/// string element through this.
pub fn cast_to_float(text: &str) -> f32 {
    let s = text.strip_prefix('+').unwrap_or(text);
    let Some(v) = float_arm(s) else {
        // No match: the C# reads the empty Groups[0] as "0.0" (99-100).
        return 0.0;
    };
    let v = v.trim();
    let mut adjusted = String::with_capacity(v.len() + 2);
    if v.is_empty() {
        adjusted.push_str("0.0");
    } else {
        adjusted.push_str(v);
        // The C# lowercases under the current culture (105); the text is the
        // grammar's own ASCII, so the ASCII fold is the same map.
        if !adjusted.contains('.') && !adjusted.to_ascii_lowercase().contains('e') {
            adjusted.push_str(".0");
        } else if adjusted.ends_with('.') {
            adjusted.push('0');
        }
    }
    let normalized = normalize_float_text(&adjusted);
    // Unreachable for the grammar's texts: the arm emits digits, at most
    // one dot, one sign and a complete exponent, and the appends and the
    // zero insertions above leave that shape. The zero answers in every
    // profile — this path carries script-supplied text, so it takes no
    // debug-only panic that would give the same input two answers — and
    // keeps the port total: `unwrap_or` is the total combinator, not the
    // forbidden `unwrap`.
    normalized.parse::<f32>().unwrap_or(0.0)
}

/// `Encoding.Vector3ToStringWith6FractionalDigits` (151-154): the
/// components' [`fixed_six`] texts joined "<x, y, z>", the form
/// `GetLSLStringItem` (LSLList.cs 447-451) and `llList2CSV` read a vector
/// element in.
pub fn vector_fixed_six(v: [f32; 3]) -> String {
    format!(
        "<{}, {}, {}>",
        fixed_six(v[0]),
        fixed_six(v[1]),
        fixed_six(v[2])
    )
}

/// `Encoding.QuaternionToStringWith6FractionalDigits` (156-159): the same
/// join over four components, "<x, y, z, w>" (LSLList.cs 452-456).
pub fn quaternion_fixed_six(q: [f32; 4]) -> String {
    format!(
        "<{}, {}, {}, {}>",
        fixed_six(q[0]),
        fixed_six(q[1]),
        fixed_six(q[2]),
        fixed_six(q[3])
    )
}

/// `Encoding.SplitLslTuple` (204-205): every '<' and '>' removed and the
/// text split on ','. The split always yields at least one part, an empty
/// text included, and a part can carry no ',' — the split removed every
/// one, which is why [`try_parse_framework_single`]'s `AllowThousands` arm
/// never reads a grouping. The sanitized text is the caller's, so the parts
/// borrow it.
fn split_lsl_tuple(sanitized: &str) -> Vec<&str> {
    sanitized.split(',').collect()
}

/// `Encoding.TryParseFrameworkSingle` (213-227): .NET Framework's
/// `Single.Parse(s, en-US)` as a Try, with the .NET 10 differences kept out
/// as the doc comment states. The exact-case words "Infinity", "-Infinity"
/// and "NaN" answer first; then any letter but 'e'/'E' fails (which is what
/// keeps "0x10", "1inf" and the ∞ symbol out — .NET 10 would take the last
/// two through `TryParse`, the Framework did not); then the parse runs under
/// `NumberStyles.Float | AllowThousands` and the invariant culture, as a
/// double widened down to the Single — the two roundings the C# runs, kept
/// in that order — and a value too large for a float fails (Framework threw
/// `OverflowException`; .NET Core 3.0+ answers the infinity and the
/// `float.IsInfinity` check at 224 rejects it). A tuple part carries no ','
/// (the split above), so the thousands arm is unreachable and the grammar
/// checked is the plain decimal one [`normalize_float_text`] states. The
/// measurement confirms the unreachability and bounds what it would cost:
/// run verbatim on .NET 10 the pin answers 1234.0 for "1,234" and 1234567.0
/// for "12,34,567" (its `AllowThousands` reads no grouping placement) where
/// the port answers none, and no caller can hand it a comma — the split
/// above is the only way in (docs/found/Q354.md records the reading).
fn try_parse_framework_single(part: &str) -> Option<f32> {
    let t = part.trim();
    if t == "Infinity" {
        return Some(f32::INFINITY);
    }
    if t == "-Infinity" {
        return Some(f32::NEG_INFINITY);
    }
    if t == "NaN" {
        return Some(f32::NAN);
    }
    for c in t.chars() {
        // The pin's loop indexes UTF-16 code units and rejects
        // `char.IsLetter` but 'e'/'E'. `is_alphabetic` is the Unicode
        // Alphabetic property, which is **not** the same set: measured over
        // the whole runtime on .NET 10, 970 BMP code points are alphabetic
        // but not letters — the Nl letter numbers (U+2160-2182, U+2185-2188)
        // and the Other_Alphabetic points (the combining marks U+0345,
        // U+05B0-05BD, U+064B-0657, …, U+FB1E) — and the pin's loop never
        // rejects an astral code point at all, its two units being surrogates
        // which are never letters, where Rust's does. The answers agree
        // anyway, and that is what was measured: every one of the divergent
        // code points fails the pin's `double.TryParse` where the pin's loop
        // passes it, and this loop stops it here — all of them in six shapes,
        // zero answer differences (docs/found/Q354.md records the reading;
        // the table is `the_divergent_alphabetic_shapes_answer_as_the_pin_does`).
        if c.is_alphabetic() && c != 'e' && c != 'E' {
            return None;
        }
    }
    if t.is_empty() {
        return None;
    }
    // The pin's parse requires a digit in the mantissa — the text before the
    // first 'e'/'E': measured on its own methods at the pin, ".", "-.", "+.",
    // ".e5", ".E5", "-.e5", "e5" and the Unicode-digit forms all fail
    // `double.TryParse`, while ".5", "5." and "5.e5" carry a digit there. A
    // digit in the exponent alone does not do: ".e5" carries the '5' and
    // still fails, and [`normalize_float_text`]'s zero insertion would read
    // it as "0.e5" and answer 0 where the pin keeps its failure value (the
    // zero vector or the identity). Rust's parse reads no digit but an ASCII
    // one, so the ASCII test states the pin's requirement.
    let end = t.find(['e', 'E']).unwrap_or(t.len());
    if !t[..end].bytes().any(|b| b.is_ascii_digit()) {
        return None;
    }
    let normalized = normalize_float_text(t);
    let d = normalized.parse::<f64>().ok()?;
    let f = d as f32;
    if f.is_infinite() {
        return None;
    }
    Some(f)
}

/// `Encoding.TryParseLslVector` (178-190): the tuple split, at least three
/// parts, and the first three parse — a vector takes the first three parts
/// of any longer list, as the comment at 172-177 states. `GetVector3Item`
/// (LSLList.cs 345-366) reads a string element through this and keeps
/// `Vector3.Zero` on the failure; the bridge answers the failure as `None`
/// and the handler the zero.
pub fn try_parse_lsl_vector(text: &str) -> Option<[f32; 3]> {
    let sanitized = text.replace(['<', '>'], "");
    let split = split_lsl_tuple(&sanitized);
    if split.len() < 3 {
        return None;
    }
    let x = try_parse_framework_single(split[0])?;
    let y = try_parse_framework_single(split[1])?;
    let z = try_parse_framework_single(split[2])?;
    Some([x, y, z])
}

/// `Encoding.TryParseLslRotation` (192-202): the same split and first three,
/// and then either the fourth part or the constructor's W. Exactly three
/// parts answer `Quaternion(x, y, z)` the way the body writes it: W is
/// `sqrt(1 - x*x - y*y - z*z)` when that sum is above zero and 0 at or below
/// it, the arithmetic float end to end as the C# runs it. The threshold is
/// zero here — the libomv three-component constructor's 1e-6
/// ([`super::omv::quaternion_try_parse`]) is the autocast path's, not this
/// body's. Four or more parts read the fourth; `GetQuaternionItem`
/// (LSLList.cs 368-389) keeps `Quaternion.Identity` on the failure.
pub fn try_parse_lsl_rotation(text: &str) -> Option<[f32; 4]> {
    let sanitized = text.replace(['<', '>'], "");
    let split = split_lsl_tuple(&sanitized);
    if split.len() < 3 {
        return None;
    }
    let x = try_parse_framework_single(split[0])?;
    let y = try_parse_framework_single(split[1])?;
    let z = try_parse_framework_single(split[2])?;
    if split.len() == 3 {
        let xyzsum = 1.0f32 - x * x - y * y - z * z;
        let w = if xyzsum > 0.0 { xyzsum.sqrt() } else { 0.0 };
        return Some([x, y, z, w]);
    }
    let w = try_parse_framework_single(split[3])?;
    Some([x, y, z, w])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The UTF-16 units of a string, as the C# string indexes them.
    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// The two halves as one call, the shape the probe tables and the earlier
    /// review rounds measured: the target built per call, the scan unbounded.
    /// The walk itself builds each target once and shares one bounded total
    /// across the scans.
    fn culture_index_of(source: &[u16], ds: &[u16]) -> Option<usize> {
        let target = culture_target(ds);
        let mut steps = 0u64;
        culture_search(source, &target, &mut steps, u64::MAX)
    }

    /// The work bound's contract (`script.parse-search-steps`): the scan
    /// stops the moment the running total passes the cap and answers `None`,
    /// the same answer as "no match", so the caller reads the counter to tell
    /// the two apart; the step past the cap is the last one counted. Under a
    /// cap no input can reach the scan runs to its answer, and the wrapper
    /// over [`culture_target`] and [`culture_search`] answers the positions
    /// the probe tables measure.
    #[test]
    fn the_search_bound_stops_the_scan_and_the_counter_tells() {
        // The review's shape in miniature: a run of 'a' against a longer run
        // of 'a' ending in 'b' never matches, and a cap of 8 stops inside the
        // first start position — the outer step, then an inner step and a
        // refetch step per compared code point.
        let src = units(&"a".repeat(64));
        let target = culture_target(&units(&format!("{}b", "a".repeat(64))));
        let mut steps = 0u64;
        let stopped = culture_search(&src, &target, &mut steps, 8);
        assert_eq!(stopped, None);
        assert_eq!(steps, 9, "the scan stops at the step past the cap");
        // The same scan under the unbounded cap runs to its answer.
        let mut steps = 0u64;
        let found = culture_search(&src, &target, &mut steps, u64::MAX);
        assert_eq!(found, None);
        assert!(steps > 9, "the unbounded scan does more work: {steps}");
        // A cap the input stays inside answers the position.
        let mut steps = 0u64;
        let found = culture_search(
            &units("aaabaaa"),
            &culture_target(&units("ba")),
            &mut steps,
            1000,
        );
        assert_eq!(found, Some(3));
        assert!(steps < 1000);
        // The wrapper answers the same the probe tables carry.
        assert_eq!(
            culture_index_of(&units("a\u{200B}b"), &units("ab")),
            Some(0)
        );
    }

    /// probe1, the review probe and fixprobe2 (docs/found/Q362.md): the
    /// culture-aware IndexOf answers on the ignorable shapes — delimiters
    /// whose ignorable characters run past the end of the source, the
    /// vacuous all-ignorable match, the empty source the walk reaches
    /// mid-walk, and the astral offsets the UTF-16 walk makes. Every row
    /// re-answered the same under the en-US culture the recording runs under.
    #[test]
    fn the_index_of_probes_answer_the_same() {
        let cases: &[(&str, &str, Option<usize>)] = &[
            ("a\u{200B}b", "ab", Some(0)),
            ("xxa\u{200B}bxx", "ab", Some(2)),
            ("\u{200B}ab", "ab", Some(1)),
            ("a\u{200B}\u{200B}b", "ab", Some(0)),
            ("ab", "a\u{200B}b", Some(0)),
            ("a\u{200D}b", "ab", Some(0)),
            ("a\u{200C}b", "ab", Some(0)),
            ("a\u{FEFF}b", "ab", Some(0)),
            ("a\u{0000}b", "ab", Some(0)),
            ("a\u{00A0}b", "ab", None),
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
            // The astral offsets, in units (fixprobe2 Part X measured the
            // first; the review probe's case C walked the second through the
            // Phlox engine).
            ("\u{1F600}a", "a", Some(2)),
            ("a\u{1F600}b", "\u{1F600}", Some(1)),
        ];
        for (src, ds, want) in cases {
            assert_eq!(
                culture_index_of(&units(src), &units(ds)),
                *want,
                "src {src:?} ds {ds:?}"
            );
        }
    }

    /// The canonical-decomposition model, every row measured on the pin's
    /// .NET 10 (review probe Part I, fixprobe2 Part X, verify probe Part Y2)
    /// and re-measured under the en-US culture the recording runs under in
    /// the 2026-12-08 round, every row answering the same (docs/found/Q362.md):
    /// a precomposed code point matches its decomposition and the reverse, a
    /// Hangul syllable matches its jamo, a match may not end with an
    /// unconsumed decomposition or with a rejecting code point after it,
    /// ignorables do not reject, and case, ligatures, the micro sign and the
    /// compatibility forms stay distinct.
    #[test]
    fn the_decomposed_comparison_answers_like_the_runtime() {
        let cases: &[(&str, &str, Option<usize>)] = &[
            // Part I: the decomposition equivalences and their near misses.
            ("a\u{E9}z", "e\u{301}", Some(1)),
            ("a\u{E9}z", "\u{E9}", Some(1)),
            ("ae\u{301}z", "\u{E9}", Some(1)),
            ("ae\u{301}z", "e\u{301}", Some(1)),
            ("a\u{301}b", "ab", None),
            ("a\u{FB01}b", "ab", None),
            ("a\u{FB01}b", "\u{FB01}", Some(1)),
            ("a\u{DF}b", "ss", None),
            ("a\u{DF}b", "\u{DF}", Some(1)),
            ("stra\u{DF}e", "strasse", None),
            ("strasse", "stra\u{DF}e", None),
            ("a\u{FF41}b", "ab", None),
            ("a\u{E6}b", "aeb", None),
            ("a\u{130}b", "ib", None),
            ("a\u{130}b", "I\u{307}", Some(1)),
            ("a\u{130}b", "\u{130}", Some(1)),
            ("a\u{131}b", "ab", None),
            ("a\u{301}", "\u{E9}", None),
            ("a\u{301}e", "e\u{301}", None),
            ("a\u{1E1B}b", "ae\u{323}\u{301}", None),
            ("a\u{E9}z", "E\u{301}", None),
            ("a\u{C9}z", "e\u{301}", None),
            ("a\u{C9}z", "E\u{301}", Some(1)),
            ("\u{216B}", "XII", None),
            ("a\u{B5}b", "a\u{3BC}b", None),
            ("a\u{127}b", "ab", None),
            // The two private-use points are not ignorable (fixprobe2
            // measured them -1); U+E0001 is, and the review's case B
            // delimiter is the ignorable one.
            ("a\u{E001}b", "ab", None),
            ("abZY", "a\u{E0001}b", Some(0)),
            // Part X: reordered marks do not match, Hangul matches its jamo
            // in both directions, the tilde-below e does too, and an
            // ignorable inside the delimiter's own span still matches.
            ("a\u{301}\u{323}b", "a\u{323}\u{301}b", None),
            ("a\u{AC00}b", "a\u{1100}\u{1161}b", Some(0)),
            ("a\u{1100}\u{1161}b", "a\u{AC00}b", Some(0)),
            ("a\u{B098}b", "a\u{1102}\u{1161}b", Some(0)),
            ("a\u{1E1B}b", "ae\u{330}b", Some(0)),
            ("ae\u{330}b", "a\u{1E1B}b", Some(0)),
            ("a\u{E9}z", "e\u{301}\u{200B}", Some(1)),
            ("a\u{E9}\u{200B}z", "e\u{301}", Some(1)),
            ("a\u{FB01}b", "\u{FB01}", Some(1)),
            // Part Y2: the acceptance edges — a match may not end with an
            // unconsumed decomposition or with a rejecting code point after
            // it, and an ignorable after the match does not reject.
            ("ae\u{301}", "e", None),
            ("ae\u{301}z", "e\u{301}", Some(1)),
            ("e\u{301}", "e", None),
            ("\u{301}ab", "ab", Some(1)),
            ("a\u{200B}\u{301}b", "ab", None),
            ("ae\u{200B}z", "e", Some(1)),
            ("a\u{E9}", "e", None),
            ("a\u{E9}", "\u{E9}", Some(1)),
            ("a\u{AC00}", "a\u{AC01}", None),
        ];
        for (src, ds, want) in cases {
            assert_eq!(
                culture_index_of(&units(src), &units(ds)),
                *want,
                "src {src:?} ds {ds:?}"
            );
        }
    }

    /// fixprobe2 Part S: every code point of the earlier table's claims is
    /// skipped between "a" and "b" and on the delimiter side, every probed
    /// non-ignorable one stops the match. The full 962-code-point table's
    /// shape is asserted in dotnet_tables.rs, and the en-US round re-scanned
    /// every code point under the recording's culture: the same 962.
    #[test]
    fn the_probed_ignorable_set_is_the_one_implemented() {
        let ignorable: &[u32] = &[
            0x0000, 0x00AD, 0x034F, 0x0600, 0x0601, 0x0602, 0x0603, 0x0604, 0x0605, 0x061C, 0x06DD,
            0x070F, 0x0890, 0x0891, 0x08E1, 0x08E2, 0x110BD, 0x110CD, 0x17B4, 0x17B5, 0x180B,
            0x180C, 0x180D, 0x180E, 0x200B, 0x200C, 0x200D, 0x200E, 0x200F, 0x202A, 0x202B, 0x202C,
            0x202D, 0x202E, 0x2060, 0x2061, 0x2062, 0x2063, 0x2064, 0x2066, 0x2067, 0x2068, 0x2069,
            0x206A, 0x206B, 0x206F, 0x1BCA0, 0x1BCA3, 0x1D16D, 0x1D173, 0xE0001, 0xE0020, 0xE0040,
            0xE007F, 0xFE00, 0xFE01, 0xFEFF,
        ];
        for &c in ignorable {
            let src = units(&format!("a{}b", char::from_u32(c).expect("a code point")));
            assert_eq!(
                culture_index_of(&src, &units("ab")),
                Some(0),
                "U+{c:05X} source side"
            );
            let ds = units(&format!("a{}b", char::from_u32(c).expect("a code point")));
            assert_eq!(
                culture_index_of(&units("ab"), &ds),
                Some(0),
                "U+{c:05X} delimiter side"
            );
        }
        let not: &[u32] = &[
            0x0009, 0x0020, 0x08E3, 0x101FD, 0x1D164, 0x2065, 0xE0000, 0xE001, 0xE0002,
        ];
        for &c in not {
            let src = units(&format!("a{}b", char::from_u32(c).expect("a code point")));
            assert_eq!(culture_index_of(&src, &units("ab")), None, "U+{c:05X}");
        }
    }

    /// Review probe Part C and the en-US round: the ToUpper/ToLower of the
    /// probed strings under the recording's culture, in code units. ß, ﬁ, ﬀ,
    /// İ (upper), ı (lower), ŀ, ǰ, ΐ and ﬅ stay themselves; ẞ lowercases to
    /// ß and ſ, ǅ, ǃ, ａ and ẛ uppercase as the table holds; ς and Σ map as
    /// Greek does. The full scan under both cultures found en-US differing
    /// from the invariant table at exactly U+0130 (ToLower gives a plain
    /// "i", no combining dot) and U+0131 (ToUpper gives "I"); the recording
    /// keeps the en-US answers (docs/found/Q362.md).
    #[test]
    fn the_case_mapping_probes_answer_the_same() {
        let cases: &[(&str, &str, &str)] = &[
            // (input, en-US ToUpper, en-US ToLower)
            ("stra\u{DF}e", "STRA\u{DF}E", "stra\u{DF}e"),
            ("\u{130}stanbul", "\u{130}STANBUL", "istanbul"),
            ("\u{130}", "\u{130}", "i"),
            ("\u{131}", "I", "\u{131}"),
            ("\u{FB01}", "\u{FB01}", "\u{FB01}"),
            ("\u{FB00}", "\u{FB00}", "\u{FB00}"),
            ("\u{DF}", "\u{DF}", "\u{DF}"),
            ("\u{1E9E}", "\u{1E9E}", "\u{DF}"),
            ("\u{3C2}", "\u{3A3}", "\u{3C2}"),
            ("\u{3A3}", "\u{3A3}", "\u{3C3}"),
            ("\u{B5}", "\u{39C}", "\u{B5}"),
            ("\u{149}", "\u{149}", "\u{149}"),
            ("\u{1C5}", "\u{1C4}", "\u{1C6}"),
            ("\u{1C6}", "\u{1C4}", "\u{1C6}"),
            ("\u{1F0}", "\u{1F0}", "\u{1F0}"),
            ("\u{390}", "\u{390}", "\u{390}"),
            ("\u{FF41}", "\u{FF21}", "\u{FF41}"),
            ("i\u{307}", "I\u{307}", "i\u{307}"),
            ("\u{1F3}", "\u{1F1}", "\u{1F3}"),
            ("\u{17F}", "S", "\u{17F}"),
            ("\u{1D5}", "\u{1D5}", "\u{1D6}"),
            ("\u{216B}", "\u{216B}", "\u{217B}"),
            ("\u{212B}", "\u{212B}", "\u{E5}"),
            ("\u{13A0}", "\u{13A0}", "\u{AB70}"),
            ("\u{1E9B}", "\u{1E60}", "\u{1E9B}"),
            ("\u{C5}", "\u{C5}", "\u{E5}"),
            ("\u{FB05}", "\u{FB05}", "\u{FB05}"),
        ];
        for (input, up, lo) in cases {
            assert_eq!(to_upper(input), *up, "ToUpper {input:?}");
            assert_eq!(to_lower(input), *lo, "ToLower {input:?}");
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

    /// probe1/probe2 and the en-US round: the float.TryParse answers under
    /// the default styles. The word rows are the en-US answers the recording
    /// now runs under: "nan" stays, the word "infinity" is rejected (the
    /// invariant columns of probe1 recorded it answering), and the "∞"
    /// symbol answers the infinities with its sign.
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
            ("infinity", None),
            ("INF", None),
            ("+Infinity", None),
            ("-Infinity", None),
            ("NaN", Some(f32::NAN)),
            ("nan", Some(f32::NAN)),
            ("NAN", Some(f32::NAN)),
            ("\u{221E}", Some(f32::INFINITY)),
            ("+\u{221E}", Some(f32::INFINITY)),
            ("-\u{221E}", Some(f32::NEG_INFINITY)),
            ("\u{221E}5", None),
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

    /// The args-name comparison must agree with building the lowered string,
    /// including at the culture-sensitive points the tables hold (U+0130 now
    /// lowercases, U+0131 stays) and at the identity points (sharp s).
    #[test]
    fn the_lowered_name_comparison_agrees_with_the_lowered_string() {
        for text in [
            "keepnulls",
            "KEEPNULLS",
            "KeepNulls",
            "keepnulls ",
            "keepnull",
            "",
            "\u{3a3}",
            "\u{3a3}\u{3a3}",
            "\u{3c3}",
            "\u{3c2}",
            "\u{130}",
            "\u{131}",
            "\u{130}stanbul",
            "\u{df}",
            "STRASSE",
            "\u{1e9e}",
            "a\u{301}b",
        ] {
            for target in [
                "keepnulls",
                "trimstrings",
                "maxsplits",
                "capitalize",
                "autocast",
                "\u{3c3}",
                "\u{130}",
                "\u{df}",
                "a\u{301}b",
            ] {
                assert_eq!(
                    to_lower_is(text, target),
                    to_lower(text) == target,
                    "{text:?} against {target:?}"
                );
            }
        }
    }

    /// The two mantissa branches of the scientific form, against the probed grid.
    ///
    /// [`float_text`] builds the mantissa by taking Rust's `{:e}` digits, dropping
    /// the point and splitting at the first character, so it has a one-digit branch
    /// and a many-digit one, and the recording reaches only the first. Its twenty
    /// float elements are fifteen inside `-4..9` and take the fixed form, and the
    /// five outside it are all `0.00001`, whose probed text is the one-digit
    /// "1E-05"; the only other value this row's own tests push into the scientific
    /// form is the `1e20` of `the_openmetaverse_elements_render_their_override`. A
    /// port that wrote the first digit and dropped the rest therefore passed every
    /// test in the tree, which is what mutating that branch showed: the whole
    /// workspace was green under it, the one failure being the Jolt config oracle,
    /// which reads a different pin, fails the same way with the branch in place and
    /// cannot reach this file.
    ///
    /// The expected texts are not this port's. They are the en-US column of the
    /// float formatting grid `the_single_tostring_grid_answers_the_same` holds in
    /// `functions/mod.rs`: 729 values probed from .NET 10.0.15 under
    /// `CultureInfo("en-US", false)`, the culture the pin's region sets. Each case
    /// below cites the grid's own input spelling and the f32 bits it was probed
    /// under, so the text can be found in the tree rather than taken on trust. The
    /// grid carries no negative many-digit row — its five negative en-US texts are
    /// "-0", "-2.25", "-12345678", "-∞" and "-1E+10", the last being the grid's
    /// only negative scientific row — so the sign is held by that row and the
    /// many-digit form by the two positive ones, and the second assertion in the
    /// loop is what joins the two: `single_text` is the same .NET call under the
    /// same culture, and the grid pins it across all 729 rows.
    #[test]
    fn float_text_answers_the_probed_scientific_forms() {
        // The grid's input spelling, its f32 bits and its en-US text, in that
        // order on each line.
        const CASES: [(f32, &str); 9] = [
            (9.999999e-5, "9.999999E-05"), // 9.999999E-5, 38D1B716: many digits below -4
            (-1e10, "-1E+10"), // -1e10, D01502F9: the grid's only negative scientific row
            (9.999999e-4, "0.0009999999"), // 9.999999E-4, 3A83126E: the same digits, fixed side
            (1e8, "100000000"), // 1E8, 4CBEBC20: the boundary's fixed side
            (1e9, "1E+09"),    // 1E9, 4E6E6B28: the boundary's scientific side
            (f32::MAX, "3.4028235E+38"), // 3.4028235E38, 7F7FFFFF: the widest, many digits
            (1e-5, "1E-05"),   // 1E-5, 3727C5AC: the shape the recording reaches
            (1e20, "1E+20"),   // 1E20, 60AD78EC: the shape this row's own test reaches
            (-0.0, "-0"),      // -0, 80000000: the sign of a zero
        ];
        for (value, text) in CASES {
            assert_eq!(
                float_text(value),
                text,
                "the grid's en-US text for {value:?} is {text}"
            );
            assert_eq!(
                float_text(value),
                super::super::single_text(value, true),
                "the two ports of one .NET call part company at {value:?}"
            );
        }
    }
    /// `Encoding.CastToFloat` (85-118) from the source and the plan's section
    /// 1: the regex arms, the appends, the en-US parse and the .NET 10
    /// overflow answer. The rows the row's own grammar decides — hex is not
    /// the grammar's, the words are not either, and "1e39" is the infinity
    /// the catch at 111-116 would have stored.
    #[test]
    fn the_cast_to_float_arms_answer() {
        let cases: &[(&str, f32)] = &[
            ("3.5", 3.5),
            ("+5", 5.0),
            ("-7", -7.0),
            (".5", 0.5),
            ("5.", 5.0),
            ("1e5", 100000.0),
            ("1E+5", 100000.0),
            ("1e-5", 0.00001),
            // The exponent group needs its digits: "1e" matches "1" alone.
            ("1e", 1.0),
            ("1e+", 1.0),
            // The .NET 10 overflow answers, as the plan's section 1 states.
            ("1e39", f32::INFINITY),
            ("-1e39", f32::NEG_INFINITY),
            ("1e999", f32::INFINITY),
            // The overflow without an exponent: the 41-digit text is 1e40,
            // past the Single's greatest magnitude (3.4e38). The 24-nines
            // text is 1e24 and inside the range, as the first probe showed.
            ("999999999999999999999999", 1e24),
            ("10000000000000000000000000000000000000000", f32::INFINITY),
            // The regex arms stop where the grammar does.
            ("0x1F", 0.0),
            ("abc", 0.0),
            ("", 0.0),
            ("  12", 12.0),
            ("- 5", 0.0),
            // The leading '+' strip happens before the regex, so "+ 5" is
            // " 5" to it and answers 5.
            ("+ 5", 5.0),
            ("1,000", 1.0),
            ("inf", 0.0),
            ("nan", 0.0),
            ("1.2.3", 1.2),
            ("  +.5", 0.5),
            ("++5", 5.0),
            ("1.5e", 1.5),
            ("-", 0.0),
            ("+.", 0.0),
            ("0.0", 0.0),
        ];
        for (text, want) in cases {
            let got = cast_to_float(text);
            assert!(
                got.to_bits() == want.to_bits(),
                "text {text:?}: Ferroan {got:?}, the C# grammar says {want:?}"
            );
        }
        // The negative zero keeps its sign: float.Parse("-0.0") answers it,
        // and the text that reaches the parse carries the sign.
        assert!(cast_to_float("-0").is_sign_negative());
        assert!(cast_to_float("-0.4").is_sign_negative());
    }

    /// `Encoding.TryParseLslVector` (178-190): the tuple split, the first
    /// three of any longer list, and the Framework single parse inside — the
    /// overflow rejection at 224 is the row that tells this parser apart
    /// from `CastToFloat`, which answers the infinity.
    #[test]
    fn the_lsl_vector_parse_answers() {
        assert_eq!(try_parse_lsl_vector("<1, 2, 3>"), Some([1.0, 2.0, 3.0]));
        assert_eq!(try_parse_lsl_vector("1, 2, 3"), Some([1.0, 2.0, 3.0]));
        assert_eq!(try_parse_lsl_vector("<1,2,3>"), Some([1.0, 2.0, 3.0]));
        assert_eq!(
            try_parse_lsl_vector("<1.5, -2.25, 3e2>"),
            Some([1.5, -2.25, 300.0])
        );
        // A vector takes the first three parts of any longer list.
        assert_eq!(try_parse_lsl_vector("<1, 2, 3, 4>"), Some([1.0, 2.0, 3.0]));
        // The parts trim.
        assert_eq!(
            try_parse_lsl_vector(" < 1 , 2 , 3 > "),
            Some([1.0, 2.0, 3.0])
        );
        // Too few parts, a bad part, an empty part.
        assert_eq!(try_parse_lsl_vector("<1, 2>"), None);
        assert_eq!(try_parse_lsl_vector("<a, 2, 3>"), None);
        assert_eq!(try_parse_lsl_vector(""), None);
        assert_eq!(try_parse_lsl_vector(",, "), None);
        assert_eq!(try_parse_lsl_vector("<<1>>,,2,,3"), None);
        // The parts the pin's parse fails for a mantissa with no digit in it
        // (measured on its own methods): the bare dot and the dot before an
        // exponent. The zero insertion the normalizer does would have
        // answered 0 for them without the digit guard.
        assert_eq!(try_parse_lsl_vector("<., 2, 3>"), None);
        assert_eq!(try_parse_lsl_vector("<-, 0, 0>"), None);
        assert_eq!(try_parse_lsl_vector("<.e5, 0, 0>"), None);
        assert_eq!(try_parse_lsl_vector("<-.e5, 0, 0>"), None);
        // The dot shapes the pin does take carry a digit and still parse.
        assert_eq!(try_parse_lsl_vector("<.5, 2, 3>"), Some([0.5, 2.0, 3.0]));
        assert_eq!(try_parse_lsl_vector("<5., 0, 0>"), Some([5.0, 0.0, 0.0]));
        assert_eq!(
            try_parse_lsl_vector("<5.e5, 0, 0>"),
            Some([500000.0, 0.0, 0.0])
        );
        // The letters the Framework parse refuses, hex included.
        assert_eq!(try_parse_lsl_vector("<0x10, 0, 0>"), None);
        assert_eq!(try_parse_lsl_vector("<1inf, 0, 0>"), None);
        // The overflow rejection: the same text CastToFloat answers the
        // infinity for, this parser fails (TryParseFrameworkSingle 224).
        assert_eq!(try_parse_lsl_vector("<1e39, 0, 0>"), None);
        // The exact-case words the body reads first.
        let nan = try_parse_lsl_vector("<NaN, 0, 0>").expect("NaN part");
        assert!(nan[0].is_nan());
        assert_eq!(
            try_parse_lsl_vector("<Infinity, 0, 0>"),
            Some([f32::INFINITY, 0.0, 0.0])
        );
        assert_eq!(
            try_parse_lsl_vector("<-Infinity, 0, 0>"),
            Some([f32::NEG_INFINITY, 0.0, 0.0])
        );
        // The ∞ symbol .NET 10 takes and Framework did not: the widened
        // value is the infinity the IsInfinity check rejects.
        assert_eq!(try_parse_lsl_vector("<\u{221E}, 0, 0>"), None);
    }

    /// `Encoding.TryParseLslRotation` (192-202): the same first three, then
    /// the body's own W — sqrt of 1-x²-y²-z² above zero, 0 at or below — and
    /// the fourth part when there is one. The threshold is zero here, not
    /// the libomv constructor's 1e-6.
    #[test]
    fn the_lsl_rotation_parse_answers() {
        assert_eq!(
            try_parse_lsl_rotation("<0, 0, 0>"),
            Some([0.0, 0.0, 0.0, 1.0])
        );
        // xyzsum is exactly 0: W is 0, not sqrt(0) through another path.
        assert_eq!(
            try_parse_lsl_rotation("<1, 0, 0>"),
            Some([1.0, 0.0, 0.0, 0.0])
        );
        // xyzsum is below zero: W is 0.
        assert_eq!(
            try_parse_lsl_rotation("<2, 0, 0>"),
            Some([2.0, 0.0, 0.0, 0.0])
        );
        // xyzsum is 0.25: W is sqrt(0.25) = 0.5.
        assert_eq!(
            try_parse_lsl_rotation("<0.5, 0.5, 0.5>"),
            Some([0.5, 0.5, 0.5, 0.5])
        );
        assert_eq!(
            try_parse_lsl_rotation("<0, 0, 0, 1>"),
            Some([0.0, 0.0, 0.0, 1.0])
        );
        assert_eq!(
            try_parse_lsl_rotation("<1, 2, 3, 4>"),
            Some([1.0, 2.0, 3.0, 4.0])
        );
        // Four or more parts read the fourth and drop the rest.
        assert_eq!(
            try_parse_lsl_rotation("<1, 2, 3, 4, 5>"),
            Some([1.0, 2.0, 3.0, 4.0])
        );
        assert_eq!(try_parse_lsl_rotation("<1, 2>"), None);
        assert_eq!(try_parse_lsl_rotation("<1, 2, 3, >"), None);
        assert_eq!(try_parse_lsl_rotation("<1, 2, 3, x>"), None);
        assert_eq!(try_parse_lsl_rotation("<1e39, 0, 0, 0>"), None);
        // The mantissa-less parts fail the same way as in the vector parse,
        // and a fourth part with none fails where the third would not be read.
        assert_eq!(try_parse_lsl_rotation("<., 0, 0>"), None);
        assert_eq!(try_parse_lsl_rotation("<.e5, 0, 0>"), None);
        assert_eq!(try_parse_lsl_rotation("<0, 0, 0, .>"), None);
    }

    /// The six-digit joins `GetLSLStringItem` reads (LSLList.cs 447-456):
    /// the components' `Fixed(f, "F6")` texts, the -0 rule and the invariant
    /// specials inside the join.
    #[test]
    fn the_six_digit_joins_answer() {
        assert_eq!(
            vector_fixed_six([1.5, -2.25, 3.0]),
            "<1.500000, -2.250000, 3.000000>"
        );
        assert_eq!(
            vector_fixed_six([0.0, -0.0, 5.0]),
            "<0.000000, 0.000000, 5.000000>"
        );
        assert_eq!(
            vector_fixed_six([f32::NAN, f32::INFINITY, f32::NEG_INFINITY]),
            "<NaN, Infinity, -Infinity>"
        );
        assert_eq!(
            quaternion_fixed_six([0.0, 0.0, 0.0, 1.0]),
            "<0.000000, 0.000000, 0.000000, 1.000000>"
        );
        assert_eq!(
            quaternion_fixed_six([-1.0, 2.0, -3.0, 0.25]),
            "<-1.000000, 2.000000, -3.000000, 0.250000>"
        );
    }

    /// The first-pass probe's table: the pin's part parse run verbatim on
    /// .NET 10 answers every row here, and so must the port (docs/found/Q354.md
    /// records the battery — the whole-runtime set scan and all 1,634 divergent
    /// and control code points in six shapes, plus the byte battery). The rows
    /// are the code points the two predicates diverge on — the letter numbers
    /// and the Other_Alphabetic points of the BMP, and the astral letters the
    /// pin's code-unit loop never sees — beside the letters both reject, the
    /// whitespace both trims, the ASCII grammar controls and the exact-case
    /// words.
    #[test]
    fn the_divergent_alphabetic_shapes_answer_as_the_pin_does() {
        let cases: &[(&str, Option<f32>)] = &[
            // The divergent BMP points: alphabetic but not letters, so the
            // pin's loop passes them and its parse refuses; this loop stops
            // them. None in every shape.
            ("\u{345}", None), // COMBINING GREEK YPOGEGRAMMENI
            ("1\u{345}5", None),
            ("1\u{5B0}", None),  // HEBREW POINT SHEVA
            ("1\u{64B}", None),  // ARABIC FATHATAN
            ("1\u{2188}", None), // ROMAN NUMERAL ONE HUNDRED THOUSAND
            ("1\u{FB1E}", None), // HEBREW POINT JUDEO-SPANISH VARIKA
            // The letter numbers, every shape: the pin's parse refuses the
            // Roman numeral even beside a digit ("1Ⅰ" measured false).
            ("\u{2160}", None), // ROMAN NUMERAL ONE
            ("1\u{2160}", None),
            ("1\u{2160}5", None),
            ("1.\u{2160}", None),
            ("\u{2160}1", None),
            ("1e\u{2160}", None),
            // The astral letters: the pin's loop indexes code units and
            // surrogates are never letters, so the pin answers through its
            // parse; this loop stops the code point. The astral non-letters
            // and the astral digit answer none on both sides for the same
            // reason — nothing parses them.
            ("1\u{10000}", None),  // LINEAR B SYLLABLE B008 A
            ("1\u{10400}", None),  // DESERET CAPITAL LETTER LONG I
            ("1\u{1D400}5", None), // MATHEMATICAL BOLD CAPITAL A
            ("\u{1D300}", None),   // MONOGRAM FOR EARTH, astral non-letter
            ("\u{1F600}", None),   // GRINNING FACE, astral non-letter
            ("1\u{1D7CE}", None),  // MATHEMATICAL BOLD DIGIT ZERO, astral Nd
            // The letters both predicates reject, and the Unicode forms the
            // pin's parse refuses (the Arabic-Indic digit is the form the
            // bare-dot measurement recorded; ∞ is the symbol .NET 10 takes
            // and the Framework's exact-case words did not).
            ("é", None),
            ("1é5", None),
            ("1ß", None),
            ("İ", None),
            ("µ1", None),
            ("١", None), // ARABIC-INDIC DIGIT ONE
            ("1١", None),
            ("1∞", None),        // INFINITY SYMBOL
            ("1\u{FFFD}", None), // the replacement character itself
            // The whitespace both trims takes: measured true on the pin, so
            // the port answers the value.
            ("1\u{A0}", Some(1.0)), // NO-BREAK SPACE
            ("\u{A0}1", Some(1.0)),
            ("1.\u{A0}", Some(1.0)),
            ("1\u{2000}", Some(1.0)), // EN QUAD
            ("\u{2000}1", Some(1.0)),
            ("1.\u{2000}", Some(1.0)),
            ("1\u{2007}", Some(1.0)), // FIGURE SPACE
            ("\u{A0}", None),         // nothing but the space trims away
            // The ASCII grammar controls: the recording's shapes and the
            // bare-dot family the digit guard states.
            ("", None),
            ("1", Some(1.0)),
            ("1.5", Some(1.5)),
            (".5", Some(0.5)),
            ("5.", Some(5.0)),
            ("5.e5", Some(500000.0)),
            ("-2e3", Some(-2000.0)),
            ("  12  ", Some(12.0)),
            ("e5", None),
            ("0x10", None),
            ("1inf", None),
            ("abc", None),
            ("hello", None),
            ("1e39", None), // the value too large for a float fails
            (".", None),
            ("1e", None),
            // The exact-case words the Framework answers before the loop.
            ("Infinity", Some(f32::INFINITY)),
            ("-Infinity", Some(f32::NEG_INFINITY)),
            // The port's answer for a comma text, which no caller can produce
            // (the split removes every comma): the pin's thousands arm
            // answers 1234.0 here and 1234567.0 for "12,34,567", measured —
            // the port's parse refuses both, the gap the doc comment bounds.
            ("1,234", None),
        ];
        for (text, want) in cases {
            assert_eq!(&try_parse_framework_single(text), want, "text {text:?}");
        }
        // The NaN word: the pin answers true with float.NaN's payload
        // (FFC00000), the port with f32::NAN's (7FC00000) — both the quiet
        // NaN, and the payload never reaches a text the engine formats
        // (docs/found/Q354.md records the reading).
        assert!(try_parse_framework_single("NaN").is_some_and(|v| v.is_nan()));
    }
}

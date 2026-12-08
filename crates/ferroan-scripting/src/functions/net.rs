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
// are behaviour, not copied code; the recorded tables live in dotnet_tables.rs
// beside this file and docs/found/Q362.md records the probes.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The .NET rules [`super::iw_parse_string2_list`] leans on: the
//! culture-aware `string.IndexOf` the delimiter search makes
//! (`LSLSystemAPI.cs` 16530), the `F6` text `llList2String` and the element
//! display read (`Encoding.Fixed`), the `int.TryParse` and `float.TryParse`
//! inside `AutoCastString`, the regex `Encoding.CastToInt` reads through, and
//! `LslConvert.FloatToInteger` under `GetLSLIntegerItem`.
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

use super::dotnet_tables::{
    CASE_LO, CASE_UP, IGNORABLE, REJECT_AFTER, case_map, decompose, in_ranges,
};

/// The code point at a unit offset, and the units it spans. An unpaired
/// surrogate stands for itself: the runtime's search never matches one, the
/// tables carry none, and the acceptance below treats it as a starter — as
/// it treats the unpaired unit a mid-pair `Substring` cut can leave (the
/// lone-surrogate shape docs/found/Q362.md records).
fn decode_at(units: &[u16], at: usize) -> (u32, usize) {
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
        // The en-US PositiveInfinitySymbol is "∞" (U+221E), and the sign
        // above is already consumed: "∞", "+∞" and "-∞" answer the two
        // infinities. The word "infinity" is not a symbol under en-US and
        // .NET rejects it (the en-US probe; the invariant shape kept the
        // word until the recording's culture moved).
        if rest == "\u{221E}" {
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
}

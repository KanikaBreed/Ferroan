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
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The fifteen string functions of P4.F1.7 follow llStringLength, llToUpper,
// llToLower, llGetSubString, llDeleteSubString, llInsertString,
// llStringTrim, llSubStringIndex, llReplaceSubString, llChar, llOrd,
// iwSubStringIndex, iwReverseString, iwChar2Int and iwInt2Char, with
// NormaliseLslRange and InLslRange. The C# source is not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The pure string functions of P4.F1.7.
//!
//! Each function follows its Phlox body in `LSLSystemAPI.cs` at the pin in
//! [REFERENCES.md](../../../../docs/REFERENCES.md). Phlox strings are .NET
//! strings, so a length, an index and a substring all count UTF-16 code
//! units; the bodies here decode the engine's UTF-8 bytes to UTF-16 units,
//! apply the body, and encode back. An unpaired surrogate survives the round
//! trip through two function calls: it leaves as its three-byte UTF-8-style
//! encoding, which the next decode reads back as the same unit, the way the
//! pin's .NET string holds it. The conversion to U+FFFD — the byte .NET's
//! UTF-8 encoder writes for one — happens only at the strict-UTF-8
//! interfaces, the say and print path in the shim, so those carry the same
//! bytes the pin's chat path does.
//!
//! The LSL integer arithmetic wraps like C# `unchecked`: a negative index has
//! the length added once, and an index that wraps stays wrapped.
//!
//! The shim (`executor.cpp`) registers these on the engine's `ll` table under
//! the name the LSL compiler imports, and on the `iw` table (D124) under both
//! the cut name SLua scripts call (`iw.ReverseString`) and the full name the
//! patched LSL compiler imports (`iw.iwReverseString`, D167).
//! `iwSubStringIndex` and `llSubStringIndex` share one entry, which
//! dispatches on arity. The four `iw` declarations are among the `iw*`
//! signatures D167's patch adds to the engine's builtins file.
//!
//! The C entry the shim calls (`ferroan_pure_call`) is in the executor
//! module, the crate's D123 boundary; every function here is safe Rust.
//!
//! Since Q432b the dispatch that calls these is generated from the markers
//! in `src/bindings/`, and the two bindings whose pin throws carry their
//! throw texts here, as the `_entry` functions below: the generated arm
//! calls them and `executor.rs` writes the text to the caller's buffer. No
//! shared file lists a binding, so the binding file is the row's own. The
//! body is too, except for the one shared edit every body needs: the `mod`
//! declaration for its module and its name in the `pub(crate) use` list of
//! `src/functions/mod.rs`, which is the path the generated dispatch calls it
//! by (`crate::functions::<rust>`).

use crate::executor::Outcome;
use ferroan_diag::{Kind, SCRIPT_REPLACE_CHARS, refuse};

/// The result of `iwSubStringIndex` when the clamped offset is past the end.
/// The pin throws `ArgumentOutOfRangeException` there and the script dies.
#[derive(Debug)]
pub(crate) struct PastEnd;

/// `llStringLength`: `str?.Length ?? 0`, in UTF-16 code units (15568).
pub(crate) fn string_length(src: &[u8]) -> i32 {
    // The engine bounds a script string by its memory limit, so the unit
    // count fits an LSL integer for every string a script can hold.
    units(src).len() as i32
}

/// `llToUpper`: `src?.ToUpper() ?? string.Empty` (15569). The pin uses the
/// current culture; the recording's harness runs it under the region's
/// `en-US` (`Culture.cs` 84, which `tools/script-oracle` sets the same
/// way), and [`case_mapped`] applies that culture's simple 1:1 mapping,
/// probed against .NET 10 over every code point
/// ([Q341.md](../../../../docs/found/Q341.md)). The invariant culture differs
/// on `U+0130` and `U+0131` only.
pub(crate) fn to_upper(src: &[u8]) -> Vec<u8> {
    mapped(src, true)
}

/// `llToLower`: `src?.ToLower() ?? string.Empty` (15570). The same casing as
/// [`to_upper`], in the lower direction.
pub(crate) fn to_lower(src: &[u8]) -> Vec<u8> {
    mapped(src, false)
}

/// `llGetSubString` (15588-15601): the range rule of section 1 of the plan,
/// over UTF-16 units. A null source is `""`; an LSL script cannot pass one.
pub(crate) fn get_sub_string(src: &[u8], start: i32, end: i32) -> Vec<u8> {
    let u = units(src);
    let len = u.len() as i32;
    let (mut start, mut end) = (start, end);
    normalise(len, &mut start, &mut end);
    let picked = if start <= end {
        let s = start.max(0);
        let e = end.min(len - 1);
        if s > e {
            return Vec::new();
        }
        u[s as usize..=(e as usize)].to_vec()
    } else {
        // Inverted: [0, end] then [start, -1].
        let mut out = Vec::new();
        if end >= 0 {
            let e = end.min(len - 1);
            out.extend_from_slice(&u[0..(e + 1) as usize]);
        }
        if start < len {
            let s = start.max(0);
            out.extend_from_slice(&u[s as usize..]);
        }
        out
    };
    bytes(&picked)
}

/// `llDeleteSubString` (15603-15616): the same range rule removes the range.
/// An inverted range keeps what lies between `end` and `start`.
pub(crate) fn delete_sub_string(src: &[u8], start: i32, end: i32) -> Vec<u8> {
    let u = units(src);
    let len = u.len() as i32;
    let (mut start, mut end) = (start, end);
    normalise(len, &mut start, &mut end);
    if start <= end {
        let s = start.max(0);
        let e = end.min(len - 1);
        if s > e {
            return src.to_vec();
        }
        let mut out = u[0..s as usize].to_vec();
        out.extend_from_slice(&u[(e + 1) as usize..]);
        bytes(&out)
    } else {
        let keep_from = end.wrapping_add(1).max(0);
        let keep_to = start.wrapping_sub(1).min(len - 1);
        if keep_from > keep_to {
            Vec::new()
        } else {
            bytes(&u[keep_from as usize..=(keep_to as usize)])
        }
    }
}

/// `llInsertString` (15618-15623): the position clamps into `[0, length]` and
/// a negative is not end-relative.
pub(crate) fn insert_string(dst: &[u8], position: i32, src: &[u8]) -> Vec<u8> {
    let mut d = units(dst);
    let s = units(src);
    let len = d.len() as i32;
    let pos = position.max(0).min(len) as usize;
    d.splice(pos..pos, s.iter().copied());
    bytes(&d)
}

/// `llStringTrim` (15807-15815): type 1 trims the head, 2 the tail, 3 both,
/// and any other type returns the string. The whitespace is the Unicode
/// whitespace the .NET `Trim` family removes.
pub(crate) fn string_trim(src: &[u8], trim_type: i32) -> Vec<u8> {
    let u = units(src);
    let kept = match trim_type {
        1 => trim_while(&u, true, false),
        2 => trim_while(&u, false, true),
        3 => trim_while(&u, true, true),
        _ => u,
    };
    bytes(&kept)
}

/// `llSubStringIndex` (15626-15627): `source?.IndexOf(pattern, Ordinal)`.
pub(crate) fn sub_string_index(source: &[u8], pattern: &[u8]) -> i32 {
    let s = units(source);
    let p = units(pattern);
    found(&s, &p, 0, false)
}

/// The largest result [`replace_sub_string`] builds, in UTF-16 code units.
/// The pin builds it with no cap — `LSLSystemAPI.cs` 15681-15731 appends to
/// a `StringBuilder` — and the engine's memory limit bounds what a script
/// holds but not this Rust-side output: two bounded strings drive the match
/// count times the replacement length past a billion units, 40,000 hits of a
/// 40,000-unit replacement being 1.6 billion units, and Rust aborts a failed
/// allocation. Ferroan refuses past this count — the same 1,048,576
/// `FERROAN_EXECUTOR_CHUNK_BYTES` and `SAY_LIST_BYTES` use — and reports the
/// refusal on `script.replace-chars` (`docs/LIMITS.md`).
pub(crate) const REPLACE_MAX_CHARS: u64 = 1_048_576;

/// The refusals [`replace_sub_string`] returns. [`ReplaceError::Over`] is
/// past [`REPLACE_MAX_CHARS`]: `observed` is the length the result would
/// have been, in UTF-16 code units, and the readout reports it as the value
/// that crossed the cap. [`ReplaceError::CountOverflow`] is the pin's
/// `OverflowException` at a count of `i32::MIN`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReplaceError {
    Over { observed: u64 },
    CountOverflow,
}

/// `llReplaceSubString` (15681-15731): a count of 0 replaces every match, a
/// positive count replaces from the front, a negative count replaces from the
/// end, and an empty pattern or an empty source returns the source. The
/// search is ordinal. A count of `i32::MIN` throws: the pin's `Math.Abs` is
/// checked and raises `OverflowException` at `i32::MIN` (15689), after the
/// empty-input checks and before the search — even when the nonempty pattern
/// has no match. The result is bounded by [`REPLACE_MAX_CHARS`]: the length
/// it would be is computed, with saturating arithmetic, before anything is
/// built, and a result past that cap comes back as [`ReplaceError::Over`]
/// instead of an allocation a script can drive to gigabytes.
pub(crate) fn replace_sub_string(
    src: &[u8],
    pattern: &[u8],
    replacement: &[u8],
    count: i32,
) -> Result<Vec<u8>, ReplaceError> {
    let s = units(src);
    let p = units(pattern);
    if s.is_empty() || p.is_empty() {
        return Ok(src.to_vec());
    }
    // The pin's checked `Math.Abs` throws at `i32::MIN` (15689) before it
    // searches, so the count is refused here — after the empty-input
    // checks, as the pin's — and the script dies with the exception's
    // wording.
    if count == i32::MIN {
        return Err(ReplaceError::CountOverflow);
    }
    let r = units(replacement);
    let mut hits = Vec::new();
    let mut pos = 0usize;
    while let Some(at) = find_from(&s, &p, pos, false) {
        hits.push(at);
        pos = at + p.len();
    }
    if hits.is_empty() {
        return Ok(src.to_vec());
    }
    // The hits this count replaces: 0 replaces every one, a positive count
    // the first that many from the front, a negative count the last that
    // many from the end. `i32::MIN` threw above, so the unsigned absolute
    // value stays inside `i32` here.
    let replaced = match count {
        0 => hits.len(),
        c if c > 0 => (c as usize).min(hits.len()),
        c => (c.unsigned_abs() as usize).min(hits.len()),
    };
    // The length the result would be, before anything is built: the source
    // text the matches do not cover, plus what every hit adds in its place —
    // the replacement for a replaced hit, the pattern for one the count
    // leaves. Saturating, because this product is the unbounded side: the
    // engine's memory limit bounds the two input strings, not this output.
    let kept = (s.len() as u64).saturating_sub(hits.len() as u64 * p.len() as u64);
    let added = (hits.len() as u64 - replaced as u64).saturating_mul(p.len() as u64);
    let total = kept
        .saturating_add(added)
        .saturating_add(replaced as u64 * r.len() as u64);
    if total > REPLACE_MAX_CHARS {
        return Err(ReplaceError::Over { observed: total });
    }
    let mut out = Vec::with_capacity(total as usize);
    let mut pos = 0usize;
    for (i, at) in hits.iter().enumerate() {
        out.extend_from_slice(&s[pos..*at]);
        let replaces = match count {
            0 => true,
            c if c > 0 => i < c as usize,
            c => i >= hits.len().saturating_sub(c.unsigned_abs() as usize),
        };
        if replaces {
            out.extend_from_slice(&r);
        } else {
            out.extend_from_slice(&p);
        }
        pos = at + p.len();
    }
    out.extend_from_slice(&s[pos..]);
    Ok(bytes(&out))
}

/// The `llReplaceSubString` binding entry the generated dispatch calls
/// (Q432b): [`replace_sub_string`] mapped onto the outcome, with the pin's
/// throw texts. The two throws moved here from the dispatch arm, so a
/// binding's error behaviour stays beside its body.
pub(crate) fn replace_sub_string_entry(
    src: &[u8],
    pattern: &[u8],
    replacement: &[u8],
    count: i32,
) -> Outcome {
    match replace_sub_string(src, pattern, replacement, count) {
        Ok(value) => Outcome::Str(value),
        Err(ReplaceError::Over { observed }) => {
            // The bound refuses before the grow loop, so a
            // script cannot drive a multi-gigabyte allocation
            // on the script thread. The readout is
            // `script.replace-chars`; the script dies with the
            // text below, the way the pin's exception stops it
            // (the `Outcome::Throw` path). The cap is Ferroan's
            // own — the pin builds the result with no cap.
            refuse(
                SCRIPT_REPLACE_CHARS,
                Kind::Hard,
                REPLACE_MAX_CHARS,
                observed,
                "script.replace",
            );
            Outcome::Throw(
                format!(
                    "llReplaceSubString: the result would be {} UTF-16 code \
                     units, over the {} cap ({})",
                    observed, REPLACE_MAX_CHARS, SCRIPT_REPLACE_CHARS
                )
                .into(),
            )
        }
        Err(ReplaceError::CountOverflow) => {
            // The pin's checked `Math.Abs` throws at `i32::MIN`
            // (LSLSystemAPI.cs 15689), after the empty-input
            // checks and before the search, even when the
            // nonempty pattern has no match. The type and the
            // message are the pin's: the .NET 10 message of
            // `Math.Abs(int.MinValue)`, probed against the
            // runtime the pin runs on (docs/found/Q341.md).
            Outcome::Throw(
                "System.OverflowException: Negating the minimum value of a \
                 twos complement number is invalid."
                    .into(),
            )
        }
    }
}

/// `llChar` (16027-16034): a negative returns `""`, 0 returns a NUL, and any
/// other code point is the character, or `""` when the pin's
/// `ConvertFromUtf32` would throw — a surrogate value or one past U+10FFFF.
pub(crate) fn char_from_code_point(code_point: i32) -> Vec<u8> {
    if code_point < 0 {
        return Vec::new();
    }
    if code_point == 0 {
        return vec![0];
    }
    match char::from_u32(code_point as u32) {
        Some(c) => char_bytes(c),
        None => Vec::new(),
    }
}

/// `llOrd` (16036-16045): the code point at the index, a surrogate pair read
/// as one value. A negative index has the length added once; out of range is
/// 0.
pub(crate) fn ordinal_at(src: &[u8], index: i32) -> i32 {
    let u = units(src);
    if u.is_empty() {
        return 0;
    }
    let len = u.len() as i32;
    let mut index = index;
    if index < 0 {
        index = index.wrapping_add(len);
    }
    if index < 0 || index >= len {
        return 0;
    }
    let i = index as usize;
    if is_high(u[i]) && i + 1 < u.len() && is_low(u[i + 1]) {
        return pair_value(u[i], u[i + 1]);
    }
    u[i] as i32
}

/// `iwSubStringIndex` (15629-15633): either argument null is -1, which an LSL
/// script cannot produce. The offset clamps up with `Math.Max(0, offset)`, and
/// an offset past the end throws — [`PastEnd`]. A non-zero
/// `isCaseSensitive` is ordinal; zero is ordinal-ignore-case, which
/// [`same_unit`] folds the way .NET 10 does.
pub(crate) fn sub_string_index_iw(
    source: &[u8],
    pattern: &[u8],
    offset: i32,
    is_case_sensitive: i32,
) -> Result<i32, PastEnd> {
    let s = units(source);
    let p = units(pattern);
    let len = s.len() as i32;
    let off = offset.max(0);
    if off > len {
        return Err(PastEnd);
    }
    Ok(found(&s, &p, off as usize, is_case_sensitive == 0))
}

/// The `iwSubStringIndex` binding entry the generated dispatch calls
/// (Q432b): [`sub_string_index_iw`] mapped onto the outcome, with the pin's
/// past-the-end throw, which moved here from the dispatch arm.
pub(crate) fn sub_string_index_iw_entry(
    source: &[u8],
    pattern: &[u8],
    offset: i32,
    is_case_sensitive: i32,
) -> Outcome {
    match sub_string_index_iw(source, pattern, offset, is_case_sensitive) {
        Ok(at) => Outcome::Int(at),
        Err(PastEnd) => {
            // The type and the message the pin throws there, with
            // the message exactly as the recording carries it
            // (`fixtures/script-oracle/strings.txt`, the kill
            // shout's text after "stopped: ").
            Outcome::Throw(
                "System.ArgumentOutOfRangeException: Index was out of range. Must be \
                 non-negative and less than or equal to the size of the collection. \
                 (Parameter 'startIndex')"
                    .into(),
            )
        }
    }
}

/// `iwReverseString` (15788-15792): reverses UTF-16 code units, so a
/// surrogate pair swaps halves. That is Halcyon and the comment keeps it.
pub(crate) fn reverse_string(src: &[u8]) -> Vec<u8> {
    let u = units(src);
    let mut out = u.to_vec();
    out.reverse();
    bytes(&out)
}

/// `iwChar2Int` (15794-15799): reads one UTF-16 unit, not a surrogate pair.
/// A negative index has the length added once; out of range or empty is 0.
pub(crate) fn char_to_int(src: &[u8], index: i32) -> i32 {
    let u = units(src);
    if u.is_empty() {
        return 0;
    }
    let len = u.len() as i32;
    let mut index = index;
    if index < 0 {
        index = index.wrapping_add(len);
    }
    if index < 0 || index >= len {
        return 0;
    }
    u[index as usize] as i32
}

/// `iwInt2Char` (15801-15804): `""` outside `0 .. 0xFFFF`. `0xD800` is one
/// lone surrogate, which leaves as its three-byte UTF-8-style encoding and
/// reads back as `0xD800` through `iwChar2Int`, the way the pin's .NET
/// string holds it between two calls.
pub(crate) fn int_to_char(num: i32) -> Vec<u8> {
    if !(0..=0xFFFF).contains(&num) {
        return Vec::new();
    }
    bytes(&[num as u16])
}

/// `NormaliseLslRange` (15579-15586): a negative index has the length added
/// once, with C# `unchecked` wrapping.
fn normalise(length: i32, start: &mut i32, end: &mut i32) {
    if *start < 0 {
        *start = start.wrapping_add(length);
    }
    if *end < 0 {
        *end = end.wrapping_add(length);
    }
}

/// The ordinal (or case-folded) index of `pattern` in `units` at or after
/// `from`, or -1. An empty pattern is found at `from`.
fn found(units: &[u16], pattern: &[u16], from: usize, fold: bool) -> i32 {
    match find_from(units, pattern, from, fold) {
        Some(at) => at as i32,
        None => -1,
    }
}

fn find_from(units: &[u16], pattern: &[u16], from: usize, fold: bool) -> Option<usize> {
    if pattern.len() > units.len().saturating_sub(from) {
        return None;
    }
    let mut at = from;
    if !fold {
        while at + pattern.len() <= units.len() {
            if units[at..at + pattern.len()] == *pattern {
                return Some(at);
            }
            at += 1;
        }
        return None;
    }
    // The fold is the pin's comparison — `String.IndexOf` with
    // `OrdinalIgnoreCase` (`LSLSystemAPI.cs` 15632-15633) — and it reads
    // text the way .NET 10 does: a match may start at any unit offset, a
    // high/low pair on both sides compares as the one code point it is,
    // and a lone surrogate matches the units it is. Probed over every
    // case-relevant supplementary code point, all pairs, on .NET 10.0.14
    // (docs/found/Q341.md).
    if pattern.is_empty() {
        // The empty pattern is found at `from`; both callers clamp the
        // offset into the source.
        return Some(from);
    }
    while at + pattern.len() <= units.len() {
        if fold_hit(units, pattern, at) {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// The pattern found at the source's `at` under the fold: every pattern
/// character aligns with a source character. A pair on both sides is the
/// one code point it is and folds through the casing the unit fold runs;
/// everywhere else the units compare as [`same_unit`] does, so a lone
/// surrogate matches the units it is — the lone halves of a pair match at
/// the unit each is, as .NET's search found them.
fn fold_hit(units: &[u16], pattern: &[u16], at: usize) -> bool {
    let mut s = at;
    let mut p = 0usize;
    while p < pattern.len() {
        if s >= units.len() {
            return false;
        }
        if is_high(units[s])
            && s + 1 < units.len()
            && is_low(units[s + 1])
            && is_high(pattern[p])
            && p + 1 < pattern.len()
            && is_low(pattern[p + 1])
        {
            if fold_pair(units[s], units[s + 1]) != fold_pair(pattern[p], pattern[p + 1]) {
                return false;
            }
            s += 2;
            p += 2;
            continue;
        }
        if !same_unit(units[s], pattern[p]) {
            return false;
        }
        s += 1;
        p += 1;
    }
    true
}

/// One UTF-16 unit compare under `StringComparison.OrdinalIgnoreCase`,
/// which the pin uses for a zero `isCaseSensitive` (15632).
fn same_unit(a: u16, b: u16) -> bool {
    if a == b {
        return true;
    }
    // .NET 10's `OrdinalIgnoreCase` folds with the invariant casing and
    // excludes U+017F (long s) from it: the invariant upper of U+017F is
    // `S`, yet the comparison matches it with nothing but itself. Probed
    // over every pair of BMP units on .NET 10 (docs/found/Q341.md).
    a != 0x017F && b != 0x017F && fold_mapped(a) == fold_mapped(b)
}

/// One unit through .NET's invariant casing — the casing
/// `OrdinalIgnoreCase` folds with. The region's `en-US` casing
/// ([`case_mapped`]) and the invariant differ on `U+0131` in this
/// direction only: en-US maps the dotless i to `I`, the invariant leaves
/// it, and so does the fold: U+0131 is equal to nothing but itself. A
/// surrogate is not a character; it folds with nothing but itself.
fn fold_mapped(unit: u16) -> Vec<u16> {
    match char::from_u32(u32::from(unit)) {
        Some(c) => fold_code_point(c),
        None => vec![unit],
    }
}

/// One character through the fold's casing: the invariant upper, with the
/// dotless i pinned to itself (the [`fold_mapped`] comment).
fn fold_code_point(c: char) -> Vec<u16> {
    let mapped: Vec<char> = if c == '\u{131}' {
        vec![c]
    } else {
        case_mapped(c, true)
    };
    let mut out = Vec::new();
    for m in mapped {
        let mut buf = [0u16; 2];
        out.extend(m.encode_utf16(&mut buf).iter().copied());
    }
    out
}

/// One surrogate pair through the fold: the code point it is, through the
/// casing [`fold_code_point`] runs, re-encoded to units — the pair the pin's
/// comparison folds, U+10400 matching U+10428 and Adlam U+1E900 matching
/// U+1E922 (docs/found/Q341.md). A character without case round-trips to
/// the same pair, as the mathematical symbols do; the two unassigned
/// regions below fold with nothing but themselves.
fn fold_pair(high: u16, low: u16) -> Vec<u16> {
    let value = pair_value(high, low);
    if fold_unmapped(value) {
        return vec![high, low];
    }
    match char::from_u32(value as u32) {
        Some(c) => fold_code_point(c),
        // A pair's value is always a scalar value; the rule for a unit
        // that is not one holds here too.
        None => vec![high, low],
    }
}

/// True for the code points .NET 10.0.14's casing table maps but its
/// `OrdinalIgnoreCase` comparison leaves: the unassigned regions
/// U+16EA0-U+16EB8 and U+16EBB-U+16ED3. The sweep over every
/// case-relevant supplementary code point found the fold is the invariant
/// upper equality everywhere else, and only these pairs differ
/// (docs/found/Q341.md): there the pair folds with nothing but itself, as
/// the long s does in the unit fold.
fn fold_unmapped(value: i32) -> bool {
    let v = value as u32;
    (0x16EA0..=0x16EB8).contains(&v) || (0x16EBB..=0x16ED3).contains(&v)
}

fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

fn pair_value(high: u16, low: u16) -> i32 {
    0x10000 + (((high as u32 - 0xD800) << 10) + (low as u32 - 0xDC00)) as i32
}

/// `TrimStart`, `TrimEnd` and `Trim` over the units. A whitespace character
/// is a BMP unit whose character is Unicode whitespace; a surrogate is never
/// whitespace.
fn trim_while(units: &[u16], head: bool, tail: bool) -> Vec<u16> {
    let whitespace = |u: u16| -> bool {
        !is_high(u) && !is_low(u) && char::from_u32(u as u32).is_some_and(char::is_whitespace)
    };
    let mut start = 0usize;
    let mut end = units.len();
    if head {
        while start < end && whitespace(units[start]) {
            start += 1;
        }
    }
    if tail {
        while end > start && whitespace(units[end - 1]) {
            end -= 1;
        }
    }
    units[start..end].to_vec()
}

/// The code points where Rust's full case mapping is not the mapping .NET
/// applies, and the character .NET maps them to: `None` leaves the character
/// as it is. Rust's full mapping expands the sharp s to `SS`, expands the
/// ligatures and the archaic Latin, Armenian and Greek characters to several
/// characters, and lowercases `İ` to `i` with a combining dot, while .NET's
/// casing is the simple 1:1 mapping: it leaves nearly all of those alone and
/// maps the Greek iota characters one to one. The tables list every
/// divergence between `char::to_uppercase` / `char::to_lowercase` (Rust
/// 1.100) and `string.ToUpper` / `string.ToLower` under the region's `en-US`
/// culture — the culture the server sets (`Culture.cs` 84, 99-107) and the
/// recording runs — probed over every code point on 2026-12-07
/// ([Q341.md](../../../../docs/found/Q341.md)). The invariant culture, which
/// the tables followed before the recording's culture moved, differs from
/// `en-US` on `U+0130` and `U+0131` only: the invariant leaves both to
/// their own case, `en-US` maps the dotless i up to `I` and the dotted I
/// down to `i`, and the tables follow `en-US`. Question 5 of
/// [PHASE4-FUNCTIONS-PURE.md](../../../../docs/plans/PHASE4-FUNCTIONS-PURE.md)
/// owns how closely that casing matches ICU. The tail entries are code
/// points Rust 1.100's newer tables map and the pin's .NET 10 runtime
/// leaves alone: unassigned in its Unicode tables, or without a case entry
/// (`U+AB4B`, `U+AB4C`).
const CASE_UPPER: &[(u32, Option<u32>)] = &[
    (0x00DF, None),         // LATIN SMALL LETTER SHARP S
    (0x0149, None),         // LATIN SMALL LETTER N PRECEDED BY APOSTROPHE
    (0x01F0, None),         // LATIN SMALL LETTER J WITH CARON
    (0x0277, None),         // LATIN SMALL LETTER CLOSED OMEGA
    (0x027C, None),         // LATIN SMALL LETTER R WITH LONG LEG
    (0x0390, None),         // GREEK SMALL LETTER IOTA WITH DIALYTIKA AND TONOS
    (0x03B0, None),         // GREEK SMALL LETTER UPSILON WITH DIALYTIKA AND TONOS
    (0x0587, None),         // ARMENIAN SMALL LIGATURE ECH YIWN
    (0x1E96, None),         // LATIN SMALL LETTER H WITH LINE BELOW
    (0x1E97, None),         // LATIN SMALL LETTER T WITH DIAERESIS
    (0x1E98, None),         // LATIN SMALL LETTER W WITH RING ABOVE
    (0x1E99, None),         // LATIN SMALL LETTER Y WITH RING ABOVE
    (0x1E9A, None),         // LATIN SMALL LETTER A WITH RIGHT HALF RING
    (0x1F50, None),         // GREEK SMALL LETTER UPSILON WITH PSILI
    (0x1F52, None),         // GREEK SMALL LETTER UPSILON WITH PSILI AND VARIA
    (0x1F54, None),         // GREEK SMALL LETTER UPSILON WITH PSILI AND OXIA
    (0x1F56, None),         // GREEK SMALL LETTER UPSILON WITH PSILI AND PERISPOMENI
    (0x1F80, Some(0x1F88)), // GREEK SMALL LETTER ALPHA WITH PSILI AND YPOGEGRAMMENI
    (0x1F81, Some(0x1F89)), // GREEK SMALL LETTER ALPHA WITH DASIA AND YPOGEGRAMMENI
    (0x1F82, Some(0x1F8A)), // GREEK SMALL LETTER ALPHA WITH PSILI AND VARIA AND YPOGEGRAMMENI
    (0x1F83, Some(0x1F8B)), // GREEK SMALL LETTER ALPHA WITH DASIA AND VARIA AND YPOGEGRAMMENI
    (0x1F84, Some(0x1F8C)), // GREEK SMALL LETTER ALPHA WITH PSILI AND OXIA AND YPOGEGRAMMENI
    (0x1F85, Some(0x1F8D)), // GREEK SMALL LETTER ALPHA WITH DASIA AND OXIA AND YPOGEGRAMMENI
    (0x1F86, Some(0x1F8E)), // GREEK SMALL LETTER ALPHA WITH PSILI AND PERISPOMENI AND YPOGEGRAMMENI
    (0x1F87, Some(0x1F8F)), // GREEK SMALL LETTER ALPHA WITH DASIA AND PERISPOMENI AND YPOGEGRAMMENI
    (0x1F88, None),         // GREEK CAPITAL LETTER ALPHA WITH PSILI AND PROSGEGRAMMENI
    (0x1F89, None),         // GREEK CAPITAL LETTER ALPHA WITH DASIA AND PROSGEGRAMMENI
    (0x1F8A, None),         // GREEK CAPITAL LETTER ALPHA WITH PSILI AND VARIA AND PROSGEGRAMMENI
    (0x1F8B, None),         // GREEK CAPITAL LETTER ALPHA WITH DASIA AND VARIA AND PROSGEGRAMMENI
    (0x1F8C, None),         // GREEK CAPITAL LETTER ALPHA WITH PSILI AND OXIA AND PROSGEGRAMMENI
    (0x1F8D, None),         // GREEK CAPITAL LETTER ALPHA WITH DASIA AND OXIA AND PROSGEGRAMMENI
    (0x1F8E, None), // GREEK CAPITAL LETTER ALPHA WITH PSILI AND PERISPOMENI AND PROSGEGRAMMENI
    (0x1F8F, None), // GREEK CAPITAL LETTER ALPHA WITH DASIA AND PERISPOMENI AND PROSGEGRAMMENI
    (0x1F90, Some(0x1F98)), // GREEK SMALL LETTER ETA WITH PSILI AND YPOGEGRAMMENI
    (0x1F91, Some(0x1F99)), // GREEK SMALL LETTER ETA WITH DASIA AND YPOGEGRAMMENI
    (0x1F92, Some(0x1F9A)), // GREEK SMALL LETTER ETA WITH PSILI AND VARIA AND YPOGEGRAMMENI
    (0x1F93, Some(0x1F9B)), // GREEK SMALL LETTER ETA WITH DASIA AND VARIA AND YPOGEGRAMMENI
    (0x1F94, Some(0x1F9C)), // GREEK SMALL LETTER ETA WITH PSILI AND OXIA AND YPOGEGRAMMENI
    (0x1F95, Some(0x1F9D)), // GREEK SMALL LETTER ETA WITH DASIA AND OXIA AND YPOGEGRAMMENI
    (0x1F96, Some(0x1F9E)), // GREEK SMALL LETTER ETA WITH PSILI AND PERISPOMENI AND YPOGEGRAMMENI
    (0x1F97, Some(0x1F9F)), // GREEK SMALL LETTER ETA WITH DASIA AND PERISPOMENI AND YPOGEGRAMMENI
    (0x1F98, None), // GREEK CAPITAL LETTER ETA WITH PSILI AND PROSGEGRAMMENI
    (0x1F99, None), // GREEK CAPITAL LETTER ETA WITH DASIA AND PROSGEGRAMMENI
    (0x1F9A, None), // GREEK CAPITAL LETTER ETA WITH PSILI AND VARIA AND PROSGEGRAMMENI
    (0x1F9B, None), // GREEK CAPITAL LETTER ETA WITH DASIA AND VARIA AND PROSGEGRAMMENI
    (0x1F9C, None), // GREEK CAPITAL LETTER ETA WITH PSILI AND OXIA AND PROSGEGRAMMENI
    (0x1F9D, None), // GREEK CAPITAL LETTER ETA WITH DASIA AND OXIA AND PROSGEGRAMMENI
    (0x1F9E, None), // GREEK CAPITAL LETTER ETA WITH PSILI AND PERISPOMENI AND PROSGEGRAMMENI
    (0x1F9F, None), // GREEK CAPITAL LETTER ETA WITH DASIA AND PERISPOMENI AND PROSGEGRAMMENI
    (0x1FA0, Some(0x1FA8)), // GREEK SMALL LETTER OMEGA WITH PSILI AND YPOGEGRAMMENI
    (0x1FA1, Some(0x1FA9)), // GREEK SMALL LETTER OMEGA WITH DASIA AND YPOGEGRAMMENI
    (0x1FA2, Some(0x1FAA)), // GREEK SMALL LETTER OMEGA WITH PSILI AND VARIA AND YPOGEGRAMMENI
    (0x1FA3, Some(0x1FAB)), // GREEK SMALL LETTER OMEGA WITH DASIA AND VARIA AND YPOGEGRAMMENI
    (0x1FA4, Some(0x1FAC)), // GREEK SMALL LETTER OMEGA WITH PSILI AND OXIA AND YPOGEGRAMMENI
    (0x1FA5, Some(0x1FAD)), // GREEK SMALL LETTER OMEGA WITH DASIA AND OXIA AND YPOGEGRAMMENI
    (0x1FA6, Some(0x1FAE)), // GREEK SMALL LETTER OMEGA WITH PSILI AND PERISPOMENI AND YPOGEGRAMMENI
    (0x1FA7, Some(0x1FAF)), // GREEK SMALL LETTER OMEGA WITH DASIA AND PERISPOMENI AND YPOGEGRAMMENI
    (0x1FA8, None), // GREEK CAPITAL LETTER OMEGA WITH PSILI AND PROSGEGRAMMENI
    (0x1FA9, None), // GREEK CAPITAL LETTER OMEGA WITH DASIA AND PROSGEGRAMMENI
    (0x1FAA, None), // GREEK CAPITAL LETTER OMEGA WITH PSILI AND VARIA AND PROSGEGRAMMENI
    (0x1FAB, None), // GREEK CAPITAL LETTER OMEGA WITH DASIA AND VARIA AND PROSGEGRAMMENI
    (0x1FAC, None), // GREEK CAPITAL LETTER OMEGA WITH PSILI AND OXIA AND PROSGEGRAMMENI
    (0x1FAD, None), // GREEK CAPITAL LETTER OMEGA WITH DASIA AND OXIA AND PROSGEGRAMMENI
    (0x1FAE, None), // GREEK CAPITAL LETTER OMEGA WITH PSILI AND PERISPOMENI AND PROSGEGRAMMENI
    (0x1FAF, None), // GREEK CAPITAL LETTER OMEGA WITH DASIA AND PERISPOMENI AND PROSGEGRAMMENI
    (0x1FB2, None), // GREEK SMALL LETTER ALPHA WITH VARIA AND YPOGEGRAMMENI
    (0x1FB3, Some(0x1FBC)), // GREEK SMALL LETTER ALPHA WITH YPOGEGRAMMENI
    (0x1FB4, None), // GREEK SMALL LETTER ALPHA WITH OXIA AND YPOGEGRAMMENI
    (0x1FB6, None), // GREEK SMALL LETTER ALPHA WITH PERISPOMENI
    (0x1FB7, None), // GREEK SMALL LETTER ALPHA WITH PERISPOMENI AND YPOGEGRAMMENI
    (0x1FBC, None), // GREEK CAPITAL LETTER ALPHA WITH PROSGEGRAMMENI
    (0x1FC2, None), // GREEK SMALL LETTER ETA WITH VARIA AND YPOGEGRAMMENI
    (0x1FC3, Some(0x1FCC)), // GREEK SMALL LETTER ETA WITH YPOGEGRAMMENI
    (0x1FC4, None), // GREEK SMALL LETTER ETA WITH OXIA AND YPOGEGRAMMENI
    (0x1FC6, None), // GREEK SMALL LETTER ETA WITH PERISPOMENI
    (0x1FC7, None), // GREEK SMALL LETTER ETA WITH PERISPOMENI AND YPOGEGRAMMENI
    (0x1FCC, None), // GREEK CAPITAL LETTER ETA WITH PROSGEGRAMMENI
    (0x1FD2, None), // GREEK SMALL LETTER IOTA WITH DIALYTIKA AND VARIA
    (0x1FD3, None), // GREEK SMALL LETTER IOTA WITH DIALYTIKA AND OXIA
    (0x1FD6, None), // GREEK SMALL LETTER IOTA WITH PERISPOMENI
    (0x1FD7, None), // GREEK SMALL LETTER IOTA WITH DIALYTIKA AND PERISPOMENI
    (0x1FE2, None), // GREEK SMALL LETTER UPSILON WITH DIALYTIKA AND VARIA
    (0x1FE3, None), // GREEK SMALL LETTER UPSILON WITH DIALYTIKA AND OXIA
    (0x1FE4, None), // GREEK SMALL LETTER RHO WITH PSILI
    (0x1FE6, None), // GREEK SMALL LETTER UPSILON WITH PERISPOMENI
    (0x1FE7, None), // GREEK SMALL LETTER UPSILON WITH DIALYTIKA AND PERISPOMENI
    (0x1FF2, None), // GREEK SMALL LETTER OMEGA WITH VARIA AND YPOGEGRAMMENI
    (0x1FF3, Some(0x1FFC)), // GREEK SMALL LETTER OMEGA WITH YPOGEGRAMMENI
    (0x1FF4, None), // GREEK SMALL LETTER OMEGA WITH OXIA AND YPOGEGRAMMENI
    (0x1FF6, None), // GREEK SMALL LETTER OMEGA WITH PERISPOMENI
    (0x1FF7, None), // GREEK SMALL LETTER OMEGA WITH PERISPOMENI AND YPOGEGRAMMENI
    (0x1FFC, None), // GREEK CAPITAL LETTER OMEGA WITH PROSGEGRAMMENI
    (0xAB4B, None), // LATIN SMALL LETTER SCRIPT R
    (0xAB4C, None), // LATIN SMALL LETTER SCRIPT R WITH RING
    (0xFB00, None), // LATIN SMALL LIGATURE FF
    (0xFB01, None), // LATIN SMALL LIGATURE FI
    (0xFB02, None), // LATIN SMALL LIGATURE FL
    (0xFB03, None), // LATIN SMALL LIGATURE FFI
    (0xFB04, None), // LATIN SMALL LIGATURE FFL
    (0xFB05, None), // LATIN SMALL LIGATURE LONG S T
    (0xFB06, None), // LATIN SMALL LIGATURE ST
    (0xFB13, None), // ARMENIAN SMALL LIGATURE MEN NOW
    (0xFB14, None), // ARMENIAN SMALL LIGATURE MEN ECH
    (0xFB15, None), // ARMENIAN SMALL LIGATURE MEN INI
    (0xFB16, None), // ARMENIAN SMALL LIGATURE VEW NOW
    (0xFB17, None), // ARMENIAN SMALL LIGATURE MEN XEH
    (0x1DF41, None),
    (0x1DF49, None),
    (0x1DF4B, None),
    (0x1DF4E, None),
    (0x1DF52, None),
    (0x1DF69, None),
    (0x1DF6B, None),
    (0x1DF6D, None),
    (0x1DF6F, None),
    (0x1DF73, None),
    (0x1DF75, None),
    (0x1DF77, None),
    (0x1DF79, None),
    (0x1DF7B, None),
    (0x1DF7D, None),
    (0x1DF7F, None),
    (0x1DF95, None),
];
const CASE_LOWER: &[(u32, Option<u32>)] = &[
    // Under `en-US` the dotted I lowers to `i`, where Rust's full mapping
    // adds a combining dot; under the invariant culture it stayed itself.
    (0x0130, Some(0x0069)), // LATIN CAPITAL LETTER I WITH DOT ABOVE
    (0xA7DD, None),
    (0xA7E2, None),
    (0xAB6C, None),
    (0xAB6D, None),
    (0x1DF40, None),
    (0x1DF48, None),
    (0x1DF4A, None),
    (0x1DF4D, None),
    (0x1DF51, None),
    (0x1DF68, None),
    (0x1DF6A, None),
    (0x1DF6C, None),
    (0x1DF6E, None),
    (0x1DF72, None),
    (0x1DF74, None),
    (0x1DF76, None),
    (0x1DF78, None),
    (0x1DF7A, None),
    (0x1DF7C, None),
    (0x1DF7E, None),
];

/// One character through .NET's casing: the table's character when the code
/// point is one the tables cover, the full mapping's result otherwise. The
/// table's targets were probed to be one character or the identity, so a
/// character .NET leaves alone never comes back expanded.
fn case_mapped(c: char, upper: bool) -> Vec<char> {
    let table = if upper { CASE_UPPER } else { CASE_LOWER };
    let cp = c as u32;
    if let Ok(at) = table.binary_search_by_key(&cp, |&(point, _)| point) {
        return match table[at].1.and_then(char::from_u32) {
            Some(target) => vec![target],
            // A `None` target is the identity; a surrogate cannot be a
            // target, the probe never returned one.
            None => vec![c],
        };
    }
    if upper {
        c.to_uppercase().collect()
    } else {
        c.to_lowercase().collect()
    }
}

/// The case mapping of `src`: each character takes the mapping .NET applies
/// ([`case_mapped`]) — the simple 1:1 casing the pin's `ToUpper` and
/// `ToLower` run, not the expanding full mapping. An astral character
/// decodes to one character, maps and re-encodes like a BMP one: Deseret and
/// Adlam carry case pairs, and a character without case round-trips to the
/// same pair. An unpaired surrogate passes through unchanged, as
/// `char.ToUpper` leaves it.
fn mapped(src: &[u8], upper: bool) -> Vec<u8> {
    let u = units(src);
    let mut out = Vec::with_capacity(u.len());
    let mut i = 0usize;
    while i < u.len() {
        if is_high(u[i]) && i + 1 < u.len() && is_low(u[i + 1]) {
            let cp = 0x10000 + ((u[i] as u32 - 0xD800) << 10) + (u[i + 1] as u32 - 0xDC00);
            let mapped: Vec<char> = match char::from_u32(cp) {
                Some(c) => case_mapped(c, upper),
                // The pair check above rules this out.
                None => {
                    out.push(u[i]);
                    out.push(u[i + 1]);
                    i += 2;
                    continue;
                }
            };
            for m in mapped {
                let mut buf = [0u16; 2];
                out.extend(m.encode_utf16(&mut buf).iter().copied());
            }
            i += 2;
            continue;
        }
        match char::from_u32(u[i] as u32) {
            Some(c) => {
                for m in case_mapped(c, upper) {
                    let mut buf = [0u16; 2];
                    out.extend(m.encode_utf16(&mut buf).iter().copied());
                }
            }
            // An unpaired surrogate is not a character; it passes through.
            None => out.push(u[i]),
        }
        i += 1;
    }
    bytes(&out)
}

/// The engine's bytes to UTF-16 code units. The bytes are UTF-8, except
/// that an unpaired surrogate — which the pin's .NET string holds for the
/// next call to read, and a previous pure result can carry — arrives as
/// its three-byte UTF-8-style encoding, and [`bytes`] writes back the same
/// way. The runs between those encodings decode with U+FFFD for each
/// invalid sequence, the replacement .NET `Encoding.UTF8` uses; an LSL
/// string arrives as valid UTF-8.
///
/// [`super::ossl_aes`] reads the same units: the pin's AES bodies take .NET
/// strings, and its `StringToBytesNoTerm` and the strict plaintext encoder
/// both walk the units, so the port decodes the engine's bytes the same way
/// before it walks them.
pub(crate) fn units(src: &[u8]) -> Vec<u16> {
    let mut out = Vec::with_capacity(src.len());
    let mut run_start = 0usize;
    let mut i = 0usize;
    while i < src.len() {
        if let Some(unit) = surrogate_at(src, i) {
            if i > run_start {
                push_text_units(&mut out, &src[run_start..i]);
            }
            out.push(unit);
            i += 3;
            run_start = i;
        } else {
            i += 1;
        }
    }
    if run_start < src.len() {
        push_text_units(&mut out, &src[run_start..]);
    }
    out
}

/// The unit a three-byte UTF-8-style surrogate encoding at `at` carries:
/// `ED [A0-BF] [80-BF]`, the form [`bytes`] writes for an unpaired
/// surrogate and the only non-UTF-8 sequence a Ferroan string holds.
fn surrogate_at(src: &[u8], at: usize) -> Option<u16> {
    if at + 3 > src.len() {
        return None;
    }
    let (b0, b1, b2) = (src[at], src[at + 1], src[at + 2]);
    if b0 == 0xED && (0xA0..=0xBF).contains(&b1) && (0x80..=0xBF).contains(&b2) {
        Some(0xD000 | (((b1 as u16) & 0x3F) << 6) | ((b2 as u16) & 0x3F))
    } else {
        None
    }
}

/// One run of bytes between surrogate encodings, decoded the way it
/// decoded before: U+FFFD per invalid sequence, the replacement .NET
/// `Encoding.UTF8` uses.
fn push_text_units(out: &mut Vec<u16>, run: &[u8]) {
    let text = String::from_utf8_lossy(run);
    for c in text.chars() {
        let mut buf = [0u16; 2];
        out.extend(c.encode_utf16(&mut buf).iter().copied());
    }
}

/// UTF-16 code units to the engine's bytes. A surrogate pair becomes its
/// character; an unpaired surrogate becomes its three-byte UTF-8-style
/// encoding, which [`units`] decodes back to the same unit, so the pin's
/// chain — `iwInt2Char(0xD800)` read by `iwChar2Int` — keeps the unit the
/// way the pin's .NET string does. The lossy conversion to U+FFFD, the
/// byte .NET's UTF-8 encoder writes for an unpaired surrogate, happens
/// only where strict UTF-8 is required: the say and print path in the
/// shim, which is where the pin's chat bytes come from too.
fn bytes(units: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(units.len());
    let mut i = 0usize;
    while i < units.len() {
        if is_high(units[i]) && i + 1 < units.len() && is_low(units[i + 1]) {
            let value = pair_value(units[i], units[i + 1]);
            // A pair from `units` is always a valid scalar value.
            if let Some(c) = char::from_u32(value as u32) {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
                i += 2;
                continue;
            }
        }
        match char::from_u32(units[i] as u32) {
            Some(c) => {
                let mut buf = [0u8; 4];
                out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
            }
            None => {
                let unit = units[i] as u32;
                out.push(0xE0 | ((unit >> 12) & 0x0F) as u8);
                out.push(0x80 | ((unit >> 6) & 0x3F) as u8);
                out.push(0x80 | (unit & 0x3F) as u8);
            }
        }
        i += 1;
    }
    out
}

fn char_bytes(c: char) -> Vec<u8> {
    let mut buf = [0u8; 4];
    c.encode_utf8(&mut buf).as_bytes().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_length_counts_utf16_units() {
        assert_eq!(string_length(b""), 0);
        assert_eq!(string_length(b"abc"), 3);
        // One astral character is one char but two UTF-16 units, as the
        // pin's `string.Length` counts them.
        assert_eq!(string_length("\u{1F600}".as_bytes()), 2);
        assert_eq!(string_length("a\u{0301}b".as_bytes()), 3);
    }

    #[test]
    fn case_maps_the_simple_mapping() {
        assert_eq!(to_upper(b"abc"), b"ABC");
        assert_eq!(to_lower(b"ABC"), b"abc");
        assert_eq!(to_upper("a\u{E9}b".as_bytes()), "A\u{C9}B".as_bytes());
        assert_eq!(to_lower("A\u{C9}B".as_bytes()), "a\u{E9}b".as_bytes());
        // The pin's casing is the simple 1:1 mapping: the sharp s stays,
        // where Rust's full mapping expands it to SS. The first recording
        // showed it: llToUpper("straße") is STRAßE (docs/found/Q341.md),
        // and the probe agrees under the region's en-US too.
        assert_eq!(to_upper("\u{DF}".as_bytes()), "\u{DF}".as_bytes());
        assert_eq!(to_upper("stra\u{DF}e".as_bytes()), "STRA\u{DF}E".as_bytes());
        // A ligature has no case; the full mapping's expansion is not it.
        assert_eq!(to_upper("\u{FB00}".as_bytes()), "\u{FB00}".as_bytes());
        // The Greek iota characters map one to one where the full mapping
        // expands them.
        assert_eq!(to_upper("\u{1F80}".as_bytes()), "\u{1F88}".as_bytes());
        // The two code points the invariant culture and the region's en-US
        // disagree on: under en-US the runtime maps the dotless i up to I
        // and the dotted I down to i, and the tables follow the region.
        assert_eq!(to_upper("\u{131}".as_bytes()), b"I");
        assert_eq!(to_lower("\u{130}".as_bytes()), b"i");
        // An astral pair decodes, maps and re-encodes: Deseret carries case,
        // and an astral character without case round-trips.
        assert_eq!(to_upper("\u{10428}".as_bytes()), "\u{10400}".as_bytes());
        assert_eq!(to_lower("\u{10400}".as_bytes()), "\u{10428}".as_bytes());
        assert_eq!(to_upper("\u{1F600}".as_bytes()), "\u{1F600}".as_bytes());
        // A code point the pin's tables leave alone stays alone, where the
        // full mapping maps it.
        assert_eq!(to_upper("\u{1DF41}".as_bytes()), "\u{1DF41}".as_bytes());
    }

    #[test]
    fn get_sub_string_follows_the_range_rule() {
        // The plan's cases: an ordinary substring, a negative index, an
        // inverted range.
        assert_eq!(get_sub_string(b"abcde", 1, 3), b"bcd");
        assert_eq!(get_sub_string(b"abcde", -1, -1), b"e");
        // Inverted: [0, end] then [start, -1].
        assert_eq!(get_sub_string(b"abcde", 3, 1), b"abde");
        // Out of range selects nothing; a start past the end in an inverted
        // range keeps the head only.
        assert_eq!(get_sub_string(b"abc", 5, 9), b"");
        assert_eq!(get_sub_string(b"abcde", 10, 2), b"abc");
        assert_eq!(get_sub_string(b"abcde", -10, 2), b"abc");
        // Cutting an astral character in half leaves one lone surrogate,
        // which holds as its three-byte UTF-8-style encoding.
        assert_eq!(
            get_sub_string("\u{1F600}a".as_bytes(), 0, 0),
            b"\xED\xA0\xBD"
        );
    }

    #[test]
    fn delete_sub_string_removes_the_range() {
        assert_eq!(delete_sub_string(b"abcde", 1, 2), b"ade");
        assert_eq!(delete_sub_string(b"abcde", -2, -1), b"abc");
        // Inverted: what lies between end and start stays.
        assert_eq!(delete_sub_string(b"abcde", 3, 1), b"c");
        assert_eq!(delete_sub_string(b"abc", 0, 2), b"");
        // A range outside the string leaves the source.
        assert_eq!(delete_sub_string(b"abc", 5, 9), b"abc");
    }

    #[test]
    fn insert_string_clamps_the_position() {
        assert_eq!(insert_string(b"ac", 1, b"b"), b"abc");
        // A negative position is not end-relative; it clamps to 0.
        assert_eq!(insert_string(b"ac", -5, b"b"), b"bac");
        assert_eq!(insert_string(b"ac", 99, b"b"), b"acb");
    }

    #[test]
    fn string_trim_types() {
        let s = b"  ab  ";
        assert_eq!(string_trim(s, 0), s.to_vec());
        assert_eq!(string_trim(s, 1), b"ab  ");
        assert_eq!(string_trim(s, 2), b"  ab");
        assert_eq!(string_trim(s, 3), b"ab");
        assert_eq!(string_trim(s, 7), s.to_vec());
        assert_eq!(string_trim(b"\t\n a \r\n", 3), b"a");
    }

    #[test]
    fn sub_string_index_is_ordinal() {
        assert_eq!(sub_string_index(b"abcabc", b"cab"), 2);
        assert_eq!(sub_string_index(b"abc", b""), 0);
        assert_eq!(sub_string_index(b"abc", b"z"), -1);
        assert_eq!(sub_string_index(b"", b""), 0);
        assert_eq!(sub_string_index(b"abc", b"abcd"), -1);
        // The compare is ordinal: a case difference is a miss.
        assert_eq!(sub_string_index(b"abc", b"ABC"), -1);
    }

    #[test]
    fn replace_sub_string_counts() {
        let s = b"aXbXcX";
        // count 0 replaces every match.
        assert_eq!(replace_sub_string(s, b"X", b"__", 0).unwrap(), b"a__b__c__");
        // A positive count replaces from the front.
        assert_eq!(replace_sub_string(s, b"X", b"__", 1).unwrap(), b"a__bXcX");
        // A negative count replaces from the end.
        assert_eq!(replace_sub_string(s, b"X", b"__", -2).unwrap(), b"aXb__c__");
        // An empty pattern or an empty source returns the source.
        assert_eq!(replace_sub_string(b"abc", b"", b"-", 0).unwrap(), b"abc");
        assert_eq!(replace_sub_string(b"", b"X", b"-", 0).unwrap(), b"");
        // A missing pattern returns the source.
        assert_eq!(replace_sub_string(b"abc", b"z", b"-", 3).unwrap(), b"abc");
        // The replacement is empty: the matches go.
        assert_eq!(replace_sub_string(b"aXbXc", b"X", b"", 0).unwrap(), b"abc");
        // A count past the hits replaces what there is.
        assert_eq!(replace_sub_string(b"aXb", b"X", b"-", 9).unwrap(), b"a-b");
    }

    /// The bound refuses before the grow loop: the length the result would
    /// be is the kept source text plus what every replaced hit adds, and a
    /// result past [`REPLACE_MAX_CHARS`] comes back as
    /// [`ReplaceError::Over`] with that length, never as an allocation.
    /// The pin builds it with no cap (docs/found/Q341.md); this is
    /// Ferroan's own bound.
    #[test]
    fn replace_sub_string_refuses_past_the_output_cap() {
        // 2000 hits of a 1024-unit replacement in a 2100-unit source: the
        // result would be 100 kept units plus 2000×1024 replaced units —
        // 2,048,100, past the cap. The observed value separates this length
        // from the wrong products: the source length alone (2100), the hits
        // without the kept tail (2,048,000), or the hits times the pattern
        // (2000).
        let mut src = vec![b'a'; 2000];
        src.extend_from_slice(&[b'z'; 100]);
        let err = replace_sub_string(&src, b"a", &vec![b'b'; 1024], 0).unwrap_err();
        assert!(matches!(
            err,
            ReplaceError::Over {
                observed: 2_048_100
            }
        ));
        // The bound counts only the hits the count replaces: a count of -512
        // replaces the last 512 hits, so the result stays under the cap
        // where count 0 refuses. 100 kept + 1488 pattern units + 512×1024
        // replacement units = 525,876.
        let out = replace_sub_string(&src, b"a", &vec![b'b'; 1024], -512).unwrap();
        assert_eq!(out.len(), 525_876);
        // A positive count that replaces few enough hits also stays under:
        // the first 1000 replaced hits carry 1000×1024 units.
        let out = replace_sub_string(&src, b"a", &vec![b'b'; 1024], 1000).unwrap();
        assert_eq!(out.len(), 100 + 1000 * 1024 + 1000);
    }

    /// The binding entry the generated dispatch calls (Q432b): the cap
    /// refusal is reported on `script.replace-chars` — the readout the
    /// dispatch arm made before the arm moved here — and the script dies
    /// with the cap text, byte for byte the text that arm wrote. The pin
    /// builds the result with no cap (docs/found/Q341.md), so this is
    /// Ferroan's own bound and no recording carries it; this test is its
    /// proof, and it fails on a moved line that drops the readout or edits
    /// the text.
    #[test]
    fn the_replace_entry_reports_the_refusal_and_throws_the_cap_text() {
        // The input of `replace_sub_string_refuses_past_the_output_cap`:
        // the result would be 2,048,100 units, past the 1,048,576 cap.
        // The lock is the engine-path refusal test's other half: the
        // counter is process-global, and the delta below is this call's
        // only while no other test refuses under it.
        let _refusal_lock = crate::hold_replace_refusal_lock();
        let mut src = vec![b'a'; 2000];
        src.extend_from_slice(&[b'z'; 100]);
        let before = replace_char_refusals();
        let outcome = replace_sub_string_entry(&src, b"a", &vec![b'b'; 1024], 0);
        assert_eq!(
            replace_char_refusals(),
            before + 1,
            "the entry must report the refusal on script.replace-chars once"
        );
        let Outcome::Throw(text) = outcome else {
            panic!("the entry must throw the cap text, not answer a value");
        };
        assert_eq!(
            text,
            "llReplaceSubString: the result would be 2048100 UTF-16 code units, over the 1048576 cap (script.replace-chars)"
        );
    }

    /// The `script.replace-chars` refusal count in the diagnostics, the
    /// observable the readout carries. The count is process-global and the
    /// engine-path refusal test in `executor` drives it too, so callers
    /// hold `crate::hold_replace_refusal_lock` across a read-call-read;
    /// under that lock the count moves only when this call does.
    fn replace_char_refusals() -> u64 {
        for line in ferroan_diag::metrics().lines() {
            if let Some(count) = line
                .strip_prefix(
                    "ferroan_limit_hits_total{limit=\"script.replace-chars\",action=\"refuse\"} ",
                )
                .and_then(|rest| rest.trim().parse::<u64>().ok())
            {
                return count;
            }
        }
        0
    }

    /// The bound plus one past it: a result at the cap is kept, one unit
    /// over refuses. 1024 hits of a 1024-unit replacement is exactly
    /// 1,048,576 units.
    #[test]
    fn replace_sub_string_keeps_a_result_at_the_cap() {
        let src = vec![b'a'; 1024];
        let rep = vec![b'b'; 1024];
        let out = replace_sub_string(&src, b"a", &rep, 0).expect("the cap is kept");
        assert_eq!(out.len(), 1024 * 1024);
        assert!(out.iter().all(|&byte| byte == b'b'));
        let err = replace_sub_string(&vec![b'a'; 1025], b"a", &rep, 0).unwrap_err();
        assert!(matches!(
            err,
            ReplaceError::Over {
                observed: 1_049_600
            }
        ));
    }

    /// The pin's checked `Math.Abs` throws `OverflowException` at
    /// `i32::MIN` (15689), after the empty-input checks and before the
    /// search: the count throws even when the nonempty pattern has no
    /// match, the counts next to the edge work, and the empty-input cases
    /// return the source first, as the pin's do.
    #[test]
    fn replace_sub_string_throws_at_the_minimum_count() {
        // The review's shape, with matches: "aba" with "a".
        assert_eq!(
            replace_sub_string(b"aba", b"a", b"x", i32::MIN),
            Err(ReplaceError::CountOverflow)
        );
        // Without matches: the pin throws before it searches, so the port
        // does not return the source and let the script run on.
        assert_eq!(
            replace_sub_string(b"abc", b"z", b"x", i32::MIN),
            Err(ReplaceError::CountOverflow)
        );
        // The counts next to the edge: -2147483647 replaces the last
        // 2147483647 matches — every one of the two here — from the end,
        // and 2147483647 from the front.
        assert_eq!(
            replace_sub_string(b"aba", b"a", b"x", i32::MIN + 1).unwrap(),
            b"xbx"
        );
        assert_eq!(
            replace_sub_string(b"aba", b"a", b"x", i32::MAX).unwrap(),
            b"xbx"
        );
        // An empty source or an empty pattern returns the source even at
        // the edge count: the empty-input checks come first, as the pin's.
        assert_eq!(replace_sub_string(b"", b"a", b"x", i32::MIN).unwrap(), b"");
        assert_eq!(
            replace_sub_string(b"aba", b"", b"x", i32::MIN).unwrap(),
            b"aba"
        );
    }

    #[test]
    fn char_and_ord_read_code_points() {
        assert_eq!(char_from_code_point(-1), b"");
        assert_eq!(char_from_code_point(0), b"\0");
        assert_eq!(char_from_code_point(65), b"A");
        assert_eq!(char_from_code_point(0x1F600), "\u{1F600}".as_bytes());
        // A surrogate value or one past U+10FFFF is "" as the pin's throw is.
        assert_eq!(char_from_code_point(0xD800), b"");
        assert_eq!(char_from_code_point(0x110000), b"");
        let emoji = "\u{1F600}".as_bytes();
        assert_eq!(ordinal_at(emoji, 0), 0x1F600);
        // Index -1 is the low half; a lone low surrogate is its own unit.
        assert_eq!(ordinal_at(emoji, -1), 0xDE00);
        assert_eq!(ordinal_at(emoji, 1), 0xDE00);
        assert_eq!(ordinal_at(b"ab", 1), b'b' as i32);
        assert_eq!(ordinal_at(b"ab", -1), b'b' as i32);
        assert_eq!(ordinal_at(b"ab", 2), 0);
        assert_eq!(ordinal_at(b"", 0), 0);
    }

    #[test]
    fn iw_sub_string_index_clamps_and_throws() {
        assert_eq!(sub_string_index_iw(b"abcabc", b"cab", -5, 1).unwrap(), 2);
        assert_eq!(sub_string_index_iw(b"abcabc", b"CAB", 0, 0).unwrap(), 2);
        assert_eq!(sub_string_index_iw(b"abc", b"z", 0, 1).unwrap(), -1);
        assert_eq!(sub_string_index_iw(b"abc", b"", 3, 1).unwrap(), 3);
        assert!(matches!(
            sub_string_index_iw(b"abc", b"a", 4, 1),
            Err(PastEnd)
        ));
    }

    /// The fold is .NET 10's `OrdinalIgnoreCase` — the pin's comparison for
    /// a zero `isCaseSensitive` (15632) — probed over every pair of BMP
    /// units: the invariant casing, and the long s excluded from it.
    #[test]
    fn iw_sub_string_index_folds_the_way_net_does() {
        // The review's case: U+00C9 vs U+00E9 folds.
        assert_eq!(
            sub_string_index_iw("\u{C9}tage".as_bytes(), "\u{E9}".as_bytes(), 0, 0).unwrap(),
            0
        );
        assert_eq!(
            sub_string_index_iw("aBc".as_bytes(), "b".as_bytes(), 0, 0).unwrap(),
            1
        );
        // The sharp s does not fold to SS: the simple casing leaves it.
        assert_eq!(
            sub_string_index_iw("stra\u{DF}e".as_bytes(), "STRASSE".as_bytes(), 0, 0).unwrap(),
            -1
        );
        // The dotless i and the dotted capital I are equal to nothing but
        // themselves under the fold, though the en-US casing maps them.
        assert_eq!(
            sub_string_index_iw("\u{131}".as_bytes(), "I".as_bytes(), 0, 0).unwrap(),
            -1
        );
        assert_eq!(
            sub_string_index_iw("\u{131}".as_bytes(), "i".as_bytes(), 0, 0).unwrap(),
            -1
        );
        assert_eq!(
            sub_string_index_iw("\u{130}".as_bytes(), "i".as_bytes(), 0, 0).unwrap(),
            -1
        );
        // The long s matches nothing but itself, though its invariant
        // upper is S.
        let long_s = "\u{17F}".as_bytes();
        assert_eq!(sub_string_index_iw(long_s, long_s, 0, 0).unwrap(), 0);
        assert_eq!(
            sub_string_index_iw("a\u{17F}b".as_bytes(), "aSb".as_bytes(), 0, 0).unwrap(),
            -1
        );
        assert_eq!(
            sub_string_index_iw("aSb".as_bytes(), "a\u{17F}b".as_bytes(), 0, 0).unwrap(),
            -1
        );
        // The case-sensitive form never folds.
        assert_eq!(
            sub_string_index_iw("\u{C9}tage".as_bytes(), "\u{E9}".as_bytes(), 0, 1).unwrap(),
            -1
        );
    }

    /// The fold reads supplementary pairs the way .NET 10's
    /// `OrdinalIgnoreCase` does — the review's fault: the unit-by-unit
    /// compare left `sub_string_index_iw("\u{10400}", "\u{10428}", 0, 0)`
    /// at -1. Every expected value here is the probe of .NET 10.0.14 under
    /// en-US running the pin's own comparison (`LSLSystemAPI.cs`
    /// 15632-15633), recorded in docs/found/Q341.md.
    #[test]
    fn iw_sub_string_index_folds_supplementary_pairs_the_way_net_does() {
        // The review's three folds: Deseret both ways, Adlam.
        assert_eq!(
            sub_string_index_iw("\u{10400}".as_bytes(), "\u{10428}".as_bytes(), 0, 0).unwrap(),
            0
        );
        assert_eq!(
            sub_string_index_iw("\u{10428}".as_bytes(), "\u{10400}".as_bytes(), 0, 0).unwrap(),
            0
        );
        assert_eq!(
            sub_string_index_iw("a\u{10400}".as_bytes(), "\u{10428}".as_bytes(), 0, 0).unwrap(),
            1
        );
        assert_eq!(
            sub_string_index_iw("\u{1E900}".as_bytes(), "\u{1E922}".as_bytes(), 0, 0).unwrap(),
            0
        );
        // A different letter of the same script does not fold.
        assert_eq!(
            sub_string_index_iw("\u{10400}".as_bytes(), "\u{10429}".as_bytes(), 0, 0).unwrap(),
            -1
        );
        assert_eq!(
            sub_string_index_iw("\u{1E900}".as_bytes(), "\u{1E923}".as_bytes(), 0, 0).unwrap(),
            -1
        );
        // The mathematical symbols carry no case in .NET's table, so the
        // fold leaves them: the bold pair does not match.
        assert_eq!(
            sub_string_index_iw("\u{1D400}".as_bytes(), "\u{1D41A}".as_bytes(), 0, 0).unwrap(),
            -1
        );
        // The pair inside a longer pattern, at the front and after a unit.
        assert_eq!(
            sub_string_index_iw("\u{10400}xa".as_bytes(), "\u{10428}X".as_bytes(), 0, 0).unwrap(),
            0
        );
        assert_eq!(
            sub_string_index_iw("a\u{10428}".as_bytes(), "\u{10400}".as_bytes(), 0, 0).unwrap(),
            1
        );
        // The lone halves of a pair match the units they are, at the unit
        // each is — the search is unit-aligned there, as .NET's was. A
        // lone unit arrives as its three-byte UTF-8-style encoding.
        let lone_high = b"\xED\xA0\x81"; // U+D801 alone
        let lone_low = b"\xED\xB0\x80"; // U+DC00 alone
        assert_eq!(
            sub_string_index_iw("a\u{10400}".as_bytes(), lone_high, 0, 0).unwrap(),
            1
        );
        assert_eq!(
            sub_string_index_iw("a\u{10400}".as_bytes(), lone_low, 0, 0).unwrap(),
            2
        );
        assert_eq!(
            sub_string_index_iw("\u{10400}".as_bytes(), lone_high, 0, 0).unwrap(),
            0
        );
        assert_eq!(sub_string_index_iw(lone_high, lone_high, 0, 0).unwrap(), 0);
        // A start inside the pair sees the lone unit after it.
        assert_eq!(
            sub_string_index_iw("a\u{10400}".as_bytes(), "\u{10428}".as_bytes(), 2, 0).unwrap(),
            -1
        );
        assert_eq!(
            sub_string_index_iw("a\u{10400}".as_bytes(), "\u{10428}".as_bytes(), 1, 0).unwrap(),
            1
        );
        // The unassigned regions .NET's comparison leaves fold with
        // nothing but themselves, as the long s does in the unit fold.
        let unassigned_hi = "\u{16EBB}".as_bytes();
        let unassigned_cap = "\u{16EA0}".as_bytes();
        assert_eq!(
            sub_string_index_iw(unassigned_hi, unassigned_cap, 0, 0).unwrap(),
            -1
        );
        assert_eq!(
            sub_string_index_iw(unassigned_hi, unassigned_hi, 0, 0).unwrap(),
            0
        );
        // The empty pattern is found at the offset, past the last unit
        // included.
        assert_eq!(
            sub_string_index_iw("ab".as_bytes(), "".as_bytes(), 2, 0).unwrap(),
            2
        );
    }

    #[test]
    fn reverse_string_swaps_surrogate_halves() {
        assert_eq!(reverse_string(b"abc"), b"cba");
        assert_eq!(reverse_string(b""), b"");
        assert_eq!(reverse_string(b"a"), b"a");
        // The pair swaps halves, and the swapped units leave as their
        // three-byte UTF-8-style encodings, each still one unit.
        assert_eq!(
            reverse_string("\u{1F600}a".as_bytes()),
            b"a\xED\xB8\x80\xED\xA0\xBD"
        );
    }

    #[test]
    fn char_helpers_read_one_unit() {
        let emoji = "\u{1F600}".as_bytes();
        // iwChar2Int reads one UTF-16 unit: the high half, not the pair.
        assert_eq!(char_to_int(emoji, 0), 0xD83D);
        assert_eq!(char_to_int(emoji, -1), 0xDE00);
        assert_eq!(char_to_int(emoji, 2), 0);
        assert_eq!(char_to_int(b"", 0), 0);
        assert_eq!(int_to_char(-1), b"");
        assert_eq!(int_to_char(0x10000), b"");
        assert_eq!(int_to_char(65), b"A");
        assert_eq!(int_to_char(0), b"\0");
        // One lone surrogate leaves as its three-byte UTF-8-style encoding.
        assert_eq!(int_to_char(0xD800), b"\xED\xA0\x80");
    }

    #[test]
    fn a_lone_surrogate_survives_the_round_trip() {
        // The review's fault: a string that leaves one unpaired unit must
        // hand that unit to the next call unchanged, the way the pin's .NET
        // string holds it. `iwInt2Char(0xD800)` then `iwChar2Int` reads back
        // the same unit.
        assert_eq!(char_to_int(&int_to_char(0xD800), 0), 0xD800);
        assert_eq!(char_to_int(&int_to_char(0xDC3F), 0), 0xDC3F);
        // The byte form is the three-byte UTF-8-style encoding, not U+FFFD;
        // the lossy conversion happens only at the strict-UTF-8 interfaces.
        assert_eq!(int_to_char(0xD800), b"\xED\xA0\x80");
    }

    #[test]
    fn units_round_trip() {
        assert_eq!(units(b"abc"), vec![b'a' as u16, b'b' as u16, b'c' as u16]);
        assert_eq!(units("\u{1F600}".as_bytes()), vec![0xD83D, 0xDE00]);
        assert_eq!(bytes(&[0xD83D, 0xDE00]), "\u{1F600}".as_bytes());
        assert_eq!(bytes(&[0xDE00, 0xD83D]), b"\xED\xB8\x80\xED\xA0\xBD");
        // The swapped pair leaves as two three-byte surrogate encodings and
        // decodes back to the same two units.
        let mut swapped = bytes(&[0xDE00]);
        swapped.extend_from_slice(&bytes(&[0xD83D]));
        assert_eq!(units(&swapped), vec![0xDE00, 0xD83D]);
        // Invalid bytes decode with U+FFFD, as .NET's UTF-8 decoder does.
        assert_eq!(units(&[0xFF, b'a']), vec![0xFFFD, u16::from(b'a')]);
    }
}

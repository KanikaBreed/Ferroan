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
// SPDX-License-Identifier: GPL-3.0-or-later

//! The pure string functions of P4.F1.7.
//!
//! Each function follows its Phlox body in `LSLSystemAPI.cs` at the pin in
//! [REFERENCES.md](../../../docs/REFERENCES.md). Phlox strings are .NET
//! strings, so a length, an index and a substring all count UTF-16 code
//! units; the bodies here decode the engine's UTF-8 bytes to UTF-16 units,
//! apply the body, and encode back. An unpaired surrogate encodes as U+FFFD,
//! the byte .NET's UTF-8 encoder writes for one, so a string the pin can only
//! hold in UTF-16 leaves the same bytes it leaves the pin's chat path.
//!
//! The LSL integer arithmetic wraps like C# `unchecked`: a negative index has
//! the length added once, and an index that wraps stays wrapped.
//!
//! The shim (`executor.cpp`) registers these on the engine's `ll` table under
//! the name the LSL compiler imports, and on the `iw` table for SLua scripts
//! (D124). `iwSubStringIndex` arrives through the same `ll.SubStringIndex`
//! entry as `llSubStringIndex`, because the compiler strips the first two
//! characters of a builtin name; the entry dispatches on arity. The four
//! `iw` declarations are not in the engine's embedded builtins file, so the
//! shim loads an extended symbol table before the first compile.

/// The result of `iwSubStringIndex` when the clamped offset is past the end.
/// The pin throws `ArgumentOutOfRangeException` there and the script dies.
#[derive(Debug)]
pub struct PastEnd;

/// `llStringLength`: `str?.Length ?? 0`, in UTF-16 code units (15568).
pub fn string_length(src: &[u8]) -> i32 {
    // The engine bounds a script string by its memory limit, so the unit
    // count fits an LSL integer for every string a script can hold.
    units(src).len() as i32
}

/// `llToUpper`: `src?.ToUpper() ?? string.Empty` (15569). The pin uses the
/// current culture; the recording's harness runs it invariant
/// ([Q341.md](../../../docs/found/Q341.md)), and [`case_mapped`] applies
/// that culture's simple 1:1 mapping, probed against .NET 10 over every code
/// point. The region's `en-US` culture differs on `U+0130` and `U+0131`
/// only.
pub fn to_upper(src: &[u8]) -> Vec<u8> {
    mapped(src, true)
}

/// `llToLower`: `src?.ToLower() ?? string.Empty` (15570). The same casing as
/// [`to_upper`], in the lower direction.
pub fn to_lower(src: &[u8]) -> Vec<u8> {
    mapped(src, false)
}

/// `llGetSubString` (15588-15601): the range rule of section 1 of the plan,
/// over UTF-16 units. A null source is `""`; an LSL script cannot pass one.
pub fn get_sub_string(src: &[u8], start: i32, end: i32) -> Vec<u8> {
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
pub fn delete_sub_string(src: &[u8], start: i32, end: i32) -> Vec<u8> {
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
pub fn insert_string(dst: &[u8], position: i32, src: &[u8]) -> Vec<u8> {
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
pub fn string_trim(src: &[u8], trim_type: i32) -> Vec<u8> {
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
pub fn sub_string_index(source: &[u8], pattern: &[u8]) -> i32 {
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
pub const REPLACE_MAX_CHARS: u64 = 1_048_576;

/// The refusal [`replace_sub_string`] returns past [`REPLACE_MAX_CHARS`]:
/// `observed` is the length the result would have been, in UTF-16 code
/// units, and the readout reports it as the value that crossed the cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReplaceOver {
    pub observed: u64,
}

/// `llReplaceSubString` (15681-15731): a count of 0 replaces every match, a
/// positive count replaces from the front, a negative count replaces from the
/// end, and an empty pattern or an empty source returns the source. The
/// search is ordinal. The pin's `Math.Abs` wraps at `i32::MIN`, which leaves
/// its skip at 0, so a count of `i32::MIN` replaces every match there too;
/// the saturating subtraction below gives the same answer. No oracle case
/// reaches that edge (docs/found/Q341.md). The result is bounded by
/// [`REPLACE_MAX_CHARS`]: the length it would be is computed, with
/// saturating arithmetic, before anything is built, and a result past that
/// cap comes back as [`ReplaceOver`] instead of an allocation a script can
/// drive to gigabytes.
pub fn replace_sub_string(
    src: &[u8],
    pattern: &[u8],
    replacement: &[u8],
    count: i32,
) -> Result<Vec<u8>, ReplaceOver> {
    let s = units(src);
    let p = units(pattern);
    if s.is_empty() || p.is_empty() {
        return Ok(src.to_vec());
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
    // many from the end. `Math.Abs` wraps at `i32::MIN`, whose unsigned
    // value is past every hit count, so every hit is replaced there too —
    // the same rule the loop below applies per hit.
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
        return Err(ReplaceOver { observed: total });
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

/// `llChar` (16027-16034): a negative returns `""`, 0 returns a NUL, and any
/// other code point is the character, or `""` when the pin's
/// `ConvertFromUtf32` would throw — a surrogate value or one past U+10FFFF.
pub fn char_from_code_point(code_point: i32) -> Vec<u8> {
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
pub fn ordinal_at(src: &[u8], index: i32) -> i32 {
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
/// `isCaseSensitive` is ordinal; zero is ordinal-ignore-case, which here folds
/// ASCII only (docs/found/Q341.md).
pub fn sub_string_index_iw(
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

/// `iwReverseString` (15788-15792): reverses UTF-16 code units, so a
/// surrogate pair swaps halves. That is Halcyon and the comment keeps it.
pub fn reverse_string(src: &[u8]) -> Vec<u8> {
    let u = units(src);
    let mut out = u.to_vec();
    out.reverse();
    bytes(&out)
}

/// `iwChar2Int` (15794-15799): reads one UTF-16 unit, not a surrogate pair.
/// A negative index has the length added once; out of range or empty is 0.
pub fn char_to_int(src: &[u8], index: i32) -> i32 {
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
/// lone surrogate, which leaves as the U+FFFD bytes .NET's UTF-8 encoder
/// writes for it.
pub fn int_to_char(num: i32) -> Vec<u8> {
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

/// The ordinal (or ASCII-folded) index of `pattern` in `units` at or after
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
    while at + pattern.len() <= units.len() {
        let mut hit = true;
        for (i, p) in pattern.iter().enumerate() {
            if !same_unit(units[at + i], *p, fold) {
                hit = false;
                break;
            }
        }
        if hit {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// One UTF-16 unit compare. `fold` is `StringComparison.OrdinalIgnoreCase`,
/// which the pin uses for a zero `isCaseSensitive`; here it folds ASCII only.
fn same_unit(a: u16, b: u16, fold: bool) -> bool {
    if a == b {
        return true;
    }
    fold && ascii_fold(a) == ascii_fold(b)
}

fn ascii_fold(unit: u16) -> u16 {
    if (0x41..=0x5A).contains(&unit) {
        unit + 32
    } else {
        unit
    }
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
/// 1.100) and `string.ToUpper` / `string.ToLower` under the invariant
/// culture — the culture the recording runs — probed over every code point on
/// 2026-12-07 ([Q341.md](../../../docs/found/Q341.md)). Under the region's
/// `en-US` culture the two runtimes differ on `U+0130` and `U+0131` only;
/// the tables follow the recording, and question 5 of
/// [PHASE4-FUNCTIONS-PURE.md](../../../docs/plans/PHASE4-FUNCTIONS-PURE.md)
/// owns that closeness. The tail entries are code points Rust 1.100's newer
/// tables map and the pin's .NET 10 runtime leaves alone: unassigned in its
/// Unicode tables, or without a case entry (`U+AB4B`, `U+AB4C`).
const CASE_UPPER: &[(u32, Option<u32>)] = &[
    (0x00DF, None),         // LATIN SMALL LETTER SHARP S
    (0x0131, None),         // LATIN SMALL LETTER DOTLESS I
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
    (0x0130, None), // LATIN CAPITAL LETTER I WITH DOT ABOVE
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

/// UTF-8 bytes to UTF-16 code units. A byte sequence the pin could not have
/// built decodes with U+FFFD for each invalid sequence, the replacement .NET
/// `Encoding.UTF8` uses; an LSL string arrives as valid UTF-8.
fn units(src: &[u8]) -> Vec<u16> {
    let text = String::from_utf8_lossy(src);
    let mut out = Vec::with_capacity(text.len());
    for c in text.chars() {
        let mut buf = [0u16; 2];
        out.extend(c.encode_utf16(&mut buf).iter().copied());
    }
    out
}

/// UTF-16 code units to UTF-8 bytes. A surrogate pair becomes its character;
/// an unpaired surrogate becomes U+FFFD, the byte .NET's UTF-8 encoder writes
/// for one, so the recorded chat bytes of a swapped pair match.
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
            None => out.extend_from_slice(b"\xEF\xBF\xBD"),
        }
        i += 1;
    }
    out
}

fn char_bytes(c: char) -> Vec<u8> {
    let mut buf = [0u8; 4];
    c.encode_utf8(&mut buf).as_bytes().to_vec()
}

/// The shim boundary (D123). The shim marshals the Lua values, calls
/// [`ferroan_pure_call`], and pushes the result. These entries are the only
/// unsafe code in this module; the functions above are safe Rust.
#[allow(unsafe_code)]
mod ffi {
    use std::ffi::c_char;
    use std::ffi::c_int;

    use ferroan_diag::{Kind, SCRIPT_REPLACE_CHARS, refuse};

    use super::{
        PastEnd, REPLACE_MAX_CHARS, char_from_code_point, char_to_int, delete_sub_string,
        get_sub_string, insert_string, int_to_char, ordinal_at, replace_sub_string, reverse_string,
        string_length, string_trim, sub_string_index, sub_string_index_iw, to_lower, to_upper,
    };

    /// The function ids the shim passes. They match the `FERROAN_PURE_*`
    /// defines in `executor.cpp`.
    pub const PURE_STRING_LENGTH: c_int = 0;
    pub const PURE_TO_UPPER: c_int = 1;
    pub const PURE_TO_LOWER: c_int = 2;
    pub const PURE_GET_SUB_STRING: c_int = 3;
    pub const PURE_DELETE_SUB_STRING: c_int = 4;
    pub const PURE_INSERT_STRING: c_int = 5;
    pub const PURE_STRING_TRIM: c_int = 6;
    pub const PURE_SUB_STRING_INDEX: c_int = 7;
    pub const PURE_REPLACE_SUB_STRING: c_int = 8;
    pub const PURE_CHAR: c_int = 9;
    pub const PURE_ORD: c_int = 10;
    pub const PURE_IW_SUB_STRING_INDEX: c_int = 11;
    pub const PURE_IW_REVERSE_STRING: c_int = 12;
    pub const PURE_IW_CHAR2INT: c_int = 13;
    pub const PURE_IW_INT2CHAR: c_int = 14;

    /// The status codes [`ferroan_pure_call`] returns.
    pub const PURE_OK_INT: c_int = 0;
    pub const PURE_OK_STR: c_int = 1;
    /// The script dies: the shim raises a Lua error with the text in `err`.
    pub const PURE_THROW: c_int = 2;
    /// An internal error: the shim raises a Lua error with the text in `err`.
    pub const PURE_INTERNAL: c_int = 3;

    /// The argument block, mirroring `FerroanPureArgs` in the shim. Up to
    /// three string arguments and up to two integer arguments, in call order
    /// within each kind. The ids know the layout.
    #[repr(C)]
    pub struct FerroanPureArgs {
        pub str_ptr: [*const u8; 3],
        pub str_len: [usize; 3],
        pub str_count: c_int,
        pub ints: [c_int; 2],
        pub int_count: c_int,
    }

    /// What one call produced.
    enum Outcome {
        Int(i32),
        Str(Vec<u8>),
        /// The pin throws here; `err` carries the text.
        Throw,
    }

    /// One pure function call. `func` is a [`PURE_*`] id; the argument block
    /// and the out pointers follow the contract in `ferroan_executor.h`.
    ///
    /// # Safety
    ///
    /// `func` is a known id, `args` points at a filled `FerroanPureArgs`
    /// whose string pointers and lengths the shim has bounds-checked, and
    /// `int_result`, `out`, `out_len`, `out_cap`, `err` and `err_cap` are
    /// valid for writing per the header. The shim calls this on the script
    /// thread; the functions hold no shared state, so the call is reentrant
    /// and thread-safe regardless.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn ferroan_pure_call(
        func: c_int,
        args: *const FerroanPureArgs,
        int_result: *mut c_int,
        out: *mut *mut u8,
        out_len: *mut usize,
        out_cap: *mut usize,
        err: *mut c_char,
        err_cap: usize,
    ) -> c_int {
        if args.is_null() {
            write_err(err, err_cap, "pure call without arguments");
            return PURE_INTERNAL;
        }
        // SAFETY: the caller guarantees `args` points at a filled block that
        // outlives the call, and the string slots it declares hold the bytes
        // the shim read off the Lua stack.
        let args = unsafe { &*args };
        let checked = |want_strs: c_int, want_ints: c_int| -> Result<(), c_int> {
            if args.str_count == want_strs && args.int_count == want_ints {
                Ok(())
            } else {
                write_err(err, err_cap, "pure call argument count");
                Err(PURE_INTERNAL)
            }
        };
        let str_at = |i: usize| -> &'static [u8] {
            // SAFETY: `checked` ran first and guarantees the slot is present;
            // the shim filled every present slot with a pointer and a length
            // that bounds the bytes, and the block outlives the call.
            unsafe { std::slice::from_raw_parts(args.str_ptr[i], args.str_len[i]) }
        };
        let int_at = |i: usize| -> c_int {
            // `ints` is a plain array inside the block the caller owns for
            // the call, and `checked` ran first.
            args.ints[i]
        };
        let outcome: Result<Outcome, c_int> = match func {
            PURE_STRING_LENGTH => checked(1, 0).map(|()| Outcome::Int(string_length(str_at(0)))),
            PURE_TO_UPPER => checked(1, 0).map(|()| Outcome::Str(to_upper(str_at(0)))),
            PURE_TO_LOWER => checked(1, 0).map(|()| Outcome::Str(to_lower(str_at(0)))),
            PURE_GET_SUB_STRING => checked(1, 2)
                .map(|()| Outcome::Str(get_sub_string(str_at(0), int_at(0), int_at(1)))),
            PURE_DELETE_SUB_STRING => checked(1, 2)
                .map(|()| Outcome::Str(delete_sub_string(str_at(0), int_at(0), int_at(1)))),
            PURE_INSERT_STRING => {
                checked(2, 1).map(|()| Outcome::Str(insert_string(str_at(0), int_at(0), str_at(1))))
            }
            PURE_STRING_TRIM => {
                checked(1, 1).map(|()| Outcome::Str(string_trim(str_at(0), int_at(0))))
            }
            PURE_SUB_STRING_INDEX => {
                checked(2, 0).map(|()| Outcome::Int(sub_string_index(str_at(0), str_at(1))))
            }
            PURE_REPLACE_SUB_STRING => checked(3, 1).map(|()| {
                match replace_sub_string(str_at(0), str_at(1), str_at(2), int_at(0)) {
                    Ok(value) => Outcome::Str(value),
                    Err(over) => {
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
                            over.observed,
                            "script.replace",
                        );
                        write_err(
                            err,
                            err_cap,
                            &format!(
                                "llReplaceSubString: the result would be {} UTF-16 code \
                                 units, over the {} cap ({})",
                                over.observed, REPLACE_MAX_CHARS, SCRIPT_REPLACE_CHARS
                            ),
                        );
                        Outcome::Throw
                    }
                }
            }),
            PURE_CHAR => checked(0, 1).map(|()| Outcome::Str(char_from_code_point(int_at(0)))),
            PURE_ORD => checked(1, 1).map(|()| Outcome::Int(ordinal_at(str_at(0), int_at(0)))),
            PURE_IW_SUB_STRING_INDEX => checked(2, 2).map(|()| {
                match sub_string_index_iw(str_at(0), str_at(1), int_at(0), int_at(1)) {
                    Ok(at) => Outcome::Int(at),
                    Err(PastEnd) => {
                        // The type and the message the pin throws there, with
                        // the message exactly as the recording carries it
                        // (`fixtures/script-oracle/strings.txt`, the kill
                        // shout's text after "stopped: ").
                        write_err(
                            err,
                            err_cap,
                            "System.ArgumentOutOfRangeException: Index was out of range. Must be \
                             non-negative and less than or equal to the size of the collection. \
                             (Parameter 'startIndex')",
                        );
                        Outcome::Throw
                    }
                }
            }),
            PURE_IW_REVERSE_STRING => {
                checked(1, 0).map(|()| Outcome::Str(reverse_string(str_at(0))))
            }
            PURE_IW_CHAR2INT => {
                checked(1, 1).map(|()| Outcome::Int(char_to_int(str_at(0), int_at(0))))
            }
            PURE_IW_INT2CHAR => checked(0, 1).map(|()| Outcome::Str(int_to_char(int_at(0)))),
            _ => {
                write_err(err, err_cap, "pure call without a function id");
                Err(PURE_INTERNAL)
            }
        };
        match outcome {
            Ok(Outcome::Int(value)) => {
                if int_result.is_null() {
                    write_err(err, err_cap, "pure call without an integer result");
                    return PURE_INTERNAL;
                }
                // SAFETY: the caller passes a writable `int_result` for an
                // integer-status return.
                unsafe { *int_result = value };
                PURE_OK_INT
            }
            Ok(Outcome::Str(value)) => {
                if out.is_null() || out_len.is_null() || out_cap.is_null() {
                    write_err(err, err_cap, "pure call without a string result");
                    return PURE_INTERNAL;
                }
                let mut value = std::mem::ManuallyDrop::new(value);
                // SAFETY: the caller passes writable `out`, `out_len` and
                // `out_cap` for a string-status return, and frees the block
                // with `ferroan_pure_free_string` using the length and
                // capacity this writes.
                unsafe {
                    *out = value.as_mut_ptr();
                    *out_len = value.len();
                    *out_cap = value.capacity();
                }
                PURE_OK_STR
            }
            Ok(Outcome::Throw) => PURE_THROW,
            Err(status) => status,
        }
    }

    /// Frees a string block [`ferroan_pure_call`] wrote. The shim calls it
    /// with the pointer, length and capacity the call returned.
    ///
    /// # Safety
    ///
    /// `ptr`, `len` and `cap` are exactly the values the last
    /// [`ferroan_pure_call`] wrote for a string-status return, and `ptr` is
    /// freed at most once. A null pointer does nothing.
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn ferroan_pure_free_string(ptr: *mut u8, len: usize, cap: usize) {
        if ptr.is_null() {
            return;
        }
        // SAFETY: the caller guarantees the pointer, length and capacity came
        // from one `Vec<u8>` this module pushed, and that no other call frees
        // it.
        unsafe {
            drop(Vec::from_raw_parts(ptr, len, cap));
        }
    }

    fn write_err(err: *mut c_char, err_cap: usize, msg: &str) {
        if err.is_null() || err_cap == 0 {
            return;
        }
        // SAFETY: the caller passes a writable `err` of `err_cap` bytes, as
        // the header contract states.
        unsafe {
            let n = msg.len().min(err_cap - 1);
            std::ptr::copy_nonoverlapping(msg.as_ptr() as *const c_char, err, n);
            *err.add(n) = 0;
        }
    }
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
        // The pin's invariant casing is the simple 1:1 mapping: the sharp s
        // stays, where Rust's full mapping expands it to SS. The first
        // recording showed it: llToUpper("straße") is STRAßE
        // (docs/found/Q341.md).
        assert_eq!(to_upper("\u{DF}".as_bytes()), "\u{DF}".as_bytes());
        assert_eq!(to_upper("stra\u{DF}e".as_bytes()), "STRA\u{DF}E".as_bytes());
        // A ligature has no case; the full mapping's expansion is not it.
        assert_eq!(to_upper("\u{FB00}".as_bytes()), "\u{FB00}".as_bytes());
        // The Greek iota characters map one to one where the full mapping
        // expands them.
        assert_eq!(to_upper("\u{1F80}".as_bytes()), "\u{1F88}".as_bytes());
        // The two code points the recording's invariant culture and the
        // region's en-US disagree on: the table follows the recording, and
        // the pin's runtime leaves both alone under invariant.
        assert_eq!(to_upper("\u{131}".as_bytes()), "\u{131}".as_bytes());
        assert_eq!(to_lower("\u{130}".as_bytes()), "\u{130}".as_bytes());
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
        // which encodes as U+FFFD.
        assert_eq!(
            get_sub_string("\u{1F600}a".as_bytes(), 0, 0),
            b"\xEF\xBF\xBD"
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
    /// result past [`REPLACE_MAX_CHARS`] comes back as [`ReplaceOver`] with
    /// that length, never as an allocation. The pin builds it with no cap
    /// (docs/found/Q341.md); this is Ferroan's own bound.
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
        assert_eq!(err.observed, 2_048_100);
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
        assert_eq!(err.observed, 1025 * 1024);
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

    #[test]
    fn reverse_string_swaps_surrogate_halves() {
        assert_eq!(reverse_string(b"abc"), b"cba");
        assert_eq!(reverse_string(b""), b"");
        assert_eq!(reverse_string(b"a"), b"a");
        // The pair swaps halves, and the swapped units leave as the U+FFFD
        // bytes .NET's UTF-8 encoder writes for unpaired surrogates.
        assert_eq!(
            reverse_string("\u{1F600}a".as_bytes()),
            b"a\xEF\xBF\xBD\xEF\xBF\xBD"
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
        // One lone surrogate leaves as U+FFFD, the byte .NET writes for it.
        assert_eq!(int_to_char(0xD800), b"\xEF\xBF\xBD");
    }

    #[test]
    fn units_round_trip() {
        assert_eq!(units(b"abc"), vec![b'a' as u16, b'b' as u16, b'c' as u16]);
        assert_eq!(units("\u{1F600}".as_bytes()), vec![0xD83D, 0xDE00]);
        assert_eq!(bytes(&[0xD83D, 0xDE00]), "\u{1F600}".as_bytes());
        assert_eq!(bytes(&[0xDE00, 0xD83D]), b"\xEF\xBF\xBD\xEF\xBF\xBD");
        // Invalid bytes decode with U+FFFD, as .NET's UTF-8 decoder does.
        assert_eq!(units(&[0xFF, b'a']), vec![0xFFFD, u16::from(b'a')]);
    }
}

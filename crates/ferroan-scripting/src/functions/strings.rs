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
// NormaliseLslRange and InLslRange. The nine base64 and URL functions of
// P4.F1.8 follow llStringToBase64, llBase64ToString, llIntegerToBase64,
// llBase64ToInteger, llXorBase64Strings, llXorBase64StringsCorrect,
// llXorBase64, llEscapeURL and llUnescapeURL, with the i2ctable and
// c2itable tables and the .NET Convert and Uri semantics the pin's runtime
// applies. The C# source is not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The pure string functions of P4.F1.7 and the base64 and URL functions of
//! P4.F1.8.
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
//! The P4.F1.8 bodies follow the .NET runtime the pin runs on, and the
//! recording pins what that runtime does: `Convert.FromBase64String` is
//! strict (padding required, four whitespace characters skipped, trailing
//! bits unchecked), `Convert.ToBase64String` is the standard alphabet,
//! `Encoding.UTF8.GetString` replaces each invalid sequence with U+FFFD,
//! `Uri.EscapeDataString` keeps only `A-Z a-z 0-9 - _ . ~` and escapes every
//! other character's UTF-8 bytes in uppercase, and `Uri.UnescapeDataString`
//! on .NET 10 leaves a bad `%` sequence unchanged instead of throwing, and
//! an invalid subpart of a run leaves with the spelling the script wrote. The
//! `i2ctable` and `c2itable` pair is not a base64 round trip: the encoder
//! and the decoder are not inverses, and the padding quirks
//! `llXorBase64Strings` documents are the behaviour (docs/found/Q342.md).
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

use std::borrow::Cow;

use crate::executor::Outcome;
use ferroan_diag::{Kind, SCRIPT_REPLACE_CHARS, refuse};

/// The result of `iwSubStringIndex` when the clamped offset is past the end.
/// The pin throws `ArgumentOutOfRangeException` there and the script dies.
#[derive(Debug)]
pub(crate) struct PastEnd;

/// The result of `llXorBase64StringsCorrect` when the second payload is
/// non-empty and decodes to the empty string: the pin's loop reads `src2[c]`
/// of `""`, throws `IndexOutOfRangeException`, and the script dies (15917).
#[derive(Debug)]
pub struct IndexOutside;

/// The result of `llXorBase64Strings` when the repaired second key is empty
/// while the first is not: the pin's `pos % d2.Length` divides by zero,
/// throws `DivideByZeroException`, and the script dies (15899). The repair
/// reaches that path with a second string of `"Q"` or of all padding; the
/// plan's case list does not (docs/found/Q342.md).
#[derive(Debug)]
pub struct DivideZero;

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

/// `llStringToBase64` (15818): `Convert.ToBase64String` of the UTF-8 bytes.
/// A null is `""`, which an LSL script cannot pass. The pin's encoder is
/// lossy: a string the VM holds with an unpaired surrogate leaves as
/// U+FFFD's bytes, one per surrogate, so [`strict_utf8`] rewrites the
/// three-byte forms first and the encode sees the bytes the pin's
/// `Encoding.UTF8.GetBytes` wrote (docs/found/Q342.md, the harness probe).
pub fn string_to_base64(src: &[u8]) -> Vec<u8> {
    b64_encode(&strict_utf8(src))
}

/// `llBase64ToString` (15819): the strict decode, then every U+FFFD to `?`.
/// A bad payload is `""` with no shout; the pin's `catch` swallows the
/// `FormatException`. The lossy decode replaces each invalid sequence with
/// U+FFFD the way `Encoding.UTF8.GetString` does, so a payload that decodes
/// to invalid UTF-8 says `?` where the pin says it, and a valid U+FFFD in
/// the payload becomes `?` as well (15819 replaces both).
pub fn base64_to_string(src: &[u8]) -> Vec<u8> {
    match b64_decode_strict(src) {
        None => Vec::new(),
        Some(decoded) => {
            let text = String::from_utf8_lossy(&decoded);
            text.replace('\u{FFFD}', "?").into_bytes()
        }
    }
}

/// `llIntegerToBase64` (15820-15833): the `i2ctable` form, always eight
/// characters with the last two `=`. The left shift wraps and the right
/// shifts are arithmetic, as C# `unchecked` does them, and the mask keeps
/// every table index inside the alphabet. This encoder and
/// [`base64_to_integer`] are not inverses (docs/found/Q342.md).
pub fn integer_to_base64(number: i32) -> Vec<u8> {
    let at = |shifted: i32| B64_ALPHABET[(shifted & 0x3F) as usize];
    let mut out = [0u8; 8];
    out[7] = b'=';
    out[6] = b'=';
    out[5] = at(number.wrapping_shl(4));
    out[4] = at(number >> 2);
    out[3] = at(number >> 8);
    out[2] = at(number >> 14);
    out[1] = at(number >> 20);
    out[0] = at(number >> 26);
    out.to_vec()
}

/// `llBase64ToInteger` (15834-15852): the `c2itable` decode, not
/// `Convert.FromBase64String`. Empty or longer than eight characters is 0.
/// A character whose digit is negative returns 0 for the whole call; `=` is
/// digit 0 and stops with the partial value; a character at or above 128
/// makes the table test true before that character assigns `digit`, and the
/// call returns the partial value. Only the first six characters are read.
pub fn base64_to_integer(src: &[u8]) -> i32 {
    let u = units(src);
    if u.is_empty() || u.len() > 8 {
        return 0;
    }
    let mut number: i32 = 0;
    let mut digit: i32 = 0;
    // The six reads of the body. Positions one to five also test the length;
    // position zero runs on a string known not to be empty.
    for pos in 0..6usize {
        if pos > 0 && u.len() <= pos {
            return if digit < 0 { 0 } else { number };
        }
        let ch = u[pos];
        if ch >= 128 {
            return if digit < 0 { 0 } else { number };
        }
        digit = C2ITABLE[ch as usize];
        if digit <= 0 {
            return if digit < 0 { 0 } else { number };
        }
        digit -= 1;
        number = if pos < 5 {
            number.wrapping_add(digit.wrapping_shl(SHIFTS[pos] as u32))
        } else {
            // The last character contributes `--digit >> 4`, an arithmetic
            // shift of a value the table keeps below 64.
            number.wrapping_add(digit >> 4)
        };
    }
    number
}

/// `llXorBase64Strings` (15862-15905). The 300 ms `ScriptSleep` the body
/// runs first is the shim's, written into the run record before this is
/// called; wiring that sleep to the run queue is P4.23's table. The padding
/// repair of a second string whose length is not a multiple of four strips
/// with the pin's culture-sensitive string overload `EndsWith("=")` (15873):
/// the completely ignorable characters at the end are skipped, so
/// `"YQ=" + llChar(173) + "="` repairs to `"YQ"` and `"YQ=="` xors with it
/// to `"AA=="` (docs/found/Q342.md). The validation of both payloads and
/// the quirks the comment at 15856-15861 names are the body's: an empty
/// first string is `""` after the sleep, an empty second returns the first,
/// a bad payload is `""`, and the padding the first string carried is
/// appended to the output even when the data does not need it. The XOR
/// indexes the second key at `pos % d2.Length` with no guard, so a second
/// key that is empty while the first is not — `"Q"` repairs to `""`, and
/// `Convert.FromBase64String("")` accepts it — divides by zero on the pin
/// and kills the script ([`DivideZero`]).
pub fn xor_base64_strings(str1: &[u8], str2: &[u8]) -> Result<Vec<u8>, DivideZero> {
    let mut s1 = units(str1);
    let mut s2 = units(str2);
    if s1.is_empty() {
        return Ok(Vec::new());
    }
    if s2.is_empty() {
        return Ok(str1.to_vec());
    }
    // The repair (15872-15880): strip the padding with the pin's
    // culture-sensitive `EndsWith("=")`, then cut or pad the remainder to a
    // multiple of four.
    if !s2.len().is_multiple_of(4) {
        strip_culture_padding(&mut s2);
        match s2.len() % 4 {
            1 => {
                s2.pop();
            }
            2 => {
                s2.push(b'=' as u16);
                s2.push(b'=' as u16);
            }
            3 => {
                s2.push(b'=' as u16);
            }
            _ => {}
        }
    }
    // The validation (15882-15887): either payload bad is `""`. The units
    // re-encode to the bytes the pin's characters are, whitespace skipped
    // and everything else checked.
    if b64_decode_strict(&bytes(&s1)).is_none() || b64_decode_strict(&bytes(&s2)).is_none() {
        return Ok(Vec::new());
    }
    // The padding strip (15889-15891): the first string's padding count is
    // appended to the output.
    let mut padding = 0usize;
    while s1.last() == Some(&(b'=' as u16)) {
        s1.pop();
        padding += 1;
    }
    while s2.last() == Some(&(b'=' as u16)) {
        s2.pop();
    }
    let d1: Vec<u8> = s1.iter().map(|&u| alphabet_unit(u)).collect();
    let d2: Vec<u8> = s2.iter().map(|&u| alphabet_unit(u)).collect();
    if d2.is_empty() && !d1.is_empty() {
        return Err(DivideZero);
    }
    let mut out = Vec::with_capacity(d1.len() + padding);
    for (pos, &v) in d1.iter().enumerate() {
        out.push(B64_ALPHABET[(v ^ d2[pos % d2.len()]) as usize]);
    }
    out.resize(out.len() + padding, b'=');
    Ok(out)
}

/// The `llXorBase64Strings` binding entry the generated dispatch calls
/// (Q432b): [`xor_base64_strings`] mapped onto the outcome, with the pin's
/// throw text. The throw moved here from the dispatch arm in the port onto
/// Q432b's generated layout, so a binding's error behaviour stays beside
/// its body: the repaired second key empty while the first is not divides
/// by zero on the pin (`pos % d2.Length`, 15899), the script dies with
/// this wording and the says before it are kept. No case in the plan's list
/// reaches this path and the recording does not carry it
/// (docs/found/Q342.md); the unit tests in this file cover it.
pub(crate) fn xor_base64_strings_entry(str1: &[u8], str2: &[u8]) -> Outcome {
    match xor_base64_strings(str1, str2) {
        Ok(value) => Outcome::Str(value),
        // The type and the message the pin throws there, as .NET 10 words a
        // DivideByZeroException.
        Err(DivideZero) => {
            Outcome::Throw("System.DivideByZeroException: Attempted to divide by zero.".into())
        }
    }
}

/// `llXorBase64StringsCorrect` (15907-15920): decode both payloads, XOR the
/// UTF-16 units with the second key wrapping, re-encode. No sleep. An empty
/// first string returns that string or `""`; an empty second returns the
/// first. When the second payload is non-empty and decodes to `""` — a bad
/// payload is `""` without a shout (15819) — the loop reads `src2[c]` of the
/// empty string and the pin throws; the script dies ([`IndexOutside`]). The
/// XOR of two units can leave an unpaired surrogate, which re-encodes as
/// U+FFFD, the byte .NET's UTF-8 encoder writes for one.
pub fn xor_base64_strings_correct(str1: &[u8], str2: &[u8]) -> Result<Vec<u8>, IndexOutside> {
    if str1.is_empty() {
        return Ok(Vec::new());
    }
    if str2.is_empty() {
        return Ok(str1.to_vec());
    }
    let src1 = units(&base64_to_string(str1));
    let src2 = units(&base64_to_string(str2));
    if src1.is_empty() {
        // The loop would not run; `""` re-encodes as `""`.
        return Ok(Vec::new());
    }
    if src2.is_empty() {
        return Err(IndexOutside);
    }
    let mut out = Vec::with_capacity(src1.len());
    let mut c = 0usize;
    for &v in &src1 {
        out.push(v ^ src2[c]);
        c += 1;
        if c >= src2.len() {
            c = 0;
        }
    }
    // The pin ends at `llStringToBase64` (15919), whose encoder rewrites an
    // unpaired unit — which the XOR can leave — as U+FFFD's bytes.
    Ok(b64_encode(&strict_utf8(&bytes(&out))))
}

/// The `llXorBase64StringsCorrect` binding entry the generated dispatch
/// calls (Q432b): [`xor_base64_strings_correct`] mapped onto the outcome,
/// with the pin's throw text moved here from the dispatch arm in the port
/// onto Q432b's generated layout, so a binding's error behaviour stays
/// beside its body: a non-empty second payload that decodes to `""` reads
/// `src2[c]` of the empty string (15917) and the pin throws this wording,
/// exactly the text `fixtures/script-oracle/base64.txt`'s kill shout
/// carries after "stopped: ".
pub(crate) fn xor_base64_strings_correct_entry(str1: &[u8], str2: &[u8]) -> Outcome {
    match xor_base64_strings_correct(str1, str2) {
        Ok(value) => Outcome::Str(value),
        Err(IndexOutside) => Outcome::Throw(
            "System.IndexOutOfRangeException: Index was outside the bounds of the array.".into(),
        ),
    }
}

/// `llXorBase64` (21766-21788): decode both payloads, XOR the bytes with the
/// second key wrapping, re-encode with the standard padding. A bad payload
/// is `""`; an empty first is `""`; an empty second returns the first; a
/// second that decodes to no bytes — whitespace only — returns the first
/// (21778). No sleep.
pub fn xor_base64(s1: &[u8], s2: &[u8]) -> Vec<u8> {
    if s1.is_empty() {
        return Vec::new();
    }
    if s2.is_empty() {
        return s1.to_vec();
    }
    match (b64_decode_strict(s1), b64_decode_strict(s2)) {
        (Some(b1), Some(b2)) => {
            if b2.is_empty() {
                return s1.to_vec();
            }
            let mut out = Vec::with_capacity(b1.len());
            for (i, &v) in b1.iter().enumerate() {
                out.push(v ^ b2[i % b2.len()]);
            }
            b64_encode(&out)
        }
        _ => Vec::new(),
    }
}

/// `llEscapeURL` (16025): `Uri.EscapeDataString` with no catch. The
/// unreserved characters `A-Z a-z 0-9 - _ . ~` pass; every other character
/// leaves as the uppercase percent escapes of its UTF-8 bytes. The escape
/// reads the string through .NET's lossy UTF-8 encoder, so one unpaired
/// surrogate leaves as one `%EF%BF%BD` — [`strict_utf8`] rewrites the
/// three-byte form the engine carries it in first, and the recording holds
/// the result for `esc.lone`. A null is `""`. Nothing throws, however long
/// the string.
pub fn escape_url(src: &[u8]) -> Vec<u8> {
    let strict = strict_utf8(src);
    let text = String::from_utf8_lossy(&strict);
    let mut out = Vec::with_capacity(src.len());
    for c in text.chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~') {
            out.push(c as u8);
        } else {
            let mut buf = [0u8; 4];
            for &b in c.encode_utf8(&mut buf).as_bytes() {
                out.push(b'%');
                out.push(HEX_UPPER[(b >> 4) as usize]);
                out.push(HEX_UPPER[(b & 0xF) as usize]);
            }
        }
    }
    out
}

/// `llUnescapeURL` (16026): `Uri.UnescapeDataString` with no catch. On .NET
/// 10 a bad `%` sequence comes back unchanged. Each maximal run of `%XX`
/// decodes as UTF-8; an invalid subpart of a run leaves as its own original
/// `%XX` text — the three characters the script wrote, spelling and all, so
/// `"%aF%65"` says `"%aFe"` — the way the pin leaves `%FF`, `%C3` and `%2`
/// alone while `%C3%A9` becomes `é`. A `+` is a `+`. A null is `""`. Nothing
/// throws.
pub fn unescape_url(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0usize;
    while i < src.len() {
        if starts_run(src, i) {
            let mut run: Vec<u8> = Vec::new();
            // The original three characters of each byte of the run, so an
            // undecodable byte leaves with its own spelling (docs/found/
            // Q342.md, the review's probe).
            let mut original: Vec<u8> = Vec::new();
            while starts_run(src, i) {
                let byte = (hex_value(src[i + 1]) << 4) | hex_value(src[i + 2]);
                run.push(byte);
                original.extend_from_slice(&src[i..i + 3]);
                i += 3;
            }
            flush_run(&mut out, &run, &original);
        } else {
            out.push(src[i]);
            i += 1;
        }
    }
    out
}

/// The base64 alphabet, `i2ctable` (2431-2437) and `s_b64` (15854), which
/// the same three tables.
const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// The uppercase hex digits `Uri.EscapeDataString` writes.
const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

/// The left shifts of the `llBase64ToInteger` reads, by position. The sixth
/// position shifts right by four instead and does not read this.
const SHIFTS: [i32; 6] = [26, 20, 14, 8, 2, 0];

/// `c2itable` (2438-2448), verbatim: 128 entries, `-1` outside the alphabet,
/// 0 for `=`, 63 for `+` and 64 for `/`.
const C2ITABLE: [i32; 128] = [
    // 0-15
    -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, // 16-31
    -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, // 32-47
    -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, 63, -1, -1, -1, 64, // 48-63
    53, 54, 55, 56, 57, 58, 59, 60, 61, 62, -1, -1, -1, 0, -1, -1, // 64-79
    -1, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, // 80-95
    16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, -1, -1, -1, -1, -1, // 96-111
    -1, 27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39, 40, 41, // 112-127
    42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, -1, -1, -1, -1, -1,
];

/// The alphabet index of one byte, or 255 when the byte is not an alphabet
/// character. `=` is not in the table; the decoders handle padding.
const fn build_b64_index() -> [u8; 128] {
    let mut table = [255u8; 128];
    let mut i = 0usize;
    while i < 64 {
        table[B64_ALPHABET[i] as usize] = i as u8;
        i += 1;
    }
    table
}

const B64_INDEX: [u8; 128] = build_b64_index();

/// `Convert.ToBase64String`: the standard alphabet, `=` padding to a
/// multiple of four, no line breaks.
fn b64_encode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        // `chunks(3)` never yields an empty chunk, so `chunk[0]` is in range.
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((n >> 18) & 0x3F) as usize]);
        out.push(B64_ALPHABET[((n >> 12) & 0x3F) as usize]);
        out.push(if chunk.len() > 1 {
            B64_ALPHABET[((n >> 6) & 0x3F) as usize]
        } else {
            b'='
        });
        out.push(if chunk.len() > 2 {
            B64_ALPHABET[(n & 0x3F) as usize]
        } else {
            b'='
        });
    }
    out
}

/// The strict decode of .NET's `Convert.FromBase64String` at the pin, which
/// the recording's runtime applies: `' '`, `'\t'`, `'\r'` and `'\n'` are
/// skipped anywhere; what remains must be a multiple of four characters; `=`
/// is padding only as the last one or two characters; trailing bits are not
/// checked, so a non-canonical payload decodes; and any other byte, including
/// one at or above 0x80, is invalid. `None` is the pin's `FormatException`,
/// which each caller turns into its own bad-payload answer.
fn b64_decode_strict(src: &[u8]) -> Option<Vec<u8>> {
    let mut chars: Vec<u8> = Vec::with_capacity(src.len());
    for &b in src {
        if !matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            chars.push(b);
        }
    }
    if !chars.len().is_multiple_of(4) {
        return None;
    }
    let mut end = chars.len();
    let mut pad = 0usize;
    while end > 0 && chars[end - 1] == b'=' {
        pad += 1;
        end -= 1;
    }
    if pad > 2 || chars[..end].contains(&b'=') {
        return None;
    }
    let quads = chars.len() / 4;
    let mut out = Vec::with_capacity(quads * 3);
    for (qi, quad) in chars.chunks(4).enumerate() {
        let last = qi + 1 == quads;
        let mut n = 0u32;
        for (i, &c) in quad.iter().enumerate() {
            let v = if c == b'=' {
                // Padding sits only in the last quad, at positions two and
                // three; anything else is the illegal-padding case.
                if !last || i < 2 {
                    return None;
                }
                0u8
            } else if (c as usize) < 128 {
                let v = B64_INDEX[c as usize];
                if v == 255 {
                    return None;
                }
                v
            } else {
                return None;
            };
            n = (n << 6) | u32::from(v);
        }
        // One padding byte leaves two of the quad's three, two leave one.
        out.push((n >> 16) as u8);
        if !(last && pad >= 2) {
            out.push((n >> 8) as u8);
        }
        if !(last && pad >= 1) {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// `s_b64.IndexOf` of one UTF-16 unit: the alphabet index, or 0 for a
/// character outside it, the pin's `idx == -1 ? 0 : idx` (15895-15898).
fn alphabet_unit(unit: u16) -> u8 {
    if unit < 128 {
        let v = B64_INDEX[unit as usize];
        if v == 255 { 0 } else { v }
    } else {
        0
    }
}

/// The completely ignorable code points of the server culture en-US, as the
/// pin's runtime compares them: every code point the probe compares equal to
/// the empty string with `CompareInfo.Compare(x, "", CompareOptions.None)`.
/// The pin's repair loop (15872-15880) strips while `str2.EndsWith("=")` —
/// the culture-sensitive *string* overload — and that overload skips these
/// characters and takes the first one left ordinally (docs/found/Q342.md).
/// The probe is committed: `tools/culture-oracle` scans every code point
/// `0000..10FFFF` of the pin's runtime (.NET 10.0.15) under the harness's
/// server culture en-US — `Culture.cs` 84, which `tools/script-oracle` sets
/// the same way — cross-checks each against the pin's call shape
/// `("=" + x).EndsWith("=")` over the whole space, and writes
/// `fixtures/culture-ignorable/ignorable.txt`. The committed en-US run
/// (2026-12-08) reproduced the earlier invariant-culture scan exactly — the
/// same 88 ranges, 962 code points — and the ranges are the probe's result,
/// not a table copied from the C# source.
/// `the_culture_ignorable_table_matches_the_pin_recording` binds this table
/// to that recording exactly, and
/// `strip_culture_padding_walks_the_recorded_boundaries` walks every range's
/// boundaries through `strip_culture_padding` against the recording's
/// verdicts. A lone surrogate has weight and is not in the set.
const CULTURE_IGNORABLE: &[(u32, u32)] = &[
    (0x0000, 0x0008),
    (0x000E, 0x001F),
    (0x007F, 0x0084),
    (0x0086, 0x009F),
    (0x00AD, 0x00AD),
    (0x034F, 0x034F),
    (0x0488, 0x0489),
    (0x0591, 0x05AF),
    (0x05BD, 0x05BD),
    (0x05C4, 0x05C5),
    (0x0600, 0x0605),
    (0x0610, 0x061A),
    (0x061C, 0x061C),
    (0x0640, 0x0640),
    (0x06D6, 0x06DD),
    (0x06DF, 0x06E4),
    (0x06E7, 0x06E8),
    (0x06EA, 0x06ED),
    (0x070F, 0x070F),
    (0x0740, 0x0740),
    (0x0743, 0x0744),
    (0x0747, 0x074A),
    (0x07FA, 0x07FA),
    (0x0890, 0x0891),
    (0x0898, 0x089D),
    (0x08CA, 0x08E2),
    (0x08EA, 0x08EF),
    (0x08F3, 0x08F3),
    (0x0951, 0x0952),
    (0x0F18, 0x0F19),
    (0x0F35, 0x0F35),
    (0x0F37, 0x0F37),
    (0x0F3E, 0x0F3F),
    (0x0F86, 0x0F87),
    (0x0FC6, 0x0FC6),
    (0x17B4, 0x17B5),
    (0x17D3, 0x17D3),
    (0x180A, 0x180F),
    (0x1A7F, 0x1A7F),
    (0x1B6B, 0x1B73),
    (0x1CD0, 0x1CE8),
    (0x1CF4, 0x1CF4),
    (0x1CF7, 0x1CF9),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x2064),
    (0x2066, 0x206F),
    (0x2D7F, 0x2D7F),
    (0xA670, 0xA672),
    (0xA8E0, 0xA8F1),
    (0xFE00, 0xFE0F),
    (0xFE21, 0xFE21),
    (0xFE23, 0xFE26),
    (0xFE28, 0xFE28),
    (0xFE2A, 0xFE2D),
    (0xFE2F, 0xFE2F),
    (0xFE73, 0xFE73),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFB),
    (0x102E0, 0x102E0),
    (0x10EFB, 0x10EFB),
    (0x10EFD, 0x10EFF),
    (0x110BD, 0x110BD),
    (0x110CD, 0x110CD),
    (0x11366, 0x1136C),
    (0x11370, 0x11374),
    (0x113E1, 0x113E2),
    (0x13430, 0x13440),
    (0x13447, 0x13455),
    (0x16FE4, 0x16FE4),
    (0x1BCA0, 0x1BCA3),
    (0x1CF00, 0x1CF2D),
    (0x1CF30, 0x1CF46),
    (0x1D165, 0x1D169),
    (0x1D16D, 0x1D182),
    (0x1D185, 0x1D18B),
    (0x1D1AA, 0x1D1AD),
    (0x1D242, 0x1D244),
    (0x1DA00, 0x1DA36),
    (0x1DA3B, 0x1DA6C),
    (0x1DA75, 0x1DA75),
    (0x1DA84, 0x1DA84),
    (0x1DA9B, 0x1DA9F),
    (0x1DAA1, 0x1DAAF),
    (0x1E8D0, 0x1E8D6),
    (0xE0001, 0xE0001),
    (0xE0020, 0xE007F),
    (0xE0100, 0xE01EF),
];

/// Whether `cp` is completely ignorable in the server culture en-US. The
/// table is the hundred-odd sorted ranges the probe found.
fn culture_ignorable(cp: u32) -> bool {
    CULTURE_IGNORABLE
        .iter()
        .any(|&(start, end)| (start..=end).contains(&cp))
}

/// The pin's repair loop (15873): `while (str2.EndsWith("=")) str2 =
/// str2[..^1];` — the culture-sensitive string overload, which skips the
/// completely ignorable characters at the end and takes the first character
/// left ordinally, so a soft hyphen uncovers a `=` below it. One unit comes
/// off per pass while that character is `=`: this walk finds the last
/// character that is not completely ignorable — a surrogate pair is one
/// character for that test — and when it is the `=`, pops a single unit and
/// walks again, the pin's own rhythm. The one-unit pops are the semantics:
/// a paired ignorable above the `=` uncovers its high surrogate on the next
/// test, the lone surrogate has weight, and the loop stops with it in place
/// (the review's case, docs/found/Q342.md). [`units`] can yield a lone
/// surrogate — a script string carries one as its three-byte UTF-8-style
/// encoding — and the pairing test stays total for those bytes.
fn strip_culture_padding(units: &mut Vec<u16>) {
    let mut len = units.len();
    while len > 0 {
        // The last character that is not completely ignorable, if any.
        let mut at = len;
        let mut last: Option<(usize, u32)> = None;
        while at > 0 {
            at -= 1;
            let (cp, width) = if at >= 1 && is_low(units[at]) && is_high(units[at - 1]) {
                (pair_value(units[at - 1], units[at]) as u32, 2)
            } else {
                (units[at] as u32, 1)
            };
            if culture_ignorable(cp) {
                if width == 2 {
                    // Step the pair whole; the walk continues below it.
                    at -= 1;
                }
                continue;
            }
            last = Some((at, cp));
            break;
        }
        let Some((_, cp)) = last else { break };
        if cp != 0x003D {
            // The last character left is not the padding; the pin stops.
            break;
        }
        // One unit off, as the pin's `str2[..^1]` takes, then the suffix is
        // tested again: an ignorable pair above the `=` loses its low unit
        // and the lone high surrogate below stops the next test.
        units.pop();
        len -= 1;
    }
}

/// Whether a `%XX` run starts at `i`. The length test comes first and
/// covers all three reads: the inner run loop can reach `i == src.len()`
/// when a run ends at the end of the string.
fn starts_run(src: &[u8], i: usize) -> bool {
    i + 2 < src.len()
        && src[i] == b'%'
        && src[i + 1].is_ascii_hexdigit()
        && src[i + 2].is_ascii_hexdigit()
}

fn hex_value(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        // `starts_run` admitted A-F; the guard keeps this total.
        _ => b - b'A' + 10,
    }
}

/// Emits one `%XX` run: the bytes decode as UTF-8, and an invalid subpart
/// leaves as its own original `%XX` text — the three source characters of
/// each undecodable byte, in `original`, spelling and all. That is what
/// .NET 10's `UnescapeDataString` does with `%FF` while decoding `%C3%A9`
/// to `é`, and what the pin's runtime says `"%aF%65"`: `"%aFe"`.
fn flush_run(out: &mut Vec<u8>, run: &[u8], original: &[u8]) {
    let mut done = 0usize;
    while done < run.len() {
        let rest = &run[done..];
        match std::str::from_utf8(rest) {
            Ok(decoded) => {
                out.extend_from_slice(decoded.as_bytes());
                done = run.len();
            }
            Err(err) => {
                let valid = err.valid_up_to();
                if valid > 0 {
                    // The valid prefix is UTF-8 already; its bytes are the
                    // characters' encodings.
                    out.extend_from_slice(&rest[..valid]);
                    done += valid;
                }
                // `error_len` is `None` only for a sequence cut by the end
                // of the run, which leaves as its own text as well.
                let invalid = err.error_len().unwrap_or(rest.len() - valid);
                // The undecodable bytes leave with the spelling the script
                // wrote, not an uppercase re-encoding of them.
                out.extend_from_slice(&original[done * 3..(done + invalid) * 3]);
                done += invalid;
            }
        }
    }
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
pub(crate) fn found(units: &[u16], pattern: &[u16], from: usize, fold: bool) -> i32 {
    match find_from(units, pattern, from, fold) {
        Some(at) => at as i32,
        None => -1,
    }
}

pub(crate) fn find_from(units: &[u16], pattern: &[u16], from: usize, fold: bool) -> Option<usize> {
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
pub(crate) fn fold_hit(units: &[u16], pattern: &[u16], at: usize) -> bool {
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

pub(crate) fn is_high(unit: u16) -> bool {
    (0xD800..0xDC00).contains(&unit)
}

pub(crate) fn is_low(unit: u16) -> bool {
    (0xDC00..0xE000).contains(&unit)
}

pub(crate) fn pair_value(high: u16, low: u16) -> i32 {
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
/// only where the pin's bodies encode to bytes: the say and print path
/// in the shim, which is where the pin's chat bytes come from too, and
/// the base64 and URL boundaries in [`string_to_base64`], [`escape_url`]
/// and [`xor_base64_strings_correct`], through [`strict_utf8`].
pub(crate) fn bytes(units: &[u16]) -> Vec<u8> {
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

/// `Utils.StringToBytesNoTerm(source, maxlen)` — the pin's `osUTF8(string,
/// maxlen)` conversion (`OpenMetaverse.Types/UtilsConversions.cs` 2017-2031
/// at libopenmetaverse a3596616, its byte-count walk at 2448-2500 and its
/// encode walk at 2033-2099; `OSSL_Api.cs` 2276 and `LSLSystemAPI.cs` 12244
/// at Pin10 build the notecard text through it). The walk runs over the
/// engine's bytes decoded to UTF-16 units by [`units`], exactly as the pin's
/// runs over its .NET string's units, and keeps the pin's four rules:
///
/// - the string stops at its first NUL unit, in the count and in the encode;
/// - a unit past the remaining budget stops the walk whole: a two-byte unit
///   needs two free bytes, a three-byte unit three, a surrogate pair four,
///   and a unit that does not fit is left out rather than cut mid-character;
/// - a lone low surrogate is skipped, and a lone high surrogate consumes the
///   unit after it and writes nothing for either — the pair is the only
///   surrogate shape that writes bytes;
/// - everything else writes its standard UTF-8 form, a valid pair its four
///   bytes.
///
/// The result is at most `maxlen` bytes and never ends mid-character. The
/// scene side reaches it for the notecard text (`osMakeNotecard`'s
/// `OsslSaveNotecard`), the one ported body that cuts text to a byte cap.
pub fn string_to_bytes_no_term(src: &[u8], maxlen: usize) -> Vec<u8> {
    let units = units(src);
    let mut out = Vec::with_capacity(src.len().min(maxlen));
    let mut nbytes = 0usize;
    let mut i = 0usize;
    while i < units.len() && nbytes < maxlen {
        let unit = units[i];
        i += 1;
        if unit == 0 {
            break;
        }
        if unit <= 0x7f {
            out.push(unit as u8);
            nbytes += 1;
            continue;
        }
        if unit < 0x800 {
            if nbytes.saturating_add(2) > maxlen {
                break;
            }
            out.push(0xc0 | ((unit >> 6) as u8 & 0x1f));
            out.push(0x80 | (unit as u8 & 0x3f));
            nbytes += 2;
            continue;
        }
        if (0xd800..0xe000).contains(&unit) {
            if unit >= 0xdc00 {
                // A lone low surrogate: the pin's walk skips it.
                continue;
            }
            if i == units.len() {
                // A lone high surrogate at the string's end.
                break;
            }
            let next = units[i];
            i += 1;
            if !(0xdc00..=0xdfff).contains(&next) {
                // The unit after a lone high surrogate is consumed unread,
                // the pair's only other shape the pin writes.
                continue;
            }
            if nbytes.saturating_add(4) > maxlen {
                break;
            }
            let value = 0x10000 + (((unit as u32) - 0xd800) << 10) + ((next as u32) - 0xdc00);
            // The pin's own four-byte form of the pair (UtilsConversions.cs
            // 2085-2090), which is UTF-8's; a pair of in-range halves is
            // always a valid scalar value, so no conversion can fail here.
            out.push(0xf0 | ((value >> 18) as u8 & 0x07));
            out.push(0x80 | ((value >> 12) as u8 & 0x3f));
            out.push(0x80 | ((value >> 6) as u8 & 0x3f));
            out.push(0x80 | (value as u8 & 0x3f));
            nbytes += 4;
            continue;
        }
        if nbytes.saturating_add(3) > maxlen {
            break;
        }
        out.push(0xe0 | ((unit >> 12) as u8 & 0x0f));
        out.push(0x80 | ((unit >> 6) as u8 & 0x3f));
        out.push(0x80 | (unit as u8 & 0x3f));
        nbytes += 3;
    }
    out
}

fn char_bytes(c: char) -> Vec<u8> {
    let mut buf = [0u8; 4];
    c.encode_utf8(&mut buf).as_bytes().to_vec()
}

/// The bytes .NET's UTF-8 encoder writes for a string: an unpaired surrogate
/// leaves as U+FFFD's `EF BF BD`, one replacement character per surrogate.
/// A Ferroan string carries the unpaired unit as its three-byte UTF-8-style
/// encoding, and the encoder rewrites exactly those triples — length for
/// length — while valid UTF-8, pairs included, passes through untouched.
/// The pin's bodies reach this encoder at every string-to-bytes boundary:
/// `Convert.ToBase64String(Encoding.UTF8.GetBytes(str))` at 15818,
/// `Uri.EscapeDataString` at 16025, and the `llStringToBase64` that
/// `llXorBase64StringsCorrect` ends with (15919). The harness probe of
/// 2026-12-08 (docs/found/Q342.md) confirmed the pin's VM strings hold the
/// surrogate as one character and each of those boundaries replaces it with
/// one U+FFFD.
fn strict_utf8(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0usize;
    while i < src.len() {
        if src[i] == 0xED
            && i + 2 < src.len()
            && (0xA0..=0xBF).contains(&src[i + 1])
            && (0x80..=0xBF).contains(&src[i + 2])
        {
            out.extend_from_slice(b"\xEF\xBF\xBD");
            i += 3;
        } else {
            out.push(src[i]);
            i += 1;
        }
    }
    out
}

/// The bytes the pin's UTF-8 encoder writes for the string the engine holds:
/// an unpaired UTF-16 unit leaves as U+FFFD's `EF BF BD`, and a high surrogate
/// immediately followed by a low one leaves as the one code point's four UTF-8
/// bytes, because the pin's VM holds the pair as one .NET string and
/// concatenates with .NET's `+` (`Interpreter.Actions.cs` `Op_Concat`,
/// 1747-1756) while the engine hands the two units' three-byte encodings over
/// side by side.
///
/// This is the Rust form of `strict_utf8_text` in `executor.cpp` — the
/// conversion `ll_start_say` applies to the say's message before the outbox,
/// the hash family applies to every digest input, and Q364's chat path applies
/// to `llWhisper` and `llShout` in `scene_chat` before the frame reads the text
/// — and [`super::rsa`]'s `pin_data_bytes` is the same rule a third time.
///
/// [`strict_utf8`] above is deliberately not this. It replaces each three-byte
/// surrogate encoding with one U+FFFD on its own, so a *joined* pair would
/// leave as six replacement characters where the pin's encoder writes four
/// bytes; that is the answer the boundaries it serves were probed for
/// (docs/found/Q342.md, 2026-12-08) and not this one's. A caller that needs
/// the pair joined takes this function.
///
/// The conversion never grows — three bytes to three for a lone unit, six to
/// four for a joined pair, every other byte through unchanged — so a bound a
/// caller holds on the input is still a bound on the output, and no limit row
/// moves. Text with no `ED` byte holds no surrogate encoding at all (`ED` is a
/// lead byte, never a continuation), and is borrowed back unchanged.
pub fn strict_utf8_text(src: &[u8]) -> Cow<'_, [u8]> {
    if !src.contains(&0xED) {
        return Cow::Borrowed(src);
    }
    let mut out = Vec::with_capacity(src.len());
    let mut i = 0usize;
    while i < src.len() {
        if src[i] == 0xED
            && i + 2 < src.len()
            && (0xA0..=0xBF).contains(&src[i + 1])
            && (0x80..=0xBF).contains(&src[i + 2])
        {
            // `ED` fixes the top nibble at 0xD, so the second byte's range
            // leaves the unit in D800-DFFF and the subtraction below cannot
            // underflow.
            let unit = 0xD000 | (((src[i + 1] & 0x3F) as u32) << 6) | ((src[i + 2] & 0x3F) as u32);
            // A high surrogate whose next three bytes are a well-formed low
            // one is the pair the pin's .NET string holds as one code point,
            // and its encoder writes those four bytes.
            let low = if unit < 0xDC00 && i + 5 < src.len() && src[i + 3] == 0xED {
                let next =
                    0xD000 | (((src[i + 4] & 0x3F) as u32) << 6) | ((src[i + 5] & 0x3F) as u32);
                if (0xA0..=0xBF).contains(&src[i + 4])
                    && (0x80..=0xBF).contains(&src[i + 5])
                    && next >= 0xDC00
                {
                    Some(next)
                } else {
                    None
                }
            } else {
                None
            };
            if let Some(next) = low {
                let value = 0x10000 + (unit - 0xD800) * 0x400 + (next - 0xDC00);
                out.push(0xF0 | ((value >> 18) & 0x07) as u8);
                out.push(0x80 | ((value >> 12) & 0x3F) as u8);
                out.push(0x80 | ((value >> 6) & 0x3F) as u8);
                out.push(0x80 | (value & 0x3F) as u8);
                i += 6;
                continue;
            }
            out.extend_from_slice(b"\xEF\xBF\xBD");
            i += 3;
            continue;
        }
        out.push(src[i]);
        i += 1;
    }
    Cow::Owned(out)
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
    fn the_boundary_conversion_rewrites_only_the_three_byte_forms() {
        // The pin's encoder replaces each unpaired surrogate with one
        // U+FFFD; the engine's three-byte form is exactly what the encoder
        // cannot pair, so each triple becomes those three bytes and nothing
        // else does (docs/found/Q342.md, the harness probe).
        assert_eq!(strict_utf8(b"\xED\xA0\x80"), b"\xEF\xBF\xBD");
        assert_eq!(strict_utf8(b"\xED\xBF\xBF"), b"\xEF\xBF\xBD");
        assert_eq!(strict_utf8(b"\xEF\xBF\xBD"), b"\xEF\xBF\xBD");
        assert_eq!(strict_utf8("\u{1F600}".as_bytes()), "\u{1F600}".as_bytes());
        // The high-surrogate form the swap leaves (ED B8 80) is one too.
        assert_eq!(strict_utf8(b"\xED\xB8\x80"), b"\xEF\xBF\xBD");
        // A triple cut by the end of the string stays: the conversion needs
        // all three bytes, and no engine string ends mid-form.
        assert_eq!(strict_utf8(b"a\xED\xA0"), b"a\xED\xA0");
        assert_eq!(strict_utf8(b""), b"");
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

    /// Q364's chat conversion: the Rust form of `strict_utf8_text` in
    /// `executor.cpp`. The pair is the case that separates it from
    /// [`strict_utf8`], which leaves a joined pair as six replacement
    /// characters; the rest are the shapes the engine hands a chat message.
    #[test]
    fn strict_utf8_text_joins_a_pair_and_replaces_a_lone_unit() {
        // The engine's three-byte form of U+1F600's two units, side by side.
        let engine_pair = b"\xED\xA0\xBD\xED\xB8\x80";
        assert_eq!(units(engine_pair), vec![0xD83D, 0xDE00]);
        assert_eq!(strict_utf8_text(engine_pair), "\u{1F600}".as_bytes());
        // The same pair as the pin's encoder writes it, native UTF-8: no `ED`
        // byte, so it is borrowed back and not rewritten.
        let native = "\u{1F600}".as_bytes();
        assert!(matches!(strict_utf8_text(native), Cow::Borrowed(_)));
        assert_eq!(strict_utf8_text(native), native);
        // The two wrong answers for the same six bytes, which is why the chat
        // path takes this function. The pair-blind conversion above replaces
        // each triple on its own and leaves two replacement characters; the
        // lossy read the frame would make with no conversion at all leaves
        // three per byte of the encoding, six in all. The pin's encoder writes
        // four bytes. The `len` calls are byte counts, since `str::len` counts
        // an encoding's bytes and both the pin's cut and its encoder measure
        // bytes.
        assert_eq!(strict_utf8(engine_pair).len(), 6);
        assert_eq!(String::from_utf8_lossy(engine_pair).len(), 18);
        // The same lossy read for each lone half, which is what the chat path
        // carried for them before the conversion: one replacement character per
        // byte of the three-byte encoding, so nine where the pin's encoder
        // writes three, and eleven where the half sits between two ASCII bytes.
        assert_eq!(String::from_utf8_lossy(b"\xED\xA0\xBD").len(), 9);
        assert_eq!(String::from_utf8_lossy(b"a\xED\xA0\xBDb").len(), 11);
        // Each lone half on its own, high and low.
        assert_eq!(
            strict_utf8_text(b"\xED\xA0\xBD"),
            b"\xEF\xBF\xBD".as_slice()
        );
        assert_eq!(
            strict_utf8_text(b"\xED\xB8\x80"),
            b"\xEF\xBF\xBD".as_slice()
        );
        // A lone half beside ASCII on both sides, mid-string as the chat cases
        // put it.
        assert_eq!(
            strict_utf8_text(b"a\xED\xA0\xBDb"),
            b"a\xEF\xBF\xBDb".as_slice()
        );
        // A high surrogate whose next three bytes are not a low one is a lone
        // unit, and a low surrogate is never joined to what follows it.
        assert_eq!(
            strict_utf8_text(b"\xED\xA0\xBD\x61"),
            b"\xEF\xBF\xBD\x61".as_slice()
        );
        assert_eq!(
            strict_utf8_text(b"\xED\xB8\x80\xED\xA0\xBD"),
            b"\xEF\xBF\xBD\xEF\xBF\xBD".as_slice()
        );
        // A `ED` triple cut short by the end of the text is not a surrogate
        // encoding, and every byte of it passes through.
        assert_eq!(strict_utf8_text(b"\xED\xA0"), b"\xED\xA0".as_slice());
        assert_eq!(
            strict_utf8_text(b"\xED\xC0\x80"),
            b"\xED\xC0\x80".as_slice()
        );
        // A pair truncated at the end leaves its high half alone.
        assert_eq!(
            strict_utf8_text(b"\xED\xA0\xBD\xED\xB8"),
            b"\xEF\xBF\xBD\xED\xB8".as_slice()
        );
        // Valid text is never rewritten, and a two-byte character passes.
        let text = "a\u{E9}b\u{1F600}c";
        assert!(matches!(
            strict_utf8_text(text.as_bytes()),
            Cow::Borrowed(_)
        ));
        assert_eq!(strict_utf8_text(text.as_bytes()), text.as_bytes());
        // The conversion never grows: three bytes to three for a lone unit and
        // six to four for a pair, so a caller's bound still bounds it.
        let cases: [&[u8]; 5] = [
            engine_pair,
            b"\xED\xA0\xBD",
            b"a\xED\xA0\xBDb",
            text.as_bytes(),
            b"",
        ];
        for case in cases {
            assert!(
                strict_utf8_text(case).len() <= case.len(),
                "the conversion grew {} into {}",
                case.len(),
                strict_utf8_text(case).len()
            );
        }
    }

    #[test]
    fn base64_uses_the_standard_alphabet() {
        assert_eq!(string_to_base64(b"abcdef"), b"YWJjZGVm");
        assert_eq!(string_to_base64(b""), b"");
        assert_eq!(string_to_base64("\u{E9}".as_bytes()), b"w6k=");
        assert_eq!(string_to_base64("\u{1F600}".as_bytes()), b"8J+YgA==");
        // A lone surrogate rides in as the engine's three-byte form and the
        // pin's encoder leaves it as the U+FFFD bytes: the same base64 as a
        // valid U+FFFD character (docs/found/Q342.md, the harness probe).
        assert_eq!(string_to_base64(b"\xED\xA0\x80"), b"77+9");
        assert_eq!(string_to_base64(b"\xEF\xBF\xBD"), b"77+9");
        assert_eq!(base64_to_string(b"YWJjZGVm"), b"abcdef");
        assert_eq!(base64_to_string(b""), b"");
        assert_eq!(base64_to_string(b"w6k="), "\u{E9}".as_bytes());
        assert_eq!(base64_to_string(b"8J+YgA=="), "\u{1F600}".as_bytes());
    }

    #[test]
    fn base64_decode_is_strict_like_the_pin() {
        // A bad payload is "" with no shout: the pin's catch swallows the
        // FormatException.
        assert_eq!(base64_to_string(b"!!!!"), b"");
        // The padding is required: missing, three, or mid-string are all bad.
        assert_eq!(base64_to_string(b"QQ"), b"");
        assert_eq!(base64_to_string(b"A==="), b"");
        assert_eq!(base64_to_string(b"AB=+"), b"");
        // The four whitespace characters are skipped anywhere.
        assert_eq!(base64_to_string(b" YWJj "), b"abc");
        assert_eq!(base64_to_string(b"YW\tJj\n"), b"abc");
        // The trailing bits are not checked.
        assert_eq!(base64_to_string(b"AR=="), b"\x01");
        // Each invalid byte leaves as its own U+FFFD, and the body replaces
        // each with "?".
        assert_eq!(base64_to_string(b"//8="), b"??");
        // A valid U+FFFD in the payload is replaced too.
        assert_eq!(base64_to_string(b"77+9"), b"?");
    }

    #[test]
    fn integer_base64_follows_the_tables() {
        // The encoder always writes eight characters with the last two "=";
        // the left shift wraps and the right shifts are arithmetic.
        assert_eq!(integer_to_base64(0), b"AAAAAA==");
        assert_eq!(integer_to_base64(1), b"AAAAAQ==");
        assert_eq!(integer_to_base64(-1), b"/////w==");
        assert_eq!(integer_to_base64(i32::MIN), b"gAAAAA==");
        assert_eq!(integer_to_base64(123456), b"AAHiQA==");
        assert_eq!(integer_to_base64(-123456), b"//4dwA==");
        // The decoder reads the other table and is not the inverse: "="
        // stops with the partial value, a character at or above 128 stops
        // with it, a negative digit zeroes the whole call, and only the
        // first six characters are read.
        assert_eq!(base64_to_integer(b""), 0);
        assert_eq!(base64_to_integer(b"*"), 0);
        assert_eq!(base64_to_integer(b"AAAAAAAAA"), 0);
        assert_eq!(base64_to_integer(b"AB=="), 1048576);
        assert_eq!(base64_to_integer(b"QQ=="), 1090519040);
        assert_eq!(base64_to_integer("AB\u{C8}".as_bytes()), 1048576);
        assert_eq!(base64_to_integer("\u{C8}".as_bytes()), 0);
        assert_eq!(base64_to_integer(b"YWJjZGVm"), 1633837924);
    }

    #[test]
    fn xor_base64_forms() {
        // The same inputs on the two no-sleep forms.
        assert_eq!(
            xor_base64_strings_correct(b"YWJj", b"YWJk").unwrap(),
            b"AAAH"
        );
        assert_eq!(xor_base64(b"YWJj", b"YWJk"), b"AAAH");
        // An empty first returns that string; an empty second returns the
        // first.
        assert_eq!(xor_base64_strings_correct(b"", b"zz").unwrap(), b"");
        assert_eq!(xor_base64_strings_correct(b"YWJj", b"").unwrap(), b"YWJj");
        assert_eq!(xor_base64(b"", b"zz"), b"");
        assert_eq!(xor_base64(b"zz", b""), b"zz");
        // A bad payload is ""; a second that decodes to no bytes returns the
        // first.
        assert_eq!(xor_base64(b"!!!!", b"YWJj"), b"");
        assert_eq!(xor_base64(b"YWJj", b" "), b"YWJj");
        assert_eq!(xor_base64_strings(b"!!!!", b"YWJj").unwrap(), b"");
        // The sleeping form's body; its 300 ms sleep is the shim's, not
        // this function's.
        assert_eq!(xor_base64_strings(b"YWJj", b"YWJk").unwrap(), b"AAAH");
        assert_eq!(xor_base64_strings(b"", b"zz").unwrap(), b"");
        assert_eq!(xor_base64_strings(b"zz", b"").unwrap(), b"zz");
        // The repair of the second string: padding stripped, then the
        // remainder cut or padded. The first string's padding is appended
        // to the output even when the data does not need it.
        assert_eq!(xor_base64_strings(b"YWJ=", b"QQ==").unwrap(), b"IGZ=");
        assert_eq!(xor_base64_strings(b"YWJ", b"QQ").unwrap(), b"");
        assert_eq!(xor_base64_strings(b"YWJj", b"QQ").unwrap(), b"IGZz");
        assert_eq!(xor_base64_strings(b" YWJj", b"YWJk").unwrap(), b"YOft7");
        // A second key that repairs to empty while the first is not divides
        // by zero on the pin and kills the script.
        assert!(matches!(xor_base64_strings(b"YWJj", b"Q"), Err(DivideZero)));
        assert!(matches!(
            xor_base64_strings(b"YWJj", b"====="),
            Err(DivideZero)
        ));
        // A non-empty second payload that decodes to "" kills the Correct
        // form: the loop reads the empty string's first unit.
        assert!(matches!(
            xor_base64_strings_correct(b"YWJj", b"!!!!"),
            Err(IndexOutside)
        ));
        // "7aSA" decodes to the three-byte surrogate form ED A4 80, which
        // is no code point: the pin's llBase64ToString (15819) reads it
        // through .NET's lossy decoder, each invalid byte one U+FFFD, and
        // replaces the replacements with "?", so the xor takes the question
        // marks — U+0100 ^ U+003F is U+013F — and the ending encodes that:
        // "xL8=", the recorded shape of a bad payload on the second side.
        assert_eq!(
            xor_base64_strings_correct(b"xIA=", b"7aSA").unwrap(),
            b"xL8="
        );
        // The payloads decode to U+8000 and U+5900; their xor leaves the
        // unpaired U+D900 in the result string, and the Correct form's
        // llStringToBase64 ending (15919) encodes it through the lossy
        // UTF-8 encoder as the U+FFFD bytes' base64, not the engine's
        // three-byte form's — the recorded cor.xorsurr.
        assert_eq!(
            xor_base64_strings_correct(b"6ICA", b"5aSA").unwrap(),
            b"77+9"
        );
    }

    #[test]
    fn the_repair_strips_with_the_culture_sensitive_ends_with() {
        // The review's probe: the pin's repair loop strips while
        // `str2.EndsWith("=")` — the culture-sensitive string overload,
        // which skips the completely ignorable characters — so the soft
        // hyphen in the key is skipped and the padding it uncovers comes
        // off too: `"YQ=="` xors with the repaired `"YQ"` to `"AA=="`. The
        // literal-equality strip stopped at the soft hyphen, the payload
        // then failed validation, and the call said `""`. Every value here
        // is the probe's, run through the pin's body on .NET 10 under the
        // invariant culture the harness then ran; the committed en-US scan
        // reproduced the same ranges (docs/found/Q342.md).
        assert_eq!(
            xor_base64_strings(b"YQ==", "YQ=\u{AD}=".as_bytes()).unwrap(),
            b"AA=="
        );
        assert_eq!(
            xor_base64_strings(b"AAAA", "YQ=\u{AD}=".as_bytes()).unwrap(),
            b"YQYQ"
        );
        assert_eq!(
            xor_base64_strings(b"YWJj", "YQ=\u{AD}=".as_bytes()).unwrap(),
            b"AGRz"
        );
        // A zero-width space uncovers the padding the same way.
        assert_eq!(
            xor_base64_strings(b"YQ==", "YQ=\u{200B}=".as_bytes()).unwrap(),
            b"AA=="
        );
        // The strip stops — the last character left is a `Q` — and the
        // mod-one cut then pops the ignorable itself.
        assert_eq!(
            xor_base64_strings(b"YQ==", "QQQQ\u{0591}".as_bytes()).unwrap(),
            b"IA=="
        );
        // A key of nothing but ignorables repairs to empty and divides by
        // zero, as `"Q"` does.
        assert!(matches!(
            xor_base64_strings(b"YQ==", "\u{AD}".as_bytes()),
            Err(DivideZero)
        ));
        // An ignorable after the data stops the strip: the last character
        // left is not `=`, so the payload stays bad.
        assert_eq!(
            xor_base64_strings(b"YQ==", "QQ\u{200B}".as_bytes()).unwrap(),
            b""
        );
        assert_eq!(
            xor_base64_strings(b"YQ==", "QQ\u{200B}=".as_bytes()).unwrap(),
            b""
        );
        assert_eq!(
            xor_base64_strings(b"YQ==", "QQ\u{AD}".as_bytes()).unwrap(),
            b""
        );
        // A character with weight is never skipped: TAB, DEL and a space.
        assert_eq!(
            xor_base64_strings(b"YQ==", "QQ\u{0009}".as_bytes()).unwrap(),
            b""
        );
        assert_eq!(
            xor_base64_strings(b"YQ==", "QQ\u{007F}=".as_bytes()).unwrap(),
            b""
        );
        assert_eq!(xor_base64_strings(b"YQ==", b"QQ ").unwrap(), b"");
        // A non-BMP ignorable is one character for the comparison: the walk
        // steps over the pair, finds the `Q`, and nothing strips; the
        // mod-three padding then leaves the payload bad.
        assert_eq!(
            xor_base64_strings(b"YQ==", "Q\u{1D189}".as_bytes()).unwrap(),
            b""
        );
        // The review's case: the key ends with the supplementary ignorable
        // (U+1D189) above the padding. The pin's loop takes one unit off per
        // test: the pair's low unit comes off, the lone high surrogate it
        // leaves has weight, the next test fails, and the payload stays bad.
        // The bulk strip the review rejected took the pair and the '=' in
        // one pass and said "AA==" instead.
        assert_eq!(
            xor_base64_strings(b"YQ==", "YQ=\u{1D189}".as_bytes()).unwrap(),
            b""
        );
        // A key made only of ignorables has no non-ignorable character at
        // all, and the probed EndsWith says false: nothing strips, the mod
        // pads the ignorables with "=", the payload is no longer ASCII, and
        // the call says "".
        assert_eq!(
            xor_base64_strings(b"YQ==", "\u{AD}\u{AD}".as_bytes()).unwrap(),
            b""
        );
        assert_eq!(
            xor_base64_strings(b"AAAA", "\u{200B}\u{200B}".as_bytes()).unwrap(),
            b""
        );
    }

    #[test]
    fn the_strip_takes_one_unit_per_pass() {
        // The pin's loop pops one unit per pass and re-tests, and the
        // pops are the semantics: a supplementary ignorable above the
        // padding loses its low unit and the lone high surrogate stops the
        // walk. The bulk strip the review rejected took the pair and the
        // '=' in one pass (docs/found/Q342.md).
        let mut units: Vec<u16> = "YQ=\u{1D189}".encode_utf16().collect();
        strip_culture_padding(&mut units);
        assert_eq!(units, vec![b'Y' as u16, b'Q' as u16, b'=' as u16, 0xD834]);
        // The same pair with no '=' under it: the walk never reaches a
        // padding and nothing comes off.
        let mut plain: Vec<u16> = "Q\u{1D189}".encode_utf16().collect();
        strip_culture_padding(&mut plain);
        assert_eq!(plain, "Q\u{1D189}".encode_utf16().collect::<Vec<u16>>());
        // A BMP ignorable still strips whole: the '=' comes off, the pass
        // below uncovers it again, and both the padding and the soft hyphen
        // end up off.
        let mut bmp: Vec<u16> = "YQ=\u{AD}=".encode_utf16().collect();
        strip_culture_padding(&mut bmp);
        assert_eq!(bmp, "YQ".encode_utf16().collect::<Vec<u16>>());
        // A trailing '=' with nothing above it comes off on its own pass.
        let mut pad: Vec<u16> = "YQ=".encode_utf16().collect();
        strip_culture_padding(&mut pad);
        assert_eq!(pad, "YQ".encode_utf16().collect::<Vec<u16>>());
    }

    /// The recording `tools/culture-oracle` wrote at the pin: every
    /// non-comment line is one inclusive range of completely ignorable code
    /// points, ascending (fixtures/culture-ignorable/README.md).
    fn recorded_ignorable_ranges() -> Vec<(u32, u32)> {
        const RECORDING: &str =
            include_str!("../../../../fixtures/culture-ignorable/ignorable.txt");
        RECORDING
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let mut parts = line.split('-');
                let start =
                    u32::from_str_radix(parts.next().expect("a range start"), 16).expect("hex");
                let end = u32::from_str_radix(parts.next().expect("a range end"), 16).expect("hex");
                assert!(
                    parts.next().is_none(),
                    "a range line holds exactly two code points: {line}"
                );
                assert!(start <= end, "a recorded range ascends: {line}");
                (start, end)
            })
            .collect()
    }

    /// Appends `cp` to `units` the way the engine's bytes reach the strip: a
    /// BMP code point is one unit and an astral one a pair. A surrogate value
    /// is not a code point and no recording holds one, but the helper stays
    /// total for any recording the probe can write: it goes in as the lone
    /// unit it is.
    fn push_recorded_unit(units: &mut Vec<u16>, cp: u32) {
        if cp < 0x10000 {
            units.push(cp as u16);
        } else {
            let v = cp - 0x10000;
            units.push(0xD800u16 + (v >> 10) as u16);
            units.push(0xDC00u16 + (v & 0x3FF) as u16);
        }
    }

    #[test]
    fn the_culture_ignorable_table_matches_the_pin_recording() {
        // The table the repair strip reads is the pin's recording, not an
        // assertion: tools/culture-oracle scanned every code point of the
        // runtime the pin's harness ran on under the harness's server
        // culture en-US and wrote the ranges; the earlier invariant-culture
        // scan reproduced the same bounds (docs/found/Q342.md). The
        // comparison is exact, so a wrong, missing or extra bound in any of
        // the ranges — not only the few the end-to-end tests reach — changes
        // the strip and fails here, and so does a recording edited away from
        // the table.
        let recorded = recorded_ignorable_ranges();
        assert!(!recorded.is_empty(), "the recording holds no ranges");
        assert_eq!(
            CULTURE_IGNORABLE.to_vec(),
            recorded,
            "the table and the recording of tools/culture-oracle differ"
        );
    }

    #[test]
    fn strip_culture_padding_walks_the_recorded_boundaries() {
        // One boundary code point per recorded range — its first and last,
        // and the code point on each side of them — through the real strip.
        // The pin's repair loop (LSLSystemAPI.cs:15873) takes one unit off
        // per test, so "AB=" + cp + "=" strips down to "AB" when cp is a
        // completely ignorable BMP code point: the EndsWith comparison skips
        // it, uncovers the '=' below, and the pops take both. A supplementary
        // ignorable is one character for the comparison but two units for the
        // pops: the low unit comes off, the lone high surrogate it leaves has
        // weight, and the strip stops at "AB=" + high unit. Otherwise the
        // last character that is not completely ignorable is cp itself, not
        // the pad, and the strip stops at "AB=" + cp. The verdicts are the
        // recording's, not the table's, so a wrong classification or a wrong
        // walk fails here. No recorded range touches U+003D, so '=' — the one
        // character the pin's EndsWith matches literally — is never a
        // boundary; the expected value carries the exception anyway, total
        // for any recording.
        let recorded = recorded_ignorable_ranges();
        for &(start, end) in &recorded {
            let mut boundaries = vec![start, end];
            if start > 0 {
                boundaries.push(start - 1);
            }
            if end < 0x10FFFF {
                boundaries.push(end + 1);
            }
            for cp in boundaries {
                let ignorable = recorded.iter().any(|&(s, e)| (s..=e).contains(&cp));
                assert_eq!(
                    culture_ignorable(cp),
                    ignorable,
                    "U+{cp:X} is classified against the recording"
                );
                let mut units: Vec<u16> = "AB=".encode_utf16().collect();
                push_recorded_unit(&mut units, cp);
                units.extend("=".encode_utf16());
                strip_culture_padding(&mut units);
                // An ignorable BMP cp lets the strip reach the '=' below
                // and take it too; '=' itself, the one literal match, comes
                // off every pass; anything else stops the strip and stays.
                // An ignorable supplementary cp stops the strip one unit
                // short: the pop splits the pair and the lone high surrogate
                // it leaves keeps the payload bad.
                let expected: Vec<u16> = if cp == 0x003D || (ignorable && cp < 0x10000) {
                    "AB".encode_utf16().collect()
                } else if ignorable {
                    let mut kept = "AB=".encode_utf16().collect::<Vec<u16>>();
                    kept.push(0xD800u16 + ((cp - 0x10000) >> 10) as u16);
                    kept
                } else {
                    let mut kept = "AB=".encode_utf16().collect::<Vec<u16>>();
                    push_recorded_unit(&mut kept, cp);
                    kept
                };
                assert_eq!(units, expected, "U+{cp:X} strips against the recording");
            }
        }
    }

    #[test]
    fn url_escape_and_unescape() {
        // Escape keeps the unreserved set and escapes everything else as the
        // uppercase percent escapes of the UTF-8 bytes.
        assert_eq!(escape_url(b" "), b"%20");
        assert_eq!(escape_url(b"a b"), b"a%20b");
        assert_eq!(escape_url("\u{E9}".as_bytes()), b"%C3%A9");
        assert_eq!(escape_url("\u{1F600}".as_bytes()), b"%F0%9F%98%80");
        assert_eq!(escape_url(b"-_.~!"), b"-_.~%21");
        assert_eq!(escape_url(b"/:?&=+"), b"%2F%3A%3F%26%3D%2B");
        // A lone surrogate rides in as the engine's three-byte form and
        // escapes as one %EF%BF%BD — the recording's esc.lone — through the
        // same lossy boundary as the valid U+FFFD character.
        assert_eq!(escape_url(b"\xED\xA0\x80"), b"%EF%BF%BD");
        assert_eq!(escape_url(b"\xEF\xBF\xBD"), b"%EF%BF%BD");
        // Unescape decodes the valid runs and leaves bad sequences as their
        // own text; an invalid subpart of a run leaves as its "%XX".
        assert_eq!(unescape_url(b"a%zzb%"), b"a%zzb%");
        assert_eq!(unescape_url(b"100%"), b"100%");
        assert_eq!(unescape_url(b"%2"), b"%2");
        assert_eq!(unescape_url(b"a%20b"), b"a b");
        assert_eq!(unescape_url(b"%C3%A9"), "\u{E9}".as_bytes());
        assert_eq!(unescape_url(b"%FF"), b"%FF");
        assert_eq!(unescape_url(b"%C3%28"), b"%C3(");
        assert_eq!(unescape_url(b"%FF%41"), b"%FFA");
        assert_eq!(unescape_url(b"%E0%80%80"), b"%E0%80%80");
        assert_eq!(unescape_url(b"%2525"), b"%25");
        assert_eq!(unescape_url(b"a+b"), b"a+b");
        // The review's probe: an undecodable byte leaves with its own
        // spelling while the adjacent valid escape decodes.
        assert_eq!(unescape_url(b"%aF%65"), b"%aFe");
        assert_eq!(unescape_url(b"%65%aF"), b"e%aF");
        // A run cut by the end of the string, and a lowercase valid leading
        // byte with an invalid continuation, keep the written spelling.
        assert_eq!(unescape_url(b"%c3"), b"%c3");
        assert_eq!(unescape_url(b"%c3%28"), b"%c3(");
        // A lowercase valid run still decodes.
        assert_eq!(unescape_url(b"%c3%a9"), "\u{E9}".as_bytes());
    }
}

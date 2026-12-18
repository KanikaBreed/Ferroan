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
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The twelve plain string helpers of P4.F1.12 follow osStringStartsWith,
// osStringEndsWith, the two osStringIndexOf, the two osStringLastIndexOf,
// osStringRemove, osStringReplace, the two osStringSubString,
// iwReplaceString and iwValidateURL, with the collation model the
// culture-aware StartsWith and EndsWith run on. The C# source is not
// copied; every rule below cites its body in that file at the pin and the
// probe that answered it (docs/found/Q346.md).
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The plain string helpers of P4.F1.12 (Q346): the `osString*` family and
//! the two `iw*` helpers of [REFERENCES.md]'s pin, behind the same D123
//! pure-call boundary [`super::strings`] runs on.
//!
//! Each body follows its Phlox statement for statement — the guards, the
//! clamps and the `.NET` calls they make — over the engine's UTF-8 bytes
//! decoded to UTF-16 units the way [`super::strings`] does. Three things
//! the family needs beyond that module:
//!
//! - The culture-aware `StartsWith` and `EndsWith` run on the collation
//!   element model: ignorables skipped, every code point canonically
//!   decomposed, each element folded through the probed equivalence-class
//!   representative ([`super::collation_tables`]), the value's elements a
//!   prefix of the source's for `StartsWith` — which may not end inside a
//!   source code point's decomposition, nor with a
//!   [`SW_REJECT_AFTER`](super::collation_tables::SW_REJECT_AFTER) code point
//!   after it — and a suffix for `EndsWith`, which needs no trailing rule.
//!   The equivalence classes are probed over the 2504 code points of the
//!   scanned blocks; `SW_REJECT_AFTER` is probed over every code point of the
//!   runtime's range and is narrower than the search's `REJECT_AFTER`, which
//!   also rejects after the skin-tone modifiers `StartsWith` does not
//!   (docs/found/Q346.md, rounds 3-9 and the full-range reject probe).
//! - The five-argument `osStringLastIndexOf` is the row's kill: the pin's
//!   `String.LastIndexOf(value, offset, count)` throws
//!   `ArgumentOutOfRangeException` when the backward window would start
//!   before the string (TB167), the scheduler stops the script with
//!   [`LAST_INDEX_OF_COUNT_MSG`], and the region path's shout carries that
//!   exact text. [`WindowThrow`] marks it and
//!   [`os_string_last_index_of_range_entry`] answers it as [`Outcome::Kill`],
//!   the status the pure path raises as the pin's throw stop with the fault
//!   marked and the text recorded as this thread's kill — the route Q353's
//!   `osAES` decryptor and Q432d's gated draw bodies already take.
//! - The two replace-all bodies run under the same cap
//!   [`REPLACE_MAX_CHARS`](super::strings::REPLACE_MAX_CHARS) and limit id
//!   `script.replace-chars` as `llReplaceSubString`: the pin builds the
//!   result with no cap, and the length it would be is computed with
//!   saturating arithmetic before anything grows.
//!
//! `iwValidateURL` is not a URI parser: the body answers what the pin's
//! `Uri.TryCreate(url, UriKind.Absolute)` plus its scheme check answer,
//! and the port is the accept matrix the probes recorded (docs/found/
//! Q346.md, rounds 7-9) — trim, scheme, `//`, authority, userinfo, IPv6
//! literal or reg-name host, port — stated below with the round that
//! settled each rule.
//!
//! The shim binds these through Q432b's generated host bindings: one file
//! under `src/bindings/` per entry, its marker naming the id, the Rust body
//! and the table. The eight gated declared forms of the `os*` family sit on
//! the `ossl` table under the full names the patched LSL compiler imports
//! (D167), and the two `iw` helpers sit on the `ll` table under their cut
//! names with `register_iw` binding the `iw` namespace the way P4.F1.7's do.
//! The three overloaded names dispatch on arity inside their one trampoline,
//! the way `llSubStringIndex` does, and each form has its own id. The gated
//! names run the pin's `OsslCheck()` — the bare master-switch test — in their
//! own Rust body through [`ossl_pure_gate_check`], the region's gate the
//! command loop delivered, and a denial leaves as [`Outcome::Kill`]; that is
//! the rule a pure marker follows on main (the generator refuses a `gate` key
//! on one, `bindings_gen.rs`), and Q432d's draw and pen-colour bodies are the
//! precedent. `osStringRemove`, `osStringReplace` and the two `iw` helpers are
//! ungated upstream and answer with the switch off.
//!
//! Ten of the twelve markers name a body answering an [`Outcome`] itself, so
//! the generated dispatch arm needs no error handling of its own: the eight
//! gated entries, whose pin body opens with the gate, and the two replace-all
//! entries — [`os_string_replace_entry`] and [`iw_replace_string_entry`] —
//! whose pin builds the result with no cap and whose refusal is Ferroan's, the
//! way `llReplaceSubString`'s does. [`os_string_remove`] answers a text and
//! [`iw_validate_url`] an integer directly.

use crate::executor::{Outcome, ossl_pure_gate_check};
use ferroan_diag::{Kind, SCRIPT_REPLACE_CHARS, refuse};

use super::collation_tables::{CI_REPS, CS_REPS, SW_REJECT_AFTER, class_rep};
use super::dotnet_tables::{IGNORABLE, decompose, in_ranges};
use super::strings::{
    REPLACE_MAX_CHARS, bytes, find_from, fold_hit, found, is_high, is_low, pair_value, units,
};

/// The exact .NET 10 `ArgumentOutOfRangeException.Message` the pin's
/// five-argument `osStringLastIndexOf` raises when `offset - count + 1 < 0`
/// (TB167), probed against the runtime the pin runs on
/// (docs/found/Q346.md). The parameter's wording is .NET's own. This one
/// literal is the whole contract: [`os_string_last_index_of_range_entry`]
/// answers it as [`Outcome::Kill`], the shim's pure-invoke kill path marks
/// the fault with it and records it as this thread's kill, and the region
/// path's kill shout must carry it byte for byte, so the replay's shout is
/// the referee if the wording ever drifts.
pub(crate) const LAST_INDEX_OF_COUNT_MSG: &str = "Count must be positive and count must refer to a location within the string/array/collection. (Parameter 'count')";

/// The window throw's marker, the way [`super::strings::PastEnd`] marks the
/// `iwSubStringIndex` throw. The pin's `String.LastIndexOf(value, offset,
/// count)` throws `ArgumentOutOfRangeException` — whose message is
/// [`LAST_INDEX_OF_COUNT_MSG`] — whenever `offset - count + 1 < 0`, which
/// after the body's clamps is exactly `count > offset + 1`. The derives are
/// for the tests' `assert_eq!` on the whole `Result`.
#[derive(Debug, PartialEq)]
pub(crate) struct WindowThrow;

// ── The collation element model ───────────────────────────────────────────

/// One string's collation elements: the folded, decomposed, ignorable-free
/// code points in order, grouped by the source code point each element
/// came from.
struct Collation {
    /// Every element, groups in order.
    els: Vec<u32>,
    /// `ends[i]` is the element count after group `i`: the groups tile
    /// `els`, and a prefix that stops at an `ends` entry stopped at a code
    /// point boundary.
    ends: Vec<usize>,
    /// The raw code point of each group — what the trailing reject check
    /// reads, not the folded element (docs/found/Q346.md, round 9).
    raws: Vec<u32>,
}

/// The elements of `src` under one arm's fold: ignorable code points are
/// skipped, every other one is decomposed with the recorded table and each
/// element mapped through the arm's class representatives. An unpaired
/// surrogate is an element of its own: the runtime compares it opaquely
/// (round 5 — `Normalize` throws on it but `StartsWith` does not), and
/// `llChar` cannot build one, so no recorded case reaches it.
fn collate(src: &[u8], table: &[(u32, u32)]) -> Collation {
    let us = units(src);
    let mut els = Vec::with_capacity(us.len());
    let mut ends = Vec::new();
    let mut raws = Vec::new();
    let mut buf: Vec<u32> = Vec::new();
    let mut i = 0usize;
    while i < us.len() {
        let (cp, width) = if is_high(us[i]) && i + 1 < us.len() && is_low(us[i + 1]) {
            (pair_value(us[i], us[i + 1]) as u32, 2usize)
        } else {
            (us[i] as u32, 1usize)
        };
        i += width;
        if in_ranges(IGNORABLE, cp) {
            continue;
        }
        decompose(cp, &mut buf);
        els.extend(buf.iter().map(|&d| class_rep(table, d)));
        ends.push(els.len());
        raws.push(cp);
    }
    Collation { els, ends, raws }
}

/// `osStringStartsWith` (LSLSystemAPI.cs 12479-12484): the pin's guard
/// first — an empty source or value answers 0 before any comparison — then
/// the culture's prefix answer over the element model.
pub(crate) fn os_string_starts_with(src: &[u8], value: &[u8], ignorecase: i32) -> i32 {
    if src.is_empty() || value.is_empty() {
        return 0;
    }
    let table = if ignorecase != 0 { CI_REPS } else { CS_REPS };
    let sc = collate(src, table);
    let vc = collate(value, table);
    if vc.els.len() > sc.els.len() || !sc.els.starts_with(&vc.els) {
        return 0;
    }
    if vc.els.is_empty() {
        // An all-ignorable value matches vacuously (round 3: the value's
        // target is nothing once the ignorables are dropped).
        return 1;
    }
    let m = vc.els.len();
    // The first group whose end reaches the match's last element.
    let g = sc.ends.partition_point(|&e| e < m);
    if sc.ends[g] != m {
        // The match ended inside a source code point's own decomposition:
        // the runtime keeps a combining mark with its base (round 3:
        // "éc".StartsWith("e") is false).
        return 0;
    }
    // The next non-ignorable source code point may not reject a match
    // before it. The check reads the raw code point, not the folded
    // element, and ignorables never reject. SW_REJECT_AFTER is the
    // culture-aware StartsWith reject set, probed over every code point of
    // the runtime's range; it is narrower than the search's REJECT_AFTER,
    // which also rejects after the skin-tone modifiers StartsWith does not
    // (docs/found/Q346.md).
    if g + 1 < sc.raws.len() && in_ranges(SW_REJECT_AFTER, sc.raws[g + 1]) {
        return 0;
    }
    1
}

/// The binding entry the generated dispatch calls for a gated form of this
/// family (Q432b): the pin's `OsslCheck()` — the bare master-switch test,
/// `OsslGate.cs` 115-119 — runs first and its denial leaves as
/// [`Outcome::Kill`], the status the pure path raises as the pin's throw
/// stop, the way [`super::ossl_draw`]'s gated bodies do. The eight gated
/// forms of the `os*` family each carry one; the four ungated names carry no
/// gate, which is the pin's own statement and not this row's reading:
/// `osStringRemove` and `osStringReplace` sit under an "ungated upstream"
/// comment (LSLSystemAPI.cs 12530 and 12540) and their bodies open with the
/// empty guard (12531-12538, 12541-12546), and the two `iw` helpers carry no
/// comment and no `OsslCheck()` line either — `iwValidateURL` opens with
/// `Uri.TryCreate` (15423-15428) and `iwReplaceString` with its empty guard
/// (15674-15680).
///
/// [`ossl_pure_gate_check`] is the region's gate the command loop delivered,
/// and a thread that never received one runs with the switch on, as the
/// pin's `OsslGate(null)` does.
pub(crate) fn os_string_starts_with_entry(src: &[u8], value: &[u8], ignorecase: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    Outcome::Int(os_string_starts_with(src, value, ignorecase))
}

/// `osStringEndsWith` (LSLSystemAPI.cs 12487-12492): the same guard and
/// elements, the value a suffix. No trailing rule: nothing follows a
/// suffix, and the model answered all 60000 suffix-bearing comparisons
/// with zero mismatches (round 9), including values that start or end on an
/// element boundary inside a code point's decomposition (round 9, section
/// 6: a suffix may begin with a source code point's bare mark).
pub(crate) fn os_string_ends_with(src: &[u8], value: &[u8], ignorecase: i32) -> i32 {
    if src.is_empty() || value.is_empty() {
        return 0;
    }
    let table = if ignorecase != 0 { CI_REPS } else { CS_REPS };
    let sc = collate(src, table);
    let vc = collate(value, table);
    if vc.els.len() > sc.els.len() {
        return 0;
    }
    let off = sc.els.len() - vc.els.len();
    if sc.els[off..] == vc.els[..] { 1 } else { 0 }
}

/// The gated form's binding entry, as [`os_string_starts_with_entry`]'s is.
pub(crate) fn os_string_ends_with_entry(src: &[u8], value: &[u8], ignorecase: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    Outcome::Int(os_string_ends_with(src, value, ignorecase))
}

// ── The searches ──────────────────────────────────────────────────────────

/// `osStringIndexOf` of three arguments (LSLSystemAPI.cs 12495-12500): the
/// guard, then the ordinal or ordinal-ignore-case search over the whole
/// string — [`super::strings::found`], the same `StringComparison` pair
/// `llSubStringIndex` runs on.
pub(crate) fn os_string_index_of(src: &[u8], value: &[u8], ignorecase: i32) -> i32 {
    if src.is_empty() || value.is_empty() {
        return -1;
    }
    found(&units(src), &units(value), 0, ignorecase != 0)
}

/// The gated form's binding entry, as [`os_string_starts_with_entry`]'s is.
pub(crate) fn os_string_index_of_entry(src: &[u8], value: &[u8], ignorecase: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    Outcome::Int(os_string_index_of(src, value, ignorecase))
}

/// The windowed forward search the five-argument form makes: the match
/// must fit entirely inside `[from, to)`. .NET answers the straddle -1 in
/// both directions (round 9: `"abcabc".IndexOf("bc", 1, 1)` is -1 while
/// `("bc", 1, 2)` is 1), and the fold aligns the same way the whole-string
/// search does.
fn find_in(units: &[u16], pattern: &[u16], from: usize, to: usize, fold: bool) -> i32 {
    if pattern.len() > to.saturating_sub(from) {
        return -1;
    }
    let mut at = from;
    while at + pattern.len() <= to {
        let hit = if fold {
            fold_hit(units, pattern, at)
        } else {
            units[at..at + pattern.len()] == *pattern
        };
        if hit {
            return at as i32;
        }
        at += 1;
    }
    -1
}

/// The backward search over the window `[lo, hi]`, both ends inclusive:
/// the largest start at or above `lo` whose match fits entirely inside the
/// window, or -1 (round 9: `"aab".LastIndexOf("ab", 1, 1)` is -1, the
/// match may not end past the window).
fn last_in(s: &[u16], v: &[u16], lo: usize, hi: usize, fold: bool) -> i32 {
    if hi + 1 < v.len() || hi + 1 - lo < v.len() {
        return -1;
    }
    let mut at = hi + 1 - v.len();
    loop {
        let hit = if fold {
            fold_hit(s, v, at)
        } else {
            s[at..at + v.len()] == *v
        };
        if hit {
            return at as i32;
        }
        if at == lo {
            return -1;
        }
        at -= 1;
    }
}

/// The body's clamps, once, as 12505-12509 and 12523-12527 state them: the
/// empty source and the offset at or past the end answer the pin's -1, a
/// negative offset becomes 0, and the count becomes the remainder when it
/// is at or below 0 or past it. `Some` carries `(offset, window end)` in
/// units; the end is never past the string, so .NET's `count` refusal
/// (round 9: `IndexOf("bc", 3, 10)` throws) is unreachable from the body.
fn clamp_window(len: usize, offset: i32, count: i32) -> Option<(usize, usize)> {
    if offset >= len as i32 {
        return None;
    }
    let offset = offset.max(0) as usize;
    let remaining = len - offset;
    let count = if count <= 0 || count > remaining as i32 {
        remaining
    } else {
        count as usize
    };
    Some((offset, offset + count))
}

/// `osStringIndexOf` of five arguments (LSLSystemAPI.cs 12503-12510).
pub(crate) fn os_string_index_of_range(
    src: &[u8],
    value: &[u8],
    offset: i32,
    count: i32,
    ignorecase: i32,
) -> i32 {
    if src.is_empty() || value.is_empty() {
        return -1;
    }
    let s = units(src);
    let Some((from, to)) = clamp_window(s.len(), offset, count) else {
        return -1;
    };
    find_in(&s, &units(value), from, to, ignorecase != 0)
}

/// The gated form's binding entry, as [`os_string_starts_with_entry`]'s is.
pub(crate) fn os_string_index_of_range_entry(
    src: &[u8],
    value: &[u8],
    offset: i32,
    count: i32,
    ignorecase: i32,
) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    Outcome::Int(os_string_index_of_range(
        src, value, offset, count, ignorecase,
    ))
}

/// `osStringLastIndexOf` of three arguments (LSLSystemAPI.cs 12513-12518):
/// the whole-string backward search, the form that does not throw.
pub(crate) fn os_string_last_index_of(src: &[u8], value: &[u8], ignorecase: i32) -> i32 {
    if src.is_empty() || value.is_empty() {
        return -1;
    }
    let s = units(src);
    last_in(&s, &units(value), 0, s.len() - 1, ignorecase != 0)
}

/// The gated form's binding entry, as [`os_string_starts_with_entry`]'s is.
pub(crate) fn os_string_last_index_of_entry(src: &[u8], value: &[u8], ignorecase: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    Outcome::Int(os_string_last_index_of(src, value, ignorecase))
}

/// `osStringLastIndexOf` of five arguments (LSLSystemAPI.cs 12521-12528):
/// the same clamps, then the backward window `[offset - count + 1,
/// offset]`. When that window would start before the string the pin throws
/// and the script dies — [`WindowThrow`] carries it out and
/// [`LAST_INDEX_OF_COUNT_MSG`] is its text. The plan states the shapes it
/// takes: offset 0 with count 0 sets the count to the whole length and
/// throws whenever the string is longer than one character, and any offset
/// in the first half throws on a count of 0 or less. The count clamps to
/// what remains first, so an offset near the end answers -1 where the raw
/// .NET call would have found a match (round 9's probes ran the raw call;
/// the recording pins the body's).
pub(crate) fn os_string_last_index_of_range(
    src: &[u8],
    value: &[u8],
    offset: i32,
    count: i32,
    ignorecase: i32,
) -> Result<i32, WindowThrow> {
    if src.is_empty() || value.is_empty() {
        return Ok(-1);
    }
    let s = units(src);
    let Some((offset, window_end)) = clamp_window(s.len(), offset, count) else {
        return Ok(-1);
    };
    // TB167: the backward window would start before the string. The count
    // is at least 1 here (the remainder is, and the clamp keeps the
    // smaller), so the subtraction cannot underflow.
    let count = window_end - offset;
    let lo = offset as i64 - count as i64 + 1;
    if lo < 0 {
        return Err(WindowThrow);
    }
    Ok(last_in(
        &s,
        &units(value),
        lo as usize,
        offset,
        ignorecase != 0,
    ))
}

/// The five-argument `osStringLastIndexOf` binding entry the generated
/// dispatch calls (Q432b): [`os_string_last_index_of_range`] mapped onto the
/// outcome, with the pin's window throw. The throw text moved here from the
/// dispatch arm, the way [`super::strings::sub_string_index_iw_entry`] carries
/// the `iwSubStringIndex` one, so a binding's error behaviour stays beside its
/// body. It leaves as [`Outcome::Kill`], not a throw: the pin's tick catch is
/// its `TerminateWithError` stop (TB167), so the shim marks the fault, records
/// it as this thread's kill and raises with the same text — the `osAES`
/// decryptor's kill (Q353) taking the same route — and the region path's shout
/// carries it byte for byte; the replay is the referee.
///
/// The name is gated like the other seven: the pin's `OsslCheck()` opens the
/// five-argument body too (`LSLSystemAPI.cs` 12523), so the entry makes the
/// master-switch test before it searches and a denial leaves as a kill. This
/// is the one gated entry whose trampoline used to stop on the switch before
/// the merge, and the one the recording's `denied` section does not reach —
/// it drives `osStringStartsWith` — so `every_gated_form_stops_on_the_switch`
/// in `tests/plain_strings.rs` is what holds all eight.
pub(crate) fn os_string_last_index_of_range_entry(
    src: &[u8],
    value: &[u8],
    offset: i32,
    count: i32,
    ignorecase: i32,
) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    match os_string_last_index_of_range(src, value, offset, count, ignorecase) {
        Ok(at) => Outcome::Int(at),
        Err(WindowThrow) => {
            // TB167: the pin's `String.LastIndexOf` throws
            // ArgumentOutOfRangeException here and the tick catch stops the
            // script with the message, so the throw is the kill. The text is
            // the .NET 10 message exactly, probed against the runtime the pin
            // runs on (docs/found/Q346.md).
            Outcome::Kill(LAST_INDEX_OF_COUNT_MSG.into())
        }
    }
}

// ── Remove, replace and substring ─────────────────────────────────────────

/// `osStringRemove` (LSLSystemAPI.cs 12531-12538): ungated. An empty
/// source or an offset past the end answers `""`, a negative offset becomes
/// 0, the count clamps to the remainder, and a count at or past the length
/// answers `""` — so offset 0 with count 0 answers `""`, the plan's first
/// recorded case.
pub(crate) fn os_string_remove(src: &[u8], offset: i32, count: i32) -> Vec<u8> {
    if src.is_empty() {
        return Vec::new();
    }
    let s = units(src);
    let len = s.len();
    if offset >= len as i32 {
        return Vec::new();
    }
    let Some((offset, end)) = clamp_window(len, offset, count) else {
        return Vec::new();
    };
    // The pin's last guard reads the clamped count: a count at or past the
    // length answers "", which after the clamp is offset 0 with the whole
    // remainder.
    if end - offset >= len {
        return Vec::new();
    }
    // The remainder: what is left once the window is cut out (12537's
    // `src.Remove(offset, count)`), not the cut-out itself.
    let mut rest = s[..offset].to_vec();
    rest.extend_from_slice(&s[end..]);
    bytes(&rest)
}

/// `osStringReplace` (LSLSystemAPI.cs 12541-12546): ungated. An empty
/// source or an empty old value answers `""`; an empty new value is passed
/// as null, which is how `String.Replace` deletes; otherwise every
/// occurrence is replaced, under the cap.
pub(crate) fn os_string_replace(src: &[u8], old: &[u8], new: &[u8]) -> Result<Vec<u8>, u64> {
    if src.is_empty() || old.is_empty() {
        return Ok(Vec::new());
    }
    if new.is_empty() {
        return replace_all(&units(src), &units(old), &[], src);
    }
    replace_all(&units(src), &units(old), &units(new), src)
}

/// The `osStringReplace` binding entry the generated dispatch calls (Q432b):
/// [`os_string_replace`] mapped onto the outcome, with the cap refusal and its
/// readout. The refusal moved here from the dispatch arm, the way
/// [`super::strings::replace_sub_string_entry`] runs the same bound for
/// `llReplaceSubString`, so a binding's error behaviour stays beside its body.
pub(crate) fn os_string_replace_entry(src: &[u8], old: &[u8], new: &[u8]) -> Outcome {
    match os_string_replace(src, old, new) {
        Ok(value) => Outcome::Str(value),
        Err(observed) => {
            // The bound refuses before the grow loop, so a script cannot
            // drive a multi-gigabyte allocation on the script thread. The
            // readout is `script.replace-chars`, the limit id
            // `llReplaceSubString` carries, and the script dies with the text
            // below, the way the pin's exception stops it (the
            // `Outcome::Throw` path). The cap is Ferroan's own — the pin
            // builds the result with no cap (LSLSystemAPI.cs 12541-12546).
            refuse(
                SCRIPT_REPLACE_CHARS,
                Kind::Hard,
                REPLACE_MAX_CHARS,
                observed,
                "script.replace",
            );
            Outcome::Throw(
                format!(
                    "osStringReplace: the result would be {} UTF-16 code \
                     units, over the {} cap ({})",
                    observed, REPLACE_MAX_CHARS, SCRIPT_REPLACE_CHARS
                )
                .into(),
            )
        }
    }
}

/// The `iwReplaceString` binding entry the generated dispatch calls (Q432b):
/// [`iw_replace_string`] mapped onto the outcome, with the same cap refusal
/// and readout as [`os_string_replace_entry`], under this function's own name
/// in the death text.
pub(crate) fn iw_replace_string_entry(src: &[u8], pattern: &[u8], replacement: &[u8]) -> Outcome {
    match iw_replace_string(src, pattern, replacement) {
        Ok(value) => Outcome::Str(value),
        Err(observed) => {
            // As above: the refusal is Ferroan's, the readout is
            // `script.replace-chars`, and the pin builds the result with no
            // cap (LSLSystemAPI.cs 15674-15680).
            refuse(
                SCRIPT_REPLACE_CHARS,
                Kind::Hard,
                REPLACE_MAX_CHARS,
                observed,
                "script.replace",
            );
            Outcome::Throw(
                format!(
                    "iwReplaceString: the result would be {} UTF-16 code \
                     units, over the {} cap ({})",
                    observed, REPLACE_MAX_CHARS, SCRIPT_REPLACE_CHARS
                )
                .into(),
            )
        }
    }
}

/// `iwReplaceString` (LSLSystemAPI.cs 15674-15680): the original when the
/// string or the pattern is empty; the empty replacement is checked before
/// the 1024 limit, so an over-long pattern with an empty replacement is
/// still removed; a non-empty replacement or pattern over 1024 units
/// answers the original.
pub(crate) fn iw_replace_string(
    src: &[u8],
    pattern: &[u8],
    replacement: &[u8],
) -> Result<Vec<u8>, u64> {
    if src.is_empty() || pattern.is_empty() {
        return Ok(src.to_vec());
    }
    if replacement.is_empty() {
        return replace_all(&units(src), &units(pattern), &[], src);
    }
    if units(replacement).len() > IW_REPLACE_LIMIT_UNITS
        || units(pattern).len() > IW_REPLACE_LIMIT_UNITS
    {
        return Ok(src.to_vec());
    }
    replace_all(&units(src), &units(pattern), &units(replacement), src)
}

/// The pin's own limit on the two arguments (15678): 1024 UTF-16 units
/// each.
const IW_REPLACE_LIMIT_UNITS: usize = 1024;

/// Every occurrence, left to right, the way `String.Replace` answers it —
/// and under the same cap [`super::strings::replace_sub_string`] runs: the
/// length the result would be, computed with saturating arithmetic before
/// anything is built, because the product is the unbounded side. The pin
/// builds the result with no cap; the refusal is Ferroan's, reported under
/// `script.replace-chars` the way the `llReplaceSubString` refusal is. The
/// error is the observed unit count.
fn replace_all(s: &[u16], old: &[u16], new: &[u16], src: &[u8]) -> Result<Vec<u8>, u64> {
    let mut hits = Vec::new();
    let mut pos = 0usize;
    while let Some(at) = find_from(s, old, pos, false) {
        hits.push(at);
        pos = at + old.len();
    }
    if hits.is_empty() {
        return Ok(src.to_vec());
    }
    let kept = (s.len() as u64).saturating_sub(hits.len() as u64 * old.len() as u64);
    let total = kept.saturating_add(hits.len() as u64 * new.len() as u64);
    if total > REPLACE_MAX_CHARS {
        return Err(total);
    }
    let mut out = Vec::with_capacity(total as usize);
    let mut pos = 0usize;
    for at in hits {
        out.extend_from_slice(&s[pos..at]);
        out.extend_from_slice(new);
        pos = at + old.len();
    }
    out.extend_from_slice(&s[pos..]);
    Ok(bytes(&out))
}

/// `osStringSubString` of two arguments (LSLSystemAPI.cs 12549-12555):
/// gated. An empty source or an offset past the end answers `""`; an
/// offset of 0 or less returns the whole string — it does not count from
/// the end.
pub(crate) fn os_string_sub_string(src: &[u8], offset: i32) -> Vec<u8> {
    if src.is_empty() {
        return Vec::new();
    }
    let s = units(src);
    if offset >= s.len() as i32 {
        return Vec::new();
    }
    if offset <= 0 {
        return src.to_vec();
    }
    bytes(&s[offset as usize..])
}

/// The gated form's binding entry, as [`os_string_starts_with_entry`]'s is.
pub(crate) fn os_string_sub_string_entry(src: &[u8], offset: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    Outcome::Str(os_string_sub_string(src, offset))
}

/// `osStringSubString` of three arguments (LSLSystemAPI.cs 12558-12565):
/// gated. `""` when the length is 0 or less or the offset is past the end;
/// the whole string when the offset is 0 or less and the length equals the
/// source's; otherwise the offset becomes 0 at most, the length clamps to
/// what remains, and the slice answers.
pub(crate) fn os_string_sub_string_len(src: &[u8], offset: i32, length: i32) -> Vec<u8> {
    if src.is_empty() || length <= 0 {
        return Vec::new();
    }
    let s = units(src);
    let len = s.len() as i32;
    if offset >= len {
        return Vec::new();
    }
    let mut offset = offset;
    if offset <= 0 {
        if length == len {
            return src.to_vec();
        }
        offset = 0;
    }
    let mut length = length;
    if length > len - offset {
        length = len - offset;
    }
    bytes(&s[offset as usize..(offset + length) as usize])
}

/// The gated form's binding entry, as [`os_string_starts_with_entry`]'s is.
pub(crate) fn os_string_sub_string_len_entry(src: &[u8], offset: i32, length: i32) -> Outcome {
    if let Err(text) = ossl_pure_gate_check() {
        return Outcome::Kill(text.into());
    }
    Outcome::Str(os_string_sub_string_len(src, offset, length))
}

// ── iwValidateURL ─────────────────────────────────────────────────────────

/// `iwValidateURL` (LSLSystemAPI.cs 15423-15428):
/// `Uri.TryCreate(url, UriKind.Absolute)` with the scheme `http` or
/// `https`, as `Convert.ToInt32` of the boolean. The port is the accept
/// matrix docs/found/Q346.md rounds 7-9 recorded, not a URI parser: every
/// rule below cites the round that settled it, and the two shapes the
/// probes left open — a port field that runs past its digits after an IPv6
/// literal's `]`, and an authority of nothing but `@` — answer as the
/// nearest probed row and are recorded with the port rather than guessed
/// at further.
pub(crate) fn iw_validate_url(url: &[u8]) -> i32 {
    // Round 8: the trim is exactly space, tab, line feed and carriage
    // return, at both ends and repeated — U+000B, U+000C, U+00A0, U+2028
    // and U+FEFF are not trimmed and answer 0 or stay host characters.
    let trimmed = trim_url_ends(url);
    // The scheme: an ASCII letter, then letters, digits, '+', '-' and '.',
    // then ':'. Round 7: an interior tab, line feed or CR breaks the
    // scheme and answers 0; round 8: a leading digit or hyphen does not
    // start a scheme.
    let mut i = 0usize;
    if i >= trimmed.len() || !trimmed[i].is_ascii_alphabetic() {
        return 0;
    }
    i += 1;
    while i < trimmed.len()
        && (trimmed[i].is_ascii_alphanumeric() || matches!(trimmed[i], b'+' | b'-' | b'.'))
    {
        i += 1;
    }
    if i >= trimmed.len() || trimmed[i] != b':' {
        return 0;
    }
    let scheme = &trimmed[..i];
    if !(scheme.eq_ignore_ascii_case(b"http") || scheme.eq_ignore_ascii_case(b"https")) {
        // Every other scheme answers 0, parsed or not: the body's second
        // conjunct fails whatever TryCreate made of it (round 7: ftp,
        // file, urn, mailto, javascript and data all answer 0).
        return 0;
    }
    i += 1;
    // http and https take an authority: "//", then everything up to the
    // first '/', '?' or '#' (round 7: a single slash or none answers 0).
    if trimmed.len() < i + 2 || trimmed[i] != b'/' || trimmed[i + 1] != b'/' {
        return 0;
    }
    i += 2;
    let mut end = i;
    while end < trimmed.len() && !matches!(trimmed[end], b'/' | b'?' | b'#') {
        end += 1;
    }
    valid_authority(&trimmed[i..end])
}

/// The trim set of round 8, at both ends.
fn trim_url_ends(url: &[u8]) -> &[u8] {
    let trim = |b: u8| b == b' ' || b == b'\t' || b == b'\n' || b == b'\r';
    let mut start = 0usize;
    while start < url.len() && trim(url[start]) {
        start += 1;
    }
    let mut end = url.len();
    while end > start && trim(url[end - 1]) {
        end -= 1;
    }
    &url[start..end]
}

/// The authority: the userinfo to the first '@', then the IPv6 literal or
/// the reg-name host with its optional port. Round 7 settled the splits —
/// the userinfo may hold every character but a backslash (round 8: the
/// quote and the space are in, the backslash is out, and a second '@'
/// lands in the host and rejects it), an empty port is fine, and past
/// 65535 or non-numeric is not.
fn valid_authority(authority: &[u8]) -> i32 {
    let hostpart = match authority.iter().position(|&b| b == b'@') {
        Some(at) => {
            if authority[..at].contains(&b'\\') {
                return 0;
            }
            &authority[at + 1..]
        }
        None => authority,
    };
    if hostpart.starts_with(b"[") {
        // The IPv6 literal: the brackets' contents must parse, and what
        // follows the closing bracket is either a port or anything —
        // round 8 answered "[::1]x" with host ::1 and 1.
        let Some(offset) = hostpart[1..].iter().position(|&b| b == b']') else {
            return 0;
        };
        let close = offset + 1;
        let Ok(text) = std::str::from_utf8(&hostpart[1..close]) else {
            return 0;
        };
        if text.parse::<std::net::Ipv6Addr>().is_err() {
            return 0;
        }
        let rest = &hostpart[close + 1..];
        if rest.first() == Some(&b':') {
            return if port_ok(&rest[1..]) { 1 } else { 0 };
        }
        return 1;
    }
    // The reg-name: one ':' at most splits the port (round 7: "h:8:9" is
    // unparsable), and the host carries the character and label rules.
    let (host, port) = match hostpart.iter().position(|&b| b == b':') {
        Some(at) => (&hostpart[..at], Some(&hostpart[at + 1..])),
        None => (hostpart, None),
    };
    if !host_name_ok(host) {
        return 0;
    }
    match port {
        Some(p) if !port_ok(p) => 0,
        _ => 1,
    }
}

/// The port: empty is fine (round 7: "example.com:" and "[::1]:/x" answer
/// 1), the digits must all be ASCII, and the value must fit 65535.
fn port_ok(port: &[u8]) -> bool {
    if port.is_empty() {
        return true;
    }
    if !port.iter().all(u8::is_ascii_digit) {
        return false;
    }
    matches!(
        std::str::from_utf8(port).ok().and_then(|t| t.parse::<u32>().ok()),
        Some(v) if v <= 65535
    )
}

/// The reg-name host. Round 8 scanned every character class: ASCII letters
/// and digits, '-', '_' and '.', every code point at U+00A0 and above —
/// including U+00AD, U+200B, U+2028, U+FEFF, the CJK full stop and the
/// Latin and Greek letters and digits — and nothing below: the C0 controls,
/// DEL, the C1 block, the space and every other ASCII punctuation answer
/// 0. The labels: none empty but possibly the last (rounds 7-8:
/// "example.com." and "-example.com" answer 1; ".example.com", "a..com"
/// and "a.com.." answer 0).
fn host_name_ok(host: &[u8]) -> bool {
    if host.is_empty() || host.starts_with(b".") || host.windows(2).any(|w| w == b"..") {
        return false;
    }
    let us = units(host);
    let mut i = 0usize;
    while i < us.len() {
        let (cp, width) = if is_high(us[i]) && i + 1 < us.len() && is_low(us[i + 1]) {
            (pair_value(us[i], us[i + 1]) as u32, 2usize)
        } else {
            (us[i] as u32, 1usize)
        };
        i += width;
        let ok = match cp {
            // ASCII printable: letters, digits, '-' (0x2D), '_' (0x5F)
            // and '.' (0x2E); nothing else, including the space. cp is in
            // the printable ASCII range, so the narrowing is exact.
            0x20..=0x7E => {
                (cp as u8).is_ascii_alphanumeric() || cp == 0x2D || cp == 0x5F || cp == 0x2E
            }
            0xA0..=u32::MAX => true,
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }

    // ── the guards ────────────────────────────────────────────────────────

    #[test]
    fn empty_source_or_value_answers_the_guard() {
        // 12481, 12489, 12497, 12505, 12515, 12523, 12551, 12560: the
        // pin's IsNullOrEmpty guards answer before any comparison.
        assert_eq!(os_string_starts_with(b"", b"a", 0), 0);
        assert_eq!(os_string_starts_with(&s("abc"), b"", 0), 0);
        assert_eq!(os_string_starts_with(b"", b"", 1), 0);
        assert_eq!(os_string_ends_with(b"", b"a", 0), 0);
        assert_eq!(os_string_ends_with(&s("abc"), b"", 1), 0);
        assert_eq!(os_string_index_of(b"", b"a", 0), -1);
        assert_eq!(os_string_index_of(&s("abc"), b"", 0), -1);
        assert_eq!(os_string_index_of_range(b"", b"b", 0, 0, 0), -1);
        assert_eq!(os_string_index_of_range(&s("abc"), b"", 0, 0, 0), -1);
        assert_eq!(os_string_last_index_of(b"", b"a", 0), -1);
        assert_eq!(
            os_string_last_index_of_range(&s("abc"), b"", 0, 0, 0),
            Ok(-1)
        );
        assert_eq!(os_string_last_index_of_range(b"", b"b", 0, 0, 0), Ok(-1));
        assert_eq!(os_string_sub_string(b"", 0), s(""));
        assert_eq!(os_string_sub_string_len(b"", 0, 3), s(""));
        assert_eq!(os_string_remove(b"", 0, 0), s(""));
        assert_eq!(os_string_replace(b"", b"a", b"x"), Ok(s("")));
    }

    // ── osStringStartsWith ────────────────────────────────────────────────

    #[test]
    fn starts_with_ordinal_and_ignore_case() {
        assert_eq!(os_string_starts_with(&s("abc"), &s("ab"), 0), 1);
        assert_eq!(os_string_starts_with(&s("abc"), &s("ab"), 1), 1);
        assert_eq!(os_string_starts_with(&s("abc"), &s("bc"), 0), 0);
        assert_eq!(os_string_starts_with(&s("ABC"), &s("ab"), 0), 0);
        assert_eq!(os_string_starts_with(&s("ABC"), &s("ab"), 1), 1);
        assert_eq!(os_string_starts_with(&s("ab"), &s("abc"), 0), 0);
        assert_eq!(os_string_starts_with(&s("ab"), &s("ab"), 0), 1);
        assert_eq!(os_string_starts_with(&s("aBc"), &s("AB"), 1), 1);
        assert_eq!(os_string_starts_with(&s("aBc"), &s("AB"), 0), 0);
    }

    #[test]
    fn starts_with_decomposition_and_ignorables() {
        // The round-3 edges, all answered by the element model: the match
        // may not end with a decomposition unconsumed, ignorables never
        // reject, and an all-ignorable value matches vacuously.
        assert_eq!(os_string_starts_with(&s("e\u{301}c"), &s("e"), 0), 0);
        assert_eq!(os_string_starts_with(&s("\u{e9}c"), &s("\u{e9}"), 0), 1);
        assert_eq!(os_string_starts_with(&s("a\u{301}z"), &s("a"), 0), 0);
        assert_eq!(os_string_starts_with(&s("ab\u{200b}"), &s("ab"), 0), 1);
        assert_eq!(os_string_starts_with(&s("a\u{200b}b"), &s("ab"), 0), 1);
        assert_eq!(os_string_starts_with(&s("abc"), &s("\u{200b}"), 0), 1);
        assert_eq!(os_string_starts_with(&s("ab\u{ad}"), &s("ab"), 0), 1);
        // Compatibility: no NFKD at full strength (round 4).
        assert_eq!(os_string_starts_with(&s("\u{fb00}x"), &s("fi"), 0), 0);
        assert_eq!(os_string_starts_with(&s("\u{ff21}bc"), &s("A"), 0), 0);
        assert_eq!(os_string_starts_with(&s("\u{ff21}bc"), &s("A"), 1), 0);
        assert_eq!(
            os_string_starts_with(&s("\u{ff21}bc"), &s("\u{ff21}"), 0),
            1
        );
        assert_eq!(os_string_starts_with(&s("\u{2460}x"), &s("1"), 0), 0);
    }

    #[test]
    fn starts_with_case_folds_recorded_by_the_probes() {
        // The classes the round-8 closure and the round-9 model check
        // settled: the case classes fold to the minimum member, the accents
        // only against their own case, and the Turkish and saxon edges
        // pair with nothing but their own.
        assert_eq!(os_string_starts_with(&s("a\u{301}bc"), &s("\u{e9}"), 1), 0);
        assert_eq!(os_string_starts_with(&s("\u{e9}x"), &s("\u{c9}"), 1), 1);
        assert_eq!(os_string_starts_with(&s("\u{e9}x"), &s("e"), 1), 0);
        assert_eq!(os_string_starts_with(&s("\u{3c2}B"), &s("\u{3c3}"), 1), 1);
        assert_eq!(os_string_starts_with(&s("\u{3c2}B"), &s("\u{3c3}"), 0), 0);
        assert_eq!(
            os_string_starts_with(&s("\u{130}stanbul"), &s("\u{130}"), 1),
            1
        );
        assert_eq!(os_string_starts_with(&s("\u{130}stanbul"), &s("I"), 1), 0);
        assert_eq!(os_string_starts_with(&s("\u{131}stanbul"), &s("i"), 1), 0);
        assert_eq!(os_string_starts_with(&s("\u{17f}"), &s("s"), 1), 0);
        assert_eq!(os_string_starts_with(&s("a\u{df}"), &s("a\u{df}"), 1), 1);
        assert_eq!(os_string_starts_with(&s("a\u{df}"), &s("ass"), 1), 0);
        assert_eq!(os_string_starts_with(&s("\u{24b6}x"), &s("A"), 1), 1);
        assert_eq!(os_string_starts_with(&s("\u{1e9e}x"), &s("\u{df}"), 1), 1);
    }

    #[test]
    fn starts_with_trailing_reject_reads_the_raw_code_point() {
        // The full-range probe settled SW_REJECT_AFTER against every code
        // point of the runtime's range under both arms: the marks reject,
        // the ligature and the skin-tone modifiers do not. The recording's
        // four reject rows are the Adlam, skin, mark and ligature cases.
        assert_eq!(os_string_starts_with(&s("xz"), &s("x"), 0), 1);
        assert_eq!(os_string_starts_with(&s("x\u{fb00}"), &s("x"), 0), 1); // ligature: no reject
        assert_eq!(os_string_starts_with(&s("x\u{1e948}"), &s("x"), 0), 0); // Adlam mark: reject
        assert_eq!(os_string_starts_with(&s("x\u{1f3fb}"), &s("x"), 0), 1); // skin tone: no reject
        assert_eq!(os_string_starts_with(&s("x\u{ff9e}"), &s("x"), 0), 0); // halfwidth sound mark: reject
        assert_eq!(os_string_starts_with(&s("x\u{0301}"), &s("x"), 0), 0); // combining mark: reject
        assert_eq!(os_string_starts_with(&s("x\u{200b}"), &s("x"), 0), 1); // ignorable: no reject
    }

    // ── osStringEndsWith ──────────────────────────────────────────────────

    #[test]
    fn ends_with_ordinal_and_ignore_case() {
        assert_eq!(os_string_ends_with(&s("abc"), &s("bc"), 0), 1);
        assert_eq!(os_string_ends_with(&s("ABC"), &s("bc"), 1), 1);
        assert_eq!(os_string_ends_with(&s("ABC"), &s("bc"), 0), 0);
        assert_eq!(os_string_ends_with(&s("abc"), &s("ab"), 0), 0);
        assert_eq!(os_string_ends_with(&s("abc"), &s("abc"), 0), 1);
        assert_eq!(os_string_ends_with(&s("ab"), &s("abc"), 0), 0);
    }

    #[test]
    fn ends_with_element_alignment() {
        // Round 9, section 6: the suffix walk needs no boundary rule, and
        // a value that starts or ends on an element boundary inside a
        // source code point's decomposition aligns as the elements say.
        assert_eq!(os_string_ends_with(&s("x\u{e9}z"), &s("z"), 0), 1);
        assert_eq!(os_string_ends_with(&s("x\u{e9}z"), &s("z"), 1), 1);
        assert_eq!(os_string_ends_with(&s("x\u{e9}z"), &s("\u{301}z"), 0), 1);
        assert_eq!(os_string_ends_with(&s("x\u{e9}z"), &s("\u{301}"), 0), 0);
        assert_eq!(os_string_ends_with(&s("x\u{e9}z"), &s("\u{e9}"), 0), 0);
        assert_eq!(os_string_ends_with(&s("x\u{e9}z"), &s("\u{e9}z"), 0), 1);
        assert_eq!(os_string_ends_with(&s("a\u{301}b"), &s("\u{301}b"), 0), 1);
        assert_eq!(os_string_ends_with(&s("a\u{301}b"), &s("b"), 0), 1);
        assert_eq!(os_string_ends_with(&s("a\u{301}b"), &s("a\u{301}"), 0), 0);
        assert_eq!(os_string_ends_with(&s("ab\u{200b}"), &s("ab"), 0), 1);
        assert_eq!(os_string_ends_with(&s("zab"), &s("ab\u{200b}"), 0), 1);
    }

    // ── the searches ──────────────────────────────────────────────────────

    #[test]
    fn index_of_three_arguments() {
        assert_eq!(os_string_index_of(&s("bacdb"), &s("cd"), 0), 2);
        assert_eq!(os_string_index_of(&s("bacDB"), &s("DB"), 1), 3);
        // The case-sensitive miss: the same pair against the lowercase
        // source, where no exact "DB" sits.
        assert_eq!(os_string_index_of(&s("bacdb"), &s("DB"), 0), -1);
        assert_eq!(os_string_index_of(&s("aBc"), &s("bc"), 1), 1);
        assert_eq!(os_string_index_of(&s("aBc"), &s("BC"), 0), -1);
        assert_eq!(os_string_index_of(&s("bacdb"), &s("b"), 0), 0);
        assert_eq!(os_string_index_of(&s("bacdb"), &s("z"), 0), -1);
    }

    #[test]
    fn index_of_window_clamps_and_containment() {
        let src = &s("abcabc");
        // Round 9: the match must fit entirely inside the window.
        assert_eq!(os_string_index_of_range(src, &s("bc"), 1, 1, 0), -1);
        assert_eq!(os_string_index_of_range(src, &s("bc"), 1, 2, 0), 1);
        assert_eq!(os_string_index_of_range(src, &s("abc"), 2, 3, 0), -1);
        assert_eq!(os_string_index_of_range(src, &s("c"), 3, 10, 0), 5);
        assert_eq!(os_string_index_of_range(src, &s("a"), -1, 3, 0), 0);
        assert_eq!(os_string_index_of_range(src, &s("a"), 6, 1, 0), -1);
        assert_eq!(os_string_index_of_range(src, &s("a"), 99, 1, 0), -1);
        assert_eq!(os_string_index_of_range(src, &s("b"), 0, 0, 0), 1);
        assert_eq!(os_string_index_of_range(src, &s("b"), 0, -4, 0), 1);
        assert_eq!(os_string_index_of_range(src, &s("BC"), 0, 6, 1), 1);
        assert_eq!(os_string_index_of_range(src, &s("bc"), 4, 2, 0), 4);
        assert_eq!(os_string_index_of_range(src, &s("c"), 3, 3, 0), 5);
    }

    #[test]
    fn last_index_of_three_arguments() {
        assert_eq!(os_string_last_index_of(&s("bacdb"), &s("b"), 0), 4);
        assert_eq!(os_string_last_index_of(&s("bacDB"), &s("DB"), 1), 3);
        // The case-sensitive miss against the lowercase source.
        assert_eq!(os_string_last_index_of(&s("bacdb"), &s("DB"), 0), -1);
        assert_eq!(os_string_last_index_of(&s("abcabc"), &s("bc"), 0), 4);
        assert_eq!(os_string_last_index_of(&s("abc"), &s("abc"), 0), 0);
        assert_eq!(os_string_last_index_of(&s("abc"), &s("abcd"), 0), -1);
    }

    #[test]
    fn last_index_of_window_and_the_tb167_throw() {
        let src = &s("bacdb");
        // The window rows, under the body's clamps: ("a",4,5) clamps the
        // count to the remainder 1, where the raw .NET call the round-7
        // probe ran would have answered 1 — the recording pins the body's.
        assert_eq!(os_string_last_index_of_range(src, &s("a"), 2, 3, 0), Ok(1));
        assert_eq!(os_string_last_index_of_range(src, &s("a"), 4, 5, 0), Ok(-1));
        assert_eq!(os_string_last_index_of_range(src, &s("b"), 4, 4, 0), Ok(4));
        assert_eq!(os_string_last_index_of_range(src, &s("d"), 2, 2, 0), Ok(-1));
        assert_eq!(os_string_last_index_of_range(src, &s("c"), 5, 1, 0), Ok(-1));
        // The throws: offset - count + 1 < 0 after the clamps.
        assert!(os_string_last_index_of_range(src, &s("b"), 1, 5, 0).is_err());
        assert!(os_string_last_index_of_range(src, &s("b"), 0, 2, 0).is_err());
        // The body's clamps keep this window inside the string, where the
        // raw .NET call with the unclamped count 4 would have thrown: the
        // clamped count 3 leaves the window [0, 2], and the b sits at 0.
        assert_eq!(os_string_last_index_of_range(src, &s("b"), 2, 4, 0), Ok(0));
        assert!(os_string_last_index_of_range(&s("abcabc"), &s("b"), 2, 4, 0).is_err());
        assert!(os_string_last_index_of_range(&s("abcabc"), &s("a"), 1, 3, 0).is_err());
        // offset 0, count 0: the count becomes the length — one character
        // answers 0, anything longer throws (the plan's two shapes).
        assert_eq!(
            os_string_last_index_of_range(&s("x"), &s("x"), 0, 0, 0),
            Ok(0)
        );
        assert!(os_string_last_index_of_range(&s("xy"), &s("y"), 0, 0, 0).is_err());
        // An offset in the first half throws on a count of 0 or less.
        assert!(os_string_last_index_of_range(&s("abcde"), &s("a"), 1, 0, 0).is_err());
        assert_eq!(
            os_string_last_index_of_range(&s("abcde"), &s("e"), 4, 0, 0),
            Ok(4)
        );
        // The past-the-end guards answer before any window arithmetic.
        assert_eq!(os_string_last_index_of_range(src, &s("b"), 5, 0, 0), Ok(-1));
        assert_eq!(os_string_last_index_of_range(src, &s("b"), 9, 0, 0), Ok(-1));
        // A negative offset does not dodge the throw: it clamps to 0, the
        // count 0 becomes the length, and the window would start at -4 —
        // an offset in the first half with a count of 0 or less, the plan's
        // third shape.
        assert!(os_string_last_index_of_range(src, &s("b"), -3, 0, 0).is_err());
    }

    #[test]
    fn last_index_of_window_straddle_is_minus_one() {
        let src = &s("abcabc");
        // Round 9: the match may not end past the window — "aab".
        // LastIndexOf("ab",1,1) is -1 — and fits inside it otherwise.
        assert_eq!(
            os_string_last_index_of_range(&s("aab"), &s("ab"), 1, 1, 0),
            Ok(-1)
        );
        assert_eq!(os_string_last_index_of_range(src, &s("bc"), 2, 2, 0), Ok(1));
        assert_eq!(
            os_string_last_index_of_range(src, &s("bc"), 5, 5, 0),
            Ok(-1)
        );
        // The clamps decide this row the way the raw call does not: the
        // body turns the count 3 into the remainder 2, the window is [3, 4]
        // and holds no c, where the raw .NET call with count 3 would have
        // searched [2, 4] and answered 2 (round 9's probes ran the raw call;
        // the recording pins the body's).
        assert_eq!(os_string_last_index_of_range(src, &s("c"), 4, 3, 0), Ok(-1));
    }

    #[test]
    fn the_throw_text_is_the_probed_message() {
        // The exact .NET 10 message, probed at round 9: the shim's
        // kLastIndexOfCountThrow and the recording's shout text are this
        // string, and the region path's kill shout must carry it.
        assert_eq!(
            LAST_INDEX_OF_COUNT_MSG,
            "Count must be positive and count must refer to a location within the string/array/collection. (Parameter 'count')"
        );
    }

    // ── remove, replace, substring ────────────────────────────────────────

    #[test]
    fn remove_clamps_and_whole() {
        assert_eq!(os_string_remove(&s("abcdef"), 0, 0), s("")); // the plan's case
        assert_eq!(os_string_remove(&s("abcdef"), 2, 2), s("abef"));
        assert_eq!(os_string_remove(&s("abcdef"), -1, 2), s("cdef"));
        assert_eq!(os_string_remove(&s("abcdef"), 4, 0), s("abcd"));
        assert_eq!(os_string_remove(&s("abcdef"), 1, 99), s("a")); // the clamped count, not the raw one
        assert_eq!(os_string_remove(&s("abcdef"), 6, 1), s(""));
        assert_eq!(os_string_remove(&s("abcdef"), 99, 1), s(""));
        assert_eq!(os_string_remove(&s("abc"), 0, 3), s("")); // count == length
    }

    #[test]
    fn replace_deletes_and_substitutes() {
        assert_eq!(os_string_replace(&s("abcabc"), &s(""), &s("x")), Ok(s(""))); // the plan's case
        assert_eq!(
            os_string_replace(&s("abcabc"), &s("b"), &s("")),
            Ok(s("acac"))
        ); // null deletes
        assert_eq!(
            os_string_replace(&s("abcabc"), &s("b"), &s("B")),
            Ok(s("aBcaBc"))
        );
        assert_eq!(
            os_string_replace(&s("aaa"), &s("a"), &s("aa")),
            Ok(s("aaaaaa"))
        );
        assert_eq!(os_string_replace(&s("abc"), &s("z"), &s("y")), Ok(s("abc"))); // no hit: the original
        // The cap: the length is computed before anything grows.
        let big_new: Vec<u8> = vec![b'y'; 2000];
        let src: Vec<u8> = vec![b'a'; 2000];
        match os_string_replace(&src, &s("a"), &big_new) {
            Err(observed) => assert!(observed > REPLACE_MAX_CHARS),
            Ok(_) => panic!("the cap refused nothing"),
        }
        // And just under it: 1000 hits of a 1000-unit replacement is 1e6
        // units, under the 1048576 cap.
        let new: Vec<u8> = vec![b'y'; 1000];
        let src: Vec<u8> = vec![b'a'; 1000];
        assert_eq!(
            os_string_replace(&src, &s("a"), &new).map(|v| v.len()),
            Ok(1_000_000)
        );
    }

    #[test]
    fn iw_replace_limit_interactions() {
        let pat: Vec<u8> = vec![b'p'; 1025];
        // The plan's cases: the over-long pattern with an empty
        // replacement is still removed — the empty check comes first —
        // and with a non-empty one the original answers.
        let long_src = format!("a{}b", String::from_utf8(pat.clone()).unwrap());
        assert_eq!(
            iw_replace_string(long_src.as_bytes(), &pat, b""),
            Ok(s("ab"))
        );
        assert_eq!(
            iw_replace_string(long_src.as_bytes(), &pat, b"Z"),
            Ok(long_src.into_bytes())
        );
        // An absent pattern answers the original either way.
        assert_eq!(iw_replace_string(&s("aXa"), &pat, b""), Ok(s("aXa")));
        // An over-long replacement: the original.
        let big: Vec<u8> = vec![b'y'; 1025];
        assert_eq!(iw_replace_string(&s("abc"), &s("b"), &big), Ok(s("abc")));
        // Exactly 1024: allowed.
        let exactly: Vec<u8> = vec![b'y'; 1024];
        assert_eq!(
            iw_replace_string(&s("abc"), &s("b"), &exactly).map(|v| v.len()),
            Ok(1026)
        );
        // The guards: empty string or pattern answers the original.
        assert_eq!(iw_replace_string(b"", &s("a"), b"b"), Ok(s("")));
        assert_eq!(iw_replace_string(&s("abc"), b"", b"b"), Ok(s("abc")));
        // The cap applies here too.
        let src: Vec<u8> = vec![b'a'; 2000];
        let big_new: Vec<u8> = vec![b'y'; 1024];
        match iw_replace_string(&src, &s("a"), &big_new) {
            Err(observed) => assert!(observed > REPLACE_MAX_CHARS),
            Ok(_) => panic!("the cap refused nothing"),
        }
    }

    #[test]
    fn sub_string_two_and_three_arguments() {
        // The plan's cases: a negative offset returns the whole string, a
        // negative offset with a shorter length returns that prefix, and a
        // length equal to the source returns the source.
        assert_eq!(os_string_sub_string(&s("abcdef"), -1), s("abcdef"));
        assert_eq!(os_string_sub_string(&s("abcdef"), 0), s("abcdef"));
        assert_eq!(os_string_sub_string(&s("abcdef"), 2), s("cdef"));
        assert_eq!(os_string_sub_string(&s("abcdef"), 6), s(""));
        assert_eq!(os_string_sub_string(&s("abcdef"), 99), s(""));
        assert_eq!(os_string_sub_string_len(&s("abcdef"), -1, 3), s("abc"));
        assert_eq!(os_string_sub_string_len(&s("abcdef"), -1, 6), s("abcdef"));
        assert_eq!(os_string_sub_string_len(&s("abcdef"), 0, 6), s("abcdef"));
        assert_eq!(os_string_sub_string_len(&s("abcdef"), 2, 2), s("cd"));
        assert_eq!(os_string_sub_string_len(&s("abcdef"), 4, 99), s("ef"));
        assert_eq!(os_string_sub_string_len(&s("abcdef"), 2, 0), s(""));
        assert_eq!(os_string_sub_string_len(&s("abcdef"), -5, 0), s(""));
        assert_eq!(os_string_sub_string_len(&s("abcdef"), 6, 2), s(""));
    }

    #[test]
    fn lone_surrogates_pass_through_as_opaque_units() {
        // The engine's three-byte encoding, decoded and compared the way
        // round 5 answered: the culture arms hold a lone surrogate
        // opaquely — it matches itself and nothing else, and no throw
        // reaches the port — while the ordinal search finds the unit it
        // is. llChar cannot build one, so this is the shim's boundary,
        // not a recorded case.
        let lone = b"\xED\xA0\x80".to_vec();
        let src = [b"a".to_vec(), lone.clone(), b"b".to_vec()].concat();
        let mut lx = lone.clone();
        lx.extend_from_slice(b"x");
        assert_eq!(os_string_index_of(&src, &lone, 0), 1);
        assert_eq!(os_string_last_index_of(&src, &lone, 1), 1);
        assert_eq!(os_string_starts_with(&lx, &lone, 0), 1);
        assert_eq!(os_string_starts_with(&lx, &lone, 1), 1);
        assert_eq!(os_string_starts_with(&src, b"ab", 0), 0);
        assert_eq!(os_string_ends_with(&src, b"ab", 1), 0);
        // The round trip keeps the unit: remove and substring re-encode it.
        assert_eq!(os_string_remove(&src, 1, 1), b"ab".to_vec());
        assert_eq!(os_string_sub_string(&src, 1), vec![0xED, 0xA0, 0x80, b'b']);
    }

    // ── iwValidateURL ─────────────────────────────────────────────────────

    #[test]
    fn validate_url_accepts_the_matrix() {
        // Round 7's accepted rows.
        for url in [
            "https://example.com/x",
            "http://example.com",
            "HTTPS://EXAMPLE.COM/PATH?Q=1#F",
            "\thttps://example.com\n",
            " https://example.com ",
            "https://user:pass@example.com:8080/p?q#f",
            "https://[::1]/x",
            "https://[::1]:8080/x",
            "https://example.com:/x",
            "https://example.com:0/x",
            "https://example.com/a b",
            "https://example.com.",
            "https://-example.com",
            "https://ex\u{e4}mple.com",
            "https://example\u{3002}com",
            "https://192.168.1.1/x",
            "https://256.256.256.256/x",
            "http://example.com.",
            "https://example.com#frag",
            "https://example.com?q",
            "HtTpS://Example.Com:443/",
            "https://EXAMPLE.COM",
            "http://user@example.com",
            "https://@example.com",
            "https://example.com:8080",
            "http://a.b.c.d.e.f",
            "HTTPS://[::ffff:1.2.3.4]/x",
            "https://xn--e1afmkfd.xn--p1ai/",
        ] {
            assert_eq!(iw_validate_url(url.as_bytes()), 1, "accepted: {url:?}");
        }
    }

    #[test]
    fn validate_url_rejects_the_matrix() {
        for url in [
            "ftp://example.com",
            "example.com/x",
            "/absolute/path",
            "",
            " ",
            "https://",
            "http://",
            "https:/example.com",
            "https:example.com",
            "http:foo",
            "//example.com",
            "/x",
            "file:///etc/passwd",
            "urn:isbn:0451450523",
            "mailto:x@y.com",
            "javascript:alert(1)",
            "data:text/html,x",
            "h\ttps://example.com",
            "ht\ntp://example.com",
            "ht\rps://example.com",
            "https://[bad/x",
            "https://:8080/x",
            "https://example.com:99999/x",
            "https://example.com:abc/x",
            "https://exa mple.com",
            "https://ex%20ample.com",
            "https://example.com\\@evil.com",
            "https://example.com\\x",
            "https://exa\0mple.com",
            "https://exam ple.com",
            "http://.example.com",
            "http://example..com",
            "https://user@@example.com",
            "https://example.com:443x/y",
            "\u{1}https://example.com",
            "https://example.com\u{1}",
            // Round 8: the trim set and the character frontiers.
            "\u{b}https://example.com",
            "\u{c}https://example.com",
            "\u{a0}https://example.com",
            "https://example.com\u{b}",
            "https://example.com\u{c}",
            "https://a\"b.com",
            "https://a;b.com",
            // Round 9: the structural rows.
            "https:///x",
            "https://./x",
            "https://a..com",
            "https://a.com..",
            "https://h:8:9",
            "https://%41example.com",
            "https://user@:80",
            "https://@:80",
            "https://example.com:65536/x",
            "https://[::1]:abc/x",
            "https://ex\u{80}mple.com",
            "https://ex\u{9f}mple.com",
            "https://example.com: /x",
            "https://example.com: 80/x",
        ] {
            assert_eq!(iw_validate_url(url.as_bytes()), 0, "rejected: {url:?}");
        }
    }

    #[test]
    fn validate_url_trailing_characters_stay_host_characters() {
        // Round 8: the characters that are not trimmed but are host
        // characters stay in the host and answer 1; round 9's userinfo
        // control characters are in.
        for url in [
            "https://example.com\u{a0}",
            "https://example.com\u{2028}",
            "https://example.com\u{feff}",
            "https://ex\u{ad}mple.com",
            "https://user\u{1}@example.com",
            "https://us\u{1}er@example.com",
        ] {
            assert_eq!(iw_validate_url(url.as_bytes()), 1, "accepted: {url:?}");
        }
    }

    #[test]
    fn validate_url_is_bounded_and_total() {
        // Every scan is linear in the input and no allocation grows past
        // it: a megabyte of 'a' answers 0 at the scheme, and the port
        // digits stay inside the parse.
        let long: Vec<u8> = vec![b'a'; 1 << 20];
        assert_eq!(iw_validate_url(&long), 0);
        let mut url = b"https://example.com:".to_vec();
        url.extend(std::iter::repeat_n(b'9', 100));
        assert_eq!(iw_validate_url(&url), 0);
        // A megabyte host is scanned, not refused.
        let mut host = b"https://".to_vec();
        host.extend(std::iter::repeat_n(b'a', 1 << 20));
        assert_eq!(iw_validate_url(&host), 1);
    }
}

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
// The four regex calls of P4.F1.13 follow osMatchString, osRegexIsMatch,
// osReplaceString, iwMatchString and IwMatchStringCore. The C# source is not
// copied. The shouted "regex timed out" text is
// Source/Phlox.ScriptEngine/ScriptRegex.cs 23 at the same revision
// (MPL-2.0, Legion Builds, licenses/MPL-2.0.txt in the pin); this port remains
// available under MPL-2.0 for that text and forms part of Ferroan's
// MIT-licensed work. The match deadline that text names is ferroan-regex's.
//
// The culture-aware answers of iwMatchString types -2, 0 and 1 are behaviour
// probed against .NET 10 under the en-US culture the pin region runs, not
// copied code; the tables they walk live in dotnet_tables.rs and docs/found/
// Q347.md records every probe.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The four regex calls of P4.F1.13 (Q347): `osMatchString`,
//! `osRegexIsMatch`, `osReplaceString` and `iwMatchString`.
//!
//! Every body is the pin's at `LSLSystemAPI.cs` 12381-12403, 12419-12425,
//! 13109-13117 and 15636-15673, read against `ferroan-regex` (D131, ported
//! from dotnet/runtime v10.0.14) in place of `ScriptRegex`. The bodies carry
//! no gate: the pin's `OsslCheck` line each `os*` body opens with belongs to
//! the call site (`executor.rs`'s `ferroan_regex_call`), which turns a
//! denial into the script stop, and `iwMatchString` carries no gate at all.
//!
//! The three answers the pin gives besides the value are a shout and a stop:
//!
//! - A timeout (`RegexMatchTimeoutException`, the engine's 250 ms) shouts
//!   `ScriptRegex.TimedOutMessage` — "regex timed out" — on the debug
//!   channel and answers the function's failure value: the empty list for
//!   `osMatchString` (the catch builds a new list, so the groups gathered
//!   before the timeout go with it), `src` for `osReplaceString`, and 0 for
//!   the other two.
//! - `osRegexIsMatch`'s bare `catch (Exception)` (12424) answers every other
//!   failure — a pattern that does not parse above all — with "Possible
//!   invalid regular expression detected." and 0, and the script goes on.
//!   The other three catch only the timeout: a parse error there propagates
//!   to the scheduler's tick catch and stops the script with the engine's
//!   message (`PhloxExecutionScheduler.cs` 1441-1452, 3452-3476), which is
//!   [`RegexOutcome::Die`].
//! - The bounds the reference has no answer for stop the script with the
//!   limit text, as the `script.parse-*` bounds do: [`RegexOutcome::Die`]
//!   carrying `the call was refused: {id}`. The engine reports the `regex.*`
//!   bounds through ferroan-diag with the observed value itself; the work
//!   bound below is this module's own and refuses here.
//!
//! `iwMatchString`'s culture-aware types (-2, 0, 1) are the en-US
//! `IndexOf`, `StartsWith` and `EndsWith` the pin runs under the server's
//! culture (`Culture.cs` 84). Type -2 is [`super::net::culture_search`],
//! Q362's port of the runtime's culture-aware search; types 0 and 1 are the
//! two walkers below, probed against .NET 10.0.15 under en-US the way
//! Q362 probed the search (docs/found/Q347.md carries every probe and its
//! answer). Both walk the target — the pattern's code points, the completely
//! ignorable ones dropped and the rest canonically decomposed
//! ([`super::net::culture_target`]) — against the source's decomposed code
//! points, skipping ignorables on both sides.
//!
//! The prefix walk rejects a match that ends inside a code point's own
//! decomposition (`"éX".StartsWith("e")` is false: the runtime keeps a
//! combining mark with its base) and one the next non-ignorable code point
//! rejects ([`REJECT_AFTER`], the same 1793-code-point scan Q362's search uses);
//! an all-ignorable pattern matches vacuously. The suffix walk has neither
//! rejection: it consumes the target from its end against the source's
//! decompositions from theirs, and a target that runs out with the code
//! point's leading elements unconsumed still matches (`"Xé".EndsWith("́")`
//! is true while `"éX".StartsWith("e")` is false — the asymmetry is the
//! runtime's, measured both ways).

use ferroan_diag::{Kind, SCRIPT_MATCH_SEARCH_STEPS, SCRIPT_REGEX_BYTES, refuse};
use ferroan_regex::{
    Capture, MatchError, escape, first_match_timeout, is_match_timeout, match_count,
    replace_timeout,
};

use super::dotnet_tables::{IGNORABLE, REJECT_AFTER, decompose, in_ranges};
use super::net::{culture_search, culture_target, decode_at};
use super::strings::{bytes, units};

/// The work bound (`script.match-search-steps`): the code points one
/// `iwMatchString` culture comparison decodes or compares, one shared total
/// across the call. The figure is the `script.parse-search-steps` one — one
/// `iwMatchString` comparison is a fraction of one `iwParseString2List`
/// walk — and the rationale, the worst shape it stands in for and the stop
/// it causes are that row's, in `docs/LIMITS.md`.
const MATCH_SEARCH_STEPS: u64 = 67_108_864;

/// The input bound (`script.regex-bytes`): the bytes one incoming subject,
/// pattern or replacement may hold before the call is refused, checked by
/// [`over_input_budget`] before any of it is converted. The figure is
/// `script.parse-source-units`'s — the largest string the engine's heap holds
/// whole — read as bytes, because the length the shim hands a body is the byte
/// count and a UTF-16 unit costs at least one of them. The rationale, the
/// copies it stands in front of and the stop it causes are that row's, in
/// `docs/LIMITS.md`.
const REGEX_INPUT_BYTES: u64 = 524_288;

/// The route name this module's refusal readouts carry.
const ROUTE: &str = "script.regex";

/// What the pin shouts on the debug channel before the answer
/// (`ShoutError`, `LSLSystemAPI.cs` 658-662, prefixes `Script error: `).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shout {
    /// `ScriptRegex.TimedOutMessage` (`ScriptRegex.cs` 23), the catch of
    /// every one of the four bodies' `RegexMatchTimeoutException`.
    Timeout,
    /// `osRegexIsMatch`'s bare catch (12424): every failure that is not a
    /// timeout, a pattern that does not parse above all.
    Invalid,
}

// The two shouted texts live in the shim, which prefixes `Script error: `
// and speaks them on the debug channel; the replay test compares them
// against the recording byte for byte, which is what holds the two sides
// together.

/// One entry of the `osMatchString` list. The pin pushes `g.Value` and
/// `g.Index` per successful group (12390-12394), so the list is the value
/// and the index of every successful group of every match, in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegexListEntry {
    /// A group's value: the matched text, the UTF-8 bytes the LSL string
    /// carries.
    Str(Vec<u8>),
    /// A group's index: the UTF-16 unit offset the pin's `Group.Index`
    /// gives, absolute in the source and never relative to `start`.
    Int(i32),
}

/// What one call produced: the value the script receives, or the stop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegexOutcome {
    /// The integer the call answers.
    Int(i32),
    /// The string the call answers, the UTF-8 bytes the LSL string carries.
    Str(Vec<u8>),
    /// The list `osMatchString` answers.
    List(Vec<RegexListEntry>),
    /// The pin's uncaught exception: the scheduler stops the script with
    /// this text, the shout's `{e.Message}` (12397 catches only the
    /// timeout, so a parse error, a count under -1 and a bound the
    /// reference has no answer for all arrive here).
    Die(String),
}

/// One call's answer: the outcome, and the shout the pin raises before it.
/// The shout goes out first — `ShoutError` runs inside the call, before the
/// value exists — and the value after it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegexCall {
    /// The shout, when the call raised one.
    pub shout: Option<Shout>,
    /// The value or the stop.
    pub outcome: RegexOutcome,
}

/// The pin's string: the UTF-16 units the C# string holds, read the way the
/// LSL boundary already read it. [`units`] maps bytes the boundary could not
/// decode to lone surrogate units, and a lone unit becomes exactly one
/// U+FFFD here — the count the engine indexes by and the count
/// [`units`] gave stay the same, which a lossy UTF-8 read would not give
/// (docs/found/Q347.md records the shape).
fn script_text(src: &[u8]) -> String {
    String::from_utf16_lossy(&units(src))
}

/// The text a non-timeout engine error stops the script with. The engine's
/// `Invalid` and `Argument` messages are the .NET exception messages the
/// pin's kill shout carries (probed against .NET 10.0.15: `Invalid pattern
/// '(a' at offset 2. Not enough )'s.`, `Count cannot be less than -1.
/// (Parameter 'count')`); the timeout's is folded in for exhaustiveness and
/// every body answers it before this runs. A bound the engine refused
/// already reported through ferroan-diag with the observed value, so the
/// stop text names the id alone.
fn die_text(error: &MatchError) -> String {
    match error {
        MatchError::Invalid { message }
        | MatchError::Argument { message }
        | MatchError::Timeout { message } => message.clone(),
        MatchError::Limit { id } => format!("the call was refused: {id}"),
        MatchError::Unsupported => "regex construct is not matched".to_owned(),
    }
}

/// The stop a Ferroan bound raises: the same shape the `script.parse-*`
/// bounds' refusal carries, with the value past the bound as the observed
/// one.
fn refused(id: &str, observed: u64) -> String {
    format!("the call was refused: {id} observed {observed}")
}

/// The stop the work bound raises.
fn over_budget(observed: u64) -> String {
    refused(SCRIPT_MATCH_SEARCH_STEPS, observed)
}

/// The input bound on one incoming string: the stop text once its byte count
/// passes [`REGEX_INPUT_BYTES`], reported through ferroan-diag with the count
/// that crossed, or `None` while the string is inside.
///
/// The check runs before the body converts anything. The shim hands a byte
/// slice whose length is the engine's, and the body then copies the whole
/// string — into UTF-16 units and into the text the engine call reads — while
/// `iwMatchString`'s culture types decompose every code point of the pattern
/// against the tables first. The engine's own caps run inside the call, after
/// those copies, so they bound the walk and not the conversion.
fn over_input_budget(src: &[u8]) -> Option<String> {
    let observed = u64::try_from(src.len()).unwrap_or(u64::MAX);
    if observed <= REGEX_INPUT_BYTES {
        return None;
    }
    refuse(
        SCRIPT_REGEX_BYTES,
        Kind::Hard,
        REGEX_INPUT_BYTES,
        observed,
        ROUTE,
    );
    Some(refused(SCRIPT_REGEX_BYTES, observed))
}

/// The stop the first incoming string past [`REGEX_INPUT_BYTES`] raises, or
/// `None` when every one is inside. The strings are taken in the order the
/// body reads them, so the readout names the one the call would have copied
/// first, and a string inside the bound reports nothing.
fn first_over_budget<'a>(mut incoming: impl Iterator<Item = &'a [u8]>) -> Option<String> {
    incoming.find_map(over_input_budget)
}

/// The list the pin's group walk builds: every successful group's value
/// then its index, in the engine's `osMatchString` order.
fn capture_list(captures: &[Capture]) -> Vec<RegexListEntry> {
    let mut list = Vec::with_capacity(captures.len().saturating_mul(2));
    for capture in captures {
        list.push(RegexListEntry::Str(bytes(&capture.units)));
        list.push(RegexListEntry::Int(capture.index));
    }
    list
}

/// The code point ending at `at` (exclusive), and the units it spans: the
/// backward read [`decode_at`] makes forward. A trail unit pairs with the
/// lead unit before it and only then, so the boundaries this walk lands on
/// are the ones the forward walk lands on — a lone unit stands for itself
/// either way, and the tables carry no surrogates to compare.
fn decode_before(text: &[u16], at: usize) -> (u32, usize) {
    let end = text[at - 1];
    if at >= 2 && (0xDC00..=0xDFFF).contains(&end) && (0xD800..=0xDBFF).contains(&text[at - 2]) {
        let hi = text[at - 2];
        (
            0x10000 + ((hi as u32 - 0xD800) << 10) + (end as u32 - 0xDC00),
            2,
        )
    } else {
        (end as u32, 1)
    }
}

/// `str.StartsWith(pattern)` under the en-US culture (15662), as the runtime
/// answers it — the anchored read of [`culture_search`]'s scan. `target` is
/// [`culture_target`]'s build of the pattern. The probed rules, every one of
/// them a probe answer in docs/found/Q347.md:
///
/// - An all-ignorable target matches vacuously, whatever the source holds
///   (`"​bc".StartsWith("​")` is true).
/// - Ignorables are skipped in the source, leading ones included
///   (`"​abc".StartsWith("ab")` is true), and every other code point is
///   compared canonically decomposed, case-sensitively and tertiary
///   (`"aBc".StartsWith("ab")` is false, a ligature does not match its
///   letters).
/// - The target may not end inside the code point's own decomposition:
///   `"éX".StartsWith("e")` is false, the runtime keeping the mark with its
///   base.
/// - The next non-ignorable code point after a whole match may not be one of
///   the [`REJECT_AFTER`] points: the decomposed `"e\u{301}X".StartsWith("e")`
///   is false while `"e\u{200B}X".StartsWith("e")` is true, the ignorable
///   not rejecting.
///
/// `steps` and `cap` are [`culture_search`]'s work-bound protocol: every
/// decode, comparison and refetch adds one, the scan stops past `cap`, and a
/// caller passing a finite cap reads `*steps` after the call and treats
/// `*steps > cap` as the bound being hit.
pub(crate) fn culture_starts_with(
    source: &[u16],
    target: &[u32],
    steps: &mut u64,
    cap: u64,
) -> bool {
    if target.is_empty() {
        return true;
    }
    // `cur` holds the current code point's decomposition, `ci` its consumed
    // prefix, `at` the next unit to read, `ti` the target's next element.
    let mut cur: Vec<u32> = Vec::new();
    let mut ci = 0usize;
    let mut ti = 0usize;
    let mut at = 0usize;
    while ti < target.len() {
        *steps += 1;
        if *steps > cap {
            return false;
        }
        if ci >= cur.len() {
            // Fetch the next non-ignorable code point's decomposition.
            loop {
                if at >= source.len() {
                    // The source ran out with the target left over.
                    return false;
                }
                let (cp, width) = decode_at(source, at);
                at += width;
                *steps += 1;
                if *steps > cap {
                    return false;
                }
                if !in_ranges(IGNORABLE, cp) {
                    decompose(cp, &mut cur);
                    ci = 0;
                    break;
                }
            }
        }
        if cur[ci] != target[ti] {
            return false;
        }
        ci += 1;
        ti += 1;
    }
    if ci < cur.len() {
        // The target ended inside the code point's own decomposition.
        return false;
    }
    // A code point that rejects a match before it may not follow; ignorables
    // do not reject.
    while at < source.len() {
        let (cp, width) = decode_at(source, at);
        at += width;
        *steps += 1;
        if *steps > cap {
            return false;
        }
        if in_ranges(IGNORABLE, cp) {
            continue;
        }
        return !in_ranges(REJECT_AFTER, cp);
    }
    true
}

/// `str.EndsWith(pattern)` under the en-US culture (15663), as the runtime
/// answers it. `target` is [`culture_target`]'s build of the pattern, and
/// the walk mirrors [`culture_starts_with`] from the other end: ignorables
/// are skipped on both sides, every code point is compared canonically
/// decomposed, and the target's elements consume the source's decompositions
/// from their ends. The probed answers (docs/found/Q347.md):
///
/// - An all-ignorable target matches vacuously (`"abc".EndsWith("​")`).
/// - `"e\u{301}".EndsWith("e")` is false — the trailing mark is its own code
///   point and does not match the base — while `"e\u{301}".EndsWith("́")` is
///   true, the mark matching as itself.
/// - A target that runs out with the current code point's leading elements
///   unconsumed still matches: `"Xé".EndsWith("́")` is true where
///   `"éX".StartsWith("e")` is false. The asymmetry is measured, not
///   derived; the suffix walk carries neither the prefix walk's
///   mid-decomposition rejection nor a reject-after check on what precedes
///   the match (`"e\u{301}ab".EndsWith("ab")` is true).
///
/// `steps` and `cap` are [`culture_starts_with`]'s work-bound protocol.
pub(crate) fn culture_ends_with(source: &[u16], target: &[u32], steps: &mut u64, cap: u64) -> bool {
    if target.is_empty() {
        return true;
    }
    // `ti` counts the target's elements still to consume, `at` the unit the
    // walk has not read, `cur` the current code point's decomposition and
    // `di` its elements consumed from the end.
    let mut ti = target.len();
    let mut at = source.len();
    let mut cur: Vec<u32> = Vec::new();
    let mut di = 0usize;
    while ti > 0 {
        *steps += 1;
        if *steps > cap {
            return false;
        }
        if di >= cur.len() {
            // Fetch the previous non-ignorable code point's decomposition.
            loop {
                if at == 0 {
                    // The source ran out with the target left over.
                    return false;
                }
                let (cp, width) = decode_before(source, at);
                at -= width;
                *steps += 1;
                if *steps > cap {
                    return false;
                }
                if !in_ranges(IGNORABLE, cp) {
                    decompose(cp, &mut cur);
                    di = 0;
                    break;
                }
            }
        }
        if cur[cur.len() - 1 - di] != target[ti - 1] {
            return false;
        }
        di += 1;
        ti -= 1;
    }
    true
}

/// `osMatchString` (12381-12403): every successful group of every match from
/// `start`, the value and the index per group. A start under zero counts
/// from the end (12385); a start outside the string answers the empty list
/// and the pattern never builds (12386). Both run after the input bound,
/// which is Ferroan's own and not the pin's: an over-cap subject or pattern
/// stops the script before the clamp reads a length, where the pin answers
/// the empty list and never builds the pattern
/// (`the_bound_runs_before_the_pins_outside_start_early_out`).
/// A timeout empties the list the
/// catch builds — the groups gathered before it go with it — and a pattern
/// that does not parse stops the script (nothing between 12387 and 12396
/// catches it).
///
/// The gate line (`OsslCheck(VeryLow, "osMatchString")`, 12383) is the call
/// site's, not this body's.
pub fn os_match_string(src: &[u8], pattern: &[u8], start: i32) -> RegexCall {
    if let Some(text) = first_over_budget([src, pattern].into_iter()) {
        return RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(text),
        };
    }
    let source_units = units(src);
    let subject = String::from_utf16_lossy(&source_units);
    let pat = script_text(pattern);
    // 12385-12386, in i64: the negative start counts from the end and the
    // sum cannot leave i32 (the branch runs only for a negative start and
    // the length is the engine's subject cap at most).
    let length = i64::try_from(source_units.len()).unwrap_or(i64::MAX);
    let mut at = i64::from(start);
    if at < 0 {
        at += length;
    }
    if at < 0 || at >= length {
        return RegexCall {
            shout: None,
            outcome: RegexOutcome::List(Vec::new()),
        };
    }
    let start = usize::try_from(at).unwrap_or(usize::MAX);
    match ferroan_regex::captures_timeout(&pat, &subject, start) {
        Ok(captures) => RegexCall {
            shout: None,
            outcome: RegexOutcome::List(capture_list(&captures)),
        },
        Err(MatchError::Timeout { .. }) => RegexCall {
            shout: Some(Shout::Timeout),
            outcome: RegexOutcome::List(Vec::new()),
        },
        Err(other) => RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(die_text(&other)),
        },
    }
}

/// `osRegexIsMatch` (12419-12425): whether the pattern matches anywhere in
/// the input, 1 or 0. The input's null becomes the empty string (12422); a
/// timeout shouts and answers 0, and the bare `catch (Exception)` answers
/// every other failure — a pattern that does not parse above all — with the
/// invalid-regex shout and 0, and the script goes on. A bound the engine
/// refused is Ferroan's own stop, not the catch's (the module doc).
///
/// The gate line (`OsslCheck(Low, "osRegexIsMatch")`, 12421) is the call
/// site's, not this body's.
pub fn os_regex_is_match(input: &[u8], pattern: &[u8]) -> RegexCall {
    // The bound stops the script here too, where the pin's bare catch at
    // 12424 would swallow it: a refusal is Ferroan's own, not the engine's
    // (the module doc).
    if let Some(text) = first_over_budget([input, pattern].into_iter()) {
        return RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(text),
        };
    }
    let subject = script_text(input);
    let pat = script_text(pattern);
    match is_match_timeout(&pat, &subject, 0) {
        Ok(found) => RegexCall {
            shout: None,
            outcome: RegexOutcome::Int(i32::from(found)),
        },
        Err(error) => match error {
            MatchError::Timeout { .. } => RegexCall {
                shout: Some(Shout::Timeout),
                outcome: RegexOutcome::Int(0),
            },
            // A bound the engine refused is Ferroan's own stop, not the
            // pin's catch (the module doc).
            MatchError::Limit { .. } => RegexCall {
                shout: None,
                outcome: RegexOutcome::Die(die_text(&error)),
            },
            // 12424: the bare catch answers every failure that is not a
            // timeout, a pattern that does not parse above all.
            _ => RegexCall {
                shout: Some(Shout::Invalid),
                outcome: RegexOutcome::Int(0),
            },
        },
    }
}

/// `osReplaceString` (13109-13117): the pattern's matches replaced from
/// `start`, at most `count` of them (-1 for every one). The source's null
/// becomes the empty string (13112); a start under zero counts from the end
/// and a start outside the string answers the source unchanged, the pattern
/// never building (13113-13114). Both run after the input bound, which is
/// Ferroan's own: an over-cap source, pattern or replacement stops the script
/// before the clamp reads a length, where the pin answers the source
/// unchanged and never builds the pattern.
/// A timeout answers the source with the shout;
/// a pattern that does not parse and a count under -1 stop the script (the
/// catch at 13116 takes only the timeout, and the engine's count refusal
/// raises before its own start check (probed), while the pin's
/// start check runs first and answers the source: the count refusal
/// reaches the script only for a start inside it).
///
/// The gate line (`OsslCheck(TlVeryLow, "osReplaceString")`, 13111) is the
/// call site's, not this body's.
pub fn os_replace_string(
    src: &[u8],
    pattern: &[u8],
    replace: &[u8],
    count: i32,
    start: i32,
) -> RegexCall {
    if let Some(text) = first_over_budget([src, pattern, replace].into_iter()) {
        return RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(text),
        };
    }
    let source_units = units(src);
    let subject = String::from_utf16_lossy(&source_units);
    let pat = script_text(pattern);
    let replacement = script_text(replace);
    let length = i64::try_from(source_units.len()).unwrap_or(i64::MAX);
    let mut at = i64::from(start);
    if at < 0 {
        at += length;
    }
    if at < 0 || at >= length {
        return RegexCall {
            shout: None,
            outcome: RegexOutcome::Str(src.to_vec()),
        };
    }
    let start = usize::try_from(at).unwrap_or(usize::MAX);
    match replace_timeout(&pat, &subject, &replacement, count, start) {
        Ok(result) => RegexCall {
            shout: None,
            outcome: RegexOutcome::Str(result.into_bytes()),
        },
        Err(MatchError::Timeout { .. }) => RegexCall {
            shout: Some(Shout::Timeout),
            outcome: RegexOutcome::Str(src.to_vec()),
        },
        Err(other) => RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(die_text(&other)),
        },
    }
}

/// `iwMatchString` (15636-15673): the match the type names, as an integer.
/// No gate line — the function is not OSSL.
///
/// The empty rule comes first (15640-15644): when either string is empty the
/// answer is 1 only for a type at most 1 with both empty, and 0 otherwise —
/// the culture and regex types never see an empty side. The types are the
/// pin's switch (15658-15672): -2 the culture-aware `IndexOf` answer
/// (1 or 0, never the position), -1 the ordinal equality, 0 and 1 the
/// culture-aware `StartsWith` and `EndsWith`
/// ([`culture_starts_with`]/[`culture_ends_with`]), 2 the pattern wrapped in
/// `^` and `$` whose first match's length is non-zero, 3 the escaped pattern
/// and 4 the pattern as it stands, each counted over every match, and every
/// type the switch does not name answers 0 (15672). A timeout shouts and
/// answers 0 (15649-15653); a pattern that does not parse stops the script.
pub fn iw_match_string(str_: &[u8], pattern: &[u8], match_type: i32) -> RegexCall {
    if let Some(text) = first_over_budget([str_, pattern].into_iter()) {
        return RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(text),
        };
    }
    let source_units = units(str_);
    let pattern_units = units(pattern);
    if source_units.is_empty() || pattern_units.is_empty() {
        // 15640-15644: both empty at a type at most 1 is the one 1.
        let both = source_units.is_empty() && pattern_units.is_empty();
        return RegexCall {
            shout: None,
            outcome: RegexOutcome::Int(i32::from(both && match_type <= 1)),
        };
    }
    match match_type {
        -2 | 0 | 1 => iw_culture_match(&source_units, &pattern_units, match_type),
        // 15661: the ordinal equality, the C# string comparison itself.
        -1 => RegexCall {
            shout: None,
            outcome: RegexOutcome::Int(i32::from(source_units == pattern_units)),
        },
        2 => {
            let subject = String::from_utf16_lossy(&source_units);
            let pat = script_text(pattern);
            iw_anchored_match(&subject, &pat)
        }
        3 => {
            let subject = String::from_utf16_lossy(&source_units);
            let pat = script_text(pattern);
            // 15668: the escaped pattern counted over every match.
            iw_count(&escape(&pat), &subject)
        }
        4 => {
            let subject = String::from_utf16_lossy(&source_units);
            let pat = script_text(pattern);
            iw_count(&pat, &subject)
        }
        // 15672: the switch's default.
        _ => RegexCall {
            shout: None,
            outcome: RegexOutcome::Int(0),
        },
    }
}

/// The three culture-aware types of [`iw_match_string`]: the pattern's
/// [`culture_target`] build against the source, the comparison that walks it,
/// and the work bound's refusal when the walk's total passes the cap.
///
/// The build runs before the counter starts and is not inside that total, and
/// it is bounded without one: [`culture_target`] contributes at most the four
/// code points the widest canonical decomposition holds (U+1F82, pinned by
/// `the_widest_decomposition_bounds_the_target_build`), and
/// [`first_over_budget`] has already refused a pattern past
/// [`REGEX_INPUT_BYTES`], so a pattern at the ceiling builds at most 2,097,152
/// code points — 3.1% of [`MATCH_SEARCH_STEPS`] — where the comparison is the
/// open work the row stands in for. Measured in
/// [found/Q347.md](../../../../docs/found/Q347.md).
fn iw_culture_match(source_units: &[u16], pattern_units: &[u16], match_type: i32) -> RegexCall {
    iw_culture_match_capped(source_units, pattern_units, match_type, MATCH_SEARCH_STEPS)
}

/// The same walk with the work bound as a parameter, so a test can drive the
/// refusal past a cap small enough to reach and read the id and the text the
/// bound reports (Q347). The body passes [`MATCH_SEARCH_STEPS`], and the
/// readout's configured value is the cap this walk ran under, which for the
/// body is the `docs/LIMITS.md` row `script.match-search-steps`.
fn iw_culture_match_capped(
    source_units: &[u16],
    pattern_units: &[u16],
    match_type: i32,
    cap: u64,
) -> RegexCall {
    let target = culture_target(pattern_units);
    let mut steps = 0u64;
    let found = match match_type {
        // An all-ignorable pattern is the runtime's vacuous search, and the
        // runtime answers it 0 for every source: `"\u{200B}".IndexOf` of
        // itself and of `"\u{200B}abc"` are both 0, probed, and 0 is not -1,
        // so the type answers 1 whatever the source holds. The scan is not
        // consulted for it: [`culture_search`]'s vacuous branch answers the
        // first non-ignorable source code point, and `None` for a source of
        // nothing but ignorables, where the runtime answers 0 for both
        // (docs/found/Q347.md records the shape and the probe).
        -2 if target.is_empty() => true,
        -2 => culture_search(source_units, &target, &mut steps, cap).is_some(),
        0 => culture_starts_with(source_units, &target, &mut steps, cap),
        // 1, the switch's only other culture-aware type.
        _ => culture_ends_with(source_units, &target, &mut steps, cap),
    };
    if steps > cap {
        refuse(SCRIPT_MATCH_SEARCH_STEPS, Kind::Hard, cap, steps, ROUTE);
        return RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(over_budget(steps)),
        };
    }
    RegexCall {
        shout: None,
        outcome: RegexOutcome::Int(i32::from(found)),
    }
}

/// `iwMatchString` type 2 (15664-15666): the pattern wrapped in `^` and `$`,
/// and the pin asks the first match's `Length` — the length alone, with no test
/// on where the match starts. The wrap carries no grouping, so a pattern with a
/// top-level alternation is not anchored as one unit: `^x|y$` reads `^x` or
/// `y$`, and on `"ay"` its first match is `y` at unit 1 with length 1, so the
/// pin answers 1 there (probed on .NET 10.0.15). An `index == 0` test in its
/// place would answer 0, which is the divergence this reading rules out. The
/// zero-length shape the length check does refuse is a subject whose last unit
/// is a line terminator the `$` sits before: `"^a*$"` on `"\n"` matches with
/// length 0 and the pin answers 0 where a plain "does it match" answers 1
/// (probed).
///
/// One search, and not the walk: 15666 is `r.Match(str)` and never a
/// `NextMatch`, so a search after the first match does not run. The wrap has no
/// grouping, which is what lets the two part company: `^a|(b+)+c$` on an `a`
/// followed by forty `b` characters matches `a` at unit 0 through the first
/// branch and reaches the nested quantifier only on the search after it. The
/// pin answers 1 with no shout there; a walk raises the timeout at 250 ms and
/// answers 0 with the shout. Measured on .NET 10.0.14 and 10.0.15 and on the
/// crate, in [found/Q347.md](../../../../docs/found/Q347.md). Types 3 and 4 keep
/// the walk, because 15668 and 15670 are `Matches(str).Count`.
fn iw_anchored_match(subject: &str, pat: &str) -> RegexCall {
    let anchored = format!("^{pat}$");
    match first_match_timeout(&anchored, subject, 0) {
        Ok(captures) => {
            let matched = captures
                .first()
                .is_some_and(|first| !first.units.is_empty());
            RegexCall {
                shout: None,
                outcome: RegexOutcome::Int(i32::from(matched)),
            }
        }
        Err(MatchError::Timeout { .. }) => RegexCall {
            shout: Some(Shout::Timeout),
            outcome: RegexOutcome::Int(0),
        },
        Err(other) => RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(die_text(&other)),
        },
    }
}

/// `iwMatchString` types 3 and 4 (15667-15670): `Matches(input).Count`, each
/// match inside its own 250 ms deadline ([`match_count`]'s walk). The count
/// is the answer itself, not 1 or 0. The subject is inside the engine's cap
/// when the count runs, so it fits the integer; the clamp is unreachable.
fn iw_count(pattern: &str, subject: &str) -> RegexCall {
    match match_count(pattern, subject) {
        Ok(count) => {
            let value = i32::try_from(count).unwrap_or(i32::MAX);
            RegexCall {
                shout: None,
                outcome: RegexOutcome::Int(value),
            }
        }
        Err(MatchError::Timeout { .. }) => RegexCall {
            shout: Some(Shout::Timeout),
            outcome: RegexOutcome::Int(0),
        },
        Err(other) => RegexCall {
            shout: None,
            outcome: RegexOutcome::Die(die_text(&other)),
        },
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::*;

    // The probe strings: the zero width space, the combining acute, the
    // precomposed e-acute and its decomposed pair, and the ligature. Every
    // culture expectation below is a .NET 10.0.15 answer under en-US;
    // docs/found/Q347.md records every probe and its answer.
    const ZW: &str = "\u{200B}";
    const MK: &str = "\u{301}";
    const E9: &str = "\u{E9}";
    const ED: &str = "e\u{301}";
    const LIG: &str = "\u{FB01}";

    /// The prefix walk over its probe inputs, uncapped.
    fn prefix(source: &str, pattern: &str) -> bool {
        let source_units = units(source.as_bytes());
        let target = culture_target(&units(pattern.as_bytes()));
        let mut steps = 0u64;
        culture_starts_with(&source_units, &target, &mut steps, u64::MAX)
    }

    /// The suffix walk over its probe inputs, uncapped.
    fn suffix(source: &str, pattern: &str) -> bool {
        let source_units = units(source.as_bytes());
        let target = culture_target(&units(pattern.as_bytes()));
        let mut steps = 0u64;
        culture_ends_with(&source_units, &target, &mut steps, u64::MAX)
    }

    fn answer(call: RegexCall) -> i32 {
        match call.outcome {
            RegexOutcome::Int(value) => value,
            other => panic!("expected an integer, got {other:?}"),
        }
    }

    fn text(call: RegexCall) -> Vec<u8> {
        match call.outcome {
            RegexOutcome::Str(value) => value,
            other => panic!("expected a string, got {other:?}"),
        }
    }

    fn list(call: RegexCall) -> Vec<RegexListEntry> {
        match call.outcome {
            RegexOutcome::List(value) => value,
            other => panic!("expected a list, got {other:?}"),
        }
    }

    fn die(call: RegexCall) -> String {
        match call.outcome {
            RegexOutcome::Die(value) => value,
            other => panic!("expected the stop, got {other:?}"),
        }
    }

    /// One entry of the group walk's list: a group's value, then its index.
    fn entry(value: &str) -> RegexListEntry {
        RegexListEntry::Str(value.as_bytes().to_vec())
    }

    fn index(at: i32) -> RegexListEntry {
        RegexListEntry::Int(at)
    }

    // ── osMatchString ─────────────────────────────────────────────────────

    /// Every successful group of every match, the value then the index, in
    /// the pin's walk order: group 0 first, then the numbered groups, and
    /// the index absolute in the source (12390-12394).
    #[test]
    fn the_group_walk_answers_every_groups_value_and_index() {
        let call = os_match_string(b"abcabc", b"b", 0);
        assert_eq!(call.shout, None);
        assert_eq!(list(call), vec![entry("b"), index(1), entry("b"), index(4)]);
        let call = os_match_string(b"abc", b"(b)(c)", 0);
        assert_eq!(
            list(call),
            vec![
                entry("bc"),
                index(1),
                entry("b"),
                index(1),
                entry("c"),
                index(2)
            ],
            "the groups of one match, in number order"
        );
        // A group that does not participate is not pushed (the pin's
        // `g.Success` filter, 12393): the match is `b` from the first branch,
        // so group 0 and group 1 are `b` at 1 and group 2 never ran.
        let call = os_match_string(b"abc", b"(b)|q(z)?", 0);
        assert_eq!(
            list(call),
            vec![entry("b"), index(1), entry("b"), index(1)],
            "group 0 first, the failed group skipped"
        );
        // A pattern that does not parse is not caught, and the engine's own
        // text rides the stop (12387-12396 take only the timeout).
        let call = os_match_string(b"abc", b"*", 0);
        assert_eq!(
            die(call),
            "Invalid pattern '*' at offset 1. Quantifier '*' following nothing."
        );
    }

    /// The negative start counts from the end (12385), and a start outside
    /// the string answers the empty list before the pattern builds (12386).
    #[test]
    fn the_start_clamps_and_the_outside_answers_empty() {
        let call = os_match_string(b"abcabc", b"b", -3);
        assert_eq!(
            list(call),
            vec![entry("b"), index(4)],
            "the start lands at unit 3"
        );
        for start in [6, 99, i32::MIN, -100] {
            let call = os_match_string(b"abcabc", b"b", start);
            assert_eq!(call.shout, None);
            assert!(list(call).is_empty(), "start {start} is outside");
        }
        // An empty source: every start is outside (12386 against length 0).
        assert!(list(os_match_string(b"", b"a", 0)).is_empty());
        // A start at the last unit still searches from it.
        assert_eq!(
            list(os_match_string(b"ab", b"b", 1)),
            vec![entry("b"), index(1)]
        );
    }

    /// A pattern that does not parse is not caught (12387-12396 take only
    /// the timeout): the script stops with the engine's message, the .NET
    /// 10 text the kill shout carries.
    #[test]
    fn the_bad_pattern_stops_the_script_with_the_engine_text() {
        let call = os_match_string(b"abc", b"(a", 0);
        assert_eq!(call.shout, None);
        assert_eq!(
            die(call),
            "Invalid pattern '(a' at offset 2. Not enough )'s.",
            "the .NET 10 RegexParseException text"
        );
        let call = os_match_string(b"abc", b"[", 0);
        assert_eq!(
            die(call),
            "Invalid pattern '[' at offset 1. Unterminated [] set."
        );
    }

    /// The timeout shouts and answers the empty list the catch builds — the
    /// groups gathered before it go with it (12397-12400).
    ///
    /// The last shape is the discriminating one, and it needs a pattern whose
    /// first alternative matches at once: `x|(a+)+b` finds `x` at unit 0 and
    /// the next search backtracks past the deadline, so a match really was
    /// gathered before the timeout. `(a+)+b` on its own cannot show that — on a
    /// subject holding no `b` there is no match to discard, and an
    /// implementation answering the groups gathered so far would pass that
    /// shape too. The control answers the same pattern on a subject whose one
    /// match ends the walk, so the empty answer is the timeout's and not the
    /// pattern's.
    #[test]
    fn the_timeout_empties_the_list_and_shouts() {
        let slow = b"(a+)+b";
        let run = "a".repeat(40);
        let call = os_match_string(run.as_bytes(), slow, 0);
        assert_eq!(call.shout, Some(Shout::Timeout));
        assert!(
            list(call).is_empty(),
            "a timeout answers the new empty list"
        );
        // The discriminating pattern, the one `fixtures/regex-timeout`'s
        // corpus holds beside `(a+)+b`, and its control.
        let split = b"x|(a+)+b";
        let control = os_match_string(b"x", split, 0);
        assert_eq!(
            list(control),
            vec![entry("x"), index(0)],
            "the same pattern answers its one match when the walk ends there"
        );
        let partial = format!("x{}", "a".repeat(40));
        let call = os_match_string(partial.as_bytes(), split, 0);
        assert_eq!(call.shout, Some(Shout::Timeout));
        assert!(
            list(call).is_empty(),
            "the match found before the timeout is discarded with it"
        );
    }

    // ── osRegexIsMatch ────────────────────────────────────────────────────

    /// 1 or 0, the input's null standing for the empty string (12422).
    #[test]
    fn is_match_answers_one_or_zero() {
        assert_eq!(answer(os_regex_is_match(b"abc", b"b")), 1);
        assert_eq!(answer(os_regex_is_match(b"abc", b"z")), 0);
        assert_eq!(answer(os_regex_is_match(b"", b"a")), 0);
        assert_eq!(
            answer(os_regex_is_match(b"", b"")),
            1,
            "the empty pattern matches"
        );
        assert_eq!(answer(os_regex_is_match(b"a\n", b"a")), 1);
    }

    /// The bare catch (12424): a pattern that does not parse shouts the
    /// invalid-regex text and answers 0, and the script goes on.
    #[test]
    fn the_bad_pattern_shouts_and_answers_zero() {
        let call = os_regex_is_match(b"abc", b"(a");
        assert_eq!(call.shout, Some(Shout::Invalid));
        assert_eq!(answer(call), 0);
        let call = os_regex_is_match(b"abc", b"*");
        assert_eq!(call.shout, Some(Shout::Invalid));
        assert_eq!(answer(call), 0);
    }

    /// The timeout is caught first (12423): the timeout text and 0.
    #[test]
    fn the_timeout_shouts_and_answers_zero() {
        let run = "a".repeat(40);
        let call = os_regex_is_match(run.as_bytes(), b"(a+)+b");
        assert_eq!(call.shout, Some(Shout::Timeout));
        assert_eq!(answer(call), 0);
    }

    // ── osReplaceString ───────────────────────────────────────────────────

    /// The count and the start (13113-13115): at most `count` matches from
    /// `start`, -1 for every one, 0 for none — and the pattern parses even
    /// when the count is 0 (the engine's order, the pin's one call).
    #[test]
    fn the_replace_walks_from_the_start_within_the_count() {
        let src = b"abcabc";
        assert_eq!(text(os_replace_string(src, b"b", b"X", 2, 0)), b"aXcaXc");
        assert_eq!(text(os_replace_string(src, b"b", b"X", 1, 0)), b"aXcabc");
        assert_eq!(text(os_replace_string(src, b"b", b"X", 0, 0)), b"abcabc");
        assert_eq!(text(os_replace_string(src, b"b", b"X", -1, 0)), b"aXcaXc");
        assert_eq!(
            text(os_replace_string(src, b"b", b"", 2, 0)),
            b"acac",
            "the replacement's null stands for the empty string"
        );
    }

    /// The negative start counts from the end (13113), and a start outside
    /// the string answers the source with the pattern never building
    /// (13114) — which also beats the count's refusal: the probe answered
    /// the count error only for a start inside the string.
    #[test]
    fn the_start_clamps_and_the_outside_returns_the_source() {
        let src = b"abcabc";
        assert_eq!(text(os_replace_string(src, b"b", b"X", 1, -3)), b"abcaXc");
        for start in [6, 99, -100] {
            assert_eq!(text(os_replace_string(src, b"b", b"X", 1, start)), src);
        }
        // The start check runs before the engine, so a count under -1 with
        // an outside start answers the source and does not stop.
        assert_eq!(text(os_replace_string(src, b"b", b"X", -2, 99)), src);
        assert_eq!(text(os_replace_string(b"", b"a", b"X", 1, 0)), b"");
    }

    /// The timeout answers the source with the shout (13116); a pattern that
    /// does not parse and a count under -1 are not caught and stop the
    /// script with the engine's text.
    #[test]
    fn the_timeout_returns_the_source_and_the_other_failures_stop() {
        let run = "a".repeat(40);
        let call = os_replace_string(run.as_bytes(), b"(a+)+b", b"y", -1, 0);
        assert_eq!(call.shout, Some(Shout::Timeout));
        assert_eq!(text(call), run.into_bytes());
        let call = os_replace_string(b"abc", b"(a", b"y", 1, 0);
        assert_eq!(
            die(call),
            "Invalid pattern '(a' at offset 2. Not enough )'s."
        );
        let call = os_replace_string(b"abc", b"a", b"y", -2, 0);
        assert_eq!(
            die(call),
            "Count cannot be less than -1. (Parameter 'count')",
            "the count refusal, the .NET 10 text"
        );
        // The engine builds the pattern before it reads the count, so a
        // pattern that does not parse stops even with a count under -1
        // (probed: both failures at once answer the parse text).
        let call = os_replace_string(b"abc", b"(a", b"y", -2, 0);
        assert_eq!(
            die(call),
            "Invalid pattern '(a' at offset 2. Not enough )'s."
        );
    }

    // ── iwMatchString ─────────────────────────────────────────────────────

    /// The empty rule comes first (15640-15644): both empty at a type at
    /// most 1 is the one 1, and 0 otherwise — the types never see an empty
    /// side, whatever the type.
    #[test]
    fn the_empty_rule_precedes_the_switch() {
        for type_ in [i32::MIN, -2, -1, 0, 1] {
            assert_eq!(answer(iw_match_string(b"", b"", type_)), 1, "type {type_}");
        }
        for type_ in [2, 3, 4, 5, 99] {
            assert_eq!(answer(iw_match_string(b"", b"", type_)), 0, "type {type_}");
        }
        for type_ in [-2, -1, 0, 1, 4] {
            assert_eq!(answer(iw_match_string(b"", b"a", type_)), 0);
            assert_eq!(answer(iw_match_string(b"a", b"", type_)), 0);
        }
        // A source of nothing but ignorables is not empty: the rule passes
        // and the type answers (the vacuous search below).
        assert_eq!(answer(iw_match_string(ZW.as_bytes(), ZW.as_bytes(), -2)), 1);
    }

    /// Type -1 is the ordinal equality (15661): the C# string comparison
    /// itself, units for units — the culture equivalences do not apply.
    #[test]
    fn type_minus_one_is_the_ordinal_equality() {
        assert_eq!(answer(iw_match_string(b"ab", b"ab", -1)), 1);
        assert_eq!(answer(iw_match_string(b"AB", b"ab", -1)), 0, "case counts");
        assert_eq!(answer(iw_match_string(E9.as_bytes(), E9.as_bytes(), -1)), 1);
        assert_eq!(
            answer(iw_match_string(E9.as_bytes(), ED.as_bytes(), -1)),
            0,
            "the precomposed and the decomposed are different units"
        );
        let with_ignorable = format!("a{ZW}b");
        assert_eq!(
            answer(iw_match_string(with_ignorable.as_bytes(), b"ab", -1)),
            0,
            "the ignorable is a unit of its own"
        );
    }

    /// Type -2 is the culture-aware `IndexOf` answer, 1 or 0 and never the
    /// position (15660). An all-ignorable pattern answers 1 for every
    /// source: the runtime's vacuous search answers 0, probed for a source
    /// of nothing but ignorables and for one with ignorables in front.
    #[test]
    fn type_minus_two_is_the_culture_search_answer() {
        assert_eq!(answer(iw_match_string(b"abc", b"b", -2)), 1);
        assert_eq!(answer(iw_match_string(b"abc", b"z", -2)), 0);
        let inside = format!("a{ZW}bc");
        assert_eq!(
            answer(iw_match_string(inside.as_bytes(), b"ab", -2)),
            1,
            "the ignorable inside the source does not break the search"
        );
        assert_eq!(answer(iw_match_string(ZW.as_bytes(), ZW.as_bytes(), -2)), 1);
        let leading = format!("{ZW}abc");
        assert_eq!(
            answer(iw_match_string(leading.as_bytes(), ZW.as_bytes(), -2)),
            1
        );
        assert_eq!(answer(iw_match_string(b"abc", ZW.as_bytes(), -2)), 1);
        // The rest of the search's shapes, every one a probe: an ignorable
        // in the pattern, an all-ignorable source against a real pattern, and
        // the decomposed comparison.
        let cases: Vec<(String, String, bool)> = vec![
            (format!("a{ZW}b"), "ab".into(), true),
            (ZW.into(), "abc".into(), false),
            ("abc".into(), format!("a{ZW}"), true),
            (format!("a{ZW}"), "a".into(), true),
            (format!("{ZW}a"), "a".into(), true),
            ("ab".into(), format!("a{ZW}"), true),
            (format!("{ED}X"), "e".into(), false),
            (E9.into(), ED.into(), true),
        ];
        for (source, pattern, expected) in cases {
            assert_eq!(
                answer(iw_match_string(source.as_bytes(), pattern.as_bytes(), -2)),
                i32::from(expected),
                "IndexOf({source:?}, {pattern:?})"
            );
        }
    }

    /// Types 0 and 1 are the culture-aware `StartsWith` and `EndsWith`
    /// (15662-15663), every answer a probe.
    #[test]
    fn type_zero_and_one_are_the_probe_tables() {
        let head: Vec<(String, String, bool)> = vec![
            ("abc".into(), "ab".into(), true),
            ("abc".into(), "bc".into(), false),
            ("ab".into(), "abc".into(), false),
            ("abc".into(), "abcd".into(), false),
            // The leading ignorable is skipped.
            (format!("{ZW}abc"), "ab".into(), true),
            // The target may not end inside the code point's decomposition.
            (format!("{E9}X"), "e".into(), false),
            (format!("{ED}X"), "e".into(), false),
            (ED.into(), "e".into(), false),
            (E9.into(), "e".into(), false),
            // A mark after the match rejects; an ignorable does not.
            (format!("{ED}{ZW}X"), "e".into(), false),
            (ED.into(), ED.into(), true),
            (E9.into(), E9.into(), true),
            (format!("{ED}X"), ED.into(), true),
            (format!("{E9}X"), E9.into(), true),
            (format!("ab{MK}c"), format!("ab{MK}"), true),
            (format!("ab{MK}c"), "abc".into(), false),
            // The ligature is not its letters, and the fold is case-bound.
            (format!("{LIG}x"), "fi".into(), false),
            ("aBc".into(), "ab".into(), false),
            ("abc".into(), "ABC".into(), false),
        ];
        for (source, pattern, expected) in head {
            assert_eq!(
                answer(iw_match_string(source.as_bytes(), pattern.as_bytes(), 0)),
                i32::from(expected),
                "StartsWith({source:?}, {pattern:?})"
            );
        }
        let tail: Vec<(String, String, bool)> = vec![
            ("xbc".into(), "bc".into(), true),
            ("xbc".into(), "ab".into(), false),
            ("X".into(), E9.into(), false),
            // The mark matches as itself, the base does not.
            (ED.into(), "e".into(), false),
            (ED.into(), MK.into(), true),
            (format!("X{E9}"), E9.into(), true),
            (format!("X{E9}"), MK.into(), true),
            (E9.into(), MK.into(), true),
            (format!("{ED}X"), "e".into(), false),
            // The trailing ignorable is skipped, the leading one never read.
            (format!("ab{ZW}"), "abc".into(), false),
            (format!("{ZW}abc"), "abc".into(), true),
            (format!("ab{ZW}c"), "bc".into(), true),
            (format!("ab{ZW}"), "ab".into(), true),
            (format!("ab{ZW}"), "b".into(), true),
            (format!("a{ZW}"), format!("a{ZW}"), true),
            (format!("{ZW}a"), format!("{ZW}a"), true),
            // The precomposed code point does not end with its base.
            (format!("{E9}{ZW}"), E9.into(), true),
            (format!("{E9}{ZW}"), "e".into(), false),
            // The cluster's parts.
            (format!("ab{MK}"), "ab".into(), false),
            (format!("ab{MK}"), MK.into(), true),
            (format!("a{MK}b"), "b".into(), true),
            (format!("a{MK}b"), format!("a{MK}"), false),
            (format!("e{MK}ab"), "ab".into(), true),
            (format!("e{MK}ab"), format!("e{MK}ab"), true),
            (format!("X{MK}ab"), format!("{MK}ab"), true),
            // The vacuous pattern.
            ("abc".into(), ZW.into(), true),
            (ZW.into(), ZW.into(), true),
            (ZW.into(), "a".into(), false),
            ("a".into(), ZW.into(), true),
        ];
        for (source, pattern, expected) in tail {
            assert_eq!(
                answer(iw_match_string(source.as_bytes(), pattern.as_bytes(), 1)),
                i32::from(expected),
                "EndsWith({source:?}, {pattern:?})"
            );
        }
    }

    /// Type 2 wraps the pattern in `^` and `$` and asks the first match's
    /// length (15664-15666), and the length is the only thing it asks: the
    /// wrap carries no grouping, so a top-level alternation lets the first
    /// match begin past unit 0. The zero-length shape the length check refuses
    /// is a subject whose last unit is a line terminator the `$` sits before:
    /// `^a*$` on `"\n"` matches with length 0 and the pin answers 0 there,
    /// probed.
    #[test]
    fn type_two_anchors_and_reads_the_first_length() {
        assert_eq!(answer(iw_match_string(b"abc", b"abc", 2)), 1);
        assert_eq!(
            answer(iw_match_string(b"aaa", b"a*", 2)),
            1,
            "the whole match"
        );
        assert_eq!(
            answer(iw_match_string(b"abc", b"b", 2)),
            0,
            "not anchored whole"
        );
        assert_eq!(answer(iw_match_string(b"a\n", b"a*", 2)), 1);
        assert_eq!(
            answer(iw_match_string(b"\n", b"a*", 2)),
            0,
            "the zero-length match the pin's Length check refuses"
        );
        // The wrap is not a group, so the alternation splits the whole pattern
        // and the later branch can supply the first match from anywhere:
        // `^x|y$` on `"ay"` matches `y` at unit 1 with length 1, and the pin
        // answers 1. A test on the match's index answers 0 here instead, which
        // is why `regex-calls.txt`'s `iw-regex-alt` records the shape.
        assert_eq!(
            answer(iw_match_string(b"ay", b"x|y", 2)),
            1,
            "the first match starts past unit 0 and only its length is read"
        );
        assert_eq!(
            answer(iw_match_string(b"a", b"x|y", 2)),
            0,
            "the same wrap on a subject neither branch reaches"
        );
        // The three alternation shapes where the first branch already matches
        // at unit 0, where an index test and a length test agree: the pin
        // answers 1 for each (probed).
        assert_eq!(answer(iw_match_string(b"b", b"a|b", 2)), 1);
        assert_eq!(answer(iw_match_string(b"abc", b"a|c", 2)), 1);
        assert_eq!(answer(iw_match_string(b"xy", b"x|y", 2)), 1);
        // A pattern that does not parse is not caught here either, and the
        // engine quotes the pattern it was given: the wrapped one (15665).
        let call = iw_match_string(b"abc", b"(a", 2);
        assert_eq!(
            die(call),
            "Invalid pattern '^(a$' at offset 4. Not enough )'s."
        );
    }

    /// Types 3 and 4 count every match (15667-15670), and the count is the
    /// answer itself. Type 3 escapes first, so a pattern that does not parse
    /// as it stands counts as its own literal and does not stop.
    #[test]
    fn types_three_and_four_count_the_matches() {
        assert_eq!(answer(iw_match_string(b"aaa", b"a", 4)), 3);
        assert_eq!(answer(iw_match_string(b"aaa", b"aa", 4)), 1, "no overlap");
        assert_eq!(
            answer(iw_match_string(b"bbb", b"a*", 4)),
            4,
            "the empty walk"
        );
        assert_eq!(answer(iw_match_string(b"abc", b"z", 4)), 0);
        assert_eq!(answer(iw_match_string(b"aaa", b"a", 3)), 3);
        assert_eq!(
            answer(iw_match_string(b"a.c xac", b"a.c", 3)),
            1,
            "the escaped literal"
        );
        assert_eq!(answer(iw_match_string(b"x*y", b"*y", 3)), 1);
        assert_eq!(
            answer(iw_match_string(b"abc", b"(a", 3)),
            0,
            "the escaped pattern is a literal and does not stop"
        );
    }

    /// Every type the switch does not name answers 0 (15672) — and the
    /// empty rule still precedes it.
    #[test]
    fn the_default_type_answers_zero() {
        for type_ in [-3, 5, 99, i32::MAX] {
            assert_eq!(answer(iw_match_string(b"abc", b"b", type_)), 0);
        }
        assert_eq!(
            answer(iw_match_string(b"", b"", -3)),
            1,
            "the empty rule first"
        );
    }

    /// The timeout shouts and answers 0 for every regex type (15649-15653),
    /// and a pattern that does not parse stops the script for type 4. Type
    /// 3 escapes the pattern first, so the literal cannot backtrack.
    #[test]
    fn the_regex_types_shout_and_stop_as_the_pin_does() {
        let run = "a".repeat(40);
        for type_ in [2, 4] {
            let call = iw_match_string(run.as_bytes(), b"(a+)+b", type_);
            assert_eq!(call.shout, Some(Shout::Timeout), "type {type_}");
            assert_eq!(answer(call), 0);
        }
        let call = iw_match_string(run.as_bytes(), b"(a+)+b", 3);
        assert_eq!(call.shout, None, "the escaped literal cannot backtrack");
        assert_eq!(answer(call), 0);
        let call = iw_match_string(b"abc", b"(a", 4);
        assert_eq!(
            die(call),
            "Invalid pattern '(a' at offset 2. Not enough )'s."
        );
    }

    /// Type 2 reads one match, so a pattern whose first match is quick and
    /// whose next search is not answers 1 with no shout. The wrap carries no
    /// grouping, so `^a|(b+)+c$` matches the `a` at unit 0 through the first
    /// branch and the nested quantifier is only reached by a search after it:
    /// the pin's `Match` answers Index 0 Length 1 in 2 ms where the walk to the
    /// end raises `RegexMatchTimeoutException` at 259 ms, measured on .NET
    /// 10.0.14 and 10.0.15 (docs/found/Q347.md). The same subject and pattern
    /// through type 4, where the pin really does walk, shouts and answers 0.
    #[test]
    fn type_two_reads_one_match_and_not_the_walk() {
        let subject = format!("a{}", "b".repeat(40));
        let call = iw_match_string(subject.as_bytes(), b"a|(b+)+c", 2);
        assert_eq!(call.shout, None, "the pin's one Match did not time out");
        assert_eq!(answer(call), 1, "the first branch's match");
        let walked = iw_match_string(subject.as_bytes(), b"a|(b+)+c", 4);
        assert_eq!(walked.shout, Some(Shout::Timeout), "type 4 walks");
        assert_eq!(answer(walked), 0);
    }

    // ── The walkers directly ──────────────────────────────────────────────

    /// The prefix walk's rules, one probe each: the vacuous target, the
    /// ignorables skipped on both sides, the decomposed comparison, the
    /// case- and tertiary-bound fold, the mid-decomposition rejection and
    /// the reject-after boundary.
    #[test]
    fn the_prefix_walk_answers_every_probe() {
        let cases: Vec<(String, String, bool)> = vec![
            (format!("{ZW}abc"), "ab".into(), true),
            (ZW.into(), ZW.into(), true),
            (format!("{ZW}{ZW}"), "a".into(), false),
            (format!("{ZW}abc"), ZW.into(), true),
            ("abc".into(), ZW.into(), true),
            (format!("{E9}X"), "e".into(), false),
            (format!("{ED}X"), "e".into(), false),
            (ED.into(), "e".into(), false),
            (E9.into(), "e".into(), false),
            (format!("{ED}{ZW}X"), "e".into(), false),
            (ED.into(), ED.into(), true),
            (E9.into(), E9.into(), true),
            (format!("{ED}X"), ED.into(), true),
            (format!("{E9}X"), E9.into(), true),
            (format!("ab{MK}c"), format!("ab{MK}"), true),
            (format!("ab{MK}c"), "abc".into(), false),
            (format!("{LIG}x"), "fi".into(), false),
            ("aBc".into(), "ab".into(), false),
            ("abc".into(), "ABC".into(), false),
            (format!("a{ZW}b"), "ab".into(), true),
            ("abc".into(), "ab".into(), true),
            ("abc".into(), "bc".into(), false),
            ("ab".into(), "abc".into(), false),
            ("abc".into(), "abcd".into(), false),
            ("".into(), "".into(), true),
            ("".into(), "a".into(), false),
        ];
        for (source, pattern, expected) in cases {
            assert_eq!(
                prefix(&source, &pattern),
                expected,
                "{source:?} starts with {pattern:?}"
            );
        }
    }

    /// The suffix walk's rules, one probe each — including the asymmetry
    /// with the prefix walk: a target that runs out with the code point's
    /// leading elements unconsumed still matches.
    #[test]
    fn the_suffix_walk_answers_every_probe() {
        let cases: Vec<(String, String, bool)> = vec![
            ("xbc".into(), "bc".into(), true),
            ("xbc".into(), "ab".into(), false),
            ("X".into(), E9.into(), false),
            (ED.into(), "e".into(), false),
            (ED.into(), MK.into(), true),
            (E9.into(), MK.into(), true),
            (format!("X{E9}"), MK.into(), true),
            (format!("X{E9}"), E9.into(), true),
            (format!("e{MK}ab"), "ab".into(), true),
            (format!("e{MK}ab"), format!("e{MK}ab"), true),
            (format!("ab{MK}"), "ab".into(), false),
            (format!("ab{MK}"), MK.into(), true),
            (format!("a{MK}b"), "b".into(), true),
            (format!("a{MK}b"), format!("a{MK}"), false),
            (format!("{MK}ab"), "ab".into(), true),
            (format!("X{MK}ab"), format!("{MK}ab"), true),
            (format!("{ZW}abc"), "abc".into(), true),
            (format!("ab{ZW}c"), "bc".into(), true),
            (format!("abc{ZW}"), "abc".into(), true),
            // The trailing ignorable is skipped, so the target still has to
            // end where the source's last real code point does.
            (format!("ab{ZW}"), "abc".into(), false),
            (format!("ab{ZW}"), "ab".into(), true),
            (format!("ab{ZW}"), "b".into(), true),
            (format!("a{ZW}"), format!("a{ZW}"), true),
            (format!("{ZW}a"), format!("{ZW}a"), true),
            (format!("{E9}{ZW}"), E9.into(), true),
            (format!("{E9}{ZW}"), "e".into(), false),
            (ZW.into(), ZW.into(), true),
            (ZW.into(), "a".into(), false),
            (format!("a{ZW}"), ZW.into(), true),
            (format!("{ZW}{E9}"), MK.into(), true),
            (format!("{E9}{ZW}"), MK.into(), true),
            ("abc".into(), ZW.into(), true),
            ("".into(), "".into(), true),
            ("".into(), "a".into(), false),
            ("a".into(), "ab".into(), false),
        ];
        for (source, pattern, expected) in cases {
            assert_eq!(
                suffix(&source, &pattern),
                expected,
                "{source:?} ends with {pattern:?}"
            );
        }
    }

    /// The work bound's protocol, the `culture_search` one: the scan stops
    /// past the cap and the caller reads `*steps` after it.
    #[test]
    fn the_walks_stop_past_the_cap() {
        let source_units = units(b"abcdef");
        let target = culture_target(&units(b"abcdef"));
        let mut steps = 0u64;
        let found = culture_starts_with(&source_units, &target, &mut steps, 3);
        assert!(!found);
        assert!(steps > 3, "the scan stopped past the cap at {steps}");
        let mut steps = 0u64;
        let found = culture_ends_with(&source_units, &target, &mut steps, 3);
        assert!(!found);
        assert!(steps > 3, "the scan stopped past the cap at {steps}");
        // An uncapped walk of the same inputs answers, and the steps stay
        // far below the bound the body carries.
        let mut steps = 0u64;
        assert!(culture_starts_with(
            &source_units,
            &target,
            &mut steps,
            u64::MAX
        ));
        assert!(steps <= MATCH_SEARCH_STEPS);
    }

    /// The work bound's own refusal (Q347): past the cap the call stops the
    /// script with the limit's text and the readout fires, which is what the
    /// `docs/LIMITS.md` row promises. The cap is a parameter of the walk the
    /// body calls, so this reaches the refusal the body reaches without a
    /// 67-million-step subject; the id and the text are the body's own, and the
    /// configured value the readout carries is the cap the walk ran under.
    #[test]
    fn the_work_bound_stops_the_call_and_reports_the_id() {
        let source = units(b"abcdef");
        let target = units(b"abcdef");
        let text = die(iw_culture_match_capped(&source, &target, 0, 3));
        let prefix = format!("the call was refused: {SCRIPT_MATCH_SEARCH_STEPS} observed ");
        assert!(text.starts_with(&prefix), "the refusal text is {text:?}");
        let observed: u64 = text[prefix.len()..]
            .parse()
            .expect("the observed steps are a number");
        assert!(
            observed > 3,
            "the bound reported {observed} past a cap of 3"
        );
        assert!(
            ferroan_diag::metrics().contains(SCRIPT_MATCH_SEARCH_STEPS),
            "the refusal left no readout"
        );
        // The same inputs under a cap they stay inside answer, so the refusal
        // above is the cap's and not the walk's.
        assert_eq!(
            answer(iw_culture_match_capped(&source, &target, 0, u64::MAX)),
            1
        );
    }

    /// The ceiling on [`culture_target`]'s build, measured through the port's
    /// own output and not read off the table (Q347, the self-review's finding).
    /// `the_widest_decomposition_bounds_the_target_build` in `dotnet_tables.rs`
    /// pins what the recorded table holds; this pins what the table makes. The
    /// ceiling is the figure both the `script.match-search-steps` row and
    /// [`iw_culture_match`]'s doc quote — at most four code points for each code
    /// point of a pattern, so a pattern at [`REGEX_INPUT_BYTES`] builds at most
    /// 2,097,152 of them, the 3.1% of [`MATCH_SEARCH_STEPS`] that doc names —
    /// and nothing else drove it through [`decompose`] or through the build, so
    /// a [`decompose`] that answered three code points for U+1F82 would have
    /// left every test here green while both documents quoted four. The four
    /// code points are the probe's answer for U+1F82, recorded in
    /// [found/Q347.md](../../../../docs/found/Q347.md): Greek small letter
    /// alpha with dasia and prosgegrammeni.
    #[test]
    fn the_ceiling_is_measured_through_the_build_and_not_off_the_table() {
        // The probe's answer, as a literal: no table entry and no maximum over
        // one is read here.
        let widest: [u32; 4] = [0x3B1, 0x313, 0x300, 0x345];

        // Through the function the build calls.
        let mut buf: Vec<u32> = Vec::new();
        decompose(0x1F82, &mut buf);
        assert_eq!(buf, widest, "decompose did not answer the probe's four");

        // Through the build itself. U+1F82 is outside the BMP, so it reaches
        // `culture_target` as a surrogate pair, and a completely ignorable code
        // point beside it is dropped without shortening the four.
        let target = culture_target(&units("\u{1F82}\u{200B}".as_bytes()));
        assert_eq!(
            target, widest,
            "the build did not lay out the four code points"
        );

        // The figure both documents quote, from the bound's own constants and
        // not from a second literal that could drift beside them.
        assert_eq!(REGEX_INPUT_BYTES, 524_288, "the row's figure moved");
        let ceiling = REGEX_INPUT_BYTES * 4;
        assert_eq!(ceiling, 2_097_152, "the build's ceiling moved");
        assert_eq!(
            ceiling * 32,
            MATCH_SEARCH_STEPS,
            "the ceiling is not the 3.1% of the steps cap the doc quotes"
        );
    }

    /// The input bound stops a call before it converts anything and reports the
    /// id and the byte count that crossed (`script.regex-bytes`, Q347). Every
    /// body checks every incoming string, so an over-cap pattern stops a call
    /// whose subject is three bytes and an over-cap replacement stops
    /// `osReplaceString` the same way. The stop is Ferroan's and not the
    /// engine's: `osRegexIsMatch`'s bare catch at 12424 swallows an engine
    /// failure, and this one is not an engine failure.
    #[test]
    fn the_input_bound_stops_the_call_before_it_converts() {
        // The figure is written as a literal and the constant pinned to it, so
        // a change to the constant cannot move the test's own inputs with it
        // and leave the test green: doubling `REGEX_INPUT_BYTES` would otherwise
        // double `over` with it and the bound would still fire.
        assert_eq!(REGEX_INPUT_BYTES, 524_288, "the row's figure moved");
        let over = vec![b'a'; 524_288 + 1];
        let at_cap = vec![b'a'; 524_288];
        let small = b"abc";
        let prefix = format!("the call was refused: {SCRIPT_REGEX_BYTES} observed ");
        let observed = over.len().to_string();

        // The subject, in each of the four bodies.
        for (name, call) in [
            ("osMatchString", os_match_string(&over, small, 0)),
            ("osRegexIsMatch", os_regex_is_match(&over, small)),
            (
                "osReplaceString",
                os_replace_string(&over, small, small, -1, 0),
            ),
            ("iwMatchString", iw_match_string(&over, small, 2)),
        ] {
            let text = die(call);
            assert!(
                text.starts_with(&prefix),
                "{name} on an over-cap subject answered {text:?}"
            );
            assert!(
                text.ends_with(&observed),
                "{name} answered {text:?}, not the {observed} bytes that crossed"
            );
        }

        // The pattern and the replacement, against strings inside the bound:
        // the check is per string, so the copy that string would have made is
        // the one refused, whatever the others hold.
        for (name, call) in [
            ("osMatchString", os_match_string(small, &over, 0)),
            ("osRegexIsMatch", os_regex_is_match(small, &over)),
            (
                "osReplaceString",
                os_replace_string(small, small, &over, -1, 0),
            ),
            ("iwMatchString", iw_match_string(small, &over, -2)),
        ] {
            let text = die(call);
            assert!(
                text.starts_with(&prefix),
                "{name} on an over-cap pattern answered {text:?}"
            );
        }

        // The readout is asserted here and not in
        // `the_engine_bound_stops_os_regex_is_match_with_its_own_id` below,
        // which records why it drops its own. That test's two ids are refused
        // inside `ferroan-regex` at sites other tests reach — `char_limit` for
        // the subject's, `lib.rs`'s pattern check for the pattern's — so a test
        // running in parallel can answer the `contains` there. This id has one
        // producer in the workspace, the `refuse` in `over_input_budget`, and
        // of the diagnostic catalog's 333 ids no other contains the string
        // `script.regex-bytes`, so the only way this readout goes empty is that
        // call going away. That is what the assertion catches, and it was
        // measured rather than argued: with the `refuse` deleted this test is
        // red alone, red in its own module with the other over-cap test
        // racing, and red in the whole library target (358 passed, 1 failed).
        assert!(
            ferroan_diag::metrics().contains(SCRIPT_REGEX_BYTES),
            "the refusal left no readout"
        );

        // A string at the cap is inside the bound, so the call runs on to the
        // engine, which refuses the subject with its own 65,536-unit cap. The
        // two refusals carry different ids, so this pair pins the bound's
        // figure and not merely that a long subject stops.
        let text = die(os_match_string(&at_cap, small, 0));
        assert!(
            !text.contains(SCRIPT_REGEX_BYTES),
            "a subject at the cap was refused by the input bound: {text:?}"
        );
        assert!(
            text.contains("regex.subject-chars"),
            "the engine's own subject cap did not answer: {text:?}"
        );
    }

    /// The engine's own bound stops `osRegexIsMatch` with its id and no shout,
    /// where the pin's bare catch at 12424 would swallow it (Q347, the
    /// self-review's finding). This is the one body of the four whose
    /// catch-all has to shout, so it carries a `MatchError::Limit` arm of its
    /// own to keep a Ferroan bound out of that catch, and no test reached it:
    /// every other case gives the call a short string, and the two over-cap
    /// cases above are refused by `first_over_budget` before the engine runs.
    /// Both caps are driven from inside the input bound — 65,537 ASCII bytes
    /// are 65,537 UTF-16 units, one past `regex.subject-chars` and far inside
    /// `script.regex-bytes`'s 524,288 — and a pattern that long is one past
    /// `regex.pattern-chars`, which `parse` checks before it reads a
    /// character. The ferroan-diag readout is not asserted: `metrics()` is
    /// process-global and other tests in this binary refuse the same ids, so a
    /// `contains` here could be satisfied by a refusal running in parallel,
    /// and the stop text already carries the id.
    #[test]
    fn the_engine_bound_stops_os_regex_is_match_with_its_own_id() {
        assert_eq!(REGEX_INPUT_BYTES, 524_288, "the row's figure moved");
        let over_engine = vec![b'a'; 65_537];
        let at_cap = vec![b'a'; 65_536];
        let small = b"abc";

        // The subject, one unit past the engine's cap and inside the bound.
        let call = os_regex_is_match(&over_engine, small);
        assert_eq!(
            call.shout, None,
            "the pin's catch shouted where Ferroan stops"
        );
        assert_eq!(
            die(call),
            "the call was refused: regex.subject-chars",
            "the subject cap did not answer with its own id"
        );

        // The pattern, which `prepare` parses before it copies the subject, so
        // this refusal is the pattern cap's and not the subject cap's.
        let call = os_regex_is_match(small, &over_engine);
        assert_eq!(
            call.shout, None,
            "the pin's catch shouted where Ferroan stops"
        );
        assert_eq!(
            die(call),
            "the call was refused: regex.pattern-chars",
            "the pattern cap did not answer with its own id"
        );

        // The control: a subject at the cap is inside it, so the call runs and
        // answers no match. Without this the two refusals above could be a
        // string that cannot match rather than the bounds'.
        let call = os_regex_is_match(&at_cap, small);
        assert_eq!(call.shout, None, "a subject at the cap shouted");
        assert_eq!(
            call.outcome,
            RegexOutcome::Int(0),
            "a subject at the cap did not answer"
        );
    }

    /// The input bound runs before the pin's outside-start early-out, and the
    /// two answer differently for an over-cap string with a start outside the
    /// subject (Q347, the self-review's finding). The pin checks the start at
    /// 12386 and 13114 and returns the empty list or the source there, before
    /// `ScriptRegex.Create(pattern)` at 12389 and 13115 ever sees the pattern;
    /// Ferroan refuses the incoming string first, because the clamp needs the
    /// subject's UTF-16 unit count and reading that count is the conversion the
    /// bound exists to prevent — the byte length is not the unit count, `units`
    /// reading three bytes for a surrogate and more for a non-ASCII character
    /// where the pin clamps on `src.Length`. So an over-cap subject or pattern
    /// with a start outside the string stops the script with the limit text here,
    /// where the pin answers the empty list (12386) or the source (13114) and
    /// never builds the pattern. The control is the same pair inside the bound,
    /// where the early-out still answers first: a bad pattern with an outside
    /// start does not stop the script, which is what the recording's `answers`
    /// section holds.
    #[test]
    fn the_bound_runs_before_the_pins_outside_start_early_out() {
        // The figure is a literal and the constant is pinned to it beside it in
        // the test above, so neither input can move with the bound.
        assert_eq!(REGEX_INPUT_BYTES, 524_288, "the row's figure moved");
        let over = vec![b'a'; 524_288 + 1];
        let small = b"abc";
        let bad = b"(a";
        let prefix = format!("the call was refused: {SCRIPT_REGEX_BYTES} observed ");
        let observed = over.len().to_string();

        // Every start below is outside the subject, which is the condition the
        // divergence needs: inside it the pin reaches `ScriptRegex.Create` and
        // answers with its own parse error, so both sides stop the script and the
        // pair says nothing about the order. The clamp is recomputed here rather
        // than assumed, so a start that stops being outside fails this test loudly
        // instead of quietly turning the loop into a second copy of the test above.
        let length = i64::try_from(units(&over).len()).unwrap_or(i64::MAX);
        assert_eq!(length, 524_289, "the subject's unit count moved");
        for start in [524_289, i32::MAX, i32::MIN, -1_000_000] {
            let at = if start < 0 {
                i64::from(start) + length
            } else {
                i64::from(start)
            };
            assert!(
                at < 0 || at >= length,
                "start {start} lands at {at} inside a {length}-unit subject, so the pin would not early-out"
            );
            let refused_text = die(os_match_string(&over, bad, start));
            assert!(
                refused_text.starts_with(&prefix) && refused_text.ends_with(&observed),
                "osMatchString at start {start} answered {refused_text:?}, not the bound"
            );
            let replaced = die(os_replace_string(&over, bad, small, -1, start));
            assert!(
                replaced.starts_with(&prefix) && replaced.ends_with(&observed),
                "osReplaceString at start {start} answered {replaced:?}, not the bound"
            );
        }

        // The pattern alone is enough: the check is per string, so the string
        // the call would have copied first is the one refused. The subject here
        // is three units, so start 99 is outside it and the pin's 12386 answers
        // the empty list where this answers the bound.
        let refused_text = die(os_match_string(small, &over, 99));
        assert!(
            refused_text.starts_with(&prefix) && refused_text.ends_with(&observed),
            "osMatchString on an over-cap pattern answered {refused_text:?}"
        );

        // The control, inside the bound: the early-out answers first and the
        // bad pattern is never built, so neither call stops the script.
        let call = os_match_string(small, bad, 99);
        let answered = list(call);
        assert!(answered.is_empty(), "the early-out answered {answered:?}");
        let replaced = os_replace_string(small, bad, small, -1, 99);
        assert_eq!(
            text(replaced),
            small.to_vec(),
            "the early-out answered a copy"
        );
    }

    // ── The text conversion ───────────────────────────────────────────────

    /// A byte the LSL boundary could not decode reads as one lone surrogate
    /// unit and becomes exactly one U+FFFD in the text the engine matches —
    /// the count the engine indexes by and the count `units` gave stay the
    /// same, which a lossy UTF-8 read would not (docs/found/Q347.md).
    #[test]
    fn a_lone_surrogate_reads_as_one_replacement_character() {
        // The three-byte form `strings::bytes` writes for a lone surrogate.
        let src = b"a\xED\xA0\x80b";
        assert_eq!(units(src), vec![0x61, 0xD800, 0x62]);
        let call = os_match_string(src, b"a.b", 0);
        let captured = list(call);
        assert_eq!(
            captured,
            vec![entry("a\u{FFFD}b"), index(0)],
            "one U+FFFD for the lone surrogate, not one per byte"
        );
    }
}

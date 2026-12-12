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
// Cite LSLSystemAPI.cs 1-7 and the 2015 notice at 9-37. The full Halcyon terms
// are in licenses/Halcyon.txt. NOTICE.md splits the two trees this file ports
// from: LSLSystemAPI.cs and PhloxEngine.cs carry that Halcyon BSD-3-Clause
// grant, and LSLList.cs and Encoding.cs are Apache-2.0 from HalcyonGrid/phlox,
// licenses/Phlox.txt.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs 12323-12327 (osFormatString),
//     15733-15766 (iwFormatString), 241-250 (ScriptSleep), 258-262 (ChatSleep),
//     269-273 (ScriptShoutError), 277-279 (the LSLError, NotImplemented and
//     Deprecated wrappers that call it), 658-662 (ShoutError), 16128-16129
//     (keys are strings in Phlox's lists)
//   Source/Phlox.ScriptEngine/PhloxEngine.cs 185 and 204 (ChatThrottle and
//     FormatStringThrottle, both `= true`) and 304 and 310, the two
//     GetBoolean reads in Initialise
//   Source/InWorldz.Phlox/Types/LSLList.cs 437-464 (GetLSLStringItem)
//   Source/InWorldz.Phlox/Util/Encoding.cs 120-165 (Fixed at 128, the three
//     six-digit texts at 151, 156 and 162-165)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The vector and rotation frames of osFormatString are the pinned OpenMetaverse
// `Vector3.ToString` / `Quaternion.ToString` (NuGet UtopiaSkye.OpenMetaverse
// 1.2.9, OpenMetaverse.Types.dll, the `<{0}, {1}, {2}>` and
// `<{0}, {1}, {2}, {3}>` templates), probed on .NET 10 under en-US; neither
// type is IFormattable or IConvertible, so string.Format ignores a specifier
// for them (docs/found/Q348.md carries the probe).
// This file was changed: it keeps the two call bodies, the replacement walk,
// the cut and the length bounds, the throttle sleeps and the shout text of
// those sources. The composite format itself is the ferroan-format crate
// (D131), the gate its own ossl_gate.rs, and the six-digit texts the json
// module's port of `Fixed`. Ferroan changes: Copyright (c) 2026 Ferroan
// contributors,
// SPDX-License-Identifier: MIT

//! The two format-string functions of P4.F1.13b (Q348): `osFormatString` and
//! `iwFormatString`.
//!
//! [`os_format_string`] is the pin's one-line body (`LSLSystemAPI.cs`
//! 12324-12327): the OSSL gate's caller runs the gate (this file does not),
//! then `string.Format(str, strings.Members.ToArray())` with no catch — a bad
//! format, or an index past the argument list, throws the pin's
//! `FormatException` and the script dies. The rendering is the
//! [ferroan-format](../../ferroan_format/index.html) composite port under
//! en-US, the culture the region runs: a float element uses the .NET text
//! (`Value::Single`'s default and the standard and custom specifiers), not the
//! six LSL digits; a string ignores its specifier; a vector or a rotation is
//! the object the pin's list holds, rendered by its own `ToString` frame with
//! the specifier ignored, because neither OpenMetaverse type is `IFormattable`
//! or `IConvertible`.
//!
//! [`iw_format_string_with`] is the pin's replacement walk (15733-15766),
//! which does not call `string.Format`: for each index `i` it replaces every
//! `{i}` in the format with the value's `GetLSLStringItem` text (`LSLList.cs`
//! 437-464: a string as it is, a float and a vector or rotation component at
//! six fractional digits, an integer in its digits), cutting a value longer
//! than 1024 UTF-16 code units to 1023, and breaks the moment `{i}` is
//! missing. A result past 32768 UTF-16 code units shouts the pin's
//! `LSL Runtime Error: Return value from iwFormatString is greater than 64kb`
//! through [`IW_FORMAT_OVER_LIMIT_SHOUT`], answers `""`, and returns before
//! the throttle sleep of that iteration. With `FormatStringThrottle` on (the
//! pin's default, `PhloxEngine.cs` 310) and the clock moved during a
//! replacement that stays under the limit, the call writes the pin's
//! `ScriptSleep(100)`; the over-limit path's `ChatSleep` (15 ms, under
//! `ChatThrottle`) replaces any 100 ms already written, as a later
//! `ScriptSleep` overwrites `NextWakeup` (`LSLSystemAPI.cs` 248-249). The
//! outcome carries the last sleep the call wrote, not a sum: the pin's
//! `NextWakeup` keeps only the latest.
//!
//! # Bounds
//!
//! The member list and the format text cross the shim's boundary charged
//! against `script.format-bytes` before either is copied (docs/LIMITS.md),
//! so the walk's input is at most that budget. `osFormatString`'s format and
//! result carry the ferroan-format crate's own bounds as well
//! (`format.chars`, `format.precision`, `format.output-chars`); the
//! replacement walk carries none of them, so its own sizes are the pin's.
//!
//! A cut value is at most 1023 units, and the 32768-unit bound holds
//! *before* each pass rather than only after it: [`replace_passes_the_bound`]
//! estimates the length `Replace` would leave and the walk takes the
//! over-limit path when that estimate is past the bound. The order matters
//! because `Replace` substitutes every occurrence in one pass, so one pass
//! over a format of `{i}` repeats leaves the string 341 times its own
//! length — a check placed after the pass bounds the result the pin returns
//! and nothing at all about what the pass allocated to build it
//! (docs/found/Q348.md measures both sides). The walk's own peak is therefore
//! the charged format text plus the bound: a pass runs only when the result it
//! would leave fits the bound, so the walk never builds the string the bound
//! discards.
//!
//! # Divergences
//!
//! The pin's cut counts UTF-16 code units, and a cut at unit 1023 can land
//! inside a surrogate pair; .NET keeps the orphan unit, and the VM's
//! UTF-8 encoding of the result writes it as U+FFFD. This port cuts at the
//! same unit count and writes the orphan as U+FFFD at the boundary, so the
//! bytes a script sees agree (the same reading Q362 records for the parse
//! walk; docs/found/Q348.md carries the recorded case). The walk's
//! `Contains` and `Replace` are the pin's ordinal string searches; the
//! patterns are the ASCII `{i}`, whose byte matches in UTF-8 are exactly its
//! code-unit matches, and the replaced texts carry no pattern the search
//! could re-read.
//!
//! The recording is `fixtures/script-oracle/formatstrings.txt`, written by
//! `tools/script-oracle` on the real Phlox engine at the pin
//! (`cargo xtask script-oracle generate`), and the replays in
//! `tests/format_strings.rs` compare every section against it.

use std::sync::OnceLock;
use std::time::Instant;

use ferroan_format::{self as format_crate, Value};

use super::LslValue;
use crate::json::fixed_six;

/// The shout the pin's over-limit path makes, composed the way the pin
/// composes it: `LSLError` wraps its text in `LSL Runtime Error: ` (277),
/// `ScriptShoutError` hands it to `ShoutError`, which prefixes `Script error: `
/// (658-662) and speaks it on DEBUG_CHANNEL, then `ChatSleep` writes the
/// 15 ms. The binding sends this text through the environment's own say.
pub const IW_FORMAT_OVER_LIMIT_SHOUT: &str =
    "Script error: LSL Runtime Error: Return value from iwFormatString is greater than 64kb";

/// The pin's per-call sleep bounds, in milliseconds: the throttle's 100
/// (`LSLSystemAPI.cs` 15761) and the chat pause the over-limit shout takes
/// (258-262).
pub const THROTTLE_SLEEP_MS: u32 = 100;
pub const CHAT_SLEEP_MS: u32 = 15;

/// The value cut bound: a value longer than this many UTF-16 code units is
/// cut to one less (`LSLSystemAPI.cs` 15744), and the result bound is the
/// 32768 units of 15751.
const VALUE_CUT_UNITS: usize = 1024;
const VALUE_CUT_TO: usize = 1023;
const RESULT_LIMIT_UNITS: usize = 32_768;

/// What one [`iw_format_string_with`] call produced.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IwFormatOutcome {
    /// The final format text: the replaced format, or `""` when the
    /// over-limit path answered `String.Empty` (15754).
    pub result: String,
    /// Whether the over-limit path ran: the binding shouts
    /// [`IW_FORMAT_OVER_LIMIT_SHOUT`] on DEBUG_CHANNEL.
    pub over_limit: bool,
    /// The last `ScriptSleep` the call wrote, in milliseconds: the
    /// throttle's 100 when the clock moved during a replacement under the
    /// limit, or the chat pause's 15 after the over-limit shout. The pin's
    /// `NextWakeup` keeps only the latest, so this is the last sleep, not a
    /// sum; `None` is no sleep.
    pub last_sleep_ms: Option<u32>,
}

/// `osFormatString` (12324-12327): the composite format under en-US over the
/// pin's member list.
///
/// The members are the LSL list's elements as Phlox stores them
/// ([`LslValue`]): a string (a key included — Phlox's lists hold keys as
/// strings, 16128-16129) passes through and ignores its specifier; an
/// integer and a float take the standard and custom specifiers of the
/// format port; a vector and a rotation take their OpenMetaverse `ToString`
/// frame with the specifier ignored, rendered by the same composite format
/// the pinned `Vector3.ToString` runs (`<{0}, {1}, {2}>` over the components'
/// default text).
///
/// # Errors
///
/// [`FormatError::Invalid`] and [`FormatError::ArgIndex`] carry the pin's
/// `FormatException.Message` verbatim — the text the kill shout reads — and
/// [`FormatError::Limit`] a Ferroan bound the pin does not have. A null
/// format cannot reach this entry: an LSL string is never null.
pub fn os_format_string(
    format: &str,
    members: &[LslValue],
) -> Result<String, format_crate::FormatError> {
    let values: Vec<Value> = members
        .iter()
        .map(member_value)
        .collect::<Result<Vec<Value>, format_crate::FormatError>>()?;
    let parsed = format_crate::accept(Some(format), values.len())?;
    format_crate::render(&parsed, &values)
}

/// One list member as the argument `string.Format` sees it.
fn member_value(member: &LslValue) -> Result<Value, format_crate::FormatError> {
    match member {
        LslValue::Str(text) => Ok(Value::Text(text.clone())),
        LslValue::Int(value) => Ok(Value::Integer(*value)),
        LslValue::Float(value) => Ok(Value::Single(*value)),
        LslValue::Vector(components) => {
            let frame = format_crate::parse(Some("<{0}, {1}, {2}>"))
                .map_err(|_error| format_crate::FormatError::Internal)?;
            let args = [
                Value::Single(components[0]),
                Value::Single(components[1]),
                Value::Single(components[2]),
            ];
            Ok(Value::Text(format_crate::render(&frame, &args)?))
        }
        LslValue::Rotation(components) => {
            let frame = format_crate::parse(Some("<{0}, {1}, {2}, {3}>"))
                .map_err(|_error| format_crate::FormatError::Internal)?;
            let args = [
                Value::Single(components[0]),
                Value::Single(components[1]),
                Value::Single(components[2]),
                Value::Single(components[3]),
            ];
            Ok(Value::Text(format_crate::render(&frame, &args)?))
        }
    }
}

/// The replacement walk with an injected clock, so a comparison can pin the
/// throttle's two states the way the recording injects the engine clock
/// (`Clock.SetSourceForTesting`): `now_ms` answers the pin's `Clock.Now`,
/// milliseconds on one basis, and the throttle sleeps exactly when a
/// replacement moved it.
#[must_use]
pub fn iw_format_string_with(
    format: &str,
    values: &[LslValue],
    now_ms: &dyn Fn() -> u64,
    format_string_throttle: bool,
    chat_throttle: bool,
) -> IwFormatOutcome {
    // `if (String.IsNullOrEmpty(str)) return str;` (15735): a null or empty
    // format returns as it is, with no sleep and no clock read.
    if format.is_empty() {
        return IwFormatOutcome {
            result: String::new(),
            over_limit: false,
            last_sleep_ms: None,
        };
    }
    // `bool throttle = m_ScriptEngine != null && m_ScriptEngine.FormatStringThrottle;`
    // (15738): the engine is always present in a run.
    let throttle = format_string_throttle;
    let mut time1 = if throttle { now_ms() } else { 0 };
    let mut work = String::with_capacity(format.len());
    work.push_str(format);
    let mut last_sleep_ms = None;
    let mut over_limit = false;
    for (index, entry) in values.iter().enumerate() {
        let pattern = format!("{{{index}}}");
        // `values.GetLSLStringItem(i)` (15743) then the cut (15744).
        let mut value = lsl_string_item(entry);
        if utf16_len(&value) > VALUE_CUT_UNITS {
            value = cut_units(&value, VALUE_CUT_TO);
        }
        if !work.contains(&pattern) {
            // The loop breaks only when that `{i}` is missing (15750).
            break;
        }
        // An empty value leaves `{i}` in place (15747-15748); the walk
        // goes on either way.
        if !value.is_empty() {
            if replace_passes_the_bound(&work, &pattern, &value) {
                // This one pass would leave the result past the bound, so
                // 15751-15754 is the outcome and the walk reaches it without
                // allocating the string that outcome discards: `Replace`
                // substitutes every occurrence in a single pass, and one
                // pass over a format of `{i}` repeats leaves the string 341
                // times its own length (docs/found/Q348.md measures both
                // sides of that). The estimate is the walk's own arithmetic
                // in the units 15751 counts, and it is exact — a test reads
                // its verdict against the length a real replacement leaves.
                over_limit = true;
                break;
            }
            work = work.replace(&pattern, &value);
        }
        if utf16_len(&work) > RESULT_LIMIT_UNITS {
            // The pin's own check, reached when the value was empty and no
            // pass ran (15751).
            over_limit = true;
            break;
        }
        if throttle {
            let time2 = now_ms();
            if time2 > time1 {
                last_sleep_ms = Some(THROTTLE_SLEEP_MS);
                time1 = time2;
            }
        }
    }
    if over_limit {
        // LSLError (15753) and `String.Empty` (15754): the return happens
        // before the throttle sleep of that iteration. The ChatSleep
        // (258-262, 269-272) writes its 15 ms under ChatThrottle and does
        // nothing without it: with the switch on, the 15 is the last
        // ScriptSleep and replaces any 100 ms already written (a later
        // ScriptSleep overwrites `NextWakeup`); with it off, the walk's last
        // sleep stands as the throttle wrote it.
        return IwFormatOutcome {
            result: String::new(),
            over_limit: true,
            last_sleep_ms: if chat_throttle {
                Some(CHAT_SLEEP_MS)
            } else {
                last_sleep_ms
            },
        };
    }
    IwFormatOutcome {
        result: work,
        over_limit: false,
        last_sleep_ms,
    }
}

/// Whether `work.replace(pattern, value)` would leave the string past the
/// pin's bound, so the walk takes the over-limit path (15751-15754) before
/// the pass allocates the string that path discards.
///
/// `Replace` substitutes every non-overlapping occurrence in one pass, so
/// the length it leaves is the old one less the pattern's units for each
/// occurrence plus the value's — the walk's own arithmetic, in the UTF-16
/// code units 15751 counts. Two properties make that count exact: the
/// occurrences cannot overlap, since a `{i}` pattern starts with `{` and
/// ends with `}` so no suffix of one is a prefix of another; and the count
/// `matches` takes is the count `replace` substitutes, both being
/// non-overlapping left-to-right scans of the same text.
///
/// Every step saturates or is checked, so an estimate too large for a
/// `usize` reads as past the bound rather than wrapping, and no profile of
/// the build — including release under `-C overflow-checks=on` — can turn a
/// large input into a panic here.
fn replace_passes_the_bound(work: &str, pattern: &str, value: &str) -> bool {
    let occurrences = work.matches(pattern).count();
    if occurrences == 0 {
        // Nothing to substitute, so the pass leaves `work` as it is.
        return false;
    }
    let kept = utf16_len(work).saturating_sub(occurrences.saturating_mul(utf16_len(pattern)));
    let added = occurrences.saturating_mul(utf16_len(value));
    match kept.checked_add(added) {
        Some(units) => units > RESULT_LIMIT_UNITS,
        // More units than a `usize` holds: past the bound by any reading.
        None => true,
    }
}

/// `LSLList.GetLSLStringItem` (437-464): the member's text the way the list
/// reads it — a string as it is, a float at six fractional digits, a vector
/// and a rotation in their six-digit frames, and anything else in its
/// `ToString` (an integer's digits; a key never reaches here as a key, Phlox's
/// lists hold keys as strings). The engine's boundary hands the LSL null
/// element across as the empty text; an LSL script cannot build one.
fn lsl_string_item(value: &LslValue) -> String {
    match value {
        LslValue::Str(text) => text.clone(),
        LslValue::Int(integer) => integer.to_string(),
        LslValue::Float(float) => fixed_six(*float),
        LslValue::Vector(components) => format!(
            "<{}, {}, {}>",
            fixed_six(components[0]),
            fixed_six(components[1]),
            fixed_six(components[2])
        ),
        LslValue::Rotation(components) => format!(
            "<{}, {}, {}, {}>",
            fixed_six(components[0]),
            fixed_six(components[1]),
            fixed_six(components[2]),
            fixed_six(components[3])
        ),
    }
}

/// The UTF-16 code-unit count of `text`, the count .NET's `String.Length`
/// reports and the two bounds (15744, 15751) read.
fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// `text.Substring(0, units)`: the first `units` UTF-16 code units as a
/// Rust string. A cut that lands inside a surrogate pair leaves the orphan
/// half, which .NET keeps and the VM's UTF-8 encoding writes as U+FFFD; the
/// port writes U+FFFD at the same place, so the bytes agree (the module doc's
/// divergence note).
fn cut_units(text: &str, units: usize) -> String {
    let mut out = String::with_capacity(text.len());
    let mut taken = 0;
    let mut units_iter = text.encode_utf16().peekable();
    while taken < units {
        let Some(unit) = units_iter.next() else { break };
        if (0xD800..=0xDBFF).contains(&unit) {
            if taken + 2 > units {
                // The cut falls inside the pair: `Substring(0, units)` keeps
                // the orphan high half, and the VM's UTF-8 encoding of the
                // result writes it as U+FFFD — the byte this port writes at
                // the same place (the module doc's divergence note).
                out.push('\u{FFFD}');
                taken += 1;
            } else {
                // The pair fits inside the cut: take its low half with it,
                // and only when it is one — a unit that is not a low half
                // stays for its own iteration.
                let low = match units_iter.peek() {
                    Some(&next) if (0xDC00..=0xDFFF).contains(&next) => units_iter.next(),
                    _ => None,
                };
                match low {
                    Some(low) => {
                        out.push(
                            char::from_u32(
                                0x10000
                                    + ((u32::from(unit) - 0xD800) << 10)
                                    + (u32::from(low) - 0xDC00),
                            )
                            .unwrap_or('\u{FFFD}'),
                        );
                        taken += 2;
                    }
                    None => {
                        // A lone high half at the end of the text — a valid
                        // Rust string cannot hold one; the defensive reading
                        // is the crossing's.
                        out.push('\u{FFFD}');
                        taken += 1;
                    }
                }
            }
        } else {
            out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'));
            taken += 1;
        }
    }
    out
}

/// The boundary's stop for text the engine should not hand out: bytes that
/// are neither valid UTF-8 nor the surrogate three-byte encodings the
/// engine's string conversions produce. The pin never sees those — its side
/// holds UTF-16 throughout — so this is a Ferroan refusal, reported like
/// [`crate::json::TranscodeError`]'s but with this row's own text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FormatTranscodeError;

impl std::fmt::Display for FormatTranscodeError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Cannot transcode the script's text to UTF-8.")
    }
}

/// Transcode a script-supplied text at the boundary for the two format
/// bodies.
///
/// Valid UTF-8 passes through borrowed. The engine's string conversions
/// produce exactly one invalid form — UTF-16 code units encoded as the
/// surrogate three-byte sequences (the Q361 probe: `llGetSubString(llChar(128512), 0, 0)`
/// is a lone high surrogate) — and the pin's side holds those units as units:
/// `string.Format` and the replacement walk read them, and the VM's UTF-8
/// crossing of the answer writes a lone unit as U+FFFD. This decodes the
/// units back — a pair becomes the character it names, a lone unit becomes
/// U+FFFD at the same place the crossing puts it, and the code-unit count
/// stays the count the pin's bounds read — and any other invalid byte is
/// [`FormatTranscodeError`], the JSON boundary's safe reading for a string
/// the engine should not hand out.
pub(crate) fn transcode_text(
    text: &[u8],
) -> Result<std::borrow::Cow<'_, str>, FormatTranscodeError> {
    if let Ok(valid) = std::str::from_utf8(text) {
        return Ok(std::borrow::Cow::Borrowed(valid));
    }
    let mut units: Vec<u16> = Vec::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        let (width, surrogate) =
            crate::json::sequence_at(text, index).map_err(|_| FormatTranscodeError)?;
        match surrogate {
            Some(unit) => units.push(unit),
            None => {
                let slice = text.get(index..index + width).ok_or(FormatTranscodeError)?;
                let chunk = std::str::from_utf8(slice).map_err(|_| FormatTranscodeError)?;
                let mut buffer = [0u16; 2];
                for ch in chunk.chars() {
                    for unit in ch.encode_utf16(&mut buffer) {
                        units.push(*unit);
                    }
                }
            }
        }
        index += width;
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = units.into_iter().peekable();
    while let Some(unit) = rest.next() {
        if (0xD800..=0xDBFF).contains(&unit) {
            // Only a following low surrogate joins the pair, and the peek
            // takes it only when it is one: the lone high unit answers
            // U+FFFD where the crossing puts it, and the unit after it stays
            // its own — an ordinary character stays a character, and another
            // lone half answers its own U+FFFD.
            let low = match rest.peek() {
                Some(&next) if (0xDC00..=0xDFFF).contains(&next) => rest.next(),
                _ => None,
            };
            match low {
                Some(low) => {
                    let point =
                        0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                    out.push(char::from_u32(point).unwrap_or('\u{FFFD}'));
                }
                None => out.push('\u{FFFD}'),
            }
        } else {
            out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'));
        }
    }
    Ok(std::borrow::Cow::Owned(out))
}

/// The real clock: milliseconds on one monotonic basis, the resolution the
/// pin's `Clock.Now` has (`Environment.TickCount64`), so two reads inside one
/// millisecond answer equal and the throttle stays still exactly where the
/// pin stays still. The executor's binding passes this to
/// [`iw_format_string_with`] unless its thread installed a test clock; a
/// comparison injects its own clock the way the recording injects the
/// engine's, so the port itself needs no test mode.
pub(crate) fn engine_now_ms() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    let epoch = EPOCH.get_or_init(Instant::now);
    u64::try_from(epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frozen() -> u64 {
        1_000_000
    }

    #[test]
    fn the_walk_replaces_and_breaks_as_the_pin_writes() {
        let a = LslValue::Str("a".to_owned());
        let b = LslValue::Str("b".to_owned());
        let empty = LslValue::Str(String::new());
        // Every {i} of every value, in order.
        assert_eq!(
            iw_format_string_with("{0}|{1}", &[a.clone(), b.clone()], &frozen, true, true).result,
            "a|b"
        );
        // Replace runs over every occurrence.
        assert_eq!(
            iw_format_string_with("{0}-{0}", std::slice::from_ref(&a), &frozen, true, true).result,
            "a-a"
        );
        // An empty value leaves {i} in place (15747-15748).
        assert_eq!(
            iw_format_string_with("{0}|{1}", &[empty, b.clone()], &frozen, true, true).result,
            "{0}|b"
        );
        // The loop breaks only when that {i} is missing (15750): the first
        // missing index ends the walk and the format returns as it is.
        assert_eq!(
            iw_format_string_with("{1}", std::slice::from_ref(&a), &frozen, true, true).result,
            "{1}"
        );
        // The break stops the walk even when a later index would still find
        // its hole: `{1}` is missing, `{2}` and `{4}` are not, and the walk
        // ends at the first — the holes past it stay in the answer.
        let c = LslValue::Str("c".to_owned());
        assert_eq!(
            iw_format_string_with(
                "{0}{2}{4}",
                &[a.clone(), b.clone(), c.clone()],
                &frozen,
                true,
                true
            )
            .result,
            "a{2}{4}"
        );
        // Values past the last hole are walked but find nothing to replace.
        assert_eq!(
            iw_format_string_with("{0}", &[a.clone(), b.clone()], &frozen, true, true).result,
            "a"
        );
        // A missing {0} breaks before the first replacement.
        assert_eq!(
            iw_format_string_with("text", std::slice::from_ref(&a), &frozen, true, true).result,
            "text"
        );
        // A null or empty format returns as it is, with no sleep (15735).
        assert_eq!(
            iw_format_string_with("", std::slice::from_ref(&a), &frozen, true, true).result,
            ""
        );
        // An empty value list walks zero times.
        assert_eq!(
            iw_format_string_with("{0}", &[], &frozen, true, true).result,
            "{0}"
        );
    }

    #[test]
    fn the_item_text_is_the_lsl_six_digit_form() {
        // GetLSLStringItem: a float at six fractional digits, a vector and a
        // rotation in their six-digit frames, an integer in its digits.
        let cases: Vec<(LslValue, &str)> = vec![
            (LslValue::Float(2.5), "2.500000"),
            (LslValue::Float(1.0 / 3.0), "0.333333"),
            (LslValue::Float(-0.0), "0.000000"),
            (LslValue::Int(-42), "-42"),
            (
                LslValue::Vector([1.5, -2.25, 3.0]),
                "<1.500000, -2.250000, 3.000000>",
            ),
            (
                LslValue::Rotation([0.0, 0.0, 0.0, 1.0]),
                "<0.000000, 0.000000, 0.000000, 1.000000>",
            ),
        ];
        for (value, want) in cases {
            assert_eq!(
                iw_format_string_with("{0}", &[value], &frozen, true, true).result,
                want
            );
        }
    }

    #[test]
    fn the_cut_counts_units_and_keeps_pairs() {
        // 1025 ASCII units cut to 1023 (15744).
        let long = "a".repeat(1025);
        let outcome = iw_format_string_with("{0}", &[LslValue::Str(long)], &frozen, true, true);
        assert_eq!(utf16_len(&outcome.result), 1023);
        // 1024 units are not cut: the bound is longer than.
        let at = "a".repeat(1024);
        let outcome = iw_format_string_with("{0}", &[LslValue::Str(at)], &frozen, true, true);
        assert_eq!(utf16_len(&outcome.result), 1024);
        // A pair straddling unit 1023 leaves the orphan, which reads back as
        // U+FFFD the way the VM's UTF-8 encoding of the pin's string does:
        // 1022 units of text, the pair's high half at unit 1022 (0-based),
        // one more unit past the cut.
        let mut astral = "a".repeat(1022);
        astral.push('\u{1F980}');
        astral.push('x');
        assert_eq!(utf16_len(&astral), 1025);
        let outcome = iw_format_string_with("{0}", &[LslValue::Str(astral)], &frozen, true, true);
        assert_eq!(utf16_len(&outcome.result), 1023);
        assert!(outcome.result.ends_with('\u{FFFD}'));
        // A pair ending before the cut stays whole: the cut keeps the pair
        // and one unit past it, and a split would have written U+FFFD in
        // the pair's place.
        let mut early = "a".repeat(1020);
        early.push('\u{1F980}');
        early.push_str(&"z".repeat(3));
        let outcome = iw_format_string_with("{0}", &[LslValue::Str(early)], &frozen, true, true);
        let mut want = "a".repeat(1020);
        want.push('\u{1F980}');
        want.push('z');
        assert_eq!(outcome.result, want);
    }

    #[test]
    fn the_over_limit_path_shouts_and_answers_empty() {
        // 33 values of 1023 units behind 33 holes: the 33rd replacement
        // passes 32768 units (15751-15754).
        let value = LslValue::Str("a".repeat(1023));
        let values: Vec<LslValue> = (0..33).map(|_| value.clone()).collect();
        let format: String = (0..33).map(|i| format!("{{{i}}}")).collect();
        let outcome = iw_format_string_with(&format, &values, &frozen, true, false);
        assert!(outcome.over_limit);
        assert_eq!(outcome.result, "");
        // The chat throttle off: the shout takes no sleep (ChatSleep is the
        // throttle's own), so no sleep is written at all.
        assert_eq!(outcome.last_sleep_ms, None);
        // The chat throttle on: the 15 ms replaces any 100 ms already
        // written — the last sleep, not a sum.
        let outcome = iw_format_string_with(&format, &values, &frozen, true, true);
        assert_eq!(outcome.last_sleep_ms, Some(CHAT_SLEEP_MS));
        // The over-limit path with the clock moving: the 32 earlier
        // iterations already wrote the throttle's 100 ms, and the return
        // beats the last iteration's own throttle block. With the chat
        // throttle on the 15 replaces the 100; with it off the ChatSleep
        // does nothing and does not cancel what the walk wrote — the 100
        // stands (258-262 write `NextWakeup`; nothing clears it).
        let ticks = std::sync::atomic::AtomicU64::new(0);
        let advancing = || 3_000_000 + ticks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let outcome = iw_format_string_with(&format, &values, &advancing, true, true);
        assert!(outcome.over_limit);
        assert_eq!(outcome.last_sleep_ms, Some(CHAT_SLEEP_MS));
        let outcome = iw_format_string_with(&format, &values, &advancing, true, false);
        assert!(outcome.over_limit);
        assert_eq!(outcome.last_sleep_ms, Some(THROTTLE_SLEEP_MS));
        // 32 values stay under the bound: 32736 units, no shout.
        let values32: Vec<LslValue> = (0..32).map(|_| value.clone()).collect();
        let format32: String = (0..32).map(|i| format!("{{{i}}}")).collect();
        let outcome = iw_format_string_with(&format32, &values32, &frozen, true, false);
        assert!(!outcome.over_limit);
        assert_eq!(utf16_len(&outcome.result), 32_736);
        // The check reads units, not bytes: a result of astral characters
        // past 32768 units trips at fewer code points.
        let mut astral = String::new();
        while utf16_len(&astral) <= RESULT_LIMIT_UNITS {
            astral.push('\u{1F980}');
        }
        // One hole and one value: the value is cut to 1023 units first, so
        // the format itself carries the bulk — the walk breaks when the hole
        // is missing, and the check never runs on an unbroken walk.
        let outcome = iw_format_string_with(&astral, &[], &frozen, true, false);
        assert!(!outcome.over_limit);
        assert_eq!(utf16_len(&outcome.result), utf16_len(&astral));
    }

    #[test]
    fn one_pass_of_repeats_cannot_allocate_past_the_bound() {
        // A format of `{0}` repeats is 341 times longer after one pass than
        // before it — 3 units in, 1023 out, every occurrence at once — so
        // the bound has to hold before the pass, not after it. Both sizes
        // below are reachable from outside: the first is what a script under
        // the engine's 128 KiB memory budget can hold, the second what
        // `script.format-bytes` charges for (docs/found/Q348.md measures the
        // allocation each costs, and `tests/format_bound.rs` reads the peak).
        let value = LslValue::Str("a".repeat(1023));
        for reps in [43_000usize, 349_000] {
            let format = "{0}".repeat(reps);
            let outcome =
                iw_format_string_with(&format, std::slice::from_ref(&value), &frozen, true, false);
            assert!(
                outcome.over_limit,
                "{reps} repeats of one hole took the result path"
            );
            assert_eq!(outcome.result, "");
            // The chat throttle off: the shout takes no sleep, so the walk
            // wrote none before the bound stopped it.
            assert_eq!(outcome.last_sleep_ms, None);
        }
        // The control: the same value behind 32 holes stays under the bound
        // (32736 units) and is answered, so the estimate is not simply always
        // past it and a guard that fired on every input would fail here.
        let format = "{0}".repeat(32);
        let outcome = iw_format_string_with(&format, &[value], &frozen, true, false);
        assert!(!outcome.over_limit);
        assert_eq!(utf16_len(&outcome.result), 32_736);
    }

    #[test]
    fn the_estimate_reads_the_length_the_replacement_really_leaves() {
        // The guard decides from an estimate and the pin decides from the
        // string it built, so the two must never disagree: a shape below
        // that they split on is a bound the walk enforces on one reading and
        // allocates on the other. Each case is a way the estimate could be
        // wrong — the count of occurrences, bytes read for units, a
        // multi-digit index, a pattern mid-text, a value that is itself the
        // pattern, an absent pattern, an empty value.
        let astral = "\u{1F980}";
        let cases: Vec<(String, String, String)> = vec![
            // Exactly at the bound: 32768 units is not past it (15751 tests
            // `> 32768`), and one unit more is.
            ("{0}".repeat(32), "{0}".to_owned(), "a".repeat(1024)),
            ("{0}".repeat(32), "{0}".to_owned(), "a".repeat(1025)),
            // Astral characters: 16384 of them are 32768 units and 65536
            // bytes, so a guard counting bytes reads this one as past the
            // bound and a guard counting units does not.
            ("{0}".repeat(16_384), "{0}".to_owned(), astral.to_owned()),
            ("{0}".repeat(16_385), "{0}".to_owned(), astral.to_owned()),
            // A two-digit index: `{10}` is four units, not three.
            ("{10}".repeat(8_192), "{10}".to_owned(), "a".repeat(3)),
            ("{10}".repeat(10_923), "{10}".to_owned(), "a".repeat(3)),
            // The pattern mid-text, both sides of the bound.
            (
                "x".repeat(31_742) + "{0}",
                "{0}".to_owned(),
                "a".repeat(1023),
            ),
            (
                "x".repeat(32_000) + "{0}" + &"y".repeat(700),
                "{0}".to_owned(),
                "a".repeat(1023),
            ),
            // A value that is itself the pattern: the pass substitutes once
            // and does not rescan what it inserted, so the length is the
            // value's and not a second generation of it.
            ("{0}".to_owned(), "{0}".to_owned(), "{0}".repeat(20_000)),
            // Many occurrences of one hole and a value that adds nothing.
            ("{0}".repeat(20_000), "{0}".to_owned(), "a".to_owned()),
            // A pattern the text does not hold, and an empty value.
            ("abc".to_owned(), "{0}".to_owned(), "a".repeat(1023)),
            ("{0}{0}".to_owned(), "{0}".to_owned(), String::new()),
        ];
        for (work, pattern, value) in &cases {
            let real = utf16_len(&work.replace(pattern, value));
            let guard = replace_passes_the_bound(work, pattern, value);
            assert_eq!(
                guard,
                real > RESULT_LIMIT_UNITS,
                "the estimate split from the replacement for {pattern} over \
                 {} units of work and a {}-unit value (real {real} units)",
                utf16_len(work),
                utf16_len(value),
            );
        }
    }

    #[test]
    fn the_throttle_sleeps_only_when_the_clock_moves() {
        let value = LslValue::Str("a".to_owned());
        // The clock frozen: time2 == time1 on every iteration, no sleep.
        let outcome =
            iw_format_string_with("{0}", std::slice::from_ref(&value), &frozen, true, true);
        assert_eq!(outcome.last_sleep_ms, None);
        // The clock advancing: the replacement moved it, the call writes the
        // pin's 100 ms, and the result stands.
        let ticks = std::sync::atomic::AtomicU64::new(0);
        let advancing = || 2_000_000 + ticks.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let outcome =
            iw_format_string_with("{0}", std::slice::from_ref(&value), &advancing, true, true);
        assert_eq!(outcome.last_sleep_ms, Some(THROTTLE_SLEEP_MS));
        assert_eq!(outcome.result, "a");
        // The throttle off: no read of the clock's movement, no sleep.
        let outcome =
            iw_format_string_with("{0}", std::slice::from_ref(&value), &advancing, false, true);
        assert_eq!(outcome.last_sleep_ms, None);
        // An empty format returns before the clock is read: even a clock
        // that would advance answers no sleep.
        let reads = std::sync::atomic::AtomicU64::new(0);
        let counting = || {
            reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            1_000_000 + reads.load(std::sync::atomic::Ordering::SeqCst)
        };
        let outcome = iw_format_string_with("", &[value], &counting, true, true);
        assert_eq!(outcome.last_sleep_ms, None);
        assert_eq!(reads.load(std::sync::atomic::Ordering::SeqCst), 0);
    }

    #[test]
    fn the_os_body_renders_the_pin_s_text() {
        use ferroan_format::FormatError;
        // A plain hole, the en-US float text (not six LSL digits), and the
        // alignment and specifier subset question 10 names.
        let cases: Vec<(Vec<LslValue>, &str, &str)> = vec![
            (
                vec![LslValue::Str("hello".to_owned())],
                "value: {0}",
                "value: hello",
            ),
            (vec![LslValue::Int(42)], "{0}", "42"),
            (vec![LslValue::Int(-7)], "n{0}", "n-7"),
            (vec![LslValue::Float(0.1)], "{0}", "0.1"),
            (vec![LslValue::Float(1.0 / 3.0)], "{0}", "0.33333334"),
            (vec![LslValue::Float(2.5)], "{0:F2}", "2.50"),
            (vec![LslValue::Float(1.5)], "{0:0.000}", "1.500"),
            (vec![LslValue::Int(255)], "{0:X}|{0:X4}", "FF|00FF"),
            (vec![LslValue::Int(12)], "{0,8}|{0,-8}", "      12|12      "),
            (vec![LslValue::Str("abc".to_owned())], "{0:F2}", "abc"),
            (vec![LslValue::Int(5)], "{0:}", "5"),
            (
                vec![LslValue::Vector([1.5, 2.0, 3.0])],
                "{0}",
                "<1.5, 2, 3>",
            ),
            (
                vec![LslValue::Rotation([0.0, 0.0, 0.0, 1.0])],
                "{0}",
                "<0, 0, 0, 1>",
            ),
            (
                vec![LslValue::Vector([1.5, 2.0, 3.0])],
                "{0:X4}",
                "<1.5, 2, 3>",
            ),
            (
                // The en-US specials the Q361/Q362 probes measured: ∞
                // (U+221E) for the infinities under the culture the pin's
                // region runs, "NaN" unchanged — a specifier cannot change
                // the symbol text.
                vec![LslValue::Float(f32::NAN), LslValue::Float(f32::INFINITY)],
                "{0}|{1}|{0:F2}",
                "NaN|∞|NaN",
            ),
        ];
        for (members, format, want) in cases {
            assert_eq!(
                os_format_string(format, &members).unwrap_or_else(|e| panic!("{format}: {e}")),
                want,
                "{format}"
            );
        }
        // Escapes and unused arguments.
        assert_eq!(
            os_format_string("{{literal}} {0}", &[LslValue::Str("x".to_owned())]).unwrap(),
            "{literal} x"
        );
        assert_eq!(
            os_format_string("plain", &[LslValue::Int(1)]).unwrap(),
            "plain"
        );
        assert_eq!(os_format_string("", &[]).unwrap(), "");
        // The two kills: an index past the list and an unclosed item, with
        // the pin's messages.
        match os_format_string("{9}", &[LslValue::Str("a".to_owned())]) {
            Err(FormatError::ArgIndex { .. }) => {}
            other => panic!("the index case answered {other:?}"),
        }
        match os_format_string("{0", &[LslValue::Str("a".to_owned())]) {
            Err(FormatError::Invalid { message }) => {
                assert!(
                    message.contains("prematurely") || message.contains("format"),
                    "the unclosed message is {message}"
                );
            }
            other => panic!("the unclosed case answered {other:?}"),
        }
        // A hole with no argument at all.
        assert!(matches!(
            os_format_string("{0}", &[]),
            Err(FormatError::ArgIndex { .. })
        ));
    }

    #[test]
    fn the_cut_helper_matches_substring() {
        assert_eq!(cut_units("abcdef", 3), "abc");
        assert_eq!(cut_units("abc", 10), "abc");
        assert_eq!(cut_units("", 3), "");
        assert_eq!(cut_units("a\u{1F980}b", 10), "a\u{1F980}b");
        assert_eq!(cut_units("a\u{1F980}b", 2), "a\u{FFFD}");
        assert_eq!(utf16_len("a\u{1F980}"), 3);
    }

    /// The boundary's surrogate repair: the engine hands a lone unit as the
    /// surrogate three-byte sequence (the Q361 probe's
    /// `llGetSubString(llChar(128512), 0, 0)` form). A pair becomes the
    /// character it names; a lone half becomes U+FFFD where the VM's crossing
    /// puts it — with the unit after it staying its own, one U+FFFD per lone
    /// half, and the unit count the pin's bounds read unchanged.
    #[test]
    fn the_transcode_keeps_the_unit_after_a_lone_half() {
        // A lone high half (U+D83D in the engine's three-byte form) followed
        // by an ordinary character: the character survives.
        let lone_high = [0xED, 0xA0, 0xBD, b'x'];
        assert_eq!(
            transcode_text(&lone_high)
                .expect("the surrogate form transcodes")
                .as_ref(),
            "\u{FFFD}x",
            "the lone high half answers U+FFFD and the character stays"
        );
        // Two lone high halves: the crossing writes one U+FFFD for each.
        let two_lone_high = [0xED, 0xA0, 0xBD, 0xED, 0xA0, 0xBD];
        assert_eq!(
            transcode_text(&two_lone_high)
                .expect("the surrogate form transcodes")
                .as_ref(),
            "\u{FFFD}\u{FFFD}"
        );
        // A lone low half likewise answers one U+FFFD, and the character
        // after it stays.
        let lone_low = [0xED, 0xB0, 0x80, b'y'];
        assert_eq!(
            transcode_text(&lone_low)
                .expect("the surrogate form transcodes")
                .as_ref(),
            "\u{FFFD}y"
        );
        // The pair the two halves name stays the character it names.
        let pair = [0xED, 0xA0, 0xBD, 0xED, 0xB0, 0x80];
        assert_eq!(
            transcode_text(&pair)
                .expect("the surrogate form transcodes")
                .as_ref(),
            "\u{1F400}"
        );
        // The unit count the pin's bounds read is the count the answer has:
        // each lone half is one U+FFFD, one unit of the Rust text.
        assert_eq!(utf16_len("\u{FFFD}x"), 2);
        // Valid UTF-8 passes through borrowed and unchanged.
        let valid = transcode_text(b"plain {0} text").expect("valid UTF-8 transcodes");
        assert!(matches!(valid, std::borrow::Cow::Borrowed(_)));
        // A byte that is neither valid UTF-8 nor a surrogate sequence refuses.
        assert_eq!(transcode_text(&[0xC3, 0x28]), Err(FormatTranscodeError));
    }
}

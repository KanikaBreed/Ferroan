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
// Cite LSLSystemAPI.cs 1–7 and 9–37. The full Halcyon terms are also in
// licenses/Halcyon.txt.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs 1945-1959
//     (llGetLocalTime, iwGetLocalTime, iwGetLocalTimeOffset, iwFormatTime)
//   Source/InWorldz.Phlox/Glue/ISystemAPI.cs 822-824
//   Source/InWorldz.Phlox/Glue/SyscallShim.cs 5197-5221
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The zone reading follows TimeZoneInfo.Local on .NET 10 and the format engine
// follows DateTime.ToString's custom and standard format strings on .NET 10
// (dotnet/runtime, MIT, Copyright (c) .NET Foundation and Contributors;
// licenses/dotnet-runtime-MIT.txt); neither source is copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The three local-time functions of P4.G27.11 (Q567): [`get_local_time`],
//! [`get_local_time_offset`] and [`format_time`], the bodies behind the
//! `iwGetLocalTime`, `iwGetLocalTimeOffset` and `iwFormatTime` bindings.
//!
//! The pin's three lines are expression-bodied members
//! (`LSLSystemAPI.cs` 1949-1950) and a nine-line body (1951-1959):
//! `iwGetLocalTime` is the Unix seconds of `DateTimeOffset.UtcNow` plus
//! `iwGetLocalTimeOffset`; `iwGetLocalTimeOffset` is
//! `TimeZoneInfo.Local.GetUtcOffset(DateTime.UtcNow).TotalSeconds` as an int;
//! and `iwFormatTime` builds `Util.UnixEpoch.AddSeconds(unixtime)` — a
//! `DateTime` of kind Utc (`Util.cs` 185-186) — turns it local when `isUTC`
//! is 0, substitutes `"yyyy'-'MM'-'dd' 'HH':'mm':'ss"` for an empty or null
//! format, and answers `date.ToString(format)`.
//!
//! The zone. chrono's `Local` on Unix resolves the zone itself — it parses
//! the `TZ` environment variable over the system zone database and rechecks
//! at most once a second whether `TZ` or the zone file moved (chrono 0.4.45,
//! `src/offset/local/unix.rs` 38-147), so a region whose host zone changes
//! during uptime follows the new zone where .NET keeps its cached
//! `TimeZoneInfo.Local`; a process that pins its `TZ` at start, as the oracle
//! harness and the replay test do, feels no difference. On Windows chrono
//! reads the system zone through `GetTimeZoneInformationForYear` and ignores
//! `TZ` (`src/offset/local/windows.rs`), the way .NET on Windows does. The
//! offset is the one in effect at the UTC instant asked for, which is what
//! `GetUtcOffset` answers and what makes the two fall-back hours of a
//! daylight change distinguishable: the same local wall time reads back under
//! two offsets, and the recording's `zzz` cases pin both. The pin reads the
//! clock twice in `iwGetLocalTime` — the Unix seconds and then the offset —
//! and the two reads can straddle a transition by microseconds; one read
//! serves both here, inside the two seconds of slack the pin's own test
//! allows (`AgentDataRowsTests.cs` 192).
//!
//! The format engine. `DateTime.ToString(string)` on .NET 10 takes two paths,
//! and the engine reproduces both for the en-US culture the pin region runs
//! (`Culture.cs` 84, which the oracle harness sets for every run):
//!
//! - A format of **one character** is a *standard* format string: `d`, `D`,
//!   `t`, `T`, `f`, `F`, `g`, `G`, `m`, `M`, `o`, `O`, `r`, `R`, `s`, `u`,
//!   `U`, `y` and `Y` render the en-US patterns, and any other single
//!   character — `H`, `K`, `z`, a space, a quote, a digit — throws
//!   `System.FormatException: Input string was not in a correct format.`.
//!   The empty format is the generic pattern. The en-US time patterns carry
//!   U+202F, the narrow no-break space, before the AM/PM designator (the
//!   CLDR data .NET 10 renders from); a custom format's own spaces are
//!   literals and copy as they stand.
//! - Every other format is *custom*: the specifiers `d` `f` `F` `h` `H` `m`
//!   `M` `s` `t` `y` `z` `K` `g` with the counts the probes of 10 December
//!   2026 record, `'...'` and `"..."` literals that each close only on their
//!   own character (an unterminated one throws
//!   `Cannot find a matching quote character for the character` naming that
//!   quote, wrapped in single quotes), `%x` formatting the next character as
//!   a one-character specifier (a `%` at the end of the format, `%%` and
//!   `%\` throw the generic text, and `%'` and `%"` throw the quote text),
//!   `\x` escapes that work inside literals too (a trailing `\` throws the
//!   generic text), the `:` and `/` separators, and every other character
//!   copied to the output unchanged. A single `y` prints the year's last two
//!   digits bare and two pad them; an `F` run that trims to no digit also
//!   takes off a decimal point the output ends with. `u` appends `Z` to the
//!   fields as they stand and `U` converts to UTC first — the runtime's own
//!   asymmetry, probed, not guessed.
//!
//! The engine reads the format as bytes, and .NET's one-character rule reads
//! it as UTF-16 units: a format of one unit takes the standard path, so a
//! one-unit non-ASCII character such as "é" is not a standard specifier and
//! throws, while a lone astral character is two units and takes the custom
//! walk, where it copies as an unknown character (probed). Every other
//! non-ASCII byte is an unknown character and copies through. Two edges this
//! port does not chase are recorded in docs/found/Q567.md: a backslash before
//! an astral character consumes one byte where .NET consumes one UTF-16 unit,
//! and a specifier run past the probed counts (beyond the twenty `y` and the
//! eight `z` the probes carry) follows the probed rule's own extension.
//!
//! The recording is `fixtures/script-oracle/local-time.txt`, written by
//! `tools/script-oracle` on the real Phlox engine at the pin under a fixed
//! `TZ`, and `crates/ferroan-scripting/tests/local_time.rs` replays its
//! script through the Ferroan engine and compares.

use crate::executor::Outcome;
use chrono::{DateTime, Datelike, Local, NaiveDateTime, TimeDelta, Timelike, Utc};

/// The format the pin substitutes for an empty or null one
/// (`LSLSystemAPI.cs` 1956).
const DEFAULT_FORMAT: &[u8] = b"yyyy'-'MM'-'dd' 'HH':'mm':'ss";

/// The throw texts the pin's `DateTime.ToString` produces, with the wording
/// exactly as .NET 10 spells it (probed 10 December 2026, and carried in the
/// kill shouts the recording holds): the generic one, and the quote one per
/// quote character, each naming the character the walk died on wrapped in
/// single quotes (probed: an unterminated `'` answers `'''` there and an
/// unterminated `"` answers `'\"'`).
const FORMAT_THROW: &str = "System.FormatException: Input string was not in a correct format.";
const QUOTE_THROW: &str =
    "System.FormatException: Cannot find a matching quote character for the character '''.";
const QUOTE_THROW_D: &str =
    "System.FormatException: Cannot find a matching quote character for the character '\"'.";

/// The quote throw's text for the quote character a literal opened with.
fn quote_throw(quote: u8) -> &'static str {
    if quote == b'"' {
        QUOTE_THROW_D
    } else {
        QUOTE_THROW
    }
}

/// The unreachable arm's own text, not a .NET one: an int32 second spans 1901
/// to 2038, far inside both runtimes' ranges, so `DateTime::from_timestamp`
/// cannot answer `None` for an input the shim can deliver.
const INTERNAL_RANGE: &str = "ferroan: the local-time second is outside the engine's range";

/// The separator .NET 10's en-US time patterns carry before the AM/PM
/// designator: U+202F, the narrow no-break space the CLDR data puts there
/// (probed: the standard `t`, `T`, `f`, `F`, `g`, `G` and `U` render it,
/// while a custom format's own space is a literal the walk copies as it
/// stands — the recording's custom `h:mm:ss tt` cases carry 0x20).
const DESIGNATOR_SEP: &[u8] = "\u{202F}".as_bytes();

const WEEKDAYS_FULL: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const WEEKDAYS_ABBR: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS_FULL: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const MONTHS_ABBR: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

// ── The three bodies ────────────────────────────────────────────────────────

/// `iwGetLocalTime` (`LSLSystemAPI.cs` 1949): the Unix seconds of now plus
/// the local offset at now, as the pin's two int reads and add produce them.
pub(crate) fn get_local_time() -> i32 {
    let now = Utc::now();
    // The pin casts the Unix seconds to int first and adds the offset as ints;
    // two's-complement wrapping in both orders lands on the same value, and
    // `wrapping_add` says so instead of leaning on a release-mode wrap. The
    // pin wraps too, not throws: C# checks overflow only under an explicit
    // `checked`, and the pin compiles unchecked (no CheckForOverflowUnderflow
    // in its build props or csproj, no `checked` block at LSLSystemAPI.cs
    // 1949) — probed at the 2038 window, docs/found/Q567.md.
    let unix = now.timestamp() as i32;
    unix.wrapping_add(zone_offset_i32(now.naive_utc()))
}

/// `iwGetLocalTimeOffset` (`LSLSystemAPI.cs` 1950): the local zone's offset
/// from UTC in seconds at this instant, daylight included.
pub(crate) fn get_local_time_offset() -> i32 {
    zone_offset_i32(Utc::now().naive_utc())
}

/// `iwFormatTime` (`LSLSystemAPI.cs` 1951-1959): the epoch plus `unixtime`,
/// turned local when `isUTC` is 0 — any other value takes the UTC branch, the
/// pin's `== 0` test — with the pin's default format standing in for an empty
/// one, then the .NET custom or standard format walk.
pub(crate) fn format_time(unixtime: i32, is_utc: i32, format: &[u8]) -> Outcome {
    let at = match DateTime::<Utc>::from_timestamp(i64::from(unixtime), 0) {
        Some(at) => at,
        None => return Outcome::Throw(INTERNAL_RANGE.into()),
    };
    let (fields, offset_seconds, utc_kind) = if is_utc == 0 {
        // ToLocalTime(): the wall clock at the UTC instant, and the zone
        // offset that instant reads back under.
        let local_naive = at.with_timezone(&Local).naive_local();
        (
            local_naive,
            (local_naive - at.naive_utc()).num_seconds(),
            false,
        )
    } else {
        (at.naive_utc(), 0, true)
    };
    let format: &[u8] = if format.is_empty() {
        DEFAULT_FORMAT
    } else {
        format
    };
    match format_dotnet(&fields, offset_seconds, utc_kind, format) {
        Ok(bytes) => Outcome::Str(bytes),
        Err(text) => Outcome::Throw(text.into()),
    }
}

/// The offset of the local zone at one UTC instant, in seconds —
/// `TimeZoneInfo.Local.GetUtcOffset(instant).TotalSeconds` cast to int. The
/// cast is exact for the whole-second offsets every modern zone carries; the
/// sub-second offsets of some pre-1900 zones are truncated here as the pin's
/// `(int)` cast truncates them (docs/found/Q567.md).
fn zone_offset_i32(utc: NaiveDateTime) -> i32 {
    let at = DateTime::<Utc>::from_naive_utc_and_offset(utc, Utc);
    (at.with_timezone(&Local).naive_local() - utc).num_seconds() as i32
}

// ── The .NET 10 format engine ───────────────────────────────────────────────

/// `date.ToString(format)`: the one-character standard path or the custom
/// walk, answered as bytes or with the pin's throw text.
fn format_dotnet(
    fields: &NaiveDateTime,
    offset_seconds: i64,
    utc_kind: bool,
    format: &[u8],
) -> Result<Vec<u8>, &'static str> {
    // A format of one UTF-16 unit is a standard format string, not a custom
    // one: .NET's one-character rule counts its UTF-16 length. A one-unit
    // non-ASCII character such as "é" is not a standard specifier and throws;
    // a lone astral character is two units and takes the custom walk, where
    // it copies as an unknown one (probed).
    let mut units = 0;
    for byte in format {
        if (*byte & 0xC0) != 0x80 {
            // A leading byte: one unit, two when it starts a four-byte
            // sequence, whose character is a surrogate pair.
            units += 1 + usize::from((*byte & 0xF8) == 0xF0);
        }
    }
    if units <= 1 {
        return standard_format(fields, offset_seconds, utc_kind, format);
    }
    custom_format(fields, offset_seconds, utc_kind, format)
}

/// The standard path: the en-US patterns of the single-character specifiers,
/// the empty format's generic pattern, and the throw for every other scalar.
fn standard_format(
    fields: &NaiveDateTime,
    offset_seconds: i64,
    utc_kind: bool,
    format: &[u8],
) -> Result<Vec<u8>, &'static str> {
    let c = match format {
        // The empty format string renders the generic pattern (probed).
        [] => return generic_pattern(fields),
        // One scalar in more than one byte: a non-ASCII character, which is
        // not a standard specifier.
        [first, ..] if is_multi_byte(*first) => return Err(FORMAT_THROW),
        [only] => *only,
        _ => return Err(FORMAT_THROW),
    };
    let mut out = Vec::new();
    let date = fields.date();
    let time = fields.time();
    match c {
        b'd' => short_date(&mut out, date),
        b'D' => long_date(&mut out, date),
        b't' => short_time(&mut out, time),
        b'T' => long_time(&mut out, time),
        b'f' => {
            long_date(&mut out, date);
            out.push(b' ');
            short_time(&mut out, time);
        }
        b'F' => {
            long_date(&mut out, date);
            out.push(b' ');
            long_time(&mut out, time);
        }
        b'g' => {
            short_date(&mut out, date);
            out.push(b' ');
            short_time(&mut out, time);
        }
        b'G' => generic_pattern_into(&mut out, fields),
        b'm' | b'M' => {
            out.extend_from_slice(MONTHS_FULL[(date.month() - 1) as usize].as_bytes());
            out.push(b' ');
            push_num(&mut out, date.day(), 0);
        }
        b'o' | b'O' => {
            iso_date(&mut out, date);
            out.push(b'T');
            iso_clock(&mut out, time);
            out.push(b'.');
            push_num(&mut out, time.nanosecond() / 100, 7);
            if utc_kind {
                out.push(b'Z');
            } else {
                offset_colon(&mut out, offset_seconds);
            }
        }
        b'r' | b'R' => {
            // RFC 1123: the fields as they stand — neither kind is converted —
            // with the literal GMT suffix (probed on both kinds).
            out.extend_from_slice(WEEKDAYS_ABBR[weekday_index(date) as usize].as_bytes());
            out.push(b',');
            out.push(b' ');
            push_num(&mut out, date.day(), 2);
            out.push(b' ');
            out.extend_from_slice(MONTHS_ABBR[(date.month() - 1) as usize].as_bytes());
            out.push(b' ');
            push_num(&mut out, date.year() as u32, 4);
            out.push(b' ');
            iso_clock(&mut out, time);
            out.extend_from_slice(b" GMT");
        }
        b's' => {
            iso_date(&mut out, date);
            out.push(b'T');
            iso_clock(&mut out, time);
        }
        b'u' => {
            // The fields as they stand with a Z appended: the runtime does not
            // convert for this specifier (probed on the local kind).
            iso_date(&mut out, date);
            out.push(b' ');
            iso_clock(&mut out, time);
            out.push(b'Z');
        }
        b'U' => {
            // The full pattern of the UTC-converted fields: unlike `u`, this
            // one converts (probed on the local kind).
            let utc = if utc_kind {
                *fields
            } else {
                *fields - TimeDelta::seconds(offset_seconds)
            };
            long_date(&mut out, utc.date());
            out.push(b' ');
            long_time(&mut out, utc.time());
        }
        b'y' | b'Y' => {
            out.extend_from_slice(MONTHS_FULL[(date.month() - 1) as usize].as_bytes());
            out.push(b' ');
            push_num(&mut out, date.year() as u32, 4);
        }
        _ => return Err(FORMAT_THROW),
    }
    Ok(out)
}

/// The generic pattern `g`: the short date and the long time (probed: the
/// empty format string renders this, not the short-time variant).
fn generic_pattern(fields: &NaiveDateTime) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::new();
    generic_pattern_into(&mut out, fields);
    Ok(out)
}

fn generic_pattern_into(out: &mut Vec<u8>, fields: &NaiveDateTime) {
    short_date(out, fields.date());
    out.push(b' ');
    long_time(out, fields.time());
}

/// The custom walk: specifiers with their counts, toggled `'...'` and
/// `"..."` literals, the `%x` one-character escape, `\x` escapes anywhere,
/// the two culture separators, and every other character copied unchanged.
fn custom_format(
    fields: &NaiveDateTime,
    offset_seconds: i64,
    utc_kind: bool,
    format: &[u8],
) -> Result<Vec<u8>, &'static str> {
    let mut out = Vec::new();
    // The quote character an open literal stands under, if one is: each
    // quote closes only on its own character (probed), so the walk has to
    // remember which one opened.
    let mut open_quote: Option<u8> = None;
    let mut i = 0;
    while i < format.len() {
        let b = format[i];
        if let Some(quote) = open_quote {
            if b == quote {
                open_quote = None;
                i += 1;
                continue;
            }
            if b == b'\\' {
                // The escape works inside a literal too, under both quote
                // characters (probed: `'a\b'` and `"a\b"` render `ab`).
                i = escaped(&mut out, format, i)?;
                continue;
            }
            out.push(b);
            i += 1;
            continue;
        }
        match b {
            b'\'' | b'"' => {
                // A quote opens the literal mode; `''` and `""` are empty
                // literals, not escaped quotes (probed).
                open_quote = Some(b);
                i += 1;
            }
            b'%' => {
                // The percent formats the next character as a one-character
                // custom specifier (probed: `%H` renders the hour without a
                // leading zero, `%M` the month, `%y` the year's last two
                // digits bare, an unknown character copying once). A `%` at
                // the end of the format, `%%` and `%\` throw the generic
                // text, and `%'` and `%"` throw the quote text naming that
                // quote character (probed 10 December 2026, .NET 10.0.14).
                let next = i + 1;
                if next >= format.len() {
                    return Err(FORMAT_THROW);
                }
                let c = format[next];
                if c == b'%' || c == b'\\' {
                    return Err(FORMAT_THROW);
                }
                if c == b'\'' || c == b'"' {
                    return Err(quote_throw(c));
                }
                emit_specifier(&mut out, c, 1, fields, offset_seconds, utc_kind)?;
                i = next + 1;
            }
            b'\\' => {
                i = escaped(&mut out, format, i)?;
            }
            // The en-US separators (probed: `DateSeparator` `/`,
            // `TimeSeparator` `:`).
            b':' | b'/' => {
                out.push(b);
                i += 1;
            }
            _ => {
                // A specifier run: the count is the run length, and an
                // unknown character copies once per occurrence.
                let mut j = i + 1;
                while j < format.len() && format[j] == b {
                    j += 1;
                }
                emit_specifier(&mut out, b, j - i, fields, offset_seconds, utc_kind)?;
                i = j;
            }
        }
    }
    if let Some(quote) = open_quote {
        return Err(quote_throw(quote));
    }
    Ok(out)
}

/// One `\x` escape at `at`: the next byte copies through, and a trailing
/// backslash throws the generic text (probed).
fn escaped(out: &mut Vec<u8>, format: &[u8], at: usize) -> Result<usize, &'static str> {
    let next = at + 1;
    if next >= format.len() {
        return Err(FORMAT_THROW);
    }
    out.push(format[next]);
    Ok(next + 1)
}

/// One specifier run of `count` occurrences of `b`.
fn emit_specifier(
    out: &mut Vec<u8>,
    b: u8,
    count: usize,
    fields: &NaiveDateTime,
    offset_seconds: i64,
    utc_kind: bool,
) -> Result<(), &'static str> {
    let date = fields.date();
    let time = fields.time();
    match b {
        b'd' => match count {
            1 => push_num(out, date.day(), 0),
            2 => push_num(out, date.day(), 2),
            3 => out.extend_from_slice(WEEKDAYS_ABBR[weekday_index(date) as usize].as_bytes()),
            _ => out.extend_from_slice(WEEKDAYS_FULL[weekday_index(date) as usize].as_bytes()),
        },
        b'f' | b'F' => {
            if count > 7 {
                return Err(FORMAT_THROW);
            }
            let fraction = format!("{:07}", time.nanosecond() / 100);
            let digits = &fraction.as_bytes()[..count];
            if b == b'F' {
                // Trailing zeros come off, and the whole run can be empty
                // (probed: `.1000000` renders `FF` as `1` and a zero fraction
                // as nothing).
                let end = digits
                    .iter()
                    .rposition(|byte| *byte != b'0')
                    .map_or(0, |p| p + 1);
                if end == 0 {
                    // No fraction digit to emit, so the run also takes off a
                    // decimal point the output ends with, wherever that point
                    // came from — a literal's or the format's own (probed:
                    // `ss.FFF` at whole seconds answers `09`, `ss'.'FFF` the
                    // same, `ss..FFF` answers `09.` — one point — and
                    // `ss.xFF` keeps its point's place, `09.x`).
                    if out.last() == Some(&b'.') {
                        out.pop();
                    }
                } else {
                    out.extend_from_slice(&digits[..end]);
                }
            } else {
                out.extend_from_slice(digits);
            }
        }
        b'h' => push_num(out, hour12(time.hour()), if count == 1 { 0 } else { 2 }),
        b'H' => push_num(out, time.hour(), if count == 1 { 0 } else { 2 }),
        b'm' => push_num(out, time.minute(), if count == 1 { 0 } else { 2 }),
        b'M' => match count {
            1 => push_num(out, date.month(), 0),
            2 => push_num(out, date.month(), 2),
            3 => out.extend_from_slice(MONTHS_ABBR[(date.month() - 1) as usize].as_bytes()),
            _ => out.extend_from_slice(MONTHS_FULL[(date.month() - 1) as usize].as_bytes()),
        },
        b's' => push_num(out, time.second(), if count == 1 { 0 } else { 2 }),
        b't' => {
            let designator = meridiem(time.hour());
            if count == 1 {
                // The first character of the designator (probed: `h:mt`).
                out.push(designator.as_bytes()[0]);
            } else {
                out.extend_from_slice(designator.as_bytes());
            }
        }
        b'y' => match count {
            // A single `y` prints the year's last two digits with no leading
            // zero (probed: `d/M/y` at 2005-05-07 answers `7/5/5`); two pad
            // them (`M/d/yy` answers `5/7/05`).
            1 => push_num(out, (date.year() % 100) as u32, 0),
            2 => push_num(out, (date.year() % 100) as u32, 2),
            3 | 4 => push_num(out, date.year() as u32, 4),
            // Five or more: the year zero-padded to the run's own length
            // (probed to twenty: `00000000000000002026`).
            _ => push_num(out, date.year() as u32, count),
        },
        b'z' => {
            let (sign, hours, minutes) = offset_parts(offset_seconds);
            out.push(sign);
            push_num(out, hours, if count == 1 { 0 } else { 2 });
            if count >= 3 {
                out.push(b':');
                push_num(out, minutes, 2);
            }
        }
        b'K' => {
            // Per occurrence, not a run (probed: `KK` renders `ZZ`).
            for _ in 0..count {
                if utc_kind {
                    out.push(b'Z');
                } else {
                    offset_colon(out, offset_seconds);
                }
            }
        }
        b'g' => {
            // The era, once however long the run (probed: `ggg` renders `AD`).
            // Every second an int32 spans lands after year 1, so the era is
            // always AD for an input this line can deliver.
            out.extend_from_slice(if date.year() >= 1 { b"AD" } else { b"BC" });
        }
        // An unknown character copies, once per occurrence (probed: `abc`,
        // `yyyyQQdd`).
        _ => {
            for _ in 0..count {
                out.push(b);
            }
        }
    }
    Ok(())
}

// ── The pattern pieces ──────────────────────────────────────────────────────

fn weekday_index(date: chrono::NaiveDate) -> u32 {
    date.weekday().num_days_from_monday()
}

fn hour12(hour: u32) -> u32 {
    let h = hour % 12;
    if h == 0 { 12 } else { h }
}

fn meridiem(hour: u32) -> &'static str {
    if hour < 12 { "AM" } else { "PM" }
}

/// The sign and the whole-hour and minute parts of an offset, the parts the
/// `z` family and `K` print (the seconds of a sub-minute historical offset
/// drop, as the `+hh:mm` shape does).
fn offset_parts(offset_seconds: i64) -> (u8, u32, u32) {
    let sign = if offset_seconds < 0 { b'-' } else { b'+' };
    let absolute = offset_seconds.unsigned_abs();
    (
        sign,
        (absolute / 3600) as u32,
        ((absolute / 60) % 60) as u32,
    )
}

/// `+hh:mm` / `-hh:mm`.
fn offset_colon(out: &mut Vec<u8>, offset_seconds: i64) {
    let (sign, hours, minutes) = offset_parts(offset_seconds);
    out.push(sign);
    push_num(out, hours, 2);
    out.push(b':');
    push_num(out, minutes, 2);
}

/// `M/d/yyyy`, the en-US short date.
fn short_date(out: &mut Vec<u8>, date: chrono::NaiveDate) {
    push_num(out, date.month(), 0);
    out.push(b'/');
    push_num(out, date.day(), 0);
    out.push(b'/');
    push_num(out, date.year() as u32, 4);
}

/// `dddd, MMMM d, yyyy`, the en-US long date (probed: the `D` standard
/// specifier, and the date half of `f`, `F` and `U`).
fn long_date(out: &mut Vec<u8>, date: chrono::NaiveDate) {
    out.extend_from_slice(WEEKDAYS_FULL[weekday_index(date) as usize].as_bytes());
    out.push(b',');
    out.push(b' ');
    out.extend_from_slice(MONTHS_FULL[(date.month() - 1) as usize].as_bytes());
    out.push(b' ');
    push_num(out, date.day(), 0);
    out.push(b',');
    out.push(b' ');
    push_num(out, date.year() as u32, 4);
}

/// `h:mm tt`, the en-US short time: the designator's separator is the
/// narrow no-break space, not the format's own (probed).
fn short_time(out: &mut Vec<u8>, time: chrono::NaiveTime) {
    push_num(out, hour12(time.hour()), 0);
    out.push(b':');
    push_num(out, time.minute(), 2);
    out.extend_from_slice(DESIGNATOR_SEP);
    out.extend_from_slice(meridiem(time.hour()).as_bytes());
}

/// `h:mm:ss tt`, the en-US long time: the designator's separator is the
/// narrow no-break space, not the format's own (probed).
fn long_time(out: &mut Vec<u8>, time: chrono::NaiveTime) {
    push_num(out, hour12(time.hour()), 0);
    out.push(b':');
    push_num(out, time.minute(), 2);
    out.push(b':');
    push_num(out, time.second(), 2);
    out.extend_from_slice(DESIGNATOR_SEP);
    out.extend_from_slice(meridiem(time.hour()).as_bytes());
}

/// `yyyy-MM-dd`.
fn iso_date(out: &mut Vec<u8>, date: chrono::NaiveDate) {
    push_num(out, date.year() as u32, 4);
    out.push(b'-');
    push_num(out, date.month(), 2);
    out.push(b'-');
    push_num(out, date.day(), 2);
}

/// `HH:mm:ss`.
fn iso_clock(out: &mut Vec<u8>, time: chrono::NaiveTime) {
    push_num(out, time.hour(), 2);
    out.push(b':');
    push_num(out, time.minute(), 2);
    out.push(b':');
    push_num(out, time.second(), 2);
}

/// A number zero-padded to `digits` places, or bare when `digits` is 0. The
/// width is dynamic because a `y` run pads to the run's own length.
fn push_num(out: &mut Vec<u8>, value: u32, digits: usize) {
    out.extend_from_slice(format!("{value:0width$}", width = digits).as_bytes());
}

/// Whether a leading byte starts a multi-byte UTF-8 sequence.
fn is_multi_byte(first: u8) -> bool {
    (first & 0xE0) == 0xC0 || (first & 0xF0) == 0xE0 || (first & 0xF8) == 0xF0
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

    use super::{Outcome, format_dotnet, format_time};
    use chrono::{NaiveDate, NaiveDateTime, Utc};

    /// One instant the engine renders, from its parts.
    fn at(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        nano: u32,
    ) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(year, month, day)
            .unwrap()
            .and_hms_nano_opt(hour, minute, second, nano)
            .unwrap()
    }

    /// The summer instant the probes ran: 2026-07-15 13:05:09.123.
    fn summer() -> NaiveDateTime {
        at(2026, 7, 15, 13, 5, 9, 123_000_000)
    }

    /// The custom or standard render as text, for a fixed offset and kind.
    fn render(fields: &NaiveDateTime, offset: i64, utc_kind: bool, format: &str) -> String {
        match format_dotnet(fields, offset, utc_kind, format.as_bytes()) {
            Ok(bytes) => String::from_utf8(bytes).unwrap(),
            Err(text) => panic!("the render threw: {text}"),
        }
    }

    /// The render's throw text.
    fn thrown(fields: &NaiveDateTime, offset: i64, utc_kind: bool, format: &str) -> &'static str {
        match format_dotnet(fields, offset, utc_kind, format.as_bytes()) {
            Ok(bytes) => panic!(
                "the render answered {:?}, not a throw",
                String::from_utf8_lossy(&bytes)
            ),
            Err(text) => text,
        }
    }

    // ── The custom walk (the probes of 10 December 2026, .NET 10.0.114) ─────

    #[test]
    fn the_custom_specifiers_render_the_probed_text() {
        let d = summer();
        // The same instant as its local wall clock under Berlin summer: the
        // fields the engine is handed for the local kind.
        let d_local = at(2026, 7, 15, 15, 5, 9, 123_000_000);
        // The UTC kind at offset zero, and the local kind at Berlin summer.
        assert_eq!(
            render(&d, 0, true, "yyyy'-'MM'-'dd' 'HH':'mm':'ss"),
            "2026-07-15 13:05:09"
        );
        assert_eq!(
            render(&d_local, 7200, false, "yyyy'-'MM'-'dd' 'HH':'mm':'ss"),
            "2026-07-15 15:05:09"
        );
        assert_eq!(
            render(&d, 0, true, "yyyy-MM-dd HH:mm:ss"),
            "2026-07-15 13:05:09"
        );
        assert_eq!(render(&d, 0, true, "HH:mm:ss"), "13:05:09");
        assert_eq!(render(&d_local, 7200, false, "HH:mm:ss"), "15:05:09");
        assert_eq!(render(&d, 0, true, "HH"), "13");
        assert_eq!(render(&d, 0, true, "h:mm:ss tt"), "1:05:09 PM");
        assert_eq!(render(&d_local, 7200, false, "h:mm:ss tt"), "3:05:09 PM");
        assert_eq!(render(&d, 0, true, "h:mm tt"), "1:05 PM");
        assert_eq!(render(&d, 0, true, "tt"), "PM");
        assert_eq!(
            render(&d, 0, true, "dddd, dd MMMM yyyy"),
            "Wednesday, 15 July 2026"
        );
        assert_eq!(render(&d, 0, true, "ddd"), "Wed");
        assert_eq!(render(&d, 0, true, "dd"), "15");
        assert_eq!(render(&d, 0, true, "MMM"), "Jul");
        assert_eq!(render(&d, 0, true, "MM"), "07");
        assert_eq!(render(&d, 0, true, "MMMM"), "July");
        assert_eq!(render(&d, 0, true, "MMMMM"), "July");
        assert_eq!(render(&d, 0, true, "yyyy"), "2026");
        assert_eq!(render(&d, 0, true, "yy"), "26");
        assert_eq!(render(&d, 0, true, "yyyyy"), "02026");
        assert_eq!(render(&d, 0, true, "yyyyyy"), "002026");
        assert_eq!(render(&d, 0, true, "yyy"), "2026");
        assert_eq!(
            render(&d, 0, true, "yyyyyyyyyyyyyyyyyyyy"),
            "00000000000000002026"
        );
        assert_eq!(render(&d, 0, true, "H:y"), "13:26");
        assert_eq!(render(&d, 0, true, "ss"), "09");
        assert_eq!(render(&d, 0, true, "sss"), "09");
        assert_eq!(render(&d, 0, true, "mm"), "05");
        assert_eq!(render(&d, 0, true, "mmm"), "05");
        assert_eq!(render(&d, 0, true, "hh"), "01");
        assert_eq!(render(&d, 0, true, "hhhhh"), "01");
        assert_eq!(render(&d, 0, true, "HHH"), "13");
        assert_eq!(render(&d, 0, true, "h:mt"), "1:5P");
        assert_eq!(render(&d, 0, true, "h:mtt"), "1:5PM");
        assert_eq!(render(&d, 0, true, "gg"), "AD");
        assert_eq!(render(&d, 0, true, "ggg"), "AD");
        assert_eq!(render(&d, 0, true, "H:g"), "13:AD");
        // The separators, the literals and the unknown characters.
        assert_eq!(
            render(&d, 0, true, "yyyy/MM/dd hh:mm:ss tt"),
            "2026/07/15 01:05:09 PM"
        );
        assert_eq!(render(&d, 0, true, "abc"), "abc");
        assert_eq!(render(&d, 0, true, "-1.2.3"), "-1.2.3");
        assert_eq!(render(&d, 0, true, "yyyyQQdd"), "2026QQ15");
        assert_eq!(render(&d, 0, true, "'literal'yyyy"), "literal2026");
        assert_eq!(render(&d, 0, true, "hh\\mm"), "01m5");
        assert_eq!(render(&d, 0, true, "'a\\b'"), "ab");
        assert_eq!(render(&d, 0, true, "\\a"), "a");
        assert_eq!(render(&d, 0, true, "'a'"), "a");
        assert_eq!(render(&d, 0, true, "''"), "");
        assert_eq!(render(&d, 0, true, "ss.ff"), "09.12");
        // Quoted groups are literals: 'HH' and 'mm' print themselves, not
        // the hour and the minutes (probed). And the default format with a
        // dangling eleventh quote leaves the walk unterminated (probed).
        assert_eq!(render(&d, 0, true, "'HH':'mm'"), "HH:mm");
        assert_eq!(
            thrown(&d, 0, true, "yyyy'-'MM'-'dd' 'HH':'mm':'ss'"),
            super::QUOTE_THROW
        );
        // The winter and fifth-of-month instants.
        let winter = at(2026, 1, 15, 0, 5, 7, 0);
        assert_eq!(render(&winter, 0, true, "t"), "12:05\u{202F}AM");
        assert_eq!(render(&winter, 0, true, "ff"), "00");
        assert_eq!(render(&winter, 0, true, "FF"), "");
        let fifth = at(2026, 7, 5, 9, 6, 7, 0);
        assert_eq!(render(&fifth, 0, true, "d MMM yyyy"), "5 Jul 2026");
        assert_eq!(render(&fifth, 0, true, "dd MMM yyyy"), "05 Jul 2026");
        assert_eq!(render(&fifth, 0, true, "M/d"), "7/5");
        assert_eq!(render(&fifth, 0, true, "H:m:s"), "9:6:7");
        // The midnight instant and the AM designator.
        let midnight = at(2026, 7, 15, 0, 5, 9, 0);
        assert_eq!(render(&midnight, 0, true, "h:mm:ss tt"), "12:05:09 AM");
        assert_eq!(render(&midnight, 0, true, "h tt"), "12 AM");
    }

    #[test]
    fn the_fraction_runs_truncate_and_trim_as_probed() {
        let d = summer();
        // A single `f` or `F` is one UTF-16 unit, so it is the standard
        // format, not a fraction run; the fraction tests start at two.
        assert_eq!(render(&d, 0, true, "ff"), "12");
        assert_eq!(render(&d, 0, true, "fff"), "123");
        assert_eq!(render(&d, 0, true, "ffff"), "1230");
        assert_eq!(render(&d, 0, true, "fffff"), "12300");
        assert_eq!(render(&d, 0, true, "ffffff"), "123000");
        assert_eq!(render(&d, 0, true, "fffffff"), "1230000");
        assert_eq!(render(&d, 0, true, "FF"), "12");
        assert_eq!(render(&d, 0, true, "FFF"), "123");
        assert_eq!(render(&d, 0, true, "FFFF"), "123");
        assert_eq!(render(&d, 0, true, "FFFFFF"), "123");
        // A fraction with trailing zeros: the F family trims them.
        let trailing = at(2026, 7, 15, 13, 5, 9, 100_000_000);
        assert_eq!(render(&trailing, 0, true, "ff"), "10");
        assert_eq!(render(&trailing, 0, true, "fff"), "100");
        assert_eq!(render(&trailing, 0, true, "ffffff"), "100000");
        assert_eq!(render(&trailing, 0, true, "FF"), "1");
        assert_eq!(render(&trailing, 0, true, "FFF"), "1");
        assert_eq!(render(&trailing, 0, true, "FFFFFF"), "1");
        // A fraction just under the cap, truncated not rounded.
        let just_under = at(2026, 7, 15, 13, 5, 9, 129_999_900);
        assert_eq!(render(&just_under, 0, true, "ff"), "12");
        assert_eq!(render(&just_under, 0, true, "fff"), "129");
        assert_eq!(render(&just_under, 0, true, "fffffff"), "1299999");
        // Eight or more digits throw.
        assert_eq!(thrown(&d, 0, true, "ffffffff"), super::FORMAT_THROW);
        assert_eq!(thrown(&d, 0, true, "FFFFFFFFF"), super::FORMAT_THROW);
    }

    #[test]
    fn the_offset_family_renders_both_signs_and_widths() {
        let d_local = at(2026, 7, 15, 15, 5, 9, 123_000_000);
        // Berlin summer, +02:00: the local wall clock and the offset it reads
        // under.
        assert_eq!(render(&d_local, 7200, false, "HH:z"), "15:+2");
        assert_eq!(render(&d_local, 7200, false, "HH:zz"), "15:+02");
        assert_eq!(render(&d_local, 7200, false, "HH:zzz"), "15:+02:00");
        assert_eq!(render(&d_local, 7200, false, "zzzz"), "+02:00");
        assert_eq!(render(&d_local, 7200, false, "zzzzz"), "+02:00");
        assert_eq!(render(&d_local, 7200, false, "yyyyK"), "2026+02:00");
        // A lone `K` is one unit, so it takes the standard path and throws
        // (probed); the offset family renders from two characters up.
        // UTC.
        assert_eq!(render(&d_local, 0, true, "HH:z"), "15:+0");
        assert_eq!(render(&d_local, 0, true, "zz"), "+00");
        assert_eq!(render(&d_local, 0, true, "zzz"), "+00:00");
        assert_eq!(render(&d_local, 0, true, "yyyyK"), "2026Z");
        assert_eq!(render(&d_local, 0, true, "KK"), "ZZ");
        // A negative offset at the probe's own wall clock (the host zone,
        // UTC-4 in December 2026).
        let neg = at(2026, 7, 15, 9, 5, 9, 0);
        assert_eq!(render(&neg, -14400, false, "HH:z"), "09:-4");
        assert_eq!(render(&neg, -14400, false, "HH:zz"), "09:-04");
        assert_eq!(render(&neg, -14400, false, "HH:zzz"), "09:-04:00");
    }

    #[test]
    fn the_literals_and_escapes_throw_where_the_runtime_throws() {
        let d = summer();
        // An unterminated literal throws the quote text, however it ends.
        for format in ["yyyy'unclosed", "yyyy'", "'x", "'''"] {
            assert_eq!(
                thrown(&d, 0, true, format),
                super::QUOTE_THROW,
                "format {format}"
            );
        }
        // A quote that closes and reopens leaves the walk unterminated.
        assert_eq!(thrown(&d, 0, true, "'a'b'"), super::QUOTE_THROW);
        // A trailing backslash throws the generic text.
        assert_eq!(thrown(&d, 0, true, "yyyy\\"), super::FORMAT_THROW);
        assert_eq!(thrown(&d, 0, true, "\\"), super::FORMAT_THROW);
        // A single character that is not a standard specifier throws the
        // generic text, and so does a single non-ASCII character.
        for format in [
            "H", "K", "S", "z", "Z", "Q", " ", ":", "\\", "0", "1", "h", "'", "é",
        ] {
            assert_eq!(
                thrown(&d, 0, true, format),
                super::FORMAT_THROW,
                "format {format}"
            );
        }
        // Two non-ASCII scalars are unknown characters and copy through.
        assert_eq!(render(&d, 0, true, "éé"), "éé");
        assert_eq!(render(&d, 0, true, "\\é"), "é");
        // A lone astral character is two UTF-16 units, so the format takes
        // the custom path and the character copies as an unknown one (probed).
        assert_eq!(render(&d, 0, true, "\u{1F600}"), "\u{1F600}");
        assert_eq!(render(&d, 0, true, "\u{1F600}x"), "\u{1F600}x");
    }

    // ── The review round's rules (FIX 2 to 5, probed 10 December 2026) ──────

    #[test]
    fn the_percent_formats_one_character_as_the_probed_rule() {
        let d = summer();
        let d_local = at(2026, 7, 15, 15, 5, 9, 123_000_000);
        // The specifiers at one character each, the unknown characters
        // copying once and the separators standing.
        assert_eq!(render(&d, 0, true, "%H"), "13");
        assert_eq!(render(&d, 0, true, "%d"), "15");
        assert_eq!(render(&d, 0, true, "%M"), "7");
        assert_eq!(render(&d, 0, true, "%y"), "26");
        assert_eq!(render(&d, 0, true, "%s"), "9");
        assert_eq!(render(&d, 0, true, "%t"), "P");
        assert_eq!(render(&d, 0, true, "%z"), "+0");
        assert_eq!(render(&d, 0, true, "%K"), "Z");
        assert_eq!(render(&d, 0, true, "%g"), "AD");
        // The fraction digits at the whole-second instant the pin builds.
        let whole = at(2026, 7, 15, 13, 5, 9, 0);
        assert_eq!(render(&whole, 0, true, "%f"), "0");
        assert_eq!(render(&whole, 0, true, "%ff"), "00");
        assert_eq!(render(&d, 0, true, "%Q"), "Q");
        assert_eq!(render(&d, 0, true, "%x"), "x");
        assert_eq!(render(&d, 0, true, "% "), " ");
        assert_eq!(render(&d, 0, true, "%:"), ":");
        assert_eq!(render(&d, 0, true, "%/"), "/");
        // The local branch reads the zone's own fields and offset.
        assert_eq!(render(&d_local, 7200, false, "%H"), "15");
        assert_eq!(render(&d_local, 7200, false, "%z"), "+2");
        assert_eq!(render(&d_local, 7200, false, "%K"), "+02:00");
        // The winter instant of the review's own example: `%H` at 13:00.
        let winter_local = at(2026, 1, 15, 13, 0, 0, 0);
        assert_eq!(render(&winter_local, 3600, false, "%H"), "13");
        // Each percent stands alone: the runs after it are their own.
        assert_eq!(render(&d, 0, true, "%H%H"), "1313");
        assert_eq!(render(&d, 0, true, "%HH"), "1313");
        assert_eq!(render(&d, 0, true, "%yyy"), "2626");
        assert_eq!(render(&d, 0, true, "%zzz"), "+0+00");
        assert_eq!(render(&d, 0, true, "%M%M"), "77");
        assert_eq!(render(&d, 0, true, "%ss"), "99");
        assert_eq!(render(&d, 0, true, "%K%K%K"), "ZZZ");
        assert_eq!(render(&d, 0, true, "%d%d"), "1515");
        // The throws: a percent at the end, `%%` and `%\` the generic text.
        for format in ["x%", "%", "%%", "%%d", "%%H", "%\\", "%\\H", "y%", "%x%"] {
            assert_eq!(
                thrown(&d, 0, true, format),
                super::FORMAT_THROW,
                "format {format}"
            );
        }
    }

    #[test]
    fn the_double_quote_literal_and_its_throw_follow_the_runtime() {
        let d = summer();
        let d_local = at(2026, 7, 15, 15, 5, 9, 123_000_000);
        // The double-quote literal copies its own characters and closes on
        // its own character only; the single quotes inside stand.
        assert_eq!(render(&d, 0, true, "HH\"h\"mm"), "13h05");
        assert_eq!(render(&d_local, 7200, false, "HH\"h\"mm"), "15h05");
        assert_eq!(render(&d, 0, true, "'HH\"mm\"'"), "HH\"mm\"");
        assert_eq!(render(&d, 0, true, "\"HH'mm'\""), "HH'mm'");
        assert_eq!(render(&d, 0, true, "HH'\"h\"'mm"), "13\"h\"05");
        assert_eq!(render(&d, 0, true, "\"h\""), "h");
        assert_eq!(render(&d, 0, true, "\"\""), "");
        assert_eq!(render(&d, 0, true, "a\"b\"c"), "abc");
        // The escape works inside the double-quote literal too (probed).
        assert_eq!(render(&d, 0, true, "\"a\\b\""), "ab");
        assert_eq!(render(&d, 0, true, "\"a'b\""), "a'b");
        assert_eq!(render(&d, 0, true, "'a\\\"b'"), "a\"b");
        // The unterminated ones throw the text naming their own character —
        // the one that opened, whichever of the two it is (probed: `"'`
        // dies on the `"` and `'"` on the `'`).
        for format in ["\"x", "\"\"\"", "HH\"h\"mm\"x", "\"'"] {
            assert_eq!(
                thrown(&d, 0, true, format),
                super::QUOTE_THROW_D,
                "format {format}"
            );
        }
        assert_eq!(thrown(&d, 0, true, "'\""), super::QUOTE_THROW);
        // A percent before a quote throws the same texts — the percent
        // rule's own edge (probed: `%'H'` and `%"H"` die with the walk's
        // quote throw, not with a rendered literal).
        assert_eq!(thrown(&d, 0, true, "%'"), super::QUOTE_THROW);
        assert_eq!(thrown(&d, 0, true, "%\""), super::QUOTE_THROW_D);
        assert_eq!(thrown(&d, 0, true, "%'H'"), super::QUOTE_THROW);
        assert_eq!(thrown(&d, 0, true, "%\"H\""), super::QUOTE_THROW_D);
    }

    #[test]
    fn the_single_y_and_the_empty_f_run_follow_the_probed_rule() {
        // A single `y` prints the year's last two digits bare; two pad them.
        let may2005 = at(2005, 5, 7, 0, 0, 0, 0);
        assert_eq!(render(&may2005, 0, true, "d/M/y"), "7/5/5");
        assert_eq!(render(&may2005, 0, true, "M/d/yy"), "5/7/05");
        assert_eq!(render(&may2005, 0, true, "%y"), "5");
        assert_eq!(render(&may2005, 0, true, "ddd, d MMM y"), "Sat, 7 May 5");
        let min = at(1901, 12, 13, 20, 45, 52, 0);
        assert_eq!(render(&min, 0, true, "d/M/y"), "13/12/1");
        assert_eq!(render(&min, 0, true, "yy"), "01");
        assert_eq!(render(&summer(), 0, true, "d/M/y"), "15/7/26");
        // An `F` run that trims to no digit takes off a decimal point the
        // output ends with, wherever the point came from. The pin builds
        // whole seconds only, so every recorded instant fires this.
        let whole = at(2026, 7, 15, 13, 5, 9, 0);
        assert_eq!(render(&whole, 0, true, "ss.FFF"), "09");
        assert_eq!(render(&whole, 0, true, "HH:mm:ss.FFF"), "13:05:09");
        assert_eq!(render(&whole, 0, true, "ss'.'FFF"), "09");
        assert_eq!(render(&whole, 0, true, "ss.F"), "09");
        assert_eq!(render(&whole, 0, true, "ss.FF"), "09");
        assert_eq!(render(&whole, 0, true, "ss.FFFFFFF"), "09");
        assert_eq!(render(&whole, 0, true, "ss.xFF"), "09.x");
        assert_eq!(render(&whole, 0, true, "ss..FFF"), "09.");
        assert_eq!(render(&whole, 0, true, "'.'FFF"), "");
        assert_eq!(render(&whole, 0, true, "ss.F.FFF"), "09");
        assert_eq!(render(&whole, 0, true, "ss.F.F"), "09");
        // A bare empty run has no point before it and answers nothing.
        let winter = at(2026, 1, 15, 0, 5, 7, 0);
        assert_eq!(render(&winter, 0, true, "FF"), "");
        assert_eq!(render(&winter, 0, true, "FFF"), "");
        // The lowercase family never empties and never touches the point.
        assert_eq!(render(&whole, 0, true, "ss.ff"), "09.00");
        assert_eq!(render(&whole, 0, true, "ss.fff"), "09.000");
        assert_eq!(render(&whole, 0, true, "ss.f"), "09.0");
        // A non-zero fraction keeps the point and trims as before.
        assert_eq!(render(&summer(), 0, true, "ss.FFF"), "09.123");
        assert_eq!(render(&summer(), 0, true, "ss.F"), "09.1");
    }

    // ── The standard path ───────────────────────────────────────────────────

    #[test]
    fn the_standard_single_characters_render_the_probed_patterns() {
        let d = summer();
        // The UTC kind.
        assert_eq!(render(&d, 0, true, "d"), "7/15/2026");
        assert_eq!(render(&d, 0, true, "D"), "Wednesday, July 15, 2026");
        assert_eq!(render(&d, 0, true, "t"), "1:05\u{202F}PM");
        assert_eq!(render(&d, 0, true, "T"), "1:05:09\u{202F}PM");
        assert_eq!(
            render(&d, 0, true, "f"),
            "Wednesday, July 15, 2026 1:05\u{202F}PM"
        );
        assert_eq!(
            render(&d, 0, true, "F"),
            "Wednesday, July 15, 2026 1:05:09\u{202F}PM"
        );
        assert_eq!(render(&d, 0, true, "g"), "7/15/2026 1:05\u{202F}PM");
        assert_eq!(render(&d, 0, true, "G"), "7/15/2026 1:05:09\u{202F}PM");
        assert_eq!(render(&d, 0, true, "m"), "July 15");
        assert_eq!(render(&d, 0, true, "M"), "July 15");
        assert_eq!(render(&d, 0, true, "o"), "2026-07-15T13:05:09.1230000Z");
        assert_eq!(render(&d, 0, true, "O"), "2026-07-15T13:05:09.1230000Z");
        assert_eq!(render(&d, 0, true, "r"), "Wed, 15 Jul 2026 13:05:09 GMT");
        assert_eq!(render(&d, 0, true, "R"), "Wed, 15 Jul 2026 13:05:09 GMT");
        assert_eq!(render(&d, 0, true, "s"), "2026-07-15T13:05:09");
        assert_eq!(render(&d, 0, true, "u"), "2026-07-15 13:05:09Z");
        assert_eq!(
            render(&d, 0, true, "U"),
            "Wednesday, July 15, 2026 1:05:09\u{202F}PM"
        );
        assert_eq!(render(&d, 0, true, "y"), "July 2026");
        assert_eq!(render(&d, 0, true, "Y"), "July 2026");
        // The empty format is the generic pattern: the short date and the
        // long time, designator separator and all.
        assert_eq!(render(&d, 0, true, ""), "7/15/2026 1:05:09\u{202F}PM");
        // The local kind at Berlin summer (+02:00): the local wall clock,
        // which the engine renders as it stands.
        let d_local = at(2026, 7, 15, 15, 5, 9, 123_000_000);
        assert_eq!(render(&d_local, 7200, false, "d"), "7/15/2026");
        assert_eq!(render(&d_local, 7200, false, "t"), "3:05\u{202F}PM");
        assert_eq!(render(&d_local, 7200, false, "T"), "3:05:09\u{202F}PM");
        assert_eq!(
            render(&d_local, 7200, false, "g"),
            "7/15/2026 3:05\u{202F}PM"
        );
        assert_eq!(
            render(&d_local, 7200, false, "G"),
            "7/15/2026 3:05:09\u{202F}PM"
        );
        assert_eq!(
            render(&d_local, 7200, false, "o"),
            "2026-07-15T15:05:09.1230000+02:00"
        );
        // `r` keeps the fields as they stand; `u` appends Z without converting;
        // `U` converts to UTC first (the runtime's own asymmetry, probed).
        assert_eq!(
            render(&d_local, 7200, false, "r"),
            "Wed, 15 Jul 2026 15:05:09 GMT"
        );
        assert_eq!(render(&d_local, 7200, false, "s"), "2026-07-15T15:05:09");
        assert_eq!(render(&d_local, 7200, false, "u"), "2026-07-15 15:05:09Z");
        assert_eq!(
            render(&d_local, 7200, false, "U"),
            "Wednesday, July 15, 2026 1:05:09\u{202F}PM"
        );
        // The winter instant: the 12-hour rollover and the January patterns.
        let winter = at(2026, 1, 15, 0, 5, 7, 0);
        assert_eq!(render(&winter, 0, true, "d"), "1/15/2026");
        assert_eq!(render(&winter, 0, true, "D"), "Thursday, January 15, 2026");
        assert_eq!(render(&winter, 0, true, "t"), "12:05\u{202F}AM");
        assert_eq!(render(&winter, 0, true, "T"), "12:05:07\u{202F}AM");
        assert_eq!(render(&winter, 0, true, "m"), "January 15");
        assert_eq!(render(&winter, 0, true, "y"), "January 2026");
        assert_eq!(
            render(&winter, 0, true, "o"),
            "2026-01-15T00:05:07.0000000Z"
        );
        assert_eq!(
            render(&winter, 0, true, "r"),
            "Thu, 15 Jan 2026 00:05:07 GMT"
        );
        // The fifth-of-month instant: unpadded month and day.
        let fifth = at(2026, 7, 5, 9, 6, 7, 0);
        assert_eq!(render(&fifth, 0, true, "d"), "7/5/2026");
        assert_eq!(render(&fifth, 0, true, "h:mm:ss tt"), "9:06:07 AM");
    }

    // ── The bodies on the UTC branch (no zone involved) ─────────────────────

    /// The bytes one `format_time` call answered, or a panic naming the
    /// variant that is not the string one. The shout and kill variants are
    /// this row's own (Q353 added them to the boundary for the osAES calls);
    /// a local-time call answers neither, so each names itself in the panic
    /// like the other two non-string variants.
    fn answered(outcome: Outcome) -> Vec<u8> {
        match outcome {
            Outcome::Str(bytes) => bytes,
            Outcome::Int(value) => panic!("the call answered the integer {value}"),
            Outcome::Throw(text) => panic!("the call threw: {text}"),
            Outcome::Shout(text) => panic!("the call shouted: {text}"),
            Outcome::Kill(text) => panic!("the call was killed: {text}"),
        }
    }

    #[test]
    fn the_utc_branch_renders_without_a_zone() {
        // 2026-03-29 01:00:00 UTC, the Berlin switch instant.
        assert_eq!(
            answered(format_time(1_774_746_000, 1, b"")),
            b"2026-03-29 01:00:00"
        );
        // Any value but 0 takes the UTC branch (the pin's `== 0` test).
        assert_eq!(
            answered(format_time(1_774_746_000, 2, b"yyyy-MM-dd HH:mm:ss")),
            b"2026-03-29 01:00:00"
        );
        // The default format stands in for the empty one.
        assert_eq!(answered(format_time(0, 1, b"")), b"1970-01-01 00:00:00");
        // The int32 span's ends.
        assert_eq!(
            answered(format_time(i32::MAX, 1, b"yyyy-MM-dd")),
            b"2038-01-19"
        );
        assert_eq!(
            answered(format_time(i32::MIN, 1, b"yyyy-MM-dd")),
            b"1901-12-13"
        );
    }

    #[test]
    fn the_throw_reaches_the_caller_as_its_text() {
        // The death case the recording's kill run holds.
        let Outcome::Throw(text) = format_time(0, 0, b"yyyy'unclosed") else {
            panic!("the death case did not throw");
        };
        assert_eq!(text, super::QUOTE_THROW);
        let Outcome::Throw(text) = format_time(0, 1, b"H") else {
            panic!("the single H did not throw");
        };
        assert_eq!(text, super::FORMAT_THROW);
    }

    #[test]
    fn the_live_bodies_answer_inside_their_range() {
        // The zone itself is asserted under the fixed TZ in the replay test;
        // here the shapes hold on whatever zone the host resolves.
        let offset = super::get_local_time_offset();
        assert!(
            (-43200..=50400).contains(&offset),
            "the host offset {offset} is outside every real zone's"
        );
        let local = super::get_local_time();
        let now = Utc::now().timestamp() as i32;
        assert!(
            (local - offset - now).abs() <= 2,
            "the live local reading {local} minus its offset is not now"
        );
    }
}

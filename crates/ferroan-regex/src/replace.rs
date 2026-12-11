// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexReplacement.cs
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexParser.cs
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `$` substitutions for `Regex.Replace`.
//!
//! [`replace`] follows `Regex.Replace(input, replacement, count, startat)`.
//! The pattern is parsed first, then the replacement. A count below -1 is
//! refused after those checks and before the start check. A count of 0
//! returns the subject after the pattern and the replacement have been
//! parsed, and it does not search. A count of -1 replaces every match.
//! [`replace`] and [`replace_timeout`] share one 250 ms deadline across every
//! match in the call. A timeout ends that loop. A replacement longer than
//! 65,536 UTF-16 code units is refused before it is copied, and the built
//! text stops at that same length. The script wrapper's negative start stays
//! outside this function.

use std::time::Duration;

use crate::Parsed;
use crate::r#match::{self, MatchError, START_MESSAGE};
use crate::names::is_boundary_word;

const MAX_DIV_10: i32 = i32::MAX / 10;
const MAX_MOD_10: i32 = i32::MAX % 10;
const GROUP_NUMBER: &str =
    "Quantifier and capture group numbers must be less than or equal to Int32.MaxValue.";

const COUNT_MESSAGE: &str = "Count cannot be less than -1. (Parameter 'count')";

/// Replace matches of `pattern` in `subject`.
///
/// `count` is the `Regex.Replace` count. `start` is a UTF-16 index. The
/// subject before `start` is copied unchanged. The pattern is parsed before
/// the replacement, and both run before the count and start checks. The
/// replacement length is refused before the `$` scan, and the subject length
/// is refused before the subject is copied. A count of 0 returns `subject`
/// after those checks and does not search. A pattern, a subject and a
/// replacement are outside input, so this call uses the same shared 250 ms
/// deadline as [`replace_timeout`].
///
/// # Errors
///
/// Returns [`MatchError::Argument`] when `count` is below -1 or `start` is
/// past the subject, [`MatchError::Invalid`] when `pattern` does not parse or
/// a `$` group number overflows, [`MatchError::Limit`] when `pattern`, the
/// subject, the replacement or the result exceeds its cap,
/// [`MatchError::Unsupported`] when the pattern contains a balancing group or
/// the result is not Unicode scalar values, and [`MatchError::Timeout`] with
/// `RegexMatchTimeoutException.Message` when the shared deadline passes. An
/// invalid pattern is reported before a long subject. A long replacement is
/// reported before the count.
pub fn replace(
    pattern: &str,
    subject: &str,
    replacement: &str,
    count: i32,
    start: usize,
) -> Result<String, MatchError> {
    replace_timeout(pattern, subject, replacement, count, start)
}

/// Replace matches, stopped at one 250 ms deadline for the whole call.
///
/// `osReplaceString` builds the pattern with `ScriptRegex.Create` and calls
/// `Regex.Replace`. That call shares one deadline across every match. The
/// clock starts after the pattern parse, the replacement check, the subject
/// copy and the count and start checks. A count of 0 returns `subject` and
/// does not start it. The subject is copied only after its length is inside
/// the cap.
/// Each search reads that deadline, including one that takes fewer than
/// 1,024 steps.
///
/// # Errors
///
/// Returns the same errors as [`replace`].
pub fn replace_timeout(
    pattern: &str,
    subject: &str,
    replacement: &str,
    count: i32,
    start: usize,
) -> Result<String, MatchError> {
    replace_at(
        pattern,
        subject,
        replacement,
        count,
        start,
        Some(r#match::MATCH_TIMEOUT),
    )
}

fn replace_at(
    pattern: &str,
    subject: &str,
    replacement: &str,
    count: i32,
    start: usize,
    timeout: Option<Duration>,
) -> Result<String, MatchError> {
    let (parsed, slots) = r#match::prepare(pattern)?;
    check_replacement(replacement)?;
    if count < -1 {
        return Err(MatchError::Argument {
            message: COUNT_MESSAGE.to_owned(),
        });
    }
    let units = r#match::encode_subject(subject)?;
    if start > units.len() {
        return Err(MatchError::Argument {
            message: START_MESSAGE.to_owned(),
        });
    }
    if count == 0 {
        return Ok(subject.to_owned());
    }
    let mut clock = r#match::SharedDeadline::start(timeout, r#match::MatchBound::DEFAULT);
    let mut out = Vec::new();
    let mut cursor = 0usize;
    let mut pos = start;
    let mut anchor = start;
    let mut left = count;
    loop {
        if left == 0 {
            break;
        }
        // A timeout ends the whole replacement. Later matches are not run.
        let Some(span) = r#match::next_span(&parsed, &units, slots, pos, anchor, &mut clock)?
        else {
            break;
        };
        if let Some(gap) = units.get(cursor..span.start) {
            grow(&mut out, gap)?;
        }
        substitute(&parsed, &units, &span, replacement, &mut out)?;
        cursor = span.end;
        if left > 0 {
            left -= 1;
        }
        if span.end == span.start {
            anchor = span.end;
            if span.end >= units.len() {
                break;
            }
            pos = span.end.saturating_add(1);
        } else {
            anchor = span.end;
            pos = span.end;
        }
    }
    if let Some(rest) = units.get(cursor..) {
        grow(&mut out, rest)?;
    }
    String::from_utf16(&out).map_err(|_| MatchError::Unsupported)
}

fn grow(out: &mut Vec<u16>, extra: &[u16]) -> Result<(), MatchError> {
    let next = u64::try_from(out.len())
        .unwrap_or(u64::MAX)
        .saturating_add(u64::try_from(extra.len()).unwrap_or(u64::MAX));
    let configured = u64::from(crate::OUTPUT_CHAR_LIMIT);
    if next > configured {
        return Err(r#match::char_limit(
            ferroan_diag::REGEX_OUTPUT_CHARS,
            configured,
            next,
            "regex.output",
        ));
    }
    out.extend_from_slice(extra);
    Ok(())
}

fn substitute(
    parsed: &Parsed,
    units: &[u16],
    span: &r#match::MatchSpan,
    replacement: &str,
    out: &mut Vec<u16>,
) -> Result<(), MatchError> {
    let chars: Vec<char> = replacement.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let Some(ch) = chars.get(index).copied() else {
            break;
        };
        if ch != '$' {
            push_char(out, ch)?;
            index += 1;
            continue;
        }
        let Some(next) = chars.get(index + 1).copied() else {
            push_dollar(out)?;
            break;
        };
        match next {
            '$' => {
                push_dollar(out)?;
                index += 2;
            }
            '&' => {
                push_group(parsed, out, units, span, 0)?;
                index += 2;
            }
            '`' => {
                if let Some(prefix) = units.get(..span.start) {
                    grow(out, prefix)?;
                }
                index += 2;
            }
            '\'' => {
                if let Some(suffix) = units.get(span.end..) {
                    grow(out, suffix)?;
                }
                index += 2;
            }
            '+' => {
                push_group(parsed, out, units, span, highest(parsed))?;
                index += 2;
            }
            '_' => {
                grow(out, units)?;
                index += 2;
            }
            '{' => {
                index = push_braced(parsed, units, span, &chars, index, out)?;
            }
            _ if next.is_ascii_digit() => {
                index = push_number(parsed, units, span, &chars, index, out)?;
            }
            _ => {
                push_dollar(out)?;
                index += 1;
            }
        }
    }
    Ok(())
}

fn push_dollar(out: &mut Vec<u16>) -> Result<(), MatchError> {
    grow(out, &[u16::from(b'$')])
}

fn push_braced(
    parsed: &Parsed,
    units: &[u16],
    span: &r#match::MatchSpan,
    chars: &[char],
    index: usize,
    out: &mut Vec<u16>,
) -> Result<usize, MatchError> {
    // `${` scans a decimal or a word name. `}` has to be the next character.
    // Anything else writes `$` and resumes at `{`, so a later `$` still substitutes.
    let body_at = index.saturating_add(2);
    let Some(first) = chars.get(body_at).copied() else {
        push_dollar(out)?;
        return Ok(index + 1);
    };
    if first.is_ascii_digit() {
        let mut cursor = body_at;
        while chars.get(cursor).is_some_and(char::is_ascii_digit) {
            cursor += 1;
        }
        let text: String = chars.get(body_at..cursor).unwrap_or(&[]).iter().collect();
        if chars.get(cursor).copied() == Some('}')
            && let Some(number) = parse_number(&text)
            && defined(parsed, number)
        {
            push_group(parsed, out, units, span, number)?;
            return Ok(cursor + 1);
        }
        push_dollar(out)?;
        return Ok(index + 1);
    }
    if boundary_word(first) {
        let mut cursor = body_at;
        while chars.get(cursor).copied().is_some_and(boundary_word) {
            cursor += 1;
        }
        let name: String = chars.get(body_at..cursor).unwrap_or(&[]).iter().collect();
        if chars.get(cursor).copied() == Some('}')
            && let Some(number) = slot_for_name(parsed, &name)
        {
            push_group(parsed, out, units, span, number)?;
            return Ok(cursor + 1);
        }
    }
    push_dollar(out)?;
    Ok(index + 1)
}

fn push_number(
    parsed: &Parsed,
    units: &[u16],
    span: &r#match::MatchSpan,
    chars: &[char],
    index: usize,
    out: &mut Vec<u16>,
) -> Result<usize, MatchError> {
    let digits_at = index.saturating_add(1);
    let mut length = 0;
    while chars
        .get(digits_at + length)
        .is_some_and(char::is_ascii_digit)
    {
        length += 1;
    }
    let text: String = chars
        .get(digits_at..digits_at + length)
        .unwrap_or(&[])
        .iter()
        .collect();
    if let Some(number) = parse_number(&text)
        && defined(parsed, number)
    {
        push_group(parsed, out, units, span, number)?;
        return Ok(digits_at + length);
    }
    push_dollar(out)?;
    Ok(index + 1)
}

fn push_group(
    parsed: &Parsed,
    out: &mut Vec<u16>,
    units: &[u16],
    span: &r#match::MatchSpan,
    number: i32,
) -> Result<(), MatchError> {
    let Some(slot) = parsed
        .group_numbers()
        .iter()
        .position(|&slot| slot == number)
    else {
        return Ok(());
    };
    let Some(Some((start, end))) = span.caps.get(slot).copied() else {
        return Ok(());
    };
    if let Some(slice) = units.get(start..end) {
        grow(out, slice)?;
    }
    Ok(())
}

fn push_char(out: &mut Vec<u16>, ch: char) -> Result<(), MatchError> {
    let mut buf = [0; 2];
    grow(out, ch.encode_utf16(&mut buf))
}

fn highest(parsed: &Parsed) -> i32 {
    parsed.group_numbers().iter().copied().max().unwrap_or(0)
}

fn defined(parsed: &Parsed, number: i32) -> bool {
    parsed.group_numbers().contains(&number)
}

fn slot_for_name(parsed: &Parsed, name: &str) -> Option<i32> {
    let mut found = None;
    for (number, group_name) in parsed
        .group_numbers()
        .iter()
        .copied()
        .zip(parsed.group_names())
    {
        if group_name == name {
            found = Some(number);
        }
    }
    found
}

fn parse_number(text: &str) -> Option<i32> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut value: i32 = 0;
    for byte in text.bytes() {
        value = value.checked_mul(10)?.checked_add(i32::from(byte - b'0'))?;
    }
    Some(value)
}

fn is_ascii_digit_unit(unit: u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(&unit)
}

fn is_dollar_special(unit: u16) -> bool {
    unit == u16::from(b'$')
        || unit == u16::from(b'&')
        || unit == u16::from(b'`')
        || unit == u16::from(b'\'')
        || unit == u16::from(b'+')
        || unit == u16::from(b'_')
}

fn boundary_word(ch: char) -> bool {
    let mut buf = [0u16; 2];
    let encoded = ch.encode_utf16(&mut buf);
    encoded.len() == 1 && is_boundary_word(encoded[0])
}

/// `RegexParser.ScanReplacement` refuses a `$` group number that does not fit
/// in `Int32`, including when the count is 0. Other `$` forms are checked
/// again while substituting.
fn check_replacement(replacement: &str) -> Result<(), MatchError> {
    let observed = r#match::utf16_len(replacement);
    let configured = u64::from(crate::REPLACEMENT_CHAR_LIMIT);
    if observed > configured {
        return Err(r#match::char_limit(
            ferroan_diag::REGEX_REPLACEMENT_CHARS,
            configured,
            observed,
            "regex.replacement",
        ));
    }
    let units: Vec<u16> = replacement.encode_utf16().collect();
    let mut pos = 0usize;
    while pos < units.len() {
        if units[pos] != u16::from(b'$') {
            pos += 1;
            continue;
        }
        pos += 1;
        if pos >= units.len() {
            break;
        }
        let backpos = pos;
        let mut ch = units[pos];
        let angled = ch == u16::from(b'{') && pos + 1 < units.len();
        if angled {
            pos += 1;
            ch = units[pos];
        }
        if is_ascii_digit_unit(ch) {
            scan_decimal(&units, &mut pos, replacement)?;
            if angled && pos < units.len() && units[pos] == u16::from(b'}') {
                pos += 1;
            } else if angled {
                pos = backpos;
            }
        } else if angled && is_boundary_word(ch) {
            while pos < units.len() && is_boundary_word(units[pos]) {
                pos += 1;
            }
            if pos < units.len() && units[pos] == u16::from(b'}') {
                pos += 1;
            } else {
                pos = backpos;
            }
        } else if !angled && is_dollar_special(ch) {
            pos += 1;
        } else {
            pos = backpos;
        }
    }
    Ok(())
}

fn scan_decimal(units: &[u16], pos: &mut usize, replacement: &str) -> Result<i32, MatchError> {
    let mut value: i32 = 0;
    while *pos < units.len() {
        let digit = units[*pos].wrapping_sub(u16::from(b'0'));
        if digit > 9 {
            break;
        }
        *pos += 1;
        if value > MAX_DIV_10 || (value == MAX_DIV_10 && i32::from(digit) > MAX_MOD_10) {
            let offset = *pos;
            return Err(MatchError::Invalid {
                message: format!(
                    "Invalid pattern '{replacement}' at offset {offset}. {GROUP_NUMBER}"
                ),
            });
        }
        value = value * 10 + i32::from(digit);
    }
    Ok(value)
}

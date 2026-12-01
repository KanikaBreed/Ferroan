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
// SPDX-License-Identifier: GPL-3.0-or-later

//! `$` substitutions for `Regex.Replace`.
//!
//! [`replace`] follows `Regex.Replace(input, replacement, count, startat)`.
//! A count of 0 returns the subject. A count of -1 replaces every match. A
//! count below -1 is refused with .NET's message. The script wrapper's
//! negative start stays outside this function.

use crate::Parsed;
use crate::r#match::{self, MatchError, START_MESSAGE};

const COUNT_MESSAGE: &str = "Count cannot be less than -1. (Parameter 'count')";

/// Replace matches of `pattern` in `subject`.
///
/// `count` is the `Regex.Replace` count. `start` is a UTF-16 index. The
/// subject before `start` is copied unchanged.
///
/// # Errors
///
/// Returns [`MatchError::Argument`] when `count` is below -1 or `start` is
/// past the subject, [`MatchError::Invalid`] or [`MatchError::Limit`] when
/// `pattern` does not parse, and [`MatchError::Unsupported`] when the pattern
/// contains a balancing group or the result is not Unicode scalar values.
pub fn replace(
    pattern: &str,
    subject: &str,
    replacement: &str,
    count: i32,
    start: usize,
) -> Result<String, MatchError> {
    if count < -1 {
        return Err(MatchError::Argument {
            message: COUNT_MESSAGE.to_owned(),
        });
    }
    let units: Vec<u16> = subject.encode_utf16().collect();
    if start > units.len() {
        return Err(MatchError::Argument {
            message: START_MESSAGE.to_owned(),
        });
    }
    if count == 0 {
        return Ok(subject.to_owned());
    }
    let (parsed, slots) = r#match::prepare(pattern)?;
    let mut out = Vec::new();
    let mut cursor = 0usize;
    let mut pos = start;
    let mut anchor = start;
    let mut left = count;
    loop {
        if left == 0 {
            break;
        }
        let Some(span) = r#match::next_span(&parsed, &units, slots, pos, anchor)? else {
            break;
        };
        if let Some(gap) = units.get(cursor..span.start) {
            out.extend_from_slice(gap);
        }
        substitute(&parsed, &units, &span, replacement, &mut out);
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
        out.extend_from_slice(rest);
    }
    String::from_utf16(&out).map_err(|_| MatchError::Unsupported)
}

fn substitute(
    parsed: &Parsed,
    units: &[u16],
    span: &r#match::MatchSpan,
    replacement: &str,
    out: &mut Vec<u16>,
) {
    let chars: Vec<char> = replacement.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let Some(ch) = chars.get(index).copied() else {
            break;
        };
        if ch != '$' {
            push_char(out, ch);
            index += 1;
            continue;
        }
        let Some(next) = chars.get(index + 1).copied() else {
            out.push(u16::from(b'$'));
            break;
        };
        match next {
            '$' => {
                out.push(u16::from(b'$'));
                index += 2;
            }
            '&' => {
                push_group(out, units, span, 0);
                index += 2;
            }
            '`' => {
                if let Some(prefix) = units.get(..span.start) {
                    out.extend_from_slice(prefix);
                }
                index += 2;
            }
            '\'' => {
                if let Some(suffix) = units.get(span.end..) {
                    out.extend_from_slice(suffix);
                }
                index += 2;
            }
            '+' => {
                push_group(out, units, span, highest(parsed));
                index += 2;
            }
            '_' => {
                out.extend_from_slice(units);
                index += 2;
            }
            '{' => {
                index = push_braced(parsed, units, span, &chars, index, out);
            }
            _ if next.is_ascii_digit() => {
                index = push_number(parsed, units, span, &chars, index, out);
            }
            _ => {
                out.push(u16::from(b'$'));
                index += 1;
            }
        }
    }
}

fn push_braced(
    parsed: &Parsed,
    units: &[u16],
    span: &r#match::MatchSpan,
    chars: &[char],
    index: usize,
    out: &mut Vec<u16>,
) -> usize {
    let body_at = index.saturating_add(2);
    let Some(relative) = chars
        .get(body_at..)
        .and_then(|rest| rest.iter().position(|ch| *ch == '}'))
    else {
        out.push(u16::from(b'$'));
        return index + 1;
    };
    let body_end = body_at.saturating_add(relative);
    let body: String = chars.get(body_at..body_end).unwrap_or(&[]).iter().collect();
    let next = body_end.saturating_add(1);
    if let Some(number) = parse_number(&body) {
        if defined(parsed, number) {
            push_group(out, units, span, number);
            return next;
        }
    } else if let Some(number) = slot_for_name(parsed, &body) {
        push_group(out, units, span, number);
        return next;
    }
    out.push(u16::from(b'$'));
    out.push(u16::from(b'{'));
    for ch in body.chars() {
        push_char(out, ch);
    }
    out.push(u16::from(b'}'));
    next
}

fn push_number(
    parsed: &Parsed,
    units: &[u16],
    span: &r#match::MatchSpan,
    chars: &[char],
    index: usize,
    out: &mut Vec<u16>,
) -> usize {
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
        push_group(out, units, span, number);
        return digits_at + length;
    }
    out.push(u16::from(b'$'));
    index + 1
}

fn push_group(out: &mut Vec<u16>, units: &[u16], span: &r#match::MatchSpan, number: i32) {
    let Ok(slot) = usize::try_from(number) else {
        return;
    };
    let Some(Some((start, end))) = span.caps.get(slot).copied() else {
        return;
    };
    if let Some(slice) = units.get(start..end) {
        out.extend_from_slice(slice);
    }
}

fn push_char(out: &mut Vec<u16>, ch: char) {
    let mut buf = [0; 2];
    out.extend_from_slice(ch.encode_utf16(&mut buf));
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

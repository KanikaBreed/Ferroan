// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Private.CoreLib/src/System/Number.Formatting.cs
//     FormatFloat custom precision, FormatInt32, Int32ToNumber
//   src/libraries/Common/src/System/Number.Formatting.Common.cs
//     NumberToStringFormat, RoundNumber, FindSection, FormatExponent
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Custom numeric patterns for en-US.
//!
//! A 64-bit float is first spelled with 15 significant digits and a 32-bit
//! float with 7, the custom-format precision for that width, and then rounded
//! again with the pattern's digit `>= 5` rule. An integer uses its exact
//! decimal digits. Zero, percent, permille and trailing commas select the
//! section and the scale the way `NumberToStringFormat` does. The symbols are
//! en-US: `.` `,` `%` `‰` `-` `+`. A pattern character outside the BMP is
//! copied as UTF-16 units, the way `AppendUnknownChar` does.

use crate::{FORMAT_OUTPUT_LIMIT, FormatError};

const CUSTOM_DIGITS: u32 = 15;
const CUSTOM_SINGLE_DIGITS: u32 = 7;
const GROUP_SIZE: i32 = 3;

struct Buffer {
    digits: Vec<u8>,
    scale: i32,
    negative: bool,
    floating: bool,
}

impl Buffer {
    fn get(&self, index: usize) -> u8 {
        self.digits.get(index).copied().unwrap_or(0)
    }
}

struct Pattern {
    digit_count: i32,
    decimal_pos: i32,
    first_digit: i32,
    last_digit: i32,
    scientific: bool,
    thousand_seps: bool,
    scale_adjust: i32,
}

pub(super) fn format_integer(value: i32, format: &str) -> Result<String, FormatError> {
    let negative = value < 0;
    let text = value.unsigned_abs().to_string();
    let scale = i32::try_from(text.len()).unwrap_or(i32::MAX);
    format_buffer(
        Buffer {
            digits: text.into_bytes(),
            scale,
            negative,
            floating: false,
        },
        format,
    )
}

pub(super) fn format_float(value: f64, format: &str) -> Result<String, FormatError> {
    format_wide(value, format, CUSTOM_DIGITS)
}

pub(super) fn format_single(value: f32, format: &str) -> Result<String, FormatError> {
    format_wide(f64::from(value), format, CUSTOM_SINGLE_DIGITS)
}

fn format_wide(value: f64, format: &str, precision: u32) -> Result<String, FormatError> {
    if value == 0.0 {
        return format_buffer(
            Buffer {
                digits: Vec::new(),
                scale: 0,
                negative: value.is_sign_negative(),
                floating: true,
            },
            format,
        );
    }
    let (sig, exp2) = super::decompose(value)?;
    let exponent = super::floor_log10(sig, exp2)?;
    let (digits, exp) = super::round_digits(sig, exp2, exponent, precision)?;
    let mut bytes = digits.into_bytes();
    while bytes.last() == Some(&b'0') {
        bytes.pop();
    }
    let Some(scale) = exp.checked_add(1) else {
        return Err(FormatError::Internal);
    };
    format_buffer(
        Buffer {
            digits: bytes,
            scale,
            negative: value.is_sign_negative(),
            floating: true,
        },
        format,
    )
}

fn format_buffer(mut number: Buffer, format: &str) -> Result<String, FormatError> {
    let units: Vec<u16> = format.encode_utf16().collect();
    let mut section = find_section(
        &units,
        if number.get(0) == 0 {
            2
        } else if number.negative {
            1
        } else {
            0
        },
    );
    let pattern = loop {
        let pattern = scan_pattern(&units, section);
        if number.get(0) != 0 {
            let Some(scale) = number.scale.checked_add(pattern.scale_adjust) else {
                return Err(FormatError::Internal);
            };
            number.scale = scale;
            let pos = if pattern.scientific {
                pattern.digit_count
            } else {
                number
                    .scale
                    .checked_add(pattern.digit_count)
                    .and_then(|sum| sum.checked_sub(pattern.decimal_pos))
                    .ok_or(FormatError::Internal)?
            };
            round_number(&mut number, pos)?;
            if number.get(0) == 0 {
                let zero = find_section(&units, 2);
                if zero != section {
                    section = zero;
                    continue;
                }
            }
        } else if !number.floating {
            number.negative = false;
            number.scale = 0;
        } else {
            number.scale = 0;
        }
        break pattern;
    };
    let first_digit = if pattern.first_digit < pattern.decimal_pos {
        pattern.decimal_pos - pattern.first_digit
    } else {
        0
    };
    let last_digit = if pattern.last_digit > pattern.decimal_pos {
        pattern.decimal_pos - pattern.last_digit
    } else {
        0
    };
    let (dig_pos, adjust) = if pattern.scientific {
        (pattern.decimal_pos, 0)
    } else {
        let dig_pos = number.scale.max(pattern.decimal_pos);
        let Some(adjust) = number.scale.checked_sub(pattern.decimal_pos) else {
            return Err(FormatError::Internal);
        };
        (dig_pos, adjust)
    };
    let groups = if pattern.thousand_seps {
        group_positions(dig_pos, adjust, first_digit)?
    } else {
        Vec::new()
    };
    emit(
        &units,
        section,
        &number,
        &pattern,
        first_digit,
        last_digit,
        dig_pos,
        adjust,
        &groups,
    )
}

/// `while (++src < len && p[src] == '0')` in the first walk and in `FormatExponent`.
fn skip_exponent_marker(format: &[u16], src: &mut usize) {
    loop {
        *src += 1;
        if *src >= format.len() || format[*src] != u16::from(b'0') {
            break;
        }
    }
}

fn scientific_marker(format: &[u16], src: usize) -> bool {
    (src < format.len() && format[src] == u16::from(b'0'))
        || (src + 1 < format.len()
            && (format[src] == u16::from(b'+') || format[src] == u16::from(b'-'))
            && format[src + 1] == u16::from(b'0'))
}

/// `NumberToStringFormat`'s first walk, including the exponent skip.
fn scan_pattern(format: &[u16], section: usize) -> Pattern {
    let mut digit_count = 0i32;
    let mut decimal_pos = -1i32;
    let mut first_digit = i32::MAX;
    let mut last_digit = 0i32;
    let mut scientific = false;
    let mut thousand_pos = -1i32;
    let mut thousand_count = 0i32;
    let mut thousand_seps = false;
    let mut scale_adjust = 0i32;
    let mut src = section;
    while src < format.len() {
        let ch = format[src];
        src += 1;
        if ch == 0 || ch == u16::from(b';') {
            break;
        }
        match ch {
            c if c == u16::from(b'#') => digit_count += 1,
            c if c == u16::from(b'0') => {
                if first_digit == i32::MAX {
                    first_digit = digit_count;
                }
                digit_count += 1;
                last_digit = digit_count;
            }
            c if c == u16::from(b'.') => {
                if decimal_pos < 0 {
                    decimal_pos = digit_count;
                }
            }
            c if c == u16::from(b',') => {
                if digit_count > 0 && decimal_pos < 0 {
                    if thousand_pos >= 0 {
                        if thousand_pos == digit_count {
                            thousand_count += 1;
                            continue;
                        }
                        thousand_seps = true;
                    }
                    thousand_pos = digit_count;
                    thousand_count = 1;
                }
            }
            c if c == u16::from(b'%') => scale_adjust += 2,
            0x2030 => scale_adjust += 3,
            c if c == u16::from(b'\'') || c == u16::from(b'"') => {
                while src < format.len() && format[src] != 0 {
                    let cur = format[src];
                    src += 1;
                    if cur == ch {
                        break;
                    }
                }
            }
            c if c == u16::from(b'\\') => {
                if src < format.len() && format[src] != 0 {
                    src += 1;
                }
            }
            c if (c == u16::from(b'E') || c == u16::from(b'e'))
                && scientific_marker(format, src) =>
            {
                skip_exponent_marker(format, &mut src);
                scientific = true;
            }
            _ => {}
        }
    }
    if decimal_pos < 0 {
        decimal_pos = digit_count;
    }
    if thousand_pos >= 0 {
        if thousand_pos == decimal_pos {
            scale_adjust -= thousand_count * 3;
        } else {
            thousand_seps = true;
        }
    }
    Pattern {
        digit_count,
        decimal_pos,
        first_digit,
        last_digit,
        scientific,
        thousand_seps,
        scale_adjust,
    }
}

fn round_number(number: &mut Buffer, pos: i32) -> Result<(), FormatError> {
    let mut index = 0usize;
    if pos > 0 {
        let pos_usize = usize::try_from(pos).unwrap_or(usize::MAX);
        while index < pos_usize && number.get(index) != 0 {
            index += 1;
        }
    }
    let at_cut = i32::try_from(index).unwrap_or(i32::MAX) == pos;
    if at_cut && number.get(index) >= b'5' {
        while index > 0 && number.get(index - 1) == b'9' {
            index -= 1;
        }
        if index > 0 {
            number.digits[index - 1] = number.digits[index - 1].saturating_add(1);
            number.digits.truncate(index);
        } else {
            number.scale = number.scale.checked_add(1).ok_or(FormatError::Internal)?;
            number.digits.clear();
            number.digits.push(b'1');
        }
    } else {
        while index > 0 && number.get(index - 1) == b'0' {
            index -= 1;
        }
        number.digits.truncate(index);
        if index == 0 {
            if !number.floating {
                number.negative = false;
            }
            number.scale = 0;
        }
    }
    Ok(())
}

fn find_section(format: &[u16], mut section: i32) -> usize {
    if section == 0 {
        return 0;
    }
    let mut src = 0usize;
    loop {
        if src >= format.len() {
            return 0;
        }
        let ch = format[src];
        src += 1;
        if ch == u16::from(b'\'') || ch == u16::from(b'"') {
            while src < format.len() && format[src] != 0 {
                let cur = format[src];
                src += 1;
                if cur == ch {
                    break;
                }
            }
        } else if ch == u16::from(b'\\') {
            if src < format.len() && format[src] != 0 {
                src += 1;
            }
        } else if ch == u16::from(b';') {
            section -= 1;
            if section != 0 {
                continue;
            }
            if src < format.len() && format[src] != 0 && format[src] != u16::from(b';') {
                return src;
            }
            return 0;
        } else if ch == 0 {
            return 0;
        }
    }
}

fn group_positions(dig_pos: i32, adjust: i32, first_digit: i32) -> Result<Vec<i32>, FormatError> {
    let mut positions = Vec::new();
    let mut group_total = GROUP_SIZE;
    let group_size = GROUP_SIZE;
    let total_digits = dig_pos + if adjust < 0 { adjust } else { 0 };
    let mut num_digits = first_digit.max(total_digits);
    while num_digits > group_total {
        if group_size == 0 {
            break;
        }
        if positions.len() >= usize::try_from(FORMAT_OUTPUT_LIMIT).unwrap_or(0) {
            return Err(output_limit(
                u64::from(FORMAT_OUTPUT_LIMIT).saturating_add(1),
            ));
        }
        positions.push(group_total);
        let Some(next) = group_total.checked_add(group_size) else {
            return Err(FormatError::Internal);
        };
        group_total = next;
        num_digits = first_digit.max(total_digits);
    }
    Ok(positions)
}

#[allow(clippy::too_many_arguments)]
fn emit(
    format: &[u16],
    section: usize,
    number: &Buffer,
    pattern: &Pattern,
    first_digit: i32,
    last_digit: i32,
    mut dig_pos: i32,
    mut adjust: i32,
    groups: &[i32],
) -> Result<String, FormatError> {
    let mut out = Vec::new();
    let mut units = 0u64;
    if number.negative && section == 0 && number.scale != 0 {
        push_char(&mut out, &mut units, '-')?;
    }
    let mut src = section;
    let mut cur = 0usize;
    let mut group_at = groups.len() as i32 - 1;
    let mut decimal_written = false;
    let mut scientific = pattern.scientific;
    while src < format.len() {
        let ch = format[src];
        src += 1;
        if ch == 0 || ch == u16::from(b';') {
            break;
        }
        if adjust > 0 && matches_digit_or_dot(ch) {
            while adjust > 0 {
                let digit = take_digit(number, &mut cur);
                push_char(&mut out, &mut units, digit)?;
                push_group(
                    &mut out,
                    &mut units,
                    pattern,
                    groups,
                    &mut group_at,
                    dig_pos,
                )?;
                dig_pos -= 1;
                adjust -= 1;
            }
        }
        match ch {
            c if c == u16::from(b'#') || c == u16::from(b'0') => {
                let shown = if adjust < 0 {
                    adjust += 1;
                    if dig_pos <= first_digit { '0' } else { '\0' }
                } else if cur < number.digits.len() {
                    let digit = number.digits[cur];
                    cur += 1;
                    char::from(digit)
                } else if dig_pos > last_digit {
                    '0'
                } else {
                    '\0'
                };
                if shown != '\0' {
                    push_char(&mut out, &mut units, shown)?;
                    push_group(
                        &mut out,
                        &mut units,
                        pattern,
                        groups,
                        &mut group_at,
                        dig_pos,
                    )?;
                }
                dig_pos -= 1;
            }
            c if c == u16::from(b'.') => {
                if dig_pos == 0 && !decimal_written {
                    let more = cur < number.digits.len() && number.digits[cur] != 0;
                    if last_digit < 0 || (pattern.decimal_pos < pattern.digit_count && more) {
                        push_char(&mut out, &mut units, '.')?;
                        decimal_written = true;
                    }
                }
            }
            0x2030 => push_char(&mut out, &mut units, '\u{2030}')?,
            c if c == u16::from(b'%') => push_char(&mut out, &mut units, '%')?,
            c if c == u16::from(b',') => {}
            c if c == u16::from(b'\'') || c == u16::from(b'"') => {
                while src < format.len() && format[src] != 0 && format[src] != ch {
                    push_unit(&mut out, &mut units, format[src])?;
                    src += 1;
                }
                if src < format.len() && format[src] != 0 {
                    src += 1;
                }
            }
            c if c == u16::from(b'\\') => {
                if src < format.len() && format[src] != 0 {
                    push_unit(&mut out, &mut units, format[src])?;
                    src += 1;
                }
            }
            c if c == u16::from(b'E') || c == u16::from(b'e') => {
                emit_exponent(
                    &mut out,
                    &mut units,
                    format,
                    &mut src,
                    number,
                    pattern,
                    &mut scientific,
                    ch,
                )?;
            }
            _ => push_unit(&mut out, &mut units, ch)?,
        }
    }
    if number.negative && section == 0 && number.scale == 0 && !out.is_empty() {
        let next = units.saturating_add(1);
        if next > u64::from(FORMAT_OUTPUT_LIMIT) {
            return Err(output_limit(next));
        }
        out.insert(0, u16::from(b'-'));
    }
    match String::from_utf16(&out) {
        Ok(text) => Ok(text),
        Err(_) => Err(FormatError::Internal),
    }
}

fn matches_digit_or_dot(ch: u16) -> bool {
    ch == u16::from(b'#') || ch == u16::from(b'0') || ch == u16::from(b'.')
}

fn take_digit(number: &Buffer, cur: &mut usize) -> char {
    if *cur < number.digits.len() {
        let digit = number.digits[*cur];
        *cur += 1;
        char::from(digit)
    } else {
        '0'
    }
}

fn push_group(
    out: &mut Vec<u16>,
    units: &mut u64,
    pattern: &Pattern,
    groups: &[i32],
    group_at: &mut i32,
    dig_pos: i32,
) -> Result<(), FormatError> {
    if pattern.thousand_seps && dig_pos > 1 && *group_at >= 0 {
        let index = usize::try_from(*group_at).unwrap_or(0);
        if groups.get(index).is_some_and(|pos| dig_pos == pos + 1) {
            push_char(out, units, ',')?;
            *group_at -= 1;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_exponent(
    out: &mut Vec<u16>,
    units: &mut u64,
    format: &[u16],
    src: &mut usize,
    number: &Buffer,
    pattern: &Pattern,
    scientific: &mut bool,
    ch: u16,
) -> Result<(), FormatError> {
    let letter = unit_char(ch)?;
    if *scientific {
        let mut positive_sign = false;
        let mut width = 0i32;
        if *src < format.len() && format[*src] == u16::from(b'0') {
            width += 1;
        } else if *src + 1 < format.len()
            && format[*src] == u16::from(b'+')
            && format[*src + 1] == u16::from(b'0')
        {
            positive_sign = true;
        } else if *src + 1 < format.len()
            && format[*src] == u16::from(b'-')
            && format[*src + 1] == u16::from(b'0')
        {
        } else {
            push_char(out, units, letter)?;
            return Ok(());
        }
        loop {
            *src += 1;
            if *src >= format.len() || format[*src] != u16::from(b'0') {
                break;
            }
            width += 1;
        }
        if width > 10 {
            width = 10;
        }
        let exp = if number.get(0) == 0 {
            0
        } else {
            number.scale - pattern.decimal_pos
        };
        push_exponent(out, units, letter, exp, width, positive_sign)?;
        *scientific = false;
        return Ok(());
    }
    push_char(out, units, letter)?;
    if *src < format.len() && (format[*src] == u16::from(b'+') || format[*src] == u16::from(b'-')) {
        push_unit(out, units, format[*src])?;
        *src += 1;
    }
    while *src < format.len() && format[*src] == u16::from(b'0') {
        push_unit(out, units, format[*src])?;
        *src += 1;
    }
    Ok(())
}

fn push_exponent(
    out: &mut Vec<u16>,
    units: &mut u64,
    letter: char,
    mut exp: i32,
    width: i32,
    positive_sign: bool,
) -> Result<(), FormatError> {
    push_char(out, units, letter)?;
    if exp < 0 {
        push_char(out, units, '-')?;
        exp = exp.checked_neg().ok_or(FormatError::Internal)?;
    } else if positive_sign {
        push_char(out, units, '+')?;
    }
    let text = u32::try_from(exp).unwrap_or(0).to_string();
    let width = usize::try_from(width).unwrap_or(0);
    if text.len() < width {
        for _ in 0..(width - text.len()) {
            push_char(out, units, '0')?;
        }
    }
    for ch in text.chars() {
        push_char(out, units, ch)?;
    }
    Ok(())
}

fn push_unit(out: &mut Vec<u16>, units: &mut u64, unit: u16) -> Result<(), FormatError> {
    let next = units.saturating_add(1);
    if next > u64::from(FORMAT_OUTPUT_LIMIT) {
        return Err(output_limit(next));
    }
    out.push(unit);
    *units = next;
    Ok(())
}

fn push_char(out: &mut Vec<u16>, units: &mut u64, ch: char) -> Result<(), FormatError> {
    let mut encoded = [0u16; 2];
    let piece = ch.encode_utf16(&mut encoded);
    let extra = u64::try_from(piece.len()).unwrap_or(2);
    let next = units.saturating_add(extra);
    if next > u64::from(FORMAT_OUTPUT_LIMIT) {
        return Err(output_limit(next));
    }
    out.extend_from_slice(piece);
    *units = next;
    Ok(())
}

fn unit_char(unit: u16) -> Result<char, FormatError> {
    char::from_u32(u32::from(unit)).ok_or(FormatError::Internal)
}

fn output_limit(observed: u64) -> FormatError {
    ferroan_diag::refuse(
        ferroan_diag::FORMAT_OUTPUT_CHARS,
        ferroan_diag::Kind::Hard,
        u64::from(FORMAT_OUTPUT_LIMIT),
        observed,
        "format.render",
    );
    FormatError::Limit {
        id: ferroan_diag::FORMAT_OUTPUT_CHARS,
    }
}

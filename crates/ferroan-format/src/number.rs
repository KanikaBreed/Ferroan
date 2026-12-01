// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Private.CoreLib/src/System/Number.Formatting.cs
//     FormatFloat, FormatInt32, GetFloatingPointMaxDigitsAndPrecision
//   src/libraries/Common/src/System/Number.Formatting.Common.cs
//     ParseFormatSpecifier, NumberToString, NumberToStringFormat, RoundNumber,
//     FindSection, FormatExponent, FormatFixed, FormatScientific,
//     FormatGeneral, FormatCurrency, FormatNumber, FormatPercent
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Standard numeric specifiers for [`crate::render`].
//!
//! The active patterns are en-US on .NET 10.0.14: currency `$#` and `-$#`,
//! percent `#%` and `-#%`, number `-#`, two currency fraction digits, and
//! three fraction digits for fixed, number and percent. Infinity is `∞`.
//! A float is rounded ties-to-even, including the last digit of its shortest
//! spelling. At a power of two the adjacent floats are not equally spaced, so
//! the rounded decimal can sit outside the round-trip interval while the next
//! decimal of the same length still parses back. Two binary64 magnitudes keep
//! Dragon4's equal-margin spelling, because `1U << 52` is a shift of a C#
//! `uint` and the count is masked to five bits. A 32-bit float uses the same
//! search with at most nine digits, where that margin test is intact. A
//! 32-bit integer rounds ties away from zero. A text argument is borrowed:
//! the output budget is applied before that text is copied. A custom pattern
//! is `NumberToStringFormat` under the same en-US symbols. Dates are a later
//! row.

use std::borrow::Cow;

use crate::{FORMAT_PRECISION_LIMIT, FormatError, Value};

#[path = "custom.rs"]
mod custom;

const BAD_SPECIFIER: &str = "Format specifier was invalid.";
const CURRENCY_DIGITS: u32 = 2;
const NUMBER_DIGITS: u32 = 3;
const PERCENT_DIGITS: u32 = 3;
const SHIFT_CAP: u32 = 16_384;

pub(crate) fn format_value<'a>(
    value: &'a Value,
    format: Option<&str>,
) -> Result<Cow<'a, str>, FormatError> {
    match value {
        Value::Text(text) => Ok(Cow::Borrowed(text)),
        Value::Integer(value) => {
            let format = format.unwrap_or("");
            Ok(Cow::Owned(format_i32(*value, format, &classify(format))?))
        }
        Value::Float(value) => {
            let format = format.unwrap_or("");
            Ok(Cow::Owned(format_f64(*value, format, &classify(format))?))
        }
        Value::Single(value) => {
            let format = format.unwrap_or("");
            Ok(Cow::Owned(format_f32(*value, format, &classify(format))?))
        }
    }
}

enum Spec {
    Standard {
        letter: char,
        precision: Option<u32>,
    },
    Custom,
    Bad,
}

fn classify(format: &str) -> Spec {
    let mut chars = format.chars();
    let Some(first) = chars.next() else {
        return Spec::Standard {
            letter: 'G',
            precision: None,
        };
    };
    if first == '\0' {
        return Spec::Standard {
            letter: 'G',
            precision: None,
        };
    }
    if !first.is_ascii_alphabetic() {
        return Spec::Custom;
    }
    // `ParseFormatSpecifier` (`Number.Formatting.Common.cs` 93–114). A single
    // letter has no precision. A longer specifier whose digit run stops at the
    // end or at NUL has precision 0, even when no digit was seen. `F\0` of
    // 1234.5678 is `1235`.
    let mut number = 0u32;
    let mut saw_digit = false;
    let mut longer = false;
    for ch in chars {
        longer = true;
        if ch == '\0' {
            break;
        }
        if !ch.is_ascii_digit() {
            return Spec::Custom;
        }
        saw_digit = true;
        if number >= 100_000_000 {
            return Spec::Bad;
        }
        number = number * 10 + u32::from(ch) - u32::from('0');
    }
    if saw_digit || longer {
        Spec::Standard {
            letter: first,
            precision: Some(number),
        }
    } else {
        Spec::Standard {
            letter: first,
            precision: None,
        }
    }
}

fn bad() -> FormatError {
    FormatError::Invalid {
        message: BAD_SPECIFIER.to_string(),
    }
}

fn precision_limit(observed: u32) -> FormatError {
    ferroan_diag::refuse(
        ferroan_diag::FORMAT_PRECISION,
        ferroan_diag::Kind::Hard,
        u64::from(FORMAT_PRECISION_LIMIT),
        u64::from(observed),
        "format.render",
    );
    FormatError::Limit {
        id: ferroan_diag::FORMAT_PRECISION,
    }
}

fn check_precision(precision: Option<u32>) -> Result<(), FormatError> {
    if let Some(precision) = precision
        && precision > FORMAT_PRECISION_LIMIT
    {
        return Err(precision_limit(precision));
    }
    Ok(())
}

fn format_i32(value: i32, format: &str, spec: &Spec) -> Result<String, FormatError> {
    match spec {
        Spec::Bad => Err(bad()),
        Spec::Custom => custom::format_integer(value, format),
        Spec::Standard { letter, precision } => {
            check_precision(*precision)?;
            let exp_char = if letter.is_ascii_uppercase() {
                'E'
            } else {
                'e'
            };
            match letter.to_ascii_lowercase() {
                'd' => Ok(format_d(value, precision.unwrap_or(0))),
                'x' => Ok(format_hex(
                    value,
                    precision.unwrap_or(0),
                    letter.is_ascii_uppercase(),
                )),
                'b' => Ok(format_bin(value, precision.unwrap_or(0))),
                'g' | 'r' if precision.unwrap_or(0) == 0 => Ok(value.to_string()),
                'g' | 'r' => Ok(format_int_general(value, precision.unwrap_or(0), exp_char)),
                'e' => Ok(format_int_exp(value, precision.unwrap_or(6), exp_char)),
                'f' => Ok(format_int_plain(value, precision.unwrap_or(NUMBER_DIGITS))),
                'n' => Ok(format_int_number(value, precision.unwrap_or(NUMBER_DIGITS))),
                'c' => Ok(format_int_currency(
                    value,
                    precision.unwrap_or(CURRENCY_DIGITS),
                )),
                'p' => Ok(format_int_percent(
                    value,
                    precision.unwrap_or(PERCENT_DIGITS),
                )),
                _ => Err(bad()),
            }
        }
    }
}

fn format_d(value: i32, min_digits: u32) -> String {
    let neg = value < 0;
    let digits = value.unsigned_abs().to_string();
    let width = if neg {
        usize::try_from(min_digits.max(1)).unwrap_or(usize::MAX)
    } else if min_digits <= 1 {
        0
    } else {
        usize::try_from(min_digits).unwrap_or(usize::MAX)
    };
    let body = zero_pad(&digits, width);
    if neg { format!("-{body}") } else { body }
}

fn format_hex(value: i32, min_digits: u32, upper: bool) -> String {
    let bits = value.cast_unsigned();
    let body = if upper {
        format!("{bits:X}")
    } else {
        format!("{bits:x}")
    };
    zero_pad(&body, usize::try_from(min_digits).unwrap_or(usize::MAX))
}

fn format_bin(value: i32, min_digits: u32) -> String {
    let bits = value.cast_unsigned();
    zero_pad(
        &format!("{bits:b}"),
        usize::try_from(min_digits).unwrap_or(usize::MAX),
    )
}

fn zero_pad(text: &str, width: usize) -> String {
    if text.len() >= width {
        return text.to_string();
    }
    let mut out = String::new();
    out.extend(std::iter::repeat_n('0', width - text.len()));
    out.push_str(text);
    out
}

fn format_int_general(value: i32, prec: u32, exp_char: char) -> String {
    if value == 0 {
        return "0".to_string();
    }
    let neg = value < 0;
    let (digits, exp) = round_sig_away(value.unsigned_abs(), prec);
    let stripped = strip_zeros(&digits);
    let scale = exp + 1;
    if scale > i32::try_from(prec).unwrap_or(i32::MAX) {
        general_sci(neg, &stripped, exp, exp_char)
    } else {
        general_fixed(neg, &stripped, scale)
    }
}

fn format_int_exp(value: i32, frac: u32, exp_char: char) -> String {
    if value == 0 {
        return sci_string(false, "0", 0, frac, 3, exp_char);
    }
    let sigs = frac.saturating_add(1);
    let (digits, exp) = round_sig_away(value.unsigned_abs(), sigs);
    sci_string(value < 0, &digits, exp, frac, 3, exp_char)
}

fn round_sig_away(abs: u32, sigs: u32) -> (String, i32) {
    let text = abs.to_string();
    let exp = i32::try_from(text.len().saturating_sub(1)).unwrap_or(0);
    let Some(sigs) = usize::try_from(sigs).ok() else {
        return (text, exp);
    };
    if sigs == 0 || sigs >= text.len() {
        return (text, exp);
    }
    let bytes = text.as_bytes();
    let mut digits = bytes[..sigs].to_vec();
    if bytes[sigs] < b'5' {
        return (bytes_to_string(&digits), exp);
    }
    let mut index = sigs;
    loop {
        if index == 0 {
            return ("1".to_string(), exp + 1);
        }
        index -= 1;
        if digits[index] < b'9' {
            digits[index] += 1;
            return (bytes_to_string(&digits), exp);
        }
        digits[index] = b'0';
    }
}

fn format_int_plain(value: i32, dec: u32) -> String {
    sign_body(
        value < 0,
        &fixed_places(&value.unsigned_abs().to_string(), dec, false),
    )
}

fn format_int_number(value: i32, dec: u32) -> String {
    sign_body(
        value < 0,
        &fixed_places(&value.unsigned_abs().to_string(), dec, true),
    )
}

fn format_int_currency(value: i32, dec: u32) -> String {
    let body = fixed_places(&value.unsigned_abs().to_string(), dec, true);
    if value < 0 {
        format!("-${body}")
    } else {
        format!("${body}")
    }
}

fn format_int_percent(value: i32, dec: u32) -> String {
    let scaled = u64::from(value.unsigned_abs()).saturating_mul(100);
    let body = fixed_places(&scaled.to_string(), dec, true);
    if value < 0 {
        format!("-{body}%")
    } else {
        format!("{body}%")
    }
}

fn fixed_places(int_digits: &str, dec: u32, grouped: bool) -> String {
    let ip = if grouped {
        group(int_digits)
    } else {
        int_digits.to_string()
    };
    if dec == 0 {
        return ip;
    }
    let mut out = ip;
    out.push('.');
    let zeros = usize::try_from(dec).unwrap_or(0);
    out.extend(std::iter::repeat_n('0', zeros));
    out
}

fn sign_body(neg: bool, body: &str) -> String {
    if neg {
        format!("-{body}")
    } else {
        body.to_string()
    }
}

fn group(digits: &str) -> String {
    let mut out = String::new();
    for (index, byte) in digits.bytes().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(char::from(byte));
    }
    out
}

fn format_f64(value: f64, format: &str, spec: &Spec) -> Result<String, FormatError> {
    if !value.is_finite() {
        return Ok(non_finite(value));
    }
    match spec {
        Spec::Bad => Err(bad()),
        Spec::Custom => custom::format_float(value, format),
        Spec::Standard { letter, precision } => {
            check_precision(*precision)?;
            let exp_char = if letter.is_ascii_uppercase() {
                'E'
            } else {
                'e'
            };
            match letter.to_ascii_lowercase() {
                'c' => format_currency(value, precision.unwrap_or(CURRENCY_DIGITS)),
                'e' => format_exp(value, precision.unwrap_or(6), exp_char),
                'f' => format_fixed(
                    value,
                    precision.unwrap_or(NUMBER_DIGITS),
                    false,
                    Sign::Minus,
                ),
                'n' => format_fixed(value, precision.unwrap_or(NUMBER_DIGITS), true, Sign::Minus),
                'p' => format_percent(value, precision.unwrap_or(PERCENT_DIGITS)),
                'g' | 'r' => {
                    if *letter == 'R' || *letter == 'r' || precision.unwrap_or(0) == 0 {
                        shortest(value, exp_char)
                    } else {
                        format_general(value, precision.unwrap_or(0), exp_char)
                    }
                }
                _ => Err(bad()),
            }
        }
    }
}

fn format_f32(value: f32, format: &str, spec: &Spec) -> Result<String, FormatError> {
    if !value.is_finite() {
        return Ok(non_finite_f32(value));
    }
    match spec {
        Spec::Bad => Err(bad()),
        Spec::Custom => custom::format_single(value, format),
        Spec::Standard { letter, precision } => {
            check_precision(*precision)?;
            let exp_char = if letter.is_ascii_uppercase() {
                'E'
            } else {
                'e'
            };
            let wide = f64::from(value);
            match letter.to_ascii_lowercase() {
                'c' => format_currency(wide, precision.unwrap_or(CURRENCY_DIGITS)),
                'e' => format_exp(wide, precision.unwrap_or(6), exp_char),
                'f' => format_fixed(wide, precision.unwrap_or(NUMBER_DIGITS), false, Sign::Minus),
                'n' => format_fixed(wide, precision.unwrap_or(NUMBER_DIGITS), true, Sign::Minus),
                'p' => format_percent(wide, precision.unwrap_or(PERCENT_DIGITS)),
                'g' | 'r' => {
                    if *letter == 'R' || *letter == 'r' || precision.unwrap_or(0) == 0 {
                        shortest_single(value, exp_char)
                    } else {
                        format_general(wide, precision.unwrap_or(0), exp_char)
                    }
                }
                _ => Err(bad()),
            }
        }
    }
}

fn non_finite(value: f64) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_sign_negative() {
        "-∞".to_string()
    } else {
        "∞".to_string()
    }
}

fn non_finite_f32(value: f32) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_sign_negative() {
        "-∞".to_string()
    } else {
        "∞".to_string()
    }
}

enum Sign {
    Minus,
    Currency,
    Percent,
}

fn format_fixed(value: f64, dec: u32, grouped: bool, sign: Sign) -> Result<String, FormatError> {
    let neg = value.is_sign_negative();
    let body = if value == 0.0 {
        fixed_places("0", dec, grouped)
    } else {
        let (sig, exp2) = decompose(value)?;
        let scaled = scale_round(sig, exp2, i32::try_from(dec).unwrap_or(i32::MAX))?;
        place_decimal(&scaled.to_dec(), dec, grouped)
    };
    Ok(apply_sign(neg, &body, sign))
}

fn format_currency(value: f64, dec: u32) -> Result<String, FormatError> {
    format_fixed(value, dec, true, Sign::Currency)
}

fn format_percent(value: f64, dec: u32) -> Result<String, FormatError> {
    let neg = value.is_sign_negative();
    let body = if value == 0.0 {
        fixed_places("0", dec, true)
    } else {
        let (sig, exp2) = decompose(value)?;
        let places = dec.saturating_add(2);
        let scaled = scale_round(sig, exp2, i32::try_from(places).unwrap_or(i32::MAX))?;
        place_decimal(&scaled.to_dec(), dec, true)
    };
    Ok(apply_sign(neg, &body, Sign::Percent))
}

fn apply_sign(neg: bool, body: &str, sign: Sign) -> String {
    match sign {
        Sign::Minus if neg => format!("-{body}"),
        Sign::Minus => body.to_string(),
        Sign::Currency if neg => format!("-${body}"),
        Sign::Currency => format!("${body}"),
        Sign::Percent if neg => format!("-{body}%"),
        Sign::Percent => format!("{body}%"),
    }
}

fn place_decimal(digits: &str, dec: u32, grouped: bool) -> String {
    let dec = usize::try_from(dec).unwrap_or(0);
    let raw = if digits.is_empty() || digits == "0" {
        String::new()
    } else {
        digits.to_string()
    };
    if dec == 0 {
        let ip = if raw.is_empty() { "0" } else { raw.as_str() };
        return if grouped { group(ip) } else { ip.to_string() };
    }
    let padded = if raw.len() <= dec {
        let mut text = String::new();
        text.extend(std::iter::repeat_n('0', dec + 1 - raw.len()));
        text.push_str(&raw);
        text
    } else {
        raw
    };
    let split = padded.len() - dec;
    let ip = if grouped {
        group(&padded[..split])
    } else {
        padded[..split].to_string()
    };
    format!("{ip}.{}", &padded[split..])
}

fn format_exp(value: f64, frac: u32, exp_char: char) -> Result<String, FormatError> {
    let neg = value.is_sign_negative();
    if value == 0.0 {
        return Ok(sci_string(neg, "0", 0, frac, 3, exp_char));
    }
    let (sig, exp2) = decompose(value)?;
    let sigs = frac.saturating_add(1);
    let exponent = floor_log10(sig, exp2)?;
    let scaled = scale_round(sig, exp2, i32::try_from(sigs).unwrap_or(0) - 1 - exponent)?;
    let mut digits = scaled.to_dec();
    let mut exponent = exponent;
    if digits.len() > usize::try_from(sigs).unwrap_or(usize::MAX) {
        exponent += 1;
        digits = "1".to_string();
    }
    Ok(sci_string(neg, &digits, exponent, frac, 3, exp_char))
}

fn format_general(value: f64, prec: u32, exp_char: char) -> Result<String, FormatError> {
    let neg = value.is_sign_negative();
    if value == 0.0 {
        return Ok(if neg {
            "-0".to_string()
        } else {
            "0".to_string()
        });
    }
    let (sig, exp2) = decompose(value)?;
    let exponent = floor_log10(sig, exp2)?;
    let scaled = scale_round(sig, exp2, i32::try_from(prec).unwrap_or(0) - 1 - exponent)?;
    let mut digits = scaled.to_dec();
    let mut exponent = exponent;
    if digits.len() > usize::try_from(prec).unwrap_or(usize::MAX) {
        exponent += 1;
        digits = "1".to_string();
    }
    let digits = strip_zeros(&digits);
    let scale = exponent + 1;
    if scale > i32::try_from(prec).unwrap_or(i32::MAX) || scale < -3 {
        Ok(general_sci(neg, &digits, exponent, exp_char))
    } else {
        Ok(general_fixed(neg, &digits, scale))
    }
}

fn sci_string(
    neg: bool,
    digits: &str,
    exp: i32,
    frac: u32,
    exp_width: usize,
    exp_char: char,
) -> String {
    let sigs = usize::try_from(frac).unwrap_or(0).saturating_add(1);
    let mut padded = digits.to_string();
    if padded.is_empty() {
        padded.push('0');
    }
    if padded.len() < sigs {
        padded.extend(std::iter::repeat_n('0', sigs - padded.len()));
    }
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push(padded.chars().next().unwrap_or('0'));
    if frac > 0 {
        out.push('.');
        let end = sigs.min(padded.len());
        if end > 1 {
            out.push_str(&padded[1..end]);
        }
        if end < sigs {
            out.extend(std::iter::repeat_n('0', sigs - end));
        }
    }
    push_exp(&mut out, exp, exp_width, exp_char);
    out
}

fn general_sci(neg: bool, digits: &str, exp: i32, exp_char: char) -> String {
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    let mut chars = digits.chars();
    out.push(chars.next().unwrap_or('0'));
    let rest: String = chars.collect();
    if !rest.is_empty() {
        out.push('.');
        out.push_str(&rest);
    }
    push_exp(&mut out, exp, 2, exp_char);
    out
}

fn general_fixed(neg: bool, digits: &str, scale: i32) -> String {
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    if scale <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n(
            '0',
            usize::try_from(-scale).unwrap_or(0),
        ));
        out.push_str(digits);
        return out;
    }
    let scale = usize::try_from(scale).unwrap_or(0);
    if digits.len() <= scale {
        out.push_str(digits);
        out.extend(std::iter::repeat_n('0', scale - digits.len()));
    } else {
        out.push_str(&digits[..scale]);
        out.push('.');
        out.push_str(&digits[scale..]);
    }
    out
}

fn push_exp(out: &mut String, exp: i32, width: usize, exp_char: char) {
    out.push(exp_char);
    if exp < 0 {
        out.push('-');
    } else {
        out.push('+');
    }
    let text = exp.unsigned_abs().to_string();
    if text.len() < width {
        out.extend(std::iter::repeat_n('0', width - text.len()));
    }
    out.push_str(&text);
}

fn strip_zeros(digits: &str) -> String {
    let mut text = digits.to_string();
    while text.len() > 1 && text.ends_with('0') {
        text.pop();
    }
    text
}

/// Significant digits a finite binary64 value needs in order to round-trip.
const ROUND_TRIP_DIGITS: u32 = 17;

/// Significant digits a finite binary32 value needs in order to round-trip.
const ROUND_TRIP_SINGLE: u32 = 9;

/// Which width a candidate decimal must parse back to.
#[derive(Clone, Copy)]
enum Trip {
    Double(f64),
    Single(f32),
}

/// Shortest decimal that parses back to `value`.
///
/// A tie between two last digits keeps the even digit. When that rounding
/// does not itself round-trip, the next decimal on either side is tried at
/// the same length. `G`, `g`, `R`, `r` and the default spelling share this
/// path. `R` and `r` ignore precision.
fn shortest(value: f64, exp_char: char) -> Result<String, FormatError> {
    if value.is_nan() {
        return Ok("NaN".to_string());
    }
    if value.is_infinite() {
        return Ok(non_finite(value));
    }
    if value == 0.0 {
        return Ok(if value.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        });
    }
    if let Some(body) = equal_margin_spelling(value) {
        return Ok(signed(value.is_sign_negative(), &spell_exp(body, exp_char)));
    }
    let (digits, exp) = shortest_digits(value, ROUND_TRIP_DIGITS, Trip::Double(value))?;
    finish_shortest(
        value.is_sign_negative(),
        &digits,
        exp,
        ROUND_TRIP_DIGITS,
        exp_char,
    )
}

/// Shortest decimal that parses back to a binary32 value.
///
/// The digit budget is nine. Scientific form starts at 10⁹ and at 10⁻⁵, the
/// same edges `G` uses for `System.Single`.
fn shortest_single(value: f32, exp_char: char) -> Result<String, FormatError> {
    if value.is_nan() {
        return Ok("NaN".to_string());
    }
    if value.is_infinite() {
        return Ok(non_finite_f32(value));
    }
    if value == 0.0 {
        return Ok(if value.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        });
    }
    let wide = f64::from(value);
    let (digits, exp) = shortest_digits(wide, ROUND_TRIP_SINGLE, Trip::Single(value))?;
    finish_shortest(
        value.is_sign_negative(),
        &digits,
        exp,
        ROUND_TRIP_SINGLE,
        exp_char,
    )
}

fn finish_shortest(
    negative: bool,
    digits: &str,
    exp: i32,
    max_digits: u32,
    exp_char: char,
) -> Result<String, FormatError> {
    let limit = i32::try_from(max_digits).unwrap_or(i32::MAX);
    let body = if exp >= limit || exp <= -5 {
        general_sci(false, digits, exp, exp_char)
    } else {
        fixed_from_coeff(&dotted(digits)?, exp)
    };
    Ok(signed(negative, &body))
}

fn signed(negative: bool, body: &str) -> String {
    if negative {
        format!("-{body}")
    } else {
        body.to_string()
    }
}

/// Dragon4's unequal-margin test never fires for binary64.
///
/// `hasUnequalMargins` compares the mantissa with `1U << DenormalMantissaBits`.
/// For a double that shift is `1U << 52`. The left operand is a C# `uint`, so
/// the count is masked to five bits and the test is `1U << 20`. Grisu3 fails
/// for these two magnitudes and the equal-margin spelling is one digit shorter
/// than the binary64 round trip. Either sign. `Number.Dragon4.cs` at v10.0.14.
fn equal_margin_spelling(value: f64) -> Option<&'static str> {
    let bits = value.to_bits() & !0x8000_0000_0000_0000;
    match bits {
        0x0410_0000_0000_0000 => Some("4.104536801298376E-289"),
        0x3E60_0000_0000_0000 => Some("2.980232238769531E-08"),
        _ => None,
    }
}

fn spell_exp(body: &str, exp_char: char) -> String {
    if exp_char == 'E' {
        body.to_string()
    } else {
        body.replace('E', "e")
    }
}

fn shortest_digits(value: f64, max_digits: u32, trip: Trip) -> Result<(String, i32), FormatError> {
    let (sig, exp2) = decompose(value)?;
    let exponent = floor_log10(sig, exp2)?;
    for sigs in 1..=max_digits {
        let (digits, exp) = round_digits(sig, exp2, exponent, sigs)?;
        if candidate_matches(trip, &digits, exp)? {
            return Ok((digits, exp));
        }
        let mut chosen: Option<(String, i32)> = None;
        for delta in [-1, 1] {
            let Some((next_digits, next_exp)) = adjacent(&digits, exp, delta)? else {
                continue;
            };
            if !candidate_matches(trip, &next_digits, next_exp)? {
                continue;
            }
            let replace = match &chosen {
                None => true,
                Some((kept, _)) => last_digit_even(&next_digits) && !last_digit_even(kept),
            };
            if replace {
                chosen = Some((next_digits, next_exp));
            }
        }
        if let Some(pair) = chosen {
            return Ok(pair);
        }
    }
    Err(FormatError::Internal)
}

fn round_digits(
    sig: u64,
    exp2: i32,
    exponent: i32,
    sigs: u32,
) -> Result<(String, i32), FormatError> {
    let Ok(width) = i32::try_from(sigs) else {
        return Err(FormatError::Internal);
    };
    let Some(ten_pow) = width
        .checked_sub(1)
        .and_then(|place| place.checked_sub(exponent))
    else {
        return Err(FormatError::Internal);
    };
    let scaled = scale_round(sig, exp2, ten_pow)?;
    let mut digits = scaled.to_dec();
    let mut exp = exponent;
    let places = usize::try_from(sigs).unwrap_or(usize::MAX);
    if digits.len() > places {
        exp = match exp.checked_add(1) {
            Some(next) => next,
            None => return Err(FormatError::Internal),
        };
        digits = "1".to_string();
    }
    Ok((digits, exp))
}

/// The decimal one unit above or below `digits` at the same length.
///
/// `exp` is the power of ten of the first digit. Stepping off either end
/// changes that power: `999` plus one is `1` at the next exponent, and `100`
/// minus one is `99` at the previous exponent.
fn adjacent(digits: &str, exp: i32, delta: i32) -> Result<Option<(String, i32)>, FormatError> {
    if delta == 0 || digits.is_empty() {
        return Err(FormatError::Internal);
    }
    let mut coeff = Big::from_dec(digits)?;
    if delta < 0 {
        if coeff.cmp(&Big::from_u32(1)) != std::cmp::Ordering::Greater {
            return Ok(None);
        }
        coeff.sub_u32(1);
    } else {
        coeff.add_u32(1);
    }
    let mut text = coeff.to_dec();
    let width = i32::try_from(digits.len()).unwrap_or(i32::MAX);
    let length = i32::try_from(text.len()).unwrap_or(i32::MAX);
    let Some(shift) = length.checked_sub(width) else {
        return Err(FormatError::Internal);
    };
    let Some(exp) = exp.checked_add(shift) else {
        return Err(FormatError::Internal);
    };
    if text.len() > digits.len() {
        while text.len() > 1 && text.ends_with('0') {
            text.pop();
        }
    }
    Ok(Some((text, exp)))
}

fn last_digit_even(digits: &str) -> bool {
    digits
        .as_bytes()
        .last()
        .is_some_and(|byte| byte.is_ascii_digit() && byte % 2 == 0)
}

fn dotted(digits: &str) -> Result<String, FormatError> {
    let mut chars = digits.chars();
    let Some(first) = chars.next() else {
        return Err(FormatError::Internal);
    };
    let rest: String = chars.collect();
    if rest.is_empty() {
        Ok(first.to_string())
    } else {
        Ok(format!("{first}.{rest}"))
    }
}

fn candidate_matches(trip: Trip, digits: &str, exp: i32) -> Result<bool, FormatError> {
    let negative = match trip {
        Trip::Double(value) => value.is_sign_negative(),
        Trip::Single(value) => value.is_sign_negative(),
    };
    let mut text = String::new();
    if negative {
        text.push('-');
    }
    let mut chars = digits.chars();
    let Some(first) = chars.next() else {
        return Err(FormatError::Internal);
    };
    text.push(first);
    let rest: String = chars.collect();
    if !rest.is_empty() {
        text.push('.');
        text.push_str(&rest);
    }
    text.push('e');
    text.push_str(&exp.to_string());
    match trip {
        Trip::Double(value) => {
            let parsed = match text.parse::<f64>() {
                Ok(parsed) => parsed,
                Err(_) => return Err(FormatError::Internal),
            };
            Ok(parsed.to_bits() == value.to_bits())
        }
        Trip::Single(value) => {
            let parsed = match text.parse::<f32>() {
                Ok(parsed) => parsed,
                Err(_) => return Err(FormatError::Internal),
            };
            Ok(parsed.to_bits() == value.to_bits())
        }
    }
}

fn fixed_from_coeff(coeff: &str, exp: i32) -> String {
    let digits: String = coeff.chars().filter(|ch| *ch != '.').collect();
    if exp >= 0 {
        let left = usize::try_from(exp).unwrap_or(0).saturating_add(1);
        if digits.len() <= left {
            let mut out = digits;
            out.extend(std::iter::repeat_n('0', left - out.len()));
            out
        } else {
            format!("{}.{}", &digits[..left], &digits[left..])
        }
    } else {
        let zeros = usize::try_from(-exp - 1).unwrap_or(0);
        let mut out = String::from("0.");
        out.extend(std::iter::repeat_n('0', zeros));
        out.push_str(&digits);
        out
    }
}

fn decompose(value: f64) -> Result<(u64, i32), FormatError> {
    let bits = value.to_bits();
    let exp = i32::try_from((bits >> 52) & 0x7ff).unwrap_or(0);
    let frac = bits & ((1_u64 << 52) - 1);
    if exp == 0x7ff {
        return Err(FormatError::Internal);
    }
    if exp == 0 {
        Ok((frac, -1022 - 52))
    } else {
        Ok((frac | (1_u64 << 52), exp - 1023 - 52))
    }
}

fn floor_log10(sig: u64, exp2: i32) -> Result<i32, FormatError> {
    if sig == 0 {
        return Ok(0);
    }
    let approx = (f64::from(exp2) * std::f64::consts::LOG10_2 + (sig as f64).log10()).floor();
    let mut exponent = i32::try_from(approx as i64).unwrap_or(0);
    for _ in 0..64 {
        if ge_pow10(sig, exp2, exponent)? {
            break;
        }
        exponent -= 1;
    }
    for _ in 0..64 {
        if !ge_pow10(sig, exp2, exponent + 1)? {
            break;
        }
        exponent += 1;
    }
    if !ge_pow10(sig, exp2, exponent)? || ge_pow10(sig, exp2, exponent + 1)? {
        return Err(FormatError::Internal);
    }
    Ok(exponent)
}

fn ge_pow10(sig: u64, exp2: i32, exponent: i32) -> Result<bool, FormatError> {
    if sig == 0 {
        return Ok(false);
    }
    if exponent >= 0 {
        let shift = exp2 - exponent;
        let left = Big::from_u64(sig);
        let mut right = Big::pow5(u32::try_from(exponent).unwrap_or(0))?;
        return if shift >= 0 {
            let mut left = left;
            left.shl_bits(shift.unsigned_abs())?;
            Ok(left.cmp(&right) != std::cmp::Ordering::Less)
        } else {
            right.shl_bits(shift.unsigned_abs())?;
            Ok(left.cmp(&right) != std::cmp::Ordering::Less)
        };
    }
    let power = exponent.unsigned_abs();
    let mut numer = Big::from_u64(sig);
    numer.mul_pow5(power)?;
    let shift = exp2.checked_add(i32::try_from(power).unwrap_or(i32::MAX));
    let Some(shift) = shift else {
        return Err(FormatError::Internal);
    };
    if shift >= 0 {
        return Ok(true);
    }
    let mut threshold = Big::from_u32(1);
    threshold.shl_bits(shift.unsigned_abs())?;
    Ok(numer.cmp(&threshold) != std::cmp::Ordering::Less)
}

fn scale_round(sig: u64, exp2: i32, ten_pow: i32) -> Result<Big, FormatError> {
    if sig == 0 {
        return Ok(Big::zero());
    }
    if ten_pow >= 0 {
        let mut numer = Big::from_u64(sig);
        numer.mul_pow5(u32::try_from(ten_pow).unwrap_or(0))?;
        let Some(shift) = exp2.checked_add(ten_pow) else {
            return Err(FormatError::Internal);
        };
        if shift >= 0 {
            numer.shl_bits(shift.unsigned_abs())?;
            Ok(numer)
        } else {
            let mut denom = Big::from_u32(1);
            denom.shl_bits(shift.unsigned_abs())?;
            div_round_even(numer, &denom)
        }
    } else {
        let power = ten_pow.unsigned_abs();
        let Some(shift) = exp2.checked_sub(i32::try_from(power).unwrap_or(i32::MAX)) else {
            return Err(FormatError::Internal);
        };
        if shift >= 0 {
            let mut numer = Big::from_u64(sig);
            numer.shl_bits(shift.unsigned_abs())?;
            let denom = Big::pow5(power)?;
            div_round_even(numer, &denom)
        } else {
            let numer = Big::from_u64(sig);
            let mut denom = Big::pow5(power)?;
            denom.shl_bits(shift.unsigned_abs())?;
            div_round_even(numer, &denom)
        }
    }
}

fn div_round_even(numer: Big, denom: &Big) -> Result<Big, FormatError> {
    if denom.is_zero() {
        return Err(FormatError::Internal);
    }
    let (mut quot, rem) = numer.divmod(denom)?;
    if rem.is_zero() {
        return Ok(quot);
    }
    let mut twice = rem;
    twice.shl_bits(1)?;
    let order = twice.cmp(denom);
    if order == std::cmp::Ordering::Greater || (order == std::cmp::Ordering::Equal && quot.is_odd())
    {
        quot.add_u32(1);
    }
    Ok(quot)
}

fn bytes_to_string(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        out.push(char::from(*byte));
    }
    out
}

struct Big {
    limbs: Vec<u32>,
}

impl Big {
    fn zero() -> Self {
        Self { limbs: Vec::new() }
    }

    fn from_u32(value: u32) -> Self {
        if value == 0 {
            Self::zero()
        } else {
            Self { limbs: vec![value] }
        }
    }

    fn from_u64(value: u64) -> Self {
        let lo = value as u32;
        let hi = (value >> 32) as u32;
        if hi == 0 {
            Self::from_u32(lo)
        } else {
            Self {
                limbs: vec![lo, hi],
            }
        }
    }

    fn pow5(exp: u32) -> Result<Self, FormatError> {
        let mut value = Self::from_u32(1);
        value.mul_pow5(exp)?;
        Ok(value)
    }

    fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    fn is_odd(&self) -> bool {
        self.limbs.first().is_some_and(|limb| limb & 1 == 1)
    }

    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        match self.limbs.len().cmp(&other.limbs.len()) {
            std::cmp::Ordering::Equal => {
                for index in (0..self.limbs.len()).rev() {
                    match self.limbs[index].cmp(&other.limbs[index]) {
                        std::cmp::Ordering::Equal => {}
                        order => return order,
                    }
                }
                std::cmp::Ordering::Equal
            }
            order => order,
        }
    }

    fn trim(&mut self) {
        while self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
    }

    fn from_dec(text: &str) -> Result<Self, FormatError> {
        if text.is_empty() {
            return Err(FormatError::Internal);
        }
        let mut value = Self::zero();
        for byte in text.bytes() {
            if !byte.is_ascii_digit() {
                return Err(FormatError::Internal);
            }
            value.mul_u32(10);
            value.add_u32(u32::from(byte - b'0'));
            if value.limbs.len() > 8 {
                return Err(FormatError::Internal);
            }
        }
        Ok(value)
    }

    fn sub_u32(&mut self, amount: u32) {
        self.sub_assign(&Self::from_u32(amount));
    }

    fn add_u32(&mut self, value: u32) {
        let mut carry = u64::from(value);
        for limb in &mut self.limbs {
            let sum = u64::from(*limb) + carry;
            *limb = sum as u32;
            carry = sum >> 32;
            if carry == 0 {
                return;
            }
        }
        if carry != 0 {
            self.limbs.push(carry as u32);
        }
    }

    fn mul_u32(&mut self, factor: u32) {
        if factor == 0 || self.is_zero() {
            self.limbs.clear();
            return;
        }
        let mut carry = 0u64;
        for limb in &mut self.limbs {
            let product = u64::from(*limb) * u64::from(factor) + carry;
            *limb = product as u32;
            carry = product >> 32;
        }
        if carry != 0 {
            self.limbs.push(carry as u32);
        }
    }

    fn mul_pow5(&mut self, exp: u32) -> Result<(), FormatError> {
        for _ in 0..exp {
            self.mul_u32(5);
            if self.limbs.len() > 512 {
                return Err(FormatError::Internal);
            }
        }
        Ok(())
    }

    fn shl_bits(&mut self, bits: u32) -> Result<(), FormatError> {
        if bits > SHIFT_CAP {
            return Err(FormatError::Internal);
        }
        if self.is_zero() || bits == 0 {
            return Ok(());
        }
        let limb_shift = usize::try_from(bits / 32).unwrap_or(0);
        let bit_shift = bits % 32;
        if bit_shift == 0 {
            let mut next = vec![0; limb_shift];
            next.append(&mut self.limbs);
            self.limbs = next;
            self.trim();
            return Ok(());
        }
        let mut next = vec![0; limb_shift];
        let mut carry = 0u32;
        for limb in &self.limbs {
            next.push((limb << bit_shift) | carry);
            carry = limb >> (32 - bit_shift);
        }
        if carry != 0 {
            next.push(carry);
        }
        self.limbs = next;
        self.trim();
        Ok(())
    }

    fn bit_len(&self) -> usize {
        let Some(last) = self.limbs.last() else {
            return 0;
        };
        let high = usize::try_from(31 - last.leading_zeros()).unwrap_or(0);
        self.limbs
            .len()
            .saturating_sub(1)
            .saturating_mul(32)
            .saturating_add(high + 1)
    }

    fn bit(&self, bit: usize) -> bool {
        let Some(limb) = self.limbs.get(bit / 32) else {
            return false;
        };
        (limb >> (bit % 32)) & 1 == 1
    }

    fn set_bit(&mut self, bit: usize) {
        let index = bit / 32;
        if self.limbs.len() <= index {
            self.limbs.resize(index + 1, 0);
        }
        self.limbs[index] |= 1_u32 << (bit % 32);
    }

    fn sub_assign(&mut self, other: &Self) {
        let mut borrow = 0u64;
        for index in 0..self.limbs.len() {
            let left = u64::from(self.limbs[index]);
            let right = u64::from(other.limbs.get(index).copied().unwrap_or(0));
            let total = right + borrow;
            if left >= total {
                self.limbs[index] = (left - total) as u32;
                borrow = 0;
            } else {
                self.limbs[index] = ((left + (1_u64 << 32) - total) & 0xffff_ffff) as u32;
                borrow = 1;
            }
        }
        self.trim();
    }

    fn divmod(&self, divisor: &Self) -> Result<(Self, Self), FormatError> {
        if divisor.is_zero() {
            return Err(FormatError::Internal);
        }
        let mut quot = Self::zero();
        let mut rem = Self::zero();
        let bits = self.bit_len();
        for index in (0..bits).rev() {
            rem.shl_bits(1)?;
            if self.bit(index) {
                rem.add_u32(1);
            }
            if rem.cmp(divisor) != std::cmp::Ordering::Less {
                rem.sub_assign(divisor);
                quot.set_bit(index);
            }
        }
        Ok((quot, rem))
    }

    fn divmod_u32(&self, divisor: u32) -> (Self, u32) {
        if divisor == 0 || self.is_zero() {
            return (Self::zero(), 0);
        }
        let mut quot = Vec::new();
        let mut rem = 0u64;
        for limb in self.limbs.iter().rev() {
            rem = (rem << 32) | u64::from(*limb);
            quot.push((rem / u64::from(divisor)) as u32);
            rem %= u64::from(divisor);
        }
        quot.reverse();
        let mut out = Self { limbs: quot };
        out.trim();
        (out, rem as u32)
    }

    fn to_dec(&self) -> String {
        if self.is_zero() {
            return "0".to_string();
        }
        let mut value = Self {
            limbs: self.limbs.clone(),
        };
        let mut bytes = Vec::new();
        while !value.is_zero() {
            let (next, digit) = value.divmod_u32(10);
            bytes.push(b'0' + digit as u8);
            value = next;
        }
        bytes.reverse();
        bytes_to_string(&bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::format_value;
    use crate::Value;

    fn float_bits(bits: u64, format: &str) -> String {
        format_value(&Value::Float(f64::from_bits(bits)), Some(format))
            .map(|text| text.into_owned())
            .unwrap_or_else(|error| error.to_string())
    }

    fn int(value: i32, format: &str) -> String {
        format_value(&Value::Integer(value), Some(format))
            .map(|text| text.into_owned())
            .unwrap_or_else(|error| error.to_string())
    }

    #[test]
    fn ties_and_patterns_match_the_runtime_samples() {
        assert_eq!(float_bits(0x4004000000000000, "F0"), "2");
        assert_eq!(float_bits(0x400C000000000000, "F0"), "4");
        assert_eq!(float_bits(0x3FF4000000000000, "F1"), "1.2");
        assert_eq!(float_bits(0x3FF599999999999A, "F1"), "1.4");
        assert_eq!(float_bits(0xC004000000000000, "F0"), "-2");
        assert_eq!(int(15, "G1"), "2E+01");
        assert_eq!(int(255, "R2"), "2.6E+02");
        assert_eq!(int(-42, "D5"), "-00042");
        assert_eq!(int(-1, "X"), "FFFFFFFF");
        assert_eq!(int(5, "b4"), "0101");
        assert_eq!(int(-1234, "C"), "-$1,234.00");
        assert_eq!(int(1, "P"), "100.000%");
        assert_eq!(float_bits(0x8000000000000000, "G"), "-0");
        assert_eq!(float_bits(0x8000000000000000, "F"), "-0.000");
        assert_eq!(float_bits(0x8000000000000000, "C"), "-$0.00");
        assert_eq!(float_bits(0x8000000000000000, "P"), "-0.000%");
        assert_eq!(float_bits(0x7FF0000000000000, "F"), "∞");
        assert_eq!(float_bits(0xFFF0000000000000, "C"), "-∞");
        assert_eq!(float_bits(0x42DB4A193EF19228, "G"), "120020260341320.62");
        assert_eq!(float_bits(0x42DB4A193EF19228, "g"), "120020260341320.62");
        assert_eq!(float_bits(0x42DB4A193EF19228, "R"), "120020260341320.62");
        assert_eq!(float_bits(0x42DB4A193EF19228, "r"), "120020260341320.62");
        assert_eq!(float_bits(0x42DB4A193EF19228, "R17"), "120020260341320.62");
        assert_eq!(float_bits(0x42DB4A193EF19228, ""), "120020260341320.62");
        assert_eq!(float_bits(0xC2DB4A193EF19228, "G"), "-120020260341320.62");
        assert_eq!(
            float_bits(0x0060000000000000, "G"),
            "7.120236347223045E-307"
        );
        assert_eq!(float_bits(0x0060000000000000, ""), "7.120236347223045E-307");
        assert_eq!(
            float_bits(0x0060000000000000, "R"),
            "7.120236347223045E-307"
        );
        assert_eq!(
            float_bits(0x8060000000000000, "G"),
            "-7.120236347223045E-307"
        );
        assert_eq!(float_bits(0x3FB999999999999A, ""), "0.1");
        assert_eq!(float_bits(0x3FB999999999999A, "G17"), "0.10000000000000001");
        assert_eq!(float_bits(0x3FB999999999999A, "F"), "0.100");
        assert_eq!(float_bits(0x3FB999999999999A, "E"), "1.000000E-001");
        assert_eq!(float_bits(0x3FB999999999999A, "C"), "$0.10");
        assert_eq!(float_bits(0x3FB999999999999A, "P"), "10.000%");
        assert_eq!(float_bits(0x3EE4F8B588E368F1, "G"), "1E-05");
        assert_eq!(float_bits(0x4415AF1D78B58C40, "g"), "1e+20");
        assert_eq!(float_bits(0x400921FB54442D17, "R"), "3.1415926535897927");
        assert_eq!(float_bits(0x0000000000000001, "G"), "5E-324");
        assert_eq!(float_bits(0x0000000000000001, "E"), "4.940656E-324");
        assert_eq!(
            float_bits(0x7FEFFFFFFFFFFFFF, "G"),
            "1.7976931348623157E+308"
        );
        assert_eq!(float_bits(0x40934A0000000000, "N"), "1,234.500");
        assert_eq!(float_bits(0xC0934A0000000000, "C"), "-$1,234.50");
        assert_eq!(float_bits(0x416312CFF0000000, "F0"), "10000000");
        assert_eq!(int(i32::MIN, "X"), "80000000");
        assert_eq!(int(i32::MIN, "C"), "-$2,147,483,648.00");
        assert_eq!(int(42, "P"), "4,200.000%");
        assert_eq!(int(15, "E0"), "2E+001");
        assert_eq!(int(0, "D5"), "00000");
        assert_eq!(float_bits(0x3FF8000000000000, "E0"), "2E+000");
        assert_eq!(float_bits(0x3FF8000000000000, "C0"), "$2");
        assert_eq!(float_bits(0x7FF8000000000000, "Q"), "NaN");
        assert_eq!(int(1, "Q"), "Format specifier was invalid.");
        assert_eq!(
            float_bits(0x3FF0000000000000, "D"),
            "Format specifier was invalid."
        );
        assert_eq!(
            float_bits(0x0410_0000_0000_0000, ""),
            "4.104536801298376E-289"
        );
        assert_eq!(
            float_bits(0x0410_0000_0000_0000, "g"),
            "4.104536801298376e-289"
        );
        assert_eq!(
            float_bits(0x8410_0000_0000_0000, "R"),
            "-4.104536801298376E-289"
        );
        assert_eq!(
            float_bits(0x0410_0000_0000_0000, "G15"),
            "4.10453680129838E-289"
        );
        assert_eq!(
            float_bits(0x3E60_0000_0000_0000, "G0"),
            "2.980232238769531E-08"
        );
        assert_eq!(
            float_bits(0xBE60_0000_0000_0000, "r"),
            "-2.980232238769531e-08"
        );
        assert_eq!(float_bits(0x3E60_0000_0000_0000, "E"), "2.980232E-008");
        assert_eq!(int(1234, "F\0"), "1234");
        assert_eq!(int(1234, "E\0"), "1E+003");
        assert_eq!(int(1234, "N\0"), "1,234");
        assert_eq!(int(1234, "C\0"), "$1,234");
        assert_eq!(int(1, "P\0"), "100%");
        assert_eq!(single(0x3DCC_CCCD, ""), "0.1");
        assert_eq!(single(0x449A_522B, "R"), "1234.5677");
        assert_eq!(single(0x449A_522B, "G7"), "1234.568");
        assert_eq!(single(0x3EAA_AAAB, ""), "0.33333334");
        assert_eq!(single(0x3EAA_AAAB, "G7"), "0.3333333");
        assert_eq!(single(0x3DCC_CCCD, "G9"), "0.100000001");
        assert_eq!(single(0xFF7F_FFFF, "g"), "-3.4028235e+38");
        assert_eq!(single(0x7F7F_FFFF, ""), "3.4028235E+38");
        assert_eq!(single(0x3F80_0001, "R"), "1.0000001");
        assert_eq!(single(0x4D00_0000, "R"), "134217730");
        assert_eq!(single(0x0000_0001, ""), "1E-45");
        assert_eq!(single(0x8000_0000, "F"), "-0.000");
        assert_eq!(single(0x3DCC_CCCD, "F"), "0.100");
        assert_eq!(single(0x3DCC_CCCD, "E"), "1.000000E-001");
        assert_eq!(single(0x3DCC_CCCD, "C"), "$0.10");
        assert_eq!(single(0x3DCC_CCCD, "F\0"), "0");
        assert_eq!(single(0x7FC0_0000, "F"), "NaN");
        assert_eq!(single(0x7F80_0000, ""), "∞");
        assert_eq!(single(0xFF80_0000, ""), "-∞");
    }

    fn single(bits: u32, format: &str) -> String {
        format_value(&Value::Single(f32::from_bits(bits)), Some(format))
            .map(|text| text.into_owned())
            .unwrap_or_else(|error| error.to_string())
    }
}

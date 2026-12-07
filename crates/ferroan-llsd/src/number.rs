// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
//! OpenMetaverse text for reals and dates.
//!
//! `OSDReal.AsString` is `double.ToString("g")` under the en-US culture with
//! user overrides off. On the ICU build that produced the fixtures, the
//! infinity symbols are U+221E, not the strings "Infinity". `OSDDate.AsString`
//! prints `yyyy-MM-ddTHH:mm:ssZ`, or `.ff` (hundredths, cut off rather than
//! rounded) when `Millisecond > 0`.

use chrono::{DateTime, Utc};

/// 100-nanosecond ticks in one second. `DateTime` and `TimeSpan` use this.
pub(crate) const TICKS_PER_SECOND: i64 = 10_000_000;

/// Ticks since the Unix epoch, the way `DateTime.AddSeconds` counts them.
///
/// OpenMetaverse stores a `DateTime`. Binary LLSD stores
/// `TimeSpan.TotalSeconds` as a little-endian `f64`, and `AddSeconds` does
/// not return the same millisecond: 120 ms of `2020-01-02T03:04:05` comes
/// back as 119 ms and prints `.11`, while the XML text of the original value
/// is `.12`. The ticks are what those two results differ by. An `f64` alone
/// cannot hold both.
pub(crate) fn seconds_to_ticks(seconds: f64) -> i64 {
    if !seconds.is_finite() {
        return 0;
    }
    // DateTime.AddUnits: whole seconds, then the fraction truncated toward zero.
    let integral = seconds.trunc();
    let fractional = seconds - integral;
    let whole = (integral as i64).saturating_mul(TICKS_PER_SECOND);
    let frac = (fractional * TICKS_PER_SECOND as f64) as i64;
    whole.saturating_add(frac)
}

/// `TimeSpan.TotalSeconds` for a tick count.
pub(crate) fn ticks_to_seconds(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_SECOND as f64
}

fn ticks_from_parts(secs: i64, nanos: u32) -> i64 {
    secs.saturating_mul(TICKS_PER_SECOND)
        .saturating_add((nanos as i64) / 100)
}

/// `DateTime.TryParse` for the ISO 8601 forms LLSD carries, as ticks since
/// the Unix epoch: `yyyy-MM-dd`, then optionally `T` or a space and
/// `HH:mm`, `:ss` and fraction digits, then optionally `Z` or an offset
/// `±HH:mm`. After `T` each time field takes two digits; after a space one
/// is enough, as .NET reads them. The month and day take one or two. More
/// than seven fraction digits round half to even to whole ticks. A time with no zone is taken as UTC (the C# server
/// reads it as local time and runs in UTC). Surrounding white space is
/// allowed. Other forms .NET also reads (`1/2/2020`, month names) are not.
///
/// The fraction in the text is kept (`.12` is 120 ms). It is not passed
/// through `AddSeconds`, which would turn that same instant into 119 ms.
pub(crate) fn parse_date_text(text: &str) -> Option<i64> {
    use chrono::{NaiveDate, NaiveTime};

    let s = text.trim();
    let (date, rest) = s.split_at(s.find(['T', ' ']).unwrap_or(s.len()));
    let mut parts = date.splitn(3, '-');
    let year: i32 = number_field(parts.next()?, 4, 4)?;
    let month: u32 = number_field(parts.next()?, 1, 2)?;
    let day: u32 = number_field(parts.next()?, 1, 2)?;
    let day = NaiveDate::from_ymd_opt(year, month, day)?;
    if year < 1 {
        return None;
    }
    let mut time = NaiveTime::MIN;
    let mut offset_seconds = 0i64;
    let mut fraction_ticks = 0i64;
    if !rest.is_empty() {
        let rest = &rest[1..];
        let zone_at = rest.find(['Z', '+', '-']).unwrap_or(rest.len());
        let (clock, zone) = rest.split_at(zone_at);
        let (hms, fraction) = clock
            .split_once('.')
            .map_or((clock, None), |(a, b)| (a, Some(b)));
        // After `T` the ISO form wants two digits in each time field;
        // after a space one is enough.
        let min = if s[date.len()..].starts_with('T') {
            2
        } else {
            1
        };
        let mut fields = hms.splitn(3, ':');
        let hour: u32 = number_field(fields.next()?, min, 2)?;
        let minute: u32 = number_field(fields.next()?, min, 2)?;
        let second: u32 = match fields.next() {
            Some(sec) => number_field(sec, min, 2)?,
            None if fraction.is_none() => 0,
            None => return None,
        };
        fraction_ticks = match fraction {
            None => 0,
            Some(f)
                if (1..=FRACTION_DIGITS).contains(&f.len())
                    && f.bytes().all(|b| b.is_ascii_digit()) =>
            {
                // Read as a fraction and rounded half to even to whole ticks.
                let value: f64 = format!("0.{f}").parse().ok()?;
                (value * TICKS_PER_SECOND as f64).round_ties_even() as i64
            }
            Some(_) => return None,
        };
        time = NaiveTime::from_hms_opt(hour, minute, second)?;
        offset_seconds = match zone {
            "" | "Z" => 0,
            _ => {
                let sign = if zone.starts_with('-') { -1 } else { 1 };
                let (h, m) = zone[1..].split_once(':').unwrap_or((&zone[1..], "0"));
                let h: i64 = number_field(h, 1, 2)?;
                let m: i64 = number_field(m, 1, 2)?;
                if h > 14 || m > 59 {
                    return None;
                }
                sign * (h * 3600 + m * 60)
            }
        };
    }
    let utc = day.and_time(time).and_utc();
    let secs = utc.timestamp() - offset_seconds;
    ticks_from_parts(secs, 0).checked_add(fraction_ticks)
}

/// The most fraction digits a date may carry; .NET reads any number, this
/// bound only keeps the text small.
const FRACTION_DIGITS: usize = 32;

/// A run of `min` to `max` ASCII digits.
fn number_field<T: std::str::FromStr>(text: &str, min: usize, max: usize) -> Option<T> {
    if !(min..=max).contains(&text.len()) || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

/// `OSDDate.AsString`.
pub(crate) fn format_date(ticks: i64) -> String {
    let secs = ticks.div_euclid(TICKS_PER_SECOND);
    let frac = ticks.rem_euclid(TICKS_PER_SECOND);
    let millis = frac / (TICKS_PER_SECOND / 1000);
    let Some(dt) = DateTime::<Utc>::from_timestamp(secs, 0) else {
        return "1970-01-01T00:00:00Z".to_owned();
    };
    if millis == 0 {
        return dt.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    }
    // `.ff` is the first two digits of the millisecond count, not a rounded hundredth.
    let hundredths = millis / 10;
    format!("{}{hundredths:02}Z", dt.format("%Y-%m-%dT%H:%M:%S."))
}

/// `double.ToString("g")` for en-US ICU: shortest round trip, scientific when
/// the exponent is below -4 or at least 17, and U+221E for infinities.
pub(crate) fn format_real(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-∞".to_owned()
        } else {
            "∞".to_owned()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_owned()
        } else {
            "0".to_owned()
        };
    }
    let neg = value.is_sign_negative();
    let (digits, exp) = shortest_parts(value.abs());
    let body = if !(-4..17).contains(&exp) {
        scientific(&digits, exp)
    } else {
        fixed(&digits, exp)
    };
    if neg { format!("-{body}") } else { body }
}

/// Significant digits and the scientific exponent of Rust's shortest debug form.
fn shortest_parts(value: f64) -> (String, i32) {
    let text = format!("{value:?}");
    if let Some((mant, exp_s)) = text.split_once(['e', 'E']) {
        let exp = exp_s.parse::<i32>().unwrap_or(0);
        let digits: String = mant.chars().filter(|c| *c != '.' && *c != '+').collect();
        return (digits, exp);
    }
    if let Some((int_part, frac_part)) = text.split_once('.') {
        if frac_part.chars().all(|c| c == '0') {
            let exp = int_part.len() as i32 - 1;
            return (trim_end_zeros(int_part), exp);
        }
        if int_part == "0" {
            let zeros = frac_part.chars().take_while(|c| *c == '0').count();
            let digits = frac_part[zeros..].trim_end_matches('0').to_owned();
            return (digits, -((zeros as i32) + 1));
        }
        let digits = format!("{int_part}{}", frac_part.trim_end_matches('0'));
        return (digits, int_part.len() as i32 - 1);
    }
    (trim_end_zeros(&text), text.len() as i32 - 1)
}

fn trim_end_zeros(s: &str) -> String {
    let t = s.trim_end_matches('0');
    if t.is_empty() {
        "0".to_owned()
    } else {
        t.to_owned()
    }
}

/// Scientific form `d.ddde±dd`.
///
/// `digits` comes from [`shortest_parts`] of a non-zero finite value.
/// [`format_real`] returns before that for NaN, infinities and zero. The
/// debug spelling of every other finite value contains a digit, so `digits`
/// is never empty on that path. XML, notation and `Llsd::to_osd_string` all
/// go through [`format_real`].
fn scientific(digits: &str, exp: i32) -> String {
    debug_assert!(
        !digits.is_empty(),
        "shortest_parts yields at least one digit"
    );
    let mut s = String::new();
    s.push(digits.as_bytes()[0] as char);
    if digits.len() > 1 {
        s.push('.');
        s.push_str(&digits[1..]);
    }
    s.push('e');
    s.push(if exp >= 0 { '+' } else { '-' });
    s.push_str(&format!("{:02}", exp.abs()));
    s
}

fn fixed(digits: &str, exp: i32) -> String {
    if exp < 0 {
        let mut s = String::from("0.");
        s.extend(std::iter::repeat_n('0', (-exp - 1) as usize));
        s.push_str(digits);
        return s;
    }
    let place = exp as usize;
    if place + 1 >= digits.len() {
        let mut s = digits.to_owned();
        s.extend(std::iter::repeat_n('0', place + 1 - digits.len()));
        return s;
    }
    let mut s = String::new();
    s.push_str(&digits[..=place]);
    s.push('.');
    s.push_str(&digits[place + 1..]);
    s
}

/// OpenMetaverse's XML writer appends real text with `AppendASCII`, which
/// keeps the low 8 bits of each UTF-16 unit. U+221E (∞) becomes 0x1E.
pub(crate) fn push_ascii_low(text: &str, out: &mut String) {
    for c in text.chars() {
        out.push(char::from((c as u32 & 0xff) as u8));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_the_iso_forms_try_parse_reads() {
        let at = |s: &str| parse_date_text(s);
        assert_eq!(at("2020-01-02T03:04:05Z"), Some(15_779_342_450_000_000));
        assert_eq!(at(" 2020-01-02 03:04:05 "), Some(15_779_342_450_000_000));
        assert_eq!(at("2020-01-02"), Some(15_779_232_000_000_000));
        assert_eq!(
            at("2020-01-02T03:04:05.5+02:00"),
            Some(15_779_270_455_000_000)
        );
        assert_eq!(
            at("2020-01-02T03:04:05.1234567Z"),
            Some(15_779_342_451_234_567)
        );
        assert_eq!(at("1970-01-01T00:00:00Z"), Some(0));
        // Read by .NET (C# probe, 7 Dec 2026): more fraction digits round,
        // a space allows one-digit time fields.
        assert_eq!(
            at("2020-01-02T03:04:05.12345678Z"),
            Some(15_779_342_451_234_568)
        );
        assert_eq!(at("2020-01-02 3:4"), Some(15_779_342_400_000_000));
        assert_eq!(at("2020-1-2T03:04:05Z"), Some(15_779_342_450_000_000));
        for bad in [
            "",
            "bogus",
            "2010-04-16T21:34:02+00:00Z",
            "2020-13-01",
            "2020-02-30",
            "2020-01-02T24:00:00",
            "2020-01-02T3:04:05.12Z",
            "2020-01-02T03:4:05Z",
            "2020-01-02T03Z",
            "2020-01-02 003:04:05",
        ] {
            assert_eq!(at(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn general_format_matches_en_us_icu() {
        let cases: &[(u64, &str)] = &[
            (0x0000_0000_0000_0000, "0"),
            (0x8000_0000_0000_0000, "-0"),
            (0x3ff0_0000_0000_0000, "1"),
            (0x3fb9_9999_9999_999a, "0.1"),
            (0x3ff8_0000_0000_0000, "1.5"),
            (0x412c_ecf6_77ce_d917, "947835.234"),
            (0x0000_0000_0000_0001, "5e-324"),
            (0x7fef_ffff_ffff_ffff, "1.7976931348623157e+308"),
            (0xffef_ffff_ffff_ffff, "-1.7976931348623157e+308"),
            (0xfff8_0000_0000_0000, "NaN"),
            (0x7ff0_0000_0000_0000, "∞"),
            (0xfff0_0000_0000_0000, "-∞"),
            (0x3f1a_36e2_eb1c_432d, "0.0001"),
            (0x3ee4_f8b5_88e3_68f1, "1e-05"),
            (0x3f19_f3c7_0c99_6b76, "9.9e-05"),
            (0x430c_6bf5_2634_0000, "1000000000000000"),
            (0x4341_c379_37e0_8000, "10000000000000000"),
            (0x4376_3457_85d8_a000, "1e+17"),
            (0x4415_af1d_78b5_8c40, "1e+20"),
            (0x444b_1ae4_d6e2_ef50, "1e+21"),
            (0x4009_21fb_5444_2d18, "3.141592653589793"),
            (0xbf20_2c9d_edbc_309d, "-0.0001234"),
            (0x3ff0_0000_0000_0001, "1.0000000000000002"),
            (0x0010_0000_0000_0000, "2.2250738585072014e-308"),
            (0x42dc_1221_8377_de6b, "123456789012345.67"),
            (0x3f1a_36e2_eb1c_432c, "9.999999999999999e-05"),
            (0x4163_12cf_e000_0000, "9999999"),
            (0x412e_8480_0000_0000, "1000000"),
            (0x3fd3_3333_3333_3333, "0.3"),
            (0x3fd5_5555_5555_5555, "0.3333333333333333"),
            (0x3e80_823f_7115_5233, "1.23e-07"),
            (0x444a_c4da_03bc_47e4, "9.876e+20"),
            (0x430c_6bf5_2633_ffff, "999999999999999.9"),
        ];
        for (bits, text) in cases {
            let got = format_real(f64::from_bits(*bits));
            assert_eq!(got, *text, "{bits:016x}");
        }
    }

    #[test]
    fn dates_follow_add_seconds_and_the_written_text() {
        let wires: &[([u8; 8], &str)] = &[
            (
                [0x00, 0x00, 0x40, 0x69, 0x57, 0x83, 0xd7, 0x41],
                "2020-01-02T03:04:05Z",
            ),
            (
                [0x14, 0xae, 0x47, 0x69, 0x57, 0x83, 0xd7, 0x41],
                "2020-01-02T03:04:05.11Z",
            ),
            (
                [0x3b, 0xdf, 0x47, 0x69, 0x57, 0x83, 0xd7, 0x41],
                "2020-01-02T03:04:05.12Z",
            ),
        ];
        for (raw, text) in wires {
            let seconds = f64::from_le_bytes(*raw);
            let ticks = seconds_to_ticks(seconds);
            assert_eq!(
                ticks_to_seconds(ticks).to_bits(),
                seconds.to_bits(),
                "{text}"
            );
            assert_eq!(format_date(ticks), *text);
        }
        let written = parse_date_text("2020-01-02T03:04:05.12Z").unwrap();
        assert_eq!(format_date(written), "2020-01-02T03:04:05.12Z");
        let collapsed = seconds_to_ticks(ticks_to_seconds(written));
        assert_ne!(written, collapsed);
        assert_eq!(format_date(collapsed), "2020-01-02T03:04:05.11Z");
    }

    #[test]
    fn f012_scientific_index() {
        // The finding saved no bytes. The private call was scientific on an
        // empty digit string, which indexes the first byte.
        let empty = "";
        assert!(empty.is_empty());
        assert!(std::panic::catch_unwind(|| scientific(empty, 10)).is_err());
        for exp in 0u64..2047 {
            for mant in [0u64, 1, (1 << 52) - 1] {
                for sign in [0u64, 1] {
                    let bits = (sign << 63) | (exp << 52) | mant;
                    let value = f64::from_bits(bits);
                    let text = format_real(value);
                    assert!(!text.is_empty(), "{bits:016x}");
                    if value.is_finite() && value != 0.0 {
                        let (digits, _) = shortest_parts(value.abs());
                        assert!(!digits.is_empty(), "{bits:016x}");
                    }
                }
            }
        }
    }
}

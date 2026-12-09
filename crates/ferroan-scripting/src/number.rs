// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// `double.ToString()` on .NET 10.0.14, en-US, and `float.ToString()` with the
// invariant culture, probed. The runtime source is not copied.
// YEngine calls that method for a float token.

//! Text of a `double` the way `ToString()` prints it on .NET 10, en-US, and of a
//! `float` the way `ToString()` prints it on .NET 10 with the invariant culture
//! ([`format_f32`], Q361): the LSL values `llList2Json` writes and the float
//! specifier text `llJsonSetValue` reads as an index or a member name.

pub fn format_f64(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".to_string()
        } else {
            "Infinity".to_string()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let neg = value.is_sign_negative();
    let abs = value.abs();
    let sci = format!("{abs:e}");
    let Some((coeff, exp)) = split_sci(&sci) else {
        return if neg { format!("-{sci}") } else { sci };
    };
    let body = if exp >= 17 || exp <= -5 {
        scientific(coeff, exp)
    } else {
        fixed(coeff, exp)
    };
    if neg { format!("-{body}") } else { body }
}

/// The text of a `float` as `ToString()` prints it on .NET 10 with the invariant
/// culture: the shortest round-trip digits, scientific notation when the decimal
/// exponent is 9 or more or -5 or less — unlike [`format_f64`], whose threshold
/// is 17 — `-0` for negative zero, and the names `NaN`, `Infinity` and
/// `-Infinity`. Probed against the runtime: `1e9` reads `1E+09`, `123456789`
/// reads `123456790`, `9.999999e7` reads `99999990`, `1e-5` reads `1E-05`,
/// `1e-4` reads `0.0001`, and the shortest digits are the same ones Rust's
/// `{:e}` prints. The runtime source is not copied.
pub fn format_f32(value: f32) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-Infinity".to_string()
        } else {
            "Infinity".to_string()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    let neg = value.is_sign_negative();
    let abs = value.abs();
    let sci = format!("{abs:e}");
    let Some((coeff, exp)) = split_sci(&sci) else {
        return if neg { format!("-{sci}") } else { sci };
    };
    let body = if exp >= 9 || exp <= -5 {
        scientific(coeff, exp)
    } else {
        fixed(coeff, exp)
    };
    if neg { format!("-{body}") } else { body }
}

fn split_sci(text: &str) -> Option<(&str, i32)> {
    let (coeff, exp) = text.split_once('e')?;
    let exp: i32 = exp.parse().ok()?;
    Some((coeff, exp))
}

fn scientific(coeff: &str, exp: i32) -> String {
    let sign = if exp < 0 { '-' } else { '+' };
    format!("{coeff}E{sign}{:02}", exp.unsigned_abs())
}

fn fixed(coeff: &str, exp: i32) -> String {
    let digits: String = coeff.chars().filter(|ch| *ch != '.').collect();
    if exp >= 0 {
        let left = exp as usize + 1;
        if digits.len() <= left {
            let mut out = digits;
            out.extend(std::iter::repeat_n('0', left - out.len()));
            out
        } else {
            let mut out = String::new();
            out.push_str(&digits[..left]);
            out.push('.');
            out.push_str(&digits[left..]);
            out
        }
    } else {
        let zeros = (-exp - 1) as usize;
        let mut out = String::from("0.");
        out.extend(std::iter::repeat_n('0', zeros));
        out.push_str(&digits);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::{format_f32, format_f64};

    #[test]
    fn matches_runtime_samples() {
        let samples = [
            (0x3FB999999999999Au64, "0.1"),
            (0x3EE4F8B588E368F1, "1E-05"),
            (0x4415AF1D78B58C40, "1E+20"),
            (0x400921FB54442D17, "3.1415926535897927"),
            (0x3FF0000000000005, "1.000000000000001"),
            (0x3FF0000000000000, "1"),
            (0x4059000000000000, "100"),
            (0x3F1A36E2EB1C432D, "0.0001"),
            (0x4029000000000000, "12.5"),
            (0x0000000000000000, "0"),
            (0x3F847AE147AE147B, "0.01"),
            (0x416312CFE0000000, "9999999"),
            (0x3FF8000000000000, "1.5"),
            (0x4024800000000000, "10.25"),
            (0x42D6BCC41E900000, "100000000000000"),
            (0x430C6BF526340000, "1000000000000000"),
            (0x4341C37937E08000, "10000000000000000"),
            (0x3F18E757928E0C9E, "9.5E-05"),
            (0x3F20624DD2F1A9FC, "0.000125"),
            (0x44DFE154F457EA13, "6.022E+23"),
            (0x7FF0000000000000, "Infinity"),
            (0xFFF0000000000000, "-Infinity"),
            (0x8000000000000000, "-0"),
        ];
        for (bits, text) in samples {
            assert_eq!(format_f64(f64::from_bits(bits)), text, "{bits:016X}");
        }
    }

    /// Every sample the .NET 10 probe printed for `Single.ToString` with the
    /// invariant culture (Q361, `.scratch/fprobe` category A, bits and text both
    /// from the probe): the notation threshold at 9 and -5, the specials, the
    /// sign of zero, and the shortest digits.
    #[test]
    fn matches_runtime_samples_f32() {
        let samples = [
            (0x3DCCCCCDu32, "0.1"),
            (0x3F800000, "1"),
            (0x80000000, "-0"),
            (0x40200000, "2.5"),
            (0x4B189680, "10000000"),
            (0x4B18967F, "9999999"),
            (0x4CBEBC20, "100000000"),
            (0x4B3C614E, "12345678"),
            (0x501502F9, "1E+10"),
            (0x58635FA9, "1E+15"),
            (0x5A0E1BCA, "1E+16"),
            (0x5BB1A2BC, "1E+17"),
            (0x38D1B717, "0.0001"),
            (0x3727C5AC, "1E-05"),
            (0x35C9539C, "1.5E-06"),
            (0x390173F8, "0.000123456"),
            (0x3EAAAAAB, "0.33333334"),
            (0x40490FDB, "3.1415927"),
            (0x4B800000, "16777216"),
            (0x7F7FFFFF, "3.4028235E+38"),
            (0xFF7FFFFF, "-3.4028235E+38"),
            (0x00000001, "1E-45"),
            (0xFFC00000, "NaN"),
            (0x7F800000, "Infinity"),
            (0xFF800000, "-Infinity"),
            (0x47F12065, "123456.79"),
            (0x3F800001, "1.0000001"),
            (0x4CBEBC1F, "99999990"),
            (0x60AD78EC, "1E+20"),
            (0x4E6E6B28, "1E+09"),
            (0x4E932C06, "1.234568E+09"),
            (0x4CEB79A3, "123456790"),
            (0x4E932C05, "1.2345678E+09"),
            (0x374F1FF3, "1.23456E-05"),
            (0xCE6E6B28, "-1E+09"),
            (0xBF800000, "-1"),
            (0x40000000, "2"),
            (0x3F000000, "0.5"),
            (0x42C88000, "100.25"),
            (0x4996B438, "1234567"),
            (0x56B5E621, "1E+14"),
            (0x33D6BF95, "1E-07"),
        ];
        for (bits, text) in samples {
            assert_eq!(format_f32(f32::from_bits(bits)), text, "{bits:08X}");
        }
    }
}

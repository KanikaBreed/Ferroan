// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The .NET conversions `SQLiteUserProfilesData.cs` performs on the columns it
//! reads, and the two failure texts the pinned plugin produces.
//!
//! Every rule here was measured by running .NET 10 at the pin through
//! `tools/profiles-oracle` `conv`, not read out of a source that is not in the
//! pin: `OpenMetaverse` is a NuGet package at `7dbaf74dd6` and `System.Data.SQLite`
//! is a package too. [`fixtures/profiles/conv.json`] is that run's output over
//! 65 literal cases, and [`tests`] below compares these functions with it.
//!
//! Three of the results are not what a Rust reading would give, and each is
//! load-bearing:
//!
//! * `bool.TryParse` trims NUL as well as whitespace, so `"false\u{0}"` parses
//!   and `" "` does not.
//! * `(string)x.ToString()` is not a hard cast. Member access binds tighter than
//!   the cast, so `SQLiteUserProfilesData.cs` 358 and 359 convert the value to
//!   text and *then* cast, and never throw on an integer column. The bare
//!   `(string)reader[...]` casts at 348, 353 to 357 and 360 to 365 do throw on a
//!   value that is not text.
//! * `UUID.TryParse` and `new UUID(string)` are not the same grammar. TryParse
//!   trims leading whitespace, drops the hyphens and needs exactly 32 hex
//!   digits; the constructor needs 32 or more and keeps the first 32. Neither
//!   accepts the `urn:uuid:` or `{...}` forms that Rust's own parser does.

use std::fmt;
use uuid::Uuid;

/// `GetUserPreferences` on SQLite answers this and nothing else. The statement
/// at 774-776 names `:Id` and 785 binds `"?Id"`, so the driver reports the
/// parameter it cannot supply before it reads a single row; the insert fallback
/// at 797-806 never runs.
pub(super) const PREFERENCE_READ_FAILURE: &str =
    "unknown error\nInsufficient parameters supplied to the command";

/// `GetUserAppData` on SQLite answers this for a key the table does not hold.
/// The fallback at 847-861 appends its INSERT to the SELECT text and never
/// assigns `CommandText`, so `ExecuteNonQuery` throws a `NullReferenceException`
/// and 870 copies its message into `result`.
pub(super) const APP_DATA_INSERT_FAILURE: &str =
    "Object reference not set to an instance of an object.";

/// `GetUserAppData` on SQLite answers this when the row it found holds a SQL
/// NULL in `DataKey` or `DataVal`. Those two are the only nullable columns in
/// the six tables, the `(string)` casts at 842-843 throw `InvalidCastException`
/// on `DBNull`, and the catch at 866-871 copies the message into `result` and
/// answers false. A `varchar` column is materialised as a `String` from
/// whatever class it stores, so a NULL is the only value those two casts can
/// refuse, and one message covers both columns.
///
/// The text is measured and not recalled. `(string)` of `DBNull.Value` on
/// .NET 10.0.15 throws `System.InvalidCastException` with exactly this message,
/// and `(string)null` throws nothing, which is what makes a SQL NULL — which is
/// `DBNull.Value` and never a CLR null — the one value that reaches those casts.
/// The pin's side is read at the lines named, and for the MySQL plugin it is
/// now measured too: the oracle's `get` over a seeded NULL `DataKey` row and a
/// seeded NULL `DataVal` row each record the plugin's own `result` as exactly
/// this text under MySqlConnector 2.6.2 (Q34b probe P4), so the same constant
/// serves both backends' 842-843 and 966-967. `docs/found/Q34a.md` carries why
/// the recording was left to Q34b and what it would take.
pub(super) const APP_DATA_NULL_CAST_FAILURE: &str =
    "Unable to cast object of type 'System.DBNull' to type 'System.String'.";

/// `GetUserAppData` on MySQL answers this for a key the table does not hold.
/// The miss branch at 969-981 builds its INSERT but runs it inside the SELECT's
/// reader `using` block without closing the connection, so MySqlConnector throws
/// its conn-reuse refusal, the catch at 987-992 copies the message into
/// `result` and the method answers false with nothing written — the mechanism
/// differs from the SQLite plugin's TB315 (a `CommandText` never assigned) and
/// the answer differs from the MySQL preference read's, which closes and reopens
/// before its INSERT and works (TB324). The text is measured, not recalled: the
/// pinned plugin through the oracle records exactly this string (Q34b probe P1,
/// MySqlConnector 2.6.2), and the empty `userdata` table beside it says the row
/// was never written.
pub(super) const APP_DATA_CONNECTION_REUSE_FAILURE: &str =
    "This MySqlConnection is already in use. See https://mysqlconnector.net/conn-reuse";

/// One column value as `System.Data.SQLite` materialises it.
///
/// The driver picks the CLR type from the declared column type, not from the
/// stored value: `char`, `varchar` and `text` give a `String`, `int` and its
/// variants give an `Int32`, and `binary(1)` gives a `Byte[]` holding the bytes
/// of the value's text. A SQL NULL is its own case. This mirrors that, so the
/// hard casts below throw where the pin's throw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Cell {
    Null,
    Int(i64),
    Text(String),
}

impl Cell {
    /// A hard `(string)` cast. Only text survives it.
    pub(super) fn cast_string(&self) -> Result<&str, Cast> {
        match self {
            Cell::Text(text) => Ok(text),
            _ => Err(Cast::InvalidCast),
        }
    }

    /// A hard `(int)` cast. The driver gives an `Int32` for the `int` columns
    /// this store reads, so a value outside the range arrives as an `Int64` and
    /// the cast throws.
    pub(super) fn cast_int(&self) -> Result<i32, Cast> {
        match self {
            Cell::Int(value) => i32::try_from(*value).map_err(|_| Cast::InvalidCast),
            _ => Err(Cast::InvalidCast),
        }
    }

    /// `Convert.ToString(object)`: a SQL NULL is the empty string and every
    /// other value is its `ToString`.
    pub(super) fn convert_to_string(&self) -> String {
        match self {
            Cell::Null => String::new(),
            other => other.to_string(),
        }
    }

    /// `Convert.ToInt32(object)`. A NULL converts to zero; text is parsed with
    /// the same grammar as `int.TryParse`; a value outside `i32` overflows.
    pub(super) fn convert_to_int32(&self) -> Result<i32, Convert> {
        match self {
            Cell::Null => Ok(0),
            Cell::Int(value) => i32::try_from(*value).map_err(|_| Convert::Overflow),
            Cell::Text(text) => dotnet_number(text)
                .ok_or(Convert::Format)
                .and_then(|value| i32::try_from(value).map_err(|_| Convert::Overflow)),
        }
    }

    /// `Convert.ToInt16(object)`, the conversion 271 makes of `priceforlisting`.
    /// A price past `i16::MAX` overflows and the read stops where it stands.
    pub(super) fn convert_to_int16(&self) -> Result<i16, Convert> {
        match self {
            Cell::Null => Ok(0),
            Cell::Int(value) => i16::try_from(*value).map_err(|_| Convert::Overflow),
            Cell::Text(text) => dotnet_number(text)
                .ok_or(Convert::Format)
                .and_then(|value| i16::try_from(value).map_err(|_| Convert::Overflow)),
        }
    }

    /// `Convert.ToUInt32(object)`, which 269 makes of `classifiedflags` before
    /// the `(byte)` cast truncates it. A negative value overflows.
    pub(super) fn convert_to_uint32(&self) -> Result<u32, Convert> {
        match self {
            Cell::Null => Ok(0),
            Cell::Int(value) => u32::try_from(*value).map_err(|_| Convert::Overflow),
            Cell::Text(text) => dotnet_number(text)
                .ok_or(Convert::Format)
                .and_then(|value| u32::try_from(value).map_err(|_| Convert::Overflow)),
        }
    }
}

/// `object.ToString()`, which is what the pin's `.ToString()` calls give: a SQL
/// NULL is the empty string, an integer is its decimal spelling and text is
/// itself. `to_string` on a `Cell` is therefore that rendering and not Rust's,
/// which is what every read that renders a value before a parse or a cast needs.
impl fmt::Display for Cell {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Cell::Null => Ok(()),
            Cell::Int(value) => write!(formatter, "{value}"),
            Cell::Text(text) => formatter.write_str(text),
        }
    }
}

/// A hard cast that the pinned runtime would have refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Cast {
    #[error("the column value is not the type the cast names")]
    InvalidCast,
}

/// A `Convert.To*` the pinned runtime would have refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Convert {
    #[error("the text is not a number")]
    Format,
    #[error("the number is outside the target type")]
    Overflow,
    #[error("the column value is not a number or text")]
    InvalidCast,
}

/// `bool.TryParse`: trim NUL and whitespace from both ends, then compare the
/// two words without regard to case. Nothing else parses, so `"0"` and `"1"`
/// are false and `"t"` and `"yes"` are not booleans at all.
pub(super) fn dotnet_bool_try_parse(text: &str) -> Option<bool> {
    let trimmed = trim_nul(text);
    if word_eq(trimmed, b"true") {
        Some(true)
    } else if word_eq(trimmed, b"false") {
        Some(false)
    } else {
        None
    }
}

/// .NET compares with `OrdinalIgnoreCase`, which folds case without changing the
/// length. Rust's `to_lowercase` does change it, so the comparison is over bytes
/// and the two words are ASCII.
fn word_eq(text: &str, word: &[u8]) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == word.len()
        && bytes
            .iter()
            .zip(word)
            .all(|(found, expected)| found.eq_ignore_ascii_case(expected))
}

/// .NET trims NUL as whitespace here. `char::is_whitespace` does not, so the
/// two are checked together; [`dotnet_bool_try_parse`] is the only caller.
fn trim_nul(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\0')
}

/// The number grammar `int.TryParse`, `Convert.ToInt32`, `Convert.ToInt16` and
/// `Convert.ToUInt32` share: leading and trailing whitespace, an optional sign,
/// and ASCII digits and nothing else. No thousands separator, no exponent, no
/// radix and no non-ASCII digit. Leading zeros are of any length.
///
/// The width is `i128` so that `-2147483648` comes through: .NET parses it, and
/// its magnitude overflows an `i32` while it is being built. Each caller then
/// range-checks the type it is converting to.
pub(super) fn dotnet_number(text: &str) -> Option<i128> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (negative, digits) = match trimmed.as_bytes()[0] {
        b'+' => (false, &trimmed[1..]),
        b'-' => (true, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        return Some(0);
    }
    if significant.len() > 38 {
        return None;
    }
    let mut value: u128 = 0;
    for byte in significant.bytes() {
        value = value
            .checked_mul(10)?
            .checked_add(u128::from(byte - b'0'))?;
    }
    if value > i128::MAX as u128 {
        return None;
    }
    let magnitude = value as i128;
    Some(if negative { -magnitude } else { magnitude })
}

/// `int.TryParse`: the grammar above, then the `i32` range.
pub(super) fn dotnet_int_try_parse(text: &str) -> Option<i32> {
    dotnet_number(text).and_then(|value| i32::try_from(value).ok())
}

/// `UUID.TryParse`: leading whitespace is trimmed, the hyphens are dropped, and
/// exactly 32 hex digits must remain. The result is the canonical lowercase
/// spelling, which is what `UUID.ToString()` gives.
pub(super) fn dotnet_uuid_try_parse(text: &str) -> Option<Uuid> {
    let hex = hex_only(text);
    if hex.len() != 32 {
        return None;
    }
    uuid_from_hex(&hex)
}

/// `new UUID(string)`: the same trim and hyphen removal, but 32 *or more* hex
/// digits are accepted and the first 32 are kept. Anything else throws.
pub(super) fn dotnet_new_uuid(text: &str) -> Result<Uuid, Cast> {
    let hex = hex_only(text);
    if hex.len() < 32 {
        return Err(Cast::InvalidCast);
    }
    uuid_from_hex(hex.get(..32).ok_or(Cast::InvalidCast)?).ok_or(Cast::InvalidCast)
}

/// Trim leading whitespace, drop every hyphen, and require the remainder to be
/// ASCII hex.
fn hex_only(text: &str) -> String {
    let trimmed = text.trim_start_matches(|c: char| c.is_whitespace());
    let mut hex = String::with_capacity(trimmed.len());
    for c in trimmed.chars() {
        if c == '-' {
            continue;
        }
        if !c.is_ascii_hexdigit() {
            return String::new();
        }
        hex.push(c);
    }
    hex
}

fn uuid_from_hex(hex: &str) -> Option<Uuid> {
    let mut bytes = [0u8; 16];
    for (index, byte) in bytes.iter_mut().enumerate() {
        let pair = hex.get(index * 2..index * 2 + 2)?;
        *byte = u8::from_str_radix(pair, 16).ok()?;
    }
    Some(Uuid::from_bytes(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole point of the fixture: these functions answer what .NET 10 at
    /// the pin answered, on the grammar the store's reads depend on.
    #[test]
    fn the_conversions_match_the_pinned_runtime() {
        // Compiled in, so a fixture that is missing or moved fails the build
        // rather than skipping the comparison.
        let text = include_str!("../../../../fixtures/profiles/conv.json");
        let cases: serde_json::Value =
            serde_json::from_str(text).unwrap_or_else(|error| panic!("parse conv.json: {error}"));
        let cases = cases
            .as_array()
            .unwrap_or_else(|| panic!("conv.json is an array"));
        assert!(
            cases.len() >= 60,
            "the fixture carries {} cases",
            cases.len()
        );

        for case in cases {
            let input = case["input"].as_str().unwrap_or_else(|| panic!("input"));
            let expected_bool = case["bool_try_parse"]["ok"].as_bool().unwrap();
            assert_eq!(
                dotnet_bool_try_parse(input).is_some(),
                expected_bool,
                "bool.TryParse({input:?})"
            );
            if expected_bool {
                let value = case["bool_try_parse"]["value"].as_bool().unwrap();
                assert_eq!(dotnet_bool_try_parse(input), Some(value), "{input:?}");
            }

            let expected_int = case["int_try_parse"]["ok"].as_bool().unwrap();
            assert_eq!(
                dotnet_int_try_parse(input).is_some(),
                expected_int,
                "int.TryParse({input:?})"
            );
            if expected_int {
                let value = case["int_try_parse"]["value"].as_i64().unwrap() as i32;
                assert_eq!(dotnet_int_try_parse(input), Some(value), "{input:?}");
            }

            let expected_uuid = case["uuid_try_parse"]["ok"].as_bool().unwrap();
            assert_eq!(
                dotnet_uuid_try_parse(input).is_some(),
                expected_uuid,
                "UUID.TryParse({input:?})"
            );
            if expected_uuid {
                let value = case["uuid_try_parse"]["value"].as_str().unwrap();
                assert_eq!(
                    dotnet_uuid_try_parse(input)
                        .map(|id| id.to_string())
                        .as_deref(),
                    Some(value),
                    "{input:?}"
                );
            }

            let expected_new = case["new_uuid"]["ok"].as_bool().unwrap();
            assert_eq!(
                dotnet_new_uuid(input).is_ok(),
                expected_new,
                "new UUID({input:?})"
            );
            if expected_new {
                let value = case["new_uuid"]["value"].as_str().unwrap();
                assert_eq!(
                    dotnet_new_uuid(input)
                        .map(|id| id.to_string())
                        .ok()
                        .as_deref(),
                    Some(value),
                    "{input:?}"
                );
            }

            check_convert(
                "Convert.ToInt32",
                input,
                &case["convert_to_int32"],
                Cell::Text(input.to_string())
                    .convert_to_int32()
                    .map(i64::from),
            );
            check_convert(
                "Convert.ToInt16",
                input,
                &case["convert_to_int16"],
                Cell::Text(input.to_string())
                    .convert_to_int16()
                    .map(i64::from),
            );
            check_convert(
                "Convert.ToUInt32",
                input,
                &case["convert_to_uint32"],
                Cell::Text(input.to_string())
                    .convert_to_uint32()
                    .map(i64::from),
            );
        }
    }

    /// One `Convert.To*` against the fixture: the same accept or refuse, and
    /// the same value when it accepts.
    fn check_convert(
        name: &str,
        input: &str,
        expected: &serde_json::Value,
        result: Result<i64, Convert>,
    ) {
        let expected_ok = expected["ok"]
            .as_bool()
            .unwrap_or_else(|| panic!("{name}: the fixture has no ok for {input:?}"));
        match result {
            Ok(value) => {
                assert!(
                    expected_ok,
                    "{name}({input:?}) succeeded; the fixture says it failed"
                );
                assert_eq!(
                    expected["value"].as_i64(),
                    Some(value),
                    "{name}({input:?}) value"
                );
            }
            Err(_) => assert!(
                !expected_ok,
                "{name}({input:?}) failed; the fixture says it succeeded"
            ),
        }
    }

    /// The first two are what the pinned plugin writes into `result`, measured
    /// by the oracle's `get` on a migrated database. The third is the message
    /// .NET 10.0.15 throws for `(string)DBNull.Value`, measured outside this
    /// tree and written down here: the assertion compares the store's constant
    /// with that text, so it fails when either moves, but the measurement
    /// itself is one run and not a checked-in recording.
    #[test]
    fn the_failure_texts_are_the_pinned_ones() {
        assert_eq!(
            PREFERENCE_READ_FAILURE,
            "unknown error\nInsufficient parameters supplied to the command"
        );
        assert_eq!(
            APP_DATA_INSERT_FAILURE,
            "Object reference not set to an instance of an object."
        );
        assert_eq!(
            APP_DATA_NULL_CAST_FAILURE,
            "Unable to cast object of type 'System.DBNull' to type 'System.String'."
        );
    }

    /// The hard cast and the cast after `ToString` are different operations, and
    /// the difference is what lets the pick read reach its last columns.
    #[test]
    fn a_hard_cast_throws_where_to_string_does_not() {
        let integer = Cell::Int(0);
        assert!(integer.cast_string().is_err());
        assert_eq!(integer.to_string(), "0");
        assert_eq!(integer.cast_int(), Ok(0));
        assert_eq!(Cell::Null.convert_to_string(), "");
        assert_eq!(Cell::Null.convert_to_int32(), Ok(0));
        assert_eq!(Cell::Null.cast_int(), Err(Cast::InvalidCast));
        // An integer the driver would have handed over as an Int64.
        assert_eq!(
            Cell::Int(i64::from(i32::MAX) + 1).cast_int(),
            Err(Cast::InvalidCast)
        );
    }

    /// NUL is trimmed by .NET's `bool.TryParse` and is not whitespace in Rust.
    #[test]
    fn nul_is_trimmed_where_rust_would_not() {
        assert_eq!(dotnet_bool_try_parse("false\u{0}"), Some(false));
        assert_eq!(dotnet_bool_try_parse("\u{0}true\u{0}"), Some(true));
        assert_eq!(dotnet_bool_try_parse(" "), None);
        assert_eq!(dotnet_bool_try_parse("TrueX"), None);
        assert_eq!(dotnet_bool_try_parse("0"), None);
        assert_eq!(dotnet_bool_try_parse("1"), None);
    }

    /// The UUID grammars differ from Rust's own parser, which also takes the
    /// `urn:uuid:` and brace forms.
    #[test]
    fn the_uuid_grammars_are_the_pinned_ones() {
        let canonical = "11111111-1111-4111-8111-111111111111";
        assert_eq!(
            dotnet_uuid_try_parse(canonical).map(|id| id.to_string()),
            Some(canonical.to_string())
        );
        assert!(dotnet_uuid_try_parse("urn:uuid:11111111-1111-4111-8111-111111111111").is_none());
        assert!(dotnet_uuid_try_parse("{11111111-1111-4111-8111-111111111111}").is_none());
        // TryParse needs exactly 32 hex digits; the constructor takes the first.
        assert!(dotnet_uuid_try_parse("111111111111411181111111111111111").is_none());
        assert_eq!(
            dotnet_new_uuid("111111111111411181111111111111111")
                .map(|id| id.to_string())
                .ok()
                .as_deref(),
            Some(canonical)
        );
        assert!(dotnet_new_uuid("1111111111114111811111111111111").is_err());
        // A trailing space is not whitespace-trimmed on the right.
        assert!(dotnet_uuid_try_parse(&format!("{canonical} ")).is_none());
        assert!(dotnet_uuid_try_parse(&format!(" {canonical}")).is_some());
    }
}

// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Framework/Util.cs (ParseUniversalUserIdentifier)
//   Source/OpenSim.Data/SqlLike.cs (PrefixPattern)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The `UUID.TryParse`, `Int32.TryParse`, `Int64.TryParse`, `UInt32.TryParse`
// and `Convert.ToInt32` rules below are the pinned runtime's, not a copied
// file: UtopiaSkye.OpenMetaverse 1.2.9 and .NET 10 are what the pin ships,
// `tools/friends-oracle` records their answers for the cases the friends and
// mute-list handlers reach, and the PostgreSQL regions store binds its
// `bigint` cells through `Int64.TryParse` (TB281's fix, D175).
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The .NET text rules the Robust service handlers reach, in one place.
//!
//! Every function here answers what the pinned runtime answers for the text a
//! request or a database row carries. None of them panics: a value the runtime
//! would reject is `None`, or an `Err` the caller turns into a structured
//! error.

use uuid::Uuid;

/// OpenMetaverse `UUID.TryParse`: skip leading ASCII spaces, then either 36
/// characters with hyphens at indexes 8, 13, 18 and 23, or 32 hex digits. Only
/// ASCII spaces may follow. Braces, a URN prefix and any other whitespace fail.
///
/// Every spelling the test below names is recorded, not measured by hand. The
/// friends fixture asks the pin's own handler about a leading space, a trailing
/// space, a space at each end, two spaces at each end, a tab at either end, a
/// space then a letter and the flat 32 hex spelling with a trailing space, each
/// against a row that exists, on SQLite, MySQL and PostgreSQL; the Rust replay
/// sends the same bodies and compares the replies. The rule itself is
/// `UUID.TryParse` of UtopiaSkye.OpenMetaverse.Types 1.2.9 — the package the
/// pin's `Directory.Build.props` line 31 names, and the assembly `UUID` is in,
/// not `OpenMetaverse.dll`.
pub fn parse_uuid(raw: &str) -> Option<Uuid> {
    let rest = raw.trim_start_matches(' ');
    let chars: Vec<char> = rest.chars().collect();
    if chars.len() < 32 {
        return None;
    }
    let hyphenated = chars[8] == '-';
    let body_len = if hyphenated { 36 } else { 32 };
    if chars.len() < body_len {
        return None;
    }
    if hyphenated && (chars[13] != '-' || chars[18] != '-' || chars[23] != '-') {
        return None;
    }
    if chars[body_len..].iter().any(|ch| *ch != ' ') {
        return None;
    }
    let mut body = String::with_capacity(body_len);
    for (index, ch) in chars.into_iter().take(body_len).enumerate() {
        let hyphen_slot = hyphenated && matches!(index, 8 | 13 | 18 | 23);
        if !hyphen_slot && !ch.is_ascii_hexdigit() {
            return None;
        }
        body.push(ch);
    }
    Uuid::parse_str(&body).ok()
}

/// `Util.ParseUniversalUserIdentifier(value, out uuid)`, the two-output form
/// `FriendsService.GetFriends(string)` calls. It counts UTF-16 code units as
/// C# `string.Length` does, and slices the head by code units as `value[..36]`
/// does, so an id with a name outside the basic plane still reads its uuid.
///
/// `None` is the false answer: fewer than 36 units, or a head that is not a
/// uuid. C# leaves `uuid` at `UUID.Zero` on the first and on a failed parse;
/// the caller skips the row either way.
pub fn universal_user_identifier(raw: &str) -> Option<Uuid> {
    let units = raw.encode_utf16().count();
    if units < 36 {
        return None;
    }
    if units == 36 {
        return parse_uuid(raw);
    }
    let units: Vec<u16> = raw.encode_utf16().take(36).collect();
    let head = String::from_utf16(&units).ok()?;
    parse_uuid(&head)
}

/// The whitespace .NET 10's integer parsers allow: U+0009 through U+000D and
/// U+0020, and nothing else. `char::is_whitespace` counts U+0085, U+00A0,
/// U+1680, U+2000 through U+200A, U+2028, U+2029, U+202F, U+205F, U+3000,
/// U+200B and U+FEFF too, and the parsers refuse all of them: probed on the
/// .NET 10 the pin ships, `int.TryParse` and `uint.TryParse` answer false and
/// `Convert.ToInt32` throws `FormatException` for each, leading or trailing.
/// The fixtures record the non-breaking space spellings the handlers reach.
fn is_dotnet_integer_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ')
}

/// Strips the edges .NET 10's integer parsers strip, and no others: leading
/// whitespace, then trailing NULs, then trailing whitespace again. A NUL is
/// accepted only at the end and only after that whitespace — probed: `"5\0"`,
/// `"0\0\0"` and `"5 \0"` parse, while `"5\0 "`, `"5\0\t"` and `"\05"` do
/// not — so the strip runs in that order and does not loop. What is left
/// must be sign and digits, or the parse below refuses it.
fn strip_dotnet_integer_edges(raw: &str) -> &str {
    let head = raw.trim_start_matches(is_dotnet_integer_ws);
    let without_nuls = head.trim_end_matches('\0');
    without_nuls.trim_end_matches(is_dotnet_integer_ws)
}

/// `Convert.ToInt32(string)`: the current culture's number rules, which for
/// the en-US and invariant cultures the oracle records are the edges
/// [`strip_dotnet_integer_edges`] names, an optional sign, and digits. Group
/// separators are not accepted: .NET 10 answers `FormatException` for
/// `"1,024"` under both cultures, and the friends fixture seeds a grouped
/// `Flags` and a non-breaking-space `Flags` and records the Failure each
/// answers.
///
/// `Err(ConvertError::Format)` is .NET's `FormatException` and
/// `Err(ConvertError::Overflow)` its `OverflowException`. `FriendsService`
/// lets both reach the handler, which answers Failure for either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertError {
    Format,
    Overflow,
}

pub fn convert_i32(raw: &str) -> Result<i32, ConvertError> {
    let text = strip_dotnet_integer_edges(raw);
    if !looks_like_integer(text) {
        return Err(ConvertError::Format);
    }
    text.parse::<i32>().map_err(|_| ConvertError::Overflow)
}

/// A string of ASCII digits with an optional sign, which is what .NET accepts
/// before it can report an overflow rather than a format error.
fn looks_like_integer(text: &str) -> bool {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// `Int32.TryParse`. The same edges as [`convert_i32`], the same sign and
/// digit rules, and no separators: `"+5"`, `"-0"` and `"0005"` parse, and
/// anything carrying a whitespace character .NET refuses, a NUL that is not
/// trailing, or a separator does not.
pub fn parse_i32(raw: &str) -> Option<i32> {
    strip_dotnet_integer_edges(raw).parse().ok()
}

/// `Int64.TryParse`. The same edges as [`parse_i32`] — the runtime's integer
/// parsers share the one strip — and the same sign and digit rules over a
/// wider range. Probed on .NET 10 under the invariant and the en-US cultures,
/// with identical answers, and the table recorded in
/// [docs/found/Q29b.md](../../../docs/found/Q29b.md): `"4398046513152"`,
/// `"+4398046513152"`, `"-0"` and `"-9223372036854775808"` parse, while
/// `"9223372036854775808"` (2^63), `"-9223372036854775809"`, `"1,000"`,
/// `"1_000"`, `"4398046513152.0"`, a leading NUL, a NUL followed by
/// whitespace, and the leading or trailing U+00A0 and U+0085 answer false
/// and leave the out parameter at zero. The PostgreSQL regions store binds
/// its `bigint` cells through it (TB281's fix, D175).
pub fn parse_i64(raw: &str) -> Option<i64> {
    strip_dotnet_integer_edges(raw).parse().ok()
}

/// `UInt32.TryParse`. The same edges, a leading `+` is allowed, and a leading
/// `-` is allowed only when the value is zero: probed on .NET 10, `"-0"`,
/// `"-00"`, `" -0 "` and `"-0\0"` answer true and 0, while `"-1"` answers
/// false. The mutelist fixture records `mutecrc=-0` and `mutecrc=0%00`
/// answering the list, where `mutecrc=-1` answers Failure.
pub fn parse_u32(raw: &str) -> Option<u32> {
    let text = strip_dotnet_integer_edges(raw);
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if negative {
        // A minus sign survives only on a value of zero, however many
        // leading zeros it carries.
        digits.bytes().all(|b| b == b'0').then_some(0)
    } else {
        digits.parse::<u32>().ok()
    }
}

/// `SqlLike.PrefixPattern`: escape `%`, `_` and the escape character with
/// `!`, then add `%`. The query that uses it must say `ESCAPE '!'`. An empty
/// prefix matches every value, which is why `MySQLFriendsData.GetFriends(string)`
/// returns no rows for an empty id before it builds the pattern.
pub fn like_prefix_pattern(prefix: &str) -> String {
    let mut out = String::with_capacity(prefix.len() + 8);
    for ch in prefix.chars() {
        if ch == '%' || ch == '_' || ch == '!' {
            out.push('!');
        }
        out.push(ch);
    }
    out.push('%');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_parse_takes_the_two_forms_and_nothing_else() {
        assert_eq!(
            parse_uuid("11111111-1111-4111-8111-111111111111"),
            Uuid::parse_str("11111111-1111-4111-8111-111111111111").ok()
        );
        assert!(parse_uuid("11111111111141118111111111111111").is_some());
        // The spaces, the tabs and the tail below are each a recorded step of
        // the friends fixture, asked against a row that exists on all three
        // backends: `FriendSteps` in tools/friends-oracle/ServiceCases.cs
        // records what the pin's handler answers, and the replay in
        // crates/ferroan-services/tests/friends_service.rs sends the same body
        // to this function's caller and compares the reply. The braced, the
        // uppercase and the two 32 hex spellings are recorded too. The last two
        // lines are lengths no step asks about: 35 characters, which is under the
        // 36 the hyphenated form needs, and the empty string.
        assert!(parse_uuid(" 11111111-1111-4111-8111-111111111111").is_some());
        assert!(parse_uuid("11111111-1111-4111-8111-111111111111 ").is_some());
        assert!(parse_uuid(" 11111111-1111-4111-8111-111111111111 ").is_some());
        assert!(parse_uuid("  11111111-1111-4111-8111-111111111111  ").is_some());
        assert!(parse_uuid("11111111111141118111111111111111 ").is_some());
        // A tab is not a space, and neither is anything but spaces after the body.
        assert!(parse_uuid("11111111-1111-4111-8111-111111111111\t").is_none());
        assert!(parse_uuid("\t11111111-1111-4111-8111-111111111111").is_none());
        assert!(parse_uuid("11111111-1111-4111-8111-111111111111  x").is_none());
        assert!(parse_uuid("{11111111-1111-4111-8111-111111111111}").is_none());
        assert!(parse_uuid("11111111-1111-4111-8111-11111111111").is_none());
        assert!(parse_uuid("").is_none());
    }

    #[test]
    fn universal_identifier_reads_the_head_and_rejects_a_short_id() {
        let id = "11111111-1111-4111-8111-111111111111";
        assert!(universal_user_identifier(id).is_some());
        assert!(universal_user_identifier(&format!("{id};http://grid.example/;Name")).is_some());
        assert!(universal_user_identifier("short").is_none());
        // Fewer than 36 units is short, and a 36-unit head that is not a uuid
        // is junk.
        assert!(universal_user_identifier(&"a".repeat(35)).is_none());
        assert!(universal_user_identifier("zzzzzzzz-zzzz-4zzz-8zzz-zzzzzzzzzzzz").is_none());
    }

    #[test]
    fn integer_conversions_separate_format_from_overflow() {
        assert_eq!(convert_i32(" 12 "), Ok(12));
        assert_eq!(convert_i32("abc"), Err(ConvertError::Format));
        assert_eq!(convert_i32(""), Err(ConvertError::Format));
        assert_eq!(convert_i32("99999999999"), Err(ConvertError::Overflow));
        assert_eq!(parse_i32("4294967296"), None);
        assert_eq!(parse_u32("4294967295"), Some(4294967295));
        assert_eq!(parse_u32("4294967296"), None);
        assert_eq!(parse_u32("-1"), None);
    }

    /// The edges the pinned runtime's integer parsers actually strip, probed
    /// on .NET 10 (the SDK the pin's `global.json` rolls forward to) under
    /// both the invariant and the en-US culture, and recorded by the two
    /// fixtures: `FriendSteps` in tools/friends-oracle/ServiceCases.cs sends
    /// the non-breaking-space and NUL `MyFlags` spellings and seeds a
    /// non-breaking-space `Flags`, and `MuteSteps` sends `mutecrc=-0`,
    /// `mutecrc=0%00`, a non-breaking-space `mutetype` and a NUL-terminated
    /// `mutetype`. Every assertion here is one the probe or a fixture step
    /// answers, never a guess about `char::is_whitespace`.
    #[test]
    fn integer_edges_are_the_six_the_runtime_allows_plus_trailing_nuls() {
        // The six it allows, at either end, through all three calls.
        for ws in ['\t', '\n', '\u{0b}', '\u{0c}', '\r', ' '] {
            assert_eq!(convert_i32(&format!("{ws}5")), Ok(5));
            assert_eq!(convert_i32(&format!("5{ws}")), Ok(5));
            assert_eq!(parse_i32(&format!("{ws}5")), Some(5));
            assert_eq!(parse_i32(&format!("5{ws}")), Some(5));
            assert_eq!(parse_u32(&format!("{ws}5")), Some(5));
            assert_eq!(parse_u32(&format!("5{ws}")), Some(5));
        }
        // The unicode spaces and controls the probe refused, leading and
        // trailing: no whitespace character outside the six is a space here.
        for ws in [
            '\u{85}', '\u{a0}', '\u{1680}', '\u{2000}', '\u{2002}', '\u{2003}', '\u{200a}',
            '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}', '\u{200b}', '\u{feff}',
            '\u{1c}', '\u{1f}',
        ] {
            assert_eq!(convert_i32(&format!("{ws}5")), Err(ConvertError::Format));
            assert_eq!(convert_i32(&format!("5{ws}")), Err(ConvertError::Format));
            assert_eq!(parse_i32(&format!("{ws}5")), None);
            assert_eq!(parse_i32(&format!("5{ws}")), None);
            assert_eq!(parse_u32(&format!("{ws}5")), None);
            assert_eq!(parse_u32(&format!("5{ws}")), None);
        }
        // Trailing NULs, and only after the whitespace: `"5\0"`, `"0\0\0"`,
        // `"5 \0"` and `"\t5\0"` parse; `"5\0 "`, `"5\0\t"`, `"\05"` and
        // `" \05"` do not.
        assert_eq!(convert_i32("5\0"), Ok(5));
        assert_eq!(convert_i32("5 \0\0"), Ok(5));
        assert_eq!(convert_i32("\t5\0"), Ok(5));
        assert_eq!(convert_i32("5\0 "), Err(ConvertError::Format));
        assert_eq!(convert_i32("5\0\t"), Err(ConvertError::Format));
        // The character after a NUL is written as its hex escape — `\x35` is
        // `5` and `\x37` is `7` — because the literal `\05` and `\07` look
        // like octal escapes, and clippy's `octal_escapes` refuses them
        // under `-D warnings`. The strings are the probed ones, byte for
        // byte.
        assert_eq!(convert_i32("\0\x35"), Err(ConvertError::Format));
        assert_eq!(convert_i32(" \0\x35"), Err(ConvertError::Format));
        assert_eq!(parse_i32("7\0"), Some(7));
        assert_eq!(parse_i32("7 \0"), Some(7));
        assert_eq!(parse_i32("\0\x37"), None);
        assert_eq!(parse_i32("7\0 "), None);
        assert_eq!(parse_u32("0\0\0"), Some(0));
        assert_eq!(parse_u32("5\0"), Some(5));
        assert_eq!(parse_u32("5\0 "), None);
        // `UInt32.TryParse` takes a minus sign only on zero: the mutelist
        // fixture records `mutecrc=-0` answering the list.
        assert_eq!(parse_u32("-0"), Some(0));
        assert_eq!(parse_u32("-00"), Some(0));
        assert_eq!(parse_u32(" -0 "), Some(0));
        assert_eq!(parse_u32("-0\0"), Some(0));
        assert_eq!(parse_u32("-00000000000000000000000000000"), Some(0));
        assert_eq!(parse_u32("-1"), None);
        // The sign is refused on a non-zero value however the zeros are
        // written: probed, `uint.TryParse("-01")` answers false.
        assert_eq!(parse_u32("-01"), None);
        assert_eq!(parse_u32("-001"), None);
        assert_eq!(parse_u32("- 5"), None);
        assert_eq!(parse_u32("+-5"), None);
        assert_eq!(parse_u32("+0"), Some(0));
        // The interleavings the first probe round left open, probed a second
        // time on the runtime the host rolls to now (10.0.15), which
        // reproduced every first-round answer: a NUL is accepted only where
        // whitespace is accepted, after it and never before it, and
        // whitespace after a NUL refuses the text however the two are
        // interleaved.
        assert_eq!(parse_i32("5 \0\0"), Some(5));
        assert_eq!(parse_i32("5\0\0 "), None);
        assert_eq!(parse_i32("5\0\x0B"), None);
        assert_eq!(parse_i32("5\x0B\0"), Some(5));
        assert_eq!(convert_i32("5 \0 "), Err(ConvertError::Format));
        assert_eq!(convert_i32("5\0 \0"), Err(ConvertError::Format));
        assert_eq!(convert_i32("5\0\0\0"), Ok(5));
        assert_eq!(parse_i32("+5\0"), Some(5));
        assert_eq!(parse_i32("-5\0 "), None);
        assert_eq!(parse_i32("\0 5"), None);
        assert_eq!(parse_i32("\0\0\x35"), None);
        assert_eq!(parse_i32(" \0 5"), None);
        assert_eq!(parse_u32("-0 \0"), Some(0));
        assert_eq!(parse_u32("-0\0 "), None);
        assert_eq!(parse_u32("-0\x0B"), Some(0));
    }

    /// `Int64.TryParse` over the ranges the `bigint` binds reach, probed on
    /// .NET 10 under both cultures with identical answers (the table is in
    /// docs/found/Q29b.md). Every spelling here is one the probe answered;
    /// none is a guess about `i64`'s parse.
    #[test]
    fn int64_parse_takes_the_range_and_the_same_edges() {
        // The parses, at and past the i32 range.
        assert_eq!(parse_i64("4398046513152"), Some(4398046513152));
        assert_eq!(parse_i64(" 4398046513152 "), Some(4398046513152));
        assert_eq!(parse_i64("\t4398046513152\n"), Some(4398046513152));
        assert_eq!(parse_i64("+4398046513152"), Some(4398046513152));
        assert_eq!(parse_i64("  +4398046513152"), Some(4398046513152));
        assert_eq!(parse_i64("-4398046513152"), Some(-4398046513152));
        assert_eq!(parse_i64("-0"), Some(0));
        assert_eq!(parse_i64("9223372036854775807"), Some(i64::MAX));
        assert_eq!(parse_i64("-9223372036854775808"), Some(i64::MIN));
        // The failures: past the range, and the shapes the i32 table already
        // records — separators, a decimal point, hex, an exponent, and the
        // whitespace and NUL orders.
        assert_eq!(parse_i64("9223372036854775808"), None);
        assert_eq!(parse_i64("-9223372036854775809"), None);
        assert_eq!(parse_i64(""), None);
        assert_eq!(parse_i64("not-a-number"), None);
        assert_eq!(parse_i64("1,000"), None);
        assert_eq!(parse_i64("1_000"), None);
        assert_eq!(parse_i64("4398046513152.0"), None);
        assert_eq!(parse_i64("0x10"), None);
        assert_eq!(parse_i64("1E3"), None);
        assert_eq!(parse_i64("4398046513152\u{0}"), Some(4398046513152));
        assert_eq!(parse_i64("4398046513152 \u{0}"), Some(4398046513152));
        assert_eq!(parse_i64("4398046513152\u{0}\u{0}"), Some(4398046513152));
        assert_eq!(parse_i64("5\u{0}\u{0}\u{0}\u{0}\u{0}"), Some(5));
        assert_eq!(parse_i64("\u{0}4398046513152"), None);
        assert_eq!(parse_i64("4398046513152\u{0} "), None);
        assert_eq!(parse_i64("4398046513152\u{0}\u{0b}"), None);
        assert_eq!(parse_i64("4398046513152\u{0b}\u{0}"), Some(4398046513152));
        assert_eq!(parse_i64("\u{a0}4398046513152"), None);
        assert_eq!(parse_i64("4398046513152\u{a0}"), None);
        assert_eq!(parse_i64("4398046513152\u{85}"), None);
    }

    #[test]
    fn like_pattern_escapes_the_three_metacharacters() {
        assert_eq!(like_prefix_pattern("ab"), "ab%");
        assert_eq!(like_prefix_pattern("a%b_c!d"), "a!%b!_c!!d%");
        assert_eq!(like_prefix_pattern(""), "%");
    }
}

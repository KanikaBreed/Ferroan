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
// The `UUID.TryParse` and `Convert.ToInt32` rules below are the pinned
// runtime's, not a copied file: UtopiaSkye.OpenMetaverse 1.2.9 and .NET 10 are
// what the pin ships, and `tools/friends-oracle` records their answers for the
// cases the friends and mute-list handlers reach.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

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

/// `Convert.ToInt32(string)`: the current culture's number rules, which for
/// the en-US and invariant cultures the oracle records are leading and
/// trailing whitespace, an optional sign, and digits. Group separators are
/// not accepted: .NET 10 answers `FormatException` for `"1,024"` under both
/// cultures, and the friends fixture seeds a grouped `Flags` and records the
/// Failure that answers.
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
    let text = raw.trim();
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

/// `Int32.TryParse`. The same whitespace and sign rules, and no separators.
pub fn parse_i32(raw: &str) -> Option<i32> {
    raw.trim().parse().ok()
}

/// `UInt32.TryParse`. Whitespace at either end is allowed; a `-` is refused.
/// A leading `+` is allowed, as .NET allows it for an unsigned type.
pub fn parse_u32(raw: &str) -> Option<u32> {
    let text = raw.trim();
    if text.starts_with('-') {
        return None;
    }
    let digits = text.strip_prefix('+').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u32>().ok()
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

    #[test]
    fn like_pattern_escapes_the_three_metacharacters() {
        assert_eq!(like_prefix_pattern("ab"), "ab%");
        assert_eq!(like_prefix_pattern("a%b_c!d"), "a!%b!_c!!d%");
        assert_eq!(like_prefix_pattern(""), "%");
    }
}

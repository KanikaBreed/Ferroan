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
// The `UUID.TryParse`, `Int32.TryParse`, `Int64.TryParse`, `UInt32.TryParse`,
// `UInt64.Parse`, `Byte.Parse`, `Boolean.Parse` and `Convert.ToInt32` rules
// below are the pinned runtime's, not a copied file: UtopiaSkye.OpenMetaverse
// 1.2.9 and .NET 10 are what the pin ships, and `tools/friends-oracle` records
// their answers. The cases the friends and mute-list handlers reach are
// recorded in the two service fixtures; the `Int64` fold the PostgreSQL
// regions store binds its `bigint` cells through (TB281's fix, D175) is
// recorded in `fixtures/friends/dotnet-parse.json`, which `cargo xtask friends
// parse-generate` writes from the pin's own `PGSQLManager.CreateParameterValue`
// and `parse-verify` re-checks. The probes `docs/found/Q33d.md` records cover
// the groups service's stored-cell reads.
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
    parse_uuid_body(raw, false)
}

/// The `UUID(string)` constructor, which `BuildFolder`, `BuildItem` and
/// `HandleCreateUserInventory` read their uuid fields with. It takes the same
/// two forms as [`parse_uuid`] and refuses the same bodies, but the tail after
/// the body is not read at all: probed on .NET 10 against
/// `UtopiaSkye.OpenMetaverse.Types` 1.2.9, `"<uuid>\0"`, `"<uuid>\t"`,
/// `"<uuid>\0 "` and `"<uuid> garbage"` all construct, where
/// `UUID.TryParse` answers false for the first three, and a leading NUL, a
/// NUL inside the body or a body one character short throws for both. So the
/// constructor skips leading spaces, validates the 36- or 32-character body
/// the same way, and ignores everything past it.
pub fn parse_uuid_ctor(raw: &str) -> Option<Uuid> {
    parse_uuid_body(raw, true)
}

fn parse_uuid_body(raw: &str, ignore_tail: bool) -> Option<Uuid> {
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
    if !ignore_tail && chars[body_len..].iter().any(|ch| *ch != ' ') {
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
/// but not U+200B or U+FEFF, and `parse_bool`'s tests pin the refusal of
/// those two. The parsers refuse every whitespace character outside the six:
/// probed on the .NET 10 the pin ships, `int.TryParse` and `uint.TryParse`
/// answer false and `Convert.ToInt32` throws `FormatException`, leading or
/// trailing; the round-8 probe records the same refusal for U+200B and U+FEFF
/// from `Int32.Parse`, `UInt32.Parse`, `UInt64.Parse`, `Byte.Parse` and
/// `UInt64.TryParse`. The fixtures record the non-breaking space spellings
/// the handlers reach.
fn is_dotnet_integer_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | ' ')
}

/// Strips the edges .NET 10's integer parsers strip, and no others: leading
/// whitespace, then trailing NULs, then trailing whitespace again. A NUL is
/// accepted only at the end and only after that whitespace — probed: `"5\0"`,
/// `"0\0\0"` and `"5 \0"` parse, while `"5\0 "`, `"5\0\t"` and `"\05"` do
/// not — so the strip runs in that order and does not loop. What is left
/// must be sign and digits, or the parse below refuses it. The round-8 probe
/// answers the same for `UInt64.Parse`/`TryParse` and `Byte.Parse`
/// (`docs/found/Q33d.md`): `"8\0"`, `"8 \0"` and
/// `"18446744073709551615\0"` parse, while `"\08"`, `"8\0 "` and every
/// leading, interior or post-whitespace NUL do not.
pub(crate) fn strip_dotnet_integer_edges(raw: &str) -> &str {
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
///
/// The PostgreSQL regions store binds its eleven `integer` columns through it,
/// and the pin's own answers for the twenty recorded spellings are in
/// [fixtures/friends/dotnet-parse.json](../../../fixtures/friends/dotnet-parse.json)
/// under `integer_cases`: `cargo xtask friends parse-generate` writes them by
/// asking the pin's `PGSQLManager.CreateParameterValue` with `"integer"`, and
/// [`recorded_integer_folds`] reads them into the regions store's bind fold.
/// Their values sit inside the `Int32` range, because past it this parser and
/// [`parse_i64`] answer the same refusal and an edge character wrapped around
/// one proves nothing about the strip.
pub fn parse_i32(raw: &str) -> Option<i32> {
    strip_dotnet_integer_edges(raw).parse().ok()
}

/// `Int64.TryParse`. The same edges as [`parse_i32`] — the runtime's integer
/// parsers share the one strip — and the same sign and digit rules over a
/// wider range, so `"4398046513152"`, `"+4398046513152"`, `"-0"` and
/// `"-9223372036854775808"` parse while `"9223372036854775808"` (2^63),
/// `"-9223372036854775809"`, `"1,000"`, `"1_000"`, `"4398046513152.0"`, a
/// leading NUL, a NUL followed by whitespace, and the leading or trailing
/// U+00A0 and U+0085 do not.
///
/// The recording of those answers is
/// [fixtures/friends/dotnet-parse.json](../../../fixtures/friends/dotnet-parse.json),
/// which `cargo xtask friends parse-generate` writes by asking the pin's own
/// `PGSQLManager.CreateParameterValue` and `cargo xtask friends parse-verify`
/// re-runs against; [`recorded_bigint_folds`] reads it and the test below
/// compares this function with it spelling by spelling, so no expected value
/// here is copied out of a document. The PostgreSQL regions store binds its
/// `bigint` cells through it (TB281's fix, D175).
pub fn parse_i64(raw: &str) -> Option<i64> {
    strip_dotnet_integer_edges(raw).parse().ok()
}

/// The sign-and-digits rule the three unsigned parsers share, probed on
/// .NET 10.0.15 for `UInt32`, `UInt64` and `Byte` alike: a leading `-` only
/// on a value of zero however many leading zeros it carry, a leading `+`,
/// and ASCII digits after either sign. `"-0"`, `"-00"`, `" -0 "`, `" -0\t"`
/// and `"-0\0"` answer zero, while `"-1"`, `"-01"`, `"- 5"`, `"+-5"` and
/// `"-9223372036854775808"` do not.
fn unsigned_parts(text: &str) -> Option<(bool, &str)> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((negative, digits))
}

/// `UInt32.TryParse`. The same edges, a leading `+` is allowed, and a leading
/// `-` is allowed only when the value is zero: probed on .NET 10, `"-0"`,
/// `"-00"`, `" -0 "` and `"-0\0"` answer true and 0, while `"-1"` answers
/// false. The mutelist fixture records `mutecrc=-0` and `mutecrc=0%00`
/// answering the list, where `mutecrc=-1` answers Failure.
pub fn parse_u32(raw: &str) -> Option<u32> {
    let (negative, digits) = unsigned_parts(strip_dotnet_integer_edges(raw))?;
    if negative {
        digits.bytes().all(|b| b == b'0').then_some(0)
    } else {
        digits.parse::<u32>().ok()
    }
}

/// `Byte.Parse` of a stored cell (`GroupsService.cs` 1210, the notice's
/// `AttachmentType`, read only when `HasAttachment` is `1`): [`parse_u32`]'s
/// edges and sign rule to the byte width. Probed on .NET 10.0.15 under both
/// cultures: `"255"` answers 255, `"256"`, `"300"`, `"-1"` and `"-5"` answer
/// `OverflowException`, and `"-0"`, `"+0"` and `"0\0"` answer 0; every
/// whitespace, NUL and unicode-space answer is [`parse_u32`]'s to the
/// character.
pub fn parse_u8(raw: &str) -> Option<u8> {
    let (negative, digits) = unsigned_parts(strip_dotnet_integer_edges(raw))?;
    if negative {
        digits.bytes().all(|b| b == b'0').then_some(0)
    } else {
        digits.parse::<u8>().ok()
    }
}

/// `UInt64.Parse` and `UInt64.TryParse` of a stored powers mask
/// (`GroupsService.cs` 330, 419, 425, 716, 1089 and 1112; `GroupRules.cs`
/// 171, where a mask that does not parse skips the role instead of throwing):
/// [`parse_u32`]'s edges and sign rule to the 64-bit width. Probed on
/// .NET 10.0.15 under both cultures over the twenty-eight spellings
/// `docs/found/Q33d.md`'s round-2 probe ran plus the round-8 edge matrix:
/// `"8\0"`, `"8 \0"` and `"18446744073709551615\0"` parse, `"\08"`, `"8\0 "`
/// and `"18446744073709551616"` do not, and every whitespace character
/// outside the six is a `FormatException` or false.
pub fn parse_u64(raw: &str) -> Option<u64> {
    unsigned_parse(raw)
}

/// `Convert.ToByte(string)`: the same stripped edges as [`convert_i32`],
/// then the byte range. Out of range is .NET's `OverflowException`, as is
/// anything too large to parse - probed on .NET 10: `"-1"` and `"300"` both
/// throw it and `"255"` converts, while the whitespace and NUL edges answer
/// exactly as [`convert_i32`]'s do.
pub fn convert_u8(raw: &str) -> Result<u8, ConvertError> {
    let text = strip_dotnet_integer_edges(raw);
    if !looks_like_integer(text) {
        return Err(ConvertError::Format);
    }
    match text.parse::<i64>() {
        Ok(value) if (0..=255).contains(&value) => Ok(value as u8),
        _ => Err(ConvertError::Overflow),
    }
}

/// `Int16.Parse` (`short.Parse`). The same edges as [`parse_i32`] and the same
/// sign and digit rules, over the `short` range: probed on .NET 10, `" 5"`,
/// `"5 "`, `"5\0"`, `"+5"` and `"-5"` parse, while `"32768"`, `"-32769"` and
/// `"65535"` answer an `OverflowException` and `"1,024"` a `FormatException`.
/// The inventory write handlers read their folder `TYPE` with it.
pub fn parse_i16(raw: &str) -> Option<i16> {
    strip_dotnet_integer_edges(raw).parse().ok()
}

/// `UInt16.Parse` (`ushort.Parse`). The edges of [`parse_u32`] over the
/// `ushort` range, the minus sign surviving only on zero: probed on .NET 10,
/// `" 7 "` and `"7\0"` and `"+5"` parse, `"-0"`, `"-00"` and `"-0\0"` answer
/// 0, while `"65536"` and `"-1"` throw. The inventory write handlers read
/// their folder `Version` with it.
pub fn parse_u16(raw: &str) -> Option<u16> {
    unsigned_parse(raw).and_then(|value| u16::try_from(value).ok())
}

/// `Byte.Parse`. The edges of [`parse_u32`] over the `byte` range: probed on
/// .NET 10, `" 3"` and `"-0"` parse, while `"256"` and `"-1"` throw. The
/// inventory write handlers read their item `SaleType` with it.
pub fn parse_byte(raw: &str) -> Option<u8> {
    unsigned_parse(raw).and_then(|value| u8::try_from(value).ok())
}

/// The unsigned edge rule [`parse_u32`] applies: the stripped text, an
/// optional `+`, or a `-` whose value is zero, and ASCII digits. The returned
/// value is the digits as `u64`, so the callers narrow to their own range.
fn unsigned_parse(raw: &str) -> Option<u64> {
    let (negative, digits) = unsigned_parts(strip_dotnet_integer_edges(raw))?;
    if negative {
        digits.bytes().all(|b| b == b'0').then_some(0)
    } else {
        digits.parse::<u64>().ok()
    }
}

/// `Boolean.Parse` and `bool.Parse` of a stored cell (`GroupsService.cs`
/// 361, the grid user's `Online`): **not** the integer edges. Probed on
/// .NET 10.0.15 under both cultures over every character of the Unicode
/// `White_Space` property and the controls around it, the parser trims NUL
/// and every whitespace character from both ends, in any interleaving —
/// `"\0True"`, `"True\0 "`, `"True \0"`, U+0085, U+00A0, U+2000, U+3000 and
/// `"tRUE\t\0"` all answer — while U+001C, U+007F, U+200B, U+FEFF and an
/// interior NUL or space answer `FormatException`. The words are `true` and
/// `false` in any case, and nothing else parses.
/// The inventory write handlers read their item `GroupOwned` with it. The
/// same rule is `estate::model::parse_dotnet_bool`; it stays there and this
/// is the form the grid user's `Online` and the inventory handlers share.
pub fn parse_bool(raw: &str) -> Option<bool> {
    let trimmed = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    if trimmed.eq_ignore_ascii_case("true") {
        Some(true)
    } else if trimmed.eq_ignore_ascii_case("false") {
        Some(false)
    } else {
        None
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

/// The `bigint` spellings the round recorded and
/// [docs/found/Q29b.md](../../../docs/found/Q29b.md) reports, so a recording
/// that lost or grew one fails the tests that read it instead of changing
/// quietly. `regions_null.rs` holds its fixture to the same count for the same
/// reason.
#[cfg(test)]
pub(crate) const RECORDED_FOLDS: usize = 29;

/// The `integer` spellings, recorded beside the `bigint` ones under their own
/// key so neither block can move the other. The version 10 `regions` table
/// carries eleven `integer` columns as well as the five `bigint` handles, and
/// the store's bind fold holds `int.TryParse`'s edges for them. Their values
/// sit inside the `Int32` range on purpose: past it the runtime's two integer
/// parsers answer the same zero, so an edge character wrapped around an
/// out-of-range value proves nothing about the strip, which is why the
/// `bigint` block — every spelling of it past `i32::MAX` or negative — cannot
/// cover this ground however many spellings it grew.
#[cfg(test)]
pub(crate) const RECORDED_INTEGER_FOLDS: usize = 20;

/// One recorded fold: a spelling, and what the pin's ladder answered for it
/// under the field type the probe asked about.
#[cfg(test)]
pub(crate) struct RecordedFold {
    /// The shape the spelling is, under the label the probe gave it.
    pub label: String,
    /// The text the pin was asked about, exactly as recorded.
    pub spelling: String,
    /// Whether the branch's own parser answered true: `long.TryParse` for a
    /// `bigint` cell, `int.TryParse` for an `integer` one.
    pub ok: bool,
    /// The value the pin's ladder returned: the parsed one, or zero when the
    /// parse failed. This is what a `bigint` cell binds as (D175) and what an
    /// `integer` cell binds as.
    pub value: i64,
}

/// The recorded folds, in the file's order, from
/// [fixtures/friends/dotnet-parse.json](../../../fixtures/friends/dotnet-parse.json).
///
/// `cargo xtask friends parse-generate` writes that file by calling the pin's
/// own `PGSQLManager.CreateParameterValue(object, string)` once per field type
/// — the ladder at `Source/OpenSim.Data.PGSQL/PGSQLManager.cs` 200–243 — with
/// `"bigint"` for the [`RECORDED_FOLDS`] spellings under the `cases` key and
/// `"integer"` for the [`RECORDED_INTEGER_FOLDS`] more under `integer_cases`,
/// every spelling asked at the revision `docs/REFERENCES.md` pins under the
/// invariant and the en-US cultures. `cargo xtask friends parse-verify` re-runs
/// it and compares the whole file, which is what keeps the file true: the tests
/// read the file as the pin's answer, so an edit to it is an edit to the test.
/// The tests that read this —
/// [`int64_parse_takes_the_range_and_the_same_edges`] below and the regions
/// store's bind fold, on both of its branches — take every expected value from
/// it, so none carries a number transcribed from a document.
///
/// The reader holds the file to what that recording promises: the revision
/// `docs/REFERENCES.md` pins, exactly the block's own case count, the two
/// cultures agreeing on every one, the ladder answering the branch's own
/// integer type with a value that is the parse's answer or zero, and the code
/// points rebuilding the spelling. A hand-edited, truncated or stale file
/// therefore fails here rather than passing the tests below it.
#[cfg(test)]
fn recorded_folds(key: &str, pinned_type: &str, expected: usize) -> Vec<RecordedFold> {
    const FIXTURE: &str = include_str!("../../../fixtures/friends/dotnet-parse.json");
    let parsed: serde_json::Value =
        serde_json::from_str(FIXTURE).expect("dotnet-parse.json is JSON");
    // The same constant the crate's other fixture replays compare their
    // `pin` field with, so a pin move fails this reader too and the recording
    // is regenerated rather than left behind.
    assert_eq!(
        parsed["revision"].as_str(),
        Some(ferroan_http::REFERENCE_TRANQUILLITY_REVISION),
        "the recording is not made at the pin docs/REFERENCES.md names"
    );
    let cases = parsed
        .as_object()
        .and_then(|object| object.get(key))
        .and_then(|block| block.as_array())
        .unwrap_or_else(|| panic!("the recording holds no {key} block"));
    let found = cases.len();
    assert_eq!(
        found, expected,
        "the {key} recording holds {found} spellings and docs/found/Q29b.md \
         reports {expected}"
    );

    let mut folds = Vec::with_capacity(cases.len());
    for case in cases {
        let label = case["label"].as_str().unwrap_or("a case with no label");
        let spelling = case["spelling"]
            .as_str()
            .unwrap_or_else(|| panic!("{label}: the case records no spelling"));
        let codepoints: Vec<u32> = case["codepoints"]
            .as_array()
            .unwrap_or_else(|| panic!("{label}: the case records no code points"))
            .iter()
            .map(|point| {
                point
                    .as_u64()
                    .and_then(|value| u32::try_from(value).ok())
                    .unwrap_or_else(|| panic!("{label}: a code point is not a number"))
            })
            .collect();
        let rebuilt: String = codepoints
            .iter()
            .map(|point| {
                char::from_u32(*point)
                    .unwrap_or_else(|| panic!("{label}: code point {point} is no character"))
            })
            .collect();
        assert_eq!(
            rebuilt, spelling,
            "{label}: the recorded code points do not rebuild the spelling"
        );

        let invariant = &case["answers"]["invariant"];
        assert_eq!(
            invariant, &case["answers"]["en_us"],
            "{label}: the two cultures disagree, and the port answers one value"
        );
        let ok = invariant["ok"]
            .as_bool()
            .unwrap_or_else(|| panic!("{label}: the case records no answer"));
        let value = invariant["value"]
            .as_i64()
            .unwrap_or_else(|| panic!("{label}: the answer is not an integer"));
        assert_eq!(
            invariant["pinned_type"].as_str(),
            Some(pinned_type),
            "{label}: the pin's ladder did not answer {pinned_type}"
        );
        assert_eq!(
            invariant["pinned_value"].as_i64(),
            Some(if ok { value } else { 0 }),
            "{label}: the ladder's value is not the parse's answer or zero"
        );

        folds.push(RecordedFold {
            label: label.to_owned(),
            spelling: spelling.to_owned(),
            ok,
            value,
        });
    }
    folds
}

/// The `bigint` folds: what the pin's ladder answers for a `bigint` cell, the
/// five handle columns the version 10 `regions` table carries under that type.
/// This is TB281's fix, [D175](../../../docs/DECISIONS.md).
#[cfg(test)]
pub(crate) fn recorded_bigint_folds() -> Vec<RecordedFold> {
    recorded_folds("cases", "System.Int64", RECORDED_FOLDS)
}

/// The `integer` folds: what the pin's ladder answers for an `integer` cell,
/// the eleven columns the same table carries under that type. The two blocks
/// are read through the one function and held to their own case counts and
/// their own ladder types, so neither can stand in for the other and a probe
/// that asked the wrong branch fails here rather than recording an answer the
/// store never binds.
#[cfg(test)]
pub(crate) fn recorded_integer_folds() -> Vec<RecordedFold> {
    recorded_folds("integer_cases", "System.Int32", RECORDED_INTEGER_FOLDS)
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

    /// The round-8 matrix for the three parsers the groups service's stored
    /// cells reach: `Byte.Parse`, `UInt64.Parse`/`TryParse` and
    /// `Boolean.Parse`. Every literal is one the .NET 10.0.15 probe answers
    /// under both cultures alike, and the whitespace loops run the probe's
    /// complete `White_Space` set (`docs/found/Q33d.md` records the run). The
    /// boolean edges are the parser's own and not the integer ones: NUL and
    /// every whitespace character trim at both ends in any interleaving,
    /// while the controls outside `White_Space`, an interior NUL and any
    /// other text do not.
    #[test]
    fn byte_uint64_and_boolean_edges_are_the_probed_ones() {
        // Byte.Parse: the width, the sign-on-zero rule and the shared edges.
        assert_eq!(parse_u8("255"), Some(255));
        assert_eq!(parse_u8(" 5 "), Some(5));
        assert_eq!(parse_u8("256"), None);
        assert_eq!(parse_u8("300"), None);
        assert_eq!(parse_u8("-0"), Some(0));
        assert_eq!(parse_u8("+0"), Some(0));
        assert_eq!(parse_u8("-1"), None);
        assert_eq!(parse_u8("0\0"), Some(0));
        assert_eq!(parse_u8("0\0\0"), Some(0));
        assert_eq!(parse_u8("5\0"), Some(5));
        assert_eq!(parse_u8("5 \0"), Some(5));
        assert_eq!(parse_u8("5\0 "), None);
        assert_eq!(parse_u8("5\0\t"), None);
        // The character after a NUL is written as its hex escape, as above.
        assert_eq!(parse_u8("\0\x35"), None);
        assert_eq!(parse_u8("5.0"), None);
        // UInt64.Parse / TryParse: the width, the signs and the shared edges.
        assert_eq!(parse_u64("18446744073709551615"), Some(u64::MAX));
        assert_eq!(
            parse_u64("9223372036854775808"),
            Some(9_223_372_036_854_775_808)
        );
        assert_eq!(parse_u64("18446744073709551616"), None);
        assert_eq!(parse_u64("-9223372036854775808"), None);
        assert_eq!(parse_u64("-0"), Some(0));
        assert_eq!(parse_u64("-00"), Some(0));
        assert_eq!(parse_u64(" -0 "), Some(0));
        assert_eq!(parse_u64(" -0\t"), Some(0));
        assert_eq!(parse_u64("-8"), None);
        assert_eq!(parse_u64("+8"), Some(8));
        assert_eq!(parse_u64(" 5 "), Some(5));
        assert_eq!(parse_u64("8\t"), Some(8));
        assert_eq!(parse_u64("8\0"), Some(8));
        assert_eq!(parse_u64("8 \0"), Some(8));
        assert_eq!(parse_u64("18446744073709551615\0"), Some(u64::MAX));
        assert_eq!(parse_u64("\08"), None);
        assert_eq!(parse_u64("8\0 "), None);
        assert_eq!(parse_u64("5\u{b}\0"), Some(5));
        assert_eq!(parse_u64("5\0\u{b}"), None);
        assert_eq!(parse_u64("140737488355328\0"), Some(140_737_488_355_328));
        assert_eq!(parse_u64("\u{a0}140737488355328"), None);
        assert_eq!(parse_u64("140737488355328\0 "), None);
        assert_eq!(parse_u64("8.0"), None);
        assert_eq!(parse_u64(""), None);
        assert_eq!(parse_u64("0x8"), None);
        assert_eq!(parse_u64("1_000"), None);
        assert_eq!(parse_u64("1,000"), None);
        assert_eq!(parse_u64("1e3"), None);
        assert_eq!(parse_u64("\u{ff18}"), None);
        assert_eq!(parse_u64("+ 8"), None);
        assert_eq!(parse_u64("- 0"), None);
        // The complete White_Space property, the probe's own list: the six it
        // allows answer 5 at either end through both unsigned parsers, and
        // every character outside the six is refused by both.
        let mut white_space = vec![
            '\t', '\n', '\u{b}', '\u{c}', '\r', ' ', '\u{85}', '\u{a0}', '\u{1680}', '\u{2028}',
            '\u{2029}', '\u{202f}', '\u{205f}', '\u{3000}',
        ];
        white_space.extend('\u{2000}'..='\u{200a}');
        for c in white_space {
            let six = matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ');
            let byte_answer = six.then_some(5u8);
            let u64_answer = six.then_some(5u64);
            assert_eq!(
                parse_u8(&format!("{c}5")),
                byte_answer,
                "U+{:04X} byte",
                c as u32
            );
            assert_eq!(
                parse_u8(&format!("5{c}")),
                byte_answer,
                "U+{:04X} byte",
                c as u32
            );
            assert_eq!(
                parse_u64(&format!("{c}5")),
                u64_answer,
                "U+{:04X} u64",
                c as u32
            );
            assert_eq!(
                parse_u64(&format!("5{c}")),
                u64_answer,
                "U+{:04X} u64",
                c as u32
            );
            // The same set trims around both boolean words, and only around
            // them: the integers answer a `FormatException` for it either way.
            assert_eq!(
                parse_bool(&format!("{c}True")),
                Some(true),
                "U+{:04X}",
                c as u32
            );
            assert_eq!(
                parse_bool(&format!("True{c}")),
                Some(true),
                "U+{:04X}",
                c as u32
            );
            assert_eq!(
                parse_bool(&format!("{c}False")),
                Some(false),
                "U+{:04X}",
                c as u32
            );
            assert_eq!(
                parse_bool(&format!("False{c}")),
                Some(false),
                "U+{:04X}",
                c as u32
            );
        }
        // Boolean.Parse over the probed literals: NUL and whitespace at both
        // ends in any interleaving, the words in any case.
        for value in [
            "True",
            "TRUE",
            "true",
            "TrUe",
            "True\0",
            "TRUE\0",
            "True\0\0",
            "True ",
            "True\t",
            " True ",
            "True\n",
            "\0True",
            " \0True",
            "True\0\t",
            "\tTrue\r",
            "True\u{b}",
            "True \u{b}\0",
            "\u{85}True",
            "True\u{85}",
            "\u{a0}True",
            "True\u{a0}",
            "\u{2000}True",
            "True\u{2000}",
            "\u{2028}True",
            "True\u{2029}",
            "\u{1680}True",
            "\u{202f}True",
            "\u{205f}True",
            "\u{200a}True",
            "True\u{3000}",
            "\u{3000}True",
            "\0\0True",
            "True\0\0\0",
            "True\0 \t\0",
            "\u{b}\0True",
            "tRUE\u{9}\0",
            "\u{b}True\u{b}",
            "True \0",
            "True\0 ",
            "TRUE\0 ",
            "\u{a0}TRUE\u{a0}",
        ] {
            assert_eq!(parse_bool(value), Some(true), "{value:?}");
        }
        for value in [
            "False",
            "FALSE",
            "fAlSe",
            "False\0",
            "False ",
            "\0False",
            "False\u{a0}",
            "\u{a0}False",
            "False\u{85}",
            "False\u{3000}",
            "False\0 ",
        ] {
            assert_eq!(parse_bool(value), Some(false), "{value:?}");
        }
        // The controls outside White_Space, the interior NUL and the interior
        // space, and every text that is not one of the two words.
        for value in [
            "\u{1c}True",
            "True\u{1c}",
            "\u{1f}True",
            "True\u{1f}",
            "\u{7f}True",
            "\u{200b}True",
            "True\u{200b}",
            "\u{feff}True",
            "True\u{feff}",
            "\u{1c}True\u{1c}",
            "False\u{1c}",
            "False\u{200b}",
            "Tr\0ue",
            "True\0True",
            "yes",
            "1",
            "0",
            "True 5",
            "",
            " ",
            "\t",
        ] {
            assert_eq!(parse_bool(value), None, "{value:?}");
        }
    }

    /// `Int64.TryParse` over the ranges the `bigint` binds reach. Every
    /// expected value comes from the recording [`recorded_bigint_folds`] reads,
    /// which `cargo xtask friends parse-generate` writes by asking the pin's own
    /// `PGSQLManager.CreateParameterValue`, so nothing here is transcribed from
    /// a document and regenerating the fixture re-derives every one of them.
    #[test]
    fn int64_parse_takes_the_range_and_the_same_edges() {
        let folds = recorded_bigint_folds();
        // The recording separates the behaviours the port has to reproduce, so a
        // wrong implementation cannot match it: a fold through `int.TryParse`
        // answers zero on the spellings past the i32 range and one that
        // saturated instead of refusing answers `i64::MAX` on 2^63; `str::trim`
        // accepts the leading and trailing U+00A0 and the trailing U+0085 the
        // runtime refuses; a NUL strip that loops accepts the leading NUL, the
        // NUL-then-space and the NUL-then-vertical-tab; and a `NumberStyles`
        // that allows more accepts the grouped, decimal-point, hex, exponent and
        // underscore spellings. The three assertions below are what makes that
        // separation load-bearing rather than assumed.
        assert!(
            folds
                .iter()
                .any(|fold| fold.ok && fold.value > i64::from(i32::MAX)),
            "no recorded spelling parses above the i32 range, so an i32 fold would match"
        );
        assert!(
            folds
                .iter()
                .any(|fold| fold.ok && fold.value < i64::from(i32::MIN)),
            "no recorded spelling parses below the i32 range, so a range \
             the port never reaches would go unnoticed"
        );
        assert!(
            folds.iter().any(|fold| !fold.ok),
            "the recording holds no refusal, so a fold that answered a value \
             where the pin answers zero would match"
        );
        for fold in &folds {
            assert_eq!(
                parse_i64(&fold.spelling),
                fold.ok.then_some(fold.value),
                "parse_i64 of the recorded spelling {}",
                fold.label
            );
        }
    }

    #[test]
    fn convert_u8_takes_the_probed_edges_and_the_byte_range() {
        assert_eq!(convert_u8("255"), Ok(255));
        assert_eq!(convert_u8("0"), Ok(0));
        assert_eq!(convert_u8(" 5 "), Ok(5));
        assert_eq!(convert_u8("+5"), Ok(5));
        assert_eq!(convert_u8("0005"), Ok(5));
        assert_eq!(convert_u8("5\0"), Ok(5));
        assert_eq!(convert_u8("\u{a0}5"), Err(ConvertError::Format));
        assert_eq!(convert_u8("5\0 "), Err(ConvertError::Format));
        assert_eq!(convert_u8(""), Err(ConvertError::Format));
        assert_eq!(convert_u8("300"), Err(ConvertError::Overflow));
        assert_eq!(convert_u8("-1"), Err(ConvertError::Overflow));
        assert_eq!(convert_u8("3000000000"), Err(ConvertError::Overflow));
    }
    #[test]
    fn like_pattern_escapes_the_three_metacharacters() {
        assert_eq!(like_prefix_pattern("ab"), "ab%");
        assert_eq!(like_prefix_pattern("a%b_c!d"), "a!%b!_c!!d%");
        assert_eq!(like_prefix_pattern(""), "%");
    }

    /// The write handlers of Q28e read their folder and item fields with the
    /// parsers above; every assertion here is one the Q28e probe answered on
    /// .NET 10 against `UtopiaSkye.OpenMetaverse.Types` 1.2.9, and the
    /// fixture's write steps send the recorded spellings to the handlers.
    #[test]
    fn the_write_parsers_take_the_probed_spellings() {
        // short.Parse: the six white spaces at either end, trailing NULs,
        // both signs, and the range refusing what it must.
        assert_eq!(parse_i16(" 5 "), Some(5));
        assert_eq!(parse_i16("5\0"), Some(5));
        assert_eq!(parse_i16("+5"), Some(5));
        assert_eq!(parse_i16("-5"), Some(-5));
        assert_eq!(parse_i16("32767"), Some(32767));
        assert_eq!(parse_i16("-32768"), Some(-32768));
        assert_eq!(parse_i16("32768"), None);
        assert_eq!(parse_i16("-32769"), None);
        assert_eq!(parse_i16("65535"), None);
        assert_eq!(parse_i16("1,024"), None);
        assert_eq!(parse_i16("abc"), None);
        assert_eq!(parse_i16(""), None);
        // ushort.Parse: as above over the unsigned range, minus only on zero.
        assert_eq!(parse_u16(" 7 "), Some(7));
        assert_eq!(parse_u16("7\0"), Some(7));
        assert_eq!(parse_u16("+5"), Some(5));
        assert_eq!(parse_u16("-0"), Some(0));
        assert_eq!(parse_u16("-00"), Some(0));
        assert_eq!(parse_u16("65535"), Some(65535));
        assert_eq!(parse_u16("65536"), None);
        assert_eq!(parse_u16("-1"), None);
        assert_eq!(parse_u16("abc"), None);
        // byte.Parse: as above over the byte range.
        assert_eq!(parse_byte(" 3 "), Some(3));
        assert_eq!(parse_byte("3\0"), Some(3));
        assert_eq!(parse_byte("-0"), Some(0));
        assert_eq!(parse_byte("255"), Some(255));
        assert_eq!(parse_byte("256"), None);
        assert_eq!(parse_byte("-1"), None);
        assert_eq!(parse_byte("abc"), None);
        // bool.Parse: white space and NULs trimmed from both ends in any
        // order, any case, and nothing else.
        assert_eq!(parse_bool("true"), Some(true));
        assert_eq!(parse_bool("True"), Some(true));
        assert_eq!(parse_bool("TRUE"), Some(true));
        assert_eq!(parse_bool(" true "), Some(true));
        assert_eq!(parse_bool("\ttrue\n"), Some(true));
        assert_eq!(parse_bool("true\0"), Some(true));
        assert_eq!(parse_bool("\0true"), Some(true));
        assert_eq!(parse_bool("\0 true \0"), Some(true));
        assert_eq!(parse_bool("False"), Some(false));
        assert_eq!(parse_bool("1"), None);
        assert_eq!(parse_bool("0"), None);
        assert_eq!(parse_bool(""), None);
        assert_eq!(parse_bool(" tr_ue"), None);
        // The UUID constructor: the two forms, the leading spaces, and the
        // tail it does not read.
        assert!(parse_uuid_ctor("11111111-1111-4111-8111-111111111111").is_some());
        assert!(parse_uuid_ctor("  11111111-1111-4111-8111-111111111111").is_some());
        assert!(parse_uuid_ctor("11111111-1111-4111-8111-111111111111\0").is_some());
        assert!(parse_uuid_ctor("11111111-1111-4111-8111-111111111111\0 ").is_some());
        assert!(parse_uuid_ctor("11111111-1111-4111-8111-111111111111 garbage").is_some());
        assert!(parse_uuid_ctor("11111111111141118111111111111111!!!!").is_some());
        assert!(parse_uuid_ctor("11111111111141118111111111111111").is_some());
        assert!(parse_uuid_ctor("\u{0}11111111-1111-4111-8111-111111111111").is_none());
        assert!(parse_uuid_ctor("11111111\u{0}1111-4111-8111-111111111111").is_none());
        assert!(parse_uuid_ctor("11111111-1111-4111-8111-11111111111").is_none());
        assert!(parse_uuid_ctor("not-a-uuid").is_none());
        assert!(parse_uuid_ctor("").is_none());
        // TryParse refuses what the constructor takes: the same body with a
        // trailing NUL, tab or word.
        assert!(parse_uuid("11111111-1111-4111-8111-111111111111\0").is_none());
        assert!(parse_uuid("11111111-1111-4111-8111-111111111111\t").is_none());
        assert!(parse_uuid("11111111-1111-4111-8111-111111111111 garbage").is_none());
    }
}

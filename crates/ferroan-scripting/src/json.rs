// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
//
// Ported from LSL_Api.cs
// Massively adapted by InWorldz, LLC in March 2011
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite LSLSystemAPI.cs 1–7 and 9–37. The full Halcyon terms are also in
// licenses/Halcyon.txt.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The three JSON getters of P4.F2.6: [`json_get_value`], [`json_value_type`]
//! and [`json_2_list`].
//!
//! The getters read the text the way `System.Text.Json` does at the pin. A
//! leading byte-order mark is stripped (`StripBom`, 17839); empty or
//! whitespace-only text is a failed parse (17829); a document that opens a
//! container past [`JSON_DEPTH`] is a failed parse (17832 parses with no
//! `MaxDepth`, and the runtime default is 64); an integer specifier indexes an
//! array and a string specifier names an object member, anything else, or a
//! miss, is [`JSON_INVALID`] (17802–17821); a repeated key resolves to the
//! last value (17815). `llJson2List` turns an array into its elements, an
//! object into key, value, key, value, and text that is not JSON into a
//! one-item list of the stripped source (18210–18229). An integer literal
//! that fits in int32 stays an int; `"1.0"` and `"1e2"` fail `TryGetInt32`
//! and are floats (`GetSingle`, 18236–18237).
//!
//! The parser below is new Ferroan code. It follows `System.Text.Json` on
//! .NET 10 (dotnet/runtime, MIT); the C# source is not copied. Its observable
//! rules, probe for probe: strict JSON with no comments, no trailing commas
//! and no leading zeros; the RFC 8259 number grammar; `\u` escapes decoded to
//! UTF-16 code units without validating them, so a lone `\ud800` parses; and
//! `TryGetInt32` true only for an integer literal inside int32.
//!
//! A stopped script carries the runtime's exact message, because the Phlox
//! recording compares it. [`JsonThrow`] holds two of them. The `GetString()`
//! throws of 17777 and 18238 fire when a string value or an object key whose
//! UTF-16 holds a lone surrogate is read; the decoder tells the escape form
//! that produced each unit, so a high-surrogate escape followed by an escape
//! for `a` and the same followed by a literal `a` — the same units — throw the
//! two different texts the pin throws (FIX 3). The third throw is
//! `TryGetProperty` itself (17815): a getter whose lookup reads past its match
//! into a member whose name will not decode stops the script there, and
//! [`json_value_type`] throws too even though it never calls `GetString()`
//! (FIX 2). [`object_find`] keeps the pin's order: the last malformed member
//! after the last match names the error, and a malformed member before the
//! match is skipped.
//!
//! The pin's getters set no size limit on the text. Ferroan bounds the
//! script-supplied document at [`JSON_BUDGET`] bytes before it parses, so the
//! parser's allocations stay bounded; a larger document is a failed parse and
//! reports `script.json-bytes` (FIX 5).
//!
//! The script boundary hands the getters what a script can actually build:
//! an LSL string arrives as the bytes the engine holds, and a string a script
//! built from raw UTF-16 carries the invalid UTF-8 its unpaired or paired
//! surrogates encode to. [`transcode`] decodes those bytes back the way the
//! runtime's transcode does before a getter sees the text, and stops the
//! script with the runtime's exact message when a unit is unpaired (FIX 4).

use std::borrow::Cow;
use std::fmt;

use ferroan_diag::{Kind, SCRIPT_JSON_BYTES, SCRIPT_JSON_DEPTH, refuse};

/// The JSON special constants the getters return: U+FDD0 through U+FDD7 in
/// the order invalid, object, array, number, string, null, true, false
/// (LSLSystemAPI.cs 17875–17882). U+FDD8, JSON_DELETE, belongs to the setter
/// of P4.F2.7 and is not here.
pub const JSON_INVALID: &str = "\u{FDD0}";
pub const JSON_OBJECT: &str = "\u{FDD1}";
pub const JSON_ARRAY: &str = "\u{FDD2}";
pub const JSON_NUMBER: &str = "\u{FDD3}";
pub const JSON_STRING: &str = "\u{FDD4}";
pub const JSON_NULL: &str = "\u{FDD5}";
pub const JSON_TRUE: &str = "\u{FDD6}";
pub const JSON_FALSE: &str = "\u{FDD7}";

/// The parse depth `System.Text.Json` allows. `JsonDocument.Parse` is called
/// with no `MaxDepth` (17832) and the runtime default is 64 containers; a
/// document that opens a 65th is a failed parse. The crossing reports as
/// `script.json-depth` (docs/LIMITS.md).
pub const JSON_DEPTH: usize = 64;

/// The byte budget on the script-supplied JSON text. The pin's getters set no
/// size limit — `JsonDocument.Parse` reads the whole string — so a script that
/// builds a large string at runtime can drive the parser's member, element and
/// decoded-string allocations with no checked bound. Ferroan refuses a larger
/// document before it parses, which bounds those allocations (they grow with
/// the text) and reports the refusal as `script.json-bytes` (docs/LIMITS.md).
/// The value is the same buffer bound as one script chunk (`script.chunk-bytes`):
/// one JSON document a script hands a getter is bounded by the size of one
/// chunk. A document past the budget is a failed parse — [`JSON_INVALID`] from
/// the getters and a one-item list of the source from `llJson2List` — the same
/// shape as the depth crossing. This is a Ferroan guard, not a .NET refusal.
pub const JSON_BUDGET: u64 = 1_048_576;

/// One element of the LSL specifier list. C# matches `seg is int` for an
/// array index and `seg is string` for an object member (17808–17818);
/// anything else matches neither arm and the find fails.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Specifier<'a> {
    /// An LSL integer: indexes an array.
    Index(i32),
    /// An LSL string: names an object member.
    Key(&'a str),
    /// Any other element type: a float, a vector, a rotation.
    Other,
}

/// The throw an uncaught `GetString()` makes when a string value's UTF-16
/// holds a lone surrogate (17777, 18238). The message is the runtime's exact
/// text, probe for probe, because the Phlox recording compares the stopped
/// script's shout.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsonThrow {
    /// A high surrogate with no low surrogate after it, or one followed by a
    /// character that is not a surrogate.
    MissingLowSurrogate,
    /// A low surrogate where the scan reaches it, or a high surrogate followed
    /// by another high surrogate. The unit is the one the runtime names.
    InvalidSurrogate(u16),
}

impl fmt::Display for JsonThrow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingLowSurrogate => write!(
                f,
                "Cannot read incomplete UTF-16 JSON text as string with missing low surrogate."
            ),
            Self::InvalidSurrogate(value) => write!(
                f,
                "Cannot read invalid UTF-16 JSON text as string. Invalid surrogate value: '0x{value:04X}'."
            ),
        }
    }
}

impl std::error::Error for JsonThrow {}

/// The stop the script boundary raises for text the runtime cannot transcode.
///
/// A script can hand a getter a string holding raw UTF-16: in Phlox,
/// `llGetSubString(llChar(128512), 0, 0)` produces one high surrogate, and
/// `JsonDocument.Parse` on that string stops the script with an
/// `ArgumentException` whose message is the one below (FIX 4, probe on .NET
/// 10). The engine hands the same string to Rust as the invalid UTF-8 its
/// code units encode to, so [`transcode`] decodes the units back before the
/// getters run and raises this stop for the arrangement the runtime refuses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TranscodeError;

impl fmt::Display for TranscodeError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Cannot transcode invalid UTF-16 string to UTF-8 JSON text.")
    }
}

impl std::error::Error for TranscodeError {}

/// Measure the UTF-8 sequence at `index`, or refuse it.
///
/// Every form strict UTF-8 refuses comes back as [`TranscodeError`]: the
/// overlong leads `C0` and `C1`, a stray continuation, a truncated sequence,
/// the overlong second bytes at the `E0`, `F0` and `F4` range edges, and code
/// points past U+10FFFF. The three-byte form of a UTF-16 surrogate — the one
/// range strict UTF-8 refuses for a well-formed sequence, and the only invalid
/// UTF-8 the engine's own string conversions produce — comes back as its unit
/// instead of its bytes.
fn sequence_at(text: &[u8], index: usize) -> Result<(usize, Option<u16>), TranscodeError> {
    let rest = text.get(index..).ok_or(TranscodeError)?;
    let byte = rest[0];
    // The width and the second byte's allowed range per lead-byte class.
    let (width, second_min, second_max) = match byte {
        lead if lead < 0x80 => (1, 0x00u8, 0x00),
        0xC2..=0xDF => (2, 0x80, 0xBF),
        0xE0 => (3, 0xA0, 0xBF),
        0xE1..=0xEC => (3, 0x80, 0xBF),
        0xED => (3, 0x80, 0xBF),
        0xEE..=0xEF => (3, 0x80, 0xBF),
        0xF0 => (4, 0x90, 0xBF),
        0xF1..=0xF3 => (4, 0x80, 0xBF),
        0xF4 => (4, 0x80, 0x8F),
        // C0, C1 (overlong leads), 80..=BF (stray continuations) and
        // F5..=FF (past U+10FFFF) are refused here.
        _ => return Err(TranscodeError),
    };
    let sequence = rest.get(..width).ok_or(TranscodeError)?;
    if width >= 2 {
        let second = sequence[1];
        if second < second_min || second > second_max {
            return Err(TranscodeError);
        }
    }
    for &tail in sequence.iter().skip(width.saturating_sub(2).max(1)) {
        if tail & 0xC0 != 0x80 {
            return Err(TranscodeError);
        }
    }
    if byte == 0xED && (0xA0..=0xBF).contains(&sequence[1]) {
        // U+D800 through U+DFFF: the surrogate code points. ED sets the top
        // four bits to 1101, so the unit is 0xD000 and the two continuation
        // bytes carry the rest.
        let unit = 0xD000u16 | (((sequence[1] & 0x3F) as u16) << 6) | ((sequence[2] & 0x3F) as u16);
        return Ok((3, Some(unit)));
    }
    Ok((width, None))
}

/// Transcode script-supplied text at the boundary, the way the runtime's
/// transcode does before `JsonDocument.Parse` (FIX 4).
///
/// Valid UTF-8 passes through borrowed. A surrogate-range three-byte encoding
/// — the only invalid UTF-8 the engine's string conversions produce — becomes
/// the UTF-16 unit it names: a high unit takes the low unit right after it and
/// the pair transcodes to the character it names in the four-byte form, and
/// any other arrangement (a high unit with no low unit after it, a low unit
/// with no high unit before it, or the text ending on a waiting high unit) is
/// [`TranscodeError`], as is any other invalid byte — a string the engine
/// should not hand out, where stopping is the safe reading.
pub fn transcode(text: &[u8]) -> Result<Cow<'_, str>, TranscodeError> {
    if let Ok(valid) = std::str::from_utf8(text) {
        return Ok(Cow::Borrowed(valid));
    }
    let mut out: Vec<u8> = Vec::with_capacity(text.len());
    let mut index = 0;
    // The high unit waiting for the low unit after it, if any.
    let mut pending: Option<u16> = None;
    while index < text.len() {
        let (width, surrogate) = sequence_at(text, index)?;
        match surrogate {
            Some(unit) if (0xD800..=0xDBFF).contains(&unit) => {
                if pending.is_some() {
                    // A high unit already waits. The runtime pairs each high
                    // unit with the low unit right after it, so this one is
                    // unpaired.
                    return Err(TranscodeError);
                }
                pending = Some(unit);
            }
            Some(unit) => match pending.take() {
                Some(high) => {
                    let code =
                        0x10000 + (((high as u32) - 0xD800) << 10) + ((unit as u32) - 0xDC00);
                    out.push(0xF0 | ((code >> 18) as u8));
                    out.push(0x80 | (((code >> 12) & 0x3F) as u8));
                    out.push(0x80 | (((code >> 6) & 0x3F) as u8));
                    out.push(0x80 | ((code & 0x3F) as u8));
                }
                None => return Err(TranscodeError),
            },
            None => {
                if pending.is_some() {
                    // The waiting high unit is followed by a character that is
                    // not a low surrogate: it is unpaired.
                    return Err(TranscodeError);
                }
                out.extend_from_slice(&text[index..index + width]);
            }
        }
        index += width;
    }
    if pending.is_some() {
        // The text ends on a high unit with no low unit after it.
        return Err(TranscodeError);
    }
    String::from_utf8(out)
        .map(Cow::Owned)
        .map_err(|_| TranscodeError)
}

/// One element of the list [`json_2_list`] returns.
#[derive(Clone, Debug, PartialEq)]
pub enum Element {
    /// An integer literal that fits in int32 (18237).
    Int(i32),
    /// Any other number, as `GetSingle` parses it (18237).
    Float(f32),
    /// A string unquoted, a JSON constant, or a nested object's or array's
    /// raw JSON text (18238–18242).
    Str(String),
}

/// `llJsonGetValue` (17770–17783): the value the specifier path names. A
/// string comes back unquoted, true, false and null as their constants, and a
/// number, an object or an array as its raw JSON text. A failed parse or a
/// miss is [`JSON_INVALID`]. It throws — the script stops — when the value it
/// names is a string holding a lone surrogate ([`decode`], 17777), or when the
/// lookup reads past its match into a member whose name will not decode
/// ([`object_find`], 17815).
pub fn json_get_value(json: &str, specifiers: &[Specifier<'_>]) -> Result<String, JsonThrow> {
    let stripped = strip_bom(json);
    let root = match parse_root(stripped) {
        Some(root) => root,
        None => return Ok(JSON_INVALID.to_owned()),
    };
    match walk(&root, specifiers)? {
        None => Ok(JSON_INVALID.to_owned()),
        Some(value) => match value {
            Value::Str(string) => decode(&string.units),
            Value::True => Ok(JSON_TRUE.to_owned()),
            Value::False => Ok(JSON_FALSE.to_owned()),
            Value::Null => Ok(JSON_NULL.to_owned()),
            Value::Number(number) => Ok(stripped[number.start..number.end].to_owned()),
            Value::Array(array) => Ok(stripped[array.start..array.end].to_owned()),
            Value::Object(object) => Ok(stripped[object.start..object.end].to_owned()),
        },
    }
}

/// `llJsonValueType` (17785–17798): the constant of the value's kind. It does
/// not call `GetString()`, so a lone surrogate inside a string value is
/// [`JSON_STRING`] here and the script lives. A failed parse or a miss is
/// [`JSON_INVALID`]. It still throws when the lookup itself reads past its
/// match into a member whose name will not decode: `TryGetProperty` (17815)
/// decodes the names it scans past, and that throw is not a `GetString()` one
/// (FIX 2, probe for probe on .NET 10).
pub fn json_value_type(json: &str, specifiers: &[Specifier<'_>]) -> Result<String, JsonThrow> {
    let stripped = strip_bom(json);
    let root = match parse_root(stripped) {
        Some(root) => root,
        None => return Ok(JSON_INVALID.to_owned()),
    };
    match walk(&root, specifiers)? {
        None => Ok(JSON_INVALID.to_owned()),
        Some(Value::Object(_)) => Ok(JSON_OBJECT.to_owned()),
        Some(Value::Array(_)) => Ok(JSON_ARRAY.to_owned()),
        Some(Value::Number(_)) => Ok(JSON_NUMBER.to_owned()),
        Some(Value::Str(_)) => Ok(JSON_STRING.to_owned()),
        Some(Value::True) => Ok(JSON_TRUE.to_owned()),
        Some(Value::False) => Ok(JSON_FALSE.to_owned()),
        Some(Value::Null) => Ok(JSON_NULL.to_owned()),
    }
}

/// `llJson2List` (18210–18229): an empty string is an empty list; text that
/// is not JSON is a one-item list of the stripped source; an array becomes its
/// elements and an object key, value, key, value; any other single value is a
/// one-item list. A string element, or an object key, with a lone surrogate
/// throws: the script stops.
pub fn json_2_list(src: &str) -> Result<Vec<Element>, JsonThrow> {
    if src.is_empty() {
        return Ok(Vec::new());
    }
    let stripped = strip_bom(src);
    let root = match parse_root(stripped) {
        Some(root) => root,
        None => return Ok(vec![Element::Str(stripped.to_owned())]),
    };
    let mut out = Vec::new();
    match &root {
        Value::Array(array) => {
            for item in &array.items {
                out.push(element(item, stripped)?);
            }
        }
        Value::Object(object) => {
            for (key, value) in &object.members {
                // EnumerateObject hands the property name as it is (18224),
                // and the name goes through the same UTF-16 decode, so a lone
                // surrogate in a key throws too.
                out.push(Element::Str(decode(key)?));
                out.push(element(value, stripped)?);
            }
        }
        single => out.push(element(single, stripped)?),
    }
    Ok(out)
}

/// `StripBom` (17839): every leading byte-order mark goes.
fn strip_bom(text: &str) -> &str {
    text.trim_start_matches('\u{FEFF}')
}

/// `TryJsonParse` (17825–17837) after the strip: empty or whitespace-only text
/// is a failed parse without reading, and the whole document must be one
/// value. Rust's whitespace set differs from .NET's at U+0085 and U+00A0,
/// which are not JSON text either way: .NET reads them and fails on the
/// character, Rust calls them whitespace and fails before reading. The
/// observable answer is the same.
fn parse_root(stripped: &str) -> Option<Value> {
    // The byte budget on the script-supplied text, before the parser
    // allocates. The pin sets no size limit; this is the Ferroan guard
    // (JSON_BUDGET, docs/LIMITS.md), and a document past it is a failed parse.
    let len = u64::try_from(stripped.len()).unwrap_or(u64::MAX);
    if len > JSON_BUDGET {
        refuse(
            SCRIPT_JSON_BYTES,
            Kind::Hard,
            JSON_BUDGET,
            len,
            "script.json",
        );
        return None;
    }
    if stripped.is_empty() || stripped.chars().all(char::is_whitespace) {
        return None;
    }
    let mut parser = Parser {
        text: stripped,
        pos: 0,
    };
    parser.skip_ws();
    let root = parser.value(0)?;
    parser.skip_ws();
    if parser.pos != stripped.len() {
        return None;
    }
    Some(root)
}

/// `TryJsonFind` (17802–17821): walk the specifier path. An integer indexes an
/// array and a string names an object member; a negative or past-the-end index
/// and a missing member are misses; a repeated key resolves to the last value
/// (17815); anything else fails. An object step also propagates the name decode
/// error the pin's `TryGetProperty` throws (see [`object_find`]).
fn walk<'tree>(
    root: &'tree Value,
    path: &[Specifier<'_>],
) -> Result<Option<&'tree Value>, JsonThrow> {
    let mut current = root;
    for segment in path {
        match (current, segment) {
            (Value::Array(array), Specifier::Index(index)) => {
                let Ok(index) = usize::try_from(*index) else {
                    return Ok(None);
                };
                current = match array.items.get(index) {
                    Some(value) => value,
                    None => return Ok(None),
                };
            }
            (Value::Object(object), Specifier::Key(key)) => {
                current = match object_find(object, key)? {
                    Some(value) => value,
                    None => return Ok(None),
                };
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(current))
}

/// One object member lookup, the way `TryGetProperty` (17815) behaves: the
/// last member whose name equals the key, or a miss. The pin keeps the lookup
/// order and propagates a name that will not decode. A member *after* the last
/// match holds a malformed name when `TryGetProperty` throws the runtime's
/// decode error for the *last* such member instead of answering the match; a
/// malformed member before the last match is skipped, because the lookup
/// already has its answer, and with no match at all every member is scanned.
///
/// Probe for probe on .NET 10: `{"a":1,"\uD800":2}` with key `a` throws the
/// missing-low text, `{"\uD800":2,"a":1}` answers `1`, and
/// `{"a":1,"\ud800":2,"\udc00":3}` throws the `0xDC00` text — the last
/// malformed member after the match names the error. A specifier is a valid
/// `&str`, so a malformed name never equals it and [`units_match`] reads no
/// surrogate.
fn object_find<'tree>(
    object: &'tree ObjectValue,
    key: &str,
) -> Result<Option<&'tree Value>, JsonThrow> {
    let mut last_match: Option<&'tree Value> = None;
    let mut last_match_index: Option<usize> = None;
    for (index, (name, value)) in object.members.iter().enumerate() {
        if units_match(name, key) {
            last_match = Some(value);
            last_match_index = Some(index);
        }
    }
    // The members the pin's scan reads past its answer: those after the last
    // match, or all of them when there is no match. The last malformed name
    // there names the error.
    let start = last_match_index.map_or(0, |index| index + 1);
    let mut last_error: Option<JsonThrow> = None;
    for (name, _) in object.members.iter().skip(start) {
        if let Err(error) = decode(name) {
            last_error = Some(error);
        }
    }
    match last_error {
        Some(error) => Err(error),
        None => Ok(last_match),
    }
}

/// Ordinal comparison of a stored key's units with a specifier string, the way
/// `TryGetProperty` compares names. A specifier is a valid `&str`, so it holds
/// no lone surrogate; a malformed name's units never equal it, and the
/// comparison reads no further than the first differing unit. The escape form
/// does not participate: two names with the same units match the same key.
fn units_match(units: &[CodeUnit], key: &str) -> bool {
    let mut key_units = key.encode_utf16();
    for unit in units {
        match key_units.next() {
            Some(value) if value == unit.value => {}
            _ => return false,
        }
    }
    key_units.next().is_none()
}

/// `GetString()` (17777, 18238): the units as a string, or the throw. The
/// rules are the runtime's, probe for probe. A high surrogate is followed by:
///
/// - a low surrogate, from any escape form — a valid pair, one character;
/// - a unit a `\uXXXX` escape produced that is not a low surrogate — the
///   "Invalid surrogate value" text naming that unit (a second high surrogate
///   names it too, and so does an escaped `a`);
/// - a unit a literal or a single-character escape produced, or nothing — the
///   missing-low-surrogate text.
///
/// A low surrogate the scan reaches outside a pair names itself. The escape
/// form is what tells the second and third cases apart, which is why [`Parser`]
/// keeps it on every unit.
fn decode(units: &[CodeUnit]) -> Result<String, JsonThrow> {
    let mut out = String::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let unit = units[index].value;
        match unit {
            0xD800..=0xDBFF => {
                let next = units.get(index + 1).copied();
                match next {
                    Some(low) if (0xDC00..=0xDFFF).contains(&low.value) => {
                        let point = 0x10000
                            + ((u32::from(unit) - 0xD800) << 10)
                            + (u32::from(low.value) - 0xDC00);
                        // A validated pair is always a code point, so the
                        // fallback cannot run.
                        out.push(char::from_u32(point).unwrap_or('\u{FFFD}'));
                        index += 2;
                    }
                    Some(n) if n.from_u_escape => {
                        // A `\u` escape that is not a low surrogate: the
                        // runtime names that unit, a second high surrogate
                        // included.
                        return Err(JsonThrow::InvalidSurrogate(n.value));
                    }
                    // A literal, a single-character escape, or the end of the
                    // string: the high surrogate is missing its low.
                    _ => return Err(JsonThrow::MissingLowSurrogate),
                }
            }
            0xDC00..=0xDFFF => return Err(JsonThrow::InvalidSurrogate(unit)),
            _ => {
                // Every other unit is a code point.
                out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'));
                index += 1;
            }
        }
    }
    Ok(out)
}

/// `TryGetInt32` (18237): true only for an integer literal inside int32.
/// `"1.0"` and `"1e2"` are floats, and a literal too long to accumulate is
/// not an int either.
fn try_int32(raw: &str) -> Option<i32> {
    let (negative, digits) = match raw.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, raw),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut value: i64 = 0;
    for byte in digits.bytes() {
        value = value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
    }
    if negative {
        value = value.checked_neg()?;
    }
    i32::try_from(value).ok()
}

/// `GetSingle()` (18237): the raw text as a float. The number grammar the
/// parser accepts is a subset of Rust's float syntax, and Rust's parse is
/// correctly rounded like .NET's, so the probe bits match; overflow is
/// infinity and underflow is zero, as on .NET 10.
fn get_single(raw: &str) -> f32 {
    // The grammar here cannot fail Rust's float parse; the fallback cannot run.
    raw.parse::<f32>().unwrap_or(f32::NAN)
}

/// `JsonElementToLSL` (18232–18243): one element of the list.
fn element(value: &Value, text: &str) -> Result<Element, JsonThrow> {
    match value {
        Value::Number(number) => {
            let raw = &text[number.start..number.end];
            match try_int32(raw) {
                Some(int) => Ok(Element::Int(int)),
                None => Ok(Element::Float(get_single(raw))),
            }
        }
        Value::Str(string) => Ok(Element::Str(decode(&string.units)?)),
        Value::True => Ok(Element::Str(JSON_TRUE.to_owned())),
        Value::False => Ok(Element::Str(JSON_FALSE.to_owned())),
        Value::Null => Ok(Element::Str(JSON_NULL.to_owned())),
        Value::Array(array) => Ok(Element::Str(text[array.start..array.end].to_owned())),
        Value::Object(object) => Ok(Element::Str(text[object.start..object.end].to_owned())),
    }
}

/// The container-depth check: past [`JSON_DEPTH`] the parse fails the way
/// `JsonDocument.Parse` fails at depth 65, and the crossing reports as
/// `script.json-depth` so a limit hit always leaves a readout.
fn enter(depth: usize) -> Option<usize> {
    let depth = depth + 1;
    if depth > JSON_DEPTH {
        refuse(
            SCRIPT_JSON_DEPTH,
            Kind::Hard,
            JSON_DEPTH as u64,
            depth as u64,
            "script.json",
        );
        return None;
    }
    Some(depth)
}

struct Parser<'a> {
    text: &'a str,
    pos: usize,
}

enum Value {
    Null,
    True,
    False,
    /// A number's exact source text, for `GetRawText` (17781, 18242).
    Number(Span),
    /// A string's UTF-16 code units, escapes decoded and not validated.
    Str(StringValue),
    Array(ArrayValue),
    /// Object members in document order, duplicates kept (18220–18227).
    Object(ObjectValue),
}

#[derive(Clone, Copy)]
struct Span {
    start: usize,
    end: usize,
}

/// One UTF-16 code unit of a JSON string, with the escape form that produced
/// it. The runtime's decoder tells a unit a `\uXXXX` escape produced from one
/// a literal or a single-character escape produced when a high surrogate is
/// followed by it: a high surrogate followed by a non-low unit that came from
/// a `\u` escape names that unit ("Invalid surrogate value"), while one that
/// came from a literal, a single-character escape or the end of the string
/// reports the missing low surrogate. Probing `JsonDocument.Parse` plus
/// `GetString()` on .NET 10 probe for probe: a JSON string whose text is a
/// backslash-u high-surrogate escape, a backslash-u escape for `a` (U+0061),
/// and a closing quote throws "Invalid surrogate value: '0x61'.", while the
/// same string with a literal `a` instead of the second escape throws the
/// missing-low-surrogate text. The two decode to the same units, so the parser
/// keeps the escape form and [`decode`] reads it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct CodeUnit {
    value: u16,
    /// True when a `\uXXXX` escape produced this unit. Single-character
    /// escapes (`\n`, `\t`, …) and literal characters are `false`.
    from_u_escape: bool,
}

impl CodeUnit {
    /// A unit a literal character or a single-character escape produced.
    const fn plain(value: u16) -> CodeUnit {
        CodeUnit {
            value,
            from_u_escape: false,
        }
    }
}

struct StringValue {
    units: Vec<CodeUnit>,
}

struct ArrayValue {
    items: Vec<Value>,
    start: usize,
    end: usize,
}

struct ObjectValue {
    members: Vec<(Vec<CodeUnit>, Value)>,
    start: usize,
    end: usize,
}

impl Parser<'_> {
    fn byte(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    /// JSON whitespace only: space, tab, line feed and carriage return. The
    /// probe shows .NET rejects U+0085 and U+00A0 between tokens as well.
    fn skip_ws(&mut self) {
        while matches!(self.byte(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    /// One value with `depth` containers already open.
    fn value(&mut self, depth: usize) -> Option<Value> {
        match self.byte()? {
            b'{' => {
                let depth = enter(depth)?;
                let start = self.pos;
                self.pos += 1;
                self.skip_ws();
                let mut members = Vec::new();
                if self.byte() == Some(b'}') {
                    self.pos += 1;
                } else {
                    loop {
                        self.skip_ws();
                        let key = self.string()?;
                        self.skip_ws();
                        if self.byte()? != b':' {
                            return None;
                        }
                        self.pos += 1;
                        self.skip_ws();
                        members.push((key, self.value(depth)?));
                        self.skip_ws();
                        match self.byte() {
                            Some(b',') => self.pos += 1,
                            Some(b'}') => {
                                self.pos += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                Some(Value::Object(ObjectValue {
                    members,
                    start,
                    end: self.pos,
                }))
            }
            b'[' => {
                let depth = enter(depth)?;
                let start = self.pos;
                self.pos += 1;
                self.skip_ws();
                let mut items = Vec::new();
                if self.byte() == Some(b']') {
                    self.pos += 1;
                } else {
                    loop {
                        self.skip_ws();
                        items.push(self.value(depth)?);
                        self.skip_ws();
                        match self.byte() {
                            Some(b',') => self.pos += 1,
                            Some(b']') => {
                                self.pos += 1;
                                break;
                            }
                            _ => return None,
                        }
                    }
                }
                Some(Value::Array(ArrayValue {
                    items,
                    start,
                    end: self.pos,
                }))
            }
            b'"' => Some(Value::Str(StringValue {
                units: self.string()?,
            })),
            b't' => self.literal("true", Value::True),
            b'f' => self.literal("false", Value::False),
            b'n' => self.literal("null", Value::Null),
            b'-' | b'0'..=b'9' => self.number(),
            _ => None,
        }
    }

    fn literal(&mut self, word: &str, value: Value) -> Option<Value> {
        if !self.text[self.pos..].starts_with(word) {
            return None;
        }
        self.pos += word.len();
        Some(value)
    }

    /// The RFC 8259 number grammar `System.Text.Json` enforces: no leading
    /// zero, a digit after `.` and after `e` or `E`. The probe rejects `1.`,
    /// `-`, `+1`, `1.0e`, `.5`, `00`, `01`, `1e` and `1e+` as JsonExceptions;
    /// the raw text is kept and the value parsed on use.
    fn number(&mut self) -> Option<Value> {
        let start = self.pos;
        if self.byte() == Some(b'-') {
            self.pos += 1;
        }
        match self.byte()? {
            b'0' => self.pos += 1,
            b'1'..=b'9' => {
                self.pos += 1;
                while matches!(self.byte(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return None,
        }
        if self.byte() == Some(b'.') {
            self.pos += 1;
            match self.byte()? {
                b'0'..=b'9' => {
                    self.pos += 1;
                    while matches!(self.byte(), Some(b'0'..=b'9')) {
                        self.pos += 1;
                    }
                }
                _ => return None,
            }
        }
        if matches!(self.byte(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.byte(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            match self.byte()? {
                b'0'..=b'9' => {
                    self.pos += 1;
                    while matches!(self.byte(), Some(b'0'..=b'9')) {
                        self.pos += 1;
                    }
                }
                _ => return None,
            }
        }
        Some(Value::Number(Span {
            start,
            end: self.pos,
        }))
    }

    /// A JSON string to UTF-16 code units, each tagged with the escape form
    /// that produced it. Escapes decode to units without validating them: a
    /// lone `\ud800` parses, and the validation happens when the string is read
    /// (17777, 18238). A `\uXXXX` escape sets [`CodeUnit::from_u_escape`]; a
    /// single-character escape and a literal character do not, because the
    /// runtime's decoder tells those apart after a high surrogate (FIX 3). An
    /// unescaped control character is a failed parse, as in `System.Text.Json`.
    fn string(&mut self) -> Option<Vec<CodeUnit>> {
        if self.byte()? != b'"' {
            return None;
        }
        self.pos += 1;
        let mut units = Vec::new();
        loop {
            match self.byte()? {
                b'"' => {
                    self.pos += 1;
                    return Some(units);
                }
                b'\\' => {
                    self.pos += 1;
                    match self.byte()? {
                        b'"' => {
                            self.pos += 1;
                            units.push(CodeUnit::plain(0x22));
                        }
                        b'\\' => {
                            self.pos += 1;
                            units.push(CodeUnit::plain(0x5C));
                        }
                        b'/' => {
                            self.pos += 1;
                            units.push(CodeUnit::plain(0x2F));
                        }
                        b'b' => {
                            self.pos += 1;
                            units.push(CodeUnit::plain(0x08));
                        }
                        b'f' => {
                            self.pos += 1;
                            units.push(CodeUnit::plain(0x0C));
                        }
                        b'n' => {
                            self.pos += 1;
                            units.push(CodeUnit::plain(0x0A));
                        }
                        b'r' => {
                            self.pos += 1;
                            units.push(CodeUnit::plain(0x0D));
                        }
                        b't' => {
                            self.pos += 1;
                            units.push(CodeUnit::plain(0x09));
                        }
                        b'u' => {
                            self.pos += 1;
                            let mut unit = 0u16;
                            for _ in 0..4 {
                                unit = unit * 16 + self.hex()?;
                            }
                            units.push(CodeUnit {
                                value: unit,
                                from_u_escape: true,
                            });
                        }
                        _ => return None,
                    }
                }
                b'\x00'..=b'\x1F' => return None,
                _ => {
                    // A raw character of the input, as UTF-16 code units.
                    // `&str` cannot hold a surrogate, so the escape is the
                    // only way a lone surrogate reaches these units, and it
                    // is the way the pin's cases use.
                    let ch = self.text[self.pos..].chars().next()?;
                    self.pos += ch.len_utf8();
                    let point = u32::from(ch);
                    if point < 0x10000 {
                        units.push(CodeUnit::plain(point as u16));
                    } else {
                        let rest = point - 0x10000;
                        units.push(CodeUnit::plain(0xD800u16 + ((rest >> 10) as u16)));
                        units.push(CodeUnit::plain(0xDC00u16 + ((rest & 0x03FF) as u16)));
                    }
                }
            }
        }
    }

    fn hex(&mut self) -> Option<u16> {
        let byte = self.byte()?;
        let digit = match byte {
            b'0'..=b'9' => byte - b'0',
            b'a'..=b'f' => byte - b'a' + 10,
            b'A'..=b'F' => byte - b'A' + 10,
            _ => return None,
        };
        self.pos += 1;
        Some(u16::from(digit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(s: &str) -> Specifier<'_> {
        Specifier::Key(s)
    }

    fn index(i: i32) -> Specifier<'static> {
        Specifier::Index(i)
    }

    fn deep(depth: usize) -> String {
        let mut s = String::from("1");
        for _ in 0..depth {
            s = format!("[{s}]");
        }
        s
    }

    fn zeros(count: usize) -> Vec<Specifier<'static>> {
        vec![Specifier::Index(0); count]
    }

    // ── llJsonGetValue ──────────────────────────────────────────────────────

    #[test]
    fn get_value_reads_the_plan_cases() {
        // g01: llJsonGetValue("true", []) is JSON_TRUE.
        assert_eq!(json_get_value("true", &[]).unwrap(), JSON_TRUE);
        // A string comes back unquoted.
        assert_eq!(
            json_get_value("{\"greeting\": \"hello\"}", &[key("greeting")]).unwrap(),
            "hello"
        );
        // An integer specifier on an array.
        assert_eq!(json_get_value("[10, 20, 30]", &[index(1)]).unwrap(), "20");
        // A string specifier on an object, and the object's raw text with its
        // inner spacing.
        assert_eq!(
            json_get_value("{ \"a\" : {\"b\" : 1} }", &[key("a")]).unwrap(),
            "{\"b\" : 1}"
        );
        // A number as its raw text, trailing zero kept.
        assert_eq!(
            json_get_value("[10, 20.50, 1e2]", &[index(1)]).unwrap(),
            "20.50"
        );
        // A specifier of the wrong kind.
        assert_eq!(json_get_value("[10]", &[key("a")]).unwrap(), JSON_INVALID);
        assert_eq!(
            json_get_value("{\"a\": 1}", &[index(0)]).unwrap(),
            JSON_INVALID
        );
        // A BOM-prefixed document.
        let bommed = "\u{FEFF}{\"a\": [1, 2]}";
        assert_eq!(json_get_value(bommed, &[key("a"), index(1)]).unwrap(), "2");
        // A missing member, a past-the-end index and a negative index.
        assert_eq!(
            json_get_value("{\"a\": 1}", &[key("b")]).unwrap(),
            JSON_INVALID
        );
        assert_eq!(json_get_value("[10]", &[index(5)]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("[10]", &[index(-1)]).unwrap(), JSON_INVALID);
        // A repeated key resolves to the last value.
        assert_eq!(
            json_get_value("{\"a\": 1, \"a\": 2}", &[key("a")]).unwrap(),
            "2"
        );
        // "True" is not JSON, so the parse fails.
        assert_eq!(json_get_value("True", &[]).unwrap(), JSON_INVALID);
        // The sentinels for true, false and null.
        assert_eq!(json_get_value("false", &[]).unwrap(), JSON_FALSE);
        assert_eq!(json_get_value("null", &[]).unwrap(), JSON_NULL);
    }

    #[test]
    fn get_value_strips_every_leading_bom() {
        // TrimStart removes all leading marks, not one (17839).
        let two = "\u{FEFF}\u{FEFF}1";
        assert_eq!(json_get_value(two, &[]).unwrap(), "1");
    }

    #[test]
    fn get_value_of_a_failed_parse_is_invalid() {
        for text in [
            "", "   ", "\t\n", "not json", "{", "[1,]", "{\"a\"}", "1 2", "/*c*/1",
        ] {
            assert_eq!(json_get_value(text, &[]).unwrap(), JSON_INVALID, "{text:?}");
        }
    }

    // ── llJsonValueType ─────────────────────────────────────────────────────

    #[test]
    fn value_type_reports_each_kind() {
        assert_eq!(json_value_type("{\"a\": 1}", &[]).unwrap(), JSON_OBJECT);
        assert_eq!(json_value_type("[1]", &[]).unwrap(), JSON_ARRAY);
        assert_eq!(json_value_type("5", &[]).unwrap(), JSON_NUMBER);
        assert_eq!(json_value_type("\"abc\"", &[]).unwrap(), JSON_STRING);
        assert_eq!(json_value_type("true", &[]).unwrap(), JSON_TRUE);
        assert_eq!(json_value_type("false", &[]).unwrap(), JSON_FALSE);
        assert_eq!(json_value_type("null", &[]).unwrap(), JSON_NULL);
        assert_eq!(
            json_value_type("{\"a\": 1}", &[key("b")]).unwrap(),
            JSON_INVALID
        );
        // It does not call GetString(): a lone surrogate inside a string VALUE
        // is JSON_STRING here, and an empty path reads no member name, so a
        // malformed key in the document does not throw either (FIX 2).
        assert_eq!(json_value_type("\"\\ud800\"", &[]).unwrap(), JSON_STRING);
        assert_eq!(
            json_value_type("{\"\\ud800\": 1}", &[]).unwrap(),
            JSON_OBJECT
        );
    }

    // ── llJson2List ─────────────────────────────────────────────────────────

    #[test]
    fn json_2_list_gives_the_plan_cases() {
        assert_eq!(json_2_list("").unwrap(), Vec::<Element>::new());
        assert_eq!(
            json_2_list("not json").unwrap(),
            [Element::Str("not json".to_owned())]
        );
        // An integer literal stays an int; "1.0" fails TryGetInt32 and is a
        // float.
        assert_eq!(
            json_2_list("[1, 1.0]").unwrap(),
            [Element::Int(1), Element::Float(1.0)]
        );
        // A number that does not fit in int32 is a float; the bits are the
        // probe's.
        assert_eq!(json_2_list("[3000000000]").unwrap(), [Element::Float(3e9)]);
        assert_eq!(bits(json_2_list("[3000000000]").unwrap()), [1328730206]);
        // "1e2" fails TryGetInt32 too.
        assert_eq!(json_2_list("[1e2]").unwrap(), [Element::Float(100.0)]);
        assert_eq!(bits(json_2_list("[1e2]").unwrap()), [1120403456]);
        // A 30-digit literal: the float the probe recorded.
        assert_eq!(
            bits(json_2_list("[12345678901234567890]").unwrap()),
            [1596675242]
        );
        // An object becomes key, value, key, value.
        assert_eq!(
            json_2_list("{\"a\": 1, \"b\": \"two\"}").unwrap(),
            [
                Element::Str("a".to_owned()),
                Element::Int(1),
                Element::Str("b".to_owned()),
                Element::Str("two".to_owned()),
            ]
        );
        // A nested array or object is that element's raw JSON text.
        assert_eq!(
            json_2_list("[1, [2, 3], {\"b\": 4}]").unwrap(),
            [
                Element::Int(1),
                Element::Str("[2, 3]".to_owned()),
                Element::Str("{\"b\": 4}".to_owned()),
            ]
        );
        // A single value gives a one-item list; true, false and null become
        // the JSON constants.
        assert_eq!(
            json_2_list("true").unwrap(),
            [Element::Str(JSON_TRUE.to_owned())]
        );
        assert_eq!(
            json_2_list("false").unwrap(),
            [Element::Str(JSON_FALSE.to_owned())]
        );
        assert_eq!(
            json_2_list("null").unwrap(),
            [Element::Str(JSON_NULL.to_owned())]
        );
        assert_eq!(json_2_list("5").unwrap(), [Element::Int(5)]);
    }

    #[test]
    fn json_2_list_of_whitespace_is_the_stripped_source() {
        // IsNullOrEmpty, not IsNullOrWhiteSpace, guards the empty list (18212):
        // a space is not empty, its parse fails, and the list holds the source.
        assert_eq!(json_2_list(" ").unwrap(), [Element::Str(" ".to_owned())]);
        let bommed = "\u{FEFF}not json";
        assert_eq!(
            json_2_list(bommed).unwrap(),
            [Element::Str("not json".to_owned())]
        );
    }

    fn bits(elements: Vec<Element>) -> Vec<i32> {
        elements
            .into_iter()
            .map(|element| match element {
                Element::Float(value) => value.to_bits() as i32,
                other => panic!("expected a float, got {other:?}"),
            })
            .collect()
    }

    // ── the depth cases ─────────────────────────────────────────────────────

    #[test]
    fn depth_64_parses_and_depth_65_fails() {
        // A document nested 64 deep parses: the innermost value is there.
        let deep64 = deep(64);
        assert_eq!(json_get_value(&deep64, &zeros(64)).unwrap(), "1");
        assert_eq!(json_value_type(&deep64, &zeros(64)).unwrap(), JSON_NUMBER);
        // Depth 65 is a failed parse: JSON_INVALID from the getters, and the
        // one-item list from llJson2List.
        let deep65 = deep(65);
        assert_eq!(json_get_value(&deep65, &zeros(65)).unwrap(), JSON_INVALID);
        assert_eq!(json_value_type(&deep65, &zeros(65)).unwrap(), JSON_INVALID);
        assert_eq!(
            json_2_list(&deep65).unwrap(),
            [Element::Str(deep65.clone())]
        );
        // Containers count jointly, arrays and objects alike: 32 arrays
        // around 32 objects is depth 64 and parses; one more container fails.
        let open = "[".repeat(32) + &"{\"a\":".repeat(32);
        let close = "}".repeat(32) + &"]".repeat(32);
        let joint = format!("{open}1{close}");
        // The empty path answers the root itself, as its raw text: the parse
        // succeeding is the point.
        assert_eq!(json_get_value(&joint, &[]).unwrap(), joint);
        let mut path: Vec<Specifier<'static>> = Vec::new();
        path.extend(std::iter::repeat_n(Specifier::Index(0), 32));
        path.extend(std::iter::repeat_n(Specifier::Key("a"), 32));
        assert_eq!(json_get_value(&joint, &path).unwrap(), "1");
        let joint_over = format!("{open}[1]{close}");
        assert_eq!(json_get_value(&joint_over, &[]).unwrap(), JSON_INVALID);
    }

    // ── the throws ──────────────────────────────────────────────────────────

    #[test]
    fn a_lone_surrogate_throws_the_runtime_text() {
        // The plan's case: a string with a lone \ud800 escape. The script
        // dies; the message is the runtime's.
        let err = json_get_value("\"\\ud800\"", &[]).unwrap_err();
        assert_eq!(err, JsonThrow::MissingLowSurrogate);
        assert_eq!(
            err.to_string(),
            "Cannot read incomplete UTF-16 JSON text as string with missing low surrogate."
        );
        let err = json_2_list("[\"\\ud800\"]").unwrap_err();
        assert_eq!(err, JsonThrow::MissingLowSurrogate);
        // A lone low surrogate names the unit.
        assert_eq!(
            json_get_value("\"\\udc00\"", &[]).unwrap_err(),
            JsonThrow::InvalidSurrogate(0xDC00)
        );
        assert_eq!(
            JsonThrow::InvalidSurrogate(0xDC00).to_string(),
            "Cannot read invalid UTF-16 JSON text as string. Invalid surrogate value: '0xDC00'."
        );
        // A high followed by another high names the second.
        assert_eq!(
            json_get_value("\"\\ud83d\\ud800\"", &[]).unwrap_err(),
            JsonThrow::InvalidSurrogate(0xD800)
        );
        assert_eq!(
            json_get_value("\"\\ud800\\ud83d\"", &[]).unwrap_err(),
            JsonThrow::InvalidSurrogate(0xD83D)
        );
        // A high followed by a plain character is missing its low surrogate.
        assert_eq!(
            json_get_value("\"\\ud800a\"", &[]).unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
        // A valid pair is one character.
        assert_eq!(
            json_get_value("\"\\ud83d\\ude00\"", &[]).unwrap(),
            "\u{1F600}"
        );
        assert_eq!(
            json_get_value("\"\\ud800\\udc00\"", &[]).unwrap(),
            "\u{10000}"
        );
        // The object key throws through json_2_list. The value type with an
        // empty path reads no member name, so the malformed key does not throw
        // there; a path that reaches the object does (see
        // `a_malformed_member_name_throws_through_both_getters`).
        assert_eq!(
            json_value_type("{\"\\ud800\": 1}", &[]).unwrap(),
            JSON_OBJECT
        );
        assert!(json_2_list("{\"\\ud800\": 1}").is_err());
    }

    /// FIX 2: `TryGetProperty` (17815) decodes the member names it scans past
    /// its match, and the pin keeps that lookup order. A malformed member
    /// *after* the last match throws the runtime's decode error for the *last*
    /// such member; a malformed member *before* the last match is skipped,
    /// because the lookup already has its answer. Every case here is probe for
    /// probe on .NET 10 (`JsonDocument.Parse` plus `TryGetProperty`).
    #[test]
    fn a_malformed_member_name_throws_through_both_getters() {
        // Match first, malformed after: throws the missing-low text.
        let err = json_get_value("{\"a\":1,\"\\ud800\":2}", &[key("a")]).unwrap_err();
        assert_eq!(err, JsonThrow::MissingLowSurrogate);
        assert_eq!(
            json_value_type("{\"a\":1,\"\\ud800\":2}", &[key("a")]).unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
        // Malformed first, match after: the answer, no throw.
        assert_eq!(
            json_get_value("{\"\\ud800\":2,\"a\":1}", &[key("a")]).unwrap(),
            "1"
        );
        assert_eq!(
            json_value_type("{\"\\ud800\":2,\"a\":1}", &[key("a")]).unwrap(),
            JSON_NUMBER
        );
        // The last malformed member after the match names the error: an `a`
        // escape after a high names 0x61, a lone low names itself.
        assert_eq!(
            json_get_value("{\"a\":1,\"\\ud800\":2,\"\\udc00\":3}", &[key("a")]).unwrap_err(),
            JsonThrow::InvalidSurrogate(0xDC00)
        );
        assert_eq!(
            json_get_value("{\"a\":1,\"\\udc00\":2,\"\\ud800\":3}", &[key("a")]).unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
        // A match in the middle with a malformed member after it: throws.
        assert_eq!(
            json_get_value("{\"a\":1,\"b\":2,\"\\ud800\":3}", &[key("b")]).unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
        // A malformed member first with the match last: the answer.
        assert_eq!(
            json_get_value("{\"\\ud800\":2,\"a\":1,\"b\":3}", &[key("b")]).unwrap(),
            "3"
        );
        // No match at all: every member is scanned, the last malformed throws.
        assert_eq!(
            json_get_value("{\"a\":1,\"\\ud800\":2}", &[key("z")]).unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
        // A nested object walks the same way: [{"a":1,"\ud800":2}] with
        // [0, "a"] throws, [{"\ud800":2,"a":1}] with [0, "a"] answers 1.
        assert_eq!(
            json_get_value("[{\"a\":1,\"\\ud800\":2}]", &[index(0), key("a")]).unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
        assert_eq!(
            json_get_value("[{\"\\ud800\":2,\"a\":1}]", &[index(0), key("a")]).unwrap(),
            "1"
        );
        // json_2_list walks with EnumerateObject semantics, which throw at the
        // FIRST malformed key in document order — not the last, the getters'
        // rule. The same document therefore throws a different text here.
        assert_eq!(
            json_2_list("{\"a\":1,\"\\ud800\":2,\"\\udc00\":3}").unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
    }

    /// FIX 3: the runtime's decoder tells a unit a `\uXXXX` escape produced
    /// from one a literal or a single-character escape produced, when a high
    /// surrogate is followed by it. Probe for probe on .NET 10.
    #[test]
    fn the_escape_form_names_the_surrogate_error() {
        // A high-surrogate escape followed by an `a` escape names 0x61.
        assert_eq!(
            json_get_value("\"\\ud800\\u0061\"", &[]).unwrap_err(),
            JsonThrow::InvalidSurrogate(0x61)
        );
        // The same units with a literal `a` report the missing low surrogate.
        assert_eq!(
            json_get_value("\"\\ud800a\"", &[]).unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
        // A single-character escape (`\n`) is not a `\u` escape: missing low.
        assert_eq!(
            json_get_value("\"\\ud800\\n\"", &[]).unwrap_err(),
            JsonThrow::MissingLowSurrogate
        );
        // A high followed by a high escape names the second.
        assert_eq!(
            json_get_value("\"\\ud800\\ud800\"", &[]).unwrap_err(),
            JsonThrow::InvalidSurrogate(0xD800)
        );
        // A high followed by a low escape is a pair, whatever the form.
        assert_eq!(
            json_get_value("\"\\ud800\\udc00\"", &[]).unwrap(),
            "\u{10000}"
        );
        // The escape form reaches an object key through json_2_list too.
        assert_eq!(
            json_2_list("{\"\\ud800\\u0061\": 1}").unwrap_err(),
            JsonThrow::InvalidSurrogate(0x61)
        );
    }

    /// FIX 5: the byte budget on the script-supplied text. A document at the
    /// budget parses; one byte past it is a failed parse — `JSON_INVALID` from
    /// the getters and a one-item list of the source from `llJson2List` — and
    /// reports `script.json-bytes`. The bound and the bound plus one.
    #[test]
    fn the_byte_budget_bounds_the_document() {
        let at = format!("\"{}\"", "x".repeat(JSON_BUDGET as usize - 2));
        assert_eq!(at.len(), JSON_BUDGET as usize);
        let got = json_get_value(&at, &[]).unwrap();
        assert_eq!(
            got.len(),
            JSON_BUDGET as usize - 2,
            "a document at the budget parses, it is not refused"
        );
        let over = format!("\"{}\"", "x".repeat(JSON_BUDGET as usize - 1));
        assert_eq!(over.len(), JSON_BUDGET as usize + 1);
        assert_eq!(json_get_value(&over, &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_value_type(&over, &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_2_list(&over).unwrap(), [Element::Str(over.clone())]);
    }

    // ── the boundary transcode (FIX 4) ─────────────────────────────────────

    #[test]
    fn valid_text_passes_through_the_boundary() {
        assert_eq!(transcode(b"").unwrap(), "");
        assert_eq!(transcode(b"{\"a\": 1}").unwrap(), "{\"a\": 1}");
        // A four-byte character is valid UTF-8 and passes as it is.
        assert_eq!(transcode("\u{1F600}".as_bytes()).unwrap(), "\u{1F600}");
        // U+D7C0 is the three-byte form of a non-surrogate code point: the
        // ED lead with a second byte below A0 is plain UTF-8, not a surrogate.
        assert_eq!(transcode(&[0xED, 0x9F, 0x80]).unwrap(), "\u{D7C0}");
        // The edges of the refused ranges are accepted below them.
        assert_eq!(transcode(&[0xE0, 0xA0, 0x80]).unwrap(), "\u{800}");
        assert_eq!(transcode(&[0xF0, 0x90, 0x80, 0x80]).unwrap(), "\u{10000}");
        assert_eq!(transcode(&[0xF4, 0x8F, 0xBF, 0xBF]).unwrap(), "\u{10FFFF}");
    }

    #[test]
    fn a_raw_surrogate_pair_transcodes_to_its_character() {
        // The engine encodes each unit of an astral character as the
        // three-byte surrogate form; the boundary pairs them back, and a
        // getter reads the document the pair names.
        let mut document = b"[\"".to_vec();
        document.extend_from_slice(&[0xED, 0xA0, 0x80, 0xED, 0xB0, 0x80]);
        document.extend_from_slice(b"\"]");
        let text = transcode(&document).unwrap();
        assert_eq!(text, "[\"\u{10000}\"]");
        assert_eq!(
            json_get_value(&text, &[Specifier::Index(0)]).unwrap(),
            "\u{10000}"
        );
        // A key that arrives as a pair matches the member name the escapes
        // spell, because both are the same units: ED A0 80 ED B0 80 is the
        // pair U+10000, and \\ud800\\udc00 is that pair's spelling.
        let text = transcode(&[0xED, 0xA0, 0x80, 0xED, 0xB0, 0x80]).unwrap();
        assert_eq!(text, "\u{10000}");
        assert_eq!(
            json_get_value("{\"\\ud800\\udc00\": 1}", &[Specifier::Key(&text)]).unwrap(),
            "1"
        );
    }

    #[test]
    fn an_unpaired_unit_stops_the_script() {
        // One high surrogate, alone: the Phlox reproduction of FIX 4.
        assert_eq!(transcode(&[0xED, 0xA0, 0x80]).unwrap_err(), TranscodeError);
        // A high surrogate followed by a literal character.
        assert_eq!(
            transcode(&[0xED, 0xA0, 0x80, b'a']).unwrap_err(),
            TranscodeError
        );
        // A high surrogate followed by another high surrogate.
        assert_eq!(
            transcode(&[0xED, 0xA0, 0x80, 0xED, 0xA1, 0x80]).unwrap_err(),
            TranscodeError
        );
        // A low surrogate with no high surrogate before it.
        assert_eq!(transcode(&[0xED, 0xB0, 0x80]).unwrap_err(), TranscodeError);
        // The text ends on a waiting high surrogate after valid text.
        assert_eq!(transcode(b"ok\xED\xA0\x80").unwrap_err(), TranscodeError);
        // The message is the runtime's exact text.
        assert_eq!(
            TranscodeError.to_string(),
            "Cannot transcode invalid UTF-16 string to UTF-8 JSON text."
        );
    }

    #[test]
    fn broken_bytes_stop_the_script_too() {
        // A truncated sequence, overlong leads and forms, and a code point
        // past U+10FFFF: strings the engine should not hand out, where
        // stopping is the safe reading.
        assert_eq!(transcode(&[0xED, 0xA0]).unwrap_err(), TranscodeError);
        assert_eq!(transcode(&[0xC0, 0x80]).unwrap_err(), TranscodeError);
        assert_eq!(transcode(&[0xE0, 0x80, 0x80]).unwrap_err(), TranscodeError);
        assert_eq!(
            transcode(&[0xF0, 0x80, 0x80, 0x80]).unwrap_err(),
            TranscodeError
        );
        assert_eq!(
            transcode(&[0xF4, 0x90, 0x80, 0x80]).unwrap_err(),
            TranscodeError
        );
        assert_eq!(
            transcode(&[0xF5, 0x80, 0x80, 0x80]).unwrap_err(),
            TranscodeError
        );
        assert_eq!(transcode(&[0x80]).unwrap_err(), TranscodeError);
    }

    // ── the parser's edges ──────────────────────────────────────────────────

    #[test]
    fn the_number_grammar_is_strict() {
        for text in ["1.", "-", "+1", "1.0e", ".5", "00", "01", "1e", "1e+"] {
            assert_eq!(
                json_value_type(&format!("[{text}]"), &[]).unwrap(),
                JSON_INVALID,
                "{text}"
            );
        }
        // The probe's floats, bit for bit.
        assert_eq!(bits(json_2_list("[0.0000001]").unwrap()), [869711765]);
        assert_eq!(bits(json_2_list("[1e-40]").unwrap()), [71362]);
        assert_eq!(bits(json_2_list("[1e40]").unwrap()), [2139095040]);
        assert_eq!(bits(json_2_list("[-1e40]").unwrap()), [-8388608]);
        assert_eq!(bits(json_2_list("[1e-50]").unwrap()), [0]);
        assert_eq!(bits(json_2_list("[-1e-50]").unwrap()), [-2147483648]);
        assert_eq!(bits(json_2_list("[2.50]").unwrap()), [1075838976]);
        assert_eq!(
            bits(json_2_list("[123456789012345678901234567890]").unwrap()),
            [1875342472]
        );
        // "-0" is the integer 0 (TryGetInt32("-0") is true), "-0.0" is a float
        // with the sign.
        assert_eq!(json_2_list("[-0]").unwrap(), [Element::Int(0)]);
        assert_eq!(bits(json_2_list("[-0.0]").unwrap()), [-2147483648]);
        // The int32 bounds.
        assert_eq!(
            json_2_list("[2147483647]").unwrap(),
            [Element::Int(2147483647)]
        );
        assert_eq!(
            json_2_list("[-2147483648]").unwrap(),
            [Element::Int(-2147483648)]
        );
        // 2^31, exact in float32: 158 << 23.
        assert_eq!(bits(json_2_list("[2147483648]").unwrap()), [1325400064]);
    }

    #[test]
    fn the_string_escapes_decode() {
        assert_eq!(
            json_get_value("\"a\\nb\\tc\\\\d\\\"e\\/f\\b\"", &[]).unwrap(),
            "a\nb\tc\\d\"e/f\u{08}"
        );
        assert_eq!(
            json_get_value("\"\\u0001\\u00e9\"", &[]).unwrap(),
            "\u{01}é"
        );
        // A raw non-BMP character is one string: its pair recombines.
        assert_eq!(json_get_value("\"😀\"", &[]).unwrap(), "\u{1F600}");
        // An invalid escape or a bad \u is a failed parse.
        assert_eq!(json_get_value("\"\\q\"", &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("\"\\u12\"", &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("\"\\uZZZZ\"", &[]).unwrap(), JSON_INVALID);
        // An unescaped control character is a failed parse.
        assert_eq!(json_get_value("\"a\u{0001}b\"", &[]).unwrap(), JSON_INVALID);
    }

    #[test]
    fn the_document_must_be_one_whole_value() {
        assert_eq!(json_get_value("1 2", &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("[1] [2]", &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("[1,]", &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("{\"a\": 1,}", &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("{'a': 1}", &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("NaN", &[]).unwrap(), JSON_INVALID);
        assert_eq!(json_get_value("True", &[]).unwrap(), JSON_INVALID);
        // Leading and trailing JSON whitespace is allowed.
        assert_eq!(json_get_value("  1  ", &[]).unwrap(), "1");
        assert_eq!(json_get_value("\t[\n1]\r", &[]).unwrap(), "[\n1]");
        // An empty array and object are values.
        assert_eq!(json_get_value("[]", &[]).unwrap(), "[]");
        assert_eq!(json_get_value("{}", &[]).unwrap(), "{}");
        assert_eq!(json_2_list("[]").unwrap(), Vec::<Element>::new());
        assert_eq!(json_2_list("{}").unwrap(), Vec::<Element>::new());
    }

    #[test]
    fn a_repeated_key_keeps_both_in_the_list_and_reads_last() {
        // EnumerateObject keeps both (18220–18227); TryGetProperty reads the
        // last (17815).
        assert_eq!(
            json_2_list("{\"a\": 1, \"b\": 2, \"a\": 3}").unwrap(),
            [
                Element::Str("a".to_owned()),
                Element::Int(1),
                Element::Str("b".to_owned()),
                Element::Int(2),
                Element::Str("a".to_owned()),
                Element::Int(3),
            ]
        );
        assert_eq!(
            json_get_value("{\"a\": 1, \"b\": 2, \"a\": 3}", &[key("a")]).unwrap(),
            "3"
        );
    }

    #[test]
    fn a_float_specifier_is_neither_arm() {
        // C# matches `seg is int` and `seg is string`; a float matches neither.
        assert_eq!(
            json_get_value("[10]", &[Specifier::Other]).unwrap(),
            JSON_INVALID
        );
        assert_eq!(
            json_get_value("{\"a\": 1}", &[Specifier::Other]).unwrap(),
            JSON_INVALID
        );
    }

    // ── Against the Phlox recordings ────────────────────────────────────────

    /// The 35 say lines the pin recorded, decoded once from
    /// `fixtures/script-oracle/json.txt` (each hex `say` line to its text)
    /// and written down here, so the expectation side of the match below is
    /// independent of the code under test. Each entry is `<case> <answer>`
    /// as the pin said it on channel 0, in the order `json.lsl` says them:
    /// the JSON constants appear as `\u{FDD0}` through `\u{FDD7}`
    /// ([`JSON_INVALID`] through [`JSON_FALSE`]), a number or a container as
    /// its raw text with the source's spacing, and a float element as the
    /// pin's six-digit `llList2String` text the LSL `show` helper renders.
    const RECORDED_SAYS: [&str; 35] = [
        // g01-g13: llJsonGetValue.
        "g01 \u{FDD6}",
        "g02 hello",
        "g03 20",
        "g04 {\"b\" : 1}",
        "g05 20.50",
        "g06 \u{FDD0}",
        "g07 \u{FDD0}",
        "g08 2",
        "g09 \u{FDD0}",
        "g10 \u{FDD0}",
        "g11 \u{FDD0}",
        "g12 2",
        "g13 \u{FDD0}",
        // t01-t09: llJsonValueType.
        "t01 \u{FDD1}",
        "t02 \u{FDD2}",
        "t03 \u{FDD3}",
        "t04 \u{FDD4}",
        "t05 \u{FDD6}",
        "t06 \u{FDD7}",
        "t07 \u{FDD5}",
        "t08 \u{FDD0}",
        "t09 \u{FDD4}",
        // d01-d04: the depth cases.
        "d01 1",
        "d02 \u{FDD0}",
        "d03 \u{FDD0}",
        "d04 n1 3:[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[[1]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]]",
        // j01-j09: llJson2List.
        "j01 n0",
        "j02 n1 3:not json",
        "j03 n2 1:1 2:1.000000",
        "j04 n1 2:3000000000.000000",
        "j05 n1 2:100.000000",
        "j06 n1 2:12345679395506094080.000000",
        "j07 n4 3:a 1:1 3:b 3:two",
        "j08 n3 1:1 3:[2, 3] 3:{\"b\": 4}",
        "j09 n1 3:\u{FDD6}",
    ];

    /// P4.F2.6 against the Phlox recording (P4.19, `tools/script-oracle`): the
    /// pin ran these 35 cases on a real engine and said each one on channel 0,
    /// in this order. [`RECORDED_SAYS`] holds those 35 says, decoded once from
    /// the capture and written down here; the say lines the recording holds and
    /// the answers [`getter_says`] builds are each compared with them, so the
    /// expectation is independent of the code under test and a reader can see
    /// what the pin said.
    #[test]
    fn the_json_getters_match_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/json.txt");
        let script = include_str!("../../../fixtures/script-oracle/json.lsl");
        // The recording is the one the oracle digested beside it (Q432):
        // `json.sha256` is the SHA-256 of `json.txt` alone.
        assert_eq!(
            sha256_hex(text.as_bytes()),
            include_str!("../../../fixtures/script-oracle/json.sha256").trim(),
            "json.txt does not match json.sha256"
        );
        let mut state = None;
        let mut says: Vec<String> = Vec::new();
        for line in text.lines() {
            let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "pin" | "engine" => {}
                "script" => assert_eq!(rest, sha256_hex(script.as_bytes())),
                "state" => state = Some(rest),
                "say" => says.push(unhex(rest)),
                _ => panic!("unknown line in json.txt: {line}"),
            }
        }
        assert_eq!(state, Some("Waiting"), "the script finished state_entry");
        assert_eq!(says.len(), RECORDED_SAYS.len(), "one say per case");
        // The capture says what the pin said.
        for (index, (want, got)) in RECORDED_SAYS.iter().zip(&says).enumerate() {
            assert_eq!(got.as_str(), *want, "case {}", index + 1);
        }
        // The getters answer what the pin said, case for case.
        let said = getter_says();
        for (index, (want, got)) in RECORDED_SAYS.iter().zip(&said).enumerate() {
            assert_eq!(got.as_str(), *want, "case {}", index + 1);
        }
    }

    /// The 35 cases of json.lsl, in the order the pin said them, each answer
    /// built by the Rust functions the recording tests, in the shape the pin
    /// said it. This is the side under test: it is compared with
    /// [`RECORDED_SAYS`], never the other way round.
    fn getter_says() -> Vec<String> {
        let mut cases = Vec::new();
        // g01-g13: llJsonGetValue.
        cases.push(format!("g01 {}", json_get_value("true", &[]).unwrap()));
        cases.push(format!(
            "g02 {}",
            json_get_value("{\"greeting\": \"hello\"}", &[key("greeting")]).unwrap()
        ));
        cases.push(format!(
            "g03 {}",
            json_get_value("[10, 20, 30]", &[index(1)]).unwrap()
        ));
        cases.push(format!(
            "g04 {}",
            json_get_value("{ \"a\" : {\"b\" : 1} }", &[key("a")]).unwrap()
        ));
        cases.push(format!(
            "g05 {}",
            json_get_value("[10, 20.50, 1e2]", &[index(1)]).unwrap()
        ));
        cases.push(format!(
            "g06 {}",
            json_get_value("[10]", &[key("a")]).unwrap()
        ));
        cases.push(format!(
            "g07 {}",
            json_get_value("{\"a\": 1}", &[index(0)]).unwrap()
        ));
        cases.push(format!(
            "g08 {}",
            json_get_value("\u{FEFF}{\"a\": [1, 2]}", &[key("a"), index(1)]).unwrap()
        ));
        cases.push(format!(
            "g09 {}",
            json_get_value("{\"a\": 1}", &[key("b")]).unwrap()
        ));
        cases.push(format!(
            "g10 {}",
            json_get_value("[10]", &[index(5)]).unwrap()
        ));
        cases.push(format!(
            "g11 {}",
            json_get_value("[10]", &[index(-1)]).unwrap()
        ));
        cases.push(format!(
            "g12 {}",
            json_get_value("{\"a\": 1, \"a\": 2}", &[key("a")]).unwrap()
        ));
        cases.push(format!("g13 {}", json_get_value("True", &[]).unwrap()));
        // t01-t09: llJsonValueType.
        cases.push(format!(
            "t01 {}",
            json_value_type("{\"a\": 1}", &[]).unwrap()
        ));
        cases.push(format!("t02 {}", json_value_type("[1]", &[]).unwrap()));
        cases.push(format!("t03 {}", json_value_type("5", &[]).unwrap()));
        cases.push(format!("t04 {}", json_value_type("\"abc\"", &[]).unwrap()));
        cases.push(format!("t05 {}", json_value_type("true", &[]).unwrap()));
        cases.push(format!("t06 {}", json_value_type("false", &[]).unwrap()));
        cases.push(format!("t07 {}", json_value_type("null", &[]).unwrap()));
        cases.push(format!(
            "t08 {}",
            json_value_type("{\"a\": 1}", &[key("b")]).unwrap()
        ));
        cases.push(format!(
            "t09 {}",
            json_value_type("\"\\ud800\"", &[]).unwrap()
        ));
        // d01-d04: the depth cases.
        cases.push(format!(
            "d01 {}",
            json_get_value(&deep(64), &zeros(64)).unwrap()
        ));
        cases.push(format!(
            "d02 {}",
            json_get_value(&deep(65), &zeros(65)).unwrap()
        ));
        cases.push(format!(
            "d03 {}",
            json_value_type(&deep(65), &zeros(65)).unwrap()
        ));
        cases.push(format!("d04 {}", show(&json_2_list(&deep(65)).unwrap())));
        // j01-j09: llJson2List.
        cases.push(format!("j01 {}", show(&json_2_list("").unwrap())));
        cases.push(format!("j02 {}", show(&json_2_list("not json").unwrap())));
        cases.push(format!("j03 {}", show(&json_2_list("[1, 1.0]").unwrap())));
        cases.push(format!(
            "j04 {}",
            show(&json_2_list("[3000000000]").unwrap())
        ));
        cases.push(format!("j05 {}", show(&json_2_list("[1e2]").unwrap())));
        cases.push(format!(
            "j06 {}",
            show(&json_2_list("[12345678901234567890]").unwrap())
        ));
        cases.push(format!(
            "j07 {}",
            show(&json_2_list("{\"a\": 1, \"b\": \"two\"}").unwrap())
        ));
        cases.push(format!(
            "j08 {}",
            show(&json_2_list("[1, [2, 3], {\"b\": 4}]").unwrap())
        ));
        cases.push(format!("j09 {}", show(&json_2_list("true").unwrap())));
        cases
    }

    /// The two lone-surrogate scripts against the Phlox recording: the marker
    /// say, the killed state, the terminated reason and the error shout
    /// `TerminateWithError` makes (PhloxExecutionScheduler.cs 3452-3476,
    /// LSLSystemAPI.cs 658-662). Each recording is matched against the digest
    /// the oracle wrote beside it (Q432). The Rust calls must throw the same
    /// text.
    #[test]
    fn the_lone_surrogate_scripts_match_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
        let script = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.lsl");
        check_death(
            text,
            script,
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.sha256"),
            "00000000-0000-0000-0000-000000005151",
            "00000000-0000-0000-0000-000000005152",
        );
        assert_eq!(
            json_get_value("\"\\ud800\"", &[]),
            Err(JsonThrow::MissingLowSurrogate)
        );
        let text = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
        let script = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.lsl");
        check_death(
            text,
            script,
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.sha256"),
            "00000000-0000-0000-0000-000000005251",
            "00000000-0000-0000-0000-000000005252",
        );
        assert_eq!(
            json_2_list("[\"\\ud800\"]"),
            Err(JsonThrow::MissingLowSurrogate)
        );
    }

    /// One death recording: the digest the oracle wrote beside it, the pinned
    /// ids, the marker say, the killed state, the terminated reason and the
    /// error shout.
    fn check_death(text: &str, script: &str, digest: &str, asset: &str, item: &str) {
        assert_eq!(
            sha256_hex(text.as_bytes()),
            digest.trim(),
            "the death recording does not match the digest the oracle wrote beside it"
        );
        let mut says: Vec<String> = Vec::new();
        let mut state = None;
        let mut terminated = None;
        let mut error = None;
        for line in text.lines() {
            let (key, rest) = line.split_once(' ').unwrap_or((line, ""));
            match key {
                "pin" | "engine" => {}
                "script" => assert_eq!(rest, sha256_hex(script.as_bytes())),
                "asset" => assert_eq!(rest, asset),
                "item" => assert_eq!(rest, item),
                "say" => says.push(unhex(rest)),
                "state" => state = Some(rest),
                "terminated" => terminated = Some(rest),
                "error" => error = Some(unhex(rest)),
                _ => panic!("unknown line in the death recording: {line}"),
            }
        }
        assert_eq!(says.len(), 1, "the marker say ran before the call");
        assert_eq!(says[0], "before");
        assert_eq!(state, Some("Killed"));
        let reason = terminated.expect("the recording has a terminated reason");
        assert_eq!(reason, JsonThrow::MissingLowSurrogate.to_string());
        let shout = error.expect("the recording has an error shout");
        assert_eq!(
            shout,
            format!("Script error: Script {asset} encountered a problem and was stopped: {reason}")
        );
    }

    /// The LSL `show` helper of json.lsl: `n<length>`, then ` <type>:<value>`
    /// per element, the type `llGetListEntryType` gives (1 integer, 2 float,
    /// 3 string) and the value `llList2String` renders.
    fn show(elements: &[Element]) -> String {
        let mut text = format!("n{}", elements.len());
        for element in elements {
            match element {
                Element::Int(value) => text.push_str(&format!(" 1:{value}")),
                Element::Float(value) => text.push_str(&format!(" 2:{}", fixed6(*value))),
                Element::Str(value) => text.push_str(&format!(" 3:{value}")),
            }
        }
        text
    }

    /// The pin's six-digit float text (`Encoding.Fixed`, invariant culture),
    /// widened to double the way the pin does it. The minus of a value with no
    /// significant digits goes ("-0.000000" reads "0.000000"); an infinity
    /// keeps its sign.
    fn fixed6(value: f32) -> String {
        let wide = f64::from(value);
        let text = if wide.is_nan() {
            "NaN".to_owned()
        } else if wide.is_infinite() {
            if wide < 0.0 {
                "-Infinity".to_owned()
            } else {
                "Infinity".to_owned()
            }
        } else {
            format!("{wide:.6}")
        };
        if text.starts_with('-') && !text.chars().any(|c| matches!(c, '1'..='9' | 'I' | 'N')) {
            text[1..].to_owned()
        } else {
            text
        }
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn unhex(text: &str) -> String {
        assert!(
            text.len().is_multiple_of(2),
            "the recording's hex is a whole number of bytes"
        );
        let mut bytes = Vec::with_capacity(text.len() / 2);
        for pair in text.as_bytes().chunks(2) {
            let hi = char::from(pair[0]).to_digit(16);
            let lo = char::from(pair[1]).to_digit(16);
            bytes.push((hi.expect("hex digit") * 16 + lo.expect("hex digit")) as u8);
        }
        String::from_utf8(bytes).expect("the recording is UTF-8")
    }
}

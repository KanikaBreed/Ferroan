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

//! The JSON functions of P4.F2.6 and P4.F2.7: the three getters
//! [`json_get_value`], [`json_value_type`] and [`json_2_list`], and the two
//! setters [`json_set_value`] and [`list_2_json`].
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
//! The setters keep the document the way the pin does: `llJsonSetValue`
//! (17885–17905) parses it, keeps a mutable tree of it (`JsonElementToNode`,
//! 17937–17954 — a number or a string keeps its exact source text, so an
//! untouched member round-trips byte for byte), applies the specifier path
//! (`JsonSetAtPath`, 18018–18097) and writes the tree back
//! (`JsonNodeSerialize`, 17956–17984) with member order kept — the row's
//! named behavior. A repeated key is set at the *first* match: the pin's
//! `TryGet` and `Set` scan forward (17914–17926), unlike the getter's
//! last-match read. An integer specifier past the end of an array appends when
//! the index equals the length, `JSON_APPEND` (−1) always appends,
//! `JSON_DELETE` as the value removes the member or element, and a child whose
//! shape does not match the next specifier is replaced by the built subtree.
//! An empty specifier list is [`JSON_INVALID`] before anything else — the
//! row's other named behavior (17886–17889). A failed parse, a failed set, or
//! text the boundary cannot transcode is [`JSON_INVALID`]: the setters never
//! stop a script, where the pin's bare catch (17904, 18166) answers the
//! runtime's exceptions the same way.
//!
//! `llList2Json` (18133–18167) builds JSON text from LSL values without
//! parsing the result: `JSON_ARRAY` writes every element, `JSON_OBJECT`
//! requires strided key, value pairs with string keys, and anything else is
//! [`JSON_INVALID`]. A float writes its invariant `ToString()` text with the
//! quoted names for NaN and the infinities (JSON has no NaN or infinity — the
//! pin follows YEngine's convention, 18176–18181); a string trims, keeps the
//! literals and the framed JSON as they are and quotes everything else
//! (18183–18190); a vector and a rotation write the six-fractional-digit
//! component text Phlox's `Fixed` renders through the element-to-string cast
//! (18192, `Encoding.cs` 129–160).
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
//! reports `script.json-bytes` (FIX 5). The setters share the bound: their
//! document, the framed value of [`json_value_to_node`] and the framed string
//! of [`list_2_json`] all parse through [`parse_root`], and the boundary
//! bounds the setter's value and its specifier keys at the same budget before
//! it copies them — a larger value is [`JSON_INVALID`] with the same refusal.
//! The boundary also charges the lists themselves: every element of a
//! specifier or value list is charged its block and the text it carries
//! against the same budget ([`JSON_ENTRY_BYTES`]), and a list past it is
//! refused before the shim resizes or the call copies, with the same
//! readout.
//!
//! The script boundary hands the functions what a script can actually build:
//! an LSL string arrives as the bytes the engine holds, and a string a script
//! built from raw UTF-16 carries the invalid UTF-8 its unpaired or paired
//! surrogates encode to. [`transcode`] decodes those bytes back the way the
//! runtime's transcode does before a getter sees the text, and stops the
//! script with the runtime's exact message when a unit is unpaired (FIX 4).
//! For the setters a [`TranscodeError`] is [`JSON_INVALID`] instead — the pin
//! answers the runtime's `ArgumentException` from a raw document that way
//! (17904) — and a specifier key that will not transcode is
//! [`SetSpecifier::Other`], which fails the set where the pin would key the
//! member with its rendering (a documented divergence, docs/found/Q361.md).
//! A float, a vector and a rotation specifier are not script text: the
//! boundary hands their bits or components across and the setter writes the
//! en-US `ToString()` the pin keys the member with — `∞` and `-∞` for an
//! infinity, `<x, y, z>` and `<x, y, z, w>` for a vector and a rotation.

use std::borrow::Cow;
use std::fmt;

use ferroan_diag::{Kind, SCRIPT_JSON_BYTES, SCRIPT_JSON_DEPTH, refuse};

use crate::functions::single_text;
use crate::number::format_f32;

/// The JSON special constants: U+FDD0 through U+FDD7 in the order invalid,
/// object, array, number, string, null, true, false (LSLSystemAPI.cs
/// 17875–17882), and the setter's delete sentinel U+FDD8 (17883). A script
/// writes the constants as the literal characters; the engine's builtins table
/// carries them by name (`builtins.txt` 878–887).
pub const JSON_INVALID: &str = "\u{FDD0}";
pub const JSON_OBJECT: &str = "\u{FDD1}";
pub const JSON_ARRAY: &str = "\u{FDD2}";
pub const JSON_NUMBER: &str = "\u{FDD3}";
pub const JSON_STRING: &str = "\u{FDD4}";
pub const JSON_NULL: &str = "\u{FDD5}";
pub const JSON_TRUE: &str = "\u{FDD6}";
pub const JSON_FALSE: &str = "\u{FDD7}";
/// The value that deletes: `llJsonSetValue(doc, path, JSON_DELETE)` removes
/// the member or element the path names (17883, 18022–18024, 18062–18067).
pub const JSON_DELETE: &str = "\u{FDD8}";
/// The array-index specifier that appends (`SlConst.cs` 117, `builtins.txt`
/// 878): an element at index −1 is added at the end of the array, whatever
/// the value is (18028–18033).
pub const JSON_APPEND: i32 = -1;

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

/// The charge one boundary element of a specifier or value list carries
/// against [`JSON_BUDGET`]: its 48-byte block across the shim and this crate
/// (`FerroanJsonSpecifier`, `FerroanJsonListValue` — the sizes
/// `the_entry_charge_mirrors_the_copies` holds), the 24-byte `Option<String>`
/// key slot and the 24-byte specifier the call builds per element. The
/// element's own text is charged on top, as its bytes. A list whose
/// cumulative charge — blocks and texts alike — passes [`JSON_BUDGET`] is
/// refused with `script.json-bytes` before the boundary copies any of it
/// (docs/LIMITS.md): the setters answer [`JSON_INVALID`] and the getters stop
/// the script, and the shim's marshalling runs the same arithmetic through
/// `ferroan_json_entries_ok` before it resizes, so the refusal leaves a
/// readout at the layer that would allocate. This is a Ferroan guard, not a
/// .NET refusal: the pin caps no list. The engine's own memory budget
/// refuses a script-built LSL list past a few thousand elements long before
/// this charge (the probe numbers are in docs/found/Q361.md), so the charge
/// bounds the boundary layer itself rather than a path a script reaches.
pub const JSON_ENTRY_BYTES: u64 = 96;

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
pub(crate) fn sequence_at(
    text: &[u8],
    index: usize,
) -> Result<(usize, Option<u16>), TranscodeError> {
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

// ── The setters of P4.F2.7 ──────────────────────────────────────────────────

/// One element of the LSL specifier list as [`json_set_value`] sees it. The
/// setter's arms differ from the getter's (17921–17926, 17961–17963): on an
/// array a non-integer specifier is tried as `int.TryParse(spec.ToString())`,
/// so a string of digits indexes and a float whose text is digits indexes; on
/// an object any non-string specifier becomes its `ToString()` text as the
/// member name (18066–18069, 18108, 18120).
///
/// That text is the server's culture's, en-US (`Source/OpenSim.Framework/
/// Culture.cs` 84, set by `SetCurrentCulture` and `SetDefaultCurrentCulture`,
/// 99–107), so an infinite float reads `∞` and `-∞` and not the invariant
/// words. A vector and a rotation read OpenMetaverse's own overrides —
/// `<x, y, z>` (`Vector3.cs` 1466–1477) and `<x, y, z, w>` (`Quaternion.cs`
/// 1350–1363, at
/// libopenmetaverse `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`) — each
/// component written by `float.ToString(Utils.EnUsCulture)` (`Utils.cs`
/// 52–53), the general format and not the six-digit `Fixed` the list cast
/// writes. A list or an error specifier has no text this port renders — the
/// pin would key the member with its own rendering — and the set fails
/// instead (a documented divergence, docs/found/Q361.md).
#[derive(Clone, Debug, PartialEq)]
pub enum SetSpecifier<'a> {
    /// An LSL integer: an array index, or a member name's text on an object.
    Index(i32),
    /// An LSL string: an object member name, or an array index when its text
    /// is int32 (`"0"` indexes, probe C).
    Key(&'a str),
    /// An LSL float: its en-US `ToString()` text is tried as an index and
    /// used as a member name (`[2.0]` indexes, `[-1.0]` appends, `[2.5]` is a
    /// member name or a failed index, and an infinity is `∞` or `-∞`, which
    /// no `int.TryParse` accepts, so indexing does not change with it).
    Float(f32),
    /// An LSL vector: a member name of `<x, y, z>` from the en-US text of its
    /// three components, and no array index — its text starts with `<`.
    Vector([f32; 3]),
    /// An LSL rotation: a member name of `<x, y, z, w>` from the en-US text
    /// of its four components, and no array index.
    Quaternion([f32; 4]),
    /// Any other element type: a list, an error. The pin would render it as
    /// text; this port has no rendering for it. A key is not here: the pin's
    /// lists hold keys as strings (16128–16129), and the boundary hands the
    /// key's rendered text across as [`SetSpecifier::Key`].
    Other,
}

/// One element of the LSL list [`list_2_json`] writes, as the engine's element
/// types name it. The pin's `llList2Json` (18170–18193) switches on the
/// element's runtime type: int, float and string have their own arms, and
/// everything else goes through Phlox's element-to-string cast (18192,
/// `GetLSLStringItem`, LSLList.cs 437–464). A key is a string in the pin's
/// lists (16128–16129), so it arrives under [`ListValue::Str`] with the
/// engine's cast text. [`ListValue::Rendered`] carries the cast text of a
/// nested list or an error element, which the pin renders the same way for
/// the join and differently for nesting (documented divergence,
/// docs/found/Q361.md).
#[derive(Clone, Debug, PartialEq)]
pub enum ListValue<'a> {
    /// An LSL integer: its invariant digits (18173).
    Int(i32),
    /// An LSL float: its invariant `ToString()` text, or the quoted special
    /// names (18174–18181).
    Float(f32),
    /// An LSL string: trimmed, literals and framed JSON kept, else quoted
    /// (18183–18190). A key arrives under this tag: the pin's lists hold keys
    /// as strings (16128–16129), so its `o is string` arm and its strided key
    /// check read one as a string, and the boundary hands the engine's cast
    /// text across.
    Str(&'a str),
    /// Text the engine's element-to-string cast rendered for a nested list or
    /// an error element; written quoted, as the pin's catch-all writes its
    /// rendering (18192). The renderings agree for the join and not for
    /// nesting (docs/found/Q361.md).
    Rendered(&'a str),
    /// An LSL vector's three components, rendered `<x, y, z>` with six
    /// fractional digits each (18192 via the cast, `Encoding.cs` 151–154).
    Vector([f32; 3]),
    /// An LSL rotation's four components, rendered `<x, y, z, w>` (18192 via
    /// the cast, `Encoding.cs` 156–159).
    Quaternion([f32; 4]),
    /// A nil element: the pin's `null` element writes `null` (18172).
    Null,
}

/// The mutable node tree the setter works on: the pin's `JObject`, `JArray`
/// and `JValue` (17910–17935). An object keeps its member order; a repeated
/// key is set at the *first* match in place ([`object_set`], 17921–17926) or
/// removed from it ([`object_remove`], 17927–17932), while the getter's
/// `TryGetProperty` reads the *last* match (17815) — the two rules differ and
/// the recording tells them apart. A value node holds the exact source text
/// `GetRawText` gives (17951), or the text a built leaf is written as.
#[derive(Debug, PartialEq)]
enum JNode {
    Object { members: Vec<(String, JNode)> },
    Array { items: Vec<JNode> },
    Raw(String),
}

impl Drop for JNode {
    fn drop(&mut self) {
        // Unwind the tree with an explicit stack: the derived drop glue would
        // recurse once per level, and a subtree built from a long specifier
        // list is as deep as the list, bounded only by the engine's memory.
        // Each round takes one node out, drains its children onto the stack
        // and drops the emptied container — whose drop does not recurse. The
        // pin has no answer here: its tree is garbage-collected, and its
        // builder and serializer recurse far sooner (a long specifier list
        // runs the .NET stack out, which is a process fault, not an answer).
        let mut stack: Vec<JNode> = Vec::new();
        stack.push(std::mem::replace(self, JNode::Raw(String::new())));
        while let Some(mut node) = stack.pop() {
            match &mut node {
                JNode::Object { members } => {
                    for (_, value) in std::mem::take(members) {
                        stack.push(value);
                    }
                }
                JNode::Array { items } => {
                    for value in std::mem::take(items) {
                        stack.push(value);
                    }
                }
                JNode::Raw(text) => {
                    // Free the string here; the emptied node is forgotten
                    // below, and a custom `Drop` runs no field drops after it
                    // returns.
                    drop(std::mem::take(text));
                }
            }
            // Every heap the node held is moved out or freed: the containers
            // are `Vec::new()` (no buffer) and the string is empty. Forgetting
            // the node runs no more drop glue on it — letting it drop would
            // re-enter this unwinding for an already-empty node, once per
            // level, and recurse forever.
            std::mem::forget(node);
        }
    }
}

/// `llJsonSetValue` (17885–17905): the document with the specifier path set to
/// the value. An empty specifier list is [`JSON_INVALID`] before anything else
/// (17887–17889) — the row's named behavior. A BOM is stripped (17890); empty
/// text builds the whole value from the specifiers, so an index starts an
/// array (`["x"]`) and a key starts an object (17894–17895); text that parses
/// becomes a tree, the path applies (17898–17900) and the tree is written back
/// with member order kept. A failed parse, a failed set or a text the boundary
/// cannot transcode is [`JSON_INVALID`]; the setter never throws — the pin's
/// bare catch (17904) answers the runtime's exceptions the same way.
pub fn json_set_value(json: &str, specifiers: &[SetSpecifier<'_>], value: Option<&str>) -> String {
    if specifiers.is_empty() {
        return JSON_INVALID.to_owned();
    }
    let stripped = strip_bom(json);
    if stripped.is_empty() {
        return match json_build_rest(specifiers, 0, value) {
            Some(node) => json_node_serialize(&node),
            None => JSON_INVALID.to_owned(),
        };
    }
    let root = match parse_root(stripped) {
        Some(root) => root,
        None => return JSON_INVALID.to_owned(),
    };
    let mut tree = element_to_node(stripped, &root);
    if !json_set_at_path(&mut tree, specifiers, 0, value) {
        return JSON_INVALID.to_owned();
    }
    json_node_serialize(&tree)
}

/// `llList2Json` (18133–18167): LSL values as JSON text. `JSON_ARRAY` writes
/// every element (18137–18146); `JSON_OBJECT` requires strided key, value
/// pairs with string keys — an odd length or a non-string key is
/// [`JSON_INVALID`] (18148–18163); any other type argument is
/// [`JSON_INVALID`] (18165), as is a nil list (18135). The result is never
/// parsed, and the setter never throws — the pin's bare catch (18166) answers
/// the same.
pub fn list_2_json(kind: &str, values: Option<&[ListValue<'_>]>) -> String {
    let Some(values) = values else {
        return JSON_INVALID.to_owned();
    };
    if kind == JSON_ARRAY {
        let mut out = String::from("[");
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str(&json_value_from_object(value));
        }
        out.push(']');
        out
    } else if kind == JSON_OBJECT {
        if values.len() % 2 != 0 {
            return JSON_INVALID.to_owned();
        }
        let mut out = String::from("{");
        let mut index = 0;
        while index < values.len() {
            let ListValue::Str(key) = values[index] else {
                return JSON_INVALID.to_owned();
            };
            if index > 0 {
                out.push(',');
            }
            out.push_str(&json_quote(key));
            out.push(':');
            out.push_str(&json_value_from_object(&values[index + 1]));
            index += 2;
        }
        out.push('}');
        out
    } else {
        JSON_INVALID.to_owned()
    }
}

/// `JsonValueFromObject` (18170–18193): one element as JSON text. A nil
/// element writes `null`; an int its invariant digits; a float its invariant
/// `ToString()` text with the quoted names `"NaN"`, `"Inf"` and `"-Inf"` for
/// the specials (JSON has no NaN or infinity — the pin follows YEngine's
/// convention, 18176–18179); a string trims, keeps the literals and the framed
/// JSON as they are and quotes everything else (18183–18190); everything else
/// — a vector, a rotation, a key, a nested list — the element-to-string cast
/// rendered, quoted as it is (18192).
fn json_value_from_object(value: &ListValue<'_>) -> String {
    match value {
        ListValue::Null => "null".to_owned(),
        ListValue::Int(int) => int.to_string(),
        ListValue::Float(float) => {
            if float.is_nan() {
                "\"NaN\"".to_owned()
            } else if float.is_infinite() {
                if *float > 0.0 {
                    "\"Inf\"".to_owned()
                } else {
                    "\"-Inf\"".to_owned()
                }
            } else {
                format_f32(*float)
            }
        }
        ListValue::Str(text) => {
            let trimmed = text.trim();
            if trimmed == JSON_TRUE || trimmed == "true" {
                "true".to_owned()
            } else if trimmed == JSON_FALSE || trimmed == "false" {
                "false".to_owned()
            } else if trimmed == JSON_NULL || trimmed == "null" {
                "null".to_owned()
            } else if is_framed_json(trimmed) {
                trimmed.to_owned()
            } else {
                json_quote(trimmed)
            }
        }
        ListValue::Rendered(text) => json_quote(text),
        // The pin's catch-all (18192) quotes the cast's rendering; the
        // component text is the cast's, `Encoding.cs` 151-159.
        ListValue::Vector(components) => json_quote(&format!(
            "<{}, {}, {}>",
            fixed_six(components[0]),
            fixed_six(components[1]),
            fixed_six(components[2])
        )),
        ListValue::Quaternion(components) => json_quote(&format!(
            "<{}, {}, {}, {}>",
            fixed_six(components[0]),
            fixed_six(components[1]),
            fixed_six(components[2]),
            fixed_six(components[3])
        )),
    }
}

/// `IsFramedJson` (18196–18202): an object, an array or a quoted string that
/// parses as JSON, which `llList2Json` keeps as it is. Fewer than two
/// characters is never framed (18198), and the parse is [`parse_root`]'s, so
/// the depth and byte guards apply: a framed value past them is not framed
/// here. The pin's `TryJsonParse` fails the same way at depth 65; past the
/// byte budget the pin has no limit, a documented Ferroan guard
/// (docs/found/Q361.md).
fn is_framed_json(text: &str) -> bool {
    let mut characters = text.chars();
    let (Some(first), Some(last)) = (characters.next(), characters.next_back()) else {
        return false;
    };
    if !((first == '{' && last == '}')
        || (first == '[' && last == ']')
        || (first == '"' && last == '"'))
    {
        return false;
    }
    parse_root(text).is_some()
}

/// `JsonQuote` (17845–17868): a string as a JSON string — the quote, the
/// backslash and every control character escaped, and every other character as
/// it is (the pin's comment: `System.Text.Json`'s serializer would write
/// non-ASCII as `\u` escapes; this writes it as itself). The escape hex is
/// lowercase, as .NET's `"x4"` writes it.
fn json_quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if (character as u32) < 0x20 => {
                out.push_str("\\u");
                out.push_str(&format!("{:04x}", character as u32));
            }
            character => out.push(character),
        }
    }
    out.push('"');
    out
}

/// `JsonNumber` (17870–17872): the RFC 8259 number grammar the regex
/// enforces, culture-invariant — no NaN, Infinity, thousands separators or
/// spaces, no leading zero, a digit after `.` and after `e`. No range check:
/// the probe answers `1e999` true. Hand-written so the setter carries no
/// regex engine; the probe's 23 samples (`.scratch/fprobe` category D) pin the
/// grammar sample for sample.
fn is_json_number(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut index = 0;
    if bytes.first() == Some(&b'-') {
        index = 1;
    }
    // The integer part: `0`, or a nonzero digit and any digits after it.
    match bytes.get(index) {
        Some(b'0') => index += 1,
        Some(b'1'..=b'9') => {
            index += 1;
            while matches!(bytes.get(index), Some(b'0'..=b'9')) {
                index += 1;
            }
        }
        _ => return false,
    }
    // The fraction: a dot and at least one digit.
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        if !matches!(bytes.get(index), Some(b'0'..=b'9')) {
            return false;
        }
        while matches!(bytes.get(index), Some(b'0'..=b'9')) {
            index += 1;
        }
    }
    // The exponent: `e` or `E`, an optional sign, and at least one digit.
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        if !matches!(bytes.get(index), Some(b'0'..=b'9')) {
            return false;
        }
        while matches!(bytes.get(index), Some(b'0'..=b'9')) {
            index += 1;
        }
    }
    index == bytes.len()
}

/// `int.TryParse` with the default `NumberStyles.Integer` (17924, 17962,
/// 18109): leading and trailing ASCII whitespace, an optional leading sign,
/// ASCII digits only, and the value inside int32. The probe: NBSP, full-width
/// and Arabic-Indic digits, `0x1`, `1.0`, `1e2`, `1,000`, `""` and overflow
/// all fail; `" 1 "`, `"+1"`, `"-1"` and `"007"` parse (category C).
fn strict_int_parse(text: &str) -> Option<i32> {
    let bytes = text.as_bytes();
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && is_parse_whitespace(bytes[start]) {
        start += 1;
    }
    while end > start && is_parse_whitespace(bytes[end - 1]) {
        end -= 1;
    }
    let body = &text[start..end];
    let (negative, digits) = match body.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, body.strip_prefix('+').unwrap_or(body)),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let mut value: i64 = 0;
    for byte in digits.bytes() {
        value = value.checked_mul(10)?.checked_add(i64::from(byte - b'0'))?;
    }
    if negative {
        value = -value;
    }
    i32::try_from(value).ok()
}

/// The whitespace `int.TryParse` trims: tab through carriage return and space.
/// The probe: NBSP is not (category C).
fn is_parse_whitespace(byte: u8) -> bool {
    (0x09..=0x0D).contains(&byte) || byte == b' '
}

/// The array index a specifier gives (17927–17932): an int is its index, a
/// string, a float, a vector or a rotation is its rendered text parsed as
/// int32, and a specifier with no rendered text has no index — the set fails
/// where the pin would have parsed its rendering (a documented divergence). A
/// vector's and a rotation's text opens with `<`, which `int.TryParse` never
/// accepts, so neither carries an index.
fn spec_index(spec: &SetSpecifier<'_>) -> Option<i32> {
    match spec {
        SetSpecifier::Index(value) => Some(*value),
        SetSpecifier::Key(text) => strict_int_parse(text),
        SetSpecifier::Float(value) => strict_int_parse(&single_text(*value, true)),
        SetSpecifier::Vector(_) | SetSpecifier::Quaternion(_) | SetSpecifier::Other => None,
    }
}

/// The member name a specifier gives on an object (18066–18069, 18108, 18120):
/// a string is its name, and an int, a float, a vector or a rotation is its
/// `ToString()` text — the en-US general format for a float, and
/// `<x, y, z>` / `<x, y, z, w>` for a vector and a rotation, each component
/// the same en-US text. A specifier with no rendered text has none: the set
/// fails where the pin would have keyed the member with its rendering (a
/// documented divergence).
fn spec_key_text(spec: &SetSpecifier<'_>) -> Option<String> {
    match spec {
        SetSpecifier::Key(text) => Some((*text).to_owned()),
        SetSpecifier::Index(value) => Some(value.to_string()),
        SetSpecifier::Float(value) => Some(single_text(*value, true)),
        SetSpecifier::Vector(components) => Some(format!(
            "<{}, {}, {}>",
            single_text(components[0], true),
            single_text(components[1], true),
            single_text(components[2], true)
        )),
        SetSpecifier::Quaternion(components) => Some(format!(
            "<{}, {}, {}, {}>",
            single_text(components[0], true),
            single_text(components[1], true),
            single_text(components[2], true),
            single_text(components[3], true)
        )),
        SetSpecifier::Other => None,
    }
}

/// `specIsInt` / `nextIsInt` (18057, 18081, 18109): an int specifier, or one
/// whose rendered text parses as int32. A float that is not int32 text —
/// `[2.5]` — is not an int.
fn spec_is_int(spec: &SetSpecifier<'_>) -> bool {
    spec_index(spec).is_some()
}

/// The shape check of 18057–18058 and 18081–18082: the next specifier is an
/// int (or int text) and the child is not an array, or the next specifier is
/// not int-like and the child is not an object — the subtree is replaced
/// instead of recursed into.
fn shape_mismatch(child: &JNode, next: &SetSpecifier<'_>) -> bool {
    let next_is_int = spec_is_int(next);
    (next_is_int && !matches!(child, JNode::Array { .. }))
        || (!next_is_int && !matches!(child, JNode::Object { .. }))
}

/// The pin's `Fixed(f, "F6")` (`Encoding.cs` 129–137) for a vector or
/// rotation component: the value widened to double and written with six
/// fractional digits. .NET Core 3.0+ writes a double's exact digits with
/// "F6", correctly rounded with ties to even, and Rust's `{:.6}` does the
/// same — probe for probe: `1/128` reads `0.007812`, `3/128` `0.023438` (the
/// ties round to even), `123456.789f` the exact expansion `123456.789062`,
/// `1e20f` `100000002004087734272.000000`. A value with no significant digit
/// loses its minus ("-0.000000" reads "0.000000", the pin's `NonZeroDigits`
/// scan, 133–136); an infinity keeps its sign; NaN and the infinities are the
/// invariant names.
///
/// `pub(crate)`: the Q348 format strings read the same text for the six-digit
/// member reads of `iwFormatString` (`GetLSLStringItem`, `LSLList.cs`
/// 437-464), one port of the pin's `Fixed` serving both rows.
pub(crate) fn fixed_six(value: f32) -> String {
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
    if text.len() > 1
        && text.starts_with('-')
        && !text.chars().any(|c| matches!(c, '1'..='9' | 'I' | 'N'))
    {
        text[1..].to_owned()
    } else {
        text
    }
}

/// A stored member name as the tree's key: the units decoded the way
/// [`decode`] decodes a valid text, except that a lone unit becomes U+FFFD.
/// The pin's tree keeps the lone unit in the name and [`json_quote`] writes it
/// as it is, so the output string holds a lone unit and every UTF-8 boundary
/// that reads it — the recording's `llSay`, the harness's encoding — replaces
/// it with U+FFFD (probe F: `ef bf bd`). A valid pair is the character it
/// names. A key comparison is ordinal either way, and two lone units that
/// differ compare equal here where the pin's names differ (a documented
/// divergence inside a documented divergence).
fn units_to_key(units: &[CodeUnit]) -> String {
    let mut out = String::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        let unit = units[index].value;
        match unit {
            0xD800..=0xDBFF => match units.get(index + 1).map(|next| next.value) {
                Some(low) if (0xDC00..=0xDFFF).contains(&low) => {
                    let point =
                        0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                    // A validated pair is always a code point, so the fallback
                    // cannot run.
                    out.push(char::from_u32(point).unwrap_or('\u{FFFD}'));
                    index += 2;
                }
                _ => {
                    out.push('\u{FFFD}');
                    index += 1;
                }
            },
            0xDC00..=0xDFFF => {
                out.push('\u{FFFD}');
                index += 1;
            }
            _ => {
                out.push(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'));
                index += 1;
            }
        }
    }
    out
}

/// `JsonElementToNode` (17937–17954): the parsed document as a tree. A
/// container keeps its children in document order, duplicates kept; a scalar
/// keeps its exact source text — `GetRawText` for a number or a string
/// (quotes and escapes and all), the literal for true, false and null — so an
/// untouched member round-trips byte for byte.
fn element_to_node(text: &str, value: &Value) -> JNode {
    match value {
        Value::Object(object) => JNode::Object {
            members: object
                .members
                .iter()
                .map(|(key, member)| (units_to_key(key), element_to_node(text, member)))
                .collect(),
        },
        Value::Array(array) => JNode::Array {
            items: array
                .items
                .iter()
                .map(|item| element_to_node(text, item))
                .collect(),
        },
        Value::Number(span) => JNode::Raw(text[span.start..span.end].to_owned()),
        Value::Str(string) => JNode::Raw(text[string.span.start..string.span.end].to_owned()),
        Value::True => JNode::Raw("true".to_owned()),
        Value::False => JNode::Raw("false".to_owned()),
        Value::Null => JNode::Raw("null".to_owned()),
    }
}

/// `JsonNodeSerialize` (17956–17984): the tree as JSON text — members in
/// order, [`json_quote`] for each key, no spaces. The pin recurses; this runs
/// an instruction stack instead, because a subtree built from a long specifier
/// list is as deep as the list and the recursion would run the script thread's
/// stack out. The pin's `return "null"` for a node that is none of its three
/// types (17983) is dead code there and unrepresentable here.
fn json_node_serialize(root: &JNode) -> String {
    /// One instruction of the walk: text to write, a key to quote, or a
    /// subtree to write.
    enum Op<'a> {
        Text(&'a str),
        Key(&'a str),
        Node(&'a JNode),
    }
    let mut out = String::new();
    let mut stack: Vec<Op<'_>> = vec![Op::Node(root)];
    while let Some(op) = stack.pop() {
        match op {
            Op::Text(text) => out.push_str(text),
            Op::Key(key) => out.push_str(&json_quote(key)),
            Op::Node(node) => match node {
                JNode::Object { members } => {
                    stack.push(Op::Text("}"));
                    // Pushed in reverse of the writing order: each member's
                    // value, the colon, its key, and the comma before the
                    // next member's key — so the pops write the first member
                    // first, `{"k":v,"k":v}` with no spaces.
                    for (index, (key, value)) in members.iter().enumerate().rev() {
                        stack.push(Op::Node(value));
                        stack.push(Op::Text(":"));
                        stack.push(Op::Key(key));
                        if index > 0 {
                            stack.push(Op::Text(","));
                        }
                    }
                    stack.push(Op::Text("{"));
                }
                JNode::Array { items } => {
                    stack.push(Op::Text("]"));
                    for (index, item) in items.iter().enumerate().rev() {
                        stack.push(Op::Node(item));
                        if index > 0 {
                            stack.push(Op::Text(","));
                        }
                    }
                    stack.push(Op::Text("["));
                }
                JNode::Raw(text) => out.push_str(text),
            },
        }
    }
    out
}

/// `JsonValueToNode` (17992–18012): the setter's value argument as a leaf.
/// `null` writes `null` (17994); the true, false and null constants and the
/// plain words are literals (17995–17997); text framed as an object or an
/// array parses and keeps its structure, and a framed-looking text that will
/// not parse falls through to the string (17999–18009). This framing test is
/// narrower than [`is_framed_json`]'s (18196–18202), which `llList2Json`'s
/// string arm uses and which also keeps a parseable quoted string as it is:
/// a quoted-string value is quoted here, kept there (s42 holds the case). A
/// JSON number is written bare, trimmed (18010); anything else — quoted
/// values included — is [`json_quote`] of the *untrimmed* value (18011: the
/// probe's `" x "` reads `"\" x \""`, spaces kept inside the quotes).
fn json_value_to_node(value: Option<&str>) -> JNode {
    let Some(value) = value else {
        return JNode::Raw("null".to_owned());
    };
    if value == JSON_TRUE || value == "true" {
        return JNode::Raw("true".to_owned());
    }
    if value == JSON_FALSE || value == "false" {
        return JNode::Raw("false".to_owned());
    }
    if value == JSON_NULL || value == "null" {
        return JNode::Raw("null".to_owned());
    }
    let trimmed = value.trim();
    // A framed value parses; one whose parse throws falls through to the
    // string arms (18008's catch), exactly as the pin's does.
    if ((trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']')))
        && let Some(root) = parse_root(trimmed)
    {
        return element_to_node(trimmed, &root);
    }
    if is_json_number(trimmed) {
        return JNode::Raw(trimmed.to_owned());
    }
    JNode::Raw(json_quote(value))
}

/// `JsonBuildRest` (18103–18124): the subtree the remaining specifiers name
/// around the value. An int-like specifier starts an array, any other starts
/// an object keyed by its rendered text (18109–18122), and the specifiers run
/// out at [`json_value_to_node`]'s leaf (18104–18106). The pin recurses once
/// per specifier; this wraps the leaf in reverse so a long specifier list —
/// bounded only by the engine's memory — cannot drive the recursion. `None`
/// is a specifier with no rendered text: the pin would key the member with
/// its rendering, and the set fails here instead (documented divergence).
fn json_build_rest(specs: &[SetSpecifier<'_>], start: usize, value: Option<&str>) -> Option<JNode> {
    let mut node = json_value_to_node(value);
    for index in (start..specs.len()).rev() {
        let spec = &specs[index];
        if spec_is_int(spec) {
            node = JNode::Array { items: vec![node] };
        } else {
            let key = spec_key_text(spec)?;
            node = JNode::Object {
                members: vec![(key, node)],
            };
        }
    }
    Some(node)
}

/// `JsonSetAtPath` (18018–18097): apply the specifier path to the tree.
///
/// An array indexes — an int specifier, or one whose rendered text parses as
/// int32 (17927–17932); `JSON_APPEND` adds the built subtree at the end,
/// whatever the value is (18034–18039); an index below zero or past the end
/// fails (18040); an index at the end adds unless the value deletes (18041–
/// 18046); the last specifier deletes, sets or replaces (18047–18052); a
/// deeper path recurses into the existing element, and a child whose shape
/// does not match the next specifier is replaced by the built subtree
/// (18053–18063).
///
/// An object keys — a string specifier is its name, any other renders to text
/// (18067–18069); the last specifier deletes (a missing member is a failed
/// delete, 18073), sets at the first match or appends (18071–18076); a found
/// member recurses with the same shape check (18077–18088); a missing member
/// is set unless the value deletes (18089–18094).
///
/// A value node fails the set (18096). The recursion descends only into
/// parsed-document nodes, whose depth the parse bounds at [`JSON_DEPTH`]; the
/// built subtree comes from [`json_build_rest`], which is iterative.
fn json_set_at_path(
    node: &mut JNode,
    specs: &[SetSpecifier<'_>],
    index: usize,
    value: Option<&str>,
) -> bool {
    if index >= specs.len() {
        return false;
    }
    let spec = &specs[index];
    let is_last = index == specs.len() - 1;
    let is_delete = value == Some(JSON_DELETE);
    match node {
        JNode::Array { items } => {
            let Some(idx) = spec_index(spec) else {
                return false;
            };
            if idx == JSON_APPEND {
                let Some(subtree) = json_build_rest(specs, index + 1, value) else {
                    return false;
                };
                items.push(subtree);
                return true;
            }
            let Ok(position) = usize::try_from(idx) else {
                return false;
            };
            if position > items.len() {
                return false;
            }
            if position == items.len() {
                if is_delete {
                    return false;
                }
                let Some(subtree) = json_build_rest(specs, index + 1, value) else {
                    return false;
                };
                items.push(subtree);
                return true;
            }
            if is_last {
                if is_delete {
                    items.remove(position);
                    return true;
                }
                let Some(subtree) = json_build_rest(specs, index + 1, value) else {
                    return false;
                };
                items[position] = subtree;
                return true;
            }
            if shape_mismatch(&items[position], &specs[index + 1]) {
                let Some(subtree) = json_build_rest(specs, index + 1, value) else {
                    return false;
                };
                items[position] = subtree;
                return true;
            }
            json_set_at_path(&mut items[position], specs, index + 1, value)
        }
        JNode::Object { members } => {
            let Some(key) = spec_key_text(spec) else {
                return false;
            };
            if is_last {
                if is_delete {
                    return object_remove(members, &key);
                }
                let Some(subtree) = json_build_rest(specs, index + 1, value) else {
                    return false;
                };
                object_set(members, &key, subtree);
                return true;
            }
            match members.iter().position(|(name, _)| name == &key) {
                Some(position) => {
                    if shape_mismatch(&members[position].1, &specs[index + 1]) {
                        let Some(subtree) = json_build_rest(specs, index + 1, value) else {
                            return false;
                        };
                        members[position].1 = subtree;
                        return true;
                    }
                    json_set_at_path(&mut members[position].1, specs, index + 1, value)
                }
                None => {
                    if is_delete {
                        return false;
                    }
                    let Some(subtree) = json_build_rest(specs, index + 1, value) else {
                        return false;
                    };
                    object_set(members, &key, subtree);
                    true
                }
            }
        }
        JNode::Raw(_) => false,
    }
}

/// `JObject.Set` (17921–17926): replace the first member with the key in
/// place, or append a new one. Member order is kept — the row's named
/// behavior.
fn object_set(members: &mut Vec<(String, JNode)>, key: &str, value: JNode) {
    match members.iter().position(|(name, _)| name == key) {
        Some(position) => members[position].1 = value,
        None => members.push((key.to_owned(), value)),
    }
}

/// `JObject.Remove` (17927–17932): drop the first member with the key; a
/// missing member is a failed delete (18073).
fn object_remove(members: &mut Vec<(String, JNode)>, key: &str) -> bool {
    match members.iter().position(|(name, _)| name == key) {
        Some(position) => {
            members.remove(position);
            true
        }
        None => false,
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
    /// The span of the quoted source text, for `GetRawText` (17951): the
    /// setter's tree keeps a string's exact source text — quotes and escapes
    /// and all — so an untouched member round-trips byte for byte.
    span: Span,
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
            b'"' => {
                let start = self.pos;
                let units = self.string()?;
                Some(Value::Str(StringValue {
                    units,
                    span: Span {
                        start,
                        end: self.pos,
                    },
                }))
            }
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

/// Serializes the tests that read the `script.json-bytes` refusal counters:
/// the diag counters are process-wide, so a refusal another test in this
/// binary records between a read and its re-read would count as this test's.
/// The byte-budget test below and the entries-charge tests in `executor.rs`
/// hold it across their counter spans.
#[cfg(test)]
pub(crate) fn json_limit_test_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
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
        // The refusals below are read by the entries-charge tests in
        // executor.rs through the same counters; the lock serializes them.
        let _lock = json_limit_test_lock();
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

    // ── llJsonSetValue ──────────────────────────────────────────────────────

    fn sidx(value: i32) -> SetSpecifier<'static> {
        SetSpecifier::Index(value)
    }

    fn skey(text: &'static str) -> SetSpecifier<'static> {
        SetSpecifier::Key(text)
    }

    fn sfloat(value: f32) -> SetSpecifier<'static> {
        SetSpecifier::Float(value)
    }

    fn svector(x: f32, y: f32, z: f32) -> SetSpecifier<'static> {
        SetSpecifier::Vector([x, y, z])
    }

    fn srotation(x: f32, y: f32, z: f32, w: f32) -> SetSpecifier<'static> {
        SetSpecifier::Quaternion([x, y, z, w])
    }

    fn sother() -> SetSpecifier<'static> {
        SetSpecifier::Other
    }

    #[test]
    fn set_value_empty_specifiers_are_invalid() {
        // The row's named behavior: an empty specifier list is JSON_INVALID
        // before anything else (17887-17889) — whatever the document and the
        // value are.
        assert_eq!(json_set_value("", &[], None), JSON_INVALID);
        assert_eq!(json_set_value("", &[], Some("x")), JSON_INVALID);
        assert_eq!(json_set_value("{}", &[], Some("x")), JSON_INVALID);
        assert_eq!(json_set_value("[1]", &[], Some(JSON_DELETE)), JSON_INVALID);
        // The BOM is stripped after the empty-specifier answer, so a BOMmed
        // empty list is still the empty-list answer.
        assert_eq!(json_set_value("\u{FEFF}", &[sidx(0)], Some("x")), "[\"x\"]");
    }

    #[test]
    fn set_value_builds_the_whole_value_from_empty_text() {
        // Empty text builds the subtree the specifiers name (17894-17895):
        // an index starts an array — the Halcyon and YEngine reading, which
        // `llJsonSetValue("", [0], "x")` is `["x"]`.
        assert_eq!(json_set_value("", &[sidx(0)], Some("x")), "[\"x\"]");
        assert_eq!(json_set_value("", &[skey("a")], Some("x")), "{\"a\":\"x\"}");
        // JSON_APPEND on empty text appends to nothing: the same array.
        assert_eq!(
            json_set_value("", &[sidx(JSON_APPEND)], Some("x")),
            "[\"x\"]"
        );
        // A deeper path builds the whole shape.
        assert_eq!(
            json_set_value("", &[sidx(0), sidx(1)], Some("x")),
            "[[\"x\"]]"
        );
        assert_eq!(
            json_set_value("", &[skey("a"), sidx(0)], Some("x")),
            "{\"a\":[\"x\"]}"
        );
        // The value's own rules run on the leaf.
        assert_eq!(json_set_value("", &[sidx(0)], Some("true")), "[true]");
        assert_eq!(json_set_value("", &[sidx(0)], Some(JSON_TRUE)), "[true]");
        assert_eq!(json_set_value("", &[sidx(0)], Some("null")), "[null]");
        assert_eq!(json_set_value("", &[sidx(0)], Some(JSON_NULL)), "[null]");
        // A nil value is the pin's null value (17994).
        assert_eq!(json_set_value("", &[sidx(0)], None), "[null]");
        // A framed value parses into a tree and is written back normalized:
        // the container spacing is not source text, only the scalars' is
        // (GetRawText, 17951).
        assert_eq!(
            json_set_value("", &[sidx(0), sidx(0)], Some("{\"a\": 1}")),
            "[[{\"a\":1}]]"
        );
        // A framed-looking value that will not parse falls through to the
        // string (18008).
        assert_eq!(json_set_value("", &[sidx(0)], Some("{bad}")), "[\"{bad}\"]");
    }

    #[test]
    fn set_value_keeps_member_order() {
        // The row's named behavior: object member order is kept. A new member
        // is appended (17921-17926), and serialization writes no spaces. The
        // value "3" is a JSON number and is written bare (18010).
        assert_eq!(
            json_set_value("{\"b\": 1, \"a\": 2}", &[skey("c")], Some("3")),
            "{\"b\":1,\"a\":2,\"c\":3}"
        );
        // Setting an existing member replaces it in place: the order and the
        // other members are untouched.
        assert_eq!(
            json_set_value("{\"b\": 1, \"a\": 2}", &[skey("b")], Some("9")),
            "{\"b\":9,\"a\":2}"
        );
        // A BOM is stripped before the parse (17890).
        assert_eq!(
            json_set_value("\u{FEFF}{\"a\": 1}", &[skey("b")], Some("2")),
            "{\"a\":1,\"b\":2}"
        );
    }

    #[test]
    fn set_value_writes_the_first_duplicate_key() {
        // The pin's `TryGet` and `Set` scan forward (17914-17926): the FIRST
        // member with the key is replaced and the second stays. The getter
        // reads the LAST (17815) — the two rules differ, and this pair tells
        // them apart: the getter above answers "2" for this document. The
        // value "3" is a JSON number and is written bare (18010).
        assert_eq!(
            json_set_value("{\"a\": 1, \"a\": 2}", &[skey("a")], Some("3")),
            "{\"a\":3,\"a\":2}"
        );
        // Delete removes the first match only.
        assert_eq!(
            json_set_value("{\"a\": 1, \"a\": 2}", &[skey("a")], Some(JSON_DELETE)),
            "{\"a\":2}"
        );
    }

    #[test]
    fn set_value_array_paths() {
        // An existing index, the last specifier.
        assert_eq!(
            json_set_value("[10, 20, 30]", &[sidx(1)], Some("x")),
            "[10,\"x\",30]"
        );
        // An index at the end appends (18041-18046).
        assert_eq!(
            json_set_value("[10, 20, 30]", &[sidx(3)], Some("x")),
            "[10,20,30,\"x\"]"
        );
        // Past the end fails; JSON_APPEND always appends (18034-18039); a
        // lower negative fails (18040).
        assert_eq!(
            json_set_value("[10, 20, 30]", &[sidx(5)], Some("x")),
            JSON_INVALID
        );
        assert_eq!(
            json_set_value("[10, 20, 30]", &[sidx(-1)], Some("x")),
            "[10,20,30,\"x\"]"
        );
        assert_eq!(
            json_set_value("[10, 20, 30]", &[sidx(-2)], Some("x")),
            JSON_INVALID
        );
        // Delete at the end fails; delete at an index removes it (18049).
        assert_eq!(
            json_set_value("[10, 20, 30]", &[sidx(3)], Some(JSON_DELETE)),
            JSON_INVALID
        );
        assert_eq!(
            json_set_value("[10, 20, 30]", &[sidx(1)], Some(JSON_DELETE)),
            "[10,30]"
        );
        // JSON_APPEND with a delete value appends the quoted sentinel: the
        // append arm (18034) answers before the delete is ever read.
        assert_eq!(
            json_set_value("[10]", &[sidx(-1)], Some(JSON_DELETE)),
            format!("[10,\"{JSON_DELETE}\"]")
        );
        // A deeper path recurses into the existing element.
        assert_eq!(
            json_set_value("[[1, 2], [3, 4]]", &[sidx(0), sidx(1)], Some("x")),
            "[[1,\"x\"],[3,4]]"
        );
        // A string element at the leaf is replaced, not recursed into.
        assert_eq!(
            json_set_value("[\"a\"]", &[sidx(0), sidx(0)], Some("x")),
            "[[\"x\"]]"
        );
    }

    #[test]
    fn set_value_shape_mismatch_replaces_the_subtree() {
        // The next specifier is an int and the child is not an array (18057-
        // 18061): the subtree is replaced by what the rest builds.
        assert_eq!(
            json_set_value("{\"a\": 5}", &[skey("a"), sidx(0)], Some("x")),
            "{\"a\":[\"x\"]}"
        );
        // The next specifier is not int-like and the child is not an object
        // (18081-18085): the same.
        assert_eq!(
            json_set_value("{\"a\": [1]}", &[skey("a"), skey("b")], Some("x")),
            "{\"a\":{\"b\":\"x\"}}"
        );
        // A matching shape recurses instead.
        assert_eq!(
            json_set_value("{\"a\": {\"b\": 1}}", &[skey("a"), skey("b")], Some("x")),
            "{\"a\":{\"b\":\"x\"}}"
        );
        assert_eq!(
            json_set_value("{\"a\": {\"b\": 1}}", &[skey("a"), skey("c")], Some("x")),
            "{\"a\":{\"b\":1,\"c\":\"x\"}}"
        );
        // A value node fails the set (18096).
        assert_eq!(json_set_value("5", &[sidx(0)], Some("x")), JSON_INVALID);
        assert_eq!(
            json_set_value("\"s\"", &[skey("a")], Some("x")),
            JSON_INVALID
        );
    }

    #[test]
    fn set_value_object_paths() {
        // A missing member is set (18089-18094); a missing member with the
        // delete value fails (18091).
        assert_eq!(
            json_set_value("{\"a\": 1}", &[skey("b")], Some("x")),
            "{\"a\":1,\"b\":\"x\"}"
        );
        assert_eq!(
            json_set_value("{\"a\": 1}", &[skey("b")], Some(JSON_DELETE)),
            JSON_INVALID
        );
        // An existing member is deleted (18073).
        assert_eq!(
            json_set_value("{\"a\": 1}", &[skey("a")], Some(JSON_DELETE)),
            "{}"
        );
        // An int specifier on an object is its text as the member name
        // (18067-18069).
        assert_eq!(
            json_set_value("{\"a\": 1}", &[sidx(2)], Some("x")),
            "{\"a\":1,\"2\":\"x\"}"
        );
        // A specifier with no rendered text fails the set — the pin would
        // have keyed the member with its rendering (documented divergence).
        assert_eq!(
            json_set_value("{\"a\": 1}", &[sother()], Some("x")),
            JSON_INVALID
        );
    }

    #[test]
    fn set_value_string_specifiers_index_arrays_when_their_text_is_an_int() {
        // 17927-17932: a non-int specifier is tried as int.TryParse of its
        // text — "0" indexes, " 1 " indexes (ASCII whitespace), "x" fails.
        assert_eq!(
            json_set_value("[10, 20]", &[skey("0")], Some("x")),
            "[\"x\",20]"
        );
        assert_eq!(
            json_set_value("[10, 20]", &[skey(" 1 ")], Some("x")),
            "[10,\"x\"]"
        );
        assert_eq!(
            json_set_value("[10, 20]", &[skey("x")], Some("y")),
            JSON_INVALID
        );
        // "1.0" and "0x1" are not int text (probe C).
        assert_eq!(
            json_set_value("[10, 20]", &[skey("1.0")], Some("x")),
            JSON_INVALID
        );
        assert_eq!(
            json_set_value("[10, 20]", &[skey("0x1")], Some("x")),
            JSON_INVALID
        );
        // On an object the same specifier is the member name, never an index.
        assert_eq!(
            json_set_value("{\"a\": 1}", &[skey("0")], Some("x")),
            "{\"a\":1,\"0\":\"x\"}"
        );
    }

    #[test]
    fn set_value_float_specifiers_read_their_text() {
        // The invariant text is tried as an index (17924): [2.0] indexes 2 —
        // at the end of a two-element array, so it appends; [-1.0] appends;
        // [2.5] is not int text and fails on an array.
        assert_eq!(
            json_set_value("[10, 20]", &[sfloat(2.0)], Some("x")),
            "[10,20,\"x\"]"
        );
        assert_eq!(
            json_set_value("[10, 20]", &[sfloat(-1.0)], Some("x")),
            "[10,20,\"x\"]"
        );
        assert_eq!(
            json_set_value("[10, 20]", &[sfloat(2.5)], Some("x")),
            JSON_INVALID
        );
        // On an object a float is its text as the member name.
        assert_eq!(
            json_set_value("{\"a\": 1}", &[sfloat(2.5)], Some("x")),
            "{\"a\":1,\"2.5\":\"x\"}"
        );
        assert_eq!(
            json_set_value("{\"a\": 1}", &[sfloat(2.0)], Some("x")),
            "{\"a\":1,\"2\":\"x\"}"
        );
        // In a built subtree the same rules pick the shape (18109).
        assert_eq!(json_set_value("", &[sfloat(2.0)], Some("x")), "[\"x\"]");
        assert_eq!(
            json_set_value("", &[sfloat(2.5)], Some("x")),
            "{\"2.5\":\"x\"}"
        );
    }

    #[test]
    fn set_value_vector_and_rotation_specifiers_write_their_text() {
        // The pin's object arm keys the member with `spec.ToString()`
        // (18066-18069) and `JsonBuildRest` builds one from the same text
        // (18108, 18120), so a vector and a rotation read OpenMetaverse's own
        // overrides — `<x, y, z>` and `<x, y, z, w>`, each component the en-US
        // `Single.ToString()` — and the two paths agree on that text. These
        // are the recording's s43-s46.
        assert_eq!(
            json_set_value("{}", &[svector(1.0, 2.5, -3.0)], Some("x")),
            "{\"<1, 2.5, -3>\":\"x\"}"
        );
        assert_eq!(
            json_set_value("", &[svector(1.0, 2.5, -3.0)], Some("x")),
            "{\"<1, 2.5, -3>\":\"x\"}"
        );
        assert_eq!(
            json_set_value("{}", &[srotation(0.0, 0.0, 0.0, 1.0)], Some("x")),
            "{\"<0, 0, 0, 1>\":\"x\"}"
        );
        assert_eq!(
            json_set_value("", &[srotation(0.0, 0.0, 0.0, 1.0)], Some("x")),
            "{\"<0, 0, 0, 1>\":\"x\"}"
        );
        // The member name is the general format and not the six-digit `Fixed`
        // the `llList2Json` element cast writes: the recording's L18 holds
        // `<1.000000, 2.500000, -3.000000>` for these same three components,
        // so a port that reused the cast text here would answer that, and the
        // member name would differ from the pin's byte for byte.
        assert_eq!(
            json_set_value("{\"a\": 1}", &[svector(1.0, 2.5, -3.0)], Some("x")),
            "{\"a\":1,\"<1, 2.5, -3>\":\"x\"}"
        );
        // The components are their own en-US text, not a fixed-width one: a
        // negative zero keeps its sign, one third keeps the shortest
        // round-trip digits (Q362's grid probe, docs/found/Q362.md), and an
        // infinite component reads ∞ inside the delimiters.
        assert_eq!(
            json_set_value("", &[svector(-0.0, 1.0 / 3.0, f32::INFINITY)], Some("x")),
            "{\"<-0, 0.33333334, ∞>\":\"x\"}"
        );
        // Neither has an array index — its text starts with `<`, which no
        // `int.TryParse` accepts — so both fail on an array (17921-17923).
        assert_eq!(
            json_set_value("[10, 20]", &[svector(1.0, 2.5, -3.0)], Some("x")),
            JSON_INVALID
        );
        assert_eq!(
            json_set_value("[10, 20]", &[srotation(0.0, 0.0, 0.0, 1.0)], Some("x")),
            JSON_INVALID
        );
        // A vector and a rotation are not int-like in a built subtree either
        // (18109), so the empty document builds an object and not an array.
        assert_eq!(
            json_set_value("", &[svector(1.0, 2.0, 3.0)], Some("x")),
            "{\"<1, 2, 3>\":\"x\"}"
        );
    }

    #[test]
    fn set_value_infinite_float_specifier_reads_the_en_us_infinity() {
        // The server's culture is en-US (`Source/OpenSim.Framework/Culture.cs`
        // 84, set by `SetCurrentCulture` and `SetDefaultCurrentCulture`,
        // 99-107), so an infinite float specifier's `ToString()` reads ∞
        // (U+221E) and -∞ and not the invariant words. The recording's s47 and
        // s48 hold both; the engine reaches the infinity through the runtime
        // cast `(float)"1e999"`, because the LSL grammar has no float literal
        // that saturates (docs/found/Q362.md).
        assert_eq!(
            json_set_value("{}", &[sfloat(f32::INFINITY)], Some("x")),
            "{\"∞\":\"x\"}"
        );
        assert_eq!(
            json_set_value("{}", &[sfloat(f32::NEG_INFINITY)], Some("x")),
            "{\"-∞\":\"x\"}"
        );
        // `int.TryParse` refuses both, so the infinity changes the member name
        // and nothing else: an array still fails (17921-17923) and a built
        // subtree is still an object (18109). A port reading the invariant
        // text would answer `{"Infinity":"x"}` and `{"-Infinity":"x"}` here.
        assert_eq!(
            json_set_value("[10, 20]", &[sfloat(f32::INFINITY)], Some("x")),
            JSON_INVALID
        );
        assert_eq!(
            json_set_value("", &[sfloat(f32::NEG_INFINITY)], Some("x")),
            "{\"-∞\":\"x\"}"
        );
        // A NaN specifier reads NaN under both cultures, so it is not a
        // culture case; it is held here because the setter renders it and no
        // `int.TryParse` accepts it.
        assert_eq!(
            json_set_value("", &[sfloat(f32::NAN)], Some("x")),
            "{\"NaN\":\"x\"}"
        );
    }

    #[test]
    fn set_value_value_rules() {
        // The untrimmed value is quoted when nothing else claims it (18011).
        assert_eq!(
            json_set_value("", &[skey("a")], Some(" x ")),
            "{\"a\":\" x \"}"
        );
        // The trimmed value is a bare number when it is one (18010).
        assert_eq!(json_set_value("", &[skey("a")], Some(" 42 ")), "{\"a\":42}");
        // No range check: 1e999 is a JSON number here (probe D).
        assert_eq!(
            json_set_value("", &[skey("a")], Some("1e999")),
            "{\"a\":1e999}"
        );
        // The grammar's rejections stay strings.
        assert_eq!(
            json_set_value("", &[skey("a")], Some("+1")),
            "{\"a\":\"+1\"}"
        );
        assert_eq!(
            json_set_value("", &[skey("a")], Some("007")),
            "{\"a\":\"007\"}"
        );
        // A quoted string value is quoted, not parsed: the framed arms cover
        // only {} and [] (18000-18001).
        assert_eq!(
            json_set_value("", &[skey("a")], Some("\"x\"")),
            "{\"a\":\"\\\"x\\\"\"}"
        );
        // The exact literals.
        assert_eq!(
            json_set_value("", &[skey("a")], Some("false")),
            "{\"a\":false}"
        );
        assert_eq!(
            json_set_value("", &[skey("a")], Some("False")),
            "{\"a\":\"False\"}"
        );
    }

    /// The `String.Trim()` set both value arms trim with (17999, 18184), probe
    /// category E: .NET 10 trims NEL, NBSP, VT and CR; it does not trim ZWSP,
    /// the byte-order mark, U+180E or U+001C-U+001F — the same set Rust's
    /// `is_whitespace` covers, the probe's answer where the two engines'
    /// characters sets could have parted.
    #[test]
    fn set_value_trims_the_dotnet_trim_set() {
        // The set .NET and Rust both trim: the bare number and the literal.
        assert_eq!(
            json_set_value("", &[skey("a")], Some("\u{85}42\u{A0}")),
            "{\"a\":42}"
        );
        assert_eq!(
            json_set_value("", &[skey("a")], Some("\u{B}42\r")),
            "{\"a\":42}"
        );
        // The set neither trims: the quoted, untrimmed value (18011), its
        // control characters in the escape form JsonQuote writes.
        assert_eq!(
            json_set_value("", &[skey("a")], Some("\u{1C}42\u{1D}")),
            "{\"a\":\"\\u001c42\\u001d\"}"
        );
        assert_eq!(
            json_set_value("", &[skey("a")], Some("\u{200B}42")),
            "{\"a\":\"\u{200B}42\"}"
        );
        assert_eq!(
            json_set_value("", &[skey("a")], Some("\u{FEFF}42")),
            "{\"a\":\"\u{FEFF}42\"}"
        );
        // The build's string arm trims the same set (18184): NEL around a
        // literal makes the literal, U+001C around it does not.
        assert_eq!(
            list_2_json(JSON_ARRAY, Some(&[ListValue::Str("\u{85}true\u{A0}")])),
            "[true]"
        );
        assert_eq!(
            list_2_json(JSON_ARRAY, Some(&[ListValue::Str("\u{1C}true\u{1D}")])),
            "[\"\\u001ctrue\\u001d\"]"
        );
    }

    #[test]
    fn set_value_json_quote_escapes() {
        // JsonQuote (17845-17868): the quote, the backslash, the control
        // characters; every other character as it is, the escape hex
        // lowercase.
        assert_eq!(
            json_set_value("", &[skey("a")], Some("he said \"hi\"\t\n\u{1}é")),
            "{\"a\":\"he said \\\"hi\\\"\\t\\n\\u0001é\"}"
        );
        // DEL (0x7F) is not below 0x20 and stays as it is.
        assert_eq!(
            json_set_value("", &[skey("a")], Some("\u{7f}")),
            "{\"a\":\"\u{7f}\"}"
        );
    }

    #[test]
    fn set_value_keeps_scalar_source_text() {
        // GetRawText (17951): an untouched member round-trips byte for byte —
        // the number's trailing zero, the string's inner spaces, the escape
        // form of an escaped character.
        assert_eq!(
            json_set_value("{\"k\": 1.50}", &[skey("j")], Some("x")),
            "{\"k\":1.50,\"j\":\"x\"}"
        );
        assert_eq!(
            json_set_value("{\"k\": \" a \"}", &[skey("j")], Some("x")),
            "{\"k\":\" a \",\"j\":\"x\"}"
        );
        assert_eq!(
            json_set_value("{\"k\": \"\\u0041\"}", &[skey("j")], Some("x")),
            "{\"k\":\"\\u0041\",\"j\":\"x\"}"
        );
        // A member's KEY is decoded, not kept as source: the escape form is
        // lost and JsonQuote writes the character (17943, prop.Name).
        assert_eq!(
            json_set_value("{\"\\u0041\": 1}", &[skey("j")], Some("x")),
            "{\"A\":1,\"j\":\"x\"}"
        );
        // A lone-unit key becomes U+FFFD in the tree, and the output the
        // recording's llSay shows as `ef bf bd` (probe F, units_to_key).
        assert_eq!(
            json_set_value("{\"\\ud800\": 1}", &[skey("j")], Some("x")),
            "{\"\u{FFFD}\":1,\"j\":\"x\"}"
        );
        // A lone-unit value stays in its raw source form: the escape is kept.
        assert_eq!(
            json_set_value("{\"k\": \"\\ud800\"}", &[skey("j")], Some("x")),
            "{\"k\":\"\\ud800\",\"j\":\"x\"}"
        );
        // The serialization normalizes the container spacing but keeps the
        // scalars' text.
        assert_eq!(
            json_set_value("{ \"k\" : [ 1 , 2 ] }", &[skey("j")], Some("x")),
            "{\"k\":[1,2],\"j\":\"x\"}"
        );
    }

    #[test]
    fn set_value_failed_parse_is_invalid() {
        // The budget-guard case below reports script.json-bytes; the lock
        // keeps it out of the counter spans the entries-charge tests in
        // executor.rs read.
        let _lock = json_limit_test_lock();
        for text in ["not json", "{", "[1,]", "1 2", "  ", "\u{FEFF}  "] {
            assert_eq!(
                json_set_value(text, &[sidx(0)], Some("x")),
                JSON_INVALID,
                "{text:?}"
            );
        }
        // The depth guard: a document past JSON_DEPTH containers is a failed
        // parse, and the crossing reports script.json-depth (Q360's rule).
        let deep_doc = format!(
            "{}1{}",
            "[".repeat(JSON_DEPTH + 1),
            "]".repeat(JSON_DEPTH + 1)
        );
        assert_eq!(
            json_set_value(&deep_doc, &[sidx(0)], Some("x")),
            JSON_INVALID
        );
        // The budget guard: a document past JSON_BUDGET is a failed parse.
        let big_doc = format!("[{}]", "1,".repeat(JSON_BUDGET as usize));
        assert_eq!(
            json_set_value(&big_doc, &[sidx(0)], Some("x")),
            JSON_INVALID
        );
    }

    #[test]
    fn set_value_deep_paths_stay_bounded() {
        // The recursion descends only into parsed-document nodes, so
        // JSON_DEPTH bounds it: a path as deep as the document is allowed,
        // and the first non-container child answers the mismatch replacement
        // with the subtree the rest of the path builds.
        let doc = deep(JSON_DEPTH - 1);
        let path: Vec<SetSpecifier<'_>> = vec![sidx(0); JSON_DEPTH];
        let set = json_set_value(&doc, &path, Some("x"));
        // The mismatch fired at the innermost array: its element is now the
        // built subtree, inside the document's own containers.
        assert!(set.contains("[\"x\"]"));
        assert!(set.starts_with(&"[".repeat(JSON_DEPTH - 1)));
        // A longer path builds a deeper replacement subtree at the same
        // mismatch.
        let longer: Vec<SetSpecifier<'_>> = vec![sidx(0); JSON_DEPTH + 8];
        let set_longer = json_set_value(&doc, &longer, Some("x"));
        assert!(set_longer.contains("[\"x\"]"));
        assert!(set_longer.len() > set.len());
    }

    #[test]
    fn set_value_long_specifier_lists_stay_bounded() {
        // The pin recurses once per specifier in JsonBuildRest and
        // JsonNodeSerialize; this port wraps and walks iteratively, so a long
        // list — bounded only by the engine's memory — cannot drive the stack.
        let path: Vec<SetSpecifier<'_>> = vec![sidx(0); 50_000];
        let built = json_set_value("", &path, Some("x"));
        assert!(built.starts_with("[[[["));
        assert!(built.ends_with("]]]]"));
        // An empty leaf under a long key path.
        let keys: Vec<SetSpecifier<'_>> = vec![skey("a"); 20_000];
        let built = json_set_value("", &keys, Some(""));
        assert!(built.starts_with("{\"a\":{\"a\":"));
    }

    // ── llList2Json ─────────────────────────────────────────────────────────

    #[test]
    fn list_2_json_array_writes_each_element() {
        // 18137-18146: every element through JsonValueFromObject, comma
        // separated, no spaces.
        let values = [
            ListValue::Int(42),
            ListValue::Float(2.5),
            ListValue::Str("hi"),
            ListValue::Null,
        ];
        assert_eq!(
            list_2_json(JSON_ARRAY, Some(&values)),
            "[42,2.5,\"hi\",null]"
        );
        // The empty list is an empty array; a nil list is JSON_INVALID
        // (18135).
        assert_eq!(list_2_json(JSON_ARRAY, Some(&[])), "[]");
        assert_eq!(list_2_json(JSON_ARRAY, None), JSON_INVALID);
    }

    #[test]
    fn list_2_json_float_rules() {
        // 18174-18181: the invariant ToString text, and the quoted names for
        // the specials (JSON has no NaN or infinity — YEngine's convention).
        let values = [
            ListValue::Float(f32::from_bits(0x3EAAAAAB)), // 1/3
            ListValue::Float(f32::from_bits(0x4E6E6B28)), // 1e9
            ListValue::Float(f32::from_bits(0x80000000)), // negative zero
            ListValue::Float(f32::NAN),
            ListValue::Float(f32::INFINITY),
            ListValue::Float(f32::NEG_INFINITY),
        ];
        assert_eq!(
            list_2_json(JSON_ARRAY, Some(&values)),
            "[0.33333334,1E+09,-0,\"NaN\",\"Inf\",\"-Inf\"]"
        );
        // A float is never written with six digits: the F6 rendering is the
        // vector and rotation path only.
        assert_eq!(
            list_2_json(JSON_ARRAY, Some(&[ListValue::Float(1.0)])),
            "[1]"
        );
    }

    #[test]
    fn list_2_json_string_rules() {
        // 18183-18190: trimmed; the literals (the constants and the plain
        // words); framed JSON kept as the trimmed text; everything else
        // quoted. A string that holds a JSON number is quoted, not bare
        // (18127-18128 — there is no JsonNumber arm here).
        let values = [
            ListValue::Str("  hi  "),
            ListValue::Str("true"),
            ListValue::Str(" true "),
            ListValue::Str(JSON_TRUE),
            ListValue::Str("false"),
            ListValue::Str(JSON_FALSE),
            ListValue::Str("null"),
            ListValue::Str(JSON_NULL),
            ListValue::Str("42"),
            ListValue::Str("[1, 2]"),
            ListValue::Str(" {\"a\": 1} "),
            ListValue::Str("\"x\""),
            ListValue::Str(""),
        ];
        // The framed `"x"` is kept as it is — quotes and all — because
        // IsFramedJson counts a quoted string that parses (18196-18202).
        assert_eq!(
            list_2_json(JSON_ARRAY, Some(&values)),
            "[\"hi\",true,true,true,false,false,null,null,\"42\",[1, 2],{\"a\": 1},\"x\",\"\"]"
        );
    }

    #[test]
    fn list_2_json_vector_and_rotation() {
        // 18192 via the element-to-string cast: the six-fractional-digit
        // component text, quoted. The probe's ties and exact expansions
        // (category B): 1/128 rounds to even, and the probe's bits for the
        // fixture's 123456.789 literal keep their exact expansion.
        let values = [
            ListValue::Vector([1.0, 2.5, -3.0]),
            ListValue::Vector([1.0 / 128.0, 3.0 / 128.0, f32::from_bits(0x47F12065)]),
            ListValue::Quaternion([0.0, 0.0, 0.0, 1.0]),
            ListValue::Vector([-0.0, 0.0, 0.0]),
        ];
        assert_eq!(
            list_2_json(JSON_ARRAY, Some(&values)),
            concat!(
                "[\"<1.000000, 2.500000, -3.000000>\",",
                "\"<0.007812, 0.023438, 123456.789062>\",",
                "\"<0.000000, 0.000000, 0.000000, 1.000000>\",",
                "\"<0.000000, 0.000000, 0.000000>\"]"
            )
        );
    }

    #[test]
    fn list_2_json_rendered_and_null_elements() {
        // The cast-rendered text (a key's UUID text, a nested list's join) is
        // quoted as it is (18192); a nil element writes null (18172).
        let values = [
            ListValue::Rendered("12345678-1234-1234-1234-123456789abc"),
            ListValue::Rendered("12"),
            ListValue::Null,
        ];
        assert_eq!(
            list_2_json(JSON_ARRAY, Some(&values)),
            "[\"12345678-1234-1234-1234-123456789abc\",\"12\",null]"
        );
    }

    #[test]
    fn list_2_json_object_needs_string_keys_and_stride() {
        // 18148-18163: strided key, value pairs; a string key; else
        // JSON_INVALID.
        let values = [
            ListValue::Str("a"),
            ListValue::Int(1),
            ListValue::Str("b"),
            ListValue::Str("two"),
        ];
        assert_eq!(
            list_2_json(JSON_OBJECT, Some(&values)),
            "{\"a\":1,\"b\":\"two\"}"
        );
        assert_eq!(list_2_json(JSON_OBJECT, Some(&[])), "{}");
        // An odd length fails (18151).
        let odd = [ListValue::Str("a"), ListValue::Int(1), ListValue::Str("b")];
        assert_eq!(list_2_json(JSON_OBJECT, Some(&odd)), JSON_INVALID);
        // A non-string key fails (18155) — an int, and a cast-rendered key
        // (the pin's UUID-boxing answer, which the recording settles).
        let int_key = [ListValue::Int(1), ListValue::Str("x")];
        assert_eq!(list_2_json(JSON_OBJECT, Some(&int_key)), JSON_INVALID);
        let rendered_key = [ListValue::Rendered("k"), ListValue::Str("x")];
        assert_eq!(list_2_json(JSON_OBJECT, Some(&rendered_key)), JSON_INVALID);
        // A framed value keeps its text.
        let framed = [ListValue::Str("a"), ListValue::Str("[1]")];
        assert_eq!(list_2_json(JSON_OBJECT, Some(&framed)), "{\"a\":[1]}");
    }

    #[test]
    fn list_2_json_other_kinds_are_invalid() {
        // 18165: any type argument that is neither constant.
        assert_eq!(
            list_2_json("array", Some(&[ListValue::Int(1)])),
            JSON_INVALID
        );
        assert_eq!(list_2_json("", Some(&[ListValue::Int(1)])), JSON_INVALID);
        assert_eq!(list_2_json(JSON_NUMBER, Some(&[])), JSON_INVALID);
    }

    // ── The probe-confirmed helpers ─────────────────────────────────────────

    /// The JsonNumber grammar's 23 probe samples (`.scratch/fprobe` category
    /// D): the regex the pin carries (17871-17872), answer for answer.
    #[test]
    fn is_json_number_matches_the_probe_grammar() {
        let samples = [
            ("0", true),
            ("01", false),
            ("-0", true),
            ("1.", false),
            (".5", false),
            ("1e5", true),
            ("1E+5", true),
            ("1e-5", true),
            ("+1", false),
            ("", false),
            ("1e", false),
            ("00", false),
            ("-01", false),
            ("1.5e3", true),
            ("1.5e+3", true),
            ("1.5e-3", true),
            ("0x10", false),
            (" 1", false),
            ("1 ", false),
            ("Infinity", false),
            ("NaN", false),
            ("1e999", true),
            ("-1.5", true),
        ];
        for (text, want) in samples {
            assert_eq!(is_json_number(text), want, "{text:?}");
        }
    }

    /// `int.TryParse`'s 30 probe samples (category C): ASCII whitespace, a
    /// sign, ASCII digits, int32 — and nothing else. NEL and U+001C fail like
    /// NBSP: the trim set is the ASCII control whitespace and space, not
    /// .NET's `Char.IsWhiteSpace`.
    #[test]
    fn strict_int_parse_matches_the_probe() {
        let samples = [
            ("1", Some(1)),
            (" 1", Some(1)),
            ("1 ", Some(1)),
            (" 1 ", Some(1)),
            ("+1", Some(1)),
            ("-1", Some(-1)),
            ("0x1", None),
            ("1.0", None),
            ("", None),
            ("   ", None),
            ("\t1\n", Some(1)),
            ("\u{A0}1", None),
            ("\r1", Some(1)),
            ("\u{C}1", Some(1)),
            ("\u{B}1", Some(1)),
            ("\u{85}1", None),
            ("\u{1C}1", None),
            ("2147483647", Some(i32::MAX)),
            ("2147483648", None),
            ("-2147483648", Some(i32::MIN)),
            ("-2147483649", None),
            ("007", Some(7)),
            ("1e2", None),
            ("\u{661}\u{662}\u{663}", None),
            ("\u{FF11}\u{FF12}\u{FF13}", None),
            ("1,000", None),
            ("2.0", None),
            (".", None),
            ("+", None),
            ("-1", Some(-1)),
        ];
        for (text, want) in samples {
            assert_eq!(strict_int_parse(text), want, "{text:?}");
        }
    }

    /// The pin's `Fixed(f, "F6")` with its sign stripping, 27 probe samples
    /// (category B), bits and text both from the probe.
    #[test]
    fn fixed_six_matches_the_probe() {
        let samples = [
            (0x3F800000u32, "1.000000"),
            (0x40200000, "2.500000"),
            (0x80000000, "0.000000"),
            (0x00000000, "0.000000"),
            (0x3DCCCCCD, "0.100000"),
            (0x3C000000, "0.007812"),
            (0x3CC00000, "0.023438"),
            (0x3D200000, "0.039062"),
            (0x3D600000, "0.054688"),
            (0xBC000000, "-0.007812"),
            (0xBCC00000, "-0.023438"),
            (0x3B800000, "0.003906"),
            (0x47F12065, "123456.789062"),
            (0x4B800000, "16777216.000000"),
            (0x60AD78EC, "100000002004087734272.000000"),
            (0x7F7FFFFF, "340282346638528859811704183484516925440.000000"),
            (0x33D6BF95, "0.000000"),
            (0x00000001, "0.000000"),
            (0xFFC00000, "NaN"),
            (0x7F800000, "Infinity"),
            (0xFF800000, "-Infinity"),
            (0xB3D6BF95, "0.000000"),
            (0x34D6BF95, "0.000000"),
            (0x35210FB0, "0.000001"),
            (0x4C000000, "33554432.000000"),
            (0x3FC00000, "1.500000"),
            (0xC0200000, "-2.500000"),
        ];
        for (bits, text) in samples {
            assert_eq!(fixed_six(f32::from_bits(bits)), text, "{bits:08X}");
        }
    }

    /// A stored member name decodes like [`decode`] does for a valid text,
    /// except that a lone unit becomes U+FFFD — the replacement every UTF-8
    /// boundary makes of it (probe F).
    #[test]
    fn units_to_key_replaces_lone_units() {
        let plain = [CodeUnit::plain(b'a' as u16), CodeUnit::plain(b'b' as u16)];
        assert_eq!(units_to_key(&plain), "ab");
        // A valid pair is the character it names.
        let pair = [CodeUnit::plain(0xD83D), CodeUnit::plain(0xDE00)];
        assert_eq!(units_to_key(&pair), "\u{1F600}");
        // A lone high, a lone low, and a high followed by a plain character.
        assert_eq!(units_to_key(&[CodeUnit::plain(0xD800)]), "\u{FFFD}");
        assert_eq!(units_to_key(&[CodeUnit::plain(0xDC00)]), "\u{FFFD}");
        let mixed = [CodeUnit::plain(0xD800), CodeUnit::plain(b'a' as u16)];
        assert_eq!(units_to_key(&mixed), "\u{FFFD}a");
        // The escape form does not participate: an escaped lone unit is the
        // same replacement (units_to_key reads the units only).
        let escaped = [CodeUnit {
            value: 0xD800,
            from_u_escape: true,
        }];
        assert_eq!(units_to_key(&escaped), "\u{FFFD}");
    }

    /// [`json_node_serialize`] runs an instruction stack, not the pin's
    /// recursion: a tree a thousand members deep serializes the same as a
    /// shallow one, and the output carries no spaces.
    #[test]
    fn json_node_serialize_matches_the_pin_shape() {
        let mut node = JNode::Raw("1".to_owned());
        for _ in 0..1_000 {
            node = JNode::Array { items: vec![node] };
        }
        let text = json_node_serialize(&node);
        assert!(text.starts_with(&"[".repeat(1_000)));
        assert!(text.ends_with(&"]".repeat(1_000)));
        // An object with members in order, commas between, colons after keys.
        let object = JNode::Object {
            members: vec![
                ("b".to_owned(), JNode::Raw("1".to_owned())),
                ("a".to_owned(), JNode::Raw("2".to_owned())),
            ],
        };
        assert_eq!(json_node_serialize(&object), "{\"b\":1,\"a\":2}");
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
        // The getters answer what the pin said, case for case. The length is
        // asserted on this side too: `zip` stops at the shorter side, so
        // without it a `getter_says` that lost a case would compare the prefix
        // and pass.
        let said = getter_says();
        assert_eq!(
            said.len(),
            RECORDED_SAYS.len(),
            "one answer per recorded case"
        );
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

    /// The 72 recorded says of json-set.txt, decoded once from the capture and
    /// written down here, so the expectation side of the match below is
    /// independent of the code under test.
    const RECORDED_SET_SAYS: [&str; 72] = [
        // s01-s39: llJsonSetValue.
        "s01 \u{FDD0}",
        "s02 [\"x\"]",
        "s03 {\"a\":\"x\"}",
        "s04 {\"a\":\"x\"}",
        "s05 {\"b\":1,\"a\":2,\"c\":\"x\"}",
        "s06 {\"b\":\"x\",\"a\":2}",
        "s07 {\"a\":\"x\",\"a\":2}",
        "s08 [10,\"x\",30]",
        "s09 [10,20,30,\"x\"]",
        "s10 [10,20,30,\"x\"]",
        "s11 \u{FDD0}",
        "s12 [10,30]",
        "s13 {\"b\":2}",
        "s14 \u{FDD0}",
        "s15 {\"a\":{\"b\":\"x\"}}",
        "s16 {\"a\":[\"x\"]}",
        "s17 [\"x\",20]",
        "s18 [10,20,\"x\"]",
        "s19 [10,20,\"x\"]",
        "s20 \u{FDD0}",
        "s21 {\"a\":1,\"2.5\":\"x\"}",
        "s22 {\"k\":1.50,\"s\":\" a \",\"j\":\"x\"}",
        "s23 {\"k\":\"\\u0041\",\"j\":\"x\"}",
        "s24 {\"A\":1,\"j\":\"x\"}",
        "s25 {\"a\":1,\"b\":\"x\"}",
        "s26 \u{FDD0}",
        "s27 \u{FDD0}",
        "s28 \u{FDD0}",
        "s29 [42]",
        "s30 [\" x \"]",
        "s31 [42]",
        "s32 [true]",
        "s33 [[{\"a\":1}]]",
        "s34 [10,\"\u{FDD8}\"]",
        "s35 [\"a\\\"b\\\\c    d\"]",
        "s36 {\"a\":1,\"12345678-1234-1234-1234-123456789abc\":\"x\"}",
        "s37 [[1,\"x\"],[3,4]]",
        "s38 [10,\"x\"]",
        "s39 {\"a\":1,\"2\":\"x\"}",
        // s40-s42: both getters read the member by the key specifier — the
        // pin's lists hold keys as strings (16128-16129), so TryJsonFind's
        // string arm matches — and a quoted-string value stays quoted.
        "s40 1",
        "s41 \u{FDD3}",
        "s42 {\"a\":\"\\\"q\\\"\"}",
        // s43-s46: a vector and a rotation key the member with the rendering
        // OpenMetaverse's own ToString() writes, and the two pin paths agree
        // on that text: JsonSetAtPath's object arm (18066-18069) keys the
        // member on the empty object, and JsonBuildRest (18108, 18120) builds
        // it on the empty document.
        "s43 {\"<1, 2.5, -3>\":\"x\"}",
        "s44 {\"<1, 2.5, -3>\":\"x\"}",
        "s45 {\"<0, 0, 0, 1>\":\"x\"}",
        "s46 {\"<0, 0, 0, 1>\":\"x\"}",
        // s47-s48: an infinite float specifier's key text is the en-US
        // infinity, not the invariant words; int.TryParse refuses it, so the
        // member name is all the infinity changes.
        "s47 {\"\u{221E}\":\"x\"}",
        "s48 {\"-\u{221E}\":\"x\"}",
        // L01-L24: llList2Json.
        "L01 [1,2.5,\"hi\",null]",
        "L02 []",
        "L03 {\"a\":1,\"b\":\"two\"}",
        "L04 {}",
        "L05 \u{FDD0}",
        "L06 \u{FDD0}",
        "L07 \u{FDD0}",
        "L08 [0.33333334]",
        "L09 [1E+09]",
        "L10 [-0]",
        "L11 [\"NaN\"]",
        "L12 [\"-Inf\"]",
        "L13 [\"Inf\"]",
        "L14 [\"hi\"]",
        "L15 [true,false]",
        "L16 [\"42\"]",
        "L17 [[1, 2],{\"a\": 1},\"x\"]",
        "L18 [\"<1.000000, 2.500000, -3.000000>\"]",
        "L19 [\"<123456.789062, 0.023438, 0.007812>\"]",
        "L20 [\"<0.000000, 0.000000, 0.000000, 1.000000>\"]",
        "L21 [\"12345678-1234-1234-1234-123456789abc\"]",
        "L22 {\"12345678-1234-1234-1234-123456789abc\":\"v\"}",
        "L23 {\"a\":[1]}",
        "L24 [\"00000000-0000-0000-0000-000000000000\"]",
    ];

    /// The json-set.lsl cases against the Phlox recording. The setters never
    /// throw — the pin's bare catch (17904, 18166) answers its runtime's
    /// exceptions with JSON_INVALID — so the whole script ran and said every
    /// case: one say per case, no death fixture. [`RECORDED_SET_SAYS`] holds
    /// those 72 says, decoded once from the capture and written down here; the
    /// say lines the recording holds and the answers [`setter_says`] build are
    /// each compared with them, so the expectation is independent of the code
    /// under test and a reader can see what the pin said. The two cases whose
    /// LSL the Rust side cannot spell are built the way the boundary answers
    /// them: s25's `llChar(65279)` as the byte-order mark character itself (the
    /// engine reaches it as the raw bytes its lexer holds — the host test
    /// carries that reading), and s28's raw lone unit as the bytes the
    /// boundary's transcode refuses: the pin's `JsonDocument.Parse` throws on
    /// the same bytes and its bare catch answers JSON_INVALID, so both sides
    /// meet on the refusal.
    #[test]
    fn the_json_setters_match_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/json-set.txt");
        let script = include_str!("../../../fixtures/script-oracle/json-set.lsl");
        // The recording is the one the oracle digested beside it (Q432):
        // `json-set.sha256` is the SHA-256 of `json-set.txt` alone.
        assert_eq!(
            sha256_hex(text.as_bytes()),
            include_str!("../../../fixtures/script-oracle/json-set.sha256").trim(),
            "json-set.txt does not match json-set.sha256"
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
                _ => panic!("unknown line in json-set.txt: {line}"),
            }
        }
        assert_eq!(state, Some("Waiting"), "the script finished state_entry");
        assert_eq!(says.len(), RECORDED_SET_SAYS.len(), "one say per case");
        // The capture says what the pin said.
        for (index, (want, got)) in RECORDED_SET_SAYS.iter().zip(&says).enumerate() {
            assert_eq!(got.as_str(), *want, "case {}", index + 1);
        }
        // The setters answer what the pin said, case for case. The length is
        // asserted on this side too: `zip` stops at the shorter side, so
        // without it a `setter_says` that lost a case would compare the prefix
        // and pass.
        let said = setter_says();
        assert_eq!(
            said.len(),
            RECORDED_SET_SAYS.len(),
            "one answer per recorded case"
        );
        for (index, (want, got)) in RECORDED_SET_SAYS.iter().zip(&said).enumerate() {
            assert_eq!(got.as_str(), *want, "case {}", index + 1);
        }
    }

    /// The 72 cases of json-set.lsl, in the order the pin said them, each
    /// answer built by the Rust functions the recording tests, in the shape the
    /// pin said it. This is the side under test: it is compared with
    /// [`RECORDED_SET_SAYS`], never the other way round. The float elements of
    /// L08-L13 carry the values the pin's expressions produced — the recording
    /// is their source — and the engine reaches L12/L13's ±Inf through the
    /// other sign (docs/found/Q361.md records the llPow divergence); the
    /// setter renders the bits it is given, which is what these cases hold.
    fn setter_says() -> Vec<String> {
        let key = "12345678-1234-1234-1234-123456789abc";
        let mut cases = Vec::new();
        // s01-s39: llJsonSetValue.
        cases.push(format!("s01 {}", json_set_value("{}", &[], Some("x"))));
        cases.push(format!("s02 {}", json_set_value("", &[sidx(0)], Some("x"))));
        cases.push(format!(
            "s03 {}",
            json_set_value("", &[skey("a")], Some("x"))
        ));
        cases.push(format!(
            "s04 {}",
            json_set_value("{\"a\": 1}", &[skey("a")], Some("x"))
        ));
        cases.push(format!(
            "s05 {}",
            json_set_value("{\"b\": 1, \"a\": 2}", &[skey("c")], Some("x"))
        ));
        cases.push(format!(
            "s06 {}",
            json_set_value("{\"b\": 1, \"a\": 2}", &[skey("b")], Some("x"))
        ));
        cases.push(format!(
            "s07 {}",
            json_set_value("{\"a\": 1, \"a\": 2}", &[skey("a")], Some("x"))
        ));
        cases.push(format!(
            "s08 {}",
            json_set_value("[10, 20, 30]", &[sidx(1)], Some("x"))
        ));
        cases.push(format!(
            "s09 {}",
            json_set_value("[10, 20, 30]", &[sidx(3)], Some("x"))
        ));
        cases.push(format!(
            "s10 {}",
            json_set_value("[10, 20, 30]", &[sidx(JSON_APPEND)], Some("x"))
        ));
        cases.push(format!(
            "s11 {}",
            json_set_value("[10, 20, 30]", &[sidx(5)], Some("x"))
        ));
        cases.push(format!(
            "s12 {}",
            json_set_value("[10, 20, 30]", &[sidx(1)], Some(JSON_DELETE))
        ));
        cases.push(format!(
            "s13 {}",
            json_set_value("{\"a\": 1, \"b\": 2}", &[skey("a")], Some(JSON_DELETE))
        ));
        cases.push(format!(
            "s14 {}",
            json_set_value("{\"a\": 1}", &[skey("b")], Some(JSON_DELETE))
        ));
        cases.push(format!(
            "s15 {}",
            json_set_value("{\"a\": {\"b\": 1}}", &[skey("a"), skey("b")], Some("x"))
        ));
        cases.push(format!(
            "s16 {}",
            json_set_value("{\"a\": 5}", &[skey("a"), sidx(0)], Some("x"))
        ));
        cases.push(format!(
            "s17 {}",
            json_set_value("[10, 20]", &[skey("0")], Some("x"))
        ));
        cases.push(format!(
            "s18 {}",
            json_set_value("[10, 20]", &[sfloat(2.0)], Some("x"))
        ));
        cases.push(format!(
            "s19 {}",
            json_set_value("[10, 20]", &[sfloat(-1.0)], Some("x"))
        ));
        cases.push(format!(
            "s20 {}",
            json_set_value("[10, 20]", &[sfloat(2.5)], Some("x"))
        ));
        cases.push(format!(
            "s21 {}",
            json_set_value("{\"a\": 1}", &[sfloat(2.5)], Some("x"))
        ));
        cases.push(format!(
            "s22 {}",
            json_set_value("{\"k\": 1.50, \"s\": \" a \"}", &[skey("j")], Some("x"))
        ));
        cases.push(format!(
            "s23 {}",
            json_set_value("{\"k\": \"\\u0041\"}", &[skey("j")], Some("x"))
        ));
        cases.push(format!(
            "s24 {}",
            json_set_value("{\"\\u0041\": 1}", &[skey("j")], Some("x"))
        ));
        cases.push(format!(
            "s25 {}",
            json_set_value("\u{FEFF}{\"a\": 1}", &[skey("b")], Some("x"))
        ));
        cases.push(format!(
            "s26 {}",
            json_set_value("not json", &[sidx(0)], Some("x"))
        ));
        // s27: the 65-container document — the parse fails past the runtime's
        // depth limit, as Q360 recorded, and the setter answers JSON_INVALID.
        let deep_zeros: Vec<SetSpecifier<'static>> = (0..65).map(|_| sidx(0)).collect();
        cases.push(format!(
            "s27 {}",
            json_set_value(&deep(65), &deep_zeros, Some("x"))
        ));
        // s28: the document carries a raw lone unit — bytes, not text. The
        // boundary's transcode refuses them and the setter answers
        // JSON_INVALID; the pin's parse throws on the same bytes and its bare
        // catch (17904) answers the same.
        let s28_bytes: &[u8] = &[b'[', 0xED, 0xA0, 0x80, b']'];
        let s28_answer = match transcode(s28_bytes) {
            Ok(document) => json_set_value(&document, &[sidx(0)], Some("x")),
            Err(_) => JSON_INVALID.to_owned(),
        };
        cases.push(format!("s28 {s28_answer}"));
        cases.push(format!(
            "s29 {}",
            json_set_value("", &[sidx(0)], Some("42"))
        ));
        cases.push(format!(
            "s30 {}",
            json_set_value("", &[sidx(0)], Some(" x "))
        ));
        cases.push(format!(
            "s31 {}",
            json_set_value("", &[sidx(0)], Some(" 42 "))
        ));
        cases.push(format!(
            "s32 {}",
            json_set_value("", &[sidx(0)], Some(JSON_TRUE))
        ));
        cases.push(format!(
            "s33 {}",
            json_set_value("", &[sidx(0), sidx(0)], Some("{\"a\": 1}"))
        ));
        cases.push(format!(
            "s34 {}",
            json_set_value("[10]", &[sidx(-1)], Some(JSON_DELETE))
        ));
        // s35: the LSL literal's \t is four spaces in both engines' LSL
        // compilers (Tailslide's parse_string, Phlox's UnescapeStringChars),
        // so the value the pin quoted carries the four spaces.
        cases.push(format!(
            "s35 {}",
            json_set_value("", &[sidx(0)], Some("a\"b\\c    d"))
        ));
        cases.push(format!(
            "s36 {}",
            json_set_value("{\"a\": 1}", &[skey(key)], Some("x"))
        ));
        cases.push(format!(
            "s37 {}",
            json_set_value("[[1, 2], [3, 4]]", &[sidx(0), sidx(1)], Some("x"))
        ));
        cases.push(format!(
            "s38 {}",
            json_set_value("[10, 20]", &[skey(" 1 ")], Some("x"))
        ));
        cases.push(format!(
            "s39 {}",
            json_set_value("{\"a\": 1}", &[sidx(2)], Some("x"))
        ));
        // s40-s41: the two getters read a member by the key specifier, the
        // text the boundary renders the key element as; s42: a quoted-string
        // value, which this framing test leaves quoted.
        cases.push(format!(
            "s40 {}",
            json_get_value(
                "{\"12345678-1234-1234-1234-123456789abc\": 1}",
                &[Specifier::Key(key)]
            )
            .unwrap_or_else(|_| JSON_INVALID.to_owned())
        ));
        cases.push(format!(
            "s41 {}",
            json_value_type(
                "{\"12345678-1234-1234-1234-123456789abc\": 1}",
                &[Specifier::Key(key)]
            )
            .unwrap_or_else(|_| JSON_INVALID.to_owned())
        ));
        cases.push(format!(
            "s42 {}",
            json_set_value("{\"a\": 0}", &[skey("a")], Some("\"q\""))
        ));
        // s43-s46: a vector and a rotation specifier, on an empty object —
        // which JsonSetAtPath's object arm keys the member on (18066-18069) —
        // and on the empty document, which JsonBuildRest builds from the same
        // text (18108, 18120). The components are the ones the LSL literals
        // hold; the boundary crosses them as floats, so this is the text the
        // pin's `Vector3.ToString()` and `Quaternion.ToString()` write.
        cases.push(format!(
            "s43 {}",
            json_set_value("{}", &[svector(1.0, 2.5, -3.0)], Some("x"))
        ));
        cases.push(format!(
            "s44 {}",
            json_set_value("", &[svector(1.0, 2.5, -3.0)], Some("x"))
        ));
        cases.push(format!(
            "s45 {}",
            json_set_value("{}", &[srotation(0.0, 0.0, 0.0, 1.0)], Some("x"))
        ));
        cases.push(format!(
            "s46 {}",
            json_set_value("", &[srotation(0.0, 0.0, 0.0, 1.0)], Some("x"))
        ));
        // s47-s48: an infinite float specifier. The engine reaches the
        // infinity through the runtime cast (float)"1e999" — the LSL grammar
        // has no float literal that saturates (docs/found/Q362.md) — and the
        // key text is the en-US ∞ and -∞ the server's culture writes.
        cases.push(format!(
            "s47 {}",
            json_set_value("{}", &[sfloat(f32::INFINITY)], Some("x"))
        ));
        cases.push(format!(
            "s48 {}",
            json_set_value("{}", &[sfloat(f32::NEG_INFINITY)], Some("x"))
        ));
        // L01-L24: llList2Json.
        cases.push(format!(
            "L01 {}",
            list_2_json(
                JSON_ARRAY,
                Some(&[
                    ListValue::Int(1),
                    ListValue::Float(2.5),
                    ListValue::Str("hi"),
                    ListValue::Null,
                ])
            )
        ));
        cases.push(format!("L02 {}", list_2_json(JSON_ARRAY, Some(&[]))));
        cases.push(format!(
            "L03 {}",
            list_2_json(
                JSON_OBJECT,
                Some(&[
                    ListValue::Str("a"),
                    ListValue::Int(1),
                    ListValue::Str("b"),
                    ListValue::Str("two"),
                ])
            )
        ));
        cases.push(format!("L04 {}", list_2_json(JSON_OBJECT, Some(&[]))));
        cases.push(format!(
            "L05 {}",
            list_2_json(
                JSON_OBJECT,
                Some(&[ListValue::Str("a"), ListValue::Int(1), ListValue::Str("b")])
            )
        ));
        cases.push(format!(
            "L06 {}",
            list_2_json(JSON_OBJECT, Some(&[ListValue::Int(1), ListValue::Str("x")]))
        ));
        cases.push(format!(
            "L07 {}",
            list_2_json("array", Some(&[ListValue::Int(1)]))
        ));
        cases.push(format!(
            "L08 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Float(1.0 / 3.0)]))
        ));
        cases.push(format!(
            "L09 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Float(1e9)]))
        ));
        cases.push(format!(
            "L10 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Float(-0.0)]))
        ));
        cases.push(format!(
            "L11 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Float(f32::NAN)]))
        ));
        cases.push(format!(
            "L12 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Float(f32::NEG_INFINITY)]))
        ));
        cases.push(format!(
            "L13 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Float(f32::INFINITY)]))
        ));
        cases.push(format!(
            "L14 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Str("  hi  ")]))
        ));
        cases.push(format!(
            "L15 {}",
            list_2_json(
                JSON_ARRAY,
                Some(&[ListValue::Str(" true "), ListValue::Str(JSON_FALSE)])
            )
        ));
        cases.push(format!(
            "L16 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Str("42")]))
        ));
        cases.push(format!(
            "L17 {}",
            list_2_json(
                JSON_ARRAY,
                Some(&[
                    ListValue::Str("[1, 2]"),
                    ListValue::Str("{\"a\": 1}"),
                    ListValue::Str("\"x\""),
                ])
            )
        ));
        cases.push(format!(
            "L18 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Vector([1.0, 2.5, -3.0])]))
        ));
        // L19: the probe's bits for the fixture's 123456.789 literal.
        cases.push(format!(
            "L19 {}",
            list_2_json(
                JSON_ARRAY,
                Some(&[ListValue::Vector([
                    f32::from_bits(0x47F12065),
                    0.0234375,
                    0.0078125,
                ])])
            )
        ));
        cases.push(format!(
            "L20 {}",
            list_2_json(
                JSON_ARRAY,
                Some(&[ListValue::Quaternion([0.0, 0.0, 0.0, 1.0])])
            )
        ));
        cases.push(format!(
            "L21 {}",
            list_2_json(JSON_ARRAY, Some(&[ListValue::Str(key)]))
        ));
        cases.push(format!(
            "L22 {}",
            list_2_json(
                JSON_OBJECT,
                Some(&[ListValue::Str(key), ListValue::Str("v")])
            )
        ));
        cases.push(format!(
            "L23 {}",
            list_2_json(
                JSON_OBJECT,
                Some(&[ListValue::Str("a"), ListValue::Str("[1]")])
            )
        ));
        cases.push(format!(
            "L24 {}",
            list_2_json(
                JSON_ARRAY,
                Some(&[ListValue::Str("00000000-0000-0000-0000-000000000000")])
            )
        ));
        cases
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
                // The pin's six-digit `llList2String` text for a float
                // element: `Encoding.Fixed` with "F6", the production
                // `fixed_six` (Q361 promoted the helper it used to carry).
                Element::Float(value) => text.push_str(&format!(" 2:{}", fixed_six(*value))),
                Element::Str(value) => text.push_str(&format!(" 3:{value}")),
            }
        }
        text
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

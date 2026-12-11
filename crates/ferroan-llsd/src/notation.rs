// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Written for Ferroan from the C# sources
//   OpenMetaverse.StructuredData/LLSD/NotationLLSD.cs
//   OpenMetaverse.StructuredData/StructuredData.cs (OSD.AsString)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// This file is a clean rewrite for the MIT relicense (Q405) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! LLSD notation format (`application/llsd+notation`), as carried by the
//! GLTF material override payload of `GenericStreamingMessage`.
//!
//! `DeserializeLLSDNotation(byte[])` reads through a `StreamReader`, so the
//! input is UTF-8 unless it starts with a UTF-16 or UTF-32 byte order mark,
//! and lengths count UTF-16 units. Parsing stops after the first value;
//! whatever follows (the sender's NUL) is left unread.

use base64::Engine as _;
use ferroan_diag::{Kind, LLSD_NOTATION_DEPTH};

use crate::date_parse::parse_date_units;
use crate::dotnet::{base64_decoded_len, from_base64, hex_nibble, parse_double, parse_uuid};
use crate::dotnet_uri::uri_accepts_units;
use crate::number::{format_date, format_real};
use crate::{Budget, Entries, Llsd, LlsdError, MAP_ENTRY_COST, VALUE_COST};

/// Deepest nesting of arrays and maps a parse follows (`llsd.notation-depth`).
const MAX_DEPTH: usize = 128;

/// What `DeserializeLLSDNotationStart` skips after a leading `<`: the length
/// of `<? llsd/notation ?>`, whatever those characters are.
const HEADER_LEN: usize = 19;

/// A `TextReader` over UTF-16 units: `peek` and `read` return -1 at the end.
struct Reader {
    units: Vec<u16>,
    pos: usize,
}

impl Reader {
    fn peek(&self) -> i32 {
        self.units.get(self.pos).map_or(-1, |&u| i32::from(u))
    }

    fn read(&mut self) -> i32 {
        let c = self.peek();
        if c >= 0 {
            self.pos += 1;
        }
        c
    }

    /// `Read(buffer, 0, n)`: up to `n` units.
    fn read_block(&mut self, n: usize) -> &[u16] {
        let end = self.pos.saturating_add(n).min(self.units.len());
        let block = &self.units[self.pos..end];
        self.pos = end;
        block
    }

    /// `PeekAndSkipWhitespace`: a NUL stops the skip like the end does.
    fn peek_skip_white(&mut self) -> i32 {
        loop {
            let c = self.peek();
            if c > 0 && is_white(c) {
                self.pos += 1;
            } else {
                return c;
            }
        }
    }

    /// `ReadAndSkipWhitespace`.
    fn read_skip_white(&mut self) -> i32 {
        let c = self.peek_skip_white();
        self.read();
        c
    }

    /// `BufferCharactersEqual`: consume the rest of `word` while it matches,
    /// and say how far it got.
    fn match_word(&mut self, word: &str) -> usize {
        let mut matched = 1;
        for expected in word.bytes().skip(1) {
            if self.peek() != i32::from(expected) {
                break;
            }
            self.pos += 1;
            matched += 1;
        }
        matched
    }
}

fn is_white(c: i32) -> bool {
    matches!(u8::try_from(c), Ok(b' ' | b'\t' | b'\n' | b'\r'))
}

/// `Char.IsDigit`, for ASCII digits. .NET also counts the other Unicode
/// decimal digits; nothing here reads them.
fn is_digit(c: i32) -> bool {
    matches!(u8::try_from(c), Ok(b'0'..=b'9'))
}

fn is(c: i32, ch: u8) -> bool {
    c == i32::from(ch)
}

/// `new StreamReader(stream)`: the byte order mark picks the encoding, and
/// bytes that are not valid in it become U+FFFD.
///
/// The UTF-16 units are counted first and charged to `budget` (two bytes
/// each) before the buffer is allocated, so the whole input, the part after
/// the value included, is paid for before it is held.
fn decode(data: &[u8], budget: &mut Budget) -> Result<Vec<u16>, LlsdError> {
    /// UTF-8 with each invalid sequence as one U+FFFD (`from_utf8_lossy`).
    fn utf8(rest: &[u8], out: Option<&mut Vec<u16>>) -> usize {
        let mut count = 0;
        let mut out = out;
        for chunk in rest.utf8_chunks() {
            for unit in chunk.valid().encode_utf16() {
                count += 1;
                if let Some(out) = out.as_deref_mut() {
                    out.push(unit);
                }
            }
            if !chunk.invalid().is_empty() {
                count += 1;
                if let Some(out) = out.as_deref_mut() {
                    out.push(0xfffd);
                }
            }
        }
        count
    }
    /// UTF-16 or UTF-32 in either byte order; a cut-off final unit is one
    /// U+FFFD.
    fn wide(rest: &[u8], width: usize, big: bool, out: Option<&mut Vec<u16>>) -> usize {
        let mut count = 0;
        let mut out = out;
        let mut push = |unit: u16| {
            count += 1;
            if let Some(out) = out.as_deref_mut() {
                out.push(unit);
            }
        };
        let mut buf = [0u16; 2];
        if width == 2 {
            let units = rest.as_chunks::<2>().0.iter().map(|&pair| {
                if big {
                    u16::from_be_bytes(pair)
                } else {
                    u16::from_le_bytes(pair)
                }
            });
            for c in char::decode_utf16(units) {
                for &unit in c
                    .unwrap_or(char::REPLACEMENT_CHARACTER)
                    .encode_utf16(&mut buf)
                    .iter()
                {
                    push(unit);
                }
            }
        } else {
            for &quad in rest.as_chunks::<4>().0 {
                let n = if big {
                    u32::from_be_bytes(quad)
                } else {
                    u32::from_le_bytes(quad)
                };
                let c = char::from_u32(n).unwrap_or(char::REPLACEMENT_CHARACTER);
                for &unit in c.encode_utf16(&mut buf).iter() {
                    push(unit);
                }
            }
        }
        if !rest.len().is_multiple_of(width) {
            push(0xfffd);
        }
        count
    }
    let run = |out: Option<&mut Vec<u16>>| match data {
        [0xef, 0xbb, 0xbf, rest @ ..] => utf8(rest, out),
        [0xff, 0xfe, 0, 0, rest @ ..] => wide(rest, 4, false, out),
        [0, 0, 0xfe, 0xff, rest @ ..] => wide(rest, 4, true, out),
        [0xff, 0xfe, rest @ ..] => wide(rest, 2, false, out),
        [0xfe, 0xff, rest @ ..] => wide(rest, 2, true, out),
        _ => utf8(data, out),
    };
    let count = run(None);
    budget.charge(count.saturating_mul(2))?;
    let mut units = Vec::with_capacity(count);
    run(Some(&mut units));
    Ok(units)
}

/// Parse the first LLSD notation value of `data`, within the same budget
/// of estimated heap as [`crate::from_binary`].
///
/// Empty input, or only whitespace, is undef. A leading `<` skips the 19
/// characters of a `<? llsd/notation ?>` header without checking them.
pub fn from_notation(data: &[u8]) -> Result<Llsd, LlsdError> {
    let mut budget = Budget::for_input(data.len());
    let mut r = Reader {
        units: decode(data, &mut budget)?,
        pos: 0,
    };
    let c = r.peek_skip_white();
    if c < 0 {
        return Ok(Llsd::Undef);
    }
    if is(c, b'<') {
        r.read_block(HEADER_LEN);
    }
    budget.charge(VALUE_COST)?;
    element(&mut r, &mut budget, 0)
}

fn bad(why: &'static str) -> LlsdError {
    LlsdError::Invalid(why)
}

/// `DeserializeLLSDNotationElement`.
fn element(r: &mut Reader, budget: &mut Budget, depth: usize) -> Result<Llsd, LlsdError> {
    let c = r.read_skip_white();
    let Ok(marker) = u8::try_from(c) else {
        return if c < 0 {
            Ok(Llsd::Undef)
        } else {
            Err(bad("unknown notation type marker"))
        };
    };
    match marker {
        b'!' => Ok(Llsd::Undef),
        b'1' => Ok(Llsd::Boolean(true)),
        b'0' => Ok(Llsd::Boolean(false)),
        b't' => word(r, "true", true),
        b'T' => word(r, "TRUE", true),
        b'f' => word(r, "false", false),
        b'F' => word(r, "FALSE", false),
        b'i' => Ok(integer(r)),
        b'r' => real(r),
        b'u' => {
            let text = r.read_block(36);
            if text.len() < 36 {
                return Err(LlsdError::Eof);
            }
            parse_uuid(text)
                .map(Llsd::Uuid)
                .ok_or(bad("invalid notation UUID"))
        }
        b'b' => binary(r, budget),
        b's' => sized_string(r, budget),
        b'\'' | b'"' => {
            let units = delimited(r, marker, budget)?;
            Ok(Llsd::String(units_to_string(units, budget)?))
        }
        b'l' => {
            if r.read() < 0 {
                return Err(LlsdError::Eof);
            }
            let units = delimited(r, b'"', budget)?;
            // `new Uri(text, UriKind.RelativeOrAbsolute)`, whose exception
            // becomes "Invalid Uri format detected". It reads the units the
            // text was gathered in, with no copy.
            if !uri_accepts_units(&units) {
                return Err(bad("invalid notation URI"));
            }
            Ok(Llsd::Uri(units_to_string(units, budget)?))
        }
        b'd' => {
            if r.read() < 0 {
                return Err(LlsdError::Eof);
            }
            let units = delimited(r, b'"', budget)?;
            let date = parse_date_units(&units);
            release_units(units, budget);
            date.map(Llsd::Date).ok_or(bad("invalid notation date"))
        }
        b'[' => array(r, budget, deeper(depth)?),
        b'{' => map(r, budget, deeper(depth)?),
        _ => Err(bad("unknown notation type marker")),
    }
}

/// One level further into arrays and maps, within `llsd.notation-depth`.
fn deeper(depth: usize) -> Result<usize, LlsdError> {
    let next = depth + 1;
    if next > MAX_DEPTH {
        ferroan_diag::refuse(
            LLSD_NOTATION_DEPTH,
            Kind::Hard,
            MAX_DEPTH as u64,
            next as u64,
            "llsd.notation",
        );
        return Err(bad("notation nested too deeply"));
    }
    Ok(next)
}

/// A boolean spelled with a letter: the rest of the word may follow in full
/// or not at all, but a partial word is an error (`tr` is, `t` and `tx` are
/// not; `x` is left unread).
fn word(r: &mut Reader, full: &str, value: bool) -> Result<Llsd, LlsdError> {
    let matched = r.match_word(full);
    if matched > 1 && matched < full.len() {
        return Err(bad("partial notation boolean"));
    }
    Ok(Llsd::Boolean(value))
}

/// `DeserializeLLSDNotationInteger`: an optional `-`, then ASCII digits in
/// wrapping 32-bit arithmetic. No digits is 0.
fn integer(r: &mut Reader) -> Llsd {
    let negative = is(r.peek(), b'-');
    if negative {
        r.read();
    }
    let mut n: i32 = 0;
    while is_digit(r.peek()) {
        let digit = r.read() - i32::from(b'0');
        n = n.wrapping_mul(10).wrapping_add(digit);
    }
    Llsd::Integer(if negative { n.wrapping_neg() } else { n })
}

/// `DeserializeLLSDNotationReal`: a sign, then digits, points, exponent
/// letters and signs, parsed as `Utils.TryParseDouble` does.
fn real(r: &mut Reader) -> Result<Llsd, LlsdError> {
    let mut text = String::new();
    let c = r.peek();
    if is(c, b'-') || is(c, b'+') {
        text.push(char::from(c as u8));
        r.read();
    }
    loop {
        let c = r.peek();
        match u8::try_from(c) {
            Ok(b @ (b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-')) => {
                text.push(char::from(b));
                r.read();
            }
            _ => break,
        }
    }
    parse_double(&text)
        .map(Llsd::Real)
        .ok_or(bad("notation real does not parse"))
}

/// `b64"…"` is base64 (`Convert.FromBase64String`). `b(` (raw) and any
/// other base are errors. A `b` not followed by a digit is empty binary,
/// and the next character is left unread.
fn binary(r: &mut Reader, budget: &mut Budget) -> Result<Llsd, LlsdError> {
    let c = r.peek();
    if c < 0 {
        return Err(LlsdError::Eof);
    }
    if is(c, b'(') {
        return Err(bad("raw notation binary is not supported"));
    }
    if !is_digit(c) {
        return Ok(Llsd::Binary(Vec::new()));
    }
    let base = r.read_block(2);
    if base.len() < 2 {
        return Err(LlsdError::Eof);
    }
    if base != [u16::from(b'6'), u16::from(b'4')] {
        return Err(bad("notation binary base is not 64"));
    }
    if r.read() < 0 {
        return Err(LlsdError::Eof);
    }
    let units = delimited(r, b'"', budget)?;
    let text = units_to_string(units, budget)?;
    budget.charge(base64_decoded_len(&text))?;
    let bytes = from_base64(&text).ok_or(bad("notation binary is not base64"));
    let held = text.capacity();
    drop(text);
    budget.release(held);
    Ok(Llsd::Binary(bytes?))
}

/// `s(n)"…"`: `GetLengthInBrackets`, then one opening character, `n` UTF-16
/// units taken as they are, and one closing character. The characters
/// around the text are not checked.
fn sized_string(r: &mut Reader, budget: &mut Budget) -> Result<Llsd, LlsdError> {
    if is(r.peek_skip_white(), b'(') {
        r.read();
    }
    let mut digits = String::new();
    let mut c = r.read();
    while c > 0 && is_digit(c) {
        digits.push(char::from(c as u8));
        c = r.read();
    }
    if c < 0 {
        return Err(LlsdError::Eof);
    }
    let len: usize = digits
        .parse::<i32>()
        .ok()
        .and_then(|n| usize::try_from(n).ok())
        .ok_or(bad("notation string length does not parse"))?;
    if r.read() < 0 {
        return Err(LlsdError::Eof);
    }
    if len > r.units.len() - r.pos {
        return Err(LlsdError::Eof);
    }
    let text = units_to_string_within(r.read_block(len), budget)?;
    if r.read() < 0 {
        return Err(LlsdError::Eof);
    }
    Ok(Llsd::String(text))
}

/// `GetStringDelimitedBy`: up to `delim`, with backslash escapes (`\a \b \f
/// \n \r \t \v`, `\xHH`, and any other character as itself). A NUL ends
/// the text without an error. The end of input before `delim` is an error;
/// C# loops there without end.
///
/// The text comes back as the UTF-16 units C# holds, charged to `budget`
/// at their capacity before each growth; [`units_to_string`] or
/// [`release_units`] gives the charge back.
fn delimited(r: &mut Reader, delim: u8, budget: &mut Budget) -> Result<Vec<u16>, LlsdError> {
    let mut out: Vec<u16> = Vec::new();
    loop {
        let c = r.read();
        if c < 0 {
            return Err(LlsdError::Eof);
        }
        if c == 0 || is(c, delim) {
            break;
        }
        if !is(c, b'\\') {
            budget.reserve(&mut out, 1)?;
            out.push(c as u16);
            continue;
        }
        let e = r.read();
        if e < 0 {
            return Err(LlsdError::Eof);
        }
        if e == 0 {
            break;
        }
        let unit = match u8::try_from(e) {
            Ok(b'x') => {
                let mut byte = 0u8;
                for _ in 0..2 {
                    let h = r.read();
                    if h < 0 {
                        return Err(LlsdError::Eof);
                    }
                    if h == 0 {
                        return Ok(out);
                    }
                    let nibble = hex_nibble(h as u16).ok_or(bad("bad notation hex escape"))?;
                    byte = byte << 4 | nibble;
                }
                u16::from(byte)
            }
            Ok(b'a') => 0x07,
            Ok(b'b') => 0x08,
            Ok(b'f') => 0x0c,
            Ok(b'n') => u16::from(b'\n'),
            Ok(b'r') => u16::from(b'\r'),
            Ok(b't') => u16::from(b'\t'),
            Ok(b'v') => 0x0b,
            _ => e as u16,
        };
        budget.reserve(&mut out, 1)?;
        out.push(unit);
    }
    Ok(out)
}

/// The string `String::from_utf16_lossy` makes of `units`, charged before
/// it is built.
fn units_to_string_within(units: &[u16], budget: &mut Budget) -> Result<String, LlsdError> {
    let chars = || char::decode_utf16(units.iter().copied());
    let bytes = chars()
        .map(|c| c.map_or(char::REPLACEMENT_CHARACTER.len_utf8(), char::len_utf8))
        .sum();
    budget.charge(bytes)?;
    let mut text = String::with_capacity(bytes);
    text.extend(chars().map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
    Ok(text)
}

/// [`units_to_string_within`] on what [`delimited`] read; the units are
/// dropped and their charge given back.
fn units_to_string(units: Vec<u16>, budget: &mut Budget) -> Result<String, LlsdError> {
    let text = units_to_string_within(&units, budget)?;
    release_units(units, budget);
    Ok(text)
}

/// Drop what [`delimited`] read and give its charge back.
fn release_units(units: Vec<u16>, budget: &mut Budget) {
    let held = units.capacity().saturating_mul(size_of::<u16>());
    drop(units);
    budget.release(held);
}

/// `DeserializeLLSDNotationArray`: values separated by `,` up to `]`. After
/// each value one character is read: `,` and `]` act, anything else is
/// dropped. A NUL where a value would start ends the array without `]`.
fn array(r: &mut Reader, budget: &mut Budget, depth: usize) -> Result<Llsd, LlsdError> {
    let mut items = Vec::new();
    let mut c;
    loop {
        c = r.peek_skip_white();
        if c <= 0 {
            break;
        }
        if is(c, b']') {
            r.read();
            break;
        }
        // The slot's share of the buffer's growth is charged before it grows.
        budget.reserve(&mut items, 1)?;
        items.push(element(r, budget, depth)?);
        c = r.read_skip_white();
        if c < 0 {
            return Err(LlsdError::Eof);
        }
        if is(c, b']') {
            break;
        }
    }
    if c < 0 {
        return Err(LlsdError::Eof);
    }
    Ok(Llsd::Array(items))
}

/// `DeserializeLLSDNotationMap`: string keys, `:`, values, separated by `,`
/// up to `}`, read the same way as arrays. A repeated key replaces the
/// earlier value in place.
fn map(r: &mut Reader, budget: &mut Budget, depth: usize) -> Result<Llsd, LlsdError> {
    let mut entries = Entries::new();
    let mut c;
    loop {
        c = r.peek_skip_white();
        if c <= 0 {
            break;
        }
        if is(c, b'}') {
            r.read();
            break;
        }
        let before = budget.used();
        let Llsd::String(key) = element(r, budget, depth)? else {
            return Err(bad("notation map key is not a string"));
        };
        let key_kept = budget.used().saturating_sub(before);
        if !is(r.read_skip_white(), b':') {
            return Err(bad("notation map key without ':'"));
        }
        budget.charge(MAP_ENTRY_COST)?;
        let before = budget.used();
        let value = element(r, budget, depth)?;
        let value_kept = budget.used().saturating_sub(before);
        entries.insert(budget, key, key_kept, value, value_kept)?;
        c = r.read_skip_white();
        if c < 0 {
            return Err(LlsdError::Eof);
        }
        if is(c, b'}') {
            break;
        }
    }
    if c < 0 {
        return Err(LlsdError::Eof);
    }
    Ok(Llsd::Map(entries.finish(budget)))
}

/// One-line LLSD notation of a value, as `SerializeLLSDNotation` writes it:
/// `t`/`f`, `i` and `r` numbers, `u` UUIDs, single-quoted strings and keys,
/// `b64"…"`, `d"…"`, and `l"…"` with the URI text unescaped.
pub fn to_notation(v: &Llsd) -> String {
    let mut out = String::new();
    write(v, &mut out);
    out
}

/// The header [`to_notation_full`] writes: nineteen bytes, no separator and no
/// trailing newline. [`from_notation`] recognises it through its first fifteen,
/// which is what `Deserialize(string)` tests before it reads the body.
const NOTATION_HEADER: &str = "<? llsd/notation ?>";

/// One-line LLSD notation with the header, as `SerializeLLSDNotationFull`
/// writes it: [`NOTATION_HEADER`] followed by [`to_notation`] and nothing else.
///
/// This is the form `StoreOnRegion` stores (`EnvironmentModule.cs` 238) and the
/// one `ViewerEnvironment.ToOSDString` answers, so the two ends of the cell's
/// text round trip name it. The pin's own output is the evidence: the Pin9
/// apply fixture records `<? llsd/notation ?>{'day_cycle':…}` for a sample
/// environment, 215 bytes with no newline at either end, and the Pin10 fixture
/// `fixtures/regionstore/environment-cell.json` records it again.
///
/// A caller that wants the body alone — a frame comparison, a fixture that
/// prepends the header itself — uses [`to_notation`].
pub fn to_notation_full(v: &Llsd) -> String {
    let mut out = String::with_capacity(NOTATION_HEADER.len());
    out.push_str(NOTATION_HEADER);
    write(v, &mut out);
    out
}

/// OpenMetaverse escapes only the delimiter and the backslash. Newlines and NULs stay raw.
fn push_escaped(text: &str, delim: char, out: &mut String) {
    for c in text.chars() {
        if c == delim || c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
}

fn write(v: &Llsd, out: &mut String) {
    match v {
        Llsd::Undef => out.push('!'),
        Llsd::Boolean(b) => out.push(if *b { 't' } else { 'f' }),
        Llsd::Integer(n) => {
            out.push('i');
            out.push_str(&n.to_string());
        }
        Llsd::Real(x) => {
            out.push('r');
            out.push_str(&format_real(*x));
        }
        Llsd::Uuid(u) => {
            out.push('u');
            out.push_str(&u.to_string());
        }
        Llsd::String(text) => {
            out.push('\'');
            push_escaped(text, '\'', out);
            out.push('\'');
        }
        Llsd::Binary(bytes) => {
            out.push_str("b64\"");
            out.push_str(&base64::engine::general_purpose::STANDARD.encode(bytes));
            out.push('"');
        }
        Llsd::Date(ticks) => {
            out.push_str("d\"");
            out.push_str(&format_date(*ticks));
            out.push('"');
        }
        Llsd::Uri(text) => {
            out.push_str("l\"");
            out.push_str(text);
            out.push('"');
        }
        Llsd::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(item, out);
            }
            out.push(']');
        }
        Llsd::Map(entries) => {
            out.push('{');
            for (i, (key, value)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push('\'');
                push_escaped(key, '\'', out);
                out.push_str("':");
                write(value, out);
            }
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Llsd, LlsdError> {
        from_notation(text.as_bytes())
    }

    /// `DeserializeLLSDNotation` throws "Invalid Uri format detected" for a
    /// URI `new Uri(text, UriKind.RelativeOrAbsolute)` refuses (C# probe,
    /// OpenMetaverse a3596616, .NET 10.0.14), and reads `DateTime.TryParse`
    /// forms beyond ISO.
    #[test]
    fn uris_are_checked_and_dates_read_every_try_parse_form() {
        assert_eq!(
            read("l\"http://example.test/x\"").unwrap(),
            Llsd::Uri("http://example.test/x".into())
        );
        assert!(read("l\"https://:example.test/x\"").is_err());
        assert_eq!(
            read("d\"1/2/2020\"").unwrap(),
            Llsd::Date(15_779_232_000_000_000)
        );
    }

    #[test]
    fn the_text_and_decoded_binary_are_charged_before_they_are_built() {
        // The UTF-16 units of the whole input, two bytes each.
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - 11).unwrap();
        assert!(matches!(
            decode(b"i123456", &mut budget),
            Err(LlsdError::TooLarge)
        ));
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - 14).unwrap();
        assert_eq!(decode(b"i123456", &mut budget).unwrap().len(), 7);
        assert_eq!(budget.remaining(), 0);
        // Decoded base64 is counted from the text.
        assert_eq!(crate::dotnet::base64_decoded_len("QUJD RA=="), 4);
        assert_eq!(
            read("b64\"QUJDRA==\"").unwrap(),
            Llsd::Binary(b"ABCD".to_vec())
        );
    }

    /// A budget with only `left` bytes still free.
    fn budget_with(left: usize) -> Budget {
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - left).unwrap();
        budget
    }

    fn element_within(text: &str, budget: &mut Budget) -> Result<Llsd, LlsdError> {
        let mut r = Reader {
            units: text.encode_utf16().collect(),
            pos: 0,
        };
        element(&mut r, budget, 0)
    }

    /// The quoted text is charged as its UTF-16 units grow. The date and
    /// URI readers walk those units with no second copy; the URI's string
    /// is charged beside them before it is built, and the units are given
    /// back after.
    #[test]
    fn date_and_uri_text_is_charged_while_it_is_live() {
        let date = format!("d\"{}\"", "x".repeat(4096));
        assert!(matches!(
            element_within(&date, &mut budget_with(8191)),
            Err(LlsdError::TooLarge)
        ));
        assert!(matches!(
            element_within(&date, &mut budget_with(8192)),
            Err(LlsdError::Invalid(_))
        ));
        let mut budget = budget_with(64);
        assert_eq!(
            element_within("d\"2020-01-02\"", &mut budget).unwrap(),
            Llsd::Date(15_779_232_000_000_000)
        );
        assert_eq!(budget.remaining(), 64);

        let uri = format!("l\"http://x/{}\"", "b".repeat(4087));
        assert!(matches!(
            element_within(&uri, &mut budget_with(8192 + 4095)),
            Err(LlsdError::TooLarge)
        ));
        let mut budget = budget_with(8192 + 4096);
        assert!(matches!(
            element_within(&uri, &mut budget),
            Ok(Llsd::Uri(_))
        ));
        assert_eq!(budget.remaining(), 8192);
    }

    #[test]
    fn empty_input_and_a_short_header_are_undef() {
        assert_eq!(read("").unwrap(), Llsd::Undef);
        assert_eq!(read(" \n ").unwrap(), Llsd::Undef);
        assert_eq!(read("<? llsd/notation ?>").unwrap(), Llsd::Undef);
        assert_eq!(read("<short").unwrap(), Llsd::Undef);
        assert_eq!(read("<xxxxxxxxxxxxxxxxx>i5").unwrap(), Llsd::Integer(5));
    }

    #[test]
    fn booleans_take_a_whole_word_or_one_letter() {
        for (text, want) in [
            ("t", true),
            ("true", true),
            ("tx", true),
            ("TRUE", true),
            ("F", false),
            ("false", false),
            ("1", true),
            ("0", false),
        ] {
            assert_eq!(read(text).unwrap(), Llsd::Boolean(want), "{text}");
        }
        for text in ["tr", "tru", "fa", "FALS"] {
            assert!(read(text).is_err(), "{text}");
        }
    }

    #[test]
    fn integers_wrap_and_take_only_a_minus() {
        assert_eq!(read("i").unwrap(), Llsd::Integer(0));
        assert_eq!(read("i-").unwrap(), Llsd::Integer(0));
        assert_eq!(read("i+5").unwrap(), Llsd::Integer(0));
        assert_eq!(read("i99999999999").unwrap(), Llsd::Integer(1_215_752_191));
        assert_eq!(read("i-2147483648").unwrap(), Llsd::Integer(i32::MIN));
    }

    #[test]
    fn reals_follow_try_parse_double() {
        assert_eq!(read("r1e999").unwrap(), Llsd::Real(f64::INFINITY));
        assert_eq!(read("r.5").unwrap(), Llsd::Real(0.5));
        for text in ["r", "rNaN", "r1e", "r--1"] {
            assert!(read(text).is_err(), "{text}");
        }
    }

    #[test]
    fn strings_stop_at_nul_and_need_their_delimiter() {
        assert_eq!(read("'a\0b'").unwrap(), Llsd::String("a".into()));
        assert_eq!(
            read(r"'a\'b\nc\x41\q'").unwrap(),
            Llsd::String("a'b\ncAq".into())
        );
        assert!(read("'abc").is_err());
        assert!(read(r"'a\x4").is_err());
        assert!(read(r"'a\xzz'").is_err());
    }

    #[test]
    fn sized_strings_count_utf16_units() {
        assert_eq!(read("s(3)\"abc\"").unwrap(), Llsd::String("abc".into()));
        assert_eq!(
            read("s(2)\"\u{1f682}\"").unwrap(),
            Llsd::String("\u{1f682}".into())
        );
        assert_eq!(
            read("s(1)\"\u{1f682}\"").unwrap(),
            Llsd::String("\u{fffd}".into())
        );
        // Without brackets the character after the digits is taken as the
        // end of the length, and the next one as the opening quote.
        assert_eq!(read("s3\"abcd\"").unwrap(), Llsd::String("bcd".into()));
        assert!(read("s3\"abc\"").is_err());
        assert!(read("s(3)\"ab\"").is_err());
        assert!(read("s(99999999999)\"\"").is_err());
        assert!(read("s()\"\"").is_err());
    }

    #[test]
    fn binary_is_base64_only() {
        assert_eq!(read("b64\"AQID\"").unwrap(), Llsd::Binary(vec![1, 2, 3]));
        assert_eq!(read("b\"x\"").unwrap(), Llsd::Binary(Vec::new()));
        for text in ["b64\"AQI\"", "b16\"0102\"", "b(3)\"abc\"", "b", "b6"] {
            assert!(read(text).is_err(), "{text}");
        }
    }

    #[test]
    fn uuids_dates_and_uris() {
        assert_eq!(
            read("u97f4aeca88a142a1b385b97b18abb255    ")
                .unwrap()
                .as_uuid()
                .to_string(),
            "97f4aeca-88a1-42a1-b385-b97b18abb255"
        );
        assert!(read("ubogus").is_err());
        assert!(read("d\"bogus\"").is_err());
        assert!(read("d\"\"").is_err());
        assert_eq!(
            read("d\"2020-01-02T03:04:05Z\"").unwrap(),
            Llsd::Date(15_779_342_450_000_000)
        );
        assert_eq!(read("l\"a\\\"b\"").unwrap(), Llsd::Uri("a\"b".into()));
    }

    #[test]
    fn containers_drop_odd_separators() {
        let two = Llsd::Array(vec![Llsd::Integer(1), Llsd::Integer(2)]);
        assert_eq!(read("[i1;i2]").unwrap(), two);
        assert_eq!(read("[ i1 , i2 ]").unwrap(), two);
        assert_eq!(read("[i1,\0").unwrap(), Llsd::Array(vec![Llsd::Integer(1)]));
        for text in [
            "[i1 i2]", "[,]", "[i1,", "[i1", "{'a'i1}", "{i1:i2}", "{'a':i1",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
        let map = read("{'a':i1,\"b\":i2,s(1)\"a\":i3}").unwrap();
        let keys: Vec<&str> = map.as_map().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["a", "b"]);
        assert_eq!(map.get("a"), &Llsd::Integer(3));
    }

    #[test]
    fn byte_order_marks_pick_the_encoding() {
        assert_eq!(from_notation(b"\xef\xbb\xbfi5").unwrap(), Llsd::Integer(5));
        assert_eq!(
            from_notation(b"\xff\xfei\x005\x00").unwrap(),
            Llsd::Integer(5)
        );
        assert_eq!(
            from_notation(b"\xfe\xff\x00i\x005").unwrap(),
            Llsd::Integer(5)
        );
    }

    #[test]
    fn nesting_past_the_limit_is_refused() {
        let deep = "[".repeat(MAX_DEPTH + 1) + &"]".repeat(MAX_DEPTH + 1);
        assert!(read(&deep).is_err());
        let fine = "[".repeat(MAX_DEPTH) + &"]".repeat(MAX_DEPTH);
        assert!(read(&fine).is_ok());
    }

    /// The smallest free budget `ok` accepts, given it accepts `high`.
    fn least_budget(high: usize, ok: impl Fn(usize) -> bool) -> usize {
        assert!(ok(high));
        let (mut low, mut high) = (0, high);
        while low < high {
            let mid = low + (high - low) / 2;
            if ok(mid) { high = mid } else { low = mid + 1 }
        }
        low
    }

    /// An array's buffer is charged as it grows, and its first growth is
    /// to four slots: a one-element array needs three slots more than the
    /// one it fills.
    #[test]
    fn array_buffers_are_charged_as_they_grow() {
        let need = least_budget(1 << 16, |left| {
            element_within("[!]", &mut budget_with(left)).is_ok()
        });
        assert_eq!(need, 4 * VALUE_COST);
    }

    /// C# assigns `osdMap[key] = value` (`NotationLLSD.cs:426`), so a
    /// repeated key replaces the earlier value. The replaced value, the
    /// repeated key and its entry charge are given back once the new value
    /// is in, so six or fifty assignments fit the budget two need.
    #[test]
    fn repeated_map_keys_give_back_what_they_replace() {
        let doc = |n: usize| {
            let entry = format!("'k':'{}'", "s".repeat(256));
            format!("{{{}}}", vec![entry; n].join(","))
        };
        let read = |n: usize, left: usize| element_within(&doc(n), &mut budget_with(left));
        let need = least_budget(1 << 16, |left| read(2, left).is_ok());
        for n in [6, 50] {
            let got = read(n, need).unwrap();
            assert_eq!(got.as_map().map(|m| m.len()), Some(1));
            assert_eq!(got.get("k").as_str().len(), 256);
        }
        assert!(matches!(read(50, need - 1), Err(LlsdError::TooLarge)));
    }

    #[test]
    fn the_full_writer_is_the_header_and_the_body_and_nothing_else() {
        let value = crate::llsd_map! {"k" => Llsd::Array(vec![Llsd::Real(-0.0)])};
        let full = to_notation_full(&value);
        assert_eq!(full, "<? llsd/notation ?>{'k':[r-0]}");
        // The header is nineteen bytes and the body follows it at once, which
        // is what the pin's recorded sample shows.
        assert_eq!(
            full.len(),
            NOTATION_HEADER.len() + to_notation(&value).len()
        );
        // And the pair round trips: what the parser reads back is the value the
        // header-less writer would have produced for it.
        let body = &full[NOTATION_HEADER.len()..];
        assert_eq!(from_notation(body.as_bytes()).ok(), Some(value));
    }

    #[test]
    fn the_writer_matches_serialize_llsd_notation() {
        let value = crate::llsd_map! {
            "it's" => Llsd::Array(vec![Llsd::Boolean(true), Llsd::Undef, Llsd::Real(-0.0)]),
            "s" => "a'b\\c\nd",
            "u" => Llsd::Uri("x\"y".into()),
            "b" => Llsd::Binary(vec![0, 1, 0xff]),
        };
        assert_eq!(
            to_notation(&value),
            "{'it\\'s':[t,!,r-0],'s':'a\\'b\\\\c\nd','u':l\"x\"y\",'b':b64\"AAH/\"}"
        );
    }
}

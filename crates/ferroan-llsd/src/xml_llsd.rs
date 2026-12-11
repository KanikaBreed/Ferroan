// Copyright (c) 2006-2016, openmetaverse.co
// Copyright (c) OpenSimulator Contributors, http://opensimulator.org/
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
//   OpenMetaverse.StructuredData/LLSD/XmlLLSD.cs
//   OpenMetaverse.StructuredData/StructuredData.cs (OSD.AsString)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// with the XmlTextReader behaviour that code relies on checked against
// .NET 10 through the C# oracle. This file is a clean rewrite for the MIT
// relicense (Q405) and contains no Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! LLSD <-> XML (`application/llsd+xml`).
//!
//! [`from_xml`] reads the way `DeserializeLLSDXml` drives an `XmlTextReader`:
//! one node at a time, stopping one node after the value, so nothing later
//! in the input is looked at. The first element is skipped whatever its
//! name, and the value is the element after it. [`to_xml`] writes the bytes
//! `SerializeLLSDXmlToBytes` writes.

use std::borrow::Cow;

use base64::Engine as _;

use crate::dotnet::{DOTNET_NAN, base64_decoded_len, from_base64, parse_double, parse_uuid};
use crate::dotnet_uri::uri_accepts_within;
use crate::number::{format_date, format_real, parse_date_within, push_ascii_low};
use crate::xml::{Element, Node, XmlError};
use crate::xml_encoding::{Fail as EncodingFail, decode_document};
use crate::{Budget, Entries, Llsd, LlsdError, MAP_ENTRY_COST, VALUE_COST};

/// Deepest element nesting [`from_xml`] follows (`llsd.xml-depth`).
const MAX_DEPTH: usize = 256;
// The attribute count of one start tag, xmlns declarations included. The
// pin's reader has no cap: `XmlTextReader` walks a tag's attributes in
// linear time and `DeserializeLLSDXml` parses a 20,000-attribute document
// in 8.7 ms (probe: attrs-20000-distinct, .NET 10.0.15, NuGet
// UtopiaSkye.OpenMetaverse.StructuredData 1.2.9). This reader's duplicate
// check walks the stored attributes of the tag per attribute, so the scan
// grows as the square of the count while the input stays within the caps
// its callers hold: 1,000 distinct attributes on one tag took 5 ms, 20,000
// 1.5 s and 80,000 28.5 s on the debug build, and a 4.3 MB document (the
// CAPS body cap is 8 MiB) did not finish inside 90 s. A tag holding more
// than this is refused (docs/LIMITS.md, `llsd.xml-attrs`). An LLSD value
// element carries no attributes at all in the encoder's output; the only
// ones OpenMetaverse reads are `<binary encoding="base64">` and xmlns
// declarations.
const MAX_XML_ATTRS: usize = 256;
// The total xmlns declarations the open elements of one document carry
// together with the start tag being read (`llsd.xml-ns-decls`). Resolving
// a prefixed qualified name walks the declarations in scope once per name,
// so one tag's cost grows with the product of its attribute count and this
// total: the `llsd.xml-attrs` and `llsd.xml-depth` bounds keep each factor
// small but not the product. The unfixed reader took 3.4 s on a 1.15 MB
// debug-build document — a 250-level chain of arrays declaring 128 xmlns
// attributes per level, each level carrying 128 attributes prefixed with
// that level's last declaration — with the attribute bound already in
// place. The pin's reader keeps declarations natively and has no cap
// (`XmlTextReader`). A document whose open elements carry more than this
// many declarations is refused. The encoder writes no xmlns declarations,
// and no oracle LLSD or CAPS fixture carries one.
const MAX_NS_DECLS: usize = 64;

/// Why `DeserializeLLSDXml` would have caught an exception.
#[derive(Debug)]
enum Fail {
    /// A character XML does not allow, or bytes that are not UTF-8. The
    /// document reads as undef.
    Char,
    /// A `<binary>` value with another encoding or invalid base64. The
    /// document reads as undef.
    Binary,
    /// Not well-formed XML.
    Xml(XmlError),
    /// Well-formed, but not LLSD `ParseLLSDXmlElement` accepts.
    Llsd(&'static str),
    /// A `<uri>` that `new Uri(text, UriKind.RelativeOrAbsolute)` refuses.
    /// The document reads as undef.
    Uri,
    /// The parse would build more than its budget (`llsd.parsed-bytes`).
    TooLarge(LlsdError),
}

impl From<LlsdError> for Fail {
    fn from(e: LlsdError) -> Self {
        Fail::TooLarge(e)
    }
}

/// The node an `XmlTextReader` stands on. Names, and text with no entity
/// in it, borrow the decoded document; only expanded text is owned, and
/// that is charged to the budget as it grows.
#[derive(Debug, Clone, PartialEq)]
enum Tok<'a> {
    /// Before the first read, or at the end of the document.
    None,
    Declaration,
    /// Text of XML white space only, with no entity in it.
    Whitespace(&'a str),
    Text(Cow<'a, str>),
    CData(&'a str),
    Comment,
    Instruction,
    Start {
        local: &'a str,
        attrs: Vec<(&'a str, Cow<'a, str>)>,
        empty: bool,
    },
    End {
        local: &'a str,
    },
}

impl Tok<'_> {
    /// `XmlNodeType` Text, CDATA, Whitespace or SignificantWhitespace.
    fn text(&self) -> Option<&str> {
        match self {
            Tok::Text(t) => Some(t),
            Tok::Whitespace(t) | Tok::CData(t) => Some(t),
            _ => None,
        }
    }

    fn is_end(&self, name: &str) -> bool {
        matches!(self, Tok::End { local } if *local == name)
    }
}

/// An open element: its name as written, and how many namespace prefixes
/// were declared before it.
struct Open<'a> {
    name: &'a str,
    scope: usize,
}

/// A pull reader with the `XmlTextReader` rules LLSD documents meet:
/// Namespaces on, DTDs ignored, no line-end or attribute normalization, and
/// character references not range-checked.
struct Reader<'a> {
    src: &'a [u8],
    /// Where the XML declaration [`crate::xml_encoding`] read ends.
    declaration_end: Option<usize>,
    pos: usize,
    started: bool,
    root_seen: bool,
    open: Vec<Open<'a>>,
    prefixes: Vec<&'a str>,
    tok: Tok<'a>,
    /// What the parse may still build. The reader charges what it owns
    /// before it allocates, and the value readers charge what they keep.
    budget: Budget,
    /// What the buffers [`Reader::tok`] owns hold in charge, given back
    /// when the next node replaces it.
    tok_charge: usize,
}

fn is_white(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// XML 1.0 `Char`.
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

pub(crate) fn is_name_start(c: char) -> bool {
    matches!(c,
        ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{c0}'..='\u{d6}' | '\u{d8}'..='\u{f6}'
        | '\u{f8}'..='\u{2ff}' | '\u{370}'..='\u{37d}' | '\u{37f}'..='\u{1fff}'
        | '\u{200c}'..='\u{200d}' | '\u{2070}'..='\u{218f}' | '\u{2c00}'..='\u{2fef}'
        | '\u{3001}'..='\u{d7ff}' | '\u{f900}'..='\u{fdcf}' | '\u{fdf0}'..='\u{fffd}'
        | '\u{10000}'..='\u{effff}')
}

pub(crate) fn is_name_char(c: char) -> bool {
    is_name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{b7}' | '\u{300}'..='\u{36f}' | '\u{203f}'..='\u{2040}')
}

impl<'a> Reader<'a> {
    /// A reader over a document [`crate::xml_encoding::decode_document`]
    /// has already turned into UTF-8.
    fn new(src: &'a [u8], declaration_end: Option<usize>, budget: Budget) -> Self {
        Reader {
            src,
            declaration_end,
            pos: 0,
            started: false,
            root_seen: false,
            open: Vec::new(),
            prefixes: Vec::new(),
            tok: Tok::None,
            budget,
            tok_charge: 0,
        }
    }

    /// Stand on `tok`, whose owned buffers hold `charge`. The node before
    /// it is dropped and its charge given back.
    fn set_tok(&mut self, tok: Tok<'a>, charge: usize) {
        self.tok = tok;
        self.budget.release(self.tok_charge);
        self.tok_charge = charge;
    }

    /// The input from `start` to the cursor, which the reader has already
    /// checked character by character.
    fn slice_from(&self, start: usize) -> Result<&'a str, Fail> {
        let src: &'a [u8] = self.src;
        std::str::from_utf8(&src[start..self.pos]).map_err(|_| Fail::Char)
    }

    /// What the values read so far keep in charge: the budget used, less
    /// the reader's own buffers (the node it stands on and the namespace
    /// prefixes in scope), which it gives back or reuses itself.
    fn kept(&self) -> usize {
        let prefixes = self.prefixes.capacity().saturating_mul(size_of::<&str>());
        self.budget
            .used()
            .saturating_sub(self.tok_charge)
            .saturating_sub(prefixes)
    }

    /// Append `c` to `out`, charging the growth first.
    fn push_char(&mut self, out: &mut String, c: char) -> Result<(), Fail> {
        let mut buf = [0u8; 4];
        self.budget.push_str(out, c.encode_utf8(&mut buf))?;
        Ok(())
    }

    /// Append one UTF-16 unit to `out` as `String::from_utf16_lossy` reads
    /// the whole run: a high surrogate waits in `high` for its low half,
    /// and a half left alone becomes U+FFFD.
    fn push_unit(
        &mut self,
        out: &mut String,
        high: &mut Option<u16>,
        unit: u16,
    ) -> Result<(), Fail> {
        if let Some(h) = high.take() {
            if (0xdc00..0xe000).contains(&unit) {
                let code = 0x10000 + ((u32::from(h) - 0xd800) << 10) + (u32::from(unit) - 0xdc00);
                return self.push_char(out, char::from_u32(code).unwrap_or('\u{fffd}'));
            }
            self.push_char(out, '\u{fffd}')?;
        }
        match unit {
            0xd800..=0xdbff => *high = Some(unit),
            0xdc00..=0xdfff => self.push_char(out, '\u{fffd}')?,
            _ => self.push_char(out, char::from_u32(u32::from(unit)).unwrap_or('\u{fffd}'))?,
        }
        Ok(())
    }

    fn xml(&self, msg: &'static str) -> Fail {
        Fail::Xml(XmlError { pos: self.pos, msg })
    }

    fn starts(&self, text: &[u8]) -> bool {
        self.src[self.pos..].starts_with(text)
    }

    fn at_end(&self) -> bool {
        self.pos >= self.src.len()
    }

    /// The character at the cursor and its length in bytes, or `None` at
    /// the end. Bytes that are not UTF-8 fail as a bad character, as the
    /// throwing UTF-8 decoder `XmlTextReader` uses does.
    fn peek_char(&self) -> Result<Option<(char, usize)>, Fail> {
        let rest = &self.src[self.pos..];
        let Some(&first) = rest.first() else {
            return Ok(None);
        };
        if first < 0x80 {
            return Ok(Some((char::from(first), 1)));
        }
        let width = match first {
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => return Err(Fail::Char),
        };
        let bytes = rest.get(..width).ok_or(Fail::Char)?;
        let text = std::str::from_utf8(bytes).map_err(|_| Fail::Char)?;
        let c = text.chars().next().ok_or(Fail::Char)?;
        Ok(Some((c, width)))
    }

    /// Take one character XML allows.
    fn take_char(&mut self) -> Result<char, Fail> {
        let (c, width) = self
            .peek_char()?
            .ok_or_else(|| self.xml("unexpected end of file"))?;
        if !is_xml_char(c) {
            return Err(Fail::Char);
        }
        self.pos += width;
        Ok(c)
    }

    fn skip_white(&mut self) -> bool {
        let start = self.pos;
        while matches!(self.src.get(self.pos), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
        self.pos > start
    }

    /// An XML name, at most one `:` and not at either end.
    fn name(&mut self) -> Result<&'a str, Fail> {
        let start = self.pos;
        match self.peek_char()? {
            Some((c, width)) if is_name_start(c) => self.pos += width,
            _ => return Err(self.xml("expected a name")),
        }
        while let Some((c, width)) = self.peek_char()? {
            if !is_name_char(c) {
                break;
            }
            self.pos += width;
        }
        let out = self.slice_from(start)?;
        if out.matches(':').count() > 1 || out.starts_with(':') || out.ends_with(':') {
            return Err(self.xml("bad qualified name"));
        }
        Ok(out)
    }

    /// Text up to `<` (or the end of an attribute value at `quote`), with
    /// entities expanded. Returns the text and whether an entity was in it.
    ///
    /// Text with no entity is a slice of the input. With one, the text is
    /// built as `XmlTextReader` holds it, in UTF-16 terms, so two references
    /// to the halves of a surrogate pair make one character and a half left
    /// alone becomes U+FFFD, as it does when C# encodes the string as UTF-8.
    /// The built text is charged as it grows and holds its capacity in
    /// charge.
    fn chars_until(&mut self, quote: Option<u8>) -> Result<(Cow<'a, str>, bool), Fail> {
        let start = self.pos;
        let mut owned: Option<String> = None;
        let mut high: Option<u16> = None;
        loop {
            match self.src.get(self.pos) {
                None => break,
                Some(b'<') if quote.is_none() => break,
                Some(b'<') => return Err(self.xml("'<' in an attribute value")),
                Some(&b) if Some(b) == quote => break,
                Some(b'&') => {
                    let mut out = match owned.take() {
                        Some(out) => out,
                        None => {
                            let mut out = String::new();
                            let before = self.slice_from(start)?;
                            self.budget.push_str(&mut out, before)?;
                            out
                        }
                    };
                    let (units, count) = self.entity()?;
                    for &unit in &units[..count] {
                        self.push_unit(&mut out, &mut high, unit)?;
                    }
                    owned = Some(out);
                }
                Some(b']') if quote.is_none() && self.starts(b"]]>") => {
                    return Err(self.xml("']]>' in text"));
                }
                Some(_) => {
                    let c = self.take_char()?;
                    if let Some(out) = owned.as_mut() {
                        if high.take().is_some() {
                            self.push_char(out, '\u{fffd}')?;
                        }
                        self.push_char(out, c)?;
                    }
                }
            }
        }
        match owned {
            Some(mut out) => {
                if high.is_some() {
                    self.push_char(&mut out, '\u{fffd}')?;
                }
                Ok((Cow::Owned(out), true))
            }
            None => Ok((Cow::Borrowed(self.slice_from(start)?), false)),
        }
    }

    /// `&lt;` and the other four, or a character reference, as UTF-16
    /// units and how many there are. A named entity other than those is an
    /// error, because the DTD that could declare it is ignored.
    fn entity(&mut self) -> Result<([u16; 2], usize), Fail> {
        self.pos += 1;
        if self.starts(b"#") {
            self.pos += 1;
            return self.char_ref();
        }
        for (name, c) in [
            (&b"lt;"[..], b'<'),
            (b"gt;", b'>'),
            (b"amp;", b'&'),
            (b"quot;", b'"'),
            (b"apos;", b'\''),
        ] {
            if self.starts(name) {
                self.pos += name.len();
                return Ok(([u16::from(c), 0], 1));
            }
        }
        Err(self.xml("undeclared entity"))
    }

    /// `ParseNumericCharRefInline` with normalization off, as an
    /// `XmlTextReader` has it: any number of digits (leading zeroes too)
    /// up to `int.MaxValue`, then `;`. The value is not range-checked. Up
    /// to U+FFFF it is one UTF-16 unit, surrogates and NUL included; above
    /// that it is split into a pair by `XmlCharType.SplitSurrogateChar`,
    /// each half cut to 16 bits, which for a value past U+10FFFF is not a
    /// real pair.
    fn char_ref(&mut self) -> Result<([u16; 2], usize), Fail> {
        let radix = if self.starts(b"x") {
            self.pos += 1;
            16
        } else {
            10
        };
        let digits_start = self.pos;
        let mut value: i32 = 0;
        while let Some(&b) = self.src.get(self.pos) {
            let Some(digit) = char::from(b).to_digit(radix) else {
                break;
            };
            // C# adds a hex digit's value, but a decimal digit's character
            // code before it subtracts '0' (`val * 10 + chars[pos] - '0'`,
            // checked), so `&#2147483647;` already overflows.
            let step = if radix == 16 {
                digit as i32
            } else {
                i32::from(b)
            };
            value = value
                .checked_mul(radix as i32)
                .and_then(|v| v.checked_add(step))
                .ok_or_else(|| self.xml("character reference too large"))?;
            if radix == 10 {
                value -= i32::from(b'0');
            }
            self.pos += 1;
        }
        if self.pos == digits_start || !self.starts(b";") {
            return Err(self.xml("bad character reference"));
        }
        self.pos += 1;
        let value = value as u32;
        if value <= 0xffff {
            return Ok(([value as u16, 0], 1));
        }
        let v = value - 0x10000;
        let high = (0xd800 + v / 1024) as u16;
        let low = (0xdc00 + v % 1024) as u16;
        Ok(([high, low], 2))
    }

    /// Move past `end`, checking every character on the way, and return
    /// the text before it as a slice of the input.
    fn chars_past(&mut self, end: &[u8]) -> Result<&'a str, Fail> {
        let start = self.pos;
        loop {
            if self.starts(end) {
                let text = self.slice_from(start)?;
                self.pos += end.len();
                return Ok(text);
            }
            if self.at_end() {
                return Err(self.xml("unexpected end of file"));
            }
            self.take_char()?;
        }
    }

    /// `XmlTextReader.Read`: move to the next node.
    fn read(&mut self) -> Result<(), Fail> {
        if !self.started {
            self.started = true;
            // The byte-order mark and the declaration were read while the
            // document was decoded.
            if let Some(end) = self.declaration_end {
                self.pos = end;
                self.set_tok(Tok::Declaration, 0);
                return Ok(());
            }
        }
        loop {
            if self.at_end() {
                if !self.open.is_empty() {
                    return Err(self.xml("unexpected end of file inside an element"));
                }
                if !self.root_seen {
                    return Err(self.xml("root element is missing"));
                }
                self.set_tok(Tok::None, 0);
                return Ok(());
            }
            if self.src[self.pos] != b'<' {
                return self.text();
            }
            if self.starts(b"</") {
                return self.end_tag();
            }
            if self.starts(b"<!--") {
                self.pos += 4;
                self.comment()?;
                self.set_tok(Tok::Comment, 0);
                return Ok(());
            }
            if self.starts(b"<![CDATA[") {
                if self.open.is_empty() {
                    return Err(self.xml("CDATA outside the root element"));
                }
                self.pos += 9;
                let text = self.chars_past(b"]]>")?;
                self.set_tok(Tok::CData(text), 0);
                return Ok(());
            }
            if self.starts(b"<!DOCTYPE") {
                if self.root_seen {
                    return Err(self.xml("DOCTYPE after the root element"));
                }
                self.doctype()?;
                continue;
            }
            if self.starts(b"<?") {
                self.pos += 2;
                let target = self.name()?;
                if target.eq_ignore_ascii_case("xml") {
                    return Err(self.xml("XML declaration not at the start"));
                }
                if !self.starts(b"?>") && !self.skip_white() {
                    return Err(self.xml("bad processing instruction"));
                }
                self.chars_past(b"?>")?;
                self.set_tok(Tok::Instruction, 0);
                return Ok(());
            }
            if self.starts(b"<!") {
                return Err(self.xml("unexpected markup"));
            }
            return self.start_tag();
        }
    }

    fn comment(&mut self) -> Result<(), Fail> {
        loop {
            if self.starts(b"--") {
                if self.starts(b"-->") {
                    self.pos += 3;
                    return Ok(());
                }
                return Err(self.xml("'--' in a comment"));
            }
            if self.at_end() {
                return Err(self.xml("unterminated comment"));
            }
            self.take_char()?;
        }
    }

    /// Skipped with `DtdProcessing.Ignore`: no node is reported.
    fn doctype(&mut self) -> Result<(), Fail> {
        let mut depth = 0usize;
        let mut quote = None;
        while !self.at_end() {
            let b = self.src[self.pos];
            self.take_char()?;
            match (quote, b) {
                (Some(q), _) if b == q => quote = None,
                (Some(_), _) => {}
                (None, b'"' | b'\'') => quote = Some(b),
                (None, b'[') => depth += 1,
                (None, b']') => depth = depth.saturating_sub(1),
                (None, b'>') if depth == 0 => return Ok(()),
                _ => {}
            }
        }
        Err(self.xml("unterminated DOCTYPE"))
    }

    fn text(&mut self) -> Result<(), Fail> {
        if self.open.is_empty() {
            // Outside the root only white space may stand. A character XML
            // does not allow is reported before that; a NUL reads as the end
            // of the data, so the root is missing.
            let start = self.pos;
            loop {
                match self.peek_char()? {
                    None => break,
                    Some(('<', _)) => break,
                    Some(('\0', _)) => return Err(self.xml("root element is missing")),
                    Some((c, _)) if !is_xml_char(c) => return Err(Fail::Char),
                    Some((c, width)) if is_white(c) => self.pos += width,
                    Some(_) => return Err(self.xml("data at the root level")),
                }
            }
            let text = self.slice_from(start)?;
            self.set_tok(Tok::Whitespace(text), 0);
            return Ok(());
        }
        let (text, entity) = self.chars_until(None)?;
        let charge = match &text {
            Cow::Owned(t) => t.capacity(),
            Cow::Borrowed(_) => 0,
        };
        let tok = match text {
            Cow::Borrowed(t) if !entity && t.chars().all(is_white) => Tok::Whitespace(t),
            text => Tok::Text(text),
        };
        self.set_tok(tok, charge);
        Ok(())
    }

    fn start_tag(&mut self) -> Result<(), Fail> {
        if self.root_seen && self.open.is_empty() {
            return Err(self.xml("multiple root elements"));
        }
        if self.open.len() >= MAX_DEPTH {
            ferroan_diag::refuse(
                ferroan_diag::LLSD_XML_DEPTH,
                ferroan_diag::Kind::Hard,
                MAX_DEPTH as u64,
                self.open.len() as u64 + 1,
                "llsd.xml",
            );
            return Err(self.xml("elements nested too deeply"));
        }
        self.pos += 1;
        let name = self.name()?;
        let scope = self.prefixes.len();
        let mut attrs: Vec<(&'a str, Cow<'a, str>)> = Vec::new();
        // The attribute list and any expanded values, which the new node
        // owns.
        let mut charge = 0usize;
        let empty = loop {
            let spaced = self.skip_white();
            if self.starts(b"/>") {
                self.pos += 2;
                break true;
            }
            if self.starts(b">") {
                self.pos += 1;
                break false;
            }
            if self.at_end() {
                return Err(self.xml("unterminated start tag"));
            }
            if !spaced {
                return Err(self.xml("attributes must be separated by white space"));
            }
            // The duplicate check below walks the stored attributes of this
            // tag, so the count is refused before the next attribute is
            // read (docs/LIMITS.md, `llsd.xml-attrs`).
            if attrs.len() >= MAX_XML_ATTRS {
                ferroan_diag::refuse(
                    ferroan_diag::LLSD_XML_ATTRS,
                    ferroan_diag::Kind::Hard,
                    MAX_XML_ATTRS as u64,
                    (attrs.len() + 1) as u64,
                    "llsd.xml",
                );
                return Err(self.xml("too many attributes"));
            }
            let key = self.name()?;
            self.skip_white();
            if !self.starts(b"=") {
                return Err(self.xml("expected '=' after an attribute name"));
            }
            self.pos += 1;
            self.skip_white();
            let quote = match self.src.get(self.pos) {
                Some(&q @ (b'"' | b'\'')) => q,
                _ => return Err(self.xml("attribute value without quotes")),
            };
            self.pos += 1;
            let (value, _) = self.chars_until(Some(quote))?;
            if let Cow::Owned(v) = &value {
                charge = charge.saturating_add(v.capacity());
            }
            if self.at_end() {
                return Err(self.xml("unterminated attribute value"));
            }
            self.pos += 1;
            if attrs.iter().any(|(k, _)| *k == key) {
                return Err(self.xml("duplicate attribute"));
            }
            if let Some(prefix) = key.strip_prefix("xmlns:") {
                // Resolving a prefixed qualified name walks the
                // declarations in scope, so the count is refused before
                // the list grows (docs/LIMITS.md, `llsd.xml-ns-decls`).
                if self.prefixes.len() >= MAX_NS_DECLS {
                    ferroan_diag::refuse(
                        ferroan_diag::LLSD_XML_NS_DECLS,
                        ferroan_diag::Kind::Hard,
                        MAX_NS_DECLS as u64,
                        (self.prefixes.len() + 1) as u64,
                        "llsd.xml",
                    );
                    return Err(self.xml("too many namespace declarations"));
                }
                self.budget.reserve(&mut self.prefixes, 1)?;
                self.prefixes.push(prefix);
            }
            let grown = self.budget.reserve(&mut attrs, 1)?;
            charge = charge.saturating_add(grown);
            attrs.push((key, value));
        };
        for qualified in std::iter::once(name).chain(attrs.iter().map(|(k, _)| *k)) {
            if let Some((prefix, _)) = qualified.split_once(':')
                && prefix != "xml"
                && prefix != "xmlns"
                && !self.prefixes.contains(&prefix)
            {
                return Err(self.xml("undeclared namespace prefix"));
            }
        }
        let local = local_name(name);
        self.root_seen = true;
        if empty {
            self.prefixes.truncate(scope);
        } else {
            self.open.push(Open { name, scope });
        }
        self.set_tok(
            Tok::Start {
                local,
                attrs,
                empty,
            },
            charge,
        );
        Ok(())
    }

    fn end_tag(&mut self) -> Result<(), Fail> {
        self.pos += 2;
        let name = self.name()?;
        self.skip_white();
        if !self.starts(b">") {
            return Err(self.xml("expected '>' to close an end tag"));
        }
        self.pos += 1;
        let open = self
            .open
            .pop()
            .ok_or_else(|| self.xml("end tag without a start tag"))?;
        if open.name != name {
            return Err(self.xml("end tag does not match its start tag"));
        }
        self.prefixes.truncate(open.scope);
        self.set_tok(
            Tok::End {
                local: local_name(name),
            },
            0,
        );
        Ok(())
    }

    /// The reader's `SkipWhitespace`: past comments, white space and the
    /// XML declaration (not past processing instructions).
    fn skip_whitespace(&mut self) -> Result<(), Fail> {
        while matches!(
            self.tok,
            Tok::Comment | Tok::Whitespace(_) | Tok::Declaration
        ) {
            self.read()?;
        }
        Ok(())
    }

    /// `XmlReader.ReadString`: on an element, step into it (an empty one
    /// gives "" and stays put); then join text, CDATA and white space until
    /// some other node. The joined text holds its capacity in charge: text
    /// the node already owns moves over with its charge, and borrowed text
    /// is charged as it is copied.
    fn read_string(&mut self) -> Result<String, Fail> {
        if let Tok::Start { empty, .. } = self.tok {
            if empty {
                return Ok(String::new());
            }
            self.read()?;
            if matches!(self.tok, Tok::End { .. }) {
                return Ok(String::new());
            }
        }
        let mut out = String::new();
        loop {
            match &mut self.tok {
                Tok::Text(Cow::Owned(owned)) if out.capacity() == 0 => {
                    let owned = std::mem::take(owned);
                    self.tok_charge = self.tok_charge.saturating_sub(owned.capacity());
                    out = owned;
                }
                tok => match tok.text() {
                    Some(text) => self.budget.push_str(&mut out, text)?,
                    None => break,
                },
            }
            self.read()?;
        }
        Ok(out)
    }

    /// [`Reader::read_string`] for a value that does not keep the text:
    /// `f` reads it, and its charge is given back after.
    fn read_scalar<R>(
        &mut self,
        f: impl FnOnce(&str, &mut Budget) -> Result<R, Fail>,
    ) -> Result<R, Fail> {
        let text = self.read_string()?;
        let result = f(&text, &mut self.budget);
        let held = text.capacity();
        drop(text);
        self.budget.release(held);
        result
    }

    fn attr(&self, name: &str) -> Option<&str> {
        match &self.tok {
            Tok::Start { attrs, .. } => attrs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.as_ref()),
            _ => None,
        }
    }
}

fn local_name(qualified: &str) -> &str {
    qualified
        .split_once(':')
        .map_or(qualified, |(_, local)| local)
}

/// `Int32.TryParse` with the integer style: white space around, a sign,
/// decimal digits; anything else, or overflow, is 0.
fn parse_int(text: &str) -> i32 {
    text.trim_matches(|c: char| matches!(c, '\t'..='\r' | ' '))
        .parse()
        .unwrap_or(0)
}

/// `ParseLLSDXmlElement`.
fn element(r: &mut Reader<'_>) -> Result<Llsd, Fail> {
    r.skip_whitespace()?;
    let (kind, empty) = match &r.tok {
        Tok::Start { local, empty, .. } => (*local, *empty),
        _ => return Err(Fail::Llsd("expected an element")),
    };
    if empty && kind != "map" && kind != "array" && is_value_name(kind) {
        let value = empty_value(kind);
        r.read()?;
        return Ok(value);
    }
    let value = match kind {
        "undef" => {
            r.read()?;
            r.skip_whitespace()?;
            Llsd::Undef
        }
        "boolean" => {
            r.read()?;
            r.read_scalar(|text, _| {
                let text = text.trim();
                Ok(Llsd::Boolean(text == "true" || text == "1"))
            })?
        }
        "integer" => {
            r.read()?;
            r.read_scalar(|text, _| Ok(Llsd::Integer(parse_int(text.trim()))))?
        }
        "real" => {
            r.read()?;
            r.read_scalar(|text, budget| {
                let text = text.trim();
                // Lower case takes at most one and a half times the bytes.
                let lower_bytes = text.len().saturating_mul(2);
                budget.charge(lower_bytes)?;
                let text = text.to_lowercase();
                let value = if text == "nan" {
                    DOTNET_NAN
                } else {
                    parse_double(&text).unwrap_or(0.0)
                };
                budget.release(lower_bytes);
                Ok(Llsd::Real(value))
            })?
        }
        "uuid" => {
            r.read()?;
            r.read_scalar(|text, budget| {
                let uuid = budget.with_utf16_units(text, parse_uuid)?;
                Ok(Llsd::Uuid(uuid.unwrap_or_default()))
            })?
        }
        "date" => {
            r.read()?;
            r.read_scalar(|text, budget| {
                Ok(Llsd::Date(
                    parse_date_within(text.trim(), budget)?.unwrap_or(0),
                ))
            })?
        }
        "string" => {
            r.read()?;
            // The text was charged as it was read, and the value keeps it.
            Llsd::String(r.read_string()?)
        }
        "binary" => {
            if r.attr("encoding").is_some_and(|e| e != "base64") {
                return Err(Fail::Binary);
            }
            r.read()?;
            r.read_scalar(|text, budget| {
                let text = text.trim();
                budget.charge(base64_decoded_len(text))?;
                Ok(Llsd::Binary(from_base64(text).ok_or(Fail::Binary)?))
            })?
        }
        "uri" => {
            r.read()?;
            let text = r.read_string()?;
            if !uri_accepts_within(&text, &mut r.budget)? {
                return Err(Fail::Uri);
            }
            Llsd::Uri(text)
        }
        "map" => return map(r),
        "array" => return array(r),
        _ => {
            // C# steps past the element before it finds no end tag there.
            r.read()?;
            return Err(Fail::Llsd("unknown LLSD element"));
        }
    };
    if !r.tok.is_end(kind) {
        return Err(Fail::Llsd("expected the element's end tag"));
    }
    r.read()?;
    Ok(value)
}

fn is_value_name(kind: &str) -> bool {
    matches!(
        kind,
        "undef"
            | "boolean"
            | "integer"
            | "real"
            | "uuid"
            | "date"
            | "string"
            | "binary"
            | "uri"
            | "map"
            | "array"
    )
}

/// What a self-closing value element reads as. A self-closing `<binary/>`
/// is empty before its encoding attribute is looked at.
fn empty_value(kind: &str) -> Llsd {
    match kind {
        "boolean" => Llsd::Boolean(false),
        "integer" => Llsd::Integer(0),
        "real" => Llsd::Real(0.0),
        "uuid" => Llsd::Uuid(uuid::Uuid::nil()),
        "date" => Llsd::Date(0),
        "string" => Llsd::String(String::new()),
        "binary" => Llsd::Binary(Vec::new()),
        "uri" => Llsd::Uri(String::new()),
        "map" => Llsd::new_map(),
        "array" => Llsd::new_array(),
        _ => Llsd::Undef,
    }
}

/// `ParseLLSDXmlMap`: `<key>` and a value, repeated, up to `</map>`.
fn map(r: &mut Reader<'_>) -> Result<Llsd, Fail> {
    let empty = matches!(r.tok, Tok::Start { empty: true, .. });
    r.read()?;
    if empty {
        return Ok(Llsd::new_map());
    }
    let mut entries = Entries::new();
    loop {
        r.skip_whitespace()?;
        if r.tok.is_end("map") {
            r.read()?;
            return Ok(Llsd::Map(entries.finish(&mut r.budget)));
        }
        if !matches!(&r.tok, Tok::Start { local, .. } if *local == "key") {
            return Err(Fail::Llsd("expected <key>"));
        }
        // The key text is charged as it is read.
        let before = r.kept();
        let key = r.read_string()?;
        let key_kept = r.kept().saturating_sub(before);
        if !r.tok.is_end("key") {
            return Err(Fail::Llsd("expected </key>"));
        }
        r.read()?;
        r.budget.charge(MAP_ENTRY_COST)?;
        let before = r.kept();
        let value = element(r)?;
        let value_kept = r.kept().saturating_sub(before);
        entries.insert(&mut r.budget, key, key_kept, value, value_kept)?;
    }
}

/// `ParseLLSDXmlArray`: values up to `</array>`.
fn array(r: &mut Reader<'_>) -> Result<Llsd, Fail> {
    let mut items = Vec::new();
    let empty = matches!(r.tok, Tok::Start { empty: true, .. });
    r.read()?;
    if empty {
        return Ok(Llsd::Array(items));
    }
    loop {
        r.skip_whitespace()?;
        if r.tok.is_end("array") {
            r.read()?;
            return Ok(Llsd::Array(items));
        }
        // The slot's share of the buffer's growth is charged before it grows.
        r.budget.reserve(&mut items, 1)?;
        items.push(element(r)?);
    }
}

/// Parse an `<llsd>` XML document.
///
/// A NUL, or any other XML 1.0 forbidden control byte, makes
/// `XmlTextReader` throw. `DeserializeLLSDXml` catches that and returns
/// undef. Infinity is written as the single byte 0x1E, which is one of
/// those bytes, so it comes back as undef too.
/// Invalid binary values likewise invalidate the entire document, including
/// when nested in an array or map. Other existing structural errors remain
/// errors in this API; the C# public decoder catches all parsing exceptions.
///
/// Only what C# reads is checked: the first element (its name is not
/// checked), the value, and the one node after the value. A document whose
/// first element holds no value is undef. A root named after an LLSD value
/// (`<map>`, `<integer>` …) is read as that value, not as a wrapper.
pub fn from_xml(src: &[u8]) -> Result<Llsd, LlsdError> {
    from_xml_within(src, Budget::for_input(src.len()))
}

/// [`from_xml`] with the budget given.
fn from_xml_within(src: &[u8], mut budget: Budget) -> Result<Llsd, LlsdError> {
    let decoded = match decode_document(src, &mut budget) {
        Ok(decoded) => decoded,
        Err(EncodingFail::Encoding) => return Ok(Llsd::Undef),
        Err(EncodingFail::Xml(msg, pos)) => return Err(LlsdError::Xml(XmlError { pos, msg })),
        Err(EncodingFail::TooLarge(e)) => return Err(e),
    };
    let mut r = Reader::new(&decoded.text, decoded.declaration_end, budget);
    let result = (|| {
        r.budget.charge(VALUE_COST)?;
        r.read()?;
        r.skip_whitespace()?;
        if matches!(&r.tok, Tok::Start { local, .. } if is_value_name(local)) {
            // A bare value with no wrapper, which Ferroan's callers parse
            // (event-queue elements, stored fragments). C# would read this
            // root as the wrapper too.
            return element(&mut r);
        }
        r.read()?;
        r.skip_whitespace()?;
        if matches!(r.tok, Tok::None | Tok::End { .. }) {
            // The first element closed with no value in it.
            return Ok(Llsd::Undef);
        }
        element(&mut r)
    })();
    match result {
        Ok(value) => Ok(value),
        Err(Fail::Char | Fail::Binary | Fail::Uri) => Ok(Llsd::Undef),
        Err(Fail::TooLarge(e)) => Err(e),
        Err(Fail::Llsd(why)) => Err(LlsdError::Invalid(why)),
        Err(Fail::Xml(e)) => Err(LlsdError::Xml(e)),
    }
}

/// Convert a parsed XML value element (e.g. `<map>`) into LLSD.
///
/// The same rules as [`from_xml`] on a tree [`crate::xml::parse`] built, so
/// comments are already gone from it. Names are matched without any
/// namespace prefix. A `<binary>` or `<uri>` OpenMetaverse would refuse is
/// an error.
///
/// An `<llsd>` element is read as the document wrapper `from_xml` skips:
/// its first child element is the value, white space before it is
/// ignored, and nothing after it is read. With no child element it is
/// undef; other text before the value is an error, as C# reports.
pub fn from_xml_element(el: &Element) -> Result<Llsd, LlsdError> {
    let mut budget = Budget::for_tree();
    if local_name(&el.name) != "llsd" {
        return tree_value(el, 0, &mut budget);
    }
    for node in &el.children {
        match node {
            Node::Text(t) if t.chars().all(is_white) => {}
            Node::Text(_) => return Err(LlsdError::Invalid("expected an element")),
            Node::Element(child) => return tree_value(child, 1, &mut budget),
        }
    }
    Ok(Llsd::Undef)
}

/// The text of a scalar element, its text children joined: charged before
/// it is built, and holding its capacity in charge.
fn tree_text(el: &Element, budget: &mut Budget) -> Result<String, LlsdError> {
    if el.elements().next().is_some() {
        return Err(LlsdError::Invalid("element inside an LLSD scalar"));
    }
    let texts = || {
        el.children.iter().filter_map(|node| match node {
            Node::Text(t) => Some(t.as_str()),
            Node::Element(_) => None,
        })
    };
    let len = texts().fold(0usize, |n, t| n.saturating_add(t.len()));
    budget.charge(len)?;
    let mut out = String::with_capacity(len);
    texts().for_each(|t| out.push_str(t));
    Ok(out)
}

/// [`tree_text`] for a value that does not keep the text: `f` reads it,
/// and its charge is given back after.
fn tree_scalar<R>(
    el: &Element,
    budget: &mut Budget,
    f: impl FnOnce(&str, &mut Budget) -> Result<R, LlsdError>,
) -> Result<R, LlsdError> {
    let text = tree_text(el, budget)?;
    let result = f(&text, budget);
    let held = text.capacity();
    drop(text);
    budget.release(held);
    result
}

/// One value of a built tree, charging what it builds (the text copies,
/// the UTF-16 copies the date, URI and UUID readers walk, and the value
/// itself) to `budget` before it is allocated, as [`from_xml`] does.
fn tree_value(el: &Element, depth: usize, budget: &mut Budget) -> Result<Llsd, LlsdError> {
    if depth > MAX_DEPTH {
        return Err(LlsdError::Invalid("LLSD XML nested too deeply"));
    }
    let kind = local_name(&el.name);
    if el.self_closing && is_value_name(kind) {
        return Ok(empty_value(kind));
    }
    Ok(match kind {
        "undef" => {
            if el.elements().next().is_some() {
                return Err(LlsdError::Invalid("element inside an LLSD scalar"));
            }
            let white = el.children.iter().all(|node| match node {
                Node::Text(t) => t.chars().all(is_white),
                Node::Element(_) => true,
            });
            if !white {
                return Err(LlsdError::Invalid("text inside <undef>"));
            }
            Llsd::Undef
        }
        "boolean" => tree_scalar(el, budget, |t, _| {
            let t = t.trim();
            Ok(Llsd::Boolean(t == "true" || t == "1"))
        })?,
        "integer" => tree_scalar(el, budget, |t, _| Ok(Llsd::Integer(parse_int(t.trim()))))?,
        "real" => tree_scalar(el, budget, |t, budget| {
            let t = t.trim();
            // Lower case takes at most one and a half times the bytes.
            let lower_bytes = t.len().saturating_mul(2);
            budget.charge(lower_bytes)?;
            let t = t.to_lowercase();
            let value = if t == "nan" {
                DOTNET_NAN
            } else {
                parse_double(&t).unwrap_or(0.0)
            };
            budget.release(lower_bytes);
            Ok(Llsd::Real(value))
        })?,
        "uuid" => tree_scalar(el, budget, |t, budget| {
            let uuid = budget.with_utf16_units(t, parse_uuid)?;
            Ok(Llsd::Uuid(uuid.unwrap_or_default()))
        })?,
        "date" => tree_scalar(el, budget, |t, budget| {
            Ok(Llsd::Date(
                parse_date_within(t.trim(), budget)?.unwrap_or(0),
            ))
        })?,
        // The text was charged as it was built, and the value keeps it.
        "string" => Llsd::String(tree_text(el, budget)?),
        "uri" => {
            let t = tree_text(el, budget)?;
            if !uri_accepts_within(&t, budget)? {
                return Err(LlsdError::Invalid("URI that new Uri refuses"));
            }
            Llsd::Uri(t)
        }
        "binary" => {
            if el.attr("encoding").is_some_and(|e| e != "base64") {
                return Err(LlsdError::InvalidBinary("unsupported encoding"));
            }
            tree_scalar(el, budget, |t, budget| {
                let t = t.trim();
                budget.charge(base64_decoded_len(t))?;
                Ok(Llsd::Binary(
                    from_base64(t).ok_or(LlsdError::InvalidBinary("invalid base64"))?,
                ))
            })?
        }
        "array" => {
            // The children are already in memory, so the array is
            // allocated once at their count, and charged for that.
            let count = el.elements().count();
            budget.charge_values(count)?;
            let mut items = Vec::with_capacity(count);
            for node in &el.children {
                match node {
                    Node::Element(child) => {
                        items.push(tree_value(child, depth + 1, budget)?);
                    }
                    Node::Text(t) if t.chars().all(is_white) => {}
                    Node::Text(_) => return Err(LlsdError::Invalid("text inside <array>")),
                }
            }
            Llsd::Array(items)
        }
        "map" => {
            let mut entries = Entries::new();
            let mut key: Option<(String, usize)> = None;
            for node in &el.children {
                match node {
                    Node::Text(t) if t.chars().all(is_white) => {}
                    Node::Text(_) => return Err(LlsdError::Invalid("text inside <map>")),
                    Node::Element(child) => match key.take() {
                        None => {
                            if local_name(&child.name) != "key" || child.self_closing {
                                return Err(LlsdError::Invalid("expected <key>"));
                            }
                            if child.elements().next().is_some() {
                                return Err(LlsdError::Invalid("expected </key>"));
                            }
                            // The key text is charged as it is built.
                            let before = budget.used();
                            let text = tree_text(child, budget)?;
                            key = Some((text, budget.used().saturating_sub(before)));
                        }
                        Some((k, key_kept)) => {
                            budget.charge(MAP_ENTRY_COST)?;
                            let before = budget.used();
                            let value = tree_value(child, depth + 1, budget)?;
                            let value_kept = budget.used().saturating_sub(before);
                            entries.insert(budget, k, key_kept, value, value_kept)?;
                        }
                    },
                }
            }
            if key.is_some() {
                return Err(LlsdError::Invalid("map key without a value"));
            }
            Llsd::Map(entries.finish(budget))
        }
        _ => return Err(LlsdError::Invalid("unknown LLSD element")),
    })
}

/// Which of OpenMetaverse's LLSD XML entry points a writer mirrors.
///
/// All three agree on everything but the XML declaration, the binary encoding
/// attribute and the spacing of the one element LLSD writes empty. Measured at
/// libopenmetaverse `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`
/// (`UtopiaSkye.OpenMetaverse` 1.2.9) over undef, boolean, integer, real,
/// string, UUID, binary, URI, an empty array, an empty map and a nested array:
/// [`Form::XmlString`] is the only form that writes `<undef />`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    /// `SerializeLLSDXmlToBytes(value, false)`.
    Bytes,
    /// `SerializeLLSDXmlString(value)`: an empty element is `<undef />`.
    XmlString,
    /// `SerializeLLSDXmlToBytes(value, true)`.
    Formal,
}

/// OpenMetaverse's byte encoder (`SerializeLLSDXmlElement` on `osUTF8`).
///
/// Empty maps and arrays are `<map></map>` and `<array></array>`. Undef is
/// `<undef/>`, except in [`Form::XmlString`], where it is `<undef />`.
/// Informal binary has no encoding attribute. Real text is the low 8 bits of
/// each character, so U+221E becomes the byte 0x1E. Map keys are not escaped.
fn write(v: &Llsd, form: Form, out: &mut String) {
    match v {
        Llsd::Undef => out.push_str(if form == Form::XmlString {
            "<undef />"
        } else {
            "<undef/>"
        }),
        Llsd::Boolean(b) => out.push_str(if *b {
            "<boolean>1</boolean>"
        } else {
            "<boolean>0</boolean>"
        }),
        Llsd::Integer(n) => {
            out.push_str("<integer>");
            out.push_str(&n.to_string());
            out.push_str("</integer>");
        }
        Llsd::Real(x) => {
            out.push_str("<real>");
            push_ascii_low(&format_real(*x), out);
            out.push_str("</real>");
        }
        Llsd::String(text) => {
            out.push_str("<string>");
            crate::xml::escape(text, out);
            out.push_str("</string>");
        }
        Llsd::Uuid(u) => {
            out.push_str("<uuid>");
            out.push_str(&u.to_string());
            out.push_str("</uuid>");
        }
        Llsd::Date(ticks) => {
            out.push_str("<date>");
            push_ascii_low(&format_date(*ticks), out);
            out.push_str("</date>");
        }
        Llsd::Uri(text) => {
            out.push_str("<uri>");
            crate::xml::escape(text, out);
            out.push_str("</uri>");
        }
        Llsd::Binary(bytes) => {
            out.push_str(if form == Form::Formal {
                "<binary encoding=\"base64\">"
            } else {
                "<binary>"
            });
            out.push_str(&base64::engine::general_purpose::STANDARD.encode(bytes));
            out.push_str("</binary>");
        }
        Llsd::Map(entries) => {
            out.push_str("<map>");
            for (key, value) in entries {
                out.push_str("<key>");
                out.push_str(key);
                out.push_str("</key>");
                write(value, form, out);
            }
            out.push_str("</map>");
        }
        Llsd::Array(items) => {
            out.push_str("<array>");
            for item in items {
                write(item, form, out);
            }
            out.push_str("</array>");
        }
    }
}

/// Informal LLSD XML: `<llsd>` and the value, with no XML declaration.
/// This is `SerializeLLSDXmlToBytes(value, false)`.
pub fn to_xml_string(v: &Llsd) -> String {
    let mut out = String::from("<llsd>");
    write(v, Form::Bytes, &mut out);
    out.push_str("</llsd>");
    out
}

/// [`to_xml_string`] as bytes.
pub fn to_xml(v: &Llsd) -> Vec<u8> {
    to_xml_string(v).into_bytes()
}

/// `OSDParser.SerializeLLSDXmlString(value)`: the document [`to_xml`] writes,
/// except that an empty element is `<undef />`.
///
/// The pin's modules do not agree on which of the two entry points to use — at
/// Pin10 `Source/**/*.cs` holds twelve files calling `SerializeLLSDXmlString`
/// and four calling `SerializeLLSDXmlToBytes` — and `MoapModule` writes its
/// media reply through the first (`MoapModule.cs` 335). A reply that has to
/// compare byte for byte with that module's uses this; [`to_xml`] does not.
///
/// Rewriting [`to_xml`]'s output is not equivalent: map keys are written
/// unescaped, so a key holding the literal token would be rewritten along with
/// the empty elements.
pub fn to_xml_spaced(v: &Llsd) -> Vec<u8> {
    let mut out = String::from("<llsd>");
    write(v, Form::XmlString, &mut out);
    out.push_str("</llsd>");
    out.into_bytes()
}

/// `SerializeLLSDXmlToBytes(value, true)`.
pub fn to_xml_formal(v: &Llsd) -> Vec<u8> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><llsd>");
    write(v, Form::Formal, &mut out);
    out.push_str("</llsd>");
    out.into_bytes()
}

/// The viewer's serialized-XML envelope: `<? LLSD/XML ?>`, a newline, the
/// informal document and a newline. Inventory buckets in group notices use
/// this envelope; HTTP capabilities use `to_xml` instead. The transmitted
/// bytes exclude a NUL.
pub fn to_serialized_xml(v: &Llsd) -> Vec<u8> {
    let mut out = b"<? LLSD/XML ?>\n".to_vec();
    out.extend_from_slice(to_xml_string(v).as_bytes());
    out.push(b'\n');
    out
}

/// The indented form people read and keep in files: an XML declaration,
/// then one element per line, four spaces per level below `<llsd>`. A map's
/// keys stand at the map's own level and its values one level in. Empty
/// strings and the nil UUID are written `<string />` and `<uuid />`; empty
/// maps, arrays, binaries and URIs as a start and end tag.
pub fn to_pretty_xml_string(v: &Llsd) -> String {
    let mut out = String::from("<?xml version=\"1.0\" ?>\n<llsd>\n");
    pretty(v, 1, &mut out);
    out.push_str("</llsd>\n");
    out
}

fn indent(level: usize, out: &mut String) {
    out.extend(std::iter::repeat_n(' ', 4 * level));
}

fn pretty(v: &Llsd, level: usize, out: &mut String) {
    indent(level, out);
    match v {
        Llsd::String(text) if text.is_empty() => out.push_str("<string />"),
        Llsd::Uuid(u) if u.is_nil() => out.push_str("<uuid />"),
        Llsd::Map(entries) if !entries.is_empty() => {
            out.push_str("<map>\n");
            for (key, value) in entries {
                indent(level, out);
                out.push_str("<key>");
                crate::xml::escape(key, out);
                out.push_str("</key>\n");
                pretty(value, level + 1, out);
            }
            indent(level, out);
            out.push_str("</map>");
        }
        Llsd::Array(items) if !items.is_empty() => {
            out.push_str("<array>\n");
            for item in items {
                pretty(item, level + 1, out);
            }
            indent(level, out);
            out.push_str("</array>");
        }
        _ => write(v, Form::Bytes, out),
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Llsd, LlsdError> {
        from_xml(text.as_bytes())
    }

    fn value(inner: &str) -> Llsd {
        read(&format!("<llsd>{inner}</llsd>")).unwrap()
    }

    /// Results of `DeserializeLLSDXml` from OpenMetaverse a3596616 on .NET
    /// 10.0.14 (TZ=UTC, en-US), read with the scratch C# probe.
    #[test]
    fn utf16_and_utf32_documents_are_decoded() {
        let doc = "<llsd><integer>42</integer></llsd>";
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(doc.encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(from_xml(&utf16).unwrap(), Llsd::Integer(42));
        let mut utf32 = vec![0xff, 0xfe, 0, 0];
        utf32.extend(doc.chars().flat_map(|c| u32::from(c).to_le_bytes()));
        assert_eq!(from_xml(&utf32).unwrap(), Llsd::Integer(42));
        // `<` in UTF-16 with no byte-order mark, and a declared Latin-1.
        let bare: Vec<u8> = doc.encode_utf16().flat_map(u16::to_be_bytes).collect();
        assert_eq!(from_xml(&bare).unwrap(), Llsd::Integer(42));
        let latin =
            b"<?xml version=\"1.0\" encoding=\"iso-8859-1\"?><llsd><string>caf\xe9</string></llsd>";
        assert_eq!(from_xml(latin).unwrap(), Llsd::String("café".into()));
        // An encoding .NET does not know, and UTF-16 with no mark, throw.
        for name in ["windows-1252", "utf-16"] {
            let doc = format!(
                "<?xml version=\"1.0\" encoding=\"{name}\"?><llsd><integer>1</integer></llsd>"
            );
            assert_eq!(read(&doc).unwrap(), Llsd::Undef, "{name}");
        }
    }

    #[test]
    fn character_references_take_leading_zeroes_and_any_value() {
        assert_eq!(
            value("<string>&#000000000000000065;</string>"),
            Llsd::String("A".into())
        );
        assert_eq!(
            value("<string>&#x0000000000000041;</string>"),
            Llsd::String("A".into())
        );
        assert_eq!(
            value("<string>&#xD83D;&#xDE00;</string>"),
            Llsd::String("😀".into())
        );
        assert_eq!(
            value("<string>&#xD800;</string>"),
            Llsd::String("\u{fffd}".into())
        );
        assert_eq!(
            value("<string>&#x1F600;</string>"),
            Llsd::String("😀".into())
        );
        // Past U+10FFFF the halves are cut to 16 bits: 0x7FFFFFFF gives
        // U+D7BF and a lone low surrogate.
        assert_eq!(
            value("<string>&#x7FFFFFFF;</string>"),
            Llsd::String("\u{d7bf}\u{fffd}".into())
        );
        assert!(read("<llsd><string>&#2147483648;</string></llsd>").is_err());
        // The decimal digit's character code is added before '0' is taken
        // off, so this overflows in C# where the hex form does not.
        assert!(read("<llsd><string>&#2147483647;</string></llsd>").is_err());
        assert_eq!(
            value("<string>&#2147483599;</string>"),
            value("<string>&#x7FFFFFCF;</string>")
        );
        assert!(read("<llsd><string>&#X41;</string></llsd>").is_err());
    }

    #[test]
    fn dates_and_uris_follow_try_parse_and_new_uri() {
        assert_eq!(
            value("<date>1/2/2020</date>"),
            Llsd::Date(15_779_232_000_000_000)
        );
        assert_eq!(
            value("<date>2024-05-06T12:34:56.123456789012345678901234567890123Z</date>"),
            Llsd::Date(17_149_988_961_234_568)
        );
        assert_eq!(
            value("<uri>http://example.test/x</uri>"),
            Llsd::Uri("http://example.test/x".into())
        );
        assert_eq!(value("<uri>https://:example.test/x</uri>"), Llsd::Undef);
        assert_eq!(
            value("<array><string>a</string><uri>https://:example.test/x</uri></array>"),
            Llsd::Undef
        );
    }

    #[test]
    fn containers_and_text_are_charged_before_they_are_kept() {
        let doc = b"<llsd><array><integer>1</integer><integer>2</integer><integer>3</integer></array></llsd>";
        // The array's buffer is charged as it grows, and its first growth
        // is to four slots: room for the root and three slots is not
        // enough.
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - 4 * VALUE_COST).unwrap();
        assert!(matches!(
            from_xml_within(doc, budget),
            Err(LlsdError::TooLarge)
        ));
        // Each integer's text ("1") is charged while it is read and given
        // back after, so the values need one byte beside the slots.
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - 5 * VALUE_COST).unwrap();
        assert!(matches!(
            from_xml_within(doc, budget),
            Err(LlsdError::TooLarge)
        ));
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - 5 * VALUE_COST - 1).unwrap();
        assert!(from_xml_within(doc, budget).is_ok());
        // A map entry costs its key besides the entry.
        let doc = b"<llsd><map><key>k</key><integer>1</integer></map></llsd>";
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - VALUE_COST - MAP_ENTRY_COST).unwrap();
        assert!(matches!(
            from_xml_within(doc, budget),
            Err(LlsdError::TooLarge)
        ));
        // Decoded UTF-16 text is charged before it is built.
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(
            "<llsd><integer>1</integer></llsd>"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - 10).unwrap();
        assert!(matches!(
            from_xml_within(&utf16, budget),
            Err(LlsdError::TooLarge)
        ));
    }

    /// A budget with only `left` bytes still free.
    fn budget_with(left: usize) -> Budget {
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - left).unwrap();
        budget
    }

    #[test]
    fn a_declared_utf8_document_is_read_in_place() {
        // 55 bytes. Nothing is copied, and what reading the declaration
        // took is given back once it is read.
        let doc = b"<?xml version=\"1.0\"?><llsd><integer>42</integer></llsd>";
        assert_eq!(doc.len(), 55);
        let mut budget = budget_with(4096);
        let decoded = decode_document(doc, &mut budget).unwrap();
        assert!(matches!(decoded.text, std::borrow::Cow::Borrowed(_)));
        assert_eq!(decoded.text.len(), 55);
        assert_eq!(budget.remaining(), 4096);
        assert_eq!(
            from_xml_within(doc, budget_with(1024)).unwrap(),
            Llsd::Integer(42)
        );
        // A declaration that changes the bytes (UTF-16 naming UTF-8) is
        // copied, and the copy is charged before it is built.
        let mut utf16 = vec![0xff, 0xfe];
        utf16.extend(
            "<?xml version=\"1.0\" encoding=\"utf-8\"?><a/>"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        assert!(matches!(
            from_xml_within(&utf16, budget_with(100)),
            Err(LlsdError::TooLarge)
        ));
    }

    #[test]
    fn a_long_declaration_is_charged_as_it_is_read() {
        let mut doc = b"<?xml version=\"1.0".to_vec();
        doc.extend(std::iter::repeat_n(b'0', 4096));
        doc.extend_from_slice(b"\"?><llsd><integer>1</integer></llsd>");
        assert!(matches!(
            from_xml_within(&doc, budget_with(1024)),
            Err(LlsdError::TooLarge)
        ));
        assert_eq!(from_xml(&doc).unwrap(), Llsd::Integer(1));
    }

    #[test]
    fn date_uuid_and_uri_copies_are_charged() {
        let uri = format!("<llsd><uri>http://x/{}</uri></llsd>", "b".repeat(4096));
        // The URI text (4105 bytes) fits; its UTF-16 copy beside it does not.
        assert!(matches!(
            from_xml_within(uri.as_bytes(), budget_with(VALUE_COST + 8192)),
            Err(LlsdError::TooLarge)
        ));
        assert!(matches!(
            from_xml_within(uri.as_bytes(), budget_with(VALUE_COST + 4105 + 8210)),
            Ok(Llsd::Uri(_))
        ));
        for kind in ["date", "uuid"] {
            let doc = format!("<llsd><{kind}>{}</{kind}></llsd>", "x".repeat(4096));
            assert!(matches!(
                from_xml_within(doc.as_bytes(), budget_with(VALUE_COST + 4096 + 8191)),
                Err(LlsdError::TooLarge)
            ));
            assert!(from_xml_within(doc.as_bytes(), budget_with(VALUE_COST + 4096 + 8192)).is_ok());
        }
        // Text a scalar does not keep, and its UTF-16 copy, are given back:
        // ten dates fit where ten times 30 bytes would not. The array's
        // buffer grows to 4, 8 and 16 slots, all of them charged.
        let mut doc = String::from("<llsd><array>");
        for _ in 0..10 {
            doc.push_str("<date>2020-01-02</date>");
        }
        doc.push_str("</array></llsd>");
        assert!(from_xml_within(doc.as_bytes(), budget_with(17 * VALUE_COST + 30)).is_ok());
    }

    /// Text with no entity is read in place and copied once, into the
    /// value; expanded text is charged as the reader builds it, and moves
    /// into the value with its charge. Attribute values the reader expands
    /// are charged too, though no value keeps them.
    #[test]
    fn the_reader_charges_text_before_it_builds_it() {
        let plain = format!("<llsd><string>{}</string></llsd>", "a".repeat(4096));
        assert!(matches!(
            from_xml_within(plain.as_bytes(), budget_with(VALUE_COST + 4095)),
            Err(LlsdError::TooLarge)
        ));
        assert!(from_xml_within(plain.as_bytes(), budget_with(VALUE_COST + 4096)).is_ok());

        let expanded = format!("<llsd><string>&amp;{}</string></llsd>", "a".repeat(4095));
        assert!(matches!(
            from_xml_within(expanded.as_bytes(), budget_with(VALUE_COST + 4095)),
            Err(LlsdError::TooLarge)
        ));
        assert_eq!(
            from_xml_within(expanded.as_bytes(), budget_with(VALUE_COST + 4096)).unwrap(),
            Llsd::String(format!("&{}", "a".repeat(4095)))
        );

        let attr = |value: &str| format!("<llsd><string a=\"{value}\">x</string></llsd>");
        let borrowed = attr(&"a".repeat(4096));
        assert!(from_xml_within(borrowed.as_bytes(), budget_with(VALUE_COST + 1024)).is_ok());
        let built = attr(&format!("&amp;{}", "a".repeat(4095)));
        assert!(matches!(
            from_xml_within(built.as_bytes(), budget_with(VALUE_COST + 1024)),
            Err(LlsdError::TooLarge)
        ));
        assert!(from_xml_within(built.as_bytes(), budget_with(VALUE_COST + 8192)).is_ok());
    }

    #[test]
    fn surrogate_halves_join_across_references_only() {
        for (text, want) in [
            ("&#xD83D;x", "\u{fffd}x"),
            ("a&#xDE00;", "a\u{fffd}"),
            ("&#xD83D;&#xD83D;&#xDE00;", "\u{fffd}😀"),
            ("x&#xD83D;", "x\u{fffd}"),
            ("&#xDE00;&#xD83D;", "\u{fffd}\u{fffd}"),
            ("&#xD83D;&lt;&#xDE00;", "\u{fffd}<\u{fffd}"),
        ] {
            assert_eq!(
                value(&format!("<string>{text}</string>")),
                Llsd::String(want.into()),
                "{text:?}"
            );
        }
    }

    #[test]
    fn scalars_follow_parse_llsd_xml_element() {
        assert_eq!(value("<boolean> true </boolean>"), Llsd::Boolean(true));
        assert_eq!(value("<boolean>TRUE</boolean>"), Llsd::Boolean(false));
        assert_eq!(value("<integer> +7 </integer>"), Llsd::Integer(7));
        assert_eq!(value("<integer>1.5</integer>"), Llsd::Integer(0));
        assert_eq!(value("<integer>2147483648</integer>"), Llsd::Integer(0));
        assert_eq!(value("<real>Infinity</real>"), Llsd::Real(0.0));
        assert_eq!(value("<real>\u{221e}</real>"), Llsd::Real(f64::INFINITY));
        assert_eq!(
            value("<real>NaN</real>").as_f64().to_bits(),
            DOTNET_NAN.to_bits()
        );
        assert_eq!(
            value("<uuid>{97f4aeca-88a1-42a1-b385-b97b18abb255}</uuid>"),
            Llsd::Uuid(uuid::Uuid::nil())
        );
        assert_eq!(
            value("<date>2020-01-02</date>"),
            Llsd::Date(15_779_232_000_000_000)
        );
        assert_eq!(value("<date>bogus</date>"), Llsd::Date(0));
        assert_eq!(
            value("<string>a\r\n<![CDATA[<x>]]>&#0;</string>"),
            Llsd::String("a\r\n<x>\0".into())
        );
        assert_eq!(value("<uri> x </uri>"), Llsd::Uri(" x ".into()));
    }

    #[test]
    fn self_closing_values_are_their_defaults() {
        assert_eq!(value("<integer/>"), Llsd::Integer(0));
        assert_eq!(value("<string/>"), Llsd::String(String::new()));
        assert_eq!(
            value("<binary encoding=\"base16\"/>"),
            Llsd::Binary(Vec::new())
        );
        assert_eq!(value("<map/>"), Llsd::new_map());
        assert_eq!(value("<array/>"), Llsd::new_array());
    }

    #[test]
    fn only_what_csharp_reads_is_checked() {
        assert_eq!(
            read("<llsd><integer>1</integer></llsd>garbage\0").unwrap(),
            Llsd::Integer(1)
        );
        assert_eq!(
            read("<foo><integer>7</integer></foo>").unwrap(),
            Llsd::Integer(7)
        );
        assert!(read("<llsd><integer>1</integer></foo>").is_err());
        assert!(read("<llsd><integer>1</integer>").is_err());
        assert_eq!(
            read("<llsd><integer>1</integer>\0</llsd>").unwrap(),
            Llsd::Undef
        );
    }

    #[test]
    fn bad_characters_and_binaries_make_the_document_undef() {
        assert_eq!(value("<array><string>a\u{1}</string></array>"), Llsd::Undef);
        assert_eq!(
            read("<llsd><string>\u{1e}</string></llsd>").unwrap(),
            Llsd::Undef
        );
        assert_eq!(
            from_xml(b"<llsd><string>\xc3\x28</string></llsd>").unwrap(),
            Llsd::Undef
        );
        assert_eq!(value("<array><binary>AQI</binary></array>"), Llsd::Undef);
        assert_eq!(
            value("<array><binary encoding=\"base16\">AQID</binary></array>"),
            Llsd::Undef
        );
    }

    #[test]
    fn an_empty_document_is_undef_and_other_mistakes_are_errors() {
        for empty in ["<llsd/>", "<llsd></llsd>", "<llsd> <!-- c --> </llsd>"] {
            assert_eq!(read(empty).unwrap(), Llsd::Undef, "{empty}");
        }
        for bad in [
            "<llsd><undef>x</undef></llsd>",
            "<llsd><string>a<!--c-->b</string></llsd>",
            "<llsd><string><b/></string></llsd>",
            "<llsd><map><key/><integer>1</integer></map></llsd>",
            "<llsd><map><key>a</key></map></llsd>",
            "<llsd><map>text<key>a</key><integer>1</integer></map></llsd>",
            "<llsd><array>text</array></llsd>",
            "<llsd><bogus></bogus></llsd>",
            "<?pi?><llsd><integer>5</integer></llsd>",
            "<? LLSD/XML ?>\n<llsd><integer>5</integer></llsd>",
            "text<llsd/>",
            "",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn prefixes_must_be_declared_and_are_dropped() {
        assert_eq!(
            read("<llsd><x:integer xmlns:x=\"u\">5</x:integer></llsd>").unwrap(),
            Llsd::Integer(5)
        );
        assert!(read("<llsd><x:integer>5</x:integer></llsd>").is_err());
    }

    #[test]
    fn maps_keep_first_positions() {
        let got = value(
            "<map><key>a</key><integer>1</integer><key>b</key><undef/><key>a</key><integer>2</integer></map>",
        );
        let keys: Vec<&str> = got.as_map().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["a", "b"]);
        assert_eq!(got.get("a"), &Llsd::Integer(2));
    }

    #[test]
    fn writers() {
        let v = crate::llsd_map! {
            "k<" => Llsd::Array(vec![Llsd::Real(f64::INFINITY), Llsd::Binary(vec![1]), Llsd::Undef]),
            "s" => "<&>\"'",
        };
        assert_eq!(
            to_xml_string(&v),
            "<llsd><map><key>k<</key><array><real>\u{1e}</real><binary>AQ==</binary><undef/></array><key>s</key><string>&lt;&amp;&gt;&quot;&apos;</string></map></llsd>"
        );
        assert!(
            String::from_utf8(to_xml_formal(&v))
                .unwrap()
                .contains("<binary encoding=\"base64\">AQ==</binary>")
        );
        assert_eq!(
            to_serialized_xml(&Llsd::Integer(1)),
            b"<? LLSD/XML ?>\n<llsd><integer>1</integer></llsd>\n"
        );
        assert_eq!(
            to_pretty_xml_string(
                &crate::llsd_map! { "a" => Llsd::new_array(), "b" => Llsd::Array(vec![Llsd::String(String::new())]) }
            ),
            "<?xml version=\"1.0\" ?>\n<llsd>\n    <map>\n    <key>a</key>\n        <array></array>\n    <key>b</key>\n        <array>\n            <string />\n        </array>\n    </map>\n</llsd>\n"
        );
    }

    /// `SerializeLLSDXmlString` against `SerializeLLSDXmlToBytes(value,
    /// false)`. Measured at libopenmetaverse
    /// `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`
    /// (`UtopiaSkye.OpenMetaverse` 1.2.9) over undef, boolean, integer, real,
    /// string, UUID, binary, URI, an empty array, an empty map and a nested
    /// array: every value but undef came out byte-identical from the two
    /// entry points, and undef came out `<undef />` from the first and
    /// `<undef/>` from the second.
    #[test]
    fn the_spaced_form_differs_only_in_the_empty_element() {
        let v = Llsd::Array(vec![
            Llsd::Undef,
            Llsd::Boolean(true),
            Llsd::Boolean(false),
            Llsd::Integer(-1),
            Llsd::Real(1.5),
            Llsd::String("x".to_owned()),
            Llsd::Uuid(uuid::Uuid::nil()),
            Llsd::Binary(vec![1, 2]),
            Llsd::Uri("http://e/".to_owned()),
            Llsd::new_array(),
            Llsd::new_map(),
            Llsd::Array(vec![Llsd::Undef, Llsd::String("y".to_owned())]),
        ]);
        let plain = to_xml_string(&v);
        let spaced = String::from_utf8(to_xml_spaced(&v)).unwrap();
        assert!(spaced.contains("<undef />"), "{spaced}");
        assert_eq!(spaced.matches("<undef />").count(), 2);
        assert_eq!(spaced.replace("<undef />", "<undef/>"), plain);

        // Rewriting the bytes is not the fix: map keys are written unescaped,
        // so the token in a key is rewritten along with the empty elements.
        let keyed = crate::llsd_map! { "a<undef/>b" => Llsd::Undef };
        let keyed_spaced = String::from_utf8(to_xml_spaced(&keyed)).unwrap();
        assert_eq!(
            keyed_spaced,
            "<llsd><map><key>a<undef/>b</key><undef /></map></llsd>"
        );
        assert_ne!(
            to_xml_string(&keyed).replace("<undef/>", "<undef />"),
            keyed_spaced
        );
    }

    /// The tree conversion charges what the stream reader does: the text
    /// copy, and the UTF-16 copy the date, UUID and URI readers walk.
    #[test]
    fn tree_conversion_charges_its_copies() {
        let within = |doc: &str, left: usize| {
            let el = crate::xml::parse(doc.as_bytes()).unwrap();
            tree_value(&el, 0, &mut budget_with(left))
        };
        for kind in ["date", "uuid"] {
            let doc = format!("<{kind}>{}</{kind}>", "x".repeat(4096));
            assert!(matches!(
                within(&doc, 4096 + 8191),
                Err(LlsdError::TooLarge)
            ));
            assert!(within(&doc, 4096 + 8192).is_ok());
        }
        let uri = format!("<uri>http://x/{}</uri>", "b".repeat(4087));
        assert!(matches!(
            within(&uri, 4096 + 8191),
            Err(LlsdError::TooLarge)
        ));
        assert!(matches!(within(&uri, 4096 + 8192), Ok(Llsd::Uri(_))));
        // Text a scalar does not keep is given back.
        let mut doc = String::from("<array>");
        for _ in 0..10 {
            doc.push_str("<date>2020-01-02</date>");
        }
        doc.push_str("</array>");
        assert!(within(&doc, 10 * VALUE_COST + 30).is_ok());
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

    /// A map assigning the same key `n` times, each to a 256-byte string.
    fn repeated_key_map(n: usize) -> String {
        let mut doc = String::from("<map>");
        for _ in 0..n {
            doc.push_str("<key>k</key><string>");
            doc.push_str(&"s".repeat(256));
            doc.push_str("</string>");
        }
        doc.push_str("</map>");
        doc
    }

    /// The tree's arrays are allocated at their child count and charged
    /// for exactly that, so a one-element array holds one slot, and nested
    /// short arrays do not hold more than they are charged.
    #[test]
    fn tree_arrays_are_charged_for_the_slots_they_hold() {
        let el = crate::xml::parse(b"<array><integer>1</integer></array>").unwrap();
        // The integer's text ("1") is charged while it is read.
        assert!(matches!(
            tree_value(&el, 0, &mut budget_with(VALUE_COST)),
            Err(LlsdError::TooLarge)
        ));
        let Ok(Llsd::Array(items)) = tree_value(&el, 0, &mut budget_with(VALUE_COST + 1)) else {
            panic!("a one-element array fits one slot and its text");
        };
        assert_eq!(items.capacity(), 1);
        let nested = format!("{}<undef/>{}", "<array>".repeat(8), "</array>".repeat(8));
        let el = crate::xml::parse(nested.as_bytes()).unwrap();
        assert!(matches!(
            tree_value(&el, 0, &mut budget_with(8 * VALUE_COST - 1)),
            Err(LlsdError::TooLarge)
        ));
        let mut value = tree_value(&el, 0, &mut budget_with(8 * VALUE_COST)).unwrap();
        for _ in 0..8 {
            let Llsd::Array(mut items) = value else {
                panic!("eight nested arrays");
            };
            assert_eq!(items.capacity(), 1);
            value = items.pop().unwrap();
        }
        assert_eq!(value, Llsd::Undef);
    }

    /// C# assigns `map[key] = value` (`XmlLLSD.cs:816`), so a repeated
    /// key replaces the earlier value. Both values are charged while both
    /// are held; the replaced one, the repeated key and its entry charge
    /// are given back after. Assigning the key six or fifty times fits the
    /// budget two assignments need, in the tree and the reader alike.
    #[test]
    fn repeated_map_keys_give_back_what_they_replace() {
        let tree = |n: usize, left: usize| {
            let el = crate::xml::parse(repeated_key_map(n).as_bytes()).unwrap();
            tree_value(&el, 0, &mut budget_with(left))
        };
        // One entry: the key, the entry, the value text and the four-slot
        // record of what each value keeps.
        let one = 1 + MAP_ENTRY_COST + 256 + 4 * size_of::<usize>();
        let two = one + 1 + MAP_ENTRY_COST + 256;
        assert!(tree(1, one).is_ok());
        assert!(matches!(tree(1, one - 1), Err(LlsdError::TooLarge)));
        assert!(matches!(tree(2, two - 1), Err(LlsdError::TooLarge)));
        for n in [2, 6, 50] {
            let got = tree(n, two).unwrap();
            assert_eq!(got.as_map().map(|m| m.len()), Some(1));
            assert_eq!(got.get("k").as_str().len(), 256);
        }
        let read = |n: usize, left: usize| {
            from_xml_within(repeated_key_map(n).as_bytes(), budget_with(left)).is_ok()
        };
        let need = least_budget(VALUE_COST + two, |left| read(2, left));
        assert_eq!(need, VALUE_COST + two);
        for n in [6, 50] {
            assert!(read(n, need));
        }
    }

    #[test]
    fn tree_conversion() {
        let root = crate::xml::parse(
            b"<llsd><map><key>a</key><array> <integer>1</integer> <binary/> </array></map></llsd>",
        )
        .unwrap();
        let inner = root.elements().next().unwrap();
        let got = from_xml_element(inner).unwrap();
        assert_eq!(
            got.get("a"),
            &Llsd::Array(vec![Llsd::Integer(1), Llsd::Binary(Vec::new())])
        );
        let bad = crate::xml::parse(b"<binary>AQI</binary>").unwrap();
        assert!(matches!(
            from_xml_element(&bad),
            Err(LlsdError::InvalidBinary(_))
        ));
        // The wrapper unwraps to its first element, as the scene callers
        // (media, DynAttrs) pass it.
        let tree = |text: &str| from_xml_element(&crate::xml::parse(text.as_bytes()).unwrap());
        assert_eq!(
            tree("<llsd> <integer>1</integer><integer>2</integer></llsd>").unwrap(),
            Llsd::Integer(1)
        );
        assert_eq!(tree("<llsd/>").unwrap(), Llsd::Undef);
        assert_eq!(tree("<llsd> </llsd>").unwrap(), Llsd::Undef);
        assert!(tree("<llsd>text<integer>1</integer></llsd>").is_err());
        assert!(tree("<array><llsd/></array>").is_err());
    }

    #[test]
    fn roots_named_after_values_are_values() {
        assert_eq!(
            read("<map><key>a</key><integer>1</integer></map>")
                .unwrap()
                .get("a"),
            &Llsd::Integer(1)
        );
        assert_eq!(
            read("\u{feff}<?xml version=\"1.0\"?>\n<boolean>true</boolean>").unwrap(),
            Llsd::Boolean(true)
        );
        // Any other root is the wrapper, whatever its name (C# does not
        // check it).
        assert_eq!(
            read("<x><integer>1</integer></x>").unwrap(),
            Llsd::Integer(1)
        );
    }

    /// The duplicate-attribute check walks the stored attributes of one
    /// tag per attribute, so its cost grew as the square of the count while
    /// the input stayed inside the caps the callers hold. The pin's reader
    /// has no cap: `DeserializeLLSDXml` parses a 20,000-attribute document
    /// in 8.7 ms (probe: attrs-20000-distinct, .NET 10.0.15). The unfixed
    /// reader took 28.5 s at 80,000 attributes on a 789 KB document and did
    /// not finish a 4.3 MB document inside 90 s.
    #[test]
    fn attribute_lists_past_the_cap_are_refused() {
        let doc = |attrs: usize| {
            let mut out = String::from("<llsd><string ");
            for i in 0..attrs {
                out.push_str(&format!("a{i}=\"\" "));
            }
            out.push_str(">x</string></llsd>");
            out
        };
        // The cap itself parses: 256 attributes keep the value's text.
        assert_eq!(read(&doc(256)).unwrap(), Llsd::String("x".into()));
        // One past is refused before the scan can grow.
        assert!(matches!(read(&doc(257)), Err(LlsdError::Xml(_))));
        assert!(matches!(read(&doc(4096)), Err(LlsdError::Xml(_))));
        // Every refusal reports the id (docs/LIMITS.md).
        assert!(
            ferroan_diag::metrics()
                .contains("ferroan_limit_hits_total{limit=\"llsd.xml-attrs\",action=\"refuse\"}")
        );
    }

    /// Resolving a prefixed qualified name walks the declarations in scope
    /// once per name, so one tag's cost grew with the product of its
    /// attribute count and that total: the unfixed reader took 3.4 s on a
    /// 1.15 MB debug-build document (a 250-level chain, 128 declarations
    /// per level, 128 attributes per level prefixed with the level's last
    /// declaration) with the attribute bound in place. The pin's reader
    /// keeps declarations natively and has no cap. The open elements and
    /// the start tag being read now carry at most 64 declarations.
    #[test]
    fn namespace_declarations_past_the_cap_are_refused() {
        let decls = |n: usize, extra: &str| {
            let mut out = String::from("<llsd");
            for i in 0..n {
                out.push_str(&format!(" xmlns:p{i}=\"urn:x\""));
            }
            out.push_str(&format!(">{extra}</llsd>"));
            out
        };
        // The cap itself parses; the value keeps its text.
        assert_eq!(
            from_xml(decls(64, "<string>x</string>").as_bytes()).unwrap(),
            Llsd::String("x".into())
        );
        // One past is refused, and reports.
        assert!(matches!(
            from_xml(decls(65, "<string>x</string>").as_bytes()),
            Err(LlsdError::Xml(_))
        ));
        assert!(matches!(
            from_xml(decls(4096, "<string>x</string>").as_bytes()),
            Err(LlsdError::Xml(_))
        ));
        // The count spans the open elements: 40 on the root and 25 on the
        // child refuse the 65th.
        let root: String = (0..40).map(|i| format!(" xmlns:p{i}=\"urn:x\"")).collect();
        let child: String = (0..25).map(|i| format!(" xmlns:q{i}=\"urn:x\"")).collect();
        let nested = format!("<llsd{root}><string{child}>x</string></llsd>");
        assert!(matches!(
            from_xml(nested.as_bytes()),
            Err(LlsdError::Xml(_))
        ));
        assert!(
            ferroan_diag::metrics().contains(
                "ferroan_limit_hits_total{limit=\"llsd.xml-ns-decls\",action=\"refuse\"}"
            )
        );
    }

    /// The cap counts the declarations in scope, not the document's
    /// total: `end_tag` releases the declarations of the element it
    /// closes, and an empty element releases its own. A cumulative count
    /// would refuse ordinary documents the pin accepts — the three below
    /// carry 70, 70 and 66 declarations between them while never holding
    /// more than 1, 1 and 64 in scope at one start tag. Results of
    /// `DeserializeLLSDXml` from the NuGet build the pin ships
    /// (UtopiaSkye.OpenMetaverse.StructuredData 1.2.9) on .NET 10.0.15,
    /// read with the scratch C# probe (probe: nsdecl): an array of 70
    /// strings "x", an array of 70 empty strings, an array of 3 strings
    /// "x".
    #[test]
    fn closed_elements_release_their_namespace_declarations() {
        // 70 sibling strings, each declaring one xmlns and closing: at
        // most one declaration is in scope when the next opens.
        let mut doc = String::from("<llsd><array>");
        for i in 0..70 {
            doc.push_str(&format!("<string xmlns:p{i}=\"urn:x\">x</string>"));
        }
        doc.push_str("</array></llsd>");
        assert_eq!(
            read(&doc).unwrap(),
            Llsd::Array((0..70).map(|_| Llsd::String("x".into())).collect())
        );
        // The same with empty elements, which release their own
        // declarations without an end tag; the pin reads each as the
        // empty string.
        let mut doc = String::from("<llsd><array>");
        for i in 0..70 {
            doc.push_str(&format!("<string xmlns:p{i}=\"urn:x\"/>"));
        }
        doc.push_str("</array></llsd>");
        assert_eq!(
            read(&doc).unwrap(),
            Llsd::Array((0..70).map(|_| Llsd::String(String::new())).collect())
        );
        // 63 declarations on the root leave room for exactly one more in
        // scope: each sibling declares one and closes, so the root's 63
        // never accumulate. A cumulative count refuses the second sibling.
        let mut doc = String::from("<llsd");
        for i in 0..63 {
            doc.push_str(&format!(" xmlns:p{i}=\"urn:x\""));
        }
        doc.push_str("><array>");
        for i in 0..3 {
            doc.push_str(&format!("<string xmlns:q{i}=\"urn:x\">x</string>"));
        }
        doc.push_str("</array></llsd>");
        assert_eq!(
            read(&doc).unwrap(),
            Llsd::Array((0..3).map(|_| Llsd::String("x".into())).collect())
        );
    }

    #[test]
    fn the_end_of_the_data_is_read_as_dotnet_reads_it() {
        // One NUL as the last byte is the end, as is a UTF-8 sequence cut
        // short there (C# probe, 7 Dec 2026).
        assert!(matches!(
            from_xml(b"<llsd><string>a\0"),
            Err(LlsdError::Xml(_))
        ));
        assert_eq!(
            from_xml(b"<llsd><integer>1</integer></llsd>\0").unwrap(),
            Llsd::Integer(1)
        );
        assert_eq!(
            from_xml(b"<llsd><string>a\0b</string></llsd>").unwrap(),
            Llsd::Undef
        );
        assert!(matches!(from_xml(b"\xca"), Err(LlsdError::Xml(_))));
        assert!(matches!(from_xml(b"<\xd0"), Err(LlsdError::Xml(_))));
    }
}

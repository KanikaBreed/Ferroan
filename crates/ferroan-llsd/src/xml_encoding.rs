// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Private.Xml/src/System/Xml/Core/XmlTextReaderImpl.cs
//     (DetectEncoding, SetupEncoding, EatPreamble, SwitchEncoding,
//     CheckEncoding, UnDecodeChars, ParseXmlDeclaration)
//   src/libraries/System.Private.Xml/src/System/Xml/XmlEncoding.cs
//     (UTF16Decoder, Ucs4Encoding and its decoders, SafeAsciiDecoder)
//   src/libraries/System.Private.Xml/src/System/Xml/XmlCharType.cs
//     (IsAttributeValueChar)
//   dotnet/runtime v10.0.14
// The C# source is not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! How `XmlTextReader` turns the bytes of a stream into characters.
//!
//! `DeserializeLLSDXml(byte[])` reads through a `MemoryStream`, so the reader
//! picks the encoding itself: a byte-order mark or the first bytes of `<`
//! in UTF-16 or UCS-4 (`DetectEncoding`), then the `encoding` of the XML
//! declaration (`CheckEncoding`, `SwitchEncoding`). [`decode_document`]
//! does the same and hands the LLSD reader UTF-8.
//!
//! The UTF-8 the reader then walks keeps two kinds of bad input in place,
//! so the reader fails where `XmlTextReader` would reach them: bytes that
//! are not UTF-8 under the throwing UTF-8 decoder stay as they are, and a
//! UTF-16 surrogate without its pair, or a UCS-4 value that is not a
//! character, becomes the byte `0xFF`, which is never UTF-8.

use std::borrow::Cow;

use crate::Budget;
use crate::LlsdError;

/// The decoder `XmlTextReader` sets up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Enc {
    /// No mark and no pattern: `Encoding.UTF8` with `SafeAsciiDecoder`,
    /// one character per byte, until the declaration has been read.
    SafeAscii,
    /// `UTF8Encoding(true, true)`: bytes that are not UTF-8 throw.
    Utf8Throwing,
    /// `Encoding.UTF8` and `GetEncoding(65001)`: bad bytes become U+FFFD.
    Utf8Replacing,
    /// `UTF16Decoder`: code units as they are, unpaired surrogates too.
    Utf16 { big_endian: bool },
    /// `Ucs4Decoder1234`, `4321`, `2143` and `3412`.
    Ucs4(Ucs4),
    /// `Encoding.UTF32` or `GetEncoding(12001)`: bad values become U+FFFD.
    Utf32 { big_endian: bool },
    /// `GetEncoding(20127)`: bytes above 0x7F become `?`.
    Ascii,
    /// `GetEncoding(28591)`.
    Latin1,
}

/// The byte order of a UCS-4 decoder, named by the significance of each byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ucs4 {
    B1234,
    B4321,
    B2143,
    B3412,
}

impl Enc {
    /// `Encoding.WebName`, which `SwitchEncoding` compares.
    fn web_name(self) -> &'static str {
        match self {
            Enc::SafeAscii | Enc::Utf8Throwing | Enc::Utf8Replacing => "utf-8",
            Enc::Utf16 { big_endian: false } => "utf-16",
            Enc::Utf16 { big_endian: true } => "utf-16BE",
            Enc::Ucs4(Ucs4::B1234) => "ucs-4 (Bigendian)",
            Enc::Ucs4(Ucs4::B4321) => "ucs-4",
            Enc::Ucs4(Ucs4::B2143) => "ucs-4 (order 2143)",
            Enc::Ucs4(Ucs4::B3412) => "ucs-4 (order 3412)",
            Enc::Utf32 { big_endian: false } => "utf-32",
            Enc::Utf32 { big_endian: true } => "utf-32BE",
            Enc::Ascii => "us-ascii",
            Enc::Latin1 => "iso-8859-1",
        }
    }

    /// `Encoding.Preamble`.
    fn preamble(self) -> &'static [u8] {
        match self {
            Enc::SafeAscii | Enc::Utf8Throwing | Enc::Utf8Replacing => b"\xef\xbb\xbf",
            Enc::Utf16 { big_endian: false } => b"\xff\xfe",
            Enc::Utf16 { big_endian: true } => b"\xfe\xff",
            Enc::Ucs4(Ucs4::B1234) => b"\x00\x00\xfe\xff",
            Enc::Ucs4(Ucs4::B4321) => b"\xff\xfe\x00\x00",
            Enc::Ucs4(Ucs4::B2143) => b"\x00\x00\xff\xfe",
            Enc::Ucs4(Ucs4::B3412) => b"\xfe\xff\x00\x00",
            Enc::Utf32 { .. } | Enc::Ascii | Enc::Latin1 => b"",
        }
    }

    /// `Encoding.GetByteCount` of one character, which `UnDecodeChars`
    /// adds up to find where the bytes after the declaration start.
    fn byte_count(self, c: char) -> usize {
        match self {
            Enc::SafeAscii | Enc::Utf8Throwing | Enc::Utf8Replacing => c.len_utf8(),
            Enc::Utf16 { .. } => 2 * c.len_utf16(),
            // `Ucs4Encoding.GetByteCount` is four per UTF-16 unit.
            Enc::Ucs4(_) => 4 * c.len_utf16(),
            Enc::Utf32 { .. } => 4,
            Enc::Ascii | Enc::Latin1 => 1,
        }
    }
}

/// `DetectEncoding`, from the first two and four bytes.
fn detect(src: &[u8]) -> Result<Enc, Fail> {
    if src.len() < 2 {
        return Ok(Enc::SafeAscii);
    }
    let first = u16::from_be_bytes([src[0], src[1]]);
    let next = if src.len() >= 4 {
        u16::from_be_bytes([src[2], src[3]])
    } else {
        0
    };
    Ok(match (first, next) {
        (0x0000, 0xfeff | 0x003c) => Enc::Ucs4(Ucs4::B1234),
        (0x0000, 0xfffe | 0x3c00) => Enc::Ucs4(Ucs4::B2143),
        (0xfeff | 0x003c, 0x0000) => Enc::Ucs4(Ucs4::B3412),
        (0xfeff | 0x003c, _) => Enc::Utf16 { big_endian: true },
        (0xfffe | 0x3c00, 0x0000) => Enc::Ucs4(Ucs4::B4321),
        (0xfffe | 0x3c00, _) => Enc::Utf16 { big_endian: false },
        // EBCDIC `<?xm` is refused as an unknown encoding.
        (0x4c6f, 0xa794) => return Err(Fail::Encoding),
        (0xefbb, n) if n & 0xff00 == 0xbf00 => Enc::Utf8Throwing,
        _ => Enc::SafeAscii,
    })
}

/// Why the document cannot be read.
#[derive(Debug)]
pub(crate) enum Fail {
    /// An unknown or impossible encoding, or bytes the decoder throws on.
    /// `DeserializeLLSDXml` returns undef.
    Encoding,
    /// A malformed XML declaration.
    Xml(&'static str, usize),
    /// The decoded text would not fit the parse budget.
    TooLarge(LlsdError),
}

/// The document as UTF-8, and where its XML declaration ends, if it has one.
#[derive(Debug)]
pub(crate) struct Decoded<'a> {
    pub(crate) text: Cow<'a, [u8]>,
    pub(crate) declaration_end: Option<usize>,
}

/// Decode `src` as `XmlTextReader` decodes a byte stream.
///
/// One NUL as the last character reads as the end of the data, as the
/// terminator `XmlTextReader` keeps after its decoded characters, so it is
/// dropped here.
pub(crate) fn decode_document<'a>(src: &'a [u8], budget: &mut Budget) -> Result<Decoded<'a>, Fail> {
    let current = detect(src)?;
    let start = if src.starts_with(current.preamble()) {
        current.preamble().len()
    } else {
        0
    };
    let body = &src[start..];
    let (mut text, declaration_end) = match declaration(current, body, budget)? {
        None => {
            // `ParseXmlDeclaration`'s no-declaration path: the ASCII decoder
            // gives way to throwing UTF-8.
            let enc = if current == Enc::SafeAscii {
                Enc::Utf8Throwing
            } else {
                current
            };
            (decode(enc, body, budget)?, None)
        }
        Some(decl) => {
            let next = match decl.encoding {
                Some(declared) => declared,
                None if current == Enc::SafeAscii => Enc::Utf8Throwing,
                None => current,
            };
            let switch = next.web_name() != current.web_name() || current == Enc::SafeAscii;
            if switch {
                // `UnDecodeChars`: the bytes after the declaration start
                // where the current encoding's byte count of its characters
                // says, which is not always where they were read from.
                let resume = decl
                    .chars
                    .iter()
                    .map(|&c| current.byte_count(c))
                    .sum::<usize>()
                    .min(body.len());
                let head_len: usize = decl.chars.iter().map(|c| c.len_utf8()).sum();
                let rest = decode(next, &body[resume..], budget)?;
                let text = match rest {
                    // The declaration's UTF-8 is the bytes it was read from
                    // (ASCII under the byte-per-character decoder), and the
                    // rest borrows the bytes after it: the text is a slice
                    // of the input, with nothing to allocate.
                    Cow::Borrowed(tail)
                        if head_len == resume
                            && tail.as_ptr() == body[resume..].as_ptr()
                            && same_utf8(&decl.chars, &body[..resume]) =>
                    {
                        Cow::Borrowed(&body[..resume + tail.len()])
                    }
                    rest => {
                        let len = head_len.saturating_add(rest.len());
                        budget.charge(len).map_err(Fail::TooLarge)?;
                        let mut text = Vec::with_capacity(len);
                        for &c in &decl.chars {
                            push_char(&mut text, c);
                        }
                        text.extend_from_slice(&rest);
                        // The decoded tail is copied and dropped: give back
                        // what `decode` charged for it.
                        if let Cow::Owned(tail) = rest {
                            let held = tail.capacity();
                            drop(tail);
                            budget.release(held);
                        }
                        Cow::Owned(text)
                    }
                };
                budget.release(decl.chars.capacity().saturating_mul(size_of::<char>()));
                (text, Some(head_len))
            } else {
                let text = decode(current, body, budget)?;
                let end = decl.chars.iter().map(|c| c.len_utf8()).sum();
                budget.release(decl.chars.capacity().saturating_mul(size_of::<char>()));
                (text, Some(end))
            }
        }
    };
    if text.last() == Some(&0) {
        match &mut text {
            Cow::Borrowed(b) => *b = &b[..b.len() - 1],
            Cow::Owned(v) => {
                v.pop();
            }
        }
    }
    Ok(Decoded {
        text,
        declaration_end,
    })
}

/// A parsed XML declaration: its characters through `?>` (charged to the
/// budget until the document is decoded), and the encoding it switches to.
struct Declaration {
    chars: Vec<char>,
    encoding: Option<Enc>,
}

/// One character from the current decoder, or input it cannot decode.
#[derive(Clone, Copy, PartialEq)]
enum Unit {
    Char(char),
    Bad,
}

/// Whether `chars` in UTF-8 are exactly `bytes`.
fn same_utf8(chars: &[char], bytes: &[u8]) -> bool {
    let mut at = 0;
    chars.iter().all(|&c| {
        let mut buf = [0u8; 4];
        let enc = c.encode_utf8(&mut buf).as_bytes();
        let same = bytes.get(at..at + enc.len()) == Some(enc);
        at += enc.len();
        same
    }) && at == bytes.len()
}

/// Characters of `src` under `enc`, read only as far as the declaration
/// parser asks. Each one read is charged to `budget` before it is kept;
/// a refusal ends the input and is kept in `refused`. `charged` is what
/// the buffers that end with the declaration parse took.
struct Units<'a, 'b> {
    enc: Enc,
    src: &'a [u8],
    pos: usize,
    read: Vec<Unit>,
    budget: &'b mut Budget,
    refused: Option<LlsdError>,
    charged: usize,
}

impl Units<'_, '_> {
    fn at(&mut self, i: usize) -> Option<Unit> {
        while self.read.len() <= i {
            if self.refused.is_some() {
                return None;
            }
            let (unit, used) = next_unit(self.enc, &self.src[self.pos..])?;
            if self.read.len() == self.read.capacity() {
                let grow = self.read.capacity().max(8);
                let bytes = grow.saturating_mul(size_of::<Unit>());
                if let Err(e) = self.budget.charge(bytes) {
                    self.refused = Some(e);
                    return None;
                }
                self.charged = self.charged.saturating_add(bytes);
                self.read.reserve_exact(grow);
            }
            self.pos += used;
            self.read.push(unit);
        }
        self.read.get(i).copied()
    }

    /// The characters `range` as a string, charged before it is built.
    fn text(&mut self, range: std::ops::Range<usize>) -> Result<String, Fail> {
        let bytes = range
            .clone()
            .filter_map(|i| self.char_at(i))
            .map(char::len_utf8)
            .sum::<usize>();
        self.budget.charge(bytes).map_err(Fail::TooLarge)?;
        self.charged = self.charged.saturating_add(bytes);
        let mut out = String::with_capacity(bytes);
        out.extend(range.filter_map(|i| self.char_at(i)));
        Ok(out)
    }

    fn char_at(&mut self, i: usize) -> Option<char> {
        match self.at(i) {
            Some(Unit::Char(c)) => Some(c),
            _ => None,
        }
    }
}

/// The next character of `src` under `enc` and the bytes it took, for the
/// decoders a declaration can be read with.
fn next_unit(enc: Enc, src: &[u8]) -> Option<(Unit, usize)> {
    match enc {
        Enc::SafeAscii => src.first().map(|&b| (Unit::Char(char::from(b)), 1)),
        Enc::Utf8Throwing | Enc::Utf8Replacing => {
            let first = *src.first()?;
            if first < 0x80 {
                return Some((Unit::Char(char::from(first)), 1));
            }
            let width = match first {
                0xc2..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf4 => 4,
                _ => return Some((Unit::Bad, 1)),
            };
            let bytes = src.get(..width)?;
            match std::str::from_utf8(bytes)
                .ok()
                .and_then(|s| s.chars().next())
            {
                Some(c) => Some((Unit::Char(c), width)),
                None => Some((Unit::Bad, 1)),
            }
        }
        Enc::Utf16 { big_endian } => {
            let unit = |at: usize| -> Option<u16> {
                let pair = src.get(at..at + 2)?;
                Some(if big_endian {
                    u16::from_be_bytes([pair[0], pair[1]])
                } else {
                    u16::from_le_bytes([pair[0], pair[1]])
                })
            };
            let high = unit(0)?;
            if let Some(c) = char::from_u32(u32::from(high)) {
                return Some((Unit::Char(c), 2));
            }
            match unit(2) {
                Some(low)
                    if (0xd800..0xdc00).contains(&high) && (0xdc00..0xe000).contains(&low) =>
                {
                    let code =
                        0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(low) - 0xdc00);
                    Some((char::from_u32(code).map_or(Unit::Bad, Unit::Char), 4))
                }
                _ => Some((Unit::Bad, 2)),
            }
        }
        Enc::Ucs4(order) => {
            let quad = src.get(..4)?;
            let unit = ucs4_value(order, [quad[0], quad[1], quad[2], quad[3]]);
            Some((char::from_u32(unit).map_or(Unit::Bad, Unit::Char), 4))
        }
        Enc::Utf32 { .. } | Enc::Ascii | Enc::Latin1 => None,
    }
}

fn ucs4_value(order: Ucs4, b: [u8; 4]) -> u32 {
    match order {
        Ucs4::B1234 => u32::from_be_bytes(b),
        Ucs4::B4321 => u32::from_le_bytes(b),
        Ucs4::B2143 => u32::from_be_bytes([b[1], b[0], b[3], b[2]]),
        Ucs4::B3412 => u32::from_be_bytes([b[2], b[3], b[0], b[1]]),
    }
}

fn is_white(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

/// `XmlCharType.IsAttributeValueChar`: character data other than tab, line
/// ends, `<`, `>`, `&` and the quotes. Surrogates are not character data.
fn is_attribute_value_char(c: char) -> bool {
    matches!(c, '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}')
        && !matches!(c, '<' | '>' | '&' | '\'' | '"')
}

/// `ParseXmlDeclaration` for a document (not a text declaration): `None`
/// when the text does not start with `<?xml` and a character that cannot
/// continue a name. What it reads is charged to `budget`; a declaration
/// that does not fit is refused, whatever else is wrong with it.
fn declaration(
    current: Enc,
    body: &[u8],
    budget: &mut Budget,
) -> Result<Option<Declaration>, Fail> {
    let mut u = Units {
        enc: current,
        src: body,
        pos: 0,
        read: Vec::new(),
        budget,
        refused: None,
        charged: 0,
    };
    let parsed = parse_declaration(current, &mut u);
    let refused = u.refused.take();
    let charged = u.charged;
    drop(u);
    // The characters read and the names and values are gone now.
    budget.release(charged);
    match refused {
        Some(e) => Err(Fail::TooLarge(e)),
        None => parsed,
    }
}

fn parse_declaration(current: Enc, u: &mut Units<'_, '_>) -> Result<Option<Declaration>, Fail> {
    for (i, expect) in "<?xml".chars().enumerate() {
        if u.char_at(i) != Some(expect) {
            return Ok(None);
        }
    }
    match u.at(5) {
        None => return Ok(None),
        Some(Unit::Char(c)) if crate::xml_llsd::is_name_char(c) => return Ok(None),
        _ => {}
    }
    let mut pos = 5;
    let mut state = 0;
    let mut encoding = None;
    let bad = |why: &'static str, at: usize| Err(Fail::Xml(why, at));
    loop {
        let ws_start = pos;
        while u.char_at(pos).is_some_and(is_white) {
            pos += 1;
        }
        let spaced = pos > ws_start;
        if u.char_at(pos) == Some('?') {
            match u.at(pos + 1) {
                Some(Unit::Char('>')) => {
                    if state == 0 {
                        return bad("invalid XML declaration", pos);
                    }
                    pos += 2;
                    u.budget
                        .charge(pos.saturating_mul(size_of::<char>()))
                        .map_err(Fail::TooLarge)?;
                    let mut chars = Vec::with_capacity(pos);
                    for i in 0..pos {
                        chars.push(u.char_at(i).ok_or(Fail::Encoding)?);
                    }
                    return Ok(Some(Declaration { chars, encoding }));
                }
                None => return bad("unexpected end of file", pos),
                _ => return bad("expected '>'", pos + 1),
            }
        }
        if u.at(pos) == Some(Unit::Bad) {
            return Err(Fail::Encoding);
        }
        if !spaced && state != 0 {
            return bad("expected '?>'", pos);
        }
        let name_start = pos;
        match u.char_at(pos) {
            Some(c) if crate::xml_llsd::is_name_start(c) => pos += 1,
            None => return bad("unexpected end of file", pos),
            _ => return bad("expected a name", pos),
        }
        while u.char_at(pos).is_some_and(crate::xml_llsd::is_name_char) {
            pos += 1;
        }
        let name = u.text(name_start..pos)?;
        match (name.as_str(), state) {
            ("version", 0) => {}
            ("encoding", 1) => {}
            ("standalone", 1 | 2) => state = 2,
            _ => return bad("invalid XML declaration", name_start),
        }
        if u.char_at(pos) != Some('=') {
            while u.char_at(pos).is_some_and(is_white) {
                pos += 1;
            }
            if u.char_at(pos) != Some('=') {
                return bad("expected '='", pos);
            }
        }
        pos += 1;
        let mut quote = u.char_at(pos);
        if !matches!(quote, Some('"' | '\'')) {
            while u.char_at(pos).is_some_and(is_white) {
                pos += 1;
            }
            quote = u.char_at(pos);
            if !matches!(quote, Some('"' | '\'')) {
                return bad("expected a quote", pos);
            }
        }
        pos += 1;
        let value_start = pos;
        while u.char_at(pos).is_some_and(is_attribute_value_char) {
            pos += 1;
        }
        match u.at(pos) {
            Some(Unit::Char(c)) if Some(c) == quote => {}
            None => return bad("unclosed quote", pos),
            Some(Unit::Bad) => return Err(Fail::Encoding),
            Some(Unit::Char(_)) => return bad("invalid XML declaration", pos),
        }
        let value = u.text(value_start..pos)?;
        match state {
            0 if value.starts_with("1.0") => state = 1,
            0 => return bad("invalid XML version", value_start),
            1 => {
                encoding = Some(check_encoding(current, &value)?);
                state = 2;
            }
            _ if value == "yes" || value == "no" => state = 3,
            _ => return bad("invalid XML declaration", value_start),
        }
        pos += 1;
    }
}

/// `CheckEncoding`: the encoding a declared name switches to, with the
/// names `Encoding.GetEncoding` knows when no code-page provider is
/// registered (none is, in Tranquillity or OpenMetaverse).
///
/// The name is compared without case in place: it can be as long as the
/// input, and a lower-case copy would be a second buffer of that size.
fn check_encoding(current: Enc, name: &str) -> Result<Enc, Fail> {
    let is = |names: &[&str]| names.iter().any(|n| name.eq_ignore_ascii_case(n));
    if is(&["ucs-2", "utf-16", "iso-10646-ucs-2", "ucs-4"]) {
        if !matches!(current, Enc::Utf16 { .. }) && !is(&["ucs-4"]) {
            // "There is no Unicode byte order mark."
            return Err(Fail::Encoding);
        }
        // The current encoding again. With no mark that is `Encoding.UTF8`,
        // whose decoder replaces bad bytes instead of throwing.
        return Ok(if current == Enc::SafeAscii {
            Enc::Utf8Replacing
        } else {
            current
        });
    }
    const KNOWN: &[(&[&str], Enc)] = &[
        (&["utf-8"], Enc::Utf8Throwing),
        (
            &["unicode-1-1-utf-8", "unicode-2-0-utf-8"],
            Enc::Utf8Replacing,
        ),
        (&["utf-16le", "unicode"], Enc::Utf16 { big_endian: false }),
        (
            &["utf-16be", "unicodefffe"],
            Enc::Utf16 { big_endian: true },
        ),
        (&["utf-32", "utf-32le"], Enc::Utf32 { big_endian: false }),
        (&["utf-32be"], Enc::Utf32 { big_endian: true }),
        (
            &[
                "ascii",
                "us-ascii",
                "us",
                "ansi_x3.4-1968",
                "ansi_x3.4-1986",
                "cp367",
                "csascii",
                "ibm367",
                "iso-ir-6",
                "iso646-us",
                "iso_646.irv:1991",
            ],
            Enc::Ascii,
        ),
        (
            &[
                "latin1",
                "l1",
                "iso-8859-1",
                "iso_8859-1",
                "iso_8859-1:1987",
                "iso-ir-100",
                "cp819",
                "ibm819",
                "csisolatin1",
            ],
            Enc::Latin1,
        ),
    ];
    KNOWN
        .iter()
        .find(|(names, _)| is(names))
        .map(|&(_, enc)| enc)
        .ok_or(Fail::Encoding)
}

/// A UTF-8 sequence cut short by the end of `src`: the .NET decoders keep
/// it for more input that never comes, so it is dropped.
fn without_cut_tail(src: &[u8]) -> &[u8] {
    (1..=3)
        .filter_map(|back| src.len().checked_sub(back))
        .find(|&start| {
            matches!(std::str::from_utf8(&src[start..]),
                Err(e) if e.valid_up_to() == 0 && e.error_len().is_none())
        })
        .map_or(src, |start| &src[..start])
}

/// The marker for input the reader must fail on when it reaches it.
const BAD: u8 = 0xff;

/// Decode all of `src` with `enc`, charging the output to `budget` before
/// it is allocated. An owned result holds exactly its capacity in charge.
fn decode<'a>(enc: Enc, src: &'a [u8], budget: &mut Budget) -> Result<Cow<'a, [u8]>, Fail> {
    let charge = |budget: &mut Budget, bytes: usize| budget.charge(bytes).map_err(Fail::TooLarge);
    Ok(match enc {
        Enc::SafeAscii | Enc::Utf8Throwing => Cow::Borrowed(without_cut_tail(src)),
        Enc::Utf8Replacing => {
            let src = without_cut_tail(src);
            if std::str::from_utf8(src).is_ok() {
                Cow::Borrowed(src)
            } else {
                // At most one U+FFFD (three bytes) per input byte. The
                // buffer is the size charged, as `String::from_utf8_lossy`
                // builds it.
                let bytes = src.len().saturating_mul(3);
                charge(budget, bytes)?;
                let mut out = Vec::with_capacity(bytes);
                for chunk in src.utf8_chunks() {
                    out.extend_from_slice(chunk.valid().as_bytes());
                    if !chunk.invalid().is_empty() {
                        push_char(&mut out, '\u{fffd}');
                    }
                }
                Cow::Owned(out)
            }
        }
        Enc::Utf16 { big_endian } => {
            charge(budget, src.len() / 2 * 3)?;
            let units = src.as_chunks::<2>().0.iter().map(|&p| {
                if big_endian {
                    u16::from_be_bytes(p)
                } else {
                    u16::from_le_bytes(p)
                }
            });
            let mut out = Vec::with_capacity(src.len() / 2 * 3);
            for c in char::decode_utf16(units) {
                match c {
                    Ok(c) => push_char(&mut out, c),
                    Err(_) => out.push(BAD),
                }
            }
            Cow::Owned(out)
        }
        Enc::Ucs4(order) => {
            charge(budget, src.len())?;
            let mut out = Vec::with_capacity(src.len());
            for &q in src.as_chunks::<4>().0 {
                match char::from_u32(ucs4_value(order, q)) {
                    Some(c) => push_char(&mut out, c),
                    None => out.push(BAD),
                }
            }
            Cow::Owned(out)
        }
        Enc::Utf32 { big_endian } => {
            charge(budget, src.len())?;
            let mut out = Vec::with_capacity(src.len());
            for &q in src.as_chunks::<4>().0 {
                let value = if big_endian {
                    u32::from_be_bytes(q)
                } else {
                    u32::from_le_bytes(q)
                };
                push_char(&mut out, char::from_u32(value).unwrap_or('\u{fffd}'));
            }
            Cow::Owned(out)
        }
        Enc::Ascii => {
            if src.is_ascii() {
                Cow::Borrowed(src)
            } else {
                charge(budget, src.len())?;
                Cow::Owned(
                    src.iter()
                        .map(|&b| if b < 0x80 { b } else { b'?' })
                        .collect(),
                )
            }
        }
        Enc::Latin1 => {
            if src.is_ascii() {
                Cow::Borrowed(src)
            } else {
                charge(budget, src.len().saturating_mul(2))?;
                let mut out = Vec::with_capacity(src.len().saturating_mul(2));
                for &b in src {
                    push_char(&mut out, char::from(b));
                }
                Cow::Owned(out)
            }
        }
    })
}

fn push_char(out: &mut Vec<u8>, c: char) {
    let mut buf = [0u8; 4];
    out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(src: &[u8]) -> Result<(Vec<u8>, Option<usize>), String> {
        let mut budget = Budget::for_input(src.len());
        decode_document(src, &mut budget)
            .map(|d| (d.text.into_owned(), d.declaration_end))
            .map_err(|e| format!("{e:?}"))
    }

    fn utf16le(text: &str, bom: bool) -> Vec<u8> {
        let mut out = if bom { vec![0xff, 0xfe] } else { Vec::new() };
        for u in text.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out
    }

    #[test]
    fn utf16_and_ucs4_documents_decode() {
        let doc = "<llsd><integer>42</integer></llsd>";
        for bom in [true, false] {
            assert_eq!(run(&utf16le(doc, bom)).unwrap().0, doc.as_bytes());
        }
        let mut be = vec![0xfe, 0xff];
        for u in doc.encode_utf16() {
            be.extend_from_slice(&u.to_be_bytes());
        }
        assert_eq!(run(&be).unwrap().0, doc.as_bytes());
        for bom in [true, false] {
            let mut le32 = if bom {
                vec![0xff, 0xfe, 0, 0]
            } else {
                Vec::new()
            };
            for c in doc.chars() {
                le32.extend_from_slice(&u32::from(c).to_le_bytes());
            }
            assert_eq!(run(&le32).unwrap().0, doc.as_bytes());
        }
    }

    #[test]
    fn the_declaration_switches_the_decoder() {
        let mut latin = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>".to_vec();
        latin.extend_from_slice(&[0xe9, b'<', b'/', b'a', b'>']);
        let (text, end) = run(&latin).unwrap();
        assert_eq!(end, Some(43));
        assert_eq!(&text[43..], "<a>é</a>".as_bytes());
        let ascii = b"<?xml version='1.0' encoding='us-ascii'?><a>\xe9</a>";
        assert!(run(ascii).unwrap().0.ends_with(b"'?><a>?</a>"));
        // A UTF-16 name with no byte-order mark, and unknown names, throw.
        assert!(run(b"<?xml version=\"1.0\" encoding=\"utf-16\"?><a/>").is_err());
        assert!(run(b"<?xml version=\"1.0\" encoding=\"windows-1252\"?><a/>").is_err());
        assert!(run(b"<?xml version=\"2.0\"?><a/>").is_err());
        // `ucs-4` keeps `Encoding.UTF8`, which replaces bad bytes.
        let (text, _) = run(b"<?xml version=\"1.0\" encoding=\"ucs-4\"?><a>\xff</a>").unwrap();
        assert!(text.ends_with("<a>\u{fffd}</a>".as_bytes()));
        // UTF-16 declaring UTF-8 reads the rest as UTF-8: NULs follow.
        let doc = utf16le("<?xml version=\"1.0\" encoding=\"utf-8\"?><a/>", true);
        let (text, end) = run(&doc).unwrap();
        assert_eq!(&text[end.unwrap()..end.unwrap() + 2], b"<\0");
    }

    /// After a declared encoding is transcoded, only the document that is
    /// returned stays charged: the decoded tail it was copied from and the
    /// declaration's characters are given back.
    #[test]
    fn a_transcoded_document_keeps_only_its_own_charge() {
        let mut latin = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><a>caf".to_vec();
        latin.extend_from_slice(&[0xe9, b'<', b'/', b'a', b'>']);
        let mut budget = Budget::for_input(latin.len());
        let before = budget.remaining();
        let decoded = decode_document(&latin, &mut budget).unwrap();
        let Cow::Owned(text) = &decoded.text else {
            panic!("a Latin-1 document with a non-ASCII byte is copied");
        };
        assert_eq!(&text[43..], "<a>café</a>".as_bytes());
        assert_eq!(before - budget.remaining(), text.capacity());

        // Bytes UTF-8 refuses under a replacing decoder: the charge is the
        // buffer's capacity too.
        let doc = b"<?xml version=\"1.0\" encoding=\"ucs-4\"?><a>\xff</a>";
        let mut budget = Budget::for_input(doc.len());
        let before = budget.remaining();
        let decoded = decode_document(doc, &mut budget).unwrap();
        let Cow::Owned(text) = &decoded.text else {
            panic!("replaced bytes are copied");
        };
        assert_eq!(before - budget.remaining(), text.capacity());
    }

    #[test]
    fn encoding_names_match_without_case() {
        assert!(run(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?><a/>").is_ok());
        assert!(run(b"<?xml version=\"1.0\" encoding=\"Iso_8859-1:1987\"?><a/>").is_ok());
        assert!(run(b"<?xml version=\"1.0\" encoding=\"UCS-4\"?><a/>").is_ok());
        assert!(run(b"<?xml version=\"1.0\" encoding=\"UTF-16\"?><a/>").is_err());
        assert!(run(b"<?xml version=\"1.0\" encoding=\"utf-8x\"?><a/>").is_err());
    }

    #[test]
    fn unpaired_surrogates_and_a_final_nul_are_marked() {
        let mut doc = utf16le("<a>", true);
        doc.extend_from_slice(&0xd800u16.to_le_bytes());
        doc.extend_from_slice(&utf16le("</a>\0", false));
        assert_eq!(run(&doc).unwrap().0, b"<a>\xff</a>");
        assert!(run(b"\x4c\x6f\xa7\x94").is_err());
    }
}

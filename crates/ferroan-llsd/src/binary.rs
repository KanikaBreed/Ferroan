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
//   OpenMetaverse.StructuredData/LLSD/BinaryLLSD.cs
//   OpenMetaverse.StructuredData/StructuredData.cs (OSD.AsBinary)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// This file is a clean rewrite for the MIT relicense (Q405) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! LLSD binary format (`application/llsd+binary`), as used by mesh asset headers.
//!
//! One marker byte per value. Integers and reals are big-endian; dates are a
//! little-endian `f64` of seconds since the Unix epoch, as `OSDDate.AsBinary`
//! writes them. Strings, URIs, binaries, arrays and maps carry a big-endian
//! `i32` length or count. Whitespace may stand before any value marker,
//! because `ParseLLSDBinaryElement` skips it.

use ferroan_diag::{Kind, LLSD_BINARY_DEPTH};

use crate::dotnet_uri::uri_accepts_within;
use crate::number::{seconds_to_ticks, ticks_to_seconds};
use crate::{Budget, Entries, Llsd, LlsdError, MAP_ENTRY_COST, VALUE_COST};

/// The header `SerializeLLSDBinary(value, true)` writes, followed by a newline.
const HEADER: &[u8] = b"<?llsd/binary?>";

/// The spaced header, which `DeserializeLLSDBinary` looks for first.
const SPACED_HEADER: &[u8] = b"<? llsd/binary ?>";

/// Deepest nesting of arrays and maps a parse follows (`llsd.binary-depth`).
const MAX_DEPTH: usize = 128;

/// `DateTime.MaxValue.Ticks + 1`: a date at or past this does not exist.
const DATETIME_TICK_SPAN: i64 = 3_155_378_976_000_000_000;

/// `DateTime`'s `MaxSeconds`: the most seconds `AddSeconds` accepts.
const MAX_SECONDS: f64 = 315_537_897_600.0;

/// `new DateTime(1970, 1, 1).Ticks`: where the Unix epoch sits in that span.
const UNIX_EPOCH_TICKS: i64 = 621_355_968_000_000_000;

/// The C# stream the parser reads: a position over the input that can be
/// stepped back, as `SkipWhiteSpace`, `FindByte` and `FindString` do.
struct Stream<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Stream<'_> {
    /// `Stream.ReadByte`: the next byte, or `None` at the end without moving.
    fn read_byte(&mut self) -> Option<u8> {
        let b = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    /// `Seek(-1, Current)`.
    fn step_back(&mut self) {
        self.pos = self.pos.saturating_sub(1);
    }

    /// `SkipWhiteSpace`: read while the byte is a space, tab, LF or CR, then
    /// step back one. At the end of the input nothing was read, yet the step
    /// back still happens, so the last byte is read again.
    fn skip_white_space(&mut self) {
        while let Some(b) = self.read_byte() {
            if b == 0 || !matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                break;
            }
        }
        if self.pos > 0 {
            self.step_back();
        }
    }

    /// `FindByte`: consume `want` if it is next.
    fn find_byte(&mut self, want: u8) -> bool {
        match self.read_byte() {
            Some(b) if b == want => true,
            Some(_) => {
                self.step_back();
                false
            }
            None => false,
        }
    }

    /// `FindString`: match `text` ignoring ASCII case. The C# loop reads one
    /// byte past a full match and then steps back one, so a match that ends
    /// the input leaves its last byte unread. A NUL byte ends the search.
    fn find_string(&mut self, text: &[u8]) -> bool {
        let start = self.pos;
        let mut matched = 0;
        while let Some(b) = self.read_byte() {
            if b == 0 || matched == text.len() {
                break;
            }
            if !b.eq_ignore_ascii_case(&text[matched]) {
                self.pos = start;
                return false;
            }
            matched += 1;
        }
        if matched == text.len() {
            self.step_back();
            true
        } else {
            self.pos = start;
            false
        }
    }

    /// `ConsumeBytes`: exactly `n` bytes, or the end-of-stream error.
    fn take(&mut self, n: usize) -> Result<&[u8], LlsdError> {
        let end = self.pos.checked_add(n).ok_or(LlsdError::Eof)?;
        let bytes = self.data.get(self.pos..end).ok_or(LlsdError::Eof)?;
        self.pos = end;
        Ok(bytes)
    }

    fn take_array<const N: usize>(&mut self) -> Result<[u8; N], LlsdError> {
        let bytes = self.take(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(bytes);
        Ok(out)
    }

    /// A big-endian `i32` count or length (`Utils.BytesToIntBig`).
    fn read_i32(&mut self) -> Result<i32, LlsdError> {
        Ok(i32::from_be_bytes(self.take_array()?))
    }

    /// A length, then that many bytes. C# allocates `new byte[length]`
    /// first, so a negative length throws.
    fn read_counted(&mut self) -> Result<&[u8], LlsdError> {
        let len = usize::try_from(self.read_i32()?)
            .map_err(|_| LlsdError::Invalid("negative length in binary LLSD"))?;
        self.take(len)
    }

    /// Counted bytes, kept as they are: charged at their length.
    fn read_bytes(&mut self, budget: &mut Budget) -> Result<Vec<u8>, LlsdError> {
        let raw = self.read_counted()?;
        budget.charge(raw.len())?;
        Ok(raw.to_vec())
    }

    /// Counted bytes read as text (`Encoding.UTF8.GetString`, which puts
    /// U+FFFD for each invalid sequence). An invalid byte can grow to the
    /// three bytes of U+FFFD, so the text's exact UTF-8 length is charged
    /// before it is built, not the counted length.
    fn read_text(&mut self, budget: &mut Budget) -> Result<String, LlsdError> {
        let raw = self.read_counted()?;
        let kept = lossy_utf8_len(raw);
        budget.charge(kept)?;
        let mut text = String::with_capacity(kept);
        for chunk in raw.utf8_chunks() {
            text.push_str(chunk.valid());
            if !chunk.invalid().is_empty() {
                text.push(char::REPLACEMENT_CHARACTER);
            }
        }
        Ok(text)
    }
}

/// The length of `String::from_utf8_lossy(raw)`: each invalid sequence
/// becomes one U+FFFD.
fn lossy_utf8_len(raw: &[u8]) -> usize {
    raw.utf8_chunks()
        .map(|chunk| {
            let replaced = if chunk.invalid().is_empty() {
                0
            } else {
                char::REPLACEMENT_CHARACTER.len_utf8()
            };
            chunk.valid().len() + replaced
        })
        .sum()
}

/// Parse binary LLSD; returns the value and the number of bytes consumed.
///
/// The tree may hold at most a few times the input in estimated heap (and
/// never more than [`crate::MAX_PARSED_BYTES`]): a value in memory can be
/// far larger than its encoding.
/// Past that, the parse fails with [`LlsdError::TooLarge`].
pub fn from_binary(data: &[u8]) -> Result<(Llsd, usize), LlsdError> {
    parse(data, Budget::for_input(data.len()))
}

/// [`from_binary`] for files the viewer wrote itself (the inventory cache,
/// the saved environment): the same per-byte rule, without the fixed cap,
/// which a large inventory exceeds.
pub fn from_binary_local(data: &[u8]) -> Result<(Llsd, usize), LlsdError> {
    parse(data, Budget::for_local_input(data.len()))
}

/// `DeserializeLLSDBinary`: whitespace, an optional header in either form
/// (ASCII case ignored), whitespace, then one value. Bytes after the value
/// are left unread; the count consumed says where the value ended.
fn parse(data: &[u8], mut budget: Budget) -> Result<(Llsd, usize), LlsdError> {
    let mut stream = Stream { data, pos: 0 };
    stream.skip_white_space();
    if !stream.find_string(SPACED_HEADER) {
        stream.find_string(HEADER);
    }
    stream.skip_white_space();
    budget.charge(VALUE_COST)?;
    let value = element(&mut stream, &mut budget, 0)?;
    Ok((value, stream.pos))
}

/// `ParseLLSDBinaryElement`.
fn element(s: &mut Stream<'_>, budget: &mut Budget, depth: usize) -> Result<Llsd, LlsdError> {
    s.skip_white_space();
    let marker = s.read_byte().ok_or(LlsdError::Eof)?;
    Ok(match marker {
        b'!' => Llsd::Undef,
        b'1' => Llsd::Boolean(true),
        b'0' => Llsd::Boolean(false),
        b'i' => Llsd::Integer(s.read_i32()?),
        b'r' => Llsd::Real(f64::from_be_bytes(s.take_array()?)),
        b'u' => Llsd::Uuid(uuid::Uuid::from_bytes(s.take_array()?)),
        b'b' => Llsd::Binary(s.read_bytes(budget)?),
        b's' => Llsd::String(s.read_text(budget)?),
        b'l' => {
            let text = s.read_text(budget)?;
            // `new Uri(text, UriKind.RelativeOrAbsolute)`, whose exception
            // becomes "Invalid Uri format detected".
            if !uri_accepts_within(&text, budget)? {
                return Err(LlsdError::Invalid("invalid binary LLSD URI"));
            }
            Llsd::Uri(text)
        }
        b'd' => Llsd::Date(date_ticks(f64::from_le_bytes(s.take_array()?))?),
        b'[' => array(s, budget, deeper(depth)?)?,
        b'{' => map(s, budget, deeper(depth)?)?,
        _ => return Err(LlsdError::Invalid("unknown binary LLSD type marker")),
    })
}

/// One level further into arrays and maps, within `llsd.binary-depth`.
fn deeper(depth: usize) -> Result<usize, LlsdError> {
    let next = depth + 1;
    if next > MAX_DEPTH {
        ferroan_diag::refuse(
            LLSD_BINARY_DEPTH,
            Kind::Hard,
            MAX_DEPTH as u64,
            next as u64,
            "llsd.binary",
        );
        return Err(LlsdError::Invalid("binary LLSD nested too deeply"));
    }
    Ok(next)
}

/// `Utils.Epoch.AddSeconds(seconds)`. `AddSeconds` throws for more seconds
/// than `DateTime` spans and for a result outside its range, and that ends
/// the parse. NaN passes the range check and adds nothing.
fn date_ticks(seconds: f64) -> Result<i64, LlsdError> {
    if seconds.abs() > MAX_SECONDS {
        return Err(LlsdError::Invalid("binary LLSD date out of range"));
    }
    let ticks = seconds_to_ticks(seconds);
    match ticks.checked_add(UNIX_EPOCH_TICKS) {
        Some(t) if (0..DATETIME_TICK_SPAN).contains(&t) => Ok(ticks),
        _ => Err(LlsdError::Invalid("binary LLSD date out of range")),
    }
}

/// `ParseLLSDBinaryArray`: a count, that many values, then `]`. A negative
/// count reads no values.
fn array(s: &mut Stream<'_>, budget: &mut Budget, depth: usize) -> Result<Llsd, LlsdError> {
    let count = s.read_i32()?;
    let mut items = Vec::new();
    for _ in 0..count.max(0) {
        // The slot's share of the buffer's growth is charged before it grows.
        budget.reserve(&mut items, 1)?;
        items.push(element(s, budget, depth)?);
    }
    if !s.find_byte(b']') {
        return Err(LlsdError::Invalid(
            "binary LLSD array without its end marker",
        ));
    }
    Ok(Llsd::Array(items))
}

/// `ParseLLSDBinaryMap`: a count, then that many `k`, key length, key bytes
/// and value, then `}`. A repeated key replaces the earlier value in place.
fn map(s: &mut Stream<'_>, budget: &mut Budget, depth: usize) -> Result<Llsd, LlsdError> {
    let count = s.read_i32()?;
    let mut entries = Entries::new();
    for _ in 0..count.max(0) {
        if !s.find_byte(b'k') {
            return Err(LlsdError::Invalid("binary LLSD map without a key marker"));
        }
        let before = budget.used();
        let key = s.read_text(budget)?;
        let key_kept = budget.used().saturating_sub(before);
        budget.charge(MAP_ENTRY_COST)?;
        let before = budget.used();
        let value = element(s, budget, depth)?;
        let value_kept = budget.used().saturating_sub(before);
        entries.insert(budget, key, key_kept, value, value_kept)?;
    }
    if !s.find_byte(b'}') {
        return Err(LlsdError::Invalid("binary LLSD map without its end marker"));
    }
    Ok(Llsd::Map(entries.finish(budget)))
}

/// The value only. Mesh headers and `SerializeLLSDBinary(value, false)` use this.
pub fn to_binary(v: &Llsd) -> Vec<u8> {
    let mut out = Vec::new();
    write(v, &mut out);
    out
}

/// `SerializeLLSDBinary(value, true)`: `<?llsd/binary?>` and a newline, then the value.
pub fn to_binary_framed(v: &Llsd) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER.len() + 1);
    out.extend_from_slice(HEADER);
    out.push(b'\n');
    write(v, &mut out);
    out
}

/// A length or count as OpenMetaverse writes it. A Rust value never holds
/// more than `i32::MAX` items that LLSD could carry; past that the count
/// saturates rather than wrapping.
fn push_count(n: usize, out: &mut Vec<u8>) {
    let n = i32::try_from(n).unwrap_or(i32::MAX);
    out.extend_from_slice(&n.to_be_bytes());
}

fn push_counted(marker: u8, bytes: &[u8], out: &mut Vec<u8>) {
    out.push(marker);
    push_count(bytes.len(), out);
    out.extend_from_slice(bytes);
}

/// `SerializeLLSDBinaryElement`.
fn write(v: &Llsd, out: &mut Vec<u8>) {
    match v {
        Llsd::Undef => out.push(b'!'),
        Llsd::Boolean(b) => out.push(if *b { b'1' } else { b'0' }),
        Llsd::Integer(n) => {
            out.push(b'i');
            out.extend_from_slice(&n.to_be_bytes());
        }
        Llsd::Real(r) => {
            out.push(b'r');
            out.extend_from_slice(&r.to_be_bytes());
        }
        Llsd::Uuid(u) => {
            out.push(b'u');
            out.extend_from_slice(u.as_bytes());
        }
        Llsd::String(text) => push_counted(b's', text.as_bytes(), out),
        Llsd::Binary(bytes) => push_counted(b'b', bytes, out),
        Llsd::Date(ticks) => {
            out.push(b'd');
            out.extend_from_slice(&ticks_to_seconds(*ticks).to_le_bytes());
        }
        Llsd::Uri(text) => push_counted(b'l', text.as_bytes(), out),
        Llsd::Array(items) => {
            out.push(b'[');
            push_count(items.len(), out);
            for item in items {
                write(item, out);
            }
            out.push(b']');
        }
        Llsd::Map(entries) => {
            out.push(b'{');
            push_count(entries.len(), out);
            for (key, value) in entries {
                push_counted(b'k', key.as_bytes(), out);
                write(value, out);
            }
            out.push(b'}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8]) -> Result<(Llsd, usize), LlsdError> {
        from_binary(bytes)
    }

    /// `DeserializeLLSDBinary` throws "Invalid Uri format detected" for a
    /// URI `new Uri(text, UriKind.RelativeOrAbsolute)` refuses (C# probe,
    /// OpenMetaverse a3596616, .NET 10.0.14).
    #[test]
    fn uris_are_checked_as_new_uri_checks_them() {
        let uri = |text: &str| {
            let mut bytes = vec![b'l'];
            bytes.extend_from_slice(&(text.len() as i32).to_be_bytes());
            bytes.extend_from_slice(text.as_bytes());
            bytes
        };
        assert_eq!(
            read(&uri("http://example.test/x")).unwrap().0,
            Llsd::Uri("http://example.test/x".into())
        );
        assert!(read(&uri("https://:example.test/x")).is_err());
        assert_eq!(
            read(&uri("relative/path")).unwrap().0,
            Llsd::Uri("relative/path".into())
        );
    }

    #[test]
    fn headers_are_optional_and_either_form_is_read() {
        let value = [b'i', 0, 0, 0, 5];
        for head in [
            &b""[..],
            b"<?llsd/binary?>\n",
            b"<? llsd/binary ?>\n",
            b"  <?LLSD/Binary?>\r\n",
        ] {
            let mut bytes = head.to_vec();
            bytes.extend_from_slice(&value);
            let (got, used) = read(&bytes).unwrap();
            assert_eq!(got, Llsd::Integer(5), "{head:?}");
            assert_eq!(used, bytes.len(), "{head:?}");
        }
    }

    #[test]
    fn a_header_that_ends_the_input_leaves_its_last_byte_unread() {
        // FindString steps back over the byte after the match even at the end,
        // so the closing '>' is read as a type marker.
        assert!(matches!(
            read(b"<?llsd/binary?>"),
            Err(LlsdError::Invalid(_))
        ));
    }

    #[test]
    fn whitespace_before_any_value_is_skipped_but_not_before_keys() {
        let spaced = b"[\0\0\0\x02 1\n0]";
        assert_eq!(
            read(spaced).unwrap().0,
            Llsd::Array(vec![Llsd::Boolean(true), Llsd::Boolean(false)])
        );
        assert!(read(b"{\0\0\0\x01 k\0\0\0\x01a1}").is_err());
        let value_spaced = read(b"{\0\0\0\x01k\0\0\0\x01a 1}").unwrap().0;
        assert_eq!(value_spaced.get("a"), &Llsd::Boolean(true));
    }

    #[test]
    fn trailing_bytes_are_left_and_counted_out() {
        let (got, used) = read(b"i\0\0\0\x07rest").unwrap();
        assert_eq!(got, Llsd::Integer(7));
        assert_eq!(used, 5);
    }

    #[test]
    fn short_or_negative_lengths_are_errors() {
        assert!(matches!(read(b"i\0\0\0"), Err(LlsdError::Eof)));
        assert!(read(b"s\xff\xff\xff\xff").is_err());
        assert!(matches!(read(b"s\x7f\xff\xff\xff"), Err(LlsdError::Eof)));
        assert!(read(b"").is_err());
        assert!(read(b"z").is_err());
    }

    #[test]
    fn a_negative_count_is_an_empty_container() {
        assert_eq!(
            read(b"[\xff\xff\xff\xff]").unwrap().0,
            Llsd::Array(Vec::new())
        );
        assert_eq!(read(b"{\xff\xff\xff\xff}").unwrap().0, Llsd::new_map());
    }

    #[test]
    fn a_repeated_key_keeps_its_first_position() {
        let bytes =
            b"{\0\0\0\x03k\0\0\0\x01ai\0\0\0\x01k\0\0\0\x01bi\0\0\0\x02k\0\0\0\x01ai\0\0\0\x03}";
        let got = read(bytes).unwrap().0;
        let keys: Vec<&str> = got.as_map().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["a", "b"]);
        assert_eq!(got.get("a"), &Llsd::Integer(3));
    }

    #[test]
    fn invalid_utf8_is_replaced() {
        let got = read(b"s\0\0\0\x02\xc3\x28").unwrap().0;
        assert_eq!(got, Llsd::String("\u{fffd}(".into()));
    }

    #[test]
    fn dates_outside_datetime_are_errors() {
        let mut bytes = vec![b'd'];
        bytes.extend_from_slice(&f64::MAX.to_le_bytes());
        assert!(read(&bytes).is_err());
        let mut bytes = vec![b'd'];
        bytes.extend_from_slice(&(-62_135_596_801.0f64).to_le_bytes());
        assert!(read(&bytes).is_err());
        let mut bytes = vec![b'd'];
        bytes.extend_from_slice(&(-62_135_596_800.0f64).to_le_bytes());
        assert!(read(&bytes).is_ok());
        let mut nan = vec![b'd'];
        nan.extend_from_slice(&f64::NAN.to_le_bytes());
        assert_eq!(read(&nan).unwrap().0, Llsd::Date(0));
    }

    #[test]
    fn nesting_past_the_limit_is_refused() {
        let mut deep = Vec::new();
        for _ in 0..=MAX_DEPTH {
            deep.extend_from_slice(b"[\0\0\0\x01");
        }
        deep.push(b'!');
        deep.extend(std::iter::repeat_n(b']', MAX_DEPTH + 1));
        assert!(matches!(read(&deep), Err(LlsdError::Invalid(_))));
        assert!(read(&deep[5..deep.len() - 1]).is_ok());
    }

    #[test]
    fn a_huge_count_fails_on_the_budget_or_the_input() {
        let mut bytes = b"[\x7f\xff\xff\xff".to_vec();
        bytes.extend(std::iter::repeat_n(b'!', 100));
        assert!(read(&bytes).is_err());
        let mut many = b"[\0\x10\0\0".to_vec();
        many.extend(std::iter::repeat_n(b'!', 0x10_0000));
        many.push(b']');
        assert!(matches!(read(&many), Err(LlsdError::TooLarge)));
        // The local reader keeps the per-byte rule; only the fixed cap goes.
        assert!(matches!(from_binary_local(&many), Err(LlsdError::TooLarge)));
    }

    /// A budget with only `left` bytes still free.
    fn budget_with(left: usize) -> Budget {
        let mut budget = Budget::for_input(0);
        let room = budget.remaining();
        budget.charge(room - left).unwrap();
        budget
    }

    /// An array's buffer is charged as it grows, and its first growth is
    /// to four slots, so a one-element array costs the root and four.
    #[test]
    fn array_buffers_are_charged_as_they_grow() {
        let one = b"[\0\0\0\x01!]";
        assert!(matches!(
            parse(one, budget_with(4 * VALUE_COST)),
            Err(LlsdError::TooLarge)
        ));
        assert!(parse(one, budget_with(5 * VALUE_COST)).is_ok());
    }

    /// `Encoding.UTF8.GetString` turns each invalid sequence into U+FFFD,
    /// three bytes, so a string, URI or map key is charged at the length of
    /// the text it keeps, not at its counted length.
    #[test]
    fn text_is_charged_at_the_length_it_keeps() {
        for raw in [
            &b"plain"[..],
            b"\xff\xfe\xfd",
            b"a\xc3\xa9b",
            b"\xe2\x82",
            b"\xf0\x9f\x98\x80\xf0\x9f",
            b"\xed\xa0\x80x",
        ] {
            assert_eq!(
                lossy_utf8_len(raw),
                String::from_utf8_lossy(raw).len(),
                "{raw:?}"
            );
        }
        let counted = |marker: u8, text: &[u8]| {
            let mut bytes = vec![marker];
            bytes.extend_from_slice(&(text.len() as i32).to_be_bytes());
            bytes.extend_from_slice(text);
            bytes
        };
        let invalid = [0xffu8; 100];
        let string = counted(b's', &invalid);
        let kept = VALUE_COST + 300;
        assert!(matches!(
            parse(&string, budget_with(kept - 1)),
            Err(LlsdError::TooLarge)
        ));
        assert_eq!(
            parse(&string, budget_with(kept)).unwrap().0,
            Llsd::String("\u{fffd}".repeat(100))
        );
        // Five bytes kept, plus the three UTF-16 units `new Uri` walks while
        // the text is checked.
        let uri = counted(b'l', b"a\xffb");
        let kept = VALUE_COST + 5 + 3 * size_of::<u16>();
        assert!(matches!(
            parse(&uri, budget_with(kept - 1)),
            Err(LlsdError::TooLarge)
        ));
        assert_eq!(
            parse(&uri, budget_with(kept)).unwrap().0,
            Llsd::Uri("a\u{fffd}b".into())
        );
        let mut map = vec![b'{', 0, 0, 0, 1];
        map.extend(counted(b'k', &invalid));
        map.extend_from_slice(b"!}");
        let kept = VALUE_COST + 300 + MAP_ENTRY_COST + 4 * size_of::<usize>();
        assert!(matches!(
            parse(&map, budget_with(kept - 1)),
            Err(LlsdError::TooLarge)
        ));
        let (value, _) = parse(&map, budget_with(kept)).unwrap();
        assert!(value.has(&"\u{fffd}".repeat(100)));
    }

    /// C# assigns `osdMap[key] = value` (`BinaryLLSD.cs:350`), so a
    /// repeated key replaces the earlier value. The replaced value, the
    /// repeated key and its entry charge are given back once the new value
    /// is in, so fifty assignments fit the budget two need.
    #[test]
    fn repeated_map_keys_give_back_what_they_replace() {
        let doc = |n: u8| {
            let mut bytes = vec![b'{', 0, 0, 0, n];
            for _ in 0..n {
                bytes.extend_from_slice(b"k\0\0\0\x01ks\0\0\x01\0");
                bytes.extend(std::iter::repeat_n(b's', 256));
            }
            bytes.push(b'}');
            bytes
        };
        let one = VALUE_COST + 1 + MAP_ENTRY_COST + 256 + 4 * size_of::<usize>();
        let two = one + 1 + MAP_ENTRY_COST + 256;
        assert!(parse(&doc(1), budget_with(one)).is_ok());
        assert!(matches!(
            parse(&doc(1), budget_with(one - 1)),
            Err(LlsdError::TooLarge)
        ));
        assert!(matches!(
            parse(&doc(2), budget_with(two - 1)),
            Err(LlsdError::TooLarge)
        ));
        for n in [2, 6, 50] {
            let (got, _) = parse(&doc(n), budget_with(two)).unwrap();
            assert_eq!(got.as_map().map(|m| m.len()), Some(1));
            assert_eq!(got.get("k").as_str().len(), 256);
        }
    }

    #[test]
    fn the_writer_puts_dates_little_endian_and_counts_big_endian() {
        let value = crate::llsd_map! { "d" => Llsd::Date(15_779_342_450_000_000) };
        let bytes = to_binary(&value);
        assert_eq!(&bytes[..5], b"{\0\0\0\x01");
        assert_eq!(&bytes[5..11], b"k\0\0\0\x01d");
        assert_eq!(bytes[11], b'd');
        assert_eq!(
            f64::from_le_bytes(bytes[12..20].try_into().unwrap()),
            1_577_934_245.0
        );
        assert_eq!(to_binary_framed(&Llsd::Undef), b"<?llsd/binary?>\n!");
    }
}

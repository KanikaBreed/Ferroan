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

// Ported to Rust for Ferroan from
//   Source/OpenSim.Server.Base/ServerUtils.cs
//   ParseQueryString, BuildQueryString
//   OpenSim-NGC/OpenSim-Tranquillity @ 713857f10b8e91a639a967d4354a4682b080793c
// The percent-encoding is what System.Web.HttpUtility does when those methods
// call it (UTF-8, space as '+', lowercase hex). That .NET source is not copied.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `ServerUtils.ParseQueryString` and `BuildQueryString`.

use ferroan_diag::{self, HTTP_BUILT_BYTES, HTTP_FIELDS, HTTP_LIST_ITEMS, HTTP_QUERY_BYTES, Kind};
use indexmap::map::Entry;

use crate::error::HttpError;
use crate::value::{Field, FieldMap};
use crate::{MAX_FIELDS, MAX_QUERY_BYTES};

const MAX_LIST_ITEMS: usize = 4096;
const MAX_BUILT_BYTES: usize = 2 * 1024 * 1024;

/// Safe bytes from `HttpUtility.UrlEncode`: RFC 1738 section 4, minus `+`.
fn is_url_safe(byte: u8) -> bool {
    matches!(
        byte,
        b'!' | b'(' | b')' | b'*' | b'-' | b'.' | b'0'..=b'9' | b'A'..=b'Z' | b'_' | b'a'..=b'z'
    )
}

fn url_encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(text.len());
    for &byte in text.as_bytes() {
        if is_url_safe(byte) {
            out.push(byte as char);
        } else if byte == b' ' {
            out.push('+');
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// The length `url_encode` gives `text`, counted without building it.
///
/// A byte that is url-safe is written as itself, a space becomes `+`, and every
/// other byte becomes three, so this is exact rather than a bound. That is what
/// lets `build_query_string` charge a term against the cap before it allocates
/// the encoded term. The charge is the length built so far plus the term, so a
/// count that over-estimates a term does not merely widen the bound: it moves
/// the boundary earlier by the over-estimate and refuses a term whose encoding
/// would have fit. Bounding a term by three times its raw length, which is what
/// encoding can expand to, over-estimates a url-safe item by twice its length
/// and turns down a list that fits.
fn encoded_len(text: &str) -> usize {
    let expanded = text
        .as_bytes()
        .iter()
        .filter(|byte| !is_url_safe(**byte) && **byte != b' ')
        .count();
    text.len() + 2 * expanded
}

fn hex_value(ch: char) -> Option<u32> {
    match ch {
        '0'..='9' => Some(u32::from(ch) - u32::from('0')),
        'a'..='f' => Some(u32::from(ch) - u32::from('a') + 10),
        'A'..='F' => Some(u32::from(ch) - u32::from('A') + 10),
        _ => None,
    }
}

/// `HttpUtility.UrlDecode` on a string: `+` is a space, `%HH` is a UTF-8 byte,
/// `%uXXXX` is a UTF-16 code unit. Invalid `%` sequences stay as text.
///
/// A unit above U+FFFF is kept. `push_unit` takes a `u32` because a character
/// written in the input is already a complete one and is not a surrogate pair
/// to assemble: narrowing it to a `u16` turned U+1F98A into U+F98A, where the
/// pin's `ParseQueryString` returns U+1F98A. The probe that measured this is
/// recorded in [docs/found/Q583.md](../../../docs/found/Q583.md).
pub fn url_decode(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut bytes: Vec<u8> = Vec::new();
    let mut out = String::new();
    let mut pending_high: Option<u32> = None;
    let mut pos = 0;

    let flush_bytes = |bytes: &mut Vec<u8>, out: &mut String| {
        if !bytes.is_empty() {
            out.push_str(&String::from_utf8_lossy(bytes));
            bytes.clear();
        }
    };
    let push_unit =
        |unit: u32, bytes: &mut Vec<u8>, out: &mut String, pending: &mut Option<u32>| {
            flush_bytes(bytes, out);
            if let Some(high) = pending.take() {
                if (0xDC00..=0xDFFF).contains(&unit) {
                    let scalar = 0x1_0000 + (((high - 0xD800) << 10) | (unit - 0xDC00));
                    out.push(char::from_u32(scalar).unwrap_or('\u{FFFD}'));
                    return;
                }
                out.push('\u{FFFD}');
            }
            if (0xD800..=0xDBFF).contains(&unit) {
                *pending = Some(unit);
            } else if (0xDC00..=0xDFFF).contains(&unit) {
                out.push('\u{FFFD}');
            } else {
                out.push(char::from_u32(unit).unwrap_or('\u{FFFD}'));
            }
        };

    while pos < chars.len() {
        let ch = chars[pos];
        if ch == '+' {
            bytes.push(b' ');
            pos += 1;
            continue;
        }
        if ch == '%' && pos + 2 < chars.len() {
            if chars[pos + 1] == 'u' && pos + 5 < chars.len() {
                let digits = [
                    hex_value(chars[pos + 2]),
                    hex_value(chars[pos + 3]),
                    hex_value(chars[pos + 4]),
                    hex_value(chars[pos + 5]),
                ];
                if let [Some(a), Some(b), Some(c), Some(d)] = digits {
                    let unit = (a << 12) | (b << 8) | (c << 4) | d;
                    pos += 6;
                    push_unit(unit, &mut bytes, &mut out, &mut pending_high);
                    continue;
                }
            } else if let (Some(high), Some(low)) =
                (hex_value(chars[pos + 1]), hex_value(chars[pos + 2]))
            {
                bytes.push(((high << 4) | low) as u8);
                pos += 3;
                continue;
            }
        }
        if (ch as u32) < 0x80 {
            bytes.push(ch as u8);
        } else {
            push_unit(ch as u32, &mut bytes, &mut out, &mut pending_high);
        }
        pos += 1;
    }
    flush_bytes(&mut bytes, &mut out);
    if pending_high.is_some() {
        out.push('\u{FFFD}');
    }
    out
}

fn blank(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

pub fn parse_query_string(query: &str) -> Result<FieldMap, HttpError> {
    parse_query_string_limited(query, MAX_QUERY_BYTES, MAX_FIELDS)
}

pub fn parse_query_string_limited(
    query: &str,
    max_bytes: usize,
    max_fields: usize,
) -> Result<FieldMap, HttpError> {
    parse_query(query, max_bytes, max_fields, None)
}

/// Override the item count for one named list in a service form. Other lists
/// keep the normal HTTP limit, and the entire form still has the byte limit.
pub fn parse_query_with_list_limit(
    query: &str,
    key: &str,
    maximum: usize,
    id: &'static str,
) -> Result<FieldMap, HttpError> {
    parse_query(query, MAX_QUERY_BYTES, MAX_FIELDS, Some((key, maximum, id)))
}

fn parse_query(
    query: &str,
    max_bytes: usize,
    max_fields: usize,
    list_limit: Option<(&str, usize, &'static str)>,
) -> Result<FieldMap, HttpError> {
    if query.len() > max_bytes {
        ferroan_diag::refuse(
            HTTP_QUERY_BYTES,
            Kind::Hard,
            max_bytes as u64,
            query.len() as u64,
            "query",
        );
        return Err(HttpError::Limit {
            what: "query",
            limit: max_bytes,
            got: query.len(),
        });
    }
    let mut result = FieldMap::new();
    if query.is_empty() {
        return Ok(result);
    }
    for term in query.split('&') {
        let parts: Vec<&str> = term.split('=').collect();
        if parts.is_empty() || blank(parts[0]) {
            continue;
        }
        let mut name = url_decode(parts[0]);
        let item = if parts.len() > 1 && !blank(parts[1]) {
            url_decode(parts[1])
        } else {
            String::new()
        };
        if let Some(bare) = name.strip_suffix("[]") {
            if bare.is_empty() {
                continue;
            }
            let (maximum, id) = list_limit
                .filter(|(key, _, _)| *key == bare)
                .map_or((MAX_LIST_ITEMS, HTTP_LIST_ITEMS), |(_, n, id)| (n, id));
            name.truncate(bare.len());
            let fields = result.len();
            let field = match result.entry(name) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => {
                    if fields >= max_fields {
                        ferroan_diag::refuse(
                            HTTP_FIELDS,
                            Kind::Hard,
                            max_fields as u64,
                            (fields + 1) as u64,
                            "query",
                        );
                        return Err(HttpError::Limit {
                            what: "query fields",
                            limit: max_fields,
                            got: fields + 1,
                        });
                    }
                    entry.insert(Field::List(Vec::new()))
                }
            };
            let Field::List(list) = field else { continue };
            if list.len() >= maximum {
                let observed = list.len() + 1;
                ferroan_diag::refuse(id, Kind::Hard, maximum as u64, observed as u64, "query");
                return Err(HttpError::Limit {
                    what: "query list",
                    limit: maximum,
                    got: observed,
                });
            }
            list.push(item);
        } else if !result.contains_key(&name) {
            if result.len() >= max_fields {
                ferroan_diag::refuse(
                    HTTP_FIELDS,
                    Kind::Hard,
                    max_fields as u64,
                    (result.len() + 1) as u64,
                    "query",
                );
                return Err(HttpError::Limit {
                    what: "query fields",
                    limit: max_fields,
                    got: result.len() + 1,
                });
            }
            result.insert(name, Field::Str(item));
        }
    }
    Ok(result)
}

pub fn build_query_string(fields: &FieldMap) -> Result<String, HttpError> {
    let mut out = String::new();
    for (key, value) in fields {
        match value {
            Field::List(items) => {
                // Charged per item, not per field: one list can hold every
                // item `http.list-items` allows, and a field-level check
                // would let the whole list past the cap before it ran. Charged
                // before the term is encoded rather than after it is appended,
                // because `url_encode` allocates the whole encoded term: a cap
                // tested after the append bounds the result and not the work.
                // `encoded_len` is exact, so nothing that fits is refused and
                // the length reported is the one the append would reach. The
                // key is encoded once for the whole list, so its own length is
                // charged ahead of the first item's — the same number the first
                // iteration charges, so the two cannot disagree — and an empty
                // list writes nothing and is charged nothing.
                if let Some(first) = items.first() {
                    over_built_budget(
                        out.len()
                            + encoded_len(key)
                            + "[]=".len()
                            + encoded_len(first)
                            + usize::from(!out.is_empty()),
                    )?;
                }
                let encoded_key = url_encode(key);
                for item in items {
                    let projected = out.len()
                        + encoded_key.len()
                        + "[]=".len()
                        + encoded_len(item)
                        + usize::from(!out.is_empty());
                    over_built_budget(projected)?;
                    if !out.is_empty() {
                        out.push('&');
                    }
                    out.push_str(&encoded_key);
                    out.push_str("[]=");
                    out.push_str(&url_encode(item));
                }
            }
            Field::Map(map) => {
                // The JSON is built before its length can be charged, which is
                // the residual the `http.built-bytes` row of `docs/LIMITS.md`
                // records: its size is the map's own. `parse_query_string`
                // builds no map at all, so the deepest one an outside input
                // reaches here is a reply's, bounded by `http.xml-chars` and
                // `http.xml-depth`. Both encodes of it are charged before they
                // allocate.
                let json = write_json_map(map);
                let mut projected = out.len() + encoded_len(key) + "=".len() + encoded_len(&json);
                if !out.is_empty() {
                    projected += 1;
                }
                over_built_budget(projected)?;
                if !out.is_empty() {
                    out.push('&');
                }
                out.push_str(&url_encode(key));
                out.push('=');
                out.push_str(&url_encode(&json));
            }
            Field::Null => return Err(HttpError::Query("null value")),
            other => {
                let text = other
                    .csharp_text()
                    .ok_or(HttpError::Query("unsupported value"))?;
                // Charged before either term is encoded, and an empty value
                // takes no `=` and no encoded value, so the projection leaves
                // both out rather than charging for text that is not written.
                let mut projected = out.len() + encoded_len(key);
                if !out.is_empty() {
                    projected += 1;
                }
                if !text.is_empty() {
                    projected += "=".len() + encoded_len(&text);
                }
                over_built_budget(projected)?;
                if !out.is_empty() {
                    out.push('&');
                }
                out.push_str(&url_encode(key));
                if !text.is_empty() {
                    out.push('=');
                    out.push_str(&url_encode(&text));
                }
            }
        }
        // A backstop, not the bound. Every arm above charges the exact length
        // it is about to append, so this cannot fire while they stay exact; it
        // is here so an arm added without a charge still cannot pass the cap.
        over_built_budget(out.len())?;
    }
    Ok(out)
}

/// Refuse a built query past `MAX_BUILT_BYTES`, and report it.
///
/// `length` is the length the query would have. Every arm of
/// `build_query_string` projects it before it allocates the term, so it is the
/// same number the append would have reached and a refusal reports what the
/// built query would have been either way.
///
/// `BuildQueryString` appends to a `StringBuilder` with no limit of its own;
/// this is Ferroan's, and it is `http.built-bytes`. A `Field::Map` value is
/// written to JSON before its length can be charged, so that one intermediate
/// is built at the size of the map's own content, and recorded as a residual in
/// the `http.built-bytes` row of `docs/LIMITS.md` while both of its encodes are
/// charged before they allocate. The size is bounded where the map comes from:
/// a reply's map is bounded by `http.xml-chars` and `http.xml-depth`, and
/// `parse_query_string` builds no map at all.
fn over_built_budget(length: usize) -> Result<(), HttpError> {
    if length > MAX_BUILT_BYTES {
        ferroan_diag::refuse(
            HTTP_BUILT_BYTES,
            Kind::Hard,
            MAX_BUILT_BYTES as u64,
            length as u64,
            "built query",
        );
        return Err(HttpError::Limit {
            what: "built query",
            limit: MAX_BUILT_BYTES,
            got: length,
        });
    }
    Ok(())
}

/// Compact JSON for a nested dictionary. LitJson's `ToJson` is what
/// `BuildQueryString` calls. Spaces are not inserted. Strings escape quotes,
/// backslashes and controls; other characters are written as themselves.
fn write_json_map(map: &FieldMap) -> String {
    let mut out = String::from("{");
    let mut first = true;
    for (key, value) in map {
        if !first {
            out.push(',');
        }
        first = false;
        write_json_string(&mut out, key);
        out.push(':');
        write_json_field(&mut out, value);
    }
    out.push('}');
    out
}

fn write_json_field(out: &mut String, value: &Field) {
    match value {
        Field::Null => out.push_str("null"),
        Field::Bool(true) => out.push_str("true"),
        Field::Bool(false) => out.push_str("false"),
        Field::Int(number) => out.push_str(&number.to_string()),
        Field::Str(text) | Field::Uuid(text) => write_json_string(out, text),
        Field::List(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_json_string(out, item);
            }
            out.push(']');
        }
        Field::Map(map) => out.push_str(&write_json_map(map)),
    }
}

fn write_json_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                out.push_str(&format!("\\u{code:04x}", code = ch as u32));
            }
            ch => out.push(ch),
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::{encoded_len, url_encode};

    /// `encoded_len` is what `url_encode` produces, counted instead of built.
    ///
    /// The cap is charged against `encoded_len` before a term is allocated, so a
    /// count that disagreed with the encoder would refuse queries that fit or
    /// let one past the cap. Space is in the set because `url_encode` writes it
    /// as a single `+` and not as three bytes, and the astral characters are in
    /// it because each is four bytes that are not url-safe.
    #[test]
    fn the_counted_length_is_the_encoded_length() {
        for text in [
            "",
            "a",
            " ",
            "+",
            "%",
            "a b",
            "  ",
            "!!()-._",
            "~*!()'<>{}}",
            "a\tb",
            "%20",
            "éü",
            "\u{1F98A}",
        ] {
            assert_eq!(
                encoded_len(text),
                url_encode(text).len(),
                "{text:?} counted as {} and encoded to {}",
                encoded_len(text),
                url_encode(text).len()
            );
        }
    }

    /// The three things `url_encode` does differently, counted the same way: a
    /// safe byte is itself, `!` is safe and `~` is not, and a space is one `+`.
    #[test]
    fn the_count_separates_safe_unsafe_and_space() {
        assert_eq!(encoded_len("z"), 1);
        assert_eq!(encoded_len("z!"), 2);
        assert_eq!(encoded_len("z~"), 4);
        assert_eq!(encoded_len("z "), 2);
        assert_eq!(encoded_len("\u{1F98A}"), 12);
    }
}

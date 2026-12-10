// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The server side of the Robust XML-RPC surface: a `methodCall` in, a
//! `methodResponse` out.
//!
//! Written for Ferroan from the XML-RPC specification (xmlrpc.com) and the
//! dispatch of
//! `Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs`
//! (`HandleXmlRpcRequests`, the `-32603` handler fault and the
//! `Requested method [X] not found` fault) at
//! OpenSim-NGC/OpenSim-Tranquillity @
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`. Tranquillity's XML-RPC
//! library ships only as `Library/xmlrpc.dll`
//! (`Nwc.XmlRpc.XmlRpcRequestDeserializer`, `XmlRpcResponseSerializer`,
//! `XmlRpcResponse.SetFault`, `XmlRpcErrorCodes`); its code is not copied.
//! The shapes here are checked against that assembly's output by
//! `tools/login-oracle` (`fixtures/login`), the way `tools/bot/src/xmlrpc.rs`
//! checks its client half.
//!
//! A reply's struct members are written in ordinal key order. The live
//! server enumerates a `Hashtable` in a per-process order because .NET
//! randomizes string hashes, so the fixture order is the oracle's
//! normalization (`tools/login-oracle/README.md`), not the live byte order;
//! the fold that compares against a live server is P1.13g.
//!
//! Strings are escaped the way an unformatted `XmlTextWriter` writes them,
//! which the round-two probe recorded byte for byte (`docs/found/Q36a.md`):
//! `&`, `<` and `>` as entities; the characters XML 1.0 does not allow in
//! content — `0x00` to `0x08`, `0x0B`, `0x0C` and `0x0E` to `0x1F` — as
//! uppercase hexadecimal references with no padding (`&#x0;`, `&#xB;`,
//! `&#x1F;`); and everything else as written, the carriage return, tab,
//! line feed, `0x7F` and the no-break space included
//! (`fault-set-login-level-escapes.xml` records the writer's own text for a
//! level carrying all of them). The five predefined entities of
//! [`ferroan_llsd::xml::escape`] would over-escape a `'` inside content;
//! the recorded cast fault (`fault-login-bad-param.xml`) carries
//! `'System.String'` and tells the two apart.
//!
//! The decode arms carry the grammar `fixtures/login`'s recordings carry:
//! `<i4>` and `<int>` parse their text with [`parse_int32`], the
//! `Int32.Parse` grammar, and `<boolean>` runs that same grammar into the
//! narrower Int16 range `request-integers.json`'s overflow rows name — a
//! `<boolean>` whose integer is neither 0 nor 1 lands in the parameter as
//! its own text (`"02"` is the String `"02"`), and word-bools like `true`
//! are decode failures. `<double>`
//! trims with the parsers' own white and NUL tail, and the pinned grammar
//! agrees everywhere but the comma-grouped thousands its comment and
//! `docs/found/Q36a.md` record; the writer spells a `Real` the way the
//! probe and `reply-doubles.xml` recorded. No login call carries a `Real`.
//!
//! A `<string>` of the ASCII whites only — space, tab, line feed, carriage
//! return — or a bare empty `<value>` is the CLR `null`: `request-types.json`
//! records `empty`, `sp` and `bareempty` as type `null` while `pad` keeps
//! `" a "` with its spaces, and `request-strings.json` maps the rule's whole
//! extent — VT, FF, NEL, the no-break space and the other Unicode whites
//! read as String, not null. And
//! `dateTime.iso8601` carries only the compact `yyyyMMddTHH:mm:ss` form the
//! deserializer's own format string accepts — a dashed date is a decode
//! failure, which the dispatch answers the 404 it answers. A `Date`'s
//! [`XmlValue::clr_string`] is the en-US `ToString()` the probe records for
//! a fixed instant, the narrow no-break space before AM and PM included.

use std::fmt::Write as _;

use base64::Engine as _;
use ferroan_llsd::xml::{self, Element};
use indexmap::IndexMap;

/// The fault code `BaseHttpServer` sets when a registered method throws.
pub const INTERNAL_ERROR_CODE: i32 = -32603;

/// `XmlRpcErrorCodes.SERVER_ERROR_METHOD`, the code of the
/// `Requested method [X] not found` fault. Recorded in
/// `fixtures/login/fault-method-not-found.xml` from the pinned assembly.
pub const METHOD_NOT_FOUND_CODE: i32 = -32601;

/// The two ways `Int32.Parse` refuses a string, each answering the
/// runtime's own text. The XML-RPC decode arms use them because the pinned
/// deserializer feeds `<i4>` and `<int>` text to `Int32.Parse`, and the
/// `<boolean>` arm the same grammar at the Int16 range
/// `request-integers.json` names; the login handlers turn them into the
/// recorded `FormatException` and
/// `OverflowException` faults, and the login config reads use them for
/// Nini's `GetInt`, whose failures the probe showed are the same two
/// exceptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Int32Error {
    /// `FormatException`: `The input string 'X' was not in a correct format.`
    Format,
    /// `OverflowException`: `Value was either too large or too small for an Int32.`
    Overflow,
}

/// The white `Int32.Parse` skips at the front and the back of a value: the
/// six ASCII controls and the space, and nothing else. This is not
/// `char::is_whitespace`: the `docs/found/Q28c.md` probe ran the pin's
/// parses over U+0085, U+00A0, U+1680, U+2000 to U+200A, U+2028, U+2029,
/// U+202F, U+205F and U+3000 and the pin refused every one, and the Q36a
/// re-run on the oracle's runtime refused U+0085, U+00A0 and U+3000 over
/// `Int32.Parse` itself (`fixtures/login/fault-set-login-level-nbsp.xml`
/// records the wire case). The estate parser in `ferroan-services`
/// (`inventory::pgsql`) carries the same set.
const PIN_WHITE: &[char] = &['\t', '\n', '\x0B', '\x0C', '\r', ' '];

/// The trim both pinned parses run: [`PIN_WHITE`] from the front, NULs
/// from the back, then [`PIN_WHITE`] from the back again. The NUL step
/// runs before the closing white because the runtime's rule is a NUL
/// before white refuses. The recorded rows are [`parse_int32`]'s doc and
/// matrix test, `fixtures/login/request-integers.json` for the wire's
/// `Int32.Parse` and `Int16.Parse` grammar, and
/// `fixtures/login/request-doubles.json` for `Double.Parse`.
fn pin_trim(text: &str) -> &str {
    text.trim_start_matches(PIN_WHITE)
        .trim_end_matches('\0')
        .trim_end_matches(PIN_WHITE)
}

/// `Int32.Parse` under the default `NumberStyles.Integer`: leading and
/// trailing white from [`PIN_WHITE`], one optional sign, ASCII digits — no
/// group separator (`fixtures/login/fault-set-login-level-groups.xml`
/// records the `FormatException` for `"1,000"`) — and the i32 range
/// (`fault-set-login-level-overflow.xml`).
///
/// The tail is the runtime's rule and not a trim set: after the digits it
/// skips trailing white and then requires everything left to be NUL, so
/// `"7\0"`, `"7\0\0"` and `"7 \0"` answer 7 while `"7\0 "` answers the
/// `FormatException` — a NUL before white refuses. The trims run NUL-first
/// for that reason, as the estate parser's `parsed` does. A leading or
/// interior NUL is never skipped. The pinned deserializer reaches the same
/// grammar on the wire through `&#0;` references:
/// `fixtures/login/request-integers.json` records `<i4>42&#0;</i4>`
/// answering 42 and `<i4>42&#0; </i4>` and `<i4>&#0; 42</i4>` answering
/// the `FormatException`, which is what makes the tail rule observable
/// beyond the unit matrix.
pub fn parse_int32(text: &str) -> Result<i32, Int32Error> {
    let trimmed = pin_trim(text);
    let (negative, digits) = match trimmed.as_bytes().first() {
        Some(b'+') => (false, &trimmed[1..]),
        Some(b'-') => (true, &trimmed[1..]),
        _ => (false, trimmed),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Int32Error::Format);
    }
    let mut magnitude: i64 = 0;
    for b in digits.bytes() {
        magnitude = magnitude
            .checked_mul(10)
            .and_then(|value| value.checked_add(i64::from(b - b'0')))
            .ok_or(Int32Error::Overflow)?;
    }
    let limit: i64 = if negative { 1 << 31 } else { (1 << 31) - 1 };
    if magnitude > limit {
        return Err(Int32Error::Overflow);
    }
    Ok(match (negative, magnitude) {
        // i32::MIN has no positive counterpart to negate.
        (true, value) if value == 1 << 31 => i32::MIN,
        (true, value) => -(value as i32),
        (false, value) => value as i32,
    })
}

/// One decoded XML-RPC value, carrying the CLR type
/// `XmlRpcRequestDeserializer` produces for it. The type names feed the
/// `Unable to cast object of type 'X' to type 'Y'.` fault text; `clr_string`
/// is what the handlers' `.ToString()` sees.
#[derive(Debug, Clone, PartialEq)]
pub enum XmlValue {
    /// `System.String`.
    Text(String),
    /// `System.Int32`, from `<i4>` or `<int>`.
    Int(i32),
    /// `System.Double`, from `<double>`.
    Real(f64),
    /// `System.Boolean`, from `<boolean>`.
    Bool(bool),
    /// `System.Byte[]`, from `<base64>`.
    Binary(Vec<u8>),
    /// `System.DateTime`, from `<dateTime.iso8601>`; the text as sent.
    /// [`XmlValue::clr_string`] formats it the way the recorded probe does.
    Date(String),
    /// A `<nil/>`: the CLR `null` the handler's null checks see.
    Nil,
    /// `System.Collections.ArrayList`, from `<array>`.
    Array(Vec<XmlValue>),
    /// `System.Collections.Hashtable`, from `<struct>`. Members keep the
    /// wire order here; the reply serializer writes them in ordinal order.
    Struct(IndexMap<String, XmlValue>),
}

impl XmlValue {
    /// The CLR type name the deserializer's value carries.
    pub fn clr_type(&self) -> &'static str {
        match self {
            Self::Text(_) => "System.String",
            Self::Int(_) => "System.Int32",
            Self::Real(_) => "System.Double",
            Self::Bool(_) => "System.Boolean",
            Self::Binary(_) => "System.Byte[]",
            Self::Date(_) => "System.DateTime",
            Self::Nil => "null",
            Self::Array(_) => "System.Collections.ArrayList",
            Self::Struct(_) => "System.Collections.Hashtable",
        }
    }

    /// What `.ToString()` returns for this value. A `Nil` never reaches it:
    /// the handlers null-check before they stringify. `Real` spells as the
    /// pinned `.NET 10` text does — [`double_text`] carries the recorded
    /// rule and `fixtures/login/reply-doubles.xml` the recorded bytes — so
    /// a stringified member a reply quotes is the pin's own text.
    pub fn clr_string(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Int(number) => number.to_string(),
            Self::Real(number) => double_text(*number),
            Self::Bool(flag) => {
                if *flag {
                    "True".to_string()
                } else {
                    "False".to_string()
                }
            }
            // An array's and a hashtable's ToString is the type name; the
            // elements are not joined.
            Self::Binary(_) => "System.Byte[]".to_string(),
            Self::Array(_) => "System.Collections.ArrayList".to_string(),
            Self::Struct(_) => "System.Collections.Hashtable".to_string(),
            Self::Date(text) => date_text(text),
            Self::Nil => String::new(),
        }
    }

    /// A struct with the given members, in the given order.
    pub fn struct_of(members: Vec<(String, XmlValue)>) -> Self {
        Self::Struct(members.into_iter().collect())
    }

    /// The member `name`, or `None` when the value is not a struct or the
    /// key is absent. A `<nil/>` member is `Some(Nil)`, the CLR null the
    /// pin's `!= null` checks see.
    pub fn member(&self, name: &str) -> Option<&XmlValue> {
        match self {
            Self::Struct(members) => members.get(name),
            _ => None,
        }
    }

    /// Whether the value is a struct holding `name`. The pin's
    /// `ContainsKey` and `Contains` on a `Hashtable`.
    pub fn has(&self, name: &str) -> bool {
        self.member(name).is_some()
    }
}

/// A decoded `methodCall`: the method name and the `<param>` values in wire
/// order. `BaseHttpServer` appends the caller endpoint, the request URL and
/// the `X-Forwarded-For` header as params [1] to [3] before a handler sees
/// the call; those are the HTTP layer's, not this decoder's.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub method: String,
    pub params: Vec<XmlValue>,
}

/// A reply: one parameter, or the fault `SetFault` writes. Tranquillity's
/// `xmlrpc.dll` writes a fault as an ordinary parameter, a struct of exactly
/// `faultCode` and `faultString` (TB257), not a `<fault>` element.
#[derive(Debug, Clone, PartialEq)]
pub enum ReplyBody {
    Param(XmlValue),
    Fault { code: i32, message: String },
}

impl ReplyBody {
    /// The fault `BaseHttpServer` writes when a registered method throws.
    pub fn handler_fault(method: &str, address: &str, message: &str) -> Self {
        Self::Fault {
            code: INTERNAL_ERROR_CODE,
            message: handler_fault_message(method, address, message),
        }
    }

    /// The fault `BaseHttpServer` writes for a method nobody registered.
    pub fn method_not_found(method: &str) -> Self {
        Self::Fault {
            code: METHOD_NOT_FOUND_CODE,
            message: method_not_found_message(method),
        }
    }
}

/// `BaseHttpServer.cs` 1251: the exception text of a registered method that
/// threw. The address is the connection's own, never the forwarded-for one.
pub fn handler_fault_message(method: &str, address: &str, message: &str) -> String {
    format!("Requested method [{method}] from {address} threw exception: {message}")
}

/// `BaseHttpServer.cs` 1267: the text of the not-found fault.
pub fn method_not_found_message(method: &str) -> String {
    format!("Requested method [{method}] not found")
}

/// The bytes `XmlRpcResponseSerializer` writes into an unformatted
/// `XmlTextWriter` on `UTF8NoBOM`: the declaration, then the response, with
/// struct members in ordinal key order.
pub fn serialize_reply(body: &ReplyBody) -> Vec<u8> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"utf-8\"?><methodResponse>");
    match body {
        ReplyBody::Param(value) => write_param(&mut out, value),
        ReplyBody::Fault { code, message } => {
            let fault = XmlValue::struct_of(vec![
                ("faultCode".into(), XmlValue::Int(*code)),
                ("faultString".into(), XmlValue::Text(message.clone())),
            ]);
            write_param(&mut out, &fault);
        }
    }
    out.push_str("</methodResponse>");
    out.into_bytes()
}

fn write_param(out: &mut String, value: &XmlValue) {
    out.push_str("<params><param><value>");
    write_value(out, value);
    out.push_str("</value></param></params>");
}

fn write_value(out: &mut String, value: &XmlValue) {
    match value {
        XmlValue::Text(text) => {
            out.push_str("<string>");
            escape_text(text, out);
            out.push_str("</string>");
        }
        XmlValue::Int(number) => {
            let _ = write!(out, "<i4>{number}</i4>");
        }
        XmlValue::Real(number) => {
            out.push_str("<double>");
            out.push_str(&double_text(*number));
            out.push_str("</double>");
        }
        XmlValue::Bool(flag) => {
            out.push_str(if *flag {
                "<boolean>1</boolean>"
            } else {
                "<boolean>0</boolean>"
            });
        }
        XmlValue::Binary(bytes) => {
            out.push_str("<base64>");
            out.push_str(&base64::engine::general_purpose::STANDARD.encode(bytes));
            out.push_str("</base64>");
        }
        XmlValue::Date(text) => {
            out.push_str("<dateTime.iso8601>");
            escape_text(text, out);
            out.push_str("</dateTime.iso8601>");
        }
        XmlValue::Nil => out.push_str("<nil/>"),
        XmlValue::Array(items) => {
            out.push_str("<array><data>");
            for item in items {
                out.push_str("<value>");
                write_value(out, item);
                out.push_str("</value>");
            }
            out.push_str("</data></array>");
        }
        XmlValue::Struct(members) => {
            // The oracle's ordinal rule: the live Hashtable order is a
            // per-process randomization, and the fixtures fold it away.
            let mut keys: Vec<&String> = members.keys().collect();
            keys.sort_unstable();
            out.push_str("<struct>");
            for key in keys {
                out.push_str("<member><name>");
                escape_text(key, out);
                out.push_str("</name><value>");
                write_value(out, &members[key]);
                out.push_str("</value></member>");
            }
            out.push_str("</struct>");
        }
    }
}

/// The pinned `.NET 10` `System.Double` spelling, the serializer's and
/// `ToString()`'s alike, recorded row for row by the probe and byte for
/// byte by `fixtures/login/reply-doubles.xml`: `NaN`, `Infinity`,
/// `-Infinity` and the signed zeros as words; otherwise the shortest
/// round-trip digits — the digits Rust's `{:e}` produces — in the fixed
/// form while the exponent runs from -4 to 16 and in the `E±NN` form
/// outside it, the exponent two digits at least and no dot for a single
/// mantissa digit. The probe recorded both halves of the boundary:
/// `1000000000000000` and `10000000000000000` fixed, `1E+17` past it,
/// `0.0001` fixed and `1E-05` below. One divergence the fixture cannot
/// carry: when two equally short spellings are equidistant from the true
/// value — the double at `1000000000000000.25` — .NET's digit algorithm
/// and Rust's pick different last digits; both round-trip to the same
/// double, and `docs/found/Q36a.md` records the row.
fn double_text(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if value == 0.0 {
        return if value.is_sign_negative() { "-0" } else { "0" }.to_string();
    }
    // `format!("{:e}")` always carries the separator and an integer
    // exponent for a finite non-zero value; the fallback exists because
    // the workspace denies the panicking combinators, and it degrades to
    // `Display` rather than panic on a reply path.
    let expanded = format!("{:e}", value);
    let split = expanded.split_once('e').and_then(|(mantissa, exponent)| {
        exponent
            .parse::<i32>()
            .ok()
            .map(|exponent| (mantissa, exponent))
    });
    let Some((mantissa, exponent)) = split else {
        return value.to_string();
    };
    let negative = mantissa.starts_with('-');
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    if (-4..17).contains(&exponent) {
        let mut out = String::new();
        if negative {
            out.push('-');
        }
        if exponent >= 0 {
            let whole = exponent as usize + 1;
            if digits.len() > whole {
                out.push_str(&digits[..whole]);
                out.push('.');
                out.push_str(&digits[whole..]);
            } else {
                out.push_str(&digits);
                for _ in digits.len()..whole {
                    out.push('0');
                }
            }
        } else {
            out.push_str("0.");
            for _ in 0..(-exponent as usize) - 1 {
                out.push('0');
            }
            out.push_str(&digits);
        }
        out
    } else {
        let mut out = String::new();
        if negative {
            out.push('-');
        }
        out.push_str(&digits[..1]);
        if digits.len() > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        let magnitude = exponent.unsigned_abs();
        if magnitude < 10 {
            let _ = write!(out, "E{}0{magnitude}", if exponent < 0 { '-' } else { '+' });
        } else {
            let _ = write!(out, "E{}{magnitude}", if exponent < 0 { '-' } else { '+' });
        }
        out
    }
}

/// The escapes an unformatted `XmlTextWriter` writes into content, recorded
/// byte for byte by the round-two probe (`docs/found/Q36a.md`): the three
/// structural entities; the characters XML 1.0 does not allow in content —
/// `0x00` to `0x08`, `0x0B`, `0x0C` and `0x0E` to `0x1F` — as uppercase
/// hexadecimal references with no padding (`&#x0;`, `&#xB;`, `&#x1F;`); and
/// everything else as written, the carriage return, tab, line feed, `0x7F`
/// and the no-break space included.
fn escape_text(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c if (c as u32) < 0x20 && c != '\t' && c != '\n' && c != '\r' => {
                let _ = write!(out, "&#x{:X};", c as u32);
            }
            _ => out.push(c),
        }
    }
}

/// `BaseHttpServer.HandleXmlRpcRequests` decodes the body with
/// `XmlRpcRequestDeserializer` and answers a 404 with no body when that
/// throws; the caller turns a decode failure into that 404.
#[derive(Debug, thiserror::Error)]
pub enum XmlRpcError {
    #[error("xml: {0}")]
    Xml(#[from] xml::XmlError),
    #[error("xmlrpc: {0}")]
    Bad(&'static str),
}

/// Decode a `methodCall` body. The document parser bounds nesting at
/// `llsd.xml-depth`; the caller bounds the body itself (`http.post-body`).
pub fn parse_call(bytes: &[u8]) -> Result<Call, XmlRpcError> {
    let root = xml::parse(bytes)?;
    if root.name != "methodCall" {
        return Err(XmlRpcError::Bad("the root element is not methodCall"));
    }
    let method = root
        .child("methodName")
        .map(|element| element.text())
        .unwrap_or_default();
    let mut params = Vec::new();
    if let Some(parameters) = root.child("params") {
        for param in parameters.elements() {
            if param.name != "param" {
                return Err(XmlRpcError::Bad("a params child is not param"));
            }
            let value = param
                .child("value")
                .ok_or(XmlRpcError::Bad("a param has no value"))?;
            params.push(parse_value(value)?);
        }
    }
    Ok(Call { method, params })
}

/// The deserializer's string rule as `request-strings.json` maps its
/// extent: the empty text and a text of the ASCII whites — space, tab, line
/// feed and carriage return — are the CLR `null` (`empty`, `sp` and
/// `bareempty` in `request-types.json`; the one-character rows and the
/// `" \r "` mix in `request-strings.json`), and any other text is kept as
/// written (the `pad` member records `" a "` with its spaces). The pinned
/// rule stops at the ASCII set: VT, FF, NEL, the no-break space, U+1680,
/// U+2000, U+2028, U+2029, U+202F, U+205F and U+3000 each record
/// `System.String`, and so does NUL — round 9's recording narrowed the
/// Unicode-wide white property this arm used to read, which took those
/// characters for `null` where the pin reads a String. An empty
/// `<string>` therefore fails the handlers' `!= null` checks exactly as
/// `<nil/>` does.
fn string_value(text: String) -> XmlValue {
    if text.chars().all(|c| matches!(c, ' ' | '\t' | '\n' | '\r')) {
        XmlValue::Nil
    } else {
        XmlValue::Text(text)
    }
}

/// The compact `yyyyMMdd\THH:mm:ss` form `xmlrpc.dll`'s deserializer
/// accepts — the format string its assembly carries — and no other: a
/// dashed ISO-8601 date throws in the deserializer, and `BaseHttpServer`
/// answers the 404 a decode failure answers. The ranges are the `DateTime`
/// ones, February's included.
fn date_fields(text: &str) -> Option<(u32, u32, u32, u32, u32, u32)> {
    let bytes = text.as_bytes();
    if bytes.len() != 17 || bytes[8] != b'T' || bytes[11] != b':' || bytes[14] != b':' {
        return None;
    }
    let groups = [&bytes[0..8], &bytes[9..11], &bytes[12..14], &bytes[15..17]];
    if !groups.into_iter().flatten().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: u32 = text[0..4].parse().ok()?;
    let month: u32 = text[4..6].parse().ok()?;
    let day: u32 = text[6..8].parse().ok()?;
    let hour: u32 = text[9..11].parse().ok()?;
    let minute: u32 = text[12..14].parse().ok()?;
    let second: u32 = text[15..17].parse().ok()?;
    if !(1..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || day == 0
        || day > days_in_month(year, month)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return None;
    }
    Some((year, month, day, hour, minute, second))
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}

/// Decode one `<value>` element. Text with no type element is a string.
fn parse_value(value: &Element) -> Result<XmlValue, XmlRpcError> {
    let Some(typed) = value.elements().next() else {
        return Ok(string_value(value.text()));
    };
    if value.elements().count() != 1 {
        return Err(XmlRpcError::Bad("a value has more than one child"));
    }
    let text = typed.text();
    Ok(match typed.name.as_str() {
        "string" => string_value(text),
        // The grammar and the range the recording carries over both
        // members, row for row the same: `request-integers.json`.
        "i4" | "int" => XmlValue::Int(
            parse_int32(&text).map_err(|_| XmlRpcError::Bad("an i4 that is not an integer"))?,
        ),
        // The deserializer parses this arm's text as an Int16 and not the
        // Int32 the two integer arms use: the recording's overflow rows
        // name the type, "too large or too small for an Int16" for
        // <boolean> against "for an Int32" for <i4> and <int>, and carry
        // 32767 and -32768 read at the range's ends and 32768 and -32769
        // refused. Inside it 0 and 1 are the Booleans, every other integer
        // lands in the parameter as its own text ("02" is the String "02",
        // " 2 " keeps its spaces) and a text the parse refuses — a
        // word-bool included — is the decode failure the dispatch answers
        // 404, as the pin's throw is. Outside it the pin's
        // OverflowException is the same decode failure: `XmlRpcError`
        // carries no overflow kind, so the wire sees one refusal for both.
        // `fixtures/login/request-integers.json` carries every row and
        // `the_integer_and_boolean_grammar_matches_the_recording` replays
        // it.
        "boolean" => match parse_int32(&text) {
            Ok(value) if i16::try_from(value).is_ok() => match value {
                0 => XmlValue::Bool(false),
                1 => XmlValue::Bool(true),
                _ => XmlValue::Text(text),
            },
            _ => return Err(XmlRpcError::Bad("a boolean that is not an integer")),
        },
        // The grammar the recording carries: [`pin_trim`]'s white and NUL
        // tail, then the pinned words - the whole word `infinity` in any
        // case with either sign, and the whole word `nan`, which Rust's
        // float parse also reads, keeping the sign of `-NaN` where the
        // pin canonicalises - a sign the serializer never writes - and
        // then Rust's parse, which agrees
        // with `Double.Parse` on the overflow to infinity, the underflow
        // to zero, the dot forms, the sign and the hex, currency,
        // space-grouped and empty refusals. Two things are recorded and
        // handled here: the abbreviations `inf` and friends in any case,
        // which Rust's parse reads and the pin refuses with a
        // FormatException, are refused before the parse; and the
        // comma-grouped thousands the pin reads ("1,5" is 15) and this
        // arm refuses - the one kept divergence.
        // `fixtures/login/request-doubles.json` carries every row and
        // `the_double_grammar_matches_the_recording` replays it. No login
        // call carries a Real; the first surface that puts one on the wire
        // matches the pinned grammar then.
        "double" => {
            let trimmed = pin_trim(&text);
            if trimmed
                .trim_start_matches(['+', '-'])
                .eq_ignore_ascii_case("inf")
            {
                return Err(XmlRpcError::Bad("a double that is not a number"));
            }
            XmlValue::Real(
                trimmed
                    .parse()
                    .map_err(|_| XmlRpcError::Bad("a double that is not a number"))?,
            )
        }
        "base64" => XmlValue::Binary(
            base64::engine::general_purpose::STANDARD
                .decode(text.split_ascii_whitespace().collect::<String>())
                .map_err(|_| XmlRpcError::Bad("a base64 that does not decode"))?,
        ),
        "dateTime.iso8601" => {
            if date_fields(&text).is_none() {
                return Err(XmlRpcError::Bad(
                    "a dateTime.iso8601 that is not the compact yyyyMMddTHH:mm:ss form",
                ));
            }
            XmlValue::Date(text)
        }
        "nil" => XmlValue::Nil,
        "array" => {
            let data = typed
                .child("data")
                .ok_or(XmlRpcError::Bad("an array with no data"))?;
            let mut items = Vec::new();
            for item in data.elements() {
                if item.name != "value" {
                    return Err(XmlRpcError::Bad("an array child that is not a value"));
                }
                items.push(parse_value(item)?);
            }
            XmlValue::Array(items)
        }
        "struct" => {
            let mut members = IndexMap::new();
            for member in typed.elements() {
                if member.name != "member" {
                    return Err(XmlRpcError::Bad("a struct child that is not a member"));
                }
                let name = member
                    .child("name")
                    .ok_or(XmlRpcError::Bad("a member with no name"))?
                    .text();
                let item = member
                    .child("value")
                    .ok_or(XmlRpcError::Bad("a member with no value"))?;
                members.insert(name, parse_value(item)?);
            }
            XmlValue::Struct(members)
        }
        other => {
            return Err(XmlRpcError::Bad(match other {
                "fault" => "a fault is not a request value",
                _ => "a value type the deserializer does not have",
            }));
        }
    })
}

/// The en-US text of a `System.DateTime`'s `ToString()` on .NET 10: the
/// default format is `M/d/yyyy h:mm:ss tt` with an unpadded hour, and the
/// `tt` separator .NET 10 writes is U+202F, the narrow no-break space, with
/// no plain space before it — `request-types.json` records the pinned
/// assembly's own text for `20261210T09:05:07` as `12/10/2026 9:05:07`
/// then U+202F then `AM`, byte for byte. A text [`date_fields`] does not
/// accept is kept as sent; only hand-built values reach that arm, and the
/// probe's instant is the unit test's.
fn date_text(text: &str) -> String {
    let Some((year, month, day, hour, minute, second)) = date_fields(text) else {
        return text.to_string();
    };
    let suffix = if hour < 12 { "AM" } else { "PM" };
    let hour12 = match hour % 12 {
        0 => 12,
        other => other,
    };
    format!(
        "{month}/{day}/{year:04} {hour12}:{minute:02}:{second:02}{NARROW_NO_BREAK_SPACE}{suffix}"
    )
}

/// The .NET 10 en-US `tt` separator: the narrow no-break space.
const NARROW_NO_BREAK_SPACE: char = '\u{202F}';

#[cfg(test)]
mod tests {
    use super::*;

    /// The escapes only touch what the writer escapes: the entities, and
    /// the controls XML 1.0 forbids as the probe recorded their references.
    /// Everything else — the carriage return, tab, line feed, `0x7F` and
    /// the no-break space — travels as written.
    #[test]
    fn text_escaping_matches_the_writer() {
        let mut out = String::new();
        escape_text("a & b < c > d\re\t\nf\u{7F}g\u{A0}h", &mut out);
        assert_eq!(out, "a &amp; b &lt; c &gt; d\re\t\nf\u{7F}g\u{A0}h");
        let mut ctrl = String::new();
        escape_text("\u{0}a\u{8}\u{B}\u{C}\u{E}\u{1F}", &mut ctrl);
        assert_eq!(ctrl, "&#x0;a&#x8;&#xB;&#xC;&#xE;&#x1F;");
    }

    #[test]
    fn a_reply_is_the_fixture_envelope() {
        let reply = ReplyBody::Param(XmlValue::struct_of(vec![
            ("login".to_string(), XmlValue::Text("false".to_string())),
            ("message".to_string(), XmlValue::Text("m".to_string())),
            ("reason".to_string(), XmlValue::Text("key".to_string())),
        ]));
        let bytes = serialize_reply(&reply);
        let text = String::from_utf8(bytes).expect("utf-8");
        assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"utf-8\"?><methodResponse>"));
        // The members come out in ordinal order whatever the insert order.
        let first = text.find("<member>").expect("member");
        assert!(text[first..].contains("<name>login</name>"));
        assert!(text.ends_with("</methodResponse>"));
    }

    #[test]
    fn a_fault_is_a_plain_parameter() {
        let bytes = serialize_reply(&ReplyBody::handler_fault("m", "192.0.2.10", "boom"));
        let text = String::from_utf8(bytes).expect("utf-8");
        assert!(text.contains("<name>faultCode</name><value><i4>-32603</i4></value>"));
        assert!(text.contains("<name>faultString</name><value><string>Requested method [m] from 192.0.2.10 threw exception: boom</string></value>"));
        assert!(!text.contains("<fault>"));
    }

    #[test]
    fn a_call_decodes_its_members_and_types() {
        let body = b"<?xml version=\"1.0\"?><methodCall><methodName>login_to_simulator</methodName><params><param><value><struct><member><name>first</name><value><string>F</string></value></member><member><name>n</name><value><i4>7</i4></value></member><member><name>opts</name><value><array><data><value><string>a</string></value></data></array></value></member></struct></value></param></params></methodCall>";
        let call = parse_call(body).expect("call");
        assert_eq!(call.method, "login_to_simulator");
        assert_eq!(call.params.len(), 1);
        let request = &call.params[0];
        assert_eq!(request.clr_type(), "System.Collections.Hashtable");
        assert_eq!(
            request.member("first"),
            Some(&XmlValue::Text("F".to_string()))
        );
        assert_eq!(request.member("n"), Some(&XmlValue::Int(7)));
        assert!(request.has("opts"));
        assert_eq!(request.member("missing"), None);
    }

    #[test]
    fn a_bad_document_is_a_decode_failure() {
        assert!(parse_call(b"<notAMethodCall/>").is_err());
        assert!(parse_call(b"<methodCall><methodName>m</methodName><params><param><value><unknown/></value></param></params></methodCall>").is_err());
    }

    #[test]
    fn clr_strings_follow_tostring() {
        assert_eq!(XmlValue::Bool(true).clr_string(), "True");
        assert_eq!(XmlValue::Bool(false).clr_string(), "False");
        assert_eq!(XmlValue::Int(-3).clr_string(), "-3");
        assert_eq!(XmlValue::Binary(vec![1, 2]).clr_string(), "System.Byte[]");
        assert_eq!(
            XmlValue::Array(vec![]).clr_string(),
            "System.Collections.ArrayList"
        );
    }

    /// `request-types.json`'s string members: the whitespace-only ones are
    /// the CLR `null`, the padded one keeps its text.
    #[test]
    fn string_members_follow_the_recorded_null_rule() {
        let body = b"<?xml version=\"1.0\"?><methodCall><methodName>m</methodName><params><param><value><struct><member><name>empty</name><value><string></string></value></member><member><name>sp</name><value><string> </string></value></member><member><name>pad</name><value><string> a </string></value></member><member><name>bare</name><value>plain</value></member><member><name>bareempty</name><value></value></member></struct></value></param></params></methodCall>";
        let call = parse_call(body).expect("call");
        let request = &call.params[0];
        assert_eq!(request.member("empty"), Some(&XmlValue::Nil));
        assert_eq!(request.member("sp"), Some(&XmlValue::Nil));
        assert_eq!(request.member("bareempty"), Some(&XmlValue::Nil));
        assert_eq!(
            request.member("pad"),
            Some(&XmlValue::Text(" a ".to_string()))
        );
        assert_eq!(
            request.member("bare"),
            Some(&XmlValue::Text("plain".to_string()))
        );
        // The recorded CLR types and .ToString() texts, member for member.
        assert_eq!(
            request.member("pad").expect("pad").clr_type(),
            "System.String"
        );
    }

    /// The recorded probe instant, and the forms the deserializer refuses.
    #[test]
    fn the_date_time_form_and_text_are_the_recorded_ones() {
        let value = XmlValue::Date("20261210T09:05:07".to_string());
        assert_eq!(value.clr_type(), "System.DateTime");
        assert_eq!(value.clr_string(), "12/10/2026 9:05:07\u{202F}AM");
        // The dashed ISO form the earlier probe threw on, and the near
        // misses, are decode failures.
        assert!(date_fields("2026-12-10T09:05:07").is_none());
        assert!(date_fields("20261210T09:05:07Z").is_none());
        assert!(date_fields("20261210T09:05").is_none());
        assert!(date_fields("20260230T00:00:00").is_none());
        assert!(date_fields("20261210T24:00:00").is_none());
        assert!(date_fields("20261310T00:00:00").is_none());
        assert!(date_fields("20240229T00:00:00").is_some());
        assert!(date_fields("20230229T00:00:00").is_none());
        assert_eq!(
            date_text("20261210T00:00:00"),
            "12/10/2026 12:00:00\u{202F}AM"
        );
        assert_eq!(
            date_text("20261210T12:00:00"),
            "12/10/2026 12:00:00\u{202F}PM"
        );
        assert_eq!(
            date_text("20261210T13:05:07"),
            "12/10/2026 1:05:07\u{202F}PM"
        );
    }

    /// A dashed date in a request is the decode failure the dispatch
    /// answers 404, exactly as the pinned deserializer threw.
    #[test]
    fn a_dashed_date_time_is_a_decode_failure() {
        let body = b"<?xml version=\"1.0\"?><methodCall><methodName>m</methodName><params><param><value><struct><member><name>dt</name><value><dateTime.iso8601>2026-12-10T09:05:07</dateTime.iso8601></value></member></struct></value></param></params></methodCall>";
        assert!(parse_call(body).is_err());
    }

    /// The boolean arm's grammar through a real body: 0 and 1 are the
    /// Booleans, any other integer inside the pin's Int16 lands as its own
    /// text, and the texts `Int16.Parse` refuses — a word-bool included,
    /// and the integers outside the range — are decode failures. The
    /// recording the arm is built on is
    /// `fixtures/login/request-integers.json`, replayed by
    /// `the_integer_and_boolean_grammar_matches_the_recording` in
    /// `crates/ferroan-services/tests/login_wire.rs`; this matrix is the
    /// same rule at the rows the recording does not carry.
    #[test]
    fn the_boolean_arm_follows_the_recorded_int16_grammar() {
        let body = |text: &str| {
            format!(
                "<methodCall><methodName>m</methodName><params><param><value><boolean>{text}</boolean></value></param></params></methodCall>"
            )
        };
        let decode = |text: &str| parse_call(body(text).as_bytes());
        assert_eq!(decode("1").unwrap().params[0], XmlValue::Bool(true));
        assert_eq!(decode("0").unwrap().params[0], XmlValue::Bool(false));
        assert_eq!(decode("-0").unwrap().params[0], XmlValue::Bool(false));
        assert_eq!(decode("00").unwrap().params[0], XmlValue::Bool(false));
        assert_eq!(decode(" 1 ").unwrap().params[0], XmlValue::Bool(true));
        assert_eq!(
            decode("02").unwrap().params[0],
            XmlValue::Text("02".to_string())
        );
        assert_eq!(
            decode(" 2 ").unwrap().params[0],
            XmlValue::Text(" 2 ".to_string())
        );
        assert_eq!(
            decode("+2").unwrap().params[0],
            XmlValue::Text("+2".to_string())
        );
        // The recording's range rows: the i16 ends read as their own
        // texts and one past each end is the decode failure the pin's
        // OverflowException answers.
        assert_eq!(
            decode("32767").unwrap().params[0],
            XmlValue::Text("32767".to_string())
        );
        assert_eq!(
            decode("-32768").unwrap().params[0],
            XmlValue::Text("-32768".to_string())
        );
        assert!(decode("32768").is_err());
        assert!(decode("-32769").is_err());
        assert!(decode("40000").is_err());
        assert!(decode("true").is_err());
        assert!(decode("TRUE").is_err());
        assert!(decode("false").is_err());
        assert!(decode("2.0").is_err());
        assert!(decode("").is_err());
        assert!(decode("\u{A0}1").is_err());
        // The references the wire carries decode first: the VT reference
        // is white to the parser and reads 1, the NBSP is not.
        assert_eq!(decode("&#11;1").unwrap().params[0], XmlValue::Bool(true));
    }

    /// The i4 arm's grammar through a real body, the same refusals the
    /// unit matrix carries: every one of them the decode failure the
    /// dispatch answers 404.
    #[test]
    fn the_i4_arm_follows_the_int32_grammar() {
        let body = |text: &str| {
            format!(
                "<methodCall><methodName>m</methodName><params><param><value><i4>{text}</i4></value></param></params></methodCall>"
            )
        };
        let decode = |text: &str| parse_call(body(text).as_bytes());
        assert_eq!(decode(" 7 ").unwrap().params[0], XmlValue::Int(7));
        assert_eq!(decode("\t7").unwrap().params[0], XmlValue::Int(7));
        assert_eq!(decode("+7").unwrap().params[0], XmlValue::Int(7));
        assert_eq!(decode("007").unwrap().params[0], XmlValue::Int(7));
        assert_eq!(
            decode("-2147483648").unwrap().params[0],
            XmlValue::Int(i32::MIN)
        );
        assert!(decode("\u{A0}7").is_err());
        assert!(decode("1,000").is_err());
        assert!(decode("99999999999999999999").is_err());
        assert!(decode("").is_err());
        // The CR reference is white to the parser and reads 7, as the
        // probe recorded; the `&#0;` tail is the rule the unit matrix
        // carries, through this decoder's own XML layer.
        assert_eq!(decode("&#13;7").unwrap().params[0], XmlValue::Int(7));
        assert_eq!(decode("7&#0;").unwrap().params[0], XmlValue::Int(7));
    }

    /// The pinned reader keeps a literal carriage return and CRLF as
    /// written and decodes the references; `request-strings.json` records
    /// both halves byte for byte (`A\rb` arriving as 41-0D-62); this
    /// decoder must do the same or a quoted level differs by a byte.
    #[test]
    fn string_members_keep_carriage_returns_and_references() {
        let body = b"<methodCall><methodName>m</methodName><params><param><value><struct><member><name>a</name><value><string>A\rb</string></value></member><member><name>b</name><value><string>C\r\nD</string></value></member><member><name>c</name><value><string>E&#13;F&#11;G</string></value></member></struct></value></param></params></methodCall>";
        let call = parse_call(body).expect("the body decodes");
        let request = &call.params[0];
        assert_eq!(
            request.member("a"),
            Some(&XmlValue::Text("A\rb".to_string()))
        );
        assert_eq!(
            request.member("b"),
            Some(&XmlValue::Text("C\r\nD".to_string()))
        );
        assert_eq!(
            request.member("c"),
            Some(&XmlValue::Text("E\rF\u{B}G".to_string()))
        );
    }

    /// The document parser's depth bound (`llsd.xml-depth`, 256) answers
    /// the login reader before `parse_value` recurses at all: `parse_call`
    /// builds the tree under the bound, so a body nested past it is refused
    /// and one within it parses. Round 9's review asked for that refusal to
    /// be pinned here rather than left to the reader's own tests, and the
    /// LIMITS row now names this reader.
    #[test]
    fn a_body_deeper_than_the_document_bound_is_refused() {
        let nested = |depth: usize| {
            let mut body =
                String::from("<methodCall><methodName>m</methodName><params><param><value>");
            for _ in 0..depth {
                body.push_str("<array><data><value>");
            }
            body.push_str("<string>x</string>");
            for _ in 0..depth {
                body.push_str("</value></data></array>");
            }
            body.push_str("</value></param></params></methodCall>");
            body.into_bytes()
        };
        let error = parse_call(&nested(300)).expect_err("past the document bound");
        assert!(
            matches!(error, XmlRpcError::Xml(_)),
            "the depth refusal, not a decode one: {error:?}"
        );
        let call = parse_call(&nested(60)).expect("within the document bound");
        assert_eq!(call.params.len(), 1, "the shallow control parses");
    }

    /// The arm against the recorded grammar: the pin's own white and
    /// NUL tail - the NBSP padding it refuses, this arm refuses now -
    /// the agreed edges, and the comma-grouped thousands, the one
    /// divergence `fixtures/login/request-doubles.json` records and
    /// this arm keeps. `the_double_grammar_matches_the_recording` in
    /// the services tests replays every recorded row.
    #[test]
    fn the_double_arm_reads_the_recorded_grammar() {
        let body = |text: &str| {
            format!(
                "<methodCall><methodName>m</methodName><params><param><value><double>{text}</double></value></param></params></methodCall>"
            )
        };
        let decode = |text: &str| parse_call(body(text).as_bytes());
        // The pin reads "1,5" as 15; this arm refuses the comma.
        assert!(decode("1,5").is_err());
        // The pin refuses the NBSP-padded text, and so does this arm
        // now: the Unicode trim that read it was the divergence.
        assert!(decode("\u{A0}1.5").is_err());
        assert!(decode("1.5\u{A0}").is_err());
        // The agreed edges: overflow to infinity, underflow to zero,
        // the words, the dot forms, the sign, and the shared refusals.
        assert_eq!(
            decode("1e400").unwrap().params[0],
            XmlValue::Real(f64::INFINITY)
        );
        assert_eq!(decode("1e-400").unwrap().params[0], XmlValue::Real(0.0));
        assert_eq!(
            decode("Infinity").unwrap().params[0],
            XmlValue::Real(f64::INFINITY)
        );
        assert_eq!(
            decode("-Infinity").unwrap().params[0],
            XmlValue::Real(f64::NEG_INFINITY)
        );
        assert!(matches!(decode("nAn").unwrap().params[0], XmlValue::Real(v) if v.is_nan()));
        assert_eq!(decode(".5").unwrap().params[0], XmlValue::Real(0.5));
        assert_eq!(decode("5.").unwrap().params[0], XmlValue::Real(5.0));
        assert_eq!(decode("+1.5").unwrap().params[0], XmlValue::Real(1.5));
        assert_eq!(decode(" 1.5 ").unwrap().params[0], XmlValue::Real(1.5));
        // Round 11's rows: the abbreviations Rust's parse reads and the
        // pin refuses, and the signed and upper-case words both read.
        assert!(decode("inf").is_err());
        assert!(decode("+inf").is_err());
        assert!(decode("-inf").is_err());
        assert!(decode("INF").is_err());
        assert_eq!(
            decode("+Infinity").unwrap().params[0],
            XmlValue::Real(f64::INFINITY)
        );
        assert_eq!(
            decode("INFINITY").unwrap().params[0],
            XmlValue::Real(f64::INFINITY)
        );
        assert!(matches!(decode("+NaN").unwrap().params[0], XmlValue::Real(v) if v.is_nan()));
        assert!(matches!(decode("-NaN").unwrap().params[0], XmlValue::Real(v) if v.is_nan()));
        // The NUL tail the probe recorded for both parsers: NULs after
        // the digits swallow, and white after a NUL refuses.
        assert_eq!(decode("1.5&#0;").unwrap().params[0], XmlValue::Real(1.5));
        assert!(decode("1.5&#0;&#32;").is_err());
        assert!(decode("$5").is_err());
        assert!(decode("0x10").is_err());
        assert!(decode("").is_err());
    }

    /// The writer's spelling, row for row from the probe of the pinned
    /// serializer: the boundary (fixed through 1e16, exponent past it
    /// and below -5), the forms, the specials and the range's ends. The
    /// fixture `reply-doubles.xml` carries the same rows through the
    /// whole serializer; this is the formatter alone.
    #[test]
    fn the_double_spelling_matches_the_probe_rows() {
        let rows = [
            (1.5, "1.5"),
            (3.0, "3"),
            (0.1, "0.1"),
            (0.0, "0"),
            (-0.0, "-0"),
            (1.0 / 3.0, "0.3333333333333333"),
            (123456789.12345679, "123456789.12345679"),
            (1e14, "100000000000000"),
            (1e15, "1000000000000000"),
            (1e16, "10000000000000000"),
            (1e17, "1E+17"),
            (1e18, "1E+18"),
            (1e20, "1E+20"),
            (9.999999999999999e14, "999999999999999.9"),
            (1.2345678901234567e15, "1234567890123456.8"),
            (123456789012345.6, "123456789012345.6"),
            (9007199254740992.0, "9007199254740992"),
            (18014398509481984.0, "18014398509481984"),
            (1e-4, "0.0001"),
            (1e-5, "1E-05"),
            (5e-5, "5E-05"),
            (1.5e-5, "1.5E-05"),
            (9.99e-5, "9.99E-05"),
            (1e-6, "1E-06"),
            (-2.5e-7, "-2.5E-07"),
            (-1e-5, "-1E-05"),
            (0.000123, "0.000123"),
            (1234.5678, "1234.5678"),
            (1e100, "1E+100"),
            (-1e100, "-1E+100"),
            (1e-100, "1E-100"),
            (1e308, "1E+308"),
            (-1e308, "-1E+308"),
            (1e-323, "1E-323"),
            (5e-324, "5E-324"),
            (f64::MIN, "-1.7976931348623157E+308"),
            (f64::MAX, "1.7976931348623157E+308"),
            (f64::INFINITY, "Infinity"),
            (f64::NEG_INFINITY, "-Infinity"),
            (f64::NAN, "NaN"),
        ];
        for (value, want) in rows {
            assert_eq!(double_text(value), want, "the spelling of {value}");
        }
    }

    /// The recorded matrix the login level parse and the Nini reads share:
    /// junk, overflow, the group separator, the parser's own white set and
    /// the tail rule, exactly as the probe and the `fixtures/login` fault
    /// files carry them.
    #[test]
    fn int32_parsing_keeps_the_recorded_texts() {
        assert_eq!(parse_int32("not-a-level"), Err(Int32Error::Format));
        assert_eq!(parse_int32("99999999999999"), Err(Int32Error::Overflow));
        assert_eq!(parse_int32("1,000"), Err(Int32Error::Format));
        // The parser's own white set and one sign: a white before the sign
        // reads, a white after it refuses, and the digits run together.
        assert_eq!(parse_int32(" 7 "), Ok(7));
        assert_eq!(parse_int32("\t7"), Ok(7));
        assert_eq!(parse_int32(" -7"), Ok(-7));
        assert_eq!(parse_int32("+7"), Ok(7));
        assert_eq!(parse_int32("007"), Ok(7));
        assert_eq!(parse_int32("0000000000000000000007"), Ok(7));
        assert_eq!(parse_int32("+ 7"), Err(Int32Error::Format));
        assert_eq!(parse_int32("+\t7"), Err(Int32Error::Format));
        assert_eq!(parse_int32("-2147483648"), Ok(i32::MIN));
        assert_eq!(parse_int32("-2147483649"), Err(Int32Error::Overflow));
        assert_eq!(parse_int32("2147483648"), Err(Int32Error::Overflow));
        assert_eq!(
            parse_int32("99999999999999999999"),
            Err(Int32Error::Overflow)
        );
        assert_eq!(parse_int32(""), Err(Int32Error::Format));
        assert_eq!(parse_int32("-"), Err(Int32Error::Format));
        // The Q36a probe: the pin's white is the six ASCII controls and
        // the space, so every Unicode whitespace refuses, leading or
        // trailing.
        assert_eq!(parse_int32("\u{A0}5"), Err(Int32Error::Format));
        assert_eq!(parse_int32("5\u{A0}"), Err(Int32Error::Format));
        assert_eq!(parse_int32("7\u{3000}"), Err(Int32Error::Format));
        assert_eq!(parse_int32("\u{85}5"), Err(Int32Error::Format));
        assert_eq!(parse_int32("5\u{85}"), Err(Int32Error::Format));
        // The tail rule the probe recorded: NULs after the digits — and
        // white before them — answer the number; a NUL before white
        // refuses, and a leading or interior NUL never skips.
        assert_eq!(parse_int32("7\0"), Ok(7));
        assert_eq!(parse_int32("7\0\0"), Ok(7));
        assert_eq!(parse_int32("7 \0"), Ok(7));
        assert_eq!(parse_int32("+7\0"), Ok(7));
        assert_eq!(parse_int32("7\0 "), Err(Int32Error::Format));
        assert_eq!(parse_int32("21\0 "), Err(Int32Error::Format));
        assert_eq!(parse_int32("\u{0}7"), Err(Int32Error::Format));
        assert_eq!(parse_int32("7\u{0}5"), Err(Int32Error::Format));
    }
}

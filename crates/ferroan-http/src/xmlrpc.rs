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
//! Strings are escaped the way an unformatted `XmlTextWriter` writes them:
//! `&`, `<` and `>` as entities and a carriage return as `&#13;`. The five
//! predefined entities of [`ferroan_llsd::xml::escape`] would over-escape a
//! `'` inside content; the recorded cast fault (`fault-login-bad-param.xml`)
//! carries `'System.String'` and tells the two apart.
//!
//! A whitespace-only `<string>` — or a bare empty `<value>` — is the CLR
//! `null`: `request-types.json` records `empty`, `sp` and `bareempty` as
//! type `null` while `pad` keeps `" a "` with its spaces. And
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
    /// the handlers null-check before they stringify. `Real` agrees with
    /// the pin's spelling for the in-range doubles a login call carries
    /// (`1.5`, not `1.500000`); past that the pin's `.NET 10` text switches
    /// to the exponent form (`1E+20`, `1E-05`, `-2.5E-07`) and writes
    /// `Infinity`, `-Infinity`, `NaN` and `-0`, where Rust's `Display`
    /// expands and writes `inf`. The probe that recorded the pin's spelling
    /// is in `docs/found/Q36a.md`; no login reply carries a `Real`, and the
    /// stringified members the credential and scope rules compare are not
    /// quoted in any reply, so the first surface that puts a `Real` on the
    /// wire matches the pinned spelling then.
    pub fn clr_string(&self) -> String {
        match self {
            Self::Text(text) => text.clone(),
            Self::Int(number) => number.to_string(),
            Self::Real(number) => number.to_string(),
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
            out.push_str(&number.to_string());
            out.push_str("</double>");
        }
        XmlValue::Bool(flag) => {
            out.push_str(if *flag { "<boolean>1</boolean>" } else { "<boolean>0</boolean>" });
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

/// The escapes an unformatted `XmlTextWriter` writes into content: the three
/// structural entities and a carriage return.
fn escape_text(text: &str, out: &mut String) {
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\r' => out.push_str("&#13;"),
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

/// The deserializer's string rule, recorded in `request-types.json`:
/// whitespace-only content is the CLR `null` — `empty` (`<string></string>`)
/// and `sp` (`<string> </string>`) both record type `null`, and so does the
/// bare `bareempty` — while any other content is kept as written (the `pad`
/// member records `" a "` with its spaces). An empty `<string>` therefore
/// fails the handlers' `!= null` checks exactly as `<nil/>` does.
fn string_value(text: String) -> XmlValue {
    if text.chars().all(|c| c.is_whitespace()) {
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
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => 29,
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
        "i4" | "int" => XmlValue::Int(
            text.trim()
                .parse()
                .map_err(|_| XmlRpcError::Bad("an i4 that is not an integer"))?,
        ),
        "boolean" => match text.trim() {
            "1" | "true" => XmlValue::Bool(true),
            "0" | "false" => XmlValue::Bool(false),
            _ => return Err(XmlRpcError::Bad("a boolean that is not 0 or 1")),
        },
        "double" => XmlValue::Real(
            text.trim()
                .parse()
                .map_err(|_| XmlRpcError::Bad("a double that is not a number"))?,
        ),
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
    format!("{month}/{day}/{year:04} {hour12}:{minute:02}:{second:02}{NARROW_NO_BREAK_SPACE}{suffix}")
}

/// The .NET 10 en-US `tt` separator: the narrow no-break space.
const NARROW_NO_BREAK_SPACE: char = '\u{202F}';

#[cfg(test)]
mod tests {
    use super::*;

    /// The escapes only touch what the writer escapes; everything else
    /// travels as written.
    #[test]
    fn text_escaping_matches_the_writer() {
        let mut out = String::new();
        escape_text("a & b < c > d\re", &mut out);
        assert_eq!(out, "a &amp; b &lt; c &gt; d&#13;e");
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
        assert_eq!(request.member("pad"), Some(&XmlValue::Text(" a ".to_string())));
        assert_eq!(request.member("bare"), Some(&XmlValue::Text("plain".to_string())));
        // The recorded CLR types and .ToString() texts, member for member.
        assert_eq!(request.member("pad").expect("pad").clr_type(), "System.String");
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
        assert_eq!(date_text("20261210T00:00:00"), "12/10/2026 12:00:00\u{202F}AM");
        assert_eq!(date_text("20261210T12:00:00"), "12/10/2026 12:00:00\u{202F}PM");
        assert_eq!(date_text("20261210T13:05:07"), "12/10/2026 1:05:07\u{202F}PM");
    }

    /// A dashed date in a request is the decode failure the dispatch
    /// answers 404, exactly as the pinned deserializer threw.
    #[test]
    fn a_dashed_date_time_is_a_decode_failure() {
        let body = b"<?xml version=\"1.0\"?><methodCall><methodName>m</methodName><params><param><value><struct><member><name>dt</name><value><dateTime.iso8601>2026-12-10T09:05:07</dateTime.iso8601></value></member></struct></value></param></params></methodCall>";
        assert!(parse_call(body).is_err());
    }
}
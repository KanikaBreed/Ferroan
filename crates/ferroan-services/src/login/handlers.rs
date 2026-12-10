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
//   Source/OpenSim.Server.Handlers/Login/LLLoginHandlers.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `LLLoginHandlers`: the three registered handlers and the two failures.
//!
//! `HandleXMLRPCLogin` (55–144) keeps the pin's order and its two-address
//! rule: the address recorded for the login is the forwarded-for address
//! whenever a parsable `X-Forwarded-For` header is present, while the
//! address a viewer is classified by is the connection's own unless this
//! server is configured as being behind a proxy (67–71). The credential
//! rule (89–105): `first` and `last` non-null, `passwd` non-null, else
//! `web_login_key` non-null and not the zero UUID string, and the key
//! becomes `"$1$"` plus the key. `scope_id` (107–109), `start` (110–111)
//! and the `Unknown` defaults for version, channel, mac and id0 (113–128)
//! follow the same lines.
//!
//! `HandleXMLRPCSetLoginLevel` (157–191) parses the level with
//! `Int32.Parse` (171), so junk answers the `BaseHttpServer` fault the
//! oracle records (TB257); the reply of a successful parse is the service's
//! own struct. The parse keeps the runtime's rules the recordings carry:
//! leading and trailing whitespace and a single sign are allowed, a group
//! separator is not (`fault-set-login-level-groups.xml` records the
//! `FormatException` for `"1,000"` — `NumberStyles.Integer` excludes
//! thousands), and a value past the range is the `OverflowException` text.
//!
//! `HandleLLSDLogin` (193–227) indexes `map["version"]`, `["channel"]`,
//! `["mac"]` and `["id0"]` directly (220–221). The OpenMetaverse `OSDMap`
//! indexer answers a missing key with an OSD of type `Unknown` whose
//! `AsString()` is `""`, so those members arrive empty and `Login` is
//! called; `request-llsd.json`'s `missing_key` case records exactly that,
//! with no exception. (The Q580 row's claim that a missing key throws to
//! the fault is contradicted by the recording; `docs/found/Q36a.md` keeps
//! the accounting.)
//!
//! The two failures differ in their texts (284–306):
//! `Incomplete login credentials. Check your username and password.` over
//! XML-RPC, `Invalid login credentials. Check your username and passwd.`
//! over LLSD. `HandleXMLRPCLoginBlocked` (145–155) is ported and registered
//! nowhere, as at the pin.
//!
//! A handler that "throws" answers `Err` with the exact exception text the
//! pinned runtime produced for the recorded case; the HTTP layer turns it
//! into the `BaseHttpServer` fault. The pin's log lines are not part of the
//! wire, and Ferroan's `tracing` calls carry their own text.

use std::net::{IpAddr, SocketAddr};

use ferroan_http::XmlValue;
use ferroan_llsd::Llsd;
use uuid::Uuid;

use super::service::{LoginRequest, LoginReply, LoginService};

/// `UUID.ZeroString` — the text a `web_login_key` must differ from
/// (LLLoginHandlers.cs 92).
const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";

/// The .NET 10 `NullReferenceException` text, recorded in
/// `request-credentials.json`'s `start-blank` case: a whitespace-only
/// `start` deserializes to null and 110–111 stringifies it without a null
/// check.
const NULL_REFERENCE: &str = "Object reference not set to an instance of an object.";

/// The three handlers plus the unregistered blocked reply, over one login
/// service and one `HasProxy` flag.
pub struct LLLoginHandlers<'a> {
    service: &'a dyn LoginService,
    proxy: bool,
}

impl<'a> LLLoginHandlers<'a> {
    /// `LLLoginHandlers(ILoginService service, bool hasProxy)` (49–53).
    pub fn new(service: &'a dyn LoginService, proxy: bool) -> Self {
        Self { service, proxy }
    }

    /// `HandleXMLRPCLogin` (55–144). `params` are the wire params the
    /// decoder produced; the pin's `BaseHttpServer` appends the caller
    /// endpoint, the URL and the `X-Forwarded-For` header as params [1] to
    /// [3] before dispatch, and an empty wire list therefore reaches the
    /// handler with the caller endpoint at [0] — the `(Hashtable)` cast at
    /// 57 fails on it, and `fault-login-no-params.xml` records the text.
    /// `xff` is that header's value (`None` when absent, which is also when
    /// the pin's `Params[3]` is null).
    pub fn handle_xmlrpc_login(
        &self,
        params: &[XmlValue],
        remote: SocketAddr,
        xff: Option<&str>,
    ) -> Result<XmlValue, String> {
        // 57: (Hashtable)request.Params[0]. A call whose wire carried no
        // param reaches the handler with the caller endpoint at index 0,
        // because BaseHttpServer appended it — the cast fails on it, and
        // the recording carries the text.
        let request_data = match params.first() {
            None => {
                return Err(cast_message("System.Net.IPEndPoint"));
            }
            Some(XmlValue::Struct(table)) => Some(table),
            Some(XmlValue::Nil) => None,
            Some(other) => return Err(cast_message(other.clr_type())),
        };
        // 58–65: the recorded address becomes the forwarded-for address
        // whenever the header parses; the classification address follows
        // HasProxy (67–71).
        let mut recorded = remote;
        if let Some(endpoint) = xff.and_then(client_ip_from_xff) {
            recorded = SocketAddr::new(endpoint, 0);
        }
        let viewer_source: IpAddr = if self.proxy {
            recorded.ip()
        } else {
            remote.ip()
        };

        if let Some(request_data) = request_data {
            // 89–105: the credential rule.
            let has = |key: &str| request_data.contains_key(key);
            let non_null =
                |key: &str| request_data.get(key).is_some_and(|v| !matches!(v, XmlValue::Nil));
            let credentials = has("first")
                && non_null("first")
                && has("last")
                && non_null("last")
                && ((has("passwd") && non_null("passwd"))
                    || (!has("passwd")
                        && has("web_login_key")
                        && non_null("web_login_key")
                        && request_data.get("web_login_key").map(|v| v.clr_string()).as_deref() != Some(ZERO_UUID)));
            if credentials {
                // 95–105: the strings the service receives.
                let first = text_of(request_data, "first");
                let last = text_of(request_data, "last");
                let passwd = if has("passwd") {
                    text_of(request_data, "passwd")
                } else {
                    format!("$1${}", text_of(request_data, "web_login_key"))
                };
                // 106–111: the scope and the start location, in the pin's
                // order — the scope line runs first, so a garbage scope
                // faults before a blank start can.
                let mut scope_id = Uuid::nil();
                if let Some(scope) = request_data
                    .get("scope_id")
                    .filter(|scope| !matches!(scope, XmlValue::Nil))
                {
                    scope_id = parse_scope_uuid(&scope.clr_string())?;
                }
                // 110–111 stringifies `start` without a null check, and a
                // whitespace-only `start` deserializes to null
                // (request-types.json's `sp` member): the recorded
                // start-blank fault carries the NullReferenceException text.
                let start_location = match request_data.get("start") {
                    None => String::new(),
                    Some(XmlValue::Nil) => return Err(NULL_REFERENCE.to_string()),
                    Some(value) => value.clr_string(),
                };
                // 113–128: the four defaults.
                let client_version = default_text(request_data, "version");
                let channel = default_text(request_data, "channel");
                let mac = default_text(request_data, "mac");
                let id0 = default_text(request_data, "id0");

                // 132–137: the service answers; the reply serializes.
                let request = LoginRequest {
                    first,
                    last,
                    passwd,
                    start_location,
                    scope_id,
                    client_version,
                    channel,
                    mac,
                    id0,
                    client_ip: recorded,
                    viewer_source,
                };
                let reply: LoginReply = self.service.login_classified(&request);
                return Ok(reply.to_hashtable());
            }
        }

        // 142: the XML-RPC handler failure.
        Ok(failed_xmlrpc_response())
    }

    /// `HandleXMLRPCLoginBlocked` (145–155), registered nowhere at the pin:
    /// the DoS protector that would have used it is commented out at
    /// LLLoginServiceInConnector.cs 108–110.
    pub fn handle_xmlrpc_login_blocked(&self) -> XmlValue {
        XmlValue::struct_of(vec![
            ("reason".to_string(), XmlValue::Text("presence".to_string())),
            (
                "message".to_string(),
                XmlValue::Text("Logins are currently restricted. Please try again later.".to_string()),
            ),
            ("login".to_string(), XmlValue::Text("false".to_string())),
        ])
    }

    /// `HandleXMLRPCSetLoginLevel` (157–191). A level `Int32.Parse` refuses
    /// answers `Err` with the runtime's own text, which the dispatch layer
    /// turns into the recorded fault.
    pub fn handle_xmlrpc_set_login_level(
        &self,
        params: &[XmlValue],
        remote: SocketAddr,
    ) -> Result<XmlValue, String> {
        let request_data = match params.first() {
            None => return Err(cast_message("System.Net.IPEndPoint")),
            Some(XmlValue::Struct(table)) => Some(table),
            Some(XmlValue::Nil) => None,
            Some(other) => return Err(cast_message(other.clr_type())),
        };
        if let Some(request_data) = request_data {
            let non_null = |key: &str| {
                request_data
                    .get(key)
                    .is_some_and(|v| !matches!(v, XmlValue::Nil))
            };
            if non_null("first") && non_null("last") && non_null("level") && non_null("passwd") {
                let first = text_of(request_data, "first");
                let last = text_of(request_data, "last");
                let passwd = text_of(request_data, "passwd");
                // 171: Int32.Parse, whose failure texts are the recorded
                // ones (fault-set-login-level.xml and its siblings).
                let level_text = text_of(request_data, "level");
                let level =
                    parse_int32(&level_text).map_err(|error| int32_message(&level_text, error))?;

                tracing::info!(
                    "[LOGIN]: XMLRPC Set Level to {level} Requested by {first} {last}"
                );

                // 175–180: the service's reply, serialized as its Hashtable.
                let reply = self.service.set_level(&first, &last, &passwd, level, remote);
                return Ok(reply);
            }
        }
        // 185–189: the failure hash.
        Ok(XmlValue::struct_of(vec![(
            "success".to_string(),
            XmlValue::Text("false".to_string()),
        )]))
    }

    /// `HandleLLSDLogin` (193–227). `Err` carries the exception text the
    /// pinned runtime produced; `BaseHttpServer.HandleLLSDLogin` answers a
    /// 400 with no body for it (1497–1521).
    pub fn handle_llsd_login(&self, request: &Llsd, remote: SocketAddr) -> Result<Llsd, String> {
        // The handler's own non-map answer. BaseHttpServer answers 400
        // with no body before the handler for a non-map (1507–1508); the
        // recording notes both.
        let Some(map) = request.as_map() else {
            return Ok(failed_osd_response());
        };
        if map.contains_key("first") && map.contains_key("last") && map.contains_key("passwd") {
            let first = map["first"].to_osd_string();
            let last = map["last"].to_osd_string();
            let passwd = map["passwd"].to_osd_string();

            // 206–209: the start location.
            let start_location = match map.get("start") {
                Some(value) => value.to_osd_string(),
                None => String::new(),
            };

            // 211–214: the scope.
            let mut scope_id = Uuid::nil();
            if let Some(scope) = map.get("scope_id") {
                scope_id = parse_scope_uuid(&scope.to_osd_string())?;
            }

            tracing::info!(
                "[LOGIN]: LLSD Login Requested for: '{first}' '{last}' / {start_location}"
            );

            // 218–222: the ten-argument Login, and the four keys indexed
            // directly — the lenient OSDMap indexer answers a missing one
            // with the empty text the recording carries.
            let version = indexed_text(map, "version");
            let channel = indexed_text(map, "channel");
            let mac = indexed_text(map, "mac");
            let id0 = indexed_text(map, "id0");
            let request = LoginRequest {
                first,
                last,
                passwd,
                start_location,
                scope_id,
                client_version: version,
                channel,
                mac,
                id0,
                client_ip: remote,
                viewer_source: remote.ip(),
            };
            let reply: LoginReply = self.service.login(&request);
            return Ok(reply.to_osd_map());
        }

        // 226: the LLSD handler failure.
        Ok(failed_osd_response())
    }
}

/// `FailedXMLRPCResponse` (284–295).
fn failed_xmlrpc_response() -> XmlValue {
    XmlValue::struct_of(vec![
        ("reason".to_string(), XmlValue::Text("key".to_string())),
        (
            "message".to_string(),
            XmlValue::Text(
                "Incomplete login credentials. Check your username and password.".to_string(),
            ),
        ),
        ("login".to_string(), XmlValue::Text("false".to_string())),
    ])
}

/// `FailedOSDResponse` (297–306).
fn failed_osd_response() -> Llsd {
    let mut map = Llsd::new_map();
    map.insert("reason", Llsd::String("key".to_string()));
    map.insert(
        "message",
        Llsd::String("Invalid login credentials. Check your username and passwd.".to_string()),
    );
    map.insert("login", Llsd::String("false".to_string()));
    map
}

/// `Util.GetClientIPFromXFF` (Util.cs 3789–3807): the first
/// comma-separated part as the address, port 0. A parsable-failure answers
/// `None` — the pin logs a warning and keeps the connection's own address;
/// the log text is not wire and is not reproduced.
fn client_ip_from_xff(header: &str) -> Option<IpAddr> {
    if header.is_empty() {
        return None;
    }
    let first = header.split(',').next().unwrap_or(header);
    let trimmed = first.trim_matches(|c: char| c.is_whitespace());
    trimmed.parse().ok()
}

/// The `.ToString()` of a member the credential rule already found
/// non-null.
fn text_of(table: &indexmap::IndexMap<String, XmlValue>, key: &str) -> String {
    table
        .get(key)
        .map(XmlValue::clr_string)
        .unwrap_or_default()
}

/// 113–128: `Contains(key) && value != null` keeps the member's text, and
/// anything else is `Unknown`.
fn default_text(table: &indexmap::IndexMap<String, XmlValue>, key: &str) -> String {
    match table.get(key) {
        Some(value) if !matches!(value, XmlValue::Nil) => value.clr_string(),
        _ => "Unknown".to_string(),
    }
}

/// 220–221: the direct indexer. The OpenMetaverse `OSDMap` indexer answers
/// a missing key with an OSD of type `Unknown`, whose `AsString()` is `""`
/// — `request-llsd.json`'s `missing_key` case records the empty member and
/// the `Login` call it does not stop.
fn indexed_text(map: &ferroan_llsd::Map, key: &str) -> String {
    match map.get(key) {
        Some(value) => value.to_osd_string(),
        None => String::new(),
    }
}

/// The `Unable to cast object` text of the `(Hashtable)` cast at 57, for
/// the value the deserializer actually produced.
fn cast_message(actual: &str) -> String {
    format!("Unable to cast object of type '{actual}' to type 'System.Collections.Hashtable'.")
}

/// `new UUID(string)` (109). The OpenMetaverse `UUID` trims its input and
/// takes the dashed and the plain 32-hex forms in either case; the braced,
/// the `urn:` and the junk forms throw `Invalid UUID`, and
/// `request-credentials.json`'s scope cases record the braced refusal. The
/// uuid crate would take the braced and `urn:` forms and would not trim,
/// so the trim and the refusals are explicit.
fn parse_scope_uuid(text: &str) -> Result<Uuid, String> {
    let trimmed = text.trim();
    if trimmed.starts_with('{') || trimmed.starts_with("urn:") {
        return Err("Invalid UUID".to_string());
    }
    Uuid::parse_str(trimmed).map_err(|_| "Invalid UUID".to_string())
}

/// The two ways `Int32.Parse` (171) refuses a string, each answering the
/// runtime's own text through [`int32_message`]. `open.rs` reuses the parse
/// for Nini's `GetInt` reads, whose failures the probe showed are the same
/// two exceptions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Int32Error {
    /// `FormatException`: `The input string 'X' was not in a correct format.`
    Format,
    /// `OverflowException`: `Value was either too large or too small for an Int32.`
    Overflow,
}

/// The white `Int32.Parse` skips at the front and the back of a level: the
/// six ASCII controls and the space, and nothing else. This is not
/// `char::is_whitespace`: the `docs/found/Q28c.md` probe ran the pin's
/// parses over U+0085, U+00A0, U+1680, U+2000 to U+200A, U+2028, U+2029,
/// U+202F, U+205F and U+3000 and the pin refused every one, and the Q36a
/// re-run on the oracle's runtime refused U+0085, U+00A0 and U+3000 over
/// `Int32.Parse` itself (`fault-set-login-level-nbsp.xml` records the
/// wire case). [`crate::inventory::pgsql`] carries the same set for the
/// estate parser.
const PIN_WHITE: &[char] = &['\t', '\n', '\x0B', '\x0C', '\r', ' '];

/// `Int32.Parse` under the default `NumberStyles.Integer`: leading and
/// trailing white from [`PIN_WHITE`], one optional sign, ASCII digits — no
/// group separator (`fault-set-login-level-groups.xml` records the
/// `FormatException` for `"1,000"`) — and the i32 range
/// (`fault-set-login-level-overflow.xml`).
///
/// The tail is the runtime's rule and not a trim set: after the digits it
/// skips trailing white and then requires everything left to be NUL, so
/// `"7\0"`, `"7\0\0"` and `"7 \0"` answer 7 while `"7\0 "` answers the
/// `FormatException` — a NUL before white refuses. The trims run NUL-first
/// for that reason, as `crate::inventory::pgsql`'s `parsed` does. A leading
/// or interior NUL is never skipped.
pub(crate) fn parse_int32(text: &str) -> Result<i32, Int32Error> {
    let trimmed = text
        .trim_start_matches(PIN_WHITE)
        .trim_end_matches('\0')
        .trim_end_matches(PIN_WHITE);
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

/// The refusal texts, quoted from the recordings: the `Format` one quotes
/// the string the runtime was given.
fn int32_message(text: &str, error: Int32Error) -> String {
    match error {
        Int32Error::Format => {
            format!("The input string '{text}' was not in a correct format.")
        }
        Int32Error::Overflow => "Value was either too large or too small for an Int32.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::login::failed::FailedLoginResponse;

    struct Recorder;

    impl LoginService for Recorder {
        fn login(&self, request: &LoginRequest) -> LoginReply {
            // The echoed request is what the tests compare against the
            // recordings; the service slot itself is Q36b's.
            let _ = request;
            LoginReply::Failed(FailedLoginResponse::user_problem())
        }
        fn set_level(
            &self,
            _first: &str,
            _last: &str,
            _passwd: &str,
            _level: i32,
            _client_ip: SocketAddr,
        ) -> XmlValue {
            XmlValue::struct_of(vec![(
                "success".to_string(),
                XmlValue::Text("false".to_string()),
            )])
        }
    }

    fn handlers() -> LLLoginHandlers<'static> {
        LLLoginHandlers::new(&Recorder, false)
    }

    #[test]
    fn the_credential_rule_follows_the_pin() {
        let remote: SocketAddr = "192.0.2.10:50000".parse().expect("address");
        // A request without `first` answers the XML-RPC failure.
        let bad = XmlValue::struct_of(vec![(
            "last".to_string(),
            XmlValue::Text("Resident".to_string()),
        )]);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[bad], remote, None),
            Ok(failed_xmlrpc_response())
        );
        // A nil `first` too.
        let nil_first = XmlValue::struct_of(vec![
            ("first".to_string(), XmlValue::Nil),
            ("last".to_string(), XmlValue::Text("Resident".to_string())),
            ("passwd".to_string(), XmlValue::Text("pw".to_string())),
        ]);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[nil_first], remote, None),
            Ok(failed_xmlrpc_response())
        );
        // The zero-UUID key fails; anything else becomes "$1$" plus the key.
        let zero = XmlValue::struct_of(vec![
            ("first".to_string(), XmlValue::Text("F".to_string())),
            ("last".to_string(), XmlValue::Text("L".to_string())),
            ("web_login_key".to_string(), XmlValue::Text(ZERO_UUID.to_string())),
        ]);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[zero], remote, None),
            Ok(failed_xmlrpc_response())
        );
    }

    #[test]
    fn the_forwarded_for_rule_records_and_classifies() {
        assert_eq!(client_ip_from_xff(""), None);
        assert_eq!(client_ip_from_xff("not-an-address"), None);
        assert_eq!(
            client_ip_from_xff("203.0.113.9"),
            Some("203.0.113.9".parse().expect("ip"))
        );
        assert_eq!(
            client_ip_from_xff("203.0.113.9, 198.51.100.1"),
            Some("203.0.113.9".parse().expect("ip"))
        );
        assert_eq!(
            client_ip_from_xff("::1"),
            Some("::1".parse().expect("ip"))
        );
    }

    #[test]
    fn a_non_struct_param_is_a_cast_fault() {
        let remote: SocketAddr = "192.0.2.10:50000".parse().expect("address");
        let text = XmlValue::Text("oops".to_string());
        assert_eq!(
            handlers().handle_xmlrpc_login(&[text], remote, None),
            Err(cast_message("System.String"))
        );
        // No wire param: BaseHttpServer appended the caller endpoint at 0.
        assert_eq!(
            handlers().handle_xmlrpc_login(&[], remote, None),
            Err(cast_message("System.Net.IPEndPoint"))
        );
    }

    #[test]
    fn int32_parsing_keeps_the_recorded_texts() {
        // The recorded fault texts: junk, overflow, and the group
        // separator the en-US NumberStyles.Integer refuses.
        assert_eq!(parse_int32("not-a-level"), Err(Int32Error::Format));
        assert_eq!(
            int32_message("not-a-level", Int32Error::Format),
            "The input string 'not-a-level' was not in a correct format."
        );
        assert_eq!(parse_int32("99999999999999"), Err(Int32Error::Overflow));
        assert_eq!(
            int32_message("99999999999999", Int32Error::Overflow),
            "Value was either too large or too small for an Int32."
        );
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
        assert_eq!(parse_int32("99999999999999999999"), Err(Int32Error::Overflow));
        assert_eq!(parse_int32(""), Err(Int32Error::Format));
        assert_eq!(parse_int32("-"), Err(Int32Error::Format));
        // The Q36a probe: the pin's white is the six ASCII controls and the
        // space, so every Unicode whitespace refuses, leading or trailing.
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

    #[test]
    fn the_scope_uuid_rule_follows_the_recordings() {
        // request-credentials.json's scope cases: the garbage and the
        // braced form fault with the runtime's own text, the plain 32-hex
        // form and the dashed form parse.
        assert_eq!(parse_scope_uuid("not-a-uuid"), Err("Invalid UUID".to_string()));
        assert_eq!(
            parse_scope_uuid("{00000000-0000-0000-0000-000000000000}"),
            Err("Invalid UUID".to_string())
        );
        assert_eq!(
            parse_scope_uuid("00000000000000000000000000000001").ok(),
            Some(Uuid::from_u128(1))
        );
        assert_eq!(parse_scope_uuid(ZERO_UUID).ok(), Some(Uuid::nil()));
        // The probe's forms: upper case and padded inputs parse, the urn
        // form refuses like the braced one.
        assert_eq!(
            parse_scope_uuid(" 6BA7B8109DAD11D180B400C04FD430C8 ").ok(),
            Some(Uuid::parse_str("6ba7b810-9dad-11d1-80b4-00c04fd430c8").expect("uuid"))
        );
        assert_eq!(
            parse_scope_uuid("urn:uuid:6ba7b810-9dad-11d1-80b4-00c04fd430c8"),
            Err("Invalid UUID".to_string())
        );
    }

    #[test]
    fn a_blank_start_faults_with_the_runtime_text() {
        // request-credentials.json's start-blank case: a whitespace-only
        // start deserializes to null and 110-111 stringifies it without a
        // null check.
        let remote: SocketAddr = "192.0.2.10:50000".parse().expect("address");
        let blank_start = XmlValue::struct_of(vec![
            ("first".to_string(), XmlValue::Text("Fixture".to_string())),
            ("last".to_string(), XmlValue::Text("Resident".to_string())),
            ("passwd".to_string(), XmlValue::Text("pw".to_string())),
            ("start".to_string(), XmlValue::Nil),
        ]);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[blank_start], remote, None),
            Err(NULL_REFERENCE.to_string())
        );
        // The pin reads the scope before the start, so a garbage scope
        // faults with the UUID text first.
        let both = XmlValue::struct_of(vec![
            ("first".to_string(), XmlValue::Text("Fixture".to_string())),
            ("last".to_string(), XmlValue::Text("Resident".to_string())),
            ("passwd".to_string(), XmlValue::Text("pw".to_string())),
            ("start".to_string(), XmlValue::Nil),
            ("scope_id".to_string(), XmlValue::Text("not-a-uuid".to_string())),
        ]);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[both], remote, None),
            Err("Invalid UUID".to_string())
        );
    }

    #[test]
    fn the_llsd_indexer_is_lenient_as_recorded() {
        // request-llsd.json's missing_key case: the OSDMap indexer answers
        // a missing key with the empty text, and the call goes on.
        let mut map = ferroan_llsd::Map::new();
        map.insert(
            "version".to_string(),
            Llsd::String("Ferroan Bot 0.1.0".to_string()),
        );
        assert_eq!(indexed_text(&map, "version"), "Ferroan Bot 0.1.0");
        assert_eq!(indexed_text(&map, "channel"), "");
    }
}
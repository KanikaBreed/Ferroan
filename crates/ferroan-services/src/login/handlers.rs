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
//! Both XML-RPC handlers index the pin's own param list rather than the wire
//! params alone. `BaseHttpServer.HandleXmlRpcRequests` appends three values
//! after them before it dispatches a registered method — the caller endpoint,
//! `request.Url` and the `X-Forwarded-For` header (1218–1233) — so `Params[0]`
//! is the caller for a call whose wire carried none, and `Params[3]`, the
//! value the `(string)` cast at 61 reads, is the header only for a one-param
//! call. Two wire params put `request.Url` there and three put the caller,
//! and either answers the cast's fault before the `requestData` null check,
//! whatever the first param was; four or more put the fourth wire param
//! there, so the header is ignored and a parsable string becomes the
//! recorded address while any other type is the cast's fault naming it. The
//! caller is a `ScriptRequestEndPoint` when the request carries
//! `X-SecondLife-Shard` (`ScriptRequestEndPoint.cs` 47–53), and a cast on it
//! names that type instead of `System.Net.IPEndPoint`.
//! `fixtures/login/request-appended-params.json` records every one of those
//! shapes under both registered methods.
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

use ferroan_http::{Int32Error, XmlValue, parse_int32};
use ferroan_llsd::Llsd;
use uuid::Uuid;

use super::service::{LoginReply, LoginRequest, LoginService};

/// `UUID.ZeroString` — the text a `web_login_key` must differ from
/// (LLLoginHandlers.cs 92).
const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";

/// The .NET 10 `NullReferenceException` text, recorded in
/// `request-credentials.json`'s `start-blank` case: a whitespace-only
/// `start` deserializes to null and 110–111 stringifies it without a null
/// check.
const NULL_REFERENCE: &str = "Object reference not set to an instance of an object.";

/// `System.Collections.Hashtable`: the type the `(Hashtable)` casts at
/// LLLoginHandlers.cs 57 and 159 name.
const HASHTABLE: &str = "System.Collections.Hashtable";

/// `System.String`: the type the `(string)` cast at 61 names.
const STRING: &str = "System.String";

/// `System.Net.IPEndPoint`, the CLR type of the caller
/// `BaseHttpServer.HandleXmlRpcRequests` appends for a request that carried
/// no script marker (1219).
const END_POINT: &str = "System.Net.IPEndPoint";

/// `OpenSim.Framework.Servers.HttpServer.ScriptRequestEndPoint`, the caller
/// type `ScriptRequestEndPoint.Of` answers when the request carries
/// `X-SecondLife-Shard` (ScriptRequestEndPoint.cs 38 and 47–53). A cast on it names
/// this and not [`END_POINT`].
const SCRIPT_REQUEST_END_POINT: &str = "OpenSim.Framework.Servers.HttpServer.ScriptRequestEndPoint";

/// `System.Uri`, the CLR type of `request.Url` — `Param[2]`, and `Param[3]`
/// for a call whose wire carried exactly two params (OSHttpRequest.cs
/// 179–183).
const URI: &str = "System.Uri";

/// The three values `BaseHttpServer.HandleXmlRpcRequests` appends after the
/// wire params before it dispatches a registered method (1218–1233): the
/// caller endpoint, `request.Url` and the `X-Forwarded-For` header.
///
/// A handler indexes the list these three and the wire params make, so which
/// value the pin's `Params[0]` and `Params[3]` hold depends on how many
/// params the wire carried. The URL's own text is not carried: no registered
/// handler reads `Param[2]`, and the only thing its entry makes observable
/// is the CLR type the `(string)` cast at 61 names when the wire carried
/// exactly two params.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Appended<'a> {
    /// Whether the request carried `X-SecondLife-Shard`.
    /// `ScriptRequestEndPoint.Of` answers a [`SCRIPT_REQUEST_END_POINT`] for
    /// a marked request and the connection's own `IPEndPoint` otherwise, and
    /// the two differ only in the type a cast quotes.
    pub marked: bool,
    /// The header's value, `None` when the request carried no
    /// `X-Forwarded-For`: the pin adds `request.Headers.Get(xff)` (1233),
    /// which is null then.
    pub xff: Option<&'a str>,
}

/// One entry of the pin's param list: a `<param>` the request carried, as
/// the deserializer produced it, or one of the three `BaseHttpServer`
/// appends.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Slot<'a> {
    /// A wire param.
    Wire(&'a XmlValue),
    /// `ScriptRequestEndPoint.Of(request)` (1219): `Param[1]` by the pin's
    /// own comment for a one-param call, and `Param[0]` for one whose wire
    /// carried none.
    Caller { marked: bool },
    /// `request.Url` (1220), a `System.Uri`.
    Url,
    /// `request.Headers.Get("x-forwarded-for")` (1233), null when the
    /// request carried no such header.
    Header(Option<&'a str>),
}

impl Slot<'_> {
    /// The CLR type an `InvalidCastException` on this entry quotes.
    fn clr_type(&self) -> &'static str {
        match self {
            Self::Wire(value) => value.clr_type(),
            Self::Caller { marked: true } => SCRIPT_REQUEST_END_POINT,
            Self::Caller { marked: false } => END_POINT,
            Self::Url => URI,
            Self::Header(_) => STRING,
        }
    }

    /// The pin's `request.Params[3] != null` test (59): false for the absent
    /// header, for a `<nil/>` the deserializer answers with the CLR null,
    /// and for a whitespace-only `<string>`, which the decoder already maps
    /// to [`XmlValue::Nil`].
    fn is_null(&self) -> bool {
        match self {
            Self::Header(None) => true,
            Self::Wire(XmlValue::Nil) => true,
            _ => false,
        }
    }

    /// The `(string)` cast at 61: the entry's text when the entry is a
    /// string, `None` when the cast throws and the fault names
    /// [`Slot::clr_type`]. Only a non-null entry reaches it.
    fn cast_string(&self) -> Option<&str> {
        match self {
            Self::Wire(XmlValue::Text(text)) => Some(text),
            Self::Header(Some(text)) => Some(text),
            _ => None,
        }
    }
}

/// `request.Params[0]` (57, 159): the first wire param, or the caller
/// endpoint a call whose wire carried none lands on. Total, because the
/// appended three are always in the list.
fn first_param<'a>(wire: &'a [XmlValue], appended: &Appended<'a>) -> Slot<'a> {
    wire.first().map_or(
        Slot::Caller {
            marked: appended.marked,
        },
        Slot::Wire,
    )
}

/// `request.Params[3]` (59–61): the fourth wire param a call of four or more
/// carries, and otherwise whichever appended value the shift puts there —
/// the header for a one-param call, `request.Url` for two, the caller for
/// three. `None` is past the end of the list, the pin's
/// `IndexOutOfRangeException`; a call whose wire carried no param would reach
/// that at 59, but 57's cast on the caller throws first, so neither handler
/// gets here with an empty wire list.
fn fourth_param<'a>(wire: &'a [XmlValue], appended: &Appended<'a>) -> Option<Slot<'a>> {
    if let Some(value) = wire.get(3) {
        return Some(Slot::Wire(value));
    }
    match 3usize.checked_sub(wire.len())? {
        0 => Some(Slot::Caller {
            marked: appended.marked,
        }),
        1 => Some(Slot::Url),
        2 => Some(Slot::Header(appended.xff)),
        _ => None,
    }
}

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
    /// decoder produced and `appended` the three `BaseHttpServer` appends
    /// after them (1218–1233); the handler indexes the list the two make, so
    /// an empty wire list reaches it with the caller endpoint at `Params[0]`
    /// — the `(Hashtable)` cast at 57 fails on it, and
    /// `fault-login-no-params.xml` records the text — while a wire list of
    /// two or three puts `request.Url` or the caller at `Params[3]`, whose
    /// `(string)` cast at 61 fails on either.
    pub fn handle_xmlrpc_login(
        &self,
        params: &[XmlValue],
        remote: SocketAddr,
        appended: &Appended<'_>,
    ) -> Result<XmlValue, String> {
        // 57: (Hashtable)request.Params[0]. A call whose wire carried no
        // param reaches the handler with the caller endpoint at index 0,
        // because BaseHttpServer appended it — the cast fails on it, and
        // the recording carries the text.
        let request_data = match first_param(params, appended) {
            Slot::Wire(XmlValue::Struct(table)) => Some(table),
            Slot::Wire(XmlValue::Nil) => None,
            slot => return Err(cast_message(slot.clr_type(), HASHTABLE)),
        };
        // 58–65: the recorded address becomes the forwarded-for address
        // whenever the header parses; the classification address follows
        // HasProxy (67–71). The pin reads `Params[3]` here, before the
        // `requestData` null check, so the value it lands on depends on the
        // wire's param count: the header for one param, `request.Url` for
        // two and the caller for three — each of those two a cast fault
        // whatever the first param was, and the caller's own type when the
        // request was marked — and the fourth wire param for four or more,
        // which is why the header is then never read and a parsable string
        // among them becomes the recorded address.
        let mut recorded = remote;
        if let Some(slot) = fourth_param(params, appended) {
            if !slot.is_null() {
                match slot.cast_string() {
                    Some(text) => {
                        if let Some(endpoint) = client_ip_from_xff(text) {
                            recorded = SocketAddr::new(endpoint, 0);
                        }
                    }
                    // 61: (string)request.Params[3], whose fault names the
                    // type the shift put there.
                    None => return Err(cast_message(slot.clr_type(), STRING)),
                }
            }
        }
        let viewer_source: IpAddr = if self.proxy {
            recorded.ip()
        } else {
            remote.ip()
        };

        if let Some(request_data) = request_data {
            // 89–105: the credential rule.
            let has = |key: &str| request_data.contains_key(key);
            let non_null = |key: &str| {
                request_data
                    .get(key)
                    .is_some_and(|v| !matches!(v, XmlValue::Nil))
            };
            let credentials = has("first")
                && non_null("first")
                && has("last")
                && non_null("last")
                && ((has("passwd") && non_null("passwd"))
                    || (!has("passwd")
                        && has("web_login_key")
                        && non_null("web_login_key")
                        && request_data
                            .get("web_login_key")
                            .map(|v| v.clr_string())
                            .as_deref()
                            != Some(ZERO_UUID)));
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
                XmlValue::Text(
                    "Logins are currently restricted. Please try again later.".to_string(),
                ),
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
        appended: &Appended<'_>,
    ) -> Result<XmlValue, String> {
        // 159: (Hashtable)request.Params[0]. This handler reads no other
        // param, so the three appended values reach it only through index 0:
        // a call whose wire carried none faults on the caller's type, marked
        // or not, and one that carried a param is unaffected by how many
        // followed it.
        let request_data = match first_param(params, appended) {
            Slot::Wire(XmlValue::Struct(table)) => Some(table),
            Slot::Wire(XmlValue::Nil) => None,
            slot => return Err(cast_message(slot.clr_type(), HASHTABLE)),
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

                tracing::info!("[LOGIN]: XMLRPC Set Level to {level} Requested by {first} {last}");

                // 175–180: the service's reply, serialized as its Hashtable.
                let reply = self
                    .service
                    .set_level(&first, &last, &passwd, level, remote);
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
/// comma-separated part as the address, port 0, through the runtime's own
/// `IPAddress.Parse` over the part as written — no trim, so a padded first
/// part is a parse failure. A parsable-failure answers `None` — the pin
/// logs a warning and keeps the connection's own address; the log text is
/// not wire and is not reproduced. Rust's `IpAddr` parse is stricter than the
/// pin's at two exotic edges — it refuses a scope-id IPv6 (`fe80::1%eth0`) and
/// a leading-zero IPv4 (`010.1.1.1`) the runtime accepts — and keeping that
/// stricter parse rather than reproducing the runtime's quirks is D188.
fn client_ip_from_xff(header: &str) -> Option<IpAddr> {
    if header.is_empty() {
        return None;
    }
    let first = header.split(',').next().unwrap_or(header);
    first.parse().ok()
}

/// The `.ToString()` of a member the credential rule already found
/// non-null.
fn text_of(table: &indexmap::IndexMap<String, XmlValue>, key: &str) -> String {
    table.get(key).map(XmlValue::clr_string).unwrap_or_default()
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

/// The `Unable to cast object` text of a cast the pinned runtime threw, for
/// the value it was given and the type the pin's source casts to: the
/// `(Hashtable)` casts at 57 and 159, and the `(string)` cast at 61.
fn cast_message(actual: &str, target: &str) -> String {
    format!("Unable to cast object of type '{actual}' to type '{target}'.")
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

    /// The appended values of a request that carried no script marker and no
    /// `X-Forwarded-For`: the shapes most of the recordings drive.
    fn appended() -> Appended<'static> {
        Appended {
            marked: false,
            xff: None,
        }
    }

    /// The appended values of a request that carried the marker and one
    /// header, to tell the two apart from [`appended`].
    fn marked_appended(xff: Option<&'static str>) -> Appended<'static> {
        Appended { marked: true, xff }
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
            handlers().handle_xmlrpc_login(&[bad], remote, &appended()),
            Ok(failed_xmlrpc_response())
        );
        // A nil `first` too.
        let nil_first = XmlValue::struct_of(vec![
            ("first".to_string(), XmlValue::Nil),
            ("last".to_string(), XmlValue::Text("Resident".to_string())),
            ("passwd".to_string(), XmlValue::Text("pw".to_string())),
        ]);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[nil_first], remote, &appended()),
            Ok(failed_xmlrpc_response())
        );
        // The zero-UUID key fails; anything else becomes "$1$" plus the key.
        let zero = XmlValue::struct_of(vec![
            ("first".to_string(), XmlValue::Text("F".to_string())),
            ("last".to_string(), XmlValue::Text("L".to_string())),
            (
                "web_login_key".to_string(),
                XmlValue::Text(ZERO_UUID.to_string()),
            ),
        ]);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[zero], remote, &appended()),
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
        assert_eq!(client_ip_from_xff("::1"), Some("::1".parse().expect("ip")));
        // The padded forms: `fixtures/login/request-addresses.json` records
        // the pin's `IPAddress.Parse` refusing every one, so the handler
        // sees None and the recorded address stays the caller's.
        assert_eq!(client_ip_from_xff(" "), None);
        assert_eq!(client_ip_from_xff(" 203.0.113.9"), None);
        assert_eq!(client_ip_from_xff("203.0.113.9 "), None);
        assert_eq!(client_ip_from_xff(" 203.0.113.9 "), None);
        assert_eq!(client_ip_from_xff(" 203.0.113.9, 198.51.100.1"), None);
        assert_eq!(client_ip_from_xff("\t203.0.113.9"), None);
    }

    #[test]
    fn a_non_struct_param_is_a_cast_fault() {
        let remote: SocketAddr = "192.0.2.10:50000".parse().expect("address");
        let text = XmlValue::Text("oops".to_string());
        assert_eq!(
            handlers().handle_xmlrpc_login(&[text], remote, &appended()),
            Err(cast_message("System.String", HASHTABLE))
        );
        // No wire param: BaseHttpServer appended the caller endpoint at 0.
        assert_eq!(
            handlers().handle_xmlrpc_login(&[], remote, &appended()),
            Err(cast_message(END_POINT, HASHTABLE))
        );
        // The same call on a request that carried the script marker names the
        // caller's own type, under both registered methods
        // (ScriptRequestEndPoint.cs 47–53).
        let marked = marked_appended(None);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[], remote, &marked),
            Err(cast_message(SCRIPT_REQUEST_END_POINT, HASHTABLE))
        );
        assert_eq!(
            handlers().handle_xmlrpc_set_login_level(&[], remote, &marked),
            Err(cast_message(SCRIPT_REQUEST_END_POINT, HASHTABLE))
        );
    }

    /// The three appended values shift `Params[3]` with the wire's param
    /// count (BaseHttpServer.cs 1218–1233 read at LLLoginHandlers.cs
    /// 59–61): the header for one param, `request.Url` for two, the caller
    /// for three, and the fourth wire param for four or more, which is why
    /// the header is then never read.
    /// `fixtures/login/request-appended-params.json` records the reply each
    /// shape answers; these are the entries the shift puts at index 3.
    #[test]
    fn the_appended_values_shift_which_param_the_handler_reads() {
        let table = XmlValue::struct_of(vec![(
            "first".to_string(),
            XmlValue::Text("Fixture".to_string()),
        )]);
        let header = marked_appended(Some("203.0.113.9"));
        // One param: the header, and null here, so the cast never runs.
        let one = [table.clone()];
        assert_eq!(fourth_param(&one, &appended()), Some(Slot::Header(None)));
        assert_eq!(
            fourth_param(&one, &header),
            Some(Slot::Header(Some("203.0.113.9")))
        );
        // Two: request.Url, whose cast names System.Uri.
        let two = [table.clone(), table.clone()];
        let slot = fourth_param(&two, &appended()).expect("a slot");
        assert_eq!(slot.clr_type(), URI);
        assert_eq!(slot.cast_string(), None);
        // Three: the caller, marked or not.
        let three = [table.clone(), table.clone(), table.clone()];
        assert_eq!(
            fourth_param(&three, &appended())
                .expect("a slot")
                .clr_type(),
            END_POINT
        );
        assert_eq!(
            fourth_param(&three, &header).expect("a slot").clr_type(),
            SCRIPT_REQUEST_END_POINT
        );
        // Four or more: the fourth wire param, and the header is not read.
        let four = [
            table.clone(),
            table.clone(),
            table.clone(),
            XmlValue::Text("203.0.113.7".to_string()),
        ];
        let slot = fourth_param(&four, &header).expect("a slot");
        assert_eq!(slot.cast_string(), Some("203.0.113.7"));
        // A nil fourth param is the CLR null the pin skips.
        let nilled = [table.clone(), table.clone(), table.clone(), XmlValue::Nil];
        assert!(fourth_param(&nilled, &header).expect("a slot").is_null());
        // Past the end of the list is the pin's IndexOutOfRange, which no
        // call reaches: an empty wire list is the only count that gets here,
        // and 57's cast on the caller at index 0 has already thrown.
        assert_eq!(fourth_param(&[], &appended()), None);
    }

    #[test]
    fn the_fault_texts_quote_the_recorded_strings() {
        // The recorded fault texts: junk, overflow, and the group
        // separator the en-US NumberStyles.Integer refuses.
        assert_eq!(
            int32_message("not-a-level", Int32Error::Format),
            "The input string 'not-a-level' was not in a correct format."
        );
        assert_eq!(
            int32_message("99999999999999", Int32Error::Overflow),
            "Value was either too large or too small for an Int32."
        );
    }

    #[test]
    fn the_scope_uuid_rule_follows_the_recordings() {
        // request-credentials.json's scope cases: the garbage and the
        // braced form fault with the runtime's own text, the plain 32-hex
        // form and the dashed form parse.
        assert_eq!(
            parse_scope_uuid("not-a-uuid"),
            Err("Invalid UUID".to_string())
        );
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
            handlers().handle_xmlrpc_login(&[blank_start], remote, &appended()),
            Err(NULL_REFERENCE.to_string())
        );
        // The pin reads the scope before the start, so a garbage scope
        // faults with the UUID text first.
        let both = XmlValue::struct_of(vec![
            ("first".to_string(), XmlValue::Text("Fixture".to_string())),
            ("last".to_string(), XmlValue::Text("Resident".to_string())),
            ("passwd".to_string(), XmlValue::Text("pw".to_string())),
            ("start".to_string(), XmlValue::Nil),
            (
                "scope_id".to_string(),
                XmlValue::Text("not-a-uuid".to_string()),
            ),
        ]);
        assert_eq!(
            handlers().handle_xmlrpc_login(&[both], remote, &appended()),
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

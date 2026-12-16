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
//   Source/OpenSim.ApplicationPlugins.RemoteController/RemoteAdminPlugin.cs
//   Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs
//   Source/OpenSim.Framework.Servers/MainServer.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The remote-admin XML-RPC listener and its auth (P5.74, Q688).
//!
//! Everything here follows `RemoteAdminPlugin.cs` at Pin10 `7dbaf74dd6`: the
//! configuration read (91–121 and 170), the name table (124–167 and 177), the
//! registration branches (176–194), the request dispatch
//! (`BaseHttpServer.HandleXmlRpcRequests` 1133–1287) and the auth
//! (`InvokeXmlRpcMethod` 215–242, `FailIfRemoteAdminNotAllowed` 244–259,
//! `CheckStringParameters` 2431–2446). The recordings are
//! `fixtures/remote-admin/`, written by `tools/remote-admin-oracle` from the
//! pinned C#: `auth.json` runs the plugin's own `InvokeXmlRpcMethod`,
//! `http.json` runs the pinned `BaseHttpServer` and posts to it, `methods.json`
//! is the two-way cross-read of the name table, `ini.json` is the pin's own
//! Nini answering for the shipped file, and `reset-land.json` runs the pin's
//! own `XmlRpcResetLand` body over its three-parcel world, recording the reply,
//! the log lines, every kept `LandData` field and the two parsers' probe
//! spellings (P5.76b, Q696).
//!
//! # What this module is not
//!
//! It carries one method body: `admin_reset_land` (P5.76b, Q696), which
//! [`RemoteAdmin::reset_land`] ports. Every other name in [`METHOD_NAMES`]
//! belongs to a later row: P5.75 creates a region, P5.75b alerts, broadcasts,
//! dialogs and reports the version, P5.76 lists agents and teleports, P5.76a
//! manages users, P5.77 loads and saves an OAR, P5.77b reads the access list
//! and runs a console command, and P5.77a does the XML and the heightmap. A
//! registered name whose body has not landed answers what the pin answers when
//! a method throws — `InvokeXmlRpcMethod`'s catch at 232–239, so `success`
//! false and a message. The message is Ferroan's own and is recorded in
//! [docs/found/Q688.md](../../../docs/found/Q688.md); the shape is the pin's.
//!
//! # The bind policy
//!
//! Section 5 item 4 of [the Phase 5 region
//! plan](../../../docs/plans/PHASE5-REGION-FEATURES.md) was accepted on
//! 10 December 2026 and recorded as [D179](../../../docs/DECISIONS.md): stay off
//! unless `enabled` is true, and refuse to bind while the password is empty or
//! still the shipped word. The last clause is a
//! departure from the pin, which binds and then accepts any non-empty password
//! when none is configured (TB226, recorded in `auth.json` under "no password is
//! configured"). The shipped `RegionServerDefaults.ini` sets
//! `access_password = unknown` (1893), so [`SHIPPED_PASSWORD`] is the word that
//! trips it, and the shipped file's `enabled = false` (1883) already leaves the
//! listener off.
//!
//! # Member order
//!
//! A reply's struct members go out in ordinal key order. A `Hashtable` of
//! strings enumerates in a per-process order because .NET randomises string
//! hashes, so the pin's own member order is not reproducible between runs;
//! `tools/login-oracle` sorts for the same reason and `auth.json` records the
//! sorted order.

use std::borrow::Cow;
use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::body::HttpBody;
use axum::extract::State;
use axum::extract::connect_info::ConnectInfo;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use base64::Engine;
use flate2::read::GzDecoder;
use std::future::poll_fn;
use std::io::Read;
use std::pin::Pin;

use ferroan_diag::{self, Kind, REMOTE_ADMIN_REQUEST_BODY};
use ferroan_http::xmlrpc::XmlValue;
use ferroan_llsd::xml::{self, Element};
use ferroan_scene::{TerrainError, TerrainFrame};
use uuid::Uuid;

use crate::config::RemoteAdminSettings;

/// Bytes in one remote-admin XML-RPC request body (`remote-admin.request-body`).
///
/// The pin's only cap is the one its HTTP parser puts on every request:
/// `OSHttpServer/HttpRequest.cs` 15 declares `MAXCONTENTLENGTH` as
/// `250 * 1024 * 1024`, and 327–328 answers `413 Request Entity Too Large` when
/// the declared `Content-Length` is past it. `XmlRpcRequestDeserializer` itself
/// has no cap, so this bound is the pin's HTTP-layer one and nothing tighter.
pub const MAX_REQUEST_BODY: usize = 250 * 1024 * 1024;

/// The password the shipped `RegionServerDefaults.ini` sets (1893).
///
/// Section 5 item 4 refuses to bind while the configured password is this word,
/// because an operator who left it has not chosen one.
pub const SHIPPED_PASSWORD: &str = "unknown";

/// `XmlRpcErrorCodes.SERVER_ERROR_METHOD`, the fault code
/// `BaseHttpServer.HandleXmlRpcRequests` answers for a method nobody registered
/// (1266–1268). `fixtures/remote-admin/http.json` records the value under
/// `error_codes`.
pub const SERVER_ERROR_METHOD: i32 = -32601;

/// The method `RemoteAdminPlugin.cs` 176–177 adds only when `enabled_methods`
/// is not empty, and P5.77b gives its body.
pub const CONSOLE_COMMAND_METHOD: &str = "admin_console_command";

/// The names `RemoteAdminPlugin.Initialise` puts in its `availableMethods`
/// table, in the order it adds them (124–167), before the conditional
/// [`CONSOLE_COMMAND_METHOD`] (177).
///
/// `fixtures/remote-admin/methods.json` is the cross-read: the oracle lifts
/// these names out of the pinned source in source order and the test compares
/// the two, so a name the pin adds or drops fails the build.
pub const METHOD_NAMES: &[&str] = &[
    "admin_alert_user",
    "admin_broadcast",
    "admin_create_region",
    "admin_delete_region",
    "admin_close_region",
    "admin_modify_region",
    "admin_region_query",
    "admin_shutdown",
    "admin_dialog",
    "admin_restart",
    "admin_load_heightmap",
    "admin_save_heightmap",
    "admin_reset_land",
    "admin_get_agents",
    "admin_teleport_agent",
    "admin_create_user",
    "admin_create_user_email",
    "admin_exists_user",
    "admin_update_user",
    "admin_authenticate_user",
    "admin_load_xml",
    "admin_save_xml",
    "admin_load_oar",
    "admin_save_oar",
    "admin_acl_clear",
    "admin_acl_add",
    "admin_acl_remove",
    "admin_acl_list",
    "admin_estate_reload",
    "admin_refresh_search",
    "admin_refresh_map",
    "admin_get_opensim_version",
    "admin_get_agent_count",
];

/// What the configuration decides about the listener.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindPolicy {
    /// `[RemoteAdmin]` is absent or `enabled` is false (91–95). Nothing binds
    /// and no route is served, which is what the shipped file gives.
    Off,
    /// Section 5 item 4: `enabled` is true but no usable password is configured.
    /// Nothing binds, and the refusal is logged.
    Refused(BindRefusal),
    /// `port` is zero, so the plugin gets the region's own HTTP server
    /// (`MainServer.GetHttpServer` 377–380 answers `DefaultServer` for port 0
    /// and never reads the address). The XML-RPC dispatch goes on that server's
    /// root, which is the only path `BaseHttpServer.HandleRequest` dispatches it
    /// from (639–701).
    Shared,
    /// `port` is non-zero, so a server of its own is created and started
    /// (`MainServer.cs` 387–399). `address` is `None` when `bind_ip_address` is
    /// empty, and the server then binds where `[Network] bind_ip_address` says
    /// (118–120).
    Listen { address: Option<IpAddr>, port: u16 },
}

/// Why section 5 item 4 refused to bind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BindRefusal {
    /// `access_password` is absent or empty. The pin binds here and accepts any
    /// non-empty password (TB226, `FailIfRemoteAdminNotAllowed` 253).
    EmptyPassword,
    /// `access_password` is still [`SHIPPED_PASSWORD`].
    ShippedPassword,
    /// `bind_ip_address` is not an address. `RemoteAdminPlugin.cs` 120 parses it
    /// with `IPAddress.Parse`, not `TryParse`, so the pin throws an
    /// `ArgumentException` that its `catch (NullReferenceException)` at 197 does
    /// not catch and no listener is created. Ferroan refuses to bind and logs
    /// the value instead of falling back to every interface, which is the other
    /// way a typo would move a listener.
    BadAddress(String),
}

impl BindRefusal {
    /// The reason the log line and the found record carry.
    pub fn reason(&self) -> Cow<'_, str> {
        match self {
            Self::EmptyPassword => Cow::Borrowed("access_password is empty"),
            Self::ShippedPassword => Cow::Borrowed("access_password is still the shipped word"),
            Self::BadAddress(value) => Cow::Owned(format!(
                "[RemoteAdmin] bind_ip_address \"{value}\" is not an IP address"
            )),
        }
    }
}

/// A configured name that is not a registered method (TB242).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownMethod(pub String);

impl std::fmt::Display for UnknownMethod {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "[RemoteAdmin] enabled_methods names {0}, which RemoteAdminPlugin does not register",
            self.0
        )
    }
}

impl std::error::Error for UnknownMethod {}

/// The listener's state: the password, the address list and the registered
/// names. Built once from the configuration, as the plugin builds them once in
/// `Initialise`.
#[derive(Clone)]
pub struct RemoteAdmin {
    /// `m_requiredPassword` (100). Empty means the pin accepts any non-empty
    /// password; [`BindPolicy::Refused`] keeps that case from binding, so the
    /// listener never runs with it empty.
    password: String,
    /// `m_accessIP` (103–115). Empty means every address is allowed (246).
    allowed: HashSet<String>,
    /// The names `AddXmlRPCHandler` registered (185, 192).
    registered: HashSet<String>,
    /// `m_application` (57), as far as the ported bodies read it: the region's
    /// frame, which `XmlRpcResetLand`'s `ForEachScene` loop (2291) walks. `None`
    /// is a region without a frame, whose loop iterates no parcels and changes
    /// nothing — the pin's scene without a land channel. The region installs it
    /// where the frame exists (`main.rs`'s `serve`, as `ParcelIdCaps` holds
    /// the same handle); no other body reads it yet.
    scene: Option<Arc<TerrainFrame>>,
    /// Tests only (Q696's self-review): arms the reset door's refusal seam, so
    /// the body's frame-gone branch — the one reply shape the pin never emits —
    /// is reachable by a capture without a public stop API no production path
    /// wants. [`Self::reset_door_send`] reads it; no production path arms it.
    #[cfg(test)]
    door_refused: bool,
}

impl RemoteAdmin {
    /// Build the listener from the configuration, or report the configured name
    /// that is not a method (TB242).
    ///
    /// The pin lower-cases only the comparison against `"all"` (181) and looks
    /// every whitelist name up case-sensitively (192), so the whitelist is
    /// case-sensitive here too. A name it does not know throws
    /// `KeyNotFoundException`, and `Initialise` catches only
    /// `NullReferenceException` (197), so the pin fails to start. Ferroan
    /// returns the error and the caller stops startup rather than serve a
    /// whitelist it did not apply.
    ///
    /// `scene` is the region's frame for the bodies that write the scene
    /// (P5.76b's reset today); `None` leaves those bodies with no parcels to
    /// write, as the pin's `ForEachScene` leaves a server with no scene.
    pub fn new(
        settings: &RemoteAdminSettings,
        scene: Option<Arc<TerrainFrame>>,
    ) -> Result<Self, UnknownMethod> {
        Ok(Self {
            password: settings.access_password.clone(),
            allowed: settings.access_ip_addresses.iter().cloned().collect(),
            registered: register(&settings.enabled_methods)?,
            scene,
            #[cfg(test)]
            door_refused: false,
        })
    }

    /// What the configuration decides about the listener.
    ///
    /// A [`BindPolicy::Listen`] whose `address` is `None` binds where
    /// `[Network] bind_ip_address` says: the plugin passes `null` for the
    /// address when `bind_ip_address` is empty (118–120) and
    /// `MainServer.GetHttpServer` then uses `DefaultListenIPAddress`
    /// (`MainServer.cs` 394).
    pub fn bind_policy(settings: &RemoteAdminSettings, http_port: u16) -> BindPolicy {
        if !settings.enabled {
            return BindPolicy::Off;
        }
        if settings.access_password.is_empty() {
            return BindPolicy::Refused(BindRefusal::EmptyPassword);
        }
        if settings.access_password == SHIPPED_PASSWORD {
            return BindPolicy::Refused(BindRefusal::ShippedPassword);
        }
        // 119-120 reads and parses the address before 121 asks for the server,
        // so an unusable one is refused even when the port is zero and the
        // address would not be used.
        let address = match settings.bind_ip_address.as_str() {
            "" => None,
            text => match text.parse() {
                Ok(address) => Some(address),
                Err(_) => {
                    return BindPolicy::Refused(BindRefusal::BadAddress(text.to_owned()));
                }
            },
        };
        // GetHttpServer answers DefaultServer for port 0 (377–380) and again
        // when the port is the default server's own (382–385), so the dispatch
        // lands on the region's HTTP server and no socket of its own is bound.
        // Ferroan refuses `http_listener_ssl` and `https_listener` outright
        // (`config.rs` 437–445), so the default server is always that server and
        // the second test is `http_port`; where the pin's default server could be
        // the SSL one on `http_listener_sslport`, that configuration does not
        // start here.
        if settings.port == 0 || settings.port == http_port {
            return BindPolicy::Shared;
        }
        BindPolicy::Listen {
            address,
            port: settings.port,
        }
    }

    /// `BaseHttpServer.HandleXmlRpcRequests` (1133–1287) for one request body,
    /// with `RemoteAdminPlugin.InvokeXmlRpcMethod` (215–242) inside it.
    ///
    /// `caller` is the address the pin compares against the list, which is
    /// `remoteClient.Address.ToString()` (228). `gzip` is true when either
    /// `Content-Encoding` or `X-Content-Encoding` says `gzip` (1158).
    pub fn handle(&self, body: &[u8], caller: IpAddr, gzip: bool) -> Reply {
        // 1140–1153: an unreadable or empty body is 404 with no body and the
        // connection closed.
        if body.is_empty() {
            return Reply::NotFound;
        }
        let plain;
        let body: &[u8] = if gzip {
            let mut decoder = GzDecoder::new(body);
            let mut inflated = Vec::new();
            // The reader stops one byte past the cap, so the buffer can never
            // grow past it. Checking the length after `read_to_end` would admit
            // a few hundred KiB of gzip that expands to gigabytes and allocate
            // all of it first; the declared `Content-Length` check above says
            // nothing about what the stream holds.
            let mut bounded = (&mut decoder).take(MAX_REQUEST_BODY as u64 + 1);
            // 1155–1163 wraps the stream when either header says gzip, and the
            // catch at 1164–1173 covers only that construction, which reads nothing.
            // A body that is not gzip therefore fails inside the deserialize
            // block at 1176–1189, whose catch logs and leaves the request null,
            // so the answer is the 404 set at 1137 and not a 400. `http.json`
            // records both halves: a gzip body runs the method, and a body that
            // is not gzip answers 404 with no body. The reason here is flate2's
            // and not .NET's, which the pin logs instead.
            if let Some(error) = bounded.read_to_end(&mut inflated).err() {
                tracing::warn!(
                    target: "ferroan::remote-admin",
                    "Fail to decode XMLRPC request from {caller}: {error}"
                );
                return Reply::NotFound;
            }
            // One byte past the cap means the stream held more than the cap,
            // and it is refused before it is parsed.
            if inflated.len() > MAX_REQUEST_BODY {
                refuse_body(inflated.len());
                return Reply::TooLarge;
            }
            plain = inflated;
            &plain
        } else {
            body
        };
        self.dispatch(body, caller)
    }

    /// The dispatch once the body is plain text.
    fn dispatch(&self, body: &[u8], caller: IpAddr) -> Reply {
        let request = match MethodCall::parse(body) {
            Ok(request) => request,
            Err(error) => {
                // 1176–1189: a body the deserializer refuses is logged as a
                // warning and answered 404 with no body. The body argument
                // stays whole: the record takes the body's length alone, its
                // hex excerpt stops at `ferroan_diag`'s 256 bytes and its
                // error field at the crate's 4096, so the ring line is
                // bounded without a sample here. The error text is the half
                // the record does not bound — it also goes into the warning
                // below, which carries no cap of its own — so the parse
                // quotes it through [`sample`].
                ferroan_diag::log_malformed("remote-admin", body, &error);
                tracing::warn!(
                    target: "ferroan::remote-admin",
                    "Fail to decode XMLRPC request from {caller}: {error}"
                );
                return Reply::NotFound;
            }
        };
        // 1201–1203: a blank method name is 404 with no body. The pin tests
        // IsNullOrWhiteSpace on the name the deserializer produced and then
        // takes that name as it is: the lookup at 1212 is a dictionary hit on
        // the raw string and the fault at 1267 writes it back inside brackets.
        // The padded-name cases `http.json` records settle it — a registered
        // method posted ` admin_broadcast ` faults with the caller's own spaces
        // inside the brackets rather than dispatching — so nothing here trims
        // the name. The blank test keeps the pin's rule, a name of only
        // whitespace being blank.
        let name = &request.method;
        if name.trim().is_empty() {
            return Reply::NotFound;
        }
        if !self.registered.contains(name) {
            // 1262–1269: nobody registered the name, so the server answers a
            // fault. The CORS header is added only inside the branch where a
            // method was found (1260), so this reply carries none.
            return Reply::Xml {
                body: fault(
                    SERVER_ERROR_METHOD,
                    &format!("Requested method [{name}] not found"),
                ),
                cors: false,
            };
        }
        Reply::Xml {
            body: self.invoke(name, &request, caller),
            cors: true,
        }
    }

    /// `InvokeXmlRpcMethod` (215–242): the password and address checks, then
    /// the method body, with every failure answered as the pin answers it.
    fn invoke(&self, name: &str, request: &MethodCall, caller: IpAddr) -> Vec<u8> {
        let mut data: Vec<(String, Value)> = Vec::new();
        if let Err(message) = self.check(request, caller, &mut data) {
            // 232–239: a check threw, the catch logs and records the message.
            // `accepted` is already false when a check set it.
            tracing::error!(
                target: "ferroan::remote-admin",
                "Method {name} failed.  Exception {message}"
            );
            data.push(("success".to_owned(), Value::Boolean(false)));
            data.push(("error".to_owned(), Value::String(message)));
        } else {
            match name {
                // `XmlRpcResetLand` (2265-2309), P5.76b.
                "admin_reset_land" => self.reset_land(request, &mut data),
                // The body of a method this row does not own. What the pin
                // answers when a method throws is what answers here.
                _ => {
                    let message = format!("method {name} is not implemented in this build");
                    tracing::error!(
                        target: "ferroan::remote-admin",
                        "Method {name} failed.  Exception {message}"
                    );
                    data.push(("success".to_owned(), Value::Boolean(false)));
                    data.push(("error".to_owned(), Value::String(message)));
                }
            }
        }
        data.sort_by(|left, right| left.0.cmp(&right.0));
        response(&data)
    }

    /// `XmlRpcResetLand` (2265-2309, Pin10 `7dbaf74dd6`), P5.76b: the request's
    /// `group`, `music` and `flags` members written onto every parcel of the
    /// region, then `success` true (2306).
    ///
    /// Each member is read the way the pin reads it — `Contains` and not null,
    /// then the text `.ToString()` prints (2274-2284): `group` through
    /// `UUID.TryParse` and `flags` through `UInt32.TryParse`, either of which
    /// answering false leaves the field at its initial value and the parcel
    /// untouched (the pin records the failure in its log line and carries on —
    /// it is not an error reply), and `music` as the text however it came. An
    /// empty or all-whitespace `<string></string>` member is no write on
    /// either side: the reader captures no text for it and the deserializer
    /// boxes the null the guard skips (`Value::parse` records the mechanism,
    /// and `reset-land.json`'s empty and whitespace faces record the skip).
    /// The writes reach the scene through
    /// [`TerrainFrame::reset_land`], the frame thread's door for this request;
    /// the pin's `ForEachScene` loop (2291-2305) runs them synchronously on its
    /// own thread, and the ordering that leaves is recorded in
    /// [docs/found/Q696.md](../../../docs/found/Q696.md).
    fn reset_land(&self, request: &MethodCall, data: &mut Vec<(String, Value)>) {
        // The checks cast `Params[0]` to a struct before the body (224), so a
        // request that reaches here holds one; anything else would have been
        // answered by the cast's failure and never read.
        let members: &[(String, Value)] = match request.params.first() {
            Some(Value::Struct(members)) => members,
            _ => &[],
        };
        // 2274-2275: `set_group = UUID.TryParse(requestData["group"].ToString(), out groupID)`.
        let mut set_group = false;
        let mut group_id = Uuid::nil();
        if let Some(member) = member_value(members, "group")
            && let Some(parsed) = crate::xmlrpc::try_parse_uuid(&member.display_text())
        {
            set_group = true;
            group_id = parsed;
        }
        // 2276-2281: any member that is present and not null sets the music,
        // its text however the deserializer boxed it.
        let mut set_music = false;
        let mut music_url = String::new();
        if let Some(member) = member_value(members, "music") {
            music_url = member.display_text();
            set_music = true;
        }
        // 2283-2284: `set_flags = UInt32.TryParse(requestData["flags"].ToString(), out flags)`.
        let mut set_flags = false;
        let mut flags = 0u32;
        if let Some(member) = member_value(members, "flags")
            && let Some(parsed) = ferroan_services::parse_u32(&member.display_text())
        {
            set_flags = true;
            flags = parsed;
        }
        // 2286-2289: the request line, the parsed values the pin prints.
        tracing::info!(
            target: "ferroan::remote-admin",
            "{}",
            reset_land_request_log(
                set_group.then_some(group_id),
                set_music.then_some(music_url.as_str()),
                set_flags.then_some(flags),
            )
        );
        // 2291-2305: the scene loop. One region here is one scene: the frame
        // thread writes every parcel and answers with the map it then holds.
        // The body drops that answer — the pin's loop has finished by the time
        // the reply is written, and Ferroan's frame thread answers a moment
        // later (docs/found/Q696.md).
        let reset = ferroan_scene::parcels::ResetLand {
            group: set_group.then_some(group_id),
            music: set_music.then_some(music_url),
            flags: set_flags.then_some(flags),
        };
        if let Some(frame) = &self.scene
            && let Err(error) = self.reset_door_send(frame, reset)
        {
            // The frame is gone. The pin has no such failure — its method runs
            // beside the scene it writes — so the reply is the shape the pin's
            // catch writes for a method that threw (232-239), carrying
            // Ferroan's own message; docs/found/Q696.md records it.
            tracing::error!(
                target: "ferroan::remote-admin",
                "Method admin_reset_land failed.  Exception {error}"
            );
            data.push(("success".to_owned(), Value::Boolean(false)));
            data.push(("error".to_owned(), Value::String(error.to_string())));
            return;
        }
        // 2306: `responseData["success"] = true`.
        data.push(("success".to_owned(), Value::Boolean(true)));
        // 2307: the completion line.
        tracing::info!(
            target: "ferroan::remote-admin",
            "Reset Land Request complete"
        );
    }

    /// The reset door's send (P5.76b): the frame thread takes the request, or
    /// the door reports the frame gone with [`TerrainError::Stopped`].
    ///
    /// Under `cfg(test)`, [`Self::door_refused`] stands in for the send with
    /// that same refusal, so [`Self::reset_land`]'s frame-gone branch — the
    /// one reply shape the pin never emits, its method running beside the
    /// scene it writes — is reachable by a capture. A public stop API is the
    /// wrong shape for the seam: no production path wants one, and the
    /// region's own stop path drops every handle, the listener's included
    /// (docs/found/Q696.md records the decision). The door half is pinned by
    /// `ferroan-scene`'s `the_reset_door_refuses_a_stopped_frame`: a stopped
    /// frame's door gives exactly this refusal, and the send can report no
    /// other failure.
    fn reset_door_send(
        &self,
        frame: &TerrainFrame,
        reset: ferroan_scene::parcels::ResetLand,
    ) -> Result<ferroan_scene::Pending<Option<Arc<ferroan_scene::parcels::ParcelMap>>>, TerrainError>
    {
        #[cfg(test)]
        if self.door_refused {
            return Err(TerrainError::Stopped);
        }
        frame.reset_land(reset)
    }

    /// The two checks and the body call, in the pin's order.
    fn check(
        &self,
        request: &MethodCall,
        caller: IpAddr,
        data: &mut Vec<(String, Value)>,
    ) -> Result<(), String> {
        // 224: the first parameter must be the request struct. A parameter that
        // is missing or of another type throws here, before any check runs, and
        // the reply then carries only `success` and `error`.
        let endpoint = Value::Endpoint;
        let first = request.params.first().unwrap_or(&endpoint);
        let members = match first {
            Value::Struct(members) => members,
            Value::Nil => {
                // A `<nil/>` parameter casts to a null `Hashtable`, so the cast
                // at 224 succeeds and `CheckStringParameters`' `Contains` at
                // 2435 throws instead. The message is .NET's null-reference
                // text, which `auth.json` records under "the first parameter is
                // nil" rather than Ferroan reading it.
                return Err("Object reference not set to an instance of an object.".to_owned());
            }
            other => {
                return Err(format!(
                    "Unable to cast object of type '{0}' to type 'System.Collections.Hashtable'.",
                    other.clr_type()
                ));
            }
        };
        // 226 -> 2431-2446: the password key must be present and not empty.
        let password = match members.iter().find(|(key, _)| key == "password") {
            None => {
                data.push(("accepted".to_owned(), Value::Boolean(false)));
                return Err("missing string parameter password".to_owned());
            }
            // 2435 then 2440: the key present with a null value — a `<nil/>`
            // member, or an empty `<string></string>` or bare `<value></value>`,
            // which the deserializer boxes as the null like the nil does (the
            // parse arms record why) — so `Contains` is true and `(string)null`
            // does not throw at 228 either. The throw is `String.IsNullOrEmpty(null)`
            // at 2440, which gives the same message and the same `accepted` member
            // for both faces. `auth.json` records them under "the password member
            // is nil" and "the password is empty", and neither is the cast fault
            // the next arm answers: only a value that is neither null nor a string
            // boxes as something `(string)` refuses.
            Some((_, Value::Nil)) => {
                data.push(("accepted".to_owned(), Value::Boolean(false)));
                return Err("parameter password is empty".to_owned());
            }
            Some((_, Value::String(text))) => text,
            Some((_, other)) => {
                return Err(format!(
                    "Unable to cast object of type '{0}' to type 'System.String'.",
                    other.clr_type()
                ));
            }
        };
        // 228 -> 244-259: the address list first, then the password.
        let address = caller.to_string();
        if !self.allowed.is_empty() && !self.allowed.contains(&address) {
            tracing::warn!(
                target: "ferroan::remote-admin",
                "Unauthorized access blocked from IP {address}"
            );
            data.push(("accepted".to_owned(), Value::Boolean(false)));
            return Err("not authorized".to_owned());
        }
        if !self.password.is_empty() && password != &self.password {
            tracing::warn!(
                target: "ferroan::remote-admin",
                "Wrong password, blocked access from IP {address}"
            );
            data.push(("accepted".to_owned(), Value::Boolean(false)));
            return Err("wrong password".to_owned());
        }
        Ok(())
    }

    /// The router a server of its own serves (`MainServer.cs` 387–399).
    ///
    /// A fresh `BaseHttpServer` carries the root handler and nothing else, so
    /// the root is the only path that answers anything. `HandleRequest` tests
    /// the path at 639 and never the method, so a GET at the root reaches the
    /// XML-RPC dispatch like a POST does; every other path finds no handler and
    /// falls out with no buffer, which is 200, no body and the default content
    /// type. `OPTIONS` is answered before the path is tested (622–637), on any
    /// path. `fixtures/remote-admin/http.json` records each of those.
    pub fn router(admin: Arc<RemoteAdmin>) -> Router {
        Router::new()
            .route("/", any(root))
            .fallback(unmatched)
            .with_state(admin)
    }

    /// The middleware the region's own HTTP server carries when `port` is zero.
    ///
    /// Applied to the whole app, it answers the root for every method except
    /// `OPTIONS` and passes everything else on, so the caps fallback keeps
    /// answering `/` for `OPTIONS` exactly as it does today and no other route
    /// changes.
    pub async fn middleware(
        State(admin): State<Arc<RemoteAdmin>>,
        request: BoxedRequest,
        next: axum::middleware::Next,
    ) -> Response {
        if request.method() == Method::OPTIONS || request.uri().path() != "/" {
            return next.run(request).await;
        }
        root_with(&admin, request).await
    }
}

/// The member's value when the request struct holds it and it is not null: the
/// pin's `Contains(name) && requestData[name] != null` guard (2274, 2276, 2283)
/// in one place. The null is the deserializer's — a `<nil/>` boxes as null, and
/// so does a member whose text is empty or all whitespace ([`uncaptured_text`]
/// records the rule); [`Value::parse`] carries the boxings and
/// `reset-land.json`'s empty and whitespace faces record the skip. A repeated
/// member name never reaches here — [`MethodCall::parse`] refuses the body the
/// way the pin's deserializer does — so the first hit is the only hit.
fn member_value<'a>(members: &'a [(String, Value)], name: &str) -> Option<&'a Value> {
    members
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value)
        .filter(|value| !matches!(value, Value::Nil))
}

/// Whether a member's text fires no captured text node: empty, or made only
/// of the characters XML calls whitespace (#x20, #x9, #xD, #xA). The pinned
/// reader captures none for such content, so the deserializer boxes the
/// member as the null it still holds — the faces `reset-land.json` records —
/// while a non-breaking space is not a character XML calls whitespace, is
/// captured, and is a write of itself. The rule is the deserializer's and not
/// any one method's, so it reaches every member the body reads: `auth.json`
/// records the single-space password answering the empty member's message and
/// the non-breaking-space password answering `wrong password`, the pair that
/// separates this rule from keeping the text and from trimming by
/// [`char::is_whitespace`].
fn uncaptured_text(text: &str) -> bool {
    text.chars()
        .all(|character| matches!(character, ' ' | '\t' | '\r' | '\n'))
}

/// The pin's request line (2286-2289) rendered as the pin renders it: the
/// parsed group in `UUID.ToString()`'s canonical spelling, the music text as
/// the member carried it — cut through the `sample` prefix when it passes the
/// helper's bound, since the text is caller-controlled and this record is a
/// second materialisation of it (see the inline note) — the flags in decimal,
/// and `unchanged` for each field the request did not set. Ferroan's
/// remote-admin lines carry the pin's text without the `[RADMIN]: ` prefix, as
/// Q688's already do; `fixtures/remote-admin/reset-land.json` records the pin's
/// rendered lines and the unit test requires this function against them, prefix
/// stripped. The pin logs the music member whole; every recorded case carries
/// text far under the cut, so the recorded lines stay byte-identical.
fn reset_land_request_log(group: Option<Uuid>, music: Option<&str>, flags: Option<u32>) -> String {
    let group = group.map_or_else(|| "unchanged".to_owned(), |id| id.to_string());
    // The music text is caller-controlled and bounded only by the request-body
    // cap (`remote-admin.request-body`, 250 MiB), and this log record is a
    // second materialisation of it: cut it through the same `sample` prefix the
    // parse errors already use, so one authenticated reset cannot put a 250 MiB
    // record into the log. The cut bounds the length, not the content: `sample`
    // keeps a 160-byte prefix on a character boundary and appends the full
    // length, and leaves whatever control characters the text carries — a
    // newline, say — for the line to render as the pin's does, since the pin
    // logs the member whole and escapes nothing (2286-2289). The cut is a
    // formatting cap, not a bound that refuses or charges anything; the readout
    // is the appended length, and the recorded cases are far under it
    // (docs/found/Q696.md).
    let music = music.map(sample).unwrap_or_else(|| "unchanged".to_owned());
    let flags = flags.map_or_else(|| "unchanged".to_owned(), |value| value.to_string());
    format!("Received Reset Land Request group={group} musicURL={music} flags={flags}")
}

/// The names `AddXmlRPCHandler` would register for `enabled_methods`.
///
/// 176–177 adds [`CONSOLE_COMMAND_METHOD`] whenever the key is not empty, and
/// 181–194 then either registers every name in the table or only the named ones.
/// An empty key therefore registers everything except the console command,
/// which is what the pin's own comment (172–175) says and what the code does.
pub fn registered_names(enabled_methods: &str) -> Vec<String> {
    let mut names: Vec<String> = METHOD_NAMES.iter().map(|name| (*name).to_owned()).collect();
    if !enabled_methods.is_empty() {
        names.push(CONSOLE_COMMAND_METHOD.to_owned());
    }
    if enabled_methods.to_lowercase() == "all" || enabled_methods.is_empty() {
        names
    } else {
        enabled_methods.split('|').map(str::to_owned).collect()
    }
}

/// The registered set, or [`UnknownMethod`] for the first configured name that
/// is not in the table (TB242).
fn register(enabled_methods: &str) -> Result<HashSet<String>, UnknownMethod> {
    let known: HashSet<String> = METHOD_NAMES
        .iter()
        .copied()
        .chain([CONSOLE_COMMAND_METHOD])
        .map(|name| name.to_owned())
        .collect();
    let names = registered_names(enabled_methods);
    for name in &names {
        if !known.contains(name) {
            return Err(UnknownMethod(name.clone()));
        }
    }
    Ok(names.into_iter().collect())
}

fn refuse_body(observed: usize) {
    ferroan_diag::refuse(
        REMOTE_ADMIN_REQUEST_BODY,
        Kind::Hard,
        MAX_REQUEST_BODY as u64,
        observed as u64,
        "remote-admin",
    );
}

/// The request type an axum handler or middleware receives.
type BoxedRequest = axum::http::Request<Body>;

/// What the dispatch answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// 404 with no body and the connection closed (1137–1153, 1198–1199).
    NotFound,
    /// 413 with no body: a body past [`MAX_REQUEST_BODY`], the refusal
    /// `HttpRequest.cs` 327–328 answers for an oversized `Content-Length`.
    TooLarge,
    /// A serialized `methodResponse`, answered 200 with `text/xml` and the
    /// connection closed, because the plugin registers every handler with
    /// `keepAlive` false (185, 192).
    Xml { body: Vec<u8>, cors: bool },
}

/// The content type the pin's server leaves on a reply that carries no body of
/// its own (`OSHttpResponse`'s default, recorded in `http.json`).
const DEFAULT_MIME: &str = "text/html; charset=UTF-8";

impl Reply {
    /// The HTTP answer. `Connection: close` is what the pin's `KeepAlive = false`
    /// writes (1285), and the CORS header is the one 1260 adds only when a
    /// method was found.
    pub fn into_response(self) -> Response {
        match self {
            Self::NotFound => bare(StatusCode::NOT_FOUND),
            Self::TooLarge => bare(StatusCode::PAYLOAD_TOO_LARGE),
            Self::Xml { body, cors } => {
                let mut headers = HeaderMap::new();
                headers.insert(header::CONTENT_TYPE, HeaderValue::from_static("text/xml"));
                if cors {
                    headers.insert(
                        header::ACCESS_CONTROL_ALLOW_ORIGIN,
                        HeaderValue::from_static("*"),
                    );
                }
                headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
                (StatusCode::OK, headers, Body::from(body)).into_response()
            }
        }
    }
}

fn bare(status: StatusCode) -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(DEFAULT_MIME));
    headers.insert(header::CONNECTION, HeaderValue::from_static("close"));
    (status, headers, Body::from(Vec::new())).into_response()
}

/// The root handler of a server of its own.
/// `BaseHttpServer.HandleRequest` 622–637: `OPTIONS` is answered before the
/// path is tested at 639, on any path, with these three headers, a 200, no body
/// and the connection left open.
fn cors_reply() -> Response {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_METHODS,
        HeaderValue::from_static("GET, POST, DELETE, PUT, OPTIONS"),
    );
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_static("Content-Type"),
    );
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(DEFAULT_MIME));
    headers.insert(header::CONNECTION, HeaderValue::from_static("Keep-Alive"));
    (StatusCode::OK, headers, Body::from(Vec::new())).into_response()
}

async fn root(State(admin): State<Arc<RemoteAdmin>>, request: BoxedRequest) -> Response {
    if request.method() == Method::OPTIONS {
        return cors_reply();
    }
    root_with(&admin, request).await
}

/// A server of its own carries the root handler and nothing else, so every path
/// but `/` finds no handler and falls out of the dispatch with no buffer: 200,
/// no body, the default content type and the connection left open. The recorded
/// case is `fixtures/remote-admin/http.json`, "a path that is not the root".
async fn unmatched(request: BoxedRequest) -> Response {
    if request.method() == Method::OPTIONS {
        return cors_reply();
    }
    let mut headers = HeaderMap::new();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(DEFAULT_MIME));
    headers.insert(header::CONNECTION, HeaderValue::from_static("Keep-Alive"));
    (StatusCode::OK, headers, Body::from(Vec::new())).into_response()
}

/// Read the body, dispatch, and answer. The caller address is the connect info
/// the server was started with, which is what `remoteClient.Address` is.
async fn root_with(admin: &RemoteAdmin, request: BoxedRequest) -> Response {
    let gzip = is_gzip(request.headers());
    let caller = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(address)| address.ip());
    let Some(caller) = caller else {
        // A server started without connect info has no address to check the
        // list against. Refusing is the only answer that is not a guess.
        tracing::error!(
            target: "ferroan::remote-admin",
            "A remote-admin request arrived with no connect info"
        );
        return Reply::NotFound.into_response();
    };
    // HttpRequest.cs 327-328 refuses on the declared Content-Length before any
    // handler runs, so that is the check first; the frame loop below then covers
    // a body with no header at all, which a chunked request has.
    if let Some(declared) = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        && declared > MAX_REQUEST_BODY as u64
    {
        refuse_body(declared as usize);
        return Reply::TooLarge.into_response();
    }
    // The body is read frame by frame rather than with `axum::body::to_bytes`,
    // which is `Limited::new(body, limit).collect()` (axum 0.8.9
    // `src/body/mod.rs` 48-54) and so reports the limit and every other failure
    // a body can have — a connection reset mid-body, a framing error — through
    // one error type. The two must not read alike: the limit is a refusal this
    // row charges to `remote-admin.request-body` with a size it actually read,
    // while anything else is a transport fault, which the pin answers as a
    // request whose body it could not read (404 with no body, the catch at
    // 1176-1189) and which this row logs instead of charging to a bound it did
    // not observe. The observed size below is the bytes read up to and including
    // the frame that crossed the bound, not the bound itself.
    let mut body = request.into_body();
    let mut collected: Vec<u8> = Vec::new();
    loop {
        let next = poll_fn(|context| Pin::new(&mut body).poll_frame(context)).await;
        match next {
            None => break,
            Some(Err(error)) => {
                tracing::warn!(
                    target: "ferroan::remote-admin",
                    "the request body from {caller} could not be read: {error}"
                );
                return Reply::NotFound.into_response();
            }
            Some(Ok(frame)) => {
                // A frame carrying trailers holds no data. `BodyDataStream`
                // skips those and so does this loop.
                let Ok(chunk) = frame.into_data() else {
                    continue;
                };
                let observed = collected.len().saturating_add(chunk.len());
                if observed > MAX_REQUEST_BODY {
                    refuse_body(observed);
                    return Reply::TooLarge.into_response();
                }
                collected.extend_from_slice(&chunk);
            }
        }
    }
    admin.handle(&collected, caller, gzip).into_response()
}

/// `HandleXmlRpcRequests` 1158: either header saying `gzip` selects the
/// decompressing stream. The comparison is the pin's own, `== "gzip"` on the
/// header value, which is ordinal and case-sensitive: `GZIP` does not select
/// the stream there and is refused by the deserializer, so it does not here.
/// A header name is not case-sensitive and `HeaderMap` folds it.
fn is_gzip(headers: &axum::http::HeaderMap) -> bool {
    ["content-encoding", "x-content-encoding"]
        .iter()
        .any(|name| {
            headers
                .get(*name)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value == "gzip")
        })
}

/// One parsed `methodCall`.
struct MethodCall {
    method: String,
    params: Vec<Value>,
}

impl MethodCall {
    /// `Nwc.XmlRpc.XmlRpcRequestDeserializer`, which `HandleXmlRpcRequests`
    /// runs over the body (1178–1181).
    fn parse(body: &[u8]) -> Result<Self, String> {
        let document = xml::parse_document(body).map_err(|error| error.to_string())?;
        if document.name != "methodCall" {
            return Err(format!("the root element is {}", sample(&document.name)));
        }
        let method = document
            .child("methodName")
            .map(|element| element.text())
            .unwrap_or_default();
        let mut params = Vec::new();
        if let Some(parameters) = document.child("params") {
            for param in parameters.elements() {
                if param.name != "param" {
                    continue;
                }
                for value in param.elements() {
                    if value.name == "value" {
                        params.push(Value::parse(value)?);
                    }
                }
            }
        }
        if params.iter().any(repeats_a_member) {
            return Err("a member name appears twice in one struct".to_owned());
        }
        Ok(Self { method, params })
    }
}

/// Whether a repeated member name makes this value undecodable.
///
/// The pin's own deserializer does: `XmlRpcDeserializer.DeserializeNode` builds a
/// struct through `Hashtable.Insert` in add mode, which throws
/// `ArgumentException: Item has already been added. Key in dictionary:
/// 'password'`, and the catch at 1176–1189 takes it, so the request stays null
/// and the answer is the 404 already set at 1137. `http.json` records both orders
/// of a repeated `password` as 404 with an empty body, and neither reaches
/// `InvokeXmlRpcMethod`, so a struct is checked here rather than a first-match
/// scan deciding which of two `password` members the auth reads. A first-match
/// scan would accept the order the pin refuses, which is the one an auth bypass
/// is built from. The walk is over the parsed tree, which `xml::parse_document`
/// has already bounded at 256 levels, so it cannot recurse further than the
/// reader did.
fn repeats_a_member(value: &Value) -> bool {
    match value {
        Value::Struct(members) => {
            let mut seen = HashSet::with_capacity(members.len());
            members
                .iter()
                .any(|(name, member)| !seen.insert(name.as_str()) || repeats_a_member(member))
        }
        Value::Array(items) => items.iter().any(repeats_a_member),
        _ => false,
    }
}

/// One XML-RPC value. The types are the ones `XmlRpcRequestDeserializer` boxes
/// them as, because the auth casts the first parameter to a `Hashtable` and the
/// password to a `String`, and a value of another type is a failure the pin
/// records (`fixtures/remote-admin/auth.json`).
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    String(String),
    Integer(i64),
    Double(f64),
    Boolean(bool),
    DateTime(String),
    Base64(Vec<u8>),
    Nil,
    Array(Vec<Value>),
    Struct(Vec<(String, Value)>),
    /// The `IPEndPoint` `HandleXmlRpcRequests` appends as `Params[1]` (1219–1220).
    /// It is `Params[0]` when the request carries no `<params>` at all, which is
    /// the case `auth.json` records for "the request carries no parameter at
    /// all".
    Endpoint,
}

/// The `<base64>` decode engine: the standard alphabet, padding required and
/// non-zero trailing bits ignored — the rules the pinned deserializer applies,
/// each recorded in `fixtures/remote-admin/http.json`: a member that is not
/// base64 answers 404, a member with no padding answers 404, and a member
/// whose trailing bits are not zero decodes exactly as a canonical one does.
/// `Convert.FromBase64String` on the pinned runtime answers all three inputs
/// the same way the recording does.
const REMOTE_ADMIN_BASE64: base64::engine::general_purpose::GeneralPurpose =
    base64::engine::general_purpose::GeneralPurpose::new(
        &base64::alphabet::STANDARD,
        base64::engine::general_purpose::GeneralPurposeConfig::new()
            .with_decode_allow_trailing_bits(true),
    );

impl Value {
    /// The .NET type name the pinned deserializer boxes this value as, which is
    /// what its cast exception names.
    fn clr_type(&self) -> &'static str {
        match self {
            Self::String(_) => "System.String",
            Self::Integer(_) => "System.Int32",
            Self::Double(_) => "System.Double",
            Self::Boolean(_) => "System.Boolean",
            Self::DateTime(_) => "System.DateTime",
            Self::Base64(_) => "System.Byte[]",
            Self::Nil => "System.Object",
            Self::Array(_) => "System.Collections.ArrayList",
            Self::Struct(_) => "System.Collections.Hashtable",
            Self::Endpoint => "System.Net.IPEndPoint",
        }
    }

    /// What the value's `.ToString()` returns, the text `XmlRpcResetLand`
    /// parses and stores (2274-2284). The two culture-shaped arms delegate to
    /// [`XmlValue::clr_string`], whose `double_text` and `date_text` are the
    /// recorded .NET 10 en-US spellings (`fixtures/login/reply-doubles.xml`
    /// behind them); the rest are the fixed texts a boxed type prints. A `Nil`
    /// never reaches this: the pin's `!= null` guard (2274, 2276, 2283) skips
    /// it before any stringification, and [`member_value`] applies the same
    /// guard. An `Endpoint` is never a member either — `HandleXmlRpcRequests`
    /// appends it beside the parameters (1220), not inside them — and
    /// answers the empty text `clr_string` gives the case that cannot occur.
    fn display_text(&self) -> String {
        match self {
            Self::String(text) => text.clone(),
            Self::Integer(number) => number.to_string(),
            Self::Double(number) => XmlValue::Real(*number).clr_string(),
            Self::Boolean(flag) => {
                if *flag {
                    "True".to_owned()
                } else {
                    "False".to_owned()
                }
            }
            Self::DateTime(text) => XmlValue::Date(text.clone()).clr_string(),
            Self::Base64(_) => "System.Byte[]".to_owned(),
            Self::Nil => String::new(),
            Self::Array(_) => "System.Collections.ArrayList".to_owned(),
            Self::Struct(_) => "System.Collections.Hashtable".to_owned(),
            Self::Endpoint => String::new(),
        }
    }

    fn parse(element: &Element) -> Result<Self, String> {
        // A bare `<value>text</value>` is a string, as the spec and the
        // deserializer both read it. The bare `<value></value>` — and one
        // whose text is all whitespace — is not: the pinned reader captures
        // no text for either, the deserializer's `</value>` arm assigns the
        // null `_text` still holds, and the value boxes as null
        // (`Library/xmlrpc.dll`, `XmlRpcDeserializer.DeserializeNode`;
        // `reset-land.json` records both faces).
        let Some(kind) = element.elements().next() else {
            let text = element.text();
            return Ok(if uncaptured_text(&text) {
                Self::Nil
            } else {
                Self::String(text)
            });
        };
        Ok(match kind.name.as_str() {
            // The same null for `<string></string>` and for a `<string>`
            // whose text is all whitespace: no text is captured for either,
            // the member boxes as null, and the pin's `!= null` guard skips
            // it. `reset-land.json` records the empty, single-space and
            // whitespace-only bare faces as unchanged requests, the
            // non-breaking-space face as a write of that character (XML does
            // not call it whitespace, so the reader captures it) and the
            // space-padded face as a verbatim write; `auth.json` records "the
            // password is empty" against the null the password check reads,
            // and — the rule being the deserializer's and not the method's,
            // so every member shares it — the single-space password against
            // that same message and the non-breaking-space password against
            // `wrong password`. Those two faces are what tell this rule apart
            // from keeping the member's text, which answers `wrong password`
            // for the first, and from trimming by Rust's `char::is_whitespace`,
            // which calls U+00A0 whitespace and would answer the empty
            // member's message for the second.
            "string" if uncaptured_text(&kind.text()) => Self::Nil,
            "string" => Self::String(kind.text()),
            // Int32 is the pinned width: `http.json` records the member past
            // it answering 404, and the whitespace, `+` and leading-zero
            // spellings the pinned reader takes are the ones a trim plus this
            // parse takes.
            "i4" | "int" => Self::Integer(
                kind.text()
                    .trim()
                    .parse::<i32>()
                    .map_err(|_| format!("'{}' is not an integer", sample(&kind.text())))
                    .map(i64::from)?,
            ),
            // The pinned deserializer converts the text by Int16 rules and
            // boxes only 0 and 1 as Booleans; every other integer stays the
            // raw text the caller wrote, spaces and all — `auth.json` records
            // that text passing a comparison against a configured password of
            // " 2 " — and what the converter refuses, the word `true` among
            // it, refuses the body: `http.json` records 404 for `yes` and
            // `true` and the cast fault for `1`, `0` and `2`.
            "boolean" => match kind.text().trim().parse::<i16>() {
                Ok(0) => Self::Boolean(false),
                Ok(1) => Self::Boolean(true),
                Ok(_) => Self::String(kind.text().to_owned()),
                Err(_) => return Err(format!("'{}' is not a boolean", sample(&kind.text()))),
            },
            // Overflow saturates to infinity on both sides, which `http.json`
            // records (`1e999` answers the cast fault, not a 404), the pinned
            // reader takes the signed words `NaN` and `Infinity` in any case
            // while throwing on the abbreviation `inf` a Rust float reader
            // would take, and the commas of a grouped integer part are
            // stripped by [`double_number`], whose three faces `http.json`
            // records.
            "double" => {
                let text = kind.text();
                let value = match text.trim().to_ascii_lowercase().as_str() {
                    "nan" => f64::NAN,
                    "infinity" | "+infinity" => f64::INFINITY,
                    "-infinity" => f64::NEG_INFINITY,
                    "inf" | "+inf" | "-inf" => {
                        return Err(format!("'{}' is not a number", sample(&text)));
                    }
                    _ => double_number(text.trim())
                        .map_err(|_| format!("'{}' is not a number", sample(&text)))?,
                };
                Self::Double(value)
            }
            // The pinned deserializer parses this member's text with
            // `DateTime.ParseExact(text, "yyyyMMdd\THH\:mm\:ss", ...)`, the
            // format literal carried in `Library/xmlrpc.dll` itself: the
            // spec's example compact date under ParseExact's strictness, and
            // nothing else boxes. [`iso8601_exact`] validates the text and a
            // member the pin's parse refuses refuses the body too — the throw
            // lands in the deserialize block at 1176–1189 and the answer is
            // the 404 `http.json` records for a deserializer throw.
            // `ini.json`'s `dateTime_probes` record the boundary from the
            // deserializer, and the unit test compares every probed text
            // against that capture through this arm.
            "dateTime.iso8601" => {
                let text = kind.text();
                iso8601_exact(&text)
                    .map_err(|_| format!("'{}' is not an ISO 8601 date and time", sample(&text)))?;
                Self::DateTime(text)
            }
            // The deserializer hands the plugin decoded bytes and not the
            // text, so the member is decoded here: `auth.json` records the
            // cast fault the bytes make at 2440, and a member the pin's
            // decoder refuses refuses the body too — the throw lands in the
            // deserialize block at 1176–1189 and the answer is the 404
            // `http.json` records for it. Whitespace is stripped first,
            // which the decoder ignores anyway.
            "base64" => Self::Base64(
                REMOTE_ADMIN_BASE64
                    .decode(
                        kind.text()
                            .chars()
                            .filter(|character| !character.is_whitespace())
                            .collect::<String>()
                            .as_bytes(),
                    )
                    .map_err(|_| format!("'{}' is not base64", sample(&kind.text())))?,
            ),
            "nil" => Self::Nil,
            "array" => {
                let mut items = Vec::new();
                if let Some(data) = kind.child("data") {
                    for value in data.elements() {
                        if value.name == "value" {
                            items.push(Self::parse(value)?);
                        }
                    }
                }
                Self::Array(items)
            }
            "struct" => {
                let mut members = Vec::new();
                for member in kind.elements() {
                    if member.name != "member" {
                        continue;
                    }
                    let name = member
                        .child("name")
                        .map(|element| element.text())
                        .unwrap_or_default();
                    let value = match member.child("value") {
                        Some(element) => Self::parse(element)?,
                        None => Self::Nil,
                    };
                    members.push((name, value));
                }
                Self::Struct(members)
            }
            other => return Err(format!("the value element is {}", sample(other))),
        })
    }
}

/// The prefix of an offending text that a parse error quotes. The offending
/// text is the caller's own and may be as large as `remote-admin.request-body`
/// allows, and the error reaches two records: `ferroan_diag`'s ring line,
/// which the crate's own caps bound, and `dispatch`'s warning, which carries
/// no cap. The prefix keeps the warning bounded and appends the text's full
/// length, so the size of the request stays observable without its bytes in
/// the record.
fn sample(text: &str) -> String {
    const LIMIT: usize = 160;
    if text.len() <= LIMIT {
        return text.to_owned();
    }
    let mut end = LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}… ({} bytes)", &text[..end], text.len())
}

/// One `<double>` member's text, measured against the pinned deserializer in
/// `Library/xmlrpc.dll`: a comma may sit only inside the integer part, where
/// every one is stripped — `1,000`, `1,,000`, `12,34,567`, `1,000,` and
/// `1,000e2` all convert — while a leading comma, a comma after the sign, a
/// comma beside a space and any comma after the decimal point refuse, and
/// `http.json` records three of those faces. The decimal point is the
/// member's own and stays where it sits: `7.5`, `0.5`, `1.5`, `1.000`, `.5`,
/// `5.`, `1.e2`, `1.5e2`, `-.5`, `+7.5` and `1,000.5` convert to the values
/// the dll boxes — 7.5, 0.5, 1.5, 1, 0.5, 5, 100, 150, -0.5, 7.5 and 1000.5
/// — which `ini.json`'s `double_probes` record from the deserializer itself
/// and the unit test compares against, because a Double password member's
/// cast fault names the type and never the value, so the reply cannot show
/// it. The integer members take no comma at all and their parses refuse one.
fn double_number(trimmed: &str) -> Result<f64, ()> {
    let (integer, rest) = match trimmed.split_once('.') {
        Some((head, tail)) => (head, Some(tail)),
        None => (trimmed, None),
    };
    if integer.starts_with(',') {
        return Err(());
    }
    let unsigned = integer.strip_prefix(['+', '-']).unwrap_or(integer);
    if unsigned.starts_with(',') {
        return Err(());
    }
    if rest.is_some_and(|tail| tail.contains(',')) {
        return Err(());
    }
    let integer = integer.replace(',', "");
    match rest {
        Some(tail) => format!("{integer}.{tail}").parse::<f64>().map_err(|_| ()),
        None => integer.parse::<f64>().map_err(|_| ()),
    }
}

/// The exact acceptance boundary of a `<dateTime.iso8601>` member text in the
/// pinned deserializer: `DateTime.ParseExact(text, "yyyyMMdd\THH\:mm\:ss",
/// CultureInfo.InvariantCulture)`, the format literal lifted out of
/// `Library/xmlrpc.dll`. The spec's example compact date under ParseExact's
/// strictness: exactly 17 bytes, a literal `T`, coloned time, every field
/// ASCII digits, and a real calendar moment from year 1 up — .NET's `DateTime`
/// starts at year 1, validates month and day against a Gregorian calendar with
/// the century leap exception, and refuses hour 24, minute 60 and second 60.
/// `ini.json`'s `dateTime_probes` record the boundary from the deserializer
/// itself, four of the probes placing one non-conforming character at each
/// position that decides acceptance.
fn iso8601_exact(text: &str) -> Result<(), ()> {
    let bytes = text.as_bytes();
    if bytes.len() != 17 {
        return Err(());
    }
    let field = |range: std::ops::Range<usize>| -> Result<u32, ()> {
        let mut value = 0u32;
        for byte in &bytes[range] {
            if !byte.is_ascii_digit() {
                return Err(());
            }
            value = value * 10 + u32::from(*byte - b'0');
        }
        Ok(value)
    };
    let year = field(0..4)?;
    let month = field(4..6)?;
    let day = field(6..8)?;
    let hour = field(9..11)?;
    let minute = field(12..14)?;
    let second = field(15..17)?;
    if bytes[8] != b'T' || bytes[11] != b':' || bytes[14] != b':' {
        return Err(());
    }
    if year == 0 || !(1..=12).contains(&month) {
        return Err(());
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if day < 1 || day as usize > days[(month - 1) as usize] {
        return Err(());
    }
    if hour > 23 || minute > 59 || second > 59 {
        return Err(());
    }
    Ok(())
}

/// A `methodResponse` carrying one struct.
///
/// Members go out in ordinal key order, for the reason the module doc gives.
fn response(members: &[(String, Value)]) -> Vec<u8> {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><methodResponse><params><param><value><struct>",
    );
    for (name, value) in members {
        out.push_str("<member><name>");
        rpc_escape(name, &mut out);
        out.push_str("</name><value>");
        write_value(&mut out, value);
        out.push_str("</value></member>");
    }
    out.push_str("</struct></value></param></params></methodResponse>");
    out.into_bytes()
}

/// A `methodResponse` carrying a fault, in the layout `http.json` records for
/// "a method nobody registered": `faultCode` as an `i4` and `faultString` as a
/// string, members in ordinal order.
fn fault(code: i32, message: &str) -> Vec<u8> {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><methodResponse><fault><value><struct>",
    );
    out.push_str("<member><name>faultCode</name><value><i4>");
    out.push_str(&code.to_string());
    out.push_str("</i4></value></member><member><name>faultString</name><value><string>");
    rpc_escape(message, &mut out);
    out.push_str("</string></value></member></struct></value></fault></methodResponse>");
    out.into_bytes()
}

/// Escape text for an XML-RPC reply the way the pinned writer escapes it.
///
/// `XmlRpcResponseSerializer` writes through `XmlTextWriter`
/// (`tools/remote-admin-oracle/Program.cs`, `Serialize`), which escapes `&`, `<`
/// and `>` in element text and leaves `"`, `'`, tab and line feed alone: the
/// recorded fault string for a method name carrying all five is byte-exact only
/// under those three. That is not [`xml::escape`], which writes all five
/// predefined entities, and the difference shows in a reply a caller can shape,
/// because `HandleXmlRpcRequests` 1262-1269 writes the requested method name
/// back into the fault.
///
/// A character XML 1.0 forbids cannot reach here: the request is parsed as XML
/// first, and the pin's reader refuses one and answers 404.
fn rpc_escape(text: &str, out: &mut String) {
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(character),
        }
    }
}

fn write_value(out: &mut String, value: &Value) {
    match value {
        Value::String(text) => {
            out.push_str("<string>");
            rpc_escape(text, out);
            out.push_str("</string>");
        }
        Value::Integer(number) => {
            out.push_str("<i4>");
            out.push_str(&number.to_string());
            out.push_str("</i4>");
        }
        Value::Double(number) => {
            out.push_str("<double>");
            out.push_str(&number.to_string());
            out.push_str("</double>");
        }
        Value::Boolean(flag) => {
            out.push_str("<boolean>");
            out.push_str(if *flag { "1" } else { "0" });
            out.push_str("</boolean>");
        }
        Value::DateTime(text) => {
            out.push_str("<dateTime.iso8601>");
            rpc_escape(text, out);
            out.push_str("</dateTime.iso8601>");
        }
        Value::Base64(bytes) => {
            out.push_str("<base64>");
            out.push_str(&base64::engine::general_purpose::STANDARD.encode(bytes));
            out.push_str("</base64>");
        }
        Value::Nil => out.push_str("<nil/>"),
        Value::Array(items) => {
            out.push_str("<array><data>");
            for item in items {
                out.push_str("<value>");
                write_value(out, item);
                out.push_str("</value>");
            }
            out.push_str("</data></array>");
        }
        Value::Struct(members) => {
            out.push_str("<struct>");
            for (name, item) in members {
                out.push_str("<member><name>");
                rpc_escape(name, out);
                out.push_str("</name><value>");
                write_value(out, item);
                out.push_str("</value></member>");
            }
            out.push_str("</struct>");
        }
        Value::Endpoint => out.push_str("<nil/>"),
    }
}

#[cfg(test)]
mod tests {
    use super::{MethodCall, Value, double_number, reset_land_request_log, sample};

    /// Every `<double>` text the oracle probes, compared against the value the
    /// pinned deserializer boxes for it: `ini.json`'s `double_probes` carry
    /// the capture, and the conversion is compared to that capture rather than
    /// to literals written beside the code. A Double password member's cast
    /// fault names the type and never the value, so the reply is not where the
    /// number can show, and the deserializer's own boxing is.
    #[test]
    fn the_double_member_converts_to_the_value_the_dll_boxes() {
        let fixtures: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/remote-admin/ini.json"))
                .expect("the ini fixture");
        let probes = fixtures["double_probes"]
            .as_array()
            .expect("the double probes");
        // An empty or short section would satisfy every assert below while
        // comparing nothing, so the count is asserted first.
        assert_eq!(probes.len(), 26, "the fixture carries 26 double probes");
        for probe in probes {
            let text = probe["text"].as_str().expect("a probe text");
            if let Some(throw) = probe.get("throw").and_then(serde_json::Value::as_str) {
                assert!(
                    double_number(text).is_err(),
                    "the pin refuses {text:?} with {throw} and the conversion must refuse it too"
                );
                continue;
            }
            let boxed = probe["boxed"].as_str().expect("a boxed value");
            let inner = boxed
                .strip_prefix("Double = [")
                .and_then(|rest| rest.strip_suffix(']'))
                .unwrap_or_else(|| {
                    panic!("the probe records {boxed:?}, which is not a boxed Double")
                });
            let expected = match inner {
                "Infinity" => f64::INFINITY,
                "-Infinity" => f64::NEG_INFINITY,
                "NaN" => f64::NAN,
                other => other
                    .parse::<f64>()
                    .unwrap_or_else(|_| panic!("the recorded value {other:?} is not a number")),
            };
            let converted =
                double_number(text).unwrap_or_else(|()| panic!("{text:?} must convert"));
            if expected.is_nan() {
                assert!(converted.is_nan(), "{text:?} must convert to NaN");
            } else {
                assert_eq!(converted, expected, "the text {text:?}");
            }
        }
    }

    /// Every `<dateTime.iso8601>` text the oracle probes, through
    /// `MethodCall::parse` — the same call `dispatch` makes — compared against
    /// what the pinned deserializer boxes for it: `ini.json`'s
    /// `dateTime_probes` carry the capture. Driving the arm rather than the
    /// validator alone is the point: a change that unwires the validation
    /// fails here as a change that guts the validator does, and the accepted
    /// text's own spelling is required to survive the arm unchanged.
    #[test]
    fn the_date_time_member_accepts_exactly_what_the_dll_parses() {
        let fixtures: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/remote-admin/ini.json"))
                .expect("the ini fixture");
        let probes = fixtures["dateTime_probes"]
            .as_array()
            .expect("the dateTime probes");
        // An empty or short section would satisfy every assert below while
        // comparing nothing, so the count is asserted first.
        assert_eq!(probes.len(), 28, "the fixture carries 28 dateTime probes");
        for probe in probes {
            let text = probe["text"].as_str().expect("a probe text");
            let body = format!(
                "<methodCall><methodName>m</methodName><params><param><value><struct>\
                 <member><name>password</name><value><dateTime.iso8601>{text}\
                 </dateTime.iso8601></value></member>\
                 </struct></value></param></params></methodCall>"
            );
            if let Some(throw) = probe.get("throw").and_then(serde_json::Value::as_str) {
                assert!(
                    MethodCall::parse(body.as_bytes()).is_err(),
                    "the pin refuses {text:?} with {throw} and the arm must refuse it too"
                );
                continue;
            }
            let boxed = probe["boxed"].as_str().expect("a boxed value");
            assert!(
                boxed.starts_with("DateTime = ["),
                "the probe records {boxed:?}, which is not a boxed DateTime"
            );
            let request = MethodCall::parse(body.as_bytes())
                .unwrap_or_else(|error| panic!("the pin boxes {boxed:?} for {text:?}: {error}"));
            let Value::Struct(members) = request.params.first().expect("the parameter") else {
                panic!("the first parameter is not a struct");
            };
            let (_, member) = members
                .iter()
                .find(|(name, _)| name == "password")
                .expect("the password member");
            assert!(
                matches!(member, Value::DateTime(kept) if kept.as_str() == text),
                "the arm keeps the caller's own text: {member:?}"
            );
        }
    }

    /// A parse error quotes a fixed prefix of the caller's text, cut on a
    /// character boundary, with the text's full length: the warning line
    /// carries no cap of its own and the offending text is the caller's own.
    #[test]
    fn a_long_offending_text_is_cut_on_a_character_boundary() {
        let long = "a".repeat(4000);
        let cut = sample(&long);
        assert!(cut.starts_with(&long[..160]));
        assert!(cut.ends_with("(4000 bytes)"));
        assert!(cut.len() <= 160 + "… (4000 bytes)".len());

        // A cut inside a multi-byte character would panic the slice; this
        // text puts byte 160 in the middle of one.
        let split = format!("{}é{}", "a".repeat(159), "b".repeat(200));
        let cut = sample(&split);
        assert!(cut.starts_with(&"a".repeat(159)));
        assert!(!cut.contains('é'));

        assert_eq!(sample(&"a".repeat(160)).len(), 160);
        assert_eq!(sample("password"), "password");
    }

    /// The reset-land request line is the third record carrying the caller's own
    /// text: a recorded-case-short music URL passes through whole, so
    /// `reset-land.json`'s recorded log comparison holds, and a long one is cut
    /// on a character boundary with its full length appended, so one
    /// authenticated reset cannot put a request-body-cap-sized record into the
    /// log. The cut bounds the length, not the content: a text under the bound
    /// that carries a newline reaches the line as the pin's does, the pin
    /// logging the member whole and escaping nothing.
    #[test]
    fn the_reset_land_request_line_cuts_a_long_music_text() {
        // The fixture's longest recorded musicURL is 28 bytes, far under the cut,
        // so a recorded-case text passes through whole and the log comparison
        // against `reset-land.json` is unaffected.
        let short = "http://example.test/song.mp3";
        let line = reset_land_request_log(None, Some(short), None);
        assert!(line.contains(&format!("musicURL={short}")), "{line}");
        assert!(line.starts_with("Received Reset Land Request group=unchanged "));
        assert!(line.ends_with(" flags=unchanged"));
        // A caller-controlled long text is cut and bounded: the record carries a
        // 160-byte prefix and the full length, never the caller's whole text.
        let long = "a".repeat(4000);
        let line = reset_land_request_log(None, Some(&long), None);
        assert!(
            line.contains("… (4000 bytes)"),
            "the cut appends the full length"
        );
        assert!(
            line.contains(&long[..160]),
            "the cut keeps the 160-byte prefix"
        );
        assert!(
            line.len() < long.len(),
            "the record is cut, not the caller's whole text"
        );
        // The cut bounds the length, not the content: a text under the bound
        // that carries a newline is not made single-line by it. The pin logs the
        // member whole and escapes nothing (2286-2289), so Ferroan's record
        // carries the newline as it arrived; this pins that, against a later
        // edit that would escape it and diverge from the pin.
        let multiline = "http://example.test/a\nb";
        let line = reset_land_request_log(None, Some(multiline), None);
        assert!(
            line.contains("musicURL=http://example.test/a\nb"),
            "a newline under the bound passes through, not escaped: {line:?}"
        );
        assert_eq!(
            line.matches('\n').count(),
            1,
            "the record carries the text's own newline and no other: {line:?}"
        );
    }

    /// Every `UUID.TryParse` spelling the oracle probes, against the port the
    /// reset body reads the `group` member through:
    /// `fixtures/remote-admin/reset-land.json`'s `uuid_probes`, recorded from
    /// the pinned OpenMetaverse itself. The spellings are the reset cases' own
    /// faces plus the constructor's looser ones, so the port cannot pass by
    /// meeting the cases alone.
    #[test]
    fn the_group_spellings_parse_as_the_pin_parses_them() {
        let fixtures: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/remote-admin/reset-land.json"
        ))
        .expect("the reset-land fixture");
        let probes = fixtures["uuid_probes"].as_array().expect("the uuid probes");
        // An empty or short section would satisfy every assert below while
        // comparing nothing, so the count is asserted first.
        assert_eq!(probes.len(), 18, "the fixture carries 18 uuid probes");
        for probe in probes {
            let text = probe["text"].as_str().expect("a probe text");
            let parsed = probe["parsed"].as_bool().expect("a parsed flag");
            let ported = crate::xmlrpc::try_parse_uuid(text);
            if !parsed {
                assert!(
                    ported.is_none(),
                    "the pin refuses {text:?} and the port must refuse it too"
                );
                continue;
            }
            let value = probe["value"].as_str().expect("a parsed value");
            assert_eq!(
                ported.map(|id| id.to_string()).as_deref(),
                Some(value),
                "the pin parses {text:?} to {value}"
            );
        }
    }

    /// Every `UInt32.TryParse` spelling the oracle probes, against the port
    /// the reset body reads the `flags` member through:
    /// `fixtures/remote-admin/reset-land.json`'s `u32_probes`, recorded under
    /// the fixture's fixed en-US culture. The NUL, Unicode-digit and NBSP
    /// faces are the ones the shared rule carries and the ones a plain Rust
    /// parse gets wrong, so they are probed by name here rather than left to
    /// the cases' own spellings.
    #[test]
    fn the_flags_spellings_parse_as_the_pin_parses_them() {
        let fixtures: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/remote-admin/reset-land.json"
        ))
        .expect("the reset-land fixture");
        let probes = fixtures["u32_probes"].as_array().expect("the u32 probes");
        // An empty or short section would satisfy every assert below while
        // comparing nothing, so the count is asserted first.
        assert_eq!(probes.len(), 31, "the fixture carries 31 u32 probes");
        for probe in probes {
            let text = probe["text"].as_str().expect("a probe text");
            let parsed = probe["parsed"].as_bool().expect("a parsed flag");
            let ported = ferroan_services::parse_u32(text);
            if !parsed {
                assert!(
                    ported.is_none(),
                    "the pin refuses {text:?} and the port must refuse it too"
                );
                continue;
            }
            let value = probe["value"].as_u64().expect("a parsed value");
            assert_eq!(
                ported.map(u64::from),
                Some(value),
                "the pin parses {text:?} to {value}"
            );
        }
    }

    /// The fmt lines a captured run writes, under a lock, as
    /// `tests/reset_land.rs` carries them: the registering thread's default
    /// decides what the shared callsites register, so the subscriber must be
    /// set before the request runs.
    #[derive(Clone)]
    struct CapturedLines(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedLines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CapturedLines {
        type Writer = CapturedLines;

        fn make_writer(&'a self) -> CapturedLines {
            self.clone()
        }
    }

    /// The frame-gone refusal (Q696's self-review): the pin never emits this
    /// reply — its method runs beside the scene it writes — so the branch that
    /// answers the pin's throw shape (232-239) for a reset that cannot reach
    /// its parcels is Ferroan's own, and this pins it by capture rather than by
    /// reading: the recorded case's own request driven through the real
    /// dispatch with the door's send replaced by the refusal a stopped frame's
    /// door gives (`TerrainError::Stopped` — the door half is pinned by
    /// `ferroan-scene`'s `the_reset_door_refuses_a_stopped_frame`), answering
    /// the throw-shape reply bytes and the pin's request line followed by
    /// Ferroan's error line at the error level, and no completion line
    /// (docs/found/Q696.md records the decision).
    #[test]
    fn a_frame_gone_reset_answers_the_pins_throw_shape() {
        let recorded: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/remote-admin/reset-land.json"
        ))
        .expect("the reset-land fixture");
        let cases = recorded["cases"].as_array().expect("the cases");
        // An empty or short section would satisfy every assert below while
        // comparing nothing, so the count is asserted first.
        assert_eq!(cases.len(), 49, "the fixture carries 49 reset cases");
        let case = &cases[0];
        let label = case["label"].as_str().expect("a label");
        let request = case["request"].as_str().expect("a request");
        // The pin's own request line for the recorded case, the prefix
        // stripped the way Q688's convention has it: the body logs it before
        // it opens the door, so the refusal run carries it too.
        let pin_request_line = case["logs"][0]
            .as_str()
            .expect("a log line")
            .strip_prefix("[RADMIN]: ")
            .unwrap_or_else(|| panic!("{label}: the recorded line carries the pin's prefix"))
            .to_owned();
        let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::<u8>::new()));
        let _guard = tracing::subscriber::set_default(
            tracing_subscriber::fmt()
                .with_ansi(false)
                .with_writer(CapturedLines(std::sync::Arc::clone(&lines)))
                .finish(),
        );
        let frame = std::sync::Arc::new(
            ferroan_scene::TerrainFrame::start_without_map().expect("the frame starts"),
        );
        let settings = crate::config::RemoteAdminSettings {
            enabled: true,
            port: 0,
            bind_ip_address: String::new(),
            access_password: "s3cret-pass".to_owned(),
            access_ip_addresses: Vec::new(),
            enabled_methods: "all".to_owned(),
        };
        let mut admin = super::RemoteAdmin::new(&settings, Some(frame)).expect("the listener");
        // The seam: the door's send answers what a stopped frame's door
        // answers. The frame's own thread is untouched; the admin's drop
        // stops it with the test.
        admin.door_refused = true;
        let reply = admin.handle(
            request.as_bytes(),
            "127.0.0.1".parse().expect("the recorded caller"),
            false,
        );
        let super::Reply::Xml { body, cors: true } = reply else {
            panic!("{label}: a found method answers the XML reply with the CORS header 1260 adds")
        };
        // The reply bytes: the pin's throw shape (232-239) — `error` then
        // `success` false in sorted key order — carrying Ferroan's own message
        // for the frame that is gone, which the pin never writes. One literal
        // and not a `concat!`, which clippy's useless-concat refuses for a
        // single part; the test below is the proof the bytes are the reply's.
        let expected = "<?xml version=\"1.0\" encoding=\"utf-8\"?><methodResponse><params><param><value><struct><member><name>error</name><value><string>terrain frame stopped</string></value></member><member><name>success</name><value><boolean>0</boolean></value></member></struct></value></param></params></methodResponse>";
        assert_eq!(
            body,
            expected.as_bytes(),
            "{label}: the throw-shape reply bytes"
        );
        // The run's lines at the target: the pin's request line, then
        // Ferroan's error line — and not the completion line the pin writes
        // after its loop, which the refusal never reaches.
        let raw = {
            let buffer = lines.lock().unwrap_or_else(|poison| poison.into_inner());
            String::from_utf8_lossy(&buffer).into_owned()
        };
        let captured: Vec<&str> = raw
            .lines()
            .filter_map(|line| {
                line.split_once("ferroan::remote-admin: ")
                    .map(|(_, message)| message)
            })
            .collect();
        assert_eq!(
            captured,
            vec![
                pin_request_line.as_str(),
                "Method admin_reset_land failed.  Exception terrain frame stopped",
            ],
            "{label}: the pin's request line then Ferroan's error line, and no completion line"
        );
        let error_line = raw
            .lines()
            .find(|line| line.contains("Method admin_reset_land failed."))
            .unwrap_or_else(|| panic!("{label}: the error line is missing: {raw}"));
        assert!(
            error_line.contains("ERROR"),
            "{label}: the refusal logs at the error level: {error_line}"
        );
    }
}

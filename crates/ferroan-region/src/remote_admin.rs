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

//! The remote-admin XML-RPC listener, its auth (P5.74, Q688) and the five
//! method bodies of P5.75b (Q691).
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
//! Nini answering for the shipped file, and `messages.json` (Q691) seats
//! presences on three real pinned scenes and runs the same
//! `InvokeXmlRpcMethod` over the five P5.75b bodies.
//!
//! # What this module carries
//!
//! The listener's own auth and the bodies of `admin_alert_user`,
//! `admin_broadcast`, `admin_dialog`, `admin_get_opensim_version` and
//! `admin_get_agent_count` (Q691, `RemoteAdminPlugin.cs` 401–481 and
//! 2365–2400). Every other name in [`METHOD_NAMES`] belongs to a later row:
//! P5.75 creates a region, P5.76 lists agents and teleports, P5.76a manages
//! users, P5.76b resets land, P5.77 loads and saves an OAR, P5.77b reads the
//! access list and runs a console command, and P5.77a does the XML and the
//! heightmap. A registered name whose body has not landed answers what the pin
//! answers when a method throws — `InvokeXmlRpcMethod`'s catch at 232–239, so
//! `success` false and a message. The message is Ferroan's own and is recorded
//! in [docs/found/Q688.md](../../../docs/found/Q688.md); the shape is the
//! pin's. [docs/found/Q691.md](../../../docs/found/Q691.md) records the
//! version text Ferroan answers and the readings the five bodies made.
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
use ferroan_llsd::xml::{self, Element};
use ferroan_scene::TerrainFrame;
use uuid::Uuid;

use crate::config::RemoteAdminSettings;
use crate::xmlrpc::{construct_uuid_option, try_parse_uuid};

/// `XmlRpcAlertUserMethod` (401–432), registered as `admin_alert_user` (124).
const ADMIN_ALERT_USER: &str = "admin_alert_user";
/// `XmlRpcAlertMethod` (434–456), registered as `admin_broadcast` (125).
const ADMIN_BROADCAST: &str = "admin_broadcast";
/// `XmlRpcDialogMethod` (458–481), registered as `admin_dialog` (132).
const ADMIN_DIALOG: &str = "admin_dialog";
/// `XmlRpcGetOpenSimVersion` (2365–2375), registered as
/// `admin_get_opensim_version` (166).
const ADMIN_GET_OPENSIM_VERSION: &str = "admin_get_opensim_version";
/// `XmlRpcGetAgentCount` (2377–2400), registered as
/// `admin_get_agent_count` (167).
const ADMIN_GET_AGENT_COUNT: &str = "admin_get_agent_count";

/// The region the P5.75b method bodies read (Q691).
///
/// The pin reaches its scene through `m_application.SceneManager`
/// (`GetSceneFromRegionParams` 2475–2505, and the root-presence lookup
/// `SceneManager.cs` 469–481 and the scene walk 454–467 behind the alert,
/// broadcast and dialog bodies). A Ferroan region process hosts one scene, so
/// the identity resolves the region-parameter lookup and the frame behind it
/// holds the presences the three walks and the single-agent lookup reach.
#[derive(Clone)]
pub struct AdminRegion {
    /// `Scene.RegionInfo.RegionID` — `[RegionInfo] id`, which
    /// `GetSceneFromRegionParams` compares against the parsed `region_id`
    /// (2481).
    pub id: Uuid,
    /// `Scene.Name` — the configured region name, which the same helper
    /// compares against a `region_name` (2492).
    pub name: String,
    /// The frame that holds the presences, or `None` before the scene loaded.
    /// `None` is the pin's "no scene matches" case for every lookup: the pin's
    /// manager holds loaded scenes only, so a region whose frame is not there
    /// answers the not-found text, and the presence walks reach nobody.
    pub frame: Option<Arc<TerrainFrame>>,
}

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
    /// The region the P5.75b bodies read (Q691). `None` on a listener built
    /// without one — a test, or a region whose scene has not loaded — which is
    /// the pin's "no scene matches" case: the root lookup finds nobody, the
    /// two walks reach nobody, and every region-parameter lookup answers the
    /// not-found text.
    region: Option<AdminRegion>,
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
    pub fn new(settings: &RemoteAdminSettings) -> Result<Self, UnknownMethod> {
        Ok(Self {
            password: settings.access_password.clone(),
            allowed: settings.access_ip_addresses.iter().cloned().collect(),
            registered: register(&settings.enabled_methods)?,
            region: None,
        })
    }

    /// Attach the region the P5.75b method bodies read (Q691, P5.75b). The
    /// pin's plugin reaches it through `m_application.SceneManager`, which the
    /// constructor sets from the `IOpenSimBase` (84–86), while Ferroan builds
    /// the listener from the configuration alone and attaches the region the
    /// frame holds here, at both of `serve`'s construction points. A listener
    /// without one answers the pin's not-found text for every region parameter
    /// and reaches nobody with an alert.
    pub fn with_region(mut self, region: AdminRegion) -> Self {
        self.region = Some(region);
        self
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
    /// The method is async because the P5.75b bodies wait on the frame thread:
    /// each door of `TerrainFrame` posts its `Request` and answers over a
    /// oneshot, and the wait runs on the caller's task (`Pending::wait`, never
    /// `blocking_wait`, which panics on a tokio worker).
    ///
    /// `caller` is the address the pin compares against the list, which is
    /// `remoteClient.Address.ToString()` (228). `gzip` is true when either
    /// `Content-Encoding` or `X-Content-Encoding` says `gzip` (1158).
    pub async fn handle(&self, body: &[u8], caller: IpAddr, gzip: bool) -> Reply {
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
        self.dispatch(body, caller).await
    }

    /// The dispatch once the body is plain text.
    async fn dispatch(&self, body: &[u8], caller: IpAddr) -> Reply {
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
            body: self.invoke(name, &request, caller).await,
            cors: true,
        }
    }

    /// `InvokeXmlRpcMethod` (215–242): the password and address checks, then
    /// the method body, with every failure answered as the pin answers it.
    async fn invoke(&self, name: &str, request: &MethodCall, caller: IpAddr) -> Vec<u8> {
        let mut data: Vec<(String, Value)> = Vec::new();
        let outcome = match self.check(request, caller, &mut data) {
            Ok(()) => self.body(name, request_members(request)).await,
            Err(message) => Err(Throw::from(message)),
        };
        match outcome {
            Ok(rows) => data.extend(rows),
            // 232–239: the body threw, the catch logs and records the message.
            // Members the body set before it threw stand —
            // `CheckRegionParams`' `accepted` false at 2470 — and `accepted`
            // is already false when a check set it.
            Err(throw) => {
                let Throw { members, message } = throw;
                tracing::error!(
                    target: "ferroan::remote-admin",
                    "Method {name} failed.  Exception {message}"
                );
                data.extend(members);
                data.push(("success".to_owned(), Value::Boolean(false)));
                data.push(("error".to_owned(), Value::String(message)));
            }
        }
        data.sort_by(|left, right| left.0.cmp(&right.0));
        response(&data)
    }

    /// One method body, in the pin's own order of names.
    ///
    /// `members` is the request struct the two checks at 224–228 admitted. A
    /// name this build has not ported answers what the pin answers when a
    /// method throws: `InvokeXmlRpcMethod`'s catch at 232–239, so `success`
    /// false and a message. The message is Ferroan's own and is recorded in
    /// [docs/found/Q688.md](../../../docs/found/Q688.md); the shape is the
    /// pin's.
    async fn body(
        &self,
        name: &str,
        members: &[(String, Value)],
    ) -> Result<Vec<(String, Value)>, Throw> {
        match name {
            ADMIN_ALERT_USER => self.alert_user(members).await,
            ADMIN_BROADCAST => self.broadcast(members).await,
            ADMIN_DIALOG => self.dialog(members).await,
            ADMIN_GET_OPENSIM_VERSION => self.version().await,
            ADMIN_GET_AGENT_COUNT => self.agent_count(members).await,
            _ => Err(Throw::new(format!(
                "method {name} is not implemented in this build"
            ))),
        }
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
            Some((_, Value::String(text))) if text.is_empty() => {
                data.push(("accepted".to_owned(), Value::Boolean(false)));
                return Err("parameter password is empty".to_owned());
            }
            // 2435 then 2440: a `<nil/>` member leaves the key present with a null
            // value, so `Contains` is true and `(string)null` does not throw at
            // 228 either. The throw is `String.IsNullOrEmpty(null)` at 2440, which
            // gives the same message as an empty string and the same `accepted`
            // member. `auth.json` records it under "the password member is nil",
            // and it is not the cast fault the next arm answers: only a value that
            // is neither null nor a string boxes as something `(string)` refuses.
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

    /// `XmlRpcAlertUserMethod` (401–432), registered as [`ADMIN_ALERT_USER`]:
    /// one `AlertMessagePacket` to one root presence's viewer.
    ///
    /// The pin's order decides the reply's members. Both reads at 408–409 run
    /// before `accepted` is set at 411: a value that is neither text nor
    /// `<nil/>` throws the cast fault into the catch at 232–239 with no
    /// `accepted` in the reply, while an absent key reads the `Hashtable`
    /// indexer's null and goes on as the empty text (the face `messages.json`
    /// records for `agent_id` is `Invalid agent_id` with the flag set). The
    /// parse at 413 answers `success` false with `Invalid agent_id` for text
    /// it refuses, and the root lookup at 421 —
    /// `SceneManager.TryGetRootScenePresence` (469–481), which requires a
    /// non-child presence — answers `User not found or not online` on a miss.
    /// A presence the frame finds answers `success` true; an NPC root answers
    /// it too, because `NPCAvatar.SendAlertMessage` (NPCAvatar.cs 920–922) is
    /// an empty override and the packet lands nowhere.
    async fn alert_user(&self, members: &[(String, Value)]) -> Result<Vec<(String, Value)>, Throw> {
        // 408–409: both reads before the flag. A `<nil/>` member and an
        // absent key alike cast to null and read as the empty text, which
        // fails the parse below — `messages.json` records both faces
        // answering `Invalid agent_id` with the flag set, the parse
        // refusing the null the same way it refuses the empty string.
        let agent_id = required_string(members, "agent_id")?;
        let message = required_string(members, "message")?;
        let mut data = vec![("accepted".to_owned(), Value::Boolean(true))];
        // 413: OpenMetaverse's `UUID.TryParse`, whose nineteen probed spellings
        // `crate::xmlrpc::try_parse_uuid` carries; the same callee
        // (`XMLRPCModule.cs` 707) the probe fixture recorded them from.
        let Some(agent) = try_parse_uuid(&agent_id) else {
            // 414–419: the flag stands, `success` is false, and the log line
            // carries the caller's own two texts, bounded through [`sample`].
            tracing::info!(
                target: "ferroan::remote-admin",
                "alert to agent got invalid uuid: {}: {}",
                sample(&agent_id),
                sample(&message)
            );
            data.push(("success".to_owned(), Value::Boolean(false)));
            data.push((
                "error".to_owned(),
                Value::String("Invalid agent_id".to_owned()),
            ));
            return Ok(data);
        };
        // 421: the root lookup. A listener with no region, or a region whose
        // scene has not loaded, holds no presences, so the lookup answers its
        // miss text — what the pin answers when its manager holds no scene.
        let frame = self
            .region
            .as_ref()
            .and_then(|region| region.frame.as_ref());
        let Some(frame) = frame else {
            tracing::info!(
                target: "ferroan::remote-admin",
                "Fail to send alert to not found agent {}: {}",
                sample(&agent_id),
                sample(&message)
            );
            data.push(("success".to_owned(), Value::Boolean(false)));
            data.push((
                "error".to_owned(),
                Value::String("User not found or not online".to_owned()),
            ));
            return Ok(data);
        };
        // 423: `sp.ControllingClient.SendAlertMessage(message)` — the door's
        // walk to that one viewer's feed, which the region glue encodes as
        // packet 134. The text is cut to one recipient's bound first
        // ([`bounded_message`]); the feed builder re-applies the pin's own
        // 255-byte rule, so the wire bytes are the pin's either way.
        //
        // A frame that refused or stopped between the guard above and this
        // request has no answer of the pin's — its manager holds the scene or
        // the lookup misses — so the failure rides the catch shape as
        // Ferroan's own message, which docs/found/Q691.md records, with the
        // error logged where the reply cannot carry it. The pin's own
        // equivalent is a send that throws inside 423, which the same catch
        // at 232–239 answers — and that catch leaves the members the body
        // set standing, so the `accepted` true at 411 rides the throw here
        // too rather than being dropped with the local.
        let found = match frame.admin_alert_user(agent, bounded_message(&message)) {
            Ok(pending) => match pending.wait().await {
                Ok(found) => found,
                Err(error) => {
                    tracing::warn!(
                        target: "ferroan::remote-admin",
                        "the alert to {agent} could not reach the frame: {error}"
                    );
                    return Err(Throw {
                        members: data,
                        message: SCENE_NOT_RUNNING.to_owned(),
                    });
                }
            },
            Err(error) => {
                tracing::warn!(
                    target: "ferroan::remote-admin",
                    "the alert to {agent} could not reach the frame: {error}"
                );
                return Err(Throw {
                    members: data,
                    message: SCENE_NOT_RUNNING.to_owned(),
                });
            }
        };
        match found {
            true => {
                tracing::info!(
                    target: "ferroan::remote-admin",
                    "Sent alert to agent {}: {}",
                    sample(&agent_id),
                    sample(&message)
                );
                data.push(("success".to_owned(), Value::Boolean(true)));
            }
            // 429–430: the lookup missed — the presence is not there, or it
            // is a child, which `TryGetRootScenePresence` refuses (469–481).
            false => {
                tracing::info!(
                    target: "ferroan::remote-admin",
                    "Fail to send alert to not found agent {}: {}",
                    sample(&agent_id),
                    sample(&message)
                );
                data.push(("success".to_owned(), Value::Boolean(false)));
                data.push((
                    "error".to_owned(),
                    Value::String("User not found or not online".to_owned()),
                ));
            }
        }
        Ok(data)
    }

    /// `XmlRpcAlertMethod` (434–456), registered as [`ADMIN_BROADCAST`]: one
    /// `AlertMessagePacket` to every root presence of every scene.
    ///
    /// The reply is the pin's whole answer — `accepted` and `success` true, no
    /// count. 441 reads the message before the flags at 444–445: a non-text
    /// value throws into the catch with no `accepted`, and an absent key
    /// reads the indexer's null, which the walk carries as the empty text
    /// (`messages.json` records the delivery it answers). The walk at
    /// 447–453 reaches every scene's `IDialogModule.SendGeneralAlert`
    /// (DialogModule.cs 112–118), which is
    /// `m_scene.ForEachRootClient(client => client.SendAlertMessage(message))`:
    /// the root, non-deleted presences, NPCs included, their empty
    /// `NPCAvatar.SendAlertMessage` (920–922) sending nothing. The pin's walk
    /// catches a per-presence exception and moves on, so a walk that reaches
    /// nobody still answers `success` true; a Ferroan frame that stopped
    /// answers the same, logged.
    async fn broadcast(&self, members: &[(String, Value)]) -> Result<Vec<(String, Value)>, Throw> {
        let message = required_string(members, "message")?;
        tracing::info!(
            target: "ferroan::remote-admin",
            "Broadcasting: {}",
            sample(&message)
        );
        let data = vec![
            ("accepted".to_owned(), Value::Boolean(true)),
            ("success".to_owned(), Value::Boolean(true)),
        ];
        if let Some(frame) = self
            .region
            .as_ref()
            .and_then(|region| region.frame.as_ref())
        {
            // 450–452: `SendGeneralAlert(message)` per scene — the door's walk
            // to every root presence's viewer feed, packet 134 each. The
            // walked count is not a reply member; the door returns it for the
            // frame's own tests, and the body drops it as the pin drops it.
            match frame.admin_broadcast(bounded_message(&message)) {
                Ok(pending) => {
                    let _walked = pending.wait().await.unwrap_or(0);
                }
                Err(error) => {
                    tracing::warn!(
                        target: "ferroan::remote-admin",
                        "the broadcast could not reach the frame: {error}"
                    );
                }
            }
        }
        Ok(data)
    }

    /// `XmlRpcDialogMethod` (458–481), registered as [`ADMIN_DIALOG`]: one
    /// `AgentAlertMessagePacket` to every root presence of every scene.
    ///
    /// The reply is `accepted` and `success` true, as [`RemoteAdmin::broadcast`]
    /// 's is, and the walk is `IDialogModule.SendNotificationToUsersInRegion`
    /// (DialogModule.cs 189–195), which is
    /// `m_scene.ForEachRootClient(client => client.SendAgentAlertMessage(message, false))`
    /// — the modal flag false, the "/" rule the feed builder owns. 466–467
    /// read the message and the `from` before the flags at 470–471: a
    /// non-text value throws into the catch with no `accepted`. The `from`
    /// text itself is read and then dropped: the pin passes it into
    /// `SendNotificationToUsersInRegion` and that implementation never reads
    /// it, which `messages.json` records by delivering the alert to every
    /// root whatever the `from` says.
    ///
    /// The message's null is the one face this body treats differently from
    /// the other two: a `<nil/>` member, an absent key and an empty
    /// `<string></string>` member alike read the null — the pinned
    /// deserializer boxes an empty string element as null (its `_text` is
    /// reset at every `<value>` start and assigned only when a text node set
    /// it), so the wire has no empty-text message face at all — and the null
    /// reaches `LLClientView.SendAgentAlertMessage` (3232–3244), whose
    /// `message.StartsWith` at 3237 dereferences it. The per-presence catch
    /// (SceneGraph.cs 1457–1464) swallows the null reference, so the walk
    /// delivers nothing to anybody and the reply keeps both flags. Ferroan
    /// follows that outcome — a null message skips the walk — and
    /// `messages.json`'s "the message is the empty text" case records the
    /// face on both walks. [TB395](../../../docs/tranquillity-bugs/tb395-sendagentalertmessage-dereferences-a-null-message.md)
    /// records the dereference.
    async fn dialog(&self, members: &[(String, Value)]) -> Result<Vec<(String, Value)>, Throw> {
        // 466: the message, as the null-or-text face above decides.
        let message = match find(members, "message") {
            None | Some(Value::Nil) => None,
            Some(value) => Some(cast_string(value)?.to_owned()),
        };
        // 467: the `from`, read and dropped — the pin's own null reads as
        // the empty text here and reaches nothing.
        let _from = required_string(members, "from")?;
        tracing::info!(
            target: "ferroan::remote-admin",
            "Broadcasting: {}",
            sample(message.as_deref().unwrap_or_default())
        );
        let data = vec![
            ("accepted".to_owned(), Value::Boolean(true)),
            ("success".to_owned(), Value::Boolean(true)),
        ];
        if let (Some(text), Some(frame)) = (
            message.as_deref(),
            self.region
                .as_ref()
                .and_then(|region| region.frame.as_ref()),
        ) {
            match frame.admin_dialog(bounded_message(text)) {
                Ok(pending) => {
                    let _walked = pending.wait().await.unwrap_or(0);
                }
                Err(error) => {
                    tracing::warn!(
                        target: "ferroan::remote-admin",
                        "the dialog could not reach the frame: {error}"
                    );
                }
            }
        }
        Ok(data)
    }

    /// `XmlRpcGetOpenSimVersion` (2365–2375), registered as
    /// [`ADMIN_GET_OPENSIM_VERSION`]: the version text and `success` true.
    ///
    /// The body reads no request data at all — not even the flag the other
    /// four set — so its reply is `version` and `success`. The pin answers
    /// `m_openSimVersion`, which `Initialise` set to
    /// `openSim.GetVersionText()` (86): `ServerBase.cs` 766–769's
    /// `Version: {m_version} (SIM-0.3/0.8)`, the two constants being
    /// `VersionInfo.SimulationServiceVersionSupportedMin/Max` (VersionInfo.cs
    /// 78–79), which `0.3f` and `0.8f` write in any culture. Ferroan answers
    /// its own build text in the pin's layout, per the Q435 answer 5 reading
    /// `docs/found/Q460.md` records; the divergence, including the pin's
    /// 48-character padding of `m_version` which Ferroan does not carry, is
    /// docs/found/Q691.md's.
    async fn version(&self) -> Result<Vec<(String, Value)>, Throw> {
        Ok(vec![
            ("version".to_owned(), Value::String(opensim_version_text())),
            ("success".to_owned(), Value::Boolean(true)),
        ])
    }

    /// `XmlRpcGetAgentCount` (2377–2400), registered as
    /// [`ADMIN_GET_AGENT_COUNT`]: the root-agent count of the region a
    /// `region_id` or a `region_name` names.
    ///
    /// 2384 calls [`RemoteAdmin::region_for`]'s two helpers in the pin's order:
    /// `CheckRegionParams` (2460–2473) first, whose failure is the one throw
    /// that carries a member — `accepted` false at 2470, which the catch at
    /// 232–239 does not clear — and then `GetSceneFromRegionParams`
    /// (2475–2505), whose miss sets `error` and throws the same text, so the
    /// catch writes it back over itself. A scene the lookup finds answers
    /// `count` — `scene.GetRootAgentCount()` (Scene.cs 5703–5705), the
    /// `m_numRootAgents` counter that includes root NPCs — and `success` true.
    /// The reply carries no `accepted` on that path: the pin never sets it
    /// here.
    async fn agent_count(
        &self,
        members: &[(String, Value)],
    ) -> Result<Vec<(String, Value)>, Throw> {
        // 2460–2473: the fold `optional_string` carries — an absent key, a
        // `<nil/>` member and an empty string all fail
        // `!String.IsNullOrEmpty((string)…)`, and a member that is neither
        // text nor nil throws the cast fault from the condition itself, before
        // the `accepted` member exists.
        let has_id = optional_string(members, "region_id")?.is_some();
        let has_name = optional_string(members, "region_name")?.is_some();
        if !has_id && !has_name {
            return Err(Throw {
                members: vec![("accepted".to_owned(), Value::Boolean(false))],
                message: "no region_name or region_id given".to_owned(),
            });
        }
        // The frame the lookup named: `region_for` answers the miss text for
        // a region the manager does not hold, so what it returns is the
        // loaded scene itself.
        let frame = self.region_for(members)?;
        match frame.admin_agent_count() {
            Ok(pending) => match pending.wait().await {
                Ok(count) => Ok(vec![
                    // `GetRootAgentCount()` returns an `int`, which the
                    // serializer writes as `<i4>` (Scene.cs 5703–5705).
                    ("count".to_owned(), Value::Integer(i64::from(count))),
                    ("success".to_owned(), Value::Boolean(true)),
                ]),
                Err(error) => {
                    tracing::warn!(
                        target: "ferroan::remote-admin",
                        "the agent count could not be read from the frame: {error}"
                    );
                    Err(Throw::new(SCENE_NOT_RUNNING))
                }
            },
            Err(error) => {
                tracing::warn!(
                    target: "ferroan::remote-admin",
                    "the agent count could not be read from the frame: {error}"
                );
                Err(Throw::new(SCENE_NOT_RUNNING))
            }
        }
    }

    /// `GetSceneFromRegionParams` (2475–2505): the frame a `region_id` or a
    /// `region_name` names, or the pin's throw text.
    ///
    /// The pin walks every scene the simulator hosts through
    /// `SceneManager.TryGetScene` (363–371), a dictionary hit on the id or on
    /// the name, so the name comparison is ordinal, not case-insensitive. A
    /// Ferroan region process hosts one scene, so the walk resolves to this
    /// region's own identity or answers the not-found text. The manager holds
    /// loaded scenes only, so a region whose frame is `None` — before the
    /// scene loads, or after the frame stops — is not in the manager either,
    /// and answers the same text: the guard and the miss are one read here,
    /// and no state answers a frame the caller must re-check. A malformed
    /// `region_id` throws: `(UUID)(string)` at 2482 is OpenMetaverse's
    /// constructor, not `TryParse` — it reads the uuid head and ignores
    /// everything after it, so a trailing non-space is accepted and the head
    /// resolved, where [`try_parse_uuid`] would refuse the tail — and only
    /// the text the head itself refuses answers `Invalid UUID` rather than
    /// reading the nil uuid. `messages.json` records both faces at this call
    /// site: the throw's text, which the catch writes as the reply's `error`
    /// with no `accepted` and no region's text before it, and the three
    /// trailing-junk cases, which name the host or miss with the parsed
    /// head's canonical form.
    fn region_for(&self, members: &[(String, Value)]) -> Result<&Arc<TerrainFrame>, String> {
        // 2479–2488: `region_id` first, and only when the key is present and
        // not empty after the `(string)` cast. An empty value, a `<nil/>`
        // member and an absent key all fall through to the name.
        if let Some(text) = optional_string(members, "region_id")? {
            let Some(id) = construct_uuid_option(&text) else {
                return Err("Invalid UUID".to_owned());
            };
            return match &self.region {
                Some(region) if region.id == id => region
                    .frame
                    .as_ref()
                    .ok_or_else(|| format!("Region ID {id} not found")),
                _ => Err(format!("Region ID {id} not found")),
            };
        }
        if let Some(text) = optional_string(members, "region_name")? {
            return match &self.region {
                Some(region) if region.name == text => region
                    .frame
                    .as_ref()
                    .ok_or_else(|| format!("Region {text} not found")),
                _ => Err(format!("Region {text} not found")),
            };
        }
        // 2499–2503: no parameter at all. Unreachable after
        // `CheckRegionParams` answered the same condition, which is why the
        // agent-count body folds it first; the arm answers the pin's own text
        // rather than panicking on an outside request.
        Err("no region_name or region_id given".to_owned())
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
    admin.handle(&collected, caller, gzip).await.into_response()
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

    fn parse(element: &Element) -> Result<Self, String> {
        // A bare `<value>text</value>` is a string, as the spec and the
        // deserializer both read it. The pinned deserializer's rule is
        // narrower than "no child element, so a string", though: its `_text`
        // is reset at every `<value>` start and set only by a text node, and
        // `</value>` assigns it while `_value` is still null — so a value
        // whose text is empty boxes as null, `<value></value>` and
        // `<value><string></string></value>` alike, and the bodies read that
        // null the way they read `<nil/>`. The fixtures record the face:
        // `auth.json`'s "the password is empty" and `messages.json`'s
        // empty-`message` cases all send `<string></string>`, and the pin
        // answers the null path for each — the dialog's TB395 skip among
        // them, which an empty text boxed as a string would deliver instead.
        let Some(kind) = element.elements().next() else {
            let text = element.text();
            return Ok(if text.is_empty() {
                Self::Nil
            } else {
                Self::String(text)
            });
        };
        Ok(match kind.name.as_str() {
            "string" => {
                let text = kind.text();
                if text.is_empty() {
                    Self::Nil
                } else {
                    Self::String(text)
                }
            }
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

/// A body's throw: the exception message the pin's catch at 232–239 records,
/// plus the reply members the body set **before** it threw.
///
/// Most throws carry no members: the pin's catch writes `success` false and
/// `error` over a reply nothing else set. `CheckRegionParams` (2460–2473) is
/// the exception in this row — it sets `accepted` false at 2470 before it
/// throws, and the catch does not clear it, so the reply keeps that member.
/// `GetSceneFromRegionParams` (2475–2505) sets `error` before it throws too,
/// but throws the same text the catch writes back over it, so an empty member
/// list and the message read alike there.
pub(crate) struct Throw {
    members: Vec<(String, Value)>,
    message: String,
}

impl Throw {
    fn new(message: impl Into<String>) -> Self {
        Self {
            members: Vec::new(),
            message: message.into(),
        }
    }
}

impl From<String> for Throw {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

/// The request struct a passed check admitted, for the body to read.
///
/// [`RemoteAdmin::check`] has already answered 224's cast, so `Params[0]` is a
/// struct here; the empty slice is the internal invariant's answer and no
/// outside request reaches it.
fn request_members(request: &MethodCall) -> &[(String, Value)] {
    match request.params.first() {
        Some(Value::Struct(members)) => members,
        _ => &[],
    }
}

/// One member of a request struct, by key. A repeated member name never reaches
/// here: [`MethodCall::parse`] refuses the whole request first, as the pin's
/// deserializer does.
fn find<'a>(members: &'a [(String, Value)], key: &str) -> Option<&'a Value> {
    members
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value)
}

/// `Unable to cast object of type '{0}' to type '{1}'.` (2440 and every
/// `(string)` the bodies make), with the type the pinned deserializer boxed the
/// value as.
fn cast_fault(value: &Value, target: &str) -> String {
    format!(
        "Unable to cast object of type '{0}' to type '{1}'.",
        value.clr_type(),
        target
    )
}

/// `(string)value`: the member as text, or the cast fault. A `<nil/>` member
/// casts to null and reads as the empty text here; what the pinned runtime
/// does with the null itself — `UUID.TryParse(null, …)` at 413,
/// `StringToBytes256(null)` at 3189 — is what `messages.json` records.
fn cast_string(value: &Value) -> Result<&str, String> {
    match value {
        Value::String(text) => Ok(text),
        Value::Nil => Ok(""),
        other => Err(cast_fault(other, "System.String")),
    }
}

/// The `(string)requestData[key]` read at 408–409, 441 and 466–467: the
/// member's text, the cast fault for a value that is neither text nor
/// `<nil/>`, and the empty text for a key the request does not carry.
///
/// The absent key does not throw: the deserializer builds a
/// `System.Collections.Hashtable`, whose indexer answers null for a key it
/// does not hold, and `(string)null` reads. `messages.json` records what each
/// of the three bodies then does with the null — the empty parse text for
/// `agent_id` (413 refuses it and answers `Invalid agent_id` with the flag
/// already set), an empty delivery for `message` (the send runs and
/// succeeds), and nothing at all for `from` (whose implementation never
/// reads it). The password the checks read is the one key the pin guards
/// with `Contains` first (2435), which is why [`RemoteAdmin::check`] answers
/// `missing string parameter password` instead.
fn required_string(members: &[(String, Value)], key: &str) -> Result<String, Throw> {
    match find(members, key) {
        None => Ok(String::new()),
        Some(value) => Ok(cast_string(value)?.to_owned()),
    }
}

/// The `(string)` cast at 2463–2464, 2479–2480 and 2489–2490, and in
/// [`RemoteAdmin::check`]'s own password read, folded with the `Contains` and `IsNullOrEmpty` test around
/// it: `None` for an absent key, a `<nil/>` member and an empty string alike,
/// because every one of the three fails the pin's
/// `!String.IsNullOrEmpty((string)…)`.
fn optional_string(members: &[(String, Value)], key: &str) -> Result<Option<String>, String> {
    match find(members, key) {
        None => Ok(None),
        Some(value) => match cast_string(value)? {
            "" => Ok(None),
            text => Ok(Some(text.to_owned())),
        },
    }
}

/// Ferroan's own message for a frame the body could not reach after its guard
/// matched one (a scene that stopped between the two reads), carried through
/// the pin's catch shape. The pin has no state this answers: its manager holds
/// the scene or the lookup misses. docs/found/Q691.md records it.
const SCENE_NOT_RUNNING: &str = "the region's scene is not running";

/// `VersionInfo.SimulationServiceVersionSupportedMin` and `…Max`
/// (VersionInfo.cs 78–79), the two floats `ServerBase.GetVersionText`
/// (ServerBase.cs 766–769) writes into the version text. `0.3f` and `0.8f`
/// write as `0.3` and `0.8` in the invariant culture, which is the only
/// culture a float formats identically in on both sides.
const SIM_VERSION_MIN: &str = "0.3";
const SIM_VERSION_MAX: &str = "0.8";

/// The `version` member [`RemoteAdmin::version`] answers: the pin's layout
/// (`Version: {m_version} (SIM-0.3/0.8)`, ServerBase.cs 766–769) around
/// Ferroan's own build text, the `Ferroan <version>` spelling Q435's answer 5
/// and `docs/found/Q460.md`'s recording convention hold. The pin's middle is
/// `VersionInfo.Version` padded to 48 characters with a `.version` or git
/// suffix appended (`EnhanceVersionInformation`, ServerBase.cs 735–764); the
/// padding and the suffix are the pin's build environment, not its behavior,
/// and docs/found/Q691.md records their absence as the row's one divergence
/// in this text.
fn opensim_version_text() -> String {
    format!(
        "Version: {} (SIM-{SIM_VERSION_MIN}/{SIM_VERSION_MAX})",
        concat!("Ferroan ", env!("CARGO_PKG_VERSION"))
    )
}

/// The caller's message cut to one recipient's bound, on the rule the feed
/// builders re-apply (Q691).
///
/// The pin passes `message` by reference to every recipient's
/// `SendAlertMessage`/`SendAgentAlertMessage`, and each call runs
/// `Util.StringToBytes256` (Util.cs 2880–2883 → `Utils.StringToBytes(str,
/// 255)`): the field is the text up to its first NUL, cut whole at 254 bytes,
/// plus a terminator — `crates/ferroan-client/src/arrival.rs`'s
/// `string_to_bytes`, whose 255-maximal rule the packet builders own. Ferroan
/// clones the text once per recipient at the door, so the body cuts it here,
/// at `floor_char_boundary(min(len, 254))` — the builder's own cut point
/// before it appends the terminator. The builder re-applies the whole rule to
/// the cut and answers the same bytes it would answer for the caller's whole
/// text (the NUL stop and the terminator are idempotent over the cut, and the
/// "/" the agent-alert builder prepends shifts both readings by the same one
/// byte), while the per-recipient clones stay bounded where
/// [`MAX_REQUEST_BODY`]'s 250 MB does not.
fn bounded_message(message: &str) -> String {
    let mut end = message.len().min(254);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message[..end].to_owned()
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
    use super::{MethodCall, Value, double_number, sample};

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
}

/// The P5.75b bodies' own rules (Q691), checked without the oracle.
///
/// The recording is `fixtures/remote-admin/messages.json`, written by
/// `tools/remote-admin-oracle` from real pinned scenes and verified against
/// the pin by `cargo xtask remote-admin verify`; the tests that replay it sit
/// in `crates/ferroan-region/tests/remote_admin.rs`. What these carry is what
/// does not need a seated scene — the version text, the read orders that
/// decide whether `accepted` stands, `CheckRegionParams`' fold and the
/// bounded message — plus one frame-backed path, because the wiring from
/// `handle` to the door to the `Scene` is the part a unit test can kill that
/// the fixture tests cannot: a body that reads the wrong frame answers the
/// count of another region, and only a seated presence shows it.
#[cfg(test)]
mod p575b_rules {
    use super::*;
    use ferroan_scene::{AvatarLook, DeleteRights, Presence, ViewerLink};
    use std::sync::atomic::AtomicBool;

    const REGION_ID: &str = "00000691-0000-4000-8000-000000000001";
    const REGION_NAME: &str = "Ferroan Messages";

    fn listener() -> RemoteAdmin {
        RemoteAdmin::new(&RemoteAdminSettings {
            enabled: true,
            port: 0,
            bind_ip_address: String::new(),
            access_password: "s3cret-pass".to_owned(),
            access_ip_addresses: Vec::new(),
            enabled_methods: "all".to_owned(),
        })
        .expect("a listener")
    }

    fn region(frame: Option<Arc<TerrainFrame>>) -> AdminRegion {
        AdminRegion {
            id: Uuid::parse_str(REGION_ID).expect("an id"),
            name: REGION_NAME.to_owned(),
            frame,
        }
    }

    /// One `admin_request` body: the password the checks admit, then the
    /// caller's own members, spelled the way `messages.json` records requests.
    fn admin_request(method: &str, extra: &str) -> Vec<u8> {
        format!(
            "<methodCall><methodName>{method}</methodName><params><param><value>\
             <struct><member><name>password</name><value><string>s3cret-pass\
             </string></value></member>{extra}</struct></value></param></params>\
             </methodCall>"
        )
        .into_bytes()
    }

    fn string_member(name: &str, text: &str) -> String {
        format!("<member><name>{name}</name><value><string>{text}</string></value></member>")
    }

    async fn call(admin: &RemoteAdmin, body: &[u8]) -> String {
        let Reply::Xml { body, .. } = admin
            .handle(body, "127.0.0.1".parse().expect("a caller"), false)
            .await
        else {
            panic!("a reply body");
        };
        String::from_utf8(body).expect("utf-8")
    }

    /// `ServerBase.GetVersionText` (766–769)'s layout around Ferroan's own
    /// build text: `Version: Ferroan <crate version> (SIM-0.3/0.8)`, the two
    /// SIM constants being `VersionInfo.cs` 78–79's `0.3f` and `0.8f`. The
    /// reply carries no `accepted`: the pin never sets it in this body (2365–
    /// 2375), and the version member is the text itself, not a hash of it.
    #[tokio::test]
    async fn the_version_text_is_the_pin_s_layout_around_ferroan_s_own() {
        let middle = concat!("Ferroan ", env!("CARGO_PKG_VERSION"));
        let layout = format!("Version: {middle} (SIM-0.3/0.8)");
        assert_eq!(opensim_version_text(), layout);
        let reply = call(&listener(), &admin_request("admin_get_opensim_version", "")).await;
        assert!(
            reply.contains(&format!(
                "<name>version</name><value><string>{layout}</string>"
            )),
            "{reply}"
        );
        assert!(
            reply.contains("<name>success</name><value><boolean>1</boolean>"),
            "{reply}"
        );
        assert!(!reply.contains("accepted"), "{reply}");
    }

    /// `CheckRegionParams` (2460–2473): no usable parameter throws with
    /// `accepted` false already set — the one pre-throw member the catch at
    /// 232–239 does not clear. A member that is neither text nor `<nil/>`
    /// throws the cast fault from the condition itself, before `accepted`
    /// exists, and a `<nil/>` member folds with the absent key and the empty
    /// string into the same throw.
    #[tokio::test]
    async fn the_count_fold_answers_accepted_false_only_for_the_absent_case() {
        let admin = listener().with_region(region(None));

        let none = call(&admin, &admin_request("admin_get_agent_count", "")).await;
        assert!(
            none.contains("<name>accepted</name><value><boolean>0</boolean>"),
            "{none}"
        );
        assert!(
            none.contains("<string>no region_name or region_id given</string>"),
            "{none}"
        );
        assert!(
            none.contains("<name>success</name><value><boolean>0</boolean>"),
            "{none}"
        );

        // An empty and a nil member both fold to the absent key.
        let empty = call(
            &admin,
            &admin_request(
                "admin_get_agent_count",
                &format!(
                    "{}{}",
                    string_member("region_id", ""),
                    "<member><name>region_name</name><value><nil/></value></member>"
                ),
            ),
        )
        .await;
        assert!(empty.contains("<name>accepted</name>"), "{empty}");
        assert!(
            empty.contains("<string>no region_name or region_id given</string>"),
            "{empty}"
        );

        // A member that is neither text nor nil throws from the condition at
        // 2463–2464, before the flag: no `accepted` in the reply.
        let integer = call(
            &admin,
            &admin_request(
                "admin_get_agent_count",
                "<member><name>region_id</name><value><i4>5</i4></value></member>",
            ),
        )
        .await;
        assert!(
            integer.contains(
                "<string>Unable to cast object of type 'System.Int32' to type 'System.String'."
            ),
            "{integer}"
        );
        assert!(!integer.contains("accepted"), "{integer}");
    }

    /// `GetSceneFromRegionParams` (2475–2505) through the count body: the id
    /// first and only when present and not empty, then the name, each a
    /// dictionary miss that sets `error` and throws the same text. A malformed
    /// id throws before the lookup — `(UUID)(string)` at 2482 answers
    /// `Invalid UUID` on refused text, and `messages.json` records the face —
    /// and the name comparison is ordinal, so a case difference misses. None
    /// of these faces carries `accepted`: the pin sets it only on
    /// `CheckRegionParams`' failure.
    #[tokio::test]
    async fn the_region_lookup_answers_the_pins_three_miss_texts() {
        let admin = listener().with_region(region(None));

        let far = call(
            &admin,
            &admin_request(
                "admin_get_agent_count",
                &string_member("region_id", &Uuid::max().to_string()),
            ),
        )
        .await;
        assert!(
            far.contains(&format!(
                "<string>Region ID {} not found</string>",
                Uuid::max()
            )),
            "{far}"
        );
        assert!(!far.contains("accepted"), "{far}");

        let malformed = call(
            &admin,
            &admin_request(
                "admin_get_agent_count",
                &string_member("region_id", "not-a-uuid"),
            ),
        )
        .await;
        // `(UUID)(string)` at 2482 throws on text the parse refuses, and the
        // catch writes the throw's text: `messages.json` records exactly
        // this face for "the region id is not a uuid".
        assert!(
            malformed.contains("<string>Invalid UUID</string>"),
            "{malformed}"
        );
        assert!(!malformed.contains("accepted"), "{malformed}");

        // The region's own id, but the region's frame has not loaded: the
        // pin's manager holds loaded scenes only, so this reads as a miss
        // rather than as an answer about a scene that is not there.
        let unloaded = call(
            &admin,
            &admin_request(
                "admin_get_agent_count",
                &string_member("region_id", REGION_ID),
            ),
        )
        .await;
        assert!(
            unloaded.contains(&format!("<string>Region ID {REGION_ID} not found</string>")),
            "{unloaded}"
        );

        let named = call(
            &admin,
            &admin_request(
                "admin_get_agent_count",
                &string_member("region_name", REGION_NAME),
            ),
        )
        .await;
        assert!(
            named.contains(&format!("<string>Region {REGION_NAME} not found</string>")),
            "{named}"
        );
        let case = call(
            &admin,
            &admin_request(
                "admin_get_agent_count",
                &string_member("region_name", "ferroan messages"),
            ),
        )
        .await;
        assert!(
            case.contains("<string>Region ferroan messages not found</string>"),
            "{case}"
        );

        // An empty id falls through to the name rather than answering a miss.
        let empty_then_name = call(
            &admin,
            &admin_request(
                "admin_get_agent_count",
                &format!(
                    "{}{}",
                    string_member("region_id", ""),
                    string_member("region_name", REGION_NAME)
                ),
            ),
        )
        .await;
        assert!(
            empty_then_name.contains(&format!("<string>Region {REGION_NAME} not found</string>")),
            "{empty_then_name}"
        );
    }

    /// The read orders at 408–409, 441 and 466–467, as `messages.json`
    /// records them: a value that is neither text nor `<nil/>` throws the
    /// cast fault into the catch with no `accepted`, while an absent key
    /// reads the `Hashtable` indexer's null and goes on — the empty parse
    /// text answers `Invalid agent_id` with the flag set, and the two walks
    /// carry the empty text and still answer both flags. The named cases in
    /// the recording are "the agent_id key is missing", "the message member
    /// is an integer" and "the from key is missing".
    #[tokio::test]
    async fn an_absent_key_reads_the_null_and_a_wrong_type_throws() {
        let admin = listener();

        let no_agent = call(
            &admin,
            &admin_request("admin_alert_user", &string_member("message", "hello")),
        )
        .await;
        assert!(
            no_agent.contains("<string>Invalid agent_id</string>"),
            "{no_agent}"
        );
        assert!(
            no_agent.contains("<name>accepted</name><value><boolean>1</boolean>"),
            "{no_agent}"
        );
        assert!(
            no_agent.contains("<name>success</name><value><boolean>0</boolean>"),
            "{no_agent}"
        );

        let no_message = call(
            &admin,
            &admin_request("admin_alert_user", &string_member("agent_id", REGION_ID)),
        )
        .await;
        // No region on this listener, so the empty message still reaches the
        // lookup, and the lookup's miss text is the answer.
        assert!(
            no_message.contains("<string>User not found or not online</string>"),
            "{no_message}"
        );

        let cast = call(
            &admin,
            &admin_request(
                "admin_alert_user",
                &format!(
                    "{}<member><name>message</name><value><i4>7</i4></value></member>",
                    string_member("agent_id", REGION_ID)
                ),
            ),
        )
        .await;
        assert!(
            cast.contains(
                "<string>Unable to cast object of type 'System.Int32' to type 'System.String'."
            ),
            "{cast}"
        );
        assert!(!cast.contains("accepted"), "{cast}");

        let no_dialog_from = call(
            &admin,
            &admin_request("admin_dialog", &string_member("message", "hello")),
        )
        .await;
        assert!(
            no_dialog_from.contains("<name>accepted</name><value><boolean>1</boolean>"),
            "{no_dialog_from}"
        );
        assert!(
            no_dialog_from.contains("<name>success</name><value><boolean>1</boolean>"),
            "{no_dialog_from}"
        );
        assert!(
            !no_dialog_from.contains("<name>error</name>"),
            "{no_dialog_from}"
        );
    }

    /// The three walk bodies and the version body answer with no scene at
    /// all: the two walks reach nobody and still answer `accepted` and
    /// `success` true (the pin's `ForEachScene` over an empty manager), and a
    /// `<nil/>` message reads as the empty text, which the walks carry like
    /// any other.
    #[tokio::test]
    async fn the_walks_answer_without_a_scene() {
        let admin = listener();
        for (method, extra) in [
            ("admin_broadcast", string_member("message", "to nobody")),
            (
                "admin_dialog",
                format!(
                    "{}{}",
                    string_member("message", "to nobody"),
                    string_member("from", "00000691-0000-4000-8000-0000000000ff")
                ),
            ),
        ] {
            let reply = call(&admin, &admin_request(method, &extra)).await;
            assert!(
                reply.contains("<name>accepted</name><value><boolean>1</boolean>"),
                "{method}: {reply}"
            );
            assert!(
                reply.contains("<name>success</name><value><boolean>1</boolean>"),
                "{method}: {reply}"
            );
            assert!(!reply.contains("<name>error</name>"), "{method}: {reply}");
        }

        // The nil message: cast to the empty text, carried, no error.
        let nil = call(
            &admin,
            &admin_request(
                "admin_broadcast",
                "<member><name>message</name><value><nil/></value></member>",
            ),
        )
        .await;
        assert!(
            nil.contains("<name>success</name><value><boolean>1</boolean>"),
            "{nil}"
        );
    }

    #[test]
    fn the_bounded_message_is_the_builder_s_own_cut() {
        assert_eq!(bounded_message("short"), "short");
        assert_eq!(bounded_message(""), "");
        assert_eq!(bounded_message("ab\0cd"), "ab\0cd");
        assert_eq!(bounded_message(&"a".repeat(300)).len(), 254);
        // The straddling cut drops the whole character, as the builder's walk
        // does: 253 x's then é (bytes 253–254) cuts at 253, not 254.
        let straddle = format!("{}é{}", "x".repeat(253), "y".repeat(50));
        assert_eq!(bounded_message(&straddle), "x".repeat(253));
        // 254 x's then é: byte 254 is a boundary, so the é drops whole.
        let boundary = format!("{}é", "x".repeat(254));
        assert_eq!(bounded_message(&boundary), "x".repeat(254));

        // The composition claim, run through the client's real packet
        // builders and not a copy of their rule: for texts that reach the
        // walk, cutting first and building second answers the same wire
        // field as building the caller's whole text. `alert_message` is
        // `SendAlertMessage`'s field itself (LLClientView.cs 3186–3192, the
        // `StringToBytes256` call at 3189), and `agent_alert_message`
        // prepends its "/" before the same builder (3232–3244), so the
        // agent-alert reading's one extra byte is in the comparison too.
        let agent = Uuid::from_u128(691);
        for text in [
            String::new(),
            "one".to_owned(),
            "ab\0cd".to_owned(),
            "x".repeat(253),
            "x".repeat(254),
            "x".repeat(255),
            "x".repeat(300),
            format!("{}é{}", "x".repeat(253), "y".repeat(50)),
            format!("{}é", "x".repeat(254)),
            format!("{}é{}", "x".repeat(255), "y".repeat(50)),
            format!("tail\0{}", "x".repeat(300)),
            format!("{}é\0{}", "x".repeat(250), "y".repeat(30)),
        ] {
            assert_eq!(
                ferroan_client::alert_message(&bounded_message(&text))
                    .alert_data
                    .message,
                ferroan_client::alert_message(&text).alert_data.message,
                "the cut changes the wire field for {text:?}"
            );
        }
        for text in [
            "x".repeat(253),
            "x".repeat(254),
            "x".repeat(300),
            format!("{}é{}", "x".repeat(253), "y".repeat(50)),
        ] {
            assert_eq!(
                ferroan_client::agent_alert_message(agent, &bounded_message(&text))
                    .alert_data
                    .message,
                ferroan_client::agent_alert_message(agent, &text)
                    .alert_data
                    .message,
                "the cut changes the agent-alert wire field for {text:?}"
            );
        }
    }

    fn pose(position: [f32; 3]) -> Presence {
        Presence {
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: 255.0,
        }
    }

    fn look(first_name: &str) -> Arc<AvatarLook> {
        Arc::new(AvatarLook {
            first_name: first_name.to_owned(),
            last_name: "Resident".to_owned(),
            title: String::new(),
            visual_params: vec![1, 2, 3],
            texture: vec![4, 5],
            height: 1.9,
            hover: 0.0,
        })
    }

    /// The wiring from `handle` to the door to the `Scene`: a listener
    /// attached to a started frame answers the count of that frame's roots and
    /// finds that frame's presences, and a viewer seated as a child is missed
    /// by the lookup and uncounted, exactly as the frame's own tests hold.
    /// The frame carries the identity the request names, so a body that read
    /// another region — or none — answers a miss here.
    #[tokio::test]
    async fn the_region_reads_the_frame_it_is_attached_to() {
        let frame = TerrainFrame::start_without_map().expect("a frame");
        let root = Uuid::from_u128(69101);
        let child = Uuid::from_u128(69102);
        let feed = frame.new_feed();
        let link = ViewerLink {
            feed: Arc::clone(&feed),
            seeds_sent: Arc::new(AtomicBool::new(true)),
            circuit_open: Arc::new(AtomicBool::new(true)),
            look: look(&root.as_u128().to_string()),
            teleport_flags: 1 << 7,
            rights: DeleteRights::default(),
            viewer_god: false,
        };
        frame
            .attach(root, link)
            .expect("the attach posts")
            .wait()
            .await
            .expect("the attach answers");
        frame
            .arrive(root, pose([128.0, 128.0, 25.0]), [0.0; 3])
            .expect("the arrive posts")
            .wait()
            .await
            .expect("the arrive answers");
        frame
            .seat_view_child(child, pose([130.0, 130.0, 25.0]), root)
            .expect("the seat posts")
            .wait()
            .await
            .expect("the seat answers");

        let admin = listener().with_region(region(Some(Arc::new(frame))));

        // The count body, both parameter faces: the root counts, the child
        // does not, and the reply carries no `accepted` (2389–2397).
        for face in [
            string_member("region_id", REGION_ID),
            string_member("region_name", REGION_NAME),
        ] {
            let reply = call(&admin, &admin_request("admin_get_agent_count", &face)).await;
            assert!(
                reply.contains("<name>count</name><value><i4>1</i4>"),
                "{face}: {reply}"
            );
            assert!(
                reply.contains("<name>success</name><value><boolean>1</boolean>"),
                "{face}: {reply}"
            );
            assert!(!reply.contains("accepted"), "{face}: {reply}");
        }

        // The single-agent lookup finds the root and misses the child, the
        // child being one `TryGetRootScenePresence` refuses (469–481).
        let found = call(
            &admin,
            &admin_request(
                "admin_alert_user",
                &format!(
                    "{}{}",
                    string_member("agent_id", &root.to_string()),
                    string_member("message", "one")
                ),
            ),
        )
        .await;
        assert!(
            found.contains("<name>accepted</name><value><boolean>1</boolean>"),
            "{found}"
        );
        assert!(
            found.contains("<name>success</name><value><boolean>1</boolean>"),
            "{found}"
        );
        assert!(!found.contains("<name>error</name>"), "{found}");

        let missed = call(
            &admin,
            &admin_request(
                "admin_alert_user",
                &format!(
                    "{}{}",
                    string_member("agent_id", &child.to_string()),
                    string_member("message", "none")
                ),
            ),
        )
        .await;
        assert!(
            missed.contains("<string>User not found or not online</string>"),
            "{missed}"
        );
        assert!(
            missed.contains("<name>accepted</name><value><boolean>1</boolean>"),
            "{missed}"
        );

        // An invalid id answers the parse's face, not the lookup's: the flag
        // stands and `success` is false (413–419).
        let invalid = call(
            &admin,
            &admin_request(
                "admin_alert_user",
                &format!(
                    "{}{}",
                    string_member("agent_id", "not-a-uuid"),
                    string_member("message", "none")
                ),
            ),
        )
        .await;
        assert!(
            invalid.contains("<string>Invalid agent_id</string>"),
            "{invalid}"
        );
        assert!(
            invalid.contains("<name>accepted</name><value><boolean>1</boolean>"),
            "{invalid}"
        );
        assert!(
            invalid.contains("<name>success</name><value><boolean>0</boolean>"),
            "{invalid}"
        );
    }
}

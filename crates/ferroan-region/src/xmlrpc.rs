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
//   Source/OpenSim.Region.CoreModules/Scripting/XMLRPC/XMLRPCModule.cs
//   Source/OpenSim.Region.Framework/Interfaces/IXMLRPC.cs
//   Source/OpenSim.Region.Framework/Interfaces/IServiceRequest.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! XML-RPC remote data: the `llRemoteData` handler, the channel map, the
//! inbound request queue and `llSendRemoteData`.
//!
//! The script bodies stay on P4.G5.1 (Q443); this is the module they call. The
//! row names `[XMLRPC] XmlRpcPort`, the `llRemoteData` handler on the HTTP
//! server for that port, the channel map, the inbound request queue the script
//! side drains under the lock with the 9000 ms timeout and the 300 ms poll, the
//! reply matched by message id or channel with the not-found warning, and
//! `llSendRemoteData` through the P4.32 outbound URL filter.
//!
//! # What is opened
//!
//! Nothing is bound here. As P4.30 through P4.33 before it, this is the
//! decision core: [`XmlRpcModule`] answers, queues and assembles, and the
//! transport is injected. `PostInitialise` (127-140) asks
//! `MainServer.Instance.GetHttpServer(port)` for the server on
//! `[XMLRPC] XmlRpcPort` and registers `llRemoteData` on it; [`enabled`] and
//! [`port`](XmlRpcModule::port) are that gate, and a caller registers the
//! handler only while the module is enabled. The inbound body reaches
//! [`XmlRpcModule::handle_request`] from whichever listener serves the port,
//! and [`XmlRpcModule::send_remote_data`] hands the body it assembled to the
//! `send` it is given.
//!
//! # Locks, order and shared requests
//!
//! The pin guards its four dictionaries with one `XMLRPCListLock` (97), and the
//! comment at 335-339 says every region's script engine pumps poll this one
//! module, so the HTTP handler thread and the script pump are different
//! threads. [`XmlRpcModule`] keeps the same four collections behind one
//! [`Mutex`], which is what lets the wait loop at 483-489 be driven while a
//! reply arrives from the pump.
//!
//! A queued request is a shared cell, because the pin's handler holds an
//! `RPCRequestInfo` reference that `RemoteDataReply` mutates and then removes
//! from the dictionary (297-303): the handler still reads the answer after the
//! entry is gone. [`next_completed_request`](XmlRpcModule::next_completed_request)
//! therefore hands out a snapshot, and the handler reads the same cell.
//!
//! The pin's dictionaries enumerate in an order .NET does not promise: it is
//! insertion order until an entry is removed, after which freed slots are
//! reused. Ferroan keeps insertion order and says where it is read:
//! [`next_completed_request`](XmlRpcModule::next_completed_request) takes the
//! first unprocessed request, and a reply with a zero message id takes the
//! **last** request on that channel, as the scan at 288-290 does.
//!
//! # The pin's own defects, matched not fixed
//!
//! These are the pin's behavior and are recorded in
//! [docs/found/Q568.md](../../../docs/found/Q568.md) rather than corrected here,
//! because a corrected module would not match the recording:
//!
//! * `DeleteChannels` (249-270) adds the *item* id to its list and removes that
//!   id from `m_openChannels`, which is keyed by *channel* id, so it deletes
//!   nothing unless an item id happens to be a channel key.
//! * A reply matched by channel takes the zero-message-id branch, which then
//!   removes `message_key` — the zero key — so the matched entry stays in
//!   `m_rpcPendingResponses` marked processed.
//! * A fault is written as an ordinary struct of `faultCode` and `faultString`,
//!   not the `<fault>` element the XML-RPC specification requires (TB257).
//! * `new UUID(string)` (281-282, 466) is a constructor, not `TryParse`: text
//!   it does not accept throws `FormatException`, so a request whose `Channel`
//!   is not a UUID never reaches the `Invalid channel` fault, and a reply with
//!   an unreadable key never reaches the not-found warning.
//!
//! # Struct member order and escaping
//!
//! The pin fills a `Hashtable`, and .NET randomizes string hashes per process,
//! so the member order the live server writes changes every run. Ferroan writes
//! members in ordinal key order, the canonicalization `tools/xmlrpc-oracle` and
//! `tools/login-oracle` record their fixtures in; an XML-RPC client reads a
//! struct as a map, so the order carries no meaning. In text the pin's writer
//! escapes `&`, `<` and `>` and leaves both quotes alone, which is not what
//! [`xml::escape`] does, so [`push_text`] is the writer's rule and the fixture
//! `reply-escaped.xml` pins it. The same writer references every character XML
//! 1.0 content cannot carry — NUL, U+0001 through U+0008, U+000B, U+000C and
//! U+000E through U+001F — as `&#xN;`, uppercase hex without padding, and
//! writes CR, TAB, LF and the legal DEL and NEL raw; `reply-control-text.xml`,
//! `reply-nul-text.xml` and `sent-control-text.xml` pin that in both
//! directions, and a reader that decodes the references gets the script's own
//! text back, which the fixtures test checks over the recorded bytes.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard};

use ferroan_diag::{Kind, drop_bound, refuse};
use ferroan_llsd::xml::{self, Element, Node, XmlError};
use uuid::Uuid;

use crate::script_http::{Dns, HttpConfig, ScriptHttp};

/// Pin `RemoteReplyScriptTimeout` (`XMLRPCModule.cs` 95): the milliseconds the
/// handler waits for `llRemoteDataReply` before it faults.
pub const REMOTE_REPLY_TIMEOUT_MS: i64 = 9_000;
/// Pin `RemoteReplyScriptWait` (96): the milliseconds between two reads of the
/// request's processed flag inside that wait.
pub const REMOTE_REPLY_POLL_MS: i64 = 300;
/// The fault code both faults carry (504, 510).
pub const FAULT_CODE: i32 = -1;
/// `SetFault(-1, "Script timeout")` (504).
pub const FAULT_SCRIPT_TIMEOUT: &str = "Script timeout";
/// `SetFault(-1, "Invalid channel")` (510).
pub const FAULT_INVALID_CHANNEL: &str = "Invalid channel";
/// The warning a reply that matched nothing leaves (306).
pub const NOT_FOUND_WARNING: &str = "[XML RPC MODULE]: Channel or message_id not found";
/// The error `RemoveCompletedRequest` leaves on an id it does not know (377).
pub const REMOVE_COMPLETED_WARNING: &str = "[XML RPC MODULE]: UNABLE TO REMOVE COMPLETED REQUEST";

/// Ferroan cap on the open-channel map. The pin's `m_openChannels` (84) has
/// none: `OpenXMLRPCChannel` adds one entry per item with no bound.
///
/// This cap has no reclaim, and unlike [`PENDING_CAP`] that is deliberate. A
/// deleted script's channel stays open, because `DeleteChannels` (249-270) is
/// the pin's own defect and `delete_channels` matches it (TB291), so 4,096 of
/// them make the refusal permanent. What separates the two is that nothing
/// here identifies the dead entry: a pending one is a request this module's
/// own handler has already answered, an outbound one is a reply the pin
/// reclaims through `CancelSRDRequests` (439-452) on a call the engine makes,
/// and a channel is a registration an outside post still reaches. Dropping one
/// would answer a peer posting to it `-1 Invalid channel` where the pin queues
/// a request that waits the full timeout, which is a TB291 behaviour change
/// and needs a decision of its own. Nothing calls `open_channel` until
/// P4.G5.1 lands, so the state is unreachable today. Recorded in
/// [docs/found/Q568.md](../../../docs/found/Q568.md).
pub const CHANNEL_CAP: usize = 4_096;
/// Ferroan cap on the requests one inbound post can retain: `m_rpcPending` (92)
/// and `m_rpcPendingResponses` (93) counted together. The pin caps neither.
///
/// The two are counted as one because nothing drains the second. A request the
/// script side takes leaves `m_rpcPending` and only a reply matched by message
/// id removes it, so a request whose script never answers — the row's own
/// `Script timeout` outcome — stays in `m_rpcPendingResponses`, as does one a
/// channel-matched reply leaves behind (TB292). Each retained entry holds up to
/// [`VALUE_BYTE_CAP`] bytes of text an outside post supplied, so this is a bound
/// on externally driven memory rather than a tuning knob, and bounding the queue
/// alone would leave the leak unbounded.
///
/// The cap reclaims before it refuses. A request whose wait loop expired has
/// answered its caller the `Script timeout` fault and the pin nulls its own
/// reference at 505, so no handler is waiting on it and [`evict_given_up`] drops
/// it at this check unless a reply reached it, reported as a `drop` on the same
/// limit id; a refusal is what is left for the entries still owed to somebody.
/// Without that pass the cap would be permanent, because a post arriving while
/// no script engine pumps is itself a retained entry and every one of the 4,096
/// would eventually be a timeout. The entries a channel-matched reply leaves
/// behind are not reclaimed, nor one a late reply marked: TB292's second path
/// is bounded rather than closed, and a reply already given is not dead weight
/// in the way a faulted request is.
pub const PENDING_CAP: usize = 4_096;
/// Ferroan cap on `m_pendingSRDResponses` (85). The pin has none.
pub const OUTBOUND_CAP: usize = 4_096;
/// Ferroan cap on one inbound request body. The pin reads the whole body and
/// hands the struct to the module.
pub const BODY_BYTE_CAP: usize = 16_384;
/// Ferroan cap on one member name or value of that struct, and on one
/// `llRemoteDataReply` or `llSendRemoteData` string.
pub const VALUE_BYTE_CAP: usize = 8_192;

const ROUTE: &str = "xmlrpc";

/// The declaration `XmlRpcResponseSerializer` and `XmlRpcRequestSerializer`
/// write, measured from `fixtures/xmlrpc/reply-unknown-channel.xml` and
/// `fixtures/xmlrpc/sent-allowed.xml`.
const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"utf-8\"?>";
const REPLY_HEAD: &str = "<methodResponse><params><param><value";
const REPLY_TAIL: &str = "</param></params></methodResponse>";
const CALL_HEAD: &str = "<methodCall><methodName>";
const CALL_STRUCT: &str = "</methodName><params><param><value><struct>";
const STRUCT_TAIL: &str = "</struct></value></param></params></methodCall>";

/// Why a size or a count was refused. The pin refuses none of these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    Body,
    Value,
    Channels,
    Pending,
    Outbound,
}

/// Configuration read once, the way `Initialise` (102-125) reads it.
#[derive(Clone, Debug)]
pub struct XmlRpcConfig {
    /// `[XMLRPC] XmlRpcPort` (115). The pin reads it with `GetInt` inside a
    /// `try` that swallows every throw (113-119), so a value that is not an
    /// integer leaves the field at its default of 0 and the module disabled.
    /// Zero or less disables it.
    pub port: i32,
    /// The P4.32 outbound client whose filter is the pin's
    /// `OutboundUrlFilter("Script XML-RPC module", config)` (124): the same
    /// `[Network]` keys and the same defaults `llHTTPRequest` uses.
    pub outbound: HttpConfig,
}

impl XmlRpcConfig {
    /// The pin's defaults with no `[Network]` override: the default blacklist,
    /// an empty exception list and the 30-minute exception refresh
    /// (`OutboundUrlFilter.cs` 135-138).
    pub fn new(port: i32, now_seconds: i64) -> Self {
        Self {
            port,
            outbound: HttpConfig::pin_defaults(now_seconds),
        }
    }
}

/// `[XMLRPC] XmlRpcPort` (`XMLRPCModule.cs` 113-119), read the way `Initialise`
/// reads it.
///
/// The pin's `GetInt` runs inside a `try` whose catch swallows every throw, so
/// text that is not a signed 32-bit integer leaves `m_remoteDataPort` at its
/// field default of 0 and the module disabled, and an absent key reads the same.
/// The five fixture cases `gate-port-zero`, `gate-port-set`,
/// `gate-port-negative`, `gate-port-unparsable` and `gate-port-missing` record
/// all of it.
///
/// Two readings are Ferroan's and are recorded in
/// [docs/found/Q568.md](../../../docs/found/Q568.md): section and key names are
/// matched as written, because `ferroan_config::Config::get` is case-sensitive
/// where the runtime's INI reader is not, and the text is read as a plain signed
/// integer, so a group separator the runtime would accept is refused here. The
/// same simplification is `crates/ferroan-region/src/config.rs`'s `csharp_int`.
///
/// The trim is `str::trim`, which is `char::is_whitespace` and so also accepts
/// the eleven Unicode spaces the runtime's number parser refuses on the path this
/// row measured. That direction is left as it is and not narrowed: the pin reads
/// this key through `IConfigSource.Configs["XMLRPC"].GetInt` (115) and not through
/// `Convert.ToInt32`, `IniConfigSource` is used by 383 files of the pin's tree and
/// defined by none of them, so what it trims is neither readable from the source
/// nor measured, and the seventeen `.trim()` calls in
/// `crates/ferroan-region/src/config.rs`, `csharp_int` (928-930) among them, are
/// the convention this read follows. Recorded in
/// [docs/found/Q568.md](../../../docs/found/Q568.md).
pub fn port_from(config: &ferroan_config::Config) -> i32 {
    config
        .get("XMLRPC", "XmlRpcPort")
        .and_then(|text| text.trim().parse::<i32>().ok())
        .unwrap_or(0)
}

/// One entry of the pin's `m_openChannels` (84), an `RPCChannelInfo` (604-631).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channel {
    pub local: u32,
    pub item: Uuid,
    pub channel: Uuid,
}

/// A snapshot of one entry of `m_rpcPending` and `m_rpcPendingResponses`
/// (92-93), an `RPCRequestInfo` (518-602). `int_value` is what the pin stores as
/// text, `Convert.ToInt32(requestData["IntValue"]).ToString()` (470), and reads
/// back with `int.Parse` (595); holding the integer is the same value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RpcRequest {
    pub message: Uuid,
    pub local: u32,
    pub item: Uuid,
    pub channel: Uuid,
    pub string_value: String,
    pub int_value: i32,
    pub processed: bool,
    pub reply_string: String,
    pub reply_int: i32,
}

/// What the transport must put on the wire: `SendRemoteDataRequest.SendRequest`
/// (699-718) builds it and `XmlRpcRequest.Send` (749) sends it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutboundCall {
    /// `llRemoteData`, or the channel when the channel is not a UUID (706-711).
    pub method: String,
    pub dest: String,
    /// The whole `methodCall` document, members in ordinal key order.
    pub body: String,
}

/// What came back. `Members` is the reply's parameter struct, which
/// `SendRequest` (752-780) reads; `Failed` is the exception its catch (783-788)
/// turns into `Sdata`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutboundResult {
    Members(Vec<(String, XmlValue)>),
    Failed(String),
}

/// One entry of `m_pendingSRDResponses` (85), a `SendRemoteDataRequest`
/// (633-817) with the reply fields `SendRequest` writes. The entry keeps the
/// charged texts the pin's entry keeps and nothing else: the assembled body
/// goes to the transport and is not retained, because the pin's entry
/// retains no serialized document either — its constructor (676-686) stores
/// `Channel`, `DestURL`, `Sdata` and `Idata`, the request is built per send
/// (718) and the document exists only inside `req.Send` (749) — and the copy
/// it replaces, the body with its raw `method` and `dest`, is up to 114,994
/// derived bytes an entry against `OUTBOUND_CAP`, where the three charged
/// texts are 24,576. The stored-entry accessor went the same way earlier, for
/// having no caller and no test; see
/// [docs/found/Q568.md](../../../docs/found/Q568.md).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SendRequest {
    pub id: Uuid,
    pub local: u32,
    pub item: Uuid,
    pub channel: String,
    pub dest: String,
    pub idata: i32,
    pub sdata: String,
    pub finished: bool,
}

/// What a reply match did. `NotFound` is the warning at 306.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyMatch {
    Matched,
    NotFound,
}

/// Why `RemoteDataReply` (279-308) could not run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReplyError {
    /// `new UUID(string)` (281-282) threw: the channel or the message id is
    /// text the constructor does not accept. The warning at 306 is not reached.
    BadKey,
    Bound(Bound),
}

/// What `RemoveCompletedRequest` (365-380) did with an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoveOutcome {
    /// Moved from `m_rpcPending` to `m_rpcPendingResponses`.
    Moved,
    /// Already in `m_rpcPendingResponses`: the pin logs nothing here.
    AlreadyAwaiting,
    /// In neither: the pin logs [`REMOVE_COMPLETED_WARNING`].
    Unknown,
}

/// The reply `XmlRpcRemoteData` (456-515) answers with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XmlRpcReply {
    /// The script answered: `StringValue` and `IntValue` (492-499). The pin sets
    /// `response.Value` to an `ArrayList` holding that one struct, so the
    /// serializer writes an array of one struct, not the struct alone.
    Answered {
        string_value: String,
        int_value: i32,
    },
    /// `SetFault(-1, ...)`: an ordinary struct of `faultCode` and
    /// `faultString`, not a `<fault>` element (TB257).
    Fault { code: i32, text: &'static str },
    /// The struct was missing one of the three keys, so `GoodXML` (461-462) is
    /// false and the response comes back with no value set: an empty response
    /// and no fault.
    Empty,
}

/// Where the handler threw. `BaseHttpServer.HandleXmlRpcRequests` (1245-1259)
/// catches it and answers a `-32603` fault naming the method and the caller's
/// address; that message is .NET's, so this records only that it threw and why.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Throw {
    /// `(Hashtable) request.Params[0]` (460): no parameter, or one that is not
    /// a struct.
    NoParamStruct,
    /// `Convert.ToInt32(requestData["IntValue"])` (470), or a `(string)` cast
    /// (466, 471), on a member the pin cannot read.
    UnreadableMember,
    /// `new UUID((string) requestData["Channel"])` (466) on text the
    /// constructor does not accept.
    BadChannel,
}

/// What [`XmlRpcModule::handle_request`] answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XmlRpcOutcome {
    Reply(XmlRpcReply),
    Threw(Throw),
}

/// One member value of the request struct, as the pin's `Hashtable` holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XmlValue {
    /// `<string>`, `<dateTime.iso8601>`, or text with no type element.
    Text(String),
    /// `<i4>` or `<int>`.
    Number(i64),
    /// Any other `<value>` shape, including one that does not parse as an
    /// integer and an empty `<value />`. The pin's `(string)` cast or
    /// `Convert.ToInt32` throws on it.
    Other,
}

impl XmlValue {
    /// `(string) requestData[name]` (466, 471). Only text survives the cast.
    fn as_text(&self) -> Option<&str> {
        match self {
            XmlValue::Text(text) => Some(text),
            XmlValue::Number(_) | XmlValue::Other => None,
        }
    }

    /// `Convert.ToInt32(requestData["IntValue"])` (470). A number converts, and
    /// so does text under `NumberStyles.Integer`: leading and trailing ASCII
    /// whitespace and a leading sign, no group separator and no decimal point.
    /// Everything else throws in the pin.
    fn to_int32(&self) -> Option<i32> {
        match self {
            XmlValue::Number(value) => i32::try_from(*value).ok(),
            XmlValue::Text(text) => int32_from_text(text),
            XmlValue::Other => None,
        }
    }
}

/// The whitespace the pin's number readers trim, and no more.
///
/// Measured on .NET 10.0.15 for linux-x64 against the pin's own
/// `Library/xmlrpc.dll` at `7dbaf74dd6`, over seventeen code points:
/// `Convert.ToInt32` trims U+0009 through U+000D and U+0020, while
/// `XmlRpcRequestDeserializer`'s `<i4>` and `<int>` arms trim U+0009, U+000A,
/// U+000C, U+000D and U+0020 and throw `XmlException` on U+000B, which XML 1.0
/// does not allow, and `FormatException` on each of the eleven Unicode spaces
/// U+0085, U+00A0, U+1680, U+2000, U+2007, U+200A, U+2028, U+2029, U+202F, U+205F
/// and U+3000, leading and trailing alike. `char::is_ascii_whitespace` is exactly
/// those five, so it is the deserializer's set and the one both readers here
/// share; `char::is_whitespace` is true for all seventeen, so a plain `trim`
/// would accept eleven documents the pin refuses. U+000B is the one code point
/// where the routes differ and the outcome does not: the pin's parser throws,
/// `ferroan_llsd::xml` makes no control-character check so this module sees the
/// text, and the five-point trim does not cover it. Recorded in
/// [docs/found/Q568.md](../../../docs/found/Q568.md). The grid range read in
/// [`crate::grid`] shares it: `IGridService.cs` 331-352 reads `locX`, `locY`,
/// `sizeX`, `sizeY` and `access` through the same `Convert.ToInt32` and
/// `Convert.ToByte`, and one cell it refuses empties the whole range.
pub(crate) fn trim_pin_whitespace(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_ascii_whitespace())
}

/// `Convert.ToInt32(string)` under `NumberStyles.Integer`: trimmed, an optional
/// sign, then digits that fit an `i32`. No group separator and no decimal point,
/// which is what `NumberStyles.Integer` allows.
fn int32_from_text(text: &str) -> Option<i32> {
    let trimmed = trim_pin_whitespace(text);
    let (sign, digits) = match trimmed.strip_prefix('-') {
        Some(rest) => (-1_i64, rest),
        None => (1_i64, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let magnitude = digits.parse::<i64>().ok()?;
    i32::try_from(sign * magnitude).ok()
}

impl fmt::Display for XmlRpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            XmlRpcError::Bound(bound) => write!(f, "the document passed {bound:?} its bound"),
            XmlRpcError::Xml(error) => write!(f, "{error}"),
            XmlRpcError::DuplicateMember(name) => {
                write!(f, "the document posts the member {name:?} twice")
            }
            XmlRpcError::NotAMethodCall => {
                f.write_str("the document is not an XML-RPC methodCall or methodResponse")
            }
        }
    }
}

impl std::error::Error for XmlRpcError {}

/// Why an inbound document could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum XmlRpcError {
    /// Past [`BODY_BYTE_CAP`], or a member past [`VALUE_BYTE_CAP`].
    Bound(Bound),
    /// XML that does not parse.
    Xml(XmlError),
    /// A member name posted twice. Both of the pin's deserializers build their
    /// `Hashtable` with `Add`, so the pin throws `ArgumentException` and neither
    /// reader ever faces a repeated name; `queue-duplicate-int-value` and
    /// `send-duplicate-fault-string` record both paths measuring that.
    DuplicateMember(String),
    /// Not a `methodCall`, so there is no request to hand the module.
    NotAMethodCall,
}

/// A parsed `methodCall`: the method name and the first parameter.
///
/// `param` is `None` when the document carries a `<param>` whose `<value>` is
/// not a struct, which is the case `(Hashtable) request.Params[0]` (460) throws
/// on. That is a parsed call, not a parse error, so the module reports it as
/// [`Throw::NoParamStruct`] and the transport answers the `-32603` fault.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmlRpcCall {
    pub method: String,
    pub param: Option<Vec<(String, XmlValue)>>,
}

impl XmlRpcCall {
    /// `requestData.Contains(name)` (461-462).
    fn contains(&self, name: &str) -> bool {
        self.param
            .as_ref()
            .is_some_and(|members| members.iter().any(|(key, _)| key == name))
    }

    /// `requestData[name]` (466, 470-471).
    fn get(&self, name: &str) -> Option<&XmlValue> {
        self.param
            .as_ref()
            .and_then(|members| members.iter().find(|(key, _)| key == name))
            .map(|(_, value)| value)
    }
}

/// Read one inbound `methodCall` body.
///
/// The body is charged before it is parsed and every member name and value text
/// is charged before the module keeps it. A document that is not a `methodCall`
/// is [`XmlRpcError::NotAMethodCall`]; one whose first parameter is not a struct
/// parses with [`XmlRpcCall::param`] as `None`, which the module reports as
/// [`Throw::NoParamStruct`] because the pin's cast at 460 throws there and the
/// server answers a `-32603` fault.
pub fn parse_call(body: &[u8]) -> Result<XmlRpcCall, XmlRpcError> {
    bound(
        body.len(),
        BODY_BYTE_CAP,
        ferroan_diag::XMLRPC_BODY_BYTES,
        Bound::Body,
    )?;
    let root = xml::parse_document(body).map_err(XmlRpcError::Xml)?;
    if root.name != "methodCall" {
        return Err(XmlRpcError::NotAMethodCall);
    }
    let param = root
        .child("params")
        .and_then(|params| params.child("param"))
        .and_then(|param| param.child("value"))
        .and_then(|value| value.child("struct"));
    let members = param.map(read_members).transpose()?;
    Ok(XmlRpcCall {
        method: root
            .child("methodName")
            .map_or_else(String::new, Element::text),
        param: members,
    })
}

/// Read the parameter struct of a `methodResponse` that `SendRequest`
/// (752-780) deserializes and then reads `StringValue`, `IntValue` and the two
/// fault members out of.
///
/// The pin takes the struct from either reply shape its deserializer delivers
/// (753-762): a `Hashtable` value directly, and otherwise `(ArrayList)
/// resp.Value` with its element `[0]` cast to one. The handler answers with
/// the array shape — `response.Value = parameters`, an `ArrayList` of one
/// struct (492-499) — so `params/param/value/struct` and
/// `params/param/value/array/data/value[0]/struct` are both read here, and
/// the oracle case `send-array-reply` feeds the handler's own bytes back
/// through `SendRemoteData` to pin what the script then sees.
///
/// A standard `<fault>` element is read too, and that is measured, not
/// reasoned: the oracle case `send-fault-element` feeds one through
/// `SendRemoteData` and records `sdata-is-boom=True idata=-1`, so
/// `XmlRpcResponseDeserializer` delivers its `faultCode`/`faultString` struct
/// as the `Hashtable` value the 753-755 branch reads. The pin's own
/// serializer never writes a `<fault>` element — TB257 records it writes an
/// ordinary struct — so the shape arrives from a peer that follows the
/// specification, which is what a cross-grid `llSendRemoteData` meets.
///
/// A reply that is not a `methodResponse`, or whose first parameter is neither
/// shape, is [`XmlRpcError::NotAMethodCall`] — which the pin surfaces as the
/// exception its catch (783-788) turns into `Sdata`, so a caller passes that
/// to [`apply_outbound_result`] as [`OutboundResult::Failed`]. An array whose
/// first value is not a struct, and an empty one, are in that set: the pin
/// throws `InvalidCastException` and `IndexOutOfRangeException` there and the
/// catch answers the same way.
pub fn parse_reply_members(body: &[u8]) -> Result<Vec<(String, XmlValue)>, XmlRpcError> {
    bound(
        body.len(),
        BODY_BYTE_CAP,
        ferroan_diag::XMLRPC_BODY_BYTES,
        Bound::Body,
    )?;
    let root = xml::parse_document(body).map_err(XmlRpcError::Xml)?;
    if root.name != "methodResponse" {
        return Err(XmlRpcError::NotAMethodCall);
    }
    // `<fault><value><struct>`: the deserializer delivers the two fault
    // members as the `Hashtable` value, measured by `send-fault-element`.
    // A fault whose value is not a struct is the error below, as the pin's
    // cast on element `[0]` would be.
    if let Some(fault) = root.child("fault") {
        let param = fault.child("value").and_then(|value| value.child("struct"));
        return match param {
            Some(param) => read_members(param),
            None => Err(XmlRpcError::NotAMethodCall),
        };
    }
    let Some(value) = root
        .child("params")
        .and_then(|params| params.child("param"))
        .and_then(|param| param.child("value"))
    else {
        return Err(XmlRpcError::NotAMethodCall);
    };
    // The typed child of the `<value>` names the reply shape, the rule
    // `parse_value` applies to one member's value.
    match value.elements().next() {
        // `respParms = (Hashtable) resp.Value` (753-755).
        Some(element) if element.name == "struct" => read_members(element),
        // `ArrayList respData = (ArrayList) resp.Value` and
        // `respParms = (Hashtable) respData[0]` (757-761): the shape the
        // handler itself answers with (492-499).
        Some(element) if element.name == "array" => {
            let first = element
                .child("data")
                .and_then(|data| data.child("value"))
                .and_then(|value| value.child("struct"));
            match first {
                Some(param) => read_members(param),
                None => Err(XmlRpcError::NotAMethodCall),
            }
        }
        _ => Err(XmlRpcError::NotAMethodCall),
    }
}

/// Every `<member>` of one struct, each name and value text charged before it
/// is kept.
fn read_members(param: &Element) -> Result<Vec<(String, XmlValue)>, XmlRpcError> {
    let mut members = Vec::new();
    for member in param.elements().filter(|el| el.name == "member") {
        let name = member.child("name").map_or_else(String::new, Element::text);
        // A repeated name is refused before the value is read. Both of the pin's
        // deserializers build their `Hashtable` with `Add`, so the pin throws
        // `ArgumentException` on a duplicate and the module never sees the
        // document: `queue-duplicate-int-value` records the inbound path throwing
        // and `send-duplicate-fault-string` records the reply path leaving `Idata`
        // at the value its caller passed, which is what `SendRequest`'s catch
        // (783-788) does when the deserializer throws before the four checks run.
        // Refusing here rather than choosing an end is also what keeps
        // [`XmlRpcCall::get`] and [`apply_outbound_result`] from facing a name
        // that appears twice, where "first" and "last" would be a choice the pin
        // never makes.
        if members.iter().any(|(seen, _)| *seen == name) {
            return Err(XmlRpcError::DuplicateMember(name));
        }
        let value = member
            .child("value")
            .map(parse_value)
            .unwrap_or(XmlValue::Other);
        bound(
            name.len(),
            VALUE_BYTE_CAP,
            ferroan_diag::XMLRPC_VALUE_BYTES,
            Bound::Value,
        )?;
        if let XmlValue::Text(text) = &value {
            bound(
                text.len(),
                VALUE_BYTE_CAP,
                ferroan_diag::XMLRPC_VALUE_BYTES,
                Bound::Value,
            )?;
        }
        members.push((name, value));
    }
    Ok(members)
}

/// One `<value>` element. A typed child names the type; a `<value>` with no
/// child carries its text, as XML-RPC allows. An empty `<value />` is
/// [`XmlValue::Other`], because the pin's cast has nothing to cast.
///
/// An `<i4>` or `<int>` is trimmed with [`trim_pin_whitespace`], which is the
/// pin's set and not `str::trim`: `XmlRpcRequestDeserializer` accepts ASCII
/// whitespace around the digits and throws `FormatException` on a Unicode space,
/// so a plain `trim` here would queue a request the pin refuses. Measured
/// against the pin's own DLL and recorded in
/// [docs/found/Q568.md](../../../docs/found/Q568.md).
fn parse_value(value: &Element) -> XmlValue {
    if let Some(child) = value.elements().next() {
        return match child.name.as_str() {
            "string" | "dateTime.iso8601" => XmlValue::Text(child.text()),
            "i4" | "int" => {
                let text = child.text();
                match trim_pin_whitespace(&text).parse::<i64>() {
                    Ok(number) => XmlValue::Number(number),
                    Err(_) => XmlValue::Other,
                }
            }
            _ => XmlValue::Other,
        };
    }
    let text = value.text();
    // An untyped `<value>text</value>` carries text. An empty `<value />` or
    // `<value></value>` has no child element and no text, so there is nothing
    // for the pin's `(string)` cast or `Convert.ToInt32` to read: `Other`,
    // which the module rejects. That reading is Ferroan's, not a measured one —
    // no fixture posts an empty untyped value — and is recorded in
    // [docs/found/Q568.md](../../../docs/found/Q568.md).
    if matches!(value.children.as_slice(), [Node::Text(_)]) {
        return XmlValue::Text(text);
    }
    XmlValue::Other
}

/// One member as the serializers write it.
#[derive(Clone, Debug)]
pub(crate) enum Written {
    Text(String),
    Number(i64),
    /// `<boolean>`, written `1` or `0`. The pin's writer was measured doing
    /// exactly that in `fixtures/money/currency.txt`, whose `success` member is
    /// `<boolean>1</boolean>` and whose `landuse.upgrade` is
    /// `<boolean>0</boolean>`.
    Bool(bool),
    /// A nested `<struct>`. An empty one is written `<struct />`, with the
    /// space the pin's writer puts before the slash, as `XmlRpcReply::Empty`
    /// already records for a value with nothing in it.
    Struct(Vec<(&'static str, Written)>),
}

impl XmlRpcReply {
    /// The bytes `BaseHttpServer.HandleXmlRpcRequests` (1271-1282) writes for
    /// this reply, with the struct members in ordinal key order.
    pub fn body(&self) -> String {
        let mut out = String::from(DECLARATION);
        out.push_str(REPLY_HEAD);
        match self {
            // A value with nothing in it is written self-closing, with the
            // space the pin's writer puts before the slash, and no `</value>`.
            XmlRpcReply::Empty => out.push_str(" />"),
            XmlRpcReply::Fault { code, text } => {
                out.push('>');
                out.push_str("<struct>");
                push_members(
                    &mut out,
                    &[
                        ("faultCode", Written::Number(i64::from(*code))),
                        ("faultString", Written::Text((*text).to_owned())),
                    ],
                );
                out.push_str("</struct></value>");
            }
            XmlRpcReply::Answered {
                string_value,
                int_value,
            } => {
                // The pin sets `response.Value` to the `ArrayList` of one
                // struct (496-499), so the array and its `data` are here.
                out.push('>');
                out.push_str("<array><data><value><struct>");
                push_members(
                    &mut out,
                    &[
                        ("IntValue", Written::Number(i64::from(*int_value))),
                        ("StringValue", Written::Text(string_value.clone())),
                    ],
                );
                out.push_str("</struct></value></data></array></value>");
            }
        }
        out.push_str(REPLY_TAIL);
        out
    }
}

/// The `methodCall` `SendRemoteDataRequest.SendRequest` (699-718) builds.
///
/// `IntValue` goes out as text, because the pin stores `Convert.ToString(Idata)`
/// (714). The channel is a member only when it parses as a UUID (711), text that
/// does not parse becomes the method name instead (709), and an empty channel is
/// neither: the `string.IsNullOrEmpty` guard at 707 keeps the method name
/// `llRemoteData` and adds no member, so the empty text is not run through
/// `UUID.TryParse` at all. `send-empty-channel` records the pin's own bytes for
/// that third case, which is what rules out reading 708 on its own.
pub fn outbound_call(channel: &str, dest: &str, idata: i32, sdata: &str) -> OutboundCall {
    let mut members: Vec<(&str, Written)> = Vec::new();
    let method = if channel.is_empty() {
        "llRemoteData".to_owned()
    } else if try_parse_uuid(channel).is_some() {
        members.push(("Channel", Written::Text(channel.to_owned())));
        "llRemoteData".to_owned()
    } else {
        channel.to_owned()
    };
    members.push(("StringValue", Written::Text(sdata.to_owned())));
    members.push(("IntValue", Written::Text(idata.to_string())));
    let mut body = String::from(DECLARATION);
    body.push_str(CALL_HEAD);
    push_text(&mut body, &method);
    body.push_str(CALL_STRUCT);
    push_members(&mut body, &members);
    body.push_str(STRUCT_TAIL);
    OutboundCall {
        method,
        dest: dest.to_owned(),
        body,
    }
}

/// Read the reply `SendRequest` (752-780) applies to `Sdata` and `Idata`, then
/// mark the request finished as its `finally` (789-795) does.
///
/// The four checks are a fixed sequence, not a walk over the reply's members:
/// the pin tests `StringValue`, then `IntValue`, then `faultString`, then
/// `faultCode` (764-779), each an independent `if`, so a reply carrying both a
/// value member and a fault member ends at the fault whichever order the server
/// listed them in. A repeated member cannot arrive: both of the pin's
/// deserializers build their `Hashtable` with `Add`, so the pin throws on a
/// duplicate and [`parse_reply_members`] refuses one for the same reason —
/// `send-duplicate-fault-string` records the reply path measuring that, with
/// neither value arriving and `Idata` left at the one its caller passed. The
/// loop still applies every member of a kind, so the last would win if one ever
/// arrived. A member `Convert.ToInt32` cannot read leaves that field where it was
/// rather than inventing .NET's message text, which is the one place this row
/// departs from the pin; see [docs/found/Q568.md](../../../docs/found/Q568.md).
pub fn apply_outbound_result(request: &mut SendRequest, result: OutboundResult) {
    match result {
        OutboundResult::Failed(message) => request.sdata = message,
        OutboundResult::Members(members) => {
            for name in ["StringValue", "IntValue", "faultString", "faultCode"] {
                for (_, value) in members.iter().filter(|(key, _)| key.as_str() == name) {
                    match name {
                        "StringValue" | "faultString" => {
                            if let XmlValue::Text(text) = value {
                                request.sdata = text.clone();
                            }
                        }
                        _ => {
                            if let Some(number) = value.to_int32() {
                                request.idata = number;
                            }
                        }
                    }
                }
            }
        }
    }
    request.finished = true;
}

/// Write `<member>` elements sorted by name in ordinal key order.
fn push_members(out: &mut String, members: &[(&str, Written)]) {
    let mut ordered: Vec<(&str, Written)> = members.to_vec();
    ordered.sort_unstable_by(|left, right| left.0.cmp(right.0));
    for (name, value) in ordered {
        out.push_str("<member><name>");
        push_text(out, name);
        out.push_str("</name><value>");
        match value {
            Written::Text(text) => {
                out.push_str("<string>");
                push_text(out, &text);
                out.push_str("</string>");
            }
            Written::Number(number) => {
                out.push_str("<i4>");
                out.push_str(&number.to_string());
                out.push_str("</i4>");
            }
            Written::Bool(flag) => {
                out.push_str("<boolean>");
                out.push_str(if flag { "1" } else { "0" });
                out.push_str("</boolean>");
            }
            Written::Struct(members) => push_struct(out, &members),
        }
        out.push_str("</value></member>");
    }
}

/// Write one `<struct>`, sorted the same way, and the self-closing form the
/// pin's writer uses when it holds nothing.
fn push_struct(out: &mut String, members: &[(&'static str, Written)]) {
    if members.is_empty() {
        out.push_str("<struct />");
        return;
    }
    out.push_str("<struct>");
    push_members(out, members);
    out.push_str("</struct>");
}

/// The `methodResponse` body `BaseHttpServer.HandleXmlRpcRequests` (1406–1417)
/// writes for a reply whose `Value` is one struct: the declaration, the
/// `params/param/value` head, the members in ordinal key order, and the tail.
///
/// This is the shape `XmlRpcReply::body` writes for its `Fault` arm, and the
/// two are not the same reply. `XMLRPCModule` sets `response.Value` to a
/// `Hashtable` that happens to hold `faultCode` and `faultString`, so the pin's
/// serializer wraps it in `params` (Q568's `reply-unknown-channel.xml`);
/// `SetFault` sets the response's own fault, which the serializer writes under
/// a `<fault>` element instead. [`reply_fault`] is that second shape.
pub(crate) fn reply_struct(members: &[(&'static str, Written)]) -> String {
    let mut out = String::from(DECLARATION);
    out.push_str(REPLY_HEAD);
    out.push('>');
    push_struct(&mut out, members);
    out.push_str("</value>");
    out.push_str(REPLY_TAIL);
    out
}

/// The `<fault>` body `SetFault` produces, which the dispatch answers for a
/// method name it has no handler for (1399–1404, 1406–1417). The members are
/// `faultCode` and `faultString`, in ordinal key order.
///
/// Measured at Pin10 in `fixtures/money/currency.txt`, case `unknown-method`:
/// `<methodResponse><fault><value><struct><member><name>faultCode</name>...`,
/// 304 bytes, with no `params` element at all.
pub(crate) fn reply_fault(code: i32, text: &str) -> String {
    let mut out = String::from(DECLARATION);
    out.push_str("<methodResponse><fault><value>");
    push_struct(
        &mut out,
        &[
            ("faultCode", Written::Number(i64::from(code))),
            ("faultString", Written::Text(text.to_owned())),
        ],
    );
    out.push_str("</value></fault></methodResponse>");
    out
}

/// The text of one element. `XmlTextWriter` escapes `&`, `<` and `>` in content
/// and leaves both quotes alone — `fixtures/xmlrpc/reply-escaped.xml` records
/// `a&lt;b&gt;&amp;"c'd` — so [`xml::escape`], which writes all five, is not
/// used here. It also writes every character XML 1.0 content cannot carry as a
/// numeric reference, uppercase hex without padding: NUL and U+0001 through
/// U+0008, U+000B, U+000C and U+000E through U+001F, all twenty-nine.
/// `fixtures/xmlrpc/reply-control-text.xml`, `reply-nul-text.xml` and
/// `sent-control-text.xml` record the measurement in both directions, and
/// [`is_xml10_illegal`] is the arm it decided. CR, TAB and LF are written raw
/// because XML 1.0 allows them, and so are DEL and the C1 controls: the same
/// fixtures carry U+007F and U+0085 raw beside the references.
fn push_text(out: &mut String, text: &str) {
    for character in text.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            character if is_xml10_illegal(character) => {
                out.push_str(&format!("&#x{:X};", character as u32));
            }
            _ => out.push(character),
        }
    }
}

/// True for the twenty-nine characters XML 1.0 content cannot carry: NUL,
/// U+0001 through U+0008, U+000B, U+000C and U+000E through U+001F. TAB, LF
/// and CR are legal in XML 1.0 and stay raw, and so are DEL and the C1
/// controls — the pin's writer was measured doing exactly this in
/// `fixtures/xmlrpc/reply-control-text.xml`, which posts U+007F and U+0085
/// raw between referenced characters.
fn is_xml10_illegal(character: char) -> bool {
    let code = character as u32;
    code < 0x20 && code != 0x09 && code != 0x0A && code != 0x0D
}

/// Read the uuid head of `raw`: skip leading ASCII spaces, then either 32 hex
/// digits or 36 characters with hyphens at indexes 8, 13, 18 and 23 and hex
/// digits in the other 32 slots. The returned offset counts characters into
/// `raw` after the head, which is also the byte offset because every character
/// taken is ASCII.
///
/// Both parsers of `XMLRPCModule.cs` read the head this way, and the probe in
/// `fixtures/xmlrpc/literals.json` case `uuid-constructor-spellings` records
/// all nineteen spellings each of them answers. Braces, a `urn:uuid:` prefix, a
/// tab, a hyphen one slot early and a non-hex digit inside the head all fail;
/// a hyphenated head one character too short fails, because the head itself is
/// short.
fn uuid_head(raw: &str) -> Option<(Uuid, usize)> {
    let text = raw.trim_start_matches(' ');
    let chars: Vec<char> = text.chars().collect();
    let hyphenated = chars.get(8) == Some(&'-');
    let body_len = if hyphenated { 36 } else { 32 };
    if chars.len() < body_len {
        return None;
    }
    if hyphenated
        && (chars.get(13) != Some(&'-')
            || chars.get(18) != Some(&'-')
            || chars.get(23) != Some(&'-'))
    {
        return None;
    }
    let mut body = String::with_capacity(body_len);
    for (index, ch) in chars.iter().take(body_len).enumerate() {
        let hyphen_slot = hyphenated && matches!(index, 8 | 13 | 18 | 23);
        if !hyphen_slot && !ch.is_ascii_hexdigit() {
            return None;
        }
        body.push(*ch);
    }
    Some((Uuid::parse_str(&body).ok()?, body_len))
}

/// OpenMetaverse `UUID.TryParse` (`XMLRPCModule.cs` 708), the test that decides
/// whether the outbound channel is a `Channel` member or the method name. Only
/// ASCII spaces may follow the head: a tab, a brace and a non-space character
/// all fail, which is what separates it from the constructor below.
///
/// The same rule is `ferroan_services::dotnet::parse_uuid`, and this probe
/// confirms it on all nineteen spellings; that module is crate-private, so this
/// row keeps its own copy rather than widening another crate's API.
pub fn try_parse_uuid(raw: &str) -> Option<Uuid> {
    let text = raw.trim_start_matches(' ');
    let (value, used) = uuid_head(text)?;
    text[used..].chars().all(|ch| ch == ' ').then_some(value)
}

/// `new UUID(string)` (281-282 and 466), the constructor the reply path and the
/// handler use. **It is not `TryParse`, and it is looser**: it reads the head
/// and ignores everything after it, so a 33-character flat spelling and a
/// 38-character hyphenated one are both accepted, where `TryParse` answers
/// false for each. The probe records the difference; see the module note.
///
/// Text the constructor does not accept throws `FormatException` in the pin, so
/// a request whose `Channel` is not a UUID never reaches the `Invalid channel`
/// fault, and a reply with an unreadable key never reaches the not-found
/// warning.
pub fn construct_uuid(raw: &str) -> Result<Uuid, Throw> {
    construct_uuid_option(raw).ok_or(Throw::BadChannel)
}

/// The constructor's acceptance rule as an option: the uuid its head reads,
/// or `None` for text the constructor throws on. [`construct_uuid`] is the
/// channel path's form of the same rule, with the channel fault; this is the
/// form a caller that answers the pin's own text wants. The cast
/// `(UUID)(string)` at `RemoteAdminPlugin.cs` 2482 reaches this rule — the
/// constructor's, not `TryParse`'s — and `messages.json`'s three
/// trailing-junk cases record the faces at that call site: a canonical or a
/// flat head followed by a trailing non-space is accepted and the head read,
/// the tail ignored, and only the head's own shape refuses with the
/// `Invalid UUID` the plugin's catch writes as the reply's `error`.
pub fn construct_uuid_option(raw: &str) -> Option<Uuid> {
    uuid_head(raw).map(|(value, _)| value)
}

/// The same head, with no fault to answer: `None` is the text the constructor
/// and `UUID.Parse` both throw `FormatException` on.
///
/// `estate_console` (Q727) reads the console's `<uuid>` argument through
/// `UUID.Parse` (`EstateManagementCommands.cs` 101, 140), which is this
/// grammar — the tail after the fixed part is ignored, as
/// `ferroan-scene`'s `parse_uuid_ignoring_tail` measures — and has no XML-RPC
/// fault of its own, so [`Throw::BadChannel`] would name a request this row
/// never sees.
pub(crate) fn parse_uuid_head(raw: &str) -> Option<Uuid> {
    uuid_head(raw).map(|(value, _)| value)
}

#[derive(Clone, Debug, Default)]
struct ReplyState {
    processed: bool,
    /// Ferroan's own, and the one mark the pin has no field for because the pin
    /// has no cap: `handle_request` sets it when its wait loop expires and it
    /// has answered the caller the `Script timeout` fault, so no handler is
    /// waiting on this entry any more. `evict_given_up` reclaims those when
    /// [`PENDING_CAP`] is reached, unless a reply reached it too; nothing else reads it.
    given_up: bool,
    reply_string: String,
    reply_int: i32,
}

/// One queued inbound request. The cell is shared, because the pin's handler
/// holds an `RPCRequestInfo` reference that `RemoteDataReply` mutates and then
/// removes from the dictionary (297-303).
struct Queue {
    message: Uuid,
    local: u32,
    item: Uuid,
    channel: Uuid,
    string_value: String,
    int_value: i32,
    reply: Mutex<ReplyState>,
}

impl Queue {
    fn snapshot(&self) -> RpcRequest {
        let reply = self
            .reply
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        RpcRequest {
            message: self.message,
            local: self.local,
            item: self.item,
            channel: self.channel,
            string_value: self.string_value.clone(),
            int_value: self.int_value,
            processed: reply.processed,
            reply_string: reply.reply_string.clone(),
            reply_int: reply.reply_int,
        }
    }
}

struct State {
    /// `m_openChannels` (84), keyed by channel, kept in insertion order.
    channels: Vec<Channel>,
    /// `m_rpcPending` (92), the queue the script side drains.
    pending: Vec<Arc<Queue>>,
    /// `m_rpcPendingResponses` (93), the requests awaiting `llRemoteDataReply`.
    responses: Vec<Arc<Queue>>,
    /// `m_pendingSRDResponses` (85).
    outbound: Vec<SendRequest>,
}

/// Drop the retained requests no handler is waiting on and return how many went.
///
/// An entry is dropped only when `handle_request` marked it [`ReplyState::given_up`]
/// and no reply reached it: the mark is set where its wait loop expires, the
/// caller has its `-1 Script timeout` fault and the pin nulls its own reference
/// there (505) — but a reply can land between the loop's last processed test
/// and the mark, and then the entry is answered too; the pin keeps such an
/// entry, its channel scan re-matches a later reply. Every other retained entry
/// stays — a pump-taken request, a TB292 leftover — so this reclaims the dead half.
///
/// `retain` keeps the relative order of everything it does not drop, which is
/// what the pin's own enumeration order depends on: `GetNextCompletedRequest`
/// (346-356) takes the first unprocessed entry and `RemoteDataReply` (288-290)
/// scans for the last match on a channel.
///
/// Each cell's reply mutex is taken under the state lock, the order
/// `next_completed_request` and `remote_data_reply` already take them in, so no
/// lock cycle exists.
fn evict_given_up(state: &mut State) -> usize {
    fn reclaimable(cell: &Queue) -> bool {
        let reply = cell.reply.lock().unwrap_or_else(|p| p.into_inner());
        // given_up alone is not enough: a reply that lands after the wait
        // loop's last test leaves the entry processed too, and the pin keeps it.
        reply.given_up && !reply.processed
    }
    let before = state.pending.len() + state.responses.len();
    state.pending.retain(|cell| !reclaimable(cell));
    state.responses.retain(|cell| !reclaimable(cell));
    before - (state.pending.len() + state.responses.len())
}

/// The region's XML-RPC remote-data module: `XMLRPCModule` (77-516).
pub struct XmlRpcModule {
    port: i32,
    state: Mutex<State>,
    /// The P4.32 outbound client, whose filter is the pin's `OutboundUrlFilter`
    /// (98, 124).
    filter: Mutex<ScriptHttp>,
}

impl XmlRpcModule {
    /// `Initialise` (102-125). `ScriptHttp::new` can refuse an oversized filter
    /// list, which the pin's filter constructor does not.
    ///
    /// [`Bound::Outbound`] here is that P4.32 bound, already reported by
    /// `script_http` as `script-http.filter-entries`; it is not `xmlrpc.outbound`,
    /// which is the cap on queued `llSendRemoteData` requests.
    pub fn new(config: XmlRpcConfig, dns: &Dns) -> Result<Self, Bound> {
        let filter = ScriptHttp::new(config.outbound, dns).map_err(|_| Bound::Outbound)?;
        Ok(Self {
            port: config.port,
            state: Mutex::new(State {
                channels: Vec::new(),
                pending: Vec::new(),
                responses: Vec::new(),
                outbound: Vec::new(),
            }),
            filter: Mutex::new(filter),
        })
    }

    /// `IsEnabled` (189-192): `m_remoteDataPort > 0`. A disabled module
    /// registers no handler (127-140) and no `IXMLRPC` (142-153).
    pub fn enabled(&self) -> bool {
        self.port > 0
    }

    /// `Port` (87-90).
    pub fn port(&self) -> i32 {
        self.port
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `OpenXMLRPCChannel` (212-245). A second open for the same item returns
    /// the first channel; a zero proposal draws a random one and a proposal is
    /// kept as it is.
    ///
    /// The proposal branch (236) is dead in the reference: the pin has exactly
    /// two call sites for the method and both pass `UUID.Zero` from a
    /// `llOpenRemoteDataChannel()` that takes no argument — `LSL_Api.cs` 8812
    /// and 8817, `LSL_Stub.cs` 1481, `LSLSystemAPI.cs` 15484 and 15495 — so a
    /// script cannot propose a key and `Dictionary.Add` at 240, which throws on
    /// a key already held, cannot fire but on a UUID v4 collision. `State`
    /// keeps the channels in a `Vec` and so does not enforce that uniqueness;
    /// a binding that ever exposed the key to a script would have to reproduce
    /// the throw. Measured and recorded in
    /// [docs/found/Q568.md](../../../docs/found/Q568.md).
    pub fn open_channel(&self, local: u32, item: Uuid, proposed: Uuid) -> Result<Uuid, Bound> {
        let mut state = self.state();
        if let Some(existing) = state.channels.iter().find(|info| info.item == item) {
            return Ok(existing.channel);
        }
        if state.channels.len() >= CHANNEL_CAP {
            refuse(
                ferroan_diag::XMLRPC_CHANNELS,
                Kind::Hard,
                CHANNEL_CAP as u64,
                (state.channels.len() + 1) as u64,
                ROUTE,
            );
            return Err(Bound::Channels);
        }
        let channel = if proposed.is_nil() {
            Uuid::new_v4()
        } else {
            proposed
        };
        state.channels.push(Channel {
            local,
            item,
            channel,
        });
        Ok(channel)
    }

    /// `CloseXMLRPCChannel` (317-321).
    pub fn close_channel(&self, channel: Uuid) {
        self.state().channels.retain(|info| info.channel != channel);
    }

    /// `DeleteChannels` (249-270), the pin's defect and all: it collects the
    /// *item* id and removes that id from a map keyed by *channel* id, so it
    /// removes an entry only when an item id is also a channel key. Returns how
    /// many it removed, which the pin never reports.
    pub fn delete_channels(&self, item: Uuid) -> usize {
        let mut state = self.state();
        let before = state.channels.len();
        state.channels.retain(|info| info.channel != item);
        before - state.channels.len()
    }

    /// `hasRequests` (324-333).
    pub fn has_requests(&self) -> bool {
        !self.state().pending.is_empty()
    }

    /// `GetNextCompletedRequest` (340-363). The request moves to
    /// `m_rpcPendingResponses` here, under the lock, so no other pump takes it
    /// as well.
    pub fn next_completed_request(&self) -> Option<RpcRequest> {
        let mut state = self.state();
        let index = state.pending.iter().position(|cell| {
            !cell
                .reply
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .processed
        })?;
        let taken = state.pending.remove(index);
        state.responses.push(Arc::clone(&taken));
        Some(taken.snapshot())
    }

    /// `RemoveCompletedRequest` (365-380).
    pub fn remove_completed_request(&self, id: Uuid) -> RemoveOutcome {
        let mut state = self.state();
        if let Some(index) = state.pending.iter().position(|cell| cell.message == id) {
            let taken = state.pending.remove(index);
            state.responses.push(taken);
            return RemoveOutcome::Moved;
        }
        if state.responses.iter().any(|cell| cell.message == id) {
            RemoveOutcome::AlreadyAwaiting
        } else {
            tracing::error!(target: "xmlrpc", "{REMOVE_COMPLETED_WARNING}");
            RemoveOutcome::Unknown
        }
    }

    /// `RemoteDataReply` (279-308). A zero message id scans for the channel and
    /// takes the **last** match, as the loop at 288-290 does; any other message
    /// id is looked up directly. The scan branch then removes `message_key`,
    /// which is the zero key, so the matched entry stays behind marked
    /// processed.
    pub fn remote_data_reply(
        &self,
        channel: &str,
        message_id: &str,
        sdata: &str,
        idata: i32,
    ) -> Result<ReplyMatch, ReplyError> {
        for text in [channel, message_id, sdata] {
            bound(
                text.len(),
                VALUE_BYTE_CAP,
                ferroan_diag::XMLRPC_VALUE_BYTES,
                Bound::Value,
            )?;
        }
        // `new UUID(message_id)` then `new UUID(channel)` (281-282), in that
        // order: both are constructors, so text either one does not accept
        // throws and the warning at 306 is never reached.
        let message_key = construct_uuid(message_id).map_err(|_| ReplyError::BadKey)?;
        let channel_key = construct_uuid(channel).map_err(|_| ReplyError::BadKey)?;
        let mut state = self.state();
        let index = if !message_key.is_nil() {
            state
                .responses
                .iter()
                .position(|cell| cell.message == message_key)
        } else {
            state
                .responses
                .iter()
                .rposition(|cell| cell.channel == channel_key)
        };
        let Some(index) = index else {
            drop(state);
            tracing::warn!(target: "xmlrpc", "{NOT_FOUND_WARNING}");
            return Ok(ReplyMatch::NotFound);
        };
        let cell = Arc::clone(&state.responses[index]);
        let by_message_id = !message_key.is_nil();
        if !by_message_id {
            // The pin removes `message_key` here, which is the zero key, so the
            // matched entry stays in `m_rpcPendingResponses`.
            drop(state);
        } else {
            state.responses.remove(index);
        }
        {
            let mut reply = cell
                .reply
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            reply.processed = true;
            reply.reply_string = sdata.to_owned();
            reply.reply_int = idata;
        }
        Ok(ReplyMatch::Matched)
    }

    /// `XmlRpcRemoteData` (456-515) with the wait loop at 485-489.
    ///
    /// `wait` is one poll of that loop: the pin sleeps `REMOTE_REPLY_POLL_MS`
    /// and then re-reads the request's processed flag, and stops once
    /// `REMOTE_REPLY_TIMEOUT_MS` has passed in total. A production caller
    /// blocks there on the listener thread that serves the port; a test drives a
    /// reply from inside `wait`.
    pub fn handle_request(
        &self,
        call: &XmlRpcCall,
        wait: &mut dyn FnMut(i64),
    ) -> Result<XmlRpcOutcome, Bound> {
        // `(Hashtable) request.Params[0]` (460): no parameter, or one that is
        // not a struct, throws there before any key is read.
        if call.param.is_none() {
            return Ok(XmlRpcOutcome::Threw(Throw::NoParamStruct));
        }
        // `GoodXML` (461-464): all three keys, or the empty response. An empty
        // struct fails the same check, so it needs no branch of its own.
        if !call.contains("Channel") || !call.contains("IntValue") || !call.contains("StringValue")
        {
            return Ok(XmlRpcOutcome::Reply(XmlRpcReply::Empty));
        }
        // `(string) requestData["Channel"]` (466) then `new UUID(...)` on it.
        // A member that is not text throws the cast; text the constructor does
        // not accept throws `FormatException`.
        let Some(channel_text) = call.get("Channel").and_then(XmlValue::as_text) else {
            return Ok(XmlRpcOutcome::Threw(Throw::UnreadableMember));
        };
        let channel = match construct_uuid(channel_text) {
            Ok(channel) => channel,
            Err(throw) => return Ok(XmlRpcOutcome::Threw(throw)),
        };
        let info = self
            .state()
            .channels
            .iter()
            .find(|info| info.channel == channel)
            .copied();
        // `m_openChannels.TryGetValue` (468) gates both member reads, so the
        // `-1 Invalid channel` fault at 510 is the `else` branch and neither 470's
        // `Convert.ToInt32(requestData["IntValue"])` nor 471's
        // `(string) requestData["StringValue"]` is reached on an unknown channel: a
        // post that is both unknown-channel and malformed answers the fault and
        // never throws. The wait loop at 485 is after both.
        let Some(info) = info else {
            return Ok(XmlRpcOutcome::Reply(XmlRpcReply::Fault {
                code: FAULT_CODE,
                text: FAULT_INVALID_CHANNEL,
            }));
        };
        // `Convert.ToInt32(requestData["IntValue"])` (470) then
        // `(string) requestData["StringValue"]` (471), in that order: the first
        // throw the pin reaches is the one that surfaces.
        let Some(int_value) = call.get("IntValue").and_then(XmlValue::to_int32) else {
            return Ok(XmlRpcOutcome::Threw(Throw::UnreadableMember));
        };
        let Some(string_value) = call.get("StringValue").and_then(XmlValue::as_text) else {
            return Ok(XmlRpcOutcome::Threw(Throw::UnreadableMember));
        };
        let string_value = string_value.to_owned();

        let cell = {
            let mut state = self.state();
            // Both dictionaries are counted, because a request the script side
            // has taken is retained until a reply matched by message id removes
            // it and nothing else does (TB292). `has_requests` answers for
            // `m_rpcPending` alone, as the pin's does, so it can be false while
            // this refuses; the refusal is what reports it.
            let retained = state.pending.len() + state.responses.len();
            if retained >= PENDING_CAP {
                // Reclaim before refusing. A post that arrives while no script
                // engine pumps is itself a retained entry, and every one of them
                // ends at the `Script timeout` fault, so a cap with no eviction
                // pass is a permanent one: the module would refuse every later
                // post for the life of the process. Each reclaimed entry is a
                // `drop` on this same limit id, counted one per entry so the
                // readout says how much was reclaimed rather than only that the
                // cap was reached.
                let reclaimed = evict_given_up(&mut state);
                for _ in 0..reclaimed {
                    drop_bound(
                        ferroan_diag::XMLRPC_PENDING,
                        Kind::Hard,
                        PENDING_CAP as u64,
                        (PENDING_CAP + 1) as u64,
                        ROUTE,
                    );
                }
                let retained = state.pending.len() + state.responses.len();
                if retained >= PENDING_CAP {
                    refuse(
                        ferroan_diag::XMLRPC_PENDING,
                        Kind::Hard,
                        PENDING_CAP as u64,
                        (retained + 1) as u64,
                        ROUTE,
                    );
                    return Err(Bound::Pending);
                }
            }
            let cell = Arc::new(Queue {
                message: Uuid::new_v4(),
                local: info.local,
                item: info.item,
                channel,
                string_value: string_value.clone(),
                int_value,
                reply: Mutex::new(ReplyState::default()),
            });
            state.pending.push(Arc::clone(&cell));
            cell
        };

        // 485-489: test the flag, sleep, count, and stop at the timeout.
        let mut waited = 0_i64;
        while !processed(&cell) && waited < REMOTE_REPLY_TIMEOUT_MS {
            wait(REMOTE_REPLY_POLL_MS);
            waited += REMOTE_REPLY_POLL_MS;
        }
        if processed(&cell) {
            let reply = cell
                .reply
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            return Ok(XmlRpcOutcome::Reply(XmlRpcReply::Answered {
                string_value: reply.reply_string.clone(),
                int_value: reply.reply_int,
            }));
        }
        // 502-507: the pin answers the fault, nulls its own reference and leaves
        // the entry in `m_rpcPending`, which is the first of TB292's two paths.
        // Ferroan
        // does the same and marks the entry, because the caller now has its fault
        // and no handler is waiting on it; [`evict_given_up`] is what reclaims a
        // marked entry when [`PENDING_CAP`] is reached, so the mark is what keeps
        // that cap recoverable. It is set before the return rather than left to
        // the next post: a post that reaches the cap check first simply refuses,
        // and the one after it reclaims.
        {
            let mut reply = cell
                .reply
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            reply.given_up = true;
        }
        Ok(XmlRpcOutcome::Reply(XmlRpcReply::Fault {
            code: FAULT_CODE,
            text: FAULT_SCRIPT_TIMEOUT,
        }))
    }

    /// `SendRemoteData` (383-400) with `SendRemoteDataRequest` (633-817).
    ///
    /// A destination the filter refuses answers `UUID.Zero` and nothing is sent
    /// (385-389), whatever its scheme: `Uri.TryCreate` accepts ftp and the
    /// rest, and `CheckAllowed` resolves the host and judges the port for all
    /// of them, so `ftp://127.0.0.1/x` is refused like an http one. A
    /// destination `Uri.TryCreate` cannot read is not filtered at all, because
    /// the pin's `&&` short-circuits and the request is sent.
    /// `send` is the transport and it answers **inline**. This calls it, applies
    /// what it returns exactly the way `SendRequest` (749-788) applies it, and
    /// `apply_outbound_result` then marks the entry finished — so a closure that
    /// queues and returns an empty result leaves a finished entry carrying the
    /// caller's own `sdata` and `idata`, which `next_completed_send` would hand
    /// to the script as a reply it never received. The pin does not have this
    /// shape: `SendRemoteDataRequest.Process` (688-692) clears `_finished` and
    /// hands `SendRequest` to a WorkManager thread (691), and the entry stays
    /// unfinished until that thread writes the reply. A transport that cannot
    /// answer inline therefore needs an API this module does not have — the
    /// stored-entry accessor that would have let a caller correct one was removed
    /// for having no caller and no test — and the row that mounts a transport has
    /// to block in `send` or widen it. Nothing binds a socket today, so no caller
    /// is affected; see [docs/found/Q568.md](../../../docs/found/Q568.md).
    #[allow(clippy::too_many_arguments)]
    pub fn send_remote_data(
        &self,
        local: u32,
        item: Uuid,
        channel: &str,
        dest: &str,
        idata: i32,
        sdata: &str,
        dns: &Dns,
        send: &mut dyn FnMut(OutboundCall) -> OutboundResult,
    ) -> Result<Uuid, Bound> {
        for text in [channel, dest, sdata] {
            bound(
                text.len(),
                VALUE_BYTE_CAP,
                ferroan_diag::XMLRPC_VALUE_BYTES,
                Bound::Value,
            )?;
        }
        {
            // `Uri.TryCreate(dest, UriKind.Absolute)` (385) and `CheckAllowed`
            // (OutboundUrlFilter.cs 432-463): every scheme is gated, so
            // `ftp://127.0.0.1/x` is refused like an http one and answers
            // `UUID.Zero`. `None` is the text the pin does not filter at this
            // gate, and `Some(true)` is the lookup failure its catch allows.
            let mut filter = self
                .filter
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if filter.check_allowed_absolute(dest, dns) == Some(false) {
                tracing::warn!(
                    target: "xmlrpc",
                    "[XML RPC MODULE]: llSendRemoteData to {dest} from item {item} disallowed by filter"
                );
                return Ok(Uuid::nil());
            }
        }
        let call = outbound_call(channel, dest, idata, sdata);
        let id = Uuid::new_v4();
        let request = SendRequest {
            id,
            local,
            item,
            channel: channel.to_owned(),
            dest: dest.to_owned(),
            idata,
            sdata: sdata.to_owned(),
            finished: false,
        };
        {
            let mut state = self.state();
            if state.outbound.len() >= OUTBOUND_CAP {
                refuse(
                    ferroan_diag::XMLRPC_OUTBOUND,
                    Kind::Hard,
                    OUTBOUND_CAP as u64,
                    (state.outbound.len() + 1) as u64,
                    ROUTE,
                );
                return Err(Bound::Outbound);
            }
            state.outbound.push(request);
        }
        // The pin adds the request to `m_pendingSRDResponses` before it queues
        // `Process` (397-398), so the entry is already there when the transport
        // runs and the reply is applied to that entry rather than to a second
        // copy. A transport that cancels or removes its own request leaves the
        // entry gone, which the `if let` absorbs.
        let result = send(call);
        let mut state = self.state();
        if let Some(kept) = state.outbound.iter_mut().find(|kept| kept.id == id) {
            apply_outbound_result(kept, result);
        }
        Ok(id)
    }

    /// `GetNextCompletedSRDRequest` (402-425). Taken here, under the lock, so
    /// only one script engine pump delivers it.
    pub fn next_completed_send(&self) -> Option<SendRequest> {
        let mut state = self.state();
        let index = state.outbound.iter().position(|request| request.finished)?;
        Some(state.outbound.remove(index))
    }

    /// `RemoveCompletedSRDRequest` (427-437). The pin logs nothing when the id
    /// is not there.
    pub fn remove_completed_send(&self, id: Uuid) {
        self.state().outbound.retain(|request| request.id != id);
    }

    /// `CancelSRDRequests` (439-452). The pin removes from the dictionary inside
    /// a `foreach` over its `Values`; removing every match at once is the same
    /// set of removals without mutating the collection being enumerated.
    pub fn cancel_sends(&self, item: Uuid) -> usize {
        let mut state = self.state();
        let before = state.outbound.len();
        state.outbound.retain(|request| request.item != item);
        before - state.outbound.len()
    }
}

fn processed(cell: &Queue) -> bool {
    cell.reply
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .processed
}

impl From<Bound> for XmlRpcError {
    fn from(bound: Bound) -> Self {
        XmlRpcError::Bound(bound)
    }
}

impl From<Bound> for ReplyError {
    fn from(bound: Bound) -> Self {
        ReplyError::Bound(bound)
    }
}

fn bound(len: usize, cap: usize, id: &'static str, bound: Bound) -> Result<(), Bound> {
    if len <= cap {
        return Ok(());
    }
    refuse(id, Kind::Hard, cap as u64, len as u64, ROUTE);
    Err(bound)
}

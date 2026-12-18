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
//   Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs (659-693 the
//     content-type switch, 1426-1494 HandleJsonRpcRequests)
//   Source/OpenSim.Framework.Servers.HttpServer/JsonRpcResponse.cs (30-133)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The envelope order, the error codes and the messages are those the capture in
// fixtures/profiles/service.json records. Ferroan changes: Copyright (c) 2026
// Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The JSON-RPC wire layer: the `POST /` route, the reply envelope and the
//! dispatch to a registered method.
//!
//! `BaseHttpServer` compares the raw `Content-Type` header against
//! `application/json-rpc` exactly, so a charset suffix and `application/json`
//! are both a 404 with the pin's default content type and an empty body. A
//! request that reaches `HandleJsonRpcRequests` is parsed; a LitJson
//! `JsonException` is caught and answered `-32604` with no `id`, while a value
//! that is not a map, a number only `ulong` holds and an empty body fail the way
//! the pin's uncaught exceptions do and answer 500 with no body.
//!
//! The reply is `JsonRpcResponse.Serialize`: `id` before `jsonrpc`, then
//! `result` and `error`, and `error` only when the code is not 0. The dispatch
//! is asynchronous because the `ControlPlaneAccess` trust check a registered
//! method makes resolves host names (P1.11e); a handler that answers `false`
//! without setting a code of its own is answered `-32604`, and the throw a
//! handler's C# counterpart lets escape becomes [`handler_error`]'s `-32604`
//! with the server's own text (BaseHttpServer.cs 1471-1477). An unregistered method
//! answers `-32600` `No handler defined for` exactly as the capture's unknown,
//! blank and missing-method steps record.
//!
//! Ferroan bounds the request body and its nesting, which the pin does not: a
//! body past [`MAX_RPC_BODY_BYTES`] or nesting past [`MAX_RPC_DEPTH`] is refused
//! through `ferroan-diag` and answered 500, where the pin would read the body or
//! recurse until the stack overflows.

use std::collections::HashMap;
use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::sync::Arc;

use ferroan_diag::{self, Kind, PROFILES_RPC_BYTES, PROFILES_RPC_DEPTH};

use super::parse::{JsonError, deserialize_json};
use super::value::{Osd, serialize_json_string};

/// The content type `BaseHttpServer` matches exactly.
const JSON_RPC_CONTENT_TYPE: &str = "application/json-rpc";

/// The content type the pin leaves every reply at, recorded for each step.
const REPLY_CONTENT_TYPE: &str = "text/html; charset=UTF-8";

/// `ErrorCode.InternalError`. Tranquillity numbers it `-32604`, not the
/// `-32603` the JSON-RPC spec reserves, and the capture records `-32604`.
pub const ERROR_INTERNAL: i32 = -32604;

/// `ErrorCode.InvalidRequest`.
pub const ERROR_INVALID_REQUEST: i32 = -32600;

/// `ErrorCode.ParseError` (`JsonRpcResponse.cs` 35).
pub const ERROR_PARSE_ERROR: i32 = -32700;

/// `ErrorCode.MethodNotFound` (`JsonRpcResponse.cs` 37), which
/// `ControlPlaneAccess.MethodNotFound` answers a refused JSON-RPC caller.
pub const ERROR_METHOD_NOT_FOUND: i32 = -32601;

/// The bytes one request body may carry. Ferroan bound; the pin reads the stream
/// with no cap. `deserialize_json` refuses a body past this cap itself, before
/// it reserves from the body; the check in `handle_json_rpc` is the path that
/// reports the refusal through `profiles.rpc-bytes`.
pub const MAX_RPC_BODY_BYTES: usize = 1024 * 1024;

/// The nesting one request body may reach. Ferroan bound; the pin's reader has
/// no depth cap and recurses until the stack overflows.
pub const MAX_RPC_DEPTH: usize = 128;

/// One wire-layer reply: the status, the content type and the body bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WireReply {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

impl WireReply {
    fn ok(body: String) -> Self {
        Self {
            status: 200,
            content_type: REPLY_CONTENT_TYPE,
            body: body.into_bytes(),
        }
    }

    /// The layer's failure answer: the status with no body. `pub(crate)` for
    /// the connector route, which answers the 500 for a body it could not
    /// read at all — a transport error or an aborted client — without the
    /// limit report [`refuse_oversize_body`] makes, because that bound was
    /// never crossed.
    pub(crate) fn empty(status: u16) -> Self {
        Self {
            status,
            content_type: REPLY_CONTENT_TYPE,
            body: Vec::new(),
        }
    }
}

/// `JsonRpcResponse`: the reply envelope under construction. `id` and `jsonrpc`
/// are written to the reply map in `HandleJsonRpcRequests`, `result` and `error`
/// in `Serialize`, so the serialized order is id, jsonrpc, result, error.
#[derive(Debug, Default)]
pub struct JsonRpcResponse {
    pub id: Option<String>,
    pub jsonrpc: Option<String>,
    pub result: Option<Osd>,
    pub error_code: i32,
    pub error_message: Option<String>,
}

impl JsonRpcResponse {
    fn new() -> Self {
        Self::default()
    }

    /// `Serialize`: `result` when set, `error` when the code is not 0, then
    /// `SerializeJsonString` of the reply map.
    fn serialize(&self) -> String {
        let mut reply = Osd::map();
        if let Some(id) = &self.id {
            reply.insert("id", Osd::String(id.clone()));
        }
        if let Some(jsonrpc) = &self.jsonrpc {
            reply.insert("jsonrpc", Osd::String(jsonrpc.clone()));
        }
        if let Some(result) = &self.result {
            reply.insert("result", result.clone());
        }
        if self.error_code != 0 {
            let mut error = Osd::map();
            error.insert("code", Osd::Integer(i64::from(self.error_code)));
            if let Some(message) = &self.error_message {
                error.insert("message", Osd::String(message.clone()));
            }
            reply.insert("error", error);
        }
        serialize_json_string(&reply)
    }
}

/// A registered method. It answers `false` for an unspecified error, which the
/// wire layer turns into `-32604` when the handler set no code of its own.
///
/// The answer is a boxed future because P1.11e's handlers make the
/// `ControlPlaneAccess` trust check, which resolves trusted host names and so
/// must await (`ferroan_http::control_plane`'s `allows`); the future borrows the
/// request and the reply for the call. A handler with nothing to await answers
/// `Box::pin(std::future::ready(...))`, as the dispatch tests do.
pub type JsonRpcHandler = Arc<
    dyn for<'a> Fn(
            &'a Osd,
            &'a mut JsonRpcResponse,
        ) -> Pin<Box<dyn Future<Output = bool> + Send + 'a>>
        + Send
        + Sync,
>;

/// `BaseHttpServer.cs` 1471-1477's catch around the handler call: a throw the
/// handler's C# counterpart lets escape is answered `-32604` with the server's
/// own text naming the method and the exception's message. The eighteen handlers
/// call this where the pin's code throws — a `(OSDMap)` cast of a `params` that
/// is not a map, or `new UUID(string)` of a text that is not one — and where a
/// store failure carries the message Ferroan can report instead of the driver's
/// own text.
pub fn handler_error(response: &mut JsonRpcResponse, method: &str, message: &str) -> bool {
    response.error_code = ERROR_INTERNAL;
    response.error_message = Some(format!(
        "[BASE HTTP SERVER]: Json-Rpc Handler Error method {method} - {message}"
    ));
    false
}

/// The method names the connector registers: P1.11e's
/// `JsonRpcProfileHandlers::into_registry` fills it with the eighteen names, and
/// a section that is not enabled leaves it empty.
#[derive(Default)]
pub struct JsonRpcRegistry {
    handlers: HashMap<String, JsonRpcHandler>,
}

impl JsonRpcRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: impl Into<String>, handler: JsonRpcHandler) {
        self.handlers.insert(name.into(), handler);
    }

    fn get(&self, name: &str) -> Option<&JsonRpcHandler> {
        self.handlers.get(name)
    }
}

/// The refusal a body gets for passing [`MAX_RPC_BODY_BYTES`]: the 500 with the
/// pin's default content type and an empty body, reported through
/// `profiles.rpc-bytes`. The dispatch calls it with the body's own length; the
/// HTTP route calls it with the first size past the cap when its read stops at
/// the cap and the length is unknown, as the friends route reports its query
/// cap (`crates/ferroan-services/src/friends/http.rs`).
pub fn refuse_oversize_body(observed: u64) -> WireReply {
    ferroan_diag::refuse(
        PROFILES_RPC_BYTES,
        Kind::Hard,
        MAX_RPC_BODY_BYTES as u64,
        observed,
        "profiles",
    );
    WireReply::empty(500)
}

/// `BaseHttpServer`'s `POST /` for one request: the content-type switch and, for
/// the JSON-RPC type, `HandleJsonRpcRequests`.
///
/// `remote` is the caller's address and `shard` whether `X-SecondLife-Shard` was
/// sent; both are placed on the request map for the handler, as 1459-1460 do.
pub async fn handle_post_root(
    content_type: &str,
    body: &[u8],
    remote: IpAddr,
    shard: bool,
    registry: &JsonRpcRegistry,
) -> WireReply {
    // The raw header is compared exactly: a charset suffix and `application/json`
    // are different requests to the pin, and both are a 404.
    if content_type != JSON_RPC_CONTENT_TYPE {
        return WireReply::empty(404);
    }
    handle_json_rpc(body, remote, shard, registry).await
}

/// `HandleJsonRpcRequests`, over a body already known to be the JSON-RPC type.
async fn handle_json_rpc(
    body: &[u8],
    remote: IpAddr,
    shard: bool,
    registry: &JsonRpcRegistry,
) -> WireReply {
    if body.len() > MAX_RPC_BODY_BYTES {
        return refuse_oversize_body(body.len() as u64);
    }

    let mut response = JsonRpcResponse::new();
    let mut request = match deserialize_json(body, MAX_RPC_DEPTH) {
        Ok(value @ Osd::Map(_)) => value,
        // The `(OSDMap)` cast on a value that is not a map throws an
        // InvalidCastException the wire layer does not catch: 500, no body.
        Ok(_) => return WireReply::empty(500),
        Err(JsonError::Invalid(message)) => {
            response.error_code = ERROR_INTERNAL;
            response.error_message = Some(message);
            return WireReply::ok(response.serialize());
        }
        // An empty body reads as no value, a number only `ulong` holds fails the
        // `(long)` cast in the reader, and an over-cap body is refused by the
        // check above before the parse runs, so `TooLarge` — the bound inside
        // `deserialize_json` itself, for callers that did not check first —
        // cannot reach this arm. None is caught: 500, no body.
        Err(JsonError::NoValue | JsonError::Overflow | JsonError::TooLarge) => {
            return WireReply::empty(500);
        }
        Err(JsonError::Depth) => {
            ferroan_diag::refuse(
                PROFILES_RPC_DEPTH,
                Kind::Hard,
                MAX_RPC_DEPTH as u64,
                (MAX_RPC_DEPTH + 1) as u64,
                "profiles",
            );
            return WireReply::empty(500);
        }
    };

    // The `id` is copied before the version is tested, so a reply opens with it;
    // an absent `id` leaves the key out and a null one becomes the empty string
    // the writer drops.
    if request.contains_key("id") {
        response.id = Some(request.get("id").as_string());
    }

    if request.contains_key("jsonrpc") && request.get("jsonrpc").as_string() == "2.0" {
        response.jsonrpc = Some("2.0".to_string());
        let method = request.get("method").as_string();
        match registry.get(&method) {
            Some(handler) => {
                request.insert("__opensim_remote_address", Osd::String(remote.to_string()));
                request.insert("__opensim_llhttprequest", Osd::Boolean(shard));
                if !handler(&request, &mut response).await && response.error_code == 0 {
                    response.error_code = ERROR_INTERNAL;
                }
            }
            // No handler for the name the request carried, which is how a missing
            // and a blank method both answer: the indexer yields null for a
            // missing key and that formats as the empty string, and the capture's
            // two steps record the same -32600 for each. The pin tests its handler
            // table by key and adds no rule of its own about what a name may look
            // like, so this lookup adds none either. Until this arm dropped a
            // blank-name guard, which no capture step or registered name could
            // reach; a handler registered under a blank key would now be dispatched
            // to, and nothing the connector registers is one.
            _ => {
                response.error_code = ERROR_INVALID_REQUEST;
                response.error_message = Some(format!("No handler defined for {method}"));
            }
        }
    } else {
        response.error_code = ERROR_INVALID_REQUEST;
        response.error_message = Some(
            "Must be valid json-rpc 2.0 see: http://www.jsonrpc.org/specification".to_string(),
        );
    }

    WireReply::ok(response.serialize())
}

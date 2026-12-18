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
//   Source/OpenSim.Framework.Servers.HttpServer/BaseHttpServer.cs (661-666,
//     1426-1494)
//   Source/OpenSim.Framework.Servers.HttpServer/JsonRpcResponse.cs (30-133)
//   Source/OpenSim.Framework/UserProfiles.cs (33-124)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// The LLSD-JSON reader and writer are OpenMetaverse.StructuredData, read through
// tools/profiles-oracle at that revision. Ferroan changes: Copyright (c) 2026
// Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The JSON-RPC wire layer for profiles (P1.11d): the `POST /` route, the reply
//! envelope, the LLSD-JSON reader and writer, and the member forms of the six
//! model classes.
//!
//! This is the machinery P1.11e's eighteen handlers run on; the handlers
//! ([`crate::profiles::handlers`]), the `ControlPlaneAccess` authorization
//! eleven of them run first, and the full 61-step service replay
//! (`crates/ferroan-services/tests/profiles_service.rs`) are that row. What is
//! here is proved against the capture in
//! [`fixtures/profiles/service.json`](../../../../../fixtures/profiles/service.json)
//! for the envelope, and against
//! [`fixtures/profiles/members.json`](../../../../../fixtures/profiles/members.json)
//! for the member forms, both recorded by
//! [`tools/profiles-oracle`](../../../../../tools/profiles-oracle/README.md) at
//! Tranquillity `7dbaf74dd6d4c520d31875b7e37a31fade29323a`.

mod members;
mod parse;
mod rpc;
mod value;

pub use members::{OsdMembers, deserialize_members};
pub use parse::{JsonError, deserialize_json};
pub use rpc::{
    ERROR_INTERNAL, ERROR_INVALID_REQUEST, ERROR_METHOD_NOT_FOUND, ERROR_PARSE_ERROR,
    JsonRpcHandler, JsonRpcRegistry, JsonRpcResponse, MAX_RPC_BODY_BYTES, MAX_RPC_DEPTH, WireReply,
    handle_post_root, handler_error, refuse_oversize_body,
};
pub use value::{Osd, serialize_json_string};

#[cfg(test)]
mod tests;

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
//   Source/OpenSim.Server.Handlers/Friends/FriendsServerPostHandler.cs
//   Source/OpenSim.Server.Handlers/Friends/FriendServerConnector.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `POST /friends`, mounted by `FriendsServiceConnector`.
//!
//! Gets answer `BuildXmlResponse`, with one `friend<i>` element per row and a
//! `result` of `null` when there are none. The five methods and the two failure
//! documents answer `DocToBytes`. A request that carries `X-SecondLife-Shard`
//! is 403 `text/plain` with an empty body unless the section allows script
//! requests, because `ServiceAuth.Create` adds `DisallowLlHttpRequest` unless
//! `AllowllHTTPRequestIn` is true.

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use ferroan_http::{Field, FieldMap, MAX_QUERY_BYTES, build_xml_response, parse_query_string};
use uuid::Uuid;

use super::model::FriendInfo;
use super::service::FriendsService;

/// `Util.DocToBytes` of `SuccessResult`: a `Result` element and nothing else.
pub const SUCCESS_XML: &[u8] =
    b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <Result>Success</Result>\n</ServerResponse>";

/// `Util.DocToBytes` of `FailureResult()`: a `Result` element and an empty
/// `Message` element.
pub const FAILURE_XML: &[u8] = b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <Result>Failure</Result>\n  <Message>\n  </Message>\n</ServerResponse>";

#[derive(Clone)]
pub struct FriendsHttp {
    service: Arc<FriendsService>,
    reject_shard_header: bool,
}

impl FriendsHttp {
    pub fn new(service: FriendsService, reject_shard_header: bool) -> Self {
        Self {
            service: Arc::new(service),
            reject_shard_header,
        }
    }

    pub fn service(&self) -> &FriendsService {
        &self.service
    }

    pub fn pool_occupancy(&self) -> (u32, u32) {
        self.service.store().pool_occupancy()
    }

    /// A handle that closes the service's pool after the service has moved
    /// into its router.
    pub fn closer(&self) -> ferroan_db::PoolCloser {
        self.service.store().closer()
    }

    pub fn into_router(self) -> Router {
        Router::new()
            .route("/friends", post(post_friends))
            .with_state(self)
    }
}

async fn post_friends(State(http): State<FriendsHttp>, headers: HeaderMap, body: Body) -> Response {
    if http.reject_shard_header && headers.contains_key("X-SecondLife-Shard") {
        return (
            StatusCode::FORBIDDEN,
            [(header::CONTENT_TYPE, "text/plain")],
            Vec::<u8>::new(),
        )
            .into_response();
    }
    let Ok(bytes) = axum::body::to_bytes(body, MAX_QUERY_BYTES).await else {
        ferroan_diag::refuse(
            ferroan_diag::HTTP_QUERY_BYTES,
            ferroan_diag::Kind::Hard,
            MAX_QUERY_BYTES as u64,
            MAX_QUERY_BYTES as u64 + 1,
            "friends",
        );
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes));
    let reply = match parse_query_string(text.trim()) {
        Ok(fields) => dispatch(&http.service, fields).await,
        Err(_) => None,
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml")],
        reply.unwrap_or_else(|| FAILURE_XML.to_vec()),
    )
        .into_response()
}

/// The handler's `ProcessRequest`. A method it does not know, a body it cannot
/// parse and an exception from the service all answer the same Failure
/// document, because C#'s `switch` falls through to it and its `catch` does too.
async fn dispatch(service: &FriendsService, request: FieldMap) -> Option<Vec<u8>> {
    let Field::Str(method) = request.get("METHOD")? else {
        return None;
    };
    match method.as_str() {
        "getfriends" => get_friends(service, &request).await,
        "getfriends_string" => get_friends_string(service, &request).await,
        "storefriend" => store_friend(service, &request).await,
        "deletefriend" => delete_friend(service, &request, true).await,
        "deletefriend_string" => delete_friend(service, &request, false).await,
        _ => None,
    }
}

async fn get_friends(service: &FriendsService, request: &FieldMap) -> Option<Vec<u8>> {
    // A missing or unparseable principal leaves `UUID.Zero`, as C#'s
    // `UUID.TryParse` out parameter does.
    let principal = match request.get("PRINCIPALID") {
        Some(field) => crate::dotnet::parse_uuid(&field_text(field)?).unwrap_or(Uuid::nil()),
        None => Uuid::nil(),
    };
    let friends = service.get_friends(principal).await.ok()?;
    package(&friends)
}

async fn get_friends_string(service: &FriendsService, request: &FieldMap) -> Option<Vec<u8>> {
    let principal = match request.get("PRINCIPALID") {
        Some(field) => field_text(field)?,
        None => String::new(),
    };
    let friends = service.get_friends_text(&principal).await.ok()?;
    package(&friends)
}

async fn store_friend(service: &FriendsService, request: &FieldMap) -> Option<Vec<u8>> {
    let (principal, friend, flags) = from_key_value_pairs(request);
    let stored = service
        .store_friend(&principal, &friend, flags)
        .await
        .ok()?;
    stored.then(|| SUCCESS_XML.to_vec())
}

async fn delete_friend(
    service: &FriendsService,
    request: &FieldMap,
    by_uuid: bool,
) -> Option<Vec<u8>> {
    let principal = match request.get("PRINCIPALID") {
        Some(field) => field_text(field)?,
        None => String::new(),
    };
    let friend = match request.get("FRIEND") {
        Some(field) => field_text(field)?,
        None => String::new(),
    };
    let deleted = if by_uuid {
        service
            .delete_uuid(
                crate::dotnet::parse_uuid(&principal).unwrap_or(Uuid::nil()),
                &friend,
            )
            .await
            .ok()?
    } else {
        service.delete(&principal, &friend).await.ok()?
    };
    deleted.then(|| SUCCESS_XML.to_vec())
}

/// `PackageFriends`: one `friend<i>` element per row in the order the service
/// returned them, or a `result` of `null` for none.
fn package(friends: &[FriendInfo]) -> Option<Vec<u8>> {
    let mut map = FieldMap::new();
    if friends.is_empty() {
        map.insert("result".to_string(), Field::Str("null".to_string()));
    } else {
        for (index, friend) in friends.iter().enumerate() {
            map.insert(
                format!("friend{index}"),
                Field::Map(friend.to_key_value_pairs()),
            );
        }
    }
    Some(build_xml_response(&map).ok()?.into_bytes())
}

/// `FromKeyValuePairs`: the three keys the connector's `ToKeyValuePairs`
/// writes, each defaulting when it is absent.
fn from_key_value_pairs(request: &FieldMap) -> (String, String, i32) {
    let principal = match request.get("PrincipalID") {
        Some(field) => field_text(field).unwrap_or_default(),
        None => String::new(),
    };
    let friend = match request.get("Friend") {
        Some(field) => field_text(field).unwrap_or_default(),
        None => String::new(),
    };
    let mut flags = 0;
    if let Some(field) = request.get("MyFlags")
        && let Some(text) = field_text(field)
    {
        flags = crate::dotnet::parse_i32(&text).unwrap_or(0);
    }
    (principal, friend, flags)
}

/// A dictionary value as C#'s `.ToString()` gives it. `ServerUtils.ParseQueryString`
/// (`OpenSim.Server.Base/ServerUtils.cs` 293) yields text and lists only: a plain
/// repeated key keeps its first value, and a `name[]` key builds a `List<string>`
/// whose `ToString` is the list's type name, which C# then parses as a uuid or an
/// int and fails on. The friends fixture records all three.
fn field_text(field: &Field) -> Option<String> {
    match field {
        Field::Str(text) => Some(text.clone()),
        Field::List(_) => Some("System.Collections.Generic.List`1[System.String]".to_string()),
        Field::Map(_) | Field::Null | Field::Bool(_) | Field::Int(_) | Field::Uuid(_) => None,
    }
}

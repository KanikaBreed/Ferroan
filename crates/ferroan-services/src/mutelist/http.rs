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
//   Source/OpenSim.Server.Handlers/MuteList/MuteListServerPostHandler.cs
//   Source/OpenSim.Server.Handlers/MuteList/MuteListServerConnector.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `POST /mutelist`, mounted by `MuteListServiceConnector`.
//!
//! The three methods and their two documents differ from the friends route's:
//! this handler spells its element `result`, in lower case, answers Success and
//! Failure with no `Message` element, and base64-encodes the list into it. A
//! request that carries `X-SecondLife-Shard` is 403 `text/plain` with an empty
//! body unless the section allows script requests.

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ferroan_http::{Field, FieldMap, MAX_QUERY_BYTES, build_xml_response, parse_query_string};
use uuid::Uuid;

use super::model::MuteData;
use super::service::MuteListService;
use crate::dotnet::{parse_i32, parse_u32, parse_uuid};
use crate::griduser::{FAILURE_XML, SUCCESS_XML};

#[derive(Clone)]
pub struct MuteListHttp {
    service: Arc<MuteListService>,
    reject_shard_header: bool,
}

impl MuteListHttp {
    pub fn new(service: MuteListService, reject_shard_header: bool) -> Self {
        Self {
            service: Arc::new(service),
            reject_shard_header,
        }
    }

    pub fn service(&self) -> &MuteListService {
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
            .route("/mutelist", post(post_mutelist))
            .with_state(self)
    }
}

async fn post_mutelist(
    State(http): State<MuteListHttp>,
    headers: HeaderMap,
    body: Body,
) -> Response {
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
            "mutelist",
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

/// The handler's `ProcessRequest`. An unknown method, a body that does not
/// parse, a missing key and an exception from the service all answer the same
/// Failure document.
async fn dispatch(service: &MuteListService, request: FieldMap) -> Option<Vec<u8>> {
    let Field::Str(method) = request.get("METHOD")? else {
        return None;
    };
    match method.as_str() {
        "get" => get_mutes(service, &request).await,
        "update" => update_mute(service, &request).await,
        "delete" => delete_mute(service, &request).await,
        _ => None,
    }
}

async fn get_mutes(service: &MuteListService, request: &FieldMap) -> Option<Vec<u8>> {
    let agent = uuid_field(request, "agentid")?;
    let crc = u32_field(request, "mutecrc")?;
    let data = service.mute_list_request(agent, crc).await.ok()?;
    let mut map = FieldMap::new();
    map.insert("result".to_string(), Field::Str(STANDARD.encode(data)));
    Some(build_xml_response(&map).ok()?.into_bytes())
}

async fn update_mute(service: &MuteListService, request: &FieldMap) -> Option<Vec<u8>> {
    let agent_id = uuid_field(request, "agentid")?;
    let mute_id = uuid_field(request, "muteid")?;
    let mute_name = text_field(request, "mutename").unwrap_or_default();
    let mute_type = int_field(request, "mutetype")?;
    let mute_flags = int_field(request, "muteflags")?;
    // A request without a stamp gets `Util.UnixTimeSinceEpoch()`.
    let stamp = match request.get("mutestamp") {
        Some(field) => parse_i32(&field_text(field)?)?,
        None => service.now(),
    };
    let mute = MuteData {
        agent_id,
        mute_id,
        mute_name,
        mute_type,
        mute_flags,
        stamp,
    };
    let stored = service.update_mute(&mute).await.ok()?;
    stored.then(|| SUCCESS_XML.to_vec())
}

async fn delete_mute(service: &MuteListService, request: &FieldMap) -> Option<Vec<u8>> {
    let agent_id = uuid_field(request, "agentid")?;
    let mute_id = uuid_field(request, "muteid")?;
    let mute_name = text_field(request, "mutename").unwrap_or_default();
    let removed = service
        .remove_mute(agent_id, mute_id, &mute_name)
        .await
        .ok()?;
    removed.then(|| SUCCESS_XML.to_vec())
}

/// `Int32.TryParse` for `mutetype` and `muteflags`. A missing key takes the
/// handler's default of 0; text that is not an integer answers Failure, as
/// C#'s does.
fn int_field(request: &FieldMap, key: &str) -> Option<i32> {
    match request.get(key) {
        Some(field) => Some(parse_i32(&field_text(field)?)?),
        None => Some(0),
    }
}

fn uuid_field(request: &FieldMap, key: &str) -> Option<Uuid> {
    parse_uuid(&text_field(request, key)?)
}

fn u32_field(request: &FieldMap, key: &str) -> Option<u32> {
    parse_u32(&text_field(request, key)?)
}

fn text_field(request: &FieldMap, key: &str) -> Option<String> {
    field_text(request.get(key)?)
}

/// A dictionary value as C#'s `.ToString()` gives it. A repeated key arrives as
/// a list, whose `ToString` is the list's type name, and C# then fails to parse
/// it as a uuid or an integer.
fn field_text(field: &Field) -> Option<String> {
    match field {
        Field::Str(text) => Some(text.clone()),
        Field::List(_) => Some("System.Collections.Generic.List`1[System.String]".to_string()),
        Field::Map(_) | Field::Null | Field::Bool(_) | Field::Int(_) | Field::Uuid(_) => None,
    }
}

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
//   Source/OpenSim.Server.Handlers/AgentPreferences/AgentPreferencesServerPostHandler.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `POST /agentprefs`. Gets use `BuildXmlResponse`. Sets use `DocToBytes`.
//! A shard header is 403 `text/plain` with an empty body unless the section
//! allows script requests.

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

use super::model::{AgentPrefs, parse_bool, parse_f32, parse_i32, parse_uuid};
use super::service::AgentPreferencesService;
use crate::griduser::{FAILURE_XML, SUCCESS_XML};

#[derive(Clone)]
pub struct AgentPreferencesHttp {
    service: Arc<AgentPreferencesService>,
    reject_shard_header: bool,
}

impl AgentPreferencesHttp {
    pub fn new(service: AgentPreferencesService, reject_shard_header: bool) -> Self {
        Self {
            service: Arc::new(service),
            reject_shard_header,
        }
    }

    pub fn service(&self) -> &AgentPreferencesService {
        &self.service
    }

    pub fn pool_occupancy(&self) -> (u32, u32) {
        self.service.pool_occupancy()
    }

    /// A handle that closes the service's pool after the service has moved
    /// into its router.
    pub fn closer(&self) -> ferroan_db::PoolCloser {
        self.service.closer()
    }

    pub fn into_router(self) -> Router {
        Router::new()
            .route("/agentprefs", post(post_agentprefs))
            .with_state(self)
    }
}

async fn post_agentprefs(
    State(http): State<AgentPreferencesHttp>,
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
            "agentprefs",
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

async fn dispatch(service: &AgentPreferencesService, fields: FieldMap) -> Option<Vec<u8>> {
    let Field::Str(method) = fields.get("METHOD")? else {
        return None;
    };
    match method.as_str() {
        "getagentprefs" => get_prefs(service, &fields).await,
        "setagentprefs" => set_prefs(service, &fields).await,
        "getagentlang" => get_lang(service, &fields).await,
        _ => None,
    }
}

async fn get_prefs(service: &AgentPreferencesService, fields: &FieldMap) -> Option<Vec<u8>> {
    let id = user_id(fields, "UserID")?;
    let prefs = service.get(id).await.ok()?;
    let mut map = FieldMap::new();
    if let Some(prefs) = prefs {
        for (key, value) in prefs.to_pairs() {
            map.insert(key, Field::Str(value));
        }
    }
    Some(build_xml_response(&map).ok()?.into_bytes())
}

async fn get_lang(service: &AgentPreferencesService, fields: &FieldMap) -> Option<Vec<u8>> {
    let id = user_id(fields, "UserID")?;
    let language = service.language(id).await.ok()?;
    let map = FieldMap::from([("Language".to_string(), Field::Str(language))]);
    Some(build_xml_response(&map).ok()?.into_bytes())
}

async fn set_prefs(service: &AgentPreferencesService, fields: &FieldMap) -> Option<Vec<u8>> {
    let id = user_id(fields, "PrincipalID")?;
    let mut prefs = AgentPrefs::new(id);
    prefs.access_prefs = text(fields, "AccessPrefs")?;
    prefs.hover_height = parse_f32(&text(fields, "HoverHeight")?)?;
    prefs.language = text(fields, "Language")?;
    prefs.language_is_public = parse_bool(&text(fields, "LanguageIsPublic")?)?;
    prefs.perm_everyone = parse_i32(&text(fields, "PermEveryone")?)?;
    prefs.perm_group = parse_i32(&text(fields, "PermGroup")?)?;
    prefs.perm_next_owner = parse_i32(&text(fields, "PermNextOwner")?)?;
    service
        .store(&prefs)
        .await
        .ok()?
        .then(|| SUCCESS_XML.to_vec())
}

fn user_id(fields: &FieldMap, key: &str) -> Option<uuid::Uuid> {
    let Field::Str(text) = fields.get(key)? else {
        return None;
    };
    parse_uuid(text)
}

fn text(fields: &FieldMap, key: &str) -> Option<String> {
    match fields.get(key)? {
        Field::Str(value) => Some(value.clone()),
        Field::List(_) => Some("System.Collections.Generic.List`1[System.String]".to_string()),
        _ => None,
    }
}

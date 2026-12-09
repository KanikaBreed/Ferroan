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
//   Source/OpenSim.Server.Handlers/Experience/ExperienceServerPostHandler.cs
//   Source/OpenSim.Server.Handlers/Experience/ExperienceServerConnector.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ExperienceServerPostHandler` on `POST /experience`.
//!
//! Every reply is a 200 with the default `application/xml`. The handler
//! catches every exception, including a missing form key and a store error,
//! and answers with the `DocToBytes` failure document. `getpermissions` is
//! also a `DocToBytes` document; the other methods use `BuildXmlResponse`.
//!
//! Robust routes every path that starts with `/experience` here, and answers
//! other methods itself; this router serves `POST` on `/experience` and the
//! paths below it.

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

use super::model::{ExperienceInfo, ExperiencePermission, form_text};
use super::service::ExperienceService;
use super::store::StoreError;
use crate::agentprefs::model::parse_uuid;
use crate::estate::model::parse_dotnet_i32;
use crate::griduser::{FAILURE_XML, SUCCESS_XML};

#[derive(Clone)]
pub struct ExperienceHttp {
    service: Arc<ExperienceService>,
    reject_shard_header: bool,
}

/// The handler threw; it answers with [`FAILURE_XML`].
struct Thrown;

impl From<StoreError> for Thrown {
    fn from(error: StoreError) -> Self {
        tracing::debug!("experience handler: {error}");
        Thrown
    }
}

type Handled = Result<Vec<u8>, Thrown>;

impl ExperienceHttp {
    pub fn new(service: ExperienceService, reject_shard_header: bool) -> Self {
        Self {
            service: Arc::new(service),
            reject_shard_header,
        }
    }

    pub fn service(&self) -> &ExperienceService {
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
            .route("/experience", post(post_experience))
            .route("/experience/", post(post_experience))
            .route("/experience/{*rest}", post(post_experience))
            .with_state(self)
    }
}

async fn post_experience(
    State(http): State<ExperienceHttp>,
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
            "experience",
        );
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes));
    let reply = match parse_query_string(text.trim()) {
        Ok(request) => dispatch(&http.service, &request).await,
        Err(_) => Err(Thrown),
    };
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml")],
        reply.unwrap_or_else(|Thrown| FAILURE_XML.to_vec()),
    )
        .into_response()
}

async fn dispatch(service: &ExperienceService, request: &FieldMap) -> Handled {
    let method = form_text(request.get("METHOD").ok_or(Thrown)?);
    match method.as_str() {
        "getpermissions" => get_permissions(service, request).await,
        "updatepermission" => update_permission(service, request).await,
        "getexperienceinfos" => get_infos(service, request).await,
        "getagentexperiences" => {
            let agent = uuid_of(request, "AGENT")?;
            ids_reply(&service.agent_experiences(agent).await?)
        }
        "updateexperienceinfo" => update_info(service, request).await,
        "findexperiences" => {
            let search = text(request, "SEARCH")?;
            infos_reply(&service.find(&search).await?)
        }
        "getgroupexperiences" => {
            let group = uuid_of(request, "GROUP")?;
            ids_reply(&service.group_experiences(group).await?)
        }
        "getexperiencesforgroups" => {
            let groups = numbered_ids(request);
            ids_reply(&service.experiences_for_groups(&groups).await?)
        }
        "accesskvdatabase" => key_values(service, request).await,
        _ => {
            tracing::debug!("experience handler: unknown method request: {method}");
            Err(Thrown)
        }
    }
}

/// `request[key].ToString()`; a missing key throws.
fn text(request: &FieldMap, key: &str) -> Result<String, Thrown> {
    request.get(key).map(form_text).ok_or(Thrown)
}

/// `UUID.TryParse(request[key].ToString())`; either failure is the failure
/// document.
fn uuid_of(request: &FieldMap, key: &str) -> Result<Uuid, Thrown> {
    parse_uuid(&text(request, key)?).ok_or(Thrown)
}

/// `id_0`, `id_1`, ... up to the first missing key or unparsable id.
fn numbered_ids(request: &FieldMap) -> Vec<Uuid> {
    let mut ids = Vec::new();
    while let Some(id) = request
        .get(&format!("id_{}", ids.len()))
        .and_then(|value| parse_uuid(&form_text(value)))
    {
        ids.push(id);
    }
    ids
}

fn xml(map: &FieldMap) -> Handled {
    build_xml_response(map)
        .map(String::into_bytes)
        .map_err(|_| Thrown)
}

fn ids_reply(ids: &[Uuid]) -> Handled {
    xml(&ids
        .iter()
        .enumerate()
        .map(|(i, id)| (format!("id_{i}"), Field::Str(id.to_string())))
        .collect())
}

fn infos_reply(infos: &[ExperienceInfo]) -> Handled {
    let mut map = FieldMap::new();
    if infos.is_empty() {
        map.insert("result".into(), Field::Str("null".into()));
    }
    for (n, info) in infos.iter().enumerate() {
        map.insert(format!("experience_{n}"), Field::Map(info.to_map()));
    }
    xml(&map)
}

async fn get_permissions(service: &ExperienceService, request: &FieldMap) -> Handled {
    let agent = uuid_of(request, "agent_id")?;
    let permissions = service.permissions(agent).await?;
    Ok(permissions_doc(&permissions))
}

/// `Util.DocToBytes` of `uuid_i` and `perm_i` pairs under `ServerResponse`.
fn permissions_doc(permissions: &[(Uuid, bool)]) -> Vec<u8> {
    let mut doc = String::from("<?xml version=\"1.0\"?>\n");
    if permissions.is_empty() {
        doc.push_str("<ServerResponse />");
        return doc.into_bytes();
    }
    doc.push_str("<ServerResponse>");
    for (i, (id, allow)) in permissions.iter().enumerate() {
        let allow = if *allow { "True" } else { "False" };
        doc.push_str(&format!(
            "\n  <uuid_{i}>{id}</uuid_{i}>\n  <perm_{i}>{allow}</perm_{i}>"
        ));
    }
    doc.push_str("\n</ServerResponse>");
    doc.into_bytes()
}

async fn update_permission(service: &ExperienceService, request: &FieldMap) -> Handled {
    let agent = uuid_of(request, "agent_id")?;
    let experience = uuid_of(request, "experience")?;
    let permission = match text(request, "permission")?.as_str() {
        "allow" => ExperiencePermission::Allowed,
        "block" => ExperiencePermission::Blocked,
        _ => ExperiencePermission::None,
    };
    Ok(
        if service
            .update_permission(agent, experience, permission)
            .await?
        {
            SUCCESS_XML.to_vec()
        } else {
            FAILURE_XML.to_vec()
        },
    )
}

async fn get_infos(service: &ExperienceService, request: &FieldMap) -> Handled {
    let ids = numbered_ids(request);
    infos_reply(&service.infos(&ids).await?)
}

async fn update_info(service: &ExperienceService, request: &FieldMap) -> Handled {
    let mut map = FieldMap::new();
    if request.contains_key("public_id") {
        let info = ExperienceInfo::from_form(request).map_err(|_| Thrown)?;
        match service.update_info(&info).await? {
            Some(updated) => map = updated.to_map(),
            None => {
                map.insert("result".into(), Field::Str("failed".into()));
            }
        }
    } else {
        map.insert("result".into(), Field::Str("failed".into()));
    }
    xml(&map)
}

/// `accesskvdatabase`. An unknown `ACTION` answers an empty response.
async fn key_values(service: &ExperienceService, request: &FieldMap) -> Handled {
    let experience = uuid_of(request, "EXPERIENCE")?;
    let action = text(request, "ACTION")?;
    let mut map = FieldMap::new();
    let mut put = |key: &str, value: Field| {
        map.insert(key.to_string(), value);
    };
    match action.as_str() {
        "GET" => {
            let key = text(request, "KEY")?;
            match service.value(experience, &key).await? {
                Some(value) => {
                    put("result", Field::Str("success".into()));
                    put("value", Field::Str(value));
                }
                None => put("result", Field::Str("missing".into())),
            }
        }
        "CREATE" => {
            let key = text(request, "KEY")?;
            let value = text(request, "VALUE")?;
            let result = if service.value(experience, &key).await?.is_none() {
                service.create_value(experience, &key, &value).await?
            } else {
                "exists"
            };
            put("result", Field::Str(result.into()));
        }
        "UPDATE" => {
            let key = text(request, "KEY")?;
            let value = text(request, "VALUE")?;
            let check = text(request, "CHECK")? == "TRUE";
            let original = if check {
                text(request, "ORIGINAL")?
            } else {
                String::new()
            };
            let result = service
                .update_value(experience, &key, &value, check, &original)
                .await?;
            put("result", Field::Str(result.into()));
        }
        "DELETE" => {
            let key = text(request, "KEY")?;
            put(
                "result",
                Field::Str(service.delete_key(experience, &key).await?.into()),
            );
        }
        "COUNT" => {
            let count = service.key_count(experience).await?;
            put("result", Field::Str("success".into()));
            put("count", Field::Int(count));
        }
        "GETKEYS" => {
            let start = text(request, "START")?;
            let count = text(request, "COUNT")?;
            let start = parse_dotnet_i32(&start).ok_or(Thrown)?;
            let count = parse_dotnet_i32(&count).ok_or(Thrown)?;
            for (i, key) in service
                .keys(experience, start, count)
                .await?
                .into_iter()
                .enumerate()
            {
                put(&format!("key_{i}"), Field::Str(key));
            }
        }
        "SIZE" => {
            let size = service.size(experience).await?;
            put("result", Field::Str("success".into()));
            put("count", Field::Int(size));
        }
        _ => {}
    }
    xml(&map)
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::permissions_doc;

    #[test]
    fn permission_documents_are_indented() {
        assert_eq!(
            permissions_doc(&[]),
            b"<?xml version=\"1.0\"?>\n<ServerResponse />".to_vec()
        );
        let id = Uuid::from_u128(1);
        let doc = String::from_utf8(permissions_doc(&[(id, false)])).unwrap();
        assert_eq!(
            doc,
            format!(
                "<?xml version=\"1.0\"?>\n<ServerResponse>\n  <uuid_0>{id}</uuid_0>\n  <perm_0>False</perm_0>\n</ServerResponse>"
            )
        );
    }
}

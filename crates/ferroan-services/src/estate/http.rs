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
//   Source/OpenSim.Server.Handlers/Estate/EstateDataRobustConnector.cs
//   Source/OpenSim.Framework.Servers.HttpServer/BaseRequestHandler.cs
//   Source/OpenSim.Framework.Servers.HttpServer/BaseStreamHandler.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `EstateServerGetHandler` and `EstateServerPostHandler` on `/estates`.
//!
//! Both handlers take every path under `/estates`. The path after `/estates`
//! is split on `/`, `?` and `&`; the first piece picks the resource. Query
//! names are matched with their exact case. A reply the handler builds is
//! `BuildXmlResponse`; it is `text/xml` when the handler set a 200 itself,
//! and `application/xml` otherwise. A store or form error is the exception
//! the server turns into a 500 with an empty body.
//!
//! Robust also routes `/estatesx` and other methods by path prefix; this
//! router serves `/estates`, `/estates/` and the paths below them, for `GET`
//! and `POST`.

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::get,
};
use ferroan_http::{Field, FieldMap, MAX_QUERY_BYTES, build_xml_response, parse_query_string};

use super::model::{EstateSettings, parse_dotnet_bool, parse_dotnet_i32};
use super::service::EstateDataService;
use crate::agentprefs::model::parse_uuid;
use crate::request_query::RequestQuery;

const DEFAULT_TYPE: &str = "application/xml";
const SET_TYPE: &str = "text/xml";

#[derive(Clone)]
pub struct EstateHttp {
    service: Arc<EstateDataService>,
    reject_shard_header: bool,
}

/// What a handler returns before it is written: the status it set, whether
/// it set `text/xml`, and the map for `BuildXmlResponse`.
struct Reply {
    status: StatusCode,
    typed: bool,
    data: FieldMap,
}

impl Reply {
    fn not_found() -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            typed: false,
            data: FieldMap::new(),
        }
    }

    fn found(data: FieldMap) -> Self {
        Self {
            status: StatusCode::OK,
            typed: true,
            data,
        }
    }

    fn plain(status: StatusCode, data: FieldMap) -> Self {
        Self {
            status,
            typed: false,
            data,
        }
    }
}

/// The handler threw.
struct Thrown;

impl EstateHttp {
    pub fn new(service: EstateDataService, reject_shard_header: bool) -> Self {
        Self {
            service: Arc::new(service),
            reject_shard_header,
        }
    }

    pub fn service(&self) -> &EstateDataService {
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
        let route = || get(estates).post(estates);
        Router::new()
            .route("/estates", route())
            .route("/estates/", route())
            .route("/estates/{*rest}", route())
            .with_state(self)
    }
}

async fn estates(
    State(http): State<EstateHttp>,
    method: Method,
    uri: Uri,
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
    let resource = uri
        .path()
        .strip_prefix("/estates")
        .unwrap_or("")
        .split(['/', '?', '&'])
        .find(|piece| !piece.is_empty())
        .map(str::to_owned);
    let Some(query) = RequestQuery::parse(uri.query()) else {
        return thrown();
    };
    let reply = if method == Method::POST {
        let Ok(bytes) = axum::body::to_bytes(body, MAX_QUERY_BYTES).await else {
            ferroan_diag::refuse(
                ferroan_diag::HTTP_QUERY_BYTES,
                ferroan_diag::Kind::Hard,
                MAX_QUERY_BYTES as u64,
                MAX_QUERY_BYTES as u64 + 1,
                "estates",
            );
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        };
        post(&http.service, resource.as_deref(), &query, &bytes).await
    } else {
        get_reply(&http.service, resource.as_deref(), &query).await
    };
    match reply {
        Ok(reply) => write(reply),
        Err(Thrown) => thrown(),
    }
}

fn write(reply: Reply) -> Response {
    let Ok(xml) = build_xml_response(&reply.data) else {
        return thrown();
    };
    let content_type = if reply.typed { SET_TYPE } else { DEFAULT_TYPE };
    (
        reply.status,
        [(header::CONTENT_TYPE, content_type)],
        xml.into_bytes(),
    )
        .into_response()
}

fn thrown() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        [(header::CONTENT_TYPE, DEFAULT_TYPE)],
        Vec::<u8>::new(),
    )
        .into_response()
}

fn store_error(error: impl std::fmt::Display) -> Thrown {
    tracing::warn!("estate service: {error}");
    Thrown
}

async fn get_reply(
    service: &EstateDataService,
    resource: Option<&str>,
    query: &RequestQuery,
) -> Result<Reply, Thrown> {
    match resource {
        None => get_estates(service, query).await,
        Some("estate") => get_estate(service, query).await,
        Some("regions") => get_regions(service, query).await,
        Some(_) => Ok(Reply::plain(StatusCode::OK, FieldMap::new())),
    }
}

/// `/estates/`, `/estates/?name=`, `/estates/?owner=`.
async fn get_estates(service: &EstateDataService, query: &RequestQuery) -> Result<Reply, Thrown> {
    let name = query.nonempty("name");
    let owner = query.nonempty("owner");
    if name.is_some() || owner.is_some() {
        let ids = if let Some(name) = name {
            Some(service.estates_named(name).await.map_err(store_error)?)
        } else if let Some(owner) = owner.and_then(parse_uuid) {
            Some(service.estates_owned_by(owner).await.map_err(store_error)?)
        } else {
            None
        };
        return Ok(match ids {
            Some(ids) if !ids.is_empty() => Reply::found(
                ids.into_iter()
                    .enumerate()
                    .map(|(i, id)| (format!("estate{i}"), Field::Int(id)))
                    .collect(),
            ),
            _ => Reply::not_found(),
        });
    }
    let all = service.load_all().await.map_err(store_error)?;
    if all.is_empty() {
        return Ok(Reply::not_found());
    }
    Ok(Reply::found(
        all.iter()
            .enumerate()
            .map(|(i, es)| (format!("estate{i}"), Field::Map(es.to_map())))
            .collect(),
    ))
}

/// `/estates/estate/?region=&create=` and `/estates/estate/?eid=`.
async fn get_estate(service: &EstateDataService, query: &RequestQuery) -> Result<Reply, Thrown> {
    let mut estate = None;
    if let Some(region) = query.nonempty("region") {
        if let Some(region) = parse_uuid(region) {
            let create = query
                .get("create")
                .and_then(parse_dotnet_bool)
                .unwrap_or(false);
            estate = service
                .load_by_region(region, create)
                .await
                .map_err(store_error)?;
        }
    } else if let Some(eid) = query.nonempty("eid")
        && let Some(id) = parse_dotnet_i32(eid)
    {
        estate = service.load_by_id(id).await.map_err(store_error)?;
    }
    Ok(match estate {
        Some(es) => Reply::found(es.to_map()),
        None => Reply::not_found(),
    })
}

/// `/estates/regions/?eid=`.
async fn get_regions(service: &EstateDataService, query: &RequestQuery) -> Result<Reply, Thrown> {
    let Some(id) = query.nonempty("eid").and_then(parse_dotnet_i32) else {
        return Ok(Reply::not_found());
    };
    let regions = service.regions(id).await.map_err(store_error)?;
    if regions.is_empty() {
        return Ok(Reply::not_found());
    }
    Ok(Reply::found(
        regions
            .iter()
            .enumerate()
            .map(|(i, id)| (format!("region{i}"), Field::Str(id.to_string())))
            .collect(),
    ))
}

/// `/estates/estate/` with `OP=STORE`, and `/estates/estate/?eid=&region=`
/// with `OP=LINK`. Any other resource answers an empty 200.
async fn post(
    service: &EstateDataService,
    resource: Option<&str>,
    query: &RequestQuery,
    bytes: &[u8],
) -> Result<Reply, Thrown> {
    if resource != Some("estate") {
        return Ok(Reply::plain(StatusCode::OK, FieldMap::new()));
    }
    // `StreamReader` drops a UTF-8 byte order mark.
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes));
    let form = parse_query_string(text.trim()).map_err(store_error)?;
    let op = match form.get("OP") {
        Some(Field::Str(op)) => Some(op.as_str()),
        _ => None,
    };
    let eid = query.nonempty("eid");
    let region = query.nonempty("region");
    let mut result = FieldMap::new();
    if eid.is_none() && region.is_none() && op == Some("STORE") {
        let es = EstateSettings::from_form(&form).map_err(store_error)?;
        service.store_settings(&es).await.map_err(store_error)?;
        result.insert("Result".to_string(), Field::Bool(true));
        return Ok(Reply::plain(StatusCode::OK, result));
    }
    if let (Some(region), Some(eid), Some("LINK")) = (region, eid, op) {
        if let (Some(region), Some(id)) = (parse_uuid(region), parse_dotnet_i32(eid)) {
            let linked = service.link_region(region, id).await.map_err(store_error)?;
            result.insert("Result".to_string(), Field::Bool(linked));
            return Ok(Reply::plain(StatusCode::OK, result));
        }
        return Ok(Reply::plain(StatusCode::NOT_FOUND, result));
    }
    tracing::warn!("estate service: something wrong with POST request");
    Ok(Reply::plain(StatusCode::NOT_FOUND, result))
}

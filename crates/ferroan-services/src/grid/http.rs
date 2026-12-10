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
//   Source/OpenSim.Server.Handlers/Grid/GridServerPostHandler.cs (dispatcher
//     58–139, register 141, deregister 207, get_neighbours 224,
//     get_region_by_uuid 261, get_region_by_position 290)
//   Source/OpenSim.Framework.Servers.HttpServer/BaseStreamHandler.cs (auth 59–69)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10)
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `POST /grid`.
//!
//! The handler answers 200 `application/xml` for every method, including the
//! failures: `register` and `deregister` answer the indented `Result` document
//! through `Util.DocToBytes`, and the three `get_*` methods answer the compact
//! `BuildXmlResponse` document. A body over [`ferroan_http::MAX_QUERY_BYTES`]
//! is 413 and reports `http.query-bytes`; the pin reads any size, so the bound
//! is Ferroan's (docs/LIMITS.md). A request that carries `X-SecondLife-Shard`
//! is 403 `text/plain` with an empty body before the body is read, unless
//! `AllowllHTTPRequestIn` is true — the pin's `DisallowLlHttpRequest`
//! authenticator, which `ServiceAuth.Create` adds to every service handler.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use ferroan_diag::{HTTP_QUERY_BYTES, Kind};
use ferroan_http::{Field, FieldMap, MAX_QUERY_BYTES, parse_query_string};
use uuid::Uuid;

use crate::agentprefs::model::parse_uuid;
use crate::regions::RegionStore;

use super::service::{GridClock, GridService, RegisterOutcome, SystemClock};
use super::wire::{
    FAILURE_XML, SUCCESS_XML, GridRegion, failure_xml, neighbours_document, region_document,
    try_parse_i32,
};

#[derive(Clone)]
pub struct GridHttp {
    inner: Arc<Inner>,
}

struct Inner {
    service: Arc<GridService<dyn RegionStore, SystemClock>>,
    reject_shard_header: bool,
    pool: Option<ferroan_db::Pool>,
}

impl GridHttp {
    pub fn new(
        service: Arc<GridService<dyn RegionStore, SystemClock>>,
        reject_shard_header: bool,
    ) -> Self {
        Self::with_pool(service, reject_shard_header, None)
    }

    pub(crate) fn with_pool(
        service: Arc<GridService<dyn RegionStore, SystemClock>>,
        reject_shard_header: bool,
        pool: Option<ferroan_db::Pool>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                service,
                reject_shard_header,
                pool,
            }),
        }
    }

    /// A handle that closes the service's pool after the service has moved
    /// into its router, or `None` for the Null provider.
    pub fn closer(&self) -> Option<ferroan_db::PoolCloser> {
        self.inner.pool.as_ref().map(ferroan_db::Pool::closer)
    }

    /// Pool occupancy for a diagnostic dump, or `(0, 0)` for the Null
    /// provider.
    pub fn pool_occupancy(&self) -> (u32, u32) {
        self.inner
            .pool
            .as_ref()
            .map_or((0, 0), ferroan_db::Pool::occupancy)
    }

    pub fn into_router(self) -> Router {
        Router::new()
            .route("/grid", post(post_grid))
            .with_state(self.inner)
    }
}

async fn post_grid(
    State(inner): State<Arc<Inner>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if inner.reject_shard_header && headers.get("X-SecondLife-Shard").is_some() {
        return plain(StatusCode::FORBIDDEN, Vec::new());
    }
    let bytes = match axum::body::to_bytes(body, MAX_QUERY_BYTES).await {
        Ok(bytes) => bytes,
        Err(_) => {
            // The streamed size is unknown past the cap; the readout reports
            // the cap and one more, as the region's body bound does.
            ferroan_diag::refuse(
                HTTP_QUERY_BYTES,
                Kind::Hard,
                MAX_QUERY_BYTES as u64,
                (MAX_QUERY_BYTES as u64) + 1,
                "grid",
            );
            return plain(StatusCode::PAYLOAD_TOO_LARGE, Vec::new());
        }
    };
    // The pin reads the body through a `StreamReader` (GridServerPostHandler.cs
    // 62), which detects and drops a leading UTF-8 BOM.
    let text = String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes));
    xml(dispatch(&inner.service, text.trim()).await)
}

/// The dispatcher (`GridServerPostHandler.cs` 73–136): the `METHOD` field
/// selects one of the five handlers this build serves, and anything else —
/// an absent method, an unknown one, a parse failure, or a handler error —
/// answers the bare failure document.
pub async fn dispatch<D: RegionStore + ?Sized, C: GridClock>(
    service: &GridService<D, C>,
    body: &str,
) -> Vec<u8> {
    let Ok(fields) = parse_query_string(body) else {
        return FAILURE_XML.to_vec();
    };
    response_for(service, &fields).await
}

pub async fn response_for<D: RegionStore + ?Sized, C: GridClock>(
    service: &GridService<D, C>,
    fields: &FieldMap,
) -> Vec<u8> {
    let Some(method) = field_text(fields, "METHOD") else {
        return FAILURE_XML.to_vec();
    };
    match method.as_str() {
        "register" => register(service, fields).await,
        "deregister" => deregister(service, fields).await,
        "get_neighbours" => get_neighbours(service, fields).await,
        "get_region_by_uuid" => get_region_by_uuid(service, fields).await,
        "get_region_by_position" => get_region_by_position(service, fields).await,
        _ => {
            tracing::debug!("grid handler: unknown method request {method}");
            FAILURE_XML.to_vec()
        }
    }
}

async fn register<D: RegionStore + ?Sized, C: GridClock>(
    service: &GridService<D, C>,
    fields: &FieldMap,
) -> Vec<u8> {
    // UUID.TryParse leaves the zero when it refuses, and an absent key keeps
    // it too (GridServerPostHandler.cs 143–147).
    let scope = scope_id(fields);
    let version_min = field_text(fields, "VERSIONMIN")
        .map(|text| try_parse_i32(&text))
        .unwrap_or(0);
    let version_max = field_text(fields, "VERSIONMAX")
        .map(|text| try_parse_i32(&text))
        .unwrap_or(0);

    // The protocol versions overlap only at 1 (ProtocolVersions.cs 47–48):
    // both bounds default to 0, so a request without them fails.
    if version_min > 1 || version_max < 1 {
        return FAILURE_XML.to_vec();
    }

    // Every field reaches the region as its `ToString()`, and the dictionary
    // constructor's refusals answer `Error communicating with grid service`
    // (GridServerPostHandler.cs 184–199).
    let cells = registration_cells(fields);
    let region = cells.and_then(|cells| GridRegion::from_cells(&cells).ok());
    let Some(region) = region else {
        return failure_xml("Error communicating with grid service");
    };

    match service.register_region(scope, &region).await {
        Ok(RegisterOutcome::Success) => SUCCESS_XML.to_vec(),
        Ok(RegisterOutcome::Refused(message)) => failure_xml(&message),
        Err(error) => {
            tracing::debug!("grid handler: register failed: {error}");
            FAILURE_XML.to_vec()
        }
    }
}

async fn deregister<D: RegionStore + ?Sized, C: GridClock>(
    service: &GridService<D, C>,
    fields: &FieldMap,
) -> Vec<u8> {
    let region_id = field_text(fields, "REGIONID")
        .and_then(|text| parse_uuid(&text))
        .unwrap_or_else(Uuid::nil);
    match service.deregister_region(region_id).await {
        Ok(true) => SUCCESS_XML.to_vec(),
        Ok(false) | Err(_) => FAILURE_XML.to_vec(),
    }
}

async fn get_neighbours<D: RegionStore + ?Sized, C: GridClock>(
    service: &GridService<D, C>,
    fields: &FieldMap,
) -> Vec<u8> {
    let scope = scope_id(fields);
    let region_id = field_text(fields, "REGIONID")
        .and_then(|text| parse_uuid(&text))
        .unwrap_or_else(Uuid::nil);
    match service.get_neighbours(scope, region_id).await {
        Ok(regions) => document(neighbours_document(&regions), "get_neighbours"),
        Err(error) => {
            tracing::debug!("grid handler: get_neighbours failed: {error}");
            FAILURE_XML.to_vec()
        }
    }
}

async fn get_region_by_uuid<D: RegionStore + ?Sized, C: GridClock>(
    service: &GridService<D, C>,
    fields: &FieldMap,
) -> Vec<u8> {
    let scope = scope_id(fields);
    let region_id = field_text(fields, "REGIONID")
        .and_then(|text| parse_uuid(&text))
        .unwrap_or_else(Uuid::nil);
    match service.get_region_by_uuid(scope, region_id).await {
        Ok(region) => document(region_document(region.as_ref()), "get_region_by_uuid"),
        Err(error) => {
            tracing::debug!("grid handler: get_region_by_uuid failed: {error}");
            FAILURE_XML.to_vec()
        }
    }
}

async fn get_region_by_position<D: RegionStore + ?Sized, C: GridClock>(
    service: &GridService<D, C>,
    fields: &FieldMap,
) -> Vec<u8> {
    let scope = scope_id(fields);
    // Int32.TryParse: a value that does not parse is zero
    // (GridServerPostHandler.cs 298–306).
    let x = field_text(fields, "X")
        .map(|text| try_parse_i32(&text))
        .unwrap_or(0);
    let y = field_text(fields, "Y")
        .map(|text| try_parse_i32(&text))
        .unwrap_or(0);
    match service.get_region_by_position(scope, x, y).await {
        Ok(region) => document(region_document(region.as_ref()), "get_region_by_position"),
        Err(error) => {
            tracing::debug!("grid handler: get_region_by_position failed: {error}");
            FAILURE_XML.to_vec()
        }
    }
}

/// A `get_*` document, or the bare failure when the writer refuses the row's
/// text: the pin's `doc.InnerXml` throws there and `ProcessRequest`'s catch
/// answers the same document.
fn document(result: Result<Vec<u8>, super::wire::GridRegionError>, what: &str) -> Vec<u8> {
    match result {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::debug!("grid handler: {what} document failed: {error}");
            FAILURE_XML.to_vec()
        }
    }
}

fn scope_id(fields: &FieldMap) -> Uuid {
    field_text(fields, "SCOPEID")
        .and_then(|text| parse_uuid(&text))
        .unwrap_or_else(Uuid::nil)
}

/// The registration cells: every field as the `ToString()` the pin's copy
/// loop produces (`GridServerPostHandler.cs` 188–189). A `List` value reads as
/// its type name there too, which the constructor then refuses.
fn registration_cells(fields: &FieldMap) -> Option<BTreeMap<String, Option<String>>> {
    let mut cells = BTreeMap::new();
    for (key, value) in fields {
        cells.insert(key.clone(), Some(field_to_string(value)?));
    }
    Some(cells)
}

/// `Dictionary<string, object>.ToString()` for the parser's value shapes. The
/// form parser never produces a null: the pin's `ParseQueryString` writes
/// `string.Empty` for a missing or empty value, and so does this one, so the
/// null arm is defensive. Were one to arrive, the pin's `.ToString()` on a
/// null throws, and the copy loop sits inside the constructor's try, so the
/// call would answer `Error communicating with grid service`.
fn field_to_string(value: &Field) -> Option<String> {
    match value {
        Field::Str(text) | Field::Uuid(text) => Some(text.clone()),
        Field::Bool(true) => Some("True".to_owned()),
        Field::Bool(false) => Some("False".to_owned()),
        Field::Int(number) => Some(number.to_string()),
        Field::List(_) => Some("System.Collections.Generic.List`1[System.String]".to_owned()),
        Field::Map(_) => Some(
            "System.Collections.Generic.Dictionary`2[System.String,System.Object]".to_owned(),
        ),
        Field::Null => None,
    }
}

fn field_text(fields: &FieldMap, key: &str) -> Option<String> {
    field_to_string(fields.get(key)?)
}

fn xml(body: Vec<u8>) -> Response {
    (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "application/xml")],
        body,
    )
        .into_response()
}

fn plain(status: StatusCode, body: Vec<u8>) -> Response {
    (status, [(header::CONTENT_TYPE, "text/plain")], body).into_response()
}
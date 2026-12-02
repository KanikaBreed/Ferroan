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
//   Source/OpenSim.Region.CoreModules/Scripting/LSLHttp/UrlModule.cs
//   Source/OpenSim.Region.Framework/Interfaces/IUrlModule.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Inbound LSL HTTP: the `/lslhttp/` and `/lslhttps/` request map.
//!
//! The script calls stay on a later row. This module is the listener those
//! calls use: granting a URL, storing one request, polling it, and applying
//! `llHTTPResponse`. Nothing is opened on a socket. The code for a granted
//! URL is supplied by the caller. The pin draws that code from `UUID.Random`.

use std::collections::HashMap;
use std::net::Ipv4Addr;

use ferroan_diag::{Kind, refuse};
use uuid::Uuid;

/// Pin `DefaultTotalUrls` (`UrlModule.cs`). Ferroan will not store a higher
/// configured total.
pub const URL_CAP: i32 = 15_000;
/// Ferroan cap. The pin does not limit concurrent http-in requests.
pub const REQUEST_CAP: usize = 4_096;
/// Ferroan cap. The pin copies every request header.
pub const HEADER_COUNT_CAP: usize = 64;
/// Ferroan cap for one header, query, path-info, shard, agent, or name.
pub const VALUE_BYTE_CAP: usize = 8_192;
/// Ferroan cap. The pin reads the request body and the response body whole.
pub const BODY_BYTE_CAP: usize = 16_384;
/// Ferroan cap for `ExternalHostNameForLSL`.
pub const HOST_BYTE_CAP: usize = 253;
/// Ferroan cap for one absolute path or map key.
pub const URL_BYTE_CAP: usize = 8_192;
pub const QUERY_BYTE_CAP: usize = 8_192;

const ROUTE: &str = "lsl-http";
const POLL_MS: i32 = 25_000;
const PATH_MARK: usize = 45;

/// Why a size was refused. The pin does not refuse these.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    Host,
    Urls,
    Requests,
    HeaderCount,
    Value,
    Body,
    Url,
    Query,
}

/// `options == null`, the key missing or null, or any non-null value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllowXss {
    Absent,
    Null,
    Set,
}

#[derive(Clone, Debug)]
pub struct UrlConfig {
    pub enabled: bool,
    pub error: String,
    pub host: String,
    pub http_port: u32,
    pub https_port: u32,
    pub total_urls: i32,
    pub shard: String,
    pub user_agent: String,
}

#[derive(Clone, Debug)]
pub struct UrlAsk {
    pub code: Uuid,
    pub item: Uuid,
    pub host: Uuid,
    pub group: Uuid,
    pub scene: bool,
    pub xss: AllowXss,
}

#[derive(Clone, Debug)]
pub struct Granted {
    pub code: Uuid,
    pub item: Uuid,
    pub free: i32,
    pub allow_xss: bool,
    pub handler: String,
    pub event_url: String,
}

#[derive(Clone, Debug)]
pub enum UrlOutcome {
    Denied {
        code: Uuid,
        item: Uuid,
        free: i32,
        reason: String,
    },
    Granted(Granted),
}

#[derive(Clone, Debug)]
pub struct Released {
    pub removed: bool,
    pub free: i32,
    pub handler: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Inbound {
    pub url: String,
    pub method: String,
    pub remote: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub request: Uuid,
    pub tick: i32,
    /// The pin's `InputStream.Length` throws after the request is stored.
    pub length_fault: bool,
}

#[derive(Clone, Debug)]
pub struct StoredRequest {
    pub raw: String,
    pub path_info: String,
    pub key: String,
    pub method: String,
    pub body: String,
    pub query: String,
    pub ip: String,
    pub script_url: String,
    pub headers: Vec<(String, String)>,
    pub item: Uuid,
    pub request: Uuid,
}

#[derive(Clone, Debug)]
pub struct InboundStatus {
    pub code: u16,
    pub raw: String,
    pub key: String,
    pub fault: &'static str,
    pub stored: bool,
}

#[derive(Clone, Debug)]
pub enum InboundOutcome {
    Status(InboundStatus),
    Accepted(StoredRequest),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentSet {
    Missing,
    Set { type_name: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Respond {
    Missing,
    Ignored,
    Sent { body: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderRead {
    pub value: String,
    pub found: bool,
}

/// Object fields `GetEvents` reads when the part is still in the scene.
#[derive(Clone, Debug)]
pub struct PartView {
    pub name: String,
    pub id: Uuid,
    pub owner: Uuid,
    pub region: String,
    pub world_x: u32,
    pub world_y: u32,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub rotation: [f32; 4],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ready {
    pub code: i32,
    pub body: String,
    pub content_type: String,
    pub origin: bool,
    pub headers: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Poll {
    Empty,
    Timeout,
    Ready(Ready),
}

struct RequestData {
    headers: Vec<(String, String)>,
    response_code: i32,
    response_body: String,
    response_type: String,
    request_done: bool,
    start: i32,
    response_sent: bool,
}

struct UrlData {
    host_id: Uuid,
    group_id: Uuid,
    item_id: Uuid,
    url: String,
    code: Uuid,
    ssl: bool,
    scene: bool,
    allow_xss: bool,
    requests: HashMap<Uuid, RequestData>,
}

/// The region URL map. `new` refuses an oversized host or a total above
/// [`URL_CAP`]. A negative total is kept: the pin then denies every grant.
pub struct UrlModule {
    enabled: bool,
    error: String,
    host: String,
    http_port: u32,
    https_port: u32,
    total: i32,
    shard: String,
    user_agent: String,
    urls: HashMap<String, UrlData>,
    requests: HashMap<Uuid, String>,
    counts: HashMap<Uuid, i32>,
}

impl UrlModule {
    pub fn new(config: UrlConfig) -> Result<Self, Bound> {
        bound_len(
            &config.host,
            HOST_BYTE_CAP,
            ferroan_diag::LSL_HTTP_HOST_BYTES,
            Bound::Host,
        )?;
        bound_len(
            &config.shard,
            VALUE_BYTE_CAP,
            ferroan_diag::LSL_HTTP_VALUE_BYTES,
            Bound::Value,
        )?;
        bound_len(
            &config.user_agent,
            VALUE_BYTE_CAP,
            ferroan_diag::LSL_HTTP_VALUE_BYTES,
            Bound::Value,
        )?;
        if config.total_urls > URL_CAP {
            refuse(
                ferroan_diag::LSL_HTTP_URLS,
                Kind::Hard,
                URL_CAP as u64,
                config.total_urls as u64,
                ROUTE,
            );
            return Err(Bound::Urls);
        }
        Ok(Self {
            enabled: config.enabled,
            error: config.error,
            host: config.host,
            http_port: config.http_port,
            https_port: config.https_port,
            total: config.total_urls,
            shard: config.shard,
            user_agent: config.user_agent,
            urls: HashMap::new(),
            requests: HashMap::new(),
            counts: HashMap::new(),
        })
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn error(&self) -> &str {
        &self.error
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn http_port(&self) -> u32 {
        self.http_port
    }

    pub fn https_port(&self) -> u32 {
        self.https_port
    }

    pub fn total_urls(&self) -> i32 {
        self.total
    }

    pub fn shard(&self) -> &str {
        &self.shard
    }

    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    pub fn free_urls(&self) -> i32 {
        self.total.wrapping_sub(self.urls.len() as i32)
    }

    pub fn url_count(&self, group: Uuid) -> i32 {
        if !self.enabled {
            return 0;
        }
        self.counts.get(&group).copied().unwrap_or(0)
    }

    pub fn request_url(&mut self, ask: UrlAsk) -> UrlOutcome {
        self.grant(ask, false)
    }

    pub fn request_secure_url(&mut self, ask: UrlAsk) -> UrlOutcome {
        self.grant(ask, true)
    }

    pub fn release_url(&mut self, url: &str) -> Result<Released, Bound> {
        bound_len(
            url,
            URL_BYTE_CAP,
            ferroan_diag::LSL_HTTP_URL_BYTES,
            Bound::Url,
        )?;
        let key = url.trim_end_matches('/').to_owned();
        if !self.urls.contains_key(&key) {
            return Ok(Released {
                removed: false,
                free: self.free_urls(),
                handler: None,
            });
        }
        let handler = self.detach(&key);
        Ok(Released {
            removed: true,
            free: self.free_urls(),
            handler,
        })
    }

    pub fn http_content_type(
        &mut self,
        request: Uuid,
        type_name: &str,
    ) -> Result<ContentSet, Bound> {
        bound_len(
            type_name,
            VALUE_BYTE_CAP,
            ferroan_diag::LSL_HTTP_VALUE_BYTES,
            Bound::Value,
        )?;
        let Some(key) = self.requests.get(&request).cloned() else {
            return Ok(ContentSet::Missing);
        };
        let Some(url) = self.urls.get_mut(&key) else {
            return Ok(ContentSet::Missing);
        };
        let Some(data) = url.requests.get_mut(&request) else {
            return Ok(ContentSet::Missing);
        };
        data.response_type = type_name.to_owned();
        Ok(ContentSet::Set {
            type_name: type_name.to_owned(),
        })
    }

    pub fn http_response(
        &mut self,
        request: Uuid,
        status: i32,
        body: &str,
    ) -> Result<Respond, Bound> {
        bound_len(
            body,
            BODY_BYTE_CAP,
            ferroan_diag::LSL_HTTP_BODY_BYTES,
            Bound::Body,
        )?;
        let Some(key) = self.requests.get(&request).cloned() else {
            return Ok(Respond::Missing);
        };
        let Some(url) = self.urls.get_mut(&key) else {
            return Ok(Respond::Missing);
        };
        let Some(data) = url.requests.get_mut(&request) else {
            return Ok(Respond::Ignored);
        };
        if data.response_sent {
            return Ok(Respond::Ignored);
        }
        let response = wrapped_body(&data.response_type, &data.headers, body);
        data.response_code = status;
        data.response_body = response.clone();
        data.request_done = true;
        data.response_sent = true;
        Ok(Respond::Sent { body: response })
    }

    pub fn http_header(&self, request: Uuid, name: &str) -> Result<HeaderRead, Bound> {
        bound_len(
            name,
            VALUE_BYTE_CAP,
            ferroan_diag::LSL_HTTP_VALUE_BYTES,
            Bound::Value,
        )?;
        let lookup = name.to_ascii_lowercase();
        let Some(key) = self.requests.get(&request) else {
            return Ok(HeaderRead {
                value: String::new(),
                found: false,
            });
        };
        let Some(url) = self.urls.get(key) else {
            return Ok(HeaderRead {
                value: String::new(),
                found: false,
            });
        };
        let Some(data) = url.requests.get(&request) else {
            return Ok(HeaderRead {
                value: String::new(),
                found: false,
            });
        };
        if let Some((_, value)) = data.headers.iter().find(|(key, _)| key == &lookup) {
            return Ok(HeaderRead {
                value: value.clone(),
                found: true,
            });
        }
        Ok(HeaderRead {
            value: String::new(),
            found: false,
        })
    }

    pub fn inbound(&mut self, call: Inbound) -> Result<InboundOutcome, Bound> {
        let (path, query) = split_target(&call.url);
        bound_len(
            &path,
            URL_BYTE_CAP,
            ferroan_diag::LSL_HTTP_URL_BYTES,
            Bound::Url,
        )?;
        bound_len(
            &query,
            QUERY_BYTE_CAP,
            ferroan_diag::LSL_HTTP_QUERY_BYTES,
            Bound::Query,
        )?;
        if utf16_len(&path) < PATH_MARK {
            return Ok(status(400, path, String::new(), "", false));
        }
        if path.contains("lslhttps") && self.https_port == 0 {
            return Ok(status(400, path, String::new(), "https", false));
        }
        let (uri_tmp, path_info) = split_mark(&path);
        let secure = path.contains("lslhttps");
        let key = self.url_key(secure, &uri_tmp);
        let (item, script_url) = {
            let Some(url) = self.urls.get(&key) else {
                return Ok(status(404, path, key, "", false));
            };
            (url.item_id, url.url.clone())
        };
        let headers = self.stored_headers(&call, &query, &path_info, &script_url)?;
        if self.requests.contains_key(&call.request) {
            return Ok(status(400, path, key, "duplicate", true));
        }
        if self.requests.len() >= REQUEST_CAP {
            refuse(
                ferroan_diag::LSL_HTTP_REQUESTS,
                Kind::Hard,
                REQUEST_CAP as u64,
                (self.requests.len() + 1) as u64,
                ROUTE,
            );
            return Err(Bound::Requests);
        }
        if call.body.len() > BODY_BYTE_CAP {
            refuse(
                ferroan_diag::LSL_HTTP_BODY_BYTES,
                Kind::Hard,
                BODY_BYTE_CAP as u64,
                call.body.len() as u64,
                ROUTE,
            );
            return Err(Bound::Body);
        }
        let data = RequestData {
            headers: headers.clone(),
            response_code: 0,
            response_body: String::new(),
            response_type: "text/plain".to_owned(),
            request_done: false,
            start: call.tick,
            response_sent: false,
        };
        if let Some(url) = self.urls.get_mut(&key) {
            url.requests.insert(call.request, data);
        }
        self.requests.insert(call.request, key.clone());
        if call.length_fault {
            return Ok(status(400, path, key, "length", true));
        }
        let body = String::from_utf8_lossy(&call.body).into_owned();
        let query_text = headers
            .iter()
            .find(|(name, _)| name == "x-query-string")
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        let ip = headers
            .iter()
            .find(|(name, _)| name == "x-remote-ip")
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        Ok(InboundOutcome::Accepted(StoredRequest {
            raw: path,
            path_info,
            key,
            method: call.method,
            body,
            query: query_text,
            ip,
            script_url,
            headers,
            item,
            request: call.request,
        }))
    }

    pub fn has_events(&self, request: Uuid, now: i32) -> bool {
        let Some(data) = self.request(request) else {
            return false;
        };
        if elapsed(now, data.start) > POLL_MS {
            return true;
        }
        data.request_done
    }

    pub fn no_events(&mut self, request: Uuid, now: i32) -> Poll {
        let Some(start) = self.request(request).map(|data| data.start) else {
            return Poll::Empty;
        };
        if elapsed(now, start) < POLL_MS {
            return Poll::Empty;
        }
        self.drop_request(request);
        Poll::Timeout
    }

    pub fn get_events(
        &mut self,
        request: Uuid,
        now: i32,
        part: Option<&PartView>,
    ) -> Result<Poll, Bound> {
        if let Some(part) = part {
            bound_len(
                &part.name,
                VALUE_BYTE_CAP,
                ferroan_diag::LSL_HTTP_VALUE_BYTES,
                Bound::Value,
            )?;
            bound_len(
                &part.region,
                VALUE_BYTE_CAP,
                ferroan_diag::LSL_HTTP_VALUE_BYTES,
                Bound::Value,
            )?;
        }
        let Some(data) = self.request(request) else {
            return Ok(Poll::Empty);
        };
        let timed_out = elapsed(now, data.start) > POLL_MS;
        if !data.request_done && !timed_out {
            return Ok(Poll::Empty);
        }
        let done = data.request_done;
        let code = data.response_code;
        let body = data.response_body.clone();
        let content_type = data.response_type.clone();
        let key = self.requests.get(&request).cloned().unwrap_or_default();
        let snap = self.urls.get(&key).map(|url| UrlSnap {
            ssl: url.ssl,
            scene: url.scene,
            allow_xss: url.allow_xss,
        });
        self.drop_request(request);
        if timed_out || !done {
            return Ok(Poll::Timeout);
        }
        let Some(snap) = snap else {
            return Ok(Poll::Timeout);
        };
        Ok(Poll::Ready(Ready {
            code,
            body,
            content_type,
            origin: snap.allow_xss,
            headers: self.event_headers(&snap, part),
        }))
    }

    pub fn drop_request(&mut self, request: Uuid) -> bool {
        let Some(key) = self.requests.remove(&request) else {
            return false;
        };
        if let Some(url) = self.urls.get_mut(&key) {
            url.requests.remove(&request);
        }
        true
    }

    pub fn script_removed(&mut self, item: Uuid) -> usize {
        let keys = self.keys_where(|url| url.item_id == item);
        for key in keys {
            self.detach(&key);
        }
        self.urls.len()
    }

    pub fn object_removed(&mut self, host: Uuid) -> usize {
        let keys = self.keys_where(|url| url.host_id == host);
        for key in keys {
            self.detach(&key);
        }
        self.urls.len()
    }

    fn grant(&mut self, ask: UrlAsk, secure: bool) -> UrlOutcome {
        if !self.enabled {
            return self.denied(ask, self.error.clone());
        }
        if secure && self.https_port == 0 {
            return self.denied(ask, String::new());
        }
        if self.urls.len() as i32 >= self.total {
            return self.denied(ask, "Too many URLs already open".to_owned());
        }
        let (scheme, port, prefix) = if secure {
            ("https", self.https_port, "/lslhttps/")
        } else {
            ("http", self.http_port, "/lslhttp/")
        };
        let code = ask.code;
        let host = &self.host;
        let url = format!("{scheme}://{host}:{port}{prefix}{code}");
        let allow_xss = matches!(ask.xss, AllowXss::Set);
        let data = UrlData {
            host_id: ask.host,
            group_id: ask.group,
            item_id: ask.item,
            url: url.clone(),
            code,
            ssl: secure,
            scene: ask.scene,
            allow_xss,
            requests: HashMap::new(),
        };
        self.bump(ask.group, 1);
        self.urls.insert(url.clone(), data);
        UrlOutcome::Granted(Granted {
            code,
            item: ask.item,
            free: self.free_urls(),
            allow_xss,
            handler: format!("{prefix}{code}"),
            event_url: format!("{url}/"),
        })
    }

    fn denied(&self, ask: UrlAsk, reason: String) -> UrlOutcome {
        UrlOutcome::Denied {
            code: ask.code,
            item: ask.item,
            free: self.free_urls(),
            reason,
        }
    }

    fn stored_headers(
        &self,
        call: &Inbound,
        query: &str,
        path_info: &str,
        script_url: &str,
    ) -> Result<Vec<(String, String)>, Bound> {
        let incoming = collect_headers(&call.headers)?;
        let query_text = query_header(query);
        bound_len(
            &query_text,
            VALUE_BYTE_CAP,
            ferroan_diag::LSL_HTTP_VALUE_BYTES,
            Bound::Value,
        )?;
        bound_len(
            path_info,
            VALUE_BYTE_CAP,
            ferroan_diag::LSL_HTTP_VALUE_BYTES,
            Bound::Value,
        )?;
        let ip = format_ip(&call.remote);
        let mut headers = incoming;
        set_header(&mut headers, "x-query-string", query_text);
        set_header(&mut headers, "x-remote-ip", ip);
        set_header(&mut headers, "x-path-info", path_info.to_owned());
        set_header(&mut headers, "x-script-url", script_url.to_owned());
        Ok(headers)
    }

    fn url_key(&self, secure: bool, uri_tmp: &str) -> String {
        let host = &self.host;
        if secure {
            let port = self.https_port;
            format!("https://{host}:{port}{uri_tmp}")
        } else {
            let port = self.http_port;
            format!("http://{host}:{port}{uri_tmp}")
        }
    }

    fn request(&self, id: Uuid) -> Option<&RequestData> {
        let key = self.requests.get(&id)?;
        self.urls.get(key)?.requests.get(&id)
    }

    fn event_headers(&self, snap: &UrlSnap, part: Option<&PartView>) -> Vec<(String, String)> {
        let mut headers = Vec::new();
        if snap.scene
            && let Some(part) = part
        {
            headers.push(("X-SecondLife-Object-Name".to_owned(), part.name.clone()));
            headers.push(("X-SecondLife-Object-Key".to_owned(), part.id.to_string()));
            let region = &part.region;
            let world_x = part.world_x;
            let world_y = part.world_y;
            headers.push((
                "X-SecondLife-Region".to_owned(),
                format!("{region} ({world_x}, {world_y})"),
            ));
            headers.push((
                "X-SecondLife-Local-Position".to_owned(),
                format_vec3(part.position),
            ));
            headers.push((
                "X-SecondLife-Local-Velocity".to_owned(),
                format_vec3(part.velocity),
            ));
            headers.push((
                "X-SecondLife-Local-Rotation".to_owned(),
                format_vec4(part.rotation),
            ));
            headers.push(("X-SecondLife-Owner-Key".to_owned(), part.owner.to_string()));
        }
        if !blank(&self.shard) {
            headers.push(("X-SecondLife-Shard".to_owned(), self.shard.clone()));
        }
        if !blank(&self.user_agent) {
            headers.push(("User-Agent".to_owned(), self.user_agent.clone()));
        }
        if snap.ssl {
            headers.push(("Accept-CH".to_owned(), "UA".to_owned()));
        }
        headers
    }

    fn keys_where(&self, pred: impl Fn(&UrlData) -> bool) -> Vec<String> {
        self.urls
            .iter()
            .filter(|(_, url)| pred(url))
            .map(|(key, _)| key.clone())
            .collect()
    }

    fn detach(&mut self, key: &str) -> Option<String> {
        let (code, ssl, group, ids) = {
            let url = self.urls.get(key)?;
            let ids: Vec<Uuid> = url.requests.keys().copied().collect();
            (url.code, url.ssl, url.group_id, ids)
        };
        let handler = if ssl {
            format!("/lslhttps/{code}")
        } else {
            format!("/lslhttp/{code}")
        };
        for id in ids {
            self.requests.remove(&id);
        }
        self.bump(group, -1);
        self.urls.remove(key);
        Some(handler)
    }

    fn bump(&mut self, group: Uuid, delta: i32) {
        let count = self.counts.entry(group).or_insert(0);
        *count = count.wrapping_add(delta);
        if *count <= 0 {
            self.counts.remove(&group);
        }
    }
}

struct UrlSnap {
    ssl: bool,
    scene: bool,
    allow_xss: bool,
}

fn status(
    code: u16,
    raw: String,
    key: String,
    fault: &'static str,
    stored: bool,
) -> InboundOutcome {
    InboundOutcome::Status(InboundStatus {
        code,
        raw,
        key,
        fault,
        stored,
    })
}

fn bound_len(text: &str, cap: usize, id: &'static str, bound: Bound) -> Result<(), Bound> {
    if text.len() <= cap {
        return Ok(());
    }
    refuse(id, Kind::Hard, cap as u64, text.len() as u64, ROUTE);
    Err(bound)
}

fn collect_headers(pairs: &[(String, String)]) -> Result<Vec<(String, String)>, Bound> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (name, value) in pairs {
        if name.is_empty() {
            continue;
        }
        bound_len(
            name,
            VALUE_BYTE_CAP,
            ferroan_diag::LSL_HTTP_VALUE_BYTES,
            Bound::Value,
        )?;
        bound_len(
            value,
            VALUE_BYTE_CAP,
            ferroan_diag::LSL_HTTP_VALUE_BYTES,
            Bound::Value,
        )?;
        if let Some((_, slot)) = out
            .iter_mut()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
        {
            slot.push(',');
            slot.push_str(value);
            if slot.len() > VALUE_BYTE_CAP {
                refuse(
                    ferroan_diag::LSL_HTTP_VALUE_BYTES,
                    Kind::Hard,
                    VALUE_BYTE_CAP as u64,
                    slot.len() as u64,
                    ROUTE,
                );
                return Err(Bound::Value);
            }
        } else if out.len() >= HEADER_COUNT_CAP {
            refuse(
                ferroan_diag::LSL_HTTP_HEADER_COUNT,
                Kind::Hard,
                HEADER_COUNT_CAP as u64,
                (out.len() + 1) as u64,
                ROUTE,
            );
            return Err(Bound::HeaderCount);
        } else {
            out.push((name.clone(), value.clone()));
        }
    }
    Ok(out)
}

fn set_header(headers: &mut Vec<(String, String)>, name: &str, value: String) {
    if let Some((_, slot)) = headers.iter_mut().find(|(key, _)| key == name) {
        *slot = value;
    } else {
        headers.push((name.to_owned(), value));
    }
}

fn wrapped_body(response_type: &str, headers: &[(String, String)], body: &str) -> String {
    if response_type != "text/plain" {
        return body.to_owned();
    }
    let Some((_, value)) = headers.iter().find(|(key, _)| key == "user-agent") else {
        return body.to_owned();
    };
    if value.to_ascii_lowercase().contains("msie") {
        let encoded = html_encode(body);
        format!("<html>{encoded}</html>")
    } else {
        body.to_owned()
    }
}

fn elapsed(now: i32, start: i32) -> i32 {
    now.wrapping_sub(start)
}

fn blank(text: &str) -> bool {
    text.chars().all(char::is_whitespace)
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn split_target(url: &str) -> (String, String) {
    let Some(rest) = url.split_once("://").map(|(_, rest)| rest) else {
        return (url.to_owned(), String::new());
    };
    let Some(slash) = rest.find('/') else {
        return ("/".to_owned(), String::new());
    };
    let path_and_more = &rest[slash..];
    let no_frag = path_and_more.split('#').next().unwrap_or(path_and_more);
    if let Some((path, query)) = no_frag.split_once('?') {
        (path.to_owned(), format!("?{query}"))
    } else {
        (no_frag.to_owned(), String::new())
    }
}

fn split_mark(path: &str) -> (String, String) {
    match utf16_find(path, '/', PATH_MARK) {
        Some(pos) => split_utf16(path, pos),
        None => (path.to_owned(), String::new()),
    }
}

fn utf16_find(text: &str, needle: char, from: usize) -> Option<usize> {
    let mut units = 0;
    for ch in text.chars() {
        if units >= from && ch == needle {
            return Some(units);
        }
        units += ch.len_utf16();
    }
    None
}

fn split_utf16(text: &str, at: usize) -> (String, String) {
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units >= at {
            return (text[..byte].to_owned(), text[byte..].to_owned());
        }
        units += ch.len_utf16();
    }
    (text.to_owned(), String::new())
}

/// .NET custom format `0.000000` for a `float`.
///
/// A finite value is rounded to 7 significant digits, then to 6 decimal
/// places, half away from zero. Non-finite values use the en-US symbols.
pub fn format_fixed6(value: f32) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-∞".to_owned()
        } else {
            "∞".to_owned()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0.000000".to_owned()
        } else {
            "0.000000".to_owned()
        };
    }
    let neg = value.is_sign_negative();
    let Some((digits, exponent)) = seven_digits(value.abs()) else {
        return if neg {
            "-0.000000".to_owned()
        } else {
            "0.000000".to_owned()
        };
    };
    place_fixed6(neg, digits, exponent)
}

/// Seven significant digits of a positive finite `f32`, as `{:.6e}` rounds them.
fn seven_digits(abs: f32) -> Option<([u8; 7], i32)> {
    let text = format!("{abs:.6e}");
    let (mantissa, exponent) = text.split_once('e')?;
    let exponent: i32 = exponent.parse().ok()?;
    let bytes = mantissa.as_bytes();
    if bytes.len() != 8 || bytes[1] != b'.' || !bytes[0].is_ascii_digit() {
        return None;
    }
    let mut digits = [0u8; 7];
    digits[0] = bytes[0] - b'0';
    for (slot, byte) in digits[1..].iter_mut().zip(bytes[2..].iter()) {
        if !byte.is_ascii_digit() {
            return None;
        }
        *slot = byte - b'0';
    }
    Some((digits, exponent))
}

fn place_fixed6(neg: bool, digits: [u8; 7], exponent: i32) -> String {
    let (integer, frac) = if exponent >= 6 {
        let mut integer = String::new();
        push_digits(&mut integer, &digits);
        let extra = usize::try_from(exponent - 6).unwrap_or(0);
        for _ in 0..extra {
            integer.push('0');
        }
        (integer, [0u8; 6])
    } else if exponent >= 0 {
        let head = (exponent + 1) as usize;
        let mut integer = String::new();
        push_digits(&mut integer, &digits[..head]);
        let mut frac = [0u8; 6];
        for (slot, digit) in frac.iter_mut().zip(digits[head..].iter()) {
            *slot = *digit;
        }
        (integer, frac)
    } else {
        let lead = usize::try_from(-exponent - 1).unwrap_or(usize::MAX);
        let mut frac = [0u8; 6];
        let mut integer = "0".to_owned();
        if lead < 6 {
            let take = 6 - lead;
            frac[lead..lead + take].copy_from_slice(&digits[..take]);
            if round_away(&digits, take) && bump_frac(&mut frac) {
                integer = "1".to_owned();
            }
        } else if lead == 6 && round_away(&digits, 0) {
            frac[5] = 1;
        }
        (integer, frac)
    };
    let mut out = String::new();
    if neg {
        out.push('-');
    }
    out.push_str(&integer);
    out.push('.');
    push_digits(&mut out, &frac);
    out
}

fn push_digits(out: &mut String, digits: &[u8]) {
    for digit in digits {
        out.push(char::from(b'0' + digit));
    }
}

fn round_away(digits: &[u8], at: usize) -> bool {
    digits.get(at).is_some_and(|digit| *digit >= 5)
}

fn bump_frac(frac: &mut [u8; 6]) -> bool {
    for digit in frac.iter_mut().rev() {
        if *digit < 9 {
            *digit += 1;
            return false;
        }
        *digit = 0;
    }
    true
}

fn format_vec3(value: [f32; 3]) -> String {
    format!(
        "({}, {}, {})",
        format_fixed6(value[0]),
        format_fixed6(value[1]),
        format_fixed6(value[2])
    )
}

fn format_vec4(value: [f32; 4]) -> String {
    format!(
        "({}, {}, {}, {})",
        format_fixed6(value[0]),
        format_fixed6(value[1]),
        format_fixed6(value[2]),
        format_fixed6(value[3])
    )
}

/// `System.Web.HttpUtility.HtmlEncode` on the characters the fixture sends.
pub fn html_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            ch if (160..=255).contains(&(ch as u32)) => {
                out.push_str("&#");
                out.push_str(&u32::from(ch).to_string());
                out.push(';');
            }
            ch => out.push(ch),
        }
    }
    out
}

fn format_ip(text: &str) -> String {
    format_v4(text).unwrap_or_else(|| text.to_owned())
}

fn format_v4(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value: u16 = part.parse().ok()?;
        if value > 255 {
            return None;
        }
        octets[index] = value as u8;
    }
    let addr = Ipv4Addr::new(octets[0], octets[1], octets[2], octets[3]);
    Some(addr.to_string())
}

struct QueryItem {
    name: Option<String>,
    value: String,
}

fn query_header(query: &str) -> String {
    if query.is_empty() {
        return String::new();
    }
    let items = merge_query(parse_query(query));
    if items.is_empty() {
        return String::new();
    }
    let mut sb = String::new();
    for item in &items {
        let empty_name = item.name.as_ref().is_none_or(String::is_empty);
        if empty_name {
            sb.push_str(&item.value);
            sb.push('&');
        } else if let Some(name) = &item.name {
            sb.push_str(name);
            sb.push('=');
            sb.push_str(&item.value);
            sb.push('&');
        }
    }
    if sb.len() > 1 {
        sb.pop();
    }
    sb
}

fn parse_query(query: &str) -> Vec<QueryItem> {
    let bytes = query.as_bytes();
    let mut index = if bytes.first() == Some(&b'?') { 1 } else { 0 };
    let mut items = Vec::new();
    while index < bytes.len() {
        let start = index;
        let mut eq = None;
        while index < bytes.len() && bytes[index] != b'&' {
            if bytes[index] == b'=' && eq.is_none() {
                eq = Some(index);
            }
            index += 1;
        }
        let (name, value) = if let Some(eq) = eq {
            (
                Some(url_decode(&query[start..eq])),
                url_decode(&query[eq + 1..index]),
            )
        } else {
            (None, url_decode(&query[start..index]))
        };
        items.push(QueryItem { name, value });
        if index + 1 == bytes.len() && bytes[index] == b'&' {
            items.push(QueryItem {
                name: None,
                value: String::new(),
            });
        }
        if index < bytes.len() {
            index += 1;
        }
    }
    items
}

fn merge_query(items: Vec<QueryItem>) -> Vec<QueryItem> {
    let mut out: Vec<QueryItem> = Vec::new();
    for item in items {
        let found = out
            .iter_mut()
            .position(|existing| match (&existing.name, &item.name) {
                (None, None) => true,
                (Some(left), Some(right)) => ordinal_ignore_eq(left, right),
                _ => false,
            });
        if let Some(index) = found {
            out[index].value.push(',');
            out[index].value.push_str(&item.value);
        } else {
            out.push(item);
        }
    }
    out
}

/// `HttpUtility.ParseQueryString` compares names with `StringComparer.OrdinalIgnoreCase`.
/// That comparer uppercases one UTF-16 unit at a time and does not expand a unit
/// (`ß` stays `ß`). The stored name is the first spelling.
fn ordinal_ignore_eq(left: &str, right: &str) -> bool {
    OrdinalUnits::new(left).eq(OrdinalUnits::new(right))
}

struct OrdinalUnits<'a> {
    chars: std::str::Chars<'a>,
    extra: Option<u16>,
}

impl<'a> OrdinalUnits<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            chars: text.chars(),
            extra: None,
        }
    }
}

impl Iterator for OrdinalUnits<'_> {
    type Item = u16;

    fn next(&mut self) -> Option<u16> {
        if let Some(unit) = self.extra.take() {
            return Some(unit);
        }
        let ch = self.chars.next()?;
        let value = u32::from(ch);
        if value > 0xFFFF {
            let shifted = value - 0x10000;
            self.extra = Some(0xDC00 + (shifted & 0x3FF) as u16);
            return Some(0xD800 + ((shifted >> 10) as u16));
        }
        Some(simple_upper_unit(ch))
    }
}

fn simple_upper_unit(ch: char) -> u16 {
    if ch.is_ascii_lowercase() {
        return u16::from(ch as u8 - b'a' + b'A');
    }
    if ch.is_ascii() {
        return ch as u16;
    }
    let mut folded = ch.to_uppercase();
    let Some(first) = folded.next() else {
        return ch as u16;
    };
    if folded.next().is_some() || u32::from(first) > 0xFFFF {
        return ch as u16;
    }
    first as u16
}

fn hex_byte(hi: u8, lo: u8) -> Option<u8> {
    Some(hex_digit(hi)? << 4 | hex_digit(lo)?)
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn url_decode(text: &str) -> String {
    let raw = text.as_bytes();
    let mut bytes = Vec::with_capacity(raw.len());
    let mut index = 0;
    while index < raw.len() {
        match raw[index] {
            b'+' => {
                bytes.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < raw.len() => {
                if let Some(value) = hex_byte(raw[index + 1], raw[index + 2]) {
                    bytes.push(value);
                    index += 3;
                } else {
                    bytes.push(b'%');
                    index += 1;
                }
            }
            byte => {
                bytes.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

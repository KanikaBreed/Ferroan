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
//   Source/OpenSim.Region.CoreModules/Scripting/HttpRequest/HttpRequestModule.cs
//   Source/OpenSim.Framework/OutboundUrlFilter.cs
//   Source/OpenSim.Region.Framework/Interfaces/IHttpRequests.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// and
//   src/libraries/Common/src/System/Net/IPv4AddressHelper.Common.cs
//   (ParseNonCanonical)
//   dotnet/runtime v10.0.14
//
// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// The IPv4 parser remains available under the MIT license. The Tranquillity
// port remains available under BSD-3-Clause. Both form part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause AND MIT

//! Outbound script HTTP: the request module.
//!
//! The script call stays on a later row. This module is the client that call
//! uses: parameter flags, the prim and owner throttles, the request that would
//! be sent, and redirect decisions. Name lookup is injected. Nothing is opened
//! on the network.
//!
//! The URL filter is [`ferroan-outbound`](../../../crates/ferroan-outbound/README.md),
//! which Q602 moved here out of this file so that `ferroan-modules` can ask the
//! same question about a dynamic texture's `Image` URL without depending on the
//! region binary. The re-export below keeps every name this module and its
//! tests already use, so the filter has one implementation and the request
//! module's behaviour is unchanged. The redirect and proxy helpers stayed: they
//! are about a request's `Location`, not about the filter.

use std::collections::{BTreeMap, VecDeque};

use ferroan_diag::{Kind, refuse};
use uuid::Uuid;

pub use ferroan_outbound::{
    Bound, DEFAULT_BLACKLIST, Dns, FILTER_ENTRY_CAP, Filter, HOST_BYTE_CAP, IpAnswer, ParsedList,
    ROUTE, TICKS_PER_SECOND, UrlParts, VALUE_BYTE_CAP, allowed_answers, as_v4, cidr_contains,
    explain_list, format_v4, parse_absolute_url, parse_http_url, parse_ip_answer, parse_v4,
};

/// Pin default `[Network] HttpBodyMaxLenMAX` (`HttpRequestModule.cs` 72).
pub const REQUEST_BYTE_DEFAULT: i32 = 16_384;
/// Ferroan cap. The pin does not limit a request URL.
pub const URL_BYTE_CAP: usize = 8_192;
/// Ferroan cap. The pin does not limit header count.
pub const HEADER_COUNT_CAP: usize = 64;
/// Ferroan cap. The pin does not limit the parameter list.
pub const PARAMETER_CAP: usize = 64;
/// Ferroan cap. The pin does not limit pending requests.
pub const PENDING_CAP: usize = 4_096;
/// Ferroan cap. The pin does not limit throttle keys.
pub const THROTTLE_KEY_CAP: usize = 4_096;

const HTTP_METHOD: i32 = 0;
const HTTP_MIMETYPE: i32 = 1;
const HTTP_BODY_MAXLENGTH: i32 = 2;
const HTTP_VERIFY_CERT: i32 = 3;
const HTTP_VERBOSE_THROTTLE: i32 = 4;
const HTTP_CUSTOM_HEADER: i32 = 5;
const HTTP_PRAGMA_NO_CACHE: i32 = 6;

const CONTENT_HEADERS: [&str; 10] = [
    "Content-Disposition",
    "Content-Encoding",
    "Content-Language",
    "Content-Length",
    "Content-Location",
    "Content-MD5",
    "Content-Range",
    "Content-Type",
    "Expires",
    "Last-Modified",
];

/// Numbers the shared clients keep. Redirects stay off. No socket is built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClientSettings {
    pub timeout_ms: i32,
    pub max_connections: i32,
    pub body_max: i32,
    pub response_buffer: i32,
    pub allow_auto_redirect: bool,
    pub expect_continue: bool,
    pub connection_close: bool,
}

/// Identity `StartHttpRequest` stores on the queued request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartWho {
    pub id: Uuid,
    pub local: u32,
    pub item: Uuid,
}

/// Where a connect callback would go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connect {
    Address(u32),
    Refused(String),
    Proxy,
}

/// Parameter walk failed the way `int.Parse` or an empty header slot throws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    Throw,
    Mime,
    Bound(Bound),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Started {
    pub method: String,
    pub mime: String,
    pub max_len: i32,
    pub verify: bool,
    pub pragma: bool,
}

/// Headers a `SendRequest` would put on the message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Assembled {
    pub request: Vec<(String, String)>,
    pub content: Vec<(String, String)>,
}

/// One scripted response, or a redirect hop that is not completed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Apply {
    Redirect {
        url: String,
        redirects: i32,
    },
    Done {
        status: i32,
        body: String,
        times: u32,
    },
    Ignored,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completed {
    pub status: i32,
    pub body: String,
}

#[derive(Clone, Debug)]
struct Throttle {
    last: f64,
    control: f32,
}

#[derive(Clone, Debug)]
struct Pending {
    local: u32,
    item: Uuid,
    url: String,
    method: String,
    mime: String,
    max_len: i32,
    verify: bool,
    pragma: bool,
    headers: Vec<(String, String)>,
    body: String,
    redirects: i32,
    removed: bool,
}

/// Prim, verb, and certificate flag `SendRequest` reads off the queued request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inflight {
    pub local: u32,
    pub method: String,
    pub verify: bool,
}

/// The region HTTP request module and its outbound filter.
#[derive(Clone, Debug)]
pub struct ScriptHttp {
    settings: ClientSettings,
    prim_per_sec: f32,
    prim_burst: f32,
    owner_per_sec: f32,
    owner_burst: f32,
    filter: Filter,
    now_seconds: i64,
    prims: BTreeMap<u32, Throttle>,
    owners: BTreeMap<Uuid, Throttle>,
    pending: BTreeMap<Uuid, Pending>,
    completed: VecDeque<Completed>,
}

/// Configuration read once, the way `Initialise` reads it.
#[derive(Clone, Debug)]
pub struct HttpConfig {
    pub timeout_ms: i32,
    pub max_threads: i32,
    pub body_max: i32,
    pub prim_per_sec: f32,
    pub prim_burst: f32,
    pub owner_per_sec: f32,
    pub owner_burst: f32,
    pub blacklist: String,
    pub except: String,
    pub refresh_minutes: i32,
    pub now_seconds: i64,
}

impl HttpConfig {
    pub fn pin_defaults(now_seconds: i64) -> Self {
        Self {
            timeout_ms: 30_000,
            max_threads: 8,
            body_max: REQUEST_BYTE_DEFAULT,
            prim_per_sec: 1.0,
            prim_burst: 3.0,
            owner_per_sec: 25.0,
            owner_burst: 5.0,
            blacklist: DEFAULT_BLACKLIST.to_owned(),
            except: String::new(),
            refresh_minutes: 30,
            now_seconds,
        }
    }
}

impl ScriptHttp {
    pub fn new(config: HttpConfig, dns: &Dns) -> Result<Self, Bound> {
        let timeout_ms = clamp_timeout(config.timeout_ms);
        let body_max = config.body_max;
        let settings = ClientSettings {
            timeout_ms,
            max_connections: config.max_threads.min(10),
            body_max,
            response_buffer: body_max.saturating_mul(2),
            allow_auto_redirect: false,
            expect_continue: false,
            connection_close: true,
        };
        let now_ticks = config.now_seconds.saturating_mul(TICKS_PER_SECOND);
        let filter = Filter::new(
            &config.blacklist,
            &config.except,
            config.refresh_minutes,
            now_ticks,
            dns,
        )?;
        Ok(Self {
            settings,
            prim_per_sec: config.prim_per_sec,
            prim_burst: config.prim_burst,
            owner_per_sec: config.owner_per_sec,
            owner_burst: config.owner_burst,
            filter,
            now_seconds: config.now_seconds,
            prims: BTreeMap::new(),
            owners: BTreeMap::new(),
            pending: BTreeMap::new(),
            completed: VecDeque::new(),
        })
    }

    pub fn settings(&self) -> ClientSettings {
        self.settings
    }

    pub fn set_now(&mut self, now_seconds: i64) {
        self.now_seconds = now_seconds;
    }

    pub fn check_allowed(&mut self, url: &str, dns: &Dns) -> Option<bool> {
        let parts = parse_http_url(url)?;
        let now = self.now_seconds.saturating_mul(TICKS_PER_SECOND);
        self.filter.refresh(now, dns);
        let answers = match dns.lookup(&parts.host) {
            Ok(answers) => answers,
            Err(()) => return Some(true),
        };
        Some(allowed_answers(&self.filter, &answers, parts.port))
    }

    /// The `SendRemoteData` gate (XMLRPCModule.cs 385-389) over every absolute
    /// URI: `Uri.TryCreate(dest, UriKind.Absolute)` accepts any scheme, and
    /// `CheckAllowed` (OutboundUrlFilter.cs 432-463) then resolves `url.Host`
    /// and judges `url.Port` whatever they are, so `ftp://127.0.0.1/x` is
    /// refused like an http one. `None` answers the text `parse_absolute_url`
    /// does not judge, which the pin does not filter at this gate, and
    /// `Some(true)` is the lookup failure `CheckAllowed`'s catch allows. The
    /// http and https path is [`ScriptHttp::check_allowed`] with the scheme
    /// restriction lifted: the same authority parse and the same check.
    pub fn check_allowed_absolute(&mut self, url: &str, dns: &Dns) -> Option<bool> {
        let parts = parse_absolute_url(url)?;
        let now = self.now_seconds.saturating_mul(TICKS_PER_SECOND);
        self.filter.refresh(now, dns);
        let answers = match dns.lookup(&parts.host) {
            Ok(answers) => answers,
            Err(()) => return Some(true),
        };
        Some(allowed_answers(&self.filter, &answers, parts.port))
    }

    pub fn connect(
        &mut self,
        url: &str,
        via_host: Option<&str>,
        via_port: Option<u16>,
        dns: &Dns,
    ) -> Option<Connect> {
        let parts = parse_http_url(url)?;
        if let Some(via) = via_host {
            let port = via_port.unwrap_or(parts.port);
            if !goes_to_target(&parts, via, port) {
                return Some(Connect::Proxy);
            }
        }
        let now = self.now_seconds.saturating_mul(TICKS_PER_SECOND);
        self.filter.refresh(now, dns);
        let answers = dns.lookup(&parts.host).ok()?;
        for answer in answers {
            if !self.filter.address_allowed(answer, parts.port) {
                continue;
            }
            if let Some(ip) = as_v4(answer) {
                return Some(Connect::Address(ip));
            }
        }
        Some(Connect::Refused(format!(
            "Request to {} disallowed by filter",
            parts.host
        )))
    }

    /// `CheckThrottle`. The first sight of an owner uses the prim burst.
    pub fn check_throttle(&mut self, local: u32, owner: Uuid, at: f64) -> Result<bool, Bound> {
        let ret = if let Some(slot) = self.prims.get_mut(&local) {
            advance_prim(slot, at, self.prim_per_sec, self.prim_burst)
        } else {
            if self.prims.len() >= THROTTLE_KEY_CAP {
                self.prims.retain(|_, slot| {
                    !bucket_refilled(slot, at, self.prim_per_sec, self.prim_burst)
                });
            }
            if self.prims.len() >= THROTTLE_KEY_CAP {
                refuse(
                    ferroan_diag::SCRIPT_HTTP_THROTTLE_KEYS,
                    Kind::Hard,
                    THROTTLE_KEY_CAP as u64,
                    (self.prims.len() + 1) as u64,
                    ROUTE,
                );
                return Err(Bound::ThrottleKeys);
            }
            self.prims.insert(
                local,
                Throttle {
                    last: at,
                    control: self.prim_burst - 1.0,
                },
            );
            true
        };
        if !ret {
            return Ok(false);
        }
        if let Some(slot) = self.owners.get_mut(&owner) {
            return Ok(advance_owner(
                slot,
                at,
                self.owner_per_sec,
                self.owner_burst,
            ));
        }
        if self.owners.len() >= THROTTLE_KEY_CAP {
            self.owners
                .retain(|_, slot| !bucket_refilled(slot, at, self.owner_per_sec, self.owner_burst));
        }
        if self.owners.len() >= THROTTLE_KEY_CAP {
            refuse(
                ferroan_diag::SCRIPT_HTTP_THROTTLE_KEYS,
                Kind::Hard,
                THROTTLE_KEY_CAP as u64,
                (self.owners.len() + 1) as u64,
                ROUTE,
            );
            return Err(Bound::ThrottleKeys);
        }
        self.owners.insert(
            owner,
            Throttle {
                last: at,
                control: self.prim_burst - 1.0,
            },
        );
        Ok(true)
    }

    pub fn prim_control(&self, local: u32) -> Option<f32> {
        self.prims.get(&local).map(|slot| slot.control)
    }

    pub fn owner_control(&self, owner: Uuid) -> Option<f32> {
        self.owners.get(&owner).map(|slot| slot.control)
    }

    /// `MakeHttpRequest` returns `UUID.Zero`.
    pub fn make_http_request() -> Uuid {
        Uuid::nil()
    }

    pub fn start(
        &mut self,
        who: StartWho,
        url: &str,
        parameters: &[String],
        headers: &[(String, String)],
        body: &str,
    ) -> Result<Started, StartError> {
        self.bound_request(url, parameters, headers, body)?;
        let parsed = walk_parameters(parameters, self.settings.body_max)?;
        if self.pending.len() >= PENDING_CAP {
            refuse(
                ferroan_diag::SCRIPT_HTTP_PENDING,
                Kind::Hard,
                PENDING_CAP as u64,
                (self.pending.len() + 1) as u64,
                ROUTE,
            );
            return Err(StartError::Bound(Bound::Pending));
        }
        let started = Started {
            method: parsed.method.clone(),
            mime: parsed.mime.clone(),
            max_len: parsed.max_len,
            verify: parsed.verify,
            pragma: parsed.pragma,
        };
        self.pending.insert(
            who.id,
            Pending {
                local: who.local,
                item: who.item,
                url: url.to_owned(),
                method: parsed.method,
                mime: parsed.mime,
                max_len: parsed.max_len,
                verify: parsed.verify,
                pragma: parsed.pragma,
                headers: headers.to_vec(),
                body: body.to_owned(),
                redirects: 0,
                removed: false,
            },
        );
        Ok(started)
    }

    /// `LocalID`, `HttpMethod`, and `HttpVerifyCert` stored for `SendRequest`.
    pub fn inflight(&self, id: Uuid) -> Option<Inflight> {
        let pending = self.pending.get(&id)?;
        Some(Inflight {
            local: pending.local,
            method: pending.method.clone(),
            verify: pending.verify,
        })
    }

    pub fn assemble(&self, id: Uuid) -> Option<Assembled> {
        let pending = self.pending.get(&id)?;
        Some(assemble_request(pending))
    }

    pub fn apply_response(
        &mut self,
        id: Uuid,
        status: i32,
        location: Option<&str>,
        body: &str,
        content_length: Option<i64>,
        dns: &Dns,
    ) -> Option<Apply> {
        let removed = self.pending.get(&id).map(|item| item.removed)?;
        if removed {
            return Some(Apply::Ignored);
        }
        if is_redirect(status) {
            return Some(self.apply_redirect(id, location, dns));
        }
        // A missing status is the pin's final `Status == 0` arm: 499 and an empty body.
        if status == 0 {
            self.finish(id, 499, String::new(), 1);
            return Some(Apply::Done {
                status: 499,
                body: String::new(),
                times: 1,
            });
        }
        let max_len = self.pending.get(&id)?.max_len;
        let text = read_body(body.as_bytes(), content_length, max_len);
        self.finish(id, status, text.clone(), 1);
        Some(Apply::Done {
            status,
            body: text,
            times: 1,
        })
    }

    pub fn stop(&mut self, local: u32, item: Uuid, at: f64) -> bool {
        let ids: Vec<Uuid> = self
            .pending
            .iter()
            .filter_map(|(id, pending)| (pending.item == item).then_some(*id))
            .collect();
        for id in ids {
            if let Some(pending) = self.pending.get_mut(&id) {
                pending.removed = true;
            }
            self.pending.remove(&id);
        }
        let Some(slot) = self.prims.get(&local) else {
            return false;
        };
        let grown = f64::from(slot.control) + f64::from(self.owner_per_sec) * (at - slot.last);
        if grown >= f64::from(self.prim_burst) {
            self.prims.remove(&local);
            true
        } else {
            false
        }
    }

    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    pub fn next_completed(&mut self) -> Option<Completed> {
        self.completed.pop_front()
    }

    fn apply_redirect(&mut self, id: Uuid, location: Option<&str>, dns: &Dns) -> Apply {
        let redirects = self
            .pending
            .get(&id)
            .map(|item| item.redirects)
            .unwrap_or(0);
        if redirects >= 10 {
            let body = "Number of redirects exceeded max redirects".to_owned();
            self.finish(id, 499, body.clone(), 1);
            return Apply::Done {
                status: 499,
                body,
                times: 1,
            };
        }
        let Some(location) = location else {
            let body = "HTTP redirect code but no location header".to_owned();
            self.finish(id, 499, body.clone(), 1);
            return Apply::Done {
                status: 499,
                body,
                times: 1,
            };
        };
        let current = self
            .pending
            .get(&id)
            .map(|item| item.url.clone())
            .unwrap_or_default();
        let Some(current_parts) = parse_http_url(&current) else {
            let body = "HTTP redirect code but invalid location header".to_owned();
            self.finish(id, 499, body.clone(), 1);
            return Apply::Done {
                status: 499,
                body,
                times: 1,
            };
        };
        let Some(next) = join_location(&current_parts, location) else {
            let body = "HTTP redirect code but invalid location header".to_owned();
            self.finish(id, 499, body.clone(), 2);
            return Apply::Done {
                status: 499,
                body,
                times: 2,
            };
        };
        let allowed = self.check_allowed(&next.absolute, dns).unwrap_or(false);
        if !allowed {
            let body = format!("URL from HTTP redirect blocked: {}", next.absolute);
            self.finish(id, 499, body.clone(), 1);
            return Apply::Done {
                status: 499,
                body,
                times: 1,
            };
        }
        if let Some(pending) = self.pending.get_mut(&id) {
            pending.url = next.absolute.clone();
            pending.redirects += 1;
        }
        Apply::Redirect {
            url: next.absolute,
            redirects: redirects + 1,
        }
    }

    fn finish(&mut self, id: Uuid, status: i32, body: String, times: u32) {
        self.pending.remove(&id);
        for _ in 0..times {
            self.completed.push_back(Completed {
                status,
                body: body.clone(),
            });
        }
    }

    fn bound_request(
        &self,
        url: &str,
        parameters: &[String],
        headers: &[(String, String)],
        body: &str,
    ) -> Result<(), StartError> {
        if url.len() > URL_BYTE_CAP {
            refuse(
                ferroan_diag::SCRIPT_HTTP_URL_BYTES,
                Kind::Hard,
                URL_BYTE_CAP as u64,
                url.len() as u64,
                ROUTE,
            );
            return Err(StartError::Bound(Bound::Url));
        }
        let cap = u64::try_from(self.settings.body_max).unwrap_or(0);
        if body.len() as u64 > cap {
            refuse(
                ferroan_diag::SCRIPT_HTTP_REQUEST_BYTES,
                Kind::Hard,
                cap,
                body.len() as u64,
                ROUTE,
            );
            return Err(StartError::Bound(Bound::Request));
        }
        if parameters.len() > PARAMETER_CAP {
            refuse(
                ferroan_diag::SCRIPT_HTTP_PARAMETERS,
                Kind::Hard,
                PARAMETER_CAP as u64,
                parameters.len() as u64,
                ROUTE,
            );
            return Err(StartError::Bound(Bound::Parameters));
        }
        if headers.len() > HEADER_COUNT_CAP {
            refuse(
                ferroan_diag::SCRIPT_HTTP_HEADER_COUNT,
                Kind::Hard,
                HEADER_COUNT_CAP as u64,
                headers.len() as u64,
                ROUTE,
            );
            return Err(StartError::Bound(Bound::HeaderCount));
        }
        for value in parameters {
            bound_value(value)?;
        }
        for (name, value) in headers {
            bound_value(name)?;
            bound_value(value)?;
        }
        Ok(())
    }
}

fn bound_value(value: &str) -> Result<(), StartError> {
    if value.len() > VALUE_BYTE_CAP {
        refuse(
            ferroan_diag::SCRIPT_HTTP_VALUE_BYTES,
            Kind::Hard,
            VALUE_BYTE_CAP as u64,
            value.len() as u64,
            ROUTE,
        );
        return Err(StartError::Bound(Bound::Value));
    }
    Ok(())
}

fn clamp_timeout(timeout: i32) -> i32 {
    timeout.clamp(200, 60_000)
}

/// A bucket `CheckThrottle` would reset to `burst - 1` (`HttpRequestModule.cs` 299).
/// That is the same control a fresh key is stored with, so it can leave a full map.
fn bucket_refilled(slot: &Throttle, at: f64, per_sec: f32, burst: f32) -> bool {
    let add = (f64::from(per_sec) * (at - slot.last)) as f32;
    slot.control + add > burst
}

fn advance_prim(slot: &mut Throttle, at: f64, per_sec: f32, burst: f32) -> bool {
    let add = (f64::from(per_sec) * (at - slot.last)) as f32;
    slot.last = at;
    slot.control += add;
    if slot.control > burst {
        slot.control = burst - 1.0;
        true
    } else {
        let allowed = slot.control > 0.0;
        if allowed {
            slot.control -= 1.0;
        }
        allowed
    }
}

fn advance_owner(slot: &mut Throttle, at: f64, per_sec: f32, burst: f32) -> bool {
    let add = (f64::from(per_sec) * (at - slot.last)) as f32;
    slot.last = at;
    slot.control += add;
    if slot.control > burst {
        slot.control = burst - 1.0;
        true
    } else {
        let allowed = slot.control > 0.0;
        if allowed {
            slot.control -= 1.0;
        }
        allowed
    }
}

/// `HttpRequestMimeType.IsValid` (`IHttpRequests.cs` 55).
pub fn mime_valid(value: &str) -> bool {
    if value.is_empty() {
        return false;
    }
    for c in value.chars() {
        if is_control(c) && c != '\t' {
            return false;
        }
    }
    let chars: Vec<char> = value.chars().collect();
    let mut i = 0;
    if !skip_token(&chars, &mut i) || i >= chars.len() || chars[i] != '/' {
        return false;
    }
    i += 1;
    if !skip_token(&chars, &mut i) {
        return false;
    }
    while i < chars.len() && (chars[i] == ' ' || chars[i] == '\t') {
        i += 1;
    }
    i == chars.len() || chars[i] == ';'
}

fn is_control(c: char) -> bool {
    c <= '\u{1F}' || ('\u{7F}'..='\u{9F}').contains(&c)
}

fn skip_token(chars: &[char], i: &mut usize) -> bool {
    let start = *i;
    while *i < chars.len() && is_token(chars[*i]) {
        *i += 1;
    }
    *i > start
}

fn is_token(c: char) -> bool {
    c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c)
}

struct Parsed {
    method: String,
    mime: String,
    max_len: i32,
    verify: bool,
    pragma: bool,
}

fn walk_parameters(params: &[String], body_cap: i32) -> Result<Parsed, StartError> {
    let mut parsed = Parsed {
        method: "GET".to_owned(),
        mime: "text/plain;charset=utf-8".to_owned(),
        max_len: 2048,
        verify: true,
        pragma: false,
    };
    let mut i: isize = 0;
    let n = params.len() as isize;
    while i < n {
        let key_text = params.get(i as usize).ok_or(StartError::Throw)?;
        let key = parse_i32(key_text).ok_or(StartError::Throw)?;
        match key {
            HTTP_METHOD => {
                parsed.method = params
                    .get((i + 1) as usize)
                    .ok_or(StartError::Throw)?
                    .clone();
            }
            HTTP_MIMETYPE => {
                let value = params.get((i + 1) as usize).ok_or(StartError::Throw)?;
                if !mime_valid(value) {
                    return Err(StartError::Mime);
                }
                parsed.mime = value.clone();
            }
            HTTP_BODY_MAXLENGTH => {
                let value = params.get((i + 1) as usize).ok_or(StartError::Throw)?;
                if let Some(mut len) = parse_i32(value) {
                    if len > body_cap {
                        len = body_cap;
                    } else if len < 64 {
                        len = 64;
                    }
                    parsed.max_len = len;
                }
            }
            HTTP_VERIFY_CERT => {
                let value = params.get((i + 1) as usize).ok_or(StartError::Throw)?;
                let flag = parse_i32(value).ok_or(StartError::Throw)?;
                parsed.verify = flag != 0;
            }
            HTTP_VERBOSE_THROTTLE => {}
            HTTP_CUSTOM_HEADER => {
                i += 1;
                for _ in 1..=8 {
                    if n - i < 2 {
                        break;
                    }
                    let nexti = i + 2;
                    if nexti >= n {
                        break;
                    }
                    let slot = params.get(nexti as usize).ok_or(StartError::Throw)?;
                    let first = slot.chars().next().ok_or(StartError::Throw)?;
                    if first.is_ascii_digit() {
                        break;
                    }
                    i = nexti;
                }
            }
            HTTP_PRAGMA_NO_CACHE => {
                let value = params.get((i + 1) as usize).ok_or(StartError::Throw)?;
                let flag = parse_i32(value).ok_or(StartError::Throw)?;
                parsed.pragma = flag != 0;
            }
            _ => {}
        }
        i += 2;
    }
    Ok(parsed)
}

fn parse_i32(text: &str) -> Option<i32> {
    let trimmed = text.trim_matches(|c: char| c == ' ' || c == '\t' || c == '\n' || c == '\r');
    if trimmed.is_empty() {
        return None;
    }
    let (sign, digits) = if let Some(rest) = trimmed.strip_prefix('+') {
        (1i64, rest)
    } else if let Some(rest) = trimmed.strip_prefix('-') {
        (-1i64, rest)
    } else {
        (1i64, trimmed)
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) || digits.len() > 10 {
        return None;
    }
    let magnitude: i64 = digits.parse().ok()?;
    i32::try_from(magnitude * sign).ok()
}

fn assemble_request(pending: &Pending) -> Assembled {
    let mut request = Vec::new();
    let mut content = Vec::new();
    let datalen = if pending.body.is_empty() {
        -1
    } else {
        pending.body.len() as i32
    };
    for (name, value) in &pending.headers {
        if is_content_header(name) {
            content.push((canonical_header(name), header_value(name, value)));
        } else {
            request.push((name.clone(), value.clone()));
        }
    }
    if pending.pragma {
        request.push(("Pragma".to_owned(), "no-cache".to_owned()));
    }
    request.push(("Connection".to_owned(), "close".to_owned()));
    if datalen > 0 {
        content.push((
            "Content-Type".to_owned(),
            header_value("Content-Type", &pending.mime),
        ));
        content.push(("Content-Length".to_owned(), datalen.to_string()));
    }
    Assembled { request, content }
}

/// `HttpContent` prints a media type with a space after each semicolon.
fn header_value(name: &str, value: &str) -> String {
    if !name.eq_ignore_ascii_case("Content-Type") {
        return value.to_owned();
    }
    let parts: Vec<&str> = value
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect();
    if parts.len() <= 1 {
        value.trim().to_owned()
    } else {
        parts.join("; ")
    }
}

fn canonical_header(name: &str) -> String {
    for header in CONTENT_HEADERS {
        if header.eq_ignore_ascii_case(name) {
            return (*header).to_owned();
        }
    }
    name.to_owned()
}

fn is_content_header(name: &str) -> bool {
    CONTENT_HEADERS
        .iter()
        .any(|header| header.eq_ignore_ascii_case(name))
}

/// Response bytes the pin would keep, with CR removed.
pub fn read_body(bytes: &[u8], content_length: Option<i64>, max_len: i32) -> String {
    let max_bytes = match content_length {
        Some(len) if len >= 0 && len <= i64::from(max_len) => len as usize,
        _ => max_len.max(0) as usize,
    };
    let n = bytes.len().min(max_bytes);
    String::from_utf8_lossy(&bytes[..n]).replace('\r', "")
}

fn is_redirect(status: i32) -> bool {
    matches!(status, 301 | 302 | 303 | 307)
}

fn join_location(current: &UrlParts, location: &str) -> Option<UrlParts> {
    // Absolute only when a leading RFC 3986 scheme appears before `/`, `?`, `#` or `\`.
    // `Location: /login?next=http://example.com/` is relative.
    if is_absolute_location(location) {
        return parse_http_url(location);
    }
    let joined = format!(
        "{}://{}:{}/{}",
        current.scheme, current.host, current.port, location
    );
    parse_http_url(&joined)
}

fn is_absolute_location(location: &str) -> bool {
    let bytes = location.as_bytes();
    if bytes.first().is_none_or(|byte| !byte.is_ascii_alphabetic()) {
        return false;
    }
    let mut index = 1;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b':' {
            return location[index..].starts_with("://");
        }
        if matches!(byte, b'/' | b'?' | b'#' | b'\\')
            || !(byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        {
            return false;
        }
        index += 1;
    }
    false
}

fn goes_to_target(parts: &UrlParts, via_host: &str, via_port: u16) -> bool {
    via_port == parts.port && via_host.eq_ignore_ascii_case(&parts.host)
}

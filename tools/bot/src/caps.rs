// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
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
// Written for Ferroan from the C# sources
//   OpenMetaverse/Caps.cs (MakeSeedRequest: an LLSD array of names, answered
//     with a map of URLs)
//   OpenMetaverse/Capabilities/EventQueueClient.cs (the ack/done poll body;
//     502 is ignored, 404 and 410 close the queue)
// The poll's content type is the one fixtures/caps/manifest.json records
// for the bot at the C# grid; Tranquillity does not read it.
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   Source/OpenSim.Region.ClientStack.LindenCaps/EventQueue/EventQueueGetModule.cs
//     (GetEvents: {events, id}; NoEvents: 502 while the queue exists, 404
//     once it is gone; the 58-second held poll)
//   Source/OpenSim.Region.ClientStack.LindenCaps/EventQueue/EventQueueGetHandlers.cs
//     (EnableSimulator, EstablishAgentCommunication, TeleportFinish and
//     CrossedRegion bodies)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// This file is a clean rewrite for the MIT relicense (Q408) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The seed capability and the event queue.

use std::collections::HashMap;
use std::time::Duration;

use ferroan_diag::{self, BOT_EVENT_BODY, BOT_SEED_BODY, Kind};
use ferroan_llsd::{Llsd, Map, from_xml, to_xml};

use crate::body::{BodyError, read_limited};

/// Capabilities the later scenarios call. The seed returns whichever of
/// these the region actually has.
pub const SEED_CAPS: &[&str] = &[
    "EventQueueGet",
    "GetTexture",
    "FetchInventoryDescendents2",
    "FetchInventory2",
    "NewFileAgentInventory",
];

/// A seed reply larger than this is refused. The answer is a short map of URLs.
pub const MAX_SEED_BODY: usize = 1024 * 1024;

/// An event-queue reply larger than this is refused. Tranquillity sends
/// every queued event in one reply.
pub const MAX_EVENT_BODY: usize = 8 * 1024 * 1024;

/// One poll may be held for `EventQueueGetModule`'s 58 seconds; this
/// outlasts it.
const POLL_TIMEOUT: Duration = Duration::from_secs(90);
const ROUTE: &str = "bot.caps";
const LLSD_XML: &str = "application/llsd+xml";

#[derive(Debug, thiserror::Error)]
pub enum CapsError {
    #[error("seed url is not http")]
    Url,
    #[error("http: {0}")]
    Http(String),
    #[error("seed status {0}")]
    Status(u16),
    #[error("seed reply is {got} bytes, over the {limit} byte limit")]
    TooLarge { got: usize, limit: usize },
    #[error("seed reply is not an LLSD map")]
    Malformed,
    #[error("llsd: {0}")]
    Llsd(String),
}

/// POST [`SEED_CAPS`] to the seed URL and return the URLs the region gave back.
pub async fn request_seed(
    http: &reqwest::Client,
    seed: &str,
) -> Result<HashMap<String, String>, CapsError> {
    request_seed_names(http, seed, &[]).await
}

/// POST [`SEED_CAPS`] plus `extra` names. A name the region does not grant is omitted.
pub async fn request_seed_names(
    http: &reqwest::Client,
    seed: &str,
    extra: &[String],
) -> Result<HashMap<String, String>, CapsError> {
    let url = reqwest::Url::parse(seed).map_err(|_| CapsError::Url)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(CapsError::Url);
    }
    let body = seed_body(extra);
    let response = http
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, LLSD_XML)
        .body(body.clone())
        .send()
        .await
        .map_err(|error| CapsError::Http(error.without_url().to_string()))?;
    let status = response.status();
    let response_type = content_type(&response);
    let bytes = read_limited(response, MAX_SEED_BODY)
        .await
        .map_err(|error| match error {
            BodyError::Transport => CapsError::Http("seed reply interrupted".into()),
            BodyError::TooLarge(got) => {
                ferroan_diag::refuse(
                    BOT_SEED_BODY,
                    Kind::Hard,
                    MAX_SEED_BODY as u64,
                    got as u64,
                    ROUTE,
                );
                CapsError::TooLarge {
                    got,
                    limit: MAX_SEED_BODY,
                }
            }
        })?;
    record(
        seed,
        &body,
        status.as_u16(),
        response_type.as_deref(),
        &bytes,
    );
    if !status.is_success() {
        return Err(CapsError::Status(status.as_u16()));
    }
    granted(&bytes)
}

/// The seed request: [`SEED_CAPS`], then each `extra` name not already in it.
fn seed_body(extra: &[String]) -> Vec<u8> {
    let mut names: Vec<&str> = SEED_CAPS.to_vec();
    for name in extra {
        if !names.contains(&name.as_str()) {
            names.push(name);
        }
    }
    to_xml(&Llsd::Array(
        names
            .into_iter()
            .map(|name| Llsd::String(name.to_owned()))
            .collect(),
    ))
}

/// The capability URLs in a seed reply. Entries that are not text are skipped.
fn granted(bytes: &[u8]) -> Result<HashMap<String, String>, CapsError> {
    let value = from_xml(bytes).map_err(|error| CapsError::Llsd(error.to_string()))?;
    let Llsd::Map(entries) = value else {
        return Err(CapsError::Malformed);
    };
    Ok(entries
        .into_iter()
        .filter_map(|(name, url)| match url {
            Llsd::String(text) | Llsd::Uri(text) => Some((name, text)),
            _ => None,
        })
        .collect())
}

/// One event-queue response: the `id` to ack, then the events in order.
#[derive(Debug, Clone)]
pub struct EqBatch {
    pub id: i32,
    pub events: Vec<EqMessage>,
}

#[derive(Debug, Clone)]
pub struct EqMessage {
    pub message: String,
    pub body: Llsd,
}

/// What a crossing event says about the destination simulator.
///
/// `EnableSimulator`, `TeleportFinish` and `CrossedRegion` carry a region
/// handle. `EstablishAgentCommunication` carries the seed and
/// `sim-ip-and-port` and no handle. `finish` is set for `TeleportFinish`
/// and `CrossedRegion`.
#[derive(Debug, Clone)]
pub struct CrossingHint {
    pub ip: [u8; 4],
    pub port: u16,
    pub handle: Option<u64>,
    pub seed: Option<String>,
    pub finish: bool,
}

#[derive(Debug)]
pub enum EqPollError {
    /// The poll was held and then dropped, or the region had nothing yet.
    Retry,
    /// The queue is gone. The caller can still finish from UDP.
    Stop,
    Fatal(String),
}

/// POST one event-queue poll. The first poll sends `done` and no `ack`.
///
/// A failed transport and a 502 from `EventQueueGetModule.NoEvents` are
/// [`EqPollError::Retry`]; a URL that is not http or https is
/// [`EqPollError::Fatal`]. The per-request limit outlasts Tranquillity's
/// 58-second held poll and overrides the HTTP client's shorter default.
pub async fn poll_event_queue(
    http: &reqwest::Client,
    url: &str,
    ack: Option<i32>,
) -> Result<EqBatch, EqPollError> {
    let bytes = poll_event_queue_body(http, url, ack).await?;
    parse_event_queue(&bytes).map_err(EqPollError::Fatal)
}

/// Retain the response bytes when a viewer needs to identify its poll in a proxy capture.
pub(crate) async fn poll_event_queue_body(
    http: &reqwest::Client,
    url: &str,
    ack: Option<i32>,
) -> Result<Vec<u8>, EqPollError> {
    // A URL that can never be fetched ends the queue instead of retrying.
    let parsed = reqwest::Url::parse(url)
        .map_err(|_| EqPollError::Fatal("event queue url is not http".to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(EqPollError::Fatal(
            "event queue url is not http".to_string(),
        ));
    }
    let body = poll_body(ack);
    let response = match http
        .post(parsed)
        .header(reqwest::header::CONTENT_TYPE, LLSD_XML)
        .timeout(POLL_TIMEOUT)
        .body(body.clone())
        .send()
        .await
    {
        Ok(response) => response,
        Err(_) => return Err(EqPollError::Retry),
    };
    let status = response.status().as_u16();
    let response_type = content_type(&response);
    let bytes = read_limited(response, MAX_EVENT_BODY)
        .await
        .map_err(|error| match error {
            BodyError::Transport => EqPollError::Retry,
            BodyError::TooLarge(got) => {
                ferroan_diag::refuse(
                    BOT_EVENT_BODY,
                    Kind::Hard,
                    MAX_EVENT_BODY as u64,
                    got as u64,
                    ROUTE,
                );
                EqPollError::Fatal(format!(
                    "event queue reply is {got} bytes, over the {MAX_EVENT_BODY} byte limit"
                ))
            }
        })?;
    record(url, &body, status, response_type.as_deref(), &bytes);
    match status {
        200..=299 => Ok(bytes),
        502 => Err(EqPollError::Retry),
        404 | 410 => Err(EqPollError::Stop),
        status => Err(EqPollError::Fatal(format!("event queue status {status}"))),
    }
}

/// Note one LLSD POST in the live harness trace; a no-op outside a scenario.
fn record(url: &str, request: &[u8], status: u16, response_type: Option<&str>, response: &[u8]) {
    crate::trace::note_exchange(crate::trace::Exchange {
        method: "POST",
        url,
        request_type: Some(LLSD_XML),
        accept: None,
        request_body: request,
        status,
        response_type,
        response_body: response,
    });
}

fn content_type(response: &reqwest::Response) -> Option<String> {
    response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string)
}

/// `{ack, done: false}`, with no `ack` on the first poll.
fn poll_body(ack: Option<i32>) -> Vec<u8> {
    let mut request = Map::new();
    if let Some(id) = ack {
        request.insert("ack".into(), Llsd::Integer(id));
    }
    request.insert("done".into(), Llsd::Boolean(false));
    to_xml(&Llsd::Map(request))
}

/// Parse an event-queue body. The shape is `EventQueueGetModule.GetEvents`.
pub fn parse_event_queue(bytes: &[u8]) -> Result<EqBatch, String> {
    let value = from_xml(bytes).map_err(|error| format!("event queue llsd: {error}"))?;
    if !value.is_map() {
        return Err("event queue reply is not a map".into());
    }
    let Llsd::Integer(id) = value.get("id") else {
        return Err("event queue reply has no integer id".into());
    };
    let Llsd::Array(items) = value.get("events") else {
        return Err("event queue reply has no events array".into());
    };
    let mut events = Vec::with_capacity(items.len());
    for item in items {
        if !item.is_map() {
            return Err("an event is not a map".into());
        }
        events.push(EqMessage {
            message: item.get("message").to_string_value(),
            body: item.get("body").clone(),
        });
    }
    Ok(EqBatch { id: *id, events })
}

/// `EnableSimulator`, `EstablishAgentCommunication`, `TeleportFinish` or
/// `CrossedRegion`. Other messages, and a destination with no port, are
/// `None`. `finish` is set for `TeleportFinish` and for the event-queue
/// `CrossedRegion` a border cross sends instead of a teleport.
pub fn crossing_hint(message: &str, body: &Llsd) -> Option<CrossingHint> {
    match message {
        "EnableSimulator" => {
            let info = body.get("SimulatorInfo").at(0);
            endpoint_hint(
                info.get("IP"),
                info.get("Port"),
                info.get("Handle"),
                None,
                false,
            )
        }
        "EstablishAgentCommunication" => {
            let (ip, port) = split_host_port(&body.get("sim-ip-and-port").to_string_value())?;
            if port == 0 {
                return None;
            }
            Some(CrossingHint {
                ip,
                port,
                handle: None,
                seed: nonempty(body.get("seed-capability")),
                finish: false,
            })
        }
        "TeleportFinish" => {
            let info = body.get("Info").at(0);
            endpoint_hint(
                info.get("SimIP"),
                info.get("SimPort"),
                info.get("RegionHandle"),
                nonempty(info.get("SeedCapability")),
                true,
            )
        }
        "CrossedRegion" => {
            let region = body.get("RegionData").at(0);
            endpoint_hint(
                region.get("SimIP"),
                region.get("SimPort"),
                region.get("RegionHandle"),
                nonempty(region.get("SeedCapability")),
                true,
            )
        }
        _ => None,
    }
}

fn endpoint_hint(
    ip: &Llsd,
    port: &Llsd,
    handle: &Llsd,
    seed: Option<String>,
    finish: bool,
) -> Option<CrossingHint> {
    let ip = ipv4(ip)?;
    let port = match port {
        Llsd::Integer(value) => u16::try_from(*value).ok()?,
        _ => return None,
    };
    if port == 0 {
        return None;
    }
    Some(CrossingHint {
        ip,
        port,
        handle: region_handle(handle),
        seed,
        finish,
    })
}

/// `IPAddress.GetAddressBytes` as LLSD binary, or dotted text.
fn ipv4(value: &Llsd) -> Option<[u8; 4]> {
    match value {
        Llsd::Binary(bytes) => bytes.as_slice().try_into().ok(),
        Llsd::String(text) => text
            .trim()
            .parse::<std::net::Ipv4Addr>()
            .ok()
            .map(|ip| ip.octets()),
        _ => None,
    }
}

/// A `ulong` element: eight big-endian bytes (`LLSDxmlEncode2.AddElem`).
fn region_handle(value: &Llsd) -> Option<u64> {
    match value {
        Llsd::Binary(bytes) => bytes.as_slice().try_into().ok().map(u64::from_be_bytes),
        _ => None,
    }
}

fn nonempty(value: &Llsd) -> Option<String> {
    let text = value.to_string_value();
    (!text.is_empty()).then_some(text)
}

/// `IPEndPoint.ToString` for IPv4: `a.b.c.d:port`.
fn split_host_port(text: &str) -> Option<([u8; 4], u16)> {
    let (host, port) = text.trim().rsplit_once(':')?;
    let ip: std::net::Ipv4Addr = host.parse().ok()?;
    Some((ip.octets(), port.parse().ok()?))
}

#[cfg(test)]
#[path = "caps_tests.rs"]
mod tests;

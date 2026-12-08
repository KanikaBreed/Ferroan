// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `bakes`: one account asks for its wearables, asks which bakes the region
//! has cached, and uploads a bake through the two-stage `UploadBakedTexture`
//! cap. Pin10 answers `AgentWearablesRequest` about four seconds later
//! (`Client_OnRequestWearables`), answers `AgentCachedTexture` from the
//! presence's wearable cache (`HandleAgentTextureCached`), offers an
//! uploader URL, stores the second POST as a temporary local asset
//! (`BakedTextureUploader.process`) and removes that uploader. `GetTexture`
//! then serves the bake from the region's asset cache. The harness compares
//! the captured bytes.

use std::time::{Duration, Instant};

#[cfg(test)]
use ferroan_llsd::Llsd;
use ferroan_llsd::from_xml;
use ferroan_protocol::msgs::{
    AgentCachedTexture, AgentCachedTextureResponse, AgentWearablesRequest, AgentWearablesUpdate,
    agent_cached_texture,
};
use ferroan_protocol::{IncomingPacket, Msg};
use uuid::Uuid;

use super::{ArrivalThrottle, Harness, enter_prepared, leave};
use crate::session::Session;

pub const CAP: &str = "UploadBakedTexture";
/// The serial the viewer sends with its first cached-texture query.
pub const SERIAL: i32 = 1;
/// The ids the query asks for, as `TEX_*_BAKED` texture indices. Head (8)
/// carries a cache id the region has never seen. The other five carry none.
pub const QUERY: [(Uuid, u8); 6] = [
    (
        Uuid::from_u128(0xba4e_0000_0000_4000_8000_0000_0000_0008),
        8,
    ),
    (Uuid::nil(), 9),
    (Uuid::nil(), 10),
    (Uuid::nil(), 11),
    (Uuid::nil(), 19),
    (Uuid::nil(), 20),
];
/// The empty map the viewer posts to the cap before it uploads.
pub const OFFER_BODY: &[u8] = b"<llsd><map /></llsd>";
const STEP: Duration = Duration::from_millis(100);
/// `Client_OnRequestWearables` sleeps four seconds before it answers.
const WEARABLES_WAIT: Duration = Duration::from_secs(12);
const REPLY_WAIT: Duration = Duration::from_secs(10);
const BODY_LIMIT: usize = 8 * 1024 * 1024;

pub(super) async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let (mut session, _) = enter_prepared(
        http,
        harness,
        &harness.owner,
        "last",
        ArrivalThrottle::Default,
        |session| session.request_seed_cap(CAP),
    )
    .await?;
    let result = drive(http, &mut session, &harness.texture).await;
    let out = leave(harness, &mut session, &harness.owner).await;
    let line = result?;
    out?;
    Ok(line)
}

async fn drive(
    http: &reqwest::Client,
    session: &mut Session,
    bake: &[u8],
) -> Result<String, String> {
    let agent = session.agent();
    let mut request = AgentWearablesRequest::default();
    request.agent_data.agent_id = agent.agent_id;
    request.agent_data.session_id = agent.session_id;
    session
        .send(&request, true)
        .await
        .map_err(|error| error.to_string())?;
    let wearables = wait_for(session, WEARABLES_WAIT, |packet| {
        packet.id == AgentWearablesUpdate::ID
    })
    .await?
    .decode::<AgentWearablesUpdate>()
    .map_err(|error| error.to_string())?;

    let mut query = AgentCachedTexture::default();
    query.agent_data.agent_id = agent.agent_id;
    query.agent_data.session_id = agent.session_id;
    query.agent_data.serial_num = SERIAL;
    for (id, texture_index) in QUERY {
        query
            .wearable_data
            .push(agent_cached_texture::WearableData { id, texture_index });
    }
    session
        .send(&query, true)
        .await
        .map_err(|error| error.to_string())?;
    let cached = wait_for(session, REPLY_WAIT, |packet| {
        packet.id == AgentCachedTextureResponse::ID
    })
    .await?
    .decode::<AgentCachedTextureResponse>()
    .map_err(|error| error.to_string())?;

    let Some(cap) = session.caps().get(CAP).cloned() else {
        return Err("the seed has no UploadBakedTexture".to_string());
    };
    let (get_status, _) = exchange(http, "GET", &cap, None).await?;
    let (offer_status, offer) = exchange(http, "POST", &cap, Some(OFFER_BODY)).await?;
    if offer_status != 200 {
        return Err(format!("the bake offer answered {offer_status}"));
    }
    let offer = from_xml(&offer).map_err(|error| error.to_string())?;
    let uploader = offer.get("uploader").as_str().to_owned();
    if uploader.is_empty() || offer.get("state").as_str() != "upload" {
        return Err("the bake offer has no uploader".to_string());
    }
    session
        .drive(STEP)
        .await
        .map_err(|error| error.to_string())?;
    let (done_status, done) = exchange(http, "POST", &uploader, Some(bake)).await?;
    if done_status != 200 {
        return Err(format!("the bake upload answered {done_status}"));
    }
    let done = from_xml(&done).map_err(|error| error.to_string())?;
    let asset = done.get("new_asset").as_uuid();
    if asset.is_nil() || done.get("state").as_str() != "complete" {
        return Err("the bake upload reply has no new asset".to_string());
    }
    let (again_status, _) = exchange(http, "POST", &uploader, Some(bake)).await?;
    session
        .drive(STEP)
        .await
        .map_err(|error| error.to_string())?;
    let fetched = fetch(http, session, asset).await?;
    if fetched != bake {
        return Err(format!(
            "GetTexture returned {} bytes for the bake, not the {} uploaded",
            fetched.len(),
            bake.len()
        ));
    }
    Ok(format!(
        "bakes: pass ({} wearables at serial {}, {} cached replies, cap GET {get_status}, offer {offer_status}, upload {done_status}, second upload {again_status}, the bake fetched back)",
        wearables.wearable_data.len(),
        wearables.agent_data.serial_num,
        cached.wearable_data.len(),
    ))
}

/// Step the circuit until a packet passes `done`, keeping nothing else.
async fn wait_for(
    session: &mut Session,
    wait: Duration,
    done: impl Fn(&IncomingPacket) -> bool,
) -> Result<IncomingPacket, String> {
    let deadline = Instant::now() + wait;
    while Instant::now() < deadline {
        session
            .drive(STEP)
            .await
            .map_err(|error| error.to_string())?;
        while let Some(packet) = session.poll_inbox() {
            if done(&packet) {
                return Ok(packet);
            }
        }
    }
    Err(format!("no reply within {} s", wait.as_secs()))
}

async fn fetch(http: &reqwest::Client, session: &Session, asset: Uuid) -> Result<Vec<u8>, String> {
    let Some(url) = session.caps().get("GetTexture") else {
        return Err("the seed has no GetTexture".to_string());
    };
    let target = if url.contains('?') {
        format!("{url}&texture_id={asset}")
    } else {
        format!("{url}?texture_id={asset}")
    };
    let (status, bytes) = exchange(http, "GET", &target, None).await?;
    if status != 200 {
        return Err(format!("GetTexture answered {status} for the bake"));
    }
    Ok(bytes)
}

/// One HTTP exchange with the status kept. The body is read through
/// `read_limited`, which stops at `BODY_LIMIT` before buffering more.
async fn exchange(
    http: &reqwest::Client,
    method: &'static str,
    url: &str,
    body: Option<&[u8]>,
) -> Result<(u16, Vec<u8>), String> {
    let request_type = match body {
        Some(OFFER_BODY) => Some("application/llsd+xml"),
        Some(_) => Some("application/octet-stream"),
        None => None,
    };
    let mut builder = match method {
        "POST" => http.post(url),
        _ => http.get(url),
    };
    if let Some(kind) = request_type {
        builder = builder.header(reqwest::header::CONTENT_TYPE, kind);
    }
    if let Some(bytes) = body {
        builder = builder.body(bytes.to_vec());
    }
    let response = builder
        .send()
        .await
        .map_err(|error| error.without_url().to_string())?;
    let status = response.status().as_u16();
    let response_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = match crate::body::read_limited(response, BODY_LIMIT).await {
        Ok(bytes) => bytes,
        Err(crate::body::BodyError::Transport) => {
            return Err(format!("reading the {method} reply failed"));
        }
        Err(crate::body::BodyError::TooLarge(got)) => {
            return Err(format!(
                "{method} reply passed {BODY_LIMIT} bytes (at least {got})"
            ));
        }
    };
    crate::trace::note_exchange(crate::trace::Exchange {
        method,
        url,
        request_type,
        accept: None,
        request_body: body.unwrap_or(b""),
        status,
        response_type: response_type.as_deref(),
        response_body: &bytes,
    });
    Ok((status, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offer_body_parses_as_an_empty_map() {
        assert!(matches!(from_xml(OFFER_BODY), Ok(Llsd::Map(map)) if map.is_empty()));
    }
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `parcel-hide`: the owner stands on the west half and the second account
//! on the east half. The east parcel has `SeeAVs` off, so the west viewer
//! is sent the east avatar and then a kill, and no appearance or animation.
//! The east viewer is sent the west avatar in full. Pin9
//! `SendInitialAvatarDataToAllAgents` (`ScenePresence.cs` 4465) and
//! `SendAnimPack` (4642). The numbers in the capture are compared by the
//! harness.

use std::time::{Duration, Instant};

use glam::Vec3;

use super::Harness;
use super::animations::STAND;
use super::observer::ObserverSession;

/// The harness home region. `LLLoginService` reads `uri:region&x&y&z`.
const WEST: &str = "uri:Ferroan Test&64&128&30";
const EAST: &str = "uri:Ferroan Test&192&128&30";
/// `SendInitialData` for the first arrival is the handshake, the seeds and
/// four frames. It has to finish before the second login, or the first
/// viewer is sent the hidden avatar again after the kill.
const SETTLED: Duration = Duration::from_secs(2);
const WAIT: Duration = Duration::from_secs(20);

pub(super) async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let (session, _) = super::enter(http, harness, &harness.owner, WEST).await?;
    let mut west = ObserverSession::new(session, harness.chat.principal_id);
    let until = Instant::now() + SETTLED;
    while Instant::now() < until {
        west.step().await?;
    }
    let (login, observation) = west
        .during(super::enter(http, harness, &harness.chat, EAST))
        .await;
    let mut east = match login {
        Ok((session, _)) => ObserverSession::new(session, harness.owner.principal_id),
        Err(error) => {
            let _ = super::leave(harness, &mut west.session, &harness.owner).await;
            return Err(observation.err().unwrap_or(error));
        }
    };
    if let Err(error) = observation {
        return finish(harness, &mut west, &mut east, Err(error)).await;
    }
    let seen = observe(&mut west, &mut east).await;
    finish(harness, &mut west, &mut east, seen).await
}

/// Step both circuits until the hide is visible, then log the east account
/// out and require the second kill on the west circuit.
async fn observe(west: &mut ObserverSession, east: &mut ObserverSession) -> Result<(), String> {
    let deadline = Instant::now() + WAIT;
    loop {
        west.step().await?;
        east.step().await?;
        if hidden(west).is_ok() && visible(east).is_ok() {
            break;
        }
        if Instant::now() >= deadline {
            hidden(west)?;
            visible(east)?;
            return Ok(());
        }
    }
    let settle = Instant::now() + Duration::from_millis(500);
    while Instant::now() < settle {
        west.step().await?;
        east.step().await?;
    }
    hidden(west)?;
    visible(east)?;
    Ok(())
}

async fn finish(
    harness: &Harness,
    west: &mut ObserverSession,
    east: &mut ObserverSession,
    seen: Result<(), String>,
) -> Result<String, String> {
    let (left, watched) = west
        .during(super::leave(harness, &mut east.session, &harness.chat))
        .await;
    let second = wait_for_logout(west).await;
    let west_left = super::leave(harness, &mut west.session, &harness.owner).await;
    seen?;
    watched?;
    left?;
    second?;
    west_left?;
    Ok("parcel-hide: pass (the west viewer got the east avatar's full update and one kill and no appearance or animation, the east viewer got the west avatar's full update, appearance and STAND 1, and the east logout added the second kill)".to_string())
}

async fn wait_for_logout(west: &mut ObserverSession) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while west.seen.peer_kills() < 2 && Instant::now() < deadline {
        west.step().await?;
    }
    if west.seen.peer_kills() != 2 {
        return Err(format!(
            "the west viewer has {} kills of the east avatar after logout",
            west.seen.peer_kills()
        ));
    }
    Ok(())
}

/// The west viewer, outside the hidden parcel: one full update, one kill,
/// no appearance and no animation. The full update is the east landing.
fn hidden(west: &ObserverSession) -> Result<(), String> {
    at("west", west.seen.position, 192.0)?;
    if west.seen.peer_kills() != 1 {
        return Err(format!(
            "the west viewer has {} kills of the east avatar",
            west.seen.peer_kills()
        ));
    }
    if west.seen.saw_appearance() {
        return Err("the west viewer was sent the east avatar's appearance".into());
    }
    if !west.seen.peer_animations.is_empty() {
        return Err(format!(
            "the west viewer was sent the east avatar's animations {:?}",
            west.seen.peer_animations
        ));
    }
    Ok(())
}

/// The east viewer, inside the hidden parcel: the west avatar's full update,
/// appearance and one `STAND` sequence 1, and no kill.
fn visible(east: &ObserverSession) -> Result<(), String> {
    at("east", east.seen.position, 64.0)?;
    if !east.seen.saw_appearance() {
        return Err("the east viewer has no appearance for the west avatar".into());
    }
    if east.seen.peer_kills() != 0 {
        return Err(format!(
            "the east viewer has {} kills of the west avatar",
            east.seen.peer_kills()
        ));
    }
    let packs = &east.seen.peer_animations;
    if packs.len() != 1 || packs[0].as_slice() != [(STAND, 1)] {
        return Err(format!(
            "the east viewer's animation packs for the west avatar were {packs:?}"
        ));
    }
    Ok(())
}

fn at(side: &str, position: Option<Vec3>, x: f32) -> Result<(), String> {
    let Some(position) = position else {
        return Err(format!(
            "the {side} viewer has no full update for the other avatar"
        ));
    };
    if (position.x - x).abs() > 2.0 || (position.y - 128.0).abs() > 2.0 {
        return Err(format!(
            "the {side} viewer sees the other avatar at {:.1},{:.1},{:.1}",
            position.x, position.y, position.z
        ));
    }
    Ok(())
}

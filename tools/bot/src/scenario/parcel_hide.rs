// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `parcel-hide`: the owner stands on the west half and the second account
//! on the east half. The east parcel has `SeeAVs` off, so the west viewer
//! is sent the east avatar and then a kill, and no appearance or animation.
//! The east viewer is sent the west avatar in full. Pin10
//! `SendInitialAvatarDataToAllAgents` (`ScenePresence.cs` 4475) and
//! `SendAnimPack` (4652). Then the west avatar walks the border at x = 128
//! and back: `ParcelCrossCheck` (7415) shows the east avatar to the walker
//! on the way in (`p.SendViewTo(this)`, 7581) and kills it for the walker
//! on the way out (`p.SendKillTo(this)`, 7562). The numbers in the capture
//! are compared by the harness.

use std::time::{Duration, Instant};

use glam::{Quat, Vec3};

use super::Harness;
use super::animations::STAND;
use super::observer::ObserverSession;
use crate::world::{self, CONTROL_AT_NEG, CONTROL_AT_POS};

/// The harness home region. `LLLoginService` reads `uri:region&x&y&z`.
const WEST: &str = "uri:Ferroan Test&64&128&30";
const EAST: &str = "uri:Ferroan Test&192&128&30";
/// `SendInitialData` for the first arrival is the handshake, the seeds and
/// four frames. It has to finish before the second login, or the first
/// viewer is sent the hidden avatar again after the kill.
const SETTLED: Duration = Duration::from_secs(2);
const WAIT: Duration = Duration::from_secs(20);
/// The walker holds a direction this long between `AgentUpdate`s. Both
/// regions keep the held flags and the velocity between updates.
const HOLD: Duration = Duration::from_millis(250);
/// The west half is 64 m wide and the walk runs at 2.4576 m/s
/// (`AgentControlMidVel`, no fast flags): about 26 s, double for load.
const EAST_LEG: Duration = Duration::from_secs(60);
/// The return leg crosses the border back within a few metres.
const WEST_LEG: Duration = Duration::from_secs(30);
/// Let the walker come to rest and its STAND pack land before the logout.
const STOPPED: Duration = Duration::from_secs(2);

pub(super) async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let (session, _) = super::enter(http, harness, &harness.owner, WEST).await?;
    // The border walk's show re-adds the east avatar after its login kill.
    let mut west = ObserverSession::reshowing(session, harness.chat.principal_id);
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
        return finish(harness, &mut west, &mut east, Err(error), Ok(())).await;
    }
    let seen = observe(&mut west, &mut east).await;
    let walked = if seen.is_ok() {
        walk(&mut west, &mut east).await
    } else {
        Ok(())
    };
    finish(harness, &mut west, &mut east, seen, walked).await
}

/// Step both circuits until the login hide is visible on both sides.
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

/// The border walk. The west avatar holds forward across x = 128 until the
/// walk-in shows the east avatar to its viewer, holds back until the
/// walk-out kill arrives, then releases and rests on the public half.
async fn walk(west: &mut ObserverSession, east: &mut ObserverSession) -> Result<(), String> {
    let mut last = Instant::now() - HOLD;
    let deadline = Instant::now() + EAST_LEG;
    loop {
        if last.elapsed() >= HOLD {
            send_move(west, CONTROL_AT_POS).await?;
            last = Instant::now();
        }
        west.step().await?;
        east.step().await?;
        if west.seen.saw_appearance() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = send_move(west, 0).await;
            return Err(format!(
                "the west viewer walked east for {EAST_LEG:?} and never saw the east avatar"
            ));
        }
    }
    last = Instant::now() - HOLD;
    let deadline = Instant::now() + WEST_LEG;
    loop {
        if last.elapsed() >= HOLD {
            send_move(west, CONTROL_AT_NEG).await?;
            last = Instant::now();
        }
        west.step().await?;
        east.step().await?;
        if west.seen.peer_kills() >= 2 {
            break;
        }
        if Instant::now() >= deadline {
            let _ = send_move(west, 0).await;
            return Err(format!(
                "the west viewer walked back for {WEST_LEG:?} with {} kills of the east avatar",
                west.seen.peer_kills()
            ));
        }
    }
    send_move(west, 0).await?;
    let settle = Instant::now() + STOPPED;
    while Instant::now() < settle {
        west.step().await?;
        east.step().await?;
    }
    Ok(())
}

/// A held `AgentUpdate`: the camera follows the region's own terse position
/// of the walker, and the identity rotation faces +X, so forward is east
/// and back is west (`Dir_Vectors`, `ScenePresence.cs` 395).
async fn send_move(west: &mut ObserverSession, controls: u32) -> Result<(), String> {
    let camera = west
        .seen
        .own_position
        .unwrap_or(Vec3::new(64.0, 128.0, 30.0));
    let update = world::agent_update(west.session.agent(), camera, Quat::IDENTITY, controls);
    west.session
        .send(&update, false)
        .await
        .map_err(|error| error.to_string())
}

async fn finish(
    harness: &Harness,
    west: &mut ObserverSession,
    east: &mut ObserverSession,
    seen: Result<(), String>,
    walked: Result<(), String>,
) -> Result<String, String> {
    let (left, watched) = west
        .during(super::leave(harness, &mut east.session, &harness.chat))
        .await;
    let third = wait_for_logout(west).await;
    let west_left = super::leave(harness, &mut west.session, &harness.owner).await;
    seen?;
    walked?;
    watched?;
    left?;
    third?;
    west_left?;
    Ok("parcel-hide: pass (the login hide held, the west viewer's walk across the border showed the east avatar on the way in and got its kill on the way out, and the east logout added the third kill)".to_string())
}

async fn wait_for_logout(west: &mut ObserverSession) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    while west.seen.peer_kills() < 3 && Instant::now() < deadline {
        west.step().await?;
    }
    if west.seen.peer_kills() != 3 {
        return Err(format!(
            "the west viewer has {} kills of the east avatar after the walk and logout",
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

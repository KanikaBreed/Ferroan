// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `child-teleport`: the neighbour child is open and observed before the
//! teleport. The home viewer sees the neighbour's avatar and stored prim on
//! its child circuit (as `child-view` does), then teleports onto the
//! neighbour over that circuit, then back onto the parked home circuit.
//!
//! Pin9 `EntityTransferModule.cs` 1045–1061 (unchanged at Pin10): an
//! in-range destination takes the child seed (`GetChildSeed`) and only a
//! missing seed gets a fresh path. `TransferAgent_V2` is chosen when the
//! negotiated outbound version is at least 0.2 (1064–1068). The harness
//! reads both seeds and the negotiated versions from the captures.

use super::child_view::{Observation, observe};
use super::{Harness, STEP, Session, cross_to_seeded, enter, region_handle};
use crate::login;
use std::time::Duration;

/// What the bot saw. The harness checks the same facts in the captures.
pub struct ChildTeleport {
    pub observation: Observation,
    /// The home seed from the login reply.
    pub login_seed: String,
    /// The seed the outbound `TeleportFinish` named.
    pub away_seed: String,
    /// The seed the return `TeleportFinish` named.
    pub back_seed: String,
    /// The outbound hop completed on the child circuit opened before it.
    pub child_reused: bool,
    /// The return hop completed on the parked home circuit.
    pub home_reused: bool,
}

pub async fn run(
    harness: &Harness,
    home_name: &str,
    neighbour_name: &str,
) -> Result<ChildTeleport, String> {
    let http = login::http_client().map_err(|e| e.to_string())?;
    let neighbour = harness
        .neighbour
        .as_ref()
        .ok_or("child teleport needs two regions")?;
    let neighbour_handle = region_handle(neighbour.x, neighbour.y);
    let home_handle = region_handle(neighbour.home_x, neighbour.home_y);
    let (mut resident, _) = enter(
        &http,
        harness,
        &harness.chat,
        &format!("uri:{neighbour_name}&16&128&30"),
    )
    .await?;
    if resident.region_id() != Some(neighbour.region_id) {
        return Err("the resident arrived on the wrong region".into());
    }
    let result = async {
        let (mut home, login) = enter(
            &http,
            harness,
            &harness.owner,
            &format!("uri:{home_name}&200&128&30"),
        )
        .await?;
        if home.region_id() != Some(harness.region_id) {
            return Err("the observer arrived on the wrong region".into());
        }
        let home_addr = home.local_addr().map_err(|e| e.to_string())?;
        let (observation, child) =
            observe(&http, &mut home, &mut resident, neighbour_handle, true).await?;
        if observation.avatar.is_none() || observation.prim.is_none() {
            return Err(format!(
                "the child did not see the neighbour before the teleport (avatar {}, prim {})",
                observation.avatar.is_some(),
                observation.prim.is_some()
            ));
        }
        let child_addr = child.local_addr().map_err(|e| e.to_string())?;
        let mut parked = vec![child];
        let (away, away_seed) =
            hop(&http, home, neighbour_handle, &mut parked, &mut resident).await?;
        if away.region_id() != Some(neighbour.region_id) {
            return Err(format!(
                "landed in {:?}, expected {}",
                away.region_id(),
                neighbour.region_id
            ));
        }
        let child_reused = away.local_addr().map_err(|e| e.to_string())? == child_addr;
        let (back, back_seed) = hop(&http, away, home_handle, &mut parked, &mut resident).await?;
        if back.region_id() != Some(harness.region_id) {
            return Err(format!(
                "returned to {:?}, expected {}",
                back.region_id(),
                harness.region_id
            ));
        }
        let home_reused = back.local_addr().map_err(|e| e.to_string())? == home_addr;
        let mut back = back;
        let logout = back.logout(Duration::from_secs(10)).await;
        // The neighbour keeps the child circuit. A LogoutRequest there would
        // close an agent that is no longer root on it.
        drop(parked);
        logout.map_err(|e| e.to_string())?;
        Ok::<_, String>(ChildTeleport {
            observation,
            login_seed: login.seed_capability,
            away_seed,
            back_seed,
            child_reused,
            home_reused,
        })
    }
    .await;
    let logout = resident.logout(Duration::from_secs(10)).await;
    let result = result?;
    logout.map_err(|e| e.to_string())?;
    Ok(result)
}

/// One teleport, keeping the resident's circuit answering meanwhile.
async fn hop(
    http: &reqwest::Client,
    from: Session,
    handle: u64,
    parked: &mut Vec<Session>,
    resident: &mut Session,
) -> Result<(Session, String), String> {
    let crossing = cross_to_seeded(http, from, handle, parked, None);
    tokio::pin!(crossing);
    loop {
        tokio::select! {
            done = &mut crossing => return done,
            step = resident.drive(STEP) => {
                step.map_err(|e| e.to_string())?;
                while resident.poll_inbox().is_some() {}
            }
        }
    }
}

/// The report line. Reuse is required on the outbound hop: the child was
/// open and in range. The return direction's seed is recorded and the
/// harness compares it with the C# capture.
pub fn line(seen: &ChildTeleport) -> Result<String, String> {
    if !seen.child_reused {
        return Err("the outbound hop opened a second neighbour circuit".into());
    }
    if !seen.home_reused {
        return Err("the return hop opened a second home circuit".into());
    }
    if seen.away_seed != seen.observation.seed {
        return Err("the outbound TeleportFinish seed is not the open child's seed".into());
    }
    Ok(format!(
        "child teleport: pass (child avatar and prim seen before the hop, the outbound hop took the child seed on the open circuit, the return hop resumed the home circuit, return seed {} the login seed)",
        if seen.back_seed == seen.login_seed {
            "is"
        } else {
            "is not"
        }
    ))
}

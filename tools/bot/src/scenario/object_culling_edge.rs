// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A second culling capture on the stored prim scene.
//!
//! Draw is 32. Both viewers fly, then the owner and the observer teleport to
//! (214.5, 128, 40). Flight holds that height. The terrain there is about
//! 2 m, and from the ground the 80 m range reaches every stored root. At
//! z 40 the linkset is outside the range and the tree is inside. Draw rises
//! to 512 and the killed groups return. Each viewer then stops flying,
//! teleports to (20, 20, 30), stands on the ground, and draw drops to 32.
//! Distances from that stand straddle the 160 m static priority bucket. A
//! root in a better bucket is sent before an earlier one. The owner finishes
//! before the observer starts, and the capture keeps each order.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use glam::Vec3;
use uuid::Uuid;

use super::object_culling::{
    self, FAR_DRAW, NEAR_DRAW, STAMP_STEPS, drive_both, note_kills, noted_root, root_ids, set_draw,
    set_motion, take_object, wait_ready,
};
use super::{Harness, PRIM_CAPTURE_COUNT, leave};
use crate::session::Session;
use crate::world;

/// `AgentControlFlags.AGENT_CONTROL_FLY` (`motion.rs` `CONTROL_FLY`).
const CONTROL_FLY: u32 = 1 << 13;
/// Drives after a pose change, long enough for the region heartbeat to apply it.
const HOLD_STEPS: u32 = 10;
const EDGE: Vec3 = Vec3::new(214.5, 128.0, 40.0);
const STRADDLE: Vec3 = Vec3::new(20.0, 20.0, 30.0);

pub async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let (mut owner, _) = super::enter(http, harness, &harness.owner, "last").await?;
    let (mut observer, _) = match super::enter(http, harness, &harness.chat, "last").await {
        Ok(pair) => pair,
        Err(error) => {
            let _ = leave(harness, &mut owner, &harness.owner).await;
            return Err(error);
        }
    };
    let result = capture(&mut owner, &mut observer).await;
    let owner_logout =
        super::leave_while_driving(harness, &mut owner, &harness.owner, &mut observer).await;
    let observer_logout = leave(harness, &mut observer, &harness.chat).await;
    result.and(owner_logout).and(observer_logout)?;
    Ok(
        "object-culling-edge: range edge and 160 m landing recorded per viewer\nlive: run passed"
            .into(),
    )
}

async fn capture(owner: &mut Session, observer: &mut Session) -> Result<(), String> {
    let (parts, owner_here, observer_here) = wait_ready(owner, observer).await?;
    let roots = root_ids(&parts)?;
    set_draw(owner, owner_here.0, NEAR_DRAW).await?;
    set_draw(observer, observer_here.0, NEAR_DRAW).await?;
    for _ in 0..STAMP_STEPS {
        drive_both(owner, observer).await?;
        if noted_root(owner, &roots) || noted_root(observer, &roots) {
            return Err("objects left view before the range-edge teleport".into());
        }
    }
    // Flight keeps the edge landing at z 40. The fly flag is a control change,
    // so the update is movement-significant and the region starts flying.
    set_motion(owner, owner_here.0, NEAR_DRAW, CONTROL_FLY).await?;
    set_motion(observer, observer_here.0, NEAR_DRAW, CONTROL_FLY).await?;
    hold(
        owner,
        observer,
        &roots,
        "objects left view when flight started",
    )
    .await?;

    let owner_hop = teleport_one(owner, observer, owner_here.1, EDGE, &roots).await?;
    let owner_edge = owner_hop.landed;
    let owner_partial = wait_subset(owner, observer, &roots, owner_hop.mover_kills).await?;
    let observer_hop = teleport_one(observer, owner, observer_here.1, EDGE, &roots).await?;
    let observer_edge = observer_hop.landed;
    let observer_partial = wait_subset(observer, owner, &roots, observer_hop.mover_kills).await?;
    if owner_partial != observer_partial {
        return Err(format!(
            "range edge killed different roots, owner {owner_partial:?}, observer {observer_partial:?}"
        ));
    }

    set_draw(owner, owner_edge, FAR_DRAW).await?;
    set_draw(observer, observer_edge, FAR_DRAW).await?;
    let missing = missing_parts(&parts, &owner_partial);
    wait_return(owner, observer, &missing).await?;

    // `set_draw` sends no fly flag, so this update lands them. Draw is still
    // 512 while they stand, and the drop to 32 is the check that straddles
    // the 160 m bucket from the ground.
    let owner_far = teleport_one(owner, observer, owner_here.1, STRADDLE, &roots).await?;
    if !owner_far.mover_kills.is_empty() {
        return Err("draw 512 killed a root at the 160 m landing".into());
    }
    hold(
        owner,
        observer,
        &roots,
        "draw 512 killed a root while standing at the 160 m landing",
    )
    .await?;
    set_draw(owner, owner_far.landed, NEAR_DRAW).await?;
    wait_every_root(owner, observer, &roots).await?;

    let observer_far = teleport_one(observer, owner, observer_here.1, STRADDLE, &roots).await?;
    if !observer_far.mover_kills.is_empty() {
        return Err("draw 512 killed a root at the observer's 160 m landing".into());
    }
    hold(
        observer,
        owner,
        &roots,
        "draw 512 killed a root while the observer stood at the 160 m landing",
    )
    .await?;
    set_draw(observer, observer_far.landed, NEAR_DRAW).await?;
    wait_every_root(observer, owner, &roots).await?;
    Ok(())
}

async fn hold(
    mover: &mut Session,
    other: &mut Session,
    roots: &BTreeSet<u32>,
    early: &str,
) -> Result<(), String> {
    for _ in 0..HOLD_STEPS {
        drive_both(mover, other).await?;
        if noted_root(mover, roots) || noted_root(other, roots) {
            return Err(early.into());
        }
    }
    Ok(())
}

fn missing_parts(
    parts: &BTreeMap<Uuid, object_culling::Part>,
    killed: &BTreeSet<u32>,
) -> BTreeSet<Uuid> {
    parts
        .iter()
        .filter(|(_, part)| {
            killed.contains(&part.local_id)
                || (part.parent_id != 0 && killed.contains(&part.parent_id))
        })
        .map(|(id, _)| *id)
        .collect()
}

struct Hop {
    landed: Vec3,
    mover_kills: BTreeSet<u32>,
}

async fn teleport_one(
    mover: &mut Session,
    other: &mut Session,
    handle: u64,
    target: Vec3,
    roots: &BTreeSet<u32>,
) -> Result<Hop, String> {
    let request = world::teleport_to(mover.agent(), handle, target);
    mover
        .send(&request, true)
        .await
        .map_err(|error| error.to_string())?;
    let mut landed = None;
    let mut failure = None;
    let mut mover_kills = BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline && failure.is_none() && landed.is_none() {
        drive_both(mover, other).await?;
        while let Some(packet) = mover.poll_inbox() {
            if let Some(position) = world::teleport_landed(&packet) {
                landed = Some(position);
            }
            if let Some(reason) = world::teleport_failure(&packet) {
                failure = Some(reason);
            }
            for id in world::killed(&packet) {
                if roots.contains(&id) {
                    mover_kills.insert(id);
                }
            }
        }
        if noted_root(other, roots) {
            return Err("the stationary viewer lost a root".into());
        }
    }
    if let Some(reason) = failure {
        return Err(format!("teleport failed: {reason}"));
    }
    let Some(landed) = landed else {
        return Err("no TeleportLocal".into());
    };
    let horizontal = (landed.x - target.x).hypot(landed.y - target.y);
    if horizontal > 5.0 {
        return Err(format!(
            "landed at {:.1},{:.1},{:.1}, target {:.1},{:.1},{:.1}",
            landed.x, landed.y, landed.z, target.x, target.y, target.z
        ));
    }
    Ok(Hop {
        landed,
        mover_kills,
    })
}

/// Some roots leave and at least one stays. The other viewer must not lose a root.
async fn wait_subset(
    mover: &mut Session,
    other: &mut Session,
    roots: &BTreeSet<u32>,
    seen: BTreeSet<u32>,
) -> Result<BTreeSet<u32>, String> {
    let mut seen = seen;
    let mut quiet = 0u32;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        let before = seen.len();
        drive_both(mover, other).await?;
        note_kills(mover, roots, &mut seen);
        if noted_root(other, roots) {
            return Err("the stationary viewer lost a root".into());
        }
        if seen.len() == roots.len() {
            return Err(format!("the range edge killed every root: {seen:?}"));
        }
        if !seen.is_empty() && seen.len() == before {
            quiet += 1;
            if quiet >= 8 {
                return Ok(seen);
            }
        } else {
            quiet = 0;
        }
    }
    Err(format!("range edge killed {seen:?}, roots {roots:?}"))
}

async fn wait_every_root(
    mover: &mut Session,
    other: &mut Session,
    roots: &BTreeSet<u32>,
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        drive_both(mover, other).await?;
        note_kills(mover, roots, &mut seen);
        if noted_root(other, roots) {
            return Err("the other viewer lost a root during this wave".into());
        }
        if &seen == roots {
            return Ok(());
        }
    }
    Err(format!(
        "expected every root kill, saw {seen:?}, roots {roots:?}"
    ))
}

async fn wait_return(
    owner: &mut Session,
    observer: &mut Session,
    missing: &BTreeSet<Uuid>,
) -> Result<(), String> {
    if missing.is_empty() {
        return Err("the range edge left every part in view".into());
    }
    let mut owner_back = BTreeSet::new();
    let mut observer_back = BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        drive_both(owner, observer).await?;
        take_ids(owner, &mut owner_back)?;
        take_ids(observer, &mut observer_back)?;
        if missing.is_subset(&owner_back) && missing.is_subset(&observer_back) {
            return Ok(());
        }
    }
    Err(format!(
        "expected {} parts back, owner {}, observer {}",
        missing.len(),
        owner_back.len(),
        observer_back.len()
    ))
}

fn take_ids(session: &mut Session, seen: &mut BTreeSet<Uuid>) -> Result<(), String> {
    let mut parts = BTreeMap::new();
    while let Some(packet) = session.poll_inbox() {
        take_object(&packet, &mut parts)?;
    }
    seen.extend(parts.into_keys());
    if seen.len() > PRIM_CAPTURE_COUNT {
        return Err("unexpected extra stored prim".into());
    }
    Ok(())
}

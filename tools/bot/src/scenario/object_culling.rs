// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Both viewers on the stored prim scene, with the object cache off.
//!
//! Draw drops to 32 while they stand beside the objects, both teleport to
//! (5, 5, 30), then draw rises to 512 and the objects are sent again.
//! That landing is past 170 m from every stored root, so the roots share one
//! distance-priority bucket and the kill order is the scene walk. A landing
//! near (20, 20) straddles the 160 m static bucket (run 28064-1185840: the
//! owner kill was 1, 3, 6, 4, 5, 7, 8 and the observer kill was 1, 3, 4, 5,
//! 6, 7, 8). `object-culling-edge` flies to that range edge and records this
//! landing from the ground. Pin9 `41f18f983bb2bfc82e033fed410d361ba57d5aa4`.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use ferroan_protocol::Msg;
use ferroan_protocol::msgs::ObjectUpdate;
use glam::Vec3;
use uuid::Uuid;

use super::{Harness, PRIM_CAPTURE_COUNT, leave};
use crate::session::Session;
use crate::world::{self, PCODE_AVATAR};

pub(super) const STEP: Duration = Duration::from_millis(100);
pub(super) const NEAR_DRAW: f32 = 32.0;
pub(super) const FAR_DRAW: f32 = 512.0;
pub(super) const STAMP_STEPS: u32 = 15;
/// Roots in the stored scene. The mesh child is not one.
pub(super) const FAMILY_ROOTS: usize = PRIM_CAPTURE_COUNT - 1;

pub(super) struct Part {
    pub(super) local_id: u32,
    pub(super) full_id: Uuid,
    pub(super) parent_id: u32,
}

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
        "object-culling: objects leave and re-enter for the owner and the observer\nlive: run passed"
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
            return Err("objects left view before the teleport".into());
        }
    }
    let away = Vec3::new(5.0, 5.0, 30.0);
    let (owner_landed, observer_landed, mut owner_kills, mut observer_kills) =
        teleport_both(owner, observer, owner_here.1, observer_here.1, away, &roots).await?;
    wait_kills(
        owner,
        observer,
        &roots,
        &mut owner_kills,
        &mut observer_kills,
    )
    .await?;
    while owner.poll_inbox().is_some() {}
    while observer.poll_inbox().is_some() {}
    set_draw(owner, owner_landed, FAR_DRAW).await?;
    set_draw(observer, observer_landed, FAR_DRAW).await?;
    wait_return(owner, observer).await
}

pub(super) async fn wait_ready(
    owner: &mut Session,
    observer: &mut Session,
) -> Result<(BTreeMap<Uuid, Part>, (Vec3, u64), (Vec3, u64)), String> {
    let mut owner_parts = BTreeMap::new();
    let mut observer_parts = BTreeMap::new();
    let mut owner_here = None;
    let mut observer_here = None;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        drive_both(owner, observer).await?;
        take_view(owner, &mut owner_parts, &mut owner_here)?;
        take_view(observer, &mut observer_parts, &mut observer_here)?;
        if owner_parts.len() == PRIM_CAPTURE_COUNT
            && observer_parts.len() == PRIM_CAPTURE_COUNT
            && owner_here.is_some()
            && observer_here.is_some()
        {
            agree(&owner_parts, &observer_parts)?;
            let Some(owner_here) = owner_here else {
                return Err("owner arrival was not recorded".into());
            };
            let Some(observer_here) = observer_here else {
                return Err("observer arrival was not recorded".into());
            };
            return Ok((owner_parts, owner_here, observer_here));
        }
    }
    Err(format!(
        "expected {PRIM_CAPTURE_COUNT} stored prims on both viewers, owner {}, observer {}",
        owner_parts.len(),
        observer_parts.len()
    ))
}

fn agree(owner: &BTreeMap<Uuid, Part>, observer: &BTreeMap<Uuid, Part>) -> Result<(), String> {
    for (id, part) in owner {
        let Some(other) = observer.get(id) else {
            return Err(format!("observer did not see {id}"));
        };
        if other.local_id != part.local_id || other.parent_id != part.parent_id {
            return Err(format!("viewers disagree on {id}"));
        }
    }
    Ok(())
}

pub(super) fn root_ids(parts: &BTreeMap<Uuid, Part>) -> Result<BTreeSet<u32>, String> {
    let roots: BTreeSet<u32> = parts
        .values()
        .filter(|part| part.parent_id == 0)
        .map(|part| part.local_id)
        .collect();
    if roots.len() != FAMILY_ROOTS {
        return Err(format!(
            "expected {FAMILY_ROOTS} linkset roots, found {}",
            roots.len()
        ));
    }
    Ok(roots)
}

async fn teleport_both(
    owner: &mut Session,
    observer: &mut Session,
    owner_handle: u64,
    observer_handle: u64,
    target: Vec3,
    roots: &BTreeSet<u32>,
) -> Result<(Vec3, Vec3, BTreeSet<u32>, BTreeSet<u32>), String> {
    let mut owner_kills = BTreeSet::new();
    let mut observer_kills = BTreeSet::new();
    let owner_request = world::teleport_to(owner.agent(), owner_handle, target);
    owner
        .send(&owner_request, true)
        .await
        .map_err(|error| error.to_string())?;
    let observer_request = world::teleport_to(observer.agent(), observer_handle, target);
    observer
        .send(&observer_request, true)
        .await
        .map_err(|error| error.to_string())?;
    let mut owner_landed = None;
    let mut observer_landed = None;
    let mut failure = None;
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline
        && failure.is_none()
        && (owner_landed.is_none() || observer_landed.is_none())
    {
        drive_both(owner, observer).await?;
        take_landing(
            owner,
            &mut owner_landed,
            &mut failure,
            roots,
            &mut owner_kills,
        );
        take_landing(
            observer,
            &mut observer_landed,
            &mut failure,
            roots,
            &mut observer_kills,
        );
    }
    if let Some(reason) = failure {
        return Err(format!("teleport failed: {reason}"));
    }
    let (Some(owner_landed), Some(observer_landed)) = (owner_landed, observer_landed) else {
        return Err("no TeleportLocal for both viewers".into());
    };
    for landed in [owner_landed, observer_landed] {
        let horizontal = (landed.x - target.x).hypot(landed.y - target.y);
        if horizontal > 5.0 {
            return Err(format!(
                "landed at {:.1},{:.1},{:.1}, target {:.1},{:.1},{:.1}",
                landed.x, landed.y, landed.z, target.x, target.y, target.z
            ));
        }
    }
    Ok((owner_landed, observer_landed, owner_kills, observer_kills))
}

async fn wait_kills(
    owner: &mut Session,
    observer: &mut Session,
    roots: &BTreeSet<u32>,
    owner_seen: &mut BTreeSet<u32>,
    observer_seen: &mut BTreeSet<u32>,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        drive_both(owner, observer).await?;
        note_kills(owner, roots, owner_seen);
        note_kills(observer, roots, observer_seen);
        if owner_seen == roots && observer_seen == roots {
            return Ok(());
        }
    }
    Err(format!(
        "expected every root kill, owner saw {owner_seen:?}, observer saw {observer_seen:?}, roots {roots:?}"
    ))
}

async fn wait_return(owner: &mut Session, observer: &mut Session) -> Result<(), String> {
    let mut owner_parts = BTreeMap::new();
    let mut observer_parts = BTreeMap::new();
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        drive_both(owner, observer).await?;
        take_parts(owner, &mut owner_parts)?;
        take_parts(observer, &mut observer_parts)?;
        if owner_parts.len() == PRIM_CAPTURE_COUNT && observer_parts.len() == PRIM_CAPTURE_COUNT {
            return Ok(());
        }
    }
    Err(format!(
        "expected the stored prims back, owner {}, observer {}",
        owner_parts.len(),
        observer_parts.len()
    ))
}

pub(super) async fn set_draw(
    session: &mut Session,
    position: Vec3,
    far: f32,
) -> Result<(), String> {
    set_motion(session, position, far, 0).await
}

/// One `AgentUpdate`. `controls` is the viewer control-flag word (`CONTROL_FLY`
/// is `1 << 13`). A far change under 32 m is not movement-significant on its
/// own; a control-flag change is.
pub(super) async fn set_motion(
    session: &mut Session,
    position: Vec3,
    far: f32,
    controls: u32,
) -> Result<(), String> {
    let mut update = world::agent_update(session.agent(), position, glam::Quat::IDENTITY, controls);
    update.agent_data.far = far;
    session
        .send(&update, true)
        .await
        .map_err(|error| error.to_string())
}

fn take_view(
    session: &mut Session,
    parts: &mut BTreeMap<Uuid, Part>,
    arrival: &mut Option<(Vec3, u64)>,
) -> Result<(), String> {
    while let Some(packet) = session.poll_inbox() {
        if let Some(position) = world::movement_position(&packet)
            && let Some((_, handle)) = world::movement_look(&packet)
            && arrival.is_none()
        {
            *arrival = Some((position, handle));
        }
        take_object(&packet, parts)?;
    }
    Ok(())
}

fn take_parts(session: &mut Session, parts: &mut BTreeMap<Uuid, Part>) -> Result<(), String> {
    while let Some(packet) = session.poll_inbox() {
        take_object(&packet, parts)?;
    }
    Ok(())
}

pub(super) fn take_object(
    packet: &ferroan_protocol::IncomingPacket,
    parts: &mut BTreeMap<Uuid, Part>,
) -> Result<(), String> {
    if packet.id != ObjectUpdate::ID {
        return Ok(());
    }
    let update = packet
        .decode::<ObjectUpdate>()
        .map_err(|error| error.to_string())?;
    for block in update.object_data {
        if block.p_code == PCODE_AVATAR {
            continue;
        }
        let part = Part {
            local_id: block.id,
            full_id: block.full_id,
            parent_id: block.parent_id,
        };
        match parts.get(&part.full_id) {
            Some(seen) if seen.local_id != part.local_id || seen.parent_id != part.parent_id => {
                return Err(format!("stored part {} changed local id", part.full_id));
            }
            Some(_) => {}
            None => {
                parts.insert(part.full_id, part);
            }
        }
        if parts.len() > PRIM_CAPTURE_COUNT {
            return Err("unexpected extra stored prim".into());
        }
    }
    Ok(())
}

fn take_landing(
    session: &mut Session,
    landed: &mut Option<Vec3>,
    failure: &mut Option<String>,
    roots: &BTreeSet<u32>,
    kills: &mut BTreeSet<u32>,
) {
    while let Some(packet) = session.poll_inbox() {
        if let Some(position) = world::teleport_landed(&packet) {
            *landed = Some(position);
        }
        if let Some(reason) = world::teleport_failure(&packet) {
            *failure = Some(reason);
        }
        for id in world::killed(&packet) {
            if roots.contains(&id) {
                kills.insert(id);
            }
        }
    }
}

pub(super) fn noted_root(session: &mut Session, roots: &BTreeSet<u32>) -> bool {
    let mut seen = BTreeSet::new();
    note_kills(session, roots, &mut seen);
    !seen.is_empty()
}

pub(super) fn note_kills(session: &mut Session, roots: &BTreeSet<u32>, seen: &mut BTreeSet<u32>) {
    while let Some(packet) = session.poll_inbox() {
        for id in world::killed(&packet) {
            if roots.contains(&id) {
                seen.insert(id);
            }
        }
    }
}

pub(super) async fn drive_both(
    session: &mut Session,
    observer: &mut Session,
) -> Result<(), String> {
    session
        .drive(STEP)
        .await
        .map_err(|error| error.to_string())?;
    observer
        .drive(STEP)
        .await
        .map_err(|error| error.to_string())
}

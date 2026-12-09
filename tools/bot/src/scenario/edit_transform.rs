// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The estate owner rezzes a default box, then moves, rotates and scales it.
//! An observer sees each result. The follow-up full update leaves the queue
//! before the move, so the move is an improved terse update.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use glam::Vec3;
use uuid::Uuid;

use super::{Harness, leave};
use crate::session::Session;
use crate::world::{self, SeenObject};

const STEP: Duration = Duration::from_millis(100);
pub(super) const PLACE: Vec3 = Vec3::new(128.0, 130.0, 22.0);
pub(super) const SCALE: Vec3 = Vec3::new(0.5, 0.5, 0.5);
/// `AddNewPrim` adds half of its hard-coded 0.5 m scale to `RayEnd.Z`.
pub(super) const PLACED: [f32; 3] = [128.0, 130.0, 22.25];
pub(super) const MOVED: [f32; 3] = [140.0, 130.0, 22.25];
const SCALED: [f32; 3] = [1.5, 0.5, 2.0];

pub async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let (mut owner, _) = super::enter(http, harness, &harness.owner, "last").await?;
    let (mut other, _) = super::enter(http, harness, &harness.chat, "last").await?;
    let result = capture(&mut owner, &mut other).await;
    let owner_out = leave(harness, &mut owner, &harness.owner).await;
    let other_out = leave(harness, &mut other, &harness.chat).await;
    result.and(owner_out).and(other_out)?;
    Ok("edit-transform: move, rotate and scale\nlive: run passed".into())
}

async fn capture(owner: &mut Session, other: &mut Session) -> Result<(), String> {
    stand(owner).await?;
    stand(other).await?;
    let known = collect_known(owner, other).await?;
    let prim = world::box_at(owner.agent(), PLACE, SCALE);
    owner
        .send(&prim, true)
        .await
        .map_err(|error| error.to_string())?;
    let seen = wait_box(owner, other, &known).await?;
    // The rez follow-up is a full update. Drain it before the move.
    drain(owner, other, Duration::from_millis(500)).await?;
    let deselect = world::deselect_objects(owner.agent(), &[seen.local_id]);
    owner
        .send(&deselect, true)
        .await
        .map_err(|error| error.to_string())?;
    send_transform(
        owner,
        seen.local_id,
        world::UPDATE_POSITION,
        Vec3::from_array(MOVED),
    )
    .await?;
    wait_terse(owner, other, seen.local_id, MOVED).await?;
    let yaw_z = std::f32::consts::FRAC_PI_4.sin();
    send_transform(
        owner,
        seen.local_id,
        world::UPDATE_ROTATION,
        Vec3::new(0.0, 0.0, yaw_z),
    )
    .await?;
    let expected_w = (1.0 - yaw_z * yaw_z).sqrt();
    wait_full(owner, other, seen.full_id, |object| {
        near(object.scale, [0.5, 0.5, 0.5], 0.02)
            && near4(object.rotation, [0.0, 0.0, yaw_z, expected_w], 1.0e-5)
    })
    .await?;
    send_transform(
        owner,
        seen.local_id,
        world::UPDATE_SCALE,
        Vec3::from_array(SCALED),
    )
    .await?;
    wait_full(owner, other, seen.full_id, |object| {
        near(object.scale, SCALED, 0.02)
    })
    .await?;
    Ok(())
}

async fn send_transform(
    owner: &mut Session,
    local_id: u32,
    kind: u8,
    value: Vec3,
) -> Result<(), String> {
    let message = world::transform(owner.agent(), local_id, kind, value);
    owner
        .send(&message, true)
        .await
        .map_err(|error| error.to_string())
}

pub(super) async fn stand(session: &mut Session) -> Result<(), String> {
    let update = world::agent_update(
        session.agent(),
        Vec3::new(128.0, 128.0, 24.0),
        glam::Quat::IDENTITY,
        0,
    );
    session
        .send(&update, true)
        .await
        .map_err(|error| error.to_string())
}

pub(super) async fn collect_known(
    owner: &mut Session,
    other: &mut Session,
) -> Result<BTreeSet<Uuid>, String> {
    let mut known = BTreeSet::new();
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut quiet = Instant::now();
    while Instant::now() < deadline {
        drive(owner, other).await?;
        let added = note_prims(owner, &mut known) + note_prims(other, &mut known);
        if added > 0 {
            quiet = Instant::now();
        } else if quiet.elapsed() >= Duration::from_secs(2) {
            break;
        }
    }
    Ok(known)
}

fn note_prims(session: &mut Session, known: &mut BTreeSet<Uuid>) -> usize {
    let mut added = 0;
    while let Some(packet) = session.poll_inbox() {
        for object in world::objects_in(&packet) {
            if object.pcode == world::PCODE_PRIM && known.insert(object.full_id) {
                added += 1;
            }
        }
    }
    added
}

pub(super) async fn wait_box(
    owner: &mut Session,
    other: &mut Session,
    known: &BTreeSet<Uuid>,
) -> Result<SeenObject, String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut from_owner = None;
    let mut from_other = None;
    while Instant::now() < deadline {
        drive(owner, other).await?;
        consider(owner, known, &mut from_owner);
        consider(other, known, &mut from_other);
        if let (Some(left), Some(right)) = (from_owner, from_other)
            && left.full_id == right.full_id
        {
            return Ok(left);
        }
    }
    Err(format!(
        "the new box was not at {PLACED:?} scale 0.5 on both circuits"
    ))
}

fn consider(session: &mut Session, known: &BTreeSet<Uuid>, slot: &mut Option<SeenObject>) {
    while let Some(packet) = session.poll_inbox() {
        for object in world::objects_in(&packet) {
            if object.pcode != world::PCODE_PRIM || known.contains(&object.full_id) {
                continue;
            }
            if near(object.position, PLACED, 0.05) && near(object.scale, [0.5, 0.5, 0.5], 0.02) {
                *slot = Some(object);
            }
        }
    }
}

/// Waits for a terse update at `position` on both circuits and returns the
/// position each circuit actually received, so a trace records observed
/// packets rather than what was sent.
pub(super) async fn wait_terse(
    owner: &mut Session,
    other: &mut Session,
    local_id: u32,
    position: [f32; 3],
) -> Result<([f32; 3], [f32; 3]), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut owner_at: Option<[f32; 3]> = None;
    let mut other_at: Option<[f32; 3]> = None;
    while Instant::now() < deadline {
        drive(owner, other).await?;
        if owner_at.is_none() {
            owner_at = terse_seen_at(owner, local_id, position);
        }
        if other_at.is_none() {
            other_at = terse_seen_at(other, local_id, position);
        }
        if let (Some(owner_at), Some(other_at)) = (owner_at, other_at) {
            return Ok((owner_at, other_at));
        }
    }
    Err(format!(
        "the moved box was not a terse update at {position:?} on both circuits; owner {}, observer {}",
        owner_at.is_some(),
        other_at.is_some()
    ))
}

/// The first terse of `local_id` at `position` the inbox carries, draining
/// it like the wait before this function did.
pub(super) fn terse_seen_at(
    session: &mut Session,
    local_id: u32,
    position: [f32; 3],
) -> Option<[f32; 3]> {
    let mut seen = None;
    while let Some(packet) = session.poll_inbox() {
        for (id, avatar, place) in world::terse_in(&packet) {
            if seen.is_none() && !avatar && id == local_id && near(place.to_array(), position, 0.05)
            {
                seen = Some(place.to_array());
            }
        }
    }
    seen
}

async fn wait_full(
    owner: &mut Session,
    other: &mut Session,
    full_id: Uuid,
    ready: impl Fn(&SeenObject) -> bool,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut owner_seen = false;
    let mut other_seen = false;
    while Instant::now() < deadline {
        drive(owner, other).await?;
        owner_seen |= full_at(owner, full_id, &ready);
        other_seen |= full_at(other, full_id, &ready);
        if owner_seen && other_seen {
            return Ok(());
        }
    }
    Err("the edited box was not a full update on both circuits".into())
}

fn full_at(session: &mut Session, full_id: Uuid, ready: &impl Fn(&SeenObject) -> bool) -> bool {
    let mut found = false;
    while let Some(packet) = session.poll_inbox() {
        for object in world::objects_in(&packet) {
            if object.full_id == full_id && ready(&object) {
                found = true;
            }
        }
    }
    found
}

pub(super) async fn drain(
    owner: &mut Session,
    other: &mut Session,
    span: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + span;
    while Instant::now() < deadline {
        drive(owner, other).await?;
        while owner.poll_inbox().is_some() {}
        while other.poll_inbox().is_some() {}
    }
    Ok(())
}

pub(super) async fn drive(owner: &mut Session, other: &mut Session) -> Result<(), String> {
    owner.drive(STEP).await.map_err(|error| error.to_string())?;
    other.drive(STEP).await.map_err(|error| error.to_string())
}

pub(super) fn near(left: [f32; 3], right: [f32; 3], epsilon: f32) -> bool {
    left.iter()
        .zip(right)
        .all(|(a, b)| (a - b).abs() <= epsilon)
}

fn near4(left: [f32; 4], right: [f32; 4], epsilon: f32) -> bool {
    left.iter()
        .zip(right)
        .all(|(a, b)| (a - b).abs() <= epsilon)
}

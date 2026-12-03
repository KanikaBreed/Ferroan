// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The estate owner rezzes a default box and selects it. An observer sees
//! the new prim. Pin8 `c401bceecd` places a coincident ray at `RayEnd` plus
//! half of the 0.5 m scale `AddNewPrim` passes to `GetNewRezLocation`.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use glam::Vec3;
use uuid::Uuid;

use super::{Harness, leave};
use crate::caps::{EqPollError, poll_event_queue};
use crate::session::Session;
use crate::world::{self, SeenObject};

const STEP: Duration = Duration::from_millis(100);
const PLACE: Vec3 = Vec3::new(128.0, 130.0, 22.0);
const SCALE: Vec3 = Vec3::new(0.5, 0.5, 0.5);
/// `AddNewPrim` adds half of its hard-coded 0.5 m scale to `RayEnd.Z`.
const PLACED: [f32; 3] = [128.0, 130.0, 22.25];
const BOX_NAME: &str = "Ferroan Box";
const BOX_DESCRIPTION: &str = "rez prim";

pub async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let (mut owner, _) = super::enter(http, harness, &harness.owner, "last").await?;
    let (mut other, _) = super::enter(http, harness, &harness.chat, "last").await?;
    let result = capture(http, &mut owner, &mut other).await;
    let owner_out = leave(harness, &mut owner, &harness.owner).await;
    let other_out = leave(harness, &mut other, &harness.chat).await;
    result.and(owner_out).and(other_out)?;
    Ok("rez-prim: default box, select, name and description\nlive: run passed".into())
}

async fn capture(
    http: &reqwest::Client,
    owner: &mut Session,
    other: &mut Session,
) -> Result<(), String> {
    stand(owner).await?;
    stand(other).await?;
    let known = collect_known(owner, other).await?;
    let prim = world::box_at(owner.agent(), PLACE, SCALE);
    owner
        .send(&prim, true)
        .await
        .map_err(|error| error.to_string())?;
    let seen = wait_box(owner, other, &known).await?;
    select(owner, seen.local_id).await?;
    wait_text(owner, other, seen.full_id, "Object", "").await?;
    // The rez follow-up has to land before the observer selects, so the next
    // non-owner full update is the one `SelectPrim` sends ahead of properties.
    drain(owner, other, Duration::from_millis(500)).await?;
    select(other, seen.local_id).await?;
    wait_text(other, owner, seen.full_id, "Object", "").await?;
    wait_physics(http, owner, other).await?;
    let name = world::rename(owner.agent(), seen.local_id, BOX_NAME);
    owner
        .send(&name, true)
        .await
        .map_err(|error| error.to_string())?;
    let description = world::describe(owner.agent(), seen.local_id, BOX_DESCRIPTION);
    owner
        .send(&description, true)
        .await
        .map_err(|error| error.to_string())?;
    select(owner, seen.local_id).await?;
    wait_text(owner, other, seen.full_id, BOX_NAME, BOX_DESCRIPTION).await?;
    let deselect = world::deselect_objects(owner.agent(), &[seen.local_id]);
    owner
        .send(&deselect, true)
        .await
        .map_err(|error| error.to_string())?;
    drain(owner, other, Duration::from_millis(500)).await
}

async fn stand(session: &mut Session) -> Result<(), String> {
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

async fn select(owner: &mut Session, local_id: u32) -> Result<(), String> {
    let select = world::select_objects(owner.agent(), &[local_id]);
    owner
        .send(&select, true)
        .await
        .map_err(|error| error.to_string())
}

/// Prim full ids already on the wire before `ObjectAdd`. The standard region
/// store is not empty, so the new box is the id that appears afterwards.
async fn collect_known(owner: &mut Session, other: &mut Session) -> Result<BTreeSet<Uuid>, String> {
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

async fn wait_box(
    owner: &mut Session,
    other: &mut Session,
    known: &BTreeSet<Uuid>,
) -> Result<SeenObject, String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut from_owner = None;
    let mut from_other = None;
    let mut owner_new = Vec::new();
    let mut other_new = Vec::new();
    while Instant::now() < deadline {
        drive(owner, other).await?;
        consider(owner, known, &mut owner_new, &mut from_owner);
        consider(other, known, &mut other_new, &mut from_other);
        if let (Some(left), Some(right)) = (from_owner, from_other)
            && left.full_id == right.full_id
        {
            return Ok(left);
        }
    }
    Err(format!(
        "the new box was not at {PLACED:?} scale 0.5 on both circuits; owner saw {owner_new:?}, observer saw {other_new:?}"
    ))
}

fn consider(
    session: &mut Session,
    known: &BTreeSet<Uuid>,
    seen: &mut Vec<([f32; 3], [f32; 3])>,
    slot: &mut Option<SeenObject>,
) {
    while let Some(packet) = session.poll_inbox() {
        for object in world::objects_in(&packet) {
            if object.pcode != world::PCODE_PRIM || known.contains(&object.full_id) {
                continue;
            }
            let place = (object.position, object.scale);
            if !seen.contains(&place) {
                seen.push(place);
            }
            if near(object.position, PLACED, 0.05) && near(object.scale, [0.5, 0.5, 0.5], 0.02) {
                *slot = Some(object);
            }
        }
    }
}

async fn wait_text(
    owner: &mut Session,
    other: &mut Session,
    object_id: Uuid,
    name: &str,
    description: &str,
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut last = String::new();
    while Instant::now() < deadline {
        drive(owner, other).await?;
        while let Some(packet) = owner.poll_inbox() {
            if let Some((got_name, got_description)) = world::property_text(&packet, object_id) {
                last = format!("{got_name:?} / {got_description:?}");
                if got_name == name && got_description == description {
                    return Ok(());
                }
            }
        }
        // The observer stays on the circuit. Its property replies are not the fixture.
        while other.poll_inbox().is_some() {}
    }
    Err(format!(
        "object properties for {object_id} were {last}, expected {name:?} / {description:?}"
    ))
}

async fn wait_physics(
    http: &reqwest::Client,
    owner: &mut Session,
    other: &mut Session,
) -> Result<(), String> {
    let eq = owner
        .caps()
        .get("EventQueueGet")
        .cloned()
        .ok_or("login supplied no EventQueueGet")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut ack = None;
    while Instant::now() < deadline {
        let http = http.clone();
        let url = eq.clone();
        let pending = ack;
        let poll = tokio::spawn(async move { poll_event_queue(&http, &url, pending).await });
        while Instant::now() < deadline && !poll.is_finished() {
            drive(owner, other).await?;
        }
        if !poll.is_finished() {
            poll.abort();
            break;
        }
        match poll.await.map_err(|_| "event poll task".to_string())? {
            Ok(batch) => {
                ack = Some(batch.id);
                if batch
                    .events
                    .iter()
                    .any(|event| event.message == "ObjectPhysicsProperties")
                {
                    return Ok(());
                }
            }
            Err(EqPollError::Retry) => {}
            Err(EqPollError::Stop) => {
                return Err("event queue closed before ObjectPhysicsProperties".into());
            }
            Err(EqPollError::Fatal(text)) => return Err(text),
        }
    }
    Err("ObjectPhysicsProperties did not arrive".into())
}

async fn drain(owner: &mut Session, other: &mut Session, span: Duration) -> Result<(), String> {
    let deadline = Instant::now() + span;
    while Instant::now() < deadline {
        drive(owner, other).await?;
        while owner.poll_inbox().is_some() {}
        while other.poll_inbox().is_some() {}
    }
    Ok(())
}

async fn drive(owner: &mut Session, other: &mut Session) -> Result<(), String> {
    owner.drive(STEP).await.map_err(|error| error.to_string())?;
    other.drive(STEP).await.map_err(|error| error.to_string())
}

fn near(left: [f32; 3], right: [f32; 3], epsilon: f32) -> bool {
    left.iter()
        .zip(right)
        .all(|(a, b)| (a - b).abs() <= epsilon)
}

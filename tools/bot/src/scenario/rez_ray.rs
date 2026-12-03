// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The estate owner rezzes three default boxes. The first ray has no target
//! and stops above the ground, so Pin8 `c401bceecd` places it at `RayEnd`
//! plus half of the 0.5 m scale. The second is a coincident ray that becomes
//! the target. The third names an id this scene does not have, so
//! `GetClosestIntersectingPrim` returns the hit with no normal offset.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use glam::Vec3;
use uuid::Uuid;

use super::{Harness, leave};
use crate::session::Session;
use crate::world::{self, SeenObject};

const STEP: Duration = Duration::from_millis(100);
const SCALE: Vec3 = Vec3::new(0.5, 0.5, 0.5);
const GROUND_START: Vec3 = Vec3::new(210.0, 50.0, 40.0);
const GROUND_END: Vec3 = Vec3::new(210.0, 50.0, 22.0);
const GROUND_AT: [f32; 3] = [210.0, 50.0, 22.25];
const ANCHOR_AT: Vec3 = Vec3::new(200.0, 40.0, 22.0);
const ANCHOR_PLACED: [f32; 3] = [200.0, 40.0, 22.25];
const TRACE_START: Vec3 = Vec3::new(200.0, 40.0, 40.0);
const TRACE_END: Vec3 = Vec3::new(200.0, 40.0, 10.0);
const TRACE_AT: [f32; 3] = [200.0, 40.0, 22.5];
/// Not a part in this scene, so the ray walks every prim.
const TRACE_TARGET: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);

pub async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let _ = http;
    let (mut owner, _) = super::enter(http, harness, &harness.owner, "last").await?;
    let (mut other, _) = super::enter(http, harness, &harness.chat, "last").await?;
    let result = capture(&mut owner, &mut other).await;
    let owner_out = leave(harness, &mut owner, &harness.owner).await;
    let other_out = leave(harness, &mut other, &harness.chat).await;
    result.and(owner_out).and(other_out)?;
    Ok(format!(
        "rez-ray: ground {GROUND_AT:?}, hit {TRACE_AT:?}\nlive: run passed"
    ))
}

async fn capture(owner: &mut Session, other: &mut Session) -> Result<(), String> {
    stand(owner).await?;
    stand(other).await?;
    let mut known = collect_known(owner, other).await?;
    let ground = world::ray_box(owner.agent(), SCALE, GROUND_START, GROUND_END, Uuid::nil());
    owner
        .send(&ground, true)
        .await
        .map_err(|error| error.to_string())?;
    let ground_seen = wait_at(owner, other, &known, GROUND_AT, "ground").await?;
    known.insert(ground_seen.full_id);
    let anchor = world::box_at(owner.agent(), ANCHOR_AT, SCALE);
    owner
        .send(&anchor, true)
        .await
        .map_err(|error| error.to_string())?;
    let anchor_seen = wait_at(owner, other, &known, ANCHOR_PLACED, "anchor").await?;
    known.insert(anchor_seen.full_id);
    let trace = world::ray_box(owner.agent(), SCALE, TRACE_START, TRACE_END, TRACE_TARGET);
    owner
        .send(&trace, true)
        .await
        .map_err(|error| error.to_string())?;
    let hit = wait_at(owner, other, &known, TRACE_AT, "traced prim").await?;
    if let Some(kind) = miss_name(hit.position) {
        return Err(format!(
            "the traced prim landed on {kind} at {:?}, expected {TRACE_AT:?}",
            hit.position
        ));
    }
    // The permission follow-up is one heartbeat later. Stay long enough for it.
    drain(owner, other, Duration::from_secs(2)).await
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

async fn wait_at(
    owner: &mut Session,
    other: &mut Session,
    known: &BTreeSet<Uuid>,
    place: [f32; 3],
    label: &str,
) -> Result<SeenObject, String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut from_owner = None;
    let mut from_other = None;
    let mut owner_new = Vec::new();
    let mut other_new = Vec::new();
    while Instant::now() < deadline {
        drive(owner, other).await?;
        consider(owner, known, place, &mut owner_new, &mut from_owner);
        consider(other, known, place, &mut other_new, &mut from_other);
        if let (Some(left), Some(right)) = (from_owner, from_other)
            && left.full_id == right.full_id
        {
            return Ok(left);
        }
    }
    Err(format!(
        "the {label} was not at {place:?} scale 0.5 on both circuits; owner saw {owner_new:?}, observer saw {other_new:?}{}",
        miss_hint(&owner_new)
    ))
}

fn consider(
    session: &mut Session,
    known: &BTreeSet<Uuid>,
    place: [f32; 3],
    seen: &mut Vec<([f32; 3], [f32; 3])>,
    slot: &mut Option<SeenObject>,
) {
    while let Some(packet) = session.poll_inbox() {
        for object in world::objects_in(&packet) {
            if object.pcode != world::PCODE_PRIM || known.contains(&object.full_id) {
                continue;
            }
            let found = (object.position, object.scale);
            if !seen.contains(&found) {
                seen.push(found);
            }
            if near(object.position, place, 0.02) && near(object.scale, [0.5, 0.5, 0.5], 0.02) {
                *slot = Some(object);
            }
        }
    }
}

fn miss_name(position: [f32; 3]) -> Option<&'static str> {
    if near(position, [200.0, 40.0, 10.0], 0.05) {
        Some("RayEnd")
    } else if near(position, [200.0, 40.0, 10.25], 0.05) {
        Some("RayEnd plus the scale bump")
    } else if near(position, [200.0, 40.0, 20.0], 0.05) {
        Some("the water plane")
    } else {
        None
    }
}

fn miss_hint(seen: &[([f32; 3], [f32; 3])]) -> String {
    for (position, _) in seen {
        if let Some(kind) = miss_name(*position) {
            return format!("; one sighting is {kind}");
        }
    }
    String::new()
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

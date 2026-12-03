// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The estate owner edits the stored two-part linkset. An observer sees each
//! result. The child position and rotation, and the group move and rotation,
//! are improved terse updates. The uniform group scale is a full update.

use std::time::{Duration, Instant};

use glam::Vec3;
use uuid::Uuid;

use super::{Harness, leave};
use crate::session::Session;
use crate::world;

const STEP: Duration = Duration::from_millis(100);
const ROOT_UUID: &str = "65000000-0000-4000-8000-000000000001";
const CHILD_UUID: &str = "65000000-0000-4000-8000-000000000002";
const ROOT_AT: [f32; 3] = [130.0, 128.0, 40.0];
const CHILD_AT: [f32; 3] = [1.0, 2.0, 0.5];
const ROOT_SCALE: [f32; 3] = [0.5, 0.5, 0.5];
const CHILD_SCALE: [f32; 3] = [0.75, 0.75, 0.75];
/// Child `OffsetPosition` after the type-1 edit.
const CHILD_MOVED: [f32; 3] = [3.0, 2.0, 0.5];
/// Root `AbsolutePosition` after the group move.
const GROUP_MOVED: [f32; 3] = [140.0, 128.0, 40.0];
/// Uniform group scale. The root grows from 0.5 to 1, so the child doubles.
const GROUP_SCALE: [f32; 3] = [1.0, 1.0, 1.0];
const CHILD_SCALED: [f32; 3] = [1.5, 1.5, 1.5];

struct Link {
    root: u32,
    child: u32,
}

struct Seen {
    root: Option<u32>,
    child: Option<u32>,
}

pub async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let (mut owner, _) = super::enter(http, harness, &harness.owner, "last").await?;
    let (mut other, _) = super::enter(http, harness, &harness.chat, "last").await?;
    let result = capture(&mut owner, &mut other).await;
    let owner_out = leave(harness, &mut owner, &harness.owner).await;
    let other_out = leave(harness, &mut other, &harness.chat).await;
    result.and(owner_out).and(other_out)?;
    Ok("edit-linkset: child, group move, group rotation and group scale\nlive: run passed".into())
}

async fn capture(owner: &mut Session, other: &mut Session) -> Result<(), String> {
    stand(owner).await?;
    stand(other).await?;
    let link = wait_link(owner, other).await?;
    drain(owner, other, Duration::from_millis(400)).await?;
    let yaw_z = std::f32::consts::FRAC_PI_4.sin();

    send(owner, link.child, world::UPDATE_POSITION, CHILD_MOVED).await?;
    wait_terse(owner, other, link.child, CHILD_MOVED).await?;
    drain(owner, other, Duration::from_millis(300)).await?;

    send(owner, link.child, world::UPDATE_ROTATION, [0.0, 0.0, yaw_z]).await?;
    wait_terse(owner, other, link.child, CHILD_MOVED).await?;
    drain(owner, other, Duration::from_millis(300)).await?;

    send(owner, link.root, world::UPDATE_GROUP_POSITION, GROUP_MOVED).await?;
    wait_terse(owner, other, link.root, GROUP_MOVED).await?;
    drain(owner, other, Duration::from_millis(300)).await?;

    send(
        owner,
        link.root,
        world::UPDATE_GROUP_ROTATION,
        [0.0, 0.0, yaw_z],
    )
    .await?;
    wait_terse(owner, other, link.root, GROUP_MOVED).await?;
    drain(owner, other, Duration::from_millis(300)).await?;

    send(owner, link.root, world::UPDATE_GROUP_SCALE, GROUP_SCALE).await?;
    wait_scale(owner, other, &link).await?;
    Ok(())
}

async fn send(owner: &mut Session, local_id: u32, kind: u8, value: [f32; 3]) -> Result<(), String> {
    let message = world::transform(owner.agent(), local_id, kind, Vec3::from_array(value));
    owner
        .send(&message, true)
        .await
        .map_err(|error| error.to_string())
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

async fn wait_link(owner: &mut Session, other: &mut Session) -> Result<Link, String> {
    let root_id = parse_id(ROOT_UUID)?;
    let child_id = parse_id(CHILD_UUID)?;
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut owner_seen = Seen {
        root: None,
        child: None,
    };
    let mut other_seen = Seen {
        root: None,
        child: None,
    };
    while Instant::now() < deadline {
        drive(owner, other).await?;
        note(owner, root_id, child_id, &mut owner_seen);
        note(other, root_id, child_id, &mut other_seen);
        if let (Some(left), Some(right)) = (owner_seen.link(), other_seen.link()) {
            if left.root != right.root || left.child != right.child {
                return Err(format!(
                    "link local ids differ: owner {}:{} observer {}:{}",
                    left.root, left.child, right.root, right.child
                ));
            }
            return Ok(left);
        }
    }
    Err("the stored box and its child were not on both circuits".into())
}

impl Seen {
    fn link(&self) -> Option<Link> {
        Some(Link {
            root: self.root?,
            child: self.child?,
        })
    }
}

fn note(session: &mut Session, root_id: Uuid, child_id: Uuid, seen: &mut Seen) {
    while let Some(packet) = session.poll_inbox() {
        for object in world::objects_in(&packet) {
            if object.full_id == root_id
                && near(object.position, ROOT_AT, 0.05)
                && near(object.scale, ROOT_SCALE, 0.02)
            {
                seen.root = Some(object.local_id);
            }
            if object.full_id == child_id
                && near(object.position, CHILD_AT, 0.05)
                && near(object.scale, CHILD_SCALE, 0.02)
            {
                seen.child = Some(object.local_id);
            }
        }
    }
}

async fn wait_terse(
    owner: &mut Session,
    other: &mut Session,
    local_id: u32,
    position: [f32; 3],
) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut owner_seen = false;
    let mut other_seen = false;
    while Instant::now() < deadline {
        drive(owner, other).await?;
        owner_seen |= terse_at(owner, local_id, position);
        other_seen |= terse_at(other, local_id, position);
        if owner_seen && other_seen {
            return Ok(());
        }
    }
    Err(format!(
        "terse local {local_id} was not at {position:?} on both circuits; owner {owner_seen}, observer {other_seen}"
    ))
}

fn terse_at(session: &mut Session, local_id: u32, position: [f32; 3]) -> bool {
    let mut found = false;
    while let Some(packet) = session.poll_inbox() {
        for (id, avatar, place) in world::terse_in(&packet) {
            if !avatar && id == local_id && near(place.to_array(), position, 0.05) {
                found = true;
            }
        }
    }
    found
}

async fn wait_scale(owner: &mut Session, other: &mut Session, link: &Link) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut owner_seen = false;
    let mut other_seen = false;
    while Instant::now() < deadline {
        drive(owner, other).await?;
        owner_seen |= scaled(owner, link);
        other_seen |= scaled(other, link);
        if owner_seen && other_seen {
            return Ok(());
        }
    }
    Err(format!(
        "the scaled linkset was not a full update on both circuits; owner {owner_seen}, observer {other_seen}"
    ))
}

fn scaled(session: &mut Session, link: &Link) -> bool {
    let mut root = false;
    let mut child = false;
    while let Some(packet) = session.poll_inbox() {
        for object in world::objects_in(&packet) {
            if object.local_id == link.root && near(object.scale, GROUP_SCALE, 0.02) {
                root = true;
            }
            if object.local_id == link.child && near(object.scale, CHILD_SCALED, 0.02) {
                child = true;
            }
        }
    }
    root && child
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

fn parse_id(text: &str) -> Result<Uuid, String> {
    Uuid::parse_str(text).map_err(|_| format!("stored uuid {text}"))
}

fn near(left: [f32; 3], right: [f32; 3], epsilon: f32) -> bool {
    left.iter()
        .zip(right)
        .all(|(a, b)| (a - b).abs() <= epsilon)
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `perm-deny`: a non-owner denied an edit and a take-copy, beside the
//! owner allowed both.
//!
//! The estate owner rezzes a default box. The second account (not the
//! owner, no group, no friendship) moves it and takes a copy: the move is
//! refused by `CanMoveObject` (`SceneGraph.UpdatePrimGroupPosition`), and
//! the take-copy by `CanTakeCopyObject`, which puts the group on
//! `noPermtakeCopyGroups` and sends the requester `SendAlertMessage`
//! (`Scene.Inventory.cs` 2935–2948 and 2997–3013 at Pin9, unchanged at
//! Pin10). The owner then takes a copy, which lands in the Objects folder
//! and leaves the box, and moves it, which the non-owner sees. Both
//! circuits are captured; the harness compares them with the C# capture.
//!
//! C# answers the owner's added item with an `UpdateCreateInventoryItem`
//! (`Scene.Inventory.cs` 635). Ferroan holds that reply for P2.8d2
//! (`crates/ferroan-scene/src/take.rs` 53), as the P2.5c1 record and the
//! object-properties fixture did, so the trace does not compare it; the
//! take oracle's `createUpdates` keeps the gap visible.

use std::time::{Duration, Instant};

use ferroan_llsd::Llsd;
use glam::Vec3;
use uuid::Uuid;

use super::edit_transform::{
    MOVED, PLACE, PLACED, SCALE, collect_known, drain, drive, near, stand, wait_box, wait_terse,
};
use super::{Harness, fetch_folder, leave};
use crate::login::LoginResponse;
use crate::session::Session;
use crate::world;

/// Where the non-owner tries to move the box.
const DENIED_MOVE: [f32; 3] = [116.0, 130.0, 22.25];
/// How long a refusal has to stay quiet on both circuits.
const QUIET: Duration = Duration::from_secs(2);
const WAIT: Duration = Duration::from_secs(15);

/// What each circuit received about the box, in order, by step. The
/// harness keeps the C# run's trace as the fixture and compares a Ferroan
/// run with it.
#[derive(Debug, Default)]
pub struct Trace {
    pub line: String,
    /// `(step, circuit, event)`. The circuit is `owner` or `requester`.
    pub events: Vec<(&'static str, &'static str, String)>,
    /// Item names in each Objects folder: before the requester's take-copy,
    /// after it, and after the owner's.
    pub inventory: Vec<(&'static str, &'static str, Vec<String>)>,
}

pub async fn run(http: &reqwest::Client, harness: &Harness) -> Result<String, String> {
    let trace = observe(http, harness).await?;
    Ok(format!("{}\nlive: run passed", trace.line))
}

pub async fn observe(http: &reqwest::Client, harness: &Harness) -> Result<Trace, String> {
    let (mut owner, owner_login) = super::enter(http, harness, &harness.owner, "last").await?;
    let (mut other, other_login) = super::enter(http, harness, &harness.chat, "last").await?;
    let mut trace = Trace::default();
    let result = exercise(
        http,
        &mut owner,
        &owner_login,
        &mut other,
        &other_login,
        &mut trace,
    )
    .await;
    let owner_out = leave(harness, &mut owner, &harness.owner).await;
    let other_out = leave(harness, &mut other, &harness.chat).await;
    let (alert, owner_item) = result?;
    owner_out.and(other_out)?;
    trace.line = format!(
        "perm-deny: pass (non-owner move refused with no update on either circuit, non-owner take-copy refused with the alert \"{alert}\" on the requester only and no item, owner take-copy added \"{owner_item}\" to Objects and kept the box, owner move seen by the non-owner)"
    );
    Ok(trace)
}

async fn exercise(
    http: &reqwest::Client,
    owner: &mut Session,
    owner_login: &LoginResponse,
    other: &mut Session,
    other_login: &LoginResponse,
    trace: &mut Trace,
) -> Result<(String, String), String> {
    let owner_objects = objects_folder(owner_login)?;
    let other_objects = objects_folder(other_login)?;
    stand(owner).await?;
    stand(other).await?;
    let known = collect_known(owner, other).await?;
    let prim = world::box_at(owner.agent(), PLACE, SCALE);
    owner
        .send(&prim, true)
        .await
        .map_err(|error| error.to_string())?;
    let seen = wait_box(owner, other, &known).await?;
    drain(owner, other, Duration::from_millis(500)).await?;
    let deselect = world::deselect_objects(owner.agent(), &[seen.local_id]);
    owner
        .send(&deselect, true)
        .await
        .map_err(|error| error.to_string())?;
    drain(owner, other, Duration::from_millis(500)).await?;
    let mut watch = Watch {
        local_id: seen.local_id,
        full_id: seen.full_id,
        step: "refused-move",
        trace,
    };

    // 1. The non-owner's move is refused. Neither circuit sees the box move.
    let refused = world::transform(
        other.agent(),
        seen.local_id,
        world::UPDATE_POSITION,
        Vec3::from_array(DENIED_MOVE),
    );
    other
        .send(&refused, true)
        .await
        .map_err(|error| error.to_string())?;
    let moved = watch.quiet(owner, other).await?;
    if let Some(at) = moved.moved {
        return Err(format!("the refused move reached a circuit at {at:?}"));
    }
    if let Some(text) = moved.owner.alert.or(moved.other.alert) {
        return Err(format!("the refused move sent an alert: {text}"));
    }

    // 2. The non-owner's take-copy is refused with an alert to the requester.
    watch.step = "refused-copy";
    let other_before = items(http, other, other_objects).await?;
    let owner_before = items(http, owner, owner_objects).await?;
    let take = world::take_copy(other.agent(), seen.local_id);
    other
        .send(&take, true)
        .await
        .map_err(|error| error.to_string())?;
    let mut alert = None;
    let mut owner_alert = None;
    let deadline = Instant::now() + WAIT;
    while alert.is_none() && Instant::now() < deadline {
        drive(owner, other).await?;
        let (owner_seen, other_seen) = watch.scan(owner, other);
        owner_alert = owner_alert.or(owner_seen.alert);
        alert = other_seen.alert;
        if owner_seen.killed || other_seen.killed {
            return Err("the refused take-copy killed the box".into());
        }
        if let Some(at) = owner_seen.moved.or(other_seen.moved) {
            return Err(format!("the refused take-copy moved the box to {at:?}"));
        }
    }
    let Some(alert) = alert else {
        return Err("the requester received no alert for the refused take-copy".into());
    };
    let after = watch.quiet(owner, other).await?;
    if let Some(text) = owner_alert.or(after.owner.alert) {
        return Err(format!("the owner received the requester's alert: {text}"));
    }
    if let Some(at) = after.moved {
        return Err(format!("the refused take-copy moved the box to {at:?}"));
    }
    let other_after = items(http, other, other_objects).await?;
    let owner_after = items(http, owner, owner_objects).await?;
    if other_after != other_before || owner_after != owner_before {
        return Err(format!(
            "the refused take-copy changed an Objects folder (requester {} to {} items, owner {} to {})",
            other_before.len(),
            other_after.len(),
            owner_before.len(),
            owner_after.len()
        ));
    }
    watch
        .trace
        .inventory
        .push(("before", "requester", names(&other_before)));
    watch
        .trace
        .inventory
        .push(("before", "owner", names(&owner_before)));
    watch
        .trace
        .inventory
        .push(("refused-copy", "requester", names(&other_after)));
    watch
        .trace
        .inventory
        .push(("refused-copy", "owner", names(&owner_after)));

    // 3. The owner's take-copy adds an item and keeps the box.
    watch.step = "owner-copy";
    let take = world::take_copy(owner.agent(), seen.local_id);
    owner
        .send(&take, true)
        .await
        .map_err(|error| error.to_string())?;
    let deadline = Instant::now() + WAIT;
    let mut added = None;
    let mut owner_now = Vec::new();
    while added.is_none() && Instant::now() < deadline {
        let poll_until = Instant::now() + Duration::from_millis(500);
        while Instant::now() < poll_until {
            drive(owner, other).await?;
            let (owner_seen, other_seen) = watch.scan(owner, other);
            if owner_seen.killed || other_seen.killed {
                return Err("the owner's take-copy killed the box".into());
            }
            if let Some(text) = owner_seen.alert.or(other_seen.alert) {
                return Err(format!("the owner's take-copy sent an alert: {text}"));
            }
        }
        owner_now = items(http, owner, owner_objects).await?;
        added = owner_now
            .iter()
            .find(|item| !owner_before.contains(item))
            .map(|(name, _)| name.clone());
    }
    let Some(owner_item) = added else {
        return Err("the owner's take-copy added no item to Objects".into());
    };
    let after = watch.quiet(owner, other).await?;
    if after.owner.killed || after.other.killed || after.moved.is_some() {
        return Err("the owner's take-copy changed the box".into());
    }
    let other_now = items(http, other, other_objects).await?;
    if other_now != other_before {
        return Err("the owner's take-copy changed the non-owner's Objects folder".into());
    }
    watch
        .trace
        .inventory
        .push(("owner-copy", "requester", names(&other_now)));
    watch
        .trace
        .inventory
        .push(("owner-copy", "owner", names(&owner_now)));

    // 4. The owner's move is allowed and the non-owner sees it.
    watch.step = "owner-move";
    let allowed = world::transform(
        owner.agent(),
        seen.local_id,
        world::UPDATE_POSITION,
        Vec3::from_array(MOVED),
    );
    owner
        .send(&allowed, true)
        .await
        .map_err(|error| error.to_string())?;
    // The recorded positions are the ones each circuit actually received,
    // like every other step's entries, not the position the bot sent.
    let (owner_at, other_at) = wait_terse(owner, other, seen.local_id, MOVED).await?;
    watch.record("owner", &format!("terse at {}", rounded(owner_at)));
    watch.record("requester", &format!("terse at {}", rounded(other_at)));
    Ok((alert, owner_item))
}

fn names(items: &[(String, Uuid)]) -> Vec<String> {
    let mut names: Vec<String> = items.iter().map(|(name, _)| name.clone()).collect();
    names.sort();
    names
}

/// The box, the step in progress, and the trace each read appends to.
struct Watch<'a> {
    local_id: u32,
    full_id: Uuid,
    step: &'static str,
    trace: &'a mut Trace,
}

#[derive(Default)]
struct Seen {
    alert: Option<String>,
    killed: bool,
    moved: Option<[f32; 3]>,
}

struct Quiet {
    moved: Option<[f32; 3]>,
    owner: Seen,
    other: Seen,
}

impl Watch<'_> {
    fn record(&mut self, circuit: &'static str, event: &str) {
        self.trace
            .events
            .push((self.step, circuit, event.to_owned()));
    }

    /// Read both inboxes.
    fn scan(&mut self, owner: &mut Session, other: &mut Session) -> (Seen, Seen) {
        (self.look(owner, "owner"), self.look(other, "requester"))
    }

    /// Alerts, a kill of the box, a box away from where it was placed, its
    /// full updates, and inventory replies.
    fn look(&mut self, session: &mut Session, circuit: &'static str) -> Seen {
        let mut seen = Seen::default();
        while let Some(packet) = session.poll_inbox() {
            if let Some(text) = world::alert_text(&packet) {
                self.record(circuit, &format!("AlertMessage \"{text}\""));
                seen.alert.get_or_insert(text);
            }
            if world::killed(&packet).contains(&self.local_id) {
                self.record(circuit, "KillObject box");
                seen.killed = true;
            }
            // The `UpdateCreateInventoryItem` reply Ferroan holds for
            // P2.8d2 stays out of the trace, as the module doc says.
            for (id, avatar, place) in world::terse_in(&packet) {
                if avatar || id != self.local_id {
                    continue;
                }
                let at = place.to_array();
                self.record(circuit, &format!("terse at {}", rounded(at)));
                if !near(at, PLACED, 0.05) {
                    seen.moved.get_or_insert(at);
                }
            }
            for object in world::objects_in(&packet) {
                if object.full_id != self.full_id {
                    continue;
                }
                self.record(circuit, &format!("full at {}", rounded(object.position)));
                if !near(object.position, PLACED, 0.05) {
                    seen.moved.get_or_insert(object.position);
                }
            }
        }
        seen
    }

    /// Drive both circuits for [`QUIET`]. A kill fails at once.
    async fn quiet(&mut self, owner: &mut Session, other: &mut Session) -> Result<Quiet, String> {
        let deadline = Instant::now() + QUIET;
        let mut out = Quiet {
            moved: None,
            owner: Seen::default(),
            other: Seen::default(),
        };
        while Instant::now() < deadline {
            drive(owner, other).await?;
            let (owner_seen, other_seen) = self.scan(owner, other);
            if owner_seen.killed || other_seen.killed {
                return Err("a refused request killed the box".into());
            }
            out.moved = out.moved.or(owner_seen.moved).or(other_seen.moved);
            out.owner.alert = out.owner.alert.or(owner_seen.alert);
            out.other.alert = out.other.alert.or(other_seen.alert);
        }
        Ok(out)
    }
}

/// Positions to a centimetre, so float noise does not reach the trace.
fn rounded(at: [f32; 3]) -> String {
    let [x, y, z] = at.map(|value| (value * 100.0).round() / 100.0);
    format!("[{x}, {y}, {z}]")
}

/// The login skeleton's Objects folder.
fn objects_folder(login: &LoginResponse) -> Result<Uuid, String> {
    for folder in login.raw.get("inventory-skeleton").as_array() {
        let name = folder.get("name").as_str().trim_matches('"');
        let id = folder.get("folder_id").as_uuid();
        if name == "Objects" && !id.is_nil() {
            return Ok(id);
        }
    }
    Err("the login skeleton has no Objects folder".into())
}

/// The items in one folder, as `(name, item id)`, sorted.
async fn items(
    http: &reqwest::Client,
    session: &Session,
    folder: Uuid,
) -> Result<Vec<(String, Uuid)>, String> {
    let reply = fetch_folder(http, session, folder, session.agent().agent_id).await?;
    let mut out = Vec::new();
    for entry in reply.get("folders").as_array() {
        if entry.get("folder_id").as_uuid() != folder {
            continue;
        }
        for item in entry.get("items").as_array() {
            out.push(item_key(item));
        }
    }
    out.sort();
    Ok(out)
}

fn item_key(item: &Llsd) -> (String, Uuid) {
    (
        item.get("name").as_str().to_owned(),
        item.get("item_id").as_uuid(),
    )
}

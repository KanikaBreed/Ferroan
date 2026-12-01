// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Seated linkset crossing on two C# regions. The rider sends `AgentRequestSit`
//! and then the same group-position edit as the riderless crossing. The bot
//! follows the event-queue `CrossedRegion` and does not teleport.

use super::{
    AbortPoll, Account, HANDSHAKE, Harness, STEP, Session, apply_hint, crossing_ready,
    drive_parked, enter, leave,
};
use ferroan_protocol::Msg;
use ferroan_protocol::msgs::{AgentRequestSit, AgentSit, AvatarSitResponse, ObjectUpdate};
use glam::Vec3;
use std::net::SocketAddr;
use std::time::{Duration, Instant};
use uuid::Uuid;

const ROOT: Uuid = Uuid::from_u128(0x65000000_0000_4000_8000_000000000001);
const SEAT_X: f32 = 130.0;
const SEAT_Y: f32 = 128.0;
const SIT_WAIT: Duration = Duration::from_secs(20);
const CROSS_WAIT: Duration = Duration::from_secs(70);
/// BasicPhysics does not sit an avatar. The non-physics path allows 10 m.
const SIT_REACH: f32 = 8.0;

async fn arrive(
    http: &reqwest::Client,
    h: &Harness,
    account: &Account,
    start: &str,
    expected: Uuid,
    camera: Vec3,
) -> Result<Session, String> {
    let (mut session, _) = enter(http, h, account, start).await?;
    if session.region_id() != Some(expected) {
        return Err("seated crossing viewer arrived on the wrong region".into());
    }
    session
        .send(&world_update(&session, camera), true)
        .await
        .map_err(|e| e.to_string())?;
    Ok(session)
}

fn world_update(session: &Session, camera: Vec3) -> ferroan_protocol::msgs::AgentUpdate {
    super::world::agent_update(session.agent(), camera, glam::Quat::IDENTITY, 0)
}

async fn drive_pair(a: &mut Session, b: &mut Session) -> Result<(), String> {
    a.drive(STEP).await.map_err(|e| e.to_string())?;
    b.drive(STEP).await.map_err(|e| e.to_string())?;
    Ok(())
}

fn root_seen(packet: &ferroan_protocol::IncomingPacket, x: f32) -> Option<(u32, f32)> {
    super::world::objects_in(packet)
        .into_iter()
        .find_map(|part| {
            if part.full_id == ROOT && (part.position[0] - x).abs() < 0.05 {
                Some((part.local_id, part.position[2]))
            } else {
                None
            }
        })
}

fn avatar_parent(packet: &ferroan_protocol::IncomingPacket, agent: Uuid) -> Option<u32> {
    if packet.id != ObjectUpdate::ID {
        return None;
    }
    let update = packet.decode::<ObjectUpdate>().ok()?;
    update.object_data.iter().find_map(|block| {
        if block.full_id == agent && block.p_code == super::world::PCODE_AVATAR {
            Some(block.parent_id)
        } else {
            None
        }
    })
}

fn note_height(avatar_z: &mut Option<f32>, stable: &mut Option<Instant>, z: f32) {
    if avatar_z.is_some_and(|seen| (seen - z).abs() > 0.05) {
        *stable = None;
    }
    *avatar_z = Some(z);
    stable.get_or_insert_with(Instant::now);
}

/// Read the landed avatar and the seed prim. Lower the prim when the
/// vertical gap would fail the 10 m non-physics sit check.
async fn prepare(
    rider: &mut Session,
    observer: &mut Session,
    parked: &mut Vec<Session>,
) -> Result<(u32, f32), String> {
    let agent = rider.agent().agent_id;
    let mut avatar_local = None;
    let mut avatar_z = None;
    let mut root = None;
    let mut stable = None;
    let deadline = Instant::now() + HANDSHAKE;
    while Instant::now() < deadline {
        drive_pair(rider, observer).await?;
        drive_parked(parked).await;
        while observer.poll_inbox().is_some() {}
        while let Some(packet) = rider.poll_inbox() {
            if let Some(position) = super::world::movement_position(&packet) {
                note_height(&mut avatar_z, &mut stable, position.z);
            }
            if let Some(seen) = root_seen(&packet, SEAT_X) {
                root = Some(seen);
            }
            if packet.id == ObjectUpdate::ID
                && let Ok(update) = packet.decode::<ObjectUpdate>()
            {
                for block in &update.object_data {
                    if block.full_id == agent && block.p_code == super::world::PCODE_AVATAR {
                        avatar_local = Some(block.id);
                        if let Some(position) =
                            super::world::position_in_object_data(&block.object_data)
                        {
                            note_height(&mut avatar_z, &mut stable, position.z);
                        }
                    }
                }
            }
            for (local, _avatar, position) in super::world::terse_in(&packet) {
                if Some(local) == avatar_local {
                    note_height(&mut avatar_z, &mut stable, position.z);
                }
            }
        }
        if root.is_some() && stable.is_some_and(|since| since.elapsed() >= Duration::from_secs(1)) {
            break;
        }
    }
    let (local, root_z) = root.ok_or("rider did not receive the crossing root")?;
    let avatar_z = avatar_z.ok_or("rider did not report a position")?;
    if (root_z - avatar_z).abs() <= SIT_REACH {
        return Ok((local, root_z));
    }
    let seat_z = avatar_z + 1.0;
    rider
        .send(
            &super::world::transform(
                rider.agent(),
                local,
                8 | super::world::UPDATE_POSITION,
                Vec3::new(SEAT_X, SEAT_Y, seat_z),
            ),
            true,
        )
        .await
        .map_err(|e| e.to_string())?;
    // A local group move is confirmed with ImprovedTerseObjectUpdate, not a
    // second full ObjectUpdate. Pin9 SceneObjectGroup.doChangeObject schedules
    // a group terse update for ObjectChangeType.groupP.
    let deadline = Instant::now() + SIT_WAIT;
    while Instant::now() < deadline {
        drive_pair(rider, observer).await?;
        drive_parked(parked).await;
        while observer.poll_inbox().is_some() {}
        while let Some(packet) = rider.poll_inbox() {
            if let Some((id, z)) = root_seen(&packet, SEAT_X)
                && (z - seat_z).abs() < 0.5
            {
                return Ok((id, z));
            }
            for (id, avatar, position) in super::world::terse_in(&packet) {
                if !avatar
                    && id == local
                    && (position.x - SEAT_X).abs() < 0.05
                    && (position.z - seat_z).abs() < 0.5
                {
                    return Ok((id, position.z));
                }
            }
        }
    }
    Err("could not lower the prim to the rider".into())
}

async fn sit(
    rider: &mut Session,
    observer: &mut Session,
    avatar: Uuid,
    parked: &mut Vec<Session>,
) -> Result<(), String> {
    let mut request = AgentRequestSit::default();
    request.agent_data.agent_id = rider.agent().agent_id;
    request.agent_data.session_id = rider.agent().session_id;
    request.target_object.target_id = ROOT;
    request.target_object.offset = Vec3::ZERO;
    rider
        .send(&request, true)
        .await
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + SIT_WAIT;
    let mut answered = false;
    let mut seated = false;
    while Instant::now() < deadline && !(answered && seated) {
        drive_pair(rider, observer).await?;
        drive_parked(parked).await;
        while observer.poll_inbox().is_some() {}
        while let Some(packet) = rider.poll_inbox() {
            if packet.id == AvatarSitResponse::ID {
                let response = packet
                    .decode::<AvatarSitResponse>()
                    .map_err(|e| e.to_string())?;
                if response.sit_object.id != ROOT {
                    return Err("sit response named a different object".into());
                }
                if !answered {
                    answered = true;
                    let mut confirm = AgentSit::default();
                    confirm.agent_data.agent_id = rider.agent().agent_id;
                    confirm.agent_data.session_id = rider.agent().session_id;
                    rider
                        .send(&confirm, true)
                        .await
                        .map_err(|e| e.to_string())?;
                }
            }
            if avatar_parent(&packet, avatar).is_some_and(|parent| parent != 0) {
                seated = true;
            }
        }
    }
    if answered && seated {
        Ok(())
    } else {
        Err("the region did not seat the rider on the linkset".into())
    }
}

/// Open the rider's child on the neighbour without becoming root.
///
/// `UpdateAgent` for a border cross waits until that presence exists, and
/// the source sends `CrossedRegion` only after the update returns. A viewer
/// already in range has this circuit from `EnableSimulator`.
async fn open_neighbour_child(
    http: &reqwest::Client,
    rider: &mut Session,
    observer: &mut Session,
    handle: u64,
) -> Result<Session, String> {
    let eq_url = rider
        .caps()
        .get("EventQueueGet")
        .cloned()
        .ok_or("the rider has no event queue")?;
    let deadline = Instant::now() + HANDSHAKE;
    let mut ack = None;
    let mut enabled = false;
    let mut seed = None;
    let mut addr = None;
    let mut poll = AbortPoll::default();
    poll.spawn(http, &eq_url, ack);
    while Instant::now() < deadline && !(enabled && seed.is_some()) {
        drive_pair(rider, observer).await?;
        if !poll.is_finished() {
            continue;
        }
        let Some(task) = poll.take() else {
            return Err("event-queue poll finished without a task".into());
        };
        match task.await {
            Ok(Ok(batch)) => {
                ack = Some(batch.id);
                for event in batch.events {
                    let Some(hint) = crate::caps::crossing_hint(&event.message, &event.body) else {
                        continue;
                    };
                    let hinted = SocketAddr::from((hint.ip, hint.port));
                    if event.message == "EnableSimulator" && hint.handle == Some(handle) {
                        if addr.is_some_and(|seen| seen != hinted) {
                            return Err(
                                "neighbour seed address does not match EnableSimulator".into()
                            );
                        }
                        enabled = true;
                        addr = Some(hinted);
                    } else if event.message == "EstablishAgentCommunication"
                        && let Some(found) = hint.seed
                    {
                        if addr.is_some_and(|seen| seen != hinted) {
                            continue;
                        }
                        seed = Some(found);
                        addr = Some(hinted);
                    }
                }
            }
            Ok(Err(crate::caps::EqPollError::Retry)) => {}
            Ok(Err(crate::caps::EqPollError::Stop)) => {
                return Err("event queue closed before the neighbour child".into());
            }
            Ok(Err(crate::caps::EqPollError::Fatal(text))) => return Err(text),
            Err(_) => return Err("event queue poll stopped".into()),
        }
        if !(enabled && seed.is_some()) {
            poll.spawn(http, &eq_url, ack);
        }
    }
    drop(poll);
    let seed = seed.ok_or("the home region did not offer a neighbour seed")?;
    if !enabled {
        return Err("the home region did not enable the neighbour".into());
    }
    let addr = addr.ok_or("the neighbour child has no address")?;
    let mut child = Session::connect(addr, rider.agent())
        .await
        .map_err(|e| e.to_string())?;
    crate::caps::request_seed(http, &seed)
        .await
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + HANDSHAKE;
    while child.region_id().is_none() && Instant::now() < deadline {
        drive_pair(rider, observer).await?;
        child.drive(STEP).await.map_err(|e| e.to_string())?;
    }
    if child.region_id().is_none() {
        return Err("the neighbour child did not complete the region handshake".into());
    }
    child
        .send_viewer_settings()
        .await
        .map_err(|e| e.to_string())?;
    Ok(child)
}

async fn edit(session: &mut Session, root: u32, x: f32, z: f32) -> Result<(), String> {
    session
        .send(
            &super::world::transform(
                session.agent(),
                root,
                8 | super::world::UPDATE_POSITION,
                Vec3::new(x, SEAT_Y, z),
            ),
            true,
        )
        .await
        .map_err(|e| e.to_string())
}

async fn await_crossed(
    http: &reqwest::Client,
    from: &mut Session,
    mut observer: Option<&mut Session>,
    parked: &mut Vec<Session>,
    handle: u64,
    arrived: &mut Option<u32>,
    arrival_x: f32,
) -> Result<super::Dest, String> {
    let eq_url = from
        .caps()
        .get("EventQueueGet")
        .cloned()
        .ok_or("the source region advertised no event queue")?;
    let deadline = Instant::now() + CROSS_WAIT;
    let mut ack = None;
    let mut dest = None;
    let mut pending_seed = None;
    let mut poll = AbortPoll::default();
    poll.spawn(http, &eq_url, ack);
    while !crossing_ready(&dest) && Instant::now() < deadline {
        from.drive(STEP).await.map_err(|e| e.to_string())?;
        if let Some(observer) = observer.as_deref_mut() {
            observer.drive(STEP).await.map_err(|e| e.to_string())?;
            while let Some(packet) = observer.poll_inbox() {
                if let Some((local, _)) = root_seen(&packet, arrival_x) {
                    *arrived = Some(local);
                }
            }
        }
        drive_parked(parked).await;
        while let Some(packet) = from.poll_inbox() {
            if let Some(reason) = super::world::teleport_failure(&packet) {
                return Err(format!("seated crossing failed: {reason}"));
            }
        }
        if poll.is_finished() {
            let Some(task) = poll.take() else {
                return Err("event-queue poll finished without a task".into());
            };
            match task.await {
                Ok(Ok(batch)) => {
                    ack = Some(batch.id);
                    for event in batch.events {
                        if let Some(hint) = crate::caps::crossing_hint(&event.message, &event.body)
                        {
                            apply_hint(&mut dest, &mut pending_seed, &hint, handle, None)?;
                        }
                    }
                }
                Ok(Err(crate::caps::EqPollError::Retry)) => {}
                Ok(Err(crate::caps::EqPollError::Stop)) => {
                    return Err("event queue closed before CrossedRegion".into());
                }
                Ok(Err(crate::caps::EqPollError::Fatal(text))) => return Err(text),
                Err(_) => return Err("event queue poll stopped".into()),
            }
            if !crossing_ready(&dest) {
                poll.spawn(http, &eq_url, ack);
            }
        }
    }
    drop(poll);
    dest.filter(|dest| dest.finish && !dest.seed.is_empty())
        .ok_or_else(|| format!("no CrossedRegion for handle {handle}"))
}

async fn open_root(
    http: &reqwest::Client,
    dest: &super::Dest,
    agent: crate::session::Agent,
    parked: &mut Vec<Session>,
) -> Result<Session, String> {
    if let Some(index) = parked
        .iter()
        .position(|session| session.sim_addr() == dest.addr)
    {
        let mut session = parked.swap_remove(index);
        // A border cross does not repeat RegionHandshake. resume_as_root
        // waits for one and times out after the region has already made the
        // child the root.
        session
            .complete_border_cross(http, &dest.seed, HANDSHAKE)
            .await
            .map_err(|e| e.to_string())?;
        return Ok(session);
    }
    let mut session = Session::connect(dest.addr, agent)
        .await
        .map_err(|e| e.to_string())?;
    session
        .run_until_ready(http, &dest.seed, HANDSHAKE)
        .await
        .map_err(|e| e.to_string())?;
    Ok(session)
}

async fn settle(session: &mut Session, parked: &mut Vec<Session>) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        session.drive(STEP).await.map_err(|e| e.to_string())?;
        drive_parked(parked).await;
    }
    Ok(())
}

async fn wait_root(
    session: &mut Session,
    parked: &mut Vec<Session>,
    x: f32,
) -> Result<(u32, f32, bool), String> {
    let agent = session.agent().agent_id;
    let mut seated = false;
    let deadline = Instant::now() + SIT_WAIT;
    while Instant::now() < deadline {
        session.drive(STEP).await.map_err(|e| e.to_string())?;
        drive_parked(parked).await;
        while let Some(packet) = session.poll_inbox() {
            if avatar_parent(&packet, agent).is_some_and(|parent| parent != 0) {
                seated = true;
            }
            if let Some((id, z)) = root_seen(&packet, x) {
                return Ok((id, z, seated));
            }
        }
    }
    Err(format!("rider did not receive the linkset at x={x}"))
}

async fn ensure_seated(session: &mut Session, parked: &mut Vec<Session>) -> Result<(), String> {
    let agent = session.agent().agent_id;
    let deadline = Instant::now() + Duration::from_secs(8);
    while Instant::now() < deadline {
        session.drive(STEP).await.map_err(|e| e.to_string())?;
        drive_parked(parked).await;
        while let Some(packet) = session.poll_inbox() {
            if avatar_parent(&packet, agent).is_some_and(|parent| parent != 0) {
                return Ok(());
            }
        }
    }
    sit_without_observer(session, parked).await
}

async fn sit_without_observer(
    session: &mut Session,
    parked: &mut Vec<Session>,
) -> Result<(), String> {
    let agent = session.agent().agent_id;
    let mut request = AgentRequestSit::default();
    request.agent_data.agent_id = agent;
    request.agent_data.session_id = session.agent().session_id;
    request.target_object.target_id = ROOT;
    request.target_object.offset = Vec3::ZERO;
    session
        .send(&request, true)
        .await
        .map_err(|e| e.to_string())?;
    let deadline = Instant::now() + SIT_WAIT;
    let mut confirmed = false;
    while Instant::now() < deadline {
        session.drive(STEP).await.map_err(|e| e.to_string())?;
        drive_parked(parked).await;
        while let Some(packet) = session.poll_inbox() {
            if packet.id == AvatarSitResponse::ID && !confirmed {
                confirmed = true;
                let mut confirm = AgentSit::default();
                confirm.agent_data.agent_id = agent;
                confirm.agent_data.session_id = session.agent().session_id;
                session
                    .send(&confirm, true)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            if avatar_parent(&packet, agent).is_some_and(|parent| parent != 0) {
                return Ok(());
            }
        }
    }
    Err("the destination did not keep or restore the sit".into())
}

async fn cross_both_ways(
    http: &reqwest::Client,
    harness: &Harness,
    rider: &mut Session,
    observer: &mut Session,
    neighbour: &super::Neighbour,
    observer_open: &mut bool,
    child: &mut Option<Session>,
) -> Result<(), String> {
    let mut parked = Vec::new();
    parked.push(
        open_neighbour_child(
            http,
            rider,
            observer,
            super::region_handle(neighbour.x, neighbour.y),
        )
        .await?,
    );
    let (root, seat_z) = prepare(rider, observer, &mut parked).await?;
    sit(rider, observer, rider.agent().agent_id, &mut parked).await?;
    edit(rider, root, 264.0, seat_z).await?;
    let mut seen = None;
    let east = await_crossed(
        http,
        rider,
        Some(observer),
        &mut parked,
        super::region_handle(neighbour.x, neighbour.y),
        &mut seen,
        8.0,
    )
    .await?;
    if seen.is_none() {
        let deadline = Instant::now() + SIT_WAIT;
        while seen.is_none() && Instant::now() < deadline {
            drive_pair(rider, observer).await?;
            while let Some(packet) = observer.poll_inbox() {
                if root_seen(&packet, 8.0).is_some() {
                    seen = Some(0);
                }
            }
            while rider.poll_inbox().is_some() {}
        }
    }
    if seen.is_none() {
        return Err("neighbour viewer did not see the seated linkset arrive".into());
    }
    // The child circuit is already open. Log the observer out before that
    // circuit becomes root, so the neighbour's later root packets are the rider's.
    leave(harness, observer, &harness.chat).await?;
    *observer_open = false;
    let agent = rider.agent();
    let mut away = open_root(http, &east, agent, &mut parked).await?;
    std::mem::swap(rider, &mut away);
    parked.push(away);
    let (away_root, _, seated) = wait_root(rider, &mut parked, 8.0).await?;
    // MakeRoot sits the rider again before the next full update. A sit
    // request while already seated is ignored, so keep the parent we saw.
    if !seated {
        ensure_seated(rider, &mut parked).await?;
    }
    // The source stays inside UpdateAgent until it observes the destination root.
    // A return edit before that leaves the avatar in transit and the region refuses it.
    settle(rider, &mut parked).await?;
    edit(rider, away_root, -8.0, seat_z).await?;
    let mut ignored = None;
    let west = await_crossed(
        http,
        rider,
        None,
        &mut parked,
        super::region_handle(neighbour.home_x, neighbour.home_y),
        &mut ignored,
        248.0,
    )
    .await?;
    let mut home = open_root(http, &west, agent, &mut parked).await?;
    std::mem::swap(rider, &mut home);
    parked.push(home);
    settle(rider, &mut parked).await?;
    *child = parked.pop();
    wait_root(rider, &mut parked, 248.0).await?;
    drop(parked);
    Ok(())
}

pub(super) async fn run(http: &reqwest::Client, h: &Harness) -> Result<String, String> {
    let neighbour = h
        .neighbour
        .as_ref()
        .ok_or("seated-cross needs two grid regions")?;
    let mut rider = arrive(
        http,
        h,
        &h.owner,
        "uri:Ferroan Test&132&128&35",
        h.region_id,
        Vec3::new(132.0, 128.0, 35.0),
    )
    .await?;
    let mut observer = arrive(
        http,
        h,
        &h.chat,
        "uri:Ferroan Neighbour&24&128&35",
        neighbour.region_id,
        Vec3::new(24.0, 128.0, 35.0),
    )
    .await?;
    let mut observer_open = true;
    let mut child = None;
    let result = cross_both_ways(
        http,
        h,
        &mut rider,
        &mut observer,
        neighbour,
        &mut observer_open,
        &mut child,
    )
    .await;
    if observer_open {
        let logged_out = leave(h, &mut observer, &h.chat).await;
        if result.is_ok() {
            logged_out?;
        }
    }
    let logged_out = leave(h, &mut rider, &h.owner).await;
    drop(child);
    result?;
    logged_out?;
    Ok("seated cross: rider and linkset observed on both arrivals".into())
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Circuit send-path regressions against the pinned C# socket capture.

use super::*;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::Notify;

use ferroan_protocol::{build_packet, parse_packet};

const IMMEDIATE_ACK: &[u8] = include_bytes!("../../../fixtures/circuit/packet-ack.bin");
const ESTABLISHED_ACK: &[u8] =
    include_bytes!("../../../fixtures/circuit/packet-ack-established.bin");
const HANDSHAKE: &[u8] = include_bytes!("../../../fixtures/circuit/region-handshake.bin");
const LOGOUT: &[u8] = include_bytes!("../../../fixtures/circuit/logout-reply.bin");
const ARRIVAL: &[u8] = include_bytes!("../../../fixtures/arrival/agent-movement-complete.bin");

fn movement(expect: CircuitExpect, sequence: u32, acks: &[u32]) -> Vec<u8> {
    let mut message = CompleteAgentMovement::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.agent_data.circuit_code = expect.circuit_code;
    wire(&message, sequence, acks)
}

#[tokio::test]
async fn land_packets_drain_while_the_reliable_window_has_room() {
    let config = ArrivalConfig {
        land: vec![
            crate::LandLayer {
                kind: 0x4c,
                data: b"patch-a".to_vec(),
            },
            crate::LandLayer {
                kind: 0x4c,
                data: b"patch-b".to_vec(),
            },
        ],
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), config);
    state.peer = Some(peer());
    let io = FakeIo::default();
    state.maintain(&io).await.unwrap();
    assert!(
        state.pending_land.is_empty(),
        "terrain waits for CompleteAgentMovement"
    );
    let expect = identity(Uuid::from_u128(1));
    let request = movement(expect, 1, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
    release_throttled(&mut state, &io).await;
    let sent = io.sent.lock().unwrap();
    let bodies: Vec<(u8, Vec<u8>)> = sent
        .iter()
        .filter_map(|bytes| {
            let packet = parse_packet(bytes).ok()?;
            if packet.id != ferroan_protocol::msgs::LayerData::ID {
                return None;
            }
            let message = packet.decode::<ferroan_protocol::msgs::LayerData>().ok()?;
            Some((message.layer_id.type_, message.layer_data.data))
        })
        .collect();
    assert_eq!(
        bodies,
        vec![(0x4c, b"patch-a".to_vec()), (0x4c, b"patch-b".to_vec()),]
    );
    assert!(state.pending_land.is_empty());
}

fn overlay_chunk(sequence_id: i32, byte: u8) -> crate::ParcelOverlayChunk {
    crate::ParcelOverlayChunk {
        sequence_id,
        data: vec![byte; 8],
    }
}

fn overlay_message(sequence_id: i32, byte: u8) -> ferroan_protocol::msgs::ParcelOverlay {
    let mut message = ferroan_protocol::msgs::ParcelOverlay::default();
    message.parcel_data.sequence_id = sequence_id;
    message.parcel_data.data = vec![byte; 8];
    message
}

fn sample_land() -> ArrivalConfig {
    ArrivalConfig {
        overlay: vec![overlay_chunk(0, 0x11), overlay_chunk(1, 0x22)],
        land: vec![crate::LandLayer {
            kind: 0x4c,
            data: b"patch".to_vec(),
        }],
        ..ArrivalConfig::default()
    }
}

fn land_ids(bytes: &[Vec<u8>]) -> Vec<ferroan_protocol::MsgId> {
    bytes
        .iter()
        .filter_map(|packet| {
            let parsed = parse_packet(packet).ok()?;
            matches!(
                parsed.id,
                ferroan_protocol::msgs::ParcelOverlay::ID | ferroan_protocol::msgs::LayerData::ID
            )
            .then_some(parsed.id)
        })
        .collect()
}

async fn complete(state: &mut State, io: &FakeIo, expect: &CircuitExpect, sequence: u32) {
    let request = movement(*expect, sequence, &[]);
    state
        .handle(
            io,
            peer(),
            expect,
            &parse_packet(&request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
}

/// Eligible completion queues the overlay ahead of staged terrain and drains
/// both on Land while the reliable window has room.
#[tokio::test]
async fn overlay_precedes_land_and_drains_through_the_reliable_window() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), sample_land());
    state.peer = Some(peer());
    let io = FakeIo::default();
    state.maintain(&io).await.unwrap();
    assert!(land_ids(&io.sent.lock().unwrap()).is_empty());
    assert!(state.pending_land.is_empty());
    complete(&mut state, &io, &expect, 1).await;
    let mut layer = ferroan_protocol::msgs::LayerData::default();
    layer.layer_id.type_ = 0x4c;
    layer.layer_data.data = b"patch".to_vec();
    let queued = [
        encode_payload(&overlay_message(0, 0x11)).unwrap().bytes,
        encode_payload(&overlay_message(1, 0x22)).unwrap().bytes,
        encode_payload(&layer).unwrap().bytes,
    ];
    let pending: Vec<_> = state
        .pending_land
        .iter()
        .map(|payload| payload.bytes.clone())
        .collect();
    assert_eq!(pending, queued);
    release_throttled(&mut state, &io).await;
    assert_eq!(
        land_ids(&io.sent.lock().unwrap()),
        vec![
            ferroan_protocol::msgs::ParcelOverlay::ID,
            ferroan_protocol::msgs::ParcelOverlay::ID,
            ferroan_protocol::msgs::LayerData::ID,
        ]
    );
    let sent = io.sent.lock().unwrap();
    let sequences: Vec<i32> = sent
        .iter()
        .filter_map(|bytes| {
            let packet = parse_packet(bytes).ok()?;
            if packet.id != ferroan_protocol::msgs::ParcelOverlay::ID {
                return None;
            }
            Some(
                packet
                    .decode::<ferroan_protocol::msgs::ParcelOverlay>()
                    .unwrap()
                    .parcel_data
                    .sequence_id,
            )
        })
        .collect();
    assert_eq!(sequences, vec![0, 1]);
}

/// A crossing update that teleport flags did not clear suppresses terrain and
/// the overlay. AgentMovementComplete still goes out.
#[tokio::test]
async fn a_crossing_update_suppresses_the_overlay() {
    let expect = identity(Uuid::from_u128(1));
    let mut config = sample_land();
    config.teleport_flags = 0;
    config.crossing_flags = 4;
    let mut state = State::new(captured_config(), config);
    state.peer = Some(peer());
    let io = FakeIo::default();
    complete(&mut state, &io, &expect, 1).await;
    assert!(state.pending_land.is_empty());
    assert!(land_ids(&io.sent.lock().unwrap()).is_empty());
    assert!(message_ids(&io).contains(&ferroan_protocol::msgs::AgentMovementComplete::ID));
    state.maintain(&io).await.unwrap();
    assert!(state.pending_land.is_empty());
}

/// Positive teleport flags clear the crossing update, so the pass is sent.
#[tokio::test]
async fn positive_teleport_flags_clear_a_crossing_update() {
    let expect = identity(Uuid::from_u128(1));
    let mut config = sample_land();
    config.crossing_flags = 4;
    let mut state = State::new(captured_config(), config);
    state.peer = Some(peer());
    let io = FakeIo::default();
    complete(&mut state, &io, &expect, 1).await;
    assert_eq!(state.pending_land.len(), 3);
}

/// A second CompleteAgentMovement does not send another arrival or overlay.
#[tokio::test]
async fn a_second_complete_movement_does_not_repeat_the_overlay() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), sample_land());
    state.peer = Some(peer());
    let io = FakeIo::default();
    complete(&mut state, &io, &expect, 1).await;
    let queued = state.pending_land.len();
    complete(&mut state, &io, &expect, 2).await;
    assert_eq!(state.pending_land.len(), queued);
    let arrivals = message_ids(&io)
        .iter()
        .filter(|id| **id == ferroan_protocol::msgs::AgentMovementComplete::ID)
        .count();
    assert_eq!(arrivals, 1);
}

#[derive(Default)]
struct LandPass {
    flag: std::sync::atomic::AtomicBool,
}

impl crate::EntityUpdates for LandPass {
    fn has_updates(&self) -> bool {
        false
    }

    fn take_updates(&self, _: &mut crate::TaskBatch) {}

    fn take_avatar_packets(&self, _: usize) -> Vec<AvatarPacket> {
        Vec::new()
    }

    fn take_land_pass(&self) -> bool {
        self.flag.swap(false, Ordering::AcqRel)
    }
}

fn with_pass(flags: u32, pass: Arc<LandPass>) -> ArrivalConfig {
    ArrivalConfig {
        teleport_flags: flags,
        updates: Some(crate::EntityFeed {
            updates: pass,
            wake: Arc::new(Notify::new()),
        }),
        ..sample_land()
    }
}

/// Zero teleport flags append another copy when SendInitialData asks.
/// ViaLogin ignores that signal.
#[tokio::test]
async fn the_initial_data_gate_repeats_land_only_for_zero_teleport_flags() {
    let expect = identity(Uuid::from_u128(1));
    let pass = Arc::new(LandPass::default());
    let mut state = State::new(captured_config(), with_pass(0, Arc::clone(&pass)));
    state.peer = Some(peer());
    let io = FakeIo::default();
    complete(&mut state, &io, &expect, 1).await;
    release_throttled(&mut state, &io).await;
    assert_eq!(land_ids(&io.sent.lock().unwrap()).len(), 3);
    pass.flag.store(true, Ordering::Release);
    state.advance_throttle(std::time::Duration::from_secs(1));
    state.maintain(&io).await.unwrap();
    release_throttled(&mut state, &io).await;
    assert_eq!(land_ids(&io.sent.lock().unwrap()).len(), 6);

    let login = Arc::new(LandPass::default());
    let mut state = State::new(
        captured_config(),
        with_pass(crate::VIA_LOGIN, Arc::clone(&login)),
    );
    state.peer = Some(peer());
    let io = FakeIo::default();
    complete(&mut state, &io, &expect, 1).await;
    release_throttled(&mut state, &io).await;
    login.flag.store(true, Ordering::Release);
    state.advance_throttle(std::time::Duration::from_secs(1));
    state.maintain(&io).await.unwrap();
    assert!(state.pending_land.is_empty());
    assert_eq!(land_ids(&io.sent.lock().unwrap()).len(), 3);
}

/// A feed that hands out one wind packet at a time, as the frame's wind
/// update does.
#[derive(Default)]
struct WindSource {
    packet: Mutex<Option<ferroan_scene::wind::WindPacket>>,
}

impl crate::EntityUpdates for WindSource {
    fn has_updates(&self) -> bool {
        false
    }

    fn take_updates(&self, _: &mut crate::TaskBatch) {}

    fn take_avatar_packets(&self, _: usize) -> Vec<AvatarPacket> {
        Vec::new()
    }

    fn take_wind(&self) -> Option<ferroan_scene::wind::WindPacket> {
        self.packet.lock().unwrap().take()
    }
}

fn wind_arrival(source: Arc<WindSource>) -> ArrivalConfig {
    ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source,
            wake: Arc::new(Notify::new()),
        }),
        ..sample_land()
    }
}

/// The sent wind `LayerData`, decoded, in send order.
fn wind_layers(sent: &[Vec<u8>]) -> Vec<ferroan_protocol::IncomingPacket> {
    sent.iter()
        .filter_map(|packet| parse_packet(packet).ok())
        .filter(|packet| packet.id == ferroan_protocol::msgs::LayerData::ID)
        .filter(|packet| {
            packet
                .decode::<ferroan_protocol::msgs::LayerData>()
                .is_ok_and(|layer| layer.layer_id.type_ == 0x37)
        })
        .collect()
}

/// `SendWindData`'s packet: LayerData type 0x37, reliable and zero-coded,
/// on the wind bucket, and left in the retry window.
#[tokio::test]
async fn the_wind_packet_leaves_reliable_and_zero_coded() {
    let expect = identity(Uuid::from_u128(1));
    let source = Arc::new(WindSource::default());
    let mut state = State::new(captured_config(), wind_arrival(Arc::clone(&source)));
    state.peer = Some(peer());
    let io = FakeIo::default();
    complete(&mut state, &io, &expect, 1).await;
    release_throttled(&mut state, &io).await;

    // A body with zero runs, so zero-encoding is smaller and the flag stays.
    let mut data = vec![0x08u8, 0x01, 16, 0x37];
    data.extend_from_slice(&[0u8; 64]);
    source
        .packet
        .lock()
        .unwrap()
        .replace(ferroan_scene::wind::WindPacket {
            kind: 0x37,
            data: data.clone(),
        });
    state.maintain(&io).await.unwrap();
    for _ in 0..40 {
        if state.pending_wind.is_none() {
            break;
        }
        state.advance_throttle(std::time::Duration::from_millis(200));
        state.maintain(&io).await.unwrap();
    }
    assert!(
        state.pending_wind.is_none(),
        "the wind packet did not drain"
    );
    let wind = wind_layers(&io.sent.lock().unwrap());
    assert_eq!(wind.len(), 1);
    // The pin constructs the `LayerDataPacket` with a header carrying
    // `Reliable = true` (TerrainCompressor.cs 69) and `SendWindData` sets only
    // `Header.Zerocoded` (LLClientView.cs 1937), so the datagram leaves with
    // both flags and enters the retry window.
    assert!(wind[0].reliable());
    assert_ne!(wind[0].flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
    // It waits for its ack among the handshake's own reliable packets.
    assert!(
        state.unacked.payload(wind[0].sequence).is_some(),
        "a reliable wind packet waits for its ack"
    );
    let layer = wind[0]
        .decode::<ferroan_protocol::msgs::LayerData>()
        .unwrap();
    assert_eq!(layer.layer_data.data, data);
}

/// A wind update the viewer never acknowledges is resent, as the pin's
/// reliable wind packet is (`LLUDPServer.cs` 820–821 installs
/// `ResendUnacked` from the flag byte). An unreliable wind packet would leave
/// once and be gone.
#[tokio::test(start_paused = true)]
async fn a_lost_wind_update_is_resent_until_the_viewer_acks() {
    let expect = identity(Uuid::from_u128(1));
    let source = Arc::new(WindSource::default());
    let mut state = State::new(captured_config(), wind_arrival(Arc::clone(&source)));
    state.peer = Some(peer());
    state.advance_throttle(Duration::from_secs(1));
    let io = FakeIo::default();
    complete(&mut state, &io, &expect, 1).await;
    release_throttled(&mut state, &io).await;

    let mut data = vec![0x08u8, 0x01, 16, 0x37];
    data.extend_from_slice(&[0u8; 64]);
    source
        .packet
        .lock()
        .unwrap()
        .replace(ferroan_scene::wind::WindPacket {
            kind: 0x37,
            data: data.clone(),
        });
    state.maintain(&io).await.unwrap();
    let sent = io.sent.lock().unwrap().clone();
    let first = wind_layers(&sent);
    assert_eq!(first.len(), 1, "the wind packet did not leave");
    assert!(first[0].reliable());
    let sequence = first[0].sequence;
    assert!(
        state.unacked.payload(sequence).is_some(),
        "a reliable wind packet waits for its ack"
    );

    // The viewer acknowledges the handshake's own reliable packets and loses
    // the wind update, so the wind packet is the only one the resend pass can
    // take: the resend bucket carries one packet's credit under this config,
    // and the pass spends it on the lowest due sequence first.
    let acknowledged: Vec<u32> = sent
        .iter()
        .map(|bytes| parse_packet(bytes).unwrap())
        .filter(|packet| packet.reliable() && packet.sequence != sequence)
        .map(|packet| packet.sequence)
        .collect();
    assert!(
        !acknowledged.is_empty(),
        "the handshake left nothing to ack"
    );
    let ack = PacketAck {
        omitted_trailing_blocks: 0,
        packets: acknowledged
            .iter()
            .map(|id| packet_ack::Packets { id: *id })
            .collect(),
    };
    let request = wire(&ack, 99, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
    assert_eq!(
        state.unacked.len(),
        1,
        "only the lost wind update is left waiting"
    );
    io.sent.lock().unwrap().clear();

    // Past the resend deadline.
    tokio::time::advance(RESEND_AFTER + Duration::from_millis(20)).await;
    state.advance_throttle(Duration::from_secs(1));
    state.maintain(&io).await.unwrap();

    let resent = wind_layers(&io.sent.lock().unwrap());
    assert_eq!(resent.len(), 1, "the wind packet was not resent");
    assert_eq!(resent[0].sequence, sequence, "a resend keeps its sequence");
    assert_ne!(
        resent[0].flags & ferroan_protocol::PacketFlags::RESENT,
        0,
        "the resend must carry the resent flag"
    );
    assert!(resent[0].reliable());
    assert_ne!(
        resent[0].flags & ferroan_protocol::PacketFlags::ZEROCODED,
        0
    );
    let layer = resent[0]
        .decode::<ferroan_protocol::msgs::LayerData>()
        .unwrap();
    assert_eq!(layer.layer_data.data, data);
}

/// The wind bucket gates the wind packet, not the land one: a dry wind bucket
/// holds the packet and refilling time lets it leave.
#[tokio::test]
async fn the_wind_bucket_gates_the_wind_packet() {
    let expect = identity(Uuid::from_u128(1));
    let source = Arc::new(WindSource::default());
    let mut state = State::new(captured_config(), wind_arrival(Arc::clone(&source)));
    state.peer = Some(peer());
    let io = FakeIo::default();
    complete(&mut state, &io, &expect, 1).await;
    release_throttled(&mut state, &io).await;

    // One spend past the credit dries the wind bucket.
    assert!(
        state
            .throttle
            .try_spend(WIND, 100_000, state.throttle_clock.now_secs())
    );
    source
        .packet
        .lock()
        .unwrap()
        .replace(ferroan_scene::wind::WindPacket {
            kind: 0x37,
            data: vec![0x08, 0x01, 16, 0x37],
        });
    state.maintain(&io).await.unwrap();
    assert!(
        state.pending_wind.is_some(),
        "a dry wind bucket must hold the packet"
    );
    for _ in 0..200 {
        if state.pending_wind.is_none() {
            break;
        }
        state.advance_throttle(std::time::Duration::from_secs(1));
        state.maintain(&io).await.unwrap();
    }
    assert!(state.pending_wind.is_none(), "the bucket never refilled");
    assert_eq!(wind_layers(&io.sent.lock().unwrap()).len(), 1);
}

/// The wind update waits on the same reliable-window stall as the overlay, at
/// the same bound. `drain_wind`'s `unacked.len() <= ACK_STALL` is the land loop's
/// comparison (circuit.rs 1433 against 1370), so a `<` there would hold a wind
/// update at exactly the bound where the land path lets its overlay through, and
/// neither wind test would notice: both run with a window the handshake leaves
/// under the stall. This one fills the window past the stall, holds the update,
/// then acknowledges the lowest sequences until the window holds exactly
/// `ACK_STALL` and the update leaves - the boundary the comparison is written
/// with. `a_full_reliable_window_holds_the_overlay` is the land half of the same
/// shape and does not reach the boundary either.
#[tokio::test(start_paused = true)]
async fn a_full_reliable_window_holds_the_wind_update_to_the_same_bound() {
    let expect = identity(Uuid::from_u128(1));
    let source = Arc::new(WindSource::default());
    let mut state = State::new(captured_config(), wind_arrival(Arc::clone(&source)));
    state.peer = Some(peer());
    let io = FakeIo::default();
    for _ in 0..=ACK_STALL {
        state
            .send_payload(
                &io,
                peer(),
                Payload {
                    bytes: vec![0xff, 0xff, 0x00, 0x01, 1],
                    coding: Coding::Plain,
                    reliable: true,
                },
                true,
            )
            .await
            .unwrap();
    }
    io.sent.lock().unwrap().clear();
    complete(&mut state, &io, &expect, 1).await;
    assert!(
        state.unacked.len() > ACK_STALL,
        "the window is past the stall before the update arrives: {}",
        state.unacked.len()
    );

    // The frame's wind update arrives and the stall holds it.
    let mut data = vec![0x08u8, 0x01, 16, 0x37];
    data.extend_from_slice(&[0u8; 64]);
    source
        .packet
        .lock()
        .unwrap()
        .replace(ferroan_scene::wind::WindPacket {
            kind: 0x37,
            data: data.clone(),
        });
    state.maintain(&io).await.unwrap();
    assert!(state.pending_wind.is_some(), "the update is queued");
    state.advance_throttle(Duration::from_millis(200));
    state.maintain(&io).await.unwrap();
    assert!(
        state.pending_wind.is_some(),
        "the stall holds a queued wind update"
    );
    assert!(
        wind_layers(&io.sent.lock().unwrap()).is_empty(),
        "a stalled wind update does not leave"
    );

    // Acknowledge the lowest sequences until the window holds exactly the bound.
    // The fillers own the first `ACK_STALL + 1` sequences and the handshake's own
    // reliable packets come after them, so `1..=need` are all in the window; an
    // absent sequence is a no-op in `acknowledge` either way.
    let need = (state.unacked.len() - ACK_STALL) as u32;
    state.unacked.acknowledge(1..=need);
    assert_eq!(
        state.unacked.len(),
        ACK_STALL,
        "the window is at the bound, not past it"
    );

    // At exactly the bound the update leaves. The release is observed at
    // `drain_wind` itself rather than through `maintain`, because `maintain`
    // drains Land before Wind (circuit.rs 1182 ahead of 1184) and the handshake
    // leaves land packets queued: the first of them takes the last slot, the
    // window goes back past the bound, and the wind update is held for reasons
    // that have nothing to do with its own comparison. A `<` in `drain_wind`
    // holds it here, and this assertion is the one that goes red.
    state.advance_throttle(Duration::from_secs(1));
    state.drain_wind(&io, peer()).await.unwrap();
    assert!(
        state.pending_wind.is_none(),
        "the wind update leaves at exactly ACK_STALL, with the window at {}",
        state.unacked.len()
    );
    let wind = wind_layers(&io.sent.lock().unwrap());
    assert_eq!(wind.len(), 1, "one wind update left the circuit");
    assert!(wind[0].reliable(), "it leaves reliable, like the pin's");
    assert!(
        state.unacked.payload(wind[0].sequence).is_some(),
        "and it waits for its ack in the window it just left through"
    );
}

/// The overlay waits on Land with the same reliable-window stall as terrain.
#[tokio::test(start_paused = true)]
async fn a_full_reliable_window_holds_the_overlay() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), sample_land());
    state.peer = Some(peer());
    let io = FakeIo::default();
    for _ in 0..=ACK_STALL {
        state
            .send_payload(
                &io,
                peer(),
                Payload {
                    bytes: vec![0xff, 0xff, 0x00, 0x01, 1],
                    coding: Coding::Plain,
                    reliable: true,
                },
                true,
            )
            .await
            .unwrap();
    }
    io.sent.lock().unwrap().clear();
    complete(&mut state, &io, &expect, 1).await;
    assert_eq!(state.pending_land.len(), 3);
    state.advance_throttle(std::time::Duration::from_millis(200));
    state.maintain(&io).await.unwrap();
    assert_eq!(state.pending_land.len(), 3);
    assert!(land_ids(&io.sent.lock().unwrap()).is_empty());
    state.unacked.acknowledge(1..=10);
    release_throttled(&mut state, &io).await;
    assert!(state.pending_land.is_empty());
    assert_eq!(land_ids(&io.sent.lock().unwrap()).len(), 3);
}

fn teleport_request(
    expect: CircuitExpect,
    handle: u64,
    position: [f32; 3],
    sequence: u32,
) -> Vec<u8> {
    let mut message = ferroan_protocol::msgs::TeleportLocationRequest::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.info.region_handle = handle;
    message.info.position = position.into();
    message.info.look_at = [1.0, 0.0, 0.0].into();
    wire(&message, sequence, &[])
}

fn seated_teleport(region: crate::teleport::TeleportRegion) -> (State, CircuitExpect, FakeIo) {
    let expect = identity(Uuid::from_u128(1));
    let config = ArrivalConfig {
        teleport: Some(region),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), config);
    state.peer = Some(peer());
    (state, expect, FakeIo::default())
}

async fn handle_packet(state: &mut State, io: &FakeIo, expect: &CircuitExpect, request: &[u8]) {
    state
        .handle(
            io,
            peer(),
            expect,
            &parse_packet(request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
}

fn stored_pose(position: [f32; 3]) -> LoginPose {
    LoginPose {
        position,
        rotation: LOGIN_ROTATION,
        velocity: [0.0, 0.0, 0.0],
        control_flags: 0,
        draw_distance: LOGIN_DRAW_DISTANCE,
    }
}

fn recording_scene(store: Arc<Mutex<HashMap<Uuid, [f32; 3]>>>) -> LoginScene {
    Arc::new(move |agent, call| {
        let mut poses = store.lock().unwrap_or_else(|poison| poison.into_inner());
        let result: crate::circuit::SceneResult = match call {
            SceneCall::Pose(pose, _) => {
                poses.insert(agent, pose.position);
                Ok(SceneReply::Pose(pose))
            }
            SceneCall::Complete(crate::return_hop::ReturnPose { position, .. }) => {
                poses.insert(agent, position);
                Ok(SceneReply::Pose(stored_pose(position)))
            }
            SceneCall::Teleport(request) => {
                poses.insert(agent, request.position);
                Ok(SceneReply::Moved(SceneMove {
                    position: request.position,
                    look_at: request.look_at,
                    flags: request.flags,
                }))
            }
            SceneCall::AgentUpdate(_)
            | SceneCall::InventoryOffer(_)
            | SceneCall::AlwaysRun(_)
            | SceneCall::AgentAnimation(_)
            | SceneCall::SetAppearance(_)
            | SceneCall::HandshakeReply(_)
            | SceneCall::InitialLand
            | SceneCall::ParcelRequest(_)
            | SceneCall::PropertiesFamily { .. }
            | SceneCall::ObjectSelect(_)
            | SceneCall::DeRezDelete { .. }
            | SceneCall::DeRezTake { .. }
            | SceneCall::Objects(_)
            | SceneCall::ObjectAdd(_)
            | SceneCall::RezObject(_)
            | SceneCall::ObjectName(_)
            | SceneCall::ObjectDescription(_)
            | SceneCall::ObjectSaleInfo(_)
            | SceneCall::ObjectBuy { .. }
            | SceneCall::ObjectDeselect(_)
            | SceneCall::MultipleObjectUpdate(_)
            | SceneCall::PrimAppearance(_)
            | SceneCall::PrimFlags(_)
            | SceneCall::PrimPermissions(_)
            | SceneCall::ObjectLink { .. }
            | SceneCall::ObjectDelink(_)
            | SceneCall::EconomyDataRequest
            | SceneCall::MoneyBalance { .. }
            | SceneCall::RequestPayPrice { .. }
            | SceneCall::ObjectDuplicate { .. } => Ok(SceneReply::Applied),
            SceneCall::Departure => Ok(SceneReply::Departure(crate::circuit::SceneDeparture {
                flying: false,
                pose: crate::source_hop::HopPose::default(),
            })),
            SceneCall::Arrive(pose, _) => {
                let position = *poses.entry(agent).or_insert(pose.position);
                Ok(SceneReply::Pose(stored_pose(position)))
            }
            SceneCall::AgentDataUpdateRequest => Ok(SceneReply::Missing),
            SceneCall::Read => Ok(poses
                .get(&agent)
                .copied()
                .map_or(SceneReply::Missing, |position| {
                    SceneReply::Pose(stored_pose(position))
                })),
            SceneCall::Places(ids) => {
                let places = ids
                    .into_iter()
                    .filter_map(|id| poses.get(&id).copied().map(|position| (id, position)))
                    .collect();
                Ok(SceneReply::Places(places))
            }
        };
        result.into()
    })
}

async fn release_throttled(state: &mut State, io: &FakeIo) {
    for _ in 0..40 {
        if state.pending_land.is_empty() && state.pending_task.is_empty() {
            return;
        }
        state.advance_throttle(std::time::Duration::from_millis(200));
        state.maintain(io).await.unwrap();
    }
    panic!("queued land or task did not drain");
}

/// `AgentDataUpdateRequest` (386) answers on the task outbox with one
/// reliable, zero-coded `AgentDataUpdate` (387) built from the scene's
/// answer, the way `GroupsModule.SendDataUpdate` copies the membership.
#[tokio::test(start_paused = true)]
async fn an_agent_data_update_request_queues_the_scenes_active_group() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    state.login_scene = Some(Arc::new(|_agent, call| {
        let SceneCall::AgentDataUpdateRequest = call else {
            panic!("expected an agent data update request")
        };
        let result: crate::circuit::SceneResult = Ok(SceneReply::AgentDataUpdate(
            crate::circuit::SceneAgentData {
                first_name: "Chat".to_string(),
                last_name: "Bot".to_string(),
                group_title: "Member".to_string(),
                group_name: "East".to_string(),
                active_group_id: Uuid::from_u128(0x0a),
                group_powers: 33554440,
            },
        ));
        result.into()
    }));
    let (tx, mut rx) = mpsc::channel(MAX_GROUP_UPDATES);
    state.group = Some(GroupUpdates {
        tx,
        inflight: Arc::new(AtomicUsize::new(0)),
    });
    let io = FakeIo::default();
    let mut request = AgentDataUpdateRequest::default();
    request.agent_data.agent_id = expect.agent_id;
    request.agent_data.session_id = expect.session_id;
    handle_packet(&mut state, &io, &expect, &wire(&request, 2, &[])).await;
    // The bridge runs on a spawned task; its answer arrives on the channel the
    // serve loop reads. Under a paused clock `recv` yields to the task, which
    // resolves without touching time.
    let data = rx.recv().await.expect("the bridge answered");
    state.send_agent_data_update(&expect, data).unwrap();
    assert_eq!(state.pending_task.len(), 1);
    state.advance_throttle(Duration::from_secs(600));
    release_throttled(&mut state, &io).await;
    let packets: Vec<_> = io
        .sent
        .lock()
        .unwrap()
        .iter()
        .map(|bytes| parse_packet(bytes).unwrap())
        .filter(|packet| packet.id == AgentDataUpdate::ID)
        .collect();
    assert_eq!(packets.len(), 1, "{:?}", packets.len());
    let packet = &packets[0];
    assert!(packet.reliable());
    assert_ne!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
    let data = &packet.decode::<AgentDataUpdate>().unwrap().agent_data;
    assert_eq!(data.agent_id, expect.agent_id);
    assert_eq!(data.first_name, b"Chat\0");
    assert_eq!(data.last_name, b"Bot\0");
    assert_eq!(data.group_title, b"Member\0");
    assert_eq!(data.group_name, b"East\0");
    assert_eq!(data.active_group_id, Uuid::from_u128(0x0a));
    assert_eq!(data.group_powers, 33554440);
}

/// The same-agent guard of `GroupsModule.cs` 310–321: a request naming
/// another agent is ignored even when it reaches the arm.
#[tokio::test(start_paused = true)]
async fn an_agent_data_update_request_for_another_agent_is_ignored() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    state.login_scene = Some(Arc::new(|_agent, _call| {
        let result: crate::circuit::SceneResult = Ok(SceneReply::AgentDataUpdate(
            crate::circuit::SceneAgentData {
                first_name: "Chat".to_string(),
                last_name: "Bot".to_string(),
                group_title: "Member".to_string(),
                group_name: "East".to_string(),
                active_group_id: Uuid::from_u128(0x0a),
                group_powers: 33554440,
            },
        ));
        result.into()
    }));
    let mut request = AgentDataUpdateRequest::default();
    request.agent_data.agent_id = Uuid::from_u128(3);
    request.agent_data.session_id = Uuid::from_u128(4);
    state.request_agent_data_update(&expect, &request).unwrap();
    assert!(state.pending_task.is_empty());
}

/// Past `client.group-updates` bridges in flight a 386 is dropped with a
/// readout: every bridge waits on a scene that never answers, and the ninth
/// request finds the counter at the cap. C#'s async job queue drops past its
/// own bound the same way (`JobEngine.cs` 182–215).
#[tokio::test(start_paused = true)]
async fn agent_data_update_requests_past_the_bound_are_dropped() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    state.login_scene = Some(Arc::new(|_agent, _call| {
        SceneAnswer::wait(std::future::pending::<crate::circuit::SceneResult>())
    }));
    let (tx, mut rx) = mpsc::channel(MAX_GROUP_UPDATES);
    state.group = Some(GroupUpdates {
        tx,
        inflight: Arc::new(AtomicUsize::new(0)),
    });
    let io = FakeIo::default();
    let mut request = AgentDataUpdateRequest::default();
    request.agent_data.agent_id = expect.agent_id;
    request.agent_data.session_id = expect.session_id;
    let before = limit_hits(ferroan_diag::CLIENT_GROUP_UPDATES, "drop");
    for sequence in 2..=2 + MAX_GROUP_UPDATES as u32 {
        // Each request carries a fresh sequence: the serve loop drops a
        // repeated reliable sequence as a resend before dispatch, so a
        // reused sequence would arm only the first bridge.
        handle_packet(&mut state, &io, &expect, &wire(&request, sequence, &[])).await;
    }
    assert_eq!(
        state
            .group
            .as_ref()
            .expect("the test armed the bridge")
            .inflight
            .load(Ordering::Acquire),
        MAX_GROUP_UPDATES,
        "the request past the cap was not dropped"
    );
    assert_eq!(
        limit_hits(ferroan_diag::CLIENT_GROUP_UPDATES, "drop") - before,
        1,
        "the dropped request left no readout"
    );
    assert!(matches!(
        rx.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    assert!(state.pending_task.is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_task_flood_stays_within_the_viewer_task_rate() {
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let blob = ferroan_bot::throttle::initial_throttle_bytes();
    state.throttle.set_throttles(&blob, 1.0);
    let rate = f64::from(state.throttle.view().categories[TASK].drip);
    assert!(rate > 100_000.0, "viewer task rate {rate}");
    let body = vec![0_u8; 1_100];
    for _ in 0..200 {
        state.pending_task.push_back(Payload {
            bytes: body.clone(),
            coding: Coding::Plain,
            reliable: true,
        });
    }
    let io = FakeIo::default();
    let step = std::time::Duration::from_millis(5);
    let steps = 100_u32;
    for _ in 0..steps {
        state.advance_throttle(step);
        state.maintain(&io).await.unwrap();
    }
    let sent = io.sent.lock().unwrap();
    assert!(sent.len() > 1);
    assert!(!state.pending_task.is_empty());
    let mut bytes = 0_usize;
    let mut largest = 0_usize;
    for packet in sent.iter() {
        let parsed = parse_packet(packet).unwrap();
        assert!(!parsed.resent());
        assert_ne!(parsed.id, ferroan_protocol::msgs::StartPingCheck::ID);
        bytes += packet.len();
        largest = largest.max(packet.len());
    }
    let window = step.as_secs_f64() * f64::from(steps);
    let budget = rate * window + largest as f64 + 32.0;
    assert!(
        (bytes as f64) <= budget,
        "sent {bytes} bytes, budget {budget}, rate {rate}"
    );
    assert!(
        bytes > 50_000,
        "sent {bytes} bytes, which is inside the default task rate"
    );
}

/// A `SimStats` the region frame puts on the feed leaves through the task
/// outbox unreliable and plain. Its bytes after the sequence are the pinned
/// `SendSimStats` datagram (`fixtures/script-stats`, case `one-frame`).
#[tokio::test(start_paused = true)]
async fn a_fed_sim_stats_is_the_pinned_datagram() {
    use ferroan_protocol::PacketFlags;
    use ferroan_protocol::msgs::SimStats;

    let literals: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/script-stats/literals.json")).unwrap();
    let case = literals["cases"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "one-frame")
        .unwrap();
    let text = case["packet"].as_str().unwrap();
    let pinned: Vec<u8> = (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).unwrap())
        .collect();
    let message: SimStats = parse_packet(&pinned).unwrap().decode().unwrap();
    let source = Arc::new(BlockFeed::default());
    source
        .packets
        .lock()
        .unwrap()
        .push(crate::AvatarPacket::SimStats(Box::new(message)));
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source,
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let blob = ferroan_bot::throttle::initial_throttle_bytes();
    state.throttle.set_throttles(&blob, 1.0);
    let io = FakeIo::default();
    state.maintain(&io).await.unwrap();
    release_throttled(&mut state, &io).await;
    let sent = io.sent.lock().unwrap();
    let stats: Vec<&Vec<u8>> = sent
        .iter()
        .filter(|bytes| parse_packet(bytes).unwrap().id == SimStats::ID)
        .collect();
    assert_eq!(stats.len(), 1);
    let raw = stats[0];
    assert_eq!(raw[0] & PacketFlags::RELIABLE, 0);
    assert_eq!(raw[0] & PacketFlags::ZEROCODED, 0);
    assert_eq!(raw[0], pinned[0]);
    assert_eq!(raw[5..], pinned[5..]);
}

/// Q616a: the `RegionInfo` packet leaves with the circuit's own session, through
/// the real `UseCircuitCode` path.
///
/// `SendRegionInfoToEstateMenu` writes `AgentData.AgentID = m_agentId` and
/// `AgentData.SessionID = SessionId` (`LLClientView.cs` 6639-6640), both the
/// client's own, and ends with `OutPacket(rinfopack,
/// ThrottleOutPacketType.Task)` (6676). The frame builds the packet and leaves
/// the session nil, because `ViewerLink` holds no session and the scene never
/// sees one; the circuit's `RegionInfo` arm is what puts it back, from the
/// field `UseCircuitCode` seats (`circuit.rs` 1526-1527).
///
/// Delete that stamp, or the whole arm, and the suite stays green while every
/// viewer receives a nil `SessionID`. This test opens the circuit for real,
/// queues the packet the way the frame does, and reads the datagram back off
/// the fake socket.
#[tokio::test]
async fn the_region_info_packet_carries_the_circuits_own_session() {
    use ferroan_protocol::msgs::{RegionInfo, region_info};
    let source = Arc::new(BlockFeed::default());
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source.clone(),
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    state.maintain(&io).await.unwrap();
    let expect = identity(Uuid::from_u128(0x51));
    let session = expect.session_id;
    assert_ne!(session, Uuid::nil(), "the fixture's session is not nil");
    let opened = use_circuit(expect);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&opened).unwrap(),
            opened.len(),
        )
        .await
        .unwrap();
    // The login's own replies are not what this test reads.
    io.sent.lock().unwrap().clear();
    let recipient = Uuid::from_u128(0x51);
    let message = RegionInfo {
        agent_data: region_info::AgentData {
            agent_id: recipient,
            // What the frame leaves: the scene holds no session.
            session_id: Uuid::nil(),
        },
        region_info: region_info::RegionInfo {
            sim_name: b"Ferroan Test\0".to_vec(),
            estate_id: 120,
            max_agents: 44,
            region_flags: 1 << 26,
            sim_access: 13,
            ..Default::default()
        },
        region_info2: region_info::RegionInfo2 {
            hard_max_agents: 100,
            hard_max_objects: 15_000,
            max_agents32: 44,
            ..Default::default()
        },
        ..Default::default()
    };
    source
        .packets
        .lock()
        .unwrap()
        .push(crate::AvatarPacket::RegionInfo(Box::new(message)));
    state.maintain(&io).await.unwrap();
    release_throttled(&mut state, &io).await;
    let sent = io.sent.lock().unwrap();
    let found: Vec<&Vec<u8>> = sent
        .iter()
        .filter(|bytes| parse_packet(bytes).unwrap().id == RegionInfo::ID)
        .collect();
    assert_eq!(found.len(), 1, "one RegionInfo on the wire");
    let packet = parse_packet(found[0]).unwrap();
    assert_eq!(packet.id, ferroan_protocol::MsgId::Low(142));
    assert_ne!(
        packet.flags & ferroan_protocol::PacketFlags::RELIABLE,
        0,
        "OutPacket on the task category is reliable"
    );
    assert_ne!(
        packet.flags & ferroan_protocol::PacketFlags::ZEROCODED,
        0,
        "the template marks 142 Zerocoded and encode_payload codes from it"
    );
    let decoded = RegionInfo::decode(&packet.body).unwrap();
    assert_eq!(
        decoded.agent_data.agent_id, recipient,
        "the recipient's own"
    );
    assert_eq!(
        decoded.agent_data.session_id, session,
        "the seated session, not the nil the frame stamped"
    );
    // The region's own values survive the trip, so this is not a shell.
    assert_eq!(decoded.region_info.estate_id, 120);
    assert_eq!(decoded.region_info.max_agents, 44);
    assert_eq!(decoded.region_info.sim_access, 13);
    assert_eq!(decoded.region_info2.hard_max_agents, 100);
    assert_eq!(decoded.region_info2.hard_max_objects, 15_000);
    assert!(
        decoded.region_info3.is_empty(),
        "Array.Empty<RegionInfo3Block>"
    );
}

/// The two blue boxes the buy recording caught: the money module's refusals
/// through `SendBlueBoxMessage` (3406–3412) and `SendInstantMessage` (1167–1256). The
/// hand-built header carries the reliable flag only — "not doing spec
/// zeroencode on this" (1160–1165) — and the low-frequency 254 id, `ff ff`
/// then the big-endian id, so the body starts at ten. The fields are the
/// module's and the constructors' defaults, and the total length is the
/// recorded datagram's: the trailing estate block's four zero bytes ride in
/// the length the recording proves.
#[tokio::test(start_paused = true)]
async fn a_fed_blue_box_is_the_recorded_datagram() {
    use ferroan_protocol::PacketFlags;
    use ferroan_protocol::msgs::ImprovedInstantMessage;

    let cases: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/object-buy/cases.json")).unwrap();
    let mut recorded: Vec<(String, u64)> = Vec::new();
    for name in ["price-nonzero-refused", "sell-disabled-refused"] {
        let case = cases
            .as_array()
            .unwrap()
            .iter()
            .find(|case| case["name"].as_str() == Some(name))
            .unwrap();
        for client in case["wire"]["clients"].as_array().unwrap() {
            for datagram in client["datagrams"].as_array().unwrap() {
                assert_eq!(datagram["kind"].as_str().unwrap(), "instant_message");
                assert_eq!(
                    datagram["flags"].as_u64().unwrap(),
                    u64::from(PacketFlags::RELIABLE)
                );
                recorded.push((
                    datagram["message"].as_str().unwrap().to_owned(),
                    datagram["total_len"].as_u64().unwrap(),
                ));
            }
        }
    }
    assert_eq!(recorded.len(), 2, "one blue box per refusal");

    let owner = Uuid::parse_str("71110000-0000-4000-8000-0000000000aa").unwrap();
    let source = Arc::new(BlockFeed::default());
    {
        let mut packets = source.packets.lock().unwrap();
        for (message, _) in &recorded {
            // The recorded message carries the NUL `osUTF8Getbytes` appends;
            // the frame's blue box is the text without it.
            packets.push(crate::AvatarPacket::BlueBox(crate::blue_box_message(
                owner,
                message.trim_end_matches('\0'),
            )));
        }
    }
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source,
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let blob = ferroan_bot::throttle::initial_throttle_bytes();
    state.throttle.set_throttles(&blob, 1.0);
    let io = FakeIo::default();
    state.maintain(&io).await.unwrap();
    release_throttled(&mut state, &io).await;

    let sent = io.sent.lock().unwrap();
    let boxes: Vec<&Vec<u8>> = sent
        .iter()
        .filter(|bytes| parse_packet(bytes).unwrap().id == ImprovedInstantMessage::ID)
        .collect();
    assert_eq!(boxes.len(), 2);
    for (message, total_len) in &recorded {
        let raw = *boxes
            .iter()
            .find(|raw| raw.len() == *total_len as usize)
            .unwrap_or_else(|| panic!("no recorded-length blue box for {message:?}"));
        // The header: reliable only, then the hand-built low-frequency id.
        assert_eq!(raw[0], PacketFlags::RELIABLE, "{message:?}: the flags byte");
        assert_eq!(&raw[6..10], &[0xff, 0xff, 0, 254], "{message:?}: the id");
        let decoded: ImprovedInstantMessage = parse_packet(raw).unwrap().decode().unwrap();
        // The module's fields and the constructors' defaults, the recorded
        // values field for field; the timestamp is the wall clock the
        // constructor stamps, which only rides as non-zero.
        assert_eq!(
            decoded.agent_data.agent_id,
            Uuid::nil(),
            "{message:?}: from"
        );
        assert_eq!(
            decoded.agent_data.session_id,
            Uuid::nil(),
            "{message:?}: session"
        );
        assert!(!decoded.message_block.from_group, "{message:?}: from group");
        assert_eq!(decoded.message_block.to_agent_id, owner, "{message:?}: to");
        assert_eq!(
            decoded.message_block.parent_estate_id, 0,
            "{message:?}: estate"
        );
        assert_eq!(
            decoded.message_block.region_id,
            Uuid::nil(),
            "{message:?}: region"
        );
        let position = decoded.message_block.position;
        assert_eq!(
            (position.x, position.y, position.z),
            (0.0, 0.0, 0.0),
            "{message:?}: position"
        );
        assert_eq!(decoded.message_block.offline, 0, "{message:?}: offline");
        assert_eq!(decoded.message_block.dialog, 1, "{message:?}: dialog");
        assert_eq!(decoded.message_block.id, owner, "{message:?}: im session");
        assert_ne!(decoded.message_block.timestamp, 0, "{message:?}: timestamp");
        assert!(
            decoded.message_block.from_agent_name.is_empty(),
            "{message:?}: name"
        );
        assert_eq!(
            decoded.message_block.message,
            message.as_bytes(),
            "{message:?}: the message, terminator included"
        );
        assert!(
            decoded.message_block.binary_bucket.is_empty(),
            "{message:?}: bucket"
        );
        assert_eq!(
            decoded.estate_block.estate_id, 0,
            "{message:?}: the estate block"
        );
        assert_eq!(
            raw.len(),
            *total_len as usize,
            "{message:?}: the total length"
        );
    }
}

/// The move's folder updates (`SendInventoryFolderDetails` 2432–2495 through
/// `SendInventoryUpdate`'s `OutPacket`): reliable on the task outbox and
/// zero-coded as the template declares — the default `encode_payload` gives
/// the `AvatarPacket::Descendents` arm, and the recording's packet fields
/// (the buy fixture) are what the same rows decode to in `buy.rs`'s tests.
#[tokio::test(start_paused = true)]
async fn a_fed_descendents_packet_is_reliable_and_zerocoded() {
    use ferroan_protocol::PacketFlags;
    use ferroan_protocol::msgs::InventoryDescendents;

    let mut packet = InventoryDescendents::default();
    packet.agent_data.agent_id = Uuid::from_u128(0xCA);
    packet.agent_data.folder_id = Uuid::from_u128(0xF3);
    packet.agent_data.version = 1;
    packet.agent_data.descendents = 3;
    let source = Arc::new(BlockFeed::default());
    source
        .packets
        .lock()
        .unwrap()
        .push(crate::AvatarPacket::Descendents(Box::new(packet)));
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source,
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let blob = ferroan_bot::throttle::initial_throttle_bytes();
    state.throttle.set_throttles(&blob, 1.0);
    let io = FakeIo::default();
    state.maintain(&io).await.unwrap();
    release_throttled(&mut state, &io).await;
    let sent = io.sent.lock().unwrap();
    let updates: Vec<&Vec<u8>> = sent
        .iter()
        .filter(|bytes| parse_packet(bytes).unwrap().id == InventoryDescendents::ID)
        .collect();
    assert_eq!(updates.len(), 1);
    let raw = updates[0];
    assert_eq!(
        raw[0] & (PacketFlags::RELIABLE | PacketFlags::ZEROCODED),
        PacketFlags::RELIABLE | PacketFlags::ZEROCODED,
        "the OutPacket's reliable flag and the template's zerocoding"
    );
    let decoded: InventoryDescendents = parse_packet(raw).unwrap().decode().unwrap();
    assert_eq!(decoded.agent_data.agent_id, Uuid::from_u128(0xCA));
    assert_eq!(decoded.agent_data.folder_id, Uuid::from_u128(0xF3));
    assert_eq!(decoded.agent_data.version, 1);
    assert_eq!(decoded.agent_data.descendents, 3);
}

#[tokio::test(start_paused = true)]
async fn an_ack_backlog_holds_land_and_task_but_not_resends() {
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    // `LLUDPClient.DequeueOutgoing` (lines 605-609): resends only past 50.
    for _ in 0..=ACK_STALL {
        let payload = Payload {
            bytes: vec![0xff, 0xff, 0x00, 0x01, 1, 2, 3],
            coding: Coding::Plain,
            reliable: true,
        };
        state
            .send_payload(&io, peer(), payload, true)
            .await
            .unwrap();
    }
    assert_eq!(state.unacked.len(), ACK_STALL + 1);
    io.sent.lock().unwrap().clear();
    state.pending_task.push_back(Payload {
        bytes: vec![0xff, 0xff, 0x00, 0x02, 4],
        coding: Coding::Plain,
        reliable: true,
    });
    state
        .pending_land
        .push_back(encode_payload(&LayerData::default()).unwrap());
    state.advance_throttle(Duration::from_millis(200));
    state.maintain(&io).await.unwrap();
    assert_eq!(state.pending_task.len(), 1);
    assert_eq!(state.pending_land.len(), 1);
    assert!(io.sent.lock().unwrap().is_empty());

    tokio::time::advance(RESEND_AFTER + RESEND_INTERVAL).await;
    state.advance_throttle(Duration::from_millis(200));
    state.maintain(&io).await.unwrap();
    let resent = io
        .sent
        .lock()
        .unwrap()
        .iter()
        .filter(|bytes| parse_packet(bytes).unwrap().resent())
        .count();
    assert!(resent > 0, "resends are not gated by the backlog");
    assert_eq!(state.pending_task.len(), 1);
    assert_eq!(state.pending_land.len(), 1);

    // At 50 waiting the queues move again. Each send adds one more.
    state.unacked.acknowledge(1..=10);
    release_throttled(&mut state, &io).await;
    assert!(state.pending_task.is_empty());
    assert!(state.pending_land.is_empty());
}

#[tokio::test]
async fn a_map_block_reply_is_queued_on_land() {
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    let (done, answer) = oneshot::channel();
    let message = crate::source_hop::offline_map_block(Uuid::from_u128(3), 1_000);
    state
        .apply_hop(&io, HopCommand::Map { message, done })
        .await
        .unwrap();
    // `SendMapBlock` only queues (`LLClientView.cs` 2209 and 2238).
    assert!(answer.await.unwrap());
    assert!(io.sent.lock().unwrap().is_empty());
    assert_eq!(state.pending_land.len(), 1);
    release_throttled(&mut state, &io).await;
    assert!(
        message_ids(&io).contains(&ferroan_protocol::msgs::MapBlockReply::ID),
        "the land queue sends the map block"
    );
}

#[tokio::test]
async fn a_nan_throttle_blob_keeps_the_circuit_sending() {
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let before = state.throttle.view();
    let mut blob = ferroan_bot::throttle::initial_throttle_bytes();
    blob[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
    let expect = identity(Uuid::from_u128(1));
    let mut message = AgentThrottle::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.agent_data.circuit_code = expect.circuit_code;
    message.throttle.throttles = blob;
    let bytes = wire(&message, 1, &[]);
    let io = FakeIo::default();
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert_eq!(state.throttle.view(), before);
    state.pending_task.push_back(Payload {
        bytes: vec![0xff, 0xff, 0x00, 0x02, 4],
        coding: Coding::Plain,
        reliable: true,
    });
    release_throttled(&mut state, &io).await;
}

fn message_ids(io: &FakeIo) -> Vec<ferroan_protocol::MsgId> {
    io.sent
        .lock()
        .unwrap()
        .iter()
        .map(|bytes| parse_packet(bytes).unwrap().id)
        .collect()
}

impl crate::EntityUpdates for ferroan_scene::terse::ViewerFeed {
    fn has_updates(&self) -> bool {
        self.has_avatar_terse()
    }

    fn take_updates(&self, batch: &mut crate::TaskBatch) {
        for block in self.take_terse(batch.budget()) {
            batch.push_terse(&block);
        }
    }

    fn take_avatar_packets(&self, max: usize) -> Vec<AvatarPacket> {
        // This frame has only the sender, with coarse locations disabled:
        // the only avatar packets are its own animations, which this test
        // does not send.
        assert!(
            self.take_avatar_packets(max)
                .iter()
                .all(|packet| matches!(packet, ferroan_scene::AvatarPacket::Animations { .. }))
        );
        Vec::new()
    }

    fn take_land_pass(&self) -> bool {
        ferroan_scene::terse::ViewerFeed::take_land_pass(self)
    }
}

#[tokio::test]
async fn local_teleport_stays_behind_the_frames_preteleport_terse() {
    use ferroan_protocol::msgs::{ImprovedTerseObjectUpdate, TeleportLocal, TeleportStart};
    use ferroan_scene::{AvatarLook, Presence, TerrainFrame, ViewerLink};

    let start = [128.0, 128.0, ferroan_scene::AVATAR_SIZE_Z];
    let (mut state, expect, io) = seated_teleport(crate::teleport::TeleportRegion::flat(start));
    let frame = TerrainFrame::start_without_map().unwrap();
    let feed = frame.new_feed();
    let wake = feed.wake();
    let link = ViewerLink {
        feed: Arc::clone(&feed),
        seeds_sent: Arc::new(true.into()),
        // `UseCircuitCode` opened it: an inactive client gets no terse
        // update (`ScenePresence.cs` 4189–4206).
        circuit_open: Arc::new(true.into()),
        look: Arc::new(AvatarLook {
            first_name: "Test".into(),
            last_name: "User".into(),
            title: String::new(),
            visual_params: vec![],
            texture: vec![],
            height: 1.9,
            hover: 0.0,
        }),
        teleport_flags: 1 << 7,
        rights: ferroan_scene::DeleteRights::default(),
        viewer_god: false,
    };
    let local_id = frame
        .attach(expect.agent_id, link)
        .unwrap()
        .wait()
        .await
        .unwrap();
    let pose = Presence {
        position: start,
        rotation: [0.0, 0.0, 0.0, 1.0],
        velocity: [0.0; 3],
        control_flags: 0,
        draw_distance: 128.0,
    };
    frame
        .arrive(expect.agent_id, pose, [1.0, 0.0, 0.0])
        .unwrap()
        .wait()
        .await
        .unwrap();
    frame.handshake_reply(expect.agent_id, 0x7).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while !feed.has_updates() {
            wake.notified().await;
        }
    })
    .await
    .unwrap();
    state.feed = Some(EntityFeed {
        updates: feed,
        wake,
    });
    state.login_scene = Some(Arc::new(move |agent, call| {
        let SceneCall::Teleport(request) = call else {
            panic!("expected a local teleport")
        };
        let moved = frame
            .teleport_local(
                agent,
                ferroan_scene::LocalTeleport {
                    position: request.position,
                    look_at: request.look_at,
                    flags: request.flags,
                    half_height: request.half_height,
                    default_landing: request.default_landing,
                    size_x: request.size_x,
                    size_y: request.size_y,
                },
            )
            .unwrap();
        SceneAnswer::wait(async move {
            let moved = moved.wait().await.unwrap();
            Ok(SceneReply::Moved(SceneMove {
                position: moved.pose.position,
                look_at: moved.look_at,
                flags: moved.flags,
            }))
        })
    }));
    // Hold Task while the normal send loop picks up and encodes the frame's pose.
    state.advance_throttle(Duration::from_secs(1));
    assert!(
        state
            .throttle
            .try_spend(TASK, 1_000_000, state.throttle_clock.now_secs())
    );
    state.maintain(&io).await.unwrap();
    assert_eq!(state.pending_task.len(), 1);
    let request = teleport_request(expect, 0, [40.0, 200.0, 30.0], 2);
    handle_packet(&mut state, &io, &expect, &request).await;
    let order = [
        TeleportStart::ID,
        ImprovedTerseObjectUpdate::ID,
        TeleportLocal::ID,
    ];
    let sent = || {
        io.sent
            .lock()
            .unwrap()
            .iter()
            .map(|bytes| parse_packet(bytes).unwrap())
            .filter(|packet| order.contains(&packet.id))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        sent().iter().map(|p| p.id).collect::<Vec<_>>(),
        [TeleportStart::ID]
    );
    state.advance_throttle(Duration::from_secs(600));
    release_throttled(&mut state, &io).await;
    let packets = sent();
    assert_eq!(
        packets.iter().take(3).map(|p| p.id).collect::<Vec<_>>(),
        order
    );
    let terse = packets[1].decode::<ImprovedTerseObjectUpdate>().unwrap();
    let block = &terse.object_data[0].data;
    assert_eq!(block[..4], local_id.to_le_bytes());
    assert_eq!(block[22..26], start[0].to_le_bytes());
    assert_eq!(block[26..30], start[1].to_le_bytes());
    assert_eq!(block[30..34], start[2].to_le_bytes());
    assert_eq!(
        packets[2]
            .decode::<TeleportLocal>()
            .unwrap()
            .info
            .position
            .to_array(),
        [40.0, 200.0, 30.0]
    );
    // A later frame may already have offered another terse at the landing.
    for packet in &packets[3..] {
        let update = packet.decode::<ImprovedTerseObjectUpdate>().unwrap();
        for block in &update.object_data {
            assert_eq!(block.data[22..26], 40.0_f32.to_le_bytes());
            assert_eq!(block.data[26..30], 200.0_f32.to_le_bytes());
        }
    }
}

/// The region's feed adapter, narrowed to the money test: it forwards the
/// terse pass and converts the three money shapes the way the region's
/// `SceneFeed` does, and drops the rest — this frame has only the sender, and
/// the test reads only the money answers.
struct MoneyFeed {
    inner: Arc<ferroan_scene::terse::ViewerFeed>,
}

impl crate::EntityUpdates for MoneyFeed {
    fn has_updates(&self) -> bool {
        self.inner.has_avatar_terse()
    }

    fn take_updates(&self, batch: &mut crate::TaskBatch) {
        for block in self.inner.take_terse(batch.budget()) {
            batch.push_terse(&block);
        }
    }

    fn take_avatar_packets(&self, max: usize) -> Vec<AvatarPacket> {
        self.inner
            .take_avatar_packets(max)
            .into_iter()
            .filter_map(|packet| match packet {
                ferroan_scene::AvatarPacket::EconomyData(data) => {
                    Some(AvatarPacket::EconomyData(data))
                }
                ferroan_scene::AvatarPacket::MoneyBalanceReply(reply) => {
                    Some(AvatarPacket::MoneyBalanceReply(reply))
                }
                ferroan_scene::AvatarPacket::PayPriceReply(reply) => {
                    Some(AvatarPacket::PayPriceReply(reply))
                }
                ferroan_scene::AvatarPacket::Alert(text) => {
                    Some(AvatarPacket::Alert(crate::alert_message(&text)))
                }
                _ => None,
            })
            .collect()
    }

    fn take_land_pass(&self) -> bool {
        self.inner.take_land_pass()
    }
}

/// The money answers through the real circuit, against the pin's captures in
/// `fixtures/money` (the money oracle records them): the shipped
/// `EconomyData` at the region's default capacity, the matching
/// `MoneyBalanceReply` at the captured ids, the mismatch alert the module's
/// branch sends when the frame is handed those ids directly — the circuit's
/// own gate drops a mismatched request before the module, as `LLUDPServer`
/// 1327–1330 does, and the region harness's mismatch test proves that half —
/// and the customised `EconomyData` carrying the configured prices and a
/// distinctive capacity. Each circuit datagram matches its fixture's number,
/// reliable and zerocoded bits and decoded body; each fixture re-encodes byte
/// for byte from its own decode through Ferroan's writer; each `.sha256`
/// covers the fixture's text and bytes.
#[tokio::test]
async fn the_money_answers_match_the_captured_datagrams() {
    use ferroan_protocol::msgs::{
        AlertMessage, EconomyData, EconomyDataRequest, MoneyBalanceReply, MoneyBalanceRequest,
    };
    use ferroan_scene::{AvatarLook, TerrainFrame, ViewerLink};
    use sha2::{Digest, Sha256};

    let reply_bin = include_bytes!("../../../fixtures/money/reply.bin");
    let reply_txt = include_str!("../../../fixtures/money/reply.txt");
    let reply_sha = include_str!("../../../fixtures/money/reply.sha256");
    let alert_bin = include_bytes!("../../../fixtures/money/alert.bin");
    let alert_txt = include_str!("../../../fixtures/money/alert.txt");
    let alert_sha = include_str!("../../../fixtures/money/alert.sha256");
    let economy_bin = include_bytes!("../../../fixtures/money/economy.bin");
    let economy_txt = include_str!("../../../fixtures/money/economy.txt");
    let economy_sha = include_str!("../../../fixtures/money/economy.sha256");
    let custom_bin = include_bytes!("../../../fixtures/money/economy-custom.bin");
    let custom_txt = include_str!("../../../fixtures/money/economy-custom.txt");
    let custom_sha = include_str!("../../../fixtures/money/economy-custom.sha256");

    // The ids the captures were taken with: the circuit's session is
    // `Uuid::from_u128(2)`, the captured agent `0x1111…` and the captured
    // transaction `0x3333…`.
    let agent = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);
    let transaction = Uuid::from_u128(0x3333_3333_3333_3333_3333_3333_3333_3333);
    let stranger = Uuid::from_u128(0x9999_9999_9999_9999_9999_9999_9999_9999);
    let expect = identity(agent);
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();

    let frame = Arc::new(TerrainFrame::start_without_map().unwrap());
    let feed = frame.new_feed();
    let wake = feed.wake();
    let link = ViewerLink {
        feed: Arc::clone(&feed),
        seeds_sent: Arc::new(true.into()),
        circuit_open: Arc::new(true.into()),
        look: Arc::new(AvatarLook {
            first_name: "Test".into(),
            last_name: "User".into(),
            title: String::new(),
            visual_params: vec![],
            texture: vec![],
            height: 1.9,
            hover: 0.0,
        }),
        teleport_flags: 1 << 7,
        rights: ferroan_scene::DeleteRights::default(),
        viewer_god: false,
    };
    frame
        .attach(expect.agent_id, link)
        .unwrap()
        .wait()
        .await
        .unwrap();
    state.feed = Some(EntityFeed {
        updates: Arc::new(MoneyFeed {
            inner: Arc::clone(&feed),
        }),
        wake,
    });
    let routed = Arc::clone(&frame);
    state.login_scene = Some(Arc::new(move |agent, call| {
        let result: crate::circuit::SceneResult = match call {
            SceneCall::EconomyDataRequest => {
                routed.economy_data_request(agent).unwrap();
                Ok(SceneReply::Applied)
            }
            SceneCall::MoneyBalance {
                client_session,
                request_agent,
                request_session,
                transaction_id,
            } => {
                routed
                    .money_balance_request(
                        agent,
                        client_session,
                        request_agent,
                        request_session,
                        transaction_id,
                    )
                    .unwrap();
                Ok(SceneReply::Applied)
            }
            other => panic!("unexpected scene call {other:?}"),
        };
        result.into()
    }));

    // The shipped region answers both requests on the open circuit.
    let mut request = MoneyBalanceRequest::default();
    request.agent_data.agent_id = expect.agent_id;
    request.agent_data.session_id = expect.session_id;
    request.money_data.transaction_id = transaction;
    handle_packet(&mut state, &io, &expect, &wire(&request, 3, &[])).await;
    handle_packet(
        &mut state,
        &io,
        &expect,
        &wire(&EconomyDataRequest::default(), 4, &[]),
    )
    .await;

    let (reply, _) = pump_for(&mut state, &io, MoneyBalanceReply::ID, 0, None).await;
    let (economy, after_economy) = pump_for(&mut state, &io, EconomyData::ID, 0, None).await;
    same_body(&reply, reply_bin, "reply");
    same_body(&economy, economy_bin, "economy");

    // The mismatch alert: the frame is handed the ids directly, the way the
    // module's handler receives a request the circuit let through.
    frame
        .money_balance_request(
            expect.agent_id,
            expect.session_id,
            stranger,
            expect.session_id,
            transaction,
        )
        .unwrap();
    let (alert, _) = pump_for(&mut state, &io, AlertMessage::ID, 0, None).await;
    same_body(&alert, alert_bin, "alert");

    // The customised section: the configured prices and a distinctive
    // capacity reach the packet.
    let region = ferroan_scene::parcels::ParcelRegion {
        object_capacity: 777,
        ..Default::default()
    };
    frame
        .set_parcel_region(region)
        .unwrap()
        .wait()
        .await
        .unwrap();
    frame
        .set_money_config(ferroan_scene::money::MoneyModuleConfig {
            enabled: true,
            sell_enabled: false,
            price_energy_unit: 1,
            price_group_create: -2,
            price_object_claim: 2,
            price_object_rent: 11.5,
            price_object_scale_factor: 12.0,
            price_parcel_claim: 5,
            price_parcel_claim_factor: 1.5,
            price_parcel_rent: 13,
            price_public_object_decay: 3,
            price_public_object_delete: 4,
            price_rent_light: 8,
            price_upload: 7,
            teleport_min_price: 9,
            teleport_price_exponent: 2.5,
            energy_efficiency: 0.5,
        })
        .unwrap()
        .wait()
        .await
        .unwrap();
    handle_packet(
        &mut state,
        &io,
        &expect,
        &wire(&EconomyDataRequest::default(), 5, &[]),
    )
    .await;
    // The scan skips the shipped economy's datagram: the reliable window
    // resends it byte for byte, and the custom answer is the next one.
    let (custom, _) = pump_for(
        &mut state,
        &io,
        EconomyData::ID,
        after_economy,
        Some(&economy),
    )
    .await;
    same_body(&custom, custom_bin, "economy-custom");

    // Every capture re-encodes byte for byte through Ferroan's writer, and
    // every digest covers its text and bytes.
    reencodes::<MoneyBalanceReply>(reply_bin, "reply");
    reencodes::<EconomyData>(economy_bin, "economy");
    reencodes::<AlertMessage>(alert_bin, "alert");
    reencodes::<EconomyData>(custom_bin, "economy-custom");
    for (name, txt, bytes, sha) in [
        ("reply", reply_txt, &reply_bin[..], reply_sha),
        ("alert", alert_txt, &alert_bin[..], alert_sha),
        ("economy", economy_txt, &economy_bin[..], economy_sha),
        ("economy-custom", custom_txt, &custom_bin[..], custom_sha),
    ] {
        let mut hasher = Sha256::new();
        hasher.update(txt);
        hasher.update(bytes);
        assert_eq!(
            sha.trim(),
            format!("{:x}", hasher.finalize()),
            "{name}'s digest does not cover its text and bytes"
        );
    }
    state.advance_throttle(Duration::from_secs(5));
    release_throttled(&mut state, &io).await;
}

/// Q615: the pay price answers through the real circuit, against the pin's
/// captures in `fixtures/money` (the money oracle records them): the default
/// five −2s a part that never set a price carries, a priced part's values,
/// and a child part's answer with its linkset root's values and the child's
/// id echoed. The frame holds the three groups the captures were seeded
/// with, and the seated agent is a root presence — `LocateSceneClientIn`
/// (615–627) finds no scene for a child or an absent one, and the frame
/// test proves that half. Each circuit datagram matches its fixture's
/// number, reliable and zerocoded bits and decoded body; each fixture
/// re-encodes byte for byte from its own decode through Ferroan's writer;
/// each `.sha256` covers the fixture's text and bytes.
#[tokio::test]
async fn the_pay_price_answers_match_the_captured_datagrams() {
    use ferroan_protocol::PacketFlags;
    use ferroan_protocol::msgs::{PayPriceReply, RequestPayPrice};
    use ferroan_scene::{AvatarLook, ObjectGroup, Presence, TerrainFrame, ViewerLink, blank_part};
    use sha2::{Digest, Sha256};

    let payprice_bin = include_bytes!("../../../fixtures/money/payprice.bin");
    let payprice_txt = include_str!("../../../fixtures/money/payprice.txt");
    let payprice_sha = include_str!("../../../fixtures/money/payprice.sha256");
    let custom_bin = include_bytes!("../../../fixtures/money/payprice-custom.bin");
    let custom_txt = include_str!("../../../fixtures/money/payprice-custom.txt");
    let custom_sha = include_str!("../../../fixtures/money/payprice-custom.sha256");
    let child_bin = include_bytes!("../../../fixtures/money/payprice-child.bin");
    let child_txt = include_str!("../../../fixtures/money/payprice-child.txt");
    let child_sha = include_str!("../../../fixtures/money/payprice-child.sha256");

    // The ids and prices the oracle seeded its scene with.
    let default_uuid = Uuid::from_u128(0x6150_0001);
    let custom_uuid = Uuid::from_u128(0x6150_0002);
    let root_uuid = Uuid::from_u128(0x6150_0003);
    let child_uuid = Uuid::from_u128(0x6150_0004);
    let priced = |id: u128, pay: [i32; 5]| {
        let mut part = blank_part();
        part.uuid = Uuid::from_u128(id);
        part.pay_price = pay;
        part.shape.pcode = 9;
        part.shape.scale = [1.0, 1.0, 1.0];
        part
    };
    let root = priced(root_uuid.as_u128(), [10, 20, 30, 40, 50]);
    let mut child = priced(child_uuid.as_u128(), [90, 91, 92, 93, 94]);
    child.link_num = 1;
    let groups = Arc::new(vec![
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        },
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![priced(default_uuid.as_u128(), [-2; 5])],
        },
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![priced(custom_uuid.as_u128(), [100, 200, 300, 400, 500])],
        },
    ]);

    let agent = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);
    let expect = identity(agent);
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();

    let frame = Arc::new(TerrainFrame::with_objects(None, groups, None).unwrap());
    let feed = frame.new_feed();
    let wake = feed.wake();
    let link = ViewerLink {
        feed: Arc::clone(&feed),
        seeds_sent: Arc::new(true.into()),
        circuit_open: Arc::new(true.into()),
        look: Arc::new(AvatarLook {
            first_name: "Test".into(),
            last_name: "User".into(),
            title: String::new(),
            visual_params: vec![],
            texture: vec![],
            height: 1.9,
            hover: 0.0,
        }),
        teleport_flags: 1 << 7,
        rights: ferroan_scene::DeleteRights::default(),
        viewer_god: false,
    };
    frame
        .attach(expect.agent_id, link)
        .unwrap()
        .wait()
        .await
        .unwrap();
    // The seat makes the agent a root presence: `LocateSceneClientIn`
    // finds no scene for a child or an absent one.
    frame
        .arrive(
            expect.agent_id,
            Presence {
                position: [128.0, 128.0, 25.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                velocity: [0.0; 3],
                control_flags: 0,
                draw_distance: 128.0,
            },
            [1.0, 0.0, 0.0],
        )
        .unwrap()
        .wait()
        .await
        .unwrap();
    state.feed = Some(EntityFeed {
        updates: Arc::new(MoneyFeed {
            inner: Arc::clone(&feed),
        }),
        wake,
    });
    let routed = Arc::clone(&frame);
    state.login_scene = Some(Arc::new(move |agent, call| {
        let result: crate::circuit::SceneResult = match call {
            SceneCall::RequestPayPrice { object_id } => {
                routed.request_pay_price(agent, object_id).unwrap();
                Ok(SceneReply::Applied)
            }
            other => panic!("unexpected scene call {other:?}"),
        };
        result.into()
    }));

    // The three requests, in the captures' order.
    for (sequence, object_id) in [(3, default_uuid), (4, custom_uuid), (5, child_uuid)] {
        let mut request = RequestPayPrice::default();
        request.object_data.object_id = object_id;
        handle_packet(&mut state, &io, &expect, &wire(&request, sequence, &[])).await;
    }

    // Each reply is found by the id it echoes: the reliable window rewrites
    // the earlier ones, and only the object id tells them apart.
    let (default_reply, after_default) = pump_pay_price(&mut state, &io, 0, default_uuid).await;
    let (custom_reply, after_custom) =
        pump_pay_price(&mut state, &io, after_default, custom_uuid).await;
    let (child_reply, _) = pump_pay_price(&mut state, &io, after_custom, child_uuid).await;

    same_body(&default_reply, payprice_bin, "payprice");
    same_body(&custom_reply, custom_bin, "payprice-custom");
    same_body(&child_reply, child_bin, "payprice-child");

    // The captures' header facts on the datagrams the circuit emitted
    // themselves, not only through `same_body`'s comparison with the
    // fixtures: the reliable bit is on and the zerocoded bit is off, as
    // the packet class and the template say. A reply Ferroan wrote
    // unreliable or zero-coded fails here on its own bytes.
    for (name, bytes) in [
        ("payprice", &default_reply),
        ("payprice-custom", &custom_reply),
        ("payprice-child", &child_reply),
    ] {
        let packet = parse_packet(bytes).unwrap();
        assert_ne!(
            packet.flags & PacketFlags::RELIABLE,
            0,
            "{name}: the emitted reply is not reliable"
        );
        assert_eq!(
            packet.flags & PacketFlags::ZEROCODED,
            0,
            "{name}: the emitted reply is zero-coded"
        );
    }

    // The decoded fields, so a fixture swap cannot pass silently: the
    // default answers the five −2s, the priced part its values, and the
    // child the root's with the child's id.
    let decoded = parse_packet(&default_reply).unwrap();
    let reply = decoded.decode::<PayPriceReply>().unwrap();
    assert_eq!(reply.object_data.object_id, default_uuid);
    assert_eq!(reply.object_data.default_pay_price, -2);
    assert_eq!(
        reply
            .button_data
            .iter()
            .map(|b| b.pay_button)
            .collect::<Vec<_>>(),
        [-2, -2, -2, -2]
    );
    let decoded = parse_packet(&custom_reply).unwrap();
    let reply = decoded.decode::<PayPriceReply>().unwrap();
    assert_eq!(reply.object_data.object_id, custom_uuid);
    assert_eq!(reply.object_data.default_pay_price, 100);
    assert_eq!(
        reply
            .button_data
            .iter()
            .map(|b| b.pay_button)
            .collect::<Vec<_>>(),
        [200, 300, 400, 500]
    );
    let decoded = parse_packet(&child_reply).unwrap();
    let reply = decoded.decode::<PayPriceReply>().unwrap();
    assert_eq!(reply.object_data.object_id, child_uuid);
    assert_eq!(reply.object_data.default_pay_price, 10);
    assert_eq!(
        reply
            .button_data
            .iter()
            .map(|b| b.pay_button)
            .collect::<Vec<_>>(),
        [20, 30, 40, 50]
    );

    // The captures' header facts: the number, the reliable bit on and the
    // zerocoded bit off, as the packet class and the template say.
    for (name, bytes) in [
        ("payprice", payprice_bin),
        ("payprice-custom", custom_bin),
        ("payprice-child", child_bin),
    ] {
        let packet = parse_packet(bytes).unwrap();
        assert_eq!(packet.id, PayPriceReply::ID, "{name}: the number moved");
        assert_ne!(
            packet.flags & PacketFlags::RELIABLE,
            0,
            "{name}: the reliable bit moved"
        );
        assert_eq!(
            packet.flags & PacketFlags::ZEROCODED,
            0,
            "{name}: the capture is zero-coded"
        );
    }

    // Every capture re-encodes byte for byte through Ferroan's writer, and
    // every digest covers its text and bytes.
    reencodes::<PayPriceReply>(payprice_bin, "payprice");
    reencodes::<PayPriceReply>(custom_bin, "payprice-custom");
    reencodes::<PayPriceReply>(child_bin, "payprice-child");
    for (name, txt, bytes, sha) in [
        ("payprice", payprice_txt, &payprice_bin[..], payprice_sha),
        ("payprice-custom", custom_txt, &custom_bin[..], custom_sha),
        ("payprice-child", child_txt, &child_bin[..], child_sha),
    ] {
        let mut hasher = Sha256::new();
        hasher.update(txt);
        hasher.update(bytes);
        assert_eq!(
            sha.trim(),
            format!("{:x}", hasher.finalize()),
            "{name}'s digest does not cover its text and bytes"
        );
    }
    state.advance_throttle(Duration::from_secs(5));
    release_throttled(&mut state, &io).await;
}

/// Pumps the circuit until a `PayPriceReply` carrying `object_id` appears
/// at or after `from`, and returns its bytes and the scan point after it.
async fn pump_pay_price(
    state: &mut State,
    io: &FakeIo,
    from: usize,
    object_id: Uuid,
) -> (Vec<u8>, usize) {
    use ferroan_protocol::msgs::PayPriceReply;
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        state.advance_throttle(Duration::from_millis(50));
        state.maintain(io).await.unwrap();
        let found = io
            .sent
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .skip(from)
            .find(|(_, bytes)| {
                parse_packet(bytes).map(|packet| {
                    packet.id == PayPriceReply::ID
                        && packet
                            .decode::<PayPriceReply>()
                            .map(|reply| reply.object_data.object_id == object_id)
                            .unwrap_or(false)
                }) == Ok(true)
            })
            .map(|(index, bytes)| (bytes.clone(), index + 1));
        if let Some((bytes, next)) = found {
            return (bytes, next);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the pay price reply for {object_id} did not arrive"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Pumps the circuit until a datagram with `id` appears at or after `from`
/// and is not the skipped one, and returns its bytes and the scan point
/// after it.
async fn pump_for(
    state: &mut State,
    io: &FakeIo,
    id: ferroan_protocol::MsgId,
    from: usize,
    skip: Option<&[u8]>,
) -> (Vec<u8>, usize) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        state.advance_throttle(Duration::from_millis(50));
        state.maintain(io).await.unwrap();
        let found = io
            .sent
            .lock()
            .unwrap()
            .iter()
            .enumerate()
            .skip(from)
            .find(|(_, bytes)| {
                skip.map(|skip| bytes.as_slice() != skip).unwrap_or(true)
                    && parse_packet(bytes).map(|packet| packet.id) == Ok(id)
            })
            .map(|(index, bytes)| (bytes.clone(), index + 1));
        if let Some((bytes, next)) = found {
            return (bytes, next);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "packet {id:?} did not arrive"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The circuit's datagram and the pin's capture: the same number, the same
/// reliable and zerocoded bits, the same decoded body. The capture's
/// sequence and any acks the circuit appended are the circuit's own;
/// everything the money path wrote is compared.
fn same_body(sent: &[u8], captured: &[u8], what: &str) {
    use ferroan_protocol::PacketFlags;
    let packet = parse_packet(sent).unwrap();
    let fixture = parse_packet(captured).unwrap();
    assert_eq!(packet.id, fixture.id, "{what}: the number moved");
    assert_eq!(
        packet.flags & (PacketFlags::RELIABLE | PacketFlags::ZEROCODED),
        fixture.flags & (PacketFlags::RELIABLE | PacketFlags::ZEROCODED),
        "{what}: the flag bits moved"
    );
    assert_eq!(packet.body, fixture.body, "{what}: the body moved");
}

/// The capture re-encodes byte for byte through Ferroan's writer: the
/// decoder and the encoder agree with the pin's serializer on every field.
fn reencodes<M: ferroan_protocol::Msg>(captured: &[u8], what: &str) {
    use ferroan_protocol::PacketFlags;
    let packet = parse_packet(captured).unwrap();
    let mut rebuilt = Vec::new();
    build_packet(
        &packet.decode::<M>().unwrap(),
        packet.sequence,
        packet.flags & PacketFlags::RELIABLE != 0,
        packet.flags & PacketFlags::RESENT != 0,
        &packet.acks,
        &mut rebuilt,
    );
    assert_eq!(rebuilt, captured, "{what}: the capture does not re-encode");
}

#[tokio::test(start_paused = true)]
async fn local_teleport_after_arrival_with_land_and_task_backlogs_matches_csharp() {
    use ferroan_protocol::msgs::{
        AgentMovementComplete, TeleportFailed, TeleportLocal, TeleportStart,
    };

    let capture =
        ferroan_capture::read_capture(include_bytes!("../../../fixtures/captures/session.cap"))
            .unwrap();
    let pair: Vec<_> = capture
        .iter()
        .filter(|r| r.kind == ferroan_capture::Kind::UdpOut)
        .filter_map(|r| parse_packet(&r.bytes).ok())
        .filter(|p| !p.resent() && [TeleportStart::ID, TeleportLocal::ID].contains(&p.id))
        .take(2)
        .collect();
    assert_eq!(pair[0].id, TeleportStart::ID);
    let local = pair[1].decode::<TeleportLocal>().unwrap();
    let expect = identity(local.info.agent_id);
    for name_count in [0, MAX_UNACKED] {
        let arrival = ArrivalConfig {
            land: vec![
                crate::LandLayer {
                    kind: 0x4c,
                    data: vec![0x77; 128]
                };
                256
            ],
            teleport: Some(crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0])),
            ..ArrivalConfig::default()
        };
        let mut state = State::new(captured_config(), arrival);
        state.peer = Some(peer());
        let io = FakeIo::default();
        state.login_scene = Some(recording_scene(Arc::default()));
        handle_packet(&mut state, &io, &expect, &movement(expect, 1, &[])).await;
        assert!(message_ids(&io).contains(&AgentMovementComplete::ID));
        for _ in 0..256 {
            state.advance_throttle(Duration::from_millis(200));
            state.maintain(&io).await.unwrap();
            if state.unacked.len() > ACK_STALL {
                break;
            }
        }
        assert_eq!(state.unacked.len(), ACK_STALL + 1);
        assert!(!state.pending_land.is_empty());
        for n in 0..name_count {
            state
                .enqueue_name(
                    Uuid::from_u128(n as u128 + 1),
                    &UserName::new("Test", "User"),
                )
                .unwrap();
        }
        let request = teleport_request(expect, 0, local.info.position.to_array(), 2);
        handle_packet(&mut state, &io, &expect, &request).await;
        let ids = message_ids(&io);
        assert!(ids.contains(&TeleportStart::ID));
        assert!(!ids.contains(&TeleportFailed::ID));
        assert!(!ids.contains(&TeleportLocal::ID));
        // Acknowledge only datagrams delivered to this viewer.
        let mut acknowledged = 0;
        for tick in 0..256 {
            let acks = {
                let sent = io.sent.lock().unwrap();
                let acks = sent[acknowledged..]
                    .iter()
                    .map(|b| parse_packet(b).unwrap())
                    .filter(|p| p.reliable())
                    .map(|p| p.sequence)
                    .collect::<Vec<_>>();
                acknowledged = sent.len();
                acks
            };
            let ack = PacketAck {
                packets: acks
                    .into_iter()
                    .map(|id| packet_ack::Packets { id })
                    .collect(),
                omitted_trailing_blocks: 0,
            };
            let mut bytes = Vec::new();
            build_packet(&ack, tick + 3, false, false, &[], &mut bytes);
            handle_packet(&mut state, &io, &expect, &bytes).await;
            state.advance_throttle(Duration::from_millis(200));
            state.maintain(&io).await.unwrap();
            if state.pending_task.is_empty() {
                break;
            }
        }
        let sent = io.sent.lock().unwrap();
        let actual: Vec<_> = sent
            .iter()
            .map(|b| parse_packet(b).unwrap())
            .filter(|p| [TeleportStart::ID, TeleportLocal::ID].contains(&p.id))
            .collect();
        assert_eq!(actual.len(), 2);
        for (packet, reference) in actual.iter().zip(&pair) {
            assert_eq!(packet.id, reference.id);
            assert_eq!(packet.body, reference.body);
            let flags =
                ferroan_protocol::PacketFlags::RELIABLE | ferroan_protocol::PacketFlags::ZEROCODED;
            assert_eq!(packet.flags & flags, reference.flags & flags);
        }
    }
}

#[tokio::test(start_paused = true)]
async fn only_unsent_local_teleports_consume_the_teleport_bound() {
    use ferroan_protocol::msgs::{TeleportFailed, TeleportStart};
    let (mut state, expect, io) =
        seated_teleport(crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0]));
    let poses = Arc::new(Mutex::new(HashMap::new()));
    state.login_scene = Some(recording_scene(Arc::clone(&poses)));
    let first = [40.0, 200.0, 30.0];
    for n in 0..MAX_PENDING_TELEPORTS {
        let request = teleport_request(expect, 0, first, n as u32 + 1);
        handle_packet(&mut state, &io, &expect, &request).await;
        let start = parse_packet(io.sent.lock().unwrap().last().unwrap()).unwrap();
        assert_eq!(start.id, TeleportStart::ID);
        state.unacked.acknowledge([start.sequence]);
    }
    let next = [41.0, 201.0, 30.0];
    let last = MAX_PENDING_TELEPORTS as u32 + 1;
    handle_packet(
        &mut state,
        &io,
        &expect,
        &teleport_request(expect, 0, next, last),
    )
    .await;
    assert_eq!(message_ids(&io).last(), Some(&TeleportFailed::ID));
    assert_eq!(poses.lock().unwrap()[&expect.agent_id], first);

    state.advance_throttle(Duration::from_secs(1));
    state.maintain(&io).await.unwrap();
    handle_packet(
        &mut state,
        &io,
        &expect,
        &teleport_request(expect, 0, next, last + 1),
    )
    .await;
    assert_eq!(message_ids(&io).last(), Some(&TeleportStart::ID));
    assert_eq!(poses.lock().unwrap()[&expect.agent_id], next);
}

#[tokio::test]
async fn local_teleport_lands_and_moves_the_chat_seat() {
    let region = crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0]);
    let shared = region.position.clone();
    let (mut state, expect, io) = seated_teleport(region);
    let chat = RegionChat::new();
    state.chat = Some(chat.seat(expect.agent_id, "Test User".into()));
    let places = Arc::new(Mutex::new(HashMap::<Uuid, [f32; 3]>::new()));
    state.login_scene = Some(recording_scene(Arc::clone(&places)));
    let request = teleport_request(expect, 0, [40.0, 200.0, 30.0], 2);
    handle_packet(&mut state, &io, &expect, &request).await;
    release_throttled(&mut state, &io).await;
    assert_eq!(
        message_ids(&io),
        vec![
            ferroan_protocol::msgs::TeleportStart::ID,
            ferroan_protocol::msgs::TeleportLocal::ID,
        ]
    );
    let bytes = io.sent.lock().unwrap().last().unwrap().clone();
    let packet = parse_packet(&bytes).unwrap();
    let local = packet
        .decode::<ferroan_protocol::msgs::TeleportLocal>()
        .unwrap();
    assert!(packet.reliable());
    assert_eq!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
    assert_eq!(local.info.agent_id, expect.agent_id);
    assert_eq!(local.info.location_id, crate::teleport::LOCATION_ID);
    assert_eq!(local.info.position.to_array(), [40.0, 200.0, 30.0]);
    assert_eq!(local.info.look_at.to_array(), [1.0, 0.0, 0.0]);
    assert_eq!(local.info.teleport_flags, crate::teleport::VIA_LOCATION);
    assert_eq!(state.arrival.position, [40.0, 200.0, 30.0]);
    assert_eq!(*shared.lock().unwrap(), [40.0, 200.0, 30.0]);
    let heard = places
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clone();
    assert_eq!(
        heard.get(&expect.agent_id).copied(),
        Some([40.0, 200.0, 30.0])
    );
    chat.audience()
        .publish(expect.agent_id, 1, 0, "after", &heard);
    let crate::chat::ViewerBound::Chat(said) = state.chat.as_mut().unwrap().rx.try_recv().unwrap()
    else {
        panic!("expected chat from the moved seat");
    };
    assert_eq!(said.chat_data.position.to_array(), [40.0, 200.0, 30.0]);
}

#[tokio::test]
async fn a_return_landing_writes_the_scene_pose() {
    let expect = identity(Uuid::from_u128(4));
    let places = Arc::new(Mutex::new(HashMap::<Uuid, [f32; 3]>::new()));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.login_scene = Some(recording_scene(Arc::clone(&places)));
    let pose = crate::return_hop::ReturnPose {
        position: [128.0, 128.0, 30.0],
        look_at: [1.0, 0.0, 0.0],
        origin: Uuid::from_u128(8),
        ..crate::return_hop::ReturnPose::default()
    };
    state.finish_return(expect.agent_id, pose).await.unwrap();
    assert_eq!(state.arrival.position, [128.0, 128.0, 30.0]);
    assert_eq!(state.arrival.look_at, [1.0, 0.0, 0.0]);
    assert_eq!(
        places
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&expect.agent_id)
            .copied(),
        Some([128.0, 128.0, 30.0])
    );
}

#[tokio::test]
async fn a_teleport_outside_the_region_or_while_frozen_fails() {
    let region = crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0]);
    let (mut state, expect, io) = seated_teleport(region);
    let request = teleport_request(expect, 256, [10.0, 10.0, 30.0], 2);
    handle_packet(&mut state, &io, &expect, &request).await;
    let failed = parse_packet(&io.sent.lock().unwrap()[0])
        .unwrap()
        .decode::<ferroan_protocol::msgs::TeleportFailed>()
        .unwrap();
    assert_eq!(
        ferroan_protocol::field_str(&failed.info.reason),
        crate::teleport::FAIL_PROCESS
    );
    assert!(
        message_ids(&io)
            .iter()
            .all(|id| *id != ferroan_protocol::msgs::TeleportLocal::ID)
    );

    let mut frozen = crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0]);
    frozen.allow_movement = false;
    let (mut state, expect, io) = seated_teleport(frozen);
    let request = teleport_request(expect, 0, [40.0, 200.0, 30.0], 2);
    handle_packet(&mut state, &io, &expect, &request).await;
    let failed = parse_packet(&io.sent.lock().unwrap()[0])
        .unwrap()
        .decode::<ferroan_protocol::msgs::TeleportFailed>()
        .unwrap();
    assert_eq!(
        ferroan_protocol::field_str(&failed.info.reason),
        crate::teleport::FAIL_FROZEN
    );
}

#[tokio::test]
async fn a_source_hop_takes_flight_and_pose_from_the_scene_departure() {
    for flying in [false, true] {
        let flags = Arc::new(Mutex::new(None));
        let seen = Arc::clone(&flags);
        let hop = crate::source_hop::SourceHop::new(move |request, _out| {
            *seen.lock().unwrap() = Some((request.flags, request.pose));
            Box::pin(async {})
        });
        let expect = identity(Uuid::from_u128(1));
        let config = ArrivalConfig {
            teleport: Some(crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0])),
            source_hop: Some(hop),
            ..ArrivalConfig::default()
        };
        let mut state = State::new(captured_config(), config);
        state.peer = Some(peer());
        state.login_scene = Some(Arc::new(move |_agent, call| match call {
            SceneCall::Departure => Ok(SceneReply::Departure(crate::circuit::SceneDeparture {
                flying,
                pose: crate::source_hop::HopPose {
                    always_run: true,
                    center: [1.0, 2.0, 3.0],
                    head_rotation: [0.0, 0.0, 0.6, 0.8],
                    body_rotation: [0.0, 0.0, 0.8, 0.6],
                    animations: crate::AgentAnimations {
                        motion_state: 1,
                        ..crate::AgentAnimations::standing()
                    },
                },
            }))
            .into(),
            _ => Err(crate::circuit::SceneRefused).into(),
        }));
        let io = FakeIo::default();
        let foreign = teleport_request(expect, 256, [10.0, 10.0, 30.0], 2);
        handle_packet(&mut state, &io, &expect, &foreign).await;
        for _ in 0..50 {
            if flags.lock().unwrap().is_some() {
                break;
            }
            tokio::task::yield_now().await;
        }
        let mut expected = crate::teleport::VIA_LOCATION;
        if flying {
            expected |= crate::teleport::IS_FLYING;
        }
        let (sent, pose) = flags.lock().unwrap().clone().unwrap();
        assert_eq!(sent, expected);
        // The frame's kept values, not the last raw AgentUpdate.
        assert!(pose.always_run);
        assert_eq!(pose.center, [1.0, 2.0, 3.0]);
        assert_eq!(pose.head_rotation, [0.0, 0.0, 0.6, 0.8]);
        assert_eq!(pose.body_rotation, [0.0, 0.0, 0.8, 0.6]);
        // And its animator, for `CopyTo`.
        assert_eq!(pose.animations.motion_state, 1);
    }
}

#[tokio::test]
async fn a_return_forwards_the_whole_agent_data_to_the_scene() {
    let expect = identity(Uuid::from_u128(4));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    let seen = Arc::new(Mutex::new(None));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        let SceneCall::Complete(pose) = call else {
            return Err(crate::circuit::SceneRefused).into();
        };
        *store.lock().unwrap() = Some(pose);
        Ok(SceneReply::Pose(stored_pose([1.0, 2.0, 3.0]))).into()
    }));
    let pose = crate::return_hop::ReturnPose {
        position: [128.0, 128.0, 30.0],
        look_at: [0.0, 1.0, 0.0],
        origin: Uuid::from_u128(8),
        velocity: [1.0, 0.0, 0.0],
        far: 96.0,
        body_rotation: [0.0, 0.0, 1.0, 0.0],
        head_rotation: [0.0, 0.0, 0.0, 1.0],
        control_flags: 1 << 13,
        always_run: true,
        // The animator fields reach the frame with the rest.
        animations: crate::AgentAnimations {
            motion_state: 1,
            ..crate::AgentAnimations::standing()
        },
    };
    state
        .finish_return(expect.agent_id, pose.clone())
        .await
        .unwrap();
    assert_eq!(*seen.lock().unwrap(), Some(pose));
    // The arrival uses the position the frame stored.
    assert_eq!(state.arrival.position, [1.0, 2.0, 3.0]);
    assert_eq!(state.arrival.look_at, [0.0, 1.0, 0.0]);
}

#[tokio::test]
async fn a_second_teleport_during_a_source_hop_is_refused() {
    let calls = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(Notify::new());
    let seen = Arc::clone(&calls);
    let wait = Arc::clone(&gate);
    let hop = crate::source_hop::SourceHop::new(move |_request, _out| {
        let seen = Arc::clone(&seen);
        let wait = Arc::clone(&wait);
        Box::pin(async move {
            seen.fetch_add(1, Ordering::SeqCst);
            wait.notified().await;
        })
    });
    let region = crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0]);
    let position = Arc::clone(&region.position);
    let expect = identity(Uuid::from_u128(1));
    let config = ArrivalConfig {
        teleport: Some(region),
        source_hop: Some(hop),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), config);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let foreign = teleport_request(expect, 256, [10.0, 10.0, 30.0], 2);
    handle_packet(&mut state, &io, &expect, &foreign).await;
    for _ in 0..50 {
        if calls.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(state.in_transit);
    io.sent.lock().unwrap().clear();
    let again = teleport_request(expect, 256, [10.0, 10.0, 30.0], 3);
    handle_packet(&mut state, &io, &expect, &again).await;
    let local = teleport_request(expect, 0, [40.0, 200.0, 30.0], 4);
    handle_packet(&mut state, &io, &expect, &local).await;
    {
        let sent = io.sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        for bytes in sent.iter() {
            let packet = parse_packet(bytes).unwrap();
            let failed = packet
                .decode::<ferroan_protocol::msgs::TeleportFailed>()
                .unwrap();
            assert_eq!(
                ferroan_protocol::field_str(&failed.info.reason),
                crate::teleport::FAIL_INCOMPLETE
            );
            assert!(packet.reliable());
            assert_eq!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
        }
    }
    assert!(
        message_ids(&io)
            .iter()
            .all(|id| *id != ferroan_protocol::msgs::TeleportLocal::ID)
    );
    assert_eq!(*position.lock().unwrap(), [128.0, 128.0, 25.0]);
    assert_eq!(state.arrival.position, [128.0, 128.0, 25.0]);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    gate.notify_one();
    for _ in 0..50 {
        tokio::task::yield_now().await;
        state.maintain(&io).await.unwrap();
        if !state.in_transit {
            break;
        }
    }
    assert!(!state.in_transit);
    let after = teleport_request(expect, 256, [10.0, 10.0, 30.0], 5);
    handle_packet(&mut state, &io, &expect, &after).await;
    for _ in 0..50 {
        if calls.load(Ordering::SeqCst) == 2 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    gate.notify_one();
}

#[tokio::test]
async fn a_source_hop_does_not_write_the_scene_pose() {
    let calls = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&calls);
    let hop = crate::source_hop::SourceHop::new(move |_request, _out| {
        let seen = Arc::clone(&seen);
        Box::pin(async move {
            seen.fetch_add(1, Ordering::SeqCst);
        })
    });
    let region = crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0]);
    let position = Arc::clone(&region.position);
    let places = Arc::new(Mutex::new(HashMap::<Uuid, [f32; 3]>::new()));
    let expect = identity(Uuid::from_u128(1));
    let config = ArrivalConfig {
        teleport: Some(region),
        source_hop: Some(hop),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), config);
    state.peer = Some(peer());
    state.login_scene = Some(recording_scene(Arc::clone(&places)));
    let io = FakeIo::default();
    let foreign = teleport_request(expect, 256, [10.0, 10.0, 30.0], 2);
    handle_packet(&mut state, &io, &expect, &foreign).await;
    for _ in 0..50 {
        if calls.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(
        places
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_empty()
    );
    assert_eq!(*position.lock().unwrap(), [128.0, 128.0, 25.0]);
    assert_eq!(state.arrival.position, [128.0, 128.0, 25.0]);
}

#[tokio::test]
async fn complete_movement_send_path_matches_captured_csharp_arrival() {
    let config = ArrivalConfig {
        // Preserve C#'s exact terrain-adjusted Z (one ULP above literal25.96).
        position: [128.0, 128.0, f32::from_bits(0x41cf_ae15)],
        look_at: [0.99, 0.042, 0.0],
        region_handle: 1_099_511_628_032_000,
        channel_version:
            "OpenSim-NGC Tranquillity Release 1.2.192-alpha+f67db54399 (X64/Unix/DotNet)".into(),
        land: Vec::new(),
        overlay: Vec::new(),
        teleport_flags: 1 << 7,
        crossing_flags: 0,
        avatar: None,
        teleport: None,
        source_hop: None,
        return_slot: None,
        updates: None,
        bake: None,
    };
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), config);
    let io = FakeIo::default();
    let captured =
        ferroan_capture::read_capture(include_bytes!("../../../fixtures/arrival/sequence.cap"))
            .unwrap();
    let before = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as u32;
    for record in captured
        .iter()
        .filter(|record| record.kind == ferroan_capture::Kind::UdpIn)
    {
        let packet = parse_packet(&record.bytes).unwrap();
        state
            .handle(&io, peer(), &expect, &packet, record.bytes.len())
            .await
            .unwrap();
    }
    let after = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as u32;
    let sent = io.sent.lock().unwrap();
    let mut arrival = sent
        .iter()
        .find(|bytes| {
            parse_packet(bytes).unwrap().id == ferroan_protocol::msgs::AgentMovementComplete::ID
        })
        .unwrap()
        .clone();
    let packet = parse_packet(&arrival).unwrap();
    let message = packet
        .decode::<ferroan_protocol::msgs::AgentMovementComplete>()
        .unwrap();
    assert!(packet.reliable());
    assert_eq!(packet.flags, ferroan_protocol::PacketFlags::RELIABLE);
    assert!((before..=after).contains(&message.data.timestamp));
    assert!(state.unacked.contains(packet.sequence));
    // The capture and expected agent use P0.10d identity folding. Only the
    // run's Unix timestamp changes here; preserve every other wire byte.
    arrival[74..78].fill(0);
    assert_eq!(arrival, ARRIVAL);
}

#[tokio::test]
async fn arrival_sends_the_avatar_update_and_unbaked_appearance() {
    let expect = identity(Uuid::from_u128(7));
    let config = ArrivalConfig {
        avatar: Some(crate::AvatarWire::standing(
            expect.agent_id,
            1,
            "Test",
            "User",
        )),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), config);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let request = movement(expect, 1, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
    // Both ride the task category (`LLClientView.cs` 4656 and 4788).
    assert_eq!(state.pending_task.len(), 2);
    release_throttled(&mut state, &io).await;
    let sent = io.sent.lock().unwrap();
    let mut saw_object = false;
    let mut saw_appearance = false;
    for bytes in sent.iter() {
        let packet = parse_packet(bytes).unwrap();
        if packet.id == ferroan_protocol::msgs::ObjectUpdate::ID {
            let message = packet
                .decode::<ferroan_protocol::msgs::ObjectUpdate>()
                .unwrap();
            saw_object = message.object_data.iter().any(|object| {
                object.p_code == 47
                    && object.full_id == expect.agent_id
                    && object.object_data.len() == 76
            });
        }
        if packet.id == ferroan_protocol::msgs::AvatarAppearance::ID {
            let message = packet
                .decode::<ferroan_protocol::msgs::AvatarAppearance>()
                .unwrap();
            saw_appearance = message.appearance_data.is_empty()
                && message.appearance_hover.len() == 1
                && message.sender.id == expect.agent_id
                && !message.visual_param.is_empty();
        }
    }
    assert!(
        saw_object && saw_appearance,
        "object {saw_object} appearance {saw_appearance}"
    );
}

#[tokio::test]
async fn arrival_requires_current_identity_and_circuit_then_sends_only_once() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    for (index, wrong) in [
        CircuitExpect {
            agent_id: Uuid::from_u128(99),
            ..expect
        },
        CircuitExpect {
            session_id: Uuid::from_u128(99),
            ..expect
        },
        CircuitExpect {
            circuit_code: 99,
            ..expect
        },
    ]
    .into_iter()
    .enumerate()
    {
        let request = movement(wrong, index as u32 + 1, &[]);
        state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&request).unwrap(),
                request.len(),
            )
            .await
            .unwrap();
        assert!(!state.arrived);
        assert!(io.sent.lock().unwrap().is_empty());
    }
    // Only the wrong-code packet passes the C# agent/session validation and
    // gets ACKed; the callback declines its movement request.
    assert_eq!(
        state.pending_acks.iter().copied().collect::<Vec<_>>(),
        vec![3]
    );
    for sequence in [4, 4, 5] {
        let request = movement(expect, sequence, &[]);
        state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&request).unwrap(),
                request.len(),
            )
            .await
            .unwrap();
    }
    assert!(state.arrived);
    assert_eq!(io.sent.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn unacknowledged_arrival_retries_the_original_timestamp_and_stops_on_ack() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    let request = movement(expect, 1, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
    let initial = io.sent.lock().unwrap()[0].clone();
    tokio::time::sleep(RESEND_AFTER + Duration::from_millis(10)).await;
    state.maintain(&io).await.unwrap();
    let mut expected_retry = initial;
    expected_retry[0] |= ferroan_protocol::PacketFlags::RESENT;
    assert_eq!(io.sent.lock().unwrap()[1], expected_retry);
    let ack = PacketAck {
        omitted_trailing_blocks: 0,
        packets: vec![packet_ack::Packets { id: 1 }],
    };
    let request = wire(&ack, 2, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
    assert!(state.unacked.is_empty());
    tokio::time::sleep(RESEND_AFTER + Duration::from_millis(10)).await;
    state.maintain(&io).await.unwrap();
    assert_eq!(
        io.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|bytes| parse_packet(bytes).unwrap().id
                == ferroan_protocol::msgs::AgentMovementComplete::ID)
            .count(),
        2
    );
}

#[derive(Default)]
struct FakeIo {
    incoming: Mutex<VecDeque<Result<Vec<u8>, io::ErrorKind>>>,
    send_errors: Mutex<VecDeque<Option<io::ErrorKind>>>,
    sent: Mutex<Vec<Vec<u8>>>,
}

impl DatagramIo for FakeIo {
    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let item = self.incoming.lock().unwrap().pop_front();
        match item {
            Some(Ok(bytes)) => {
                assert!(bytes.len() <= buf.len());
                buf[..bytes.len()].copy_from_slice(&bytes);
                Ok((bytes.len(), peer()))
            }
            Some(Err(kind)) => Err(io::Error::from(kind)),
            None => std::future::pending().await,
        }
    }

    async fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        assert_eq!(to, peer());
        match self.send_errors.lock().unwrap().pop_front().flatten() {
            Some(kind) => Err(io::Error::from(kind)),
            None => {
                self.sent.lock().unwrap().push(buf.to_vec());
                Ok(buf.len())
            }
        }
    }
}

fn peer() -> SocketAddr {
    "127.0.0.1:9000".parse().unwrap()
}

fn captured_config() -> HandshakeConfig {
    // Settings of the captured public harness region. CacheID is the recorded
    // randomly generated region setting; it is not normalized out of the test.
    let mut config =
        HandshakeConfig::for_region(Uuid::from_u128(0x6d1a7f4e0c3b4f539a1e5f0e3c2a9b01));
    config.sim_name = "Ferroan Test".to_string();
    config.estate_owner = Uuid::from_u128(0x4f0c8d2e7a514b8e9c3d2e6f1a0b7c55);
    config.cache_id = Uuid::from_u128(0xc44d3638a934459eaa982a71df4ccd6b);
    config
}

fn identity(agent_id: Uuid) -> CircuitExpect {
    CircuitExpect {
        agent_id,
        session_id: Uuid::from_u128(2),
        circuit_code: 1,
        region_id: captured_config().region_id,
    }
}

fn wire<M: Msg>(message: &M, sequence: u32, acks: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    build_packet(message, sequence, true, false, acks, &mut bytes);
    bytes
}

fn use_circuit(expect: CircuitExpect) -> Vec<u8> {
    let mut message = UseCircuitCode::default();
    message.circuit_code.id = expect.agent_id;
    message.circuit_code.session_id = expect.session_id;
    message.circuit_code.code = expect.circuit_code;
    wire(&message, 1, &[])
}

fn limit_hits(id: &str, action: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"{action}\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
        .unwrap_or(0)
}

#[test]
fn a_full_circuit_inbox_reports_and_keeps_the_first_128_datagrams() {
    let inbox = Inbox::new();
    let before = limit_hits(UDP_CIRCUIT_INBOX, "refuse");
    for n in 0..=128 {
        inbox.push(Datagram {
            from: peer(),
            bytes: vec![n],
        });
    }
    assert_eq!(limit_hits(UDP_CIRCUIT_INBOX, "refuse"), before + 1);
    for n in 0..128 {
        assert_eq!(inbox.pop().unwrap().bytes, [n]);
    }
    assert!(inbox.pop().is_none());
}

#[tokio::test]
async fn pending_logins_keep_all_61_and_report_only_an_eviction() {
    let server = CircuitServer::bind().await.unwrap();
    let shared = &server.inner.shared;
    let before = limit_hits(UDP_PENDING_LOGINS, "drop");
    let submit = |port: u16| {
        let from = SocketAddr::from(([127, 0, 0, 1], port));
        assert_eq!(
            route(
                shared,
                from,
                use_circuit(identity(Uuid::from_u128(u128::from(port))))
            ),
            Some((from, 1))
        );
    };
    for port in 1..=61 {
        submit(port);
    }
    submit(1); // An existing endpoint moves to the back without displacing another.
    assert_eq!(limit_hits(UDP_PENDING_LOGINS, "drop"), before);
    submit(62);
    assert_eq!(limit_hits(UDP_PENDING_LOGINS, "drop"), before + 1);
    let pending = &shared.fan.lock().unwrap().pending;
    let ports: Vec<_> = pending.iter().map(|d| d.from.port()).collect();
    assert_eq!(ports, (3..=61).chain([1, 62]).collect::<Vec<_>>());
}

#[tokio::test]
async fn a_pending_login_keeps_the_movement_burst_until_its_serve() {
    let server = CircuitServer::bind().await.unwrap();
    let expect = identity(Uuid::from_u128(7));
    let from = SocketAddr::from(([127, 0, 0, 1], 4400));
    let opened = use_circuit(expect);
    let first = movement(expect, 2, &[]);
    let second = movement(expect, 3, &[]);
    {
        let shared = &server.inner.shared;
        assert_eq!(route(shared, from, opened.clone()), Some((from, 1)));
        assert_eq!(route(shared, from, first.clone()), None);
        assert_eq!(route(shared, from, second.clone()), None);
        // A resent UseCircuitCode is acknowledged and does not join the burst.
        assert_eq!(route(shared, from, opened.clone()), Some((from, 1)));
        let other = SocketAddr::from(([127, 0, 0, 1], 4401));
        assert_eq!(route(shared, other, first.clone()), None);
        let pending = &shared.fan.lock().unwrap().pending;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].packets.len(), 3);
    }
    let session = server.open_session(expect);
    let mut buf = [0u8; 2048];
    let mut taken = Vec::new();
    while let Some((len, source)) = session.try_recv_from(&mut buf).unwrap() {
        assert_eq!(source, from);
        taken.push(buf[..len].to_vec());
    }
    assert_eq!(taken, vec![opened, first, second]);
}

fn relogin(agent: u128, session: u128, code: u32) -> CircuitExpect {
    CircuitExpect {
        agent_id: Uuid::from_u128(agent),
        session_id: Uuid::from_u128(session),
        circuit_code: code,
        region_id: captured_config().region_id,
    }
}

/// A UseCircuitCode nobody claimed must not ack and drop the next login
/// from the same socket.
#[tokio::test]
async fn a_new_use_circuit_code_reaches_a_waiter_while_the_old_login_is_pending() {
    let server = CircuitServer::bind().await.unwrap();
    let from = SocketAddr::from(([127, 0, 0, 1], 4600));
    let stale = relogin(21, 210, 21);
    let fresh = relogin(21, 211, 22);
    let shared = &server.inner.shared;
    assert_eq!(route(shared, from, use_circuit(stale)), Some((from, 1)));
    let session = server.open_session(fresh);
    assert!(route(shared, from, use_circuit(fresh)).is_none());
    assert!(shared.fan.lock().unwrap().bound.contains_key(&from));
    let mut buf = [0u8; 2048];
    let (len, source) = session.try_recv_from(&mut buf).unwrap().unwrap();
    assert_eq!(source, from);
    assert_eq!(&buf[..len], &use_circuit(fresh));
    assert!(shared.fan.lock().unwrap().pending.is_empty());
}

/// The new code can arrive before its serve is registered. It replaces the
/// unclaimed burst instead of being acknowledged and dropped.
#[tokio::test]
async fn a_new_use_circuit_code_replaces_a_pending_burst_before_its_serve() {
    let server = CircuitServer::bind().await.unwrap();
    let from = SocketAddr::from(([127, 0, 0, 1], 4601));
    let stale = relogin(23, 230, 23);
    let fresh = relogin(23, 231, 24);
    let shared = &server.inner.shared;
    assert_eq!(route(shared, from, use_circuit(stale)), Some((from, 1)));
    assert_eq!(route(shared, from, movement(stale, 2, &[])), None);
    let fresh_bytes = use_circuit(fresh);
    assert_eq!(route(shared, from, fresh_bytes.clone()), Some((from, 1)));
    {
        let pending = &shared.fan.lock().unwrap().pending;
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].packets.len(), 1);
    }
    // A resend of the replacement, with a new sequence, is still only an ack.
    let mut resent = UseCircuitCode::default();
    resent.circuit_code.id = fresh.agent_id;
    resent.circuit_code.session_id = fresh.session_id;
    resent.circuit_code.code = fresh.circuit_code;
    assert_eq!(route(shared, from, wire(&resent, 9, &[])), Some((from, 9)));
    assert_eq!(shared.fan.lock().unwrap().pending[0].packets.len(), 1);
    let session = server.open_session(fresh);
    assert!(shared.fan.lock().unwrap().bound.contains_key(&from));
    let mut buf = [0u8; 2048];
    let (len, source) = session.try_recv_from(&mut buf).unwrap().unwrap();
    assert_eq!(source, from);
    assert_eq!(&buf[..len], &fresh_bytes);
    assert!(session.try_recv_from(&mut buf).unwrap().is_none());
}

/// Accept reserves the code before the lookups. The stored burst is still
/// claimed after the 60 second cache, and an unreserved entry is not.
#[tokio::test]
async fn a_reserved_login_keeps_its_burst_past_the_pending_ttl() {
    let server = CircuitServer::bind().await.unwrap();
    let from = SocketAddr::from(([127, 0, 0, 1], 4610));
    let expect = relogin(27, 270, 27);
    let opened = use_circuit(expect);
    let burst = movement(expect, 2, &[]);
    let hold = server.reserve_login(
        expect,
        Some(tokio::time::Instant::now() + std::time::Duration::from_secs(120)),
    );
    let shared = &server.inner.shared;
    assert_eq!(route(shared, from, opened.clone()), Some((from, 1)));
    assert_eq!(route(shared, from, burst.clone()), None);

    let other_from = SocketAddr::from(([127, 0, 0, 1], 4611));
    let other = relogin(29, 290, 29);
    assert_eq!(
        route(shared, other_from, use_circuit(other)),
        Some((other_from, 1))
    );
    {
        let mut fan = shared.fan.lock().unwrap();
        let stale = tokio::time::Instant::now()
            .checked_sub(PENDING_LOGIN_TTL + std::time::Duration::from_secs(1))
            .unwrap();
        for login in &mut fan.pending {
            login.seen = stale;
        }
    }

    let session = server.open_session(expect);
    // The hold is still alive. The serve itself releases the reservation.
    assert_eq!(server.reserved_logins(), 0);
    assert!(shared.fan.lock().unwrap().bound.contains_key(&from));
    assert!(shared.fan.lock().unwrap().pending.is_empty());
    let mut buf = [0u8; 2048];
    let mut taken = Vec::new();
    while let Some((len, source)) = session.try_recv_from(&mut buf).unwrap() {
        assert_eq!(source, from);
        taken.push(buf[..len].to_vec());
    }
    assert_eq!(taken, vec![opened, burst]);
    drop(hold);

    let late = relogin(28, 280, 28);
    let late_from = SocketAddr::from(([127, 0, 0, 1], 4612));
    let late_open = use_circuit(late);
    let late_burst = movement(late, 2, &[]);
    let late_hold = server.reserve_login(
        late,
        Some(
            tokio::time::Instant::now()
                .checked_sub(std::time::Duration::from_secs(1))
                .unwrap(),
        ),
    );
    assert_eq!(
        route(shared, late_from, late_open.clone()),
        Some((late_from, 1))
    );
    assert_eq!(route(shared, late_from, late_burst.clone()), None);
    {
        let mut fan = shared.fan.lock().unwrap();
        fan.pending[0].seen = tokio::time::Instant::now()
            .checked_sub(PENDING_LOGIN_TTL + std::time::Duration::from_secs(1))
            .unwrap();
    }
    let late_session = server.open_session(late);
    assert!(!shared.fan.lock().unwrap().bound.contains_key(&late_from));
    assert!(shared.fan.lock().unwrap().pending.is_empty());
    assert!(late_session.try_recv_from(&mut buf).unwrap().is_none());
    drop(late_hold);

    let dropped = relogin(31, 310, 31);
    let dropped_from = SocketAddr::from(([127, 0, 0, 1], 4613));
    let dropped_hold = server.reserve_login(dropped, None);
    assert_eq!(
        route(shared, dropped_from, use_circuit(dropped)),
        Some((dropped_from, 1))
    );
    {
        let mut fan = shared.fan.lock().unwrap();
        fan.pending[0].seen = tokio::time::Instant::now()
            .checked_sub(PENDING_LOGIN_TTL + std::time::Duration::from_secs(1))
            .unwrap();
    }
    drop(dropped_hold);
    let dropped_session = server.open_session(dropped);
    assert!(!shared.fan.lock().unwrap().bound.contains_key(&dropped_from));
    assert!(shared.fan.lock().unwrap().pending.is_empty());
    assert!(dropped_session.try_recv_from(&mut buf).unwrap().is_none());
}

#[tokio::test]
async fn an_expired_pending_login_is_not_claimed() {
    let server = CircuitServer::bind().await.unwrap();
    let from = SocketAddr::from(([127, 0, 0, 1], 4602));
    let stale = relogin(25, 250, 25);
    let shared = &server.inner.shared;
    assert_eq!(route(shared, from, use_circuit(stale)), Some((from, 1)));
    route(shared, from, movement(stale, 2, &[]));
    {
        let mut fan = shared.fan.lock().unwrap();
        fan.pending[0].seen = tokio::time::Instant::now()
            .checked_sub(PENDING_LOGIN_TTL + std::time::Duration::from_secs(1))
            .unwrap();
    }
    let session = server.open_session(stale);
    assert!(!shared.fan.lock().unwrap().bound.contains_key(&from));
    assert!(shared.fan.lock().unwrap().pending.is_empty());
    let mut buf = [0u8; 64];
    assert!(session.try_recv_from(&mut buf).unwrap().is_none());
}

#[tokio::test]
async fn a_pending_burst_refuses_past_32_datagrams() {
    let server = CircuitServer::bind().await.unwrap();
    let from = SocketAddr::from(([127, 0, 0, 1], 4603));
    let expect = relogin(26, 260, 26);
    let shared = &server.inner.shared;
    let before = limit_hits(UDP_PENDING_LOGIN_BURST, "refuse");
    assert_eq!(route(shared, from, use_circuit(expect)), Some((from, 1)));
    for sequence in 2..=PENDING_BURST_CAP as u32 {
        assert_eq!(route(shared, from, movement(expect, sequence, &[])), None);
    }
    assert_eq!(route(shared, from, movement(expect, 100, &[])), None);
    assert_eq!(limit_hits(UDP_PENDING_LOGIN_BURST, "refuse"), before + 1);
    let pending = &shared.fan.lock().unwrap().pending;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].packets.len(), PENDING_BURST_CAP);
    assert_eq!(
        parse_packet(pending[0].packets.back().unwrap())
            .unwrap()
            .sequence,
        PENDING_BURST_CAP as u32
    );
}

/// Login datagrams queued before the serve reads. `recv_from` waits until
/// `release`, then both it and `try_recv_from` take from the same queue.
struct HeldBurst {
    released: std::sync::atomic::AtomicBool,
    waiting: std::sync::atomic::AtomicBool,
    packets: Mutex<VecDeque<Vec<u8>>>,
    sent: Mutex<Vec<Vec<u8>>>,
    ready: Notify,
}

impl HeldBurst {
    fn new(packets: Vec<Vec<u8>>) -> Self {
        Self {
            released: std::sync::atomic::AtomicBool::new(false),
            waiting: std::sync::atomic::AtomicBool::new(false),
            packets: Mutex::new(packets.into()),
            sent: Mutex::new(Vec::new()),
            ready: Notify::new(),
        }
    }

    fn release(&self) {
        self.released
            .store(true, std::sync::atomic::Ordering::Release);
        self.ready.notify_one();
    }

    fn overlay_count(&self) -> usize {
        self.sent
            .lock()
            .unwrap()
            .iter()
            .filter(|bytes| {
                parse_packet(bytes)
                    .is_ok_and(|packet| packet.id == ferroan_protocol::msgs::ParcelOverlay::ID)
            })
            .count()
    }
}

impl DatagramIo for HeldBurst {
    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        loop {
            if self.released.load(std::sync::atomic::Ordering::Acquire)
                && let Some(bytes) = self.packets.lock().unwrap().pop_front()
            {
                assert!(bytes.len() <= buf.len());
                buf[..bytes.len()].copy_from_slice(&bytes);
                return Ok((bytes.len(), peer()));
            }
            self.waiting
                .store(true, std::sync::atomic::Ordering::Release);
            self.ready.notified().await;
        }
    }

    fn try_recv_from(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        if !self.released.load(std::sync::atomic::Ordering::Acquire) {
            return Ok(None);
        }
        let Some(bytes) = self.packets.lock().unwrap().pop_front() else {
            return Ok(None);
        };
        assert!(bytes.len() <= buf.len());
        buf[..bytes.len()].copy_from_slice(&bytes);
        Ok(Some((bytes.len(), peer())))
    }

    async fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        assert_eq!(to, peer());
        self.sent.lock().unwrap().push(buf.to_vec());
        Ok(buf.len())
    }
}

fn land_throttle(expect: CircuitExpect, land_bits: f32, sequence: u32) -> Vec<u8> {
    // Resend, Land, Wind, Cloud, Task, Texture, Asset. The side channels sit
    // on their floors so the 0.125 scale does not shrink Land.
    let rates = [8_000.0, land_bits, 400.0, 400.0, 8_000.0, 8_000.0, 8_000.0];
    let mut blob = Vec::with_capacity(28);
    for rate in rates {
        blob.extend(rate.to_le_bytes());
    }
    let mut message = AgentThrottle::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.agent_data.circuit_code = expect.circuit_code;
    message.throttle.throttles = blob;
    wire(&message, sequence, &[])
}

fn overlay_wire_len(len: usize) -> usize {
    let mut message = ferroan_protocol::msgs::ParcelOverlay::default();
    message.parcel_data.sequence_id = 1;
    message.parcel_data.data = vec![0x11; len];
    let payload = encode_payload(&message).unwrap();
    ferroan_protocol::packet::raw_len(&payload.bytes, payload.coding == Coding::Zero)
}

/// The three login datagrams are queued before the serve reads them. The
/// throttle clock has already moved, so a maintain between movement and the
/// throttle would empty the default Land burst. Only the first overlay leaves
/// until Land refills.
#[tokio::test(start_paused = true)]
async fn the_login_burst_applies_land_before_the_first_overlay_pass() {
    let expect = identity(Uuid::from_u128(1));
    let wire_len = overlay_wire_len(24);
    assert!(
        wire_len > 10 && wire_len * 2 <= 91 && wire_len * 3 > 91,
        "overlay datagram is {wire_len} bytes; the slow burst is 10 and the default burst is 91"
    );
    let overlay = (1..=3)
        .map(|sequence| crate::ParcelOverlayChunk {
            sequence_id: sequence,
            data: vec![0x11; 24],
        })
        .collect();
    let arrival = ArrivalConfig {
        overlay,
        ..ArrivalConfig::default()
    };
    let packets = vec![
        use_circuit(expect),
        movement(expect, 2, &[]),
        land_throttle(expect, 8_000.0, 3),
    ];
    let io = Arc::new(HeldBurst::new(packets));
    let serving_io = Arc::clone(&io);
    let serving = tokio::spawn(async move {
        serve_socket(
            serving_io.as_ref(),
            expect,
            captured_config(),
            arrival,
            CircuitTiming::default(),
        )
        .await
    });
    for _ in 0..16 {
        if io.waiting.load(std::sync::atomic::Ordering::Acquire) {
            break;
        }
        tokio::task::yield_now().await;
    }
    assert!(
        io.waiting.load(std::sync::atomic::Ordering::Acquire),
        "the serve did not reach its first read"
    );
    tokio::time::advance(std::time::Duration::from_millis(50)).await;
    io.release();
    let mut first = 0;
    for _ in 0..32 {
        tokio::task::yield_now().await;
        let count = io.overlay_count();
        if count == first {
            continue;
        }
        first = count;
        if count >= 1 {
            // One more quiet poll, so a second chunk in the same pass is visible.
            tokio::task::yield_now().await;
            first = io.overlay_count();
            break;
        }
    }
    assert_eq!(first, 1, "the first pass let {} overlay chunks out", first);
    tokio::time::advance(std::time::Duration::from_millis(500)).await;
    let mut later = first;
    for _ in 0..32 {
        tokio::task::yield_now().await;
        later = io.overlay_count();
    }
    assert_eq!(
        later, 2,
        "Land should release the next chunk and hold the last"
    );
    serving.abort();
}

/// `try_recv_from` never goes empty. Without a drain cap the serve never
/// returns to the stop check.
struct FloodIo {
    opened: Mutex<Option<Vec<u8>>>,
    flood: Vec<u8>,
    sent: Mutex<Vec<Vec<u8>>>,
}

impl DatagramIo for FloodIo {
    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let bytes = self
            .opened
            .lock()
            .unwrap()
            .take()
            .unwrap_or_else(|| self.flood.clone());
        assert!(bytes.len() <= buf.len());
        buf[..bytes.len()].copy_from_slice(&bytes);
        Ok((bytes.len(), peer()))
    }

    fn try_recv_from(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        assert!(self.flood.len() <= buf.len());
        buf[..self.flood.len()].copy_from_slice(&self.flood);
        Ok(Some((self.flood.len(), peer())))
    }

    async fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        assert_eq!(to, peer());
        self.sent.lock().unwrap().push(buf.to_vec());
        tokio::task::yield_now().await;
        Ok(buf.len())
    }
}

#[tokio::test]
async fn a_full_inbox_does_not_starve_a_stop() {
    let expect = identity(Uuid::from_u128(1));
    let mut ping = ferroan_protocol::msgs::StartPingCheck::default();
    ping.ping_id.ping_id = 3;
    let io = Arc::new(FloodIo {
        opened: Mutex::new(Some(use_circuit(expect))),
        flood: wire(&ping, 4, &[]),
        sent: Mutex::new(Vec::new()),
    });
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel();
    let serving_io = Arc::clone(&io);
    let serving = tokio::spawn(async move {
        serve_socket_reporting(
            serving_io.as_ref(),
            expect,
            captured_config(),
            ArrivalConfig::default(),
            CircuitTiming::default(),
            None,
            SceneThrottle::stock(),
            ServeExtra {
                root_arrival: None,
                connected: None,
                pending: None,
                stop: Some(stop_rx),
                chat: None,
                login_scene: None,
                names: None,
                throttles: None,
                seated: None,
            },
        )
        .await
    });
    for _ in 0..1_000 {
        let seen = io.sent.lock().unwrap().iter().any(|bytes| {
            parse_packet(bytes)
                .is_ok_and(|packet| packet.id == ferroan_protocol::msgs::RegionHandshake::ID)
        });
        if seen {
            break;
        }
        tokio::task::yield_now().await;
    }
    stop_tx.send(CircuitStop::Shutdown).unwrap();
    let finished = tokio::time::timeout(std::time::Duration::from_secs(5), serving)
        .await
        .expect("a full inbox held the serve past the stop");
    assert!(matches!(finished.unwrap(), Err(CircuitError::Closed)));
}

#[tokio::test]
async fn an_agent_update_and_always_run_are_forwarded() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let mut message = ferroan_protocol::msgs::AgentUpdate::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.agent_data.body_rotation = glam::Quat::from_xyzw(0.0, 0.0, 0.0, 1.0);
    message.agent_data.head_rotation = glam::Quat::from_xyzw(0.0, 0.0, 0.0, 1.0);
    message.agent_data.control_flags = 1;
    message.agent_data.far = 64.0;
    message.agent_data.flags = 0x80;
    let bytes = wire(&message, 4, &[]);
    let io = FakeIo::default();
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let mut run = ferroan_protocol::msgs::SetAlwaysRun::default();
    run.agent_data.agent_id = expect.agent_id;
    run.agent_data.session_id = expect.session_id;
    run.agent_data.always_run = true;
    let bytes = wire(&run, 5, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(seen.len(), 2);
    match &seen[0] {
        SceneCall::AgentUpdate(update) => {
            assert_eq!(update.sequence, 4);
            assert!(!update.child && !update.in_transit);
            assert_eq!(update.control_flags, 1);
            assert_eq!(update.far, 64.0);
            assert_eq!(update.flags, 0x80);
            assert_eq!(update.body_rotation, [0.0, 0.0, 0.0, 1.0]);
            assert!(update.received <= std::time::Instant::now());
        }
        other => panic!("expected an agent update, got {other:?}"),
    }
    assert!(matches!(seen[1], SceneCall::AlwaysRun(true)));
}

/// `HandleAgentAnimation`: every block's id and `StartAnim`, in packet
/// order, as one post; a nil id goes too, as C# invokes it. The ids must be
/// the circuit's (`NeedValidateIDs`).
#[tokio::test]
async fn an_agent_animation_is_forwarded_block_by_block() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let mut message = ferroan_protocol::msgs::AgentAnimation::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    for (id, start) in [(7u128, true), (0, true), (8, false)] {
        message
            .animation_list
            .push(ferroan_protocol::msgs::agent_animation::AnimationList {
                anim_id: Uuid::from_u128(id),
                start_anim: start,
            });
    }
    let bytes = wire(&message, 4, &[]);
    let packet = parse_packet(&bytes).unwrap();
    assert!(valid_packet_ids(&packet, &expect));
    let io = FakeIo::default();
    state
        .handle(&io, peer(), &expect, &packet, bytes.len())
        .await
        .unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    match seen.as_slice() {
        [SceneCall::AgentAnimation(changes)] => assert_eq!(
            changes.as_slice(),
            [
                (Uuid::from_u128(7), true),
                (Uuid::nil(), true),
                (Uuid::from_u128(8), false)
            ]
        ),
        other => panic!("expected one animation post, got {other:?}"),
    }
    let mut forged = message.clone();
    forged.agent_data.session_id = Uuid::from_u128(99);
    let bytes = wire(&forged, 5, &[]);
    assert!(!valid_packet_ids(&parse_packet(&bytes).unwrap(), &expect));
}

/// `HandleObjectLink`, `HandleObjectDelink` and `HandleObjectDuplicate` pass
/// their blocks to the scene as they came: the link takes its first block as
/// the parent and the rest as the children, and a one-block packet posts
/// nothing; the delink passes every id, an empty list included; the duplicate
/// carries the group, the offset, the flags and every id. A mismatched session
/// drops at `NeedValidateIDs` before the handler runs.
#[tokio::test]
async fn the_link_packets_forward_to_the_scene_with_their_blocks() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();

    // A mismatched session drops at the generic check.
    let mut foreign = ferroan_protocol::msgs::ObjectLink::default();
    foreign.agent_data.agent_id = expect.agent_id;
    foreign.agent_data.session_id = Uuid::from_u128(99);
    foreign
        .object_data
        .push(ferroan_protocol::msgs::object_link::ObjectData { object_local_id: 5 });
    foreign
        .object_data
        .push(ferroan_protocol::msgs::object_link::ObjectData { object_local_id: 6 });
    let bytes = wire(&foreign, 1, &[]);
    assert!(!valid_packet_ids(&parse_packet(&bytes).unwrap(), &expect));

    // One block is not a link: nothing posts.
    let mut solo = ferroan_protocol::msgs::ObjectLink::default();
    solo.agent_data.agent_id = expect.agent_id;
    solo.agent_data.session_id = expect.session_id;
    solo.object_data
        .push(ferroan_protocol::msgs::object_link::ObjectData { object_local_id: 5 });
    let bytes = wire(&solo, 2, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert!(
        seen.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_empty()
    );

    // The link: the parent first, the children after.
    let mut link = ferroan_protocol::msgs::ObjectLink::default();
    link.agent_data.agent_id = expect.agent_id;
    link.agent_data.session_id = expect.session_id;
    for id in [5u32, 6, 7] {
        link.object_data
            .push(ferroan_protocol::msgs::object_link::ObjectData {
                object_local_id: id,
            });
    }
    let bytes = wire(&link, 3, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();

    // An empty delink still posts the empty list.
    let mut empty = ferroan_protocol::msgs::ObjectDelink::default();
    empty.agent_data.agent_id = expect.agent_id;
    empty.agent_data.session_id = expect.session_id;
    let bytes = wire(&empty, 4, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();

    // The delink: every id in packet order.
    let mut delink = ferroan_protocol::msgs::ObjectDelink::default();
    delink.agent_data.agent_id = expect.agent_id;
    delink.agent_data.session_id = expect.session_id;
    for id in [8u32, 9] {
        delink
            .object_data
            .push(ferroan_protocol::msgs::object_delink::ObjectData {
                object_local_id: id,
            });
    }
    let bytes = wire(&delink, 5, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();

    // The duplicate: the group, the offset, the flags and every id.
    let mut duplicate = ferroan_protocol::msgs::ObjectDuplicate::default();
    duplicate.agent_data.agent_id = expect.agent_id;
    duplicate.agent_data.session_id = expect.session_id;
    duplicate.agent_data.group_id = Uuid::from_u128(0x610);
    duplicate.shared_data.offset = glam::Vec3::new(1.5, -2.5, 3.0);
    duplicate.shared_data.duplicate_flags = 2;
    for id in [10u32, 11] {
        duplicate
            .object_data
            .push(ferroan_protocol::msgs::object_duplicate::ObjectData {
                object_local_id: id,
            });
    }
    let bytes = wire(&duplicate, 6, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();

    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(seen.len(), 4, "the solo link posts nothing: {seen:?}");
    match &seen[0] {
        SceneCall::ObjectLink { parent, children } => {
            assert_eq!(*parent, 5);
            assert_eq!(children.as_slice(), [6, 7]);
        }
        other => panic!("expected a link post, got {other:?}"),
    }
    match &seen[1] {
        SceneCall::ObjectDelink(ids) => assert!(ids.is_empty(), "{ids:?}"),
        other => panic!("expected the empty delink post, got {other:?}"),
    }
    match &seen[2] {
        SceneCall::ObjectDelink(ids) => assert_eq!(ids.as_slice(), [8, 9]),
        other => panic!("expected a delink post, got {other:?}"),
    }
    match &seen[3] {
        SceneCall::ObjectDuplicate {
            group_id,
            offset,
            flags,
            local_ids,
        } => {
            assert_eq!(*group_id, Uuid::from_u128(0x610));
            assert_eq!(*offset, [1.5, -2.5, 3.0]);
            assert_eq!(*flags, 2);
            assert_eq!(local_ids.as_slice(), [10, 11]);
        }
        other => panic!("expected a duplicate post, got {other:?}"),
    }
}

fn animation_blocks(expect: &CircuitExpect, sequence: u32, blocks: &[(u128, bool)]) -> Vec<u8> {
    let mut message = ferroan_protocol::msgs::AgentAnimation::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    for &(id, start) in blocks {
        message
            .animation_list
            .push(ferroan_protocol::msgs::agent_animation::AnimationList {
                anim_id: Uuid::from_u128(id),
                start_anim: start,
            });
    }
    wire(&message, sequence, &[])
}

fn posted_animations(seen: &[SceneCall]) -> Vec<(u128, bool)> {
    let mut posted = Vec::new();
    for call in seen {
        match call {
            SceneCall::AgentAnimation(changes) => {
                posted.extend(changes.iter().map(|(id, start)| (id.as_u128(), *start)));
            }
            other => panic!("expected an animation post, got {other:?}"),
        }
    }
    posted
}

/// A full `region.scene-inbound` keeps every start and stop, oldest first,
/// and a later maintenance pass posts them in that order. One free slot
/// takes only the oldest.
#[tokio::test]
async fn a_full_inbound_queue_keeps_a_start_and_a_stop_in_order() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let room = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (slots, store) = (Arc::clone(&room), Arc::clone(&seen));
    state.login_scene = Some(Arc::new(move |_agent, call| {
        if slots.load(Ordering::Relaxed) == 0 {
            return Err(SceneRefused).into();
        }
        slots.fetch_sub(1, Ordering::Relaxed);
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();
    let packets = [
        (4, &[(7u128, true)][..]),
        (5, &[(7, false)][..]),
        (6, &[(8, true)][..]),
    ];
    for (sequence, blocks) in packets {
        let bytes = animation_blocks(&expect, sequence, blocks);
        state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&bytes).unwrap(),
                bytes.len(),
            )
            .await
            .unwrap();
    }
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(state.pending_animations.len(), 3);
    state.maintain(&io).await.unwrap();
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(state.pending_animations.len(), 3);
    room.store(1, Ordering::Relaxed);
    state.maintain(&io).await.unwrap();
    assert_eq!(posted_animations(&seen.lock().unwrap()), vec![(7, true)]);
    assert_eq!(state.pending_animations.len(), 2);
    room.store(2, Ordering::Relaxed);
    state.maintain(&io).await.unwrap();
    assert_eq!(
        posted_animations(&seen.lock().unwrap()),
        vec![(7, true), (7, false), (8, true)]
    );
    assert!(state.pending_animations.is_empty());
}

/// The 65th refused post reports `region.inbound-retry` and is dropped.
/// The first 64 stay in order and are posted once the frame takes them.
#[tokio::test]
async fn a_full_inbound_retry_queue_reports_and_keeps_the_first_posts() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let closed = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (refuse, store) = (Arc::clone(&closed), Arc::clone(&seen));
    state.login_scene = Some(Arc::new(move |_agent, call| {
        if refuse.load(Ordering::Relaxed) {
            return Err(SceneRefused).into();
        }
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let before = limit_hits(REGION_INBOUND_RETRY, "refuse");
    let io = FakeIo::default();
    for n in 1..=INBOUND_RETRY_CAP as u32 + 1 {
        // This test owns the process-wide refusal counter for this limit.
        if n == INBOUND_RETRY_CAP as u32 + 1 {
            assert_eq!(state.pending_animations.len(), INBOUND_RETRY_CAP);
            assert_eq!(limit_hits(REGION_INBOUND_RETRY, "refuse"), before);
        }
        let bytes = animation_blocks(&expect, 3 + n, &[(u128::from(n), true)]);
        state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&bytes).unwrap(),
                bytes.len(),
            )
            .await
            .unwrap();
    }
    assert_eq!(state.pending_animations.len(), INBOUND_RETRY_CAP);
    assert_eq!(limit_hits(REGION_INBOUND_RETRY, "refuse"), before + 1);
    let queued: Vec<u128> = state
        .pending_animations
        .iter()
        .map(|(_, changes)| changes[0].0.as_u128())
        .collect();
    assert_eq!(queued, (1..=INBOUND_RETRY_CAP as u128).collect::<Vec<_>>());
    closed.store(false, Ordering::Relaxed);
    state.maintain(&io).await.unwrap();
    assert!(state.pending_animations.is_empty());
    assert_eq!(limit_hits(REGION_INBOUND_RETRY, "refuse"), before + 1);
    assert_eq!(
        posted_animations(&seen.lock().unwrap()),
        (1..=INBOUND_RETRY_CAP as u128)
            .map(|id| (id, true))
            .collect::<Vec<_>>()
    );
}

/// `HandleRequestMultipleObjects` forwards each `ID` and ignores
/// `CacheMissType`. Deleting the forward leaves this scene call empty.
#[tokio::test]
async fn a_request_multiple_objects_forwards_the_ids() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let mut message = ferroan_protocol::msgs::RequestMultipleObjects::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.object_data = vec![
        ferroan_protocol::msgs::request_multiple_objects::ObjectData {
            cache_miss_type: 1,
            id: 9,
        },
        ferroan_protocol::msgs::request_multiple_objects::ObjectData {
            cache_miss_type: 0,
            id: 4,
        },
    ];
    let bytes = wire(&message, 4, &[]);
    let io = FakeIo::default();
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    match seen.as_slice() {
        [SceneCall::Objects(ids)] => assert_eq!(ids.as_slice(), &[9, 4]),
        other => panic!("expected the object request, got {other:?}"),
    }
}

#[tokio::test]
async fn object_add_checks_the_session_and_a_rename_does_not() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();
    let mut add = ferroan_protocol::msgs::ObjectAdd::default();
    add.agent_data.agent_id = expect.agent_id;
    add.agent_data.session_id = Uuid::nil();
    let bytes = wire(&add, 4, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert!(
        seen.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_empty()
    );

    add.agent_data.session_id = expect.session_id;
    let bytes = wire(&add, 5, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    // ObjectNamePacket.NeedValidateIDs is true. LLUDPServer drops a mismatch
    // before HandleObjectName, which itself does not read AgentData.
    let mut name = ferroan_protocol::msgs::ObjectName::default();
    name.agent_data.agent_id = Uuid::nil();
    name.agent_data.session_id = Uuid::nil();
    name.object_data
        .push(ferroan_protocol::msgs::object_name::ObjectData {
            local_id: 4,
            name: b"Box".to_vec(),
        });
    let bytes = wire(&name, 6, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert_eq!(
        seen.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .len(),
        1
    );

    name.agent_data.agent_id = expect.agent_id;
    name.agent_data.session_id = expect.session_id;
    let bytes = wire(&name, 7, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    assert!(matches!(seen[0], SceneCall::ObjectAdd(_)));
    assert!(matches!(seen[1], SceneCall::ObjectName(_)));
}

/// `ObjectSaleInfo` posts every block in packet order, and a packet whose
/// AgentData does not name this circuit is dropped: the pin's
/// `NeedValidateIDs` check (`LLUDPServer.cs` 1327–1331) runs on the packet's
/// ids before the handler, and `HandleObjectSaleInfo`
/// (`LLClientView.cs` 11443–11457) then reads the client's own agent and
/// session, never the packet's.
#[tokio::test]
async fn object_sale_info_posts_every_block_and_drops_a_mismatch() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();

    let mut sale = ferroan_protocol::msgs::ObjectSaleInfo::default();
    sale.agent_data.agent_id = expect.agent_id;
    sale.agent_data.session_id = Uuid::nil();
    sale.object_data
        .push(ferroan_protocol::msgs::object_sale_info::ObjectData {
            local_id: 7,
            sale_type: 1,
            sale_price: 100,
        });
    let bytes = wire(&sale, 4, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert!(
        seen.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_empty(),
        "a mismatched session must not reach the scene"
    );

    sale.agent_data.session_id = expect.session_id;
    sale.object_data
        .push(ferroan_protocol::msgs::object_sale_info::ObjectData {
            local_id: 9,
            sale_type: 2,
            sale_price: -5,
        });
    let bytes = wire(&sale, 5, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    match seen.as_slice() {
        [SceneCall::ObjectSaleInfo(blocks)] => {
            assert_eq!(blocks.as_slice(), &[(7, 1, 100), (9, 2, -5)]);
        }
        other => panic!("expected the sale info, got {other:?}"),
    }
}

/// The pin library's own datagram for `ObjectSaleInfo`:
/// `fixtures/oracle/packet/ObjectSaleInfo.bin`, generated from the
/// libopenmetaverse revision REFERENCES.md names as the OpenMetaverse build
/// Tranquillity ships (NuGet `UtopiaSkye.OpenMetaverse` 1.2.9). Its AgentData
/// and its one block carry the generator's fill values — agent and session
/// `00112233-…-eeff`, local id and price `0x04030201`, sale type `42` — so
/// the circuit must post exactly those blocks and no others. A field mapped
/// to the wrong slot cannot pass: the three values differ.
#[tokio::test]
async fn the_pinned_object_sale_info_datagram_posts_its_blocks() {
    let fill = Uuid::from_bytes([
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ]);
    let expect = CircuitExpect {
        agent_id: fill,
        session_id: fill,
        circuit_code: 1,
        region_id: captured_config().region_id,
    };
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/oracle/packet/ObjectSaleInfo.bin");
    let bytes = std::fs::read(path).expect("the packet oracle fixture");
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    match seen.as_slice() {
        [SceneCall::ObjectSaleInfo(blocks)] => {
            // The fixture fills LocalID and SalePrice with the bytes
            // 04 03 02 01. The wire is little-endian, so the production
            // decoder reads 0x01020304; the protocol crate's rebuild test
            // holds the same bytes.
            let local = u32::from_le_bytes([0x04, 0x03, 0x02, 0x01]);
            assert_eq!(blocks.as_slice(), &[(local, 42, local as i32)]);
        }
        other => panic!("expected the sale info, got {other:?}"),
    }
}

/// `ObjectBuy` posts every block in packet order with the packet's own
/// category, and a packet whose AgentData does not name this circuit is
/// dropped: the pin's `NeedValidateIDs` check (`LLUDPServer.cs` 1327–1331)
/// runs on the packet's ids before the handler, and `HandleObjectBuy`
/// (`LLClientView.cs` 11460–11477) then hands the packet's AgentData to the
/// money module, which reads the category alone and posts it.
#[tokio::test]
async fn object_buy_posts_every_block_and_drops_a_mismatch() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();

    let mut buy = ferroan_protocol::msgs::ObjectBuy::default();
    buy.agent_data.agent_id = expect.agent_id;
    buy.agent_data.session_id = Uuid::nil();
    buy.agent_data.group_id = Uuid::from_u128(4);
    buy.agent_data.category_id = Uuid::from_u128(3);
    buy.object_data
        .push(ferroan_protocol::msgs::object_buy::ObjectData {
            object_local_id: 7,
            sale_type: 1,
            sale_price: 100,
        });
    let bytes = wire(&buy, 4, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert!(
        seen.lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_empty(),
        "a mismatched session must not reach the scene"
    );

    buy.agent_data.session_id = expect.session_id;
    buy.object_data
        .push(ferroan_protocol::msgs::object_buy::ObjectData {
            object_local_id: 9,
            sale_type: 2,
            sale_price: -5,
        });
    let bytes = wire(&buy, 5, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    match seen.as_slice() {
        [SceneCall::ObjectBuy { category, blocks }] => {
            // Every slot carries a distinct uuid and every block a distinct
            // triple, so a field mapped to the wrong slot cannot pass.
            assert_eq!(*category, Uuid::from_u128(3));
            assert_eq!(blocks.as_slice(), &[(7, 1, 100), (9, 2, -5)]);
        }
        other => panic!("expected the object buy, got {other:?}"),
    }
}

/// The pin library's own datagram for `ObjectBuy`:
/// `fixtures/oracle/packet/ObjectBuy.bin`, generated from the
/// libopenmetaverse revision REFERENCES.md names as the OpenMetaverse build
/// Tranquillity ships (NuGet `UtopiaSkye.OpenMetaverse` 1.2.9), the packet
/// oracle family PROTOCOL.md documents. Its four AgentData uuids and its one
/// block carry the generator's fill values — agent, session, group and
/// category `00112233-…-eeff`, the block's object local id and price the
/// bytes `04 03 02 01`, its sale type `42` — so the circuit must post that
/// category and exactly those blocks. The uniform fill cannot tell the
/// category apart from the other three id slots;
/// `object_buy_posts_every_block_and_drops_a_mismatch` gives every slot a
/// distinct uuid and pins the mapping beside it.
#[tokio::test]
async fn the_pinned_object_buy_datagram_posts_its_blocks() {
    let fill = Uuid::from_bytes([
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ]);
    let expect = CircuitExpect {
        agent_id: fill,
        session_id: fill,
        circuit_code: 1,
        region_id: captured_config().region_id,
    };
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let store = Arc::clone(&seen);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/oracle/packet/ObjectBuy.bin");
    let bytes = std::fs::read(path).expect("the packet oracle fixture");
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    match seen.as_slice() {
        [SceneCall::ObjectBuy { category, blocks }] => {
            // The fixture fills the block's ObjectLocalID and SalePrice with
            // the bytes 04 03 02 01. The wire is little-endian, so the
            // production decoder reads 0x01020304; the protocol crate's
            // re-encode check holds the same bytes.
            let local = u32::from_le_bytes([0x04, 0x03, 0x02, 0x01]);
            assert_eq!(*category, fill);
            assert_eq!(blocks.as_slice(), &[(local, 42, local as i32)]);
        }
        other => panic!("expected the object buy, got {other:?}"),
    }
}

#[tokio::test]
async fn a_local_teleport_without_a_scene_cannot_be_processed() {
    let region = crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0]);
    let (mut state, expect, io) = seated_teleport(region);
    let request = teleport_request(expect, 0, [40.0, 200.0, 30.0], 2);
    handle_packet(&mut state, &io, &expect, &request).await;
    state.maintain(&io).await.unwrap();
    assert_eq!(
        message_ids(&io),
        vec![ferroan_protocol::msgs::TeleportFailed::ID]
    );
}

#[tokio::test]
async fn the_scene_flags_go_on_the_local_teleport_packets() {
    let region = crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0]);
    let (mut state, expect, io) = seated_teleport(region);
    state.login_scene = Some(Arc::new(|_agent, call| match call {
        SceneCall::Teleport(request) => {
            assert_eq!(request.flags, crate::teleport::VIA_LOCATION);
            Ok(SceneReply::Moved(SceneMove {
                position: [41.0, 201.0, 31.0],
                look_at: [1.0, 0.0, 0.0],
                flags: request.flags | crate::teleport::IS_FLYING,
            }))
            .into()
        }
        _ => Err(crate::circuit::SceneRefused).into(),
    }));
    let request = teleport_request(expect, 0, [40.0, 200.0, 30.0], 2);
    handle_packet(&mut state, &io, &expect, &request).await;
    state.maintain(&io).await.unwrap();
    let sent = io.sent.lock().unwrap();
    let flags: Vec<u32> = sent
        .iter()
        .filter_map(|bytes| {
            let packet = parse_packet(bytes).unwrap();
            if packet.id == ferroan_protocol::msgs::TeleportStart::ID {
                Some(
                    packet
                        .decode::<ferroan_protocol::msgs::TeleportStart>()
                        .unwrap()
                        .info
                        .teleport_flags,
                )
            } else if packet.id == ferroan_protocol::msgs::TeleportLocal::ID {
                let local = packet
                    .decode::<ferroan_protocol::msgs::TeleportLocal>()
                    .unwrap();
                assert_eq!(local.info.position.to_array(), [41.0, 201.0, 31.0]);
                Some(local.info.teleport_flags)
            } else {
                None
            }
        })
        .collect();
    let expected = crate::teleport::VIA_LOCATION | crate::teleport::IS_FLYING;
    assert_eq!(flags, vec![expected, expected]);
}

#[tokio::test]
async fn a_refused_always_run_is_kept_and_sent_again_before_the_next_update() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let full = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (store, refuse) = (Arc::clone(&seen), Arc::clone(&full));
    state.login_scene = Some(Arc::new(move |_agent, call| {
        if refuse.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(crate::circuit::SceneRefused).into();
        }
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();
    for (always_run, sequence) in [(true, 4), (false, 5), (true, 6)] {
        let mut run = ferroan_protocol::msgs::SetAlwaysRun::default();
        run.agent_data.agent_id = expect.agent_id;
        run.agent_data.session_id = expect.session_id;
        run.agent_data.always_run = always_run;
        let bytes = wire(&run, sequence, &[]);
        state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&bytes).unwrap(),
                bytes.len(),
            )
            .await
            .unwrap();
    }
    // Only the latest refused value waits.
    assert_eq!(state.always_run, Some((expect.agent_id, true)));
    full.store(false, std::sync::atomic::Ordering::Relaxed);
    let mut message = ferroan_protocol::msgs::AgentUpdate::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    let bytes = wire(&message, 7, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert_eq!(state.always_run, None);
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(seen.len(), 2);
    assert!(matches!(seen[0], SceneCall::AlwaysRun(true)));
    assert!(matches!(seen[1], SceneCall::AgentUpdate(_)));
}

#[tokio::test]
async fn an_update_waits_while_the_always_run_before_it_is_refused() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let refuse_run = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (store, refuse) = (Arc::clone(&seen), Arc::clone(&refuse_run));
    state.login_scene = Some(Arc::new(move |_agent, call| {
        if matches!(call, SceneCall::AlwaysRun(_))
            && refuse.load(std::sync::atomic::Ordering::Relaxed)
        {
            return Err(crate::circuit::SceneRefused).into();
        }
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let io = FakeIo::default();
    let mut run = ferroan_protocol::msgs::SetAlwaysRun::default();
    run.agent_data.agent_id = expect.agent_id;
    run.agent_data.session_id = expect.session_id;
    run.agent_data.always_run = true;
    let bytes = wire(&run, 4, &[]);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    for sequence in [5, 6] {
        let mut message = ferroan_protocol::msgs::AgentUpdate::default();
        message.agent_data.agent_id = expect.agent_id;
        message.agent_data.session_id = expect.session_id;
        let bytes = wire(&message, sequence, &[]);
        state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&bytes).unwrap(),
                bytes.len(),
            )
            .await
            .unwrap();
    }
    // The frame would take the update, but not ahead of the always-run.
    assert!(seen.lock().unwrap().is_empty());
    assert_eq!(
        state.pending_update.map(|(_, update)| update.sequence),
        Some(6)
    );
    refuse_run.store(false, std::sync::atomic::Ordering::Relaxed);
    state.maintain(&io).await.unwrap();
    assert!(state.always_run.is_none() && state.pending_update.is_none());
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(matches!(seen[0], SceneCall::AlwaysRun(true)));
    assert!(matches!(&seen[1], SceneCall::AgentUpdate(update) if update.sequence == 6));
}

#[tokio::test]
async fn a_refused_update_is_held_and_posted_by_maintenance() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        assert!(matches!(call, SceneCall::AgentUpdate(_)));
        if counted.fetch_add(1, Ordering::Relaxed) == 0 {
            Err(crate::circuit::SceneRefused).into()
        } else {
            Ok(SceneReply::Applied).into()
        }
    }));
    let mut message = ferroan_protocol::msgs::AgentUpdate::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    let bytes = wire(&message, 4, &[]);
    let io = FakeIo::default();
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert!(state.pending_update.is_some());
    state.maintain(&io).await.unwrap();
    assert!(state.pending_update.is_none());
    assert_eq!(calls.load(Ordering::Relaxed), 2);
}

#[tokio::test]
async fn a_refused_always_run_is_sent_again_by_maintenance() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        assert!(matches!(call, SceneCall::AlwaysRun(true)));
        // The first post is refused, the second is taken.
        if counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
            Err(crate::circuit::SceneRefused).into()
        } else {
            Ok(SceneReply::Applied).into()
        }
    }));
    let mut run = ferroan_protocol::msgs::SetAlwaysRun::default();
    run.agent_data.agent_id = expect.agent_id;
    run.agent_data.session_id = expect.session_id;
    run.agent_data.always_run = true;
    let bytes = wire(&run, 4, &[]);
    let io = FakeIo::default();
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert!(state.always_run.is_some());
    state.maintain(&io).await.unwrap();
    assert!(state.always_run.is_none());
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 2);
}

#[tokio::test]
async fn chat_on_another_channel_does_not_ask_the_scene() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let chat = RegionChat::new();
    state.chat = Some(chat.seat(expect.agent_id, "Test User".into()));
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    state.login_scene = Some(Arc::new(move |_agent, _call| {
        counted.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(SceneReply::Places(HashMap::new())).into()
    }));
    let io = FakeIo::default();
    for (channel, sequence, expected_calls) in [(5, 4, 0), (0, 5, 1), (i32::MAX, 6, 2)] {
        let mut message = ChatFromViewer::default();
        message.agent_data.agent_id = expect.agent_id;
        message.agent_data.session_id = expect.session_id;
        message.chat_data.channel = channel;
        message.chat_data.type_ = 1;
        message.chat_data.message = ferroan_protocol::str_field("hello");
        let bytes = wire(&message, sequence, &[]);
        state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&bytes).unwrap(),
                bytes.len(),
            )
            .await
            .unwrap();
        assert_eq!(
            calls.load(std::sync::atomic::Ordering::Relaxed),
            expected_calls
        );
    }
}

#[tokio::test]
async fn a_viewer_connecting_during_the_pose_lookup_does_not_hear_the_line() {
    let expect = identity(Uuid::from_u128(1));
    let late_id = Uuid::from_u128(2);
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let chat = RegionChat::new();
    state.chat = Some(chat.seat(expect.agent_id, "Test User".into()));
    let late = Arc::new(Mutex::new(None));
    let (hub, slot) = (chat.clone(), Arc::clone(&late));
    state.login_scene = Some(Arc::new(move |_agent, _call| {
        *slot.lock().unwrap() = Some(hub.seat(late_id, "Chat Bot".into()));
        Ok(SceneReply::Places(HashMap::from([
            (expect.agent_id, [0.0; 3]),
            (late_id, [0.0; 3]),
        ])))
        .into()
    }));
    let mut message = ChatFromViewer::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.chat_data.type_ = 1;
    message.chat_data.message = ferroan_protocol::str_field("before connect");
    let bytes = wire(&message, 4, &[]);
    state
        .handle(
            &FakeIo::default(),
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    let mut seat = late.lock().unwrap().take().unwrap();
    assert!(matches!(
        seat.rx.try_recv(),
        Err(tokio::sync::mpsc::error::TryRecvError::Empty)
    ));
}

fn logout(expect: CircuitExpect, acks: &[u32]) -> Vec<u8> {
    let mut message = LogoutRequest::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    wire(&message, 2, acks)
}

#[tokio::test]
async fn initial_ack_and_configured_handshake_match_csharp_datagrams() {
    let io = FakeIo::default();
    let config = captured_config();
    let expect = identity(config.estate_owner);
    let mut state = State::new(config, ArrivalConfig::default());
    let request = use_circuit(expect);
    assert!(
        !state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&request).unwrap(),
                request.len()
            )
            .await
            .unwrap()
    );
    let sent = io.sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0], IMMEDIATE_ACK);
    assert_eq!(sent[1], HANDSHAKE);
    assert_eq!(state.sequence.peek(), 2);
    assert!(state.unacked.contains(1));
}

#[tokio::test]
async fn queued_ack_matches_csharp_bytes_and_consumes_a_sequence() {
    let (state, io) = drive_captured_inbound(false).await;
    let sent = io.sent.lock().unwrap();
    let actual = sent.last().unwrap();
    captured_wire_except_scene_sequence(actual, ESTABLISHED_ACK);
    assert_eq!(parse_packet(actual).unwrap().sequence, 3);
    assert_eq!(state.sequence.peek(), 4);
    assert!(state.pending_acks.is_empty());
    assert!(state.unacked.is_empty());
}

fn captured_wire_except_scene_sequence(actual: &[u8], captured: &[u8]) {
    // C# emits terrain/appearance/world packets that this login-only region
    // does not yet produce. Compare every captured wire byte except the four
    // outbound sequence bytes, whose allocation is asserted from driven flow.
    assert_eq!(actual.len(), captured.len());
    assert_eq!(actual[..1], captured[..1]);
    assert_eq!(actual[5..], captured[5..]);
}

fn captured_circuit() -> Vec<ferroan_capture::Record> {
    ferroan_capture::read_capture(include_bytes!("../../../fixtures/circuit/sequence.cap")).unwrap()
}

async fn drive_captured_inbound(through_logout: bool) -> (State, FakeIo) {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    let io = FakeIo::default();
    for record in captured_circuit() {
        let packet = parse_packet(&record.bytes).unwrap();
        if record.kind == ferroan_capture::Kind::UdpIn {
            if state
                .handle(&io, peer(), &expect, &packet, record.bytes.len())
                .await
                .unwrap()
            {
                assert!(through_logout);
                return (state, io);
            }
        } else if packet.id == PacketAck::ID && packet.sequence != 0 {
            // C# flushes this batch at the recorded point in the exchange.
            // Every queued ID must come from the captured incoming packets.
            state.flush_acks(&io, peer()).await.unwrap();
            if !through_logout {
                return (state, io);
            }
        }
    }
    panic!("capture lacks the requested established ACK/logout boundary");
}

#[tokio::test]
async fn logout_send_path_matches_csharp_bytes_and_finishes_without_ack() {
    let expect = identity(Uuid::from_u128(1));
    let (state, io) = drive_captured_inbound(true).await;
    {
        let sent = io.sent.lock().unwrap();
        let actual = sent.last().unwrap();
        captured_wire_except_scene_sequence(actual, LOGOUT);
        assert_eq!(parse_packet(actual).unwrap().sequence, 4);
        assert_eq!(state.sequence.peek(), 5);
        assert!(state.unacked.contains(4));
        assert!(sent.iter().all(|bytes| {
            let id = parse_packet(bytes).unwrap().id;
            id != ferroan_protocol::msgs::KickUser::ID
                && id != ferroan_protocol::msgs::DisableSimulator::ID
        }));
    }

    // With no incoming ACK at all, the real serving loop must still complete.
    let io = FakeIo::default();
    for record in captured_circuit()
        .into_iter()
        .filter(|record| record.kind == ferroan_capture::Kind::UdpIn)
    {
        let logout = parse_packet(&record.bytes).unwrap().id == LogoutRequest::ID;
        io.incoming.lock().unwrap().push_back(Ok(record.bytes));
        if logout {
            break;
        }
    }
    tokio::time::timeout(
        Duration::from_secs(1),
        serve_socket(
            &io,
            expect,
            captured_config(),
            ArrivalConfig::default(),
            crate::CircuitTiming::default(),
        ),
    )
    .await
    .expect("logout must not wait for an ACK")
    .unwrap();
    assert!(io.incoming.lock().unwrap().is_empty());
    let sent = io.sent.lock().unwrap();
    assert!(
        sent.iter()
            .any(|bytes| parse_packet(bytes).unwrap().id == LogoutReply::ID)
    );
    assert!(sent.iter().all(|bytes| {
        let id = parse_packet(bytes).unwrap().id;
        id != ferroan_protocol::msgs::KickUser::ID
            && id != ferroan_protocol::msgs::DisableSimulator::ID
    }));
}

#[test]
fn captured_disable_simulator_is_the_csharp_constructor_datagram() {
    let packet = parse_packet(include_bytes!(
        "../../../fixtures/circuit/disable-simulator.bin"
    ))
    .unwrap();
    assert_eq!(packet.id, ferroan_protocol::msgs::DisableSimulator::ID);
    assert_eq!(packet.flags, ferroan_protocol::PacketFlags::RELIABLE);
    assert_eq!(packet.sequence, 0);
    assert!(packet.body.is_empty());
}

#[test]
fn captured_kick_is_a_shutdown_notice_not_the_ordinary_logout_tail() {
    let kick = parse_packet(include_bytes!(
        "../../../fixtures/circuit/shutdown-kick-8583218.bin"
    ))
    .unwrap()
    .decode::<ferroan_protocol::msgs::KickUser>()
    .unwrap();
    assert_eq!(kick.user_info.reason, b"The simulator is going down.\0");
    // Scene.Close emits this exact notice during simulator shutdown. Ordinary
    // Scene.CloseAgent(false) does not call Kick; KillObject needs the avatar
    // LocalId/scene broadcast path planned in P2.0f.
}

#[tokio::test]
async fn receive_and_send_peer_errors_do_not_end_the_circuit() {
    let expect = identity(Uuid::from_u128(1));
    let io = FakeIo::default();
    io.incoming.lock().unwrap().extend([
        Err(io::ErrorKind::ConnectionReset),
        Err(io::ErrorKind::ConnectionRefused),
        Ok(use_circuit(expect)),
        Ok(logout(expect, &[])),
    ]);
    // Both the immediate ACK and reliable handshake fail. The authorized
    // circuit must remain available to receive logout and send its reply.
    io.send_errors.lock().unwrap().extend([
        Some(io::ErrorKind::ConnectionReset),
        Some(io::ErrorKind::ConnectionRefused),
    ]);
    serve_socket(
        &io,
        expect,
        captured_config(),
        ArrivalConfig::default(),
        crate::CircuitTiming::default(),
    )
    .await
    .unwrap();
    let sent = io.sent.lock().unwrap();
    assert_eq!(sent.len(), 1);
    let reply = parse_packet(&sent[0]).unwrap();
    assert_eq!(reply.id, LogoutReply::ID);
    assert!(reply.reliable());
}

#[tokio::test]
async fn failed_reliable_send_is_retained_and_retried() {
    let io = FakeIo::default();
    io.send_errors
        .lock()
        .unwrap()
        .extend([None, Some(io::ErrorKind::ConnectionRefused)]);
    let config = captured_config();
    let expect = identity(config.estate_owner);
    let mut state = State::new(config, ArrivalConfig::default());
    let request = use_circuit(expect);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
    assert!(state.unacked.contains(1));
    assert_eq!(
        io.sent.lock().unwrap().len(),
        1,
        "only the ACK reached its peer"
    );
    tokio::time::sleep(RESEND_AFTER + Duration::from_millis(10)).await;
    state.maintain(&io).await.unwrap();
    let sent = io.sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    let mut expected_resend = HANDSHAKE.to_vec();
    expected_resend[0] |= ferroan_protocol::PacketFlags::RESENT;
    assert_eq!(sent[1], expected_resend);
    let resent = parse_packet(&sent[1]).unwrap();
    assert_eq!(resent.id, ferroan_protocol::msgs::RegionHandshake::ID);
    assert_eq!(resent.sequence, 1);
    assert!(resent.resent());
    assert!(state.unacked.contains(1));
}

#[tokio::test]
async fn wrong_agent_or_session_cannot_acknowledge_the_window() {
    let io = FakeIo::default();
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    let request = use_circuit(expect);
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&request).unwrap(),
            request.len(),
        )
        .await
        .unwrap();
    assert!(state.unacked.contains(1));
    for wrong in [
        CircuitExpect {
            agent_id: Uuid::from_u128(99),
            ..expect
        },
        CircuitExpect {
            session_id: Uuid::from_u128(99),
            ..expect
        },
    ] {
        let request = logout(wrong, &[1]);
        assert!(
            !state
                .handle(
                    &io,
                    peer(),
                    &expect,
                    &parse_packet(&request).unwrap(),
                    request.len()
                )
                .await
                .unwrap()
        );
        assert!(state.unacked.contains(1));
        assert!(state.pending_acks.is_empty());
    }
    assert_eq!(io.sent.lock().unwrap().len(), 2);
    let request = logout(expect, &[1]);
    assert!(
        state
            .handle(
                &io,
                peer(),
                &expect,
                &parse_packet(&request).unwrap(),
                request.len()
            )
            .await
            .unwrap()
    );
    assert!(!state.unacked.contains(1));
}

#[tokio::test]
async fn login_arrival_reads_the_pose_back_from_the_scene() {
    let expect = identity(Uuid::from_u128(7));
    let config = ArrivalConfig {
        position: [10.0, 20.0, 30.0],
        avatar: Some(crate::AvatarWire::standing(
            expect.agent_id,
            1,
            "Test",
            "User",
        )),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), config);
    state.peer = Some(peer());
    let io = Arc::new(FakeIo::default());
    let during = Arc::clone(&io);
    let order = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&order);
    state.login_scene = Some(Arc::new(move |agent, call| {
        // The fresh login is the arrival, then the parcel element. No
        // separate pose and release. The parcel call runs after
        // AgentMovementComplete is already on the socket.
        let mut steps = seen.lock().unwrap();
        match call {
            SceneCall::Arrive(pose, look_at) => {
                assert!(steps.is_empty(), "{steps:?}");
                assert!(during.sent.lock().unwrap().is_empty());
                steps.push("arrive");
                assert_eq!(agent, expect.agent_id);
                assert_eq!(look_at, [0.99, 0.042, 0.0]);
                assert_eq!(pose.position, [10.0, 20.0, 30.0]);
                assert_eq!(pose.rotation, LOGIN_ROTATION);
                assert_eq!(pose.velocity, [0.0, 0.0, 0.0]);
                assert_eq!(pose.control_flags, 0);
                assert_eq!(pose.draw_distance, LOGIN_DRAW_DISTANCE);
                let mut stored = pose;
                stored.position[2] = 41.5;
                Ok(SceneReply::Pose(stored)).into()
            }
            SceneCall::InitialLand => {
                assert_eq!(steps.as_slice(), ["arrive"]);
                steps.push("land");
                drop(steps);
                let sent = during.sent.lock().unwrap();
                assert!(
                    sent.iter().any(|bytes| {
                        parse_packet(bytes).ok().is_some_and(|packet| {
                            packet.id == ferroan_protocol::msgs::AgentMovementComplete::ID
                        })
                    }),
                    "AgentMovementComplete is already sent"
                );
                Ok(SceneReply::Applied).into()
            }
            _ => Err(crate::circuit::SceneRefused).into(),
        }
    }));
    state
        .send_arrival(io.as_ref(), peer(), &expect)
        .await
        .unwrap();
    assert_eq!(order.lock().unwrap().as_slice(), ["arrive", "land"]);
    release_throttled(&mut state, &io).await;
    assert_eq!(state.arrival.position, [10.0, 20.0, 30.0]);
    let sent = io.sent.lock().unwrap();
    let mut movement_z = None;
    let mut avatar_z = None;
    for bytes in sent.iter() {
        let packet = parse_packet(bytes).unwrap();
        if packet.id == ferroan_protocol::msgs::AgentMovementComplete::ID {
            let message = packet
                .decode::<ferroan_protocol::msgs::AgentMovementComplete>()
                .unwrap();
            movement_z = Some(message.data.position.z);
        }
        if packet.id == ferroan_protocol::msgs::ObjectUpdate::ID {
            let message = packet
                .decode::<ferroan_protocol::msgs::ObjectUpdate>()
                .unwrap();
            if let Some(object) = message
                .object_data
                .iter()
                .find(|object| object.p_code == 47)
            {
                let z = f32::from_le_bytes([
                    object.object_data[24],
                    object.object_data[25],
                    object.object_data[26],
                    object.object_data[27],
                ]);
                avatar_z = Some(z);
            }
        }
    }
    assert_eq!(movement_z, Some(41.5));
    assert_eq!(avatar_z, Some(41.5));
}

/// Ready viewer updates and the budgets supplied by the circuit.
#[derive(Default)]
struct BlockFeed {
    full: Mutex<Option<ferroan_protocol::msgs::object_update::ObjectData>>,
    blocks: Mutex<Vec<[u8; crate::AVATAR_TERSE_LEN]>>,
    materials: Mutex<Vec<Vec<u8>>>,
    probes: Mutex<Vec<(u32, u32, u32)>>,
    budgets: Mutex<Vec<i32>>,
    packets: Mutex<Vec<crate::AvatarPacket>>,
}

impl crate::EntityUpdates for BlockFeed {
    fn has_updates(&self) -> bool {
        !self.blocks.lock().unwrap().is_empty()
            || self.full.lock().unwrap().is_some()
            || !self.materials.lock().unwrap().is_empty()
            || !self.probes.lock().unwrap().is_empty()
    }

    fn take_updates(&self, batch: &mut crate::TaskBatch) {
        self.budgets.lock().unwrap().push(batch.budget());
        {
            let mut probes = self.probes.lock().unwrap();
            while !probes.is_empty() && batch.accepts(true) {
                let (id, crc, flags) = probes.remove(0);
                batch.push_probe(id, crc, flags);
            }
        }
        let mut blocks = self.blocks.lock().unwrap();
        while batch.has_room() && !blocks.is_empty() {
            batch.push_terse(&blocks.remove(0));
        }
        if batch.has_room()
            && let Some(full) = self.full.lock().unwrap().take()
        {
            batch.push_full(&full, None);
            for body in self.materials.lock().unwrap().drain(..) {
                batch.push_material(body);
            }
        }
    }

    fn take_avatar_packets(&self, max: usize) -> Vec<crate::AvatarPacket> {
        let mut packets = self.packets.lock().unwrap();
        let count = max.min(packets.len());
        packets.drain(..count).collect()
    }
}

/// The material body is the Pin8 datagram after its 6-byte header.
fn captured_material_payload() -> Vec<u8> {
    let bytes = include_bytes!("../../../fixtures/material-overrides/control.cap");
    let records = ferroan_capture::read_capture(bytes).unwrap();
    assert_eq!(records.len(), 1);
    let datagram = &records[0].bytes;
    let packet = parse_packet(datagram).unwrap();
    assert!(packet.reliable());
    assert!(!packet.resent());
    assert_eq!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
    assert!(packet.acks.is_empty());
    datagram[ferroan_protocol::packet::HEADER_SIZE..].to_vec()
}

fn pin8_material_faces() -> [crate::Face<'static>; 2] {
    [
        crate::Face {
            te_index: 0,
            data: "{'bc':[r1,r0,r0,r1]}",
        },
        crate::Face {
            te_index: 2,
            data: "{'ds':1}",
        },
    ]
}

#[test]
fn the_encoder_matches_the_pin8_material_body() {
    let faces = pin8_material_faces();
    assert_eq!(
        crate::material_packet(1, 9, Some(&faces)).unwrap(),
        captured_material_payload()
    );
}

/// A full update, a terse block and the captured material body stay queued,
/// reliable, in that order. The material body is plain. Flipping its reliable
/// flag or its coding changes this result.
#[tokio::test]
async fn a_queued_material_payload_is_reliable_plain_and_follows_full_and_terse() {
    use ferroan_protocol::msgs::{
        GenericStreamingMessage, ImprovedTerseObjectUpdate, ObjectUpdate,
    };

    let faces = pin8_material_faces();
    let captured = crate::material_packet(1, 9, Some(&faces)).unwrap();
    assert_eq!(captured, captured_material_payload());
    let source = Arc::new(BlockFeed::default());
    *source.full.lock().unwrap() = Some(ferroan_protocol::msgs::object_update::ObjectData {
        id: 1,
        ..Default::default()
    });
    let mut block = [0u8; crate::AVATAR_TERSE_LEN];
    block[0..4].copy_from_slice(&1u32.to_le_bytes());
    source.blocks.lock().unwrap().push(block);
    source.materials.lock().unwrap().push(captured.clone());
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source,
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let now = state.throttle_clock.now_secs();
    assert!(state.throttle.try_spend(TASK, 10_000_000, now));
    state.maintain(&io).await.unwrap();
    let ids: Vec<_> = state
        .pending_task
        .iter()
        .map(|payload| ferroan_protocol::MsgId::decode(&payload.bytes).unwrap().0)
        .collect();
    let material = ids
        .iter()
        .rposition(|id| *id == GenericStreamingMessage::ID)
        .unwrap();
    let terse = ids
        .iter()
        .rposition(|id| *id == ImprovedTerseObjectUpdate::ID)
        .unwrap();
    assert_eq!(material, ids.len() - 1);
    assert!(terse < material);
    assert!(!ids[..terse].is_empty());
    assert!(ids[..terse].iter().all(|id| *id == ObjectUpdate::ID));
    assert!(
        ids[terse..material]
            .iter()
            .all(|id| *id == ImprovedTerseObjectUpdate::ID)
    );
    for (index, payload) in state.pending_task.iter().enumerate() {
        assert!(payload.reliable);
        let coding = if index < terse {
            Coding::Preencoded
        } else if index < material {
            Coding::Zero
        } else {
            Coding::Plain
        };
        assert!(payload.coding == coding);
    }
    assert_eq!(state.pending_task.back().unwrap().bytes, captured);
}

/// Q572: the `HealthMessage` the heal tick, `setHealthWithUpdate` and the damage
/// door send leaves the task outbox as the pinned capture's packet.
///
/// `fixtures/oracle/packet/HealthMessage.bin` is the OpenMetaverse oracle's
/// datagram for the template's `HealthMessage Low 138 Trusted Zerocoded`
/// (`message_template.msg` 2905), and `LLClientView.SendHealth`
/// (`LLClientView.cs` 3439–3445) writes it through `OutPacket` on the task
/// category. The capture's header is reliable, sequence 0 and unencoded: the
/// template declares the message zerocoded and the send path keeps the plain
/// form when the coded one is not shorter, which for one float it is not.
/// `crates/ferroan-protocol/tests/oracle_fixtures.rs` already re-encodes the
/// capture through the generated struct, so what this covers is the half that
/// file cannot reach — the arm of `take_avatar_packets` that builds the message
/// from the `f32` the frame queues, and the two payload flags it gives it. An
/// arm that cleared `reliable` the way `Coarse` and `SimStats` do, or that
/// carried `Coding::Plain`, or that hardcoded the capture's health instead of
/// the number it was handed, fails here.
#[tokio::test]
async fn the_health_packet_leaves_the_outbox_as_the_captured_packet() {
    use ferroan_protocol::Msg;
    use ferroan_protocol::msgs::HealthMessage;

    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/oracle/packet/HealthMessage.bin"
    ))
    .unwrap();
    let packet = parse_packet(&bytes).unwrap();
    assert_eq!(packet.id, <HealthMessage as Msg>::ID);
    assert_eq!(packet.id, ferroan_protocol::MsgId::Low(138));
    assert!(packet.reliable(), "`OutPacket` writes a reliable packet");
    assert_eq!(
        packet.flags & ferroan_protocol::PacketFlags::ZEROCODED,
        0,
        "the send path kept the plain form"
    );

    // The health the capture holds, read back through the generated struct. This
    // is the one number the capture can fix; the second packet is one step past
    // it and is checked against the arm's own encoding.
    let health = HealthMessage::decode(&packet.body)
        .unwrap()
        .health_data
        .health;

    let source = Arc::new(BlockFeed::default());
    {
        let mut packets = source.packets.lock().unwrap();
        // The capture's own number and one step past it. Two is the point: an
        // arm that hardcoded the capture's number would answer the first and
        // hand the second back as the first's bytes.
        packets.push(crate::AvatarPacket::Health(health));
        packets.push(crate::AvatarPacket::Health(health + 1.0));
    }
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source,
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let now = state.throttle_clock.now_secs();
    assert!(state.throttle.try_spend(TASK, 10_000_000, now));
    state.maintain(&io).await.unwrap();

    let queued: Vec<_> = state
        .pending_task
        .iter()
        .filter(|payload| {
            ferroan_protocol::MsgId::decode(&payload.bytes).map(|(id, _)| id)
                == Ok(HealthMessage::ID)
        })
        .collect();
    assert_eq!(queued.len(), 2, "both health packets left the outbox");
    // Feed order: `take_avatar_packets` drains the queue front to back and the
    // outbox keeps that order behind what was already there.
    let (first, second) = (&queued[0], &queued[1]);
    for payload in [&queued[0], &queued[1]] {
        assert!(payload.reliable, "`SendHealth` is reliable");
        assert!(
            payload.coding == Coding::Zero,
            "the template declares it zerocoded"
        );
    }
    // The first is the capture's own message number and body, byte for byte past
    // the capture's six-byte header.
    assert_eq!(
        first.bytes,
        bytes[ferroan_protocol::packet::HEADER_SIZE..],
        "the coded part of the capture"
    );

    // The second carries its own number, read back off the wire the way the
    // viewer reads it and compared as bits, so a `-0` against a `0` fails and so
    // does an arm that answered both packets with the capture's number.
    let (_, id_len) = ferroan_protocol::MsgId::decode(&second.bytes).unwrap();
    let stepped = HealthMessage::decode(&second.bytes[id_len..]).unwrap();
    assert_eq!(
        stepped.health_data.health.to_bits(),
        (health + 1.0).to_bits()
    );
    assert_ne!(second.bytes, first.bytes);
}

/// `ObjectUpdateCachedHeader` is reliable and not zero-coded. Changing the
/// queued payload to `Coding::Zero` or `reliable: false` fails this test.
#[tokio::test]
async fn a_queued_probe_payload_is_reliable_and_plain() {
    let source = Arc::new(BlockFeed::default());
    source.probes.lock().unwrap().push((9, 6502, 0x1002_093c));
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source,
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let now = state.throttle_clock.now_secs();
    assert!(state.throttle.try_spend(TASK, 10_000_000, now));
    state.maintain(&io).await.unwrap();
    let payload = state
        .pending_task
        .iter()
        .find(|payload| {
            ferroan_protocol::MsgId::decode(&payload.bytes).unwrap().0
                == ferroan_protocol::msgs::ObjectUpdateCached::ID
        })
        .expect("probe datagram");
    assert!(payload.reliable);
    assert!(payload.coding == Coding::Plain);
}

/// A circuit whose reliable window is full takes no avatar packets: they stay
/// in the feed, where its bound applies. Freed room takes only that many.
#[tokio::test]
async fn a_stalled_circuit_leaves_avatar_packets_in_the_feed() {
    let source = Arc::new(BlockFeed::default());
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source.clone(),
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    // Exhaust the task bucket so the waiting packets stay.
    let now = state.throttle_clock.now_secs();
    assert!(state.throttle.try_spend(TASK, 10_000_000, now));
    let mut ping = CompletePingCheck::default();
    ping.ping_id.ping_id = 1;
    for _ in 0..MAX_UNACKED {
        state.enqueue_task(&ping).unwrap();
    }
    {
        let mut packets = source.packets.lock().unwrap();
        for id in 0..5 {
            for kill in crate::kill_packets(&[id]) {
                packets.push(crate::AvatarPacket::Kill(kill));
            }
        }
    }
    state.maintain(&io).await.unwrap();
    assert_eq!(source.packets.lock().unwrap().len(), 5);
    assert_eq!(state.pending_task.len(), MAX_UNACKED);
    // Two slots free up: two packets move, the oldest first.
    state.pending_task.pop_back();
    state.pending_task.pop_back();
    state.maintain(&io).await.unwrap();
    assert_eq!(source.packets.lock().unwrap().len(), 3);
    assert_eq!(state.pending_task.len(), MAX_UNACKED);
    let crate::AvatarPacket::Kill(next) = &source.packets.lock().unwrap()[0] else {
        panic!("a kill");
    };
    assert_eq!(next.object_data[0].id, 2);
}

/// Another avatar's full update, appearance, animations and kill leave in
/// the order the region queued them, ahead of a terse block: the full update
/// reliable and zero-coded, the appearance the same, the animations
/// (`AvatarAnimationHeader`: reliable, High 20) and the kill reliable and
/// unencoded.
#[tokio::test]
async fn avatar_packets_leave_in_order_before_the_terse_blocks() {
    let source = Arc::new(BlockFeed::default());
    let arrival = ArrivalConfig {
        region_handle: 0x0003_e800_0003_e800,
        updates: Some(crate::EntityFeed {
            updates: source.clone(),
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let mut other = crate::AvatarWire::standing(Uuid::from_u128(9), 9, "Chat", "Bot");
    other.local_id = 77;
    let live = crate::LiveAvatar {
        collision_plane: [0.0, 0.0, 0.0, 1.0],
        position: [128.0, 128.0, 25.0],
        velocity: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
    };
    {
        let mut packets = source.packets.lock().unwrap();
        packets.push(crate::AvatarPacket::Full(other.live_update(
            0x0003_e800_0003_e800,
            &live,
            crate::EntityUpdates::time_dilation(source.as_ref()),
        )));
        packets.push(crate::AvatarPacket::Appearance(other.appearance()));
        packets.push(crate::AvatarPacket::Animation(crate::avatar_animation(
            Uuid::from_u128(1),
            Uuid::from_u128(9),
            &[crate::Anim {
                animation: Uuid::from_u128(5),
                object_id: Uuid::from_u128(9),
                sequence: 3,
            }],
        )));
        for kill in crate::kill_packets(&[77]) {
            packets.push(crate::AvatarPacket::Kill(kill));
        }
    }
    let mut block = [0u8; crate::AVATAR_TERSE_LEN];
    block[0..4].copy_from_slice(&77u32.to_le_bytes());
    source.blocks.lock().unwrap().push(block);
    state.maintain(&io).await.unwrap();
    // The task bucket holds the rest until it refills.
    for _ in 0..20 {
        if io.sent.lock().unwrap().len() >= 5 {
            break;
        }
        state.advance_throttle(Duration::from_millis(200));
        state.maintain(&io).await.unwrap();
    }
    let sent = io.sent.lock().unwrap().clone();
    let ids: Vec<_> = sent
        .iter()
        .map(|bytes| (bytes[0] & 0xc0, parse_packet(bytes).unwrap().id))
        .collect();
    assert_eq!(
        ids,
        [
            (0xc0, ferroan_protocol::msgs::ObjectUpdate::ID),
            (0xc0, ferroan_protocol::msgs::AvatarAppearance::ID),
            (0x40, ferroan_protocol::msgs::AvatarAnimation::ID),
            (0x40, ferroan_protocol::msgs::KillObject::ID),
            (0xc0, ferroan_protocol::msgs::ImprovedTerseObjectUpdate::ID),
        ]
    );
    // `AvatarAnimationHeader`: the flags, four sequence bytes, no extra
    // header, then message 20 in one byte.
    assert_eq!(sent[2][0], 0x40);
    assert_eq!(&sent[2][5..7], &[0, 20]);
    let kill = parse_packet(&sent[3])
        .unwrap()
        .decode::<ferroan_protocol::msgs::KillObject>()
        .unwrap();
    assert_eq!(kill.object_data[0].id, 77);
}

#[tokio::test]
async fn camera_constraints_leave_the_task_outbox_with_the_pinned_packet_bodies() {
    let recording = include_str!("../../../fixtures/jolt-file/camera/rays.txt");
    let source = Arc::new(BlockFeed::default());
    for line in recording
        .lines()
        .filter_map(|l| l.strip_prefix("constraint_plane "))
    {
        let mut fields = line.split_whitespace();
        let plane = std::array::from_fn(|_| {
            f32::from_bits(u32::from_str_radix(fields.next().unwrap(), 16).unwrap())
        });
        source
            .packets
            .lock()
            .unwrap()
            .push(crate::AvatarPacket::camera_constraint(plane));
    }
    let mut state = State::new(
        captured_config(),
        ArrivalConfig {
            updates: Some(crate::EntityFeed {
                updates: source,
                wake: Arc::new(Notify::new()),
            }),
            ..ArrivalConfig::default()
        },
    );
    state.peer = Some(peer());
    let io = FakeIo::default();
    for _ in 0..20 {
        state.maintain(&io).await.unwrap();
        if io.sent.lock().unwrap().len() == 2 {
            break;
        }
        state.advance_throttle(Duration::from_millis(200));
    }
    let sent = io.sent.lock().unwrap();
    let bodies: Vec<_> = recording
        .lines()
        .filter_map(|l| l.strip_prefix("constraint_body "))
        .collect();
    assert_eq!(sent.len(), 2);
    assert_eq!(bodies.len(), sent.len());
    for (datagram, expected) in sent.iter().zip(bodies) {
        let packet = parse_packet(datagram).unwrap();
        assert_eq!(packet.id, ferroan_protocol::msgs::CameraConstraint::ID);
        assert!(packet.reliable());
        let (pairs, remainder) = expected.as_bytes().as_chunks::<2>();
        assert!(remainder.is_empty());
        let bytes: Vec<u8> = pairs
            .iter()
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
            .collect();
        assert_eq!(packet.body, bytes);
    }
}

/// `SendCoarseLocationUpdate` writes its own header: no flags (unreliable,
/// not zero-coded), Medium 6, then the counts, `You` and `Prey` little
/// endian, and the agent ids. It waits behind a kill on the task outbox and
/// never enters the reliable window.
#[tokio::test]
async fn a_coarse_location_update_leaves_unreliable_with_the_csharp_layout() {
    use ferroan_protocol::msgs::coarse_location_update::{AgentData, Index, Location};
    let source = Arc::new(BlockFeed::default());
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source.clone(),
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let first = Uuid::from_u128(0x0102);
    let second = Uuid::from_u128(0x0304);
    let coarse = ferroan_protocol::msgs::CoarseLocationUpdate {
        location: vec![
            Location {
                x: 128,
                y: 128,
                z: 6,
            },
            Location {
                x: 131,
                y: 40,
                z: 6,
            },
        ],
        index: Index { you: 1, prey: -1 },
        agent_data: vec![
            AgentData { agent_id: first },
            AgentData { agent_id: second },
        ],
        omitted_trailing_blocks: 0,
    };
    {
        let mut packets = source.packets.lock().unwrap();
        for kill in crate::kill_packets(&[77]) {
            packets.push(crate::AvatarPacket::Kill(kill));
        }
        packets.push(crate::AvatarPacket::Coarse(coarse));
    }
    for _ in 0..20 {
        state.maintain(&io).await.unwrap();
        if io.sent.lock().unwrap().len() >= 2 {
            break;
        }
        state.advance_throttle(Duration::from_millis(200));
    }
    let sent = io.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 2);
    assert_eq!(
        parse_packet(&sent[0]).unwrap().id,
        ferroan_protocol::msgs::KillObject::ID
    );
    let bytes = &sent[1];
    assert_eq!(bytes[0], 0, "unreliable, not zero-coded, no acks");
    assert_eq!(bytes[5], 0);
    let mut body = vec![0xff, 6, 2, 128, 128, 6, 131, 40, 6, 1, 0, 0xff, 0xff, 2];
    body.extend_from_slice(first.as_bytes());
    body.extend_from_slice(second.as_bytes());
    assert_eq!(&bytes[6..], &body[..]);
    assert_eq!(state.unacked.len(), 1, "only the kill waits for an ack");
}

/// The `UpdateCreateInventoryItem` reply's task-outbox arm (Q213): the
/// packet class's constructor sets both the reliable flag and zero coding,
/// as the template says, so the datagram carries both, the reliable window
/// holds it until its ack, and the one-block body decodes back to the
/// recipient, the item owner and the NUL-terminated text.
#[tokio::test]
async fn the_create_update_reply_rides_reliable_and_zero_coded() {
    use ferroan_protocol::msgs::UpdateCreateInventoryItem;
    use ferroan_protocol::msgs::update_create_inventory_item::{AgentData, InventoryData};
    let source = Arc::new(BlockFeed::default());
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source.clone(),
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let recipient = Uuid::from_u128(0x51);
    let owner = Uuid::from_u128(0x52);
    let name = b"box 41\0".to_vec();
    let description = b"first\0".to_vec();
    let message = UpdateCreateInventoryItem {
        agent_data: AgentData {
            agent_id: recipient,
            sim_approved: true,
            transaction_id: Uuid::nil(),
        },
        inventory_data: vec![InventoryData {
            item_id: Uuid::from_u128(0x100),
            folder_id: Uuid::from_u128(0x13),
            callback_id: 0,
            creator_id: Uuid::from_u128(0x53),
            owner_id: owner,
            group_id: Uuid::nil(),
            base_mask: 0x8e00f,
            owner_mask: 0x8e00f,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0x82000,
            group_owned: false,
            asset_id: Uuid::from_u128(0x200),
            type_: 6,
            inv_type: 6,
            flags: 0,
            sale_type: 0,
            sale_price: 0,
            name: name.clone(),
            description: description.clone(),
            creation_date: 1_700_000_000,
            crc: 1109,
        }],
        omitted_trailing_blocks: 0,
    };
    {
        let mut packets = source.packets.lock().unwrap();
        packets.push(crate::AvatarPacket::CreateUpdate(Box::new(message)));
    }
    for _ in 0..20 {
        state.maintain(&io).await.unwrap();
        if !io.sent.lock().unwrap().is_empty() {
            break;
        }
        state.advance_throttle(Duration::from_millis(200));
    }
    let sent = io.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1, "the one-block reply leaves as one datagram");
    let packet = parse_packet(&sent[0]).unwrap();
    assert_eq!(packet.id, UpdateCreateInventoryItem::ID);
    assert!(packet.reliable(), "the packet class's constructor sets it");
    assert_ne!(
        packet.flags & ferroan_protocol::PacketFlags::ZEROCODED,
        0,
        "the packet class's constructor sets it"
    );
    assert!(!packet.resent());
    assert!(packet.acks.is_empty());
    let decoded = packet.decode::<UpdateCreateInventoryItem>().unwrap();
    assert_eq!(decoded.agent_data.agent_id, recipient);
    assert_eq!(decoded.inventory_data.len(), 1);
    let block = &decoded.inventory_data[0];
    assert_eq!(block.owner_id, owner);
    assert_eq!(block.name, name);
    assert_eq!(block.description, description);
    assert_eq!(block.crc, 1109);
    assert_eq!(
        state.unacked.len(),
        1,
        "the reliable packet waits for its ack"
    );
}

#[tokio::test(start_paused = true)]
async fn the_circuit_sends_the_captured_full_before_terse_and_resends_the_same_body() {
    use ferroan_protocol::msgs::{ImprovedTerseObjectUpdate, ObjectUpdate};
    let capture = include_bytes!("../../../fixtures/prim-arrival/limited.cap");
    let records = ferroan_capture::read_capture(capture.as_slice()).unwrap();
    let datagram = |seq| {
        &records
            .iter()
            .find(|record| {
                record.kind == ferroan_capture::Kind::UdpOut
                    && parse_packet(&record.bytes).unwrap().sequence == seq
            })
            .unwrap()
            .bytes
    };
    let full = datagram(32);
    let terse = datagram(29);
    let mut update = parse_packet(full)
        .unwrap()
        .decode::<ObjectUpdate>()
        .unwrap();
    assert_eq!(update.object_data.len(), 1);
    let motion = parse_packet(terse)
        .unwrap()
        .decode::<ImprovedTerseObjectUpdate>()
        .unwrap();
    let source = Arc::new(BlockFeed::default());
    *source.full.lock().unwrap() = update.object_data.pop();
    source
        .blocks
        .lock()
        .unwrap()
        .push(motion.object_data[0].data.as_slice().try_into().unwrap());
    let mut state = State::new(
        captured_config(),
        ArrivalConfig {
            region_handle: update.region_data.region_handle,
            updates: Some(crate::EntityFeed {
                updates: source,
                wake: Arc::new(Notify::new()),
            }),
            ..Default::default()
        },
    );
    state.peer = Some(peer());
    state.advance_throttle(Duration::from_secs(1));
    let now = state.throttle_clock.now_secs();
    assert!(state.throttle.try_spend(TASK, 0, now));
    let credit = state.throttle.balance(TASK);
    let io = FakeIo::default();
    state.maintain(&io).await.unwrap();
    let sent = io.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 2);
    for (actual, captured) in sent.iter().zip([full, terse]) {
        assert_eq!(actual[0], 0xc0);
        assert_eq!(&actual[5..], &captured[5..]);
    }
    assert_eq!(
        credit - state.throttle.balance(TASK),
        (full.len() + terse.len()) as f32
    );
    tokio::time::advance(RESEND_AFTER + Duration::from_millis(20)).await;
    state.maintain(&io).await.unwrap();
    let all = io.sent.lock().unwrap();
    let resend = all[2..]
        .iter()
        .find(|packet| packet[1..5] == sent[0][1..5])
        .unwrap();
    assert_eq!(resend[0], 0xe0);
    assert_eq!(&resend[5..], &full[5..]);
}

#[tokio::test]
async fn a_waiting_terse_block_leaves_reliable_and_zero_coded_on_the_task_bucket() {
    let source = Arc::new(BlockFeed::default());
    let arrival = ArrivalConfig {
        region_handle: 0x0003_e800_0003_e800,
        updates: Some(crate::EntityFeed {
            updates: source.clone(),
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    let mut block = [0u8; crate::AVATAR_TERSE_LEN];
    block[0..4].copy_from_slice(&0x0102_0304u32.to_le_bytes());
    block[5] = 1;
    source.blocks.lock().unwrap().push(block);
    state.maintain(&io).await.unwrap();
    let sent = io.sent.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    let bytes = &sent[0];
    // `terseUpdateHeader`: MSG_RELIABLE | MSG_ZEROCODED.
    assert_eq!(bytes[0] & 0xc0, 0xc0);
    let packet = parse_packet(bytes).unwrap();
    assert_eq!(
        packet.id,
        ferroan_protocol::msgs::ImprovedTerseObjectUpdate::ID
    );
    let message = packet
        .decode::<ferroan_protocol::msgs::ImprovedTerseObjectUpdate>()
        .unwrap();
    assert_eq!(message.region_data.region_handle, 0x0003_e800_0003_e800);
    assert_eq!(
        message.region_data.time_dilation,
        ferroan_types::float_zero_one_to_u16(crate::EntityUpdates::time_dilation(source.as_ref()))
    );
    assert_eq!(message.object_data.len(), 1);
    assert_eq!(message.object_data[0].data, block.to_vec());
    assert!(message.object_data[0].texture_entry.is_empty());
    // The budget is 30 ms of the default task rate, 18,500 bytes a second.
    assert_eq!(*source.budgets.lock().unwrap(), [555]);
    // The next ask waits 20 ms.
    source.blocks.lock().unwrap().push(block);
    state.maintain(&io).await.unwrap();
    assert_eq!(io.sent.lock().unwrap().len(), 1);
    assert!(state.time_until_work() <= Duration::from_millis(20));
}

#[tokio::test]
async fn a_region_handshake_reply_is_forwarded_and_a_refusal_waits() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let refuse = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let store = Arc::clone(&seen);
    let refusing = Arc::clone(&refuse);
    state.login_scene = Some(Arc::new(move |_agent, call| {
        if refusing.load(Ordering::Acquire) {
            return Err(crate::circuit::SceneRefused).into();
        }
        store
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(call);
        Ok(SceneReply::Applied).into()
    }));
    let mut reply = ferroan_protocol::msgs::RegionHandshakeReply::default();
    reply.agent_data.agent_id = expect.agent_id;
    reply.agent_data.session_id = expect.session_id;
    reply.region_info.flags = 0x5;
    let bytes = wire(&reply, 3, &[]);
    let io = FakeIo::default();
    state
        .handle(
            &io,
            peer(),
            &expect,
            &parse_packet(&bytes).unwrap(),
            bytes.len(),
        )
        .await
        .unwrap();
    assert!(seen.lock().unwrap().is_empty());
    refuse.store(false, Ordering::Release);
    state.maintain(&io).await.unwrap();
    let seen = seen.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(seen.len(), 1);
    assert!(matches!(seen[0], SceneCall::HandshakeReply(0x5)));
}

/// `DequeueOutgoing` reports the task category empty only below five
/// waiting packets, so a fuller outbox does not ask the feed.
#[tokio::test]
async fn the_feed_is_asked_only_below_five_waiting_task_packets() {
    let source = Arc::new(BlockFeed::default());
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source.clone(),
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    // Exhaust the task bucket so the waiting packets stay.
    let now = state.throttle_clock.now_secs();
    assert!(state.throttle.try_spend(TASK, 10_000_000, now));
    let mut ping = CompletePingCheck::default();
    ping.ping_id.ping_id = 1;
    for _ in 0..5 {
        state.enqueue_task(&ping).unwrap();
    }
    source
        .blocks
        .lock()
        .unwrap()
        .push([0u8; crate::AVATAR_TERSE_LEN]);
    state.maintain(&io).await.unwrap();
    assert!(source.budgets.lock().unwrap().is_empty());
    assert_eq!(state.pending_task.len(), 5);
    state.pending_task.pop_back();
    state.maintain(&io).await.unwrap();
    assert_eq!(source.budgets.lock().unwrap().len(), 1);
    assert!(io.sent.lock().unwrap().is_empty());
}

/// The serve publishes the circuit tree before it reads a datagram. A child
/// blob stored ahead of that publish is applied at factor 1. No viewer packet
/// is sent. A later throttle write replaces the live rates, and `arm_child`
/// drops the stored blob.
#[tokio::test]
async fn a_stored_child_blob_is_applied_when_the_serve_publishes() {
    let document: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/throttle/child.json")).unwrap();
    let blob = throttle_fixture_blob(document["packed_viewer"].as_str().unwrap());
    let defaults = throttle_fixture_blob(document["packed_defaults"].as_str().unwrap());
    let slot = crate::return_hop::ReturnSlot::new(true);
    slot.store_child_throttles(blob);
    let arrival = ArrivalConfig {
        return_slot: Some(slot.clone()),
        ..ArrivalConfig::default()
    };
    let expect = identity(Uuid::from_u128(9));
    let circuit = CircuitServer::bind().await.unwrap();
    let serving_circuit = circuit.clone();
    let serving = tokio::spawn(async move {
        let _ = serving_circuit
            .serve_one_with_arrival(expect, arrival)
            .await;
    });
    let published = tokio::time::timeout(Duration::from_secs(2), async {
        while circuit.agent_throttle_drips(expect.agent_id).is_none() {
            tokio::task::yield_now().await;
        }
    })
    .await;
    assert!(
        published.is_ok(),
        "the serve did not apply the stored blob before any datagram"
    );
    let drips = circuit.agent_throttle_drips(expect.agent_id).unwrap();
    let rows = document["arrival"]["categories"].as_array().unwrap();
    assert!(rows.len() >= drips.len());
    for (index, drip) in drips.into_iter().enumerate() {
        let expected = rows[index]["requested_drip"].as_u64().unwrap() as u32;
        assert_eq!(drip.to_bits(), expected, "category {index}");
    }
    assert_eq!(slot.child_throttles(), Some(blob));
    assert!(circuit.set_agent_throttles(expect.agent_id, &defaults, 1.0));
    let replaced = circuit.agent_throttle_drips(expect.agent_id).unwrap();
    let arrival_drip = rows[0]["requested_drip"].as_u64().unwrap() as u32;
    assert_ne!(replaced[0].to_bits(), arrival_drip);
    slot.arm_child();
    assert!(slot.child_throttles().is_none());
    serving.abort();
}

fn throttle_fixture_blob(text: &str) -> [u8; 28] {
    let bytes = text.as_bytes();
    assert_eq!(bytes.len(), 56);
    let mut out = [0u8; 28];
    for (index, byte) in out.iter_mut().enumerate() {
        let nibble = |value: u8| match value {
            b'0'..=b'9' => value - b'0',
            b'a'..=b'f' => value - b'a' + 10,
            _ => panic!("bad hex"),
        };
        *byte = (nibble(bytes[index * 2]) << 4) | nibble(bytes[index * 2 + 1]);
    }
    out
}

fn wearables_request(expect: CircuitExpect, sequence: u32) -> Vec<u8> {
    let mut message = ferroan_protocol::msgs::AgentWearablesRequest::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    wire(&message, sequence, &[])
}

fn cached_query(expect: CircuitExpect, sequence: u32, serial: i32, id: Uuid, index: u8) -> Vec<u8> {
    let mut message = ferroan_protocol::msgs::AgentCachedTexture::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.agent_data.serial_num = serial;
    message
        .wearable_data
        .push(ferroan_protocol::msgs::agent_cached_texture::WearableData {
            id,
            texture_index: index,
        });
    wire(&message, sequence, &[])
}

fn task_ids(state: &State) -> Vec<ferroan_protocol::MsgId> {
    state
        .pending_task
        .iter()
        .map(|payload| ferroan_protocol::MsgId::decode(&payload.bytes).unwrap().0)
        .collect()
}

fn decode_wearables(payload: &Payload) -> ferroan_protocol::msgs::AgentWearablesUpdate {
    let (id, len) = ferroan_protocol::MsgId::decode(&payload.bytes).unwrap();
    assert_eq!(id, ferroan_protocol::msgs::AgentWearablesUpdate::ID);
    ferroan_protocol::msgs::AgentWearablesUpdate::decode(&payload.bytes[len..]).unwrap()
}

fn decode_cached(payload: &Payload) -> ferroan_protocol::msgs::AgentCachedTextureResponse {
    let (id, len) = ferroan_protocol::MsgId::decode(&payload.bytes).unwrap();
    assert_eq!(id, ferroan_protocol::msgs::AgentCachedTextureResponse::ID);
    ferroan_protocol::msgs::AgentCachedTextureResponse::decode(&payload.bytes[len..]).unwrap()
}

fn hold_task(state: &mut State) {
    let now = state.throttle_clock.now_secs();
    assert!(state.throttle.try_spend(TASK, 10_000_000, now));
}

async fn open_viewer(state: &mut State, io: &FakeIo, expect: CircuitExpect) {
    let bytes = use_circuit(expect);
    handle_packet(state, io, &expect, &bytes).await;
}

#[tokio::test(start_paused = true)]
async fn wearables_wait_four_seconds_and_then_list_the_seated_layers() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    let io = FakeIo::default();
    open_viewer(&mut state, &io, expect).await;
    assert!(state.bake.is_some());
    assert_eq!(state.bake.as_ref().unwrap().serial, 0);
    handle_packet(&mut state, &io, &expect, &wearables_request(expect, 2)).await;
    assert_eq!(state.wearables_due.len(), 1);
    state.maintain(&io).await.unwrap();
    assert!(task_ids(&state).is_empty());
    tokio::time::advance(crate::viewer_bakes::WEARABLES_DELAY).await;
    hold_task(&mut state);
    state.maintain(&io).await.unwrap();
    assert_eq!(
        task_ids(&state),
        vec![ferroan_protocol::msgs::AgentWearablesUpdate::ID]
    );
    let update = decode_wearables(&state.pending_task[0]);
    assert_eq!(update.agent_data.agent_id, expect.agent_id);
    assert_eq!(update.agent_data.session_id, expect.session_id);
    assert_eq!(update.agent_data.serial_num, 0);
    assert_eq!(update.wearable_data.len(), 6);
    assert_eq!(update.wearable_data[0].wearable_type, 0);
    assert_eq!(update.wearable_data[1].wearable_type, 1);
}

#[tokio::test(start_paused = true)]
async fn a_second_shirt_layer_and_a_negative_serial_are_sent() {
    let expect = identity(Uuid::from_u128(1));
    let mut snapshot = crate::viewer_bakes::BakeSnapshot::constructor();
    snapshot.serial = -1;
    snapshot.slots[4].push(crate::viewer_bakes::WornLayer {
        item: Uuid::from_u128(0x10),
        asset: Uuid::from_u128(0x11),
    });
    let mut state = State::new(
        captured_config(),
        ArrivalConfig {
            bake: Some(snapshot),
            ..ArrivalConfig::default()
        },
    );
    let io = FakeIo::default();
    open_viewer(&mut state, &io, expect).await;
    handle_packet(&mut state, &io, &expect, &wearables_request(expect, 2)).await;
    tokio::time::advance(crate::viewer_bakes::WEARABLES_DELAY).await;
    hold_task(&mut state);
    state.maintain(&io).await.unwrap();
    let update = decode_wearables(&state.pending_task[0]);
    assert_eq!(update.agent_data.serial_num, u32::MAX);
    assert_eq!(update.wearable_data.len(), 7);
    assert_eq!(update.wearable_data[4].wearable_type, 4);
    assert_eq!(update.wearable_data[5].item_id, Uuid::from_u128(0x10));
    assert_eq!(update.wearable_data[5].asset_id, Uuid::from_u128(0x11));
    assert_eq!(update.wearable_data[5].wearable_type, 4);
}

#[tokio::test(start_paused = true)]
async fn an_oversized_wearables_reply_is_refused_and_the_circuit_stays_up() {
    let expect = identity(Uuid::from_u128(1));
    let mut snapshot = crate::viewer_bakes::BakeSnapshot::constructor();
    snapshot.slots[4] = (0..130)
        .map(|index| crate::viewer_bakes::WornLayer {
            item: Uuid::from_u128(0x1000 + index),
            asset: Uuid::from_u128(0x2000 + index),
        })
        .collect();
    let mut state = State::new(
        captured_config(),
        ArrivalConfig {
            bake: Some(snapshot),
            ..ArrivalConfig::default()
        },
    );
    let io = FakeIo::default();
    open_viewer(&mut state, &io, expect).await;
    handle_packet(&mut state, &io, &expect, &wearables_request(expect, 2)).await;
    tokio::time::advance(crate::viewer_bakes::WEARABLES_DELAY).await;
    hold_task(&mut state);
    state.maintain(&io).await.unwrap();
    assert!(
        task_ids(&state)
            .iter()
            .all(|id| *id != ferroan_protocol::msgs::AgentWearablesUpdate::ID)
    );
}

#[tokio::test(start_paused = true)]
async fn a_far_hop_drops_the_wearables_reply_and_settle_does_not_restore_it() {
    let expect = identity(Uuid::from_u128(1));
    let hop = crate::source_hop::SourceHop::new(|_request, _out| Box::pin(async {}));
    let mut state = State::new(
        captured_config(),
        ArrivalConfig {
            teleport: Some(crate::teleport::TeleportRegion::flat([128.0, 128.0, 25.0])),
            source_hop: Some(hop),
            ..ArrivalConfig::default()
        },
    );
    let io = FakeIo::default();
    open_viewer(&mut state, &io, expect).await;
    handle_packet(&mut state, &io, &expect, &wearables_request(expect, 2)).await;
    assert_eq!(state.wearables_due.len(), 1);
    let region = state.arrival.teleport.clone().unwrap();
    let bytes = teleport_request(expect, 256, [10.0, 10.0, 30.0], 3);
    let request = parse_packet(&bytes)
        .unwrap()
        .decode::<TeleportLocationRequest>()
        .unwrap();
    state.begin_hop(&expect, &request, peer(), &region);
    assert!(state.bake.is_none());
    assert_eq!(state.wearables_due.len(), 1);
    tokio::time::advance(crate::viewer_bakes::WEARABLES_DELAY).await;
    hold_task(&mut state);
    state.maintain(&io).await.unwrap();
    assert!(task_ids(&state).is_empty());
    assert!(state.wearables_due.is_empty());
    state.apply_hop(&io, HopCommand::Settle).await.unwrap();
    assert!(state.bake.is_none());
    assert!(!state.in_transit);
}

#[tokio::test(start_paused = true)]
async fn closing_the_circuit_drops_a_waiting_wearables_reply() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    let io = FakeIo::default();
    open_viewer(&mut state, &io, expect).await;
    handle_packet(&mut state, &io, &expect, &wearables_request(expect, 2)).await;
    let closed = state.finish_close(&io, &expect, CircuitStop::Quiet).await;
    assert!(closed.is_err());
    assert!(state.bake.is_none());
    assert!(state.wearables_due.is_empty());
}

#[tokio::test(start_paused = true)]
async fn the_ninth_wearables_request_is_dropped() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    let io = FakeIo::default();
    open_viewer(&mut state, &io, expect).await;
    let before = limit_hits(UDP_WEARABLES_PENDING, "drop");
    for sequence in 2..11 {
        handle_packet(
            &mut state,
            &io,
            &expect,
            &wearables_request(expect, sequence),
        )
        .await;
    }
    assert_eq!(state.wearables_due.len(), 8);
    assert_eq!(limit_hits(UDP_WEARABLES_PENDING, "drop"), before + 1);
    tokio::time::advance(crate::viewer_bakes::WEARABLES_DELAY).await;
    hold_task(&mut state);
    state.maintain(&io).await.unwrap();
    assert_eq!(task_ids(&state).len(), 8);
}

#[tokio::test(start_paused = true)]
async fn a_wearables_due_is_visible_before_a_peer_exists() {
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state
        .wearables_due
        .push_back(Instant::now() + crate::viewer_bakes::WEARABLES_DELAY);
    state.resend_at = Instant::now() + Duration::from_secs(60);
    assert_eq!(
        state.time_until_work(),
        crate::viewer_bakes::WEARABLES_DELAY
    );
    let io = FakeIo::default();
    state.maintain(&io).await.unwrap();
    assert_eq!(state.wearables_due.len(), 1);
}

#[tokio::test]
async fn cached_textures_echo_the_serial_and_stay_quiet_without_a_presence() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    let io = FakeIo::default();
    open_viewer(&mut state, &io, expect).await;
    let cache_id = Uuid::from_u128(0xc8);
    let texture_id = Uuid::from_u128(0xd8);
    let mut items = vec![crate::viewer_bakes::CacheItem::default(); 45];
    items[8] = crate::viewer_bakes::CacheItem {
        cache_id,
        texture_id,
    };
    state.bake.as_mut().unwrap().cache = Some(items);
    hold_task(&mut state);
    handle_packet(
        &mut state,
        &io,
        &expect,
        &cached_query(expect, 2, -4, cache_id, 8),
    )
    .await;
    handle_packet(
        &mut state,
        &io,
        &expect,
        &cached_query(expect, 3, 0, Uuid::from_u128(0xe8), 8),
    )
    .await;
    handle_packet(
        &mut state,
        &io,
        &expect,
        &cached_query(expect, 4, 0, Uuid::nil(), 255),
    )
    .await;
    assert_eq!(task_ids(&state).len(), 3);
    let matched = decode_cached(&state.pending_task[0]);
    assert_eq!(matched.agent_data.serial_num, -4);
    assert_eq!(matched.agent_data.agent_id, expect.agent_id);
    assert_eq!(matched.wearable_data.len(), 1);
    assert_eq!(matched.wearable_data[0].texture_id, texture_id);
    assert_eq!(matched.wearable_data[0].texture_index, 8);
    assert!(matched.wearable_data[0].host_name.is_empty());
    assert!(matches!(state.pending_task[0].coding, Coding::Zero));
    let missed = decode_cached(&state.pending_task[1]);
    assert!(missed.wearable_data[0].texture_id.is_nil());
    let wide = decode_cached(&state.pending_task[2]);
    assert_eq!(wide.wearable_data[0].texture_index, 255);
    assert!(wide.wearable_data[0].texture_id.is_nil());
    state.bake = None;
    let before = state.pending_task.len();
    handle_packet(
        &mut state,
        &io,
        &expect,
        &cached_query(expect, 5, 0, Uuid::nil(), 8),
    )
    .await;
    assert_eq!(state.pending_task.len(), before);
}

/// A viewer-sized `AgentCachedTexture` whose reply does not fit `udp.datagram`
/// is refused and the circuit stays up. `OutPacket` would split that reply.
#[tokio::test]
async fn an_oversized_cached_texture_reply_does_not_close_the_circuit() {
    let expect = identity(Uuid::from_u128(1));
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    let io = FakeIo::default();
    open_viewer(&mut state, &io, expect).await;
    hold_task(&mut state);
    let count = viewer_query_whose_reply_passes_the_datagram(&expect);
    let before = limit_hits(UDP_DATAGRAM, "refuse");
    let queued = state.pending_task.len();
    handle_packet(
        &mut state,
        &io,
        &expect,
        &cached_query_blocks(expect, 6, count),
    )
    .await;
    assert_eq!(state.pending_task.len(), queued);
    assert!(limit_hits(UDP_DATAGRAM, "refuse") > before);
    handle_packet(
        &mut state,
        &io,
        &expect,
        &cached_query(expect, 7, 0, Uuid::nil(), 8),
    )
    .await;
    assert_eq!(state.pending_task.len(), queued + 1);
}

/// The largest request that still fits one datagram, once its reply does not.
fn viewer_query_whose_reply_passes_the_datagram(expect: &CircuitExpect) -> usize {
    for count in 1..=255 {
        let mut queries = Vec::with_capacity(count);
        for _ in 0..count {
            queries.push((Uuid::nil(), 0u8));
        }
        let reply = crate::viewer_bakes::cached_texture_response(
            expect.agent_id,
            expect.session_id,
            0,
            None,
            &queries,
        );
        let reply_len = crate::viewer_bakes::message_bytes(&reply).len()
            + ferroan_protocol::packet::HEADER_SIZE;
        let request_len = cached_query_blocks(*expect, 1, count).len();
        if reply_len > ferroan_protocol::packet::MAX_DATAGRAM
            && request_len <= ferroan_protocol::packet::MAX_DATAGRAM
        {
            return count;
        }
    }
    panic!("no viewer-sized AgentCachedTexture overflows udp.datagram");
}

fn cached_query_blocks(expect: CircuitExpect, sequence: u32, count: usize) -> Vec<u8> {
    let mut message = ferroan_protocol::msgs::AgentCachedTexture::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.agent_data.serial_num = 0;
    for _ in 0..count {
        message
            .wearable_data
            .push(ferroan_protocol::msgs::agent_cached_texture::WearableData {
                id: Uuid::nil(),
                texture_index: 0,
            });
    }
    wire(&message, sequence, &[])
}

/// One packet per call, so the circuit's retransmission dedup never eats one.
static DEREZ_SEQUENCE: AtomicUsize = AtomicUsize::new(0);

fn derez(
    expect: &CircuitExpect,
    destination: u8,
    folder: Uuid,
    transaction: Uuid,
    count: u8,
    number: u8,
    ids: Vec<u32>,
) -> Vec<u8> {
    let sequence = DEREZ_SEQUENCE.fetch_add(1, Ordering::SeqCst) as u32 + 1;
    let mut message = ferroan_protocol::msgs::DeRezObject::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.agent_block.destination = destination;
    message.agent_block.destination_id = folder;
    message.agent_block.transaction_id = transaction;
    message.agent_block.packet_count = count;
    message.agent_block.packet_number = number;
    message.object_data = ids
        .into_iter()
        .map(
            |object_local_id| ferroan_protocol::msgs::de_rez_object::ObjectData { object_local_id },
        )
        .collect();
    wire(&message, sequence, &[])
}

/// One posted DeRez call: the take-copy flag, the folder the packet carried
/// and the collected local ids. Every action carries the packet's
/// `DestinationID`; a delete reads it too, at `CreateItemForObject` 813–818
/// and 869–871.
#[derive(Debug, PartialEq, Eq)]
struct DerezCall {
    take_copy: bool,
    folder: Option<Uuid>,
    ids: Vec<u32>,
}

/// `HandlerDeRezObject` (`LLClientView.cs` 9218–9276): the destination picks
/// the action. TakeCopy (1) and Take (4) post one `DeRezTake` carrying that
/// packet's `DestinationID` as the folder and every collected local id; Delete
/// (6) posts `DeRezDelete` carrying its `DestinationID` the same way, because
/// the delete's folder decision reads it; SaveToExisting (0), GodTakeCopy (5)
/// and Return (9) have no Ferroan path and post nothing. A split take posts
/// once, when its last packet arrives, with the completing packet's fields.
#[tokio::test]
async fn the_derez_destination_selects_the_action_and_folder() {
    let expect = identity(Uuid::from_u128(1));
    let calls: Arc<Mutex<Vec<DerezCall>>> = Arc::default();
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    state.login_scene = Some({
        let calls = Arc::clone(&calls);
        Arc::new(move |_agent, call| {
            let mut calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
            match call {
                SceneCall::DeRezTake {
                    take_copy,
                    destination_id,
                    local_ids,
                } => calls.push(DerezCall {
                    take_copy,
                    folder: Some(destination_id),
                    ids: local_ids,
                }),
                SceneCall::DeRezDelete {
                    destination_id,
                    local_ids,
                } => calls.push(DerezCall {
                    take_copy: false,
                    folder: Some(destination_id),
                    ids: local_ids,
                }),
                _ => {}
            }
            Ok(SceneReply::Applied).into()
        })
    });

    let folder = Uuid::from_u128(0x30);
    // TakeCopy and Take carry the action and the folder the packet sent.
    handle_packet(
        &mut state,
        &io,
        &expect,
        &derez(
            &expect,
            DEREZ_TAKE_COPY,
            folder,
            Uuid::from_u128(7),
            1,
            0,
            vec![7, 8],
        ),
    )
    .await;
    handle_packet(
        &mut state,
        &io,
        &expect,
        &derez(
            &expect,
            DEREZ_TAKE,
            Uuid::nil(),
            Uuid::from_u128(8),
            1,
            0,
            vec![9],
        ),
    )
    .await;
    // Delete posts the delete call with the packet's destination, which its
    // folder decision reads.
    handle_packet(
        &mut state,
        &io,
        &expect,
        &derez(
            &expect,
            DEREZ_DELETE,
            folder,
            Uuid::from_u128(9),
            1,
            0,
            vec![10],
        ),
    )
    .await;
    assert_eq!(
        *calls.lock().unwrap_or_else(|poison| poison.into_inner()),
        vec![
            DerezCall {
                take_copy: true,
                folder: Some(folder),
                ids: vec![7, 8],
            },
            DerezCall {
                take_copy: false,
                folder: Some(Uuid::nil()),
                ids: vec![9],
            },
            DerezCall {
                take_copy: false,
                folder: Some(folder),
                ids: vec![10],
            },
        ]
    );

    // A split take posts once, on the completing packet's fields.
    calls
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clear();
    let split = Uuid::from_u128(10);
    handle_packet(
        &mut state,
        &io,
        &expect,
        &derez(&expect, DEREZ_TAKE, Uuid::nil(), split, 2, 0, vec![11]),
    )
    .await;
    assert!(
        calls
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_empty()
    );
    handle_packet(
        &mut state,
        &io,
        &expect,
        &derez(&expect, DEREZ_TAKE_COPY, folder, split, 2, 1, vec![12]),
    )
    .await;
    assert_eq!(
        *calls.lock().unwrap_or_else(|poison| poison.into_inner()),
        vec![DerezCall {
            take_copy: true,
            folder: Some(folder),
            ids: vec![11, 12],
        }]
    );

    // The destinations without a Ferroan path post nothing.
    calls
        .lock()
        .unwrap_or_else(|poison| poison.into_inner())
        .clear();
    for destination in [0, 5, 9] {
        handle_packet(
            &mut state,
            &io,
            &expect,
            &derez(
                &expect,
                destination,
                folder,
                Uuid::from_u128(20 + destination as u128),
                1,
                0,
                vec![30 + destination as u32],
            ),
        )
        .await;
    }
    assert!(
        calls
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .is_empty()
    );
}

/// One packet per call, so the circuit's retransmission dedup never eats one.
static REZ_SEQUENCE: AtomicUsize = AtomicUsize::new(0);

fn rez_packet(
    expect: &CircuitExpect,
    item_id: Uuid,
    group: Uuid,
    from_task_id: Uuid,
    selected: bool,
) -> Vec<u8> {
    let sequence = REZ_SEQUENCE.fetch_add(1, Ordering::SeqCst) as u32 + 1;
    let mut message = ferroan_protocol::msgs::RezObject::default();
    message.agent_data.agent_id = expect.agent_id;
    message.agent_data.session_id = expect.session_id;
    message.agent_data.group_id = group;
    message.inventory_data.item_id = item_id;
    message.rez_data.from_task_id = from_task_id;
    message.rez_data.ray_start = glam::Vec3::new(128.0, 128.0, 40.0);
    message.rez_data.ray_end = glam::Vec3::new(128.0, 128.0, 25.0);
    message.rez_data.ray_target_id = Uuid::from_u128(0xaa);
    message.rez_data.ray_end_is_intersection = true;
    message.rez_data.rez_selected = selected;
    // `RemoveItem` is not read by the pin's rez; the packet carries it anyway.
    message.rez_data.remove_item = true;
    wire(&message, sequence, &[])
}

/// `HandlerRezObject` (`LLClientView.cs` 9197–9208): the zero `FromTaskID`
/// path posts one `RezObject` carrying the packet's item, group, ray and
/// selection. The group passes through as the packet sent it: the pin's
/// handler zeroes a non-member group, and Ferroan's frame answers
/// `IsGroupMember` from the login rights at the same place it places the
/// object. A non-zero `FromTaskID` rezzes from a prim's inventory, which has
/// no Ferroan path yet and posts nothing.
#[tokio::test]
async fn the_rez_object_packet_posts_the_inventory_rez() {
    let expect = identity(Uuid::from_u128(1));
    let calls: Arc<Mutex<Vec<crate::circuit::InventoryRez>>> = Arc::default();
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    state.login_scene = Some({
        let calls = Arc::clone(&calls);
        Arc::new(move |_agent, call| {
            let mut calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
            if let SceneCall::RezObject(rez) = call {
                calls.push(rez);
            }
            Ok(SceneReply::Applied).into()
        })
    });

    let item_id = Uuid::from_u128(0x40);
    let group = Uuid::from_u128(0x41);
    handle_packet(
        &mut state,
        &io,
        &expect,
        &rez_packet(&expect, item_id, group, Uuid::nil(), true),
    )
    .await;
    // A prim-inventory rez posts nothing.
    handle_packet(
        &mut state,
        &io,
        &expect,
        &rez_packet(&expect, item_id, Uuid::nil(), Uuid::from_u128(0x42), false),
    )
    .await;

    let calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(calls.len(), 1, "only the zero FromTaskID posts");
    assert_eq!(
        calls[0],
        crate::circuit::InventoryRez {
            item_id,
            group,
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::from_u128(0xaa),
            ray_end_is_intersection: true,
            rez_selected: true,
        }
    );
}

/// `HandlerImprovedInstantMessage` (`LLClientView.cs` 9126–9149) reads the
/// message off the packet and hands it to whatever the sender's client
/// subscribed; `InventoryTransferModule.OnNewClient` subscribes one (125–129),
/// and only the `InventoryOffered` dialog has a Ferroan path — the module's
/// other dialogs fall through its `switch` and post nothing. The two text
/// fields are read differently (9132–9133): the name with `Util.FieldToString`
/// — the last byte goes, then the cut at the first NUL, CR or LF, and a field
/// with any byte outside printable ASCII, tab, CR, LF or NUL becomes a hex
/// dump of the whole field (`Util.cs` 1680-1740) — and the message with
/// `Utils.BytesToString`, which keeps an embedded one and drops one trailing
/// one.
#[tokio::test]
async fn an_inventory_offer_packet_posts_the_scene_call() {
    let expect = identity(Uuid::from_u128(1));
    let calls: Arc<Mutex<Vec<ferroan_scene::inventory_transfer::OfferPacket>>> = Arc::default();
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    state.login_scene = Some({
        let calls = Arc::clone(&calls);
        Arc::new(move |_agent, call| {
            let mut calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
            if let SceneCall::InventoryOffer(offer) = call {
                calls.push(offer);
            }
            Ok(SceneReply::Applied).into()
        })
    });

    let recipient = Uuid::from_u128(0x625_0002);
    let item = Uuid::from_u128(0x625_0040);
    let mut bucket = vec![0u8; 17];
    bucket[0] = 6; // AssetType.Object
    bucket[1..].copy_from_slice(item.as_bytes());
    // Each packet carries its own sequence: a reliable packet whose sequence
    // the circuit has already noted is dropped as a resend (circuit.rs 2149).
    // Both packets below carried 1, so the second was dropped by that rule and
    // never reached the dialog gate this test exists to pin.
    let mut sequence = 1;
    let mut offer_packet = |dialog: u8, name: &[u8], message: &[u8]| {
        let mut packet = ferroan_protocol::msgs::ImprovedInstantMessage::default();
        packet.agent_data.agent_id = expect.agent_id;
        packet.agent_data.session_id = expect.session_id;
        packet.message_block.to_agent_id = recipient;
        packet.message_block.region_id = expect.region_id;
        packet.message_block.position = glam::Vec3::new(120.0, 130.0, 25.0);
        packet.message_block.dialog = dialog;
        packet.message_block.from_agent_name = name.to_vec();
        packet.message_block.message = message.to_vec();
        packet.message_block.binary_bucket = bucket.clone();
        let bytes = wire(&packet, sequence, &[]);
        sequence += 1;
        bytes
    };

    // The offer, then a dialog the module routes elsewhere.
    handle_packet(
        &mut state,
        &io,
        &expect,
        &offer_packet(4, b"Giver\0Resident\0\0", b"here\0you go\0"),
    )
    .await;
    handle_packet(
        &mut state,
        &io,
        &expect,
        &offer_packet(5, b"Giver\0", b"hello\0"),
    )
    .await;

    let calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(calls.len(), 1, "only InventoryOffered posts");
    assert_eq!(calls[0].recipient, recipient);
    assert_eq!(
        calls[0].from_name, "Giver",
        "FieldToString drops the last byte, then cuts at the first NUL"
    );
    assert_eq!(
        calls[0].message, "here\0you go",
        "BytesToString keeps an embedded NUL and drops one trailing one"
    );
    assert_eq!(calls[0].position, [120.0, 130.0, 25.0]);
    assert!(!calls[0].from_group);
    assert_eq!(calls[0].bucket, bucket, "the bucket passes through whole");
}

/// The name read the way `Util.FieldToString` reads it, through the real path:
/// a packet through `handle_packet` to the posted `OfferPacket`. The three
/// inputs the review of Q625 named — a non-ASCII name, an embedded LF, an
/// unterminated name — plus the printable branch's other edges. The pin's own
/// output for these is recorded in `fixtures/give/cases.json`'s `fieldToString`
/// block and compared by
/// `the_recorded_field_to_string_is_the_pinned_decoder` in
/// `crates/ferroan-scene/src/inventory_transfer.rs`; this test is the circuit's
/// wiring to that function, and `an_inventory_offer_packet_posts_the_scene_call`
/// above is the dialog gate.
#[tokio::test]
async fn the_offer_name_takes_field_to_string() {
    let expect = identity(Uuid::from_u128(1));
    let calls: Arc<Mutex<Vec<ferroan_scene::inventory_transfer::OfferPacket>>> = Arc::default();
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    state.login_scene = Some({
        let calls = Arc::clone(&calls);
        Arc::new(move |_agent, call| {
            let mut calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
            if let SceneCall::InventoryOffer(offer) = call {
                calls.push(offer);
            }
            Ok(SceneReply::Applied).into()
        })
    });

    let recipient = Uuid::from_u128(0x625_0002);
    let mut bucket = vec![0u8; 17];
    bucket[0] = 6; // AssetType.Object
    bucket[1..].copy_from_slice(Uuid::from_u128(0x625_0040).as_bytes());
    // Each packet carries its own sequence: a reliable packet whose sequence
    // the circuit has already noted is dropped as a resend (circuit.rs 2149).
    let mut sequence = 1;
    let mut offer_packet = |name: &[u8]| {
        let mut packet = ferroan_protocol::msgs::ImprovedInstantMessage::default();
        packet.agent_data.agent_id = expect.agent_id;
        packet.agent_data.session_id = expect.session_id;
        packet.message_block.to_agent_id = recipient;
        packet.message_block.region_id = expect.region_id;
        packet.message_block.dialog = 4;
        packet.message_block.from_agent_name = name.to_vec();
        packet.message_block.message = b"here\0you go\0".to_vec();
        packet.message_block.binary_bucket = bucket.clone();
        let bytes = wire(&packet, sequence, &[]);
        sequence += 1;
        bytes
    };

    // (input bytes, the string FieldToString returns for them).
    let cases: &[(&[u8], &str)] = &[
        // The printable branch: the last byte goes whatever it is.
        (b"Fixture Sender\0", "Fixture Sender"),
        (b"Giver", "Give"),
        // The cut at the first NUL, CR or LF.
        (b"Giver\nX\0", "Giver"),
        (b"a\rb", "a"),
        (b"ab\0cd\0", "ab"),
        (b"\0", ""),
        (b"", ""),
        // The hex-dump branch: a non-ASCII name dumps the whole field.
        (
            "Zoë Resident\0".as_bytes(),
            "5A 6F C3 AB 20 52 65 73 69 64 65 6E 74 00       Zo.. Resident.",
        ),
    ];
    for (name, expected) in cases {
        calls
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
        handle_packet(&mut state, &io, &expect, &offer_packet(name)).await;
        let calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
        assert_eq!(calls.len(), 1, "{expected:?}: the offer posts");
        assert_eq!(
            calls[0].from_name, *expected,
            "{name:?}: the name FieldToString returns"
        );
    }
}

/// The offer's message is the second of the two inbound text reads
/// `HandlerImprovedInstantMessage` makes (`LLClientView.cs` 9132-9133): the
/// name through `Util.FieldToString`, which `the_offer_name_takes_field_to_string`
/// above and the recording's `fieldToString` block pin, and the message through
/// `Utils.BytesToString`. Every expected value in this table was read off
/// `OpenMetaverse.Utils.BytesToString(byte[])` — `OpenMetaverse.Types.dll`, the
/// assembly 9133 reads through — by running the pin over the input, so the
/// expectation is the C#'s and not `message_str`'s own answer. The two-trailing-
/// NUL case is what separates the pin dropping exactly one trailing NUL from
/// dropping all of them, and the `0xFF` case separates its lossy decode from one
/// that rejects or truncates invalid UTF-8. The expectation is not only this
/// table: `fixtures/give/cases.json`'s `bytesToString` block is what
/// `tools/give-oracle` records from the pin's own `Utils.BytesToString` over the
/// same ten inputs, and the test compares the packet it posts against that
/// recorded value. The table stays as the wiring check beside it and is asserted
/// equal to the recording, so neither side can drift from the pin alone.
#[tokio::test]
async fn the_offer_message_takes_the_pins_bytes_to_string() {
    let expect = identity(Uuid::from_u128(1));
    let calls: Arc<Mutex<Vec<ferroan_scene::inventory_transfer::OfferPacket>>> = Arc::default();
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    state.login_scene = Some({
        let calls = Arc::clone(&calls);
        Arc::new(move |_agent, call| {
            let mut calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
            if let SceneCall::InventoryOffer(offer) = call {
                calls.push(offer);
            }
            Ok(SceneReply::Applied).into()
        })
    });

    let recipient = Uuid::from_u128(0x625_0002);
    let mut bucket = vec![0u8; 17];
    bucket[0] = 6; // AssetType.Object
    bucket[1..].copy_from_slice(Uuid::from_u128(0x625_0040).as_bytes());
    // Each packet carries its own sequence: a reliable packet whose sequence
    // the circuit has already noted is dropped as a resend (circuit.rs 2149).
    let mut sequence = 1;
    let mut offer_packet = |message: &[u8]| {
        let mut packet = ferroan_protocol::msgs::ImprovedInstantMessage::default();
        packet.agent_data.agent_id = expect.agent_id;
        packet.agent_data.session_id = expect.session_id;
        packet.message_block.to_agent_id = recipient;
        packet.message_block.region_id = expect.region_id;
        packet.message_block.dialog = 4;
        packet.message_block.from_agent_name = b"Giver\0".to_vec();
        packet.message_block.message = message.to_vec();
        packet.message_block.binary_bucket = bucket.clone();
        let bytes = wire(&packet, sequence, &[]);
        sequence += 1;
        bytes
    };

    // (input bytes, the string Utils.BytesToString returns for them). Every
    // one of these is asserted equal to the recording's `bytesToString` block
    // below, and the packet posted through `handle_packet` is asserted against
    // the same block, so the table cannot drift from the pin on its own and the
    // probe that produced it is not needed to re-check it.
    let cases: &[(&[u8], &str)] = &[
        // No trailing NUL: the field is the text.
        (b"plain", "plain"),
        // Empty, and a lone NUL: that one NUL is the terminator, so both decode
        // to the empty string.
        (b"", ""),
        (b"\0", ""),
        // An embedded NUL is kept, and with no trailing one nothing is dropped.
        (b"ab\0cd", "ab\0cd"),
        // The fixture's own message: embedded NUL kept, one trailing NUL dropped.
        (b"here\0you go\0", "here\0you go"),
        // TWO trailing NULs: the pin drops exactly one and the other stays, so a
        // port that stripped every trailing NUL answers "here\0you go" and fails.
        (b"here\0you go\0\0", "here\0you go\0"),
        (b"trailing\0", "trailing"),
        // A leading NUL is just an embedded one: kept, the trailing one dropped.
        (b"\0lead\0", "\0lead"),
        // 0xFF is not valid UTF-8: the decode is lossy and replaces it with
        // U+FFFD rather than rejecting or truncating the field.
        (b"a\xFFb\0", "a\u{FFFD}b"),
        // A multi-byte character survives the UTF-8 decode and the trailing NUL
        // still drops.
        ("é\0".as_bytes(), "é"),
    ];
    // The pin's own decode as tools/give-oracle recorded it. The key is the
    // input's hex, so a recording field and a table entry are the same input and
    // nothing has to agree by position; the recording carries the output as UTF-8
    // hex because the decode is not always valid JSON text (U+FFFD, a kept NUL).
    let recorded: serde_json::Value =
        serde_json::from_str(include_str!("../../../fixtures/give/cases.json"))
            .expect("the give fixture parses");
    let fields = recorded["bytesToString"]["fields"]
        .as_array()
        .expect("the recording carries the block's fields");
    assert_eq!(
        fields.len(),
        cases.len(),
        "the recording covers every input driven"
    );
    let mut by_hex: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for field in fields {
        let hex = field["hex"]
            .as_str()
            .expect("each field carries its input hex");
        let out_hex = field["output"]
            .as_str()
            .expect("each field carries its output hex");
        let bytes: Vec<u8> = out_hex
            .as_bytes()
            .chunks(2)
            .map(|pair| {
                let s = std::str::from_utf8(pair).expect("the hex is ascii");
                u8::from_str_radix(s, 16).expect("valid hex")
            })
            .collect();
        let prior = by_hex.insert(
            hex.to_owned(),
            String::from_utf8(bytes).expect("the pin's decode is UTF-8"),
        );
        assert!(
            prior.is_none(),
            "the recording names one input twice: {hex}"
        );
    }
    for (message, expected) in cases {
        let key: String = message.iter().map(|b| format!("{b:02X}")).collect();
        let pinned = by_hex
            .get(&key)
            .unwrap_or_else(|| panic!("the recording has no field for {message:?}"));
        assert_eq!(
            *expected, *pinned,
            "{message:?}: the table is the pin's recorded decode"
        );
        calls
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clear();
        handle_packet(&mut state, &io, &expect, &offer_packet(message)).await;
        let calls = calls.lock().unwrap_or_else(|poison| poison.into_inner());
        assert_eq!(calls.len(), 1, "{expected:?}: the offer posts");
        assert_eq!(
            calls[0].message, *pinned,
            "{message:?}: the message the packet carries is what the pin decodes"
        );
    }
}

/// The captured server datagram of an `ImprovedInstantMessage` the pin sent
/// (`fixtures/trailing/`, redacted, 191 bytes). Its ten-byte header is the one
/// `LLClientView.SendInstantMessage` copies: reliable, zero-code skipped, and
/// message number 254 low.
const TRAILING_INSTANT_MESSAGE: &[u8] =
    include_bytes!("../../../fixtures/trailing/improved-instant-message.bin");

/// Q625: the rewritten offer leaves as a reliable and **unencoded** 254,
/// against the template's `Zerocoded`. `SendInstantMessage` does not use the
/// packet pool: it copies a fixed ten-byte header (`ImprovedInstantMessageHeader`,
/// `LLClientView.cs` 1160–1165, whose comment at 1161 reads "not doing spec
/// zeroencode on this") and writes the body after it. The typed encoder follows
/// the template and would set both bits, so `im_payload` takes the coding off
/// it; this test is what keeps that override from being dropped, and the
/// captured datagram is what says the header is right.
#[tokio::test]
async fn the_instant_message_leaves_reliable_and_unencoded() {
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    let io = FakeIo::default();
    let mut message = ferroan_protocol::msgs::ImprovedInstantMessage::default();
    message.agent_data.agent_id = Uuid::from_u128(1);
    message.message_block.to_agent_id = Uuid::from_u128(2);
    message.message_block.dialog = ferroan_scene::inventory_transfer::DIALOG_INVENTORY_OFFERED;
    message.message_block.binary_bucket = vec![6u8; 17];

    // The template's own answer sets both bits, which is what the override is
    // for: without it this datagram differs from the capture at byte 0.
    let templated = encode_payload(&message).unwrap();
    assert!(
        matches!(templated.coding, Coding::Zero),
        "the template marks the message zerocoded"
    );

    let payload = im_payload(&message).unwrap();
    assert!(
        matches!(payload.coding, Coding::Plain),
        "the pin's hand-built header carries no zero coding"
    );
    assert!(payload.reliable);
    assert_eq!(payload.bytes, templated.bytes, "only the coding differs");

    let payload_len = payload.bytes.len();
    state
        .send_payload(&io, peer(), payload, true)
        .await
        .unwrap();
    let raw = io
        .sent
        .lock()
        .unwrap()
        .first()
        .cloned()
        .expect("the datagram");
    let captured = TRAILING_INSTANT_MESSAGE;
    assert!(
        raw.len() > ferroan_protocol::packet::HEADER_SIZE,
        "the header and a body"
    );
    assert_eq!(raw[0], 0x40, "reliable and not zero-coded");
    assert_eq!(raw[0], captured[0], "the capture's own flag byte");
    assert_eq!(
        &raw[5..10],
        &captured[5..10],
        "the extra byte and message 254"
    );
    assert_eq!(
        raw[0] & ferroan_protocol::PacketFlags::ZEROCODED,
        0,
        "the packet class's zero coding does not apply"
    );
    assert_ne!(raw[0] & ferroan_protocol::PacketFlags::RELIABLE, 0);
    // The datagram is the LLUDP header over the typed encoding. The capture's
    // own 191 bytes are a different message — its name, its text and its bucket
    // are longer than this one's — so what is compared against it here is the
    // flag byte and the extra-header byte over message 254. The body is not
    // pinned here: `im_payload` is `encode_payload` with the coding overridden,
    // so `payload.bytes == templated.bytes` above compares one encoder's output
    // against itself, and the length below only pins that the framing adds the
    // header and nothing else. The body is pinned elsewhere, and re-encoded
    // rather than only decoded. `ferroan-protocol`'s
    // `estate_block::a_default_message_writes_the_four_bytes_csharp_writes`
    // copies the captured C# message's fields into a default one — which is how
    // `instant_message` leaves `estate_block` and `omitted_trailing_blocks` —
    // and asserts the re-encoding is the captured bytes, so those two fields are
    // held to what the pin writes at 1246-1251 and nothing after them. Its
    // `the_captured_csharp_im_reads_estate_id_zero` and
    // `trailing_capture::captured_csharp_im_keeps_its_estate_block_and_nothing_after_it`
    // re-encode the same capture whole,
    // `estate_block::a_library_body_without_the_block_keeps_it_absent` re-encodes
    // `fixtures/oracle/packet/ImprovedInstantMessage.bin` (127 bytes, flag byte
    // `0x40`) and `oracle_fixtures::every_packet_matches_openmetaverse` re-encodes
    // all 478 packet fixtures beside it.
    assert_eq!(
        raw.len(),
        ferroan_protocol::packet::HEADER_SIZE + payload_len,
        "the header over the message number and the body"
    );
}

/// Q625, the other half of the same packet: the arm of `take_avatar_packets` that
/// builds it, driven through the circuit rather than through the function it calls.
/// The test above pins `im_payload` against the capture, but it calls `im_payload`
/// and `send_payload` directly, so it would still pass if `circuit.rs`'s arm asked
/// `encode_payload` instead -- and `encode_payload` follows the template, which
/// marks message 254 `Zerocoded` and sets `reliable` on every payload it builds
/// (`circuit.rs` 3453-3458), so the byte it would write is 0xC0 -- `ZEROCODED`
/// 0x80 over `RELIABLE` 0x40, `packet.rs` 82-83 -- where the pin's hand-built
/// header writes 0x40. The 0x60 this comment carried before is not a byte
/// either path writes: 0x60 is `RELIABLE` over `RESENT`, and `RESENT` is the
/// retry flag the header writer sets only for a resent packet
/// (`packet.rs` 336-341). Nothing else in the workspace can catch that
/// substitution:
/// `AvatarPacket::InstantMessage` is constructed in one place only, the region's
/// feed adapter at `main.rs` 2688-2689, which is production code, and the feed
/// adapters in this file queue `Animations`, `EconomyData`, `MoneyBalanceReply`,
/// `PayPriceReply` and `Health`. This is the test that fails on it. The Health arm
/// has the same shape at `the_health_packet_leaves_the_outbox_as_the_captured_packet`,
/// and this is the one arm of the drain whose coder is not the template's.
#[tokio::test]
async fn the_drain_sends_the_instant_message_unencoded() {
    use ferroan_protocol::Msg;
    use ferroan_protocol::msgs::ImprovedInstantMessage;

    let mut message = ImprovedInstantMessage::default();
    message.agent_data.agent_id = Uuid::from_u128(1);
    message.message_block.to_agent_id = Uuid::from_u128(2);
    message.message_block.dialog = ferroan_scene::inventory_transfer::DIALOG_INVENTORY_OFFERED;
    message.message_block.binary_bucket = vec![6u8; 17];

    // The template's own answer, taken before the message moves into the feed. It
    // sets both bits, which is what the arm overrides, so the byte asserted below
    // is a difference and not a default.
    let templated = encode_payload(&message).unwrap();
    assert!(
        matches!(templated.coding, Coding::Zero),
        "the template marks the message zerocoded, so the arm's coding is a choice"
    );

    let source = Arc::new(BlockFeed::default());
    source
        .packets
        .lock()
        .unwrap()
        .push(crate::AvatarPacket::InstantMessage(Box::new(message)));
    let arrival = ArrivalConfig {
        updates: Some(crate::EntityFeed {
            updates: source,
            wake: Arc::new(Notify::new()),
        }),
        ..ArrivalConfig::default()
    };
    let mut state = State::new(captured_config(), arrival);
    state.peer = Some(peer());
    let io = FakeIo::default();
    // No throttle priming here, unlike the Health test above: `drain_task` spends the
    // task budget itself, and a test that spends it first leaves the packet in
    // `pending_task` rather than on the socket. This test wants the socket.
    state.maintain(&io).await.unwrap();

    // The datagram that reached the socket, found by its message number rather than
    // by position: `maintain` also flushes acknowledgements, a ping and the initial
    // land pass, so the instant message is not the first thing written. A datagram
    // is what `parse_packet` takes, not a packet body -- `state.pending_task` holds
    // bodies and `io.sent` holds headers over them.
    let sent = io.sent.lock().unwrap().clone();
    let ours: Vec<Vec<u8>> = sent
        .iter()
        .filter(|d| parse_packet(d).is_ok_and(|p| p.id == <ImprovedInstantMessage as Msg>::ID))
        .cloned()
        .collect();
    assert_eq!(
        ours.len(),
        1,
        "exactly one instant message reached the socket"
    );
    let raw = &ours[0];
    let packet = parse_packet(raw).unwrap();
    assert!(
        raw.len() > ferroan_protocol::packet::HEADER_SIZE,
        "the header and a body"
    );
    assert_eq!(raw[0], 0x40, "reliable and not zero-coded");
    assert_eq!(
        raw[0], TRAILING_INSTANT_MESSAGE[0],
        "the capture's own flag byte"
    );
    assert!(
        packet.reliable(),
        "`SendInstantMessage` writes a reliable packet"
    );
    assert_eq!(
        packet.flags & ferroan_protocol::PacketFlags::ZEROCODED,
        0,
        "the packet class's zero coding does not apply"
    );
    // The body is not re-compared here. The test above compares `im_payload`'s bytes
    // against the template's own answer and its fields against the capture's, and
    // what this arm chooses is the coding: the one byte the capture fixes and the
    // one the template gets wrong.
}

/// The `AgentSetAppearance` datagrams the viewer-bakes oracle recorded from
/// the pinned C# (`tools/viewer-bakes-oracle`, Pin10): a baked texture entry
/// on faces 8..=11 with a repeat on face 8, and the same packet with an
/// empty texture entry — a size and slider change with no bake. Fed through
/// `State`, each reaches the frame as one `SceneCall::SetAppearance`
/// carrying the packet's size triple, its visual-parameter bytes and its
/// texture-entry bytes, which is what `HandlerAgentSetAppearance`
/// (`LLClientView.cs` 9332) reads: `AgentData.Size`, the `VisualParam` list
/// and the `ObjectData.TextureEntry` payload. `SerialNum` is not read and
/// `WearableData` is not ported (docs/found/Q52.md).
#[tokio::test(start_paused = true)]
async fn an_agent_set_appearance_packet_is_forwarded_to_the_frame() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/viewer-bakes/cases.json"
    ))
    .unwrap();
    let section = &serde_json::from_str::<serde_json::Value>(&text).unwrap()["set_appearance"];
    let unhex = |hex: &str| -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
            .collect()
    };
    let pinned = unhex(section["packet_hex"].as_str().unwrap());
    let bare = unhex(section["packet_bare_hex"].as_str().unwrap());

    let sink: Arc<Mutex<Vec<ferroan_scene::set_appearance::SetAppearanceInput>>> =
        Arc::new(Mutex::new(Vec::new()));
    let recorder = {
        let sink = Arc::clone(&sink);
        Arc::new(move |_agent: Uuid, call: SceneCall| {
            if let SceneCall::SetAppearance(input) = call {
                sink.lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .push(input);
            }
            SceneAnswer::Ready(Ok(SceneReply::Applied))
        }) as LoginScene
    };
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    state.login_scene = Some(recorder);
    let io = FakeIo::default();
    let expect = identity(Uuid::from_u128(1));
    handle_packet(&mut state, &io, &expect, &pinned).await;
    handle_packet(&mut state, &io, &expect, &bare).await;

    let got = sink.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(got.len(), 2, "one post per packet");
    let size: [f32; 3] = section["size"]
        .as_array()
        .unwrap()
        .iter()
        .map(|axis| axis.as_f64().unwrap() as f32)
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let params: Vec<u8> = section["visual_params"]
        .as_array()
        .unwrap()
        .iter()
        .map(|param| param.as_u64().unwrap() as u8)
        .collect();
    for (index, input) in got.iter().enumerate() {
        assert_eq!(input.size, size, "case {index}: the size triple");
        assert_eq!(
            input.visual_params, params,
            "case {index}: the visual parameters"
        );
    }
    assert_eq!(
        got[0].texture_entry,
        unhex(section["incoming_hex"].as_str().unwrap()),
        "case 0: the baked entry reaches the frame as sent"
    );
    assert!(
        got[1].texture_entry.is_empty(),
        "case 1: a packet with no texture entry forwards none"
    );
}

/// A full `region.scene-inbound` must not lose the bake. C#'s
/// `HandlerAgentSetAppearance` (`LLClientView.cs` 9332) invokes
/// `OnSetAppearance` from the packet handler and has no refusal path, and a
/// viewer sends `AgentSetAppearance` once per bake and does not resend it — so
/// a dropped post leaves the avatar grey or as Ruth until the next outfit
/// change. The circuit therefore keeps the latest post, as it keeps
/// `always_run` and `pending_update` (D39), and `maintain` sends it again. The
/// datagram is the viewer-bakes fixture's recorded packet, so what survives the
/// refusal is the entry C# puts on the wire.
#[tokio::test(start_paused = true)]
async fn a_refused_set_appearance_is_kept_and_posted_by_maintenance() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/viewer-bakes/cases.json"
    ))
    .unwrap();
    let section = &serde_json::from_str::<serde_json::Value>(&text).unwrap()["set_appearance"];
    let unhex = |hex: &str| -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
            .collect()
    };
    let pinned = unhex(section["packet_hex"].as_str().unwrap());
    let entry = unhex(section["incoming_hex"].as_str().unwrap());
    assert!(
        !entry.is_empty(),
        "the recorded entry is the one under test"
    );

    let posted: Arc<Mutex<Vec<ferroan_scene::set_appearance::SetAppearanceInput>>> =
        Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let recorder = {
        let posted = Arc::clone(&posted);
        let calls = Arc::clone(&calls);
        Arc::new(move |_agent: Uuid, call: SceneCall| {
            if let SceneCall::SetAppearance(input) = call {
                posted
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .push(input);
            }
            // The first post meets the full inbound queue and is refused; the
            // retry from `maintain` is taken.
            if calls.fetch_add(1, Ordering::Relaxed) == 0 {
                Err(crate::circuit::SceneRefused).into()
            } else {
                Ok(SceneReply::Applied).into()
            }
        }) as LoginScene
    };
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    state.login_scene = Some(recorder);
    let io = FakeIo::default();
    let expect = identity(Uuid::from_u128(1));
    handle_packet(&mut state, &io, &expect, &pinned).await;

    let held = state
        .pending_set_appearance
        .as_ref()
        .expect("the refused post is kept, not dropped");
    assert_eq!(held.0, expect.agent_id, "the post is this circuit's agent");
    assert_eq!(
        held.1.texture_entry, entry,
        "the kept post carries the recorded baked entry"
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        1,
        "the refused post was attempted once"
    );

    state.maintain(&io).await.unwrap();
    assert!(
        state.pending_set_appearance.is_none(),
        "the frame took the retry, so nothing is held"
    );
    assert_eq!(
        calls.load(Ordering::Relaxed),
        2,
        "one refusal and one retry"
    );
    let got = posted.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(
        got.len(),
        2,
        "the refusal and the retry both reached the frame"
    );
    for (index, input) in got.iter().enumerate() {
        assert_eq!(
            input.texture_entry, entry,
            "post {index}: the same recorded entry both times"
        );
    }
}

/// D39 keeps "the latest only", so a second `AgentSetAppearance` while the
/// first is still refused replaces it: the circuit holds one post per agent,
/// not a queue that grows with every outfit change. The fixture's two recorded
/// datagrams differ in their texture entry — the baked one and the bare one a
/// size-and-slider change sends — so the replacement is observable.
#[tokio::test(start_paused = true)]
async fn a_second_refused_set_appearance_replaces_the_first() {
    let text = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/viewer-bakes/cases.json"
    ))
    .unwrap();
    let section = &serde_json::from_str::<serde_json::Value>(&text).unwrap()["set_appearance"];
    let unhex = |hex: &str| -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).unwrap())
            .collect()
    };
    let baked = unhex(section["packet_hex"].as_str().unwrap());
    let bare = unhex(section["packet_bare_hex"].as_str().unwrap());
    let entry = unhex(section["incoming_hex"].as_str().unwrap());
    assert_ne!(
        section["packet_hex"].as_str(),
        section["packet_bare_hex"].as_str(),
        "the two recorded datagrams are different packets"
    );

    let posted: Arc<Mutex<Vec<Vec<u8>>>> = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let recorder = {
        let posted = Arc::clone(&posted);
        let calls = Arc::clone(&calls);
        Arc::new(move |_agent: Uuid, call: SceneCall| {
            if let SceneCall::SetAppearance(input) = call {
                posted
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .push(input.texture_entry);
            }
            // The queue stays full for both packets, so neither post lands and
            // both have to be held; the retry from `maintain` is taken.
            if calls.fetch_add(1, Ordering::Relaxed) < 2 {
                Err(crate::circuit::SceneRefused).into()
            } else {
                Ok(SceneReply::Applied).into()
            }
        }) as LoginScene
    };
    let mut state = State::new(captured_config(), ArrivalConfig::default());
    state.peer = Some(peer());
    state.login_scene = Some(recorder);
    let io = FakeIo::default();
    let expect = identity(Uuid::from_u128(1));
    handle_packet(&mut state, &io, &expect, &baked).await;
    assert_eq!(
        state
            .pending_set_appearance
            .as_ref()
            .unwrap()
            .1
            .texture_entry,
        entry,
        "the baked post is held first"
    );
    handle_packet(&mut state, &io, &expect, &bare).await;
    let held = state
        .pending_set_appearance
        .clone()
        .expect("the second post is held");
    assert_eq!(
        held.1.texture_entry,
        Vec::<u8>::new(),
        "the latest post replaced the baked one: one slot, not a queue"
    );

    state.maintain(&io).await.unwrap();
    assert!(
        state.pending_set_appearance.is_none(),
        "the retry landed, so nothing is held"
    );
    // Three posts reached the frame: the refused baked one, the refused bare
    // one, and the retry — which carries the bare entry, the latest. The
    // baked entry is never retried, so a queue of both would post it too.
    let expected = vec![entry, Vec::new(), Vec::new()];
    let got = posted.lock().unwrap_or_else(|poison| poison.into_inner());
    assert_eq!(&*got, &expected, "only the latest post is ever retried");
}

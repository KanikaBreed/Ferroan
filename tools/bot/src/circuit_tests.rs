// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The circuit against a local socket standing in for the region.

use super::*;
use ferroan_protocol::msgs::{ChatFromViewer, UseCircuitCode};
use ferroan_protocol::{IncomingPacket, parse_packet, str_field};

const RELIABLE: u8 = PacketFlags::RELIABLE;
const RESENT: u8 = PacketFlags::RELIABLE | PacketFlags::RESENT;

async fn pair() -> (Circuit, UdpSocket) {
    let region = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let circuit = Circuit::bind(region.local_addr().unwrap()).await.unwrap();
    (circuit, region)
}

async fn next(region: &UdpSocket) -> IncomingPacket {
    let mut buf = [0u8; 8192];
    let (len, _) = tokio::time::timeout(Duration::from_secs(2), region.recv_from(&mut buf))
        .await
        .expect("no datagram")
        .unwrap();
    parse_packet(&buf[..len]).unwrap()
}

async fn nothing(region: &UdpSocket) {
    let mut buf = [0u8; 8192];
    let waited = tokio::time::timeout(Duration::from_millis(100), region.recv_from(&mut buf)).await;
    assert!(waited.is_err(), "unexpected datagram");
}

#[tokio::test]
async fn every_send_takes_the_next_sequence() {
    let (mut circuit, region) = pair().await;
    let first = circuit
        .send(&UseCircuitCode::default(), true)
        .await
        .unwrap();
    let second = circuit
        .send(&UseCircuitCode::default(), false)
        .await
        .unwrap();
    assert_eq!((first, second), (1, 2));
    let packet = next(&region).await;
    assert_eq!((packet.sequence, packet.flags & RESENT), (1, RELIABLE));
    assert_eq!(packet.id, UseCircuitCode::ID);
    let packet = next(&region).await;
    assert_eq!((packet.sequence, packet.flags & RESENT), (2, 0));
    assert!(circuit.is_unacked(1));
    assert!(!circuit.is_unacked(2));
    assert_eq!(circuit.sent_datagram()[1..5], 2u32.to_be_bytes());
}

#[tokio::test]
async fn a_reliable_packet_is_resent_with_its_sequence_after_four_seconds() {
    let (mut circuit, region) = pair().await;
    let start = Instant::now();
    let sequence = circuit
        .send(&UseCircuitCode::default(), true)
        .await
        .unwrap();
    next(&region).await;
    circuit.tick_at(start + Duration::from_millis(3_900)).await;
    nothing(&region).await;
    circuit.tick_at(start + Duration::from_millis(4_100)).await;
    let resend = next(&region).await;
    assert_eq!(resend.sequence, sequence);
    assert_eq!(resend.flags & RESENT, RESENT);
    // A resend does not take a new sequence.
    assert_eq!(
        circuit
            .send(&UseCircuitCode::default(), false)
            .await
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn an_ack_in_a_received_header_or_packet_ack_clears_the_window() {
    let (mut circuit, _region) = pair().await;
    let a = circuit
        .send(&UseCircuitCode::default(), true)
        .await
        .unwrap();
    let b = circuit
        .send(&UseCircuitCode::default(), true)
        .await
        .unwrap();
    assert_eq!(circuit.unacked_count(), 2);
    assert!(circuit.on_receive(0, 50, &[a]));
    assert_eq!(circuit.unacked_count(), 1);
    circuit.ack_received([b]);
    assert_eq!(circuit.unacked_count(), 0);
}

#[tokio::test]
async fn a_processed_reliable_packet_is_acked_again_and_not_processed_twice() {
    let (mut circuit, region) = pair().await;
    assert!(circuit.on_receive(RELIABLE, 9, &[]));
    circuit.accept(RELIABLE, 9);
    assert!(!circuit.on_receive(RESENT, 9, &[]));
    circuit.flush_acks().await;
    let ack: PacketAck = next(&region).await.decode().unwrap();
    let ids: Vec<u32> = ack.packets.iter().map(|block| block.id).collect();
    assert_eq!(ids, [9, 9]);
}

#[tokio::test]
async fn an_undecoded_packet_is_not_acked_and_its_resend_is_processed() {
    let (mut circuit, region) = pair().await;
    assert!(circuit.on_receive(RELIABLE, 4, &[]));
    circuit.flush_acks().await;
    nothing(&region).await;
    assert!(circuit.on_receive(RESENT, 4, &[]));
    circuit.accept(RESENT, 4);
    circuit.flush_acks().await;
    let ack: PacketAck = next(&region).await.decode().unwrap();
    assert_eq!(ack.packets.len(), 1);
}

#[tokio::test]
async fn an_unreliable_packet_is_not_acked() {
    let (mut circuit, region) = pair().await;
    assert!(circuit.on_receive(0, 3, &[]));
    circuit.accept(0, 3);
    assert!(circuit.on_receive(0, 3, &[]));
    circuit.flush_acks().await;
    nothing(&region).await;
}

#[tokio::test]
async fn waiting_acks_ride_on_the_next_datagram() {
    let (mut circuit, region) = pair().await;
    circuit.accept(RELIABLE, 7);
    circuit.accept(RELIABLE, 8);
    circuit
        .send(&UseCircuitCode::default(), false)
        .await
        .unwrap();
    let packet = next(&region).await;
    assert_eq!(packet.acks, [7, 8]);
    assert_ne!(packet.flags & PacketFlags::ACK, 0);
    circuit.flush_acks().await;
    nothing(&region).await;
}

#[tokio::test]
async fn acks_leave_in_a_packet_ack_within_a_hundred_milliseconds() {
    let (mut circuit, region) = pair().await;
    circuit.accept(RELIABLE, 11);
    let queued = Instant::now();
    circuit.tick_at(queued).await;
    nothing(&region).await;
    circuit.tick_at(queued + ACK_DELAY).await;
    let packet = next(&region).await;
    assert_eq!(packet.id, PacketAck::ID);
    assert_eq!(packet.flags & RESENT, 0);
    // The ack took a sequence of its own.
    assert_eq!(packet.sequence, 1);
    let ack: PacketAck = packet.decode().unwrap();
    assert_eq!(ack.packets[0].id, 11);
}

#[tokio::test]
async fn ten_waiting_acks_are_flushed_at_once() {
    let (mut circuit, region) = pair().await;
    for sequence in 0..ACK_BATCH as u32 {
        circuit.accept(RELIABLE, 100 + sequence);
    }
    circuit.tick().await;
    let ack: PacketAck = next(&region).await.decode().unwrap();
    assert_eq!(ack.packets.len(), ACK_BATCH);
}

#[tokio::test]
async fn one_packet_ack_lists_at_most_255_ids_and_carries_the_rest() {
    let (mut circuit, region) = pair().await;
    for sequence in 0..300 {
        circuit.accept(RELIABLE, 1_000 + sequence);
    }
    circuit.flush_acks().await;
    // The rest ride on that datagram as appended acks, as on any other.
    let packet = next(&region).await;
    let ack: PacketAck = packet.decode().unwrap();
    assert_eq!((ack.packets.len(), packet.acks.len()), (255, 45));
    assert_eq!(ack.packets[0].id, 1_000);
    assert_eq!(packet.acks[44], 1_299);
    nothing(&region).await;
}

#[tokio::test]
async fn past_4096_waiting_acks_the_oldest_are_dropped_and_the_rest_still_go() {
    let (mut circuit, region) = pair().await;
    let over = 10u32;
    let first = 1_000u32;
    let last = first + PENDING_ACK_LIMIT as u32 + over - 1;
    for sequence in first..=last {
        circuit.accept(RELIABLE, sequence);
    }
    assert_eq!(circuit.acks.len(), PENDING_ACK_LIMIT);
    assert_eq!(circuit.acks.front(), Some(&(first + over)));
    assert_eq!(circuit.acks.back(), Some(&last));
    assert!(ferroan_diag::metrics().contains(&format!("limit=\"{BOT_PENDING_ACKS}\"")));

    circuit.flush_acks().await;
    assert!(circuit.acks.is_empty());
    let mut sent = Vec::new();
    while sent.len() < PENDING_ACK_LIMIT {
        let packet = next(&region).await;
        let ack: PacketAck = packet.decode().unwrap();
        sent.extend(ack.packets.iter().map(|block| block.id));
        sent.extend_from_slice(&packet.acks);
    }
    nothing(&region).await;
    sent.sort_unstable();
    assert_eq!(sent, (first + over..=last).collect::<Vec<_>>());
}

#[tokio::test]
async fn use_circuit_code_keeps_its_own_policy_then_is_dropped() {
    let (mut circuit, region) = pair().await;
    let start = Instant::now();
    let sequence = circuit
        .send_reliable(&UseCircuitCode::default(), Resend::LOGIN_USE_CIRCUIT_CODE)
        .await
        .unwrap();
    next(&region).await;
    for resend in 1..=3u64 {
        circuit
            .tick_at(start + Duration::from_millis(5_000 * resend + 10))
            .await;
        let packet = next(&region).await;
        assert_eq!((packet.sequence, packet.flags & RESENT), (sequence, RESENT));
    }
    circuit.tick_at(start + Duration::from_millis(20_100)).await;
    nothing(&region).await;
    assert_eq!(circuit.take_dropped(), [sequence]);
    assert_eq!(circuit.unacked_count(), 0);
    assert!(circuit.take_dropped().is_empty());
}

#[tokio::test]
async fn total_ack_loss_keeps_at_most_4096_notices_and_keeps_sending() {
    let (mut circuit, _region) = pair().await;
    let mut clock = Instant::now();
    let mut last = 0;
    for _window in 0..64 {
        for _ in 0..MAX_UNACKED {
            last = circuit
                .send(&UseCircuitCode::default(), true)
                .await
                .unwrap();
        }
        clock = clock.max(Instant::now());
        // Four resends, then the fifth timeout drops the packet.
        for _ in 0..5 {
            clock += Duration::from_millis(4_001);
            circuit.tick_at(clock).await;
        }
        assert_eq!(circuit.unacked_count(), 0);
    }
    let dropped = circuit.take_dropped();
    assert_eq!(dropped.len(), DROPPED_NOTICE_LIMIT);
    assert_eq!(dropped.last(), Some(&last));
    assert_eq!(dropped[0], last - DROPPED_NOTICE_LIMIT as u32 + 1);
    assert!(circuit.send(&UseCircuitCode::default(), true).await.is_ok());
}

#[tokio::test]
async fn a_full_window_refuses_without_taking_a_sequence() {
    let (mut circuit, _region) = pair().await;
    for _ in 0..MAX_UNACKED {
        circuit
            .send(&UseCircuitCode::default(), true)
            .await
            .unwrap();
    }
    assert!(matches!(
        circuit.send(&UseCircuitCode::default(), true).await,
        Err(CircuitError::TooManyUnacked(count)) if count == MAX_UNACKED
    ));
    let unreliable = circuit
        .send(&UseCircuitCode::default(), false)
        .await
        .unwrap();
    assert_eq!(unreliable, MAX_UNACKED as u32 + 1);
}

#[tokio::test]
async fn a_message_past_the_receive_buffer_is_refused() {
    let (mut circuit, region) = pair().await;
    let mut chat = ChatFromViewer::default();
    chat.chat_data.message = str_field(&"x".repeat(MAX_DATAGRAM));
    assert!(matches!(
        circuit.send(&chat, true).await,
        Err(CircuitError::TooLarge { limit, .. }) if limit == MAX_DATAGRAM
    ));
    assert_eq!(circuit.unacked_count(), 0);
    nothing(&region).await;
}

#[tokio::test]
async fn pings_carry_the_oldest_unacked_and_measure_the_round_trip() {
    let (mut circuit, _region) = pair().await;
    assert_eq!(circuit.next_ping(), (0, 0));
    let sequence = circuit
        .send(&UseCircuitCode::default(), true)
        .await
        .unwrap();
    circuit
        .send(&UseCircuitCode::default(), true)
        .await
        .unwrap();
    let (id, oldest) = circuit.next_ping();
    assert_eq!((id, oldest), (1, sequence));
    assert_eq!(circuit.on_ping_reply(0), None);
    assert!(circuit.on_ping_reply(1).is_some());
    assert_eq!(circuit.on_ping_reply(1), None);
}

#[tokio::test]
async fn a_slow_round_trip_lengthens_the_resend_wait() {
    let (mut circuit, _region) = pair().await;
    assert_eq!(circuit.resend_timeout(), RESEND_FLOOR);
    circuit.rtt = Some(Duration::from_millis(100));
    assert_eq!(circuit.resend_timeout(), RESEND_FLOOR);
    circuit.rtt = Some(Duration::from_millis(1_000));
    assert_eq!(circuit.resend_timeout(), Duration::from_millis(5_000));
}

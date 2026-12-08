// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Framing tests. The expected bytes come from the C# oracle fixtures
//! (`fixtures/oracle`) and from the rules of `LLUDPServer.ZeroEncode`,
//! `Helpers.ZeroDecode` and `SendPacketFinal` at the pins in the file header.

use std::path::PathBuf;

use glam::Quat;
use serde_json::Value;

use super::*;
use crate::msgs::*;
use crate::{X86_DEFAULT_NAN, pack_quat, unpack_quat};

fn oracle(path: &str) -> Vec<u8> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oracle");
    std::fs::read(root.join(path)).unwrap()
}

fn packet_names() -> Vec<String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oracle");
    let manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("manifest.json")).unwrap())
            .unwrap();
    manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["family"] == "packet")
        .map(|c| c["params"]["name"].as_str().unwrap().to_string())
        .collect()
}

fn coded(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    zero_encode(src, &mut out);
    assert_eq!(out.len(), zero_encoded_len(src));
    out
}

#[test]
fn zero_runs_follow_the_byte_counter() {
    assert_eq!(coded(&[0]), [0, 1]);
    assert_eq!(coded(&[5, 0, 0, 6]), [5, 0, 2, 6]);
    assert_eq!(coded(&[0; 255]), [0, 0xFF]);
    // 256 zeroes: the count wraps, so `00 FF` and a new run of one.
    assert_eq!(coded(&[0; 256]), [0, 0xFF, 0, 1]);
    assert_eq!(coded(&[0; 600]), [0, 0xFF, 0, 0xFF, 0, 90]);
    for len in [0usize, 1, 254, 255, 256, 257, 510, 511, 1000] {
        let src: Vec<u8> = (0..len).map(|i| if i % 7 == 3 { 9 } else { 0 }).collect();
        assert_eq!(zero_decode(&coded(&src)).unwrap(), src, "{len}");
        let zeros = vec![0u8; len];
        assert_eq!(zero_decode(&coded(&zeros)).unwrap(), zeros, "{len}");
    }
}

#[test]
fn zero_decode_edges() {
    // A count of zero adds nothing (Helpers.ZeroDecode's loop runs 0 times).
    assert_eq!(zero_decode(&[7, 0, 0, 8]).unwrap(), [7, 8]);
    assert_eq!(
        zero_decode(&[7, 0]),
        Err(DecodeError::Malformed("zero run missing a count"))
    );
    // A bomb of `00 FF` pairs stops at the cap.
    let mut datagram = vec![PacketFlags::ZEROCODED, 0, 0, 0, 1, 0, 1];
    for _ in 0..(MAX_DATAGRAM - 7) / 2 {
        datagram.extend_from_slice(&[0, 0xFF]);
    }
    assert!(datagram.len() <= MAX_DATAGRAM);
    assert!((datagram.len() / 2) * 255 > MAX_ZERO_EXPANSION);
    assert_eq!(
        parse_packet(&datagram).unwrap_err(),
        DecodeError::Malformed("zero expansion too large")
    );
}

#[test]
fn every_oracle_datagram_is_rebuilt_by_the_send_path() {
    // The oracle zero-codes when the template says so and keeps the coded
    // form when it is not longer, as SendPacketData does.
    let names = packet_names();
    assert_eq!(names.len(), 478);
    let mut coded = 0;
    for name in names {
        let bytes = oracle(&format!("packet/{name}.bin"));
        let parsed = parse_packet(&bytes).unwrap();
        let info = crate::message_info(parsed.id).unwrap();
        let mut payload = Vec::new();
        parsed.id.encode(&mut payload);
        payload.extend_from_slice(&parsed.body);
        let mut out = vec![0xEE; 3];
        let acks = build_raw(&payload, info.zerocoded, 0, true, false, &[], &mut out);
        assert_eq!(acks, 0);
        assert_eq!(out, bytes, "{name}");
        assert_eq!(raw_len(&payload, info.zerocoded), bytes.len(), "{name}");
        assert_eq!(parsed.expanded_len, HEADER_SIZE + payload.len(), "{name}");
        coded += usize::from(parsed.flags & PacketFlags::ZEROCODED != 0);
    }
    // The fill values leave few zero runs, so most coded forms are longer
    // and the flag is cleared; some are still sent coded.
    assert!(coded > 0, "{coded}");
}

#[test]
fn header_and_limits() {
    assert_eq!(
        parse_packet(&[PacketFlags::RELIABLE, 0, 0, 0, 1, 0]).unwrap_err(),
        DecodeError::Malformed("packet too short")
    );
    assert_eq!(
        parse_packet(&[0x40, 0, 0, 0, 1, 3, 1]).unwrap_err(),
        DecodeError::Malformed("extra header overflow")
    );
    // An ack count that runs back into the header.
    assert_eq!(
        parse_packet(&[PacketFlags::ACK, 0, 0, 0, 1, 0, 1, 0, 0, 0, 2, 200]).unwrap_err(),
        DecodeError::Malformed("ack block too large")
    );
    let big = vec![1u8; MAX_DATAGRAM + 1];
    assert_eq!(
        parse_packet(&big).unwrap_err(),
        DecodeError::Malformed("packet too large")
    );
    // Sequence numbers are big-endian; the extra header sits before the number.
    let parsed = parse_packet(&[0x60, 0x01, 0x02, 0x03, 0x04, 2, 9, 9, 1, 0x2A]).unwrap();
    assert_eq!(parsed.sequence, 0x0102_0304);
    assert!(parsed.reliable() && parsed.resent());
    assert_eq!(parsed.extra, [9, 9]);
    assert_eq!(parsed.id, StartPingCheck::ID);
    assert_eq!(parsed.body, [0x2A]);
    assert_eq!(
        reencode_datagram(&[0x60, 0, 0, 0, 1, 2, 9, 9, 1, 0x2A, 1, 2, 3, 4]).unwrap_err(),
        DecodeError::Malformed("extra header is not re-encoded")
    );
}

#[test]
fn appended_acks_keep_wire_order() {
    let mut datagram = oracle("packet/StartPingCheck.bin");
    datagram[0] |= PacketFlags::ACK;
    for ack in [7u32, 0x0102_0304, 5] {
        datagram.extend_from_slice(&ack.to_be_bytes());
    }
    datagram.push(3);
    let parsed = parse_packet(&datagram).unwrap();
    assert_eq!(parsed.acks, [7, 0x0102_0304, 5]);
    assert_eq!(parsed.expanded_len, datagram.len());
    assert_eq!(reencode_datagram(&datagram).unwrap(), datagram);

    // A set ACK flag with no acks is written back without it, as
    // `Header.AcksToBytes` writes nothing for an empty list.
    let mut empty = oracle("packet/StartPingCheck.bin");
    empty[0] |= PacketFlags::ACK | 0x0F;
    empty.push(0);
    assert_eq!(
        reencode_datagram(&empty).unwrap(),
        oracle("packet/StartPingCheck.bin")
    );
}

#[test]
fn build_raw_appends_acks_while_they_fit() {
    let acks: Vec<u32> = (0..400).collect();
    // A small payload is limited by the one-byte count.
    let mut out = Vec::new();
    assert_eq!(
        build_raw(&[1, 9], false, 3, true, false, &acks, &mut out),
        255
    );
    assert_eq!(out[0], PacketFlags::RELIABLE | PacketFlags::ACK);
    assert_eq!(*out.last().unwrap(), 255);
    assert_eq!(
        parse_packet(&out).unwrap().acks,
        (0..255).collect::<Vec<_>>()
    );

    // A large payload by the MTU: SendPacketFinal adds an ack while the
    // datagram plus that ack and the count stays under 1400.
    for payload_len in [1000usize, 1380, 1389, 1390, 1394, 1395, 1500] {
        let payload = vec![1u8; payload_len];
        let base = HEADER_SIZE + payload_len;
        let mut expected = 0;
        while expected < 255 && base + 4 * expected + 5 < MTU {
            expected += 1;
        }
        let n = build_raw(&payload, false, 0, true, false, &acks, &mut out);
        assert_eq!(n, expected, "{payload_len}");
        if n > 0 {
            assert!(out.len() < MTU, "{payload_len}");
            assert_eq!(out.len(), base + 4 * n + 1);
        } else {
            assert_eq!(out.len(), base);
            assert_eq!(out[0] & PacketFlags::ACK, 0);
        }
    }
}

#[test]
fn zero_coding_send_rule_and_received_rule() {
    // An isolated zero costs two bytes, so a body of them codes longer.
    let payload = [1u8, 0, 2, 0, 3];
    let mut out = Vec::new();
    build_raw(&payload, true, 1, false, false, &[], &mut out);
    assert_eq!(out[0] & PacketFlags::ZEROCODED, 0);
    assert_eq!(&out[HEADER_SIZE..], payload);
    assert_eq!(raw_len(&payload, true), out.len());
    let payload = [1u8, 0, 0, 0, 3];
    build_raw(&payload, true, 1, false, false, &[], &mut out);
    assert_eq!(out[0], PacketFlags::ZEROCODED);
    assert_eq!(&out[HEADER_SIZE..], [1, 0, 3, 3]);
    assert_eq!(raw_len(&payload, true), out.len());

    // Re-encoding keeps the received choice instead: a datagram flagged
    // zero-coded is coded again even when that is longer than raw.
    let mut flagged = vec![PacketFlags::ZEROCODED, 0, 0, 0, 1, 0, 1, 0x2A, 0, 1];
    flagged.extend_from_slice(&[0, 3]);
    // The split run `00 01 00 03` comes back in its canonical form.
    let again = reencode_datagram(&flagged).unwrap();
    assert_eq!(
        again,
        [PacketFlags::ZEROCODED, 0, 0, 0, 1, 0, 1, 0x2A, 0, 4]
    );
    let raw = [
        PacketFlags::ZEROCODED,
        0,
        0,
        0,
        1,
        0,
        1,
        0x2A,
        0,
        1,
        2,
        3,
        4,
    ];
    let again = reencode_datagram(&raw).unwrap();
    assert_eq!(again, raw);
    // An unflagged datagram stays raw even when coding would be shorter.
    let plain = [0u8, 0, 0, 0, 1, 0, 1, 0x2A, 0, 0, 0, 4];
    assert_eq!(reencode_datagram(&plain).unwrap(), plain);
}

/// A reliable `ClassifiedInfoRequest` as the pinned OpenMetaverse client sends
/// it: `ClassifiedInfoRequestPacket.ToBytes` (58 bytes), then
/// `Simulator.SendPacketData`, which keeps the zero-coding whenever
/// `Helpers.ZeroEncode` fits `Packet.MTU`. The single zero in the message
/// number becomes `00 01`, so the wire datagram is 59 bytes with flags `0xC0`.
/// Bytes from a scratch probe built against libopenmetaverse
/// a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
const CLIENT_CLASSIFIED_INFO_REQUEST: &str = "C00000000700FFFF00012B112233445566778899AABBCCDDEEFF10\
    2132435465768798A9BACBDCEDFE0F1231425364758697A8B9CADBECFD0E1F23";

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

#[test]
fn a_client_datagram_coded_longer_than_raw_reencodes_as_received() {
    let wire = hex(CLIENT_CLASSIFIED_INFO_REQUEST);
    assert_eq!(wire.len(), 59);
    assert_eq!(wire[0], PacketFlags::ZEROCODED | PacketFlags::RELIABLE);
    let parsed = parse_packet(&wire).unwrap();
    assert_eq!(parsed.id, ClassifiedInfoRequest::ID);
    assert_eq!(parsed.expanded_len, 58);
    let request = parsed.decode::<ClassifiedInfoRequest>().unwrap();
    assert_eq!(
        request.data.classified_id.to_string(),
        "31425364-7586-97a8-b9ca-dbecfd0e1f23"
    );
    assert_eq!(reencode_datagram(&wire).unwrap(), wire);
    assert!(client_datagram_within_quat_packing(&wire).unwrap());
    // A new outbound packet with the same payload still takes the send
    // path's rule and goes out raw.
    let mut payload = Vec::new();
    parsed.id.encode(&mut payload);
    payload.extend_from_slice(&parsed.body);
    let mut out = Vec::new();
    build_raw(&payload, true, 7, true, false, &[], &mut out);
    assert_eq!(out.len(), 58);
    assert_eq!(out[0], PacketFlags::RELIABLE);
}

#[test]
fn zero_expansion_is_checked_before_the_buffer_grows() {
    // Exactly the cap decodes; one more byte, from a run or a literal, is
    // refused before it is added.
    let runs = MAX_ZERO_EXPANSION / 255;
    let rest = MAX_ZERO_EXPANSION - runs * 255;
    let mut src: Vec<u8> = std::iter::repeat_n([0u8, 0xFF], runs).flatten().collect();
    src.extend(std::iter::repeat_n(7u8, rest));
    assert_eq!(zero_decode(&src).unwrap().len(), MAX_ZERO_EXPANSION);
    for extra in [vec![7u8], vec![0, 1]] {
        let over = [src.as_slice(), &extra].concat();
        assert_eq!(
            zero_decode(&over),
            Err(DecodeError::Malformed("zero expansion too large"))
        );
    }
}

#[test]
fn typed_decode_checks_the_number() {
    let parsed = parse_packet(&oracle("packet/StartPingCheck.bin")).unwrap();
    assert!(parsed.decode::<StartPingCheck>().is_ok());
    assert_eq!(
        parsed.decode::<CompletePingCheck>().unwrap_err(),
        DecodeError::Malformed("message number does not match")
    );
}

#[test]
fn region_handshake_as_a_simulator_frames_it() {
    // Reliable, through the zero-code decision, with appended acks; with and
    // without the trailing RegionInfo4 count that older simulators leave out.
    let body = parse_packet(&oracle("packet/RegionHandshake.bin"))
        .unwrap()
        .body;
    for body in [body.clone(), body[..body.len() - 17].to_vec()] {
        let mut payload = Vec::new();
        RegionHandshake::ID.encode(&mut payload);
        payload.extend_from_slice(&body);
        let mut out = Vec::new();
        assert_eq!(
            build_raw(&payload, true, 9, true, false, &[11, 12], &mut out),
            2
        );
        let parsed = parse_packet(&out).unwrap();
        assert_eq!(parsed.acks, [11, 12]);
        let handshake = parsed.decode::<RegionHandshake>().unwrap();
        assert_eq!(handshake.region_info.sim_name, [0x11, 0x22, 0x33]);
        assert_eq!(reencode_datagram(&out).unwrap(), out);
    }
}

/// `fixtures/oracle/bytes/quaternion-batch.bin`: 4096 records of x, y, z, w
/// in, then `ToBytes`, then `GetBytes`, written by OpenMetaverse on x86-64
/// with SSE4.1.
fn quaternion_batch() -> Vec<(Quat, [u8; 12])> {
    let bytes = oracle("bytes/quaternion-batch.bin");
    assert_eq!(bytes.len(), 4096 * 40);
    bytes
        .as_chunks::<40>()
        .0
        .iter()
        .map(|r| {
            let f = |at: usize| f32::from_le_bytes([r[at], r[at + 1], r[at + 2], r[at + 3]]);
            let mut to_bytes = [0u8; 12];
            to_bytes.copy_from_slice(&r[16..28]);
            (Quat::from_xyzw(f(0), f(4), f(8), f(12)), to_bytes)
        })
        .collect()
}

fn packed_bytes(v: [f32; 3]) -> [u8; 12] {
    let mut out = [0u8; 12];
    for (i, c) in v.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&c.to_le_bytes());
    }
    out
}

#[test]
fn quaternions_pack_as_openmetaverse_to_bytes() {
    let batch = quaternion_batch();
    let mut left_to_right_differs = 0;
    let mut not_fixed_point = 0;
    let mut nan_records = 0;
    for (i, (q, to_bytes)) in batch.iter().enumerate() {
        assert_eq!(packed_bytes(pack_quat(*q)), *to_bytes, "record {i}: {q:?}");
        // The scalar branch adds left to right.
        let scalar = q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w;
        if scalar.to_bits() != crate::quat_length_squared(*q).to_bits() {
            let sign = if q.w < 0.0 { -1.0f32 } else { 1.0 };
            let scale = sign / scalar.sqrt();
            let other = packed_bytes([scale * q.x, scale * q.y, scale * q.z]);
            left_to_right_differs += usize::from(other != *to_bytes);
        }
        let read_back = unpack_quat(glam::Vec3::new(
            f32::from_le_bytes([to_bytes[0], to_bytes[1], to_bytes[2], to_bytes[3]]),
            f32::from_le_bytes([to_bytes[4], to_bytes[5], to_bytes[6], to_bytes[7]]),
            f32::from_le_bytes([to_bytes[8], to_bytes[9], to_bytes[10], to_bytes[11]]),
        ));
        not_fixed_point += usize::from(packed_bytes(pack_quat(read_back)) != *to_bytes);
        nan_records += usize::from(to_bytes[..4] == X86_DEFAULT_NAN.to_le_bytes());
    }
    assert!(left_to_right_differs > 0);
    assert!(not_fixed_point > 0);
    // The zero quaternion is one of the fixed edges.
    assert!(nan_records > 0);
}

#[test]
fn server_quaternions_keep_their_bytes_when_asked() {
    // A ToBytes record from C# that does not survive a second pack.
    let to_bytes = quaternion_batch()
        .into_iter()
        .map(|(_, b)| b)
        .find(|b| {
            let v = glam::Vec3::new(
                f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                f32::from_le_bytes([b[4], b[5], b[6], b[7]]),
                f32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            );
            v.is_finite() && packed_bytes(pack_quat(unpack_quat(v))) != *b
        })
        .unwrap();
    // Frame the oracle AgentUpdate raw so its body bytes sit at fixed places.
    let parsed = parse_packet(&oracle("packet/AgentUpdate.bin")).unwrap();
    let mut payload = Vec::new();
    parsed.id.encode(&mut payload);
    payload.extend_from_slice(&parsed.body);
    let mut datagram = Vec::new();
    build_raw(
        &payload,
        false,
        parsed.sequence,
        true,
        false,
        &[],
        &mut datagram,
    );
    let body_at = HEADER_SIZE + 1;
    datagram[body_at + 32..body_at + 44].copy_from_slice(&to_bytes);
    assert_eq!(
        reencode_datagram_keeping_quats(&datagram).unwrap(),
        datagram
    );
    assert_ne!(reencode_datagram(&datagram).unwrap(), datagram);
    // A client datagram with that quaternion is within the packing gap.
    assert!(client_datagram_within_quat_packing(&datagram).unwrap());
}

#[test]
fn client_quaternions_compare_within_the_tolerance() {
    let original = oracle("packet/AgentUpdate.bin");
    assert!(client_datagram_within_quat_packing(&original).unwrap());
    let parsed = parse_packet(&original).unwrap();
    let frame = |body: &[u8]| {
        let mut payload = Vec::new();
        parsed.id.encode(&mut payload);
        payload.extend_from_slice(body);
        let mut out = Vec::new();
        build_raw(&payload, true, parsed.sequence, true, false, &[], &mut out);
        out
    };
    let with_xyz = |xyz: [f32; 3]| {
        let mut body = parsed.body.clone();
        body[32..44].copy_from_slice(&packed_bytes(xyz));
        frame(&body)
    };
    // A unit rotation packs back to itself.
    assert!(client_datagram_within_quat_packing(&with_xyz([0.6, 0.0, 0.0])).unwrap());
    // Components that are not a unit rotation are rescaled far past the gap.
    assert!(!client_datagram_within_quat_packing(&with_xyz([0.9, 0.9, 0.0])).unwrap());
    // A NaN component is never within the gap.
    assert!(!client_datagram_within_quat_packing(&with_xyz([f32::NAN, 0.0, 0.0])).unwrap());
    // A trailing body byte is not packing.
    let mut longer = parsed.body.clone();
    longer.push(1);
    assert!(!client_datagram_within_quat_packing(&frame(&longer)).unwrap());
    // A zero run split in two is not the canonical coding.
    let canonical = frame(&parsed.body);
    let split = HEADER_SIZE
        + canonical[HEADER_SIZE..]
            .windows(2)
            .position(|w| w[0] == 0 && w[1] >= 2)
            .unwrap();
    let mut odd = canonical[..split].to_vec();
    odd.extend_from_slice(&[0, 1, 0, canonical[split + 1] - 1]);
    odd.extend_from_slice(&canonical[split + 2..]);
    assert_eq!(parse_packet(&odd).unwrap().body, parsed.body);
    assert!(!client_datagram_within_quat_packing(&odd).unwrap());
}

#[test]
fn build_packet_frames_a_typed_message() {
    let ack = PacketAck {
        packets: (1..=3).map(|id| packet_ack::Packets { id }).collect(),
        omitted_trailing_blocks: 0,
    };
    let mut out = Vec::new();
    assert_eq!(build_packet(&ack, 77, false, false, &[9], &mut out), 1);
    let parsed = parse_packet(&out).unwrap();
    assert_eq!(parsed.sequence, 77);
    assert_eq!(parsed.acks, [9]);
    assert_eq!(parsed.decode::<PacketAck>().unwrap(), ack);
}

#[test]
fn scrub_datagram_keeps_framing_and_quaternions() {
    let original = oracle("packet/AgentUpdate.bin");
    let scrubbed = scrub_datagram(&original).unwrap();
    let parsed = parse_packet(&scrubbed).unwrap();
    let update = parsed.decode::<AgentUpdate>().unwrap();
    assert_eq!(update.agent_data.agent_id, uuid::Uuid::from_u128(1));
    assert_eq!(update.agent_data.session_id, uuid::Uuid::from_u128(2));
    let before = parse_packet(&original).unwrap();
    assert_eq!(parsed.body[32..], before.body[32..]);
    assert_eq!(parsed.sequence, before.sequence);
    assert_eq!(parsed.flags, before.flags);
}

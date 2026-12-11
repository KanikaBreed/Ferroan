// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Body codec tests against the libopenmetaverse oracle fixtures
//! (`fixtures/oracle`, written by `tools/reference-oracle` at the pinned
//! revision). Each `packet/{Name}.bin` is a `Packet.ToBytes` datagram whose
//! fields hold the fill values listed in `docs/PROTOCOL.md`.

use std::path::PathBuf;

use glam::{Quat, Vec3};
use serde_json::Value;
use uuid::Uuid;

use super::msgs::*;
use super::*;

/// `00112233-4455-6677-8899-aabbccddeeff`, the oracle's LLUUID fill.
const FILL_UUID: Uuid = Uuid::from_u128(0x0011_2233_4455_6677_8899_aabb_ccdd_eeff);

fn oracle_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oracle")
}

fn oracle_packet(name: &str) -> IncomingPacket {
    let bytes = std::fs::read(oracle_root().join(format!("packet/{name}.bin"))).unwrap();
    parse_packet(&bytes).unwrap()
}

fn manifest_packets() -> Vec<Value> {
    let text = std::fs::read_to_string(oracle_root().join("manifest.json")).unwrap();
    let manifest: Value = serde_json::from_str(&text).unwrap();
    manifest["cases"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["family"] == "packet")
        .cloned()
        .collect()
}

fn encode<M: Msg>(message: &M) -> Vec<u8> {
    let mut w = Writer::new();
    message.encode_body(&mut w);
    w.buf
}

#[test]
fn every_oracle_number_names_the_same_template_message() {
    let cases = manifest_packets();
    assert_eq!(cases.len(), 478);
    for case in cases {
        let params = &case["params"];
        let name = params["name"].as_str().unwrap();
        let number = params["number"].as_i64().unwrap();
        let id = match params["frequency"].as_str().unwrap() {
            "High" => MsgId::High(u8::try_from(number).unwrap()),
            "Medium" => MsgId::Medium(u8::try_from(number).unwrap()),
            // The manifest stores a fixed number as a signed 32-bit value.
            "Low" | "Fixed" => MsgId::Low((number as u32 & 0xFFFF) as u16),
            other => panic!("{name}: frequency {other}"),
        };
        assert_eq!(message_info(id).map(|i| i.name), Some(name), "{name}");
        assert_eq!(oracle_packet(name).id, id, "{name}");
    }
}

#[test]
fn message_numbers_use_one_two_or_four_bytes() {
    for (id, wire) in [
        (MsgId::High(1), &[0x01][..]),
        (MsgId::Medium(4), &[0xFF, 0x04][..]),
        (MsgId::Low(3), &[0xFF, 0xFF, 0x00, 0x03][..]),
        (PacketAck::ID, &[0xFF, 0xFF, 0xFF, 0xFB][..]),
        (CloseCircuit::ID, &[0xFF, 0xFF, 0xFF, 0xFD][..]),
    ] {
        let mut out = Vec::new();
        id.encode(&mut out);
        assert_eq!(out, wire, "{id:?}");
        assert_eq!(MsgId::decode(wire), Ok((id, wire.len())));
    }
    assert_eq!(MsgId::decode(&[]), Err(DecodeError::Eof));
    assert_eq!(MsgId::decode(&[0xFF]), Err(DecodeError::Eof));
    assert_eq!(MsgId::decode(&[0xFF, 0xFF, 0x01]), Err(DecodeError::Eof));
}

#[test]
fn template_flags() {
    const { assert!(ObjectUpdate::ZEROCODED) };
    const { assert!(!UseCircuitCode::ZEROCODED) };
    const { assert!(RegionHandshake::TRUSTED) };
    const { assert!(!AgentUpdate::TRUSTED) };
    // `Deprecated` counts, `UDPDeprecated` does not.
    assert!(message_info(ObjectPosition::ID).unwrap().deprecated);
    assert!(!message_info(PlacesReply::ID).unwrap().deprecated);
    assert!(!message_info(OpenCircuit::ID).unwrap().deprecated);
    assert_eq!(message_info(MsgId::Low(60000)).map(|i| i.name), None);
}

#[test]
fn oracle_fill_values_decode_field_by_field() {
    let ping = oracle_packet("StartPingCheck")
        .decode::<StartPingCheck>()
        .unwrap();
    assert_eq!(ping.ping_id.ping_id, 0x2A);
    assert_eq!(ping.ping_id.oldest_unacked, 0x0102_0304);

    let circuit = oracle_packet("UseCircuitCode")
        .decode::<UseCircuitCode>()
        .unwrap();
    assert_eq!(circuit.circuit_code.code, 0x0102_0304);
    assert_eq!(circuit.circuit_code.session_id, FILL_UUID);
    assert_eq!(circuit.circuit_code.id, FILL_UUID);

    // IPADDR is the little-endian u32 0x01020304 kept as its wire bytes;
    // IPPORT 0x1234 travels big-endian.
    let open = oracle_packet("OpenCircuit")
        .decode::<OpenCircuit>()
        .unwrap();
    assert_eq!(open.circuit_info.ip, [4, 3, 2, 1]);
    assert_eq!(open.circuit_info.port, 0x1234);
    let body = &oracle_packet("OpenCircuit").body;
    assert_eq!(body, &[4, 3, 2, 1, 0x12, 0x34]);

    // The identity quaternion goes through ToBytes as three zeroes and comes
    // back with w rebuilt.
    let update = oracle_packet("AgentUpdate")
        .decode::<AgentUpdate>()
        .unwrap();
    assert_eq!(update.agent_data.body_rotation, Quat::IDENTITY);
    assert_eq!(update.agent_data.camera_center, Vec3::new(1.0, 2.0, 3.0));
    assert_eq!(update.agent_data.far, 1.5);
    assert_eq!(update.agent_data.control_flags, 0x0102_0304);

    let im = oracle_packet("ImprovedInstantMessage")
        .decode::<ImprovedInstantMessage>()
        .unwrap();
    assert!(im.message_block.from_group);
    assert_eq!(im.message_block.from_agent_name, [0x11, 0x22, 0x33]);
    assert_eq!(im.message_block.message, [0x11, 0x22, 0x33]);
    // The libopenmetaverse oracle stops after BinaryBucket, so the
    // EstateBlock Tranquillity writes is absent here.
    assert_eq!(im.omitted_trailing_blocks, 1);

    let ack = oracle_packet("PacketAck").decode::<PacketAck>().unwrap();
    assert_eq!(ack.packets.len(), 1);
    assert_eq!(ack.packets[0].id, 0x0102_0304);
    assert_eq!(ack.omitted_trailing_blocks, 0);
}

#[test]
fn a_multiple_block_writes_its_template_count() {
    // TestMessage.NeighborBlock is Multiple 4: the oracle writes four.
    let packet = oracle_packet("TestMessage");
    let message = packet.decode::<TestMessage>().unwrap();
    assert_eq!(message.neighbor_block.len(), 4);
    assert_eq!(encode(&message), packet.body);
    // Missing copies are written as default blocks, extra ones are dropped.
    let short = TestMessage {
        neighbor_block: vec![test_message::NeighborBlock {
            test0: 7,
            ..Default::default()
        }],
        ..TestMessage::default()
    };
    let bytes = encode(&short);
    assert_eq!(bytes.len(), 4 + 4 * 12);
    assert_eq!(&bytes[4..8], &7u32.to_le_bytes());
    assert!(bytes[8..].iter().all(|&b| b == 0));
}

#[test]
fn id_check_finds_agent_data_ids() {
    // C# ValidIDs compares AgentData.AgentID and AgentData.SessionID.
    let mut with_ids = 0;
    for n in 0..=u16::MAX {
        if id_check(MsgId::Low(n)).is_some() {
            with_ids += 1;
        }
    }
    for n in 0..=u8::MAX {
        with_ids += usize::from(id_check(MsgId::High(n)).is_some());
        with_ids += usize::from(id_check(MsgId::Medium(n)).is_some());
    }
    assert_eq!(with_ids, 232);
    let at = |agent, session| Some(IdCheck { agent, session });
    assert_eq!(id_check(AgentUpdate::ID), at(0, 16));
    // ChildAgentUpdate's AgentData starts with RegionHandle and
    // ViewerCircuitCode; Variable fields after the ids do not matter.
    assert_eq!(id_check(ChildAgentUpdate::ID), at(12, 28));
    assert_eq!(id_check(ViewerStats::ID), at(0, 16));
    // UseCircuitCode's ids are in CircuitCode, not AgentData.
    assert_eq!(id_check(UseCircuitCode::ID), None);

    let body = oracle_packet("ChildAgentUpdate").body;
    assert_eq!(&body[12..28], FILL_UUID.as_bytes());
    assert_eq!(&body[28..44], FILL_UUID.as_bytes());
}

#[test]
fn reader_zero_fills_only_at_the_exact_end() {
    let data = [1u8, 2, 3];
    let mut r = Reader::new(&data);
    assert_eq!(r.take(2).unwrap(), &[1, 2]);
    // One byte left: a two-byte read is short and does not move.
    assert_eq!(r.take(2), Err(DecodeError::Eof));
    assert_eq!(r.remaining(), 1);
    assert_eq!(r.u8().unwrap(), 3);
    // Nothing left: up to 64 zero bytes, without moving.
    assert_eq!(r.take(64).unwrap(), &[0u8; 64][..]);
    assert_eq!(r.u32().unwrap(), 0);
    assert_eq!(r.take(65), Err(DecodeError::Eof));
    assert_eq!(r.remaining(), 0);

    // Vectors read per component: a 4-byte tail fills x and zeroes the rest.
    let tail = 1.5f32.to_le_bytes();
    let mut r = Reader::new(&tail);
    assert_eq!(r.vec3().unwrap(), Vec3::new(1.5, 0.0, 0.0));
    let tail = [0u8; 5];
    let mut r = Reader::new(&tail);
    assert_eq!(r.vec3(), Err(DecodeError::Eof));
    assert_eq!(r.remaining(), 1);
}

#[test]
fn variable_fields_and_counts() {
    let mut r = Reader::new(&[2, 0xAA, 0xBB, 0x01]);
    assert_eq!(r.var1().unwrap(), [0xAA, 0xBB]);
    // A one-byte tail cannot hold a u16 length; repeated calls stay put.
    for _ in 0..3 {
        assert_eq!(r.var2(), Err(DecodeError::Eof));
        assert_eq!(r.remaining(), 1);
    }
    let mut r = Reader::new(&[3, 0, b'a', b'b', b'c']);
    assert_eq!(r.var2().unwrap(), b"abc");
    // At the end a missing count is zero blocks and a missing length is empty.
    assert_eq!(r.block_count().unwrap(), 0);
    assert_eq!(r.var1().unwrap(), b"");
    assert_eq!(r.var2().unwrap(), b"");
    let mut r = Reader::new(&[5, 1]);
    assert_eq!(r.var1(), Err(DecodeError::Eof));
}

#[test]
fn writer_lengths_are_cut_and_fixed_fields_padded() {
    let long = vec![7u8; 70_000];
    let mut w = Writer::new();
    w.var1(&long);
    assert_eq!(w.buf[0], 255);
    assert_eq!(w.buf.len(), 1 + 255);
    let mut w = Writer::new();
    w.var2(&long);
    assert_eq!(&w.buf[..2], &[0xFF, 0xFF]);
    assert_eq!(w.buf.len(), 2 + 65_535);
    let mut w = Writer::new();
    w.fixed(&[1, 2], 4);
    w.fixed(&[1, 2, 3, 4, 5], 4);
    assert_eq!(w.buf, [1, 2, 0, 0, 1, 2, 3, 4]);
    let mut w = Writer::new();
    w.bool(true);
    w.ipport(0x1234);
    w.ipaddr([4, 3, 2, 1]);
    w.uuid(FILL_UUID);
    assert_eq!(&w.buf[..7], &[1, 0x12, 0x34, 4, 3, 2, 1]);
    assert_eq!(&w.buf[7..], FILL_UUID.as_bytes());
}

#[test]
fn string_fields() {
    assert_eq!(str_field("hi"), b"hi\0");
    assert_eq!(field_str(b"hi\0junk"), "hi");
    assert_eq!(field_str(b"no nul"), "no nul");
    assert_eq!(field_str(b"\xff"), "\u{fffd}");
}

/// `Util.FieldToString`'s two branches (`Util.cs` 1680-1740) and its
/// `CleanString` cut (2323-2331), over the inputs the review of Q625 named and
/// the branches' own edges. The fixture-driven comparison against the pin's own
/// output is `the_recorded_field_to_string_is_the_pinned_decoder` in
/// `crates/ferroan-scene/src/inventory_transfer.rs`; these literals pin the
/// port's shape where the port is.
#[test]
fn field_to_string_takes_the_pins_two_branches() {
    // The printable branch: the last byte goes whatever it is, then the cut at
    // the first NUL, CR or LF.
    assert_eq!(field_to_string(b""), "");
    assert_eq!(field_to_string(b"\0"), "");
    assert_eq!(field_to_string(b"Fixture Sender\0"), "Fixture Sender");
    assert_eq!(field_to_string(b"Giver"), "Give");
    assert_eq!(field_to_string(b"Giver\nX\0"), "Giver");
    assert_eq!(field_to_string(b"a\rb"), "a");
    assert_eq!(field_to_string(b"ab\0cd\0"), "ab");
    // A tab is kept, and the unterminated field still loses its last byte.
    assert_eq!(field_to_string(b"tab\there"), "tab\ther");
    // The hex-dump branch: any byte outside the printable set dumps the whole
    // field, terminator included, in rows of sixteen. Each row's hex column is
    // sixteen pairs of three characters, a missing tail three spaces each.
    assert_eq!(
        field_to_string("Zoë Resident\0".as_bytes()),
        "5A 6F C3 AB 20 52 65 73 69 64 65 6E 74 00       Zo.. Resident."
    );
    // The dump's ASCII column stops below `~`, which the printability test
    // keeps: 0x7E renders as a dot inside the dump.
    assert_eq!(
        field_to_string(b"a~b\xe9"),
        "61 7E 62 E9                                     a.b."
    );
    // A field past one row runs to several, separated by the host's newline.
    let dump = field_to_string("é".repeat(20).as_bytes());
    let rows: Vec<&str> = dump
        .split(if cfg!(windows) { "\r\n" } else { "\n" })
        .collect();
    assert_eq!(rows.len(), 3, "twenty two-byte characters are three rows");
    assert!(
        rows[0].starts_with("C3 A9 "),
        "the first row is hex then ASCII"
    );
    assert!(
        rows[2].ends_with("........"),
        "the last row's tail is spaces"
    );
    // The empty field is the one early return, not a dump of nothing.
    assert_eq!(field_to_string(&[]), "");
}

#[test]
fn unknown_message_numbers_are_malformed() {
    let unknown = MsgId::Low(60000);
    assert_eq!(
        reencode_body(unknown, &[]),
        Err(DecodeError::Malformed("unknown message"))
    );
    assert_eq!(id_check(unknown), None);
}

#[test]
fn every_oracle_body_reencodes_in_each_mode() {
    for case in manifest_packets() {
        let name = case["params"]["name"].as_str().unwrap();
        let packet = oracle_packet(name);
        let plain = reencode_body(packet.id, &packet.body).unwrap();
        assert_eq!(plain, packet.body, "{name}");
        assert_eq!(
            reencode_body_keeping_quats(packet.id, &packet.body).unwrap(),
            plain,
            "{name}"
        );
        let (marked, marks) = reencode_body_quat_marks(packet.id, &packet.body).unwrap();
        assert_eq!(marked, plain, "{name}");
        assert_eq!(marks.len(), plain.len(), "{name}");
    }
}

#[test]
fn quaternion_marks_cover_the_packed_bytes() {
    let packet = oracle_packet("AgentUpdate");
    let (_, marks) = reencode_body_quat_marks(packet.id, &packet.body).unwrap();
    // AgentID and SessionID, then BodyRotation and HeadRotation.
    let marked: Vec<usize> = (0..marks.len()).filter(|&i| marks[i]).collect();
    assert_eq!(marked, (32..56).collect::<Vec<_>>());
}

#[test]
fn scrub_replaces_identities_and_keeps_the_rest() {
    let agent = Uuid::from_u128(1);
    let session = Uuid::from_u128(2);

    let packet = oracle_packet("UseCircuitCode");
    let scrubbed = scrub_body(packet.id, &packet.body).unwrap();
    let message = UseCircuitCode::decode(&scrubbed).unwrap();
    assert_eq!(message.circuit_code.code, 1);
    assert_eq!(message.circuit_code.session_id, session);
    assert_eq!(message.circuit_code.id, agent);

    let packet = oracle_packet("ImprovedInstantMessage");
    let mut message = packet.decode::<ImprovedInstantMessage>().unwrap();
    message.scrub();
    assert_eq!(message.agent_data.agent_id, agent);
    assert_eq!(message.agent_data.session_id, session);
    assert_eq!(message.message_block.to_agent_id, agent);
    assert_eq!(message.message_block.from_agent_name, b"Redacted");
    // Object and region ids, the IM session id and the text stay.
    assert_eq!(message.message_block.region_id, FILL_UUID);
    assert_eq!(message.message_block.id, FILL_UUID);
    assert_eq!(message.message_block.message, [0x11, 0x22, 0x33]);

    let mut open = oracle_packet("OpenCircuit")
        .decode::<OpenCircuit>()
        .unwrap();
    open.scrub();
    assert_eq!(open.circuit_info.ip, [127, 0, 0, 1]);
    assert_eq!(open.circuit_info.port, 0x1234);

    // ViewerCircuitCode is a circuit code; PreyAgent is not an `...ID`.
    let mut child = oracle_packet("ChildAgentUpdate")
        .decode::<ChildAgentUpdate>()
        .unwrap();
    child.scrub();
    assert_eq!(child.agent_data.viewer_circuit_code, 1);
    assert_eq!(child.agent_data.prey_agent, FILL_UUID);

    // LogTextMessage spells its ids `...Id`.
    let mut log = oracle_packet("LogTextMessage")
        .decode::<LogTextMessage>()
        .unwrap();
    log.scrub();
    assert_eq!(log.data_block[0].from_agent_id, agent);
    assert_eq!(log.data_block[0].to_agent_id, agent);

    // ChatFromSimulator's SourceID can be an object, so it stays.
    let mut chat = oracle_packet("ChatFromSimulator")
        .decode::<ChatFromSimulator>()
        .unwrap();
    chat.scrub();
    assert_eq!(chat.chat_data.source_id, FILL_UUID);
    assert_eq!(chat.chat_data.owner_id, agent);
    assert_eq!(chat.chat_data.from_name, b"Redacted");
}

#[test]
fn unpack_rebuilds_w_from_the_unit_rest() {
    assert_eq!(unpack_quat(Vec3::ZERO), Quat::IDENTITY);
    let q = unpack_quat(Vec3::new(0.6, 0.0, 0.0));
    assert_eq!(q.w, (1.0f32 - 0.36).sqrt());
    // At or under 1e-6 the rest is not trusted and w is zero.
    assert_eq!(unpack_quat(Vec3::new(1.0, 0.0, 0.0)).w, 0.0);
}

#[test]
fn pack_scales_by_the_sse_length_and_flips_negative_w() {
    let q = Quat::from_xyzw(0.0, 0.0, 0.0, -2.0);
    assert_eq!(pack_quat(q), [-0.0, -0.0, -0.0]);
    let q = Quat::from_xyzw(0.0, 3.0, 0.0, 4.0);
    assert_eq!(pack_quat(q), [0.0, 3.0 / 5.0, 0.0]);
    // The zero quaternion: (1/sqrt(0)) * 0 is the x86-64 default NaN.
    let zero = pack_quat(Quat::from_xyzw(0.0, 0.0, 0.0, 0.0));
    assert_eq!(zero.map(f32::to_bits), [X86_DEFAULT_NAN; 3]);
    // A NaN component reaches the zeroes branch.
    assert_eq!(
        pack_quat(Quat::from_xyzw(f32::NAN, 0.0, 0.0, 1.0)).map(f32::to_bits),
        [0, 0, 0]
    );
}

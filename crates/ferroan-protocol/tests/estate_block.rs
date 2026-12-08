// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ImprovedInstantMessage.EstateBlock`, the one block Ferroan's template adds
//! to libopenmetaverse (Q409).
//!
//! Tranquillity `LLClientView.SendInstantMessage` at Pin10
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a` writes four zero bytes after
//! `BinaryBucket`. The libopenmetaverse 1.2.9 classes Tranquillity links stop
//! at `BinaryBucket` and ignore what follows. The expected bytes here are C#
//! output: the reference oracle's `packet/` and `packet-extension/` datagrams
//! and the captured C# IM in `fixtures/trailing`.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ferroan_protocol::msgs::ImprovedInstantMessage;
use ferroan_protocol::{Msg, Writer, parse_packet, reencode_datagram};

fn fixture(path: &str) -> Vec<u8> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    std::fs::read(root.join(path)).unwrap()
}

/// Zero-decoded body of an oracle or capture datagram.
fn body(path: &str) -> Vec<u8> {
    parse_packet(&fixture(path)).unwrap().body.to_vec()
}

fn encode(message: &ImprovedInstantMessage) -> Vec<u8> {
    let mut writer = Writer::new();
    message.encode_body(&mut writer);
    writer.buf
}

#[test]
fn the_oracle_extension_is_the_library_body_plus_four_estate_bytes() {
    let library = body("oracle/packet/ImprovedInstantMessage.bin");
    let extended = body("oracle/packet-extension/ImprovedInstantMessage.bin");
    assert_eq!(extended.len(), library.len() + 4);
    assert_eq!(&extended[..library.len()], &library[..]);

    let message = ImprovedInstantMessage::decode(&extended).unwrap();
    assert_eq!(message.omitted_trailing_blocks, 0);
    let estate = u32::from_le_bytes(extended[library.len()..].try_into().unwrap());
    assert_eq!(message.estate_block.estate_id, estate);
    assert_eq!(encode(&message), extended);
}

#[test]
fn a_library_body_without_the_block_keeps_it_absent() {
    let path = "oracle/packet/ImprovedInstantMessage.bin";
    let library = body(path);
    let message = ImprovedInstantMessage::decode(&library).unwrap();
    assert_eq!(message.omitted_trailing_blocks, 1);
    assert_eq!(message.estate_block.estate_id, 0);
    assert_eq!(encode(&message), library);
    let datagram = fixture(path);
    assert_eq!(reencode_datagram(&datagram).unwrap(), datagram);
}

#[test]
fn the_captured_csharp_im_reads_estate_id_zero() {
    let library_len = 187 - 10;
    let captured = body("trailing/improved-instant-message.bin");
    assert_eq!(captured.len(), library_len + 4);
    let message = ImprovedInstantMessage::decode(&captured).unwrap();
    assert_eq!(message.omitted_trailing_blocks, 0);
    assert_eq!(message.estate_block.estate_id, 0);
    assert_eq!(encode(&message), captured);
}

#[test]
fn a_default_message_writes_the_four_bytes_csharp_writes() {
    let message = ImprovedInstantMessage::default();
    assert_eq!(message.omitted_trailing_blocks, 0);
    let bytes = encode(&message);
    assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0]);

    // The captured C# IM with its fields copied into a default message
    // encodes to the captured bytes.
    let captured = body("trailing/improved-instant-message.bin");
    let decoded = ImprovedInstantMessage::decode(&captured).unwrap();
    let rebuilt = ImprovedInstantMessage {
        agent_data: decoded.agent_data.clone(),
        message_block: decoded.message_block.clone(),
        ..ImprovedInstantMessage::default()
    };
    assert_eq!(encode(&rebuilt), captured);

    // Asking for the block to be left out drops only a zero block.
    let mut omitted = rebuilt.clone();
    omitted.omitted_trailing_blocks = 1;
    assert_eq!(encode(&omitted), &captured[..captured.len() - 4]);
    omitted.estate_block.estate_id = 9;
    assert_eq!(encode(&omitted)[captured.len() - 4..], 9u32.to_le_bytes());
}

#[test]
fn a_partial_estate_block_is_read_as_absent() {
    let library = body("oracle/packet/ImprovedInstantMessage.bin");
    for extra in 1..4 {
        let mut short = library.clone();
        short.extend(std::iter::repeat_n(0xAB, extra));
        let message = ImprovedInstantMessage::decode(&short).unwrap();
        assert_eq!(message.omitted_trailing_blocks, 1, "{extra} bytes");
        assert_eq!(message.estate_block.estate_id, 0, "{extra} bytes");
        assert_eq!(encode(&message), library, "{extra} bytes");
    }
}

#[test]
fn bytes_after_the_estate_block_are_ignored_as_csharp_ignores_them() {
    // A viewer may follow EstateID with more of its own template. The classes
    // Tranquillity links stop at BinaryBucket and never read past it, so the
    // codec reads EstateID and leaves the rest unread.
    let captured = body("trailing/improved-instant-message.bin");
    let mut longer = captured.clone();
    longer.extend_from_slice(&[0, 0x55, 0x66]);
    let message = ImprovedInstantMessage::decode(&longer).unwrap();
    assert_eq!(message.omitted_trailing_blocks, 0);
    assert_eq!(message.estate_block.estate_id, 0);
    assert_eq!(
        message.message_block,
        ImprovedInstantMessage::decode(&captured)
            .unwrap()
            .message_block
    );
    assert_eq!(encode(&message), captured);
}

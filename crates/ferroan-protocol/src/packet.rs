// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Written for Ferroan from the C# sources
//   OpenMetaverse/_Packets_.cs (Header.ToBytes, BuildHeader, AcksToBytes)
//   OpenMetaverse/Helpers.cs (ZeroDecode, the MSG_* flags)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs (MTU,
//     ZeroEncode, SendPacketData, SendPacketFinal)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// This file is a clean rewrite for the MIT relicense (Q406) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Packet framing: header, zero-coding and appended acks.
//!
//! ```text
//! [flags u8][sequence u32 BE][extra_len u8][extra...][msg number][body...][acks u32 BE...][ack_count u8]
//! ```
//!
//! Tranquillity writes `extra_len` as 0. Zero-coding covers the message
//! number and body, not the 6-byte header and not the appended acks. A zero
//! run is `0x00` and a count; a count of 0 adds nothing, as in
//! `Helpers.ZeroDecode`. The send path keeps the coded form only when it is
//! not longer than the raw one (`LLUDPServer.SendPacketData`).

use ferroan_diag::{self, Kind, UDP_DATAGRAM, UDP_ZERO_EXPANSION};

use crate::{DecodeError, Msg, MsgId, QUAT_PACKING_TOLERANCE, Writer};

/// The flag bits of the first header byte (`Helpers.MSG_*`).
pub struct PacketFlags;

impl PacketFlags {
    pub const ZEROCODED: u8 = 0x80;
    pub const RELIABLE: u8 = 0x40;
    pub const RESENT: u8 = 0x20;
    pub const ACK: u8 = 0x10;
}

/// Flags, sequence and the extra-header length.
pub const HEADER_SIZE: usize = 6;
/// `LLUDPServer.MTU`. OpenMetaverse's `Packet.MTU` is 1200 and is the split
/// size for variable blocks, which this crate does not do.
pub const MTU: usize = 1400;
/// A received datagram fits in `UDPPacketBuffer.BUFFER_SIZE`.
pub const MAX_DATAGRAM: usize = 4096;
/// Cap on bytes produced by zero-expansion. A normal packet stays far under
/// this. OpenMetaverse does not cap it.
pub const MAX_ZERO_EXPANSION: usize = 256 * 1024;

/// The defined bits of the flags byte.
const FLAG_BITS: u8 =
    PacketFlags::ZEROCODED | PacketFlags::RELIABLE | PacketFlags::RESENT | PacketFlags::ACK;

/// Acks one datagram can carry: the count is one byte.
const MAX_APPENDED_ACKS: usize = 255;

const ROUTE: &str = "udp";

#[derive(Debug, Clone)]
pub struct IncomingPacket {
    pub flags: u8,
    pub sequence: u32,
    pub id: MsgId,
    /// Body after the message number, zero-decoded.
    pub body: Vec<u8>,
    /// Appended acks in wire order.
    pub acks: Vec<u32>,
    /// Bytes between the 6-byte header and the message number. Tranquillity
    /// always writes a length of 0.
    pub extra: Vec<u8>,
    /// Size of the whole datagram once zero-decoded (its received size when
    /// it was not zero-coded).
    pub expanded_len: usize,
}

impl IncomingPacket {
    pub fn reliable(&self) -> bool {
        self.flags & PacketFlags::RELIABLE != 0
    }

    pub fn resent(&self) -> bool {
        self.flags & PacketFlags::RESENT != 0
    }

    /// Decode the body as `M`. A packet with another message number is
    /// malformed for `M`.
    pub fn decode<M: Msg>(&self) -> Result<M, DecodeError> {
        if self.id != M::ID {
            return Err(DecodeError::Malformed("message number does not match"));
        }
        M::decode(&self.body)
    }
}

/// Expand zero runs (`Helpers.ZeroDecode`), refusing more than
/// [`MAX_ZERO_EXPANSION`] bytes of output.
fn zero_decode(src: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::with_capacity(src.len() * 2);
    let mut bytes = src.iter();
    while let Some(&b) = bytes.next() {
        let run = if b == 0 {
            let &count = bytes
                .next()
                .ok_or(DecodeError::Malformed("zero run missing a count"))?;
            Some(usize::from(count))
        } else {
            None
        };
        // Check the length the step would reach before growing the buffer,
        // so a refused expansion never allocates past the limit.
        let next_len = out.len() + run.unwrap_or(1);
        if next_len > MAX_ZERO_EXPANSION {
            ferroan_diag::refuse(
                UDP_ZERO_EXPANSION,
                Kind::Hard,
                MAX_ZERO_EXPANSION as u64,
                next_len as u64,
                ROUTE,
            );
            return Err(DecodeError::Malformed("zero expansion too large"));
        }
        match run {
            Some(count) => out.resize(out.len() + count, 0),
            None => out.push(b),
        }
    }
    Ok(out)
}

/// Encode `src` the way `LLUDPServer.ZeroEncode` encodes the bytes after the
/// 6-byte header. The run count is a `byte`, so a run of 256 zeroes is
/// `00 FF` followed by a new run that starts at 1.
fn zero_encode(src: &[u8], out: &mut Vec<u8>) {
    let mut run: u8 = 0;
    for &b in src {
        if b == 0 {
            run = run.wrapping_add(1);
            if run == 0 {
                out.extend_from_slice(&[0x00, 0xFF]);
                run = 1;
            }
        } else {
            if run != 0 {
                out.extend_from_slice(&[0x00, run]);
                run = 0;
            }
            out.push(b);
        }
    }
    if run != 0 {
        out.extend_from_slice(&[0x00, run]);
    }
}

/// Length [`zero_encode`] would produce, without producing it.
fn zero_encoded_len(src: &[u8]) -> usize {
    let mut len = 0;
    let mut run: u8 = 0;
    for &b in src {
        if b == 0 {
            run = run.wrapping_add(1);
            if run == 0 {
                len += 2;
                run = 1;
            }
        } else {
            if run != 0 {
                len += 2;
                run = 0;
            }
            len += 1;
        }
    }
    if run != 0 {
        len += 2;
    }
    len
}

/// Parse a raw datagram.
pub fn parse_packet(data: &[u8]) -> Result<IncomingPacket, DecodeError> {
    if data.len() > MAX_DATAGRAM {
        ferroan_diag::refuse(
            UDP_DATAGRAM,
            Kind::Hard,
            MAX_DATAGRAM as u64,
            data.len() as u64,
            ROUTE,
        );
        return Err(DecodeError::Malformed("packet too large"));
    }
    // The header and at least one byte of message number.
    if data.len() <= HEADER_SIZE {
        return Err(DecodeError::Malformed("packet too short"));
    }
    let header = &data[..HEADER_SIZE];
    let flags = header[0];
    let sequence = u32::from_be_bytes([header[1], header[2], header[3], header[4]]);
    let extra_end = HEADER_SIZE + usize::from(header[5]);
    let extra = data
        .get(HEADER_SIZE..extra_end)
        .ok_or(DecodeError::Malformed("extra header overflow"))?;

    // Appended acks are read back from the end: the count, then that many
    // big-endian sequence numbers before it.
    let mut end = data.len();
    let mut acks = Vec::new();
    if flags & PacketFlags::ACK != 0 {
        let count = usize::from(*data.last().ok_or(DecodeError::Eof)?);
        let trailer = 4 * count + 1;
        end = end
            .checked_sub(trailer)
            .filter(|&e| e >= extra_end)
            .ok_or(DecodeError::Malformed("ack block too large"))?;
        acks = data[end..data.len() - 1]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_be_bytes(*c))
            .collect();
    }

    let coded = &data[extra_end..end];
    let payload = if flags & PacketFlags::ZEROCODED != 0 {
        zero_decode(coded)?
    } else {
        coded.to_vec()
    };
    let (id, id_len) = MsgId::decode(&payload)?;
    let expanded_len = extra_end + payload.len() + (data.len() - end);
    Ok(IncomingPacket {
        flags,
        sequence,
        id,
        body: payload[id_len..].to_vec(),
        acks,
        extra: extra.to_vec(),
        expanded_len,
    })
}

/// Serialize a message into a datagram. `acks` are appended (as many as fit
/// in the MTU); returns how many acks were appended.
pub fn build_packet<M: Msg>(
    msg: &M,
    sequence: u32,
    reliable: bool,
    resent: bool,
    acks: &[u32],
    out: &mut Vec<u8>,
) -> usize {
    let mut w = Writer::new();
    M::ID.encode(&mut w.buf);
    msg.encode_body(&mut w);
    build_raw(&w.buf, M::ZEROCODED, sequence, reliable, resent, acks, out)
}

/// Length of the datagram `build_raw` frames for `payload` with no acks,
/// without building it. Throttles charge this size.
pub fn raw_len(payload: &[u8], zerocoded: bool) -> usize {
    let body = if zerocoded {
        zero_encoded_len(payload).min(payload.len())
    } else {
        payload.len()
    };
    HEADER_SIZE + body
}

/// Frame an already-encoded message (number + body) into `out`, replacing
/// what it held.
///
/// With `zerocoded`, the coded form is kept when it is not longer than the
/// raw one, and otherwise the flag is cleared (`SendPacketData`). Then as
/// many `acks` are appended as `SendPacketFinal`'s loop allows: at most 255,
/// and only while the datagram plus another ack and the count stays under
/// [`MTU`]. Returns how many were appended.
pub fn build_raw(
    payload: &[u8],
    zerocoded: bool,
    sequence: u32,
    reliable: bool,
    resent: bool,
    acks: &[u32],
    out: &mut Vec<u8>,
) -> usize {
    let mut flags = 0u8;
    if reliable {
        flags |= PacketFlags::RELIABLE;
    }
    if resent {
        flags |= PacketFlags::RESENT;
    }
    let code = zerocoded && zero_encoded_len(payload) <= payload.len();
    if code {
        flags |= PacketFlags::ZEROCODED;
    }
    out.clear();
    write_header(out, flags, sequence);
    if code {
        zero_encode(payload, out);
    } else {
        out.extend_from_slice(payload);
    }

    append_acks(out, acks)
}

/// `SendPacketFinal`'s loop: append acks while fewer than 255 are written
/// and the datagram plus another ack and the count stays under [`MTU`].
/// Sets the ACK flag and writes the count when at least one fits.
fn append_acks(out: &mut Vec<u8>, acks: &[u32]) -> usize {
    let mut count = 0;
    while count < acks.len() && count < MAX_APPENDED_ACKS && out.len() + 5 < MTU {
        out.extend_from_slice(&acks[count].to_be_bytes());
        count += 1;
    }
    if count > 0 {
        out.push(count as u8);
        out[0] |= PacketFlags::ACK;
    }
    count
}

fn write_header(out: &mut Vec<u8>, flags: u8, sequence: u32) {
    out.push(flags);
    out.extend_from_slice(&sequence.to_be_bytes());
    out.push(0);
}

/// A non-empty extra header is not written back (see `docs/PROTOCOL.md`).
fn refuse_extra(parsed: &IncomingPacket) -> Result<(), DecodeError> {
    if parsed.extra.is_empty() {
        Ok(())
    } else {
        Err(DecodeError::Malformed("extra header is not re-encoded"))
    }
}

/// Frame `body` with the sequence, flags and acks of `parsed`. Acks are
/// appended by the same rule as [`build_raw`], so a datagram the C# send path
/// wrote keeps all of its acks.
fn reframe(parsed: &IncomingPacket, body: &[u8]) -> Result<Vec<u8>, DecodeError> {
    refuse_extra(parsed)?;
    let mut payload = Vec::with_capacity(body.len() + 4);
    parsed.id.encode(&mut payload);
    payload.extend_from_slice(body);

    // The received coding choice is kept: the body is coded exactly when the
    // datagram arrived flagged ZEROCODED. Tranquillity's send path drops the
    // flag when the coded form would be longer (`LLUDPServer.SendPacketData`),
    // but a viewer keeps it whenever the coded packet fits its buffer
    // (OpenMetaverse `Simulator.SendPacketData`), so a received client
    // datagram may be coded and one byte longer than raw. New outbound
    // packets still take the send path's rule in [`build_raw`].
    // Only the four defined flag bits are written back. The ACK flag is set
    // again below when acks are appended.
    let flags = parsed.flags & FLAG_BITS & !PacketFlags::ACK;
    let code = flags & PacketFlags::ZEROCODED != 0;
    let mut out = Vec::with_capacity(payload.len() + HEADER_SIZE + 4 * parsed.acks.len() + 1);
    write_header(&mut out, flags, parsed.sequence);
    if code {
        zero_encode(&payload, &mut out);
    } else {
        out.extend_from_slice(&payload);
    }
    append_acks(&mut out, &parsed.acks);
    Ok(out)
}

/// Decode a datagram and encode it again with the same sequence, flags and
/// acks. Zero-coding follows the flag on the datagram: a flagged datagram is
/// coded again even when the coded form is longer, as a viewer sends it. Tranquillity sets
/// that flag on some messages the template marks Unencoded.
pub fn reencode_datagram(data: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let parsed = parse_packet(data)?;
    refuse_extra(&parsed)?;
    let body = crate::reencode_body(parsed.id, &parsed.body)?;
    reframe(&parsed, &body)
}

/// [`reencode_datagram`], but each packed quaternion keeps the x, y and z it
/// was read with instead of the `ToBytes` rescale.
///
/// A server packet in a capture is checked this way. C# writes `ToBytes`
/// output; reading that back rebuilds `w`, and packing it again does not
/// always give the same bytes. Every other byte must still match. Whether
/// Ferroan packs as OpenMetaverse does is the oracle's `quaternion-batch`
/// fixture, not this check.
pub fn reencode_datagram_keeping_quats(data: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let parsed = parse_packet(data)?;
    refuse_extra(&parsed)?;
    let body = crate::reencode_body_keeping_quats(parsed.id, &parsed.body)?;
    reframe(&parsed, &body)
}

/// Whether `original` matches [`reencode_datagram`] except for packed
/// quaternion components inside [`crate::QUAT_PACKING_TOLERANCE`].
///
/// The header, message, acks and every non-quaternion body byte must match.
/// The body length must match, so a trailing byte is not treated as packing.
/// The zero-coding must be the canonical one: the original body framed again
/// has to give back the original datagram. A packet the server sent is not
/// checked here: see [`reencode_datagram_keeping_quats`].
pub fn client_datagram_within_quat_packing(original: &[u8]) -> Result<bool, DecodeError> {
    let parsed = parse_packet(original)?;
    refuse_extra(&parsed)?;
    let (body, marks) = crate::reencode_body_quat_marks(parsed.id, &parsed.body)?;
    if reframe(&parsed, &parsed.body)? != original || body.len() != parsed.body.len() {
        return Ok(false);
    }
    let mut at = 0;
    while at < body.len() {
        if marks.get(at).copied().unwrap_or(false) {
            // A quaternion component: four bytes, compared as floats.
            let (Some(ours), Some(theirs)) = (body.get(at..at + 4), parsed.body.get(at..at + 4))
            else {
                return Ok(false);
            };
            let ours = f32::from_le_bytes([ours[0], ours[1], ours[2], ours[3]]);
            let theirs = f32::from_le_bytes([theirs[0], theirs[1], theirs[2], theirs[3]]);
            // Same bits, or a real gap within the tolerance. A NaN on one
            // side makes the gap NaN, which is not within anything.
            let same_bits = ours.to_bits() == theirs.to_bits();
            let close = (ours - theirs).abs() <= QUAT_PACKING_TOLERANCE;
            if !same_bits && !close {
                return Ok(false);
            }
            at += 4;
        } else {
            if body[at] != parsed.body[at] {
                return Ok(false);
            }
            at += 1;
        }
    }
    Ok(true)
}

/// Decode, replace session, agent, name, circuit and IP fields, and encode
/// again. Other bytes follow the same path as
/// [`reencode_datagram_keeping_quats`], so packed quaternions keep their bytes.
pub fn scrub_datagram(data: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let parsed = parse_packet(data)?;
    refuse_extra(&parsed)?;
    let body = crate::scrub_body(parsed.id, &parsed.body)?;
    reframe(&parsed, &body)
}

#[cfg(test)]
#[path = "packet_tests.rs"]
mod tests;

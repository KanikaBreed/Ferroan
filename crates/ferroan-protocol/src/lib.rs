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
// Written for Ferroan from the C# sources
//   OpenMetaverse/_Packets_.cs (Header frequencies and numbers, the field
//     encodings of the generated blocks)
//   OpenMetaverse.Types/Quaternion.cs (ToBytes, FromBytes, LengthSquared)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// The one block the template adds, ImprovedInstantMessage's EstateBlock,
// follows OpenSim-NGC/OpenSim-Tranquillity
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//   (SendInstantMessage) @ 7dbaf74dd6 (Pin10).
// This file is a clean rewrite for the MIT relicense (Q406) and contains no
// Aurora Viewer code. Since Q409 nothing in the crate comes from the Second
// Life viewer template.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! LLUDP messages generated from libopenmetaverse's template, plus the
//! `EstateBlock` Tranquillity writes at the end of `ImprovedInstantMessage`.
//!
//! `build.rs` turns `message_template.msg` into one struct per message
//! ([`msgs`]). This file holds what the generated code calls: the body
//! [`Reader`] and [`Writer`], the [`Msg`] trait, quaternion packing, and the
//! functions that pick a message by number. Framing and zero-coding are in
//! [`packet`]. See `docs/PROTOCOL.md`.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

use glam::{DVec3, Quat, Vec3, Vec4};
use uuid::Uuid;

pub mod packet;
pub mod reliability;

pub use packet::{IncomingPacket, PacketFlags, build_packet, parse_packet};

/// A message number with its frequency.
///
/// A template `Fixed` number (`0xFFFFFFFB`) is `Low` with its low 16 bits:
/// it has the same four wire bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MsgId {
    High(u8),
    Medium(u8),
    Low(u16),
}

impl MsgId {
    /// Append the wire form: one byte, `FF` and one byte, or `FF FF` and a
    /// big-endian `u16` (`Header.ToBytes`).
    pub fn encode(self, w: &mut Vec<u8>) {
        match self {
            MsgId::High(n) => w.push(n),
            MsgId::Medium(n) => w.extend_from_slice(&[0xFF, n]),
            MsgId::Low(n) => {
                w.extend_from_slice(&[0xFF, 0xFF]);
                w.extend_from_slice(&n.to_be_bytes());
            }
        }
    }

    /// Decode a message number; returns the id and its encoded length.
    pub fn decode(b: &[u8]) -> Result<(MsgId, usize), DecodeError> {
        match b {
            [] => Err(DecodeError::Eof),
            [0xFF, 0xFF, hi, lo, ..] => Ok((MsgId::Low(u16::from_be_bytes([*hi, *lo])), 4)),
            [0xFF, 0xFF, ..] => Err(DecodeError::Eof),
            [0xFF, n, ..] => Ok((MsgId::Medium(*n), 2)),
            [0xFF] => Err(DecodeError::Eof),
            [n, ..] => Ok((MsgId::High(*n), 1)),
        }
    }
}

/// Template facts about one message.
#[derive(Debug, Clone, Copy)]
pub struct MsgInfo {
    pub name: &'static str,
    pub zerocoded: bool,
    pub trusted: bool,
    /// The template header carries `Deprecated`. `UDPDeprecated` (the viewer
    /// sends it over a capability instead) does not count.
    pub deprecated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    #[error("unexpected end of message")]
    Eof,
    #[error("malformed packet: {0}")]
    Malformed(&'static str),
}

/// A typed template message.
pub trait Msg: Sized {
    const NAME: &'static str;
    const ID: MsgId;
    const ZEROCODED: bool;
    const TRUSTED: bool;
    fn encode_body(&self, w: &mut Writer);
    fn decode_body(r: &mut Reader) -> Result<Self, DecodeError>;

    /// Decode from a body slice (after the message number, zero-decoded).
    fn decode(body: &[u8]) -> Result<Self, DecodeError> {
        Self::decode_body(&mut Reader::new(body))
    }
}

/// What the generator knows about a message beyond [`Msg`].
pub(crate) trait Template: Msg {
    const DEPRECATED: bool;
    const ID_CHECK: Option<IdCheck>;
    /// The generated `scrub`.
    fn redact(&mut self);
}

/// Work done with a message type picked by number (`msgs::dispatch`).
pub(crate) trait Visit {
    type Output;
    fn visit<M: Template>(self) -> Self::Output;
}

/// Zeroes handed out for a fixed field that starts exactly at the end.
const ZEROS: [u8; 64] = [0; 64];

/// Little-endian body reader.
pub struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Reader { data, at: 0 }
    }

    #[inline]
    pub fn remaining(&self) -> usize {
        self.data.len() - self.at
    }

    /// Take `n` bytes.
    ///
    /// A short read is [`DecodeError::Eof`] and leaves the position where it
    /// was. One case is not short: when nothing is left and `n` is at most
    /// 64, the result is `n` zeroes and the position again does not move.
    /// That is how a field missing from the end of a body reads, as the
    /// viewer's template reader fills it. The generated decoders stop at the
    /// first error and read a bounded number of fields, so the zero case
    /// cannot repeat without end.
    #[inline]
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let rest = &self.data[self.at..];
        if let Some(bytes) = rest.get(..n) {
            self.at += n;
            Ok(bytes)
        } else if rest.is_empty() && n <= ZEROS.len() {
            Ok(&ZEROS[..n])
        } else {
            Err(DecodeError::Eof)
        }
    }

    #[inline]
    fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    #[inline]
    pub fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.array::<1>()?[0])
    }

    #[inline]
    pub fn i8(&mut self) -> Result<i8, DecodeError> {
        Ok(i8::from_le_bytes(self.array()?))
    }

    #[inline]
    pub fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    #[inline]
    pub fn i16(&mut self) -> Result<i16, DecodeError> {
        Ok(i16::from_le_bytes(self.array()?))
    }

    #[inline]
    pub fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    #[inline]
    pub fn i32(&mut self) -> Result<i32, DecodeError> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    #[inline]
    pub fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    #[inline]
    pub fn i64(&mut self) -> Result<i64, DecodeError> {
        Ok(i64::from_le_bytes(self.array()?))
    }

    #[inline]
    pub fn f32(&mut self) -> Result<f32, DecodeError> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    #[inline]
    pub fn f64(&mut self) -> Result<f64, DecodeError> {
        Ok(f64::from_le_bytes(self.array()?))
    }

    /// One byte; anything but zero is true.
    #[inline]
    pub fn bool(&mut self) -> Result<bool, DecodeError> {
        Ok(self.u8()? != 0)
    }

    /// Three `f32`s. Each component is its own read, so the zero rule of
    /// [`Reader::take`] applies per component.
    #[inline]
    pub fn vec3(&mut self) -> Result<Vec3, DecodeError> {
        Ok(Vec3::new(self.f32()?, self.f32()?, self.f32()?))
    }

    /// Three `f64`s, read one by one.
    #[inline]
    pub fn dvec3(&mut self) -> Result<DVec3, DecodeError> {
        Ok(DVec3::new(self.f64()?, self.f64()?, self.f64()?))
    }

    /// Four `f32`s, read one by one.
    #[inline]
    pub fn vec4(&mut self) -> Result<Vec4, DecodeError> {
        Ok(Vec4::new(
            self.f32()?,
            self.f32()?,
            self.f32()?,
            self.f32()?,
        ))
    }

    /// Packed LLQuaternion: x, y, z, with w reconstructed.
    ///
    /// OpenMetaverse `Quaternion.FromBytes(..., normalized: true)` uses
    /// `1 - x² - y² - z² > 1e-6`.
    #[inline]
    pub fn quat(&mut self) -> Result<Quat, DecodeError> {
        Ok(unpack_quat(self.vec3()?))
    }

    /// Sixteen bytes in network order.
    #[inline]
    pub fn uuid(&mut self) -> Result<Uuid, DecodeError> {
        Ok(Uuid::from_bytes(self.array()?))
    }

    /// The four wire bytes, unchanged.
    #[inline]
    pub fn ipaddr(&mut self) -> Result<[u8; 4], DecodeError> {
        self.array()
    }

    /// Ports are transported in network byte order.
    #[inline]
    pub fn ipport(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub fn fixed(&mut self, n: usize) -> Result<Vec<u8>, DecodeError> {
        Ok(self.take(n)?.to_vec())
    }

    /// A variable field with a one-byte length.
    pub fn var1(&mut self) -> Result<Vec<u8>, DecodeError> {
        let len = usize::from(self.u8()?);
        Ok(self.take(len)?.to_vec())
    }

    /// A variable field with a little-endian `u16` length.
    ///
    /// With exactly one byte left the length cannot be read: that is
    /// [`DecodeError::Eof`], and the position does not move, however often it
    /// is called. With nothing left the length reads as zero (see
    /// [`Reader::take`]).
    pub fn var2(&mut self) -> Result<Vec<u8>, DecodeError> {
        if self.remaining() == 1 {
            return Err(DecodeError::Eof);
        }
        let len = usize::from(self.u16()?);
        Ok(self.take(len)?.to_vec())
    }

    /// Variable block count; a missing count at the end of data means zero
    /// blocks, as the viewer's template reader treats it.
    pub fn block_count(&mut self) -> Result<usize, DecodeError> {
        if self.remaining() == 0 {
            Ok(0)
        } else {
            Ok(usize::from(self.u8()?))
        }
    }
}

/// Reconstruct w from a packed (x, y, z) unit quaternion.
///
/// `Quaternion.FromBytes` with `normalized` true: `1 - x² - y² - z²`,
/// evaluated left to right in `f32`; w is its square root when it is greater
/// than `1e-6`, and zero otherwise.
pub fn unpack_quat(v: Vec3) -> Quat {
    let rest = 1.0f32 - v.x * v.x - v.y * v.y - v.z * v.z;
    let w = if rest > 1e-6 { rest.sqrt() } else { 0.0 };
    Quat::from_xyzw(v.x, v.y, v.z, w)
}

/// Absolute gap allowed on one packed component when a client datagram is
/// compared field by field.
///
/// Ferrobot normalizes with glam, forces `w` non-negative and writes `x`, `y`
/// and `z`; [`pack_quat`] rescales with the OpenMetaverse length rule. On the
/// headings the protocol tests cover, the two stay inside this gap. A larger
/// gap is a different rotation, not packing.
pub const QUAT_PACKING_TOLERANCE: f32 = 2.0e-6;

/// `Quaternion.LengthSquared` as OpenMetaverse computes it on x86-64.
///
/// With SSE4.1 it is `Sse41.DotProduct(q, q, 0xf1)`, and `DPPS` adds the
/// products in pairs: `(x² + y²) + (z² + w²)`. The scalar branch other
/// machines take adds left to right and can differ in the last bit. x86-64 is
/// the reference (D71 in `docs/DECISIONS.md`).
#[inline]
pub fn quat_length_squared(q: Quat) -> f32 {
    (q.x * q.x + q.y * q.y) + (q.z * q.z + q.w * q.w)
}

/// Pack a quaternion the way `Quaternion.ToBytes` does.
///
/// `norm` is [`quat_length_squared`]. When `norm > 1e-6 || norm < 0.9999`,
/// the three floats are `scale * x`, `scale * y` and `scale * z`, with
/// `scale = -1/sqrt(norm)` when `w < 0` and `1/sqrt(norm)` otherwise. Any
/// real `norm` passes one of the two tests, so the other branch, three
/// zeroes, is reached only by a NaN. [`unpack_quat`] rebuilds a `w` that is
/// not the one that was scaled, so packing what was just unpacked does not
/// always give the same bytes.
pub fn pack_quat(q: Quat) -> [f32; 3] {
    let norm = quat_length_squared(q);
    let packed = if norm > 1e-6 || norm < 0.9999 {
        let scale = if q.w < 0.0 {
            -1.0 / norm.sqrt()
        } else {
            1.0 / norm.sqrt()
        };
        [scale * q.x, scale * q.y, scale * q.z]
    } else {
        [0.0; 3]
    };
    x86_nan(packed, q)
}

/// The NaN an x86-64 SSE operation writes when no operand is a NaN, such as
/// `inf * 0`: quiet, with the sign bit set. ARM64 writes it positive
/// (`0x7FC00000`).
pub const X86_DEFAULT_NAN: u32 = 0xFFC0_0000;

/// Give a NaN that [`pack_quat`] made from non-NaN inputs (the zero
/// quaternion's `(1 / sqrt(0)) * 0`) x86-64's bits on every machine (D71).
/// A NaN that came in is left as the hardware passes it on.
fn x86_nan(packed: [f32; 3], q: Quat) -> [f32; 3] {
    if q.is_nan() {
        return packed;
    }
    packed.map(|v| {
        if v.is_nan() {
            f32::from_bits(X86_DEFAULT_NAN)
        } else {
            v
        }
    })
}

/// Little-endian body writer.
#[derive(Default)]
pub struct Writer {
    pub buf: Vec<u8>,
    /// One flag per byte once [`Writer::record_quat_marks`] has been called:
    /// true where [`Writer::quat`] wrote.
    quat_marks: Option<Vec<bool>>,
    /// Set by [`Writer::keep_packed_quats`].
    keep_quats: bool,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record which bytes the following [`Writer::quat`] calls write.
    pub(crate) fn record_quat_marks(&mut self) {
        self.quat_marks = Some(Vec::new());
    }

    /// Write each quaternion's x, y and z as they are, with no `ToBytes`
    /// rescale. A packet decoded and encoded this way gives back its own
    /// bytes, so the scrub and the capture check change only identities.
    pub(crate) fn keep_packed_quats(&mut self) {
        self.keep_quats = true;
    }

    /// The flags from [`Writer::record_quat_marks`], one per body byte.
    pub(crate) fn take_quat_marks(&mut self) -> Vec<bool> {
        let mut marks = self.quat_marks.take().unwrap_or_default();
        marks.resize(self.buf.len(), false);
        marks
    }

    #[inline]
    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    #[inline]
    pub fn i8(&mut self, v: i8) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn i16(&mut self, v: i16) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn i64(&mut self, v: i64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn f32(&mut self, v: f32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    #[inline]
    pub fn f64(&mut self, v: f64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    /// One byte, 1 or 0.
    #[inline]
    pub fn bool(&mut self, v: bool) {
        self.buf.push(u8::from(v));
    }

    #[inline]
    pub fn vec3(&mut self, v: Vec3) {
        for c in v.to_array() {
            self.f32(c);
        }
    }

    #[inline]
    pub fn dvec3(&mut self, v: DVec3) {
        for c in v.to_array() {
            self.f64(c);
        }
    }

    #[inline]
    pub fn vec4(&mut self, v: Vec4) {
        for c in v.to_array() {
            self.f32(c);
        }
    }

    /// Twelve bytes: [`pack_quat`], or the raw x, y and z after
    /// [`Writer::keep_packed_quats`].
    #[inline]
    pub fn quat(&mut self, q: Quat) {
        let xyz = if self.keep_quats {
            [q.x, q.y, q.z]
        } else {
            pack_quat(q)
        };
        if let Some(marks) = self.quat_marks.as_mut() {
            marks.resize(self.buf.len(), false);
            marks.resize(self.buf.len() + 12, true);
        }
        for c in xyz {
            self.f32(c);
        }
    }

    /// Sixteen bytes in network order.
    #[inline]
    pub fn uuid(&mut self, v: Uuid) {
        self.buf.extend_from_slice(v.as_bytes());
    }

    /// The four wire bytes, unchanged.
    #[inline]
    pub fn ipaddr(&mut self, v: [u8; 4]) {
        self.buf.extend_from_slice(&v);
    }

    /// Network byte order.
    #[inline]
    pub fn ipport(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    /// Exactly `n` bytes: `v` cut to `n`, or padded with zeroes.
    pub fn fixed(&mut self, v: &[u8], n: usize) {
        let kept = v.len().min(n);
        self.buf.extend_from_slice(&v[..kept]);
        self.buf.resize(self.buf.len() + (n - kept), 0);
    }

    /// A one-byte length and the bytes, cut to 255.
    pub fn var1(&mut self, v: &[u8]) {
        let len = v.len().min(usize::from(u8::MAX));
        self.buf.push(len as u8);
        self.buf.extend_from_slice(&v[..len]);
    }

    /// A little-endian `u16` length and the bytes, cut to 65535.
    pub fn var2(&mut self, v: &[u8]) {
        let len = v.len().min(usize::from(u16::MAX));
        self.u16(len as u16);
        self.buf.extend_from_slice(&v[..len]);
    }
}

/// Helper: build a NUL-terminated string field as SL expects.
pub fn str_field(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() + 1);
    out.extend_from_slice(s.as_bytes());
    out.push(0);
    out
}

/// Helper: decode a (possibly NUL-terminated) string field. Bytes after the
/// first NUL are dropped; invalid UTF-8 is replaced.
pub fn field_str(b: &[u8]) -> String {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf8_lossy(&b[..end]).into_owned()
}

/// Helper: read a variable-length field the way `Util.FieldToString` reads it
/// (`OpenSim.Framework/Util.cs` 1680-1740 at Pin10
/// `7dbaf74dd6d4c520d31875b7e37a31fade29323a`, through the one-argument
/// overload at 1659-1661 that passes an empty field name, so no line
/// carries a prefix).
///
/// A field whose every byte is printable ASCII, tab, CR, LF or NUL decodes as
/// UTF-8 minus its last byte — the terminator the viewer wrote — and then
/// `CleanString` (2323-2331) cuts at the first NUL, CR or LF. A field with any
/// other byte, which includes every non-ASCII UTF-8 name, becomes a hex dump
/// of the whole field, terminator included: rows of sixteen bytes, each a pair
/// of upper-case hex digits and a space with three spaces for a missing tail,
/// then up to sixteen characters — the byte itself when it is in `0x20..0x7E`,
/// a dot otherwise — and rows separated by the host's newline. An empty field
/// decodes to the empty string.
pub fn field_to_string(b: &[u8]) -> String {
    if b.is_empty() {
        return String::new();
    }
    let printable = b
        .iter()
        .all(|&c| (0x20..=0x7E).contains(&c) || matches!(c, 0x09 | 0x0D | 0x0A | 0x00));
    if printable {
        // 1700: `Util.UTF8.GetString(bytes, 0, bytes.Length - 1)`, then
        // `CleanString`. Every byte here is ASCII, so the decode is exact and
        // the lossy conversion cannot replace anything.
        let text = String::from_utf8_lossy(&b[..b.len() - 1]);
        return match text.find(['\0', '\r', '\n']) {
            Some(cut) => text[..cut].to_owned(),
            None => text.into_owned(),
        };
    }
    // 1703-1727: the hex dump. `Environment.NewLine` is the host's newline;
    // the fixture is recorded at the Linux pin, so the port follows its own
    // host the same way.
    let newline = if cfg!(windows) { "\r\n" } else { "\n" };
    let mut out = String::with_capacity(b.len() * 4 + 16);
    let mut row = 0;
    while row < b.len() {
        if row != 0 {
            out.push_str(newline);
        }
        for offset in 0..16 {
            match row + offset {
                index if index < b.len() => {
                    out.push_str(&format!("{:02X} ", b[index]));
                }
                _ => out.push_str("   "),
            }
        }
        for offset in 0..16 {
            let index = row + offset;
            if index >= b.len() {
                break;
            }
            let byte = b[index];
            out.push(if (0x20..0x7E).contains(&byte) {
                byte as char
            } else {
                '.'
            });
        }
        row += 16;
    }
    out
}

/// The scrub's agent placeholder.
pub(crate) const SCRUB_AGENT: Uuid = Uuid::from_u128(1);
/// The scrub's session placeholder.
pub(crate) const SCRUB_SESSION: Uuid = Uuid::from_u128(2);
/// `127.0.0.1` as four wire bytes.
pub(crate) const SCRUB_IPADDR: [u8; 4] = [127, 0, 0, 1];
/// The scrub's text placeholder.
pub(crate) const SCRUB_TEXT: &[u8] = b"Redacted";

#[allow(clippy::all, non_snake_case, dead_code, unused_variables)]
pub mod msgs {
    include!(concat!(env!("OUT_DIR"), "/messages.rs"));

    pub use crate::{
        IdCheck, id_check, message_info, reencode_body, reencode_body_keeping_quats,
        reencode_body_quat_marks, scrub_body,
    };
}

pub use packet::{
    client_datagram_within_quat_packing, reencode_datagram, reencode_datagram_keeping_quats,
    scrub_datagram,
};

/// Template facts for a message number, or `None` when the template has no
/// such message.
pub fn message_info(id: MsgId) -> Option<MsgInfo> {
    struct Info;
    impl Visit for Info {
        type Output = MsgInfo;
        fn visit<M: Template>(self) -> MsgInfo {
            MsgInfo {
                name: M::NAME,
                zerocoded: M::ZEROCODED,
                trusted: M::TRUSTED,
                deprecated: M::DEPRECATED,
            }
        }
    }
    msgs::dispatch(id, Info)
}

/// Where a message keeps the ids C# `Packet.ValidIDs` checks.
///
/// `agent` and `session` are the body offsets of `AgentData.AgentID` and
/// `AgentData.SessionID`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdCheck {
    pub agent: usize,
    pub session: usize,
}

/// The id offsets for a message whose `AgentData` block holds both
/// `AgentID` and `SessionID` (the libopenmetaverse classes set
/// `NeedValidateIDs` for exactly those), or `None`.
pub fn id_check(id: MsgId) -> Option<IdCheck> {
    struct Ids;
    impl Visit for Ids {
        type Output = Option<IdCheck>;
        fn visit<M: Template>(self) -> Option<IdCheck> {
            M::ID_CHECK
        }
    }
    msgs::dispatch(id, Ids).flatten()
}

#[derive(Clone, Copy)]
enum Recode {
    Pack,
    KeepQuats,
    QuatMarks,
    Scrub,
}

struct Recoder<'a> {
    body: &'a [u8],
    mode: Recode,
}

impl Visit for Recoder<'_> {
    type Output = Result<(Vec<u8>, Vec<bool>), DecodeError>;
    fn visit<M: Template>(self) -> Self::Output {
        let mut message = M::decode(self.body)?;
        let mut w = Writer::new();
        match self.mode {
            Recode::Pack => {}
            Recode::KeepQuats => w.keep_packed_quats(),
            Recode::QuatMarks => w.record_quat_marks(),
            Recode::Scrub => {
                message.redact();
                w.keep_packed_quats();
            }
        }
        message.encode_body(&mut w);
        let marks = w.take_quat_marks();
        Ok((w.buf, marks))
    }
}

fn recode(id: MsgId, body: &[u8], mode: Recode) -> Result<(Vec<u8>, Vec<bool>), DecodeError> {
    msgs::dispatch(id, Recoder { body, mode }).ok_or(DecodeError::Malformed("unknown message"))?
}

/// Decode a body as message `id` and encode it again. Quaternions go through
/// [`pack_quat`].
pub fn reencode_body(id: MsgId, body: &[u8]) -> Result<Vec<u8>, DecodeError> {
    recode(id, body, Recode::Pack).map(|(bytes, _)| bytes)
}

/// [`reencode_body`], but each packed quaternion keeps the x, y and z it was
/// read with.
pub fn reencode_body_keeping_quats(id: MsgId, body: &[u8]) -> Result<Vec<u8>, DecodeError> {
    recode(id, body, Recode::KeepQuats).map(|(bytes, _)| bytes)
}

/// [`reencode_body`], with one flag per output byte that is true where a
/// quaternion was written.
pub fn reencode_body_quat_marks(
    id: MsgId,
    body: &[u8],
) -> Result<(Vec<u8>, Vec<bool>), DecodeError> {
    recode(id, body, Recode::QuatMarks)
}

/// Decode a body as message `id`, replace its identities (see
/// [`scrub_datagram`]) and encode it again with packed quaternions kept.
pub fn scrub_body(id: MsgId, body: &[u8]) -> Result<Vec<u8>, DecodeError> {
    recode(id, body, Recode::Scrub).map(|(bytes, _)| bytes)
}

#[cfg(test)]
mod tests;

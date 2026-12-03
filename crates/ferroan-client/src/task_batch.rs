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
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (ProcessEntityUpdates' full and terse budgets, full packet assembly,
//      and the ObjectUpdateCached assembly at 5528–5602)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPZeroEncoder.cs (Position, ZeroCount and Finish)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! ProcessEntityUpdates at Pin9, LLClientView.cs 4996–5431, 5685–5727 and
//! LLUDPZeroEncoder.cs. Dequeue estimates and the encoded packet split are
//! independent. An object-animation body follows the terse list and does not
//! spend another budget: the full or compressed update already reserved
//! `24 + 20 * count`.
//! Material bodies ride along after that and do not spend the budget.

use crate::AVATAR_TERSE_LEN;
use ferroan_diag::{Kind, UDP_DATAGRAM};
use ferroan_protocol::{
    Msg, Writer,
    msgs::{
        ObjectAnimation, ObjectProperties, ObjectUpdate, ObjectUpdateCached,
        ObjectUpdateCompressed,
        object_animation::{AnimationList, Sender},
        object_update::ObjectData,
        object_update_compressed::ObjectData as CompressedObjectData,
    },
    packet::{HEADER_SIZE, MAX_DATAGRAM},
};

/// `LLUDPServer.MAXPAYLOAD`. Property packets split at this absolute position.
const MAX_PAYLOAD: usize = 1200;

/// `LLClientView` splits a probe packet after the block that passes
/// `MAXPAYLOAD - 13`. Position starts at 18 and each record is 12 bytes, so
/// that block is the 98th and it stays in the packet.
const PROBES_PER_PACKET: usize = 98;

/// One callback's Task sends: full packets, terse blocks, then material bodies.
pub struct TaskPackets {
    pub full: Vec<Vec<u8>>,
    pub compressed: Vec<Vec<u8>>,
    /// `ObjectUpdateCached` bodies, reliable and not zero-coded. Each holds at
    /// most [`PROBES_PER_PACKET`] records.
    pub probes: Vec<Vec<u8>>,
    pub terse: Vec<Vec<u8>>,
    pub materials: Vec<Vec<u8>>,
    /// Reliable unencoded `ObjectAnimation` bodies, after terse and before materials.
    pub animations: Vec<Vec<u8>>,
    /// Local ids recorded from `PrimUpdateFlags.Kill` during this drain.
    pub kills: Vec<u32>,
}

struct ProbeRecord {
    id: u32,
    crc: u32,
    update_flags: u32,
}

/// One Task queue-empty callback, bounded by its byte estimate and reliable window.
pub struct TaskBatch {
    budget: i32,
    slots: usize,
    region_handle: u64,
    time_dilation: f32,
    full: Option<FullPackets>,
    compressed: Option<FullPackets>,
    probes: Vec<ProbeRecord>,
    terse: Vec<Vec<u8>>,
    materials: Vec<Vec<u8>>,
    animations: Vec<Vec<u8>>,
    kills: Vec<u32>,
}

impl TaskBatch {
    /// Drain one callback, preserving full packet boundaries and the pending terse blocks.
    pub fn drain(
        feed: &dyn crate::EntityUpdates,
        handle: u64,
        budget: i32,
        slots: usize,
    ) -> TaskPackets {
        let mut batch = Self::new(handle, budget, slots, feed.time_dilation());
        feed.take_updates(&mut batch);
        batch.finish()
    }

    fn new(handle: u64, budget: i32, slots: usize, time_dilation: f32) -> Self {
        Self {
            budget: if budget <= 0 { i32::MAX } else { budget },
            slots,
            region_handle: handle,
            time_dilation,
            full: None,
            compressed: None,
            probes: Vec::new(),
            terse: Vec::new(),
            materials: Vec::new(),
            animations: Vec::new(),
            kills: Vec::new(),
        }
    }

    /// `PrimUpdateFlags.Kill`: 30 estimated bytes, no full or terse slot.
    pub fn note_kill(&mut self, local_id: u32) {
        self.budget -= 30;
        self.kills.push(local_id);
    }

    pub fn has_room(&self) -> bool {
        self.budget > 0 && self.slots > 0
    }

    /// Room for the next dequeued update. A probe that continues an open
    /// datagram already spent that datagram's one reliable slot.
    pub fn accepts(&self, next_is_probe: bool) -> bool {
        self.budget > 0 && (self.slots > 0 || (next_is_probe && self.probe_datagram_open()))
    }

    fn probe_datagram_open(&self) -> bool {
        let count = self.probes.len();
        count > 0 && !count.is_multiple_of(PROBES_PER_PACKET)
    }

    /// An avatar block costs 63 bytes. A prim block without a texture entry costs 47.
    pub fn push_terse(&mut self, block: &[u8]) {
        self.slots -= 1;
        let body = if block.len() == AVATAR_TERSE_LEN {
            63
        } else {
            47
        };
        self.budget -= body + if self.terse.is_empty() { 18 } else { 0 };
        self.terse.push(block.to_vec());
    }

    pub fn push_full(&mut self, block: &ObjectData, animation_count: Option<usize>) {
        self.slots -= 1;
        let cost = if matches!(block.p_code, 95 | 111 | 255) {
            70
        } else {
            150
        };
        self.budget -= cost + if self.full.is_none() { 18 } else { 0 };
        self.charge_animations(animation_count);
        let mut writer = Writer::new();
        block.encode(&mut writer);
        let region_handle = self.region_handle;
        let time_dilation = self.time_dilation;
        self.full
            .get_or_insert_with(|| FullPackets::new(region_handle, time_dilation))
            .push(&writer.buf);
    }

    /// One compressed part. Trees cost 64 and other prims 120. The first
    /// compressed packet of the callback costs 18, separate from the full list.
    /// The split is `MAXPAYLOAD - 200` (position 1000), not the full update's 900.
    /// A queued animation is charged here too: Pin9 reserves it at dequeue,
    /// before it chooses compressed or full output (`LLClientView.cs` 5196–5207).
    pub fn push_compressed(
        &mut self,
        update_flags: u32,
        data: &[u8],
        pcode: u8,
        animation_count: Option<usize>,
    ) {
        self.slots -= 1;
        let cost = if matches!(pcode, 95 | 111 | 255) {
            64
        } else {
            120
        };
        self.budget -= cost + if self.compressed.is_none() { 18 } else { 0 };
        self.charge_animations(animation_count);
        let mut writer = Writer::new();
        CompressedObjectData {
            update_flags,
            data: data.to_vec(),
        }
        .encode(&mut writer);
        let region_handle = self.region_handle;
        let time_dilation = self.time_dilation;
        self.compressed
            .get_or_insert_with(|| FullPackets::compressed(region_handle, time_dilation))
            .push(&writer.buf);
    }

    /// `24 + 20 * count` for a dequeued animation collection, even when the
    /// `ObjectAnimation` packet is later skipped.
    fn charge_animations(&mut self, animation_count: Option<usize>) {
        if let Some(count) = animation_count {
            let bytes = 24usize.saturating_add(20usize.saturating_mul(count));
            self.budget = self
                .budget
                .saturating_sub(i32::try_from(bytes).unwrap_or(i32::MAX));
        }
    }

    /// One cached probe. The first probe of this callback costs 18, then each
    /// record costs 12. The 18 is once for the list, not once per packet.
    /// One reliable slot covers the datagram, which holds 98 records. Pin8
    /// has no per-record window charge (`LLClientView.cs` 5528–5602).
    pub fn push_probe(&mut self, id: u32, crc: u32, update_flags: u32) {
        if self.probes.len().is_multiple_of(PROBES_PER_PACKET) {
            self.slots -= 1;
        }
        self.budget -= 12 + if self.probes.is_empty() { 18 } else { 0 };
        self.probes.push(ProbeRecord {
            id,
            crc,
            update_flags,
        });
    }

    /// A material body is already encoded. It does not take a slot or estimated bytes.
    pub fn push_material(&mut self, body: Vec<u8>) {
        self.materials.push(body);
    }

    /// One `ObjectAnimation` body. The full or compressed update already reserved its bytes.
    pub fn push_animation(&mut self, body: Vec<u8>) {
        self.animations.push(body);
    }

    fn finish(self) -> TaskPackets {
        TaskPackets {
            full: self.full.map(FullPackets::finish).unwrap_or_default(),
            compressed: self.compressed.map(FullPackets::finish).unwrap_or_default(),
            probes: encode_probes(self.region_handle, self.time_dilation, &self.probes),
            terse: self.terse,
            materials: self.materials,
            animations: self.animations,
            kills: self.kills,
        }
    }

    #[cfg(test)]
    pub(crate) fn budget(&self) -> i32 {
        self.budget
    }
}

/// `ProcessEntityUpdates` writes one reliable unencoded High 30 body.
/// The count byte holds at most 255, and the finished datagram stays inside
/// `udp.datagram`. A longer collection is reported and the tail is left out.
pub fn object_animation_payload(part: uuid::Uuid, anims: &[(uuid::Uuid, i32)]) -> Vec<u8> {
    let prefix = 1 + 16 + 1;
    let room = MAX_DATAGRAM.saturating_sub(HEADER_SIZE + prefix);
    let cap = (room / 20).min(255).min(anims.len());
    if cap < anims.len() {
        let observed = HEADER_SIZE
            .saturating_add(prefix)
            .saturating_add(anims.len().saturating_mul(20));
        ferroan_diag::refuse(
            UDP_DATAGRAM,
            Kind::Hard,
            MAX_DATAGRAM as u64,
            observed as u64,
            "udp",
        );
    }
    let message = ObjectAnimation {
        sender: Sender { id: part },
        animation_list: anims
            .iter()
            .take(cap)
            .map(|(id, sequence)| AnimationList {
                anim_id: *id,
                anim_sequence_id: *sequence,
            })
            .collect(),
        omitted_trailing_blocks: 0,
    };
    let mut writer = Writer::new();
    ObjectAnimation::ID.encode(&mut writer.buf);
    message.encode_body(&mut writer);
    writer.buf
}

/// LLUDPZeroEncoder.Position excludes the open run until Finish. Payloads
/// here start just after the six uncoded header bytes.
#[derive(Clone, Default)]
struct CodedBody {
    bytes: Vec<u8>,
    zeros: u8,
}

impl CodedBody {
    fn append(&mut self, data: &[u8]) {
        for &byte in data {
            if byte == 0 {
                if self.zeros == 255 {
                    self.flush_zeros();
                }
                self.zeros += 1;
            } else {
                self.flush_zeros();
                self.bytes.push(byte);
            }
        }
    }

    fn flush_zeros(&mut self) {
        if self.zeros != 0 {
            self.bytes.extend_from_slice(&[0, self.zeros]);
            self.zeros = 0;
        }
    }
}

struct FullPackets {
    header: CodedBody,
    current: CodedBody,
    count: u8,
    packets: Vec<Vec<u8>>,
    /// C# `zc.Position` at which the block just written starts a new packet.
    limit: usize,
}

impl FullPackets {
    fn new(handle: u64, time_dilation: f32) -> Self {
        Self::assemble(ObjectUpdate::ID, handle, time_dilation, 900)
    }

    /// `CompressedObjectHeader` plus the `MAXPAYLOAD - 200` split.
    fn compressed(handle: u64, time_dilation: f32) -> Self {
        Self::assemble(ObjectUpdateCompressed::ID, handle, time_dilation, 1000)
    }

    fn assemble(
        id: ferroan_protocol::MsgId,
        handle: u64,
        time_dilation: f32,
        limit: usize,
    ) -> Self {
        let mut prefix = Vec::new();
        id.encode(&mut prefix);
        prefix.extend_from_slice(&handle.to_le_bytes());
        prefix
            .extend_from_slice(&ferroan_types::float_zero_one_to_u16(time_dilation).to_le_bytes());
        prefix.push(1); // nonzero placeholder closes the header's pending run
        let mut header = CodedBody::default();
        header.append(&prefix);
        Self {
            current: header.clone(),
            header,
            count: 0,
            packets: Vec::new(),
            limit,
        }
    }

    fn push(&mut self, block: &[u8]) {
        let last = self.current.bytes.len();
        let pending = self.current.zeros;
        self.current.append(block);
        if self.count != 0
            && (HEADER_SIZE + self.current.bytes.len() >= self.limit || self.count == u8::MAX)
        {
            self.current.bytes.truncate(last);
            self.current.zeros = pending;
            self.emit();
            self.current.append(block);
        }
        let size =
            HEADER_SIZE + self.current.bytes.len() + if self.current.zeros == 0 { 0 } else { 2 };
        if size > MAX_DATAGRAM {
            ferroan_diag::drop_bound(
                ferroan_diag::UDP_DATAGRAM,
                ferroan_diag::Kind::Hard,
                MAX_DATAGRAM as u64,
                size as u64,
                "udp",
            );
            self.current = self.header.clone();
            return;
        }
        self.count += 1;
    }

    fn emit(&mut self) {
        if self.count == 0 {
            return;
        }
        self.current.bytes[self.header.bytes.len() - 1] = self.count;
        self.current.flush_zeros();
        let complete = std::mem::replace(&mut self.current, self.header.clone());
        self.packets.push(complete.bytes);
        self.count = 0;
    }

    fn finish(mut self) -> Vec<Vec<u8>> {
        self.emit();
        self.packets
    }
}

/// `ProcessEntityPropertyRequests` object packets. `Position` excludes the open
/// zero run. A block that would land at or past `MAXPAYLOAD` starts the next
/// packet when an earlier block is already in this one. The count byte stays
/// nonzero, so overwriting the placeholder does not change the zero coding.
pub fn object_property_packets(blocks: &[Vec<u8>]) -> Vec<Vec<u8>> {
    if blocks.is_empty() {
        return Vec::new();
    }
    let mut packets = PropertyPackets::new();
    for block in blocks {
        packets.push(block);
    }
    packets.finish()
}

struct PropertyPackets {
    header: CodedBody,
    current: CodedBody,
    count: u8,
    packets: Vec<Vec<u8>>,
}

impl PropertyPackets {
    fn new() -> Self {
        let mut prefix = Vec::new();
        ObjectProperties::ID.encode(&mut prefix);
        prefix.push(1);
        let mut header = CodedBody::default();
        header.append(&prefix);
        Self {
            current: header.clone(),
            header,
            count: 0,
            packets: Vec::new(),
        }
    }

    fn push(&mut self, block: &[u8]) {
        let last = self.current.bytes.len();
        let pending = self.current.zeros;
        self.current.append(block);
        // C# `Position` is six plus this length. It splits at `Position >= MAXPAYLOAD`.
        if self.count != 0 && HEADER_SIZE + self.current.bytes.len() >= MAX_PAYLOAD {
            self.current.bytes.truncate(last);
            self.current.zeros = pending;
            self.emit();
            self.current.append(block);
        }
        let size =
            HEADER_SIZE + self.current.bytes.len() + if self.current.zeros == 0 { 0 } else { 2 };
        if size > MAX_DATAGRAM {
            ferroan_diag::drop_bound(
                ferroan_diag::UDP_DATAGRAM,
                ferroan_diag::Kind::Hard,
                MAX_DATAGRAM as u64,
                size as u64,
                "udp",
            );
            self.current = self.header.clone();
            return;
        }
        self.count += 1;
    }

    fn emit(&mut self) {
        if self.count == 0 {
            return;
        }
        self.current.bytes[self.header.bytes.len() - 1] = self.count;
        self.current.flush_zeros();
        let complete = std::mem::replace(&mut self.current, self.header.clone());
        self.packets.push(complete.bytes);
        self.count = 0;
    }

    fn finish(mut self) -> Vec<Vec<u8>> {
        self.emit();
        self.packets
    }
}

/// Pin9 `LLClientView.cs:5341` samples the dilation once per send pass and
/// writes it into the cached header at line 5535; a split copies that header
/// (line 5580), so every probe packet of the pass carries the same word.
fn encode_probes(handle: u64, time_dilation: f32, probes: &[ProbeRecord]) -> Vec<Vec<u8>> {
    let dilation = ferroan_types::float_zero_one_to_u16(time_dilation);
    probes
        .chunks(PROBES_PER_PACKET)
        .map(|chunk| {
            let mut message = ObjectUpdateCached::default();
            message.region_data.region_handle = handle;
            message.region_data.time_dilation = dilation;
            message.object_data = chunk
                .iter()
                .map(
                    |probe| ferroan_protocol::msgs::object_update_cached::ObjectData {
                        id: probe.id,
                        crc: probe.crc,
                        update_flags: probe.update_flags,
                    },
                )
                .collect();
            let mut writer = Writer::new();
            ObjectUpdateCached::ID.encode(&mut writer.buf);
            message.encode_body(&mut writer);
            writer.buf
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_protocol::parse_packet;

    #[test]
    fn position_899_keeps_a_block_and_900_splits_with_the_open_run() {
        for position in [899, 900] {
            let mut full = FullPackets::new(7, 1.0);
            let header = full.header.bytes.len();
            full.push(&[7, 0, 0, 0]);
            // The next nonzero closes the three pending zeros. Its final
            // two zeros stay pending when the split decision is made.
            let mut second = vec![8; position - HEADER_SIZE - header - 3];
            second.extend([0, 0]);
            full.push(&second);
            let packets = full.finish();
            if position == 899 {
                assert_eq!(packets.len(), 1);
                assert_eq!(packets[0][header - 1], 2);
                assert_eq!(&packets[0][header..header + 3], &[7, 0, 3]);
            } else {
                assert_eq!(packets.len(), 2);
                assert_eq!(&packets[0][header - 1..], &[1, 7, 0, 3]);
                assert_eq!(packets[1][header - 1], 1);
                assert_eq!(packets[1][header], 8);
            }
            assert!(packets.last().unwrap().ends_with(&[0, 2]));
        }
    }

    #[test]
    fn a_large_first_part_that_fits_is_sent_alone_without_an_empty_packet() {
        let mut full = FullPackets::new(7, 1.0);
        let at = full.header.bytes.len();
        let part = vec![1; 1000];
        full.push(&part);
        let packets = full.finish();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0][at - 1], 1);
        assert_eq!(&packets[0][at..], part);
    }

    /// The compressed split is position 1000. A first block that crosses it is
    /// one packet: `push` refuses to split while the count is still zero, and
    /// `emit` returns without a datagram when that count is zero.
    #[test]
    fn a_large_first_compressed_part_that_fits_is_sent_alone_without_an_empty_packet() {
        let mut full = FullPackets::compressed(7, 1.0);
        let at = full.header.bytes.len();
        let part = vec![1; 1000];
        full.push(&part);
        let packets = full.finish();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0][at - 1], 1);
        assert_eq!(&packets[0][at..], part);
    }

    #[test]
    fn a_block_larger_than_one_datagram_leaves_the_next_part_deliverable() {
        for prefix in [false, true] {
            let mut full = FullPackets::new(99, 1.0);
            let at = full.header.bytes.len();
            if prefix {
                full.push(&[1, 0]);
            }
            full.push(&vec![1; MAX_DATAGRAM]);
            full.push(&[9, 0]);
            let packets = full.finish();
            assert_eq!(packets.len(), 1 + usize::from(prefix));
            if prefix {
                assert_eq!(&packets[0][at - 1..], &[1, 1, 0, 1]);
            }
            assert_eq!(&packets.last().unwrap()[at - 1..], &[1, 9, 0, 1]);
        }
    }

    #[test]
    fn dequeue_charges_each_list_once_and_each_part_by_kind() {
        let mut batch = TaskBatch::new(7, 469, 6, 1.0);
        for code in [95, 111, 255, 9] {
            batch.push_full(
                &ObjectData {
                    p_code: code,
                    ..Default::default()
                },
                None,
            );
        }
        assert_eq!(batch.budget(), 469 - 18 - 3 * 70 - 150);
        batch.push_terse(&[0; AVATAR_TERSE_LEN]);
        assert_eq!(batch.budget(), 10);
        batch.push_terse(&[0; AVATAR_TERSE_LEN]);
        assert!(!batch.has_room());
        let mut flush = TaskBatch::new(7, 0, 1, 1.0);
        flush.push_terse(&[0; AVATAR_TERSE_LEN]);
        assert!(!flush.has_room());
    }

    #[test]
    fn one_known_animation_is_a_reliable_unencoded_object_animation() {
        use ferroan_protocol::{PacketFlags, parse_packet};

        let part = uuid::Uuid::from_u128(0x1111);
        let anim = uuid::Uuid::from_u128(0x2222);
        let body = object_animation_payload(part, &[(anim, 41)]);
        let mut wire = vec![PacketFlags::RELIABLE, 0, 0, 0, 1, 0];
        wire.extend_from_slice(&body);
        let packet = parse_packet(&wire).unwrap();
        assert!(packet.reliable());
        assert_eq!(packet.flags & PacketFlags::ZEROCODED, 0);
        assert_eq!(packet.id, ObjectAnimation::ID);
        let message = packet.decode::<ObjectAnimation>().unwrap();
        assert_eq!(message.sender.id, part);
        assert_eq!(message.animation_list.len(), 1);
        assert_eq!(message.animation_list[0].anim_id, anim);
        assert_eq!(message.animation_list[0].anim_sequence_id, 41);

        let empty = object_animation_payload(part, &[]);
        assert_eq!(empty.len(), 18);
        assert_eq!(empty[17], 0);
    }

    #[test]
    fn a_selected_empty_animation_collection_costs_24_bytes() {
        for (count, cost) in [(None, 0), (Some(0), 24), (Some(3), 84)] {
            let mut batch = TaskBatch::new(7, 500, 1, 1.0);
            batch.push_full(&ObjectData::default(), count);
            assert_eq!(batch.budget(), 500 - 18 - 150 - cost);
        }
    }

    #[test]
    fn a_compressed_part_charges_its_animations_before_the_next_part() {
        // Pin9: 18 for the first compressed packet, 120 for the part and
        // 24 + 20 for one animation. 182 exhausts a 169-byte budget.
        let mut batch = TaskBatch::new(7, 169, 4, 1.0);
        assert!(batch.has_room());
        batch.push_compressed(0x11, &[1], 9, Some(1));
        assert_eq!(batch.budget(), 169 - 18 - 120 - 44);
        assert!(!batch.has_room());
        for (count, cost) in [(None, 0), (Some(0), 24), (Some(3), 84)] {
            let mut batch = TaskBatch::new(7, 500, 1, 1.0);
            batch.push_compressed(0x11, &[1], 255, count);
            assert_eq!(batch.budget(), 500 - 18 - 64 - cost);
        }
    }

    #[test]
    fn eight_control_blocks_in_one_callback_reproduce_both_pin8_datagrams() {
        let capture = include_bytes!("../../../fixtures/prim-arrival/control.cap");
        let mut expected = Vec::new();
        let mut parts = Vec::new();
        let mut handle = None;
        for record in ferroan_capture::read_capture(capture.as_slice()).unwrap() {
            let packet = parse_packet(&record.bytes).unwrap();
            if record.kind != ferroan_capture::Kind::UdpOut || !matches!(packet.sequence, 32 | 33) {
                continue;
            }
            assert_eq!(record.bytes[0], 0xc0);
            let update = packet.decode::<ObjectUpdate>().unwrap();
            handle = Some(update.region_data.region_handle);
            assert_eq!(
                update.object_data.len(),
                if packet.sequence == 32 { 6 } else { 2 }
            );
            parts.extend(update.object_data);
            expected.push(record.bytes[HEADER_SIZE..].to_vec());
        }
        assert_eq!(parts.len(), 8);
        assert_eq!(
            expected
                .iter()
                .map(|body| HEADER_SIZE + body.len())
                .collect::<Vec<_>>(),
            [754, 733]
        );
        let mut batch = TaskBatch::new(handle.unwrap(), 0, 8, 1.0);
        for part in parts {
            batch.push_full(&part, None);
        }
        assert_eq!(batch.finish().full, expected);
    }

    #[test]
    fn a_large_texture_is_charged_by_its_coded_size_and_later_updates_survive() {
        let mut batch = TaskBatch::new(7, 0, 4, 1.0);
        // Pin8's room estimate for this single field already exceeds its buffer.
        let compressible = vec![0; 3000];
        assert!(compressible.len() + compressible.len() / 2 + 4 > MAX_DATAGRAM);
        for (id, texture_entry) in [
            (1, compressible.clone()),
            (2, vec![1; MAX_DATAGRAM]),
            (3, vec![7]),
        ] {
            batch.push_full(
                &ObjectData {
                    id,
                    texture_entry,
                    ..Default::default()
                },
                None,
            );
        }
        batch.push_terse(&[9; AVATAR_TERSE_LEN]);
        let TaskPackets { full, terse, .. } = batch.finish();
        let mut received = Vec::new();
        for body in full {
            let mut wire = vec![0xc0, 0, 0, 0, 1, 0];
            wire.extend(body);
            assert!(wire.len() <= MAX_DATAGRAM);
            let update = parse_packet(&wire)
                .unwrap()
                .decode::<ObjectUpdate>()
                .unwrap();
            received.extend(
                update
                    .object_data
                    .into_iter()
                    .map(|part| (part.id, part.texture_entry)),
            );
        }
        assert_eq!(received, [(1, compressible), (3, vec![7])]);
        assert_eq!(terse, vec![vec![9; AVATAR_TERSE_LEN]]);
    }

    #[test]
    fn both_pin8_circuits_full_prim_packets_keep_the_captured_coded_body() {
        for capture in [
            include_bytes!("../../../fixtures/prim-arrival/control.cap").as_slice(),
            include_bytes!("../../../fixtures/prim-arrival/limited.cap").as_slice(),
        ] {
            let mut compared = 0;
            for record in ferroan_capture::read_capture(capture).unwrap() {
                let packet = parse_packet(&record.bytes).unwrap();
                if packet.id != ObjectUpdate::ID {
                    continue;
                }
                let update = packet.decode::<ObjectUpdate>().unwrap();
                if update.object_data.iter().any(|part| part.p_code == 47) {
                    continue;
                }
                let mut batch = TaskBatch::new(update.region_data.region_handle, 0, 255, 1.0);
                for part in &update.object_data {
                    batch.push_full(part, None);
                }
                let TaskPackets { full, .. } = batch.finish();
                let end = record.bytes.len()
                    - if packet.acks.is_empty() {
                        0
                    } else {
                        1 + 4 * packet.acks.len()
                    };
                assert_eq!(full.len(), 1);
                assert_eq!(full[0], record.bytes[HEADER_SIZE..end]);
                compared += 1;
            }
            assert!(compared >= 2);
        }
    }

    #[test]
    fn a_material_body_does_not_spend_the_budget_or_the_slot() {
        let mut batch = TaskBatch::new(7, 100, 1, 1.0);
        batch.push_material(vec![31, 1]);
        assert_eq!(batch.budget(), 100);
        assert!(batch.has_room());
        batch.push_full(
            &ObjectData {
                id: 2,
                texture_entry: vec![1; MAX_DATAGRAM],
                ..Default::default()
            },
            None,
        );
        batch.push_material(b"kept".to_vec());
        let TaskPackets {
            full,
            terse,
            materials,
            ..
        } = batch.finish();
        assert!(full.is_empty());
        assert!(terse.is_empty());
        assert_eq!(materials, vec![vec![31, 1], b"kept".to_vec()]);
    }

    #[test]
    fn a_compressed_part_is_message_13_between_the_full_and_terse_budgets() {
        let mut batch = TaskBatch::new(u64::MAX, 500, 4, 1.0);
        batch.push_full(&ObjectData::default(), None);
        batch.push_compressed(0x11, &[7, 8, 9], 255, None);
        batch.push_compressed(0x12, &[4, 5], 9, None);
        assert_eq!(batch.budget(), 500 - 18 - 150 - 18 - 64 - 120);
        batch.push_terse(&[0; AVATAR_TERSE_LEN]);
        let TaskPackets {
            full,
            compressed,
            terse,
            ..
        } = batch.finish();
        assert_eq!(full.len(), 1);
        assert_eq!(compressed.len(), 1);
        assert_eq!(terse.len(), 1);
        let mut wire = vec![0xc0, 0, 0, 0, 1, 0];
        wire.extend(&compressed[0]);
        let packet = parse_packet(&wire).unwrap();
        assert_eq!(packet.id, ObjectUpdateCompressed::ID);
        assert_ne!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
        let update = packet.decode::<ObjectUpdateCompressed>().unwrap();
        assert_eq!(update.region_data.region_handle, u64::MAX);
        assert_eq!(update.region_data.time_dilation, u16::MAX);
        assert_eq!(
            update
                .object_data
                .iter()
                .map(|block| (block.update_flags, block.data.clone()))
                .collect::<Vec<_>>(),
            vec![(0x11, vec![7, 8, 9]), (0x12, vec![4, 5])]
        );
    }

    #[test]
    fn full_blocks_still_split_at_position_900() {
        let first = vec![1u8; 850];
        let across_900 = vec![1u8; 40];
        let mut full = FullPackets::new(u64::MAX, 1.0);
        full.push(&first);
        full.push(&across_900);
        let packets = full.finish();
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0].last().copied(), Some(1));
        assert!(packets[1].windows(40).any(|window| window == [1u8; 40]));
    }

    /// Pin9 `ProcessEntityUpdates` (`LLClientView.cs` 5467–5513) on stored
    /// boxes. Fourteen fit. The fifteenth crosses position 1000 while four
    /// zeros are still pending, so that run stays on the first packet and the
    /// fifteenth block is encoded again on the second.
    #[test]
    fn pin9_compressed_threshold_keeps_both_packets_and_the_pending_zeros() {
        let split = include_str!("../../../fixtures/compressed-split/split.txt");
        let blocks = length_prefixed(include_bytes!(
            "../../../fixtures/compressed-split/blocks.bin"
        ));
        let packet0 = include_bytes!("../../../fixtures/compressed-split/packet-0.bin");
        let packet1 = include_bytes!("../../../fixtures/compressed-split/packet-1.bin");
        let handle = split_u64(split, "region_handle");
        let dilation = split_u64(split, "time_dilation");
        let counts = split_pair(split, "packet_counts");
        let zeros = split_pair(split, "carried_zeros");
        assert_eq!(dilation, u64::from(u16::MAX));
        assert_eq!(blocks.len(), counts[0] + counts[1]);
        for block in &blocks {
            assert!(block.len() >= 26);
            let declared = u16::from_le_bytes([block[4], block[5]]) as usize;
            assert_eq!(declared, block.len() - 6);
        }
        assert_eq!(
            packet0[0],
            ferroan_protocol::PacketFlags::RELIABLE | ferroan_protocol::PacketFlags::ZEROCODED
        );
        assert_eq!(&packet0[1..HEADER_SIZE], &[0, 0, 0, 0, 0]);
        assert_eq!(packet0[HEADER_SIZE], 13);
        assert_eq!(packet1[0], packet0[0]);
        assert_eq!(&packet1[1..HEADER_SIZE], &[0, 0, 0, 0, 0]);
        let mut compressed = FullPackets::compressed(handle, 1.0);
        for block in &blocks {
            compressed.push(block);
        }
        let bodies = compressed.finish();
        assert_eq!(bodies.len(), 2);
        assert_eq!(bodies[0], &packet0[HEADER_SIZE..]);
        assert_eq!(bodies[1], &packet1[HEADER_SIZE..]);
        assert!(bodies[0].ends_with(&[0, u8::try_from(zeros[0]).unwrap()]));
        assert!(bodies[1].ends_with(&[0, u8::try_from(zeros[1]).unwrap()]));
        let first = decoded_blocks(&bodies[0]);
        let second = decoded_blocks(&bodies[1]);
        assert_eq!(first.len(), counts[0]);
        assert_eq!(second.len(), counts[1]);
        assert!(
            first
                .iter()
                .map(Vec::as_slice)
                .eq(blocks[..counts[0]].iter().copied())
        );
        assert!(
            second
                .iter()
                .map(Vec::as_slice)
                .eq(blocks[counts[0]..].iter().copied())
        );
        let threshold = &blocks[counts[0]];
        assert_eq!(&threshold[6..22], &second[0][6..22]);
        assert!(first.iter().all(|block| block[6..22] != threshold[6..22]));
    }

    #[test]
    fn property_packets_split_when_the_coded_position_reaches_maxpayload() {
        let block = vec![0x11; 400];
        let packets = object_property_packets(&[block.clone(), block.clone(), block]);
        assert_eq!(packets.len(), 2);
        assert_eq!(packets[0][2], 2);
        assert_eq!(packets[1][2], 1);
        assert_eq!(packets[0].len(), 3 + 800);
        assert_eq!(packets[1].len(), 3 + 400);

        // Position is 6 + bytes.len(). 1193 keeps (position 1199). 1194 splits.
        let first = vec![0x11];
        let keep = vec![0x11; 1189];
        let kept = object_property_packets(&[first.clone(), keep]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].len(), 1193);
        assert_eq!(kept[0][2], 2);

        let split = vec![0x11; 1190];
        let split_packets = object_property_packets(&[first, split]);
        assert_eq!(split_packets.len(), 2);
        assert_eq!(split_packets[0][2], 1);
        assert_eq!(split_packets[1][2], 1);

        assert!(object_property_packets(&[vec![0x11; 4100]]).is_empty());
    }

    #[test]
    fn a_kill_costs_thirty_bytes_and_no_slot() {
        let mut batch = TaskBatch::new(7, 40, 1, 1.0);
        batch.note_kill(9);
        assert_eq!(batch.budget(), 10);
        assert!(batch.has_room());
        batch.note_kill(10);
        assert!(!batch.has_room());
        assert_eq!(batch.finish().kills, vec![9, 10]);
    }

    fn length_prefixed(bytes: &[u8]) -> Vec<&[u8]> {
        let mut blocks = Vec::new();
        let mut pos = 0;
        while pos < bytes.len() {
            assert!(pos + 4 <= bytes.len());
            let len = u32::from_le_bytes(bytes[pos..pos + 4].try_into().unwrap()) as usize;
            pos += 4;
            assert!(len <= bytes.len() - pos);
            blocks.push(&bytes[pos..pos + len]);
            pos += len;
        }
        blocks
    }

    fn split_u64(text: &str, key: &str) -> u64 {
        split_fields(text, key)[0]
    }

    fn split_pair(text: &str, key: &str) -> [usize; 2] {
        let fields = split_fields(text, key);
        [fields[0] as usize, fields[1] as usize]
    }

    fn split_fields(text: &str, key: &str) -> Vec<u64> {
        let line = text
            .lines()
            .find(|line| line.starts_with(key))
            .unwrap_or_else(|| panic!("missing {key}"));
        line.split_whitespace()
            .skip(1)
            .map(|field| field.parse().unwrap_or_else(|_| panic!("bad {key}")))
            .collect()
    }

    fn decoded_blocks(body: &[u8]) -> Vec<Vec<u8>> {
        let decoded = zero_decode(body);
        assert_eq!(decoded[0], 13);
        let mut blocks = Vec::new();
        let mut pos = 12;
        while pos < decoded.len() {
            assert!(pos + 6 <= decoded.len());
            let declared = u16::from_le_bytes([decoded[pos + 4], decoded[pos + 5]]) as usize;
            let size = 6 + declared;
            assert!(size <= decoded.len() - pos);
            blocks.push(decoded[pos..pos + size].to_vec());
            pos += size;
        }
        blocks
    }

    fn zero_decode(coded: &[u8]) -> Vec<u8> {
        let mut decoded = Vec::new();
        let mut index = 0;
        while index < coded.len() {
            if coded[index] != 0 {
                decoded.push(coded[index]);
                index += 1;
                continue;
            }
            assert!(index + 1 < coded.len() && coded[index + 1] != 0);
            decoded.extend(std::iter::repeat_n(0, coded[index + 1] as usize));
            index += 2;
        }
        decoded
    }

    /// The 98th record stays in the first packet. A zero region handle stays
    /// eight zero bytes, so a zero-coded body would not decode as this message.
    #[test]
    fn probes_split_after_98_and_are_not_zero_coded() {
        let mut batch = TaskBatch::new(0, 5_000, 200, 1.0);
        batch.push_probe(0, 0, 0);
        assert_eq!(batch.budget(), 5_000 - 18 - 12);
        for index in 1..99 {
            batch.push_probe(index, index.wrapping_mul(3), 0x1002_093c);
        }
        assert_eq!(batch.budget(), 5_000 - 18 - 12 * 99);
        let TaskPackets { probes, .. } = batch.finish();
        assert_eq!(probes.len(), 2);
        let counts = probes
            .iter()
            .map(|body| {
                assert_eq!(&body[1..9], &[0; 8], "region handle was zero-coded");
                let mut wire = vec![0x40, 0, 0, 0, 1, 0];
                wire.extend(body);
                let packet = parse_packet(&wire).unwrap();
                assert_eq!(packet.flags & ferroan_protocol::PacketFlags::ZEROCODED, 0);
                assert_eq!(packet.id, ObjectUpdateCached::ID);
                let update = packet.decode::<ObjectUpdateCached>().unwrap();
                assert_eq!(update.region_data.time_dilation, u16::MAX);
                assert_eq!(update.region_data.region_handle, 0);
                update.object_data
            })
            .collect::<Vec<_>>();
        assert_eq!(counts[0].len(), 98);
        assert_eq!(counts[1].len(), 1);
        assert_eq!(counts[0][0].id, 0);
        assert_eq!(counts[0][0].crc, 0);
        assert_eq!(counts[0][97].id, 97);
        assert_eq!(counts[0][97].crc, 97 * 3);
        assert_eq!(counts[0][97].update_flags, 0x1002_093c);
        assert_eq!(counts[1][0].id, 98);
        let mut one = TaskBatch::new(7, 100, 2, 1.0);
        one.push_probe(4, 6509, 1);
        // One slot carries the whole datagram. A second record does not
        // spend another, and the 99th needs a new slot.
        let mut packed = TaskBatch::new(1, 10_000, 1, 1.0);
        let mut packed_count = 0u32;
        while packed.accepts(true) && packed_count < 200 {
            packed.push_probe(packed_count, 1, 1);
            packed_count += 1;
        }
        assert_eq!(packed_count, PROBES_PER_PACKET as u32);
        assert_eq!(packed.finish().probes.len(), 1);
        let TaskPackets { probes, .. } = one.finish();
        assert_eq!(probes.len(), 1);
        let empty = TaskBatch::new(7, 100, 2, 1.0);
        assert!(empty.finish().probes.is_empty());
    }

    /// One send pass samples the dilation once, and every packet of the
    /// pass carries the converted word: the full and compressed headers and
    /// each cached-probe packet, including the one a split opens (Pin9
    /// `LLClientView.cs:5341,5535,5580`). The 0.75 word comes from the Pin9
    /// fixture, not from our converter.
    #[test]
    fn every_packet_of_a_slow_pass_carries_the_sampled_dilation() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/note-dilation/wire.txt");
        let text = std::fs::read_to_string(path).unwrap();
        let lines = text.lines().collect::<Vec<_>>();
        let at = lines
            .iter()
            .position(|line| *line == "dilation 3F400000")
            .unwrap();
        let word = u16::from_str_radix(lines[at + 1].strip_prefix("wire ").unwrap(), 16).unwrap();
        assert_eq!(word, 0xBFFF);
        let mut batch = TaskBatch::new(
            0x0003_e800_0003_e800,
            100_000,
            200,
            f32::from_bits(0x3F40_0000),
        );
        batch.push_full(&ObjectData::default(), None);
        batch.push_compressed(0x11, &[7, 8, 9], 255, None);
        for index in 0..99 {
            batch.push_probe(index, 1, 1);
        }
        let TaskPackets {
            full,
            compressed,
            probes,
            ..
        } = batch.finish();
        assert_eq!((full.len(), compressed.len(), probes.len()), (1, 1, 2));
        let mut full_wire = vec![0xc0, 0, 0, 0, 1, 0];
        full_wire.extend(&full[0]);
        let update = parse_packet(&full_wire)
            .unwrap()
            .decode::<ObjectUpdate>()
            .unwrap();
        assert_eq!(update.region_data.time_dilation, word);
        let mut compressed_wire = vec![0xc0, 0, 0, 0, 1, 0];
        compressed_wire.extend(&compressed[0]);
        let update = parse_packet(&compressed_wire)
            .unwrap()
            .decode::<ObjectUpdateCompressed>()
            .unwrap();
        assert_eq!(update.region_data.time_dilation, word);
        for body in &probes {
            let mut wire = vec![0x40, 0, 0, 0, 1, 0];
            wire.extend(body);
            let update = parse_packet(&wire)
                .unwrap()
                .decode::<ObjectUpdateCached>()
                .unwrap();
            assert_eq!(update.region_data.time_dilation, word);
            assert_eq!(update.region_data.region_handle, 0x0003_e800_0003_e800);
        }
    }
}

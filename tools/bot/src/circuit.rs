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
//   OpenMetaverse/Simulator.cs (SendPacketFinal: a new sequence for every
//     packet that is not a resend, pending acks appended while they fit;
//     ResendUnacked: the same sequence again with MSG_RESENT; SendAcks;
//     the incoming ack and duplicate handling in PacketReceived; SendPing)
//   OpenMetaverse/Settings.cs (RESEND_TIMEOUT, MAX_PENDING_ACKS)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPClient.cs
//     (UpdateRoundTrip: five times the ping time; m_minRTO 250 ms)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs (the
//     4096-byte receive buffer; acks sent every 500 ms)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// This file is a clean rewrite for the MIT relicense (Q408) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! One reliable UDP circuit to a region.
//!
//! Every datagram that is not a resend takes the next sequence number,
//! including `PacketAck`. A reliable packet stays in the window until an ack
//! names it; a resend keeps its sequence and sets `RESENT`. Waiting acks
//! ride on the next outgoing datagram, and the rest leave in `PacketAck`
//! messages at least every 100 ms: Tranquillity's retransmission timeout
//! can fall to 250 ms. Received reliable packets are acked once they have
//! decoded, and a reliable sequence already processed is acked again but
//! not processed twice.

use std::collections::VecDeque;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use ferroan_diag::{self, BOT_DROPPED_NOTICES, BOT_PENDING_ACKS, Kind};
use ferroan_protocol::msgs::{PacketAck, packet_ack};
use ferroan_protocol::packet::{self, MAX_DATAGRAM, PacketFlags};
use ferroan_protocol::reliability::{RecentSequences, ReliableWindow, SequenceCounter};
use ferroan_protocol::{Msg, Writer};
use tokio::net::UdpSocket;

pub use ferroan_protocol::reliability::{MAX_UNACKED, Resend};

/// Ack ids waiting to be sent. The oldest is dropped past this.
const PENDING_ACK_LIMIT: usize = 4096;
/// Exhausted-send notices kept for [`Circuit::take_dropped`].
const DROPPED_NOTICE_LIMIT: usize = 4096;
/// Ids in one `PacketAck`: its block count is one byte.
const ACKS_PER_MESSAGE: usize = 255;
/// Waiting acks are flushed once the oldest has waited this long.
const ACK_DELAY: Duration = Duration::from_millis(100);
/// `Settings.MAX_PENDING_ACKS`: this many waiting acks are flushed at once.
const ACK_BATCH: usize = 10;
/// `Settings.RESEND_TIMEOUT`, the shortest resend wait.
const RESEND_FLOOR: Duration = Duration::from_millis(4000);
/// `LLUDPClient.UpdateRoundTrip` waits five round trips.
const RTT_FACTOR: u32 = 5;
const ROUTE: &str = "bot.circuit";

#[derive(Debug, thiserror::Error)]
pub enum CircuitError {
    #[error("reliable window is full ({0} unacked)")]
    TooManyUnacked(usize),
    #[error("packet is {got} bytes, over the {limit} byte datagram limit")]
    TooLarge { got: usize, limit: usize },
}

/// A reliable message as encoded once: number and body, before framing.
#[derive(Clone)]
struct Encoded {
    message: Vec<u8>,
    zerocoded: bool,
}

pub struct Circuit {
    sock: UdpSocket,
    pub addr: SocketAddr,
    sequence: SequenceCounter,
    window: ReliableWindow<Encoded>,
    recent: RecentSequences,
    /// Received reliable sequences not yet acked, oldest first.
    acks: VecDeque<u32>,
    /// When the oldest entry of `acks` was queued.
    acks_since: Option<Instant>,
    dropped: VecDeque<u32>,
    rtt: Option<Duration>,
    ping_id: u8,
    ping_sent: Option<(u8, Instant)>,
    /// The datagram most recently put together for sending.
    datagram: Vec<u8>,
}

impl Circuit {
    /// Bind `127.0.0.1` and send to `sim`. The harness regions listen there.
    pub async fn bind(sim: SocketAddr) -> Result<Self, std::io::Error> {
        let sock = UdpSocket::bind(("127.0.0.1", 0)).await?;
        Ok(Self::from_socket(sock, sim))
    }

    pub fn from_socket(sock: UdpSocket, sim: SocketAddr) -> Self {
        Self {
            sock,
            addr: sim,
            sequence: SequenceCounter::new(1),
            window: ReliableWindow::default(),
            recent: RecentSequences::default(),
            acks: VecDeque::new(),
            acks_since: None,
            dropped: VecDeque::new(),
            rtt: None,
            ping_id: 0,
            ping_sent: None,
            datagram: Vec::with_capacity(packet::MTU),
        }
    }

    pub fn local_addr(&self) -> Result<SocketAddr, std::io::Error> {
        self.sock.local_addr()
    }

    pub async fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, SocketAddr), std::io::Error> {
        self.sock.recv_from(buf).await
    }

    pub(crate) fn try_recv_from(
        &self,
        buf: &mut [u8],
    ) -> Result<(usize, SocketAddr), std::io::Error> {
        self.sock.try_recv_from(buf)
    }

    /// Datagram prepared by the most recent send, before another circuit operation.
    pub(crate) fn sent_datagram(&self) -> &[u8] {
        &self.datagram
    }

    /// Put the prepared datagram on the wire. A send that fails is treated
    /// as a lost datagram: reliable packets are resent from the window.
    async fn transmit(&mut self) -> bool {
        loop {
            if self.sock.writable().await.is_err() {
                return false;
            }
            match self.sock.try_send_to(&self.datagram, self.addr) {
                Ok(_) => return true,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => continue,
                Err(_) => return false,
            }
        }
    }

    pub async fn send<M: Msg>(&mut self, msg: &M, reliable: bool) -> Result<u32, CircuitError> {
        self.send_with(msg, reliable.then_some(Resend::DEFAULT))
            .await
    }

    pub async fn send_reliable<M: Msg>(
        &mut self,
        msg: &M,
        policy: Resend,
    ) -> Result<u32, CircuitError> {
        self.send_with(msg, Some(policy)).await
    }

    async fn send_with<M: Msg>(
        &mut self,
        msg: &M,
        reliable: Option<Resend>,
    ) -> Result<u32, CircuitError> {
        if reliable.is_some() && self.window.len() >= MAX_UNACKED {
            return Err(CircuitError::TooManyUnacked(self.window.len()));
        }
        let mut writer = Writer::new();
        M::ID.encode(&mut writer.buf);
        msg.encode_body(&mut writer);
        let encoded = Encoded {
            message: writer.buf,
            zerocoded: M::ZEROCODED,
        };
        let length = packet::raw_len(&encoded.message, encoded.zerocoded);
        if length > MAX_DATAGRAM {
            return Err(CircuitError::TooLarge {
                got: length,
                limit: MAX_DATAGRAM,
            });
        }
        let sequence = self.sequence.take();
        self.frame(&encoded, sequence, reliable.is_some(), false);
        if let Some(policy) = reliable {
            self.window
                .insert(sequence, encoded, Instant::now(), policy)
                .map_err(|full| CircuitError::TooManyUnacked(full.count))?;
        }
        self.transmit().await;
        Ok(sequence)
    }

    /// Frame `encoded` into the datagram buffer, appending waiting acks.
    fn frame(&mut self, encoded: &Encoded, sequence: u32, reliable: bool, resent: bool) {
        let waiting: Vec<u32> = self.acks.iter().copied().collect();
        let appended = packet::build_raw(
            &encoded.message,
            encoded.zerocoded,
            sequence,
            reliable,
            resent,
            &waiting,
            &mut self.datagram,
        );
        self.acks.drain(..appended);
        if self.acks.is_empty() {
            self.acks_since = None;
        }
    }

    pub fn is_unacked(&self, seq: u32) -> bool {
        self.window.contains(seq)
    }

    pub fn unacked_count(&self) -> usize {
        self.window.len()
    }

    /// Header bookkeeping for a datagram. `false` means a resend of a packet
    /// already processed: it is acked again and must not be processed.
    /// A new packet is acked only from [`Circuit::accept`], after it decoded.
    pub fn on_receive(&mut self, flags: u8, seq: u32, acks: &[u32]) -> bool {
        self.ack_received(acks.iter().copied());
        if flags & PacketFlags::RELIABLE != 0 && self.recent.contains(seq) {
            self.queue_ack(seq);
            return false;
        }
        true
    }

    /// The packet decoded. Ack it when it is reliable, and remember it so a
    /// later resend is not processed again.
    pub fn accept(&mut self, flags: u8, seq: u32) {
        if flags & PacketFlags::RELIABLE != 0 && self.recent.note(seq) {
            self.queue_ack(seq);
        }
    }

    fn queue_ack(&mut self, seq: u32) {
        if self.acks.len() >= PENDING_ACK_LIMIT {
            self.acks.pop_front();
            ferroan_diag::drop_bound(
                BOT_PENDING_ACKS,
                Kind::Hard,
                PENDING_ACK_LIMIT as u64,
                (PENDING_ACK_LIMIT + 1) as u64,
                ROUTE,
            );
        }
        self.acks.push_back(seq);
        self.acks_since.get_or_insert_with(Instant::now);
    }

    /// Drain retained exhaustion notifications, oldest first. At most 4096
    /// are retained; a consumer that falls behind loses the oldest notices.
    pub fn take_dropped(&mut self) -> Vec<u32> {
        self.dropped.drain(..).collect()
    }

    pub fn ack_received(&mut self, ids: impl IntoIterator<Item = u32>) {
        self.window.acknowledge(ids);
    }

    /// How long a reliable packet waits for its ack before a resend.
    fn resend_timeout(&self) -> Duration {
        let measured = self.rtt.map_or(Duration::ZERO, |rtt| rtt * RTT_FACTOR);
        measured.max(RESEND_FLOOR)
    }

    /// Resend timed-out reliable packets and flush acks that have waited.
    pub async fn tick(&mut self) {
        self.tick_at(Instant::now()).await;
    }

    async fn tick_at(&mut self, now: Instant) {
        let batch = self.window.poll(now, self.resend_timeout());
        for sequence in batch.dropped {
            self.note_dropped(sequence);
        }
        for (sequence, encoded) in batch.resend {
            self.frame(&encoded, sequence, true, true);
            self.transmit().await;
        }
        let waited = self
            .acks_since
            .is_some_and(|since| now.saturating_duration_since(since) >= ACK_DELAY);
        if waited || self.acks.len() >= ACK_BATCH {
            self.flush_acks().await;
        }
    }

    fn note_dropped(&mut self, sequence: u32) {
        if self.dropped.len() >= DROPPED_NOTICE_LIMIT {
            self.dropped.pop_front();
            ferroan_diag::drop_bound(
                BOT_DROPPED_NOTICES,
                Kind::Soft,
                DROPPED_NOTICE_LIMIT as u64,
                (DROPPED_NOTICE_LIMIT + 1) as u64,
                ROUTE,
            );
        }
        self.dropped.push_back(sequence);
    }

    /// Send every waiting ack in unreliable `PacketAck` messages.
    pub async fn flush_acks(&mut self) {
        while !self.acks.is_empty() {
            let count = self.acks.len().min(ACKS_PER_MESSAGE);
            let message = PacketAck {
                omitted_trailing_blocks: 0,
                packets: self
                    .acks
                    .drain(..count)
                    .map(|id| packet_ack::Packets { id })
                    .collect(),
            };
            let mut writer = Writer::new();
            PacketAck::ID.encode(&mut writer.buf);
            message.encode_body(&mut writer);
            let encoded = Encoded {
                message: writer.buf,
                zerocoded: PacketAck::ZEROCODED,
            };
            let sequence = self.sequence.take();
            self.frame(&encoded, sequence, false, false);
            self.transmit().await;
        }
        self.acks_since = None;
    }

    /// The next ping id and the oldest unacked sequence.
    pub fn next_ping(&mut self) -> (u8, u32) {
        let id = self.ping_id;
        self.ping_id = self.ping_id.wrapping_add(1);
        self.ping_sent = Some((id, Instant::now()));
        (id, self.window.oldest_or(0))
    }

    /// The round trip of the outstanding ping, when `id` answers it.
    pub fn on_ping_reply(&mut self, id: u8) -> Option<Duration> {
        let (sent_id, sent_at) = self.ping_sent?;
        if sent_id != id {
            return None;
        }
        self.ping_sent = None;
        let rtt = sent_at.elapsed();
        self.rtt = Some(rtt);
        Some(rtt)
    }
}

#[cfg(test)]
#[path = "circuit_tests.rs"]
mod tests;

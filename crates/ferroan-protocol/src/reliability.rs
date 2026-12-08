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
//   Source/OpenSim.Region.ClientStack.LindenUDP/UnackedPacketCollection.cs
//     (Add, Remove, GetExpiredPackets)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs
//     (ResendUnacked, SendPacketFinal sequence numbers)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// C# keeps a reliable packet until it is acknowledged or the client times
// out, with no retry count; `insert_until_ack` is that policy. The
// count-limited `Resend` policies are Ferroan's bot policy.
// This file is a clean rewrite for the MIT relicense (Q406) and contains no
// Aurora Viewer code.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared LLUDP reliability state. Callers retain their own ack scheduling,
//! packet framing, transport errors and decisions about retry exhaustion.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::{Duration, Instant};

use ferroan_diag::{self, Kind, UDP_RETRIES, UDP_UNACKED};

/// Reliable packets one circuit may have waiting for an ack.
pub const MAX_UNACKED: usize = 256;
/// Received sequence numbers remembered for duplicate detection.
pub const DEDUPE_WINDOW: usize = 2048;

const ROUTE: &str = "udp";

/// Sequence allocation for ordinary datagrams. Out-of-band server acknowledgments
/// can bypass this counter without consuming the next ordinary sequence.
pub struct SequenceCounter {
    next: u32,
}

impl Default for SequenceCounter {
    /// Starts at 1: C# increments `CurrentSequence` (0) before its first use.
    fn default() -> Self {
        Self::new(1)
    }
}

impl SequenceCounter {
    pub fn new(first: u32) -> Self {
        Self { next: first }
    }

    /// The next sequence number; the counter wraps.
    pub fn take(&mut self) -> u32 {
        let sequence = self.next;
        self.next = self.next.wrapping_add(1);
        sequence
    }

    /// The number [`SequenceCounter::take`] returns next.
    pub fn peek(&self) -> u32 {
        self.next
    }
}

/// The last [`DEDUPE_WINDOW`] sequence numbers received.
#[derive(Default)]
pub struct RecentSequences {
    order: VecDeque<u32>,
    seen: HashSet<u32>,
}

impl RecentSequences {
    pub fn contains(&self, sequence: u32) -> bool {
        self.seen.contains(&sequence)
    }

    /// Remember a decoded packet, returning false when it was already recorded.
    /// Callers decide whether the resend flag is required for duplicate rejection.
    pub fn note(&mut self, sequence: u32) -> bool {
        if !self.seen.insert(sequence) {
            return false;
        }
        self.order.push_back(sequence);
        if self.order.len() > DEDUPE_WINDOW
            && let Some(oldest) = self.order.pop_front()
        {
            self.seen.remove(&oldest);
        }
        true
    }
}

/// How long to wait for an ack and how often to resend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resend {
    /// Fixed timeout, or the caller's current RTT-derived timeout when None.
    pub timeout: Option<Duration>,
    pub max_retries: u8,
}

impl Resend {
    /// The bot's ordinary policy: the caller's timeout, four resends.
    pub const DEFAULT: Self = Self {
        timeout: None,
        max_retries: 4,
    };
    /// The bot's `UseCircuitCode` policy: five seconds between three resends.
    pub const LOGIN_USE_CIRCUIT_CODE: Self = Self {
        timeout: Some(Duration::from_secs(5)),
        max_retries: 3,
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("reliable window is full ({count} unacked)")]
pub struct WindowFull {
    pub count: usize,
}

struct Unacked<T> {
    payload: T,
    /// When it was last put on the wire.
    sent: Instant,
    /// Resends so far, saturating.
    retries: u8,
    timeout: Option<Duration>,
    /// `None` keeps the packet until it is acknowledged.
    retry_limit: Option<u8>,
}

impl<T> Unacked<T> {
    fn due_at(&self, fallback: Duration) -> Instant {
        self.sent + self.timeout.unwrap_or(fallback)
    }

    fn exhausted(&self) -> bool {
        self.retry_limit.is_some_and(|limit| self.retries >= limit)
    }
}

/// Reliable packets waiting for an ack, by sequence number.
pub struct ReliableWindow<T> {
    packets: HashMap<u32, Unacked<T>>,
}

impl<T> Default for ReliableWindow<T> {
    fn default() -> Self {
        Self {
            packets: HashMap::new(),
        }
    }
}

/// Due packets from [`ReliableWindow::poll`], with their payloads.
pub struct ResendBatch<T> {
    pub resend: Vec<(u32, T)>,
    /// Exhausted packets are removed before this batch is returned, freeing slots.
    pub dropped: Vec<u32>,
}

/// Due sequences from [`ReliableWindow::poll_uncommitted`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct DueBatch {
    pub due: Vec<u32>,
    /// Exhausted packets are removed before this batch is returned.
    pub dropped: Vec<u32>,
}

impl<T> ReliableWindow<T> {
    pub fn len(&self) -> usize {
        self.packets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.packets.is_empty()
    }

    pub fn contains(&self, sequence: u32) -> bool {
        self.packets.contains_key(&sequence)
    }

    /// Resends counted for `sequence` so far.
    pub fn retry_count(&self, sequence: u32) -> Option<u8> {
        self.packets.get(&sequence).map(|p| p.retries)
    }

    /// Track a packet just sent. A sequence already tracked is replaced and
    /// its retry count starts again. A new sequence is refused once
    /// [`MAX_UNACKED`] packets wait.
    pub fn insert(
        &mut self,
        sequence: u32,
        payload: T,
        now: Instant,
        policy: Resend,
    ) -> Result<(), WindowFull> {
        let count = self.packets.len();
        if count >= MAX_UNACKED && !self.packets.contains_key(&sequence) {
            ferroan_diag::observe(UDP_UNACKED, MAX_UNACKED as u64, count as u64, ROUTE);
            ferroan_diag::refuse(
                UDP_UNACKED,
                Kind::Soft,
                MAX_UNACKED as u64,
                count as u64,
                ROUTE,
            );
            return Err(WindowFull { count });
        }
        self.packets.insert(
            sequence,
            Unacked {
                payload,
                sent: now,
                retries: 0,
                timeout: policy.timeout,
                retry_limit: Some(policy.max_retries),
            },
        );
        ferroan_diag::observe(
            UDP_UNACKED,
            MAX_UNACKED as u64,
            self.packets.len() as u64,
            ROUTE,
        );
        Ok(())
    }

    /// Server policy: retain reliable packets until acknowledged or the owning
    /// circuit expires. The caller supplies its current ping-derived RTO to poll.
    /// Retry accounting saturates without changing that policy or the window bound.
    pub fn insert_until_ack(
        &mut self,
        sequence: u32,
        payload: T,
        now: Instant,
    ) -> Result<(), WindowFull> {
        self.insert(sequence, payload, now, Resend::DEFAULT)?;
        if let Some(packet) = self.packets.get_mut(&sequence) {
            packet.retry_limit = None;
        }
        Ok(())
    }

    /// Forget acknowledged packets. Unknown sequences are ignored.
    pub fn acknowledge(&mut self, sequences: impl IntoIterator<Item = u32>) {
        for sequence in sequences {
            self.packets.remove(&sequence);
        }
    }

    /// Count one resend that actually left the socket. A refused throttle does
    /// not call this, so the packet stays due and keeps its retry count.
    pub fn commit_resend(&mut self, sequence: u32, now: Instant) {
        if let Some(packet) = self.packets.get_mut(&sequence) {
            packet.retries = packet.retries.saturating_add(1);
            packet.sent = now;
        }
    }

    /// Remove the due packets that have used up their resends, and return
    /// the other due sequences in order.
    fn sweep(&mut self, now: Instant, fallback: Duration) -> DueBatch {
        let mut batch = DueBatch::default();
        for (&sequence, packet) in &self.packets {
            if now < packet.due_at(fallback) {
                continue;
            }
            if packet.exhausted() {
                batch.dropped.push(sequence);
            } else {
                batch.due.push(sequence);
            }
        }
        batch.due.sort_unstable();
        batch.dropped.sort_unstable();
        for sequence in &batch.dropped {
            if let Some(packet) = self.packets.remove(sequence) {
                let limit = packet.retry_limit.unwrap_or(u8::MAX);
                ferroan_diag::drop_bound(
                    UDP_RETRIES,
                    Kind::Soft,
                    u64::from(limit),
                    u64::from(packet.retries),
                    ROUTE,
                );
            }
        }
        batch
    }

    /// Sequences that are due, in sequence order, without consuming a retry
    /// and without cloning their payloads. Exhausted packets are still removed.
    /// The caller reads each with [`Self::payload`] and commits each resend it
    /// manages to put on the wire.
    pub fn poll_uncommitted(&mut self, now: Instant, fallback: Duration) -> DueBatch {
        self.sweep(now, fallback)
    }

    /// The payload waiting under `sequence`.
    pub fn payload(&self, sequence: u32) -> Option<&T> {
        self.packets.get(&sequence).map(|p| &p.payload)
    }

    /// The lowest waiting sequence, or `fallback` when none waits.
    pub fn oldest_or(&self, fallback: u32) -> u32 {
        self.packets.keys().copied().min().unwrap_or(fallback)
    }

    /// Time until the next packet is due: zero when one already is, and
    /// [`Duration::MAX`] when the window is empty.
    ///
    /// Includes the expiry of packets at their retry limit so they cannot remain
    /// permanently in a full window after the final resend.
    pub fn time_until_due(&self, now: Instant, fallback: Duration) -> Duration {
        self.packets
            .values()
            .map(|p| p.due_at(fallback).saturating_duration_since(now))
            .min()
            .unwrap_or(Duration::MAX)
    }
}

impl<T: Clone> ReliableWindow<T> {
    /// Update accounting before the caller attempts each send, matching the bot's
    /// bounded best-effort policy even if its UDP send fails.
    pub fn poll(&mut self, now: Instant, fallback: Duration) -> ResendBatch<T> {
        let DueBatch { due, dropped } = self.sweep(now, fallback);
        let mut resend = Vec::with_capacity(due.len());
        for sequence in due {
            if let Some(packet) = self.packets.get_mut(&sequence) {
                packet.retries = packet.retries.saturating_add(1);
                packet.sent = now;
                resend.push((sequence, packet.payload.clone()));
            }
        }
        ResendBatch { resend, dropped }
    }
}

#[cfg(test)]
#[path = "reliability_tests.rs"]
mod tests;

// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite PhloxExecutionScheduler.cs 1–29. The full Halcyon terms are also in
// licenses/Halcyon.txt.
//
// From HalcyonGrid/phlox (Source/Halcyon.Phlox/VM/RuntimeState.cs, commit e805a56).
// Licence: Apache License 2.0, see ThirdPartyLicenses/Phlox.txt and licenses/Phlox.txt.
// Modified 2026 by Legion Builds. This file was changed: it keeps the admission
// rules and adds a FIFO take and a retention cap. It is not the VM.
//
// Ported to Rust for Ferroan from
//   Source/InWorldz.Phlox/VM/RuntimeState.cs
//   Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! One script's event queue.
//!
//! Phlox drops an ordinary event once the queue holds
//! [`EVENT_QUEUE_DEPTH`] events, and drops another script's answer once it
//! holds [`OTHER_ANSWER_LIMIT`]. `on_rez`, `state_entry`, `state_exit` and
//! `timer` stay queued past the depth. The scheduler's pre-check is what
//! drops the other-script answer at half the depth; `QueueEvent` alone would
//! still take it until the depth. `pop` takes the oldest event, which is how
//! that queue runs. Pin9 `QueueEvent` (`RuntimeState.cs` 481) does not cap
//! those four kinds. This queue still accepts them past 64, and it refuses
//! every further post once [`EVENT_RETAIN`] events are waiting, so a producer
//! that never takes cannot grow the vector. `llMinEventDelay` is a later row.
//!
//! P4.6 (Q240) gives the queue its first production user: a held region
//! session's [`PostedQueue`] rides these admission rules for the events the
//! session delivers — a fired timer's `TIMER` and a listen event with its four
//! arguments — and [`EventQueue::remove_timer`] ports the pin's
//! `RemovePendingTimerEvent` (`RuntimeState.cs` 574-590 at Pin10
//! 7dbaf74dd6), the removal every `llSetTimerEvent` request and every timer
//! arm makes first.

use std::collections::VecDeque;

use ferroan_diag::{
    Kind, SCRIPT_EVENT_QUEUE, SCRIPT_EVENT_RETAIN, SCRIPT_OTHER_ANSWER, drop_bound,
};

/// Events one script will still queue. Phlox `MAX_EVENT_QUEUE_DEPTH`.
pub const EVENT_QUEUE_DEPTH: usize = 64;

/// Another script's answer is queued only while the depth is under this.
/// Phlox `OTHER_ANSWER_LIMIT`, half the depth.
pub const OTHER_ANSWER_LIMIT: usize = EVENT_QUEUE_DEPTH / 2;

/// Events the queue will hold, including the four kinds that pass the depth.
///
/// Pin9 has no such cap. This is the resource bound.
pub const EVENT_RETAIN: usize = 256;

/// One posted event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Posted {
    /// Anything that is not an overflow event or another script's answer.
    Ordinary,
    /// `on_rez`. Stays queued past the depth.
    OnRez,
    /// `state_entry`. Stays queued past the depth.
    StateEntry,
    /// `state_exit`. Stays queued past the depth.
    StateExit,
    /// `timer`. Stays queued past the depth.
    Timer,
    /// A dataserver answer that belongs to another script.
    OtherAnswer,
}

impl Posted {
    fn overflows(self) -> bool {
        matches!(
            self,
            Self::OnRez | Self::StateEntry | Self::StateExit | Self::Timer
        )
    }

    fn other_answer(self) -> bool {
        matches!(self, Self::OtherAnswer)
    }
}

/// The events still waiting for one script, in arrival order.
#[derive(Debug, Default)]
pub struct EventQueue {
    items: VecDeque<Posted>,
}

impl EventQueue {
    /// An empty queue.
    pub fn new() -> Self {
        Self {
            items: VecDeque::new(),
        }
    }

    /// How many events are waiting.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// No event is waiting.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Take the oldest event. The next ordinary post can use that room.
    pub fn pop(&mut self) -> Option<Posted> {
        self.items.pop_front()
    }

    /// Queue `event`. False when Phlox would drop it, or when the queue
    /// already holds [`EVENT_RETAIN`] events.
    pub fn push(&mut self, event: Posted) -> bool {
        let depth = u64::try_from(self.items.len()).unwrap_or(u64::MAX);
        let retain = u64::try_from(EVENT_RETAIN).unwrap_or(u64::MAX);
        if depth >= retain {
            drop_bound(
                SCRIPT_EVENT_RETAIN,
                Kind::Hard,
                retain,
                depth.saturating_add(1),
                "script event",
            );
            return false;
        }
        if event.other_answer() && depth >= u64::try_from(OTHER_ANSWER_LIMIT).unwrap_or(u64::MAX) {
            drop_bound(
                SCRIPT_OTHER_ANSWER,
                Kind::Hard,
                u64::try_from(OTHER_ANSWER_LIMIT).unwrap_or(u64::MAX),
                depth.saturating_add(1),
                "script event",
            );
            return false;
        }
        if depth >= u64::try_from(EVENT_QUEUE_DEPTH).unwrap_or(u64::MAX) && !event.overflows() {
            drop_bound(
                SCRIPT_EVENT_QUEUE,
                Kind::Hard,
                u64::try_from(EVENT_QUEUE_DEPTH).unwrap_or(u64::MAX),
                depth.saturating_add(1),
                "script event",
            );
            return false;
        }
        self.items.push_back(event);
        true
    }

    /// Remove the oldest queued `timer` event, if one waits. Pin9
    /// `RemovePendingTimerEvent` (`RuntimeState.cs` 574-590): the queue find
    /// removes the first event whose type is `TIMER`, and nothing is reported
    /// when no timer waits. `SetTimer` calls it on every request and
    /// `TrackTimer` calls it on every arm, so a fired timer that still waits
    /// in the queue is dropped when a later request re-arms or stops
    /// (`PhloxExecutionScheduler.cs` 1248, 3449). The return is the removed
    /// event's position from the front, for a queue that keeps a payload
    /// beside each kind.
    pub fn remove_timer(&mut self) -> Option<usize> {
        let at = self
            .items
            .iter()
            .position(|event| *event == Posted::Timer)?;
        self.items.remove(at);
        Some(at)
    }
}

/// The four arguments one posted listen event carries: the channel, the
/// speaker's name, the speaker's key and the message, as the region's chat
/// delivery posts them to every matching script (`PostListenEvent`'s four
/// arguments, the LSL `listen()` handler's parameters).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListenPost {
    /// The chat channel the line arrived on.
    pub channel: i32,
    /// The speaker's name, at most [`POST_NAME_BYTES`] bytes.
    pub name: Vec<u8>,
    /// The speaker's key, 16 bytes.
    pub key: [u8; 16],
    /// The message, at most [`POST_MESSAGE_BYTES`] bytes.
    pub message: Vec<u8>,
}

/// The cap on a posted listen event's name bytes. This is Ferroan's own bound
/// on outside input, not a port: the pin bounds nothing on the listen path.
/// `PhloxListenManager.DeliverChat` takes the speaker's name as a string
/// (`PhloxListenManager.cs` 485) and `PostListenEvent` puts it in the event as
/// `name ?? string.Empty` (751-769, the argument at 765), and that file carries
/// no byte cap of any kind. The number is the pin's chat name field, which is
/// the viewer's wire form of a name and not this event's argument:
/// `LLClientView.SendChatMessage` (`LLClientView.cs` 1115) writes it with
/// `osUTF8Getbytes` into a 255-byte destination (1125), and the call spends one
/// byte of that on the terminator (`Util.cs` 2993, in the overload declared at
/// 2991), so the field's own content is 254. Reusing 255 keeps one bound under
/// the one id that reports both this route and that field (`script.chat-name`,
/// the wire field at `crates/ferroan-scene/src/frame.rs` `OBJECT_SAY_NAME`,
/// whose own `name_field` already cuts to `max_with_nul - 1`); a name the pin's
/// listen path would pass whole is refused past 255 bytes here.
pub const POST_NAME_BYTES: usize = 255;

/// The cap on a posted listen event's message bytes. As with the name, this is
/// Ferroan's own bound and not the pin's: `PostListenEvent` passes the message
/// as `message ?? string.Empty` (`PhloxListenManager.cs` 767), and `CapChatBytes`
/// is an outbound cap — `llSay` cuts the script's own message with it
/// (`LSLSystemAPI.cs` 1541, the constant at 1563 and the cut at 1570) — not a
/// cap on what a script hears. 1,024 is that number reused as an outside-input
/// bound, the same value `script.chat-bytes` reports.
pub const POST_MESSAGE_BYTES: usize = 1024;

/// One event posted to a held session's queue: a fired timer's `TIMER`, or a
/// listen event with its four arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionPost {
    /// The `timer` a fired timer wake posts (`PhloxExecutionScheduler.cs`
    /// 1591-1596), with no arguments.
    Timer,
    /// A listen event, with the arguments its `listen()` handler reads.
    Listen(ListenPost),
}

impl SessionPost {
    /// The admission kind Phlox queues this event under: `timer` is an
    /// overflow kind, a listen event an ordinary one.
    fn posted(&self) -> Posted {
        match self {
            Self::Timer => Posted::Timer,
            Self::Listen(_) => Posted::Ordinary,
        }
    }
}

/// The front of a [`PostedQueue`], by reference: what one drive is handed to
/// deliver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostRef<'a> {
    /// A fired timer's `TIMER`, with no arguments.
    Timer,
    /// A listen event, with its four arguments.
    Listen(&'a ListenPost),
}

/// One held session's posted-event queue: the kinds ride [`EventQueue`], the
/// one owner of the pin's `RuntimeState.EventQueue` admission rules
/// ([`EVENT_QUEUE_DEPTH`], [`EVENT_RETAIN`], the `script.event-queue` and
/// `script.event-retain` readouts), and a listen event's arguments ride a
/// parallel deque kept in lockstep, so every operation moves both or neither:
/// a `Timer` kind's slot holds no payload and a `Listen` kind's holds its
/// arguments.
///
/// This is the queue a fired timer's `TIMER` waits in while its script sleeps
/// and a listen event waits in while its script is busy (P4.6). Delivery
/// takes the front, as that queue runs.
#[derive(Debug, Default)]
pub struct PostedQueue {
    kinds: EventQueue,
    payloads: VecDeque<Option<ListenPost>>,
}

impl PostedQueue {
    /// An empty queue.
    pub fn new() -> Self {
        Self {
            kinds: EventQueue::new(),
            payloads: VecDeque::new(),
        }
    }

    /// How many events are waiting.
    pub fn len(&self) -> usize {
        self.payloads.len()
    }

    /// No event is waiting.
    pub fn is_empty(&self) -> bool {
        self.payloads.is_empty()
    }

    /// The front event, without taking it.
    pub fn front(&self) -> Option<PostRef<'_>> {
        match self.payloads.front() {
            Some(None) => Some(PostRef::Timer),
            Some(Some(listen)) => Some(PostRef::Listen(listen)),
            None => None,
        }
    }

    /// Queue `event`. False when the admission rules drop it, which
    /// [`EventQueue::push`] reports through its own limit id.
    pub fn push(&mut self, event: SessionPost) -> bool {
        if !self.kinds.push(event.posted()) {
            return false;
        }
        let payload = match event {
            SessionPost::Timer => None,
            SessionPost::Listen(listen) => Some(listen),
        };
        self.payloads.push_back(payload);
        true
    }

    /// Take the oldest event, with its arguments. The kind and the payload
    /// move together, so one pop takes both.
    pub fn pop(&mut self) -> Option<SessionPost> {
        self.kinds.pop()?;
        match self.payloads.pop_front()? {
            None => Some(SessionPost::Timer),
            Some(listen) => Some(SessionPost::Listen(listen)),
        }
    }

    /// Remove the oldest queued timer event, if one waits (pin9
    /// `RemovePendingTimerEvent`). False when no timer waits.
    pub fn remove_timer(&mut self) -> bool {
        match self.kinds.remove_timer() {
            Some(at) => {
                self.payloads.remove(at);
                true
            }
            None => false,
        }
    }

    /// The waiting kinds' names, front first, for the recorded queue phrase:
    /// `TIMER` for a fired timer's event and `LISTEN` for a listen event, as
    /// the harness's `QueueText` spells the event types.
    pub fn kind_names(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.payloads.iter().map(|payload| match payload {
            None => "TIMER",
            Some(_) => "LISTEN",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lane::LaneArg;
    use crate::thread::{RegionNote, RegionSink, ScriptThread};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    #[test]
    fn the_queue_matches_the_pin_extract() {
        let text = include_str!("../../../fixtures/script-events/queue.txt");
        let digest = include_str!("../../../fixtures/script-events/queue.sha256");
        assert_eq!(sha256(text.as_bytes()), digest.trim());
        let parsed = parse(text);
        assert_eq!(parsed.depth, EVENT_QUEUE_DEPTH);
        assert_eq!(parsed.other, OTHER_ANSWER_LIMIT);
        assert_eq!(
            parsed.overflow,
            vec!["ON_REZ", "STATE_ENTRY", "STATE_EXIT", "TIMER"]
        );
        assert!(text.contains("EventQueue.Count < MAX_EVENT_QUEUE_SIZE || AllowOverflow"));
        assert!(text.contains("queueDepth >= MAX_EVENT_QUEUE_DEPTH && !OverflowsQueueLimit"));

        // Source-derived from those two pin conditions, not from a second model.
        let mut queue = EventQueue::new();
        for _ in 0..parsed.depth {
            assert!(queue.push(Posted::Ordinary));
        }
        assert!(!queue.push(Posted::Ordinary));
        for event in [
            Posted::OnRez,
            Posted::StateEntry,
            Posted::StateExit,
            Posted::Timer,
        ] {
            assert!(queue.push(event));
        }
        assert!(!queue.push(Posted::Ordinary));
        assert_eq!(queue.len(), parsed.depth + 4);

        let mut other = EventQueue::new();
        for _ in 0..parsed.other {
            assert!(other.push(Posted::OtherAnswer));
        }
        assert!(!other.push(Posted::OtherAnswer));
        assert_eq!(other.len(), parsed.other);
    }

    #[test]
    fn a_take_admits_the_next_ordinary_event() {
        let mut queue = EventQueue::new();
        for _ in 0..EVENT_QUEUE_DEPTH {
            assert!(queue.push(Posted::Ordinary));
        }
        assert!(!queue.push(Posted::Ordinary));
        assert_eq!(queue.pop(), Some(Posted::Ordinary));
        assert!(queue.push(Posted::Ordinary));
        assert_eq!(queue.len(), EVENT_QUEUE_DEPTH);
    }

    #[test]
    fn exceptional_posts_stop_at_the_retention_cap() {
        let mut queue = EventQueue::new();
        for _ in 0..EVENT_QUEUE_DEPTH {
            assert!(queue.push(Posted::Ordinary));
        }
        assert!(queue.push(Posted::Timer));
        while queue.len() < EVENT_RETAIN {
            assert!(queue.push(Posted::OnRez));
        }
        assert_eq!(queue.len(), EVENT_RETAIN);
        assert!(!queue.push(Posted::Timer));
        assert!(!queue.push(Posted::StateEntry));
        assert!(queue.pop().is_some());
        assert!(queue.push(Posted::Timer));
    }

    /// P4.2's flood against the Phlox recording (P4.19, `tools/script-oracle`).
    /// A real Phlox engine took 70 posts while its script slept in
    /// `state_entry`: touch_start mixed with timer and on_rez. Each post is
    /// replayed here in the same order; each must be kept or dropped as Phlox
    /// did, and the queue left behind must be the one Phlox left.
    #[test]
    fn the_flood_matches_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/flood.txt");
        // The digest is this set's own (`flood.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here.
        let digest = include_str!("../../../fixtures/script-oracle/flood.sha256");
        let script = include_str!("../../../fixtures/script-oracle/flood.lsl");
        assert_eq!(sha256(text.as_bytes()), digest.trim());
        let kind = |name: &str| match name {
            "TOUCH_START" => Posted::Ordinary,
            "TIMER" => Posted::Timer,
            "ON_REZ" => Posted::OnRez,
            other => panic!("the flood posts no {other}"),
        };
        let mut queue = EventQueue::new();
        let mut posts = Vec::new();
        let mut kept = Vec::new();
        let mut counts = (None, None, None);
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin" | "engine", _] => {}
                ["script", hash] => assert_eq!(*hash, sha256(script.as_bytes())),
                ["busy", state] => assert_eq!(*state, "Sleeping"),
                ["post", index, name, outcome] => {
                    let index: usize = index.parse().unwrap();
                    assert_eq!(index, posts.len() + 1);
                    let accepted = queue.push(kind(name));
                    assert_eq!(
                        accepted,
                        *outcome == "queued",
                        "post {index} {name}: Phlox {outcome}"
                    );
                    posts.push(kind(name));
                }
                ["posted", n] => counts.0 = Some(n.parse::<usize>().unwrap()),
                ["dropped", n] => counts.1 = Some(n.parse::<usize>().unwrap()),
                ["queued", n] => counts.2 = Some(n.parse::<usize>().unwrap()),
                ["queue", index, name] => {
                    let index: usize = index.parse().unwrap();
                    assert_eq!(posts[index - 1], kind(name));
                    kept.push(kind(name));
                }
                _ => panic!("unknown line in flood.txt: {line}"),
            }
        }
        assert_eq!(posts.len(), 70);
        assert_eq!(counts.0, Some(posts.len()));
        assert_eq!(counts.2, Some(kept.len()));
        assert_eq!(counts.1, Some(posts.len() - kept.len()));
        assert!(kept.len() > EVENT_QUEUE_DEPTH, "the flood passes the depth");
        let mut left = Vec::new();
        while let Some(event) = queue.pop() {
            left.push(event);
        }
        assert_eq!(left, kept);
    }

    /// Replays one section's queued posts into the Rust event queue. Every `queue`
    /// line is a post the recording says Phlox queued and the Rust queue must accept,
    /// in that order; the `queued` count must be the number of those posts; and the
    /// queue the Rust path is left with must hold the same posts. The recorded lines
    /// it matched go to `matched`.
    fn replay_queued_posts(section: &str, lines: &[String], matched: &mut Vec<String>) {
        let mut queue = EventQueue::new();
        let mut posts = 0;
        let mut recorded_count = None;
        for line in lines {
            if let Some(rest) = line.strip_prefix("queued ") {
                recorded_count = Some(rest.parse::<usize>().expect("a count"));
                matched.push(format!("{section}|{line}"));
            } else if let Some(rest) = line
                .strip_prefix("queue ")
                .filter(|rest| !rest.starts_with("after "))
            {
                let (number, kind) = rest.split_once(' ').expect("a number and a kind");
                assert_eq!(number.parse::<usize>().expect("a number"), posts + 1);
                assert_eq!(kind, "TOUCH_START");
                assert!(
                    queue.push(Posted::Ordinary),
                    "{section}: Phlox queued touch {}, the Rust queue refused it",
                    posts + 1
                );
                posts += 1;
                matched.push(format!("{section}|{line}"));
            }
        }
        assert_eq!(
            recorded_count,
            Some(posts),
            "{section}: the run counted {posts} queued posts, its line says {recorded_count:?}"
        );
        let mut left = Vec::new();
        while let Some(event) = queue.pop() {
            left.push(event);
        }
        assert_eq!(
            left,
            vec![Posted::Ordinary; posts],
            "{section}: the Rust queue left a different queue"
        );
    }

    /// P4.19g's reset and state change against the Phlox recording
    /// (`tools/script-oracle`, P4.19g). The four scripts the recording names are
    /// the four in `reset.lsl`, byte for byte. The Rust execution path makes one
    /// class of observation from this recording: `EventQueue`'s admission of the
    /// posts that queued behind a sleep. Those replay here and the answers are
    /// compared.
    ///
    /// Every other observation is a behavior the Rust scheduler does not have yet:
    /// the clear that drops the waiting touches and signals them completed,
    /// `state_exit` before `state_entry`, the says, the listens gone, the timer
    /// carried into the state that has `timer()` and dropped from the one that
    /// has none, the global that does not survive a reset, and the throttle's
    /// 5 s sleep. Those await P4.11/Q245, the row that implements the reset and
    /// the state change; this recording is that row's pass rule, and TASKS.md
    /// P4.19g ("Rust matches that file") and docs/plans/PHASE4-SCRIPTING.md
    /// P4.19g name the match it owes. Each such line is listed in `pending`
    /// below by its recorded line. The coverage checks fail when a recorded line
    /// is neither matched nor pending, or when a pending line is no longer
    /// recorded, so nothing is claimed as matched that the Rust path did not
    /// produce and nothing unclassified is left.
    #[test]
    fn the_reset_matches_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/reset.txt");
        // The digest is this set's own (`reset.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here.
        let digest = include_str!("../../../fixtures/script-oracle/reset.sha256");
        let lsl = include_str!("../../../fixtures/script-oracle/reset.lsl");
        assert_eq!(sha256(text.as_bytes()), digest.trim());

        // The recording: pin and engine lines, the four script hashes, then the
        // sections. Every line inside a section is kept, tagged with its section,
        // for the coverage check at the end.
        let mut engine = String::new();
        let mut scripts: Vec<(String, String)> = Vec::new();
        let mut sections: Vec<String> = Vec::new();
        let mut recorded: Vec<String> = Vec::new();
        let mut section = String::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("script ") {
                let (name, sha) = rest.split_once(' ').expect("script line has a hash");
                scripts.push((name.to_owned(), sha.to_owned()));
            } else if let Some(name) = line.strip_prefix("section ") {
                sections.push(name.to_owned());
                section = name.to_owned();
            } else if let Some(rest) = line.strip_prefix("engine ") {
                engine = rest.to_owned();
            } else if !section.is_empty() {
                recorded.push(format!("{section}|{line}"));
            }
        }
        assert_eq!(engine, "InWorldz.Phlox");
        assert_eq!(
            sections.iter().map(String::as_str).collect::<Vec<_>>(),
            ["state-change", "timer", "globals-reset", "reset-storm"]
        );

        // The four scripts behind the reset.lsl markers are the four the recording hashes.
        let mut parts: Vec<(String, String)> = Vec::new();
        let mut name = String::new();
        let mut body = String::new();
        for line in lsl.lines() {
            if let Some(rest) = line.strip_prefix("// == ") {
                if !name.is_empty() {
                    parts.push((std::mem::take(&mut name), std::mem::take(&mut body)));
                }
                name = rest
                    .strip_suffix(" ==")
                    .expect("a marker ends with the name")
                    .to_owned();
                continue;
            }
            if !name.is_empty() {
                body.push_str(line);
                body.push('\n');
            }
        }
        parts.push((name, body));
        assert_eq!(parts.len(), scripts.len());
        for ((lsl_name, lsl_body), (name, sha)) in parts.iter().zip(&scripts) {
            assert_eq!(lsl_name, name);
            assert_eq!(sha256(lsl_body.as_bytes()), *sha, "script {name}");
        }

        // What the Rust execution path produces: the admission of the posts that
        // queued behind a sleep. In the state change three touches queue behind the
        // 30 s sleep; in the reset two touches queue behind the 1 s sleep. The Rust
        // queue takes the same posts, in the same order, and is left with them.
        let mut matched: Vec<String> = Vec::new();
        let section_lines = |name: &str| -> Vec<String> {
            recorded
                .iter()
                .filter(|line| line.starts_with(&format!("{name}|")))
                .map(|line| line[name.len() + 1..].to_owned())
                .collect()
        };
        replay_queued_posts("state-change", &section_lines("state-change"), &mut matched);
        replay_queued_posts(
            "globals-reset",
            &section_lines("globals-reset"),
            &mut matched,
        );

        // What awaits P4.11/Q245, by its recorded line. The groups are the
        // behaviors the row names: the clear and the state order of the state
        // change, the timer across the two state changes, the global that does
        // not survive, and the storm's throttle. The recording carries the
        // values; the Rust scheduler does not have the behaviors yet, and this
        // row does not claim them. Each TIMER ran line is a handler the recorder
        // captured as it ran, between the two state changes.
        let pending: &[&str] = &[
            // state-change: the listens of the state that left are released, the
            // two waiting touches are dropped with the queue and the waking touch
            // runs, state_exit then state_entry, and the four says.
            "state-change|listens armed 1",
            "state-change|event STATE_ENTRY ran",
            "state-change|event TOUCH_START dropped",
            "state-change|event TOUCH_START dropped",
            "state-change|event TOUCH_START ran",
            "state-change|event STATE_EXIT ran",
            "state-change|event STATE_ENTRY ran",
            "state-change|said entry",
            "state-change|said touched",
            "state-change|said exit",
            "state-change|said quiet",
            "state-change|listens after 0",
            "state-change|queue after 0",
            // timer: armed, ticked, carried into the state that has timer() and
            // dropped from the one that has none.
            "timer|timers armed 1",
            "timer|ticks after arm 1",
            "timer|timers kept 1",
            "timer|ticks after keep 2",
            "timer|timers dropped 0",
            "timer|ticks after drop 2",
            "timer|event STATE_ENTRY ran",
            "timer|event TIMER ran",
            "timer|event LISTEN ran",
            "timer|event STATE_EXIT dropped",
            "timer|event STATE_ENTRY ran",
            "timer|event TIMER ran",
            "timer|event LISTEN ran",
            "timer|event STATE_EXIT dropped",
            "timer|event STATE_ENTRY ran",
            // globals-reset: the global set to 42 is back at 0, the two touches
            // waiting on the queue are cleared without running, and no reset was
            // throttled.
            "globals-reset|said entry g 0",
            "globals-reset|said set 42",
            "globals-reset|said busy",
            "globals-reset|cleared 2",
            "globals-reset|said entry g 0",
            "globals-reset|touched 0",
            "globals-reset|reset-sleeps 0",
            "globals-reset|event STATE_ENTRY ran",
            "globals-reset|event LISTEN ran",
            "globals-reset|event TOUCH_START dropped",
            "globals-reset|event TOUCH_START dropped",
            "globals-reset|event STATE_ENTRY ran",
            // reset-storm: the sixth reset in one frozen clock second sleeps 5 s,
            // once warned, and its fresh state_entry waits for the sleep.
            "reset-storm|reset-sleeps before 0",
            "reset-storm|resets 6",
            "reset-storm|throttled-at 6",
            "reset-storm|reset-sleeps 1",
            "reset-storm|runstate Sleeping",
            "reset-storm|wake 5000",
            "reset-storm|warned yes",
            "reset-storm|warned-count 1",
            "reset-storm|entries 6",
            "reset-storm|entries after wake 7",
        ];

        // Coverage: every recorded observation is matched by the Rust path or
        // pending Q245, once each, and nothing else is claimed.
        let mut want: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in pending {
            *want.entry(*line).or_default() += 1;
        }
        for line in &matched {
            *want.entry(line.as_str()).or_default() += 1;
        }
        let mut got: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in &recorded {
            *got.entry(line.as_str()).or_default() += 1;
        }
        assert_eq!(
            got, want,
            "a recorded observation is neither matched by the Rust path nor pending Q245, \
             or a pending line is no longer recorded"
        );
    }

    /// P4.21's service-call lane against the Phlox recording (`tools/script-oracle`,
    /// P4.19n). The scripts the recording names are the ones in `service.lsl`, byte
    /// for byte, and the recording's mode is the code default `auto`. The Rust lane
    /// runs each section here and its observations are compared against the recorded
    /// lines: the parked call and its lane state, the single delivery when the worker
    /// and the deadline both finish, the `FailureValue` when the deadline wins and the
    /// dropped late answer, and the async lane's cap of 6 in flight.
    ///
    /// One recorded line is **not** matched, and stays pending: `parked|call
    /// iwGetAgentData`. The pin's parked call is `iwGetAgentData`, which the engine
    /// cannot compile — `builtins.txt` does not declare it, so the compiler refuses the
    /// source (the S1.2 compiler patch that would declare it is future work). The
    /// stand-in is `llReadKeyValue`, which the pin defers on the same service lane
    /// (`SyscallShim.cs`) and which `builtins.txt` does declare; the stand-in scripts
    /// are the recorded ones with that one call swapped, and the async scripts run
    /// verbatim. The line records the pin's function name, which the stand-in does not
    /// reproduce, so it is classified pending with that reason rather than claimed.
    ///
    /// The coverage check fails when a recorded line is neither matched by the Rust
    /// path nor pending, or when a pending line is no longer recorded, so nothing
    /// unclassified is left and a changed recording cannot slip through unreviewed.
    #[test]
    fn the_service_call_lane_matches_the_phlox_recording() {
        let text = include_str!("../../../fixtures/script-oracle/service.txt");
        // The digest is this set's own (`service.sha256`, written by the oracle
        // beside the recording), so no other set's files are joined here; the
        // directory walk in tests/script_oracle_digests.rs covers the file's
        // existence and this assertion its content.
        let digest = include_str!("../../../fixtures/script-oracle/service.sha256");
        let lsl = include_str!("../../../fixtures/script-oracle/service.lsl");
        assert_eq!(sha256(text.as_bytes()), digest.trim());

        // The recording: pin, engine, mode, threads, timeout lines, the script hashes, then
        // the sections. Every line inside a section is kept, tagged with its section, for
        // the coverage check at the end.
        let mut engine = String::new();
        let mut mode = String::new();
        let mut threads = String::new();
        let mut timeout = String::new();
        let mut scripts: Vec<(String, String)> = Vec::new();
        let mut sections: Vec<String> = Vec::new();
        let mut recorded: Vec<String> = Vec::new();
        let mut section = String::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("script ") {
                let (name, sha) = rest.split_once(' ').expect("script line has a hash");
                scripts.push((name.to_owned(), sha.to_owned()));
            } else if let Some(name) = line.strip_prefix("section ") {
                sections.push(name.to_owned());
                section = name.to_owned();
            } else if let Some(rest) = line.strip_prefix("engine ") {
                engine = rest.to_owned();
            } else if let Some(rest) = line.strip_prefix("mode ") {
                mode = rest.to_owned();
            } else if let Some(rest) = line.strip_prefix("threads ") {
                threads = rest.to_owned();
            } else if let Some(rest) = line.strip_prefix("timeout ") {
                timeout = rest.to_owned();
            } else if !section.is_empty() {
                recorded.push(format!("{section}|{line}"));
            }
        }
        assert_eq!(engine, "InWorldz.Phlox");
        assert_eq!(mode, "auto", "the row's mode is the code default auto");
        // The lane's code defaults as the engine reported them at Pin10: PhloxExecutionScheduler's
        // ServiceCallThreads 4 and ServiceCallTimeoutMs 35000. A pin that moved either default
        // regenerates the recording with a different line, and this fails.
        assert_eq!(threads, "4", "the recording's ServiceCallThreads default");
        assert_eq!(
            timeout, "35000",
            "the recording's ServiceCallTimeoutMs default"
        );
        assert_eq!(
            sections.iter().map(String::as_str).collect::<Vec<_>>(),
            ["parked", "worker-first", "deadline-first", "async-cap"]
        );

        // The scripts behind the service.lsl markers are the ones the recording hashes.
        let mut parts: Vec<(String, String)> = Vec::new();
        let mut name = String::new();
        let mut body = String::new();
        for line in lsl.lines() {
            if let Some(rest) = line.strip_prefix("// == ") {
                if !name.is_empty() {
                    parts.push((std::mem::take(&mut name), std::mem::take(&mut body)));
                }
                name = rest
                    .strip_suffix(" ==")
                    .expect("a marker ends with the name")
                    .to_owned();
                continue;
            }
            if !name.is_empty() {
                body.push_str(line);
                body.push('\n');
            }
        }
        parts.push((name, body));
        assert_eq!(parts.len(), scripts.len());
        for ((lsl_name, lsl_body), (name, sha)) in parts.iter().zip(&scripts) {
            assert_eq!(lsl_name, name);
            assert_eq!(sha256(lsl_body.as_bytes()), *sha, "script {name}");
        }

        // The section lines, by section, for the replays to match against.
        let section_lines = |name: &str| -> Vec<String> {
            recorded
                .iter()
                .filter(|line| line.starts_with(&format!("{name}|")))
                .map(|line| line[name.len() + 1..].to_owned())
                .collect()
        };

        // What the Rust lane produces, by running each section and comparing the
        // observations against the recorded lines. The async scripts are the recorded
        // ones, byte for byte. The two sections whose recorded call the engine cannot
        // compile take the recorded body and substitute the stand-in's call —
        // `iwGetAgentData` for `llReadKeyValue`, the reason the one pending line stays
        // pending — so what they replay is tied to `service.lsl` the way the async
        // section's is, by the hash check above rather than by a literal written
        // beside it.
        let recorded_body = |name: &str| -> &str {
            parts
                .iter()
                .find(|(part, _)| part == name)
                .map(|(_, body)| body.as_str())
                .unwrap_or_else(|| panic!("the recording carries a {name} body"))
        };
        let mut matched: Vec<String> = Vec::new();
        replay_parked_and_delivery(
            &section_lines("parked"),
            &section_lines("worker-first"),
            recorded_body("parked"),
            &mut matched,
        );
        replay_deadline_first(
            &section_lines("deadline-first"),
            recorded_body("deadline-first"),
            &mut matched,
        );
        let async_scripts: Vec<&str> = parts
            .iter()
            .filter(|(name, _)| name.starts_with("async-"))
            .map(|(_, body)| body.as_str())
            .collect();
        assert_eq!(
            async_scripts.len(),
            8,
            "the recording's eight async scripts"
        );
        replay_async_cap(&section_lines("async-cap"), &async_scripts, &mut matched);

        // What stays pending Q273, by its recorded line: the pin's parked call names
        // `iwGetAgentData`, which the engine cannot compile, so the stand-in's call is
        // `llReadKeyValue` and this line is not reproduced. Every other line is matched.
        let pending: &[&str] = SERVICE_CALL_LANE_PENDING;

        // Coverage: every recorded observation is matched by the Rust lane or pending
        // Q273, once each, and nothing else is claimed.
        let mut want: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in pending {
            *want.entry(*line).or_default() += 1;
        }
        for line in &matched {
            *want.entry(line.as_str()).or_default() += 1;
        }
        let mut got: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in &recorded {
            *got.entry(line.as_str()).or_default() += 1;
        }
        assert_eq!(
            got, want,
            "a recorded observation is neither matched by the Rust lane nor pending Q273, \
             or a pending line is no longer recorded"
        );
        // The matched lines are exactly the recording's, once each: a replay that
        // matched a line twice or invented one fails here.
        assert_eq!(matched.len(), recorded.len() - pending.len());
    }

    /// The recorded line that stays pending Q273: the pin's parked call names
    /// `iwGetAgentData`, which the engine cannot compile (`builtins.txt` does not
    /// declare it, so the compiler refuses the source), so the stand-in's call is
    /// `llReadKeyValue`. The line records the pin's function name, which the
    /// stand-in does not reproduce, so it is classified pending with that reason
    /// rather than claimed. Every other recorded line is matched by the Rust lane.
    const SERVICE_CALL_LANE_PENDING: &[&str] = &["parked|call iwGetAgentData"];

    /// The gate the match test holds the service bodies at, as the oracle
    /// harness's `Gate` does: `run` counts the entries and blocks until
    /// `open`, so the saturated lane state is observed rather than raced.
    struct LaneGate {
        entered: std::sync::atomic::AtomicUsize,
        inside: std::sync::atomic::AtomicUsize,
        open: std::sync::atomic::AtomicBool,
    }

    impl LaneGate {
        fn new() -> Arc<Self> {
            Arc::new(Self {
                entered: std::sync::atomic::AtomicUsize::new(0),
                inside: std::sync::atomic::AtomicUsize::new(0),
                open: std::sync::atomic::AtomicBool::new(false),
            })
        }

        /// The body's gate: count the entry, block until opened, count the exit.
        fn run(&self) {
            use std::sync::atomic::Ordering;
            self.entered.fetch_add(1, Ordering::SeqCst);
            self.inside.fetch_add(1, Ordering::SeqCst);
            while !self.open.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(1));
            }
            self.inside.fetch_sub(1, Ordering::SeqCst);
        }

        fn enter_count(&self) -> usize {
            self.entered.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn inside_count(&self) -> usize {
            self.inside.load(std::sync::atomic::Ordering::SeqCst)
        }

        fn open(&self) {
            self.open.store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// Opens every gate it holds on drop. A replay declares its guard *after*
    /// the script thread, so on a failure that unwinds while a gate is still
    /// closed the guard drops first and opens the gates; the thread's stop then
    /// joins workers that are no longer blocked, and the test fails cleanly
    /// instead of hanging on a join. On the passing path the gates are already
    /// open when the replay stops the thread, so the guard's drop is a no-op.
    struct GateGuard(Vec<Arc<LaneGate>>);

    impl Drop for GateGuard {
        fn drop(&mut self) {
            for gate in &self.0 {
                gate.open();
            }
        }
    }

    /// One session's sink over a notes vector shared with the other sessions of
    /// one section: every say's text and every fault, so [`assert_no_faults`]
    /// observes both. A sink that recorded only the says would let a section
    /// whose session faulted pass that guard, which is what the async section's
    /// own sink did before it was folded into this one.
    fn note_sink(notes: Arc<Mutex<Vec<String>>>) -> RegionSink {
        Box::new(move |note| {
            let mut notes = notes.lock().expect("lane notes");
            match note {
                RegionNote::Says(says) => {
                    for say in says {
                        notes.push(String::from_utf8_lossy(&say.message).into_owned());
                    }
                }
                RegionNote::Fault(message) => notes.push(format!("FAULT:{message}")),
                // The ran trace is not this test's subject and the region's
                // own delivery ignores it (P4.6); a kill closes the session,
                // so it reports as the fault it is and `assert_no_faults`
                // catches it.
                RegionNote::Ran(_) => {}
                RegionNote::Killed { message } => notes.push(format!("FAULT:{message}")),
            }
        })
    }

    /// A sink and its own notes vector, for the match test.
    fn lane_note_sink() -> (RegionSink, Arc<Mutex<Vec<String>>>) {
        let notes = Arc::new(Mutex::new(Vec::new()));
        let sink = note_sink(Arc::clone(&notes));
        (sink, notes)
    }

    /// One region-start test asset id, apart from every test item id, as
    /// `thread.rs`'s test module builds it. The engine does not read it.
    fn asset(id: u128) -> uuid::Uuid {
        uuid::Uuid::from_u128(0x9000_0000_0000_0000_0000_0000_0000_0000 + id)
    }

    /// The routing a lane test hands the script thread: no stored choice, on
    /// a region with the shipped ini's layout (Phlox the default, both
    /// engines loaded, no saved state), as `thread.rs`'s test module builds
    /// it. The sources carry no `//YEngine:` header, so a compile failure
    /// stays an ordinary error.
    fn test_routing() -> crate::routing::StartRouting {
        crate::routing::StartRouting {
            object: uuid::Uuid::nil(),
            flags: 0,
            layout: crate::routing::EngineLayout::from_region("InWorldz.Phlox", true, true),
        }
    }

    /// Wait until `pred` holds, or fail after the note wait.
    fn lane_poll(what: &str, mut pred: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !pred() {
            assert!(Instant::now() < until, "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// The first space-separated token and the rest, for the recorded lines.
    fn split_key_value(line: &str) -> (&str, &str) {
        line.split_once(' ').unwrap_or((line, ""))
    }

    /// The held record of `item`, which the match test keeps it held.
    fn held_state(thread: &ScriptThread, item: uuid::Uuid) -> crate::executor::RegionStart {
        thread
            .region_state(item)
            .expect("the region state reads")
            .expect("the session is held")
    }

    /// The script's runstate as the recording names it: parked in a lane call is
    /// `Syscall`, otherwise `Waiting`.
    fn runstate(state: &crate::executor::RegionStart) -> &'static str {
        if state.lane_parked {
            "Syscall"
        } else {
            "Waiting"
        }
    }

    /// No session faulted: every note was a say.
    fn assert_no_faults(notes: &Mutex<Vec<String>>) {
        for note in notes.lock().expect("lane notes").iter() {
            assert!(!note.starts_with("FAULT:"), "the session faulted: {note}");
        }
    }

    /// A faulted session reaches that guard through the real path: the lane
    /// faults the session, [`note_sink`] records it and [`assert_no_faults`]
    /// fails on it. Every section of the match test ends with that guard, and a
    /// sink recording only the says — what the async section's own sink did
    /// before it was folded into [`note_sink`] — would let a section pass it
    /// with a session faulted, so the guard is only as good as this pairing.
    #[test]
    fn a_faulting_session_reaches_the_match_guard() {
        use crate::executor::CHANGED_REGION_START;
        use crate::lane::{LaneAnswer, LaneFault, LaneKind, LaneRegistration};
        let mut thread = ScriptThread::start().expect("the script thread starts");
        thread
            .lane_register(
                "llRequestUsername",
                LaneRegistration {
                    kind: LaneKind::Async,
                    failure: LaneAnswer::Void,
                    body: Arc::new(|_args| {
                        Err(LaneFault {
                            message: "the body is broken".to_owned(),
                        })
                    }),
                },
            )
            .expect("the body registers");
        let (sink, notes) = lane_note_sink();
        thread
            .region_start(
                uuid::Uuid::from_u128(500),
                asset(500),
                b"default {\
                   state_entry() {\
                       llRequestUsername(\"5a5a5a5a-0000-4000-8000-00000000a270\");\
                   }\
               }",
                CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .expect("the start opens");
        lane_poll("the fault to reach the sink", || {
            notes
                .lock()
                .expect("lane notes")
                .iter()
                .any(|note| note.starts_with("FAULT:"))
        });
        let guarded = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_no_faults(&notes);
        }))
        .is_err();
        assert!(
            guarded,
            "the match guard must fail on a faulted session, not pass it"
        );
        thread.stop().expect("the thread stops");
    }

    /// The body's first argument as its text: the agent key the call carries.
    fn arg_text(args: &[LaneArg]) -> Vec<u8> {
        args.first()
            .map(|arg| match arg {
                LaneArg::String(bytes) | LaneArg::Key(bytes) => bytes.clone(),
                LaneArg::Int(value) => value.to_le_bytes().to_vec(),
            })
            .unwrap_or_default()
    }

    /// The async lane's name for an agent key, as the recording's `ds i Lane Useri`
    /// lines name them. The eight keys are the last four bytes of `service.lsl`.
    fn async_name(key: &[u8]) -> Option<&'static str> {
        let suffix = key.len().checked_sub(4)?;
        Some(match &key[suffix..] {
            b"c270" => "Lane User0",
            b"d270" => "Lane User1",
            b"e270" => "Lane User2",
            b"f270" => "Lane User3",
            b"a271" => "Lane User4",
            b"b271" => "Lane User5",
            b"c271" => "Lane User6",
            b"d271" => "Lane User7",
            _ => return None,
        })
    }

    /// The stand-in for a recorded body. The recording's parked call is
    /// `iwGetAgentData`, which the engine cannot compile — `builtins.txt` does not
    /// declare it — so the replayed script calls `llReadKeyValue`, which the pin
    /// defers on the same service lane and `builtins.txt` does declare, and which
    /// is why the one pending line stays pending. The stand-in takes the key alone
    /// where the recording's call takes a key and a data name, so the substitution
    /// drops the second argument.
    ///
    /// Derived from the recorded body rather than written out beside it, so the two
    /// cannot drift apart: the body comes from `service.lsl` under the hash check
    /// the recording carries, and a recording that no longer makes the call leaves
    /// the substitution nothing to do and the assertion below fails.
    fn stand_in(recorded: &str) -> String {
        const CALL: &str = "iwGetAgentData(";
        const STAND_IN: &str = "llReadKeyValue(";
        let mut out = String::with_capacity(recorded.len());
        let mut rest = recorded;
        let mut swapped = 0usize;
        while let Some(at) = rest.find(CALL) {
            out.push_str(&rest[..at]);
            out.push_str(STAND_IN);
            let args = &rest[at + CALL.len()..];
            match args.find(')') {
                Some(close) => {
                    // The key is the first argument; the stand-in takes none after
                    // it, so everything from the comma on is dropped.
                    let head = &args[..close];
                    let key = head.split_once(',').map_or(head, |(key, _)| key);
                    out.push_str(key);
                    out.push(')');
                    rest = &args[close + 1..];
                    swapped += 1;
                }
                // An unterminated call: carry the rest through unchanged and let
                // the assertions below fail on it.
                None => {
                    out.push_str(args);
                    rest = "";
                }
            }
        }
        out.push_str(rest);
        assert!(
            swapped > 0,
            "the recorded body carries no iwGetAgentData call to stand in for"
        );
        assert!(
            !out.contains("iwGetAgentData"),
            "the stand-in still names the call the engine cannot compile"
        );
        out
    }

    /// The parked and worker-first sections on one script thread: the call is held
    /// at the gate, the script parks in `Syscall`, the gate opens before the
    /// deadline and the worker answers once, then the clock moves past the
    /// deadline and the sweep finds the call finished and delivers nothing again.
    fn replay_parked_and_delivery(
        parked_lines: &[String],
        worker_lines: &[String],
        recorded: &str,
        matched: &mut Vec<String>,
    ) {
        use crate::executor::CHANGED_REGION_START;
        use crate::lane::{LaneAnswer, LaneClock, LaneKind, LaneOutcome, LaneRegistration};
        use std::sync::atomic::{AtomicU64, Ordering};

        let cell = Arc::new(AtomicU64::new(0));
        let mut thread = ScriptThread::start_with_lane_clock(LaneClock::Injected {
            cell: Arc::clone(&cell),
        })
        .expect("the script thread starts");
        let gate = LaneGate::new();
        let _gate_guard = GateGuard(vec![Arc::clone(&gate)]);
        let body_gate = Arc::clone(&gate);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |_args| {
                        body_gate.run();
                        Ok(LaneOutcome {
                            value: LaneAnswer::String(b"First User".to_vec()),
                            delay_ms: 0,
                            event: None,
                        })
                    }),
                },
            )
            .expect("the body registers");
        let (sink, notes) = lane_note_sink();
        let item = uuid::Uuid::from_u128(300);
        let script = stand_in(recorded);
        let start = thread
            .region_start(
                item,
                asset(item.as_u128()),
                script.as_bytes(),
                CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .expect("the parked start opens");
        assert!(start.lane_parked, "the parked call did not park the script");
        lane_poll("the parked call to reach the gate", || {
            gate.enter_count() > 0
        });

        // The parked section: the script is parked in Syscall, the lane holds one
        // call with its deadline still ahead, one service thread runs it, and the
        // gate holds it. The pin's call line names iwGetAgentData and stays pending.
        for line in parked_lines {
            let (key, value) = split_key_value(line);
            match key {
                "call" => {}
                "runstate" => {
                    assert_eq!(
                        value,
                        runstate(&held_state(&thread, item)),
                        "parked runstate"
                    );
                    matched.push(format!("parked|{line}"));
                }
                "outstanding" => {
                    let stats = thread.lane_stats().expect("the stats read");
                    assert_eq!(value, stats.outstanding.to_string(), "parked outstanding");
                    matched.push(format!("parked|{line}"));
                }
                "deadline-delta" => {
                    let stats = thread.lane_stats().expect("the stats read");
                    let delta = stats.earliest_deadline_delta.unwrap_or(u64::MAX);
                    assert_eq!(value, delta.to_string(), "parked deadline-delta");
                    matched.push(format!("parked|{line}"));
                }
                "service-threads" => {
                    let stats = thread.lane_stats().expect("the stats read");
                    assert_eq!(
                        value,
                        stats.service_threads.to_string(),
                        "parked service-threads"
                    );
                    matched.push(format!("parked|{line}"));
                }
                "entered" => {
                    assert_eq!(value, gate.enter_count().to_string(), "parked entered");
                    matched.push(format!("parked|{line}"));
                }
                "said" => {
                    let text = line.strip_prefix("said ").expect("a said line").to_owned();
                    lane_poll(&format!("parked said {text}"), || {
                        notes.lock().expect("lane notes").contains(&text)
                    });
                    matched.push(format!("parked|{line}"));
                }
                other => panic!("unhandled parked line: {other}"),
            }
        }

        // The gate opens before the deadline: the worker answers once and the
        // script resumes with the name the real service gave.
        gate.open();
        lane_poll("the worker-first delivery", || {
            let notes = notes.lock().expect("lane notes");
            notes.iter().any(|s| s == "got [First User]") && notes.iter().any(|s| s == "done")
        });

        // The clock moves past the call's deadline. The sweep finds the call
        // finished and drops it without delivering again; the return queue is read
        // around the sweep, before any drain can take a posted return away.
        let before = thread.lane_stats().expect("the stats read").sweep_posts;
        cell.store(35_000, Ordering::SeqCst);
        let after = thread.lane_step().expect("the lane steps");
        let posted = after.sweep_posts - before;

        for line in worker_lines {
            let (key, value) = split_key_value(line);
            let observed = value.rsplit(' ').next().unwrap_or(value);
            match key {
                "said" => {
                    let text = line.strip_prefix("said ").expect("a said line");
                    let notes = notes.lock().expect("lane notes");
                    assert!(notes.iter().any(|s| s == text), "worker-first said {text}");
                    drop(notes);
                    matched.push(format!("worker-first|{line}"));
                }
                "deliveries" => {
                    let notes = notes.lock().expect("lane notes");
                    let count = notes.iter().filter(|s| *s == "got [First User]").count();
                    drop(notes);
                    assert_eq!(observed, count.to_string(), "worker-first {line}");
                    matched.push(format!("worker-first|{line}"));
                }
                "runstate" => {
                    assert_eq!(value, "Waiting", "the recorded runstate is Waiting");
                    assert!(
                        !held_state(&thread, item).lane_parked,
                        "the script is still parked"
                    );
                    matched.push(format!("worker-first|{line}"));
                }
                "sweep" => {
                    assert_eq!(observed, posted.to_string(), "worker-first {line}");
                    matched.push(format!("worker-first|{line}"));
                }
                "outstanding" => {
                    assert_eq!(
                        observed,
                        after.outstanding.to_string(),
                        "worker-first {line}"
                    );
                    matched.push(format!("worker-first|{line}"));
                }
                other => panic!("unhandled worker-first line: {other}"),
            }
        }
        assert_no_faults(&notes);
        thread.stop().expect("the thread stops");
    }

    /// The deadline-first section: the first call is held past its deadline, the
    /// sweep answers the script with the failure value (`""`) and it parks in its
    /// second call; the first answer then arrives while the script waits on the
    /// second, its sequence number no longer matches, and the lane drops it.
    fn replay_deadline_first(lines: &[String], recorded: &str, matched: &mut Vec<String>) {
        use crate::executor::CHANGED_REGION_START;
        use crate::lane::{
            LaneAnswer, LaneClock, LaneFault, LaneKind, LaneOutcome, LaneRegistration,
        };
        use std::sync::atomic::{AtomicU64, Ordering};

        let cell = Arc::new(AtomicU64::new(0));
        let mut thread = ScriptThread::start_with_lane_clock(LaneClock::Injected {
            cell: Arc::clone(&cell),
        })
        .expect("the script thread starts");
        let first_gate = LaneGate::new();
        let second_gate = LaneGate::new();
        let _gate_guard = GateGuard(vec![Arc::clone(&first_gate), Arc::clone(&second_gate)]);
        let body_first = Arc::clone(&first_gate);
        let body_second = Arc::clone(&second_gate);
        thread
            .lane_register(
                "llReadKeyValue",
                LaneRegistration {
                    kind: LaneKind::Service,
                    failure: LaneAnswer::String(Vec::new()),
                    body: Arc::new(move |args| {
                        let key = arg_text(args);
                        if key.ends_with(b"a270") {
                            body_first.run();
                            Ok(LaneOutcome {
                                value: LaneAnswer::String(b"First User".to_vec()),
                                delay_ms: 0,
                                event: None,
                            })
                        } else if key.ends_with(b"b270") {
                            body_second.run();
                            Ok(LaneOutcome {
                                value: LaneAnswer::String(b"Second User".to_vec()),
                                delay_ms: 0,
                                event: None,
                            })
                        } else {
                            Err(LaneFault {
                                message: "unexpected agent key".to_owned(),
                            })
                        }
                    }),
                },
            )
            .expect("the body registers");
        let (sink, notes) = lane_note_sink();
        let item = uuid::Uuid::from_u128(301);
        let script = stand_in(recorded);
        thread
            .region_start(
                item,
                asset(item.as_u128()),
                script.as_bytes(),
                CHANGED_REGION_START,
                true,
                sink,
                test_routing(),
            )
            .expect("the deadline-first start opens");
        lane_poll("the first call to reach the gate", || {
            first_gate.enter_count() > 0
        });

        // The deadline passes while the gate holds the call: the sweep answers the
        // script with the failure value ("") and it parks in its second call. The
        // posted-return count is read around the sweep, as the recording reads the
        // pin's return queue around its: the deadline pass posts the call's
        // failure value once, and the count is what shows the worker-first
        // section's zero is measured against a counter this run has proved live.
        let before_sweep = thread.lane_stats().expect("the stats read").sweep_posts;
        cell.store(35_000, Ordering::SeqCst);
        let after_sweep = thread.lane_step().expect("the lane steps");
        let sweep_posted = after_sweep.sweep_posts - before_sweep;
        lane_poll("T1 [] and the second call", || {
            let notes = notes.lock().expect("lane notes");
            notes.iter().any(|s| s == "T1 []") && second_gate.enter_count() > 0
        });
        assert!(
            held_state(&thread, item).lane_parked,
            "the script is not parked in its second call"
        );
        assert_eq!(
            first_gate.inside_count(),
            1,
            "the first call left the gate before the run opened it"
        );

        // The late answer now arrives while the script waits on its second call.
        // Its sequence number no longer matches and the lane drops it, so the
        // second call still gets its own name and the late answer never lands.
        first_gate.open();
        lane_poll("the late answer to be handled", || {
            thread
                .lane_stats()
                .expect("the stats read")
                .late_answer_dropped
                > 0
        });
        let runstate_when_late = runstate(&held_state(&thread, item)).to_owned();
        let transcript_late: Vec<String> = notes.lock().expect("lane notes").clone();

        // The second call's own name.
        second_gate.open();
        lane_poll("the second call to deliver", || {
            notes
                .lock()
                .expect("lane notes")
                .iter()
                .any(|s| s == "done")
        });
        let transcript: Vec<String> = notes.lock().expect("lane notes").clone();
        let late_dropped = thread
            .lane_stats()
            .expect("the stats read")
            .late_answer_dropped;
        let answers = transcript.iter().filter(|s| s.starts_with('T')).count();

        for line in lines {
            match line.as_str() {
                line if line == "said T1 []" => {
                    assert!(
                        transcript_late.contains(&"T1 []".to_owned())
                            && transcript.contains(&"T1 []".to_owned()),
                        "deadline-first said T1 []"
                    );
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "said T2 [Second User]" => {
                    assert!(
                        transcript.contains(&"T2 [Second User]".to_owned()),
                        "deadline-first said T2"
                    );
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "said done" => {
                    assert!(
                        transcript.contains(&"done".to_owned()),
                        "deadline-first said done"
                    );
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "late-handled yes" => {
                    assert_eq!(late_dropped, 1, "the late answer was not dropped once");
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "runstate when late Syscall" => {
                    assert_eq!(runstate_when_late, "Syscall", "the runstate when late");
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line == "answers 2" => {
                    assert_eq!(answers, 2, "the answer count");
                    matched.push(format!("deadline-first|{line}"));
                }
                line if line.starts_with("sweep returns ") => {
                    let observed = line
                        .strip_prefix("sweep returns ")
                        .expect("the recorded count");
                    assert_eq!(observed, sweep_posted.to_string(), "deadline-first {line}");
                    matched.push(format!("deadline-first|{line}"));
                }
                other => panic!("unhandled deadline-first line: {other}"),
            }
        }
        // The late answer did not land: the transcript was one line when it was
        // handled, and exactly the three says at the end.
        assert_eq!(
            transcript_late,
            vec!["T1 []".to_owned()],
            "the late answer landed"
        );
        assert_eq!(
            transcript,
            vec![
                "T1 []".to_owned(),
                "T2 [Second User]".to_owned(),
                "done".to_owned()
            ],
            "the deadline-first transcript"
        );
        assert_no_faults(&notes);
        thread.stop().expect("the thread stops");
    }

    /// The async-cap section: eight `llRequestUsername` calls, each a long syscall
    /// the lane runs on its drain workers, cap 6. The lane saturates at 6 workers
    /// with 2 queued and 8 scripts parked; the gate then opens, every call answers
    /// with its own user's name and a 100 ms delay, and the workers drain.
    fn replay_async_cap(lines: &[String], async_scripts: &[&str], matched: &mut Vec<String>) {
        use crate::executor::CHANGED_REGION_START;
        use crate::lane::{
            LaneAnswer, LaneEvent, LaneFault, LaneKind, LaneOutcome, LaneRegistration,
        };

        let mut thread = ScriptThread::start().expect("the script thread starts");
        let gate = LaneGate::new();
        let _gate_guard = GateGuard(vec![Arc::clone(&gate)]);
        let body_gate = Arc::clone(&gate);
        thread
            .lane_register(
                "llRequestUsername",
                LaneRegistration {
                    kind: LaneKind::Async,
                    failure: LaneAnswer::Void,
                    body: Arc::new(move |args| {
                        body_gate.run();
                        let key = arg_text(args);
                        let name = async_name(&key).ok_or_else(|| LaneFault {
                            message: "unexpected agent key".to_owned(),
                        })?;
                        Ok(LaneOutcome {
                            value: LaneAnswer::Key(key.clone()),
                            delay_ms: 100,
                            event: Some(LaneEvent {
                                key,
                                data: name.as_bytes().to_vec(),
                            }),
                        })
                    }),
                },
            )
            .expect("the body registers");
        let notes = Arc::new(Mutex::new(Vec::new()));
        for (index, script) in async_scripts.iter().enumerate() {
            // Every session of this section shares one notes vector, and the
            // sink is the one `lane_note_sink` uses, so a fault here reaches
            // `assert_no_faults` at the end instead of being discarded.
            let sink = note_sink(Arc::clone(&notes));
            let item = uuid::Uuid::from_u128(400 + index as u128);
            thread
                .region_start(
                    item,
                    asset(item.as_u128()),
                    script.as_bytes(),
                    CHANGED_REGION_START,
                    true,
                    sink,
                    test_routing(),
                )
                .expect("an async start opens");
        }

        // The lane saturates: 6 workers, each holding one call at the gate, 2 calls
        // queued, all 8 scripts parked.
        lane_poll("the async lane to saturate", || {
            let stats = thread.lane_stats().expect("the stats read");
            stats.async_workers == 6
                && stats.async_queued == 2
                && stats.parked == 8
                && gate.enter_count() == 6
        });
        let saturated = thread.lane_stats().expect("the stats read");
        let saturated_entered = gate.enter_count();

        // The gate opens: every queued call runs, every script answers with its own
        // user's name and the 100 ms sleep the answer carries, and the workers drain.
        gate.open();
        lane_poll("the async calls to all answer", || {
            let notes = notes.lock().expect("lane notes");
            (0..8).all(|index| {
                let ask = format!("ask {index} key");
                let ds = format!("ds {index} Lane User{index}");
                notes.contains(&ask) && notes.contains(&ds)
            })
        });
        lane_poll("the async workers to drain", || {
            let stats = thread.lane_stats().expect("the stats read");
            stats.async_workers == 0 && stats.async_queued == 0
        });
        let drained = thread.lane_stats().expect("the stats read");
        let final_notes = notes.lock().expect("lane notes").clone();

        for line in lines {
            let (key, value) = split_key_value(line);
            let observed = value.rsplit(' ').next().unwrap_or(value);
            match key {
                "workers" if value == "6" => {
                    assert_eq!(
                        value,
                        saturated.async_workers.to_string(),
                        "async-cap workers"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                "queued" if value == "2" => {
                    assert_eq!(
                        value,
                        saturated.async_queued.to_string(),
                        "async-cap queued"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                "parked" => {
                    assert_eq!(value, saturated.parked.to_string(), "async-cap parked");
                    matched.push(format!("async-cap|{line}"));
                }
                "entered" => {
                    assert_eq!(value, saturated_entered.to_string(), "async-cap entered");
                    matched.push(format!("async-cap|{line}"));
                }
                // The recorded line is the say's whole text: `ask i key` and
                // `ds i Lane Useri` are what the scripts say.
                "ask" | "ds" => {
                    assert!(
                        final_notes.iter().any(|s| *s == line.as_str()),
                        "async-cap {line}"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                "workers" => {
                    assert_eq!(
                        observed,
                        drained.async_workers.to_string(),
                        "async-cap {line}"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                "queued" => {
                    assert_eq!(
                        observed,
                        drained.async_queued.to_string(),
                        "async-cap {line}"
                    );
                    matched.push(format!("async-cap|{line}"));
                }
                other => panic!("unhandled async-cap line: {other}"),
            }
        }
        assert_no_faults(&notes);
        thread.stop().expect("the thread stops");
    }

    struct Fixture {
        depth: usize,
        other: usize,
        overflow: Vec<String>,
    }

    fn parse(text: &str) -> Fixture {
        let mut depth = None;
        let mut other = None;
        let mut overflow = None;
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("depth") => depth = parts.next().and_then(|s| s.parse().ok()),
                Some("other") => other = parts.next().and_then(|s| s.parse().ok()),
                Some("overflow") => {
                    overflow = Some(parts.map(str::to_owned).collect());
                }
                _ => {}
            }
        }
        Fixture {
            depth: depth.expect("depth"),
            other: other.expect("other"),
            overflow: overflow.expect("overflow"),
        }
    }

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn listen(tag: u8) -> SessionPost {
        SessionPost::Listen(ListenPost {
            channel: 7,
            name: format!("name-{tag}").into_bytes(),
            key: [tag; 16],
            message: format!("t:{tag}").into_bytes(),
        })
    }

    /// The posted queue keeps arrival order with its arguments, takes the
    /// front, and reports the recorded phrase.
    #[test]
    fn the_posted_queue_keeps_order_and_arguments() {
        let mut queue = PostedQueue::new();
        assert!(queue.is_empty());
        assert!(queue.push(SessionPost::Timer));
        assert!(queue.push(listen(b'a')));
        assert_eq!(queue.len(), 2);
        assert_eq!(
            queue.front(),
            Some(PostRef::Timer),
            "the front is not the oldest event"
        );
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            ["TIMER", "LISTEN"],
            "the recorded phrase is not the waiting kinds in order"
        );
        assert_eq!(
            queue.pop(),
            Some(SessionPost::Timer),
            "the pop is not the front"
        );
        assert_eq!(
            queue.pop(),
            Some(listen(b'a')),
            "the listen event lost its arguments"
        );
        assert_eq!(queue.pop(), None);
        assert!(queue.is_empty());
    }

    /// `RemovePendingTimerEvent`: a later request drops the queued timer and
    /// leaves the events behind it, arguments and all.
    #[test]
    fn remove_timer_takes_the_oldest_timer_only() {
        let mut queue = PostedQueue::new();
        assert!(!queue.remove_timer(), "an empty queue removed a timer");
        assert!(queue.push(listen(b'b')));
        assert!(queue.push(SessionPost::Timer));
        assert!(queue.push(listen(b'c')));
        assert!(queue.remove_timer(), "the queued timer was not removed");
        assert_eq!(
            queue.kind_names().collect::<Vec<_>>(),
            ["LISTEN", "LISTEN"],
            "the removal took an event that is not the queued timer"
        );
        assert!(!queue.remove_timer(), "a second removal took a listen");
        assert_eq!(
            queue.pop(),
            Some(listen(b'b')),
            "the removal disturbed the event order or the arguments"
        );
        assert_eq!(queue.kind_names().collect::<Vec<_>>(), ["LISTEN"]);
        assert_eq!(
            queue.pop(),
            Some(listen(b'c')),
            "the event behind the removed timer is gone"
        );
    }

    /// The session queue admits under the pin's `RuntimeState.EventQueue`
    /// rules through the one owner: a listen event is ordinary and stops at
    /// the depth, a timer passes the depth, and everything stops at the
    /// retention cap.
    #[test]
    fn the_posted_queue_admits_under_the_pin_rules() {
        let mut queue = PostedQueue::new();
        for at in 0..EVENT_QUEUE_DEPTH {
            assert!(queue.push(listen(at as u8)), "listen {at} was refused");
        }
        assert!(
            !queue.push(listen(EVENT_QUEUE_DEPTH as u8)),
            "an ordinary event past the depth was admitted"
        );
        assert!(
            queue.push(SessionPost::Timer),
            "a timer past the depth was dropped"
        );
        // The fill is timers: a timer passes the depth, and the queue holds
        // them up to the retention cap (the one-queued-timer fact keeps a
        // real run's timer count at one; this is the queue's own bound).
        while queue.len() < EVENT_RETAIN {
            assert!(queue.push(SessionPost::Timer));
        }
        assert_eq!(queue.len(), EVENT_RETAIN);
        assert!(
            !queue.push(SessionPost::Timer),
            "a post past the retention cap was admitted"
        );
        assert!(queue.pop().is_some());
        assert!(queue.push(SessionPost::Timer));
    }
}

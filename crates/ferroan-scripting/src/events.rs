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

    /// P4.19n's service-call lane against the Phlox recording (`tools/script-oracle`,
    /// P4.19n). The scripts the recording names are the ones in `service.lsl`,
    /// byte for byte, and the recording's mode is the code default `auto`.
    ///
    /// The Rust scheduler does not have the service lane yet: the parked call, the single
    /// delivery when the worker and the deadline both finish, the `FailureValue` when the
    /// deadline wins and the dropped late answer, and the async lane's cap of 6 in flight
    /// are P4.21/Q273, which this recording is its pass rule (TASKS.md P4.19n "The Rust
    /// match against that file is the pass rule of P4.21"; docs/plans/PHASE4-SCRIPTING.md
    /// P4.21). This row records the pin and classifies every observation; it claims no
    /// match. Each recorded line is listed in `pending` below by its recorded line. The
    /// coverage check fails when a recorded line is neither matched nor pending, or when
    /// a pending line is no longer recorded, so nothing unclassified is left and a changed
    /// recording cannot slip through unreviewed.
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

        // What awaits P4.21/Q273, by its recorded line: the parked call and its lane state,
        // the single delivery when the worker and the deadline both finish, the failure
        // value and the dropped late answer when the deadline wins, and the async lane's
        // cap of 6. The Rust scheduler has none of these yet; this row does not claim them.
        let pending: &[&str] = SERVICE_CALL_LANE_PENDING;

        // Coverage: every recorded observation is pending Q273, once each, and nothing
        // else is claimed.
        let mut want: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in pending {
            *want.entry(*line).or_default() += 1;
        }
        let mut got: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
        for line in &recorded {
            *got.entry(line.as_str()).or_default() += 1;
        }
        assert_eq!(
            got, want,
            "a recorded observation is neither matched by the Rust path nor pending Q273, \
             or a pending line is no longer recorded"
        );
    }

    /// Every recorded line of `service.txt`'s sections, as P4.21/Q273 pending, until the
    /// Rust scheduler has the service lane and matches them.
    const SERVICE_CALL_LANE_PENDING: &[&str] = &[
        // parked: the call the lane holds, the script parked in it, and the lane's state.
        "parked|call iwGetAgentData",
        "parked|runstate Syscall",
        "parked|outstanding 1",
        "parked|deadline-delta 35000",
        "parked|service-threads 1",
        "parked|entered 1",
        "parked|said ask",
        // worker-first: the worker's single delivery, and the deadline pass after it that
        // finds the call finished and delivers nothing again.
        "worker-first|said ask",
        "worker-first|said got [First User]",
        "worker-first|said done",
        "worker-first|deliveries 1",
        "worker-first|runstate Waiting",
        "worker-first|sweep returns 0",
        "worker-first|outstanding after deadline 0",
        "worker-first|deliveries after deadline 1",
        // deadline-first: the failure value when the deadline wins, the late answer dropped
        // while the script waits on its second call, and the second call's own name. The sweep's
        // own return count is recorded here as 1 - the pin posts the call's failure value into
        // the scheduler's queue - which is what shows the counter the worker-first section's
        // `sweep returns 0` is measured against is live rather than a field that is always empty.
        "deadline-first|said T1 []",
        "deadline-first|said T2 [Second User]",
        "deadline-first|said done",
        "deadline-first|sweep returns 1",
        "deadline-first|late-handled yes",
        "deadline-first|runstate when late Syscall",
        "deadline-first|answers 2",
        // async-cap: the lane's cap of 6 in flight with 2 queued and 8 scripts parked,
        // every call answering with its own user's name, and the lane drained after.
        "async-cap|workers 6",
        "async-cap|queued 2",
        "async-cap|parked 8",
        "async-cap|entered 6",
        "async-cap|ask 0 key",
        "async-cap|ask 1 key",
        "async-cap|ask 2 key",
        "async-cap|ask 3 key",
        "async-cap|ask 4 key",
        "async-cap|ask 5 key",
        "async-cap|ask 6 key",
        "async-cap|ask 7 key",
        "async-cap|ds 0 Lane User0",
        "async-cap|ds 1 Lane User1",
        "async-cap|ds 2 Lane User2",
        "async-cap|ds 3 Lane User3",
        "async-cap|ds 4 Lane User4",
        "async-cap|ds 5 Lane User5",
        "async-cap|ds 6 Lane User6",
        "async-cap|ds 7 Lane User7",
        "async-cap|workers after 0",
        "async-cap|queued after 0",
    ];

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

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
// SPDX-License-Identifier: GPL-3.0-or-later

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
        let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
        let text = include_str!("../../../fixtures/script-oracle/flood.txt");
        let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let script = include_str!("../../../fixtures/script-oracle/flood.lsl");
        assert_eq!(
            sha256(format!("{defaults}{text}{reset}").as_bytes()),
            digest.trim()
        );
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

    /// One recorded section of `reset.txt`: its key-value facts and its ordered
    /// `said`, `event` and `queue` lines.
    #[derive(Default)]
    struct Recording {
        facts: Vec<(String, String)>,
        said: Vec<String>,
        events: Vec<String>,
        queue: Vec<String>,
    }

    impl Recording {
        fn fact(&self, key: &str) -> Option<&str> {
            self.facts
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.as_str())
        }
    }

    /// P4.19g's reset and state change against the Phlox recording
    /// (`tools/script-oracle`, P4.19g). The four scripts the recording names are
    /// the four in `reset.lsl`, byte for byte. The state-change and reset queue
    /// facts replay into `EventQueue`: the touches Phlox queued behind the sleep
    /// are accepted here too, the clear signals every waiting event completed,
    /// and the state events the pin posted next are accepted and come out in the
    /// recorded order, `state_exit` before `state_entry`.
    #[test]
    fn the_reset_matches_the_phlox_recording() {
        let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
        let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
        let text = include_str!("../../../fixtures/script-oracle/reset.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let lsl = include_str!("../../../fixtures/script-oracle/reset.lsl");
        assert_eq!(
            sha256(format!("{defaults}{flood}{text}").as_bytes()),
            digest.trim()
        );

        // The recording: pin and engine lines, the four script hashes, then the sections.
        let mut engine = String::new();
        let mut scripts: Vec<(String, String)> = Vec::new();
        let mut sections: Vec<(String, Recording)> = Vec::new();
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("script ") {
                let (name, sha) = rest.split_once(' ').expect("script line has a hash");
                scripts.push((name.to_owned(), sha.to_owned()));
            } else if let Some(name) = line.strip_prefix("section ") {
                sections.push((name.to_owned(), Recording::default()));
            } else if line.starts_with("pin ") || line.starts_with("engine ") {
                if let Some(rest) = line.strip_prefix("engine ") {
                    engine = rest.to_owned();
                }
            } else if let Some(said) = line.strip_prefix("said ") {
                let rec = &mut sections.last_mut().expect("a section").1;
                rec.said.push(said.to_owned());
            } else if let Some(event) = line.strip_prefix("event ") {
                let rec = &mut sections.last_mut().expect("a section").1;
                rec.events.push(event.to_owned());
            } else if let Some(rest) = line.strip_prefix("queue after ") {
                let rec = &mut sections.last_mut().expect("a section").1;
                rec.facts.push(("queue after".to_owned(), rest.to_owned()));
            } else if let Some(entry) = line.strip_prefix("queue ") {
                let rec = &mut sections.last_mut().expect("a section").1;
                rec.queue.push(entry.to_owned());
            } else {
                // The key is every token but the last: "ticks after arm 1" is the
                // key "ticks after arm" with the value "1".
                let (key, value) = line.rsplit_once(' ').expect("a key and a value");
                let rec = &mut sections.last_mut().expect("a section").1;
                rec.facts.push((key.to_owned(), value.to_owned()));
            }
        }
        assert_eq!(engine, "InWorldz.Phlox");
        assert_eq!(
            sections
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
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

        // The state change: three touches queued behind the sleep, the change
        // clearing the queue with two of them still waiting, and state_exit then
        // state_entry running next, in that order.
        let state = &sections[0].1;
        assert_eq!(state.fact("listens armed"), Some("1"));
        assert_eq!(state.fact("queued"), Some("3"));
        assert_eq!(state.fact("listens after"), Some("0"));
        assert_eq!(state.fact("queue after"), Some("0"));
        assert_eq!(state.said.join(","), "entry,touched,exit,quiet");
        let mut queue = EventQueue::new();
        for (index, entry) in state.queue.iter().enumerate() {
            let (number, kind) = entry.split_once(' ').expect("a number and a kind");
            assert_eq!(number.parse::<usize>().expect("a number"), index + 1);
            assert_eq!(kind, "TOUCH_START");
            assert!(
                queue.push(Posted::Ordinary),
                "Phlox queued touch {}",
                index + 1
            );
        }
        let dropped = state
            .events
            .iter()
            .filter(|e| *e == "TOUCH_START dropped")
            .count();
        let ran = state
            .events
            .iter()
            .filter(|e| *e == "TOUCH_START ran")
            .count();
        assert_eq!(
            (dropped, ran),
            (2, 1),
            "the clear drops the two waiting touches"
        );
        let exit = state
            .events
            .iter()
            .position(|e| e == "STATE_EXIT ran")
            .expect("state_exit ran");
        let entry = state
            .events
            .iter()
            .rposition(|e| e == "STATE_ENTRY ran")
            .expect("state_entry ran");
        assert!(exit < entry, "state_exit ran after state_entry");
        // The clear signals every waiting event completed: the queue holds none of them.
        let mut drained = 0;
        while queue.pop().is_some() {
            drained += 1;
        }
        assert_eq!(drained, 3);
        // The two state events the pin posted next are kept and come out in order.
        let mut after = EventQueue::new();
        assert!(after.push(Posted::StateExit));
        assert!(after.push(Posted::StateEntry));
        assert_eq!(after.pop(), Some(Posted::StateExit));
        assert_eq!(after.pop(), Some(Posted::StateEntry));
        assert!(after.is_empty());

        // The timer: armed and ticking, carried into a state that has timer(),
        // and not re-armed into one that has none.
        let timer = &sections[1].1;
        assert_eq!(timer.fact("timers armed"), Some("1"));
        assert_eq!(timer.fact("ticks after arm"), Some("1"));
        assert_eq!(timer.fact("timers kept"), Some("1"));
        assert_eq!(timer.fact("ticks after keep"), Some("2"));
        assert_eq!(timer.fact("timers dropped"), Some("0"));
        assert_eq!(timer.fact("ticks after drop"), Some("2"));

        // The reset: a global does not survive it, and the queue is cleared with it.
        let reset = &sections[2].1;
        assert_eq!(reset.said.join(","), "entry g 0,set 42,busy,entry g 0");
        assert_eq!(reset.fact("queued"), Some("2"));
        assert_eq!(reset.fact("cleared"), Some("2"));
        assert_eq!(reset.fact("touched"), Some("0"));
        assert_eq!(reset.fact("reset-sleeps"), Some("0"));
        let mut queue = EventQueue::new();
        for (index, entry) in reset.queue.iter().enumerate() {
            let (number, kind) = entry.split_once(' ').expect("a number and a kind");
            assert_eq!(number.parse::<usize>().expect("a number"), index + 1);
            assert_eq!(kind, "TOUCH_START");
            assert!(
                queue.push(Posted::Ordinary),
                "Phlox queued touch {}",
                index + 1
            );
        }
        assert_eq!(
            reset
                .events
                .iter()
                .filter(|e| *e == "TOUCH_START dropped")
                .count(),
            2,
            "the reset drops both waiting touches"
        );
        assert!(
            !reset.events.iter().any(|e| *e == "TOUCH_START ran"),
            "a cleared touch ran"
        );
        let mut drained = 0;
        while queue.pop().is_some() {
            drained += 1;
        }
        assert_eq!(drained, 2);

        // The storm: the sixth reset in one clock second sleeps 5 s, once warned.
        let storm = &sections[3].1;
        assert_eq!(storm.fact("reset-sleeps before"), Some("0"));
        assert_eq!(storm.fact("resets"), Some("6"));
        let throttled_at: usize = storm
            .fact("throttled-at")
            .expect("throttled-at")
            .parse()
            .expect("a count");
        assert!(
            throttled_at > 5,
            "the throttle tripped at reset {throttled_at}, not past five in one second"
        );
        assert_eq!(storm.fact("reset-sleeps"), Some("1"));
        assert_eq!(storm.fact("runstate"), Some("Sleeping"));
        assert_eq!(storm.fact("wake"), Some("5000"));
        assert_eq!(storm.fact("warned"), Some("yes"));
        assert_eq!(storm.fact("entries"), Some("6"));
        assert_eq!(storm.fact("entries after wake"), Some("7"));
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
}

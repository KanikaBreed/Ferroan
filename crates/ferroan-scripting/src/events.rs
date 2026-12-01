// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! One script's event queue.
//!
//! Phlox drops an ordinary event once the queue holds
//! [`EVENT_QUEUE_DEPTH`] events, and drops another script's answer once it
//! holds [`OTHER_ANSWER_LIMIT`]. `on_rez`, `state_entry`, `state_exit` and
//! `timer` stay queued past the depth. The scheduler's pre-check is what
//! drops the other-script answer at half the depth; `QueueEvent` alone would
//! still take it until the depth. `llMinEventDelay` is a later row.

use ferroan_diag::{Kind, SCRIPT_EVENT_QUEUE, SCRIPT_OTHER_ANSWER, drop_bound};

/// Events one script will still queue. Phlox `MAX_EVENT_QUEUE_DEPTH`.
pub const EVENT_QUEUE_DEPTH: usize = 64;

/// Another script's answer is queued only while the depth is under this.
/// Phlox `OTHER_ANSWER_LIMIT`, half the depth.
pub const OTHER_ANSWER_LIMIT: usize = EVENT_QUEUE_DEPTH / 2;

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

    #[cfg(test)]
    fn kind(self) -> &'static str {
        match self {
            Self::Ordinary => "ordinary",
            Self::OnRez => "on_rez",
            Self::StateEntry => "state_entry",
            Self::StateExit => "state_exit",
            Self::Timer => "timer",
            Self::OtherAnswer => "other_answer",
        }
    }
}

/// The events still waiting for one script, in arrival order.
#[derive(Debug, Default)]
pub struct EventQueue {
    items: Vec<Posted>,
}

impl EventQueue {
    /// An empty queue.
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// How many events are waiting.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// No event is waiting.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Queue `event`. False when Phlox would drop it.
    pub fn push(&mut self, event: Posted) -> bool {
        let depth = u64::try_from(self.items.len()).unwrap_or(u64::MAX);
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
        self.items.push(event);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_matches_the_pin_fixture() {
        let text = include_str!("../../../fixtures/script-events/queue.txt");
        let digest = include_str!("../../../fixtures/script-events/queue.sha256");
        let parsed = parse(text);
        assert_eq!(parsed.depth, EVENT_QUEUE_DEPTH);
        assert_eq!(parsed.other, OTHER_ANSWER_LIMIT);
        assert_eq!(
            parsed.overflow,
            vec!["ON_REZ", "STATE_ENTRY", "STATE_EXIT", "TIMER"]
        );

        let mut queue = EventQueue::new();
        let mut lines = Vec::new();
        for _ in 0..parsed.depth {
            record(&mut lines, Posted::Ordinary, queue.push(Posted::Ordinary));
        }
        assert_eq!(queue.len(), parsed.depth);
        record(&mut lines, Posted::Ordinary, queue.push(Posted::Ordinary));
        assert_eq!(queue.len(), parsed.depth);
        for event in [
            Posted::OnRez,
            Posted::StateEntry,
            Posted::StateExit,
            Posted::Timer,
        ] {
            assert!(queue.push(event));
            record(&mut lines, event, true);
        }
        assert_eq!(queue.len(), parsed.depth + 4);
        record(&mut lines, Posted::Ordinary, queue.push(Posted::Ordinary));
        assert_eq!(queue.len(), parsed.depth + 4);
        lines.push("reset".to_owned());

        let mut other = EventQueue::new();
        for _ in 0..parsed.other {
            assert!(other.push(Posted::OtherAnswer));
            record(&mut lines, Posted::OtherAnswer, true);
        }
        assert_eq!(other.len(), parsed.other);
        record(
            &mut lines,
            Posted::OtherAnswer,
            other.push(Posted::OtherAnswer),
        );
        assert_eq!(other.len(), parsed.other);

        let body = lines.join("\n") + "\n";
        assert_eq!(sha256(body.as_bytes()), digest.trim());
        for rep in &parsed.reps {
            let line = lines
                .get(rep.step - 1)
                .unwrap_or_else(|| panic!("step {}", rep.step));
            assert_eq!(line, &format!("{} {}", rep.kind, rep.verdict));
        }
    }

    struct Fixture {
        depth: usize,
        other: usize,
        overflow: Vec<String>,
        reps: Vec<Rep>,
    }

    struct Rep {
        step: usize,
        kind: String,
        verdict: String,
    }

    fn record(lines: &mut Vec<String>, event: Posted, accepted: bool) {
        let verdict = if accepted { "accept" } else { "drop" };
        lines.push(format!("{} {verdict}", event.kind()));
    }

    fn parse(text: &str) -> Fixture {
        let mut depth = None;
        let mut other = None;
        let mut overflow = None;
        let mut reps = Vec::new();
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            match parts.next() {
                Some("depth") => depth = parts.next().and_then(|s| s.parse().ok()),
                Some("other") => other = parts.next().and_then(|s| s.parse().ok()),
                Some("overflow") => {
                    overflow = Some(parts.map(str::to_owned).collect());
                }
                Some("rep") => {
                    let step = parts.next().and_then(|s| s.parse().ok());
                    let kind = parts.next().map(str::to_owned);
                    let verdict = parts.next().map(str::to_owned);
                    if let (Some(step), Some(kind), Some(verdict)) = (step, kind, verdict) {
                        reps.push(Rep {
                            step,
                            kind,
                            verdict,
                        });
                    }
                }
                _ => {}
            }
        }
        Fixture {
            depth: depth.expect("depth"),
            other: other.expect("other"),
            overflow: overflow.expect("overflow"),
            reps,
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

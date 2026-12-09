// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.19f minimum-event-delay recording and the match against it.
//!
//! `fixtures/script-oracle/mindelay.txt` is written by `tools/script-oracle`
//! (P4.19): a real Phlox engine at the pin ran `fixtures/script-oracle/mindelay.lsl`
//! on a frozen engine clock moved by hand. The script sets `llMinEventDelay(0.5)`;
//! the load also posts the changed bits the script's start brings - the harness
//! rezzes with the region start's state source, which brings CHANGED_REGION_START -
//! and the arrival changed's handler start is the first handler start after the
//! floor was set, so it arms the 500 ms floor. A touch, a scale change and a
//! position change inside the window then stay queued on the script's own queue -
//! the stimuli arrive the way the region sends them (the scene's grab path, the
//! part's Scale setter, the group's AbsolutePosition setter) - and the floor's
//! heap wake delivers them in post order. The floor, the armed wake, the held
//! queue and the changed masks in the file are read from the engine's own state,
//! not written from the recorder's constants.
//!
//! P4.10 (Q244) implements the minimum event delay against this file, and its
//! expected values are the recording. The test below matches the file now: the
//! digest covers it, the script hash ties it to `mindelay.lsl`, the floor is
//! the engine's 500 ms and armed by the arrival changed's handler start, the
//! three stimuli queue in post order with the masks the scene posts
//! (Changed.SCALE 8, Changed.POSITION 32768), none runs inside the window, the
//! wake releases them on the pin's two-step schedule - 500 releasing the held
//! touch and the scale changed together, with the position changed held, and
//! 1000 releasing it - and the queue ends empty. That shape is the evidence for
//! TB258, the pin's bug that the wake's delivery does not arm the floor, so the
//! test compares the steps as records and not as one list of names: a delivery
//! spaced one floor apart, or released in a single step, fails here. The three
//! queued events also replay into [`EventQueue`] - the one class of observation
//! the Rust path makes from this file today - and the replay is compared with
//! the recording and the reference, not with itself: every recorded queue line
//! must be admitted as the recording says the engine queued it, the variant
//! each line maps to is taken from the pin extract's overflow list
//! (`fixtures/script-events/queue.txt`, written by `tools/event-queue-oracle`
//! from the pin's `QueueEvent` and `OverflowsQueueLimit`), and the queue the
//! Rust path is left with must be the depth the recording holds them at. That
//! match is the recording side of the acceptance.
//!
//! The acceptance check itself - the same source run on Ferroan's bound
//! engine, with the run compared to this file - is the pass rule of P4.10
//! (Q244), the row that implements the minimum event delay. The manager took
//! that decision in #513: the P4.19f row records the C# side, and "the Rust
//! match against that file is the pass rule of P4.10, which implements the
//! behavior" (TASKS.md P4.19f and P4.10). `llMinEventDelay` is not implemented
//! in Ferroan's engine environment yet (the run environment registers only the
//! say and memory functions, `crates/ferroan-scripting/src/executor.cpp`
//! `populate_say`; `events.rs` names the minimum delay a later row), so
//! `mindelay.lsl` has no run to compare until Q244 lands; its expected values
//! are this recording, not the C# lines the plan cites.

#![cfg(test)]

mod tests {
    use crate::events::{EventQueue, Posted};

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn hex_bytes(hex: &str) -> Vec<u8> {
        hex.as_bytes()
            .chunks(2)
            .map(|pair| {
                let digit = |c: u8| match c {
                    b'0'..=b'9' => c - b'0',
                    b'a'..=b'f' => c - b'a' + 10,
                    _ => panic!("not hex: {}", String::from_utf8_lossy(pair)),
                };
                (digit(pair[0]) << 4) | digit(pair[1])
            })
            .collect()
    }

    /// One delivery step of the recording: the ms elapsed since the arrival
    /// changed's handler start armed the floor, the events the engine released
    /// in the step in completion order, and the queue the step left.
    struct Step {
        elapsed: u64,
        released: Vec<String>,
        queue: usize,
    }

    /// P4.19f's minimum-event-delay recording against the row: a `touch` inside
    /// the window staying queued, and a scale or position `changed` staying
    /// queued too, until the floor's wake delivers them in order. The expected
    /// values are the recording; the row names the queued touch and the queued
    /// scale or position changed.
    #[test]
    fn the_min_delay_recording_matches_the_p4_19f_row() {
        let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
        let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
        let strings = include_str!("../../../fixtures/script-oracle/strings.txt");
        let overflow = include_str!("../../../fixtures/script-oracle/overflow.txt");
        let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
        let permissions = include_str!("../../../fixtures/script-oracle/permissions.txt");
        let int = include_str!("../../../fixtures/script-oracle/int.txt");
        let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
        let parse = include_str!("../../../fixtures/script-oracle/parsestring2list.txt");
        let text = include_str!("../../../fixtures/script-oracle/mindelay.txt");
        let timers = include_str!("../../../fixtures/script-oracle/timers.txt");
        let vec = include_str!("../../../fixtures/script-oracle/vec.txt");
        let json = include_str!("../../../fixtures/script-oracle/json.txt");
        let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
        let json_list =
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
        let json_set = include_str!("../../../fixtures/script-oracle/json-set.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let script = include_str!("../../../fixtures/script-oracle/mindelay.lsl");

        // The digest covers the whole recording set — default, flood,
        // strings, overflow, reset, permissions, int, int-kill,
        // parsestring2list, mindelay, timers, vec, json, json-lone-surrogate-get,
        // json-lone-surrogate-list and json-set, joined in that order —
        // and the run is of this script.
        assert_eq!(
            sha256(
                format!(
                    "{defaults}{flood}{strings}{overflow}{reset}{permissions}{int}{int_kill}{parse}{text}{timers}{vec}{json}{json_get}{json_list}{json_set}"
                )
                .as_bytes()
            ),
            digest.trim()
        );

        let mut pin = None;
        let mut engine = None;
        let mut script_hash = None;
        let mut floor = None;
        let mut armed: Vec<&str> = Vec::new();
        let mut arrival = None;
        let mut stimuli: Vec<(&str, &str, &str)> = Vec::new();
        let mut held_queue: Vec<(&str, &str, Option<&str>)> = Vec::new();
        let mut wakes = None;
        let mut held: Vec<(u64, &str, &str)> = Vec::new();
        let mut steps: Vec<Step> = Vec::new();
        let mut events: Vec<String> = Vec::new();
        let mut said: Vec<(i64, String)> = Vec::new();
        let mut queue_left = None;
        let mut runstate = None;
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", revision] => pin = Some(*revision),
                ["engine", name] => engine = Some(*name),
                ["script", hash] => script_hash = Some(*hash),
                ["floor", ms] => floor = Some(*ms),
                ["floor", "armed", wait] => armed.push(wait),
                ["arrival", "changed", mask] => arrival = Some(*mask),
                ["stimulus", n, name, "queued"] => stimuli.push((n, name, "queued")),
                ["queue", n, kind] => held_queue.push((n, kind, None)),
                ["queue", n, "CHANGED", mask] => held_queue.push((n, "CHANGED", Some(mask))),
                ["queue", left] => queue_left = Some(*left),
                ["wake", "armed", n] => wakes = Some(*n),
                ["held", ms, "queued", n] => held.push((ms.parse().expect("a ms"), "queued", n)),
                ["held", ms, "ran", n] => held.push((ms.parse().expect("a ms"), "ran", n)),
                ["step", elapsed, "released", rest @ ..] => {
                    let split = rest
                        .iter()
                        .position(|w| *w == "queue")
                        .expect("a step ends with its queue count");
                    let released: Vec<String> = rest[..split]
                        .iter()
                        .map(|w| w.to_string())
                        .filter(|w| w != "none")
                        .collect();
                    steps.push(Step {
                        elapsed: elapsed.parse().expect("an elapsed"),
                        released,
                        queue: rest[split + 1].parse().expect("a queue count"),
                    });
                }
                ["event", name, outcome] => events.push(format!("{name} {outcome}")),
                ["said", channel, hex] => said.push((
                    channel.parse().expect("a channel"),
                    String::from_utf8(hex_bytes(hex)).expect("the message bytes"),
                )),
                ["runstate", state] => runstate = Some(*state),
                _ => panic!("unknown line in mindelay.txt: {line}"),
            }
        }

        // The run is the pin's Phlox on this script: the recorded revision is
        // the project's Pin10 (docs/REFERENCES.md), the checkout the oracle
        // runs, so the recording is tied to the reference record and not only
        // to its own shape.
        assert_eq!(
            pin.expect("the recording names no pin"),
            "7dbaf74dd6d4c520d31875b7e37a31fade29323a"
        );
        assert_eq!(engine, Some("InWorldz.Phlox"));
        assert_eq!(script_hash, Some(sha256(script.as_bytes()).as_str()));

        // The script sets the floor and carries the two handlers the row names.
        assert!(script.contains("llMinEventDelay(0.5)"));
        assert!(script.contains("touch_start(integer number)"));
        assert!(script.contains("changed(integer mask)"));

        // The floor: the engine holds 500 ms after state_entry, and the floor
        // applies from the next handler start on - the arrival changed's handler
        // start, the script's own start's changed bits (the harness rezzes with
        // the region start's state source, which brings CHANGED_REGION_START,
        // 1024), armed it 500 ms out. The recorded arming is the offset from
        // the frozen clock, not the machine's raw time.
        assert_eq!(
            floor,
            Some("500"),
            "the engine's floor is not the 500 ms of llMinEventDelay(0.5)"
        );
        assert_eq!(
            armed,
            ["500"],
            "the floor is not armed 500 ms out by the arrival changed's handler start"
        );
        assert_eq!(
            arrival,
            Some("1024"),
            "the script's start did not bring the region start's changed bit (CHANGED_REGION_START)"
        );

        // The three stimuli, in post order, each staying queued inside the
        // window: a touch, a scale change and a position change.
        assert_eq!(
            stimuli,
            [
                ("1", "touch", "queued"),
                ("2", "scale", "queued"),
                ("3", "position", "queued")
            ],
            "the stimuli are not the row's touch and scale or position changed, all queued"
        );

        // The held queue, front first, as the engine holds it: the touch, then
        // the changed events carrying the masks the scene posts - Changed.SCALE
        // 8 for the scale change and Changed.POSITION 32768 for the position
        // change. YEngine drops a scale-only or position-only changed inside
        // the window; Phlox queues them, and this is the recording of that.
        assert_eq!(
            held_queue,
            [
                ("1", "TOUCH_START", None),
                ("2", "CHANGED", Some("8")),
                ("3", "CHANGED", Some("32768")),
            ],
            "the held queue is not the three stimuli in post order with their masks"
        );

        // What the Rust path produces from this file: the events the recording
        // shows the engine holding, replayed into EventQueue, and the replay is
        // compared with the recording and the reference, not with itself. Every
        // recorded queue line is a post the engine queued - the stimuli lines
        // say so and the window holds them - so the Rust queue must admit each
        // one, and the queue it is left with must be the depth the recording
        // holds them at. The variant each line maps to is not chosen here: the
        // pin extract below decides, so a recording that queues one of the four
        // kinds Phlox keeps past the depth maps to that kind's variant, and a
        // kind outside the list - a touch, a changed - is an ordinary post. A
        // Rust queue that refuses a held event, the way YEngine drops a changed
        // inside the window, or that keeps fewer than the recording does, fails
        // here.
        let extract = include_str!("../../../fixtures/script-events/queue.txt");
        let extract_digest = include_str!("../../../fixtures/script-events/queue.sha256");
        assert_eq!(sha256(extract.as_bytes()), extract_digest.trim());
        let mut extract_pin = None;
        let mut overflow: Vec<&str> = Vec::new();
        for line in extract.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", revision] => extract_pin = Some(*revision),
                ["overflow", kinds @ ..] => overflow = kinds.to_vec(),
                _ => {}
            }
        }
        assert_eq!(
            extract_pin, pin,
            "the queue extract is not at the recording's pin"
        );
        assert!(!overflow.is_empty(), "the extract names no overflow kinds");
        let held_count = held
            .iter()
            .find(|(_, what, _)| *what == "queued")
            .map(|(_, _, count)| count.parse::<usize>().expect("a held count"))
            .expect("the recording names no window edge");
        assert_eq!(
            held_queue.len(),
            held_count,
            "the queue lines are not the events the recording holds at the window's edge"
        );
        let mut queue = EventQueue::new();
        for (n, kind, _) in &held_queue {
            let posted = posted_for(kind, &overflow);
            assert!(
                queue.push(posted),
                "Phlox queued {n} {kind}, the Rust queue refused it"
            );
        }
        assert_eq!(
            queue.len(),
            held_count,
            "the Rust queue is not left at the depth the recording holds them at"
        );

        // One heap wake, armed for the held events (TrackMinDelayWake), and one
        // ms before the floor expires nothing has run and nothing left.
        assert_eq!(
            wakes,
            Some("1"),
            "the held window armed no wake or more than one"
        );
        assert_eq!(
            held,
            [(499, "queued", "3"), (499, "ran", "0")],
            "the window did not hold all three until its expiry"
        );

        // The delivery, step by step as the engine recorded it, and not as one
        // flattened list of names: the pin's schedule is two steps. At the
        // floor's expiry (500) the wake releases the held touch and the scale
        // changed together - they start at the same instant because the wake's
        // delivery does not arm the floor, which is TB258 - and leaves the
        // position changed queued; one floor later (1000) the second wake
        // releases it. Comparing the records is what makes that shape the
        // recording, so a delivery that released all three at 500, or spaced
        // the three one floor apart, fails here the way a dropped or reordered
        // event does.
        let schedule: Vec<String> = steps
            .iter()
            .map(|s| format!("{} [{}] queue {}", s.elapsed, s.released.join(" "), s.queue))
            .collect();
        assert_eq!(
            schedule,
            [
                "500 [TOUCH_START CHANGED] queue 1",
                "1000 [CHANGED] queue 0"
            ],
            "the delivery is not the pin's two steps: 500 releasing the touch and the scale changed with the position changed held, then 1000 releasing it"
        );

        // The event trace: the script's start (state_entry and its arrival
        // changed) and the three held events all ran, in order, and nothing
        // was dropped.
        assert_eq!(
            events,
            [
                "STATE_ENTRY ran",
                "CHANGED ran",
                "TOUCH_START ran",
                "CHANGED ran",
                "CHANGED ran",
            ],
            "the event trace is not the script's start and the three held events, all run"
        );

        // The script's own says: the entry, the arrival changed reading the
        // region start's bit, the held touch's, and the two held changed
        // handlers reading the masks the scene posted - 8 for the scale change,
        // 32768 for the position change.
        assert_eq!(
            said.len(),
            5,
            "the script said more than the five handler lines"
        );
        assert!(
            said.iter().all(|(channel, _)| *channel == 0),
            "a line is not the script's own on channel 0"
        );
        let messages: Vec<String> = said.into_iter().map(|(_, message)| message).collect();
        let expected: Vec<String> = vec![
            "entry".to_string(),
            format!(
                "changed {}",
                arrival.expect("the recording names no arrival changed")
            ),
            "touch 1".to_string(),
            "changed 8".to_string(),
            "changed 32768".to_string(),
        ];
        assert_eq!(
            messages, expected,
            "the handlers did not read the events in order with the scene's masks"
        );

        assert_eq!(queue_left, Some("0"), "the script's queue is not empty");
        assert_eq!(runstate, Some("Waiting"), "the script did not end waiting");
    }

    /// The variant the reference gives a recorded queue kind. The pin extract
    /// (`fixtures/script-events/queue.txt`, digest-checked above, written by
    /// `tools/event-queue-oracle` from the pin's `QueueEvent` and its
    /// `OVERFLOWABLE_EVENTS`, and the scheduler's `OverflowsQueueLimit`) names
    /// the four kinds Phlox keeps past the depth, and `Posted` names a variant
    /// for each of them. A kind outside that list is an ordinary post - a
    /// touch or a changed, which the pin queues inside the window like any
    /// other event. The list decides; nothing here chooses a variant.
    fn posted_for(kind: &str, overflow: &[&str]) -> Posted {
        if !overflow.contains(&kind) {
            return Posted::Ordinary;
        }
        match kind {
            "ON_REZ" => Posted::OnRez,
            "STATE_ENTRY" => Posted::StateEntry,
            "STATE_EXIT" => Posted::StateExit,
            "TIMER" => Posted::Timer,
            other => panic!("the extract keeps {other} past the depth, no variant names it"),
        }
    }
}

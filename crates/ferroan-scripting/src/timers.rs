// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.19b timers recording and the match against it.
//!
//! `fixtures/script-oracle/timers.txt` is written by `tools/script-oracle`
//! (P4.19): a real Phlox engine at the pin ran `fixtures/script-oracle/timers.lsl`
//! on a frozen engine clock moved by hand. Its four sections record the row's
//! facts from the engine's own state: a positive `llSetTimerEvent` request below
//! the floor becomes the floor (the 0.01 request holds a 100 ms interval and a
//! +100 wake, ticks nothing at +90 and ticks at +100, and the tick's delivery
//! re-arms at the floor's interval); zero and negative stop the timer and are
//! not raised (the intervals read back 0 and the raw -1000, no handle and no
//! wake, and nothing ticks over twice the stopped interval); a timer that fired
//! while the script slept waits on the script's queue as the one queued timer
//! (its handle is gone, the queue holds exactly one TIMER, and no second one
//! fires while it waits); and the next arm is the delivery of the event, not its
//! fire (the delivery at 5000 re-arms 5000 out, the next wake is 5100, a step at
//! 5099 ticks nothing and the step at 5100 ticks again). The replace section
//! covers the replacement path the queue fact rests on: a re-arm made while the
//! fired timer waits removes it (SetTimer's RemovePendingTimerEvent) - the
//! replaced timer never runs, and the new interval arms from the call's clock
//! reading.
//!
//! P4.6 (Q240) implements the timers against this file, and its expected values
//! are the recording. The test below matches the file now: the digest covers it,
//! the script hash ties it to `timers.lsl`, and every number is asserted against
//! the row's sentence - the engine's own read-backs (PhloxEngine.MinTimerInterval,
//! RuntimeState.TimerInterval and TimerLastScheduledOn, the scheduler's own
//! earliest sleep-heap wake, the timer handle count) and the clock steps the
//! frozen clock made.
//!
//! The acceptance check itself - the same source run on Ferroan's bound engine,
//! with the run compared to this file - is the pass rule of P4.6 (Q240), the row
//! that implements the timer behavior. The manager took that decision in #513:
//! the P4.19b row records and verifies the C# side, and "the Rust match against
//! that file is the pass rule of P4.6, which implements the behavior" (TASKS.md
//! P4.19b and P4.6). `llSetTimerEvent` is not implemented in Ferroan's engine
//! environment yet (the run environment registers only the say and memory
//! functions, `crates/ferroan-scripting/src/executor.cpp` `populate_say`;
//! `events.rs` keeps `timer` a queue kind for P4.2's flood), so `timers.lsl` has
//! no run to compare until Q240 lands; its expected values are this recording,
//! not the C# lines the plan cites.

#![cfg(test)]

mod tests {
    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// One recorded clock step: its name (`step`, `deliver` or `rearm`), the ms
    /// elapsed from the section's frozen-clock reading, the tick count, the
    /// timer handle count, the script's queue as a phrase, the engine's next
    /// wake offset (None when nothing is armed), the offset the timer was last
    /// armed at (None when no timer is armed), and the interval read-back (the
    /// rearm line only).
    struct Step {
        name: String,
        elapsed: u64,
        ticks: i64,
        handles: i64,
        queue: String,
        wake: Option<u64>,
        armed_at: Option<u64>,
        interval: Option<i64>,
    }

    /// One recorded section: its name and every line it holds.
    struct Part {
        name: String,
        floor: Option<String>,
        armed: Vec<(i64, i64, Option<u64>)>,
        stopped: Vec<(i64, i64, Option<u64>)>,
        steps: Vec<Step>,
        events: Vec<String>,
        said: Vec<String>,
        queue: Option<String>,
        runstate: Option<String>,
    }

    impl Part {
        fn new(name: &str) -> Part {
            Part {
                name: name.to_string(),
                floor: None,
                armed: Vec::new(),
                stopped: Vec::new(),
                steps: Vec::new(),
                events: Vec::new(),
                said: Vec::new(),
                queue: None,
                runstate: None,
            }
        }

        /// The step recorded at `elapsed` under `name`, by its position.
        fn step(&self, name: &str, elapsed: u64) -> &Step {
            self.steps
                .iter()
                .find(|step| step.name == name && step.elapsed == elapsed)
                .unwrap_or_else(|| {
                    panic!(
                        "section {} holds no {name} step at {elapsed} ms: {:?}",
                        self.name,
                        self.steps
                            .iter()
                            .map(|s| (&s.name, s.elapsed))
                            .collect::<Vec<_>>()
                    )
                })
        }

        /// The section's step lines as their (name, elapsed) sequence in the
        /// recorded order, so a test can pin the sequence exactly: an added,
        /// dropped, duplicated or reordered step line fails the pin instead of
        /// passing unseen behind a key lookup.
        fn step_keys(&self) -> Vec<(&str, u64)> {
            self.steps
                .iter()
                .map(|step| (step.name.as_str(), step.elapsed))
                .collect()
        }
    }

    /// The recorded wake phrase: `none` when the engine arms nothing, else the
    /// offset in ms from the section's frozen-clock reading.
    fn wake(words: &[&str], at: usize) -> (Option<u64>, usize) {
        match words.get(at) {
            Some(&"none") => (None, at + 1),
            _ => {
                let value = words
                    .get(at)
                    .and_then(|word| word.parse::<u64>().ok())
                    .unwrap_or_else(|| panic!("a wake offset that is not none or a number"));
                (Some(value), at + 1)
            }
        }
    }

    fn number(words: &[&str], at: usize, what: &str) -> (i64, usize) {
        let value = words
            .get(at)
            .and_then(|word| word.parse::<i64>().ok())
            .unwrap_or_else(|| panic!("a {what} that is not a number"));
        (value, at + 1)
    }

    /// P4.19b's timers recording against the row: zero and negative stop the
    /// timer, a below-floor request becomes the floor, one `timer` is queued,
    /// and the next arm is at the delivery. The expected values are the
    /// recording; every line it holds is parsed, so a line it does not carry
    /// fails here instead of passing unseen.
    #[test]
    fn the_timer_recording_matches_the_p4_19b_row() {
        let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
        let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
        let strings = include_str!("../../../fixtures/script-oracle/strings.txt");
        let overflow = include_str!("../../../fixtures/script-oracle/overflow.txt");
        let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
        let permissions = include_str!("../../../fixtures/script-oracle/permissions.txt");
        let int = include_str!("../../../fixtures/script-oracle/int.txt");
        let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
        let parse = include_str!("../../../fixtures/script-oracle/parsestring2list.txt");
        let min_delay = include_str!("../../../fixtures/script-oracle/mindelay.txt");
        let text = include_str!("../../../fixtures/script-oracle/timers.txt");
        let vec = include_str!("../../../fixtures/script-oracle/vec.txt");
        let json = include_str!("../../../fixtures/script-oracle/json.txt");
        let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
        let json_list =
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
        let list_edit = include_str!("../../../fixtures/script-oracle/list-edit.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let script = include_str!("../../../fixtures/script-oracle/timers.lsl");

        // The digest covers the whole recording set — this run's timers and
        // Q355's list-edit last — and the run is of this script.
        assert_eq!(
            sha256(
                format!(
                    "{defaults}{flood}{strings}{overflow}{reset}{permissions}{int}{int_kill}{parse}{min_delay}{text}{vec}{json}{json_get}{json_list}{list_edit}"
                )
                    .as_bytes()
            ),
            digest.trim()
        );

        let mut pin = None;
        let mut engine = None;
        let mut script_hash = None;
        let mut parts: Vec<Part> = Vec::new();
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", revision] => pin = Some(*revision),
                ["engine", name] => engine = Some(*name),
                ["script", hash] => script_hash = Some(*hash),
                ["section", name] => parts.push(Part::new(name)),
                _ => {
                    let part = parts
                        .last_mut()
                        .unwrap_or_else(|| panic!("a line before the first section: {line}"));
                    match words.as_slice() {
                        ["floor", value] => part.floor = Some((*value).to_string()),
                        ["armed", "interval", _, "handles", _, "wake", w @ ..] => {
                            let (interval, _) = number(&words, 2, "interval");
                            let (count, _) = number(&words, 4, "handle count");
                            let (wake_at, _) = wake(w, 0);
                            part.armed.push((interval, count, wake_at));
                        }
                        ["stopped", "interval", _, "handles", _, "wake", w @ ..] => {
                            let (interval, _) = number(&words, 2, "interval");
                            let (count, _) = number(&words, 4, "handle count");
                            let (wake_at, _) = wake(w, 0);
                            part.stopped.push((interval, count, wake_at));
                        }
                        ["step" | "deliver" | "rearm", elapsed, rest @ ..] => {
                            let elapsed: u64 = elapsed
                                .parse()
                                .unwrap_or_else(|_| panic!("an elapsed that is not a number"));
                            let at = rest
                                .iter()
                                .position(|word| *word == "ticks")
                                .unwrap_or_else(|| panic!("a step with no ticks: {line}"));
                            let (ticks, at) = number(rest, at + 1, "tick count");
                            let at = rest
                                .get(at)
                                .and_then(|word| (*word == "handles").then_some(at))
                                .unwrap_or_else(|| panic!("a step with no handle count: {line}"));
                            let (handles, at) = number(rest, at + 1, "handle count");
                            let at = rest
                                .get(at)
                                .and_then(|word| (*word == "queue").then_some(at))
                                .unwrap_or_else(|| panic!("a step with no queue: {line}"));
                            let queue_end = rest[at + 1..]
                                .iter()
                                .position(|word| *word == "wake")
                                .map(|found| at + 1 + found)
                                .unwrap_or_else(|| panic!("a step with no wake: {line}"));
                            let queue = rest[at + 1..queue_end].join(" ");
                            let (wake_at, mut at) = wake(rest, queue_end + 1);
                            let mut armed_at = None;
                            if rest.get(at).copied() == Some("armed-at") {
                                let (value, next) = number(rest, at + 1, "armed-at");
                                armed_at = Some(value as u64);
                                at = next;
                            }
                            let mut interval = None;
                            if rest.get(at).copied() == Some("interval") {
                                let (value, next) = number(rest, at + 1, "interval");
                                interval = Some(value);
                                at = next;
                            }
                            assert_eq!(
                                at,
                                rest.len(),
                                "a step line holds words after its fields: {line}"
                            );
                            part.steps.push(Step {
                                name: words[0].to_string(),
                                elapsed,
                                ticks,
                                handles,
                                queue,
                                wake: wake_at,
                                armed_at,
                                interval,
                            });
                        }
                        ["event", name, outcome] => {
                            part.events.push(format!("{name} {outcome}"));
                        }
                        ["said", rest @ ..] => part.said.push(rest.join(" ")),
                        ["queue", count] => part.queue = Some((*count).to_string()),
                        ["runstate", state] => part.runstate = Some((*state).to_string()),
                        _ => panic!("unknown line in timers.txt: {line}"),
                    }
                }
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

        // The script carries the requests the sections drive, as literals: the
        // below-floor 0.01, the 0.5 and 0.1 arms, the zero and the negative
        // that stop, and the five-second sleeps the fired timer waits inside.
        assert!(script.contains("llSetTimerEvent(0.01)"));
        assert!(script.contains("llSetTimerEvent(0.5)"));
        assert!(script.contains("llSetTimerEvent(0.1)"));
        assert!(script.contains("llSetTimerEvent(0.0)"));
        assert!(script.contains("llSetTimerEvent(-1.0)"));
        assert!(script.contains("llSleep(5.0)"));
        assert!(script.contains("timer()"));
        assert!(script.contains("llListen(7"));

        // The four sections, in the run's order.
        let names: Vec<&str> = parts.iter().map(|part| part.name.as_str()).collect();
        assert_eq!(names, ["floor", "stop", "queued", "replace"]);
        for part in &parts {
            assert!(
                part.events.iter().all(|event| !event.ends_with("dropped")),
                "section {} dropped an event",
                part.name
            );
            assert_eq!(
                part.queue.as_deref(),
                Some("0"),
                "section {} ends with a queue",
                part.name
            );
            assert_eq!(
                part.runstate.as_deref(),
                Some("Waiting"),
                "section {} does not end waiting",
                part.name
            );
        }

        // The floor: the engine holds the 0.1 s floor the shipped region runs
        // (the ini key is commented, so the code default stands), and the 0.01
        // request became it - the interval reads back 100 ms and the engine's
        // own next wake is 100 out. A raw 0.01 would tick at 10: the step at 90
        // ticks nothing. The step at the floor ticks once, and the tick's
        // delivery re-arms at the floor's interval (armed at 100, next wake
        // 200).
        let floor = &parts[0];
        assert_eq!(
            floor.step_keys(),
            [("step", 90u64), ("step", 100u64)],
            "the floor section's step lines are not exactly its two steps, in order"
        );
        assert_eq!(
            floor.floor.as_deref(),
            Some("0.1"),
            "the engine's timer floor is not 0.1 s"
        );
        assert_eq!(
            floor.armed,
            [(100, 1, Some(100))],
            "the below-floor request did not become the floor"
        );
        let before = floor.step("step", 90);
        assert_eq!(
            (
                before.ticks,
                before.handles,
                before.queue.as_str(),
                before.wake
            ),
            (0, 1, "0", Some(100)),
            "the below-floor request ticked or lost its arm before the floor"
        );
        let at_floor = floor.step("step", 100);
        assert_eq!(
            (
                at_floor.ticks,
                at_floor.handles,
                at_floor.armed_at,
                at_floor.wake
            ),
            (1, 1, Some(100), Some(200)),
            "the floor timer did not tick at the floor and re-arm at its delivery"
        );
        assert_eq!(
            floor.events,
            ["STATE_ENTRY ran", "LISTEN ran", "TIMER ran"],
            "the floor section's trace is not its start, its request and its tick"
        );
        assert_eq!(floor.said, ["entry", "floor", "tick"]);

        // The stop: zero holds the interval 0 and the negative holds its raw
        // -1000 ms - neither raised to the floor, where an engine that raised
        // either would hold 100 and tick. Both stops leave no handle and no
        // wake, and nothing ticks over twice the stopped interval; between the
        // two stops the timer is armed again, so the second stop stops a live
        // timer.
        let stop = &parts[1];
        assert_eq!(
            stop.step_keys(),
            [("step", 1000u64), ("step", 2000u64)],
            "the stop section's step lines are not exactly its two steps, in order"
        );
        assert_eq!(
            stop.armed,
            [(500, 1, Some(500)), (500, 1, Some(1500))],
            "the stop section did not arm the timer twice at 500 ms"
        );
        assert_eq!(
            stop.stopped,
            [(0, 0, None), (-1000, 0, None)],
            "zero or the negative did not stop the timer unraised"
        );
        let zero_step = stop.step("step", 1000);
        assert_eq!(
            (
                zero_step.ticks,
                zero_step.handles,
                zero_step.queue.as_str(),
                zero_step.wake
            ),
            (0, 0, "0", None),
            "the stopped timer ticked over twice its interval"
        );
        let neg_step = stop.step("step", 2000);
        assert_eq!(
            (
                neg_step.ticks,
                neg_step.handles,
                neg_step.queue.as_str(),
                neg_step.wake
            ),
            (0, 0, "0", None),
            "the stopped timer ticked after the negative request"
        );
        assert_eq!(
            stop.events,
            [
                "STATE_ENTRY ran",
                "LISTEN ran",
                "LISTEN ran",
                "LISTEN ran",
                "LISTEN ran"
            ],
            "the stop section's trace holds an event beyond its four requests"
        );
        assert_eq!(stop.said, ["entry", "half", "zero", "half", "neg"]);

        // The one queued timer: the fire at 100 leaves the handle gone and the
        // queue holding exactly one TIMER, and no second fire happens while it
        // waits (the step at 200, the fire plus the interval, still holds one).
        // The sleep's end delivers it at 5000, and the delivery is the next
        // arm: the timer is armed at 5000 - the delivery's clock reading, not
        // the fire's 100 - so the next wake is 5100. A step at 5099 ticks
        // nothing, and the step at 5100 ticks again; that tick's delivery
        // re-arms at 5100 for the wake at 5200.
        let queued = &parts[2];
        assert_eq!(
            queued.step_keys(),
            [
                ("step", 100u64),
                ("step", 200u64),
                ("deliver", 5000u64),
                ("step", 5099u64),
                ("step", 5100u64),
            ],
            "the queued section's step lines are not exactly its five lines, in order"
        );
        assert_eq!(
            queued.armed,
            [(100, 1, Some(100))],
            "the queued section did not arm the 0.1 timer"
        );
        let fire = queued.step("step", 100);
        assert_eq!(
            (fire.ticks, fire.handles, fire.queue.as_str(), fire.wake),
            (0, 0, "1 TIMER", Some(5000)),
            "the fired timer is not the one queued event with its handle gone"
        );
        let waiting = queued.step("step", 200);
        assert_eq!(
            (waiting.ticks, waiting.handles, waiting.queue.as_str()),
            (0, 0, "1 TIMER"),
            "the timer fired a second time while its event waited"
        );
        let deliver = queued.step("deliver", 5000);
        assert_eq!(
            (
                deliver.ticks,
                deliver.handles,
                deliver.queue.as_str(),
                deliver.armed_at,
                deliver.wake
            ),
            (1, 1, "0", Some(5000), Some(5100)),
            "the delivery did not run the queued timer and re-arm at its own reading"
        );
        let before = queued.step("step", 5099);
        assert_eq!(
            (
                before.ticks,
                before.handles,
                before.queue.as_str(),
                before.wake
            ),
            (1, 1, "0", Some(5100)),
            "the timer ticked before its re-armed wake"
        );
        let again = queued.step("step", 5100);
        assert_eq!(
            (again.ticks, again.handles, again.armed_at, again.wake),
            (2, 1, Some(5100), Some(5200)),
            "the re-armed timer did not tick at its wake"
        );
        assert_eq!(
            queued.events,
            [
                "STATE_ENTRY ran",
                "LISTEN ran",
                "LISTEN ran",
                "TIMER ran",
                "TIMER ran"
            ],
            "the queued section's trace is not its start, its two requests and its two ticks"
        );
        assert_eq!(queued.said, ["entry", "ten", "busy", "tick", "tick"]);

        // The replace: the fired timer waits in the queue when the busy
        // handler's own llSetTimerEvent re-arms, and the re-arm replaces it -
        // SetTimer removes any timer event already queued. At the sleep's end
        // the replaced timer has not run (no tick) and is gone from the queue;
        // the new interval (500 ms) arms from the call's clock reading, so the
        // new timer ticks at 5500 - not at the replaced one's schedule - and a
        // step at 5499 ticks nothing.
        let replace = &parts[3];
        assert_eq!(
            replace.step_keys(),
            [
                ("step", 100u64),
                ("rearm", 5000u64),
                ("step", 5499u64),
                ("step", 5500u64),
            ],
            "the replace section's step lines are not exactly its four lines, in order"
        );
        assert_eq!(
            replace.armed,
            [(100, 1, Some(100))],
            "the replace section did not arm the 0.1 timer"
        );
        let fire = replace.step("step", 100);
        assert_eq!(
            (fire.ticks, fire.handles, fire.queue.as_str(), fire.wake),
            (0, 0, "1 TIMER", Some(5000)),
            "the fired timer is not the one queued event with its handle gone"
        );
        let rearm = replace.step("rearm", 5000);
        assert_eq!(
            (
                rearm.ticks,
                rearm.handles,
                rearm.queue.as_str(),
                rearm.armed_at,
                rearm.wake,
                rearm.interval
            ),
            (0, 1, "0", Some(5000), Some(5500), Some(500)),
            "the re-arm did not replace the queued timer with the new interval"
        );
        let before = replace.step("step", 5499);
        assert_eq!(
            (
                before.ticks,
                before.handles,
                before.queue.as_str(),
                before.wake
            ),
            (0, 1, "0", Some(5500)),
            "the new timer ticked before its wake"
        );
        let again = replace.step("step", 5500);
        assert_eq!(
            (again.ticks, again.handles, again.armed_at, again.wake),
            (1, 1, Some(5500), Some(6000)),
            "the new timer did not tick at its wake and re-arm"
        );
        assert_eq!(
            replace.events,
            ["STATE_ENTRY ran", "LISTEN ran", "LISTEN ran", "TIMER ran"],
            "the replace section's trace is not its start, its two requests and the new timer's tick: the replaced timer ran"
        );
        assert_eq!(replace.said, ["entry", "ten", "busy", "rearmed", "tick"]);
    }
}

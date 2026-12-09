// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.19h permission-grant recording and the match against it.
//!
//! `fixtures/script-oracle/permissions.txt` is written by `tools/script-oracle`
//! (P4.19): a real Phlox engine at the pin ran a script that calls
//! `llTakeControls` twice - once with the mask empty, and once after the owner
//! answered the pin's `llRequestPermissions` question with the bit asked for.
//! The file carries both layers of that one run: the denial the pin shouted on
//! DEBUG_CHANNEL with the question and answer beside it, and the Control record
//! the proceeded call writes.
//!
//! P4.12 (Q246) implements the permission grants against this file, and its
//! expected values are the recording. The test below matches the file now:
//! the digest covers it, the script hash ties it to `permissions.lsl`, the
//! two events ran in order, the script's own mask reads are the empty mask
//! and the granted one, the denial is the pin's text on DEBUG_CHANNEL and
//! nothing else left channel 0, the question asked the bit and the answer
//! granted it, and the proceeded call left the Control record. That match
//! is the recording side of the acceptance.
//!
//! The acceptance check itself — the same source run on Ferroan's bound
//! engine, with the run compared to this file, the denial text included
//! (the Phase 4 plan's section 4) — is the pass rule of P4.12 (Q246), the
//! row that implements the grants: the manager took that decision in #513,
//! the P4.19h row records the C# side, and "the Rust match against that
//! file, including that text, is the pass rule of P4.12" (TASKS.md P4.19h
//! and P4.12). Q246 lands that check: the engine session in
//! `executor.rs` and `executor.cpp` implements `llGetPermissions`,
//! `llTakeControls` and `llRequestPermissions` (beside `llGetOwner` and the
//! session's say) against the pin's grant flow, the request-time revoke of
//! take-controls included (3354-3357), and
//! `the_permission_run_matches_the_p4_19h_recording` below runs
//! `permissions.lsl` on that session through the real script thread and
//! compares the run with this file field for field. The expected values are
//! the recording, not the C# lines the plan cites.
//!
//! What the session does not carry is the region's half of the pin's flow:
//! the granter's presence and child-agent check, the controls registration,
//! the parcel check, implicit grants for sitters and attachments, the absent
//! and muted granter, the lifecycle branch a zero-agent or zero-mask request
//! takes (the pin ends every permission and posts `run_time_permissions` 0,
//! 3345-3352 — the request itself asks nothing in the session for either,
//! which is the boundary the zero-mask and zero-agent tests pin), and the
//! instance lifecycle — those belong to the region wiring that carries the
//! dialog packet, the follow-on the P4.12 row names. Saving the granter and
//! the mask is P4.13d. The recording the run is matched against stays Q264's
//! (P4.19h), verified byte-identical at the pin; docs/found/Q246.md records
//! this row's evidence.

#![cfg(test)]

mod tests {
    use crate::{
        PERMS_EVENTS, PERMS_KEY_BYTES, PERMS_SAYS, PERMS_SESSIONS, PERMS_SLICES, ScheduleError,
        ScriptThread,
    };

    /// The keys the recording's prim and owner carry. The run test opens its
    /// session with the same keys, so the question's task is the recording's.
    const TEST_TASK: &str = "00000000-0000-0000-0000-000000001111";
    const TEST_OWNER: &str = "00000000-0000-0000-0000-000000002222";

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// A canonical UUID string: the shape a key has in the recording.
    fn looks_like_key(text: &str) -> bool {
        let bytes = text.as_bytes();
        bytes.len() == 36
            && bytes.iter().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => *b == b'-',
                _ => b.is_ascii_hexdigit(),
            })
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

    /// P4.19h's permission-grant recording against the row: the denial with
    /// the mask empty, the question and answer, and the call proceeding with
    /// the bit set. The expected values are the recording; the row names the
    /// denial text, the empty-mask denial and the granted call.
    #[test]
    fn the_permission_recording_matches_the_p4_19h_row() {
        let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
        let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
        let strings = include_str!("../../../fixtures/script-oracle/strings.txt");
        let overflow = include_str!("../../../fixtures/script-oracle/overflow.txt");
        let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
        let text = include_str!("../../../fixtures/script-oracle/permissions.txt");
        let int = include_str!("../../../fixtures/script-oracle/int.txt");
        let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
        let parse = include_str!("../../../fixtures/script-oracle/parsestring2list.txt");
        let min_delay = include_str!("../../../fixtures/script-oracle/mindelay.txt");
        let timers = include_str!("../../../fixtures/script-oracle/timers.txt");
        let vec = include_str!("../../../fixtures/script-oracle/vec.txt");
        let json = include_str!("../../../fixtures/script-oracle/json.txt");
        let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
        let json_list =
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
        let service = include_str!("../../../fixtures/script-oracle/service.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let script = include_str!("../../../fixtures/script-oracle/permissions.lsl");

        // The digest covers the whole recording set — default, flood,
        // strings, overflow, reset, permissions, int, int-kill,
        // parsestring2list, mindelay, timers, vec, the three json
        // recordings and P4.19n's service-call recording, joined in
        // that order — and the run is of this script.
        assert_eq!(
            sha256(
                format!(
                    "{defaults}{flood}{strings}{overflow}{reset}{text}{int}{int_kill}{parse}{min_delay}{timers}{vec}{json}{json_get}{json_list}{service}"
                )
                .as_bytes()
            ),
            digest.trim()
        );

        let mut pin = None;
        let mut engine = None;
        let mut script_hash = None;
        let mut prim = None;
        let mut granter = None;
        let mut events: Vec<String> = Vec::new();
        let mut said: Vec<(i64, String)> = Vec::new();
        let mut question: Option<(&str, i64)> = None;
        let mut answer: Option<i64> = None;
        let mut controls = None;
        let mut queue = None;
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", revision] => pin = Some(*revision),
                ["engine", name] => engine = Some(*name),
                ["script", hash] => script_hash = Some(*hash),
                ["prim", "Prim", source, "owner", owner, "at", ..] => {
                    prim = Some((*source, *owner))
                }
                ["granter", who, "at", ..] => granter = Some(*who),
                ["event", name, outcome] => events.push(format!("{name} {outcome}")),
                ["said", channel, hex] => said.push((
                    channel.parse().unwrap(),
                    String::from_utf8(hex_bytes(hex)).unwrap(),
                )),
                ["question", task, mask] => question = Some((*task, mask.parse().unwrap())),
                ["answer", mask] => answer = Some(mask.parse().unwrap()),
                ["controls", taken, accept, pass_on] => {
                    controls = Some((
                        taken.parse::<i64>().unwrap(),
                        accept.parse::<i64>().unwrap(),
                        pass_on.parse::<i64>().unwrap(),
                    ))
                }
                ["queue", left] => queue = Some(*left),
                _ => panic!("unknown line in permissions.txt: {line}"),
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

        // The script asks its owner for the take-controls bit and calls
        // llTakeControls; the granter recorded is that owner.
        assert!(script.contains("llRequestPermissions(llGetOwner()"));
        assert!(script.contains("llTakeControls(CONTROL_LBUTTON, TRUE, FALSE)"));
        let (source, owner) = prim.expect("the recording names no prim");
        assert!(looks_like_key(source), "the prim id is not a key: {source}");
        assert!(looks_like_key(owner), "the owner id is not a key: {owner}");
        assert_eq!(
            granter.expect("the recording names no granter"),
            owner,
            "the grant is not from the owner the script asked"
        );

        // The request ran and the answer's event ran, in that order.
        assert_eq!(events, ["STATE_ENTRY ran", "RUN_TIME_PERMISSIONS ran"]);

        // The script's own reads: the empty mask before the call, and the
        // granted mask the event carried.
        assert_eq!(said.len(), 3, "the script said more than the two handlers");
        assert_eq!(said[0], (0, "mask 0".to_owned()));
        assert_eq!(said[2], (0, "grant 4".to_owned()));
        let granted_read: i64 = said[2].1.strip_prefix("grant ").unwrap().parse().unwrap();
        assert_eq!(granted_read, 4);

        // The denial: the pin's text on DEBUG_CHANNEL, not on local chat, the
        // one line that is not the script's, between the empty-mask read and
        // the grant. There is no second denial after the bit is set.
        assert_eq!(said[1].0, 2147483647, "the denial is not on DEBUG_CHANNEL");
        assert_eq!(
            said[1].1,
            "Script error: llTakeControls: PERMISSION_TAKE_CONTROLS not granted."
        );
        assert_eq!(
            said.iter().filter(|(channel, _)| *channel != 0).count(),
            1,
            "the recording holds more than the one denial"
        );

        // The pin asked the prim's owner for the bit, the answer granted it,
        // and the script read the same mask back.
        let (task, asked) = question.expect("the pin asked no question");
        assert_eq!(task, source, "the question is not the prim's");
        assert_eq!(asked, 4, "the question did not ask the take-controls bit");
        assert_eq!(answer, Some(4), "the answer did not grant the bit");

        // The proceeded call left the Control record it writes: controls,
        // accept and pass_on, as the script called them.
        assert_eq!(controls, Some((268435456, 1, 0)));

        assert_eq!(queue, Some("0"), "the script's queue is not empty");
    }

    /// What the recording's run lines say, in the shapes the run compares.
    struct Recording {
        script_hash: String,
        source: String,
        owner: String,
        granter: String,
        events: Vec<(String, bool)>,
        says: Vec<(i32, Vec<u8>)>,
        question: (String, i32),
        answer: i32,
        controls: (i32, i32, i32),
        queue: usize,
    }

    /// Parse the recording's run lines. The header lines the recording-side
    /// test checks are skipped; every run line is taken, and an event that
    /// did not run is refused here so a run compare cannot pass on a recording
    /// whose event the scheduler dropped.
    fn parse_recording(text: &str) -> Recording {
        let mut rec = Recording {
            script_hash: String::new(),
            source: String::new(),
            owner: String::new(),
            granter: String::new(),
            events: Vec::new(),
            says: Vec::new(),
            question: (String::new(), 0),
            answer: 0,
            controls: (0, 0, 0),
            queue: 0,
        };
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["script", hash] => rec.script_hash = (*hash).to_owned(),
                ["prim", "Prim", source, "owner", owner, "at", ..] => {
                    rec.source = (*source).to_owned();
                    rec.owner = (*owner).to_owned();
                }
                ["granter", who, "at", ..] => rec.granter = (*who).to_owned(),
                ["event", name, "ran"] => rec.events.push(((*name).to_owned(), true)),
                ["said", channel, hex] => rec.says.push((channel.parse().unwrap(), hex_bytes(hex))),
                ["question", task, mask] => {
                    rec.question = ((*task).to_owned(), mask.parse().unwrap())
                }
                ["answer", mask] => rec.answer = mask.parse().unwrap(),
                ["controls", taken, accept, pass_on] => {
                    rec.controls = (
                        taken.parse().unwrap(),
                        accept.parse().unwrap(),
                        pass_on.parse().unwrap(),
                    )
                }
                ["queue", left] => rec.queue = left.parse().unwrap(),
                ["pin", ..] | ["engine", ..] => {}
                _ => panic!("unknown line in permissions.txt: {line}"),
            }
        }
        rec
    }

    /// The two budget tests read the same diag counter, and the tests run in
    /// parallel threads; this serializes them so each one's delta is its own.
    static BUDGET_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// How many times the dispatch-slice budget (`script.perms-slices`) has
    /// refused, read from the diag counters. Only the two budget tests drive
    /// the budget out, and `BUDGET_LOCK` keeps their deltas apart.
    fn slices_refusals() -> u64 {
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| {
                let rest = line.strip_prefix(
                    "ferroan_limit_hits_total{limit=\"script.perms-slices\",action=\"refuse\"} ",
                )?;
                rest.trim().parse().ok()
            })
            .unwrap_or(0)
    }

    /// How many times the session log's chat cut has truncated, read from the
    /// diag counters (`script.chat-bytes`, the pin's bound, reported from the
    /// readout). Only the chat-cut test drives the bound in this crate, so
    /// its delta is its own without a lock.
    fn chat_cut_reports() -> u64 {
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| {
                let rest = line.strip_prefix(
                    "ferroan_limit_hits_total{limit=\"script.chat-bytes\",action=\"truncate\"} ",
                )?;
                rest.trim().parse().ok()
            })
            .unwrap_or(0)
    }

    /// The row's pass: `permissions.lsl` runs on Ferroan's bound engine
    /// through the real script thread, and the run matches the P4.19h
    /// recording field for field — the events in order, the script's two
    /// says and the pin's denial with its text, the question and the answer,
    /// the Control record the proceeded call writes, and the empty queue.
    /// The expected values are the recording, not the C# lines.
    #[test]
    fn the_permission_run_matches_the_p4_19h_recording() {
        let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
        let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
        let strings = include_str!("../../../fixtures/script-oracle/strings.txt");
        let overflow = include_str!("../../../fixtures/script-oracle/overflow.txt");
        let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
        let text = include_str!("../../../fixtures/script-oracle/permissions.txt");
        let int = include_str!("../../../fixtures/script-oracle/int.txt");
        let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
        let parse = include_str!("../../../fixtures/script-oracle/parsestring2list.txt");
        let min_delay = include_str!("../../../fixtures/script-oracle/mindelay.txt");
        let timers = include_str!("../../../fixtures/script-oracle/timers.txt");
        let vec = include_str!("../../../fixtures/script-oracle/vec.txt");
        let json = include_str!("../../../fixtures/script-oracle/json.txt");
        let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
        let json_list =
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
        let service = include_str!("../../../fixtures/script-oracle/service.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let script = include_str!("../../../fixtures/script-oracle/permissions.lsl");

        // The recording is the file the digest covers, and its script line is
        // this source: the run is matched against Q264's recording, not a copy.
        // The digest joins the sixteen recordings in the set's order
        // (Q341's strings and overflow, Q263's reset, Q336's int and
        // int-kill, Q362's parsestring2list, Q262's mindelay, Q258's
        // timers, Q337's vec, Q360's json and P4.19n's service-call
        // recordings joined as they landed).
        assert_eq!(
            sha256(
                format!(
                    "{defaults}{flood}{strings}{overflow}{reset}{text}{int}{int_kill}{parse}{min_delay}{timers}{vec}{json}{json_get}{json_list}{service}"
                )
                .as_bytes()
            ),
            digest.trim()
        );
        let rec = parse_recording(text);
        assert_eq!(rec.script_hash, sha256(script.as_bytes()));
        assert_eq!(
            rec.source, TEST_TASK,
            "the recording's prim is not the test key"
        );
        assert_eq!(
            rec.owner, TEST_OWNER,
            "the recording's owner is not the test key"
        );

        // The recorder's flow: the answer grants exactly the bit asked, and
        // the granter recorded is the owner the script asked.
        assert_eq!(rec.answer, rec.question.1);
        assert_eq!(rec.granter, rec.owner);

        let mut thread = ScriptThread::start().unwrap();

        // The open runs `state_entry`: the empty-mask read, the refused call's
        // denial on DEBUG_CHANNEL, and the question to the prim's owner. The
        // grant has not happened, so no Control record and no granter yet.
        let first = thread
            .open_permissions(1, script.as_bytes(), TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(first.events, vec![("STATE_ENTRY".to_owned(), true)]);
        assert_eq!(first.says.len(), 2, "state_entry did not say exactly twice");
        assert_eq!(first.says[0].channel, rec.says[0].0);
        assert_eq!(first.says[0].message, rec.says[0].1);
        assert_eq!(first.says[1].channel, rec.says[1].0);
        assert_eq!(first.says[1].message, rec.says[1].1);
        assert_eq!(
            first.question,
            Some((rec.source.clone(), rec.question.1)),
            "the open did not ask the recording's question"
        );
        assert_eq!(
            first.controls, None,
            "the refused call left a Control record"
        );
        assert_eq!(first.granter, None, "the grant has not been answered yet");
        assert_eq!(first.mask, 0);
        assert_eq!(first.queue, 0);
        assert_eq!((first.dropped_says, first.dropped_events), (0, 0));

        // The answer: the granter the pin noted, the grant masked to what was
        // asked, and `run_time_permissions` with the granted mask. The run
        // now holds the whole recording.
        let second = thread
            .answer_permissions(1, &rec.granter, rec.answer)
            .unwrap();
        assert_eq!(
            second.events, rec.events,
            "the events are not the recording's"
        );
        assert_eq!(second.says.len(), rec.says.len());
        for (run, recorded) in second.says.iter().zip(&rec.says) {
            assert_eq!(run.channel, recorded.0);
            assert_eq!(run.message, recorded.1);
        }
        assert_eq!(second.question, Some((rec.source.clone(), rec.question.1)));
        assert_eq!(
            second.controls,
            Some(rec.controls),
            "the proceeded call did not leave the recording's Control record"
        );
        assert_eq!(second.granter, Some(rec.granter.clone()));
        assert_eq!(
            second.mask, rec.answer,
            "the session's mask is not the grant"
        );
        assert_eq!(second.queue, rec.queue);
        assert_eq!((second.dropped_says, second.dropped_events), (0, 0));
        // The recording's says stay inside the pin's chat bound, so the run
        // cut nothing: the field the bound tests drive is empty here.
        assert!(first.cut_says.is_empty(), "the open cut a recorded say");
        assert!(second.cut_says.is_empty(), "the answer cut a recorded say");

        assert!(thread.close_permissions(1).unwrap());
        thread.stop().unwrap();
    }

    /// The say log is bounded: a session whose script says past the cap keeps
    /// [`PERMS_SAYS`] says, in order, and reports the drops once — the answer's
    /// readout reports none again, as the counters drain at every readout.
    #[test]
    fn the_permission_say_log_stops_at_the_bound_and_reports_the_drop() {
        // The engine's LSL dialect takes the for's init as an expression, so
        // the loop variable is declared before the loop.
        let script = br#"default {
    state_entry() {
        integer i;
        for (i = 0; i < 70; i = i + 1) llSay(0, (string)i);
        llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS);
    }
}"#;
        let mut thread = ScriptThread::start().unwrap();
        let first = thread
            .open_permissions(2, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(first.says.len(), PERMS_SAYS as usize);
        assert_eq!(first.dropped_says, 70 - PERMS_SAYS);
        assert_eq!(first.dropped_events, 0);
        for (index, say) in first.says.iter().enumerate() {
            assert_eq!(say.channel, 0);
            assert_eq!(say.message, format!("{index}").as_bytes());
        }
        // The answer's readout reports no drop again: the open's readout
        // drained the counters. This script holds no handler, so the pin's
        // drop of an event no handler takes is the event line the log keeps.
        let second = thread.answer_permissions(2, TEST_OWNER, 4).unwrap();
        assert_eq!(second.dropped_says, 0);
        assert_eq!(second.says.len(), PERMS_SAYS as usize);
        assert_eq!(
            second.events,
            vec![
                ("STATE_ENTRY".to_owned(), true),
                ("RUN_TIME_PERMISSIONS".to_owned(), false),
            ]
        );
        thread.stop().unwrap();
    }

    /// The thread bounds the sessions it holds: the sixty-fifth open is
    /// refused with [`ScheduleError::Perms`] before the engine opens one, and
    /// closing an open session frees its slot for the next.
    #[test]
    fn the_permission_session_bound_refuses_the_sixty_fifth() {
        let script = b"default { state_entry() { llSay(0, \"x\"); } }";
        let mut thread = ScriptThread::start().unwrap();
        for id in 1..=PERMS_SESSIONS as u64 {
            thread
                .open_permissions(id, script, TEST_TASK, TEST_OWNER)
                .unwrap_or_else(|err| panic!("session {id} was refused: {err}"));
        }
        match thread.open_permissions(PERMS_SESSIONS as u64 + 1, script, TEST_TASK, TEST_OWNER) {
            Err(ScheduleError::Perms) => {}
            other => panic!("the sixty-fifth session was not refused: {other:?}"),
        }
        assert!(thread.close_permissions(1).unwrap());
        thread
            .open_permissions(PERMS_SESSIONS as u64 + 1, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        thread.stop().unwrap();
    }

    /// The session bounds are the documented literals: LIMITS.md lists
    /// `script.perms-sessions` 64, `script.perms-says` 64,
    /// `script.perms-events` 64, `script.perms-key` 64 and
    /// `script.perms-slices` 8. The engine's header carries the same numbers
    /// for the four the engine applies (`FERROAN_PERMS_*` in
    /// `ferroan_executor.h`); the session count is the thread's own. The
    /// bound tests derive their expectations from these constants, so a
    /// constant that drifted from its row would leave them green; this test
    /// is the pin. The chat cut's 1024 is pinned behaviorally instead: the
    /// chat-cut test's fixture says are 1025 bytes, so a bound past 1024
    /// cuts nothing and a smaller one cuts the fixtures' kept text.
    #[test]
    fn the_session_bounds_are_the_documented_literals() {
        assert_eq!(PERMS_SESSIONS, 64);
        assert_eq!(PERMS_SAYS, 64);
        assert_eq!(PERMS_EVENTS, 64);
        assert_eq!(PERMS_KEY_BYTES, 64);
        assert_eq!(PERMS_SLICES, 8);
    }

    /// The thread's two session guards: an id it already holds is refused,
    /// and an answer to an id it does not hold — never opened or closed — is
    /// refused as one for a session that is not open.
    #[test]
    fn the_thread_refuses_a_duplicate_id_and_an_answer_to_a_closed_session() {
        let script = b"default { state_entry() { llSay(0, \"x\"); } }";
        let mut thread = ScriptThread::start().unwrap();
        thread
            .open_permissions(15, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        let err = thread
            .open_permissions(15, script, TEST_TASK, TEST_OWNER)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "script is already open");
        let err = thread
            .answer_permissions(99, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "script is not open");
        assert!(thread.close_permissions(15).unwrap());
        let err = thread
            .answer_permissions(15, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "script is not open");
        thread.stop().unwrap();
    }

    /// A `run_time_permissions` that does not finish inside the dispatch's
    /// slices seals the session: the handler is mid-run, and a later answer
    /// must not dispatch on top of an unfinished handler. The handler never
    /// returns, so the true preemption path runs - every slice's run window
    /// expires and the handler comes back preempted eight times. (The loop
    /// variable is declared before the loop: the engine's grammar takes no
    /// declaration in a for initializer.)
    #[test]
    fn a_run_time_permissions_that_does_not_finish_seals_the_session() {
        // A failure in one budget test must not poison the other's
        // diagnostics: recover the lock and let each test report its own.
        let _budget = BUDGET_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let script = b"default {
    state_entry() { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) {
        integer i = 0;
        while (1) { i = i + 1; }
    }
}";
        let mut thread = ScriptThread::start().unwrap();
        thread
            .open_permissions(14, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        let before = slices_refusals();
        let err = thread
            .answer_permissions(14, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "run_time_permissions did not finish");
        // The budget ran out, and the bound reports on its own id.
        assert_eq!(slices_refusals(), before + 1);
        // The session is sealed: the second answer is refused without
        // dispatching on the unfinished handler, and the seal does not
        // report the budget a second time.
        let err = thread
            .answer_permissions(14, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert_eq!(
            err,
            "the session's last run_time_permissions did not finish"
        );
        assert_eq!(slices_refusals(), before + 1);
        assert!(thread.close_permissions(14).unwrap());
        thread.stop().unwrap();
    }

    /// The open phase's drive takes the same slice budget: a `state_entry`
    /// that never returns fails the open with its own reason, and the bound
    /// reports on its own id. The failed open leaves no session behind, so
    /// the id is free again.
    #[test]
    fn a_state_entry_that_does_not_finish_fails_the_open_and_reports_the_budget() {
        // A failure in one budget test must not poison the other's
        // diagnostics: recover the lock and let each test report its own.
        let _budget = BUDGET_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let script = b"default {
    state_entry() { integer i = 0; while (1) { i = i + 1; } }
}";
        let mut thread = ScriptThread::start().unwrap();
        let before = slices_refusals();
        let err = thread
            .open_permissions(15, script, TEST_TASK, TEST_OWNER)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "state_entry did not finish");
        assert_eq!(slices_refusals(), before + 1);
        thread
            .open_permissions(
                15,
                b"default { state_entry() { llSay(0, \"x\"); } }",
                TEST_TASK,
                TEST_OWNER,
            )
            .unwrap();
        assert!(thread.close_permissions(15).unwrap());
        thread.stop().unwrap();
    }

    /// A `run_time_permissions` that faults returns the engine's fault text,
    /// and the fault does not seal: the engine destroys and resets the
    /// handler thread on every fault return (Script.cpp `destroyHandlerThread`
    /// runs `lua_resetthread`, and the handler is no longer active), so
    /// nothing carries a half-run handler into a later dispatch. The spent
    /// question, not any seal, is what refuses the next answer: a sealed
    /// session would answer with the seal's own text. The faulting call is an
    /// unregistered builtin, which the session environment faults on with its
    /// generic runtime-error text.
    #[test]
    fn a_faulted_run_time_permissions_spends_the_question_without_sealing() {
        let script = b"default {
    state_entry() { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) { llSleep(100.0); }
}";
        let mut thread = ScriptThread::start().unwrap();
        thread
            .open_permissions(16, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        let err = thread
            .answer_permissions(16, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "runtime error");
        let err = thread
            .answer_permissions(16, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert_eq!(err, "no question is pending");
        assert!(thread.close_permissions(16).unwrap());
        thread.stop().unwrap();
    }

    /// The host-supplied key is bounded before it is copied: a task key past
    /// [`PERMS_KEY_BYTES`] is refused with the Rust-side reason — the shim's
    /// own rejection text is different, so the equality pins the refusal to
    /// the bound that reports on `script.perms-key`.
    #[test]
    fn the_session_key_bound_refuses_a_long_key() {
        let long_key = "a".repeat(PERMS_KEY_BYTES + 1);
        let script = b"default { state_entry() { llSay(0, \"x\"); } }";
        let mut thread = ScriptThread::start().unwrap();
        let err = thread
            .open_permissions(8, script, &long_key, TEST_OWNER)
            .unwrap_err()
            .to_string();
        assert_eq!(
            err, "a permission session key is too long",
            "the refusal is not the bound's: {err}"
        );
        // The session was never opened, so the bound left no session behind.
        assert!(!thread.close_permissions(8).unwrap());
        thread.stop().unwrap();
    }

    /// The pin's answer path masks the grant to what was asked and forgets
    /// the Control record when the answer carries no take-controls bit
    /// (`handleScriptAnswer`, LSLSystemAPI.cs 3313-3320: "extra bits in the
    /// answer are not a grant"; `EndPermissions` with `forgetControls`). The
    /// script asks PERMISSION_TAKE_CONTROLS (4); the first answer carries
    /// PERMISSION_ATTACH (32) beside it, which is not a grant, and the second
    /// answer carries neither.
    #[test]
    fn the_answer_is_masked_to_the_request_and_controls_are_forgotten_without_the_bit() {
        let script = b"default {
    state_entry() { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) {
        llSay(0, (string)mask);
        if (mask != 0) {
            llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);
            llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS);
        }
    }
}";
        let mut thread = ScriptThread::start().unwrap();
        let first = thread
            .open_permissions(9, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(first.says.len(), 0);
        assert_eq!(first.question, Some((TEST_TASK.to_owned(), 4)));

        // The answer carries the asked bit and an unasked one: the grant is
        // the asked subset only, the take-controls call proceeds, and the
        // handler reads the masked grant.
        let granted = thread.answer_permissions(9, TEST_OWNER, 4 | 32).unwrap();
        assert_eq!(granted.mask, 4, "the grant is not the asked subset");
        assert_eq!(granted.says.len(), 1);
        assert_eq!(granted.says[0].channel, 0);
        assert_eq!(granted.says[0].message, "4".as_bytes());
        assert_eq!(granted.controls, Some((268435456, 1, 0)));
        assert_eq!(granted.granter, Some(TEST_OWNER.to_owned()));
        assert_eq!(
            granted.events,
            vec![
                ("STATE_ENTRY".to_owned(), true),
                ("RUN_TIME_PERMISSIONS".to_owned(), true),
            ]
        );
        assert_eq!(granted.queue, 0);
        assert_eq!((granted.dropped_says, granted.dropped_events), (0, 0));

        // The second answer carries neither bit: the grant is zero, the
        // Control record is forgotten, the noted granter is cleared, and the
        // event still runs with the zero mask.
        let second = thread.answer_permissions(9, TEST_OWNER, 0).unwrap();
        assert_eq!(second.mask, 0);
        assert_eq!(
            second.controls, None,
            "the Control record was not forgotten"
        );
        assert_eq!(second.granter, None, "the noted granter was not cleared");
        assert_eq!(second.says.len(), 2);
        assert_eq!(second.says[0].message, "4".as_bytes());
        assert_eq!(second.says[1].message, "0".as_bytes());
        assert_eq!(
            second.events,
            vec![
                ("STATE_ENTRY".to_owned(), true),
                ("RUN_TIME_PERMISSIONS".to_owned(), true),
                ("RUN_TIME_PERMISSIONS".to_owned(), true),
            ]
        );
        assert_eq!(second.question, Some((TEST_TASK.to_owned(), 4)));
        assert_eq!((second.dropped_says, second.dropped_events), (0, 0));
        thread.close_permissions(9).unwrap();
        thread.stop().unwrap();
    }

    /// The pin's agent gate (`llRequestPermissions`, LSLSystemAPI.cs 3325,
    /// the `UUID.TryParse`): the agent must be a UUID - 32 hex digits or the
    /// canonical 36 - in either form, and anything else asks nothing; a UUID
    /// that is zero takes the zero branch (3345) and asks nothing too, which
    /// `a_zero_agent_request_asks_nothing` pins. The VM converts a string
    /// argument to the declared key parameter at the call, so these literals
    /// reach the gate as keys holding the script's own bytes, which is what
    /// the gate checks; the recording's script asks with `llGetOwner`'s key.
    #[test]
    fn the_agent_gate_asks_only_for_a_key_or_a_uuid_string() {
        let refuse = br#"default {
    state_entry() { llRequestPermissions("not-a-uuid", PERMISSION_TAKE_CONTROLS); }
}"#;
        // The 32-hex sample is a non-zero UUID: the all-zeros form is the
        // pin's zero branch, not the gate's parse proof.
        let hex32 = br#"default {
    state_entry() { llRequestPermissions("00000000000000000000000000001111", PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) { llSay(0, (string)mask); }
}"#;
        let canonical = br#"default {
    state_entry() { llRequestPermissions("00000000-0000-0000-0000-000000001111", PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) { llSay(0, (string)mask); }
}"#;
        let mut thread = ScriptThread::start().unwrap();

        // A string that is not a UUID asks nothing: no question line, and the
        // answer is refused as one for a question no longer waiting.
        let refused = thread
            .open_permissions(10, refuse, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(refused.question, None, "a non-UUID agent asked a question");
        let err = thread
            .answer_permissions(10, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no question is pending"), "{err}");

        // The non-zero 32-hex shape parses: the question is asked and the
        // answer runs.
        let asked = thread
            .open_permissions(11, hex32, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(asked.question, Some((TEST_TASK.to_owned(), 4)));
        let ran = thread.answer_permissions(11, TEST_OWNER, 4).unwrap();
        assert_eq!(ran.mask, 4);
        assert_eq!(ran.says.len(), 1);
        assert_eq!(ran.says[0].message, "4".as_bytes());

        // The canonical 36 shape parses the same way.
        let asked = thread
            .open_permissions(12, canonical, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(asked.question, Some((TEST_TASK.to_owned(), 4)));
        let ran = thread.answer_permissions(12, TEST_OWNER, 4).unwrap();
        assert_eq!(ran.mask, 4);
        assert_eq!(ran.says.len(), 1);
        assert_eq!(ran.says[0].message, "4".as_bytes());

        thread.close_permissions(10).unwrap();
        thread.close_permissions(11).unwrap();
        thread.close_permissions(12).unwrap();
        thread.stop().unwrap();
    }

    /// A 36-character text is not a UUID value unless it is the canonical
    /// shape, and this pins the refusal on the one path where such a text
    /// reaches the parse unwrapped: the host's granter text, which
    /// `granter_is_agent` hands to the same parser with no engine
    /// compression in front of it. A script's 36-hex literal is the other
    /// story: the engine's strict parse skips four positions without
    /// checking they are dashes (llsl.cpp `parse_uuid_str`), so a dash-free
    /// all-hex 36-character literal arrives as a compressed key holding the
    /// UUID the engine itself parsed, and the gate takes those bytes - the
    /// engine's own behaviour, which this row documents rather than changes.
    ///
    /// The granter here is the owner's 32 digits followed by four more hex
    /// characters: 36 long, no dashes, not the canonical shape, so not a
    /// UUID value - the next request from the owner finds a different
    /// granter, and the revoke drops the mask, the Control record and the
    /// granter. A parser that truncated the digit count instead of refusing
    /// it would pack the owner's bytes from the first 32 digits and read
    /// this granter as the asking agent, and the test is red under that.
    /// The count refusal must also come before the byte index: the count
    /// runs to 36 on this text, and an index taken from it writes two bytes
    /// past the 16-byte value - the self-review's first pass at `19ca042d`
    /// found that overflow, and the early refusal is the fix.
    #[test]
    fn an_overlong_granter_text_is_not_the_asking_agent() {
        // The owner's 32 hex digits plus four more: 36 long, no dashes.
        const PACKED: &str = "00000000000000000000000000002222aaaa";
        let reasking = br#"default {
    state_entry() { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) {
        llSay(0, (string)mask);
        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);
        llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS);
    }
}"#;
        let mut thread = ScriptThread::start().unwrap();
        let run = thread
            .open_permissions(21, reasking, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(run.question, Some((TEST_TASK.to_owned(), 4)));

        // The grant applies and the script takes the controls; then the
        // script asks again from the owner, and the host's granter text -
        // not a UUID value - is a different granter, so the revoke drops
        // the mask, the Control record and the granter with it.
        let run = thread.answer_permissions(21, PACKED, 4).unwrap();
        assert_eq!(run.says.len(), 1);
        assert_eq!(run.says[0].message, "4".as_bytes());
        assert_eq!(
            run.mask, 0,
            "the overlong granter was taken for the asking agent"
        );
        assert_eq!(run.controls, None, "the Control record survived");
        assert_eq!(run.granter, None, "the overlong granter was kept");
        assert_eq!(run.question, Some((TEST_TASK.to_owned(), 4)));
        thread.close_permissions(21).unwrap();
        thread.stop().unwrap();
    }

    /// A zero-mask request asks nothing in the session. The pin's zero-agent
    /// and zero-mask lifecycle branch (LSLSystemAPI.cs 3345-3352: ends every
    /// permission and posts `run_time_permissions` 0) belongs to the region
    /// wiring that carries the dialog packet, and the recording does not
    /// exercise it; the test pins the session's boundary — no question, and an
    /// answer refused.
    #[test]
    fn a_zero_mask_request_asks_nothing() {
        let script = b"default {
    state_entry() { llRequestPermissions(llGetOwner(), 0); }
}";
        let mut thread = ScriptThread::start().unwrap();
        let run = thread
            .open_permissions(13, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(run.question, None, "a zero-mask request asked a question");
        assert_eq!(run.says.len(), 0);
        assert_eq!(run.events, vec![("STATE_ENTRY".to_owned(), true)]);
        let err = thread
            .answer_permissions(13, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert!(err.contains("no question is pending"), "{err}");
        thread.close_permissions(13).unwrap();
        thread.stop().unwrap();
    }

    /// A zero-agent request asks nothing, the same boundary a zero mask takes.
    /// The pin's parse succeeds on the zero UUID - `UUID.TryParse` takes every
    /// gated shape - and the zero branch then ends every permission and posts
    /// `run_time_permissions` 0 without asking (`llRequestPermissions`,
    /// LSLSystemAPI.cs 3345-3352: `agentID == UUID.Zero || perm == 0`). The
    /// lifecycle half of that branch belongs to the region wiring, as the
    /// module doc records; the session's half is the ask-nothing boundary, in
    /// both forms the zero agent arrives as: the 32-hex text the gate scans,
    /// and the canonical 36 the engine compresses into its own parsed zero.
    #[test]
    fn a_zero_agent_request_asks_nothing() {
        let hex32_zero = br#"default {
    state_entry() { llRequestPermissions("00000000000000000000000000000000", PERMISSION_TAKE_CONTROLS); }
}"#;
        let canonical_zero = br#"default {
    state_entry() { llRequestPermissions("00000000-0000-0000-0000-000000000000", PERMISSION_TAKE_CONTROLS); }
}"#;
        let mut thread = ScriptThread::start().unwrap();
        for (id, script) in [
            (17u64, hex32_zero.as_slice()),
            (18, canonical_zero.as_slice()),
        ] {
            let run = thread
                .open_permissions(id, script, TEST_TASK, TEST_OWNER)
                .unwrap();
            assert_eq!(
                run.question, None,
                "a zero-agent request asked a question (session {id})"
            );
            assert_eq!(run.says.len(), 0);
            assert_eq!(run.mask, 0);
            assert_eq!(run.granter, None);
            assert_eq!(run.events, vec![("STATE_ENTRY".to_owned(), true)]);
            let err = thread
                .answer_permissions(id, TEST_OWNER, 4)
                .unwrap_err()
                .to_string();
            assert!(err.contains("no question is pending"), "{err}");
            thread.close_permissions(id).unwrap();
        }
        thread.stop().unwrap();
    }

    /// A new request does not revoke take-controls in the session: the pin's
    /// request-time revoke (`llRequestPermissions`, LSLSystemAPI.cs
    /// 3354-3357 — after the zero branch, `item.PermsGranter != agentID ||
    /// (perm & PERMISSION_TAKE_CONTROLS) == 0` ends the permission before any
    /// question goes out; `EndPermissions` 3472-3501 strips the bit, forgets
    /// the Control record and clears the granter when nothing is left). The
    /// review's reachable session runs here: a script holding the grant with
    /// the bit takes the controls, then asks again from
    /// `run_time_permissions`; the pin's `llGetPermissions` drops to the mask
    /// without the bit and `llTakeControls` then shouts the denial. Both
    /// conjuncts run: the same agent asking a mask without the bit
    /// (PERMISSION_ATTACH, 32, SlConst.cs 211), and another agent asking the
    /// bit itself — in the 32-hex form, so the text-parsed agent value is
    /// compared against the compressed granter's bytes. That a request from
    /// the same agent with the bit keeps the grant is the existing
    /// masked-answer test's re-request, whose Control record must survive.
    #[test]
    fn a_new_request_revokes_take_controls_at_request_time() {
        let same_agent = b"default {
    state_entry() { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) {
        llSay(0, (string)mask);
        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);
        llRequestPermissions(llGetOwner(), PERMISSION_ATTACH);
        llSay(0, (string)llGetPermissions());
        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);
    }
}";
        let other_agent = br#"default {
    state_entry() { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) {
        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);
        llRequestPermissions("00000000000000000000000000003333", PERMISSION_TAKE_CONTROLS);
        llSay(0, (string)llGetPermissions());
    }
}"#;
        let mut thread = ScriptThread::start().unwrap();

        // The same agent, a mask without the bit: the grant ran and the
        // controls were taken, then the ask revoked both - the script reads
        // the empty mask back and the controls are refused again, and the
        // session's own record agrees.
        let run = thread
            .open_permissions(19, same_agent, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(run.question, Some((TEST_TASK.to_owned(), 4)));
        let run = thread.answer_permissions(19, TEST_OWNER, 4).unwrap();
        assert_eq!(
            run.says.len(),
            3,
            "the revoke run did not say exactly three times"
        );
        assert_eq!(run.says[0].channel, 0);
        assert_eq!(run.says[0].message, "4".as_bytes());
        assert_eq!(
            run.says[1].channel, 0,
            "the mask read after the revoke is not the script's"
        );
        assert_eq!(
            run.says[1].message,
            "0".as_bytes(),
            "the revoke did not drop the mask"
        );
        assert_eq!(
            run.says[2].channel, 2147483647,
            "the second refusal is not the pin's denial channel"
        );
        assert_eq!(
            run.says[2].message,
            "Script error: llTakeControls: PERMISSION_TAKE_CONTROLS not granted.".as_bytes()
        );
        assert_eq!(run.mask, 0, "the session's mask kept the revoked bit");
        assert_eq!(run.controls, None, "the Control record survived the revoke");
        assert_eq!(run.granter, None, "the granter survived an empty mask");
        assert_eq!(
            run.question,
            Some((TEST_TASK.to_owned(), 32)),
            "the second question is not the mask asked"
        );
        assert!(thread.close_permissions(19).unwrap());

        // Another agent, the bit itself: the granter comparison alone
        // revokes, and the session's record agrees. The open's own ask left
        // the mask empty, the revoke at the first request being the no-op it
        // is without a grant.
        let run = thread
            .open_permissions(20, other_agent, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(
            run.question,
            Some((TEST_TASK.to_owned(), 4)),
            "the open did not ask the take-controls bit"
        );
        assert_eq!(run.mask, 0, "the open's ask left a mask");
        let run = thread.answer_permissions(20, TEST_OWNER, 4).unwrap();
        assert_eq!(run.says.len(), 1);
        assert_eq!(
            run.says[0].message,
            "0".as_bytes(),
            "another agent's request did not revoke"
        );
        assert_eq!(run.mask, 0);
        assert_eq!(run.controls, None);
        assert_eq!(run.granter, None);
        assert_eq!(run.question, Some((TEST_TASK.to_owned(), 4)));
        assert!(thread.close_permissions(20).unwrap());
        thread.stop().unwrap();
    }

    /// The answer path follows the pin: an answer to a question no longer
    /// waiting is refused, both for a script that never asked and for a second
    /// answer after the first ran the event.
    #[test]
    fn the_answer_path_refuses_when_no_question_is_pending() {
        let never_asks = b"default { state_entry() { llSay(0, \"x\"); } }";
        let mut thread = ScriptThread::start().unwrap();
        thread
            .open_permissions(3, never_asks, TEST_TASK, TEST_OWNER)
            .unwrap();
        let err = thread
            .answer_permissions(3, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("no question is pending"),
            "the refusal is not the pin's: {err}"
        );

        // A script that asks once: the first answer runs the event, and the
        // second is refused because the question is no longer pending.
        let asks_once = b"default {
    state_entry() { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
}";
        thread
            .open_permissions(4, asks_once, TEST_TASK, TEST_OWNER)
            .unwrap();
        thread.answer_permissions(4, TEST_OWNER, 4).unwrap();
        let err = thread
            .answer_permissions(4, TEST_OWNER, 4)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("no question is pending"),
            "the second refusal is not the pin's: {err}"
        );
        thread.stop().unwrap();
    }

    /// The event log is bounded: a script that asks again inside
    /// `run_time_permissions` grows the log past the cap, the next event line
    /// is dropped while the event still runs, and the readout reports the
    /// count once.
    #[test]
    fn the_permission_event_log_stops_at_the_bound_and_reports_the_drop() {
        let script = b"default {
    state_entry() { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
    run_time_permissions(integer mask) {
        if (mask != 0) { llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS); }
    }
}";
        let mut thread = ScriptThread::start().unwrap();
        let mut run = thread
            .open_permissions(5, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(run.events, vec![("STATE_ENTRY".to_owned(), true)]);
        assert_eq!(run.dropped_events, 0);
        // One event per answer: the open's state_entry plus one dispatch each.
        // Past the cap the line is dropped and the count reported once.
        for answer in 1..=PERMS_EVENTS {
            run = thread.answer_permissions(5, TEST_OWNER, 4).unwrap();
            if answer < PERMS_EVENTS {
                assert_eq!(run.dropped_events, 0, "a drop was reported at {answer}");
                assert_eq!(run.events.len(), (answer + 1) as usize);
            }
        }
        assert_eq!(run.events.len(), PERMS_EVENTS as usize);
        assert_eq!(run.dropped_events, 1);
        assert_eq!(run.says.len(), 0);
        assert_eq!(run.dropped_says, 0);
        thread.stop().unwrap();
    }

    /// The say log cuts chat as the pin cuts it. The expected bytes are the
    /// pin's own, not a derivation in this file: `tools/object-say-oracle`
    /// compiles Phlox `CapUtf8Bytes` at the pin and writes `over.bin` (1025
    /// ASCII bytes cut to 1024) and `split.bin` (1023 `a` plus a two-byte
    /// U+00E9 whose split character is dropped whole), and `digest.sha256`
    /// ties those files to the pin. The script builds the same two inputs in
    /// LSL and says them; the session log must hold the fixture bytes, and
    /// each cut reports once on `script.chat-bytes` with the say's original
    /// length, draining at the readout that carries it.
    #[test]
    fn the_permission_say_log_cuts_chat_as_the_pin_cuts_it() {
        let fields = include_str!("../../../fixtures/object-say/fields.txt");
        let say = include_bytes!("../../../fixtures/object-say/say.bin");
        let over = include_bytes!("../../../fixtures/object-say/over.bin");
        let split = include_bytes!("../../../fixtures/object-say/split.bin");
        let digest = include_str!("../../../fixtures/object-say/digest.sha256");
        assert!(
            fields.contains("7dbaf74dd6d4c520d31875b7e37a31fade29323a"),
            "the fixture's pin is not the project's Pin10"
        );
        let mut joined = fields.as_bytes().to_vec();
        joined.extend_from_slice(say);
        joined.extend_from_slice(over);
        joined.extend_from_slice(split);
        assert_eq!(sha256(&joined), digest.trim(), "the fixture set moved");

        let script = r#"default {
    state_entry() {
        string plain = "";
        integer i;
        for (i = 0; i < 1025; i = i + 1) plain = plain + "a";
        llSay(0, plain);
        string wide = "";
        for (i = 0; i < 1023; i = i + 1) wide = wide + "a";
        wide = wide + "é";
        llSay(1, wide);
        llRequestPermissions(llGetOwner(), PERMISSION_TAKE_CONTROLS);
    }
}"#;
        let mut thread = ScriptThread::start().unwrap();
        let cuts_before = chat_cut_reports();
        let run = thread
            .open_permissions(6, script.as_bytes(), TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(run.says.len(), 2);
        assert_eq!(run.dropped_says, 0);
        assert_eq!(run.says[0].channel, 0);
        assert_eq!(run.says[0].message, over, "the cut text is not the pin's");
        assert_eq!(run.says[1].channel, 1);
        assert_eq!(
            run.says[1].message, split,
            "the split character was not dropped whole as the pin drops it"
        );
        // Each cut say reports once on script.chat-bytes with its original
        // length: both says are 1025 bytes, one cut at the bound and one
        // backed off the split character.
        assert_eq!(run.cut_says, vec![1025, 1025]);
        assert_eq!(
            chat_cut_reports() - cuts_before,
            2,
            "the cuts did not report on script.chat-bytes"
        );
        // The answer's readout reports no cut again: the entries drain at
        // every readout, as the drop counters do.
        let second = thread.answer_permissions(6, TEST_OWNER, 4).unwrap();
        assert!(
            second.cut_says.is_empty(),
            "the cut was reported a second time"
        );
        assert_eq!(chat_cut_reports(), cuts_before + 2);
        thread.stop().unwrap();
    }

    /// A script with no `state_entry` handler: the engine posts StateEntry at
    /// load and the scheduler drops the event no handler takes
    /// (PhloxExecutionScheduler.cs 1813). The open still succeeds, and the log
    /// carries the dropped line beside nothing else.
    #[test]
    fn a_script_without_state_entry_opens_with_the_event_dropped() {
        let script = b"default {
    run_time_permissions(integer mask) { llSay(0, (string)mask); }
}";
        let mut thread = ScriptThread::start().unwrap();
        let run = thread
            .open_permissions(7, script, TEST_TASK, TEST_OWNER)
            .unwrap();
        assert_eq!(run.events, vec![("STATE_ENTRY".to_owned(), false)]);
        assert_eq!(run.says.len(), 0);
        assert_eq!(run.question, None);
        assert_eq!(run.controls, None);
        assert_eq!(run.granter, None);
        assert_eq!(run.mask, 0);
        assert_eq!(run.queue, 0);
        assert_eq!((run.dropped_says, run.dropped_events), (0, 0));
        thread.stop().unwrap();
    }
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! The P4.19e link-message recording and the match against it.
//!
//! `fixtures/script-oracle/link.txt` is written by `tools/script-oracle`
//! (P4.19): a real Phlox engine at the pin ran a two-prim linkset — the sender,
//! in the root prim (link 1), was touched through the scene's own grab path and
//! messaged the child prim (link 2) with `llMessageLinked`. The child holds a
//! script with a `link_message` handler beside one without. The file carries
//! which scripts of the targeted prim the engine posted the message to and what
//! each made of it — the target's handler ran on the message's params with the
//! empty detect array the call builds, and the plain script's post was dropped
//! for want of a handler — the params and detect count both posts carry, and
//! that the untargeted root prim's sender, handler and all, heard nothing
//! inside the window the run holds open.
//!
//! P4.9 (Q243) implements link messages against this file, and its expected
//! values are the recording (TASKS.md P4.9: the pass is a match against the
//! SchedulerHarness recording on P4.19e). The test below matches the file now:
//! the digest covers it, the three script hashes tie it to the three
//! `link-*.lsl` sources, the linkset's two prims and their link numbers, the
//! events each script finished with, the detect count and the params of both
//! posts, the five lines the scripts said and nothing else, and the empty
//! queues. That match is the recording side of the acceptance: the manager's
//! note of 8 December on P4.19e (PR #513) records and verifies the C# side
//! here, and leaves the full Rust match against the file to P4.9.
//!
//! The run-side compare — the same linkset run on Ferroan's engine, with the
//! run compared to this file — is the pass of Q243 (P4.9), the row that
//! implements the delivery: link messages are not implemented in Ferroan's
//! engine environment yet, so the linkset has no run to compare until Q243
//! lands. The 50 ms back-pressure the call can raise is P4.19o's recording;
//! both receivers' queues are empty here, so the run does not sleep.

#![cfg(test)]

mod tests {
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

    /// The text a recording's hex field holds.
    fn text_of(hex: &str) -> String {
        let bytes: Vec<u8> = hex
            .as_bytes()
            .chunks(2)
            .map(|pair| {
                let digit = |c: u8| match c {
                    b'0'..=b'9' => c - b'0',
                    b'a'..=b'f' => c - b'a' + 10,
                    _ => panic!("not hex: {}", String::from_utf8_lossy(pair)),
                };
                (digit(pair[0]) << 4) | digit(pair[1])
            })
            .collect();
        String::from_utf8(bytes).expect("the recording holds UTF-8")
    }

    /// P4.19e's link-message recording against the row: the message reaches
    /// every script of the targeted prim — the one with a handler runs it on the
    /// message's params and the empty detect array, the one without has its post
    /// dropped — and an untargeted prim hears nothing, handler and all. The
    /// expected values are the recording; the row names the three observations.
    #[test]
    fn the_link_message_recording_matches_the_p4_19e_row() {
        let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
        let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
        let text = include_str!("../../../fixtures/script-oracle/link.txt");
        let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let sender = include_str!("../../../fixtures/script-oracle/link-sender.lsl");
        let target = include_str!("../../../fixtures/script-oracle/link-target.lsl");
        let plain = include_str!("../../../fixtures/script-oracle/link-plain.lsl");

        // The digest covers the whole recording set, and the run is of these scripts.
        assert_eq!(
            sha256(format!("{defaults}{flood}{text}{reset}").as_bytes()),
            digest.trim()
        );

        let mut pin = None;
        let mut engine = None;
        let mut scripts: Vec<(&str, &str)> = Vec::new();
        let mut prims: Vec<(&str, &str, &str, &str)> = Vec::new();
        let mut events: Vec<(String, String)> = Vec::new();
        let mut detects: Vec<(String, String)> = Vec::new();
        let mut args: Vec<(String, &str, &str, &str, &str, &str)> = Vec::new();
        let mut said: Vec<(i64, String)> = Vec::new();
        let mut queues: Vec<(String, String)> = Vec::new();
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", revision] => pin = Some(*revision),
                ["engine", name] => engine = Some(*name),
                ["script", tag, hash] => scripts.push((tag, hash)),
                [
                    "prim",
                    which,
                    id,
                    "owner",
                    owner,
                    "at",
                    _,
                    _,
                    _,
                    "link",
                    link,
                ] => {
                    prims.push((which, id, owner, *link));
                }
                ["event", tag, name, outcome] => {
                    events.push(((*tag).to_owned(), format!("{name} {outcome}")))
                }
                ["detect", tag, name, count] => {
                    // The count is the length the harness recorded from a real detect
                    // array, or its `null` for a post that carried none at all: the row
                    // names the empty detect array, and the match tells it from none.
                    let length: usize = count.parse().unwrap_or_else(|_| {
                        panic!("the detect count {count:?} is not a recorded array length")
                    });
                    detects.push(((*tag).to_owned(), format!("{name} {length}")))
                }
                ["args", tag, name, sender_link, num, str_hex, id] => {
                    args.push(((*tag).to_owned(), *name, *sender_link, *num, *str_hex, *id));
                }
                ["said", channel, hex] => said.push((channel.parse().unwrap(), text_of(hex))),
                ["queue", tag, count] => queues.push(((*tag).to_owned(), (*count).to_owned())),
                _ => panic!("unknown line in link.txt: {line}"),
            }
        }

        // The run is the pin's Phlox on this linkset: the recorded revision is
        // the project's Pin10 (docs/REFERENCES.md), the checkout the oracle
        // runs, so the recording is tied to the reference record and not only
        // to its own shape.
        assert_eq!(
            pin.expect("the recording names no pin"),
            "7dbaf74dd6d4c520d31875b7e37a31fade29323a"
        );
        assert_eq!(engine, Some("InWorldz.Phlox"));

        // The three script hashes are the three sources beside the file: the
        // sender messages link 2 and carries a handler of its own, the target
        // carries the handler that ran, and the plain script — the one whose
        // post was dropped — carries no handler at all.
        assert_eq!(
            scripts,
            vec![
                ("sender", sha256(sender.as_bytes()).as_str()),
                ("target", sha256(target.as_bytes()).as_str()),
                ("plain", sha256(plain.as_bytes()).as_str()),
            ]
        );
        assert!(sender.contains("llMessageLinked(2, 42,"));
        assert!(sender.contains("link_message("));
        assert!(target.contains("link_message("));
        assert!(!plain.contains("link_message("));

        // The linkset: the root and the child, the same owner, and the link
        // numbers the message is aimed by — the root at 1, the child at 2.
        assert_eq!(prims.len(), 2, "the recording holds {} prims", prims.len());
        let (root, child) = if prims[0].0 == "root" {
            (prims[0], prims[1])
        } else {
            (prims[1], prims[0])
        };
        assert!(looks_like_key(root.1), "the root id is not a key");
        assert!(looks_like_key(child.1), "the child id is not a key");
        assert_eq!(root.2, child.2, "the prims do not share an owner");
        assert_eq!(root.3, "1", "the root is not link 1");
        assert_eq!(child.3, "2", "the child is not link 2");

        // Which scripts of the targeted prim received the message: the child's
        // two scripts each finished the posted event — the target's handler ran
        // it, and the plain script's post was dropped for want of a handler —
        // and the untargeted root's sender, handler and all, finished no
        // link_message at all inside the window the run holds open.
        let sender_events: Vec<&str> = events
            .iter()
            .filter(|(tag, _)| tag == "sender")
            .map(|(_, event)| event.as_str())
            .collect();
        let target_events: Vec<&str> = events
            .iter()
            .filter(|(tag, _)| tag == "target")
            .map(|(_, event)| event.as_str())
            .collect();
        let plain_events: Vec<&str> = events
            .iter()
            .filter(|(tag, _)| tag == "plain")
            .map(|(_, event)| event.as_str())
            .collect();
        assert_eq!(sender_events, ["STATE_ENTRY ran", "TOUCH_START ran"]);
        assert_eq!(target_events, ["STATE_ENTRY ran", "LINK_MESSAGE ran"]);
        assert_eq!(plain_events, ["STATE_ENTRY ran", "LINK_MESSAGE dropped"]);
        assert_eq!(events.len(), 6, "the recording holds other events");

        // The empty detect array: both posts — the target's and the plain
        // script's — carry a recorded detect array of length zero, the length the
        // harness writes for a real array, and only those two were posted. A post
        // that carried no detect array at all would be recorded `null`, which
        // fails the parse above: the recording tells the empty array from none.
        assert_eq!(
            detects,
            vec![
                ("target".to_owned(), "LINK_MESSAGE 0".to_owned()),
                ("plain".to_owned(), "LINK_MESSAGE 0".to_owned()),
            ]
        );

        // The params both posts carry: the sender's own link number (1, not the
        // child's 2), the num and str the sender sent, and the key it sent,
        // which the sender's source holds as written.
        let key = "42424242-4242-4242-4242-424242424242";
        assert!(
            sender.contains(key),
            "the sender's source does not hold the key"
        );
        assert_eq!(args.len(), 2, "the recording holds {} posts", args.len());
        for (tag, name, sender_link, num, str_hex, id) in &args {
            assert_eq!(*name, "LINK_MESSAGE");
            assert!(
                *tag == "target" || *tag == "plain",
                "an untargeted script holds the post: {tag}"
            );
            assert_eq!(
                *sender_link, "1",
                "the sender's link number is not the root's"
            );
            assert_eq!(*num, "42", "the num is not what the sender sent");
            assert_eq!(
                text_of(str_hex),
                "hello",
                "the str is not what the sender sent"
            );
            assert_eq!(*id, key, "the recorded key is not the key the sender sent");
        }

        // What the scripts said, in order: the three entries, the sender's
        // report that the call returned, and the target's read of the event's
        // params through its handler — the message as the VM delivered it. The
        // sender said no "sender got": the untargeted prim heard nothing.
        assert_eq!(
            said.len(),
            5,
            "the recording holds {} said lines",
            said.len()
        );
        assert!(said.iter().all(|(channel, _)| *channel == 0));
        let messages: Vec<&str> = said.iter().map(|(_, message)| message.as_str()).collect();
        assert_eq!(
            messages,
            [
                "sender entry",
                "target entry",
                "plain entry",
                "sender sent",
                "target got 1 42 hello 42424242-4242-4242-4242-424242424242",
            ]
        );

        // Nothing was left on any queue.
        assert_eq!(
            queues,
            vec![
                ("sender".to_owned(), "0".to_owned()),
                ("target".to_owned(), "0".to_owned()),
                ("plain".to_owned(), "0".to_owned()),
            ]
        );
    }
}

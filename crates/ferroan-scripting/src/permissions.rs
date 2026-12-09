// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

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
//! row that implements the grants. The manager took that decision in #513:
//! the P4.19h row records the C# side, and "the Rust match against that
//! file, including that text, is the pass rule of P4.12" (TASKS.md P4.19h
//! and P4.12). `llGetPermissions`, `llTakeControls` and
//! `llRequestPermissions` are not implemented in Ferroan's engine
//! environment yet, so `permissions.lsl` has no run to compare until Q246
//! lands; its expected values are this recording, not the C# lines the
//! plan cites.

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
        let json = include_str!("../../../fixtures/script-oracle/json.txt");
        let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
        let json_list =
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
        let json_set = include_str!("../../../fixtures/script-oracle/json-set.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let script = include_str!("../../../fixtures/script-oracle/permissions.lsl");

        // The digest covers the whole recording set — default, flood,
        // strings, overflow, reset, permissions, int, int-kill and the four
        // JSON recordings, joined in that order — and the run is of this
        // script.
        assert_eq!(
            sha256(
                format!(
                    "{defaults}{flood}{strings}{overflow}{reset}{text}{int}{int_kill}{json}{json_get}{json_list}{json_set}"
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
}

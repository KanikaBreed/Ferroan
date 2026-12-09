// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.19d sensor recording and the match against it.
//!
//! `fixtures/script-oracle/sensors.txt` is written by `tools/script-oracle`
//! (P4.19): a real Phlox engine at the pin ran one script whose repeats the
//! engine's own sensor plugin holds, and whose two sweeps the pin's
//! process-wide async pump posted. The file carries the four facts the row
//! names, each read from the engine and not written from the recorder's
//! constants: the plugin holds one repeater after `llSensorRepeat` and a
//! re-arm replaces it (`repeaters after arm 1`, `repeaters after rearm 1`,
//! and the `saved` record's range moving 20 to 30), a rate of 0 removes it
//! (`repeaters after rate0 0`), the repeat's own sweep posts `sensor` with
//! one detect record per hit (`sweeps 1`, `detects 1`, the `detect` line
//! naming the near viewer at the near viewer's position), and a sweep whose
//! range finds nothing posts `no_sensor` with none (`detects 0`). Each sweep
//! section also records the scene presences the sweep ran over — the set the
//! pin's own query walks (`SensorRepeat.doAgentSensor` over
//! `World.GetScenePresences`), read from the scene beside what the sweep
//! posted, in the `scene` and `presence` lines — so the one detect is the
//! range filtering the far viewer out and not a scene the far viewer was
//! never in, and the empty sweep is both viewers standing outside the
//! smaller range. The sweep runs on the pump thread and is a scene query,
//! not a physics cast; the
//! handler's `llSensorRemove` ends it, and the sweep count is taken after a
//! window longer than the rate, so a repeater that survived would post a
//! second event inside the window and change the count.
//!
//! P4.8 (Q242) implements the sensors against this file, and its expected
//! values are the recording. The test below matches the file now: the
//! digest covers it, the script hash ties it to `sensors.lsl`, the events
//! ran in the order the phases drove them, the script's own reads (the
//! `sensor` count argument and the `llDetected*` lines) agree with the
//! engine-side detect record, and the plugin's counts and the saved record
//! are the ones the row names. That match is the recording side of the
//! acceptance.
//!
//! The acceptance check itself — the same source run on Ferroan's bound
//! engine, with the run compared to this file — is the pass rule of P4.8
//! (Q242), the row that implements the behavior. The manager took that
//! decision in #513: the P4.19d row records the C# side, and "the Rust
//! match against that file is the pass rule of P4.8" (TASKS.md P4.19d).
//! `llSensor`, `llSensorRepeat` and `llSensorRemove` are not implemented in
//! Ferroan's engine environment yet, so `sensors.lsl` has no run to compare
//! until Q242 lands; its expected values are this recording, not the C#
//! lines the plan cites.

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

    /// A recorded position: three floats in the recorder's `R` format.
    fn parse_position(text: &str) -> [f32; 3] {
        let parts: Vec<&str> = text.split(' ').collect();
        assert_eq!(parts.len(), 3, "the position is not three floats: {text}");
        [
            parts[0].parse().unwrap(),
            parts[1].parse().unwrap(),
            parts[2].parse().unwrap(),
        ]
    }

    /// The distance between two recorded positions.
    fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
        let dx = a[0] - b[0];
        let dy = a[1] - b[1];
        let dz = a[2] - b[2];
        (dx * dx + dy * dy + dz * dz).sqrt()
    }

    /// P4.19d's sensor recording against the row: one repeater, a rate of 0
    /// removing it, `sensor` with one detect record per hit, and `no_sensor`
    /// with none, each sweep run over a scene the recording itself shows
    /// holding both viewers — so the one detect is the range filtering the
    /// far viewer out, and the empty sweep is both standing outside the
    /// smaller range. The expected values are the recording; every count and
    /// record line is the engine's own observation.
    #[test]
    fn the_sensor_recording_matches_the_p4_19d_row() {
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
        let timers = include_str!("../../../fixtures/script-oracle/timers.txt");
        let vec = include_str!("../../../fixtures/script-oracle/vec.txt");
        let json = include_str!("../../../fixtures/script-oracle/json.txt");
        let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
        let json_list =
            include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
        let text = include_str!("../../../fixtures/script-oracle/sensors.txt");
        let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
        let script = include_str!("../../../fixtures/script-oracle/sensors.lsl");

        // The digest covers the whole recording set — default, flood, strings,
        // overflow, reset, permissions, int, int-kill, parsestring2list,
        // mindelay, timers, vec and the three json recordings, and sensors,
        // joined in that order — and the run is of this script.
        assert_eq!(
            sha256(
                format!(
                    "{defaults}{flood}{strings}{overflow}{reset}{permissions}{int}{int_kill}{parse}{min_delay}{timers}{vec}{json}{json_get}{json_list}{text}"
                )
                .as_bytes()
            ),
            digest.trim()
        );

        // The recording, parsed strictly: every line is one of these shapes or
        // the run panics, so a changed or missing fact cannot pass unseen.
        let mut pin = None;
        let mut engine = None;
        let mut script_hash = None;
        let mut prim: Option<(String, String, String)> = None;
        let mut near: Option<(String, String)> = None;
        let mut far: Option<(String, String)> = None;
        let mut section = String::new();
        let mut scenes: Vec<(String, i64)> = Vec::new();
        let mut presences: Vec<(String, String, String)> = Vec::new();
        let mut repeaters: Vec<(String, String, i64)> = Vec::new();
        let mut held: Vec<(String, String, i64)> = Vec::new();
        let mut saved: Vec<Vec<String>> = Vec::new();
        let mut sweeps: Vec<(String, i64)> = Vec::new();
        let mut detects: Vec<(String, i64)> = Vec::new();
        let mut detect_lines: Vec<Vec<String>> = Vec::new();
        let mut events: Vec<String> = Vec::new();
        let mut said: Vec<(i64, String)> = Vec::new();
        let mut queue = None;
        let mut held_end = None;
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", revision] => pin = Some(*revision),
                ["engine", name] => engine = Some(*name),
                ["script", hash] => script_hash = Some(*hash),
                ["prim", "Prim", source, "owner", owner, "at", ..] => {
                    let position = line.split_once(" at ").unwrap().1;
                    prim = Some((
                        (*source).to_owned(),
                        (*owner).to_owned(),
                        position.to_owned(),
                    ))
                }
                ["viewer", "near", id, "at", ..] => {
                    let position = line.split_once(" at ").unwrap().1;
                    near = Some(((*id).to_owned(), position.to_owned()))
                }
                ["viewer", "far", id, "at", ..] => {
                    let position = line.split_once(" at ").unwrap().1;
                    far = Some(((*id).to_owned(), position.to_owned()))
                }
                ["scene", count] => scenes.push((section.clone(), count.parse().unwrap())),
                ["presence", id, "at", x, y, z] => {
                    presences.push((section.clone(), (*id).to_owned(), format!("{x} {y} {z}")))
                }
                ["section", name] => section = (*name).to_owned(),
                ["repeaters", "after", "end", count] => held_end = Some(count.parse().unwrap()),
                ["repeaters", "after", step, count] => {
                    repeaters.push((section.clone(), (*step).to_owned(), count.parse().unwrap()))
                }
                ["held", "after", step, count] => {
                    held.push((section.clone(), (*step).to_owned(), count.parse().unwrap()))
                }
                ["saved", ..] => {
                    saved.push(words.iter().skip(1).map(|w| (*w).to_owned()).collect())
                }
                ["sweeps", count] => sweeps.push((section.clone(), count.parse().unwrap())),
                ["detects", count] => detects.push((section.clone(), count.parse().unwrap())),
                ["detect", ..] => {
                    detect_lines.push(words.iter().skip(1).map(|w| (*w).to_owned()).collect())
                }
                ["event", name, outcome] => events.push(format!("{name} {outcome}")),
                ["said", channel, hex] => said.push((
                    channel.parse().unwrap(),
                    String::from_utf8(hex_bytes(hex)).unwrap(),
                )),
                ["queue", left] => queue = Some(*left),
                _ => panic!("unknown line in sensors.txt: {line}"),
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

        // The scene the sweep reads: the prim, its owner, and the two viewers.
        // The detect record below must name the near viewer and stand at the
        // near viewer's position, so those are compared as the recording
        // wrote them, not as constants the recorder supplied.
        let (source, owner, prim_pos) = prim.expect("the recording names no prim");
        assert!(
            looks_like_key(&source),
            "the prim id is not a key: {source}"
        );
        assert!(looks_like_key(&owner), "the owner id is not a key: {owner}");
        let (near_id, near_pos) = near.expect("the recording names no near viewer");
        let (far_id, far_pos) = far.expect("the recording names no far viewer");
        assert!(
            looks_like_key(&near_id),
            "the near viewer id is not a key: {near_id}"
        );
        assert!(
            looks_like_key(&far_id),
            "the far viewer id is not a key: {far_id}"
        );
        assert_ne!(
            near_id, far_id,
            "the two viewer lines name one viewer, so the far one proves nothing"
        );
        let near_position: Vec<&str> = near_pos.split(' ').collect();
        assert_eq!(
            near_position.len(),
            3,
            "the near viewer line holds no position: {near_pos}"
        );
        let far_position: Vec<&str> = far_pos.split(' ').collect();
        assert_eq!(
            far_position.len(),
            3,
            "the far viewer line holds no position: {far_pos}"
        );

        // The scene each sweep ran over, as the scene held it: the pin's own
        // sweep query walks World.GetScenePresences (SensorRepeat.doAgentSensor),
        // and each sweep section records that presence set beside what the
        // sweep posted. Both sections held exactly the two viewers the
        // recording names, at the positions the viewer lines name — the scene
        // is what the recording says it was, not the recorder's constants —
        // so the hit's one detect record is the range filtering the far viewer
        // out of the sweep: a sweep over a scene without the far viewer would
        // post the same detect line and could not show the filter.
        assert_eq!(
            scenes,
            [("sensor".to_owned(), 2), ("no-sensor".to_owned(), 2)],
            "a sweep section does not record the scene it ran over"
        );
        for name in ["sensor", "no-sensor"] {
            let mut ids: Vec<&str> = presences
                .iter()
                .filter(|(section_name, ..)| section_name == name)
                .map(|(_, id, _)| id.as_str())
                .collect();
            ids.sort();
            let mut expected = [near_id.as_str(), far_id.as_str()];
            expected.sort();
            assert_eq!(
                ids, expected,
                "the {name} sweep did not run over the two viewers the recording names"
            );
            for (section_name, id, position) in &presences {
                if section_name != name {
                    continue;
                }
                let named = if id == &near_id {
                    near_pos.as_str()
                } else if id == &far_id {
                    far_pos.as_str()
                } else {
                    panic!("the {name} scene holds a presence the recording does not name: {id}");
                };
                assert_eq!(
                    position, named,
                    "the {name} scene holds {id} at a position the viewer line does not name"
                );
            }
        }

        // One repeater, a re-arm that replaces it, and a rate of 0 that removes
        // it: the plugin's own counts, phase by phase, in the order the phases
        // ran. A re-arm that added instead of replacing, or a rate of 0 that
        // left the repeater, changes these lines.
        assert_eq!(
            repeaters,
            [
                ("repeater".to_owned(), "arm".to_owned(), 1),
                ("repeater".to_owned(), "rearm".to_owned(), 1),
                ("repeater".to_owned(), "rate0".to_owned(), 0),
                ("sensor".to_owned(), "hit-armed".to_owned(), 1),
                ("sensor".to_owned(), "removal".to_owned(), 0),
                ("no-sensor".to_owned(), "miss-armed".to_owned(), 1),
                ("no-sensor".to_owned(), "removal".to_owned(), 0),
            ],
            "the repeater counts are not the one the row names"
        );
        assert_eq!(
            held,
            [
                ("repeater".to_owned(), "arm".to_owned(), 1),
                ("repeater".to_owned(), "rearm".to_owned(), 1),
                ("repeater".to_owned(), "rate0".to_owned(), 0),
            ],
            "the plugin's held count is not the per-item count at each step"
        );

        // The record the arm leaves in the script's state: the call's own
        // arguments as the engine stored them. The re-arm's range replaces the
        // first arm's, and the rate-0 call's rate is 0. Type 1 is AGENT, the
        // type the script armed; the arc is the LSL PI constant as a float.
        assert_eq!(
            saved.len(),
            3,
            "the recording holds not three saved records"
        );
        assert_eq!(
            saved[0],
            [
                "type",
                "1",
                "range",
                "20",
                "arc",
                "3.1415927",
                "rate",
                "3600"
            ]
            .map(String::from)
        );
        assert_eq!(
            saved[1],
            [
                "type",
                "1",
                "range",
                "30",
                "arc",
                "3.1415927",
                "rate",
                "3600"
            ]
            .map(String::from)
        );
        assert_eq!(
            saved[2],
            ["type", "1", "range", "20", "arc", "3.1415927", "rate", "0"].map(String::from)
        );
        for record in &saved {
            assert_eq!(record[0], "type");
            assert_eq!(record[1], "1", "the saved type is not AGENT");
            assert_eq!(record[2], "range");
            assert_eq!(record[4], "arc");
            assert_eq!(record[6], "rate");
            record[3].parse::<f32>().unwrap();
            let arc: f32 = record[5].parse().unwrap();
            assert_eq!(
                arc,
                std::f32::consts::PI,
                "the saved arc is not the LSL PI constant"
            );
            record[7].parse::<f32>().unwrap();
        }

        // The script's own arguments, tied to the saved records above.
        assert!(script.contains("llSensorRepeat(\"\", NULL_KEY, AGENT, 20.0, PI, 3600.0)"));
        assert!(script.contains("llSensorRepeat(\"\", NULL_KEY, AGENT, 30.0, PI, 3600.0)"));
        assert!(script.contains("llSensorRepeat(\"\", NULL_KEY, AGENT, 20.0, PI, 0.0)"));
        assert!(script.contains("llSensorRepeat(\"\", NULL_KEY, AGENT, 20.0, PI, 2.0)"));
        assert!(script.contains("llSensorRepeat(\"\", NULL_KEY, AGENT, 2.0, PI, 2.0)"));
        assert!(script.contains("llSensorRemove()"));

        // The hit: the repeat's own sweep posted one sensor event carrying one
        // detect record, the near viewer at the near viewer's position; the
        // miss sweep posted no_sensor with none. Each sweep count is taken
        // after the window longer than the rate, so a repeater that survived
        // its handler would show as a second sweep here.
        assert_eq!(
            sweeps,
            [("sensor".to_owned(), 1), ("no-sensor".to_owned(), 1)],
            "a sweep posted more than once, or the wrong event type"
        );
        assert_eq!(
            detects,
            [("sensor".to_owned(), 1), ("no-sensor".to_owned(), 0)],
            "the detect counts are not one per hit and none for the miss"
        );
        assert_eq!(
            detect_lines.len(),
            1,
            "the recording holds not one detect line"
        );
        let detect = &detect_lines[0];
        assert_eq!(
            detect.len(),
            11,
            "the detect line is not key/name/type/pos: {detect:?}"
        );
        assert_eq!(detect[0], "0", "the detect line is not the first record's");
        assert_eq!(detect[1], "key");
        assert_eq!(
            detect[2], near_id,
            "the detect does not name the near viewer"
        );
        assert_eq!(detect[3], "name");
        assert_eq!(
            String::from_utf8(hex_bytes(&detect[4])).unwrap(),
            "testfirstname testlastname",
            "the detect name is not the near viewer's"
        );
        assert_eq!(detect[5], "type");
        assert_eq!(detect[6], "1", "the detect type is not the agent's 1");
        assert_eq!(detect[7], "pos");
        assert_eq!(
            detect[8..].join(" "),
            near_pos,
            "the detect position is not the near viewer's"
        );

        // The ranges the two repeats arm with, from the calls sensors.lsl
        // holds (asserted against the script below, and tied to the run by
        // its hash): the hit repeat's 20.0 and the miss repeat's 2.0. The
        // positions are the scene's own — the presence lines above, which
        // match the viewer lines — so these are the distances the sweep's
        // query saw: the near viewer stands inside the hit range and is the
        // one detect record, the far viewer stands outside it and is filtered
        // by range rather than absent, and both stand outside the miss range,
        // which is the no_sensor with none.
        const HIT_RANGE: f32 = 20.0;
        const MISS_RANGE: f32 = 2.0;
        let prim_at = parse_position(&prim_pos);
        let near_at = parse_position(&near_pos);
        let far_at = parse_position(&far_pos);
        let near_distance = distance(prim_at, near_at);
        let far_distance = distance(prim_at, far_at);
        assert!(
            near_distance <= HIT_RANGE,
            "the near viewer stands {near_distance} m from the prim, outside the hit range"
        );
        assert!(
            far_distance > HIT_RANGE,
            "the far viewer stands {far_distance} m from the prim, inside the hit range, \
             so the one detect would not be the range filtering it out"
        );
        assert!(
            near_distance > MISS_RANGE && far_distance > MISS_RANGE,
            "a viewer stands inside the miss range, so the empty sweep would not be the range"
        );

        // The events ran in the order the phases drove them: the state entry,
        // the re-arm, the rate-0 and hit drives, the hit sweep's sensor event,
        // the miss drive, and the miss sweep's no_sensor event. A wrong order,
        // a dropped event or a second sweep changes this list.
        assert_eq!(
            events,
            [
                "STATE_ENTRY ran",
                "LISTEN ran",
                "LISTEN ran",
                "LISTEN ran",
                "SENSOR ran",
                "LISTEN ran",
                "NO_SENSOR ran",
            ],
            "the event trace is not the one the phases drove"
        );

        // The whole chat, in order: the driving lines on channel 7 reached the
        // script's listen (the real path), and the script's own reads on channel
        // 0 are the sensor handler's count argument and the llDetected* lines,
        // which agree with the engine-side detect record; each handler ended with
        // the removal, and nothing was said on any other channel.
        let expected_said = [
            (0, "armed".to_owned()),
            (7, "d:rearm".to_owned()),
            (0, "rearmed".to_owned()),
            (7, "d:rate0".to_owned()),
            (0, "rate0".to_owned()),
            (7, "d:hit".to_owned()),
            (0, "hit-armed".to_owned()),
            (0, "sensor 1".to_owned()),
            (
                0,
                format!("detect 0 {near_id} testfirstname testlastname 1"),
            ),
            (0, "removed".to_owned()),
            (7, "d:miss".to_owned()),
            (0, "miss-armed".to_owned()),
            (0, "no_sensor".to_owned()),
            (0, "removed".to_owned()),
        ];
        assert_eq!(
            said.len(),
            expected_said.len(),
            "the chat is not the fourteen expected lines"
        );
        for (index, entry) in said.iter().enumerate() {
            assert_eq!(
                *entry,
                expected_said[index],
                "said line {} differs",
                index + 1
            );
        }

        assert_eq!(queue, Some("0"), "the script's queue is not empty");
        assert_eq!(held_end, Some(0), "the run left a repeater held");
    }
}

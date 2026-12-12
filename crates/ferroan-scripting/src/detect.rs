// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.19a detect recording and the P4.5 match against it.
//!
//! `fixtures/script-oracle/detect.txt` is written by `tools/script-oracle`
//! (P4.19): a real Phlox engine at the pin ran P4.5's detect script, a touch
//! came through the scene's own grab path, and the script's own
//! `llMessageLinked` posted a link message. The file carries both layers of
//! that one run: the detect record each posted event holds, and what the
//! script's `llDetected*` getters read of it.
//!
//! P4.5 (Q239) implements the detect parameters against this file, and its
//! expected values are the recording. This test matches the file now: this
//! set's own digest (`detect.sha256`, Q432's per-set convention) covers it, the
//! recorded revision is the project's Pin10, the script hash ties it to
//! `detect.lsl`, one touch carries one detect record and the link message the
//! empty array — told apart from a post that carried none at all, as `link.txt`
//! records it — the record's face, ST and UV are the surface data the run
//! injected, its key and owner the toucher's agent id, its link number the
//! one-part group's and its group the harness client's active group, the
//! script's touch reads are the record's keys and link numbers exactly, and
//! the out-of-range reads of the empty array are the pin's own: face −1, touch
//! ST and UV (−1, −1, 0), `NULL_KEY` for both keys and 0 for the link number.
//! None of those is read back out of the recording: the revision and the
//! surface data are inputs `Sets/Detect.cs` writes, the toucher is the id that
//! file declares at 31 and this test holds as `TOUCHER_ID`, the recording's own
//! `toucher` line being only the cross-check that the two are one run's, the
//! record's link number and group follow from the one-part group the run builds
//! and the mock client it touches with, and the four out-of-range reads are
//! constants the pin's compiler table and `InvalidDetect()` hold. A run that
//! stopped injecting the first, or recorded anything else for the rest, fails
//! here rather than regenerating a consistent file — which the digest cannot
//! catch, because `generate` rewrites `detect.txt` and `detect.sha256`
//! together.
//! Ferroan's own detect records come with P4.5; until then this is the
//! recording side of the match.

#![cfg(test)]

mod tests {
    use std::collections::BTreeMap;

    fn sha256(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The all-zeros key, which two different places in this recording hold for
    /// two different reasons, and which the pin writes the same way both times.
    ///
    /// On the link message's side it is `NULL_KEY`: `InvalidDetect()`
    /// (`LSLSystemAPI.cs` 5207–5212) sets the touch surface and nothing else,
    /// so `DetectVariables`' `Key` and `Owner` stay null (`DetectVariables.cs`
    /// 50 and 59, `string` fields with no initializer) and `llDetectedKey` and
    /// `llDetectedOwner` fall back to `UUID.Zero.ToString()` (5215 and 5216),
    /// which the compiler's own constant table renders as `NULL_KEY`
    /// (`Source/InWorldz.Phlox/Compiler/DefaultConstants.cs` 22).
    ///
    /// On the touch record's side it is the toucher's active group:
    /// `DetectParams.Populate` assigns `Group = presence.ControllingClient
    /// .ActiveGroupId` (`Helpers.cs` 221), and the harness's mock client
    /// answers `UUID.Zero` unconditionally, its setter being empty
    /// (`Tests/OpenSim.Tests.Common/Mock/TestClient.cs` 409–413).
    const ZERO_KEY: &str = "00000000-0000-0000-0000-000000000000";

    /// The presence the run touches with, held here rather than read back out of
    /// the recording.
    ///
    /// `tools/script-oracle/Sets/Detect.cs` declares it as the run's toucher —
    /// `private static readonly UUID ToucherId` at 31, hands it to
    /// `SceneHelpers.AddScenePresence` at 87 and writes it into the
    /// recording's own `toucher` line at 137. The record's key and owner are that
    /// agent id, because the scene knows the toucher as a presence and
    /// `BuildTouchDetectParams` takes them from it and not from the object
    /// touched (`Helpers.cs` `Populate`).
    ///
    /// Comparing the record against the parsed `toucher` line pins nothing: both
    /// are written by the one run into the one file, so a run that touched with a
    /// different presence would regenerate a consistent file and pass. The line
    /// is still checked, as the cross-check that the recording and this constant
    /// are the same run's.
    const TOUCHER_ID: &str = "00000000-0000-0000-0000-000000005555";

    /// A canonical UUID string: the shape a key has in the recording.
    fn looks_like_key(text: &str) -> bool {
        let bytes = text.as_bytes();
        bytes.len() == 36
            && bytes.iter().enumerate().all(|(i, b)| match i {
                8 | 13 | 18 | 23 => *b == b'-',
                _ => b.is_ascii_hexdigit(),
            })
    }

    /// One detect record of the recording: the fields the row names.
    struct Record {
        key: String,
        owner: String,
        group: String,
        linknum: i64,
        face: i64,
        st: [f32; 3],
        uv: [f32; 3],
    }

    /// A comma-separated triple, from the dump (`0.25,0.75,0`) or from the
    /// script's string cast (`<0.25000, 0.75000, 0.00000>`).
    fn triple(text: &str) -> [f32; 3] {
        let text = text.trim().trim_start_matches('<').trim_end_matches('>');
        let mut parts = text.split(',');
        let value = |part: Option<&str>| {
            part.map(str::trim)
                .and_then(|p| p.parse::<f32>().ok())
                .unwrap_or_else(|| panic!("not a float: {text:?}"))
        };
        [
            value(parts.next()),
            value(parts.next()),
            value(parts.next()),
        ]
    }

    /// P4.19a's detect recording against the row: what Phlox posted, what the
    /// script read of it, and the numbers the row names. The expected numbers
    /// are the recording; the row itself gives the out-of-range face, ST and UV.
    #[test]
    fn the_detect_recording_matches_the_p4_19a_row() {
        let text = include_str!("../../../fixtures/script-oracle/detect.txt");
        let digest = include_str!("../../../fixtures/script-oracle/detect.sha256");
        let script = include_str!("../../../fixtures/script-oracle/detect.lsl");

        // The digest is this set's own (`detect.sha256`, written by the oracle
        // beside the recording, Q432's per-set convention), and the run is of
        // this script.
        assert_eq!(sha256(text.as_bytes()), digest.trim());

        let mut engine = None;
        let mut pin = None;
        // Typed as `link_message.rs` types its own: the slice pattern hands
        // `&&str`, and the annotation is what makes it a `&str` here.
        let mut prim: Option<(&str, &str)> = None;
        let mut toucher: Option<&str> = None;
        let mut script_hash = None;
        let mut events: Vec<String> = Vec::new();
        let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
        let mut records: BTreeMap<(&str, usize), Record> = BTreeMap::new();
        let mut said: Vec<(i64, String)> = Vec::new();
        let mut queue = None;
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", revision] => pin = Some(*revision),
                ["prim", _, id, "owner", owner, "at", ..] => prim = Some((id, owner)),
                ["toucher", id, "at", ..] => toucher = Some(id),
                ["engine", name] => engine = Some(*name),
                ["script", hash] => script_hash = Some(*hash),
                ["event", name, outcome] => events.push(format!("{name} {outcome}")),
                ["detect", event, count] => {
                    // The count is the length the harness recorded from a real detect
                    // array, or its `null` for a post that carried none at all: the row
                    // names the empty detect array, and the match tells it from none.
                    let length: usize = count.parse().unwrap_or_else(|_| {
                        panic!("the detect count {count:?} is not a recorded array length")
                    });
                    let previous = counts.insert(*event, length);
                    assert_eq!(previous, None, "the recording counts {event} twice");
                }
                [
                    "detect",
                    event,
                    index,
                    "key",
                    key,
                    "owner",
                    owner,
                    "group",
                    group,
                    "linknum",
                    linknum,
                    "face",
                    face,
                    "st",
                    st,
                    "uv",
                    uv,
                ] => {
                    let record = Record {
                        key: (*key).to_owned(),
                        owner: (*owner).to_owned(),
                        group: (*group).to_owned(),
                        linknum: linknum.parse().unwrap(),
                        face: face.parse().unwrap(),
                        st: triple(st),
                        uv: triple(uv),
                    };
                    let index: usize = index.parse().unwrap();
                    assert_eq!(
                        counts.get(*event),
                        Some(&(index + 1)),
                        "the record count of {event} does not hold its records"
                    );
                    let placed = records.insert((*event, index), record);
                    assert!(
                        placed.is_none(),
                        "the recording holds {event} {index} twice"
                    );
                }
                ["said", channel, hex] => {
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
                    said.push((channel.parse().unwrap(), String::from_utf8(bytes).unwrap()));
                }
                ["queue", left] => queue = Some(*left),
                _ => panic!("unknown line in detect.txt: {line}"),
            }
        }

        // The run is the pin's Phlox on P4.5's script: the recorded revision is
        // the project's Pin10 (docs/REFERENCES.md), the checkout the oracle runs,
        // so the recording is tied to the reference record and not only to its
        // own shape. The script has no state_entry handler, so Phlox dropped that
        // event; the two events the row names ran.
        assert_eq!(
            pin.expect("the recording names no pin"),
            "7dbaf74dd6d4c520d31875b7e37a31fade29323a"
        );
        assert_eq!(engine, Some("InWorldz.Phlox"));
        assert_eq!(script_hash, Some(sha256(script.as_bytes()).as_str()));
        assert_eq!(
            events,
            ["STATE_ENTRY dropped", "TOUCH_START ran", "LINK_MESSAGE ran"]
        );
        assert_eq!(queue, Some("0"), "the script's queue is not empty");

        // One touch, and the link message's empty array: a recorded length of zero,
        // which is what a real array of none is. A post that carried no detect array
        // at all would be recorded `null` and fail the parse above, so the match
        // tells the empty array from none.
        assert_eq!(
            counts.get("TOUCH_START"),
            Some(&1),
            "the touch does not carry one record"
        );
        assert_eq!(
            counts.get("LINK_MESSAGE"),
            Some(&0),
            "the link message does not carry the empty array the row names"
        );
        assert_eq!(
            counts.len(),
            2,
            "the recording holds more events than the row names"
        );
        let touch = records
            .get(&("TOUCH_START", 0))
            .expect("the touch record is missing");
        assert!(!records.contains_key(&("LINK_MESSAGE", 0)));
        assert!(looks_like_key(&touch.key));
        assert!(looks_like_key(&touch.owner));
        assert!(looks_like_key(&touch.group));

        // The surface data the run itself gave the scene's grab path: face 2, ST
        // (0.25, 0.75, 0), UV (0.5, 0.25, 0), written in `Sets/Detect.cs` and
        // copied into the record by DetectParams' write-only setter. These are
        // inputs, not values read back out of the recording. The checks further
        // down compare the script's reads with the record's fields, and both sides
        // of those come from this one file: a run that stopped passing the surface
        // args would record the TOUCH_INVALID defaults (face −1, ST and UV
        // (−1, −1, 0)) and regenerate a consistent file, and that cross-check
        // would still pass. Pinning the inputs is what tells the copy path from
        // the out-of-range path apart, and what P4.5 implements against.
        assert_eq!(
            touch.face, 2,
            "the touch record does not carry the grab's face"
        );
        assert_eq!(
            touch.st,
            [0.25, 0.75, 0.0],
            "the record's ST is not the grab's"
        );
        assert_eq!(
            touch.uv,
            [0.5, 0.25, 0.0],
            "the record's UV is not the grab's"
        );

        // The record's link number and its group are what the run's own
        // construction gives, for the same reason the three above are: each has
        // a source outside this file, and the digest pins neither.
        //
        // The link number is the touched prim's. `BuildTouchDetectParams`
        // copies it across (`dp.LinkNum = touched.LinkNum`,
        // `PhloxEngine.cs` 1182, under a summary at 1165 that says
        // `llDetectedLinkNumber` is the touched prim's), and the run builds a
        // one-part group: `new SceneObjectGroup(part)` calls `SetRootPart`
        // (`SceneObjectGroup.cs` 2251–2254), which sets `part.LinkNum = 0`
        // (2898). That zero is the pin's rule and not an accident of the
        // construction: "If there is only one SOP in a SOG, the LinkNum is
        // zero. I.e., not a linkset." (4394), and the root is renumbered to 1
        // only once a second part joins (2912–2915 and 4397–4398).
        // `RezScriptInto` scripts the part already there and adds none. A
        // harness that rez'd a fresh prim, or linkset the group, would
        // regenerate a consistent file and fail here.
        //
        // The group is the presence's active group
        // (`Group = presence.ControllingClient.ActiveGroupId`, `Helpers.cs`
        // 221), and the harness's mock client answers `UUID.Zero`
        // unconditionally with an empty setter
        // (`Tests/OpenSim.Tests.Common/Mock/TestClient.cs` 409–413). A run
        // that gave the presence a group, or read the object's own
        // `GroupID` the way `Populate` does for a detected object (230),
        // would regenerate a consistent file and fail here.
        assert_eq!(
            touch.linknum, 0,
            "the touch record's link number is not the one-part group's"
        );
        assert_eq!(
            touch.group, ZERO_KEY,
            "the touch record's group is not the harness client's active group"
        );

        // The record's key and owner are the toucher's agent id: the scene knows
        // the toucher as a presence, so BuildTouchDetectParams takes them from it
        // and not from the object touched (Helpers.cs Populate). The id is
        // TOUCHER_ID, the constant Sets/Detect.cs declares, and not the recording's
        // own `toucher` line, which the run wrote and which would therefore match
        // anything. The prim line names that object and its own owner, and neither
        // is the toucher, so a record built from the prim or from a null presence
        // does not match.
        let (prim_id, prim_owner) = prim.expect("the recording names no prim");
        let touched = toucher.expect("the recording names no toucher");
        assert!(
            looks_like_key(prim_id),
            "the prim id is not a key: {prim_id}"
        );
        assert!(
            looks_like_key(prim_owner),
            "the prim's owner is not a key: {prim_owner}"
        );
        assert!(
            looks_like_key(touched),
            "the toucher id is not a key: {touched}"
        );
        assert_ne!(prim_id, touched, "the toucher is the prim, not a presence");
        assert_ne!(
            prim_owner, touched,
            "the toucher is the prim's owner, not a presence"
        );
        // The recording's own `toucher` line is the run's, and this constant is
        // the id the harness declares; they must be the same run before either
        // can say anything about the record.
        assert_eq!(
            touched, TOUCHER_ID,
            "the recording's toucher is not the presence Sets/Detect.cs touches with"
        );
        assert_eq!(
            touch.key.as_str(),
            TOUCHER_ID,
            "the record's key is not the toucher's agent id"
        );
        assert_eq!(
            touch.owner.as_str(),
            TOUCHER_ID,
            "the record's owner is not the toucher's agent id"
        );

        // The script's touch reads are the record's fields: keys and link
        // numbers exactly, and the face, ST and UV it holds.
        for (channel, _) in &said {
            assert_eq!(*channel, 0, "a say left channel 0");
        }
        assert_eq!(
            said.len(),
            12,
            "the script said more than the two handlers' reads"
        );
        let read = |prefix: &str| -> String {
            let found = said
                .iter()
                .find(|(_, message)| message.starts_with(prefix))
                .unwrap_or_else(|| panic!("the script never said {prefix:?}"));
            found
                .1
                .strip_prefix(prefix)
                .unwrap()
                .trim_start()
                .to_owned()
        };
        assert_eq!(read("touch key"), touch.key);
        assert_eq!(read("touch owner"), touch.owner);
        assert_eq!(read("touch linknum"), touch.linknum.to_string());
        assert_eq!(read("touch face"), touch.face.to_string());
        assert_eq!(triple(&read("touch st")), touch.st);
        assert_eq!(triple(&read("touch uv")), touch.uv);

        // The link message reads index 0 of an empty array, so `GetDetect`
        // (5196–5200) answers `InvalidDetect()` (5207–5212), and all six of
        // its reads are the pin's own constants rather than the recording's:
        // face −1 and ST/UV (−1, −1, 0); the two keys `NULL_KEY`, because
        // `DetectVariables`' `Key` and `Owner` are null and `llDetectedKey`
        // and `llDetectedOwner` fall back to `UUID.Zero.ToString()` (5215,
        // 5216); and the link number 0, which `LinkNumber`'s absent
        // initializer leaves it (`DetectVariables.cs` 53, answered at 5247).
        // The digest does not pin these three: `generate` rewrites
        // `detect.txt` and `detect.sha256` together, so a run that recorded
        // the prim's ids for the keys, or a link number other than the root
        // part's, would rewrite both and still match.
        assert_eq!(read("link face").parse::<i64>().unwrap(), -1);
        assert_eq!(triple(&read("link st")), [-1.0, -1.0, 0.0]);
        assert_eq!(triple(&read("link uv")), [-1.0, -1.0, 0.0]);
        assert_eq!(
            read("link key"),
            ZERO_KEY,
            "the link message's key is not the pin's NULL_KEY"
        );
        assert_eq!(
            read("link owner"),
            ZERO_KEY,
            "the link message's owner is not the pin's NULL_KEY"
        );
        assert_eq!(
            read("link linknum"),
            "0",
            "the link message's link number is not the pin's default"
        );
    }
}

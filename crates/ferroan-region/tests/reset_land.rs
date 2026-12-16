#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The remote-admin reset land (P5.76b, Q696), checked against
//! `fixtures/remote-admin/reset-land.json`, which `tools/remote-admin-oracle`
//! writes from the pinned C# at Pin10 `7dbaf74dd6`: the 16 m world the pin's
//! `XmlRpcResetLand` ran against (three X-band parcels, each with its own
//! owner, group, music and flags), every recorded request, the reply the pin's
//! own `InvokeXmlRpcMethod` wrote, the lines the pin's logger emitted, and the
//! `LandData` fields the pin's parcels kept afterwards — plus the two
//! parsers' probe spellings at the fixture's root.
//!
//! Nothing here is compared against a Ferroan round trip. Each case rebuilds
//! the pin's world as a Ferroan parcel map, drives the recorded request
//! through the real dispatch (`RemoteAdmin::handle`) and the frame's door,
//! compares the reply byte for byte with the pin's, compares the log lines
//! the run emitted with the pin's, and compares the parcel map the frame then
//! holds field for field with the `LandData` the pin's parcels kept.
//!
//! Regenerate with `cargo xtask remote-admin generate`.

use std::sync::{Arc, Mutex};

use ferroan_region::config::RemoteAdminSettings;
use ferroan_region::remote_admin::{RemoteAdmin, Reply};
use ferroan_scene::TerrainFrame;
use ferroan_scene::parcels::{ParcelBand, ParcelMap, ResetLand, test_parcel_bands};
use serde_json::Value;

fn fixture() -> Value {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/remote-admin/reset-land.json"
    );
    let text = std::fs::read_to_string(path).unwrap_or_else(|error| panic!("read {path}: {error}"));
    let value: Value =
        serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse {path}: {error}"));
    // Every file the oracle writes carries the pin it was recorded at, so a
    // fixture left behind by an older pin cannot stand in for the current one.
    assert_eq!(
        value["revision"].as_str(),
        Some("7dbaf74dd6d4c520d31875b7e37a31fade29323a"),
        "{path} is recorded at Pin10"
    );
    value
}

fn settings(password: &str) -> RemoteAdminSettings {
    RemoteAdminSettings {
        enabled: true,
        port: 0,
        bind_ip_address: String::new(),
        access_password: password.to_owned(),
        access_ip_addresses: Vec::new(),
        enabled_methods: "all".to_owned(),
    }
}

/// The pin's world as a Ferroan parcel map: the recorded seed through
/// [`test_parcel_bands`], the music URL set through [`ParcelMap::replaced`]
/// after the build the way a region edit sets it, and each band one cell
/// column wide so the three parcels keep the seed's local ids 1 to 3. The pin's
/// region is 16 m and this mirror's is 256 m; no recorded field reads the
/// geometry, so the bands' metre widths carry the seed's order and nothing
/// else.
fn mirror_world(world: &Value) -> ParcelMap {
    let seeds = world["parcels"].as_array().expect("the seed parcels");
    // An empty or short seed would satisfy every assert below while comparing
    // nothing, so the count is asserted first.
    assert_eq!(seeds.len(), 3, "the fixture's world carries three parcels");
    let mut bands = Vec::new();
    let mut music = Vec::new();
    for (index, seed) in seeds.iter().enumerate() {
        bands.push(ParcelBand {
            min_x: (index as i32) * 4,
            max_x: (index as i32 + 1) * 4,
            owner: seed["owner"]
                .as_str()
                .expect("an owner")
                .parse()
                .expect("an owner uuid"),
            group: seed["group"]
                .as_str()
                .expect("a group")
                .parse()
                .expect("a group uuid"),
            flags: seed["flags"].as_u64().expect("flags") as u32,
            name: seed["name"].as_str().expect("a name").to_owned(),
        });
        music.push(seed["music_url"].as_str().expect("a music url").to_owned());
    }
    let mut map = test_parcel_bands(&bands);
    for (index, music_url) in music.into_iter().enumerate() {
        let mut parcel = map.parcels()[index].clone();
        parcel.music_url = music_url.into();
        map = map
            .replaced(parcel.local_id, parcel)
            .expect("the band parcel");
    }
    map
}

fn hex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "an even number of hex digits");
    (0..text.len() / 2)
        .map(|index| u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).expect("a hex pair"))
        .collect()
}

/// The lines the fmt subscriber writes, appended under a lock.
#[derive(Clone)]
struct CapturedLines(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for CapturedLines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CapturedLines {
    type Writer = CapturedLines;

    fn make_writer(&'a self) -> CapturedLines {
        self.clone()
    }
}

/// The messages the captured run logged at the remote-admin target, in order:
/// the fmt line's own prefix ends at the target, and the message is the pin's
/// text without the `[RADMIN]: ` prefix Q688's convention strips.
fn captured_messages(lines: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(lines)
        .lines()
        .filter_map(|line| {
            line.split_once("ferroan::remote-admin: ")
                .map(|(_, message)| message.to_owned())
        })
        .collect()
}

/// Every recorded case, end to end: the pin's reply byte for byte, the pin's
/// log lines, and the parcel fields the pin's parcels kept afterwards.
///
/// The frame answers every request after the inbound posts before it, and the
/// production body drops the reset door's answer, so the test's own no-op door
/// behind each request carries the map the region holds once that request has
/// run — the same store the pin's `UpdateLandObject` loop leaves behind
/// (`LandManagementModule.cs` 252-275). The recording's
/// `landdata_replaced` says the pin swaps every `LandData` for a copy even
/// when the request asked for no write; that swap is unobservable to a caller,
/// so the mirror's value copy replaces it (docs/found/Q696.md).
#[tokio::test]
async fn the_recorded_reset_cases_write_what_the_pin_writes() {
    let recorded = fixture();
    let world = &recorded["world"];
    let cases = recorded["cases"].as_array().expect("the cases");
    // An empty or short section would satisfy every assert below while
    // comparing nothing, so the count is asserted first.
    assert_eq!(cases.len(), 49, "the fixture carries 49 reset cases");
    for case in cases {
        let label = case["label"].as_str().expect("a label");
        assert!(
            case["body_ran"].as_bool().expect("a flag"),
            "{label}: every recorded case reaches the pin's body"
        );
        let frame = Arc::new(
            TerrainFrame::start_region(None, Some(mirror_world(world)))
                .unwrap_or_else(|error| panic!("{label}: {error}")),
        );
        let admin = RemoteAdmin::new(&settings("s3cret-pass"), Some(Arc::clone(&frame)))
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        // The pin's logger, captured: this thread's default, set before the
        // request runs. `handle` is synchronous, so the body's lines land on
        // it; a global install would be process-wide state shared with every
        // other test in this binary.
        let lines = Arc::new(Mutex::new(Vec::<u8>::new()));
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(CapturedLines(Arc::clone(&lines)))
            .finish();
        let _guard = tracing::subscriber::set_default(subscriber);
        let request = case["request"].as_str().expect("a request");
        let caller = "127.0.0.1".parse().expect("the recorded caller");
        let reply = admin.handle(request.as_bytes(), caller, false);
        let Reply::Xml { body, cors: true } = reply else {
            panic!(
                "{label}: the pin's answer is the XML reply a found method carries, with the CORS header 1260 adds"
            );
        };
        // The reply the pin's serializer wrote, byte for byte.
        assert_eq!(
            body,
            hex(case["reply_hex"].as_str().expect("hex")),
            "{label}: the reply the pinned InvokeXmlRpcMethod wrote"
        );
        // The lines the pin's logger emitted, in its order, with the prefix
        // stripped as Q688's convention has it.
        let expected_logs: Vec<String> = case["logs"]
            .as_array()
            .expect("the logs")
            .iter()
            .map(|line| {
                let line = line.as_str().expect("a log line");
                line.strip_prefix("[RADMIN]: ")
                    .unwrap_or_else(|| {
                        panic!("{label}: the recorded line carries the pin's prefix: {line:?}")
                    })
                    .to_owned()
            })
            .collect();
        // The pin's method writes exactly two lines whenever its body runs —
        // the request line (2286-2289) and the completion line (2307) — so the
        // recorded count is asserted before the comparison below: a recording
        // whose logs section came back short or empty, and a capture broken by
        // a target-spelling move, would otherwise pass on two empty vectors
        // and leave the two required lines unproven for every case.
        assert_eq!(
            expected_logs.len(),
            2,
            "{label}: the pin's method logs the request line and the completion line"
        );
        let captured = {
            let buffer = lines.lock().unwrap_or_else(|poison| poison.into_inner());
            captured_messages(&buffer)
        };
        assert!(
            !captured.is_empty(),
            "{label}: the run logged at the remote-admin target"
        );
        assert_eq!(captured, expected_logs, "{label}: the log lines");
        drop(_guard);
        // The store the pin's parcels kept: a no-op door behind the request
        // answers with the map the frame holds once the request has run.
        let map = frame
            .reset_land(ResetLand {
                group: None,
                music: None,
                flags: None,
            })
            .expect("the frame serves")
            .wait()
            .await
            .expect("the answer")
            .expect("the region holds a map");
        let expected = case["parcels"].as_array().expect("the parcels");
        assert_eq!(
            map.parcels().len(),
            expected.len(),
            "{label}: the parcel count"
        );
        for (parcel, record) in map.parcels().iter().zip(expected) {
            assert_eq!(
                parcel.local_id,
                record["local_id"].as_i64().expect("a local id") as i32,
                "{label}: local_id"
            );
            assert_eq!(
                parcel.name,
                record["name"].as_str().expect("a name"),
                "{label}: name"
            );
            assert_eq!(
                parcel.owner.to_string(),
                record["owner"].as_str().expect("an owner"),
                "{label}: owner"
            );
            assert_eq!(
                parcel.group.to_string(),
                record["group"].as_str().expect("a group"),
                "{label}: group"
            );
            assert_eq!(
                &*parcel.music_url,
                record["music_url"].as_str().expect("a music url"),
                "{label}: music_url"
            );
            assert_eq!(
                parcel.flags,
                record["flags"].as_u64().expect("flags") as u32,
                "{label}: flags"
            );
            assert_eq!(
                parcel.group_owned,
                record["is_group_owned"].as_bool().expect("a flag"),
                "{label}: is_group_owned"
            );
        }
    }
}

/// The frame-less region (Q696's self-review): a body with no frame behind it
/// skips the pin's scene loop entirely — the reply is the `success` true the
/// pin wrote for every recorded case, and the region's own map stands
/// untouched, the pin's server whose scene manager holds none
/// (docs/found/Q696.md records the path).
#[tokio::test]
async fn a_region_without_a_frame_answers_the_reply_and_writes_nothing() {
    // A throwaway subscriber for this whole test, and not decoration. A
    // tracing callsite caches its `Interest` process-wide on first
    // registration, and the registering thread's default decides it: a thread
    // holding no default registers against `Dispatch::none()`, whose
    // subscriber answers `Interest::never()` (tracing-core 0.1.36,
    // `DefaultCallsite::register` through `rebuild_callsite_interest` and the
    // JustOne rebuilder's `get_default`), and from then on every execution of
    // that callsite on every thread skips the event — even one holding a live
    // subscriber. Only a new `Dispatch` (any `set_default`) rebuilds the
    // cache; dropping a guard does not.
    //
    // This test and `the_recorded_reset_cases_write_what_the_pin_writes` run
    // on separate threads of this binary and drive the same compiled
    // `reset_land` body, so both share its two log callsites (one static per
    // macro expansion). When this thread won one of those registrations first
    // without a subscriber of its own, the other test's capture came back a
    // line short — the overflow leg's red at loadavg 76 on 2026-12-15, which
    // docs/found/Q696.md records with a deterministic repro. The subscriber
    // here keeps every execution of these callsites under a live default, so
    // no registration can cache never for the whole binary.
    let sink = Arc::new(Mutex::new(Vec::<u8>::new()));
    let _sink_guard = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(CapturedLines(Arc::clone(&sink)))
            .finish(),
    );
    let recorded = fixture();
    let world = &recorded["world"];
    let cases = recorded["cases"].as_array().expect("the cases");
    // An empty or short section would satisfy every assert below while
    // comparing nothing, so the count is asserted first.
    assert_eq!(cases.len(), 49, "the fixture carries 49 reset cases");
    for case in cases {
        let label = case["label"].as_str().expect("a label");
        let frame = Arc::new(
            TerrainFrame::start_region(None, Some(mirror_world(world)))
                .unwrap_or_else(|error| panic!("{label}: {error}")),
        );
        // The region's own map as it stands, startup geometry included: a
        // second mirror would differ from this map in the fresh v4 ids and in
        // the boxes `update_geometry` filled at startup, and prove nothing
        // about the write.
        let before = frame
            .parcels()
            .expect("the region holds a map")
            .parcels()
            .to_vec();
        let admin = RemoteAdmin::new(&settings("s3cret-pass"), None)
            .unwrap_or_else(|error| panic!("{label}: {error}"));
        let request = case["request"].as_str().expect("a request");
        let caller = "127.0.0.1".parse().expect("the recorded caller");
        let reply = admin.handle(request.as_bytes(), caller, false);
        let Reply::Xml { body, cors: true } = reply else {
            panic!("{label}: the frame-less body answers the same XML reply");
        };
        assert_eq!(
            body,
            hex(case["reply_hex"].as_str().expect("hex")),
            "{label}: the frame-less body answers the reply the pin wrote"
        );
        // The region's own parcels stand: no frame, no write.
        let held = frame.parcels().expect("the region holds a map");
        assert_eq!(
            held.parcels(),
            before.as_slice(),
            "{label}: the map stands untouched"
        );
    }
}

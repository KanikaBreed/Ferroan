// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The wind oracle replay: every scenario in `fixtures/wind/round.json`,
//! recorded from the pinned C# by `cargo xtask wind generate`, replayed
//! through the Rust port. The inputs (the ini texts, the key tables, the
//! call sequences) are mirrored here from `tools/wind-oracle/Program.cs`;
//! every expected verdict, warning line and packet byte comes from the
//! fixture, so a changed pin shows up as a red test here.
//!
//! The fixture records the exception type Nini threw (`throw:FormatException`
//! and friends); the Rust getters report one `ConfigThrow` without a type, so
//! a recorded throw only has to be a throw on this side. The fixture's exact
//! type stays the evidence of what the pin did.

use super::*;
use crate::wind_volumes::{WindVolume, WindVolumeShape, WindVolumeSpec, read_finite};
use serde_json::Value;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

const ROUND: &str = include_str!("../../../fixtures/wind/round.json");

fn round() -> Value {
    serde_json::from_str(ROUND).expect("the wind fixture parses")
}

/// The bytes the pinned compressor recorded for one named packet case.
///
/// A test that wants to assert on a packet compares against this and not
/// against a second run of `compress::wind_layer_data`, which is the code the
/// item is answerable for: the recording is the pin's, so the assertion can go
/// red when the encoder is wrong, and `the_wind_layer_bytes_match_the_pinned_compressor`
/// requires the encoder to produce these bytes for the matrix.
pub(crate) fn recorded_packet_hex(name: &str) -> String {
    let round = round();
    let cases = round["packets"]
        .as_array()
        .expect("the fixture carries the packets");
    for case in cases {
        if case["name"].as_str() == Some(name) {
            return case["hex"]
                .as_str()
                .expect("the recorded bytes")
                .to_string();
        }
    }
    panic!("the fixture carries no packet case named {name}");
}

/// One recorded scenario's lines, in order.
fn scenario(round: &Value, section: &str, name: &str) -> Vec<String> {
    round[section]
        .as_array()
        .unwrap_or_else(|| panic!("the fixture carries the {section} section"))
        .iter()
        .find(|entry| entry["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("the {section} fixture carries the {name} scenario"))["lines"]
        .as_array()
        .unwrap_or_else(|| panic!("the {name} scenario carries lines"))
        .iter()
        .map(|line| line.as_str().expect("a string line").to_string())
        .collect()
}

fn f32_hex(value: f32) -> String {
    format!("{:08x}", value.to_bits())
}

fn vec_hex(v: [f32; 3]) -> String {
    format!("{},{},{}", f32_hex(v[0]), f32_hex(v[1]), f32_hex(v[2]))
}

fn fixture_f32(hex: &str) -> f32 {
    f32::from_bits(u32::from_str_radix(hex, 16).expect("the fixture carries f32 bits"))
}

fn creator7() -> Uuid {
    Uuid::parse_str("00000007-0000-0000-0000-000000000000").expect("a fixture UUID")
}

fn creator8() -> Uuid {
    Uuid::parse_str("00000008-0000-0000-0000-000000000000").expect("a fixture UUID")
}

fn creator9() -> Uuid {
    Uuid::parse_str("00000009-0000-0000-0000-000000000000").expect("a fixture UUID")
}

fn owner_b() -> Uuid {
    Uuid::parse_str("0000000b-0000-0000-0000-000000000000").expect("a fixture UUID")
}

fn creator_c() -> Uuid {
    Uuid::parse_str("0000000c-0000-0000-0000-000000000000").expect("a fixture UUID")
}

fn creator_d() -> Uuid {
    Uuid::parse_str("0000000d-0000-0000-0000-000000000000").expect("a fixture UUID")
}

fn spec() -> WindVolumeSpec {
    spec_at(
        WindVolumeShape::Sphere,
        [10.0, 20.0, 30.0],
        5.0,
        0.0,
        0.5,
        10.0,
        [1.0, 2.0, 3.0],
    )
}

#[allow(clippy::too_many_arguments)]
fn spec_at(
    shape: WindVolumeShape,
    center: [f32; 3],
    radius: f32,
    height: f32,
    falloff: f32,
    lifetime: f32,
    velocity: [f32; 3],
) -> WindVolumeSpec {
    WindVolumeSpec {
        shape,
        center,
        radius,
        height,
        falloff_start: falloff,
        lifetime_seconds: lifetime,
        velocity,
    }
}

/// The line the oracle's C# writes for a stored volume.
fn volume_line(v: &WindVolume) -> String {
    format!(
        "volume {} creator={} owner={} shape={:?} center={} radius={} height={} falloff={} velocity={} created={} expires={}",
        v.id,
        v.creator_object,
        v.owner,
        v.shape,
        vec_hex(v.center),
        f32_hex(v.radius),
        f32_hex(v.height),
        f32_hex(v.falloff_start),
        vec_hex(v.velocity),
        v.created_ms,
        v.expires_at_ms,
    )
}

fn clock_cell(start: i64) -> (ClockMs, Arc<AtomicI64>) {
    let cell = Arc::new(AtomicI64::new(start));
    let read = Arc::clone(&cell);
    (Arc::new(move || read.load(Ordering::SeqCst)), cell)
}

/// A recorded C# verdict token against the Rust one. The fixture may carry
/// the exception type the pin threw; the Rust side refuses without a type,
/// so a `throw:` token only has to be a throw here. Two float bit patterns
/// that both mean NaN compare equal: the pin's NaN carries the sign bit and
/// Rust's does not, and nothing downstream can tell them apart.
fn same_token(expected: &str, actual: &str, context: &str) {
    if expected.starts_with("throw:") {
        assert_eq!(
            actual, "throw",
            "{context}: the pin threw {expected}, Ferroan must refuse it too"
        );
    } else if is_f32_hex(expected) && is_f32_hex(actual) && fixture_f32(expected).is_nan() {
        assert!(
            fixture_f32(actual).is_nan(),
            "{context}: the pin recorded NaN, Ferroan must too"
        );
    } else {
        assert_eq!(expected, actual, "{context}");
    }
}

fn is_f32_hex(text: &str) -> bool {
    text.len() == 8 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

#[test]
fn the_wind_layer_bytes_match_the_pinned_compressor() {
    let round = round();
    assert!(
        round["revision"]
            .as_str()
            .is_some_and(|rev| !rev.is_empty()),
        "the fixture records the pin revision"
    );
    let cases = round["packets"]
        .as_array()
        .expect("the fixture carries the packets");
    assert_eq!(cases.len(), 9, "the nine recorded matrices");
    for case in cases {
        let name = case["name"].as_str().expect("a packet name");
        assert_eq!(
            case["type"].as_u64().expect("a layer type") as u8,
            compress::WIND_LAYER,
            "{name}: the wind layer type is TerrainPatch.LayerType.Wind"
        );
        let mut cells = [[0.0f32; 2]; 256];
        for (column, axis) in [("xs", 0usize), ("ys", 1)] {
            let values: Vec<f32> = case[column]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: the fixture carries {column}"))
                .iter()
                .map(|hex| fixture_f32(hex.as_str().expect("an f32 hex")))
                .collect();
            assert_eq!(values.len(), 256, "{name}: {column} carries 256 cells");
            for (i, value) in values.iter().enumerate() {
                cells[i][axis] = *value;
            }
        }
        let data = compress::wind_layer_data(&cells);
        let hex: String = data.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(
            hex,
            case["hex"].as_str().expect("the recorded bytes"),
            "{name}: the wind LayerData bytes are the pinned compressor's"
        );
    }
}

/// The header of the packet `SendWindData` sends, recorded from the pinned
/// assembly rather than read off the call site: `CreateLayerDataPacketStandardSize`
/// constructs a `LayerDataPacket` whose header is reliable and not zero-coded,
/// `SendWindData`'s one line leaves the flag byte at `MSG_RELIABLE` alone, the
/// header is Ferroan's own `LayerData` message, and the pin's `MSG_*` constants
/// are the bits Ferroan's wire layer writes. The circuit test asserts the same
/// two flags on the datagram that leaves
/// (`the_wind_packet_leaves_reliable_and_zero_coded`), and
/// `a_lost_wind_update_is_resent_until_the_viewer_acks` on the resend the
/// reliable bit buys.
#[test]
fn the_wind_packet_header_is_reliable_like_the_pins() {
    let header = &round()["windHeader"];
    assert!(
        header["reliable"]
            .as_bool()
            .expect("the recorded reliable bit"),
        "the pin's wind LayerData is reliable"
    );
    assert!(
        !header["zerocodedAsConstructed"]
            .as_bool()
            .expect("the recorded zero-code bit"),
        "the constructor leaves the zero-code bit off; SendWindData sets it"
    );
    assert!(
        !header["resent"].as_bool().expect("the recorded resent bit"),
        "a fresh packet is not a resend"
    );
    assert!(
        !header["appendedAcks"]
            .as_bool()
            .expect("the recorded appended-acks bit"),
        "a fresh packet carries no appended acks"
    );
    // The recorded header is Ferroan's own LayerData message: the template
    // declares `LayerData High 11` (`crates/ferroan-protocol/
    // message_template.msg` 3226) and the pin's constructed packet carries id
    // 11 at High, which is the message Ferroan writes.
    assert_eq!(header["id"].as_u64().expect("the recorded packet id"), 11);
    assert_eq!(
        header["frequency"]
            .as_str()
            .expect("the recorded frequency"),
        "High",
        "the template's `LayerData High`"
    );
    assert_eq!(
        <ferroan_protocol::msgs::LayerData as ferroan_protocol::Msg>::ID,
        ferroan_protocol::MsgId::High(11),
        "Ferroan's LayerData is the message the pin's header names"
    );
    // The flag byte after that one line: the header's reliable bit and the
    // zero-code bit `SendWindData` asks for, which the send path keeps because
    // the coded form is not longer than the raw one for this body
    // (`LLUDPServer.SendPacketData`, and Ferroan's `build_raw` applies the same
    // rule). The reliable bit is what this fix turns on: an unreliable wind
    // packet leaves at `ZEROCODED` alone and never enters the retry window.
    let flags = header["flagsAfterZerocodeLine"]
        .as_u64()
        .expect("the recorded flag byte") as u8;
    assert_ne!(
        flags & ferroan_protocol::PacketFlags::RELIABLE,
        0,
        "the pin's wind packet carries MSG_RELIABLE"
    );
    assert_eq!(
        flags,
        ferroan_protocol::PacketFlags::RELIABLE | ferroan_protocol::PacketFlags::ZEROCODED
    );
    assert_eq!(
        header["msgReliable"].as_u64().expect("MSG_RELIABLE") as u8,
        ferroan_protocol::PacketFlags::RELIABLE
    );
    assert_eq!(
        header["msgZerocoded"].as_u64().expect("MSG_ZEROCODED") as u8,
        ferroan_protocol::PacketFlags::ZEROCODED
    );
    assert_eq!(
        header["msgResent"].as_u64().expect("MSG_RESENT") as u8,
        ferroan_protocol::PacketFlags::RESENT
    );
    assert_eq!(
        header["msgAppendedAcks"]
            .as_u64()
            .expect("MSG_APPENDED_ACKS") as u8,
        ferroan_protocol::PacketFlags::ACK
    );
}

#[test]
fn the_store_disabled_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let store = WindVolumeStore::new(false, None, Some(clock));
    let mut out = Vec::new();
    out.push(format!(
        "create {}",
        store.create(creator7(), creator8(), &spec())
    ));
    out.push(format!("count {}", store.count()));
    out.push(format!("sample {}", vec_hex(store.sample([0.0; 3]))));
    out.push(format!("list {}", store.list(Uuid::nil()).len()));
    out.push(format!("clear {}", store.clear()));
    assert_eq!(out, scenario(&round(), "store", "disabled"));
}

#[test]
fn the_store_rules_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    // The object cap would cut the successful creates short; the scenario is
    // about the validation rules, so the oracle lifts that cap only.
    let store = WindVolumeStore::new(
        true,
        Some(WindVolumeLimits {
            max_volumes_object: 100,
            ..WindVolumeLimits::default()
        }),
        Some(clock),
    );
    let mut out = Vec::new();
    macro_rules! create {
        ($label:literal, $spec:expr) => {
            out.push(format!(
                "create {} {}",
                $label,
                store.create(creator7(), creator8(), &$spec)
            ));
        };
    }
    create!("base", spec());
    create!(
        "radius_zero",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            0.0,
            0.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "radius_negative",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            -5.0,
            0.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "radius_nan",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            f32::NAN,
            0.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "center_nan",
        spec_at(
            WindVolumeShape::Sphere,
            [f32::NAN, 0.0, 0.0],
            5.0,
            0.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "velocity_nan",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            10.0,
            [0.0, f32::NAN, 0.0]
        )
    );
    create!(
        "cylinder_height_zero",
        spec_at(
            WindVolumeShape::Cylinder,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "cylinder_height_negative",
        spec_at(
            WindVolumeShape::Cylinder,
            [10.0, 20.0, 30.0],
            5.0,
            -3.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "cylinder_height_nan",
        spec_at(
            WindVolumeShape::Cylinder,
            [10.0, 20.0, 30.0],
            5.0,
            f32::NAN,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "falloff_negative",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            -0.1,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "falloff_over",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            1.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "falloff_nan",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            f32::NAN,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "lifetime_zero",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            0.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "lifetime_negative",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            -1.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "lifetime_nan",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            f32::NAN,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "radius_over",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            129.0,
            0.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "cylinder_height_over",
        spec_at(
            WindVolumeShape::Cylinder,
            [10.0, 20.0, 30.0],
            5.0,
            513.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "lifetime_over",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            3601.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "speed_over",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            10.0,
            [51.0, 0.0, 0.0]
        )
    );
    // The caps are `>=`, so the boundary values are accepted.
    create!(
        "radius_boundary",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            128.0,
            0.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "cylinder_height_boundary",
        spec_at(
            WindVolumeShape::Cylinder,
            [10.0, 20.0, 30.0],
            5.0,
            512.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "speed_boundary",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            10.0,
            [30.0, 40.0, 0.0]
        )
    );
    // The rules come before the caps, and the caps in this order.
    create!(
        "radius_and_lifetime_over",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            129.0,
            0.0,
            0.5,
            3601.0,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "lifetime_and_speed_over",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            3601.0,
            [51.0, 0.0, 0.0]
        )
    );
    out.push(format!("count {}", store.count()));
    // The lifetime product is a float multiply, then the cast. The fractional
    // volumes are listed too, so their expiry times are recorded: 2.675
    // seconds must expire 2675 ms out, which an f64 product truncates to 2674.
    create!(
        "fractional",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            2.675,
            [1.0, 2.0, 3.0]
        )
    );
    create!(
        "fractional_small",
        spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            0.1,
            [1.0, 2.0, 3.0]
        )
    );
    for v in store.list(Uuid::nil()) {
        out.push(volume_line(&v));
    }
    assert_eq!(out, scenario(&round(), "store", "rules"));
}

#[test]
fn the_store_caps_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let store = WindVolumeStore::new(true, None, Some(clock));
    let mut out = Vec::new();
    for i in 0..4 {
        out.push(format!(
            "create A{i} {}",
            store.create(creator7(), creator8(), &spec())
        ));
    }
    out.push(format!(
        "create A4 {}",
        store.create(creator7(), creator8(), &spec())
    ));
    // A nil creator skips the object cap.
    for i in 0..6 {
        out.push(format!(
            "create nil{i} {}",
            store.create(Uuid::nil(), creator8(), &spec())
        ));
    }
    for i in 0..4 {
        out.push(format!(
            "create B{i} {}",
            store.create(creator9(), creator8(), &spec())
        ));
    }
    out.push(format!(
        "create B4 {}",
        store.create(creator9(), creator8(), &spec())
    ));
    out.push(format!(
        "create C {}",
        store.create(creator9(), creator7(), &spec())
    ));
    out.push(format!(
        "create D {}",
        store.create(creator8(), creator7(), &spec())
    ));
    out.push(format!(
        "create E {}",
        store.create(owner_b(), creator7(), &spec())
    ));
    out.push(format!(
        "create F {}",
        store.create(creator_c(), creator7(), &spec())
    ));
    out.push(format!(
        "create G {}",
        store.create(creator_d(), creator7(), &spec())
    ));
    out.push(format!("count {}", store.count()));
    assert_eq!(out, scenario(&round(), "store", "caps"));
}

#[test]
fn the_store_remove_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let store = WindVolumeStore::new(true, None, Some(clock));
    store.create(creator7(), creator8(), &spec());
    store.create(creator7(), creator8(), &spec());
    store.create(creator9(), creator8(), &spec());
    let mut out = Vec::new();
    out.push(format!("remove 1 nil {}", store.remove(1, Uuid::nil())));
    out.push(format!("remove 1 again {}", store.remove(1, Uuid::nil())));
    out.push(format!("remove 2 wrong {}", store.remove(2, creator9())));
    out.push(format!("remove 2 right {}", store.remove(2, creator7())));
    out.push(format!(
        "remove_by_creator A {}",
        store.remove_by_creator(creator7())
    ));
    out.push(format!(
        "create after {}",
        store.create(creator9(), creator8(), &spec())
    ));
    out.push(format!(
        "remove_by_creator B {}",
        store.remove_by_creator(creator9())
    ));
    out.push(format!(
        "create A {}",
        store.create(creator7(), creator8(), &spec())
    ));
    out.push(format!(
        "create A again {}",
        store.create(creator7(), creator8(), &spec())
    ));
    out.push(format!("clear {}", store.clear()));
    out.push(format!("count {}", store.count()));
    out.push(format!(
        "create after clear {}",
        store.create(creator7(), creator8(), &spec())
    ));
    assert_eq!(out, scenario(&round(), "store", "remove"));
}

#[test]
fn the_store_expiry_scenario_matches_the_pin() {
    let (clock, cell) = clock_cell(1000);
    let store = WindVolumeStore::new(true, None, Some(clock));
    store.create(
        creator7(),
        creator8(),
        &spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            10.0,
            [1.0, 2.0, 3.0],
        ),
    );
    let mut out = Vec::new();
    out.push(format!("count alive {}", store.count()));
    cell.store(10_999, Ordering::SeqCst);
    out.push(format!("count 9999 {}", store.count()));
    out.push(format!(
        "sample 9999 {}",
        vec_hex(store.sample([10.0, 20.0, 30.0]))
    ));
    cell.store(11_000, Ordering::SeqCst);
    out.push(format!("count 10000 {}", store.count()));
    out.push(format!(
        "sample expired {}",
        vec_hex(store.sample([10.0, 20.0, 30.0]))
    ));
    out.push(format!("list expired {}", store.list(Uuid::nil()).len()));
    cell.store(12_000, Ordering::SeqCst);
    store.prune_expired();
    out.push(format!("count pruned {}", store.count()));
    out.push(format!(
        "create after prune {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Sphere,
                [10.0, 20.0, 30.0],
                5.0,
                0.0,
                0.5,
                60.0,
                [1.0, 2.0, 3.0]
            )
        )
    ));
    cell.store(72_000, Ordering::SeqCst);
    out.push(format!("count second expired {}", store.count()));
    store.prune_expired();
    out.push(format!("count second pruned {}", store.count()));
    out.push(format!(
        "create after second {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Sphere,
                [10.0, 20.0, 30.0],
                5.0,
                0.0,
                0.5,
                60.0,
                [1.0, 2.0, 3.0]
            )
        )
    ));
    assert_eq!(out, scenario(&round(), "store", "expiry"));
}

#[test]
fn the_store_sample_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let store = WindVolumeStore::new(true, None, Some(clock));
    store.create(
        creator7(),
        creator8(),
        &spec_at(
            WindVolumeShape::Sphere,
            [0.0, 0.0, 0.0],
            10.0,
            0.0,
            0.5,
            60.0,
            [1.0, 2.0, 3.0],
        ),
    );
    let mut out = Vec::new();
    out.push(format!("center {}", vec_hex(store.sample([0.0, 0.0, 0.0]))));
    out.push(format!(
        "falloff_start {}",
        vec_hex(store.sample([5.0, 0.0, 0.0]))
    ));
    out.push(format!(
        "inside_falloff {}",
        vec_hex(store.sample([6.0, 0.0, 0.0]))
    ));
    out.push(format!("edge {}", vec_hex(store.sample([10.0, 0.0, 0.0]))));
    out.push(format!(
        "outside {}",
        vec_hex(store.sample([10.5, 0.0, 0.0]))
    ));
    out.push(format!(
        "below {}",
        vec_hex(store.sample([0.0, 0.0, -20.0]))
    ));
    out.push(format!(
        "nan_point {}",
        vec_hex(store.sample([f32::NAN, 0.0, 0.0]))
    ));
    // Two volumes at one point: the sum clamps to the speed cap.
    store.create(
        creator9(),
        creator8(),
        &spec_at(
            WindVolumeShape::Sphere,
            [0.0, 0.0, 0.0],
            10.0,
            0.0,
            0.5,
            60.0,
            [30.0, 40.0, 0.0],
        ),
    );
    out.push(format!(
        "clamped_sum {}",
        vec_hex(store.sample([0.0, 0.0, 0.0]))
    ));
    out.push(format!(
        "clamped_falloff {}",
        vec_hex(store.sample([6.0, 0.0, 0.0]))
    ));
    assert_eq!(out, scenario(&round(), "store", "sample"));
}

#[test]
fn the_store_cylinder_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let store = WindVolumeStore::new(true, None, Some(clock));
    store.create(
        creator7(),
        creator8(),
        &spec_at(
            WindVolumeShape::Cylinder,
            [0.0, 0.0, 0.0],
            4.0,
            20.0,
            0.5,
            60.0,
            [0.0, 5.0, 0.0],
        ),
    );
    let mut out = Vec::new();
    out.push(format!("center {}", vec_hex(store.sample([0.0, 0.0, 0.0]))));
    out.push(format!(
        "horizontal_falloff {}",
        vec_hex(store.sample([3.0, 0.0, 0.0]))
    ));
    out.push(format!(
        "horizontal_edge {}",
        vec_hex(store.sample([4.0, 0.0, 0.0]))
    ));
    out.push(format!(
        "horizontal_outside {}",
        vec_hex(store.sample([4.5, 0.0, 0.0]))
    ));
    // The cylinder stands on Z: a Y displacement leaves its radius.
    out.push(format!(
        "y_is_horizontal {}",
        vec_hex(store.sample([0.0, 7.0, 0.0]))
    ));
    out.push(format!(
        "vertical_inside {}",
        vec_hex(store.sample([0.0, 0.0, 7.0]))
    ));
    out.push(format!(
        "vertical_falloff {}",
        vec_hex(store.sample([0.0, 0.0, 9.0]))
    ));
    out.push(format!(
        "vertical_edge {}",
        vec_hex(store.sample([0.0, 0.0, 10.0]))
    ));
    out.push(format!(
        "vertical_outside {}",
        vec_hex(store.sample([0.0, 0.0, 10.5]))
    ));
    out.push("height_ignored_for_sphere".to_string());
    assert_eq!(out, scenario(&round(), "store", "cylinder"));
}

#[test]
fn the_store_limits_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let tight = WindVolumeLimits {
        max_volumes_region: 2,
        max_volumes_object: 1,
        max_radius: 10.0,
        max_height: 20.0,
        max_speed: 5.0,
        max_lifetime_seconds: 60.0,
    };
    let store = WindVolumeStore::new(true, Some(tight), Some(clock));
    let good = spec_at(
        WindVolumeShape::Sphere,
        [10.0, 20.0, 30.0],
        10.0,
        0.0,
        0.5,
        60.0,
        [3.0, 4.0, 0.0],
    );
    let mut out = Vec::new();
    out.push(format!(
        "create one {}",
        store.create(creator7(), creator8(), &good)
    ));
    out.push(format!(
        "create two {}",
        store.create(creator9(), creator8(), &good)
    ));
    out.push(format!(
        "create third {}",
        store.create(owner_b(), creator8(), &good)
    ));
    // The rules are checked before the caps, so these answer with the rule
    // code even though the region is full.
    out.push(format!(
        "create radius over {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Sphere,
                [10.0, 20.0, 30.0],
                10.5,
                0.0,
                0.5,
                10.0,
                [1.0, 2.0, 3.0]
            )
        )
    ));
    out.push(format!(
        "create height over {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Cylinder,
                [10.0, 20.0, 30.0],
                5.0,
                21.0,
                0.5,
                10.0,
                [1.0, 2.0, 3.0]
            )
        )
    ));
    out.push(format!(
        "create speed over {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Sphere,
                [10.0, 20.0, 30.0],
                5.0,
                0.0,
                0.5,
                10.0,
                [5.5, 0.0, 0.0]
            )
        )
    ));
    out.push(format!(
        "create lifetime over {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Sphere,
                [10.0, 20.0, 30.0],
                5.0,
                0.0,
                0.5,
                61.0,
                [1.0, 2.0, 3.0]
            )
        )
    ));
    // A zero speed cap accepts a zero velocity and zeroes any sum.
    let (zero_clock, _zero_cell) = clock_cell(1000);
    let zeroed = WindVolumeStore::new(
        true,
        Some(WindVolumeLimits {
            max_speed: 0.0,
            ..WindVolumeLimits::default()
        }),
        Some(zero_clock),
    );
    zeroed.create(
        creator7(),
        creator8(),
        &spec_at(
            WindVolumeShape::Sphere,
            [10.0, 20.0, 30.0],
            5.0,
            0.0,
            0.5,
            10.0,
            [0.0, 0.0, 0.0],
        ),
    );
    out.push(format!(
        "zero_cap_sample {}",
        vec_hex(zeroed.sample([10.0, 20.0, 30.0]))
    ));
    assert_eq!(out, scenario(&round(), "store", "limits"));
}

#[test]
fn the_console_off_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let store = WindVolumeStore::new(false, None, Some(clock));
    let mut lines = Vec::new();
    volume_console::list(&store, "Test Region", 1000, &mut |line| lines.push(line));
    let removed = volume_console::clear(&store, "Test Region", &[], &mut |line| lines.push(line));
    let mut out = vec![format!("removed {removed}")];
    out.extend(lines.iter().map(|line| format!("line|{line}")));
    assert_eq!(out, scenario(&round(), "console", "off"));
}

#[test]
fn the_console_list_scenario_matches_the_pin() {
    let (clock, cell) = clock_cell(1000);
    // Every store in the C# scenario reads the same `now` variable.
    let store = WindVolumeStore::new(true, None, Some(clock.clone()));
    store.create(creator7(), creator8(), &spec());
    store.create(
        creator7(),
        creator8(),
        &spec_at(
            WindVolumeShape::Cylinder,
            [10.0, 20.0, 30.0],
            5.0,
            40.0,
            0.5,
            10.0,
            [1.25, 0.0, -2.5],
        ),
    );
    let mut lines = Vec::new();
    macro_rules! emit {
        () => {
            volume_console::list(
                &store,
                "Test Region",
                cell.load(Ordering::SeqCst),
                &mut |line| lines.push(line),
            )
        };
    }
    emit!();
    cell.store(6_000, Ordering::SeqCst);
    emit!();
    cell.store(12_000, Ordering::SeqCst);
    emit!();
    store.prune_expired();
    emit!();
    // The cap line reads the store's own limits.
    let limited = WindVolumeStore::new(
        true,
        Some(WindVolumeLimits {
            max_volumes_region: 2,
            ..WindVolumeLimits::default()
        }),
        Some(clock.clone()),
    );
    limited.create(creator7(), creator8(), &spec());
    let mut limited_lines = Vec::new();
    volume_console::list(&limited, "R", 12_000, &mut |line| limited_lines.push(line));
    let mut out = vec!["empty".to_string(), "count 0".to_string()];
    out.extend(lines.iter().map(|line| format!("line|{line}")));
    out.extend(limited_lines.iter().map(|line| format!("limited|{line}")));
    // An empty region lists the header only.
    let empty = WindVolumeStore::new(true, None, Some(clock));
    let mut empty_lines = Vec::new();
    volume_console::list(&empty, "Empty", 12_000, &mut |line| empty_lines.push(line));
    out.extend(empty_lines.iter().map(|line| format!("empty|{line}")));
    assert_eq!(out, scenario(&round(), "console", "list"));
}

/// The console's two-decimal text at the values that decide its rule: the
/// fixture records what the pin's `0.##` writes for the format's exact binary
/// midpoints (1.125, 0.125, 2.625, 0.625, 3.625 and -0.625, so the rounding
/// mode is pinned and not only the digit count), for the values whose exact
/// binary form sits below the midpoint their seven-significant-digit spelling
/// reaches (1.135, 2.675 and 0.615, which the pin rounds up), and for centres
/// past seven significant digits (100000.13, 1234567.9 and -1.135, whose
/// spelling drops the digits it cannot carry).
#[test]
fn the_console_rounding_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let store = WindVolumeStore::new(true, None, Some(clock));
    let mut out = Vec::new();
    out.push(format!(
        "create midpoint {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Cylinder,
                [1.125, 0.125, 2.625],
                0.625,
                3.625,
                0.5,
                10.0,
                [0.125, -0.625, 1.125],
            ),
        )
    ));
    out.push(format!(
        "create seven digits {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Cylinder,
                [1.135, 2.675, 0.615],
                0.625,
                3.625,
                0.5,
                10.0,
                [1.0, 2.0, 3.0],
            ),
        )
    ));
    out.push(format!(
        "create wide {}",
        store.create(
            creator7(),
            creator8(),
            &spec_at(
                WindVolumeShape::Cylinder,
                [100000.13, 1234567.9, -1.135],
                0.625,
                3.625,
                0.5,
                10.0,
                [1.0, 2.0, 3.0],
            ),
        )
    ));
    let mut lines = Vec::new();
    volume_console::list(&store, "Test Region", 1000, &mut |line| lines.push(line));
    out.extend(lines.into_iter().map(|line| format!("line|{line}")));
    assert_eq!(out, scenario(&round(), "console", "rounding"));
}

fn clear_case(store: &WindVolumeStore, out: &mut Vec<String>, name: &str, args: &[String]) {
    let mut lines = Vec::new();
    let removed = volume_console::clear(store, "R", args, &mut |line| lines.push(line));
    out.push(format!("clear {name} removed {removed}"));
    out.extend(lines.iter().map(|line| format!("line|{line}")));
}

#[test]
fn the_console_clear_scenario_matches_the_pin() {
    let (clock, _cell) = clock_cell(1000);
    let store = WindVolumeStore::new(true, None, Some(clock));
    store.create(creator7(), creator8(), &spec());
    store.create(creator7(), creator8(), &spec());
    store.create(creator9(), creator8(), &spec());
    let mut out = Vec::new();
    let words = |args: &[&str]| {
        args.iter()
            .map(|arg| arg.to_string())
            .collect::<Vec<String>>()
    };
    clear_case(&store, &mut out, "all", &words(&[]));
    clear_case(&store, &mut out, "word-all", &words(&["all"]));
    clear_case(&store, &mut out, "word-ALL", &words(&["ALL"]));
    store.create(creator7(), creator8(), &spec());
    store.create(creator9(), creator8(), &spec());
    clear_case(&store, &mut out, "junk", &words(&["5x"]));
    clear_case(&store, &mut out, "missing", &words(&["9"]));
    clear_case(&store, &mut out, "zero", &words(&["0"]));
    clear_case(&store, &mut out, "negative", &words(&["-1"]));
    clear_case(&store, &mut out, "handle", &words(&["4"]));
    store.create(creator7(), creator8(), &spec());
    clear_case(
        &store,
        &mut out,
        "object-A",
        &words(&["object", &creator7().to_string()]),
    );
    clear_case(
        &store,
        &mut out,
        "object-B",
        &words(&["object", &creator9().to_string()]),
    );
    clear_case(
        &store,
        &mut out,
        "object-nil",
        &words(&["object", &Uuid::nil().to_string()]),
    );
    clear_case(&store, &mut out, "object-junk", &words(&["object", "nope"]));
    clear_case(&store, &mut out, "object-alone", &words(&["object"]));
    clear_case(&store, &mut out, "left", &words(&["5"]));
    assert_eq!(out, scenario(&round(), "console", "clear"));
}
#[test]
fn the_read_finite_verdicts_match_the_pin() {
    let round = round();
    let lines = scenario(&round, "values", "read_finite");
    // The same case table the oracle writes, with the same ini text.
    let cases: [(&str, &str, f32); 9] = [
        ("missing", "[Wind]\n", 1.0),
        ("finite", "[Wind]\nstrength = 2.5\n", 1.0),
        ("nan", "[Wind]\nstrength = NaN\n", 1.0),
        ("infinity", "[Wind]\nstrength = Infinity\n", 1.0),
        ("overflow", "[Wind]\nstrength = 1e40\n", 1.0),
        ("abbrev", "[Wind]\nstrength = inf\n", 1.0),
        ("junk", "[Wind]\nstrength = abc\n", 1.0),
        ("thousands", "[Wind]\nstrength = 1,0\n", 1.0),
        ("other_default", "[Wind]\nstrength = NaN\n", 2.5),
    ];
    let mut index = 0;
    for (name, ini, default) in cases {
        let line = lines
            .get(index)
            .unwrap_or_else(|| panic!("the fixture carries the {name} case"));
        let mut fields = line.split(' ');
        assert_eq!(fields.next(), Some("readfinite"), "{name}: the line kind");
        assert_eq!(fields.next(), Some(name), "{name}: the case name");
        let verdict = fields.next().unwrap_or_else(|| panic!("{name}: a verdict"));
        let warnings: usize = fields
            .next()
            .unwrap_or_else(|| panic!("{name}: a warning count"))
            .parse()
            .expect("a count");
        assert!(fields.next().is_none(), "{name}: no trailing fields");
        index += 1;
        let mut fixture_warnings = Vec::new();
        while index < lines.len() && lines[index].starts_with("warning|") {
            fixture_warnings.push(lines[index]["warning|".len()..].to_string());
            index += 1;
        }
        let config = Config::parse(ini).expect("the case ini parses");
        if name == "thousands" {
            // The documented divergence: Nini reads "1,0" as 10 through its
            // thousands handling; Ferroan refuses the comma, so the module
            // stays inert (docs/found/Q570.md). The fixture records the pin.
            assert_eq!(
                verdict,
                f32_hex(10.0),
                "the thousands case records the pin's 10"
            );
            assert!(
                nini_float(&config, "strength", default).is_err(),
                "Ferroan refuses the comma"
            );
            assert!(
                fixture_warnings.is_empty(),
                "the pin's thousands case warns nothing"
            );
            continue;
        }
        let mut mine = Vec::new();
        let rendered = match nini_float(&config, "strength", default) {
            Err(_) => {
                assert!(
                    verdict.starts_with("throw:"),
                    "{name}: the pin returned {verdict}, Ferroan must not refuse it"
                );
                "throw".to_string()
            }
            Ok(value) => {
                assert!(
                    !verdict.starts_with("throw:"),
                    "{name}: the pin threw {verdict}, Ferroan must refuse it too"
                );
                let result = read_finite(
                    |_| Some(value),
                    "SimpleRandomWind",
                    "strength",
                    default,
                    &mut |l| mine.push(l),
                );
                f32_hex(result)
            }
        };
        same_token(verdict, &rendered, &format!("readfinite {name}"));
        assert_eq!(mine.len(), warnings, "{name}: the warning count");
        for (want, got) in fixture_warnings.iter().zip(&mine) {
            assert_eq!(want, got, "{name}: the warning text");
        }
        assert_eq!(
            fixture_warnings.len(),
            mine.len(),
            "{name}: no warnings beyond the fixture's"
        );
    }
    assert_eq!(index, lines.len(), "every fixture line was replayed");
}

fn bool_verdict(config: &Config, key: &str) -> String {
    match nini_bool(config, key, false) {
        Ok(value) => format!("bool={value}"),
        Err(_) => "bool=throw".to_string(),
    }
}

fn int_verdict(config: &Config, key: &str) -> String {
    match nini_int(config, key, 150) {
        Ok(value) => format!("int={value}"),
        Err(_) => "int=throw".to_string(),
    }
}

fn float_verdict(config: &Config, key: &str) -> String {
    match nini_float(config, key, 1.0) {
        Ok(value) => format!("float={}", f32_hex(value)),
        Err(_) => "float=throw".to_string(),
    }
}

#[test]
fn the_nini_getter_verdicts_match_the_pin() {
    let round = round();
    let fixture = scenario(&round, "nini", "getters");
    // The same key table the oracle writes to its ini, in the same order.
    let texts: [(&str, &[&str]); 3] = [
        (
            "bool",
            &[
                "true", "false", "TRUE", "False", "t", " true ", "true x", "", "yes", "1", "0",
                "True ",
            ],
        ),
        (
            "int",
            &[
                "7",
                " 200 ",
                "abc",
                "99999999999",
                "-3",
                "7.5",
                "0x10",
                "1,0",
                "2147483648",
                "2147483647",
                "+5",
                // Rust's integer `parse` rejects a digit separator, as .NET's
                // does; the underscore is a literal-only spelling.
                "1_0",
                "1_000",
                "_7",
                "7_",
            ],
        ),
        (
            "float",
            &[
                "1.5",
                "NaN",
                "nan",
                "Infinity",
                "-Infinity",
                "inf",
                "1e40",
                ".5",
                "5.",
                "1,0",
                "abc",
                "",
                "0.1",
                "1_0.5",
                "1_0e1",
            ],
        ),
    ];
    let mut text = String::from("[Wind]\n");
    let mut keys = Vec::new();
    let mut comma_keys = Vec::new();
    let mut index = 0;
    for (_, values) in texts {
        for value in values {
            let key = format!("k{index:02}");
            text.push_str(&key);
            text.push_str(" = ");
            text.push_str(value);
            text.push('\n');
            if *value == "1,0" {
                comma_keys.push(key.clone());
            }
            keys.push(key);
            index += 1;
        }
    }
    let config = Config::parse(&text).expect("the nini ini parses");
    let mut out = Vec::new();
    for key in &keys {
        out.push(format!(
            "nini {key} {} {} {}",
            bool_verdict(&config, key),
            int_verdict(&config, key),
            float_verdict(&config, key)
        ));
    }
    out.push(format!(
        "nini missing {} {} {}",
        bool_verdict(&config, "no_such_key"),
        int_verdict(&config, "no_such_key"),
        float_verdict(&config, "no_such_key")
    ));
    assert_eq!(fixture.len(), out.len(), "every fixture line was replayed");
    for (want, got) in fixture.iter().zip(&out) {
        let want_fields: Vec<&str> = want.split(' ').collect();
        let got_fields: Vec<&str> = got.split(' ').collect();
        assert_eq!(want_fields.len(), got_fields.len(), "{want} against {got}");
        assert_eq!(want_fields[0], "nini");
        assert_eq!(want_fields[1], got_fields[1], "the key");
        for (position, (w, g)) in want_fields[2..].iter().zip(&got_fields[2..]).enumerate() {
            let getter = ["bool", "int", "float"][position];
            let prefix = format!("{getter}=");
            let w = w
                .strip_prefix(&prefix)
                .unwrap_or_else(|| panic!("{want}: a {getter} verdict"));
            let g = g
                .strip_prefix(&prefix)
                .unwrap_or_else(|| panic!("{got}: a {getter} verdict"));
            if getter == "float" && comma_keys.iter().any(|key| key == want_fields[1]) {
                // The documented divergence (docs/found/Q570.md): the pin's
                // GetFloat reads "1,0" as 10 through its thousands handling;
                // Ferroan refuses the comma and the module stays inert. The
                // fixture still records the pin's verdict.
                assert_eq!(
                    w,
                    f32_hex(10.0),
                    "{}: the pin's thousands verdict",
                    want_fields[1]
                );
                assert_eq!(g, "throw", "{}: Ferroan refuses the comma", want_fields[1]);
                continue;
            }
            same_token(w, g, &format!("nini {} {getter}", want_fields[1]));
        }
    }
}

fn same_cell(cell: &[f32; 2], wind: [f32; 3]) -> bool {
    cell[0] == wind[0] && cell[1] == wind[1] && wind[2] == 0.0
}

fn band(out: &mut Vec<String>, cells: &[[f32; 2]; 256], strength: f32) {
    let ok = cells.iter().all(|cell| {
        cell[0] >= -strength && cell[0] < strength && cell[1] >= -strength && cell[1] < strength
    });
    out.push(format!("band {} {ok}", f32_hex(strength)));
}

#[test]
fn the_plugin_facts_match_the_pin() {
    let round = round();
    let fixture = scenario(&round, "plugin", "simple_random_wind");
    let mut plugin = SimpleRandomWind::new(0x570);
    let mut out = Vec::new();
    out.push(format!("name {}", plugin.name()));
    out.push(format!("version {}", plugin.version()));
    out.push(format!("description {}", plugin.description()));
    let mut params = plugin.wind_params();
    params.sort_by_key(|(key, _)| *key);
    for (key, value) in params {
        out.push(format!("param {key} {value}"));
    }
    out.push(format!("update {}", plugin.wind_update(0)));
    let cells = plugin.wind_ll_client_array();
    out.push(format!("cells {}", cells.len()));
    band(&mut out, &cells, 1.0);
    let lookup = same_cell(&cells[16], plugin.wind_speed(8.0, 24.0, 999.0))
        && same_cell(&cells[0], plugin.wind_speed(-100.0, -100.0, 0.0))
        && same_cell(&cells[255], plugin.wind_speed(256.0, 256.0, 0.0))
        && same_cell(&cells[0], plugin.wind_speed(0.0, 0.0, -7.0));
    out.push(format!("lookup_consistent {lookup}"));
    // The pin's `(int)` cast saturates, so an absurd position lands on the
    // clamped edge and a NaN on the first cell.
    let absurd = same_cell(&cells[255], plugin.wind_speed(1e30, 1e30, 0.0))
        && same_cell(&cells[255], plugin.wind_speed(f32::MAX, f32::MAX, 0.0))
        && same_cell(&cells[0], plugin.wind_speed(-1e30, -1e30, 0.0))
        && same_cell(&cells[0], plugin.wind_speed(f32::NAN, f32::NAN, 0.0));
    out.push(format!("lookup_absurd {absurd}"));
    plugin.wind_param_set("strength", 2.5);
    out.push(format!(
        "strength {}",
        f32_hex(plugin.wind_param_get("strength").expect("strength"))
    ));
    plugin.wind_update(1);
    band(&mut out, &plugin.wind_ll_client_array(), 2.5);
    plugin.wind_param_set("nope", 5.0);
    out.push(format!(
        "strength_after_unknown_set {}",
        f32_hex(plugin.wind_param_get("strength").expect("strength"))
    ));
    match plugin.wind_param_get("nope") {
        Ok(value) => panic!("the pin throws on an unknown parameter; Ferroan returned {value}"),
        Err(message) => out.push(format!("paramget_unknown {message}")),
    }
    // WindConfig reads the strength key of the section config. The
    // non-finite case falls back to the plugin's own default of 1.0.
    let config = Config::parse("[Wind]\nstrength = 0.5\n").expect("the ini parses");
    plugin
        .wind_config(&config)
        .expect("a finite strength is accepted");
    out.push(format!(
        "strength_config {}",
        f32_hex(plugin.wind_param_get("strength").expect("strength"))
    ));
    let nan = Config::parse("[Wind]\nstrength = NaN\n").expect("the ini parses");
    plugin
        .wind_config(&nan)
        .expect("a non-finite strength falls back");
    out.push(format!(
        "strength_nan_config {}",
        f32_hex(plugin.wind_param_get("strength").expect("strength"))
    ));
    // A config without the section leaves the strength as it is.
    let none = Config::parse("[Weather]\nenabled = true\n").expect("the ini parses");
    plugin
        .wind_config(&none)
        .expect("a missing section is ignored");
    out.push(format!(
        "strength_null_config {}",
        f32_hex(plugin.wind_param_get("strength").expect("strength"))
    ));
    assert_eq!(fixture.len(), out.len(), "every fixture line was replayed");
    for (want, got) in fixture.iter().zip(&out) {
        if let Some(rest) = want.strip_prefix("paramget_unknown ") {
            // The fixture carries the exception type beside the message.
            let (kind, message) = rest.split_once('|').expect("a type and a message");
            assert!(!kind.is_empty(), "the pin threw a named exception");
            assert_eq!(
                message,
                got.strip_prefix("paramget_unknown ").expect("the message"),
                "the unknown-parameter message"
            );
        } else {
            assert_eq!(want, got);
        }
    }
}

/// A `tracing` subscriber that collects the warning text a call writes, so the
/// replay compares what the module actually logged against the pin's recording
/// instead of rebuilding the expected line with the production renderer. The
/// same shape as `crates/ferroan-scripting/tests/ossl_gate_oracle.rs`'s
/// `WarnStore`; local to this replay because nothing else needs it.
#[derive(Clone, Default)]
struct WarnStore(Arc<Mutex<Vec<String>>>);

impl WarnStore {
    /// The warnings written since the last drain.
    fn drain(&self) -> Vec<String> {
        let mut guard = self.0.lock().expect("the warning capture is not poisoned");
        guard.drain(..).collect()
    }
}

impl tracing::Subscriber for WarnStore {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut message = String::new();
        event.record(&mut Message(&mut message));
        if let Ok(mut guard) = self.0.lock() {
            guard.push(message);
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

struct Message<'a>(&'a mut String);

impl tracing::field::Visit for Message<'_> {
    fn record_str(&mut self, field: &tracing::field::Field, value: &str) {
        if field.name() == "message" {
            self.0.push_str(value);
        }
    }

    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0.push_str(&format!("{value:?}"));
        }
    }
}

/// One recorded line, the number of warnings the call wrote as observed, and
/// each warning's text.
fn warned(out: &mut Vec<String>, store: &WarnStore, line: String) {
    let warnings = store.drain();
    out.push(format!("{line} warnings {}", warnings.len()));
    for warning in warnings {
        out.push(format!("warning|{warning}"));
    }
}

#[test]
fn the_module_param_gate_matches_the_pin() {
    let round = round();
    let fixture = scenario(&round, "param", "wind_param_set");
    // The ini the oracle's `[Wind]` section defaults to: no `strength` key, so
    // the plugin keeps its own default until the scenario sets one.
    let mut module = WindModule::new(
        &Config::parse("[Wind]\n").expect("the wind ini parses"),
        "R",
        None,
    );
    let store = WarnStore::default();
    let mut out: Vec<String> = Vec::new();

    fn strength(module: &WindModule) -> String {
        f32_hex(
            module
                .wind_param_get("SimpleRandomWind", "strength")
                .expect("the shipped plugin answers"),
        )
    }

    // WindModule.cs 604-610 refuses a non-finite value above the plugin, whose
    // own WindParamSet (SimpleRandomWind.cs 147-155) stores anything. The
    // console path cannot reach the branch - `parse_console_float` answers
    // "Invalid value" first - so this drives the method the way `OSSL_Api.cs`
    // 1706 does. The subscriber below is what shows the refusal logging: a
    // dropped guard turns the stored value red, a dropped or changed `warn!`
    // turns the captured count or text red.
    tracing::subscriber::with_default(store.clone(), || {
        module
            .wind_param_set("SimpleRandomWind", "strength", 2.5)
            .expect("a finite value stores");
        warned(
            &mut out,
            &store,
            format!("set finite {}", strength(&module)),
        );

        for (label, value) in [
            ("nan", f32::NAN),
            ("positive_infinity", f32::INFINITY),
            ("negative_infinity", f32::NEG_INFINITY),
        ] {
            module
                .wind_param_set("SimpleRandomWind", "strength", value)
                .expect("the refusal answers Ok, as the pin's return does");
            warned(
                &mut out,
                &store,
                format!("set {label} {}", strength(&module)),
            );
        }

        // A finite value still reaches the plugin after the refusals.
        module
            .wind_param_set("SimpleRandomWind", "strength", 7.5)
            .expect("a finite value stores after the refusals");
        warned(
            &mut out,
            &store,
            format!("set finite_again {}", strength(&module)),
        );

        match module.wind_param_set("NoSuchWind", "strength", 1.0) {
            Ok(()) => panic!("the pin throws for an unknown plugin; Ferroan answered Ok"),
            Err(message) => out.push(format!("set unknown {message}")),
        }
        assert!(
            store.drain().is_empty(),
            "the unknown-plugin throw logs nothing, as the pin's does"
        );

        // The console rate setter, in the order the oracle calls it. The first
        // line is the underscore refusal: `int.TryParse` (WindModule.cs 349)
        // and Rust's `parse` both reject a digit separator, as the `nini`
        // section's `1_0` and `1_000` keys record. The last line names the rate
        // the accepted line installed.
        for rate in ["1_000", "7", "0"] {
            out.push(format!("rate {rate} |{}", module.set_update_rate(rate)));
        }
        assert!(
            store.drain().is_empty(),
            "the rate setter logs nothing, as the pin's does"
        );
    });

    assert_eq!(fixture.len(), out.len(), "every fixture line was replayed");
    for (want, got) in fixture.iter().zip(&out) {
        if let Some(rest) = want.strip_prefix("set unknown ") {
            // The fixture carries the exception type beside the message; the
            // Rust side reports one error type without a name.
            let (kind, message) = rest.split_once('|').expect("a type and a message");
            assert!(!kind.is_empty(), "the pin threw a named exception");
            assert_eq!(
                message,
                got.strip_prefix("set unknown ").expect("the message"),
                "the unknown-plugin message"
            );
        } else {
            assert_eq!(want, got);
        }
    }
}

/// `WindModule.Initialise`'s rate gate, line for line against the fixture's
/// `initialise_rate` scenario: the below-1 warning the pin writes at region
/// start (WindModule.cs 84-86), the rate it falls back to, and what the module
/// leaves `enabled` and the rate at when no `[Wind]` section exists at all. The
/// console's `SetUpdateRate` answers different text for the same below-1 value
/// (353) and the `wind_param_set` scenario records that path; this is the one a
/// region start reaches, and the only warning the module writes on its own.
#[test]
fn the_module_initialise_rate_gate_matches_the_pin() {
    let round = round();
    let fixture = scenario(&round, "param", "initialise_rate");
    let store = WarnStore::default();
    let mut out: Vec<String> = Vec::new();

    tracing::subscriber::with_default(store.clone(), || {
        for (name, ini) in [
            ("zero", "[Wind]\nwind_update_rate = 0\n"),
            ("negative", "[Wind]\nwind_update_rate = -5\n"),
            ("one", "[Wind]\nwind_update_rate = 1\n"),
            ("key_absent", "[Wind]\n"),
            ("no_section", ""),
        ] {
            let config = Config::parse(ini).expect("the wind ini parses");
            let module = WindModule::new(&config, "R", None);
            warned(
                &mut out,
                &store,
                format!(
                    "initialise {name} enabled={} rate={}",
                    module.enabled(),
                    module.wind_update_rate()
                ),
            );
        }
    });

    assert_eq!(fixture.len(), out.len(), "every fixture line was replayed");
    for (want, got) in fixture.iter().zip(&out) {
        assert_eq!(want, got);
    }
}

/// One `[Weather]` section through `WindModule::new`, line for line against the
/// fixture's scenario of that name. The config carries no `[Wind]` section, so
/// the module stops right after `CreateWindVolumes` and every captured warning
/// is the reader's own.
fn weather_read_case(round: &Value, name: &str, ini: &str, done: &str) {
    let fixture = scenario(round, "weather", name);
    let config = Config::parse(ini).expect("the weather ini parses");
    let store = WarnStore::default();
    let module =
        tracing::subscriber::with_default(store.clone(), || WindModule::new(&config, "R", None));
    let limits = module.wind_volumes().limits();

    let mut out = vec![
        format!("weather enabled {}", module.wind_volumes().enabled()),
        format!("weather max_volumes_region {}", limits.max_volumes_region),
        format!("weather max_volumes_object {}", limits.max_volumes_object),
        format!("weather max_radius {}", f32_hex(limits.max_radius)),
        format!("weather max_height {}", f32_hex(limits.max_height)),
        format!("weather max_speed {}", f32_hex(limits.max_speed)),
        format!(
            "weather max_lifetime {}",
            f32_hex(limits.max_lifetime_seconds)
        ),
    ];
    let warnings = store.drain();
    out.push(format!("{done} warnings {}", warnings.len()));
    for warning in warnings {
        out.push(format!("warning|{warning}"));
    }

    assert_eq!(&fixture, &out, "the [Weather] reads are the pin's ({name})");
}

#[test]
fn the_weather_reads_match_the_pin() {
    // The same `[Weather]` text the oracle writes. The three underscore values
    // are the digit separators Rust's `parse` rejects as .NET's does, so each
    // takes the key's default with the pin's warning; the other three parse.
    weather_read_case(
        &round(),
        "limits",
        "[Weather]\nenabled = true\nmax_volumes_region = 1_0\nmax_volumes_object = 9\n\
         max_radius = 1_0.5\nmax_height = 64\nmax_speed = 1_0e1\nmax_lifetime = 120\n",
        "weather reads done",
    );
}

/// `ReadNumber`'s second condition, `float.IsFinite` (WindModule.cs 477), which
/// the `limits` scenario cannot reach because every value there parses. The pin
/// refuses NaN and both infinities with the warning of a text it cannot parse,
/// because a cap that is not a finite number would make every comparison with
/// it false and so would cap nothing; the finite check is the pin's own and not
/// a Ferroan addition, and this measures it. The lower-case `nan` is the same
/// word .NET reads case-insensitively, and the two count keys stay finite, so
/// every warning below is the float reader's.
#[test]
fn the_weather_non_finite_reads_match_the_pin() {
    weather_read_case(
        &round(),
        "limits_non_finite",
        "[Weather]\nenabled = true\nmax_volumes_region = 40\nmax_volumes_object = 3\n\
         max_radius = NaN\nmax_height = Infinity\nmax_speed = -Infinity\n\
         max_lifetime = nan\n",
        "weather non-finite reads done",
    );
}

/// What Ferroan answers for the text, in the fixture's three tokens.
/// `parse_console_float` decides accept and refuse; the second parse only tells
/// the two refusals apart, because the handler answers the same "Invalid value"
/// line for both and the fixture records which one the pin meant. The second
/// parse trims with `dotnet_trim`, the pin's own white set: under `str::trim`
/// the three whitespace texts below would read as "the text parsed and was not
/// finite", which is not what either side did with them.
fn console_verdict(text: &str) -> String {
    match parse_console_float(text) {
        Ok(value) => format!("set {}", f32_hex(value)),
        Err(()) => {
            if dotnet_trim(text).parse::<f32>().is_ok() {
                "not_finite".to_string()
            } else {
                "refused".to_string()
            }
        }
    }
}

/// The grammar of the console parameter value (WindModule.cs 379-383),
/// replayed text by text. The fixture records what the pin's single-argument
/// `float.TryParse` and `float.IsFinite` do under the invariant culture the
/// oracle fixes; the line the operator sees is pinned by
/// `the_console_value_refuses_the_group_separator_the_pin_reads` in `wind.rs`.
///
/// The assertions separate the two things the fixture records. The outcome -
/// does the value store - has to agree on every text without a group separator
/// and has to disagree on every text with one, in one direction only: the pin
/// stores, Ferroan refuses. The reason may differ where the record says it
/// does, and says it for exactly one text, `"inf"`. The three counts at the end
/// pin all the groups, so a text the record does not name cannot diverge
/// quietly and a pin whose grammar moved turns this red.
#[test]
fn the_console_value_grammar_matches_the_pin() {
    // The matrix the oracle walks, in the same order; the label assertion below
    // catches a drift on either side. The last three are the trim set: white
    // outside .NET's `NumberStyles` six code points, which the pin's console
    // refuses and `str::trim` would have accepted.
    const TEXTS: [&str; 25] = [
        "1,024",
        "1,0",
        "12,34,567",
        "1,024.5",
        "1_000",
        "7",
        " 7 ",
        "1e1",
        "1.5",
        ".5",
        "5.",
        "+7",
        "NaN",
        "nan",
        "Infinity",
        "-Infinity",
        "inf",
        "abc",
        "",
        "0x10",
        "1 024",
        "1;024",
        "\u{a0}7",
        "7\u{a0}",
        "\u{2007}7",
    ];
    let round = round();
    let fixture = scenario(&round, "param", "console_grammar");
    assert_eq!(fixture.len(), TEXTS.len(), "the oracle walked every text");

    let mut grouped = 0;
    let mut reason_only = 0;
    let mut agreed = 0;
    for (line, text) in fixture.iter().zip(&TEXTS) {
        let (head, verdict) = line.split_once(" |").expect("a label and a verdict");
        assert_eq!(head.trim_end(), format!("grammar \"{text}\""), "the label");
        let mine = console_verdict(text);
        if text.contains(',') {
            // The recorded divergence: the pin's culture reads the group
            // separator, Ferroan's parse does not, so the pin stores and
            // Ferroan refuses. One direction only, and only for these texts.
            grouped += 1;
            assert!(
                verdict.starts_with("set "),
                "the pin's culture reads the grouped text as one number: {line}"
            );
            assert_eq!(
                mine, "refused",
                "Ferroan's parse takes no group separator, so {text:?} is refused"
            );
        } else {
            // The outcome is what the operator sees, so that is what has to
            // agree token for token. The token also records the reason, and the
            // record names the one text whose reason differs: "inf" does not
            // parse at the pin, which refuses it, and parses to infinity here,
            // which the finite check refuses. Both answer "Invalid value inf".
            assert_eq!(
                verdict.starts_with("set "),
                mine.starts_with("set "),
                "every text without a group separator answers the same way: {text:?}"
            );
            if verdict == mine {
                agreed += 1;
            } else {
                assert_eq!(
                    (verdict, mine.as_str()),
                    ("refused", "not_finite"),
                    "the one differing reason, for {text:?}"
                );
                assert_eq!(*text, "inf", "the record names that text and no other");
                reason_only += 1;
            }
        }
    }
    let commas = TEXTS.iter().filter(|text| text.contains(',')).count();
    assert_eq!(
        grouped, commas,
        "the divergence is the group separator and nothing else"
    );
    assert_eq!(grouped, 4, "the matrix carries four grouped texts");
    assert_eq!(reason_only, 1, "one text differs in its reason alone");
    assert_eq!(
        agreed,
        TEXTS.len() - grouped - reason_only,
        "the rest agree in outcome and in reason"
    );
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The six `[Weather]` wind-volume caps and what each refusal reports.
//!
//! The diagnostic counter is process-wide, so the exact-count checks live in this
//! single-test executable, where no concurrent test can add a hit to one of the
//! six ids (`stored_field_truncation.rs` is the same arrangement, for the same
//! reason). Each cap is tripped once, with values chosen so the reported pair
//! differs under every rounding rule but one: the cap rounds down and the refused
//! value rounds up, so a 7.5 m cap against a 9.5 m radius reports
//! `configured=7 observed=10`, which is neither a truncation nor a rounding of
//! either side. The ring line is checked beside the counter, because a counter
//! alone cannot show a pair that reads equal on a refusal, and the two count caps
//! do read equal — one volume in a region that holds one.
//!
//! The pin refuses at the same six places and logs nothing at any of them
//! (`WindVolumeStore.cs` 67, 68-69 and 185-188); `docs/LIMITS.md` carries the six
//! rows and the unit each reports in.

use std::sync::Arc;

use ferroan_scene::wind_volumes::{
    ClockMs, WindVolumeLimits, WindVolumeShape, WindVolumeSpec, WindVolumeStore, error,
};
use uuid::Uuid;

/// The line `ferroan_diag` writes for each refusal. The empty `server=` and
/// `region=` fields follow it, so the match stops at the route.
const REPORTED: [(&str, &str); 6] = [
    (
        "wind.volumes-region",
        "limit wind.volumes-region hard refuse configured=1 observed=1 route=max_volumes_region",
    ),
    (
        "wind.volumes-object",
        "limit wind.volumes-object hard refuse configured=1 observed=1 route=max_volumes_object",
    ),
    (
        "wind.volume-radius",
        "limit wind.volume-radius hard refuse configured=7 observed=10 route=max_radius",
    ),
    (
        "wind.volume-height",
        "limit wind.volume-height hard refuse configured=11 observed=14 route=max_height",
    ),
    (
        "wind.volume-speed",
        "limit wind.volume-speed hard refuse configured=3 observed=5 route=max_speed",
    ),
    (
        "wind.volume-lifetime",
        "limit wind.volume-lifetime hard refuse configured=20 observed=25 route=max_lifetime",
    ),
];

/// A store with one cap at the value under test and the pin's defaults for the
/// other five, so no cap hides another.
fn store(
    region: i32,
    object: i32,
    radius: f32,
    height: f32,
    speed: f32,
    lifetime: f32,
) -> WindVolumeStore {
    let limits = WindVolumeLimits {
        max_volumes_region: region,
        max_volumes_object: object,
        max_radius: radius,
        max_height: height,
        max_speed: speed,
        max_lifetime_seconds: lifetime,
    };
    // A clock that stands still: every volume lives, so the count the two count
    // caps see is the count the test put there and not one expiry later.
    let clock: ClockMs = Arc::new(|| 0);
    WindVolumeStore::new(true, Some(limits), Some(clock))
}

/// A sphere inside every default cap, for a test that moves one field.
fn volume(radius: f32) -> WindVolumeSpec {
    WindVolumeSpec {
        shape: WindVolumeShape::Sphere,
        center: [0.0, 0.0, 0.0],
        radius,
        height: 0.0,
        falloff_start: 0.5,
        lifetime_seconds: 10.0,
        velocity: [0.0, 0.0, 0.0],
    }
}

/// How many refusals the readout counts for one id.
fn hits(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    let metrics = ferroan_diag::metrics();
    let line = metrics
        .lines()
        .find(|found| found.starts_with(&prefix))
        .unwrap_or("");
    assert!(!line.is_empty(), "the readout carries no counter for {id}");
    line.strip_prefix(&prefix)
        .and_then(|rest| rest.parse::<u64>().ok())
        .unwrap_or(0)
}

#[test]
fn every_wind_volume_cap_reports_its_own_limit() {
    let creator = Uuid::from_u128(1);
    let owner = Uuid::from_u128(2);

    // The two count caps, one store each so neither stands in for the other.
    let region = store(1, 4, 128.0, 512.0, 50.0, 3600.0);
    assert!(
        region.create(creator, owner, &volume(1.0)) >= 1,
        "the first volume fits under a region cap of one"
    );
    assert_eq!(
        region.create(creator, owner, &volume(1.0)),
        error::REGION_FULL,
        "the second is refused at the region cap"
    );

    let object = store(16, 1, 128.0, 512.0, 50.0, 3600.0);
    assert!(object.create(creator, owner, &volume(1.0)) >= 1);
    assert_eq!(
        object.create(creator, owner, &volume(1.0)),
        error::OBJECT_FULL,
        "the same object's second volume is refused at the object cap"
    );

    // The four size caps. Each store is generous everywhere else, so the refusal
    // is the cap under test and no earlier rule in `Validate` fires first.
    let radius = store(16, 4, 7.5, 512.0, 50.0, 3600.0);
    assert_eq!(
        radius.create(creator, owner, &volume(9.5)),
        error::TOO_LARGE,
        "a radius past a 7.5 m cap is refused"
    );

    let height = store(16, 4, 128.0, 11.25, 50.0, 3600.0);
    let mut tall = volume(1.0);
    tall.shape = WindVolumeShape::Cylinder;
    tall.height = 14.0;
    assert_eq!(
        height.create(creator, owner, &tall),
        error::TOO_LARGE,
        "a cylinder past an 11.25 m cap is refused"
    );

    let speed = store(16, 4, 128.0, 512.0, 3.5, 3600.0);
    let mut fast = volume(1.0);
    fast.velocity = [3.5, 3.5, 0.0];
    assert_eq!(
        speed.create(creator, owner, &fast),
        error::TOO_FAST,
        "a velocity of 4.95 m/s past a 3.5 m/s cap is refused"
    );

    let lifetime = store(16, 4, 128.0, 512.0, 50.0, 20.5);
    let mut long = volume(1.0);
    long.lifetime_seconds = 25.0;
    assert_eq!(
        lifetime.create(creator, owner, &long),
        error::LIFETIME_TOO_LONG,
        "a 25 s lifetime past a 20.5 s cap is refused"
    );

    // A value at the cap is not refused and reports nothing: the pin's `>` is
    // strict, and a readout that fired here would fire on every legal volume.
    assert!(
        radius.create(creator, owner, &volume(7.5)) >= 1,
        "a radius exactly at the cap is stored"
    );

    for (id, line) in REPORTED {
        assert_eq!(hits(id), 1, "{id} reported exactly once");
        let rendered = ferroan_diag::render();
        assert!(
            rendered.contains(line),
            "the ring carries the report for {id}; looking for\n{line}\nin\n{rendered}"
        );
    }
}

// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.CoreModules/World/Wind/WindVolumeStore.cs
//   Source/OpenSim.Region.CoreModules/World/Wind/WindVolumeConsole.cs
//   Source/OpenSim.Region.CoreModules/World/Wind/WindValues.cs
//   Source/OpenSim.Region.Framework/Interfaces/IWindVolumeStore.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The region's wind volumes, in memory only (Q570).
//!
//! A volume is a place where a script has added wind to the base field. The
//! store holds them for one region and is gone when the region restarts. The
//! wind module ([`crate::wind`]) adds [`WindVolumeStore::sample`] to the wind
//! it reports, which is what the `os` wind rows and any engine that samples
//! the wind read. The wind model's own cells and the viewer wind array do not
//! include them.
//!
//! The C# store publishes a new immutable array under a write lock and reads
//! the published array with one volatile read, so a reader never waits for a
//! writer. This port keeps the same observable behaviour with one mutex: the
//! store is tiny, writes are rare, and a reader that waited would still never
//! see a half-made volume. Expiry is decided when a volume is read, so a
//! volume whose lifetime has passed stops counting at once, before anything
//! frees it.

use std::sync::{Arc, Mutex, MutexGuard};

use ferroan_diag::{
    Kind, WIND_VOLUME_HEIGHT, WIND_VOLUME_LIFETIME, WIND_VOLUME_RADIUS, WIND_VOLUME_SPEED,
    WIND_VOLUMES_OBJECT, WIND_VOLUMES_REGION, refuse,
};
use uuid::Uuid;

/// The shape of a wind volume.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindVolumeShape {
    /// A ball: the radius is measured in three dimensions.
    Sphere,
    /// An upright cylinder: the radius is horizontal, the height is the full
    /// vertical extent.
    Cylinder,
}

impl WindVolumeShape {
    /// The console prints the lower-case enum name.
    fn console_name(self) -> &'static str {
        match self {
            Self::Sphere => "sphere",
            Self::Cylinder => "cylinder",
        }
    }
}

/// Results of the wind-volume calls. A create call returns a handle (1 or
/// more) or one of these negative codes; a remove call returns [`OK`] or one
/// of them. The codes are the pin's `WindVolumeError` values.
pub mod error {
    pub const OK: i32 = 0;
    /// Weather is switched off in this region (`[Weather] enabled = false`).
    pub const DISABLED: i32 = -1;
    /// The caller may not do this (a script whose owner is not an estate
    /// owner, estate manager or god).
    pub const NOT_ALLOWED: i32 = -2;
    /// A rule is missing, unknown, of the wrong type, not a finite number or
    /// out of its range.
    pub const INVALID_PARAMETER: i32 = -3;
    /// The radius or the height is above the configured maximum.
    pub const TOO_LARGE: i32 = -4;
    /// The lifetime is above the configured maximum.
    pub const LIFETIME_TOO_LONG: i32 = -5;
    /// The wind speed of the volume is above the configured maximum.
    pub const TOO_FAST: i32 = -6;
    /// The region already holds the maximum number of volumes.
    pub const REGION_FULL: i32 = -7;
    /// The creating object already holds the maximum number of volumes.
    pub const OBJECT_FULL: i32 = -8;
    /// No volume has that handle (or it has expired).
    pub const NOT_FOUND: i32 = -9;
}

/// What a script asks for when it creates a volume.
#[derive(Clone, Copy, Debug)]
pub struct WindVolumeSpec {
    pub shape: WindVolumeShape,
    /// The middle of the volume, in region coordinates.
    pub center: [f32; 3],
    /// Metres. Horizontal for a cylinder, in all directions for a sphere.
    pub radius: f32,
    /// Metres, the full vertical extent of a cylinder, centred on `center`.
    /// Ignored for a sphere.
    pub height: f32,
    /// The fraction of the radius, 0 to 1, inside which the wind is at full
    /// strength. From there it falls smoothly to nothing at the radius. 1
    /// gives an edge with no falloff.
    pub falloff_start: f32,
    /// Seconds from creation. Must be above 0.
    pub lifetime_seconds: f32,
    /// The wind inside the volume at full strength, in metres per second. All
    /// three components count.
    pub velocity: [f32; 3],
}

/// A volume as it is stored. Immutable: a reader that holds one never sees it
/// change.
#[derive(Clone, Debug)]
pub struct WindVolume {
    pub id: i32,
    pub creator_object: Uuid,
    pub owner: Uuid,
    pub shape: WindVolumeShape,
    pub center: [f32; 3],
    pub radius: f32,
    pub height: f32,
    pub falloff_start: f32,
    pub velocity: [f32; 3],
    /// When the volume was created, in the store's clock (milliseconds).
    pub created_ms: i64,
    /// The volume is gone at this time and after it (the store's clock,
    /// milliseconds).
    pub expires_at_ms: i64,
}

/// The fraction of a cylinder's height, at its top and at its bottom, over
/// which the wind falls to nothing.
pub const VERTICAL_FALLOFF_FRACTION: f32 = 0.2;

impl WindVolume {
    /// `WindVolume`'s constructor: a sphere stores twice its radius as the
    /// height, a cylinder stores the height it was given.
    fn new(
        id: i32,
        creator_object: Uuid,
        owner: Uuid,
        spec: &WindVolumeSpec,
        created_ms: i64,
        expires_at_ms: i64,
    ) -> Self {
        Self {
            id,
            creator_object,
            owner,
            shape: spec.shape,
            center: spec.center,
            radius: spec.radius,
            height: if spec.shape == WindVolumeShape::Sphere {
                spec.radius * 2.0
            } else {
                spec.height
            },
            falloff_start: spec.falloff_start,
            velocity: spec.velocity,
            created_ms,
            expires_at_ms,
        }
    }

    /// How much of the volume's wind reaches a point: 1 at full strength, 0
    /// outside, a smooth fall between. A point exactly on the radius, or on
    /// the top or bottom of a cylinder, gets 0.
    fn weight(&self, point: [f32; 3]) -> f32 {
        let dx = point[0] - self.center[0];
        let dy = point[1] - self.center[1];
        let dz = point[2] - self.center[2];

        if self.shape == WindVolumeShape::Sphere {
            return falloff(
                (dx * dx + dy * dy + dz * dz).sqrt(),
                self.radius,
                self.falloff_start,
            );
        }

        let across = falloff((dx * dx + dy * dy).sqrt(), self.radius, self.falloff_start);
        if across <= 0.0 {
            return 0.0;
        }

        // Over the top and the bottom band of the cylinder the wind falls to
        // nothing at the end face.
        let half = self.height * 0.5;
        let band = self.height * VERTICAL_FALLOFF_FRACTION;
        let up = falloff(dz.abs(), half, (half - band) / half);
        across * up
    }
}

/// 1 up to `start * limit`, then a smoothstep down to 0 at `limit`; 0 at and
/// beyond the limit.
fn falloff(distance: f32, limit: f32, start: f32) -> f32 {
    if distance >= limit {
        return 0.0;
    }
    let full = start * limit;
    if distance <= full {
        return 1.0;
    }
    let t = (distance - full) / (limit - full);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// The caps on what a region's wind volumes may be. All come from the
/// `[Weather]` section; the values are the pin's defaults.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindVolumeLimits {
    /// Volumes alive at one time in the region.
    pub max_volumes_region: i32,
    /// Volumes alive at one time that one creating object holds.
    pub max_volumes_object: i32,
    /// Metres, the horizontal radius, and for a sphere the radius.
    pub max_radius: f32,
    /// Metres, the vertical extent of a cylinder.
    pub max_height: f32,
    /// Metres per second: the longest velocity a volume may be given, and the
    /// clamp on the sum of all volumes at a point.
    pub max_speed: f32,
    /// Seconds.
    pub max_lifetime_seconds: f32,
}

impl Default for WindVolumeLimits {
    fn default() -> Self {
        Self {
            max_volumes_region: 16,
            max_volumes_object: 4,
            max_radius: 128.0,
            max_height: 512.0,
            max_speed: 50.0,
            max_lifetime_seconds: 3600.0,
        }
    }
}

/// The store's clock: milliseconds on a monotonic clock, counted from the
/// store's own construction. The environment's tick count in production; a test
/// passes its own.
pub type ClockMs = Arc<dyn Fn() -> i64 + Send + Sync>;

/// `Environment.TickCount64`'s role: milliseconds that only move forward.
///
/// `std::time::Instant` is the monotonic clock Rust offers, and only the store's
/// own comparisons read the number, so its unobservable epoch is immaterial; the
/// store's construction stands in for the system tick the way the pin's boot
/// time does for it. `SystemTime::UNIX_EPOCH.elapsed()` is wall time, and a clock
/// step would expire every volume at once or push them all out, which is why this
/// is not that (`docs/found/Q570.md`).
fn default_clock() -> ClockMs {
    let start = std::time::Instant::now();
    Arc::new(move || start.elapsed().as_millis() as i64)
}

struct StoreState {
    volumes: Vec<WindVolume>,
    last_id: i32,
}

/// A region's wind volumes. See the module docs.
pub struct WindVolumeStore {
    enabled: bool,
    limits: WindVolumeLimits,
    clock: ClockMs,
    state: Mutex<StoreState>,
}

impl WindVolumeStore {
    /// `enabled` false makes a store that accepts nothing. `limits` None uses
    /// the defaults. `clock` None uses the store's own monotonic clock.
    pub fn new(enabled: bool, limits: Option<WindVolumeLimits>, clock: Option<ClockMs>) -> Self {
        Self {
            enabled,
            limits: limits.unwrap_or_default(),
            clock: clock.unwrap_or_else(default_clock),
            state: Mutex::new(StoreState {
                volumes: Vec::new(),
                last_id: 0,
            }),
        }
    }

    /// False when `[Weather] enabled` is false: the store then accepts nothing
    /// and answers as if empty.
    #[must_use]
    pub fn enabled(&self) -> bool {
        self.enabled
    }

    #[must_use]
    pub fn limits(&self) -> WindVolumeLimits {
        self.limits
    }

    /// The store's clock now, in milliseconds. The wind console's list reads
    /// it for the time left, as `Environment.TickCount64` does at the pin.
    #[must_use]
    pub fn now_ms(&self) -> i64 {
        (self.clock)()
    }

    fn lock(&self) -> MutexGuard<'_, StoreState> {
        // The store never panics inside the lock, so a poisoned guard still
        // holds a consistent snapshot.
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The number of volumes that have not expired.
    #[must_use]
    pub fn count(&self) -> usize {
        let now = (self.clock)();
        self.lock()
            .volumes
            .iter()
            .filter(|v| now < v.expires_at_ms)
            .count()
    }

    /// Adds a volume. Returns its handle (1 or more) or a negative
    /// [`error`] code, and stores nothing on an error.
    ///
    /// `creator_object` is the object whose script made the call; its volumes
    /// are counted and listed together. `owner` is the owner of that object.
    pub fn create(&self, creator_object: Uuid, owner: Uuid, spec: &WindVolumeSpec) -> i32 {
        if !self.enabled {
            return error::DISABLED;
        }

        let bad = validate(spec, &self.limits);
        if bad != error::OK {
            return bad;
        }

        let mut state = self.lock();
        let now = (self.clock)();
        live(&mut state.volumes, now);

        let held = state.volumes.len() as i32;
        if held >= self.limits.max_volumes_region {
            refuse(
                WIND_VOLUMES_REGION,
                Kind::Hard,
                count_readout(self.limits.max_volumes_region),
                count_readout(held),
                "max_volumes_region",
            );
            return error::REGION_FULL;
        }
        if !creator_object.is_nil() {
            let owned = state
                .volumes
                .iter()
                .filter(|v| v.creator_object == creator_object)
                .count() as i32;
            if owned >= self.limits.max_volumes_object {
                refuse(
                    WIND_VOLUMES_OBJECT,
                    Kind::Hard,
                    count_readout(self.limits.max_volumes_object),
                    count_readout(owned),
                    "max_volumes_object",
                );
                return error::OBJECT_FULL;
            }
        }

        let id = {
            let StoreState { last_id, volumes } = &mut *state;
            next_id(last_id, volumes)
        };
        // The C# computes `now + (long)(LifetimeSeconds * 1000f)`. The float
        // product is computed first, then converted; Rust's `as` truncates
        // toward zero like the C# cast and saturates where the conversion
        // would be out of range (docs/found/Q570.md).
        let lifetime_ms = (spec.lifetime_seconds * 1000.0) as i64;
        let volume = WindVolume::new(
            id,
            creator_object,
            owner,
            spec,
            now,
            now.saturating_add(lifetime_ms),
        );
        state.volumes.push(volume);
        id
    }

    /// Removes a volume. With a creator object, only a volume that object made
    /// can be removed ([`error::NOT_ALLOWED`] otherwise); [`Uuid::nil`] removes
    /// any volume.
    pub fn remove(&self, handle: i32, creator_object: Uuid) -> i32 {
        let mut state = self.lock();
        let now = (self.clock)();
        live(&mut state.volumes, now);
        let Some(at) = state.volumes.iter().position(|v| v.id == handle) else {
            return error::NOT_FOUND;
        };
        if !creator_object.is_nil() && state.volumes[at].creator_object != creator_object {
            return error::NOT_ALLOWED;
        }
        state.volumes.remove(at);
        error::OK
    }

    /// Removes every volume a creating object made, for instance when the
    /// object is deleted. Returns how many. Expired volumes go with it: the
    /// C# computes the live array first and counts what the keep drops.
    pub fn remove_by_creator(&self, creator_object: Uuid) -> usize {
        let mut state = self.lock();
        let now = (self.clock)();
        live(&mut state.volumes, now);
        let before = state.volumes.len();
        state.volumes.retain(|v| v.creator_object != creator_object);
        before - state.volumes.len()
    }

    /// Removes every volume. Returns how many.
    pub fn clear(&self) -> usize {
        let mut state = self.lock();
        let now = (self.clock)();
        live(&mut state.volumes, now);
        let n = state.volumes.len();
        state.volumes.clear();
        n
    }

    /// The volumes that have not expired; with a creating object, only those
    /// it made. Oldest first.
    #[must_use]
    pub fn list(&self, creator_object: Uuid) -> Vec<WindVolume> {
        let now = (self.clock)();
        self.lock()
            .volumes
            .iter()
            .filter(|v| now < v.expires_at_ms)
            .filter(|v| creator_object.is_nil() || v.creator_object == creator_object)
            .cloned()
            .collect()
    }

    /// The wind that all volumes together add at a point, region coordinates,
    /// now: each volume's velocity times its weight there, summed, and the sum
    /// clamped to [`WindVolumeLimits::max_speed`].
    #[must_use]
    pub fn sample(&self, point: [f32; 3]) -> [f32; 3] {
        self.sample_at(point, (self.clock)())
    }

    /// The same at a given time of the store's clock (milliseconds).
    #[must_use]
    pub fn sample_at(&self, point: [f32; 3], now_ms: i64) -> [f32; 3] {
        let state = self.lock();
        if state.volumes.is_empty() {
            return [0.0; 3];
        }
        if !point[0].is_finite() || !point[1].is_finite() || !point[2].is_finite() {
            return [0.0; 3];
        }

        let mut sum = [0.0_f32; 3];
        for volume in state.volumes.iter() {
            if now_ms >= volume.expires_at_ms {
                continue;
            }
            let w = volume.weight(point);
            if w <= 0.0 {
                continue;
            }
            sum[0] += volume.velocity[0] * w;
            sum[1] += volume.velocity[1] * w;
            sum[2] += volume.velocity[2] * w;
        }

        let length = length_of(sum);
        let max = self.limits.max_speed;
        if length > max {
            if length > 0.0 && max > 0.0 {
                sum = [
                    sum[0] * (max / length),
                    sum[1] * (max / length),
                    sum[2] * (max / length),
                ];
            } else {
                sum = [0.0; 3];
            }
        }
        sum
    }

    /// Drops the volumes that have expired. Sampling and listing already
    /// ignore them; this frees them.
    pub fn prune_expired(&self) {
        let now = (self.clock)();
        live(&mut self.lock().volumes, now);
    }

    /// The volumes the store still holds, expired ones included — what
    /// [`Self::prune_expired`] frees. Test-only: no public path shows an
    /// expired volume, because every read filters it as the pin's `Live`
    /// does, and `remove` compacts before it looks.
    #[cfg(test)]
    pub(crate) fn retained_len(&self) -> usize {
        self.lock().volumes.len()
    }
}

fn length_of(v: [f32; 3]) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// Drops the expired volumes in place, as `WindVolumeStore.Live` does.
fn live(volumes: &mut Vec<WindVolume>, now: i64) {
    volumes.retain(|v| now < v.expires_at_ms);
}

/// A cap in the readout's whole units. It rounds down, so a value the pin's `>`
/// refuses is always past it in the pair the report carries.
fn cap_readout(value: f32) -> u64 {
    value.floor() as u64
}

/// The refused value in the readout's whole units. It rounds up, so the pair
/// reads as observed past configured even where the two differ by less than one
/// unit — two adjacent `f32` values at 128 m are 0.015 mm apart, and a pair that
/// read equal on a refusal would say nothing. Rust's float to integer cast
/// saturates, so a value past `u64::MAX` reports `u64::MAX` and not a wrap.
fn observed_readout(value: f32) -> u64 {
    value.ceil() as u64
}

/// A count in the readout. A cap a caller set below zero counts as zero, as
/// [`crate::wind`]'s `[Weather]` reader does; an integer cast would wrap.
fn count_readout(value: i32) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// The pin's `Validate`: the rules first, then the caps, in source order. Every
/// cap refusal reports through `ferroan_diag` under its own limit id, so a hit
/// leaves a readout even though the C# logs nothing here (`WindVolumeStore.cs`
/// 185-188) and even though the store's only caller today is a test.
fn validate(spec: &WindVolumeSpec, limits: &WindVolumeLimits) -> i32 {
    if !finite(spec.center) || !finite(spec.velocity) {
        return error::INVALID_PARAMETER;
    }
    if !spec.radius.is_finite() || spec.radius <= 0.0 {
        return error::INVALID_PARAMETER;
    }
    if spec.shape == WindVolumeShape::Cylinder && (!spec.height.is_finite() || spec.height <= 0.0) {
        return error::INVALID_PARAMETER;
    }
    if !spec.falloff_start.is_finite() || spec.falloff_start < 0.0 || spec.falloff_start > 1.0 {
        return error::INVALID_PARAMETER;
    }
    if !spec.lifetime_seconds.is_finite() || spec.lifetime_seconds <= 0.0 {
        return error::INVALID_PARAMETER;
    }

    if spec.radius > limits.max_radius {
        refuse(
            WIND_VOLUME_RADIUS,
            Kind::Hard,
            cap_readout(limits.max_radius),
            observed_readout(spec.radius),
            "max_radius",
        );
        return error::TOO_LARGE;
    }
    if spec.shape == WindVolumeShape::Cylinder && spec.height > limits.max_height {
        refuse(
            WIND_VOLUME_HEIGHT,
            Kind::Hard,
            cap_readout(limits.max_height),
            observed_readout(spec.height),
            "max_height",
        );
        return error::TOO_LARGE;
    }
    if spec.lifetime_seconds > limits.max_lifetime_seconds {
        refuse(
            WIND_VOLUME_LIFETIME,
            Kind::Hard,
            cap_readout(limits.max_lifetime_seconds),
            observed_readout(spec.lifetime_seconds),
            "max_lifetime",
        );
        return error::LIFETIME_TOO_LONG;
    }
    let speed = length_of(spec.velocity);
    if speed > limits.max_speed {
        refuse(
            WIND_VOLUME_SPEED,
            Kind::Hard,
            cap_readout(limits.max_speed),
            observed_readout(speed),
            "max_speed",
        );
        return error::TOO_FAST;
    }
    error::OK
}

fn finite(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

/// Handles count up from 1; if the counter ever wraps, a handle still in use
/// is skipped.
fn next_id(last_id: &mut i32, volumes: &[WindVolume]) -> i32 {
    loop {
        *last_id = if *last_id == i32::MAX {
            1
        } else {
            *last_id + 1
        };
        let candidate = *last_id;
        if !volumes.iter().any(|v| v.id == candidate) {
            return candidate;
        }
    }
}

/// The text and the effect of the operator console commands "weather volumes"
/// and "weather clear" (`WindVolumeConsole.cs`). They take the store and a
/// place to write to, so the wind module's console handlers stay thin and the
/// commands can be tested without a console.
pub mod console {
    use std::sync::OnceLock;

    use super::{Uuid, WindVolumeStore};

    pub const CLEAR_USAGE: &str =
        "Usage: weather clear | weather clear <handle> | weather clear object <uuid>";

    /// Writes one line per wind volume, with the region's name and the count
    /// against the cap. `now_ms` is the store's clock now (milliseconds), for
    /// the time left.
    pub fn list(
        store: &WindVolumeStore,
        region_name: &str,
        now_ms: i64,
        output: &mut dyn FnMut(String),
    ) {
        if !store.enabled() {
            output(format!("Weather is off in {region_name}."));
            return;
        }

        let volumes = store.list(Uuid::nil());
        output(format!(
            "Wind volumes in {region_name}: {} of at most {}.",
            volumes.len(),
            store.limits().max_volumes_region
        ));
        for v in volumes {
            let size = if v.shape == super::WindVolumeShape::Sphere {
                format!("radius {}", fixed(v.radius))
            } else {
                format!("radius {} height {}", fixed(v.radius), fixed(v.height))
            };
            let left = (v.expires_at_ms - now_ms).max(0);
            output(format!(
                "  handle {} object {} owner {} {} centre {} {} wind {} {} s left",
                v.id,
                v.creator_object,
                v.owner,
                v.shape.console_name(),
                vector(v.center),
                size,
                vector(v.velocity),
                left / 1000,
            ));
        }
    }

    /// Runs "weather clear" with the words after it: none (every volume), a
    /// handle, or "object" and a UUID. Writes the result and returns how many
    /// volumes were removed; 0 with a message on a usage error, an unknown
    /// handle, or weather off, in which case nothing is changed.
    pub fn clear(
        store: &WindVolumeStore,
        region_name: &str,
        args: &[String],
        output: &mut dyn FnMut(String),
    ) -> usize {
        if !store.enabled() {
            output(format!(
                "Weather is off in {region_name}; nothing was changed."
            ));
            return 0;
        }

        if args.is_empty() || (args.len() == 1 && args[0].eq_ignore_ascii_case("all")) {
            let n = store.clear();
            output(format!("Removed {n} wind volume(s) in {region_name}."));
            return n;
        }

        if args.len() == 1
            && let Some(handle) = parse_plain_int(&args[0])
        {
            let result = store.remove(handle, Uuid::nil());
            if result == super::error::OK {
                output(format!("Removed wind volume {handle} in {region_name}."));
                return 1;
            }
            output(format!(
                "There is no wind volume {handle} in {region_name}."
            ));
            return 0;
        }

        if args.len() == 2
            && args[0].eq_ignore_ascii_case("object")
            && let Some(creator) = parse_uuid(&args[1])
            && !creator.is_nil()
        {
            let n = store.remove_by_creator(creator);
            output(format!(
                "Removed {n} wind volume(s) made by object {creator} in {region_name}."
            ));
            return n;
        }

        output(CLEAR_USAGE.to_string());
        0
    }

    /// The console's pattern, as `string.Format`'s hole: `value.ToString("0.##",
    /// invariant)` at `WindVolumeConsole.cs` 96.
    const TWO_DECIMALS: &str = "{0:0.##}";

    /// The constant pattern, parsed once.
    fn two_decimal_format() -> &'static Option<ferroan_format::Parsed> {
        static PARSED: OnceLock<Option<ferroan_format::Parsed>> = OnceLock::new();
        PARSED.get_or_init(|| ferroan_format::parse(Some(TWO_DECIMALS)).ok())
    }

    /// .NET's `float.ToString("0.##", invariant)`: at most two decimals, no
    /// trailing zero, at least one integer digit.
    ///
    /// A custom pattern does not round the float's exact binary value. .NET
    /// first spells a `float` with seven significant digits
    /// (`SinglePrecisionCustomFormat`, `CUSTOM_SINGLE_DIGITS` in
    /// `crates/ferroan-format/src/custom.rs`) and then applies the pattern, so
    /// 1.135f — exactly 1.1349999904632568359375, whose seven-digit spelling
    /// is "1.135000" — prints "1.14", and a value past seven significant
    /// digits prints that spelling's rounding: 100000.13f prints "100000.1"
    /// and 1234567.9f prints "1234568". Both were measured on .NET 10.0.15
    /// linux-x64, and the wind oracle's `rounding` scenario records the pin's
    /// text for them beside the format's exact midpoints (docs/found/Q570.md).
    ///
    /// This is `ferroan_format`'s rendering of one `Value::Single` under the
    /// pattern — the port of .NET 10's number formatting that
    /// `tools/format-oracle` verifies and that [`dotnet_general_text`] uses for
    /// the pin's general format. The `.` and `-` symbols are the same under
    /// en-US and invariant. The constant pattern and its one matching argument
    /// can neither fail to parse nor fail to render; the fallback keeps a
    /// future regression in the log instead of panicking or printing the wrong
    /// text.
    fn fixed(value: f32) -> String {
        let Some(parsed) = two_decimal_format() else {
            tracing::error!("ferroan-scene: the constant \"{{0:0.##}}\" format failed to parse");
            return format!("{value:.2}");
        };
        match ferroan_format::render(parsed, &[ferroan_format::Value::Single(value)]) {
            Ok(text) => text,
            Err(error) => {
                tracing::error!("ferroan-scene: a Single argument failed to render: {error}");
                format!("{value:.2}")
            }
        }
    }

    fn vector(v: [f32; 3]) -> String {
        format!("<{}, {}, {}>", fixed(v[0]), fixed(v[1]), fixed(v[2]))
    }

    /// `int.TryParse(text, NumberStyles.None, invariant)`: digits only, no
    /// sign, no whitespace, no thousands separator. A value past `i32` fails
    /// as the C# parse does.
    fn parse_plain_int(text: &str) -> Option<i32> {
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        text.parse().ok()
    }

    /// `UUID.TryParse` (libopenmetaverse `UUID.cs` 846–1056, as
    /// `crates/ferroan-scripting/src/functions/omv.rs` ports it): leading
    /// spaces are skipped, then the dashed form (at least 36 characters, the
    /// dashes at 8, 13, 18 and 23, spaces only past 35) or the undashed form
    /// (32 hex digits, spaces only past 31).
    fn parse_uuid(text: &str) -> Option<Uuid> {
        let chars: Vec<char> = text.chars().collect();
        let mut len = chars.len();
        if len < 32 {
            return None;
        }
        let mut start = 0;
        while chars[start] == ' ' {
            start += 1;
            len -= 1;
            if len < 32 {
                return None;
            }
        }
        let val = &chars[start..start + len];
        let offsets: [usize; 16] = if val[8] == '-' {
            if len < 36 {
                return None;
            }
            let mut l = len;
            while l > 36 {
                l -= 1;
                if val[l] != ' ' {
                    return None;
                }
            }
            if val[13] != '-' || val[18] != '-' || val[23] != '-' {
                return None;
            }
            [0, 2, 4, 6, 9, 11, 14, 16, 19, 21, 24, 26, 28, 30, 32, 34]
        } else {
            let mut l = len;
            while l > 32 {
                l -= 1;
                if val[l] != ' ' {
                    return None;
                }
            }
            [0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30]
        };
        let mut hex = String::with_capacity(32);
        for &off in &offsets {
            hex.push(hex_nibble(val[off])?);
            hex.push(hex_nibble(val[off + 1])?);
        }
        Uuid::parse_str(&format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        ))
        .ok()
    }

    fn hex_nibble(c: char) -> Option<char> {
        match c {
            '0'..='9' | 'a'..='f' => Some(c),
            'A'..='F' => Some(char::from(b'a' + (c as u8 - b'A'))),
            _ => None,
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn the_two_decimal_format_drops_trailing_zeros() {
            assert_eq!(fixed(128.0), "128");
            assert_eq!(fixed(128.5), "128.5");
            assert_eq!(fixed(128.55), "128.55");
            assert_eq!(fixed(0.0), "0");
            assert_eq!(fixed(-2.5), "-2.5");
            // The format's exact binary midpoints round half away from zero:
            // 1.125, 0.125, 2.625, 0.625, 3.625 and -0.625 all sit halfway
            // between two results.
            assert_eq!(fixed(1.125), "1.13");
            assert_eq!(fixed(0.125), "0.13");
            assert_eq!(fixed(2.625), "2.63");
            assert_eq!(fixed(0.625), "0.63");
            assert_eq!(fixed(3.625), "3.63");
            assert_eq!(fixed(-0.625), "-0.63");
            // The pattern rounds the seven-significant-digit spelling, not the
            // exact value: 1.135f is 1.1349999904632568359375 and spells
            // "1.135000", so it rounds up, as do 2.675 and 0.615. A value past
            // seven significant digits loses the digits the spelling cannot
            // carry. Every one of these is measured on .NET 10.0.15
            // linux-x64 and recorded by the oracle's `rounding` scenario.
            assert_eq!(fixed(1.135), "1.14");
            assert_eq!(fixed(-1.135), "-1.14");
            assert_eq!(fixed(2.675), "2.68");
            assert_eq!(fixed(0.615), "0.62");
            assert_eq!(fixed(100000.13), "100000.1");
            assert_eq!(fixed(1234567.9), "1234568");
        }

        #[test]
        fn the_uuid_parser_takes_the_dashed_and_undashed_forms() {
            assert!(parse_uuid("00000007-0000-0000-0000-000000000000").is_some());
            assert!(parse_uuid("00000007000000000000000000000000").is_some());
            assert!(parse_uuid("  00000007-0000-0000-0000-000000000000  ").is_some());
            assert!(parse_uuid("nope").is_none());
            assert!(parse_uuid("00000007-0000-0000-0000-00000000000").is_none());
            assert!(parse_uuid("").is_none());
            assert!(parse_uuid("00000007-0000-0000-0000-00000000000g").is_none());
        }

        #[test]
        fn the_plain_int_parser_takes_digits_only() {
            assert_eq!(parse_plain_int("7"), Some(7));
            assert_eq!(parse_plain_int("01"), Some(1));
            assert_eq!(parse_plain_int("-7"), None);
            assert_eq!(parse_plain_int("+7"), None);
            assert_eq!(parse_plain_int(" 7"), None);
            assert_eq!(parse_plain_int("99999999999"), None);
            assert_eq!(parse_plain_int(""), None);
        }
    }
}

/// `WindValues.ReadFinite`: reads a float key, keeping out a value that is not
/// finite. `read` is the config's float getter and returns `None` when the key
/// is absent or its text is not a number (Nini throws there; the caller
/// decides what a throw means). A value that parses but is not finite falls
/// back to `default`, with one warning line naming the plugin and the key.
pub fn read_finite(
    read: impl FnOnce(&str) -> Option<f32>,
    plugin: &str,
    key: &str,
    default: f32,
    warn: &mut dyn FnMut(String),
) -> f32 {
    let Some(value) = read(key) else {
        return default;
    };
    if value.is_finite() {
        return value;
    }
    warn(format!(
        "[{plugin}] {key} = {} is not a finite number; using the default {}.",
        dotnet_float_text(value),
        dotnet_float_text(default)
    ));
    default
}

/// .NET's `float.ToString()`, for the values this warning can carry. Rust's
/// Display writes `inf` and `-inf` where the pin's recorded warning text
/// writes `Infinity` and `-Infinity` (the wind oracle's `read_finite` cases),
/// so the non-finite branches keep that recorded text; the finite half is
/// [`dotnet_general_text`], the pin's general format — the shortest
/// round-trippable digits, with the exponent forms Display never writes — and
/// not only the small defaults Display happens to match (docs/found/Q570.md).
///
/// The two non-finite spellings are two of the pin's own paths, not one string
/// rendered two ways. This warning reaches the operator through
/// `ILogger.LogWarning`, whose formatter writes `Infinity` under every culture
/// (measured on .NET 10.0.15 with Microsoft.Extensions.Logging 10.0.15 under
/// the invariant culture and under en-US alike), while the general format is
/// culture-sensitive: `String.Format` writes `∞` under en-US and `Infinity`
/// under the invariant one. [`dotnet_general_text`] follows the en-US capture
/// `fixtures/format-numbers/literals.json` records, and no path that reaches an
/// operator hands it a non-finite value — the module refuses one at
/// WindModule.cs 604–610 before the console echoes it — so the two infinity
/// rows of `dotnet_general_text_matches_the_strings_measured_on_net_10` pin the
/// port against that capture and not against a line an operator can produce.
pub(crate) fn dotnet_float_text(value: f32) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_infinite() {
        if value.is_sign_positive() {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        }
    } else {
        dotnet_general_text(value)
    }
}

/// `float.ToString()` in the console culture's general format: the shortest
/// round-trippable digits, in scientific form from exponent 9 and at -5 with
/// the `E` marker, a sign and at least two digits — `1E+20` and `1E-07`,
/// where Rust's `Display` writes the expanded decimal `100000000000000000000`
/// and `0.0000001`. The wind console prints a parameter value through it, and
/// so does the finite half of the warning above. This is `ferroan-format`'s
/// rendering of one `Value::Single`: the port of .NET 10's number formatting
/// that `tools/format-oracle` records, and the wind probe of 10 Dec 2026
/// measured the same strings on the runtime (docs/found/Q570.md). The
/// constant `"{0}"` and its one matching argument can neither fail to parse
/// nor fail to render; the fallback keeps a future regression in the log
/// instead of panicking or printing the wrong culture's text.
pub(crate) fn dotnet_general_text(value: f32) -> String {
    let Ok(parsed) = ferroan_format::parse(Some("{0}")) else {
        tracing::error!("ferroan-scene: the constant \"{{0}}\" format failed to parse");
        return format!("{value}");
    };
    match ferroan_format::render(&parsed, &[ferroan_format::Value::Single(value)]) {
        Ok(text) => text,
        Err(error) => {
            tracing::error!("ferroan-scene: a Single argument failed to render: {error}");
            format!("{value}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clock_pair(start: i64) -> (ClockMs, Arc<std::sync::atomic::AtomicI64>) {
        let cell = Arc::new(std::sync::atomic::AtomicI64::new(start));
        let read = Arc::clone(&cell);
        (
            Arc::new(move || read.load(std::sync::atomic::Ordering::Relaxed)),
            cell,
        )
    }

    fn spec() -> WindVolumeSpec {
        WindVolumeSpec {
            shape: WindVolumeShape::Sphere,
            center: [10.0, 20.0, 30.0],
            radius: 5.0,
            height: 0.0,
            falloff_start: 0.5,
            lifetime_seconds: 10.0,
            velocity: [1.0, 2.0, 3.0],
        }
    }

    fn make_store(enabled: bool) -> (WindVolumeStore, Arc<std::sync::atomic::AtomicI64>) {
        let (clock, cell) = clock_pair(1_000);
        (WindVolumeStore::new(enabled, None, Some(clock)), cell)
    }

    /// The default clock is the store's own monotonic one, not wall time, and a
    /// store built without a clock works on it. The assertion is on the epoch:
    /// `SystemTime::UNIX_EPOCH.elapsed()` reads about 1.7e12 milliseconds here
    /// and moves with a clock step, which would expire every volume at once or
    /// push them all out (`docs/found/Q570.md`).
    #[test]
    fn the_default_clock_is_the_store_s_own_and_never_goes_back() {
        let clock = default_clock();
        let first = clock();
        assert!(
            first < 60_000,
            "the clock's epoch is the store's construction, not the UNIX epoch: {first}"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        let second = clock();
        assert!(
            second >= first,
            "the clock never goes back: {first} then {second}"
        );

        // The wiring: a store handed no clock accepts a volume and counts it.
        let store = WindVolumeStore::new(true, None, None);
        let handle = store.create(Uuid::nil(), Uuid::nil(), &spec());
        assert!(handle >= 1, "the default clock's store stores: {handle}");
        assert_eq!(store.count(), 1);
    }

    #[test]
    fn a_disabled_store_accepts_nothing_and_answers_as_empty() {
        let (store, _) = make_store(false);
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &spec()),
            error::DISABLED
        );
        assert_eq!(store.count(), 0);
        assert_eq!(store.sample([10.0, 20.0, 30.0]), [0.0; 3]);
        assert!(store.list(Uuid::nil()).is_empty());
        assert_eq!(store.clear(), 0);
    }

    #[test]
    fn a_create_returns_a_handle_counting_from_one_and_stores_the_volume() {
        let (store, _) = make_store(true);
        let creator = Uuid::from_u128(7);
        let owner = Uuid::from_u128(8);
        let first = store.create(creator, owner, &spec());
        let second = store.create(creator, owner, &spec());
        assert_eq!(first, 1);
        assert_eq!(second, 2);
        let listed = store.list(Uuid::nil());
        assert_eq!(listed.len(), 2);
        assert_eq!(listed[0].id, 1);
        assert_eq!(listed[0].creator_object, creator);
        assert_eq!(listed[0].owner, owner);
        // A sphere stores twice its radius as the height.
        assert_eq!(listed[0].height, 10.0);
        assert_eq!(listed[0].expires_at_ms, 1_000 + 10_000);
    }

    #[test]
    fn the_region_and_object_caps_refuse_without_storing() {
        let (clock, cell) = clock_pair(1_000);
        let store = WindVolumeStore::new(
            true,
            Some(WindVolumeLimits {
                max_volumes_region: 2,
                max_volumes_object: 1,
                ..Default::default()
            }),
            Some(clock),
        );
        let creator = Uuid::from_u128(7);
        assert_eq!(store.create(creator, Uuid::nil(), &spec()), 1);
        // The object cap: the creator already holds one.
        assert_eq!(
            store.create(creator, Uuid::nil(), &spec()),
            error::OBJECT_FULL
        );
        // A nil creator is not counted against the object cap.
        assert_eq!(store.create(Uuid::nil(), Uuid::nil(), &spec()), 2);
        // The region cap.
        assert_eq!(
            store.create(Uuid::from_u128(9), Uuid::nil(), &spec()),
            error::REGION_FULL
        );
        assert_eq!(store.count(), 2);
        cell.store(20_000, std::sync::atomic::Ordering::Relaxed);
        assert_eq!(store.count(), 0);
    }

    #[test]
    fn the_rules_are_refused_before_the_caps() {
        let (store, _) = make_store(true);
        let mut bad = spec();
        bad.radius = f32::NAN;
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &bad),
            error::INVALID_PARAMETER
        );
        let mut bad = spec();
        bad.radius = 129.0;
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &bad),
            error::TOO_LARGE
        );
        let mut bad = spec();
        bad.lifetime_seconds = 3601.0;
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &bad),
            error::LIFETIME_TOO_LONG
        );
        let mut bad = spec();
        bad.velocity = [40.0, 40.0, 0.0];
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &bad),
            error::TOO_FAST
        );
        let mut bad = spec();
        bad.falloff_start = 1.5;
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &bad),
            error::INVALID_PARAMETER
        );
        let mut bad = spec();
        bad.lifetime_seconds = -1.0;
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &bad),
            error::INVALID_PARAMETER
        );
    }

    #[test]
    fn a_cylinder_stores_its_height_and_its_own_caps() {
        let (store, _) = make_store(true);
        let mut cylinder = spec();
        cylinder.shape = WindVolumeShape::Cylinder;
        cylinder.height = 8.0;
        assert_eq!(store.create(Uuid::nil(), Uuid::nil(), &cylinder), 1);
        assert_eq!(store.list(Uuid::nil())[0].height, 8.0);

        let (store, _) = make_store(true);
        let mut tall = spec();
        tall.shape = WindVolumeShape::Cylinder;
        tall.height = 513.0;
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &tall),
            error::TOO_LARGE
        );
        let mut flat = spec();
        flat.shape = WindVolumeShape::Cylinder;
        flat.height = 0.0;
        assert_eq!(
            store.create(Uuid::nil(), Uuid::nil(), &flat),
            error::INVALID_PARAMETER
        );
    }

    #[test]
    fn remove_answers_not_found_and_not_allowed() {
        let (store, _) = make_store(true);
        let creator = Uuid::from_u128(7);
        let id = store.create(creator, Uuid::nil(), &spec());
        // A nil creator removes any volume.
        assert_eq!(store.remove(id, Uuid::nil()), error::OK);
        assert_eq!(store.remove(id, Uuid::nil()), error::NOT_FOUND);

        let id = store.create(creator, Uuid::nil(), &spec());
        let other = Uuid::from_u128(99);
        assert_eq!(store.remove(id, other), error::NOT_ALLOWED);
        assert_eq!(store.list(Uuid::nil()).len(), 1);
        assert_eq!(store.remove(id, creator), error::OK);
    }

    #[test]
    fn remove_by_creator_and_clear_count_what_they_took() {
        let (store, _) = make_store(true);
        let a = Uuid::from_u128(7);
        let b = Uuid::from_u128(8);
        store.create(a, Uuid::nil(), &spec());
        store.create(a, Uuid::nil(), &spec());
        store.create(b, Uuid::nil(), &spec());
        assert_eq!(store.remove_by_creator(a), 2);
        assert_eq!(store.list(Uuid::nil()).len(), 1);
        assert_eq!(store.clear(), 1);
        assert_eq!(store.clear(), 0);
    }

    #[test]
    fn an_expired_volume_stops_counting_at_once_and_prune_frees_it() {
        let (clock, cell) = clock_pair(1_000);
        let store = WindVolumeStore::new(true, None, Some(clock));
        store.create(Uuid::nil(), Uuid::nil(), &spec());
        assert_eq!(store.count(), 1);
        cell.store(11_000, std::sync::atomic::Ordering::Relaxed);
        // Expiry is decided when a volume is read.
        assert_eq!(store.count(), 0);
        assert_eq!(store.sample([10.0, 20.0, 30.0]), [0.0; 3]);
        assert!(store.list(Uuid::nil()).is_empty());
        // The store still holds the expired volume until a prune frees it.
        // The remove alone would not show it: every read filters expired
        // volumes and the remove compacts before it looks, so it answers
        // NOT_FOUND with or without the prune.
        assert_eq!(store.retained_len(), 1);
        store.prune_expired();
        assert_eq!(store.retained_len(), 0);
        assert_eq!(store.remove(1, Uuid::nil()), error::NOT_FOUND);
    }

    #[test]
    fn sample_sums_the_weights_and_clamps_the_sum_to_the_speed_cap() {
        let (store, _) = make_store(true);
        // One volume at full strength at its centre.
        store.create(Uuid::nil(), Uuid::nil(), &spec());
        assert_eq!(store.sample([10.0, 20.0, 30.0]), [1.0, 2.0, 3.0]);
        // Outside the radius: nothing.
        assert_eq!(store.sample([100.0, 20.0, 30.0]), [0.0; 3]);
        // On the radius: zero weight, as the pin's Falloff gives 0 at the limit.
        assert_eq!(store.sample([15.0, 20.0, 30.0]), [0.0; 3]);
        // Inside the full-strength part (radius 5, falloff start 0.5 → full to
        // 2.5 m): the velocity unchanged.
        assert_eq!(store.sample([12.0, 20.0, 30.0]), [1.0, 2.0, 3.0]);
        // In the falloff band: a smoothstep between.
        let middle = store.sample([13.75, 20.0, 30.0]);
        assert!(middle[0] > 0.0 && middle[0] < 1.0);

        // The clamp: two fast volumes at one point sum past the 50 m/s cap.
        let (store, _) = make_store(true);
        let mut fast = spec();
        fast.velocity = [40.0, 0.0, 0.0];
        store.create(Uuid::nil(), Uuid::nil(), &fast);
        store.create(Uuid::nil(), Uuid::nil(), &fast);
        let sum = store.sample([10.0, 20.0, 30.0]);
        assert_eq!(sum, [50.0, 0.0, 0.0]);
    }

    #[test]
    fn a_zero_speed_cap_zeroes_any_sum() {
        let (clock, _) = clock_pair(1_000);
        let store = WindVolumeStore::new(
            true,
            Some(WindVolumeLimits {
                max_speed: 0.0,
                ..Default::default()
            }),
            Some(clock),
        );
        store.create(Uuid::nil(), Uuid::nil(), &spec());
        assert_eq!(store.sample([10.0, 20.0, 30.0]), [0.0; 3]);
    }

    #[test]
    fn a_non_finite_sample_point_gives_zero() {
        let (store, _) = make_store(true);
        store.create(Uuid::nil(), Uuid::nil(), &spec());
        assert_eq!(store.sample([f32::NAN, 20.0, 30.0]), [0.0; 3]);
        assert_eq!(store.sample([f32::INFINITY, 20.0, 30.0]), [0.0; 3]);
    }

    #[test]
    fn the_cylinder_weight_falls_over_its_end_faces() {
        let volume = WindVolume::new(
            1,
            Uuid::nil(),
            Uuid::nil(),
            &WindVolumeSpec {
                shape: WindVolumeShape::Cylinder,
                center: [0.0, 0.0, 0.0],
                radius: 10.0,
                height: 10.0,
                falloff_start: 0.0,
                lifetime_seconds: 1.0,
                velocity: [1.0, 0.0, 0.0],
            },
            0,
            1_000,
        );
        // At the centre: full.
        assert_eq!(volume.weight([0.0, 0.0, 0.0]), 1.0);
        // In the vertical falloff band (the outer 20% of the height): a fall.
        let band = volume.weight([0.0, 0.0, 4.5]);
        assert!(band > 0.0 && band < 1.0);
        // At the top face: zero.
        assert_eq!(volume.weight([0.0, 0.0, 5.0]), 0.0);
        // Past the radius horizontally: zero.
        assert_eq!(volume.weight([10.0, 0.0, 0.0]), 0.0);
    }

    #[test]
    fn handles_skip_a_live_id_and_never_use_zero() {
        let (store, _) = make_store(true);
        let first = store.create(Uuid::nil(), Uuid::nil(), &spec());
        assert_eq!(first, 1);
        store.remove(first, Uuid::nil());
        // The counter does not rewind: the next handle is 2.
        assert_eq!(store.create(Uuid::nil(), Uuid::nil(), &spec()), 2);
    }

    #[test]
    fn the_console_lists_off_weather_and_the_volumes() {
        let (store, _) = make_store(false);
        let mut lines = Vec::new();
        console::list(&store, "Test Region", 1_000, &mut |line| lines.push(line));
        assert_eq!(lines, vec!["Weather is off in Test Region.".to_string()]);

        let (store, _) = make_store(true);
        let creator = Uuid::parse_str("00000007-0000-0000-0000-000000000000").unwrap();
        let owner = Uuid::parse_str("00000008-0000-0000-0000-000000000000").unwrap();
        store.create(creator, owner, &spec());
        let mut lines = Vec::new();
        console::list(&store, "Test Region", 1_000, &mut |line| lines.push(line));
        assert_eq!(lines[0], "Wind volumes in Test Region: 1 of at most 16.");
        assert_eq!(
            lines[1],
            "  handle 1 object 00000007-0000-0000-0000-000000000000 \
             owner 00000008-0000-0000-0000-000000000000 sphere \
             centre <10, 20, 30> radius 5 wind <1, 2, 3> 10 s left"
        );

        // A cylinder names both its radius and its height.
        let mut cylinder = spec();
        cylinder.shape = WindVolumeShape::Cylinder;
        cylinder.height = 40.0;
        store.create(creator, owner, &cylinder);
        let mut lines = Vec::new();
        console::list(&store, "Test Region", 1_000, &mut |line| lines.push(line));
        assert_eq!(lines[0], "Wind volumes in Test Region: 2 of at most 16.");
        assert_eq!(
            lines[2],
            "  handle 2 object 00000007-0000-0000-0000-000000000000 \
             owner 00000008-0000-0000-0000-000000000000 cylinder \
             centre <10, 20, 30> radius 5 height 40 wind <1, 2, 3> 10 s left"
        );
    }

    #[test]
    fn the_console_clear_takes_all_a_handle_or_an_object() {
        let (store, _) = make_store(true);
        let creator = Uuid::parse_str("00000007-0000-0000-0000-000000000000").unwrap();
        let other = Uuid::parse_str("00000009-0000-0000-0000-000000000000").unwrap();
        store.create(creator, Uuid::nil(), &spec());
        store.create(creator, Uuid::nil(), &spec());
        store.create(other, Uuid::nil(), &spec());

        // No words: every volume.
        let mut lines = Vec::new();
        let removed = console::clear(&store, "R", &[], &mut |line| lines.push(line));
        assert_eq!((removed, lines.len()), (3, 1));
        assert_eq!(lines[0], "Removed 3 wind volume(s) in R.");

        // "all" is the same, case-insensitive.
        let mut lines = Vec::new();
        let removed = console::clear(&store, "R", &["ALL".to_string()], &mut |line| {
            lines.push(line)
        });
        assert_eq!(removed, 0);
        assert_eq!(lines[0], "Removed 0 wind volume(s) in R.");

        // The handle counter does not rewind: the next two handles are 4 and 5.
        store.create(creator, Uuid::nil(), &spec());
        store.create(other, Uuid::nil(), &spec());

        // Words that are not a handle: the usage line.
        let mut lines = Vec::new();
        let removed = console::clear(&store, "R", &["5x".to_string()], &mut |line| {
            lines.push(line)
        });
        assert_eq!(removed, 0);
        assert_eq!(lines[0], console::CLEAR_USAGE);

        // A handle that does not exist.
        let mut lines = Vec::new();
        let removed = console::clear(&store, "R", &["9".to_string()], &mut |line| {
            lines.push(line)
        });
        assert_eq!(removed, 0);
        assert_eq!(lines[0], "There is no wind volume 9 in R.");

        // By handle.
        let mut lines = Vec::new();
        let removed = console::clear(&store, "R", &["4".to_string()], &mut |line| {
            lines.push(line)
        });
        assert_eq!(removed, 1);
        assert_eq!(lines[0], "Removed wind volume 4 in R.");

        // By object: the creator's next volume is handle 6, and the other
        // object's handle 5 stays.
        store.create(creator, Uuid::nil(), &spec());
        let mut lines = Vec::new();
        let removed = console::clear(
            &store,
            "R",
            &["object".to_string(), creator.to_string()],
            &mut |line| lines.push(line),
        );
        assert_eq!(removed, 1);
        assert_eq!(
            lines[0],
            "Removed 1 wind volume(s) made by object 00000007-0000-0000-0000-000000000000 in R."
        );
        assert_eq!(store.list(other).len(), 1);

        // A UUID that does not parse: the usage line.
        let mut lines = Vec::new();
        let removed = console::clear(
            &store,
            "R",
            &["object".to_string(), "nope".to_string()],
            &mut |line| lines.push(line),
        );
        assert_eq!(removed, 0);
        assert_eq!(lines[0], console::CLEAR_USAGE);
    }

    #[test]
    fn the_console_clear_on_off_weather_changes_nothing() {
        let (store, _) = make_store(false);
        let mut lines = Vec::new();
        let removed = console::clear(&store, "R", &[], &mut |line| lines.push(line));
        assert_eq!(removed, 0);
        assert_eq!(lines[0], "Weather is off in R; nothing was changed.");
    }

    #[test]
    fn read_finite_keeps_a_finite_value_and_warns_on_a_non_finite_one() {
        let mut warnings = Vec::new();
        let value = read_finite(
            |_| Some(2.5),
            "SimpleRandomWind",
            "strength",
            1.0,
            &mut |line| warnings.push(line),
        );
        assert_eq!(value, 2.5);
        assert!(warnings.is_empty());

        let value = read_finite(
            |_| Some(f32::NAN),
            "SimpleRandomWind",
            "strength",
            1.0,
            &mut |line| warnings.push(line),
        );
        assert_eq!(value, 1.0);
        assert_eq!(
            warnings[0],
            "[SimpleRandomWind] strength = NaN is not a finite number; using the default 1."
        );

        let value = read_finite(
            |_| Some(f32::INFINITY),
            "SimpleRandomWind",
            "strength",
            1.0,
            &mut |line| warnings.push(line),
        );
        assert_eq!(value, 1.0);
        assert_eq!(
            warnings[1],
            "[SimpleRandomWind] strength = Infinity is not a finite number; using the default 1."
        );

        let value = read_finite(|_| None, "SimpleRandomWind", "strength", 1.0, &mut |line| {
            warnings.push(line)
        });
        assert_eq!(value, 1.0);
        assert_eq!(warnings.len(), 2);
    }

    #[test]
    fn dotnet_general_text_matches_the_strings_measured_on_net_10() {
        // Measured on .NET 10 (en-US) on 2026-12-10 and recorded in
        // docs/found/Q570.md; the same edges the format-numbers fixture
        // records through tools/format-oracle (its `1E-05` and the
        // 3.4E+38 class of cases). The two infinity rows are that fixture's
        // own captures rather than this port's opinion: the `{0}` cases whose
        // argument is the f32 bits `7F800000` and `FF800000`, which
        // `string.Format` wrote as `∞` and `-∞` under en-US and which
        // `crates/ferroan-format/tests/oracle_fixtures.rs` replays against
        // ferroan-format's render, row by row.
        assert_eq!(dotnet_general_text(1e20), "1E+20");
        assert_eq!(dotnet_general_text(-1e20), "-1E+20");
        assert_eq!(dotnet_general_text(1e9), "1E+09");
        assert_eq!(dotnet_general_text(1e8), "100000000");
        assert_eq!(dotnet_general_text(12345678.0), "12345678");
        assert_eq!(dotnet_general_text(1e-4), "0.0001");
        assert_eq!(dotnet_general_text(1e-5), "1E-05");
        assert_eq!(dotnet_general_text(1e-7), "1E-07");
        assert_eq!(dotnet_general_text(3.4e38), "3.4E+38");
        assert_eq!(dotnet_general_text(2.5), "2.5");
        assert_eq!(dotnet_general_text(1.0), "1");
        assert_eq!(dotnet_general_text(-0.0), "-0");
        assert_eq!(dotnet_general_text(f32::NAN), "NaN");
        assert_eq!(dotnet_general_text(f32::INFINITY), "∞");
        assert_eq!(dotnet_general_text(f32::NEG_INFINITY), "-∞");
    }

    #[test]
    fn the_read_finite_warning_prints_a_general_format_default() {
        // The default half of the warning is the general text for any value,
        // not only the small defaults Display happens to match
        // (docs/found/Q570.md); the non-finite half keeps the fixture-recorded
        // Infinity text the test above pins.
        let mut warnings = Vec::new();
        let value = read_finite(
            |_| Some(f32::INFINITY),
            "SimpleRandomWind",
            "strength",
            1e20,
            &mut |line| warnings.push(line),
        );
        assert_eq!(value, 1e20);
        assert_eq!(
            warnings[0],
            "[SimpleRandomWind] strength = Infinity is not a finite number; using the default 1E+20."
        );
    }
}

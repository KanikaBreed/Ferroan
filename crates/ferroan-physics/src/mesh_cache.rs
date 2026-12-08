// Copyright (c) 2026 Ferroan contributors
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltPrim.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The shared mesh-asset cache and the asynchronous request.
//!
//! `JoltScene.cs` 2075–2085 holds the retry constant, the injectable clock and
//! the maps; [`MeshAssetCache::request`] is `RequestMeshAsset` (2107–2136),
//! [`MeshAssetCache::received`] is `MeshAssetReceived` (2140–2174) and
//! [`MeshAssetCache::fail`] is `MeshAssetFailed` (2176–2189). Two prims that
//! need one asset share one request; a prim removed or changed before the
//! answer arrives is skipped by its own cook; a lookup that fails leaves its
//! prims boxes for [`MESH_ASSET_RETRY_MS`]; and one warning line per failed
//! asset is counted in [`MeshAssetCache::failures_logged`].
//!
//! C# issues the asset request inside `RequestMeshAsset`, through the scene's
//! `RequestAssetMethod` delegate. This module holds the state only: the caller
//! asks [`MeshAssetCache::request`], and a [`MeshRequest::Started`] outcome is
//! its cue to fetch the asset and to answer later with
//! [`MeshAssetCache::received`]. A request that throws or cannot be answered
//! is [`MeshAssetCache::fail`], as C#'s catch at 2131–2135 is. C#'s
//! `_backend == null` return at 2147 is the scene's: the caller does not
//! answer when the scene has no backend.
//!
//! Each waiting prim's cook is the caller's `received` handler, as
//! `JoltPrim.MeshAssetArrived` (444–449) is the prim's: [`MeshArrival::Skipped`]
//! when the prim was removed or no longer uses that mesh (`JoltPrim.cs`
//! 457–458), [`MeshArrival::Cooked`] when its shape cooked, and
//! [`MeshArrival::Unreadable`] when the shape stayed a bounding box (463). C#
//! catches a cook that throws and counts it as neither (2166–2170); a Ferroan
//! handler returns its outcome, and a panic here is a bug, not a path.
//!
//! Two bounds are Ferroan's, where C# has none (AGENTS.md section 6): the
//! waiting map stops at [`MESH_ASSET_WAITING_CAP`] distinct assets
//! (`physics.mesh-asset-waiting`; a request past it is refused and the prim
//! stays a box), and the failed map at [`MESH_ASSET_FAILED_CAP`]
//! (`physics.mesh-asset-failed`; a failure past it is not remembered, so the
//! next prim that needs that asset asks again at once). A retried asset keeps
//! its log flag and one slot, so the bound counts every distinct asset the
//! cache has remembered.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

/// `JoltScene.MeshAssetRetryMs` (2075): a failed asset is left alone for ten
/// minutes before the next prim that needs it asks again.
pub const MESH_ASSET_RETRY_MS: i64 = 10 * 60 * 1000;

/// Distinct assets with waiting prims, `physics.mesh-asset-waiting`. C# does
/// not cap this map (2085); the depth matches the physics request queue.
pub const MESH_ASSET_WAITING_CAP: usize = 256;

/// Distinct failed assets remembered, `physics.mesh-asset-failed`. C# does not
/// cap this map either (2086–2087).
pub const MESH_ASSET_FAILED_CAP: usize = 256;

/// `OpenMetaverse.SculptType.Mesh`, the sculpt type byte of a mesh prim
/// (`JoltScene.IsMeshPrim`, 2089–2090).
pub const SCULPT_MESH: u8 = 5;

/// `JoltPrim.MeshArrival` (440): what one waiting prim's cook did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshArrival {
    /// The prim was removed or no longer uses that mesh (`JoltPrim.cs`
    /// 457–458); it is left alone.
    Skipped,
    /// The prim cooked its shape from the bytes (472).
    Cooked,
    /// The prim's shape stayed a bounding box for want of a readable mesh
    /// (463).
    Unreadable,
}

/// What [`MeshAssetCache::request`] did with the state (2107–2136).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshRequest {
    /// The asset id is zero: C# returns without a state change (2109–2110).
    NotRequested,
    /// A recent failure keeps the prim a box for the retry window (2114–2119).
    Blocked,
    /// Another prim's request already covers this asset; the prim joins it
    /// (2120–2125).
    Joined,
    /// The cache holds no entry for this asset: the caller issues the asset
    /// request and answers with [`MeshAssetCache::received`].
    Started,
    /// `physics.mesh-asset-waiting` is full: the request is refused, no asset
    /// request is issued, and the prim stays a box.
    Refused,
}

/// What [`MeshAssetCache::received`] did (2140–2174).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshReceived {
    /// No prim was waiting for this asset (2146–2148).
    Unmatched,
    /// The asset service has no such asset, or the asset has no data
    /// (2150–2156): the asset is recorded as failed.
    Missing,
    /// At least one prim cooked and the waiting list drained; no failure is
    /// recorded (2158–2171).
    Cooked,
    /// No prim cooked, at least one mesh could not be read, and the asset is
    /// recorded as failed (2172–2173).
    Unreadable,
    /// Every waiting prim was skipped; the asset leaves no failure (2158–2171).
    Skipped,
}

struct FailedRecord {
    /// `_meshAssetFailedAt` (2086): the clock value of the failure, or `None`
    /// once a retry past the window cleared it (2118). The log flag survives
    /// the clear, as C#'s separate `_meshAssetFailureLogged` set does (2087).
    at: Option<i64>,
    /// `_meshAssetFailureLogged` (2087): the one warning line per asset.
    logged: bool,
}

struct Inner {
    waiting: HashMap<[u8; 16], Vec<u32>>,
    failed: HashMap<[u8; 16], FailedRecord>,
    failures_logged: u64,
}

/// The scene's shared mesh-asset cache: one request per asset, the waiting
/// prims, the failed assets and the retry window.
///
/// The clock is injected as C#'s `MeshAssetClockMs` (2078) is; it must not
/// call back into the cache.
pub struct MeshAssetCache {
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    inner: Mutex<Inner>,
}

impl MeshAssetCache {
    /// A cache on the default clock: milliseconds since the process started,
    /// as `Environment.TickCount64` (2078) reads.
    pub fn new() -> Self {
        Self::with_clock(Arc::new(default_clock))
    }

    /// A cache on an injected clock, as a test sets `MeshAssetClockMs`.
    pub fn with_clock(clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        Self {
            clock,
            inner: Mutex::new(Inner {
                waiting: HashMap::new(),
                failed: HashMap::new(),
                failures_logged: 0,
            }),
        }
    }

    /// `JoltScene.RequestMeshAsset` (2107–2136), minus the delegate call the
    /// scene makes: a [`MeshRequest::Started`] outcome is the caller's cue to
    /// fetch the asset. The clock reads inside the lock, as at 2116.
    pub fn request(&self, prim: u32, asset: [u8; 16]) -> MeshRequest {
        if is_zero_asset(&asset) {
            return MeshRequest::NotRequested;
        }
        let mut inner = self.lock();
        let blocked = match inner.failed.get(&asset) {
            Some(record) => match record.at {
                Some(at) => self.now().saturating_sub(at) < MESH_ASSET_RETRY_MS,
                None => false,
            },
            None => false,
        };
        if blocked {
            return MeshRequest::Blocked;
        }
        if let Some(record) = inner.failed.get_mut(&asset) {
            // 2117–2119: the window passed; the failure stops being
            // remembered. The log flag stays, as C#'s separate set does.
            record.at = None;
        }
        if let Some(waiting) = inner.waiting.get_mut(&asset) {
            if !waiting.contains(&prim) {
                waiting.push(prim);
            }
            return MeshRequest::Joined;
        }
        if inner.waiting.len() >= MESH_ASSET_WAITING_CAP {
            drop(inner);
            ferroan_diag::refuse(
                ferroan_diag::PHYSICS_MESH_ASSET_WAITING,
                ferroan_diag::Kind::Hard,
                MESH_ASSET_WAITING_CAP as u64,
                (MESH_ASSET_WAITING_CAP + 1) as u64,
                "physics.mesh",
            );
            return MeshRequest::Refused;
        }
        inner.waiting.insert(asset, vec![prim]);
        MeshRequest::Started
    }

    /// `JoltScene.MeshAssetReceived` (2140–2174). `data` is `None` when the
    /// asset service has no such asset and `Some` with empty bytes when the
    /// asset has no data (2150–2152); both fail the asset, and the caller
    /// knows which from the fetch. The waiting list is taken under the lock
    /// and the cook then runs without it, as C# iterates the removed list
    /// unlocked: a prim that re-registers while the cook runs keeps its new
    /// entry on the paths that record no failure. The failure paths do not
    /// keep it: [`MeshAssetCache::fail`] locks again and removes the waiting
    /// entry a second time, as C#'s `MeshAssetFailed` does (2177), so a prim
    /// that re-registered between the two lock acquisitions loses that entry,
    /// as it does on the pin.
    pub fn received(
        &self,
        asset: [u8; 16],
        data: Option<&[u8]>,
        mut cook: impl FnMut(u32, &[u8]) -> MeshArrival,
    ) -> MeshReceived {
        let waiting = self.lock().waiting.remove(&asset);
        let Some(waiting) = waiting else {
            return MeshReceived::Unmatched;
        };
        let Some(data) = data.filter(|bytes| !bytes.is_empty()) else {
            self.fail(asset);
            return MeshReceived::Missing;
        };
        let mut any_cooked = false;
        let mut any_box = false;
        for prim in waiting {
            match cook(prim, data) {
                MeshArrival::Cooked => any_cooked = true,
                MeshArrival::Unreadable => any_box = true,
                MeshArrival::Skipped => {}
            }
        }
        if any_box && !any_cooked {
            self.fail(asset);
            return MeshReceived::Unreadable;
        }
        if any_cooked {
            MeshReceived::Cooked
        } else {
            MeshReceived::Skipped
        }
    }

    /// `JoltScene.MeshAssetFailed` (2176–2189): the waiting list drains, the
    /// failure is remembered for the retry window, and one warning line per
    /// asset is counted. The removal is unconditional, as at 2177: called
    /// from [`MeshAssetCache::received`] the list is usually already gone,
    /// and a prim that re-registered in between loses its new entry, as it
    /// does on the pin. The log line itself is the caller's; the count is
    /// [`MeshAssetCache::failures_logged`].
    pub fn fail(&self, asset: [u8; 16]) {
        let over = {
            let mut inner = self.lock();
            inner.waiting.remove(&asset);
            let now = self.now();
            let full = inner.failed.len() >= MESH_ASSET_FAILED_CAP;
            match inner.failed.get_mut(&asset) {
                Some(record) => {
                    record.at = Some(now);
                    if !record.logged {
                        record.logged = true;
                        inner.failures_logged += 1;
                    }
                    false
                }
                None if full => true,
                None => {
                    inner.failed.insert(
                        asset,
                        FailedRecord {
                            at: Some(now),
                            logged: true,
                        },
                    );
                    inner.failures_logged += 1;
                    false
                }
            }
        };
        if over {
            // `physics.mesh-asset-failed`: the failure is not remembered, so
            // the next prim that needs this asset asks again at once.
            ferroan_diag::refuse(
                ferroan_diag::PHYSICS_MESH_ASSET_FAILED,
                ferroan_diag::Kind::Hard,
                MESH_ASSET_FAILED_CAP as u64,
                (MESH_ASSET_FAILED_CAP + 1) as u64,
                "physics.mesh",
            );
        }
    }

    /// `JoltScene.MeshAssetFailuresLogged` (2081): how many assets have been
    /// counted as missing or unreadable, one per asset.
    pub fn failures_logged(&self) -> u64 {
        self.lock().failures_logged
    }

    /// The prims waiting for one asset, in registration order.
    pub fn waiting(&self, asset: &[u8; 16]) -> Vec<u32> {
        self.lock().waiting.get(asset).cloned().unwrap_or_default()
    }

    /// The clock value of a remembered failure, `None` when the asset is not
    /// remembered or a retry cleared the time.
    pub fn failed_at(&self, asset: &[u8; 16]) -> Option<i64> {
        self.lock().failed.get(asset).and_then(|record| record.at)
    }

    /// The injected clock, as `MeshAssetClockMs` reads it (2078).
    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panicking cook handler must not leave the maps unusable; the
        // state itself holds no locks of its own.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Default for MeshAssetCache {
    fn default() -> Self {
        Self::new()
    }
}

fn default_clock() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    let millis = start.elapsed().as_millis();
    i64::try_from(millis).unwrap_or(i64::MAX)
}

fn is_zero_asset(asset: &[u8; 16]) -> bool {
    asset.iter().all(|byte| *byte == 0)
}

/// `JoltScene.IsMeshPrim` (2089–2090): a sculpt entry of the mesh type.
pub fn is_mesh_prim(sculpt_entry: bool, sculpt_type: u8) -> bool {
    sculpt_entry && sculpt_type == SCULPT_MESH
}

/// `JoltScene.IsSculptPrim` (2097–2098): a sculpt entry that is not a mesh.
pub fn is_sculpt_prim(sculpt_entry: bool, sculpt_type: u8) -> bool {
    sculpt_entry && sculpt_type != SCULPT_MESH
}

/// `JoltScene.WantsMeshAsset` (2101–2103): a mesh or sculpt prim's shape
/// cannot be cooked until its asset is fetched and the scene can fetch it.
/// `texture` is the sculpt texture id and `sculpt_data_empty` says the part
/// carries no shape bytes yet.
pub fn wants_mesh_asset(
    mesher: bool,
    request_asset: bool,
    sculpt_entry: bool,
    texture: [u8; 16],
    sculpt_data_empty: bool,
) -> bool {
    mesher && request_asset && sculpt_entry && !is_zero_asset(&texture) && sculpt_data_empty
}

/// The part's sculpt texture against an arriving asset id: `JoltPrim.cs` 457
/// skips the prim when they differ.
pub fn same_asset(left: &[u8; 16], right: &[u8; 16]) -> bool {
    let mut seen = 0u8;
    for (a, b) in left.iter().zip(right) {
        seen |= a ^ b;
    }
    seen == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicI64, Ordering};

    struct Clock(Arc<AtomicI64>);

    impl Clock {
        fn new(start: i64) -> Arc<Self> {
            Arc::new(Self(Arc::new(AtomicI64::new(start))))
        }
        fn cache(&self) -> MeshAssetCache {
            let cell = Arc::clone(&self.0);
            MeshAssetCache::with_clock(Arc::new(move || cell.load(Ordering::SeqCst)))
        }
    }

    fn asset(n: u16) -> [u8; 16] {
        let mut id = [0u8; 16];
        id[14] = (n >> 8) as u8;
        id[15] = n as u8;
        id
    }

    /// Refusals counted for `id` so far, read from the process-wide metrics
    /// text, as the bound tests in the other crates read their own limits.
    /// Both mesh ids are refused only here, so no lock guards them.
    fn refusals(id: &str) -> u64 {
        let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&needle)?.parse().ok())
            .unwrap_or(0)
    }

    #[test]
    fn two_prims_share_one_request() {
        let clock = Clock::new(1_000);
        let cache = clock.cache();
        let a = asset(1);
        assert_eq!(cache.request(10, a), MeshRequest::Started);
        assert_eq!(cache.request(11, a), MeshRequest::Joined);
        assert_eq!(cache.request(10, a), MeshRequest::Joined);
        assert_eq!(cache.waiting(&a), vec![10, 11]);
        let outcome = cache.received(a, Some(b"bytes"), |_, _| MeshArrival::Cooked);
        assert_eq!(outcome, MeshReceived::Cooked);
        assert!(cache.waiting(&a).is_empty());
        assert_eq!(cache.failures_logged(), 0);
        assert_eq!(cache.failed_at(&a), None);
    }

    #[test]
    fn a_zero_asset_requests_nothing() {
        let clock = Clock::new(0);
        let cache = clock.cache();
        assert_eq!(cache.request(10, [0u8; 16]), MeshRequest::NotRequested);
        assert!(cache.waiting(&[0u8; 16]).is_empty());
    }

    #[test]
    fn removed_and_changed_prims_are_skipped_and_leave_no_failure() {
        let clock = Clock::new(0);
        let cache = clock.cache();
        let a = asset(2);
        assert_eq!(cache.request(10, a), MeshRequest::Started);
        assert_eq!(cache.request(11, a), MeshRequest::Joined);
        // 10 was removed; 11 changed to another mesh. Both skip.
        let outcome = cache.received(a, Some(b"bytes"), |_, _| MeshArrival::Skipped);
        assert_eq!(outcome, MeshReceived::Skipped);
        assert!(cache.waiting(&a).is_empty());
        assert_eq!(cache.failures_logged(), 0);
        assert_eq!(cache.failed_at(&a), None);
    }

    #[test]
    fn one_cooked_prim_clears_the_unreadable_ones() {
        let clock = Clock::new(0);
        let cache = clock.cache();
        let a = asset(3);
        cache.request(10, a);
        cache.request(11, a);
        let outcome = cache.received(a, Some(b"bytes"), |prim, _| {
            if prim == 10 {
                MeshArrival::Unreadable
            } else {
                MeshArrival::Cooked
            }
        });
        assert_eq!(outcome, MeshReceived::Cooked);
        assert_eq!(cache.failures_logged(), 0);
    }

    #[test]
    fn a_missing_lookup_fails_the_asset_once() {
        let clock = Clock::new(1_000);
        let cache = clock.cache();
        let a = asset(4);
        cache.request(10, a);
        assert_eq!(
            cache.received(a, None, |_, _| MeshArrival::Cooked),
            MeshReceived::Missing
        );
        assert_eq!(cache.failures_logged(), 1);
        assert_eq!(cache.failed_at(&a), Some(1_000));
        // An asset with no data fails the same way.
        let b = asset(5);
        cache.request(10, b);
        assert_eq!(
            cache.received(b, Some(&[]), |_, _| MeshArrival::Cooked),
            MeshReceived::Missing
        );
        assert_eq!(cache.failures_logged(), 2);
    }

    #[test]
    fn every_unreadable_mesh_fails_the_asset() {
        let clock = Clock::new(2_000);
        let cache = clock.cache();
        let a = asset(6);
        cache.request(10, a);
        assert_eq!(
            cache.received(a, Some(b"garbage"), |_, _| MeshArrival::Unreadable),
            MeshReceived::Unreadable
        );
        assert_eq!(cache.failures_logged(), 1);
        assert_eq!(cache.failed_at(&a), Some(2_000));
    }

    #[test]
    fn the_retry_boundary_is_ten_minutes() {
        let clock = Clock::new(1_000);
        let cache = clock.cache();
        let a = asset(7);
        cache.request(10, a);
        cache.received(a, None, |_, _| MeshArrival::Cooked);
        assert_eq!(cache.failed_at(&a), Some(1_000));
        // One millisecond short of the window: still blocked.
        clock
            .0
            .store(1_000 + MESH_ASSET_RETRY_MS - 1, Ordering::SeqCst);
        assert_eq!(cache.request(11, a), MeshRequest::Blocked);
        assert!(cache.waiting(&a).is_empty());
        // Exactly at the window: the failure clears and the next prim asks.
        clock.0.store(1_000 + MESH_ASSET_RETRY_MS, Ordering::SeqCst);
        assert_eq!(cache.request(11, a), MeshRequest::Started);
        assert_eq!(cache.failed_at(&a), None);
        // A second failure of the same asset is counted once, and its time is
        // the new one (2181 sets the time before the first-check return).
        clock.0.store(9_000, Ordering::SeqCst);
        cache.received(a, None, |_, _| MeshArrival::Cooked);
        assert_eq!(cache.failures_logged(), 1);
        assert_eq!(cache.failed_at(&a), Some(9_000));
    }

    #[test]
    fn an_unmatched_answer_changes_nothing() {
        let clock = Clock::new(0);
        let cache = clock.cache();
        let a = asset(8);
        assert_eq!(
            cache.received(a, Some(b"bytes"), |_, _| MeshArrival::Cooked),
            MeshReceived::Unmatched
        );
        assert_eq!(cache.failures_logged(), 0);
    }

    #[test]
    fn a_refused_request_keeps_the_waiting_map_bounded() {
        let before = refusals(ferroan_diag::PHYSICS_MESH_ASSET_WAITING);
        let clock = Clock::new(0);
        let cache = clock.cache();
        // Ids 1..=256: the zero asset never requests (2109–2110).
        for n in 0..MESH_ASSET_WAITING_CAP {
            assert_eq!(
                cache.request(10 + n as u32, asset(n as u16 + 1)),
                MeshRequest::Started
            );
        }
        let over = asset(0xFFFF);
        assert_eq!(cache.request(9_999, over), MeshRequest::Refused);
        assert!(cache.waiting(&over).is_empty());
        // The bound counts distinct assets, not prims: a prim joins.
        assert_eq!(cache.request(10, asset(1)), MeshRequest::Joined);
        assert_eq!(
            refusals(ferroan_diag::PHYSICS_MESH_ASSET_WAITING),
            before + 1
        );
    }

    #[test]
    fn a_failure_past_the_bound_is_not_remembered() {
        let before = refusals(ferroan_diag::PHYSICS_MESH_ASSET_FAILED);
        let clock = Clock::new(0);
        let cache = clock.cache();
        for n in 0..MESH_ASSET_FAILED_CAP {
            cache.fail(asset(n as u16));
        }
        let over = asset(0xFF00);
        assert_eq!(cache.failures_logged(), MESH_ASSET_FAILED_CAP as u64);
        cache.fail(over);
        assert_eq!(cache.failed_at(&over), None);
        assert_eq!(cache.failures_logged(), MESH_ASSET_FAILED_CAP as u64);
        // A waiting entry still drains for a refused failure, and the failure
        // stays unremembered: the second refusal is counted too.
        cache.request(5, over);
        cache.fail(over);
        assert!(cache.waiting(&over).is_empty());
        assert_eq!(
            refusals(ferroan_diag::PHYSICS_MESH_ASSET_FAILED),
            before + 2
        );
    }

    #[test]
    fn the_predicates_match_the_scene() {
        assert!(is_mesh_prim(true, SCULPT_MESH));
        assert!(!is_mesh_prim(true, 4));
        assert!(!is_mesh_prim(false, SCULPT_MESH));
        assert!(is_sculpt_prim(true, 4));
        assert!(!is_sculpt_prim(true, SCULPT_MESH));
        assert!(!is_sculpt_prim(false, 4));
        let texture = asset(9);
        assert!(wants_mesh_asset(true, true, true, texture, true));
        assert!(!wants_mesh_asset(false, true, true, texture, true));
        assert!(!wants_mesh_asset(true, false, true, texture, true));
        assert!(!wants_mesh_asset(true, true, false, texture, true));
        assert!(!wants_mesh_asset(true, true, true, [0u8; 16], true));
        assert!(!wants_mesh_asset(true, true, true, texture, false));
        assert!(same_asset(&texture, &asset(9)));
        assert!(!same_asset(&texture, &asset(10)));
    }
}

/// Replays [`fixtures/jolt-record/mesh.txt`], the Pin9 in-process recording of
/// the shared cache, through this module. The script is the recording's: each
/// `obs` line is one step the C# scene took, and the fields are what the C#
/// scene read back. The Rust cache and [`crate::select_cook`] must produce the
/// same numbers on the same steps.
#[cfg(test)]
mod replay {
    use super::{
        MESH_ASSET_RETRY_MS, MeshArrival, MeshAssetCache, MeshReceived, MeshRequest, SCULPT_MESH,
        is_mesh_prim, is_sculpt_prim, same_asset, wants_mesh_asset,
    };
    use crate::cook_select::select_cook;
    use sha2::{Digest, Sha256};
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicI64, Ordering};

    const UNIT: [f32; 3] = [1.0, 1.0, 1.0];
    const SMALL: [f32; 3] = [0.04, 0.04, 0.04];
    const EDGE: [f32; 3] = [0.05, 0.05, 0.05];

    struct TestPrim {
        removed: bool,
        texture: [u8; 16],
        physical: bool,
        size: [f32; 3],
    }

    fn cook_kind(physical: bool, size: [f32; 3], asset: &[u8]) -> String {
        select_cook(physical, "prim", "Mesh", false, size, asset).kind
    }

    fn cook_arrival(
        prims: &HashMap<u32, TestPrim>,
        prim: u32,
        asset: &[u8; 16],
        data: &[u8],
    ) -> MeshArrival {
        match prims.get(&prim) {
            None => MeshArrival::Skipped,
            Some(prim) if prim.removed || !same_asset(&prim.texture, asset) => MeshArrival::Skipped,
            Some(prim) => {
                let kind = cook_kind(prim.physical, prim.size, data);
                if kind == "bbox(fallback)" {
                    MeshArrival::Unreadable
                } else {
                    MeshArrival::Cooked
                }
            }
        }
    }

    fn value(text: &str, key: &str) -> String {
        text.lines()
            .find_map(|line| line.strip_prefix(key))
            .map(str::to_owned)
            .unwrap_or_else(|| panic!("{key} missing"))
    }

    fn hex_bytes(text: &str) -> Vec<u8> {
        assert!(text.len().is_multiple_of(2), "odd hex length");
        (0..text.len() / 2)
            .map(|i| u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).expect("hex digit"))
            .collect()
    }

    fn hex32(text: &str) -> [u8; 16] {
        let bytes = hex_bytes(text);
        assert_eq!(bytes.len(), 16, "asset id is not 16 bytes");
        let mut out = [0u8; 16];
        out.copy_from_slice(&bytes);
        out
    }

    fn is_key(token: &str) -> bool {
        token == "requests"
            || token == "failures"
            || token.starts_with("waiting_u")
            || token.starts_with("kind_")
            || token.starts_with("failed_u")
    }

    /// One `obs` line: its step name and its key/value fields. A value runs to
    /// the next key, because a kind contains spaces ("hulls(asset x1)").
    fn parse_obs(line: &str) -> (String, Vec<(String, String)>) {
        let rest = line.strip_prefix("obs ").expect("obs line");
        let mut tokens = rest.split(' ');
        let step = tokens.next().expect("step name").to_owned();
        let tokens: Vec<&str> = tokens.collect();
        let mut fields = Vec::new();
        let mut i = 0;
        while i < tokens.len() {
            let key = tokens[i];
            assert!(is_key(key), "unexpected field {key}");
            let mut value = String::new();
            i += 1;
            while i < tokens.len() && !is_key(tokens[i]) {
                if !value.is_empty() {
                    value.push(' ');
                }
                value.push_str(tokens[i]);
                i += 1;
            }
            fields.push((key.to_owned(), value));
        }
        (step, fields)
    }

    fn field(fields: &[(String, String)], key: &str) -> String {
        fields
            .iter()
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.clone())
            .unwrap_or_else(|| panic!("{key} missing"))
    }

    #[test]
    fn the_mesh_cache_replays_the_pinned_recording() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-record/mesh.txt");
        let text = std::fs::read_to_string(path).expect("mesh recording");
        assert_eq!(value(&text, "format "), "1");
        assert_eq!(value(&text, "channel "), "harness");
        assert_eq!(value(&text, "scenario "), "mesh");
        assert_eq!(value(&text, "baseline "), "det-886e0886-linux-x64");
        for source in [
            "source_request JoltScene.cs 2107-2136",
            "source_received JoltScene.cs 2140-2174",
            "source_failed JoltScene.cs 2176-2189",
            "source_wants JoltScene.cs 2101-2103",
            "source_is_mesh JoltScene.cs 2089-2090",
            "source_is_sculpt JoltScene.cs 2097-2098",
            "source_retry JoltScene.cs 2075",
            "source_clock JoltScene.cs 2078",
            "source_counter JoltScene.cs 2081-2082",
            "source_arrival JoltPrim.cs 444-449",
            "source_cook_arrived JoltPrim.cs 452-480",
            "source_small JoltScene.cs 1556-1562",
            "source_nomesher JoltScene.cs 1563-1568",
            "source_remove JoltScene.cs 1134-1142",
            "source_shape_set JoltPrim.cs 1155-1164",
        ] {
            assert!(text.contains(source), "{source} missing");
        }
        assert_eq!(value(&text, "rate_hz "), "11");
        assert_eq!(value(&text, "physics_rate_hz "), "0");
        assert_eq!(value(&text, "reads "), "2");
        assert_eq!(value(&text, "retry_ms "), "600000");
        assert_eq!(MESH_ASSET_RETRY_MS, 600_000);
        assert_eq!(value(&text, "mesher "), "Meshmerizer");
        assert_eq!(value(&text, "mesher_off "), "none");
        for banned in ["/home/", "/mnt/", "/tmp/"] {
            assert!(!text.contains(banned), "{banned} in the recording");
        }

        let mut textures = [[0u8; 16]; 13];
        for (n, slot) in textures.iter_mut().enumerate() {
            *slot = hex32(&value(&text, &format!("asset_u{} ", n + 1)));
        }
        let [u1, u2, u3, u4, u5, u6, u7, u8, u9, u10, u11, u12, u13] = textures;
        assert!(is_mesh_prim(true, SCULPT_MESH));
        assert!(is_sculpt_prim(true, 4));
        assert!(wants_mesh_asset(true, true, true, u1, true));

        let valid = hex_bytes(&value(&text, "asset_valid "));
        let garbage = hex_bytes(&value(&text, "asset_garbage "));
        assert_eq!(
            to_hex(&Sha256::digest(&valid)),
            value(&text, "asset_valid_sha ")
        );
        assert_eq!(
            to_hex(&Sha256::digest(&garbage)),
            value(&text, "asset_garbage_sha ")
        );

        let clock = Arc::new(AtomicI64::new(1_000));
        let cache = MeshAssetCache::with_clock(Arc::new({
            let cell = Arc::clone(&clock);
            move || cell.load(Ordering::SeqCst)
        }));
        let mut prims: HashMap<u32, TestPrim> = HashMap::new();
        let mut requests = 0u32;
        let mut case = String::new();
        let mut steps = 0usize;

        for line in text.lines() {
            if let Some(name) = line.strip_prefix("case ") {
                case = name.to_owned();
                continue;
            }
            if !line.starts_with("obs ") {
                continue;
            }
            let (step, fields) = parse_obs(line);
            steps += 1;
            match (case.as_str(), step.as_str()) {
                ("shared", "add_a") => {
                    prims.insert(
                        101,
                        TestPrim {
                            removed: false,
                            texture: u1,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(101, u1), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u1"), "1");
                    assert_eq!(field(&fields, "kind_a"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("shared", "add_b") => {
                    prims.insert(
                        102,
                        TestPrim {
                            removed: false,
                            texture: u1,
                            physical: false,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(102, u1), MeshRequest::Joined);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u1"), "2");
                    assert_eq!(field(&fields, "kind_b"), cook_kind(false, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("shared", "fire_valid_u1") => {
                    let outcome = cache.received(u1, Some(&valid), |prim, data| {
                        cook_arrival(&prims, prim, &u1, data)
                    });
                    assert_eq!(outcome, MeshReceived::Cooked);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u1"), "none");
                    assert_eq!(field(&fields, "kind_a"), cook_kind(true, UNIT, &valid));
                    assert_eq!(field(&fields, "kind_b"), cook_kind(false, UNIT, &valid));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u1"), "none");
                }
                ("removed", "add_c") => {
                    prims.insert(
                        103,
                        TestPrim {
                            removed: false,
                            texture: u2,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(103, u2), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u2"), "1");
                    assert_eq!(field(&fields, "kind_c"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("removed", "add_d") => {
                    prims.insert(
                        104,
                        TestPrim {
                            removed: false,
                            texture: u2,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(104, u2), MeshRequest::Joined);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u2"), "2");
                    assert_eq!(field(&fields, "kind_d"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("removed", "fire_valid_u2") => {
                    // 103 was removed before the answer; 104 cooks.
                    prims.get_mut(&103).expect("103").removed = true;
                    let outcome = cache.received(u2, Some(&valid), |prim, data| {
                        cook_arrival(&prims, prim, &u2, data)
                    });
                    assert_eq!(outcome, MeshReceived::Cooked);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u2"), "none");
                    assert_eq!(field(&fields, "kind_d"), cook_kind(true, UNIT, &valid));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u2"), "none");
                }
                ("removed", "add_e") => {
                    prims.insert(
                        105,
                        TestPrim {
                            removed: false,
                            texture: u3,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(105, u3), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u3"), "1");
                    assert_eq!(field(&fields, "kind_e"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("removed", "fire_valid_u3") => {
                    // 105 was removed: every waiter skips, and the asset leaves
                    // no failure.
                    prims.get_mut(&105).expect("105").removed = true;
                    let outcome = cache.received(u3, Some(&valid), |prim, data| {
                        cook_arrival(&prims, prim, &u3, data)
                    });
                    assert_eq!(outcome, MeshReceived::Skipped);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u3"), "none");
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u3"), "none");
                }
                ("changed", "add_f") => {
                    prims.insert(
                        106,
                        TestPrim {
                            removed: false,
                            texture: u4,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(106, u4), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u4"), "1");
                    assert_eq!(field(&fields, "kind_f"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("changed", "set_shape") => {
                    // The prim's mesh changed while it waited: the new mesh asks
                    // for its own asset and the old request still waits.
                    prims.get_mut(&106).expect("106").texture = u5;
                    assert_eq!(cache.request(106, u5), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u4"), "1");
                    assert_eq!(field(&fields, "waiting_u5"), "1");
                    assert_eq!(field(&fields, "kind_f"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("changed", "fire_valid_u4") => {
                    let outcome = cache.received(u4, Some(&valid), |prim, data| {
                        cook_arrival(&prims, prim, &u4, data)
                    });
                    assert_eq!(outcome, MeshReceived::Skipped);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u4"), "none");
                    assert_eq!(field(&fields, "kind_f"), cook_kind(true, UNIT, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u4"), "none");
                }
                ("changed", "fire_valid_u5") => {
                    let outcome = cache.received(u5, Some(&valid), |prim, data| {
                        cook_arrival(&prims, prim, &u5, data)
                    });
                    assert_eq!(outcome, MeshReceived::Cooked);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u5"), "none");
                    assert_eq!(field(&fields, "kind_f"), cook_kind(true, UNIT, &valid));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u5"), "none");
                }
                ("missing", "add_g") => {
                    prims.insert(
                        107,
                        TestPrim {
                            removed: false,
                            texture: u6,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(107, u6), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u6"), "1");
                    assert_eq!(field(&fields, "kind_g"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("missing", "fire_null_u6") if field(&fields, "failed_u6") == "1000" => {
                    let outcome = cache
                        .received(u6, None, |prim, data| cook_arrival(&prims, prim, &u6, data));
                    assert_eq!(outcome, MeshReceived::Missing);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u6"), "none");
                    assert_eq!(field(&fields, "kind_g"), cook_kind(true, UNIT, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u6"), "1000");
                    assert_eq!(cache.failed_at(&u6), Some(1_000));
                }
                ("missing", "add_h") => {
                    // One millisecond short of the window: still blocked.
                    clock.store(1_000 + MESH_ASSET_RETRY_MS - 1, Ordering::SeqCst);
                    prims.insert(
                        108,
                        TestPrim {
                            removed: false,
                            texture: u6,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(108, u6), MeshRequest::Blocked);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u6"), "none");
                    assert_eq!(field(&fields, "kind_h"), cook_kind(true, UNIT, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u6"), "1000");
                }
                ("missing", "add_i") => {
                    // Exactly at the window: the failure clears and the prim asks.
                    clock.store(1_000 + MESH_ASSET_RETRY_MS, Ordering::SeqCst);
                    prims.insert(
                        109,
                        TestPrim {
                            removed: false,
                            texture: u6,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(109, u6), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u6"), "1");
                    assert_eq!(field(&fields, "kind_i"), cook_kind(true, UNIT, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u6"), "none");
                }
                ("missing", "fire_null_u6") => {
                    // The retry fails again: the warning is counted once and
                    // the failure's time is the new one.
                    let outcome = cache
                        .received(u6, None, |prim, data| cook_arrival(&prims, prim, &u6, data));
                    assert_eq!(outcome, MeshReceived::Missing);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u6"), "none");
                    assert_eq!(field(&fields, "kind_i"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "1");
                    assert_eq!(cache.failures_logged(), 1);
                    assert_eq!(field(&fields, "failed_u6"), "601000");
                    assert_eq!(cache.failed_at(&u6), Some(601_000));
                }
                ("missing", "add_j") => {
                    // At the next window the failure clears and the prim asks.
                    clock.store(1_000 + 2 * MESH_ASSET_RETRY_MS, Ordering::SeqCst);
                    prims.insert(
                        110,
                        TestPrim {
                            removed: false,
                            texture: u6,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(110, u6), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u6"), "1");
                    assert_eq!(field(&fields, "kind_j"), cook_kind(true, UNIT, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u6"), "none");
                }
                ("missing", "fire_valid_u6") => {
                    let outcome = cache.received(u6, Some(&valid), |prim, data| {
                        cook_arrival(&prims, prim, &u6, data)
                    });
                    assert_eq!(outcome, MeshReceived::Cooked);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u6"), "none");
                    assert_eq!(field(&fields, "kind_j"), cook_kind(true, UNIT, &valid));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u6"), "none");
                }
                ("unreadable", "add_k") => {
                    clock.store(1_201_100, Ordering::SeqCst);
                    prims.insert(
                        111,
                        TestPrim {
                            removed: false,
                            texture: u7,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(111, u7), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u7"), "1");
                    assert_eq!(field(&fields, "kind_k"), cook_kind(true, UNIT, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u6"), "none");
                }
                ("unreadable", "fire_garbage_u7") => {
                    let outcome = cache.received(u7, Some(&garbage), |prim, data| {
                        cook_arrival(&prims, prim, &u7, data)
                    });
                    assert_eq!(outcome, MeshReceived::Unreadable);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u7"), "none");
                    assert_eq!(field(&fields, "kind_k"), cook_kind(true, UNIT, &garbage));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u7"), "1201100");
                    assert_eq!(cache.failed_at(&u7), Some(1_201_100));
                }
                ("unreadable", "add_l") => {
                    clock.store(1_201_200, Ordering::SeqCst);
                    prims.insert(
                        112,
                        TestPrim {
                            removed: false,
                            texture: u8,
                            physical: true,
                            size: UNIT,
                        },
                    );
                    assert_eq!(cache.request(112, u8), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u8"), "1");
                    assert_eq!(field(&fields, "kind_l"), cook_kind(true, UNIT, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u7"), "1201100");
                }
                ("unreadable", "fire_empty_u8") => {
                    let outcome = cache.received(u8, Some(&[]), |prim, data| {
                        cook_arrival(&prims, prim, &u8, data)
                    });
                    assert_eq!(outcome, MeshReceived::Missing);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u8"), "none");
                    assert_eq!(field(&fields, "kind_l"), cook_kind(true, UNIT, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u8"), "1201200");
                    assert_eq!(cache.failed_at(&u8), Some(1_201_200));
                }
                ("tiny", "add_m") => {
                    // A tiny non-physical mesh is a box and never asks.
                    prims.insert(
                        113,
                        TestPrim {
                            removed: false,
                            texture: u9,
                            physical: false,
                            size: SMALL,
                        },
                    );
                    let kind = cook_kind(false, SMALL, &[]);
                    assert_eq!(kind, "box(small mesh)");
                    assert!(kind != "bbox(fallback)");
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u9"), "none");
                    assert_eq!(field(&fields, "kind_m"), kind);
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                }
                ("tiny", "add_n") => {
                    // Exactly at the tiny side it asks.
                    prims.insert(
                        114,
                        TestPrim {
                            removed: false,
                            texture: u10,
                            physical: false,
                            size: EDGE,
                        },
                    );
                    assert_eq!(cache.request(114, u10), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u10"), "1");
                    assert_eq!(field(&fields, "kind_n"), cook_kind(false, EDGE, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                }
                ("tiny", "fire_valid_u10") => {
                    let outcome = cache.received(u10, Some(&valid), |prim, data| {
                        cook_arrival(&prims, prim, &u10, data)
                    });
                    assert_eq!(outcome, MeshReceived::Cooked);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u10"), "none");
                    assert_eq!(field(&fields, "kind_n"), cook_kind(false, EDGE, &valid));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u10"), "none");
                }
                ("tiny", "add_o") => {
                    // A physical mesh is never boxed for its size.
                    prims.insert(
                        115,
                        TestPrim {
                            removed: false,
                            texture: u11,
                            physical: true,
                            size: SMALL,
                        },
                    );
                    assert_eq!(cache.request(115, u11), MeshRequest::Started);
                    requests += 1;
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u11"), "1");
                    assert_eq!(field(&fields, "kind_o"), cook_kind(true, SMALL, &[]));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                }
                ("tiny", "fire_valid_u11") => {
                    let outcome = cache.received(u11, Some(&valid), |prim, data| {
                        cook_arrival(&prims, prim, &u11, data)
                    });
                    assert_eq!(outcome, MeshReceived::Cooked);
                    assert_eq!(field(&fields, "requests"), requests.to_string());
                    assert_eq!(field(&fields, "waiting_u11"), "none");
                    assert_eq!(field(&fields, "kind_o"), cook_kind(true, SMALL, &valid));
                    assert_eq!(
                        field(&fields, "failures"),
                        cache.failures_logged().to_string()
                    );
                    assert_eq!(field(&fields, "failed_u11"), "none");
                }
                ("no-mesher", "add_p") => {
                    // Without the mesher nothing asks, and the mesh prim is its
                    // bounding box. The recording's run two counts its own
                    // requests from zero; on this side the assets never enter
                    // the waiting map at all.
                    assert!(!wants_mesh_asset(false, true, true, u12, true));
                    assert!(cache.waiting(&u12).is_empty());
                    assert_eq!(field(&fields, "requests"), "0");
                    assert_eq!(field(&fields, "kind_p"), cook_kind(true, UNIT, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                ("no-mesher", "add_q") => {
                    assert!(!wants_mesh_asset(false, true, true, u13, true));
                    assert!(cache.waiting(&u13).is_empty());
                    assert_eq!(field(&fields, "requests"), "0");
                    assert_eq!(field(&fields, "kind_q"), cook_kind(false, SMALL, &[]));
                    assert_eq!(field(&fields, "failures"), "0");
                }
                (case, step) => panic!("unexpected {case}/{step}"),
            }
        }
        assert_eq!(steps, 30, "the recording has 30 steps");
        assert_eq!(requests, 12, "the recording issued 12 requests");
        assert_eq!(cache.failures_logged(), 3);
    }

    fn to_hex(bytes: &[u8]) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
        out
    }
}

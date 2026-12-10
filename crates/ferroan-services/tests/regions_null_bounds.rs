// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The result bound of the Null provider's flag lists.
//!
//! A separate binary on purpose, for the reason [regions_null.rs](regions_null.rs)
//! gives: a flag list reads the process-wide `Instance`, so the test that fills
//! one cannot share a process with the test that replays the recording.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::Arc;

use ferroan_services::regions::{
    NullRegionData, RegionData, RegionFlag, RegionStore, RegionStoreError,
};
use uuid::Uuid;

/// The figure [docs/LIMITS.md](../../../docs/LIMITS.md) publishes for
/// `regions.results`, written out because the constant that fills it is not
/// public, so raising a cap fails this test.
const RESULTS: usize = 1024;

/// `flags` is the cell the lists read. Every row sits in the same place, so only
/// the bit separates the matches from the rest.
fn row(index: u128, flags: &str) -> Arc<RegionData> {
    let mut data = BTreeMap::new();
    data.insert("flags".to_owned(), Some(flags.to_owned()));
    Arc::new(RegionData::new(
        Uuid::from_u128(index),
        Uuid::nil(),
        format!("Bulk {index}"),
        4200,
        4200,
        256,
        256,
        data,
    ))
}

/// A flag list counts the rows it answers, not the rows it visits, and refuses
/// on the row past the cap.
#[tokio::test]
async fn the_flag_lists_count_matches_not_rows_visited() {
    let store = NullRegionData::shared();
    for index in 0..RESULTS as u128 {
        assert!(store.store(row(index, "4")).await.unwrap());
    }
    // Two rows the flag refuses, stored after the matches.
    for index in RESULTS as u128..RESULTS as u128 + 2 {
        assert!(store.store(row(index, "0")).await.unwrap());
    }

    let found = store
        .get_flagged(RegionFlag::RegionOnline, Uuid::nil())
        .await
        .unwrap();
    assert_eq!(
        found.len(),
        RESULTS,
        "the rows the flag refuses are not visited as results"
    );

    // One more flagged row and the list refuses on it.
    assert!(store.store(row(RESULTS as u128 + 2, "4")).await.unwrap());
    match store
        .get_flagged(RegionFlag::RegionOnline, Uuid::nil())
        .await
    {
        Err(RegionStoreError::Limit(limit)) => {
            assert_eq!(limit.id, "regions.results");
            assert_eq!(limit.maximum, RESULTS); // docs/LIMITS.md
            assert_eq!(limit.observed, RESULTS + 1);
        }
        other => panic!("expected a limit refusal, got {other:?}"),
    }
}

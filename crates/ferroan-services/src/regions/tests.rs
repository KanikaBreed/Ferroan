// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The Null provider, the pattern reader and the comparers, against the
//! sequences [the fixture](../../../fixtures/grid/null.json) records. The
//! recording itself is replayed by
//! `three_null_providers_match_the_pin10_sequence`, which needs a fresh
//! process because the provider keeps a process-wide instance.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::Arc;

use uuid::Uuid;

use super::{
    MAX_FIELDS, MAX_NULL_REGIONS, MAX_RESULTS, MAX_ROW_BYTES, NullRegionData, RegionData,
    RegionFlag, RegionLimit, RegionStore, RegionStoreError, compare_floats, contains,
    distance_compare, flagged, like_matcher, overlaps, unescape_like,
};

/// A limit refusal, whose `maximum` the tests compare with the figure published
/// in [docs/LIMITS.md](../../../LIMITS.md) rather than with the constant that
/// filled it, so raising a cap fails a test.
fn limit_of(error: RegionStoreError) -> RegionLimit {
    match error {
        RegionStoreError::Limit(limit) => limit,
        other => panic!("expected a limit refusal, got {other:?}"),
    }
}

fn id(suffix: u128) -> Uuid {
    Uuid::from_u128(suffix)
}

fn row(name: &str, pos_x: i32, pos_y: i32, size_x: i32, size_y: i32) -> Arc<RegionData> {
    Arc::new(RegionData::new(
        id(1),
        Uuid::nil(),
        name.to_owned(),
        pos_x,
        pos_y,
        size_x,
        size_y,
        BTreeMap::new(),
    ))
}

fn matches(pattern: &str, name: &str) -> bool {
    like_matcher(pattern)(name)
}

fn fields(flags: &str) -> BTreeMap<String, Option<String>> {
    BTreeMap::from([("flags".to_owned(), Some(flags.to_owned()))])
}

#[test]
fn the_name_pattern_reads_the_way_the_null_provider_reads_it() {
    // A leading percent is an endswith test and a trailing one a startswith
    // test, the reverse of what the names suggest (NullRegionData.cs 108-116).
    assert!(matches("Alpha Region", "alpha region"));
    assert!(matches("%pha Reg%", "Alpha Region"));
    assert!(matches("Alpha%", "Alpha Region"));
    assert!(!matches("Alpha%", "Region Alpha"));
    assert!(matches("%Region", "Alpha Region"));
    assert!(!matches("%Region", "Region Alpha"));

    // A backslash keeps the character after it literal, and only an odd number
    // of backslashes escapes (NullRegionData.cs 137-160).
    assert!(matches(r"alpha\%", "Alpha%"));
    assert!(!matches(r"alpha\\%", "Alpha%"));
    assert!(matches(r"%alpha\%region%", "Alpha%Region"));
    assert!(!matches("%alpha%region%", "AlphaXRegion"));
    assert_eq!(unescape_like(r"a\\_b"), r"a\_b");
    assert_eq!(unescape_like(r"trailing\"), r"trailing\");
    assert_eq!(unescape_like("plain"), "plain");
}

#[test]
fn the_distance_comparer_matches_the_pin() {
    // RegionDataDistanceCompare measures from the origin in float, and a
    // negative offset moves up by the region's own size less one.
    let near = row("near", 100, 0, 256, 256);
    let far = row("far", 5000, 0, 256, 256);
    let compare = distance_compare(0, 0);
    assert_eq!(compare(&near, &far), Ordering::Less);
    assert_eq!(compare(&far, &near), Ordering::Greater);
    assert_eq!(compare(&near, &near), Ordering::Equal);

    // A region west of the origin measures from its east edge: dx = -300, then
    // -300 + 255 = -45, so 2025. Without that adjustment it would measure 90000
    // and come out farther than a region at 50, so the rule is observable.
    let west = row("west", -300, 0, 256, 256);
    let at = row("at", 50, 0, 1, 1);
    assert_eq!(distance_compare(0, 0)(&west, &at), Ordering::Less);
    assert_eq!(distance_compare(0, 0)(&at, &west), Ordering::Greater);

    // C#'s float loses the last bit where an f64 would not, and the comparer
    // is written in float, so 16777217 and 16777216 are the same distance.
    assert_eq!(16_777_217.0f32, 16_777_216.0f32);
    assert_ne!(16_777_217.0f64, 16_777_216.0f64);

    // Single.CompareTo orders NaN above every number.
    assert_eq!(compare_floats(f32::NAN, 1.0), Ordering::Greater);
    assert_eq!(compare_floats(1.0, f32::NAN), Ordering::Less);
    assert_eq!(compare_floats(f32::NAN, f32::NAN), Ordering::Equal);
}

#[test]
fn a_negative_position_wraps_into_the_region_coordinate() {
    // RegionData.coordX casts to uint first, so -1 becomes 16777215.
    let wrapped = RegionData::new(
        id(2),
        Uuid::nil(),
        "w".into(),
        -1,
        256,
        256,
        256,
        BTreeMap::new(),
    );
    assert_eq!(wrapped.coord_x(), 16_777_215);
    assert_eq!(wrapped.coord_y(), 1);
}

#[test]
fn the_store_cuts_a_name_to_128_utf16_units() {
    // Substring(0, 128) counts UTF-16 code units.
    let plain = RegionData::new(
        id(3),
        Uuid::nil(),
        "a".repeat(200),
        0,
        0,
        256,
        256,
        BTreeMap::new(),
    );
    plain.truncate_region_name();
    assert_eq!(plain.region_name().chars().count(), 128);

    let astral = RegionData::new(
        id(4),
        Uuid::nil(),
        "\u{1F98A}".repeat(70),
        0,
        0,
        1,
        1,
        BTreeMap::new(),
    );
    astral.truncate_region_name();
    // 64 foxes fill 128 units; a 65th would need two more.
    assert_eq!(astral.region_name().chars().count(), 64);
    assert_eq!(astral.region_name().encode_utf16().count(), 128);

    // A short name is untouched.
    let short = RegionData::new(
        id(5),
        Uuid::nil(),
        "Alpha".into(),
        0,
        0,
        1,
        1,
        BTreeMap::new(),
    );
    short.truncate_region_name();
    assert_eq!(short.region_name(), "Alpha");
}

#[tokio::test]
async fn the_null_provider_keeps_the_callers_row_and_truncates_nothing() {
    let store = NullRegionData::local();
    let long = "L".repeat(200);
    let held = Arc::new(RegionData::new(
        id(6),
        Uuid::nil(),
        long.clone(),
        4200,
        4200,
        256,
        256,
        BTreeMap::from([("Token".to_owned(), Some("token".to_owned()))]),
    ));
    assert!(store.store(Arc::clone(&held)).await.unwrap());

    // Nothing was copied: the row that comes back is the one that went in, and
    // the name is whole where the MySQL provider cuts it to 128.
    let found = store.get_by_id(id(6), Uuid::nil()).await.unwrap().unwrap();
    assert!(Arc::ptr_eq(&found, &held));
    assert_eq!(found.region_name(), long);
    assert_eq!(found.region_name().len(), 200);
    assert_eq!(found.data()["Token"].as_deref(), Some("token"));

    // The specific lookup folds case and ignores the scope.
    assert!(
        store
            .get_specific("ALPHA", Uuid::nil())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn the_null_provider_answers_null_to_a_name_search_and_an_empty_list_to_a_box() {
    let store = NullRegionData::local();
    assert!(
        store
            .store(row("Alpha Region", 4200, 4200, 256, 256))
            .await
            .unwrap()
    );

    // NullRegionData.cs 131-134 answers null, not an empty list.
    assert!(
        store
            .get_by_name("%nothing%", Uuid::nil())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .get_by_name("Alpha%", Uuid::nil())
            .await
            .unwrap()
            .is_some()
    );

    // A box search answers an empty list (NullRegionData.cs 196-214).
    let empty = store
        .get_range(9000, 9000, 9100, 9100, Uuid::nil())
        .await
        .unwrap();
    assert!(empty.is_empty());
    assert_eq!(
        store
            .get_range(4100, 4100, 4300, 4300, Uuid::nil())
            .await
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn the_null_provider_ignores_the_scope_and_keeps_slot_order() {
    let store = NullRegionData::local();
    for (suffix, name, pos_x) in [
        (6u128, "Alpha", 4200i32),
        (7, "Beta", 4300),
        (8, "Gamma", 4400),
    ] {
        // A non-zero scope is stored and still answers under another scope.
        assert!(
            store
                .store(Arc::new(RegionData::new(
                    id(suffix),
                    id(99),
                    name.to_owned(),
                    pos_x,
                    4200,
                    256,
                    256,
                    fields("5"),
                )))
                .await
                .unwrap()
        );
    }

    assert_eq!(
        store
            .get_by_id(id(6), Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .scope_id(),
        id(99)
    );
    assert!(store.get_by_id(id(6), id(7)).await.unwrap().is_some());
    assert!(store.get_at(4250, 4250, id(7)).await.unwrap().is_some());

    // Enumeration follows slot order, and a removal frees its slot for the next
    // insert, as a C# Dictionary does.
    assert!(store.delete(id(7)).await.unwrap());
    assert!(!store.delete(id(7)).await.unwrap());
    assert!(
        store
            .store(Arc::new(RegionData::new(
                id(12),
                Uuid::nil(),
                "Delta".to_owned(),
                4500,
                4200,
                256,
                256,
                fields("0"),
            )))
            .await
            .unwrap()
    );
    let named = store.get_by_name("%", Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(
        named.iter().map(|r| r.region_name()).collect::<Vec<_>>(),
        ["Alpha", "Delta", "Gamma"]
    );
}

/// The other half of the missing static-instance guard. `NullRegionData.cs`
/// 286-289 tests `Instance != this` with no `m_useStaticInstance` guard, so a
/// `"!static"` instance hands its flag lists to the process instance, and with
/// none to build it throws. No test in this binary constructs a shared
/// provider, so the process instance is absent here; the integration binary
/// `three_null_providers_match_the_pin10_sequence` covers the delegation.
#[tokio::test]
async fn a_local_provider_has_no_process_instance_for_its_flag_lists() {
    let store = NullRegionData::local();
    assert!(
        store
            .store(row("Alpha Region", 4200, 4200, 256, 256))
            .await
            .unwrap()
    );
    for future in [
        store.get_default_regions(Uuid::nil()),
        store.get_default_hypergrid_regions(Uuid::nil()),
        store.get_fallback_regions(Uuid::nil()),
        store.get_hyperlinks(Uuid::nil()),
        store.get_online_regions(Uuid::nil()),
    ] {
        assert!(matches!(
            future.await.unwrap_err(),
            RegionStoreError::NoNullInstance
        ));
    }
    // Its other operations still use its own map.
    assert!(
        store
            .get_by_name("Alpha%", Uuid::nil())
            .await
            .unwrap()
            .is_some()
    );
}

#[test]
fn the_flags_cell_folds_where_the_pins_convert_throws() {
    // NullRegionData.cs 297 reads Convert.ToInt32(r.Data["flags"]) with no
    // guard. Measured on .NET 10.0.114 under the invariant culture, in both
    // the string and the boxed-object form the provider calls: a cell that is
    // not an integer throws FormatException, one outside Int32 throws
    // OverflowException, a null cell is zero, and a padded or signed number
    // converts the way Rust's trim and parse read it. D161 records Ferroan's
    // side of the two throwing forms: an unparseable cell folds to zero, the
    // column default, and one that parses outside i32 is masked as i64 bits.
    // The fixture keeps the pin's own answer for each of these shapes, the
    // throws and the list answers alike; this pins the whole matrix in one
    // annotated place.
    let five = [
        RegionFlag::DefaultRegion,
        RegionFlag::FallbackRegion,
        RegionFlag::RegionOnline,
        RegionFlag::Hyperlink,
        RegionFlag::DefaultHgRegion,
    ];
    for (cell, expected) in [
        // The pin's own answers: a padded number, a negative whose bits are
        // the same two's complement on both sides, and a null cell the pin
        // reads as zero.
        (Some(" 5 "), [true, false, true, false, false]),
        (Some("-5"), [true, true, false, true, true]),
        (None, [false; 5]),
        // The pin throws for these: FormatException on "abc" and "5.5",
        // OverflowException on the last two. Ferroan folds the unparseable
        // cell to zero, and masks "4294967300" as i64 bits, whose bit 2 is
        // RegionOnline; folding it to zero would answer false there.
        (Some("abc"), [false; 5]),
        (Some("5.5"), [false; 5]),
        (Some("4294967300"), [false, false, true, false, false]),
        (Some("99999999999999999999999"), [false; 5]),
    ] {
        let mut data = BTreeMap::new();
        data.insert("flags".to_owned(), cell.map(str::to_owned));
        let row = RegionData::new(
            id(20),
            Uuid::nil(),
            "Bad".into(),
            8000,
            5400,
            256,
            256,
            data,
        );
        for (flag, want) in five.iter().zip(expected) {
            assert_eq!(flagged(&row, *flag), want, "cell {cell:?}, flag {flag:?}");
        }
    }
}

#[tokio::test]
async fn the_null_provider_refuses_a_row_past_its_bounds() {
    let store = NullRegionData::local();
    let mut wide = BTreeMap::new();
    for index in 0..=MAX_FIELDS {
        wide.insert(format!("f{index}"), Some("v".to_owned()));
    }
    let err = store
        .store(Arc::new(RegionData::new(
            id(10),
            Uuid::nil(),
            "wide".into(),
            0,
            0,
            1,
            1,
            wide,
        )))
        .await
        .unwrap_err();
    let limit = limit_of(err);
    assert_eq!(limit.id, "regions.fields");
    assert_eq!(limit.maximum, 64); // docs/LIMITS.md
    assert_eq!(limit.observed, MAX_FIELDS + 1);

    let mut heavy = BTreeMap::new();
    heavy.insert("big".to_owned(), Some("x".repeat(MAX_ROW_BYTES)));
    let err = store
        .store(Arc::new(RegionData::new(
            id(11),
            Uuid::nil(),
            "heavy".into(),
            0,
            0,
            1,
            1,
            heavy,
        )))
        .await
        .unwrap_err();
    let limit = limit_of(err);
    assert_eq!(limit.id, "regions.row-bytes");
    assert_eq!(limit.maximum, 16 * 1024); // docs/LIMITS.md
    assert!(limit.observed > MAX_ROW_BYTES);

    // Neither refusal left a row behind.
    assert!(
        store
            .get_by_id(id(10), Uuid::nil())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        store
            .get_by_id(id(11), Uuid::nil())
            .await
            .unwrap()
            .is_none()
    );
}

/// Every bound's mirror. The refusals above each feed one past the cap, so a
/// check that refused the cap itself — `>=` where it means `>` — would pass
/// all of them while the store turned away the boundary
/// [docs/LIMITS.md](../../../LIMITS.md) publishes. These accept a row at each
/// cap exactly and refuse one byte over the row-byte total, pinning both
/// sides.
#[tokio::test]
async fn the_null_provider_accepts_a_row_at_its_bounds() {
    let store = NullRegionData::local();

    // Exactly MAX_FIELDS fields; the refusal above feeds MAX_FIELDS + 1.
    let mut wide = BTreeMap::new();
    for index in 0..MAX_FIELDS {
        wide.insert(format!("f{index}"), Some("v".to_owned()));
    }
    assert!(
        store
            .store(Arc::new(RegionData::new(
                id(20),
                Uuid::nil(),
                "at-cap-fields".into(),
                0,
                0,
                1,
                1,
                wide,
            )))
            .await
            .unwrap()
    );
    let held = store.get_by_id(id(20), Uuid::nil()).await.unwrap().unwrap();
    assert_eq!(held.data().len(), MAX_FIELDS);

    // Exactly MAX_ROW_BYTES validated bytes. `validate` sums the region name,
    // the constant 72, both UUID strings and every key and value; the one
    // value fills what is left of the 16 KiB.
    let region_id = id(21);
    let scope_id = Uuid::nil();
    let name = "at-cap-bytes";
    let key = "big";
    let value_len = MAX_ROW_BYTES
        - name.len()
        - 72
        - region_id.to_string().len()
        - scope_id.to_string().len()
        - key.len();
    let mut heavy = BTreeMap::new();
    heavy.insert(key.to_owned(), Some("x".repeat(value_len)));
    assert!(
        store
            .store(Arc::new(RegionData::new(
                region_id,
                scope_id,
                name.to_owned(),
                0,
                0,
                1,
                1,
                heavy,
            )))
            .await
            .unwrap()
    );

    // One byte over the same total is refused, so the acceptance above cannot
    // pass a check that reads `>=` and the refusal below one cannot pass a
    // check that reads `>`.
    let mut over = BTreeMap::new();
    over.insert(key.to_owned(), Some("x".repeat(value_len + 1)));
    let err = store
        .store(Arc::new(RegionData::new(
            region_id,
            scope_id,
            name.to_owned(),
            0,
            0,
            1,
            1,
            over,
        )))
        .await
        .unwrap_err();
    let limit = limit_of(err);
    assert_eq!(limit.id, "regions.row-bytes");
    assert_eq!(limit.maximum, 16 * 1024); // docs/LIMITS.md
    assert_eq!(limit.observed, MAX_ROW_BYTES + 1);

    // The refusal changed nothing: the at-cap row is still held, whole.
    let held = store.get_by_id(region_id, scope_id).await.unwrap().unwrap();
    let big = held.data().remove(key).unwrap();
    assert_eq!(big.as_deref().map(str::len), Some(value_len));
}

#[test]
fn the_containment_and_overlap_rules_match_both_providers() {
    let region = row("r", 100, 100, 256, 256);
    // MySQLRegionData.cs 136-137 and NullRegionData.cs 173-174.
    assert!(contains(&region, 100, 100));
    assert!(contains(&region, 355, 355));
    assert!(!contains(&region, 356, 100));
    assert!(!contains(&region, 99, 100));

    // MySQLRegionData.cs 210-211 and NullRegionData.cs 207-208.
    assert!(overlaps(&region, 0, 0, 200, 200));
    assert!(overlaps(&region, 355, 355, 400, 400));
    assert!(!overlaps(&region, 356, 0, 400, 400));
    assert!(!overlaps(&region, 0, 0, 99, 400));
}

/// One distinct row per call, so a bound test can fill a provider.
fn bulk(index: u128, flags: &str) -> Arc<RegionData> {
    let mut data = BTreeMap::new();
    data.insert("flags".to_owned(), Some(flags.to_owned()));
    Arc::new(RegionData::new(
        id(index),
        Uuid::nil(),
        format!("Bulk {index}"),
        4200,
        4200,
        256,
        256,
        data,
    ))
}

#[tokio::test]
async fn the_null_provider_refuses_a_lookup_past_its_result_bound() {
    let store = NullRegionData::local();
    for index in 0..=MAX_RESULTS {
        assert!(store.store(bulk(index as u128, "0")).await.unwrap());
    }

    // Every name answers the pattern, and the bound refuses the 1,025th match.
    let error = limit_of(store.get_by_name("Bulk%", Uuid::nil()).await.unwrap_err());
    assert_eq!(error.id, "regions.results");
    assert_eq!(error.maximum, 1024); // docs/LIMITS.md
    assert_eq!(error.observed, MAX_RESULTS + 1);

    // The refusal is on the lookup and not on the rows: what is held stays, and
    // a pattern that matches one row still answers it.
    assert!(store.get_by_id(id(0), Uuid::nil()).await.unwrap().is_some());
    assert_eq!(
        store
            .get_by_name("Bulk 1024", Uuid::nil())
            .await
            .unwrap()
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn the_null_provider_refuses_a_box_search_past_its_bound() {
    let store = NullRegionData::local();
    for index in 0..=MAX_RESULTS {
        assert!(store.store(bulk(index as u128, "0")).await.unwrap());
    }
    // Every row sits in the box and the bound refuses the 1,025th match. The
    // flag lists are not tested here: a local instance hands them to the
    // process instance, which no test in this binary builds.
    let error = limit_of(
        store
            .get_range(4200, 4200, 4455, 4455, Uuid::nil())
            .await
            .unwrap_err(),
    );
    assert_eq!(error.id, "regions.results");
    assert_eq!(error.maximum, 1024); // docs/LIMITS.md
    assert_eq!(error.observed, MAX_RESULTS + 1);
}

/// The cap counts the rows a lookup answers, not the rows it visits. A store
/// holding the cap matching rows and further rows the pattern and the box both
/// refuse still answers the cap, on both searches.
#[tokio::test]
async fn the_null_provider_counts_matches_not_rows_visited() {
    let store = NullRegionData::local();
    for index in 0..MAX_RESULTS {
        assert!(store.store(bulk(index as u128, "0")).await.unwrap());
    }
    // Two rows stored after the matches: another name, and a box far away.
    for index in MAX_RESULTS as u128..MAX_RESULTS as u128 + 2 {
        assert!(
            store
                .store(Arc::new(RegionData::new(
                    id(index),
                    Uuid::nil(),
                    format!("Other {index}"),
                    0,
                    0,
                    256,
                    256,
                    fields("0"),
                )))
                .await
                .unwrap()
        );
    }

    let named = store
        .get_by_name("Bulk%", Uuid::nil())
        .await
        .unwrap()
        .expect("a name search that matches answers a list");
    assert_eq!(named.len(), MAX_RESULTS);
    let boxed = store
        .get_range(4200, 4200, 4455, 4455, Uuid::nil())
        .await
        .unwrap();
    assert_eq!(boxed.len(), MAX_RESULTS);
}

#[tokio::test]
async fn the_null_provider_refuses_a_region_past_its_bound() {
    let store = NullRegionData::local();
    for index in 0..MAX_NULL_REGIONS {
        assert!(store.store(bulk(index as u128, "0")).await.unwrap());
    }
    let error = limit_of(
        store
            .store(bulk(MAX_NULL_REGIONS as u128, "0"))
            .await
            .unwrap_err(),
    );
    assert_eq!(error.id, "regions.null-regions");
    assert_eq!(error.maximum, 4096); // docs/LIMITS.md
    assert_eq!(error.observed, MAX_NULL_REGIONS + 1);

    // The rows already held stay, and the refused one is not in.
    assert!(store.get_by_id(id(0), Uuid::nil()).await.unwrap().is_some());
    assert!(
        store
            .get_by_id(id(MAX_NULL_REGIONS as u128), Uuid::nil())
            .await
            .unwrap()
            .is_none()
    );
}

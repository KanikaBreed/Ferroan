// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Replays the pinned Null regions provider's recorded sequence.
//!
//! This is a separate test binary on purpose. `NullRegionData` keeps its
//! process-wide `Instance`, and the recording depends on the order the three
//! instances are built in, so it needs the clean process a fresh binary gives.
//! No other test in this crate reads that instance.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;

use ferroan_services::regions::RegionStoreError;
use ferroan_services::regions::{NullRegionData, RegionData, RegionFlag, RegionStore};
use serde_json::{Value, json};
use uuid::Uuid;

const FIXTURE: &str = include_str!("../../../fixtures/grid/null.json");

#[tokio::test]
async fn three_null_providers_match_the_pin10_sequence() {
    let fixture: Value = serde_json::from_str(FIXTURE).unwrap();
    assert_eq!(
        fixture["revision"].as_str(),
        Some("7dbaf74dd6d4c520d31875b7e37a31fade29323a"),
        "the fixture is recorded at Pin10"
    );

    // The revision is not the only thing that binds this file to the pin. An
    // emptied or truncated `steps` array would replay nothing and still pass, so
    // the shape the oracle writes is asserted before any step is: the count
    // docs/found/Q29a.md reports, the three instances it builds, and every
    // operation the row's behaviors are told apart by.
    let steps = fixture["steps"].as_array().unwrap();
    assert_eq!(
        steps.len(),
        61,
        "docs/found/Q29a.md reports 61 recorded steps"
    );
    let instances: BTreeSet<u64> = steps
        .iter()
        .map(|step| step["instance"].as_u64().unwrap())
        .collect();
    assert_eq!(
        instances,
        BTreeSet::from([0, 1, 2]),
        "the recording covers the static-instance row and both default instances"
    );
    assert!(
        steps
            .iter()
            .all(|step| step["op"].as_str().is_some_and(|op| !op.is_empty())),
        "every step names one operation"
    );
    let ops: BTreeSet<&str> = steps
        .iter()
        .filter_map(|step| step["op"].as_str())
        .collect();
    for wanted in [
        "store",
        "store-long",
        "store-percent",
        "store-noflags",
        "get-id",
        "get-specific-folded",
        "get-name-folded",
        "get-name-percent",
        "get-name-escaped",
        "get-name-after-reuse",
        "get-at-inside",
        "get-at-outside",
        "get-range-hit",
        "get-range-miss",
        "delete-hit",
        "delete-miss",
        "delete-middle",
        "store-after-delete",
        "default-regions",
        "online-regions",
        "online-regions-without-cell",
        "delete-noflags",
        "store-badflags",
        "online-regions-bad-value",
        "delete-badflags",
        "store-pad",
        "store-neg",
        "store-null",
        "default-regions-mixed",
        "online-regions-mixed",
        "store-big",
        "online-regions-big",
        "delete-big",
        "store-huge",
        "online-regions-huge",
        "delete-huge",
    ] {
        assert!(
            ops.contains(wanted),
            "the recording lost every {wanted} step, so it no longer tells that behavior apart"
        );
    }

    // The oracle builds the "!static" instance first and the two default ones
    // after its first call, so no process Instance exists when the first step
    // runs. A later instance changes nothing: the first default one owns the
    // process instance either way.
    let mut stores: Vec<NullRegionData> = vec![NullRegionData::local()];
    // The row each instance last stored. The oracle changes one after storing
    // it, and the Null provider keeps that same object.
    let mut held: Vec<Option<Arc<RegionData>>> = vec![None];

    for (index, step) in steps.iter().enumerate() {
        let wanted = step["instance"].as_u64().unwrap() as usize;
        while stores.len() <= wanted {
            stores.push(NullRegionData::shared());
            held.push(None);
        }
        let store: &dyn RegionStore = &stores[wanted];
        let input = &step["input"];
        let op = step["op"].as_str().unwrap();
        let actual = replay(store, op, input, &step["result"], wanted, &mut held).await;
        // Every step is compared with the recording except the four documented
        // divergences, whose arms check the pinned answer themselves.
        if op != "online-regions-without-cell"
            && op != "online-regions-bad-value"
            && op != "online-regions-big"
            && op != "online-regions-huge"
        {
            assert_eq!(
                &actual, &step["result"],
                "step {index} ({op}) differs from the Pin10 recording"
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn replay(
    store: &dyn RegionStore,
    op: &str,
    input: &Value,
    pinned: &Value,
    instance: usize,
    held: &mut [Option<Arc<RegionData>>],
) -> Value {
    let outcome = |result: Result<bool, RegionStoreError>| recorded(result, |stored| json!(stored));
    let one = |result: Result<Option<Arc<RegionData>>, RegionStoreError>| {
        recorded(result, |row| row.map_or(Value::Null, |row| snapshot(&row)))
    };
    let many =
        |result: Result<Vec<Arc<RegionData>>, RegionStoreError>| recorded(result, rows_value);
    match op {
        "store" | "store-long" | "store-percent" | "store-scoped" | "store-noflags"
        | "store-after-delete" | "store-badflags" | "store-pad" | "store-neg" | "store-null"
        | "store-big" | "store-huge" => {
            let built = build_row(input);
            held[instance] = Some(Arc::clone(&built));
            outcome(store.store(built).await)
        }
        // The oracle changed the row it stored. Null keeps that object, so the
        // next read shows the change.
        "change-held" => {
            let stored = held[instance]
                .clone()
                .expect("this instance stored a row before changing it");
            let mut fields = stored.fields();
            fields.pos_x = int(input, "pos_x");
            fields
                .data
                .insert("serverPort".to_owned(), Some(text(input, "server_port")));
            Value::Null
        }
        "get-id"
        | "get-id-other-scope"
        | "get-id-held"
        | "get-id-after-instance"
        | "get-long"
        | "get-after-delete" => one(store.get_by_id(id(input), scope(input)).await),
        "get-at-inside" | "get-at-other-scope" | "get-at-outside" => one(store
            .get_at(int(input, "x"), int(input, "y"), scope(input))
            .await),
        "get-range-hit" | "get-range-miss" => many(
            store
                .get_range(
                    int(input, "x0"),
                    int(input, "y0"),
                    int(input, "x1"),
                    int(input, "y1"),
                    scope(input),
                )
                .await,
        ),
        "get-name-exact"
        | "get-name-folded"
        | "get-name-contains"
        | "get-name-prefix"
        | "get-name-suffix"
        | "get-name-percent"
        | "get-name-escaped"
        | "get-name-after-reuse"
        | "get-name-miss"
        | "get-name-scoped" => {
            // Null answers null where nothing matched, so the difference from
            // an empty list is kept.
            let found = store
                .get_by_name(&text(input, "pattern"), scope(input))
                .await;
            recorded(found, |found| found.map_or(Value::Null, rows_value))
        }
        "get-specific-folded" | "get-specific-miss" => {
            one(store.get_specific(&text(input, "name"), scope(input)).await)
        }
        "delete-miss" | "delete-hit" | "delete-middle" | "delete-noflags" | "delete-badflags"
        | "delete-big" | "delete-huge" => outcome(store.delete(id(input)).await),
        "online-regions-without-cell" => {
            // One of the four places the port and the recording disagree.
            // NullRegionData.cs 297 reads `r.Data["flags"]` with no guard, so
            // one row without the cell throws KeyNotFoundException for the
            // whole list. Ferroan reads the cell as the column default, zero,
            // and returns the rows that match. The difference is recorded in
            // docs/found/Q29a.md and TB268.
            assert!(
                pinned.get("error").and_then(Value::as_str) == Some("KeyNotFoundException"),
                "the pin threw for a row with no flags cell"
            );
            let found = many(
                store
                    .get_flagged(RegionFlag::RegionOnline, scope(input))
                    .await,
            );
            let rows = found.as_array().unwrap();
            assert_eq!(rows.len(), 1, "only the row that holds the bit answers");
            assert_eq!(
                rows[0]["data"]["flags"].as_str(),
                Some("5"),
                "the row with no flags cell reads as the column default, zero"
            );
            found
        }
        "online-regions-bad-value" => {
            // The value form of the same unguarded read: a cell that is
            // present but not an integer throws FormatException for the whole
            // list (NullRegionData.cs 297), as the missing cell threw
            // KeyNotFoundException. The row without a cell was deleted first,
            // so the recorded exception is the value form's. Ferroan folds the
            // cell to the column default, zero, and answers the rows that
            // match; D161 records the difference.
            assert!(
                pinned.get("error").and_then(Value::as_str) == Some("FormatException"),
                "the pin threw for a flags cell that is not an integer"
            );
            let found = many(
                store
                    .get_flagged(RegionFlag::RegionOnline, scope(input))
                    .await,
            );
            let rows = found.as_array().unwrap();
            assert_eq!(rows.len(), 1, "only the row that holds the bit answers");
            assert_eq!(rows[0]["name"].as_str(), Some("Alpha Region"));
            assert_eq!(
                rows[0]["data"]["flags"].as_str(),
                Some("5"),
                "the malformed cell folded to zero and answers no list"
            );
            // The DefaultRegion list answers the same row and not the folded
            // one: a fold to any value with bit 0 or bit 2 would put it in a
            // list, and a refusal would panic in the `recorded` helper.
            let defaults = many(
                store
                    .get_flagged(RegionFlag::DefaultRegion, scope(input))
                    .await,
            );
            let default_rows = defaults.as_array().unwrap();
            assert_eq!(
                default_rows.len(),
                1,
                "the folded cell matches no flag, so no list holds it"
            );
            assert_eq!(default_rows[0]["name"].as_str(), Some("Alpha Region"));
            found
        }
        "online-regions-big" | "online-regions-huge" => {
            // The out-of-range cells: the pin's Convert.ToInt32 throws
            // OverflowException for the whole list (NullRegionData.cs 297),
            // and the recording carries the exception name so a regeneration
            // re-derives it. The throwing row is the only malformed one in
            // the list, so the recorded exception is this shape's. Ferroan's
            // side is D161's: a cell that parses outside i32 is masked as
            // i64 bits, and one that does not parse at all folds to zero.
            assert!(
                pinned.get("error").and_then(Value::as_str) == Some("OverflowException"),
                "the pin threw for a flags cell outside Int32"
            );
            let found = many(
                store
                    .get_flagged(RegionFlag::RegionOnline, scope(input))
                    .await,
            );
            let mut names: Vec<&str> = found
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|row| row["name"].as_str())
                .collect();
            names.sort_unstable();
            let wanted: Vec<&str> = if op == "online-regions-big" {
                // 4294967300 holds bit 2, so the masked row answers the
                // online list where a fold to zero would drop it.
                vec!["Alpha Region", "Big Flags", "Pad Flags"]
            } else {
                // Outside i64 the cell does not parse, folds to zero and
                // answers no list.
                vec!["Alpha Region", "Pad Flags"]
            };
            assert_eq!(names, wanted, "the out-of-range cell's online list");
            found
        }
        "flags-before-instance"
        | "flags-after-instance"
        | "default-regions"
        | "default-hypergrid-regions"
        | "fallback-regions"
        | "hyperlinks"
        | "online-regions"
        | "default-regions-scoped"
        | "default-regions-mixed"
        | "online-regions-mixed" => {
            let flag = match text(input, "flag").as_str() {
                "DefaultRegion" => RegionFlag::DefaultRegion,
                "DefaultHgRegion" => RegionFlag::DefaultHgRegion,
                "FallbackRegion" => RegionFlag::FallbackRegion,
                "Hyperlink" => RegionFlag::Hyperlink,
                "RegionOnline" => RegionFlag::RegionOnline,
                other => panic!("unrecorded flag {other}"),
            };
            many(store.get_flagged(flag, scope(input)).await)
        }
        other => panic!("unrecorded operation {other}"),
    }
}

/// Maps Ferroan's error onto the exception name the pin recorded, for the
/// two flag lists answered with a `NullReferenceException` because the flags
/// overload dereferences a null `Instance` (`NullRegionData.cs` 288). The
/// four divergence arms check the pin's exception themselves and pass
/// Ferroan's own answer through here.
fn recorded<T>(result: Result<T, RegionStoreError>, map: impl FnOnce(T) -> Value) -> Value {
    match result {
        Ok(value) => map(value),
        Err(RegionStoreError::NoNullInstance) => json!({ "error": "NullReferenceException" }),
        Err(other) => panic!("unexpected error {other:?}"),
    }
}

fn rows_value(found: Vec<Arc<RegionData>>) -> Value {
    Value::Array(found.iter().map(snapshot).collect())
}

fn snapshot(row: &Arc<RegionData>) -> Value {
    let data: Value = row
        .data()
        .into_iter()
        .map(|(key, value)| (key, value.map_or(Value::Null, Value::from)))
        .collect();
    json!({
        "id": row.region_id().to_string(),
        "scope": row.scope_id().to_string(),
        "name": row.region_name(),
        "x": row.pos_x(),
        "y": row.pos_y(),
        "sizeX": row.size_x(),
        "sizeY": row.size_y(),
        "coordX": row.coord_x(),
        "coordY": row.coord_y(),
        "data": data,
    })
}

fn build_row(input: &Value) -> Arc<RegionData> {
    Arc::new(RegionData::new(
        Uuid::parse_str(input["id"].as_str().unwrap()).unwrap(),
        Uuid::parse_str(input["scope"].as_str().unwrap()).unwrap(),
        input["name"].as_str().unwrap().to_owned(),
        int(input, "x"),
        int(input, "y"),
        int(input, "sizeX"),
        int(input, "sizeY"),
        fields(input),
    ))
}

fn fields(input: &Value) -> BTreeMap<String, Option<String>> {
    input["data"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), value.as_str().map(str::to_owned)))
        .collect()
}

fn id(input: &Value) -> Uuid {
    Uuid::parse_str(input["id"].as_str().unwrap()).unwrap()
}

fn scope(input: &Value) -> Uuid {
    Uuid::parse_str(input["scope"].as_str().unwrap()).unwrap()
}

fn text(input: &Value, key: &str) -> String {
    input[key].as_str().unwrap().to_owned()
}

fn int(input: &Value, key: &str) -> i32 {
    input[key].as_i64().unwrap() as i32
}

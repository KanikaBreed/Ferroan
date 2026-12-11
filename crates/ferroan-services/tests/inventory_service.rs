// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Replay the pinned `POST /xinventory` observations.
//!
//! [tools/inventory-oracle](../../../tools/inventory-oracle/README.md) runs the
//! pin's `XInventoryService` and `XInventoryConnectorPostHandler` on a real
//! HTTP server over SQLite, the one backend the Q28a store speaks, and records
//! every reply and both tables. These tests send the same bodies to Ferroan and
//! compare. Nothing here is a Ferroan round trip: the expected bytes and rows
//! come from C#.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_services::InventoryHttp;
use serde_json::{Value, json};
use sqlx::Row;
use tower::ServiceExt;

fn config(connection: &str) -> Config {
    let mut config = Config::default();
    config.set(
        "InventoryService",
        "LocalServiceModule",
        "OpenSim.Services.InventoryService.dll:XInventoryService",
    );
    config.set(
        "InventoryService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );
    config.set("InventoryService", "ConnectionString", connection);
    config
}

fn fixture() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/inventory")
        .join("service.json");
    let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["pin"], ferroan_http::REFERENCE_TRANQUILLITY_REVISION);
    assert_eq!(value["suite"].as_str().unwrap(), "inventory");
    assert_eq!(value["backend"].as_str().unwrap(), "sqlite");
    value
}

/// A fresh copy of the committed schema, the file the oracle seeds and this
/// replays against, so both sides read the same rows.
async fn open() -> (InventoryHttp, Pool, ferroan_testkit::TempDir) {
    let dir = ferroan_testkit::TempDir::new("ferroan-inventory");
    let path = dir.path().join("XInventoryStore.db");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/XInventoryStore.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let http = InventoryHttp::open(&config(&connection)).await.unwrap();
    let pool = Pool::connect(Backend::Sqlite, &connection).await.unwrap();
    (http, pool, dir)
}

#[tokio::test]
async fn sqlite_inventory_http_matches_the_pin() {
    // Held for the whole replay, which reads no counter of its own: this is the
    // one test whose request set grows with the oracle, and a step that crossed
    // a bound would otherwise be free to land between another test's `before`
    // snapshot and its re-read. See BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    replay(&http, &pool, &fixture()).await;
    // The service opened the pool from configuration; close it before the
    // guard removes the folder, and fail on a leftover (docs/TESTING.md).
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// The fixture's lowercase hex, back to bytes.
fn unhex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            u8::from_str_radix(std::str::from_utf8(pair).expect("hex"), 16).expect("a hex pair")
        })
        .collect()
}

/// A recorded step's reply bytes, by label. The expected documents the bound
/// tests judge a refusal by are read out of the fixture this way and not taken
/// from `FAILURE_XML` or `SUCCESS_XML`, the constants the handler under test
/// also reads: an expectation the implementation supplies cannot fail when the
/// implementation moves.
fn step_reply(fixture: &Value, label: &str) -> Vec<u8> {
    let steps = fixture["steps"].as_array().expect("the fixture's steps");
    let step = steps
        .iter()
        .find(|step| step["label"].as_str() == Some(label))
        .unwrap_or_else(|| panic!("the fixture has no step labelled {label}"));
    unhex(step["reply"].as_str().expect("the recorded reply"))
}

/// The pin's own Failure document. The step is `METHOD=nope`, which the pin's
/// switch does not reach (`XInventoryInConnector.cs` 173) and which therefore
/// answers `FailureResult` at 180; the replay compares the constant with it
/// across the fixture's Failure steps.
fn pin_failure_document() -> Vec<u8> {
    step_reply(&fixture(), "unknown method")
}

/// The pin's own Success document, `BoolResult(true)`'s bytes, read from a
/// recorded write that answered true. The bound tests judge a skip that still
/// answers true by it.
fn pin_success_document() -> Vec<u8> {
    step_reply(&fixture(), "add folder to I's root")
}

/// Every recorded step, in order: the clears and seeds, then each POST with its
/// reply, then the snapshot a step recorded. The last comparison is the rows the
/// whole run leaves behind, which is also the proof that no read wrote.
async fn replay(http: &InventoryHttp, pool: &Pool, fixture: &Value) {
    let known = known_uuids(fixture);
    let router = http.clone().into_router();
    for step in fixture["steps"].as_array().expect("steps") {
        let label = step["label"].as_str().expect("label");
        match step["kind"].as_str().expect("kind") {
            "sql" => {
                sqlx::query(step["sql"].as_str().expect("sql"))
                    .execute(pool.sqlite().expect("a SQLite pool"))
                    .await
                    .expect("the recorded statement");
            }
            "post" => {
                let mut request = Request::post("/xinventory")
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
                if step["shard"].as_bool().expect("shard") {
                    request = request.header("X-SecondLife-Shard", "fixture");
                }
                let response = router
                    .clone()
                    .oneshot(
                        request
                            .body(Body::from(step["body"].as_str().expect("body").to_owned()))
                            .unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    response.status().as_u16() as u64,
                    step["status"].as_u64().expect("status"),
                    "{label}"
                );
                assert_eq!(
                    response.headers()[header::CONTENT_TYPE],
                    step["contentType"].as_str().expect("contentType"),
                    "{label}"
                );
                let body = to_bytes(response.into_body(), ferroan_http::MAX_QUERY_BYTES)
                    .await
                    .unwrap();
                // SQLite reads in a fixed order the seed steps fix, so the reply
                // is compared byte for byte with nothing normalised away.
                let expected = unhex(step["reply"].as_str().expect("reply"));
                assert_eq!(body, expected, "{label}");
            }
            other => panic!("{label}: unknown step kind {other}"),
        }
        if let Some(table) = step.get("table") {
            // A write step carries the one agent's rows (`tableAgent`); the
            // seeds and the reads carry both tables. Either way the generated
            // uuids are normalised to placeholders before the comparison, so a
            // CreateUserInventory's random ids do not make the file differ run
            // to run.
            let observed = match step.get("tableAgent").and_then(|agent| agent.as_str()) {
                Some(agent) => snapshot_for(pool, agent).await,
                None => snapshot(pool).await,
            };
            assert_eq!(normalize(&observed, &known), *table, "{label}");
        }
    }
    assert_eq!(
        normalize(&snapshot(pool).await, &known),
        fixture["rows"],
        "the rows the run leaves behind"
    );
}

const FOLDER_SELECT: &str = "select cast(folderName as text) as folderName, cast(type as text) as type, cast(version as text) as version, cast(folderID as text) as folderID, cast(agentID as text) as agentID, cast(parentFolderID as text) as parentFolderID from inventoryfolders";

const ITEM_SELECT: &str = "select cast(assetID as text) as assetID, cast(assetType as text) as assetType, cast(inventoryName as text) as inventoryName, cast(inventoryDescription as text) as inventoryDescription, cast(inventoryNextPermissions as text) as inventoryNextPermissions, cast(inventoryCurrentPermissions as text) as inventoryCurrentPermissions, cast(invType as text) as invType, cast(creatorID as text) as creatorID, cast(inventoryBasePermissions as text) as inventoryBasePermissions, cast(inventoryEveryOnePermissions as text) as inventoryEveryOnePermissions, cast(salePrice as text) as salePrice, cast(saleType as text) as saleType, cast(creationDate as text) as creationDate, cast(groupID as text) as groupID, cast(groupOwned as text) as groupOwned, cast(flags as text) as flags, cast(inventoryID as text) as inventoryID, cast(parentFolderID as text) as parentFolderID, cast(avatarID as text) as avatarID, cast(inventoryGroupPermissions as text) as inventoryGroupPermissions, cast(experienceID as text) as experienceID from inventoryitems";

const FOLDER_COLUMNS: &[&str] = &[
    "folderName",
    "type",
    "version",
    "folderID",
    "agentID",
    "parentFolderID",
];

const ITEM_COLUMNS: &[&str] = &[
    "assetID",
    "assetType",
    "inventoryName",
    "inventoryDescription",
    "inventoryNextPermissions",
    "inventoryCurrentPermissions",
    "invType",
    "creatorID",
    "inventoryBasePermissions",
    "inventoryEveryOnePermissions",
    "salePrice",
    "saleType",
    "creationDate",
    "groupID",
    "groupOwned",
    "flags",
    "inventoryID",
    "parentFolderID",
    "avatarID",
    "inventoryGroupPermissions",
    "experienceID",
];

/// Both tables as the oracle reads them: every column cast to text and read
/// with an `ORDER BY`, a NULL cell as the empty string. The statement's order
/// is the raw ids'; `normalize` puts the rows in canonical id order afterwards,
/// because a generated folder's raw id is random.
async fn snapshot(pool: &Pool) -> Value {
    snapshot_where(pool, None).await
}

/// The snapshot narrowed to one agent's rows — folders by `agentID`, items by
/// `avatarID` — which is what a write step's `tableAgent` carries. The agent is
/// a uuid the fixture recorded, not request text, so the `where` is built from
/// it as the oracle's does.
async fn snapshot_for(pool: &Pool, agent: &str) -> Value {
    snapshot_where(pool, Some(agent)).await
}

async fn snapshot_where(pool: &Pool, agent: Option<&str>) -> Value {
    let (folder_where, item_where) = match agent {
        None => (String::new(), String::new()),
        Some(agent) => (
            format!(" where agentID = '{agent}'"),
            format!(" where avatarID = '{agent}'"),
        ),
    };
    json!({
        "folders": rows(pool, &format!("{FOLDER_SELECT}{folder_where} order by folderID"), FOLDER_COLUMNS).await,
        "items": rows(pool, &format!("{ITEM_SELECT}{item_where} order by inventoryID"), ITEM_COLUMNS).await,
    })
}

async fn rows(pool: &Pool, sql: &str, columns: &[&str]) -> Value {
    let found = sqlx::query(sql)
        .fetch_all(pool.sqlite().expect("a SQLite pool"))
        .await
        .expect("the snapshot");
    Value::Array(
        found
            .iter()
            .map(|row| {
                let mut object = serde_json::Map::new();
                for name in columns {
                    let text: Option<String> = row.try_get(name).expect("a text column");
                    object.insert((*name).to_string(), Value::String(text.unwrap_or_default()));
                }
                Value::Object(object)
            })
            .collect(),
    )
}

/// The uuids the fixture owns, from the recorded `known_uuids`.
fn known_uuids(fixture: &Value) -> HashSet<String> {
    fixture["known_uuids"]
        .as_array()
        .expect("known_uuids")
        .iter()
        .map(|value| value.as_str().expect("a known uuid").to_string())
        .collect()
}

/// The folder fields a generated uuid is remapped through, and the item fields
/// the same way. `creatorID` is not here: it is a cell that may carry a uuid
/// and ordinary text, and the oracle leaves it.
const FOLDER_UUID_FIELDS: &[&str] = &["folderID", "agentID", "parentFolderID"];
const ITEM_UUID_FIELDS: &[&str] = &[
    "assetID",
    "groupID",
    "inventoryID",
    "parentFolderID",
    "avatarID",
    "experienceID",
];

/// Replace the generated uuids with the content-assigned placeholders, exactly
/// as the oracle's `Normalize` does, so a recorded table and this replay's
/// snapshot agree. `CreateUserInventory` gives every folder it creates a
/// `UUID.Random()` id, which differs run to run, so a folder row whose id is
/// not `known` records as `generated-NN` instead. The placeholders are assigned
/// by sorting the generated folder rows by `(folderName, type, agentID)` —
/// stable, because a created folder's name, type and agent do not change, and
/// unique here, because the generated folders' names are distinct within an
/// agent and the agent distinguishes agents — so the same folder takes the same
/// placeholder in every snapshot it appears in. A tie would mean two folders
/// this rule cannot tell apart, which panics rather than guesses. The names,
/// types and agents are ASCII, so the ordinal comparison here is the oracle's
/// `string.CompareOrdinal`. Parent references are remapped through the same map.
/// The rows are then put in canonical id order — folders by their canonical
/// `folderID`, items by their canonical `inventoryID` — because the snapshot's
/// `order by folderID` sorts the raw ids, and a generated folder's raw id is
/// random: the placeholders are stable, the raw row order is not.
fn normalize(table: &Value, known: &HashSet<String>) -> Value {
    let mut folders = table["folders"].as_array().expect("folders").clone();
    let mut items = table["items"].as_array().expect("items").clone();

    let mut generated: Vec<(String, String, String, String)> = folders
        .iter()
        .filter(|row| !known.contains(row["folderID"].as_str().expect("folderID")))
        .map(|row| {
            (
                row["folderName"].as_str().expect("folderName").to_string(),
                row["type"].as_str().expect("type").to_string(),
                row["agentID"].as_str().expect("agentID").to_string(),
                row["folderID"].as_str().expect("folderID").to_string(),
            )
        })
        .collect();
    generated.sort_by(|a, b| (&a.0, &a.1, &a.2).cmp(&(&b.0, &b.1, &b.2)));
    for pair in generated.windows(2) {
        assert_ne!(
            (&pair[0].0, &pair[0].1, &pair[0].2),
            (&pair[1].0, &pair[1].1, &pair[1].2),
            "two generated folders share a placeholder key; the normalisation is ambiguous"
        );
    }
    let mut placeholders: HashMap<String, String> = HashMap::new();
    for (index, (_, _, _, id)) in generated.iter().enumerate() {
        placeholders.insert(id.clone(), format!("generated-{index:02}"));
    }
    let canon = |value: &str| -> String {
        if known.contains(value) {
            value.to_string()
        } else if let Some(placeholder) = placeholders.get(value) {
            placeholder.clone()
        } else {
            panic!("uuid {value} is neither known nor a generated folder");
        }
    };

    for row in folders.iter_mut() {
        for field in FOLDER_UUID_FIELDS {
            let current = row[*field].as_str().expect("a uuid field").to_string();
            row[*field] = Value::String(canon(&current));
        }
    }
    for row in items.iter_mut() {
        for field in ITEM_UUID_FIELDS {
            let current = row[*field].as_str().expect("a uuid field").to_string();
            row[*field] = Value::String(canon(&current));
        }
    }
    // The canonical id order, not the statement's raw one: a generated folder's
    // raw id is a fresh random uuid, so the snapshot's `order by folderID`
    // lists the rows differently every run even though the placeholder numbers
    // are stable. The canonical ids are the tables' primary keys, so this sort
    // is total, and it is what the oracle's `Normalize` ends with.
    folders.sort_by(|a, b| {
        a["folderID"]
            .as_str()
            .expect("a canonical folderID")
            .cmp(b["folderID"].as_str().expect("a canonical folderID"))
    });
    items.sort_by(|a, b| {
        a["inventoryID"]
            .as_str()
            .expect("a canonical inventoryID")
            .cmp(b["inventoryID"].as_str().expect("a canonical inventoryID"))
    });
    json!({ "folders": folders, "items": items })
}

/// `inventory.multi-ids`: a `COUNT` past the bound is refused before the pin's
/// `UUID[]` allocation or its zero tail is fetched, and the `ITEMS` list of
/// `GETMULTIPLEITEMS` past the same bound is refused too. The pin caps neither:
/// it allocates `COUNT` uuids and runs `COUNT` reads, or one read per id. The
/// refusal is the Failure document, and each request's own refusal is what the
/// readout delta below measures — the two share one limit id, so a single
/// presence check after both would be satisfied by either one.
#[tokio::test]
async fn a_multi_id_read_past_the_bound_is_refused() {
    // Serialised against the other bound tests; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let principal = "11111111-1111-4111-8111-111111111111";
    let root = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    seed_folder(&pool, root, "My Inventory", 8, 1, principal).await;
    let router = http.clone().into_router();
    // COUNT one past the bound, with a folder that would otherwise answer.
    let before = limit_hits(ferroan_diag::INVENTORY_MULTI_IDS);
    let response = router
        .clone()
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL={principal}&FOLDERS={root}&COUNT={}",
                    ferroan_services::inventory::MAX_MULTI_IDS + 1
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_failure_document(),
        "the COUNT bound answers the Failure document"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_MULTI_IDS),
        before + 1,
        "the COUNT bound reported this request once"
    );
    // The same bound on the `ITEMS` list, which has no COUNT: one id past it.
    let before = limit_hits(ferroan_diag::INVENTORY_MULTI_IDS);
    let ids = (0..=ferroan_services::inventory::MAX_MULTI_IDS)
        .map(|index| format!("11111111-2222-4222-8222-22222222{index:04x}"))
        .collect::<Vec<_>>()
        .join(",");
    let response = router
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=GETMULTIPLEITEMS&PRINCIPAL={principal}&ITEMS={ids}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_failure_document(),
        "the ITEMS bound answers the Failure document"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_MULTI_IDS),
        before + 1,
        "the ITEMS bound reported this request once, and not the COUNT request's"
    );
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// `inventory.multi-ids` accepts a request AT the bound, not past it: a `COUNT`
/// of exactly `MAX_MULTI_IDS` and an `ITEMS` list of exactly `MAX_MULTI_IDS`
/// ids are served, where flipping either check from `>` to `>=` refuses them and
/// turns this red on the document. `a_multi_id_read_past_the_bound_is_refused`
/// covers the refusal one id past, which `>=` would still answer, so the
/// acceptance at the bound is what pins the comparison.
#[tokio::test]
async fn a_multi_id_read_at_the_bound_is_served() {
    let (http, pool, dir) = open().await;
    let principal = "11111111-1111-4111-8111-111111111111";
    let root = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    seed_folder(&pool, root, "My Inventory", 8, 1, principal).await;
    let router = http.clone().into_router();
    // COUNT exactly at the bound. The one parseable id fills slot 0 and the
    // other MAX_MULTI_IDS - 1 slots stay at the zero UUID, whose content the
    // service answers like any folder's, so the served document carries the
    // zero folder's collection and is not the Failure document.
    let response = router
        .clone()
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL={principal}&FOLDERS={root}&COUNT={}",
                    ferroan_services::inventory::MAX_MULTI_IDS
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), ferroan_http::MAX_QUERY_BYTES)
        .await
        .unwrap();
    assert_ne!(
        body,
        pin_failure_document(),
        "a COUNT at the bound is served, not refused"
    );
    let zero_slot: &[u8] = b"F_00000000-0000-0000-0000-000000000000";
    assert!(
        body.windows(zero_slot.len())
            .any(|window| window == zero_slot),
        "the zero-UUID slots a COUNT past the parseable ids leaves are answered"
    );
    // The ITEMS list of exactly MAX_MULTI_IDS ids, none of them present: every
    // slot takes its place and answers NULL, and the last slot proves the whole
    // list was fetched and encoded rather than the read refused.
    let ids = (0..ferroan_services::inventory::MAX_MULTI_IDS)
        .map(|index| format!("11111111-2222-4222-8222-22222222{index:04x}"))
        .collect::<Vec<_>>()
        .join(",");
    let response = router
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=GETMULTIPLEITEMS&PRINCIPAL={principal}&ITEMS={ids}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), ferroan_http::MAX_QUERY_BYTES)
        .await
        .unwrap();
    assert_ne!(
        body,
        pin_failure_document(),
        "an ITEMS list at the bound is served, not refused"
    );
    let last_slot: &[u8] = b"item_4095";
    assert!(
        body.windows(last_slot.len())
            .any(|window| window == last_slot),
        "the MAX_MULTI_IDS-th item slot is served"
    );
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// `inventory.reply-rows`: a reply carrying more rows than one store read may
/// keep is refused, where the pin would build it. Two folders of 60,000 items
/// each stay under the per-read `inventory.rows` bound and pass its sum, so
/// removing the reply bound leaves this test red on the document and the
/// readout. The rows are seeded with one statement, as the bound is about the
/// reply and not about the seed.
///
/// The readout is measured as a delta around this one request, and the
/// `inventory.rows` counter is asserted to have stayed where it was: the reply
/// bound and the store's row bound answer the same Failure document, so without
/// that a refusal of the read would be indistinguishable from a refusal of the
/// reply, and a presence check would not tell either from the sibling
/// `GETFOLDERCONTENT` test's refusal of the same id in this process.
#[tokio::test]
async fn a_reply_past_the_row_bound_is_refused() {
    // Serialised against the other bound tests; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let principal = "11111111-1111-4111-8111-111111111111";
    let first = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1";
    let second = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa2";
    seed_folder(&pool, first, "First", 8, 1, principal).await;
    seed_folder(&pool, second, "Second", 8, 1, principal).await;
    // 60,000 items in each folder: under the 100,000 a single read keeps, and
    // over the 100,000 rows one reply may carry once both are read. One
    // statement, distinct ids across both folders, so the primary key holds.
    sqlx::query(
        "with recursive numbered(n) as (
             select 1 union all select n + 1 from numbered where n < 120000
         )
         insert into inventoryitems (assetID, assetType, inventoryName, inventoryDescription,
             inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID,
             inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType,
             creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID,
             inventoryGroupPermissions, experienceID)
         select '2a4880b6-b7a3-690a-2049-bfbe38eafb9f', 1, 'bulk', '', 0, 0, 0,
             '2a4880b6-b7a3-690a-2049-bfbe38eafb9f', 0, 0, 0, 0, 1700000000,
             '00000000-0000-0000-0000-000000000000', 0, 0,
             printf('11111111-2222-4222-8222-%012d', n),
             case when n <= 60000 then ? else ? end,
             ?, 0, '00000000-0000-0000-0000-000000000000'
         from numbered",
    )
    .bind(first)
    .bind(second)
    .bind(principal)
    .execute(pool.sqlite().expect("a SQLite pool"))
    .await
    .unwrap();
    let router = http.clone().into_router();
    let reply_before = limit_hits(ferroan_diag::INVENTORY_REPLY_ROWS);
    let rows_before = limit_hits(ferroan_diag::INVENTORY_ROWS);
    let response = router
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL={principal}&FOLDERS={first},{second}&COUNT=2"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_failure_document(),
        "the reply-row bound answers the Failure document"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_REPLY_ROWS),
        reply_before + 1,
        "inventory.reply-rows reported this request once"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_ROWS),
        rows_before,
        "both folder reads stayed under inventory.rows, which did not report"
    );
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// `inventory.reply-rows` on the other reply built from more than one read: a
/// folder whose child folders and items together pass the bound is refused,
/// where the pin would build the document. One child folder and 100,000 items
/// each stay under the per-read `inventory.rows` bound - the item read answers
/// exactly its cap - and their sum is over the 100,000 rows one reply may carry.
/// This is the only test that crosses the `GETFOLDERCONTENT` guard: the test
/// above goes through `GETMULTIPLEFOLDERSCONTENT`, which never calls this
/// handler, so removing this handler's `reply_rows` leaves the suite green. The
/// child folder is written by raw SQL because `seed_folder` writes root-level
/// folders, and the items by one statement, as the bound is about the reply.
///
/// The seed sits exactly at the store's cap, so the document alone cannot say
/// which bound refused: a `StoreError` from `inventory.rows` answers the same
/// Failure. The `inventory.rows` delta below is what proves the item read
/// succeeded and this handler's guard is the refusal, and the
/// `inventory.reply-rows` delta is this request's own rather than the sibling
/// test's, the two sharing one limit id in this process.
#[tokio::test]
async fn a_folder_content_reply_past_the_row_bound_is_refused() {
    // Serialised against the other bound tests; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let principal = "11111111-1111-4111-8111-111111111111";
    let parent = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    let child = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaa1";
    seed_folder(&pool, parent, "Parent", 8, 1, principal).await;
    sqlx::query(
        "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID)
         values ('Child', 8, 1, ?, ?, ?)",
    )
    .bind(child)
    .bind(principal)
    .bind(parent)
    .execute(pool.sqlite().expect("a SQLite pool"))
    .await
    .unwrap();
    sqlx::query(
        "with recursive numbered(n) as (
             select 1 union all select n + 1 from numbered where n < 100000
         )
         insert into inventoryitems (assetID, assetType, inventoryName, inventoryDescription,
             inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID,
             inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType,
             creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID,
             inventoryGroupPermissions, experienceID)
         select '2a4880b6-b7a3-690a-2049-bfbe38eafb9f', 1, 'bulk', '', 0, 0, 0,
             '2a4880b6-b7a3-690a-2049-bfbe38eafb9f', 0, 0, 0, 0, 1700000000,
             '00000000-0000-0000-0000-000000000000', 0, 0,
             printf('11111111-2222-4222-8222-%012d', n),
             ?, ?, 0, '00000000-0000-0000-0000-000000000000'
         from numbered",
    )
    .bind(parent)
    .bind(principal)
    .execute(pool.sqlite().expect("a SQLite pool"))
    .await
    .unwrap();
    let router = http.clone().into_router();
    let reply_before = limit_hits(ferroan_diag::INVENTORY_REPLY_ROWS);
    let rows_before = limit_hits(ferroan_diag::INVENTORY_ROWS);
    let response = router
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=GETFOLDERCONTENT&PRINCIPAL={principal}&FOLDER={parent}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_failure_document(),
        "the GETFOLDERCONTENT reply-row bound answers the Failure document"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_ROWS),
        rows_before,
        "the item read at the store cap succeeded, so inventory.rows did not report"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_REPLY_ROWS),
        reply_before + 1,
        "inventory.reply-rows reported this request once, and not the sibling test's"
    );
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// `http.query-bytes`: a request body past the cap is refused before the
/// handler reads a field of it. The pin's handler has no cap and answers
/// Failure for a body it cannot parse, so this bound is Ferroan's own and
/// `docs/LIMITS.md` lists it.
#[tokio::test]
async fn a_body_past_the_query_limit_is_refused() {
    // Serialised against the other bound tests; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let closer = http.closer();
    let body = "x".repeat(ferroan_http::MAX_QUERY_BYTES + 1);
    let before = limit_hits(ferroan_diag::HTTP_QUERY_BYTES);
    let response = http
        .into_router()
        .oneshot(Request::post("/xinventory").body(Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    assert_eq!(
        limit_hits(ferroan_diag::HTTP_QUERY_BYTES),
        before + 1,
        "http.query-bytes reported this request once, and the handler did not read the body"
    );
    closer.close().await;
    pool.close().await;
    dir.assert_removed();
}

/// `AllowllHTTPRequestIn`, which `ServiceAuth.Create` reads from `[Network]`
/// then the service section, the later overwriting (`ServiceAuth.cs` 44,
/// `Util.cs` 2154-2174): the shard header is served instead of refused. The
/// fixture's "shard refused" step covers the other answer, the default.
///
/// The served answer is evidence from the pin, not from this test: the record
/// `shard_allowed` is what the oracle's handler — built by the pin's own
/// `ServiceAuth.Create` from a config carrying the flag in `[Network]` —
/// answered for the request the record names, with the shard header, its status,
/// content type and bytes. That request answers before the store is read (a
/// principal that is not UUID text takes the empty result set at
/// `XInventoryInConnector.cs` 622-627), so its bytes are the pin's from any
/// state and this test's seed does not enter into them. It is posted under both
/// sections the pin reads, because the oracle records from `[Network]` and the
/// open walks the same two in the same order (`open.rs`, `config_bool_either`).
///
/// The seeded `GETROOTFOLDER` below is compared with the same request sent
/// without the header instead, because its document depends on the seed and the
/// fixture's replies were recorded against its own: what that pair pins is that
/// the flag changes nothing about the served document, which the record alone
/// cannot show for a request whose reply the seed decides.
#[tokio::test]
async fn a_script_header_is_served_when_the_section_allows_it() {
    let dir = ferroan_testkit::TempDir::new("ferroan-inventory-shard");
    let path = dir.path().join("XInventoryStore.db");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/XInventoryStore.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let mut cfg = config(&connection);
    cfg.set("InventoryService", "AllowllHTTPRequestIn", "true");
    let http = InventoryHttp::open(&cfg).await.unwrap();
    let pool = Pool::connect(Backend::Sqlite, &connection).await.unwrap();
    let principal = "11111111-1111-4111-8111-111111111111";
    let root = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
    seed_folder(&pool, root, "My Inventory", 8, 1, principal).await;
    let body = format!("METHOD=GETROOTFOLDER&PRINCIPAL={principal}");
    let plain = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    let shard = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/xinventory")
                .header("X-SecondLife-Shard", "fixture")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(plain.status(), 200);
    assert_eq!(
        shard.status(),
        200,
        "the allowed shard header is served, not refused with 403"
    );
    let plain_body = to_bytes(plain.into_body(), 1024).await.unwrap();
    let shard_body = to_bytes(shard.into_body(), 1024).await.unwrap();
    assert_eq!(
        shard_body, plain_body,
        "the served reply is the document the headerless request got"
    );
    assert_ne!(
        plain_body,
        pin_failure_document(),
        "the seeded root was served, not a Failure"
    );
    // The recorded flag-true answer, under both sections the pin reads.
    let recorded = fixture()["shard_allowed"].clone();
    let recorded_body = recorded["body"].as_str().expect("the recorded request");
    let recorded_reply = unhex(recorded["reply"].as_str().expect("the recorded reply"));
    let mut network_cfg = config(&connection);
    network_cfg.set("Network", "AllowllHTTPRequestIn", "true");
    let network_http = InventoryHttp::open(&network_cfg).await.unwrap();
    for (label, allowed) in [
        ("the flag under the service section", &http),
        ("the flag under [Network]", &network_http),
    ] {
        let (status, content_type, reply) = sharded_post(allowed, recorded_body).await;
        assert_eq!(
            status,
            recorded["status"].as_u64().expect("the recorded status"),
            "{label}: the pin answered the status the record names"
        );
        assert_eq!(
            content_type,
            recorded["contentType"]
                .as_str()
                .expect("the recorded content type"),
            "{label}: the pin answered the content type the record names"
        );
        assert_eq!(
            reply, recorded_reply,
            "{label}: the flag-true reply is the pin's recorded bytes"
        );
    }
    pool.close().await;
    http.closer().close().await;
    network_http.closer().close().await;
    dir.assert_removed();
}

/// `AuthType = TrustedGridAuthentication`, the value `ServiceAuth.Create` adds
/// to the compound (`ServiceAuth.cs` 49-63). The pin serves every request under
/// it, so `inventory/open.rs` accepts the value instead of refusing a
/// configuration the pin serves: the authenticator refuses only a
/// `GridTrustContext` whose tier is Blocked and answers OK otherwise
/// (`TrustedGridAuthentication.cs` 89-102), and the only publisher of a context
/// is `GridTrustContext.Enter` reached through `TrustedHypergridHooks.Classify`
/// (`GridTrustContext.cs` 97-100), which is called only from the two gatekeeper
/// XML-RPC handlers (`HypergridHandlers.cs` 117, 151) and from nowhere else, so
/// `GridTrustContext.Current` is null on `POST /xinventory`. The compound still
/// holds `DisallowLlHttpRequest` while `AllowllHTTPRequestIn` is false, so the
/// shard header is refused as ever.
///
/// The expected answers are the pin's, not this test's: `trusted_grid_auth`
/// records what the oracle's handler — built by the pin's own `ServiceAuth.Create`
/// from a config source carrying the value in one section at a time — answered
/// for each body the record names, under both sections the pin reads and this
/// open walks in the same order. The seeded case is Agent A's root, the row the
/// fixture's own seed step writes; this test writes it the same way and compares
/// the pin's document with Ferroan's read of it, so a Ferroan seed or reader that
/// differed goes red rather than matching itself. Two of the record's answers are
/// also the fixture's own steps for the same bodies, recorded under the default
/// `AuthType` of None — the seeded root's document and the shard refusal — which
/// is the pin answering the same twice, once per configuration.
#[tokio::test]
async fn a_trusted_grid_auth_type_is_served_as_the_pin_serves_it() {
    let dir = ferroan_testkit::TempDir::new("ferroan-inventory-trusted-grid");
    let path = dir.path().join("XInventoryStore.db");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/XInventoryStore.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let recorded = fixture();
    let record = &recorded["trusted_grid_auth"];
    assert_eq!(
        record["authType"].as_str().expect("the recorded value"),
        "TrustedGridAuthentication",
        "the record is the value this open accepts"
    );
    let pool = Pool::connect(Backend::Sqlite, &connection).await.unwrap();
    let principal = record["principal"]
        .as_str()
        .expect("the recorded principal");
    let root = record["root"].as_str().expect("the recorded root");
    // The row the record reads, written the way the fixture's seed step writes
    // it: the same six columns and the same values.
    seed_folder(&pool, root, "My Inventory", 8, 1, principal).await;
    let cases = record["cases"].as_array().expect("the recorded cases");
    assert_eq!(cases.len(), 6, "two sections, three requests each");

    // The record's seeded answers are the fixture's own steps for the same
    // bodies, which ran under the default `AuthType` of None.
    let steps = recorded["steps"].as_array().expect("steps");
    for (label, want_shard) in [
        ("the seeded root, headerless", false),
        ("the seeded root, with the shard header", true),
    ] {
        let case = cases
            .iter()
            .find(|case| case["label"].as_str() == Some(label))
            .unwrap_or_else(|| panic!("the record has no {label}"));
        let step = steps
            .iter()
            .find(|step| {
                step["kind"].as_str() == Some("post")
                    && step["body"] == case["body"]
                    && step["shard"].as_bool() == Some(want_shard)
            })
            .unwrap_or_else(|| panic!("the fixture has no step for the recorded {label} body"));
        assert_eq!(
            step["status"], case["status"],
            "{label}: the pin answered the status under the value and under None alike"
        );
        assert_eq!(
            step["contentType"], case["contentType"],
            "{label}: the pin answered the content type under both"
        );
        assert_eq!(
            step["reply"], case["reply"],
            "{label}: the pin answered the same bytes under the value as under None"
        );
    }

    let mut services = Vec::new();
    for section in ["InventoryService", "Network"] {
        let mut cfg = config(&connection);
        cfg.set(section, "AuthType", "TrustedGridAuthentication");
        services.push((section, InventoryHttp::open(&cfg).await.unwrap()));
    }
    for case in cases {
        let label = case["label"].as_str().expect("label");
        let section = case["section"].as_str().expect("the recorded section");
        let (_, http) = services
            .iter()
            .find(|(name, _)| *name == section)
            .unwrap_or_else(|| {
                panic!("{label}: no service was opened for the recorded section {section}")
            });
        let shard = case["shard"].as_bool().expect("shard");
        let body_text = case["body"].as_str().expect("body");
        let mut request = Request::post("/xinventory")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if shard {
            request = request.header("X-SecondLife-Shard", "fixture");
        }
        let response = http
            .clone()
            .into_router()
            .oneshot(request.body(Body::from(body_text.to_owned())).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.status().as_u16() as u64,
            case["status"].as_u64().expect("status"),
            "{label} under {section}: the pin answered the status the record names"
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            case["contentType"].as_str().expect("contentType"),
            "{label} under {section}: the pin answered the content type the record names"
        );
        let reply = to_bytes(response.into_body(), ferroan_http::MAX_QUERY_BYTES)
            .await
            .unwrap();
        assert_eq!(
            reply,
            unhex(case["reply"].as_str().expect("reply")),
            "{label} under {section}: the reply is the pin's recorded bytes"
        );
        if label == "the seeded root, headerless" {
            let text = String::from_utf8_lossy(&reply);
            assert_ne!(
                reply,
                pin_failure_document(),
                "{label} under {section}: the served root is a document, not the Failure"
            );
            assert!(
                text.contains(root) && text.contains("My Inventory"),
                "{label} under {section}: the document is the seeded root, got {text}"
            );
        }
    }
    pool.close().await;
    for (_, http) in &services {
        http.closer().close().await;
    }
    dir.assert_removed();
}

/// `AllowDelete = false`, the value the pin reads from `[InventoryService]`
/// with Nini's strict `GetBoolean` (`XInventoryService.cs` 45, read at 77). The
/// record `no_delete` is what the oracle's second service — built by the pin's
/// own `XInventoryService` from a config carrying `false`, over the same
/// database, reusing the pin's one static SQLite connection — answered for each
/// body, with Agent G's rows after each. This test runs the fixture's own seed
/// steps, which leave Agent G's tree as seeded because the write steps write no
/// other agent's rows into G, and then the record's cases in order, comparing
/// each reply and each filtered table. The purge and delete paths refuse at
/// once; the moves and the adds carry no gate and proceed; `DeleteItems` with
/// deletes off removes the link types alone and leaves a normal item.
#[tokio::test]
async fn deletes_off_is_served_as_the_pin_serves_it() {
    let dir = ferroan_testkit::TempDir::new("ferroan-inventory-no-delete");
    let path = dir.path().join("XInventoryStore.db");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/XInventoryStore.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let mut cfg = config(&connection);
    cfg.set("InventoryService", "AllowDelete", "false");
    let http = InventoryHttp::open(&cfg).await.unwrap();
    let pool = Pool::connect(Backend::Sqlite, &connection).await.unwrap();
    let recorded = fixture();
    let known = known_uuids(&recorded);
    // The fixture's own seed steps, which leave Agent G's tree as seeded.
    for step in recorded["steps"].as_array().expect("steps") {
        if step["kind"].as_str().expect("kind") == "sql" {
            sqlx::query(step["sql"].as_str().expect("sql"))
                .execute(pool.sqlite().expect("a SQLite pool"))
                .await
                .expect("the recorded statement");
        }
    }
    let record = &recorded["no_delete"];
    assert_eq!(
        record["allowDelete"].as_str().expect("the recorded value"),
        "false",
        "the record is the value this open serves"
    );
    let agent = record["agent"].as_str().expect("the recorded agent");
    let router = http.clone().into_router();
    let cases = record["cases"].as_array().expect("the recorded cases");
    // The twelve delete-side behaviours the record exists to pin: a truncated
    // or empty record must fail here, not replay nothing and pass.
    assert_eq!(cases.len(), 12, "the no-delete record has its twelve cases");
    for case in cases {
        let label = case["label"].as_str().expect("label");
        let body = case["body"].as_str().expect("body");
        let response = router
            .clone()
            .oneshot(
                Request::post("/xinventory")
                    .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                    .body(Body::from(body.to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            response.status().as_u16() as u64,
            case["status"].as_u64().expect("status"),
            "{label}"
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            case["contentType"].as_str().expect("contentType"),
            "{label}"
        );
        let reply = to_bytes(response.into_body(), ferroan_http::MAX_QUERY_BYTES)
            .await
            .unwrap();
        assert_eq!(
            reply,
            unhex(case["reply"].as_str().expect("reply")),
            "{label}"
        );
        assert_eq!(
            case["tableAgent"]
                .as_str()
                .expect("the recorded tableAgent"),
            agent,
            "{label}: the record's table is the agent's"
        );
        assert_eq!(
            normalize(&snapshot_for(&pool, agent).await, &known),
            case["table"],
            "{label}"
        );
    }
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// `AllowDelete`, read the way `config_allow_delete` reads it: case-insensitive
/// `true` and `false` and nothing else, a missing key the default of true, and
/// any other value — `"1"`, `"yes"`, the empty string, a space about `true` —
/// an `ArgumentException` at the pin that stops the service from constructing,
/// and here a refusal of the open. The accepted values get past this read and
/// fail on the missing database file; the refused ones fail here, with the
/// message this asserts. Every fallible config read runs before the pool opens,
/// so a refusal touches no database file.
#[tokio::test]
async fn an_allow_delete_value_the_pin_refuses_stops_the_open() {
    for (value, accepted) in [
        ("false", true),
        ("FALSE", true),
        ("True", true),
        ("true", true),
        ("1", false),
        ("yes", false),
        ("", false),
        (" true ", false),
    ] {
        let mut cfg = config("Data Source=/nonexistent/inventory.db;Version=3;");
        cfg.set("InventoryService", "AllowDelete", value);
        let result = InventoryHttp::open(&cfg).await;
        let error = match result {
            Ok(_) => panic!("{value}: the open was accepted; it was expected to fail"),
            Err(error) => error,
        };
        if accepted {
            assert!(
                !error.to_string().contains("AllowDelete"),
                "{value}: the open got past AllowDelete and failed on the file: {error}"
            );
        } else {
            assert!(
                error.to_string().contains("AllowDelete is not a boolean"),
                "{value}: {error}"
            );
        }
    }
}

/// `inventory.parent-walk`: the bound on `ParentIsTrashOrLost`'s walk. The pin's
/// walk loops forever on a parent cycle; this one refuses past
/// [`ferroan_services::inventory::MAX_PARENT_WALK`] parent reads, answers the
/// walk's root answer (false), and reports the limit. A cycle of two folders
/// neither trash nor lost nor root never reaches a root or a missing parent, so
/// both `DELETEFOLDERS` and `PURGEFOLDER` cross the bound: the delete skips the
/// refused id and still answers true, the purge answers false, and each reports
/// the limit once. The rows survive both.
#[tokio::test]
async fn a_parent_walk_past_the_bound_is_refused() {
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let agent = "11111111-1111-4111-8111-111111111111";
    let a = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaa001";
    let b = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaa002";
    for (id, name, parent) in [(a, "Cycle A", b), (b, "Cycle B", a)] {
        sqlx::query(
            "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) values (?, -1, 1, ?, ?, ?)",
        )
        .bind(name)
        .bind(id)
        .bind(agent)
        .bind(parent)
        .execute(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    }
    let router = http.clone().into_router();
    let before = limit_hits(ferroan_diag::INVENTORY_PARENT_WALK);
    let response = router
        .clone()
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=DELETEFOLDERS&PRINCIPAL={agent}&FOLDERS%5B%5D={a}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_success_document(),
        "the refused id is skipped and the delete still answers true"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_PARENT_WALK),
        before + 1,
        "inventory.parent-walk reported the cycle once"
    );
    let before = limit_hits(ferroan_diag::INVENTORY_PARENT_WALK);
    let response = router
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=PURGEFOLDER&PRINCIPAL={agent}&ID={a}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_failure_document(),
        "the refused purge answers false"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_PARENT_WALK),
        before + 1,
        "inventory.parent-walk reported the cycle again"
    );
    let found = sqlx::query("select count(*) as n from inventoryfolders where agentID = ?")
        .bind(agent)
        .fetch_one(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    let count: i64 = found.get("n");
    assert_eq!(count, 2, "the cycle survived both refusals");
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// `inventory.purge-depth` on the walk's blind side: a cycle whose member is
/// Trash passes the walk — the Trash leg of the test at 942 reads the parent
/// correctly — so the default `DELETEFOLDERS` admits it and the purge
/// recursion would run forever on it, as the pin's does and overflows its
/// stack (TB286). The depth bound refuses the branch past [`ferroan_services::inventory::MAX_PURGE_DEPTH`]
/// nested levels; each caller discards the refusal and deletes the folder's
/// row, as the pin discards the recursion's answer, so the cycle's rows go
/// and the method still answers true. The walk never reports: it admitted
/// every level it ran at.
#[tokio::test]
async fn a_trash_headed_cycle_is_bounded_by_the_purge_depth() {
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let agent = "11111111-1111-4111-8111-111111111111";
    let a = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaa001";
    let b = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaa002";
    for (id, kind, name, parent) in [(a, 14, "Cycle Trash", b), (b, -1, "Cycle Plain", a)] {
        sqlx::query(
            "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) values (?, ?, 1, ?, ?, ?)",
        )
        .bind(name)
        .bind(kind)
        .bind(id)
        .bind(agent)
        .bind(parent)
        .execute(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    }
    let router = http.clone().into_router();
    let before_depth = limit_hits(ferroan_diag::INVENTORY_PURGE_DEPTH);
    let before_walk = limit_hits(ferroan_diag::INVENTORY_PARENT_WALK);
    let response = router
        .clone()
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=DELETEFOLDERS&PRINCIPAL={agent}&FOLDERS%5B%5D={a}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_success_document(),
        "the bounded purge discards its refusal and the delete still answers true"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_PURGE_DEPTH),
        before_depth + 1,
        "inventory.purge-depth reported the recursion once"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_PARENT_WALK),
        before_walk,
        "the walk admitted the Trash-headed cycle and never reported"
    );
    let found = sqlx::query("select count(*) as n from inventoryfolders where agentID = ?")
        .bind(agent)
        .fetch_one(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    let count: i64 = found.get("n");
    assert_eq!(count, 0, "the unwind removed the cycle's rows");
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// `inventory.purge-depth` on the path the walk never sees: `ONLYIFTRASH=false`
/// is the negation the connector accepts, and it sends no id through
/// `ParentIsTrashOrLost`, so a plain cycle — the one `inventory.parent-walk`
/// catches on the default path — recurses here with no gate at all, as the
/// pin's does and overflows its stack (TB286). The depth bound refuses the
/// branch past [`ferroan_services::inventory::MAX_PURGE_DEPTH`] nested levels and the rows go as in the
/// test above; the walk reports nothing because it never runs.
#[tokio::test]
async fn a_cycle_deleted_with_only_if_trash_false_is_bounded_by_the_purge_depth() {
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let agent = "11111111-1111-4111-8111-111111111111";
    let a = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaa001";
    let b = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaa002";
    for (id, name, parent) in [(a, "Cycle A", b), (b, "Cycle B", a)] {
        sqlx::query(
            "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) values (?, -1, 1, ?, ?, ?)",
        )
        .bind(name)
        .bind(id)
        .bind(agent)
        .bind(parent)
        .execute(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    }
    let router = http.clone().into_router();
    let before_depth = limit_hits(ferroan_diag::INVENTORY_PURGE_DEPTH);
    let before_walk = limit_hits(ferroan_diag::INVENTORY_PARENT_WALK);
    let response = router
        .clone()
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=DELETEFOLDERS&PRINCIPAL={agent}&FOLDERS%5B%5D={a}&ONLYIFTRASH=false"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_success_document(),
        "the bounded purge discards its refusal and the delete still answers true"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_PURGE_DEPTH),
        before_depth + 1,
        "inventory.purge-depth reported the recursion once"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_PARENT_WALK),
        before_walk,
        "the walk never ran, so it never reported"
    );
    let found = sqlx::query("select count(*) as n from inventoryfolders where agentID = ?")
        .bind(agent)
        .fetch_one(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    let count: i64 = found.get("n");
    assert_eq!(count, 0, "the unwind removed the cycle's rows");
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// The duplicate-system-folder warning's text, captured. The fixture's duplicate
/// step records the pin's answer and rows for it and the run log carries the
/// pin's warning line, but a fixture cannot carry a log line — and without a
/// test of its own, a port that dropped the warning, warned on the Outfit pair
/// or named the wrong enum would still pass every test. This drives
/// `CREATEUSERINVENTORY` through the real POST path for an agent whose root
/// carries two Object folders and two Outfit folders, and compares the captured
/// warning against the pin's line as `docs/found/Q28e.md` quotes it: the count,
/// the type rendered by name, the `id vN` pairs joined in the snapshot's order
/// and the Outfit pair skipped. The capture is this test thread's default
/// subscriber — `#[tokio::test]`'s current-thread runtime keeps the handler's
/// `warn!` calls on it — and the store is `ferroan-scripting`'s
/// `ossl_gate_oracle` warning-capture pattern.
#[tokio::test]
async fn the_duplicate_system_folder_warning_matches_the_pins_line() {
    // Held as the replay is: the ensures grow the tree, and a bound crossed
    // here would otherwise land between another test's before and re-read.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let agent = "11111111-1111-4111-8111-111111111111";
    let root = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbb0001";
    let obj_a = "cccccccc-cccc-4ccc-8ccc-cccccccc0001";
    let obj_b = "cccccccc-cccc-4ccc-8ccc-cccccccc0002";
    let out_a = "dddddddd-dddd-4ddd-8ddd-dddddddd0001";
    let out_b = "dddddddd-dddd-4ddd-8ddd-dddddddd0002";
    let zero = "00000000-0000-0000-0000-000000000000";
    // The fixture's own lesson at a smaller scale: an id that is not
    // 8-4-4-4-12 decodes through the store's TryParse-shaped uuid read to the
    // nil identifier — the first run of this test rendered zeros where the pin
    // renders ids, from a 37-character constant — so every seeded id is
    // checked for shape before a row is written.
    for id in [agent, root, obj_a, obj_b, out_a, out_b] {
        let chars: Vec<char> = id.chars().collect();
        assert_eq!(chars.len(), 36, "a seeded id is 36 characters");
        for (index, ch) in chars.iter().enumerate() {
            match index {
                8 | 13 | 18 | 23 => assert_eq!(*ch, '-', "a seeded id dashes at 8, 13, 18 and 23"),
                _ => assert!(ch.is_ascii_hexdigit(), "a seeded id is lowercase hex"),
            }
        }
    }
    for (id, kind, name, version, parent) in [
        (root, 8, "My Inventory", 1, zero),
        (obj_a, 6, "Objects A", 7, root),
        (obj_b, 6, "Objects B", 3, root),
        (out_a, 47, "Outfit A", 1, root),
        (out_b, 47, "Outfit B", 1, root),
    ] {
        sqlx::query(
            "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) values (?, ?, ?, ?, ?, ?)",
        )
        .bind(name)
        .bind(kind)
        .bind(version)
        .bind(id)
        .bind(agent)
        .bind(parent)
        .execute(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    }
    let store = WarnStore(Arc::new(Mutex::new(Vec::new())));
    let _default = tracing::subscriber::set_default(store.clone());
    let router = http.clone().into_router();
    let response = router
        .clone()
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=CREATEUSERINVENTORY&PRINCIPAL={agent}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        step_reply(
            &fixture(),
            "create inventory of I with a duplicate object folder"
        ),
        "the root is there, so the call answers false — the pin's recorded compact False for this handler, which is not the indented Failure document the switch's default gives"
    );
    drop(_default);
    // Cloned out so the guard does not outlive this line: the row count below
    // awaits, and clippy's await_holding_lock is right to refuse it.
    let logged: Vec<String> = store.0.lock().expect("warn store").clone();
    let mine: Vec<&String> = logged
        .iter()
        .filter(|message| message.starts_with("[XINVENTORY]: agent"))
        .collect();
    assert_eq!(
        mine.len(),
        1,
        "exactly one warning, for the duplicated Object pair alone: {logged:?}"
    );
    assert_eq!(
        mine[0],
        &format!(
            "[XINVENTORY]: agent {agent} has 2 folders of type Object directly under the inventory root ({obj_a} v7, {obj_b} v3); exactly one is expected. This is a data fault, not a fault of this login, and wants the folders merged by hand. Folders of the same type inside My Suitcase are expected and are not counted here."
        ),
        "the warning is the pin's line, word for word"
    );
    assert!(
        !logged.iter().any(|message| message.contains("Outfit")),
        "the Outfit pair is skipped, as the pin's grouping skip is"
    );
    let found =
        sqlx::query("select count(*) as n from inventoryfolders where agentID = ? and type = 6")
            .bind(agent)
            .fetch_one(pool.sqlite().expect("a SQLite pool"))
            .await
            .unwrap();
    let count: i64 = found.get("n");
    assert_eq!(count, 2, "the duplicated type got no new folder");
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// The pin runs the whole of `CreateUserInventoryLocked` under one of its 64
/// AIS-COF-1 lock stripes (`XInventoryService.cs` 121–128), so two overlapping
/// calls for one principal serialize: whichever gets there first creates the
/// root and the nineteen system folders and answers true, and the one behind it
/// finds the root, creates nothing and answers false. The recording carries
/// both answers for one principal — "create inventory of E" is the pin's True
/// for the first call, "create inventory of E again" its compact False over the
/// existing root — and this test posts that recorded body twice, concurrently,
/// at the port and demands the same two replies and the same single tree: one
/// root, its nineteen system folders and the Friends and All chain under
/// Calling Cards, the twenty-two folders the pin's rows leave. A port without
/// the stripe lets both calls read no root and both create one — two roots, a
/// doubled tree and two Trues, which is what this refuses.
#[tokio::test]
async fn two_concurrent_create_user_inventory_calls_for_one_principal_serialize() {
    // Held as the replay is: see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    // The recorded body is posted as it stands, so the test cannot drift from
    // the recording; the committed store is schema-only, so the principal is
    // as fresh here as it was for the pin.
    let fixture_value = fixture();
    let steps = fixture_value["steps"]
        .as_array()
        .expect("the fixture's steps");
    let recorded = steps
        .iter()
        .find(|step| step["label"].as_str() == Some("create inventory of E"))
        .expect("the fixture has the step")["body"]
        .as_str()
        .expect("the recorded body");
    let principal = recorded
        .split('&')
        .find_map(|pair| pair.strip_prefix("PRINCIPAL="))
        .expect("the recorded body carries a principal");
    let router = http.clone().into_router();
    let post = || {
        Request::post("/xinventory")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(recorded.to_owned()))
            .unwrap()
    };
    // Both calls in flight at once: the join drives them on one runtime, and
    // every store await is a point where the other can run — the window the
    // pin's stripe closes and a missing one opens.
    let (first, second) = tokio::join!(
        router.clone().oneshot(post()),
        router.clone().oneshot(post())
    );
    let mut replies = Vec::new();
    for response in [first.unwrap(), second.unwrap()] {
        assert_eq!(response.status(), 200);
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            "application/xml",
            "both calls answer the connector's xml"
        );
        replies.push(
            to_bytes(response.into_body(), ferroan_http::MAX_QUERY_BYTES)
                .await
                .unwrap(),
        );
    }
    // Which call won the stripe is not observable, so the two replies are
    // compared as a multiset against the pin's recorded True and False.
    replies.sort();
    let mut wanted = vec![
        step_reply(&fixture(), "create inventory of E"),
        step_reply(&fixture(), "create inventory of E again"),
    ];
    wanted.sort();
    assert_eq!(
        replies, wanted,
        "the serialized pair answers the pin's recorded True and False for one principal — a port without the stripe answers True twice"
    );
    let roots: i64 =
        sqlx::query("select count(*) as n from inventoryfolders where agentID = ? and type = 8")
            .bind(principal)
            .fetch_one(pool.sqlite().expect("a SQLite pool"))
            .await
            .unwrap()
            .get("n");
    assert_eq!(
        roots, 1,
        "one root: the second call found the first's, as the stripe leaves it"
    );
    let root_id: String =
        sqlx::query("select folderID as id from inventoryfolders where agentID = ? and type = 8")
            .bind(principal)
            .fetch_one(pool.sqlite().expect("a SQLite pool"))
            .await
            .unwrap()
            .get("id");
    let children: i64 =
        sqlx::query("select count(*) as n from inventoryfolders where parentFolderID = ?")
            .bind(&root_id)
            .fetch_one(pool.sqlite().expect("a SQLite pool"))
            .await
            .unwrap()
            .get("n");
    assert_eq!(
        children, 19,
        "the root carries the nineteen system folders and nothing a second call doubled"
    );
    let total: i64 = sqlx::query("select count(*) as n from inventoryfolders where agentID = ?")
        .bind(principal)
        .fetch_one(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap()
        .get("n");
    assert_eq!(
        total, 22,
        "the tree is the pin's twenty-two folders: the root, the nineteen system folders and the Friends and All chain under Calling Cards"
    );
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// `inventory.parent-walk` on the other side of the comparison: a chain whose
/// walk reads exactly `MAX_PARENT_WALK` parents and then a missing one is served
/// without reporting, where a check that refused at the bound rather than past
/// it would report here and turn this red on the delta. The chain is
/// `F0 -> P1 -> ... -> P1023 -> P1024`, and `P1024` is not there, so the walk
/// reads `P1` through `P1023` and then `P1024`, whose read is the 1024th and
/// answers false on the missing parent. `DELETEFOLDERS` skips `F0` and answers
/// true, and the limit did not report.
#[tokio::test]
async fn a_parent_walk_at_the_bound_is_walked() {
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (http, pool, dir) = open().await;
    let agent = "11111111-1111-4111-8111-111111111111";
    let max = ferroan_services::inventory::MAX_PARENT_WALK;
    let f0 = "f0f0f0f0-0000-4000-8000-000000000000";
    // F0's parent is P1; P1..P(MAX-1) each point at the next, so the last points
    // at P(MAX), which is never seeded and answers the walk false. The walk
    // reads P1 through P(MAX-1) and then P(MAX), whose read is the MAX-th.
    sqlx::query(
        "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) values ('F0', -1, 1, ?, ?, ?)",
    )
    .bind(f0)
    .bind(agent)
    .bind("f0f0f0f0-0000-4000-8000-000000000001")
    .execute(pool.sqlite().expect("a SQLite pool"))
    .await
    .unwrap();
    sqlx::query(&format!(
        "with recursive numbered(n) as (
             select 1 union all select n + 1 from numbered where n < {}
         )
         insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID)
         select 'P' || n, -1, 1, printf('f0f0f0f0-0000-4000-8000-%012d', n), ?,
             printf('f0f0f0f0-0000-4000-8000-%012d', n + 1)
         from numbered",
        max - 1
    ))
    .bind(agent)
    .execute(pool.sqlite().expect("a SQLite pool"))
    .await
    .unwrap();
    let router = http.clone().into_router();
    let before = limit_hits(ferroan_diag::INVENTORY_PARENT_WALK);
    let response = router
        .oneshot(
            Request::post("/xinventory")
                .body(Body::from(format!(
                    "METHOD=DELETEFOLDERS&PRINCIPAL={agent}&FOLDERS%5B%5D={f0}"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert_eq!(
        body,
        pin_success_document(),
        "the walked chain's root folder is skipped and the delete answers true"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_PARENT_WALK),
        before,
        "a walk of exactly MAX_PARENT_WALK reads does not report"
    );
    let found = sqlx::query("select count(*) as n from inventoryfolders where agentID = ?")
        .bind(agent)
        .fetch_one(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    let count: i64 = found.get("n");
    assert_eq!(
        count, max as i64,
        "F0 and the MAX-1 chain folders survived the walk"
    );
    pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

/// The open refusals, each a configuration that is not the inventory service
/// the pin serves. They are refused before the pool opens, so no database file
/// is touched; a refusal that did not fire would reach `Pool::open` on the
/// missing file and answer a different error, which the message assertion
/// catches. The asset route's refusals are tested the same way in
/// http_routes.rs, and the estate and mute-list tests configure their storage
/// the same way.
#[tokio::test]
async fn open_refuses_a_configuration_that_is_not_the_inventory_service() {
    // A connection to a file that is not there, so an open that should have
    // been refused instead fails on the file and its message assertion is red.
    let mut cfg = config("Data Source=/nonexistent/inventory.db;Version=3;");
    cfg.set(
        "InventoryService",
        "LocalServiceModule",
        "OpenSim.Services.FriendsService.dll:FriendsService",
    );
    let Err(error) = InventoryHttp::open(&cfg).await else {
        panic!("a module that is not XInventoryService was accepted");
    };
    assert!(error.to_string().contains("XInventoryService"), "{error}");

    cfg.set(
        "InventoryService",
        "LocalServiceModule",
        "OpenSim.Services.InventoryService.dll:XInventoryService",
    );
    cfg.set("Network", "https_main", "true");
    let Err(error) = InventoryHttp::open(&cfg).await else {
        panic!("https_main was accepted");
    };
    assert!(error.to_string().contains("https_main"), "{error}");
    cfg.set("Network", "https_main", "false");

    cfg.set("InventoryService", "AuthType", "BasicHttpAuthentication");
    let Err(error) = InventoryHttp::open(&cfg).await else {
        panic!("basic auth was accepted");
    };
    assert!(error.to_string().contains("AuthType"), "{error}");
    cfg.set("InventoryService", "AuthType", "None");

    // The same value under `[Network]`, which `ServiceAuth.Create` reads first
    // and `auth_type` walks in the same order: the leg the case above cannot
    // reach, and the one a walk that skipped `[Network]` would accept. It is a
    // second config, because the one above now carries `AuthType = None` in the
    // service section and the later section overwrites (`Util.cs` 2154-2174),
    // so with that key present the `[Network]` value is not what resolves.
    let mut network_cfg = config("Data Source=/nonexistent/inventory.db;Version=3;");
    network_cfg.set("Network", "AuthType", "BasicHttpAuthentication");
    let Err(error) = InventoryHttp::open(&network_cfg).await else {
        panic!("basic auth under [Network] was accepted");
    };
    assert!(error.to_string().contains("AuthType"), "{error}");

    cfg.set(
        "InventoryService",
        "StorageProvider",
        "OpenSim.Data.MySQL.dll",
    );
    let Err(error) = InventoryHttp::open(&cfg).await else {
        panic!("a MySQL provider was accepted");
    };
    assert!(error.to_string().contains("SQLite"), "{error}");
    cfg.set(
        "InventoryService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );

    cfg.set("InventoryService", "ConnectionString", "");
    let Err(error) = InventoryHttp::open(&cfg).await else {
        panic!("a missing connection string was accepted");
    };
    assert!(error.to_string().contains("ConnectionString"), "{error}");
}

/// The `[DatabaseService]` fallthrough: the inventory section wins and an empty
/// value falls through, as the pin's service reads its provider and connection
/// string. The provider and connection are set only under `[DatabaseService]`,
/// so a successful open is the proof the fallthrough ran; without it the open
/// refuses with "No StorageProvider configured".
#[tokio::test]
async fn open_falls_through_to_the_database_service_section() {
    let dir = ferroan_testkit::TempDir::new("ferroan-inventory-db-fallthrough");
    let path = dir.path().join("XInventoryStore.db");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/XInventoryStore.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let mut cfg = Config::default();
    cfg.set(
        "InventoryService",
        "LocalServiceModule",
        "OpenSim.Services.InventoryService.dll:XInventoryService",
    );
    cfg.set(
        "DatabaseService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );
    cfg.set("DatabaseService", "ConnectionString", &connection);
    let http = InventoryHttp::open(&cfg).await.unwrap();
    http.closer().close().await;
    dir.assert_removed();
}

/// One folder row, as the fixture's seeds write it.
async fn seed_folder(pool: &Pool, id: &str, name: &str, kind: i32, version: i32, agent: &str) {
    sqlx::query(
        "insert into inventoryfolders (folderName, type, version, folderID, agentID, parentFolderID) values (?, ?, ?, ?, ?, '00000000-0000-0000-0000-000000000000')",
    )
    .bind(name)
    .bind(kind)
    .bind(version)
    .bind(id)
    .bind(agent)
    .execute(pool.sqlite().expect("a SQLite pool"))
    .await
    .unwrap();
}

/// One POST to `/xinventory` carrying the shard header, as the record's request
/// is sent: the status, the content type and the bytes.
async fn sharded_post(http: &InventoryHttp, body: &str) -> (u64, String, Vec<u8>) {
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/xinventory")
                .header("X-SecondLife-Shard", "fixture")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status().as_u16() as u64;
    let content_type = response.headers()[header::CONTENT_TYPE]
        .to_str()
        .expect("the content type header")
        .to_owned();
    let reply = to_bytes(response.into_body(), ferroan_http::MAX_QUERY_BYTES)
        .await
        .unwrap()
        .to_vec();
    (status, content_type, reply)
}

/// The diag counters are process-global and libtest runs `#[tokio::test]`
/// bodies in parallel, and two of the tests below cross `inventory.reply-rows`
/// in this one process, so every test that reads a counter holds this mutex for
/// its whole body: a refusal from one landing between another's `before`
/// snapshot and its re-read would pass the delta even when that test's own
/// request never reported. The replay holds it too, though it reads no counter,
/// because it is the one test whose request set grows with the oracle.
///
/// No test outside the guard moves an `inventory.` or `http.` counter, and the
/// reason is not that the replay answers no Failure document: 28 of its 85 posts
/// do, for a required field that is missing or not parseable, and a Failure from
/// a field is not a bound refusal and reports nothing. It is that no step
/// crosses a bound — its largest `COUNT` is 4 and its largest `ITEMS` list 2
/// against `inventory.multi-ids`' 4,096, its largest `FOLDERS` list 3. The
/// shard test posts one id, the trusted-grid test replays its record's six
/// `GETROOTFOLDER` bodies and none of them carries an id list, and the open
/// tests post nothing, so none of the three crosses either.
/// `a_multi_id_read_at_the_bound_is_served` posts exactly at the bound and
/// reports nothing, which is what its served-document assertion pins; were it to
/// start reporting, it would be the test to hold this mutex.
static BOUNDS_SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// How many refusals a limit id has reported through ferroan-diag, the readout
/// `docs/LIMITS.md` promises for every bound.
///
/// Presence is not attribution. The counter is process-wide, so asking whether
/// an id appears cannot tell one test's refusal from a sibling's in the same
/// process, and cannot see a bound that refuses without calling
/// `ferroan_diag::refuse` at all. Each bound test snapshots this around the one
/// request it pins, under `BOUNDS_SERIAL`, and asserts the delta — so a refusal
/// the request did not produce, and a refusal that reported nothing, are both
/// red.
fn limit_hits(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

// ── Warning capture ───────────────────────────────────────────────────────────
//
// The same store `ferroan-scripting`'s `ossl_gate_oracle` uses to compare its
// ported warnings against the pin's log lines: a subscriber that keeps the
// WARN-level message field of every event it sees.

#[derive(Clone)]
struct WarnStore(Arc<Mutex<Vec<String>>>);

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

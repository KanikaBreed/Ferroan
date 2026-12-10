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

use std::path::PathBuf;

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

/// The pin's own Failure document, read out of a recorded step and not taken
/// from `FAILURE_XML`, the constant the handler under test also reads. An
/// expectation the implementation supplies cannot fail when the implementation
/// moves, and these are the bytes a bound's refusal is judged by; the fixture
/// records what the compiled pin answers, and the replay compares the constant
/// with it across all 28 of its Failure steps. The step is `METHOD=nope`, which
/// the pin's switch does not reach (`XInventoryInConnector.cs` 173) and which
/// therefore answers `FailureResult` at 180.
fn pin_failure_document() -> Vec<u8> {
    let recorded = fixture();
    let steps = recorded["steps"].as_array().expect("the fixture's steps");
    let step = steps
        .iter()
        .find(|step| step["label"].as_str() == Some("unknown method"))
        .expect("the fixture's \"unknown method\" step");
    unhex(step["reply"].as_str().expect("the recorded reply"))
}

/// Every recorded step, in order: the clears and seeds, then each POST with its
/// reply, then the snapshot a step recorded. The last comparison is the rows the
/// whole run leaves behind, which is also the proof that no read wrote.
async fn replay(http: &InventoryHttp, pool: &Pool, fixture: &Value) {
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
            assert_eq!(snapshot(pool).await, *table, "{label}");
        }
    }
    assert_eq!(
        snapshot(pool).await,
        fixture["rows"],
        "the rows the run leaves behind"
    );
}

const FOLDER_SELECT: &str = "select cast(folderName as text) as folderName, cast(type as text) as type, cast(version as text) as version, cast(folderID as text) as folderID, cast(agentID as text) as agentID, cast(parentFolderID as text) as parentFolderID from inventoryfolders order by folderID";

const ITEM_SELECT: &str = "select cast(assetID as text) as assetID, cast(assetType as text) as assetType, cast(inventoryName as text) as inventoryName, cast(inventoryDescription as text) as inventoryDescription, cast(inventoryNextPermissions as text) as inventoryNextPermissions, cast(inventoryCurrentPermissions as text) as inventoryCurrentPermissions, cast(invType as text) as invType, cast(creatorID as text) as creatorID, cast(inventoryBasePermissions as text) as inventoryBasePermissions, cast(inventoryEveryOnePermissions as text) as inventoryEveryOnePermissions, cast(salePrice as text) as salePrice, cast(saleType as text) as saleType, cast(creationDate as text) as creationDate, cast(groupID as text) as groupID, cast(groupOwned as text) as groupOwned, cast(flags as text) as flags, cast(inventoryID as text) as inventoryID, cast(parentFolderID as text) as parentFolderID, cast(avatarID as text) as avatarID, cast(inventoryGroupPermissions as text) as inventoryGroupPermissions, cast(experienceID as text) as experienceID from inventoryitems order by inventoryID";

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
/// with an `ORDER BY`, a NULL cell as the empty string. The order is the
/// statement's, not the engine's, so the snapshot is the rows.
async fn snapshot(pool: &Pool) -> Value {
    json!({
        "folders": rows(pool, FOLDER_SELECT, FOLDER_COLUMNS).await,
        "items": rows(pool, ITEM_SELECT, ITEM_COLUMNS).await,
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

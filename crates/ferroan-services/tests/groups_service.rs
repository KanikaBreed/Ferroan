// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Replay the Pin10 `POST /groups` observations from `fixtures/groups`
//! (written by `cargo xtask groups service-generate` from the pinned
//! `GroupsServiceRobustConnector` over SQLite).
//!
//! Both sides seed the same two databases through their own production write
//! path: this file writes `fixtures/groups/seed.json` through `GroupsStore` and
//! `GridUserStore`, and the oracle writes the same rows through `IGroupsData`
//! and `IGridUserData`. Q33a's cross-read is what makes those two agree, so
//! the comparison below is between the connector's replies and not between two
//! hand-fed numbers.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_services::griduser::{GridUser, GridUserStore};
use ferroan_services::groups::{
    BanData, GroupData, GroupsHttp, GroupsStore, MembershipData, NoticeData, PrincipalData,
    RoleData, RoleMembershipData,
};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

const FIXTURE: &str = include_str!("../../../fixtures/groups/service.json");
const SEED: &str = include_str!("../../../fixtures/groups/seed.json");

fn temp_dir(name: &str) -> ferroan_testkit::TempDir {
    ferroan_testkit::TempDir::new(name)
}

fn connection(path: &Path) -> String {
    format!("Data Source={};Version=3;", path.display())
}

fn config(groups_db: &Path, user_db: &Path) -> Config {
    let mut config = Config::default();
    config.set("Groups", "StorageProvider", "OpenSim.Data.SQLite.dll");
    config.set("Groups", "ConnectionString", &connection(groups_db));
    config.set("Groups", "Realm", "os_groups");
    config.set(
        "GridUserService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );
    config.set("GridUserService", "ConnectionString", &connection(user_db));
    config.set("GridUserService", "Realm", "GridUser");
    config
}

fn uuid(text: &Value) -> Uuid {
    Uuid::parse_str(text.as_str().expect("a uuid string")).expect("a uuid")
}

fn dict(node: &Value) -> BTreeMap<String, String> {
    let mut data = BTreeMap::new();
    if let Some(fields) = node.as_object() {
        for (key, value) in fields {
            data.insert(
                key.clone(),
                value.as_str().expect("a string value").to_string(),
            );
        }
    }
    data
}

fn rows<'a>(seed: &'a Value, name: &str) -> Vec<&'a Value> {
    seed[name]
        .as_array()
        .unwrap_or_else(|| panic!("seed.json has no {name} array"))
        .iter()
        .collect()
}

/// Write the seed through the two stores, exactly as the oracle writes it
/// through the two plugins.
async fn seed(groups_db: &Path, user_db: &Path) {
    let seed: Value = serde_json::from_str(SEED).expect("seed.json");

    let pool = Pool::open(
        Backend::Sqlite,
        &connection(groups_db),
        &["os_groups_Store"],
    )
    .await
    .expect("groups pool");
    let store = GroupsStore::open(pool).expect("groups store");
    for row in rows(&seed, "groups") {
        store
            .store_group(&GroupData {
                group_id: uuid(&row["group_id"]),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_group");
    }
    for row in rows(&seed, "roles") {
        store
            .store_role(&RoleData {
                group_id: uuid(&row["group_id"]),
                role_id: uuid(&row["role_id"]),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_role");
    }
    for row in rows(&seed, "membership") {
        store
            .store_member(&MembershipData {
                group_id: uuid(&row["group_id"]),
                principal_id: row["principal_id"]
                    .as_str()
                    .expect("a principal")
                    .to_string(),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_member");
    }
    for row in rows(&seed, "rolemembership") {
        store
            .store_role_member(&RoleMembershipData {
                group_id: uuid(&row["group_id"]),
                role_id: uuid(&row["role_id"]),
                principal_id: row["principal_id"]
                    .as_str()
                    .expect("a principal")
                    .to_string(),
            })
            .await
            .expect("store_role_member");
    }
    for row in rows(&seed, "principals") {
        store
            .store_principal(&PrincipalData {
                principal_id: row["principal_id"]
                    .as_str()
                    .expect("a principal")
                    .to_string(),
                active_group_id: uuid(&row["active_group_id"]),
            })
            .await
            .expect("store_principal");
    }
    for row in rows(&seed, "notices") {
        store
            .store_notice(&NoticeData {
                group_id: uuid(&row["group_id"]),
                notice_id: uuid(&row["notice_id"]),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_notice");
    }
    for row in rows(&seed, "bans") {
        store
            .store_ban(&BanData {
                group_id: uuid(&row["group_id"]),
                principal_id: row["principal_id"]
                    .as_str()
                    .expect("a principal")
                    .to_string(),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_ban");
    }
    store.close().await;

    let pool = Pool::open(Backend::Sqlite, &connection(user_db), &["GridUserStore"])
        .await
        .expect("grid user pool");
    let store = GridUserStore::open(pool).expect("grid user store");
    for row in rows(&seed, "griduser") {
        store
            .store(&GridUser {
                user_id: row["user_id"].as_str().expect("a user id").to_string(),
                data: dict(&row["data"]),
            })
            .await
            .expect("store grid user");
    }
    store.close().await;
}

/// Send every recorded exchange to the Rust router and compare the status, the
/// content type and the reply bytes.
async fn replay(http: &GroupsHttp, fixture: &str) -> usize {
    let fixture: Value = serde_json::from_str(fixture).expect("fixture");
    assert_eq!(
        fixture["pin"],
        ferroan_http::REFERENCE_TRANQUILLITY_REVISION,
        "the fixture was not recorded at the pin in docs/REFERENCES.md"
    );
    assert_eq!(fixture["backend"], "sqlite");
    let router = http.clone().into_router();
    let mut replayed = 0;
    for step in fixture["steps"].as_array().expect("steps") {
        let label = step["label"].as_str().expect("a label");
        let request = Request::builder()
            .method(step["method"].as_str().expect("a method"))
            .uri(step["target"].as_str().expect("a target"));
        let body = step["body"].as_str().unwrap_or("").to_owned();
        let response = router
            .clone()
            .oneshot(request.body(Body::from(body)).expect("a body"))
            .await
            .expect("a response");
        assert_eq!(
            response.status().as_u16() as u64,
            step["status"].as_u64().expect("a status"),
            "{label}"
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            step["contentType"].as_str().expect("a content type"),
            "{label}"
        );
        let bytes = to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("a body");
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, step["reply"].as_str().expect("a reply"), "{label}");
        replayed += 1;
    }
    replayed
}

/// The two databases the oracle opens, seeded here and opened again by
/// `GroupsHttp::open` from the configuration.
struct Sealed {
    dir: ferroan_testkit::TempDir,
    groups_db: PathBuf,
    user_db: PathBuf,
}

fn sealed(name: &str) -> Sealed {
    let dir = temp_dir(name);
    let groups_db = dir.path().join("os_groups_Store.db");
    let user_db = dir.path().join("GridUserStore.db");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/db/sqlite");
    std::fs::copy(fixtures.join("os_groups_Store.db"), &groups_db).expect("copy groups fixture");
    std::fs::copy(fixtures.join("GridUserStore.db"), &user_db).expect("copy grid user fixture");
    Sealed {
        dir,
        groups_db,
        user_db,
    }
}

#[tokio::test]
async fn sqlite_groups_http_matches_pin10() {
    let sealed = sealed("ferroan-groups-service");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let replayed = replay(&http, FIXTURE).await;
    // A fixture whose steps silently stopped matching would still pass.
    assert!(replayed >= 50, "only {replayed} steps replayed");
    http.close().await;
    sealed.dir.assert_removed();
}

/// Whether the process reported a refusal of `id`. Every bound in this file
/// promises a readout through `docs/LIMITS.md`, and a refusal that reports
/// nothing is the same defect as no refusal at all once a grid is running: the
/// status and the reply alone stay green when the `refuse` call is dropped.
fn refused(id: &str) -> bool {
    ferroan_diag::metrics().contains(&format!(
        "ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}}"
    ))
}

/// The body bound answers 413 before the body is copied, and reports it. The
/// two assertions cover two defects: with no cap the body is read and the
/// parser answers the failure document with a 200, and with the cap and no
/// refusal the status is 413 while no limit id reports.
#[tokio::test]
async fn groups_refuses_a_body_past_the_request_limit() {
    let sealed = sealed("ferroan-groups-limit");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let body = "x".repeat(ferroan_services::groups::REQUEST_BYTES + 1);
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(body))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 413);
    assert!(
        refused(ferroan_diag::GROUPS_REQUEST_BYTES),
        "groups.request-bytes reported the refusal"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// The `FINDGROUPS` `Query` bound refuses past its cap and answers the failure
/// document, because the pin never sees the text to throw on. The readout is
/// the second half of that promise, as in the body bound above.
#[tokio::test]
async fn groups_refuses_a_query_past_the_search_limit() {
    let sealed = sealed("ferroan-groups-query");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let query = "E".repeat(ferroan_services::groups::QUERY_BYTES + 1);
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=FINDGROUPS&RequestingAgentID=00000000-0000-0000-0000-000000000000&Query={query}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(
        text.contains("<REASON>Unknown method</REASON>"),
        "the refusal answers the failure document, got {text}"
    );
    assert!(
        refused(ferroan_diag::GROUPS_QUERY_BYTES),
        "groups.query-bytes reported the refusal"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// `groups.reply-rows`: one row past the bound on the lightest of the seven
/// numbered reads. The store keeps no cap, so that it stays equal to the
/// plugin Q33a's cross-read compares against, and the rows are written
/// straight into `os_groups_bans` in one transaction: the two the seed already
/// holds plus 4,097 make `GETBANS` refuse rather than answer a 4,099-row list.
/// Raising or removing the cap turns this red on the reply, dropping the
/// `refuse` call turns it red on the readout, and a read wired to a handler
/// that never checks it turns it red on both.
#[tokio::test]
async fn groups_refuses_a_reply_past_the_row_bound() {
    let sealed = sealed("ferroan-groups-rows");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let group = "00000000-0000-4000-8000-00000000000a";
    let pool = Pool::connect(Backend::Sqlite, &connection(&sealed.groups_db))
        .await
        .expect("a groups pool");
    {
        let mut tx = pool
            .sqlite()
            .expect("a SQLite pool")
            .begin()
            .await
            .expect("a transaction");
        for index in 0..4097u32 {
            sqlx::query(
                "insert into os_groups_bans (GroupID, PrincipalID, BanTime) \
                 values (?, ?, '0')",
            )
            .bind(group)
            .bind(format!("00000000-0000-4000-8000-f0000000{index:04x}"))
            .execute(&mut *tx)
            .await
            .expect("insert a ban");
        }
        tx.commit().await.expect("the commit");
    }
    pool.close().await;

    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=GETBANS&RequestingAgentID=00000000-0000-4000-8000-000000000002&GroupID={group}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(
        text.contains("<REASON>Unknown method</REASON>"),
        "the refusal answers the failure document, got {text}"
    );
    assert!(
        !text.contains("<BANS"),
        "the refusal must not carry a list, got {text}"
    );
    assert!(
        refused(ferroan_diag::GROUPS_REPLY_ROWS),
        "groups.reply-rows reported the refusal"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

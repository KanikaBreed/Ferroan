// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Replay the Pin10 `GET` and `POST /estates` observations from
//! `fixtures/estate-service` (written by `cargo xtask estate service-generate`
//! from the pinned `EstateDataRobustConnector` on each database).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_services::EstateHttp;
use serde_json::Value;
use tower::ServiceExt;

/// Robust answers these from its own path-prefix and method lookup, which
/// this router does not model (docs/found/Q35.md).
const SERVER_WIDE: [&str; 3] = ["put", "delete", "prefix path"];

const TABLES: [&str; 9] = [
    "estate_settings",
    "estate_map",
    "estateban",
    "estate_managers",
    "estate_users",
    "estate_groups",
    "estate_allowed_experiences",
    "estate_key_experiences",
    "estate_blocked_experiences",
];

/// Ferroan refuses `Pooling` and `Maximum Pool Size`. The C# oracle keeps them.
fn ferroan_connection(ado: &str) -> String {
    ado.split(';')
        .filter(|part| {
            let key = part
                .split_once('=')
                .map(|(name, _)| name)
                .unwrap_or(part)
                .trim()
                .to_ascii_lowercase()
                .replace(' ', "");
            key != "pooling" && key != "maximumpoolsize" && !part.trim().is_empty()
        })
        .collect::<Vec<_>>()
        .join(";")
}

fn config(provider: &str, connection: &str) -> Config {
    let mut config = Config::default();
    config.set(
        "EstateService",
        "LocalServiceModule",
        "OpenSim.Services.EstateService.dll:EstateDataService",
    );
    config.set("DatabaseService", "StorageProvider", provider);
    config.set("DatabaseService", "ConnectionString", connection);
    config
}

async fn replay(http: &EstateHttp, data: &str, backend: &str) {
    let fixture: Value = serde_json::from_str(data).expect("fixture");
    assert_eq!(fixture["backend"], backend);
    assert_eq!(
        fixture["pin"],
        ferroan_http::REFERENCE_TRANQUILLITY_REVISION
    );
    let router = http.clone().into_router();
    let mut replayed = 0;
    for step in fixture["steps"].as_array().expect("steps") {
        let label = step["label"].as_str().unwrap();
        if SERVER_WIDE.contains(&label) {
            continue;
        }
        let mut request = Request::builder()
            .method(step["method"].as_str().unwrap())
            .uri(step["target"].as_str().unwrap());
        if step["shard"].as_bool().unwrap() {
            request = request.header("X-SecondLife-Shard", "fixture");
        }
        let body = step["body"].as_str().unwrap_or("").to_owned();
        let response = router
            .clone()
            .oneshot(request.body(Body::from(body)).unwrap())
            .await
            .unwrap();
        assert_eq!(
            response.status().as_u16() as u64,
            step["status"].as_u64().unwrap(),
            "{backend} {label}"
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            step["contentType"].as_str().unwrap(),
            "{backend} {label}"
        );
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        let hex: String = body.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, step["reply"].as_str().unwrap(), "{backend} {label}");
        replayed += 1;
    }
    assert_eq!(replayed, 74, "{backend}");
}

/// What the oracle does before its run: empty the nine tables and reset the
/// estate id counter.
async fn reset(backend: Backend, connection: &str) {
    let pool = Pool::open(backend, connection, &["EstateStore"])
        .await
        .unwrap();
    match backend {
        Backend::Mysql => {
            let db = pool.mysql().unwrap();
            for table in TABLES {
                sqlx::query(&format!("DELETE FROM {table}"))
                    .execute(db)
                    .await
                    .unwrap();
            }
            sqlx::query("ALTER TABLE estate_settings AUTO_INCREMENT = 101")
                .execute(db)
                .await
                .unwrap();
        }
        Backend::Postgres => {
            // TRUNCATE, as the oracle does: `GetEstatesAll` has no ORDER BY,
            // and dead rows from an earlier run would shift the heap order.
            let db = pool.postgres().unwrap();
            sqlx::query(&format!("TRUNCATE {}", TABLES.join(", ")))
                .execute(db)
                .await
                .unwrap();
            sqlx::query("ALTER SEQUENCE estate_settings_id RESTART WITH 100")
                .execute(db)
                .await
                .unwrap();
        }
        Backend::Sqlite => unreachable!(),
    }
    pool.close().await;
}

#[tokio::test]
async fn sqlite_estate_http_matches_pin10() {
    let dir = ferroan_testkit::TempDir::new("ferroan-estate-service");
    let path = dir.path().join("EstateStore.db");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/EstateStore.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let http = EstateHttp::open(&config("OpenSim.Data.SQLite.dll", &connection))
        .await
        .unwrap();
    replay(
        &http,
        include_str!("../../../fixtures/estate-service/service.json"),
        "sqlite",
    )
    .await;
    // The service opened the pool from configuration; close it before the
    // guard removes the folder, and fail on a leftover (docs/TESTING.md).
    http.closer().close().await;
    dir.assert_removed();
}

#[tokio::test]
async fn mysql_estate_http_matches_pin10() {
    let Ok(connection) = std::env::var("FERROAN_ESTATE_ADO_MYSQL") else {
        eprintln!("FERROAN_ESTATE_ADO_MYSQL unset; MySQL estate HTTP comparison skipped");
        return;
    };
    let connection = ferroan_connection(&connection);
    reset(Backend::Mysql, &connection).await;
    let http = EstateHttp::open(&config("OpenSim.Data.MySQL.dll", &connection))
        .await
        .unwrap();
    replay(
        &http,
        include_str!("../../../fixtures/estate-service/service-mysql.json"),
        "mysql",
    )
    .await;
    http.closer().close().await;
}

#[tokio::test]
async fn postgres_estate_http_matches_pin10() {
    let Ok(connection) = std::env::var("FERROAN_ESTATE_ADO_POSTGRES") else {
        eprintln!("FERROAN_ESTATE_ADO_POSTGRES unset; PostgreSQL estate HTTP comparison skipped");
        return;
    };
    let connection = ferroan_connection(&connection);
    reset(Backend::Postgres, &connection).await;
    let http = EstateHttp::open(&config("OpenSim.Data.PGSQL.dll", &connection))
        .await
        .unwrap();
    replay(
        &http,
        include_str!("../../../fixtures/estate-service/service-postgres.json"),
        "postgres",
    )
    .await;
    http.closer().close().await;
}

#[tokio::test]
async fn estates_rejects_a_body_past_the_query_limit() {
    let dir = ferroan_testkit::TempDir::new("ferroan-estate-limit");
    let path = dir.path().join("EstateStore.db");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/EstateStore.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let http = EstateHttp::open(&config("OpenSim.Data.SQLite.dll", &connection))
        .await
        .unwrap();
    let closer = http.closer();
    let body = "x".repeat(ferroan_http::MAX_QUERY_BYTES + 1);
    let response = http
        .into_router()
        .oneshot(
            Request::post("/estates/estate/")
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    closer.close().await;
    dir.assert_removed();
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Replay Pin9 `POST /agentprefs` observations.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_services::AgentPreferencesHttp;
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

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
        "AgentPreferencesService",
        "LocalServiceModule",
        "OpenSim.Services.UserAccountService.dll:AgentPreferencesService",
    );
    config.set("AgentPreferencesService", "StorageProvider", provider);
    config.set("AgentPreferencesService", "ConnectionString", connection);
    config
}

async fn replay(http: &AgentPreferencesHttp, data: &str) {
    let fixture: Value = serde_json::from_str(data).expect("fixture");
    let router = http.clone().into_router();
    for step in fixture["steps"].as_array().expect("steps") {
        let mut request = Request::post("/agentprefs")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        if step["shard"].as_bool().unwrap() {
            request = request.header("X-SecondLife-Shard", "fixture");
        }
        let response = router
            .clone()
            .oneshot(
                request
                    .body(Body::from(step["body"].as_str().unwrap().to_owned()))
                    .unwrap(),
            )
            .await
            .unwrap();
        let label = step["label"].as_str().unwrap();
        assert_eq!(
            response.status().as_u16() as u64,
            step["status"].as_u64().unwrap(),
            "{label}"
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            step["contentType"].as_str().unwrap(),
            "{label}"
        );
        let body = to_bytes(response.into_body(), ferroan_http::MAX_QUERY_BYTES)
            .await
            .unwrap();
        let hex: String = body.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, step["reply"].as_str().unwrap(), "{label}");
        if let Some(stored) = step.get("stored") {
            assert_row(http, label, stored).await;
        }
    }
    for row in fixture["rows"].as_array().expect("rows") {
        assert_row(http, row["principal"].as_str().unwrap(), row).await;
    }
}

async fn assert_row(http: &AgentPreferencesHttp, label: &str, row: &Value) {
    let id: Uuid = row["principal"].as_str().unwrap().parse().unwrap();
    let found = http.service().stored(id).await.unwrap();
    if row["found"].as_bool().unwrap() {
        assert!(found.is_some(), "{label}");
        let expected = row["data"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_string()))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(found.unwrap(), expected, "{label}");
    } else {
        assert!(found.is_none(), "{label}");
    }
}

#[tokio::test]
async fn sqlite_agentprefs_http_matches_pin9() {
    let dir = ferroan_testkit::TempDir::new("ferroan-agentprefs");
    let path = dir.path().join("AgentPrefs.db");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/AgentPrefs.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let http = AgentPreferencesHttp::open(&config("OpenSim.Data.SQLite.dll", &connection))
        .await
        .unwrap();
    replay(
        &http,
        include_str!("../../../fixtures/agentprefs/service.json"),
    )
    .await;
    // The service opened the pool from configuration; close it before the
    // guard removes the folder, and fail on a leftover (docs/TESTING.md).
    http.closer().close().await;
    dir.assert_removed();
}

#[tokio::test]
async fn mysql_agentprefs_http_matches_pin9() {
    let Ok(connection) = std::env::var("FERROAN_AGENTPREFS_ADO_MYSQL") else {
        eprintln!("FERROAN_AGENTPREFS_ADO_MYSQL unset; MySQL HTTP comparison skipped");
        return;
    };
    let http = AgentPreferencesHttp::open(&config(
        "OpenSim.Data.MySQL.dll",
        &ferroan_connection(&connection),
    ))
    .await
    .unwrap();
    for id in [
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
    ] {
        http.service()
            .delete_principal(id.parse().unwrap())
            .await
            .unwrap();
    }
    replay(
        &http,
        include_str!("../../../fixtures/agentprefs/service-mysql.json"),
    )
    .await;
}

#[tokio::test]
async fn postgres_agentprefs_http_matches_pin9() {
    let Ok(connection) = std::env::var("FERROAN_AGENTPREFS_ADO_POSTGRES") else {
        eprintln!("FERROAN_AGENTPREFS_ADO_POSTGRES unset; PostgreSQL HTTP comparison skipped");
        return;
    };
    let http = AgentPreferencesHttp::open(&config(
        "OpenSim.Data.PGSQL.dll",
        &ferroan_connection(&connection),
    ))
    .await
    .unwrap();
    for id in [
        "11111111-1111-4111-8111-111111111111",
        "22222222-2222-4222-8222-222222222222",
    ] {
        http.service()
            .delete_principal(id.parse().unwrap())
            .await
            .unwrap();
    }
    replay(
        &http,
        include_str!("../../../fixtures/agentprefs/service-postgres.json"),
    )
    .await;
}

#[tokio::test]
async fn a_script_header_is_served_when_the_section_allows_it() {
    let dir = ferroan_testkit::TempDir::new("ferroan-agentprefs-shard");
    let path = dir.path().join("AgentPrefs.db");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/AgentPrefs.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let mut cfg = config("OpenSim.Data.SQLite.dll", &connection);
    cfg.set("AgentPreferencesService", "AllowllHTTPRequestIn", "true");
    let http = AgentPreferencesHttp::open(&cfg).await.unwrap();
    let closer = http.closer();
    let response = http
        .into_router()
        .oneshot(
            Request::post("/agentprefs")
                .header("X-SecondLife-Shard", "fixture")
                .body(Body::from(
                    "METHOD=getagentlang&UserID=11111111-1111-4111-8111-111111111111",
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    assert!(
        std::str::from_utf8(&body)
            .unwrap()
            .contains("<Language>en-us</Language>")
    );
    closer.close().await;
    dir.assert_removed();
}

#[tokio::test]
async fn agentprefs_rejects_a_body_past_the_query_limit() {
    let dir = ferroan_testkit::TempDir::new("ferroan-agentprefs-limit");
    let path = dir.path().join("AgentPrefs.db");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/AgentPrefs.db");
    std::fs::copy(&source, &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let http = AgentPreferencesHttp::open(&config("OpenSim.Data.SQLite.dll", &connection))
        .await
        .unwrap();
    let closer = http.closer();
    let body = "x".repeat(ferroan_http::MAX_QUERY_BYTES + 1);
    let response = http
        .into_router()
        .oneshot(Request::post("/agentprefs").body(Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    closer.close().await;
    dir.assert_removed();
}

#[tokio::test]
async fn configured_realm_is_the_table() {
    let dir = ferroan_testkit::TempDir::new("ferroan-agentprefs-realm");
    let path = dir.path().join("AgentPrefs.db");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/AgentPrefs.db");
    std::fs::copy(&source, &path).unwrap();
    let pool = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3;", path.display()),
        &["AgentPrefs"],
    )
    .await
    .unwrap();
    sqlx::query(
        "CREATE TABLE PrefsProbe (
            PrincipalID CHAR(36) NOT NULL PRIMARY KEY,
            AccessPrefs CHAR(2) NOT NULL DEFAULT 'M',
            HoverHeight DOUBLE NOT NULL DEFAULT 0,
            Language CHAR(5) NOT NULL DEFAULT 'en-us',
            LanguageIsPublic BOOLEAN NOT NULL DEFAULT 1,
            PermEveryone INT NOT NULL DEFAULT 0,
            PermGroup INT NOT NULL DEFAULT 0,
            PermNextOwner INT NOT NULL DEFAULT 532480
        )",
    )
    .execute(pool.sqlite().unwrap())
    .await
    .unwrap();
    pool.close().await;
    let connection = format!("Data Source={};Version=3;", path.display());
    let mut cfg = config("OpenSim.Data.SQLite.dll", &connection);
    cfg.set("AgentPreferencesService", "Realm", "PrefsProbe");
    let http = AgentPreferencesHttp::open(&cfg).await.unwrap();
    let id = Uuid::parse_str("33333333-3333-4333-8333-333333333333").unwrap();
    assert!(http.service().stored(id).await.unwrap().is_none());
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/agentprefs")
                .body(Body::from(format!(
                    "METHOD=setagentprefs&PrincipalID={id}&AccessPrefs=A&HoverHeight=1.25&Language=fr&LanguageIsPublic=True&PermEveryone=1&PermGroup=2&PermNextOwner=4"
                )))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let row = http.service().stored(id).await.unwrap().unwrap();
    assert_eq!(row.get("AccessPrefs").map(String::as_str), Some("A"));
    let default_pool = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3;", path.display()),
        &["AgentPrefs"],
    )
    .await
    .unwrap();
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM AgentPrefs")
        .fetch_one(default_pool.sqlite().unwrap())
        .await
        .unwrap();
    assert_eq!(count, 0);
    default_pool.close().await;
    http.closer().close().await;
    dir.assert_removed();
}

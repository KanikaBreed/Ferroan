// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Replay the Pin10 `POST /experience` observations from
//! `fixtures/experience` (written by `cargo xtask experience
//! service-generate` from the pinned `ExperienceServerPostHandler` on MySQL,
//! the only Experience store the pin has).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_services::ExperienceHttp;
use serde_json::Value;
use tower::ServiceExt;

/// Robust answers these from its own path-prefix and method lookup, which
/// this router does not model (docs/found/Q35.md).
const SERVER_WIDE: [&str; 3] = ["get method", "put method", "prefix path"];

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

fn config(connection: &str) -> Config {
    let mut config = Config::default();
    config.set(
        "ExperienceService",
        "LocalServiceModule",
        "OpenSim.Services.ExperienceService.dll:ExperienceService",
    );
    config.set(
        "ExperienceService",
        "StorageProvider",
        "OpenSim.Data.MySQL.dll",
    );
    config.set("ExperienceService", "ConnectionString", connection);
    config
}

#[tokio::test]
async fn mysql_experience_http_matches_pin10() {
    let Ok(connection) = std::env::var("FERROAN_EXPERIENCE_ADO_MYSQL") else {
        eprintln!("FERROAN_EXPERIENCE_ADO_MYSQL unset; MySQL Experience HTTP comparison skipped");
        return;
    };
    let connection = ferroan_connection(&connection);
    // What the oracle does before its run.
    let pool = Pool::open(Backend::Mysql, &connection, &["Experience"])
        .await
        .unwrap();
    for table in ["experiences", "experience_permissions", "experience_kv"] {
        sqlx::query(&format!("DELETE FROM {table}"))
            .execute(pool.mysql().unwrap())
            .await
            .unwrap();
    }
    pool.close().await;

    let http = ExperienceHttp::open(&config(&connection)).await.unwrap();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../fixtures/experience/service-mysql.json"
    ))
    .unwrap();
    assert_eq!(fixture["backend"], "mysql");
    assert_eq!(
        fixture["pin"],
        ferroan_http::REFERENCE_TRANQUILLITY_REVISION
    );
    let router = http.clone().into_router();
    let mut replayed = 0;
    for step in fixture["steps"].as_array().unwrap() {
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
            "{label}"
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            step["contentType"].as_str().unwrap(),
            "{label}"
        );
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        assert_eq!(
            String::from_utf8_lossy(&body),
            String::from_utf8_lossy(&hex(step["reply"].as_str().unwrap())),
            "{label}"
        );
        replayed += 1;
    }
    assert_eq!(replayed, 77);
    http.closer().close().await;
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[tokio::test]
async fn experience_rejects_a_body_past_the_query_limit() {
    let Ok(connection) = std::env::var("FERROAN_EXPERIENCE_ADO_MYSQL") else {
        eprintln!("FERROAN_EXPERIENCE_ADO_MYSQL unset; Experience body limit skipped");
        return;
    };
    let http = ExperienceHttp::open(&config(&ferroan_connection(&connection)))
        .await
        .unwrap();
    let closer = http.closer();
    let body = "x".repeat(ferroan_http::MAX_QUERY_BYTES + 1);
    let response = http
        .into_router()
        .oneshot(Request::post("/experience").body(Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    closer.close().await;
}

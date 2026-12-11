// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Replay the pinned `POST /grid` observations.
//!
//! `cargo xtask grid service-generate` records the pinned `GridService` and
//! `GridServerPostHandler` on a loopback server over the Null provider and
//! over MySQL into `fixtures/grid/service.json` and `service-mysql.json`.
//! These tests replay the recorded steps — the seed rows through the store the
//! service holds, the POST bodies through the Rust handler on its router — and
//! compare the status, the content type and the reply bytes. The fixture
//! carries the realm and the behavior keys the run used, so the settings come
//! from the recording and cannot drift beside it.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_http::MAX_QUERY_BYTES;
use ferroan_services::grid::{GridHttp, GridService, GridSettings, SystemClock};
use ferroan_services::regions::{MySqlRegionData, NullRegionData, RegionData, RegionStore};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

/// The realm the MySQL fixture uses. The pin's migration names `regions` and
/// the fixture's table follows it once; both sides then read only this one, so
/// the shared `regions` table of the cross-read stays untouched.
const REALM: &str = "grid_service";

fn fixture(file: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/grid")
        .join(file);
    let value: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["pin"], ferroan_http::REFERENCE_TRANQUILLITY_REVISION);
    assert_eq!(value["suite"].as_str(), Some("grid"));
    value
}

/// The settings the recorded run used, read from the fixture.
fn settings(fixture: &Value) -> GridSettings {
    let config = &fixture["config"];
    GridSettings {
        delete_on_unregister: config["DeleteOnUnregister"].as_str().unwrap() == "true",
        allow_duplicate_names: config["AllowDuplicateNames"].as_str().unwrap() == "true",
        default_region_flags: config["DefaultRegionFlags"].as_str().unwrap().to_owned(),
        region_flags: config
            .as_object()
            .unwrap()
            .iter()
            .filter(|(key, _)| key.starts_with("Region_"))
            .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_owned()))
            .collect(),
    }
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

/// The bytes the pin recorded for one step of a fixture.
fn recorded_reply(fixture: &Value, label: &str) -> Vec<u8> {
    for step in fixture["steps"].as_array().unwrap() {
        if step["label"].as_str() == Some(label) {
            return unhex(step["reply"].as_str().unwrap());
        }
    }
    panic!("the fixture has no step {label:?}");
}

#[tokio::test]
async fn null_grid_service_matches_the_pin() {
    let fixture = fixture("service.json");
    assert_eq!(fixture["backend"].as_str(), Some("null"));
    let store: Arc<dyn RegionStore> = Arc::new(NullRegionData::local());
    let http = service_http(&store, &fixture);
    replay(&store, None, "null", &http, &fixture).await;
}

/// The handler the replay posts to: the service and its settings come from
/// the fixture, so the replay drives the same configuration the pin ran with.
fn service_http(store: &Arc<dyn RegionStore>, fixture: &Value) -> GridHttp {
    let service = GridService::<dyn RegionStore, SystemClock>::new(
        Arc::clone(store),
        Arc::new(SystemClock),
        settings(fixture),
    );
    GridHttp::new(Arc::new(service), true)
}

#[tokio::test]
async fn mysql_grid_service_matches_the_pin() {
    let Ok(ado) = std::env::var("FERROAN_REGIONS_ADO_MYSQL") else {
        eprintln!("FERROAN_REGIONS_ADO_MYSQL unset; MySQL grid comparison skipped");
        return;
    };
    let fixture = fixture("service-mysql.json");
    assert_eq!(fixture["backend"].as_str(), Some("mysql"));
    assert_eq!(fixture["realm"].as_str(), Some(REALM));
    let connection = ferroan_connection(&ado);
    let pool = Pool::connect(Backend::Mysql, &connection).await.unwrap();
    let mysql = pool.mysql().expect("a MySQL pool").clone();
    let store: Arc<dyn RegionStore> =
        Arc::new(MySqlRegionData::new(mysql, REALM).expect("the regions store"));
    let http = service_http(&store, &fixture);
    replay(&store, Some(&pool), "mysql", &http, &fixture).await;
}

/// Ferroan refuses `Pooling` and `Maximum Pool Size`; the C# oracle keeps them.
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

async fn replay(
    store: &Arc<dyn RegionStore>,
    pool: Option<&Pool>,
    backend: &str,
    http: &GridHttp,
    fixture: &Value,
) {
    let router = http.clone().into_router();
    for step in fixture["steps"].as_array().unwrap() {
        let label = step["label"].as_str().unwrap();
        match step["kind"].as_str().unwrap() {
            "sql" => {
                assert_eq!(backend, "mysql", "{label}: a SQL step on {backend}");
                let pool = pool.expect("a pool for the SQL step");
                sqlx::query(step["sql"].as_str().unwrap())
                    .execute(pool.mysql().expect("a MySQL pool"))
                    .await
                    .unwrap_or_else(|error| {
                        panic!("{label}: the recorded statement failed: {error}")
                    });
            }
            "seed" => {
                let row = RegionData::new(
                    Uuid::parse_str(step["id"].as_str().unwrap()).unwrap(),
                    Uuid::parse_str(step["scope"].as_str().unwrap()).unwrap(),
                    step["name"].as_str().unwrap().to_owned(),
                    step["x"].as_i64().unwrap() as i32,
                    step["y"].as_i64().unwrap() as i32,
                    step["sizeX"].as_i64().unwrap() as i32,
                    step["sizeY"].as_i64().unwrap() as i32,
                    step["data"]
                        .as_object()
                        .unwrap()
                        .iter()
                        .map(|(key, value)| (key.clone(), value.as_str().map(str::to_owned)))
                        .collect::<BTreeMap<_, _>>(),
                );
                let result = store.store(Arc::new(row)).await;
                match &step["result"] {
                    Value::Bool(want) => {
                        let got = result
                            .unwrap_or_else(|error| panic!("{label}: the seed failed: {error}"));
                        assert_eq!(got, *want, "{label}: the seed answered {got}");
                    }
                    // The pin's store threw for this row — the bad flags cell
                    // the int column refuses. The Rust store must fail too;
                    // its error is its own, not the pin's exception name.
                    Value::String(threw) => {
                        assert!(
                            result.is_err(),
                            "{label}: the pin threw {threw} and the Rust seed succeeded"
                        );
                    }
                    other => panic!("{label}: unexpected seed result {other}"),
                }
            }
            "post" => {
                let mut request = Request::post("/grid")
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
                let bytes = to_bytes(response.into_body(), MAX_QUERY_BYTES)
                    .await
                    .unwrap();
                let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
                assert_eq!(hex, step["reply"].as_str().unwrap(), "{label}");
            }
            other => panic!("{label}: unknown step kind {other}"),
        }
    }
}

/// `http.query-bytes`: a request body past the cap is refused before the
/// handler reads a field of it, on the Null provider, which needs no container.
/// The pin's handler has no cap and answers the Failure document for a body it
/// cannot parse, so this bound is Ferroan's own and `docs/LIMITS.md` lists it.
/// The two assertions cover two defects: with no cap the body is read and the
/// parser refuses it, which answers Failure with 200, and with the cap and no
/// refusal the status is 413 while no limit id reports, which `docs/LIMITS.md`
/// promises for every bound.
#[tokio::test]
async fn a_grid_body_past_the_query_limit_is_refused() {
    let http = GridHttp::open(&null_config(false)).await.unwrap();
    let body = "x".repeat(MAX_QUERY_BYTES + 1);
    let response = http
        .into_router()
        .oneshot(Request::post("/grid").body(Body::from(body)).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), 413);
    assert!(
        refused(ferroan_diag::HTTP_QUERY_BYTES),
        "http.query-bytes reported the refusal, and the handler did not read the body"
    );
}

/// `AllowllHTTPRequestIn` in the section, which is where `ServiceAuth.Create`
/// reads it after `[Network]`: the shard header is served instead of refused.
/// The fixture's "shard refused" step covers the other answer, the default.
#[tokio::test]
async fn a_script_header_is_served_when_the_section_allows_it() {
    let mut config = null_config(false);
    config.set("GridService", "AllowllHTTPRequestIn", "true");
    let http = GridHttp::open(&config).await.unwrap();
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/grid")
                .header("X-SecondLife-Shard", "fixture")
                .body(Body::from(
                    "METHOD=get_neighbours&REGIONID=dddddddd-dddd-4000-8000-0000000000f0",
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
    let body = to_bytes(response.into_body(), 1024).await.unwrap();
    // The pin's reply to this very request, recorded against a store whose
    // contents cannot change it: serving the header must produce the served
    // document and not the Failure one, and a substring check cannot tell the
    // two apart because both carry `<ServerResponse>`.
    assert_eq!(
        body,
        recorded_reply(&fixture("service.json"), "neighbours of nobody"),
        "the allowed shard header is served the pin's reply, not a Failure"
    );
}

fn null_config(allow_shard: bool) -> Config {
    let mut config = Config::default();
    config.set(
        "GridService",
        "LocalServiceModule",
        "OpenSim.Services.GridService.dll:GridService",
    );
    config.set("GridService", "StorageProvider", "OpenSim.Data.Null.dll");
    config.set("GridService", "ConnectionString", "!static");
    if allow_shard {
        config.set("GridService", "AllowllHTTPRequestIn", "true");
    }
    config
}

/// One limit id's readout counter, as `docs/LIMITS.md` promises for every
/// bound.
fn refused(id: &str) -> bool {
    ferroan_diag::metrics().contains(&format!(
        "ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}}"
    ))
}

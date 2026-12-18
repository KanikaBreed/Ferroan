// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Replay the Pin10 `POST /` observations of the profiles service.
//!
//! [tools/profiles-oracle](../../../tools/profiles-oracle/README.md) runs the
//! pin's `UserProfilesConnector`, `UserProfilesService` and the SQLite
//! `UserProfilesData` plugin on a real `BaseHttpServer` and records every step
//! of the 61-call sequence — status, content type and reply bytes — in
//! `fixtures/profiles/service.json`. These tests send the same bodies, in the
//! same order, to Ferroan's `ProfilesHttp` over a copy of the committed schema
//! fixture, and compare. Nothing here is a Ferroan round trip: the expected
//! bytes come from C# at the pin.
//!
//! `cargo xtask profiles service-verify` sets `FERROAN_PROFILES_SERVICE_CAPTURE`
//! to a fresh capture the oracle just recorded, and this file replays that
//! instead: the same 61 steps against the pin as it runs today. The recorded
//! `clock` field of a step is the wall stamp the pin's classifieds write put
//! in that step's reply; the test pins the store's clock to it before the step
//! runs, so the stamped bytes compare exactly rather than by the seconds the
//! two runs took (the oracle records the field for exactly this,
//! `ServiceCases.cs` 236-238).
//!
//! The tests below the replay cover the paths the capture does not: the trust
//! gate from a caller outside the trust list (every captured call comes from
//! the loopback) across all eighteen registered names, the section checks the
//! connector's constructor makes before anything loads, the cast texts the
//! `cast_errors` array of `fixtures/profiles/scalars.json` records for a
//! `params` that is not a map — the whole `-32604` reply each earns from the
//! pin's server the trust recording carries and this file replays — the
//! account provider this build degrades to the pin's settings-error answer,
//! the route's own body bound, and the five strict-constructor sites'
//! refusals.
//!
//! Four of them read a second recording, `fixtures/profiles/trust.json`, for
//! the observations the 61 steps carry none of: what the pin's server answers
//! with an empty JSON-RPC handler table and with the connector a section that
//! is not enabled builds, what the trust gate sees when the request body
//! carries the two caller keys the dispatch places itself, what the five
//! `new UUID(request["<key>"].AsString())` sites answer when the key they read
//! is absent or is not a UUID, and what the server's catch answers each of the
//! six non-map `params` bodies the hard `(OSDMap)` cast throws for.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use axum::body::{Body, Bytes, to_bytes};
use axum::http::{Method, Request, header};
use ferroan_config::Config;
use ferroan_services::ProfilesError;
use ferroan_services::ProfilesHttp;
use ferroan_services::profiles::wire::MAX_RPC_BODY_BYTES;
use serde_json::{Value, json};
use tower::ServiceExt;

/// The committed capture: the 61 pairs `fixtures/profiles/service.json`
/// records from the pin, or — when the task sets it — the fresh capture
/// `cargo xtask profiles service-verify` just recorded from the same pin. A
/// capture that is named and missing is a failure, not a skip: the task reads
/// a zero exit as the replay having run.
fn capture() -> Value {
    let path = match std::env::var("FERROAN_PROFILES_SERVICE_CAPTURE") {
        Ok(path) => PathBuf::from(path),
        Err(_) => {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/profiles/service.json")
        }
    };
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} unreadable: {error}", path.display()));
    let value: Value = serde_json::from_str(&text).unwrap_or_else(|error| {
        panic!("{} does not parse: {error}", path.display());
    });
    assert_eq!(
        value["pin"],
        ferroan_http::REFERENCE_TRANQUILLITY_REVISION,
        "{} was recorded at another pin",
        path.display()
    );
    assert_eq!(
        value["backend"].as_str(),
        Some("sqlite"),
        "{}",
        path.display()
    );
    value
}

/// The connection strings Ferroan opens, without the keys it refuses: the pin's
/// connector carries `Pooling=False`, and Ferroan's SQLite ADO reader refuses
/// every key it does not know (`crates/ferroan-db/src/connect.rs`).
fn connection(database: &Path) -> String {
    format!("Data Source={};Version=3", database.display())
}

fn config(profiles_db: &Path, accounts_db: &Path) -> Config {
    config_with_accounts(profiles_db, accounts_db, "OpenSim.Data.SQLite.dll")
}

/// The oracle's section with the account provider named: SQLite is the one the
/// capture ran and the one this build opens; a provider it does not name is
/// the degradation `open_accounts` documents, and the connection string beside
/// it is then never read.
fn config_with_accounts(profiles_db: &Path, accounts_db: &Path, account_provider: &str) -> Config {
    let mut config = Config::default();
    // The section the oracle's `ServiceCases.Run` builds: enabled, the plugin
    // name, the SQLite provider and connection, and the account service the
    // profiles service loads for the empty-email lookups.
    config.set("UserProfilesService", "Enabled", "true");
    config.set(
        "UserProfilesService",
        "LocalServiceModule",
        "OpenSim.Services.UserProfilesService.dll:UserProfilesService",
    );
    config.set(
        "UserProfilesService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );
    config.set(
        "UserProfilesService",
        "ConnectionString",
        &connection(profiles_db),
    );
    config.set(
        "UserProfilesService",
        "UserAccountService",
        "OpenSim.Services.UserAccountService.dll:UserAccountService",
    );
    config.set("UserAccountService", "StorageProvider", account_provider);
    config.set(
        "UserAccountService",
        "ConnectionString",
        &connection(accounts_db),
    );
    config.set("UserAccountService", "Realm", "UserAccounts");
    config
}

/// The caller-state recording `fixtures/profiles/trust.json` holds, or — when
/// the task sets it — the fresh recording `cargo xtask profiles trust-verify`
/// just recorded from the same pin. A recording that is named and missing is a
/// failure, not a skip, as `capture()` above is.
fn trust_capture() -> Value {
    let path = match std::env::var("FERROAN_PROFILES_TRUST_CAPTURE") {
        Ok(path) => PathBuf::from(path),
        Err(_) => {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/profiles/trust.json")
        }
    };
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} unreadable: {error}", path.display()));
    let value: Value = serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} does not parse: {error}", path.display()));
    assert_eq!(
        value["pin"],
        ferroan_http::REFERENCE_TRANQUILLITY_REVISION,
        "{} was recorded at another pin",
        path.display()
    );
    assert_eq!(
        value["backend"].as_str(),
        Some("sqlite"),
        "{}",
        path.display()
    );
    value
}

/// One recorded step by its label; a recording without it is a failure naming
/// the label, not a skip.
fn recorded_step<'a>(capture: &'a Value, label: &str) -> &'a Value {
    capture["steps"]
        .as_array()
        .expect("steps is an array")
        .iter()
        .find(|step| step["label"].as_str() == Some(label))
        .unwrap_or_else(|| panic!("the recording carries no {label:?} step"))
}

/// The scalar record `fixtures/profiles/scalars.json` holds: the oracle's
/// `scalars` mode output. Unlike the capture it carries no pin or backend
/// field to check — every value in it is a literal in `ScalarCases.cs`, read
/// off the pinned OpenMetaverse package, so the run is deterministic by
/// construction.
fn scalars() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/profiles/scalars.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{} unreadable: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} does not parse: {error}", path.display()))
}

/// The reply bytes as the fixture records them: lowercase hex.
fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write;
        write!(text, "{byte:02x}").expect("writing hex");
    }
    text
}

/// A fresh service over copies of the committed schema fixtures: migrated and
/// empty, the state the oracle's fresh temp files reach through the plugins'
/// own migrations. The guard drops last, after the caller closes the pools.
async fn fresh(prefix: &str) -> (ferroan_testkit::TempDir, ProfilesHttp) {
    let dir = ferroan_testkit::TempDir::new(prefix);
    let profiles_db = dir.path().join("UserProfiles.db");
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/db/sqlite/UserProfiles.db"),
        &profiles_db,
    )
    .unwrap();
    let accounts_db = dir.path().join("UserAccount.db");
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/db/sqlite/UserAccount.db"),
        &accounts_db,
    )
    .unwrap();
    let http = ProfilesHttp::open(&config(&profiles_db, &accounts_db))
        .await
        .unwrap();
    (dir, http)
}

/// One call through the real router from one peer: the status, the content
/// type and the body bytes.
async fn call(app: &axum::Router, peer: SocketAddr, body: &str) -> (u16, String, Bytes) {
    call_shard(app, peer, body, false).await
}

/// The same call with or without the shard header the pin reads
/// (`BaseHttpServer.cs` 1460 tests the header's presence and nothing else).
async fn call_shard(
    app: &axum::Router,
    peer: SocketAddr,
    body: &str,
    shard: bool,
) -> (u16, String, Bytes) {
    call_body(app, peer, Body::from(body.as_bytes().to_vec()), shard).await
}

/// One call through the real router with a body of any shape — the string
/// forms above, and the aborted stream [`aborted_body`] builds, which no
/// `&str` can carry.
async fn call_body(
    app: &axum::Router,
    peer: SocketAddr,
    body: Body,
    shard: bool,
) -> (u16, String, Bytes) {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/")
        .header(header::CONTENT_TYPE, "application/json-rpc");
    if shard {
        builder = builder.header("X-SecondLife-Shard", "fixture");
    }
    let response = app
        .clone()
        .layer(axum::extract::connect_info::MockConnectInfo(peer))
        .oneshot(builder.body(body).expect("request"))
        .await
        .expect("service");
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    let body = to_bytes(response.into_body(), 4 * 1024 * 1024)
        .await
        .expect("body");
    (status, content_type, body)
}

/// How many times a limit has refused so far, read from this process's own
/// diag readout — the same line the wire layer's tests read
/// (`wire/tests.rs`'s `refuse_count`).
fn refuse_count(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The shape an aborted client leaves: a body stream that fails with a
/// transport error before the cap is reached. The route's read answers it the
/// same 500 with no body, and reports no limit hit, because the bound was
/// never crossed.
fn aborted_body() -> Body {
    Body::from_stream(futures_util::stream::once(async {
        Err(std::io::Error::other("the client aborted")) as Result<Bytes, std::io::Error>
    }))
}

#[tokio::test]
async fn the_sixty_one_steps_match_the_pin() {
    let (dir, http) = fresh("ferroan-profiles-service").await;
    let service = http.service().expect("the section is enabled").clone();
    // The closers before the router consumes the service, and the closes at
    // the end (docs/TESTING.md).
    let closer = http.closer().expect("the profiles pool");
    let accounts_closer = http.accounts_closer().expect("the account pool");
    let app = http.into_router();

    let fixture = capture();
    let steps = fixture["steps"].as_array().expect("steps is an array");
    assert_eq!(
        steps.len(),
        61,
        "the capture carries the 61 steps the row names"
    );
    // Every call comes from the loopback the oracle's client uses, and the
    // control-plane access trusts it without a settings entry.
    let peer = SocketAddr::from(([127, 0, 0, 1], 8080));
    let mut checked = 0;
    for step in steps {
        let label = step["label"].as_str().expect("label");
        // The step's recorded stamp, pinned for the step that runs now: a step
        // the capture carries no stamp for reads the local clock, and nothing
        // it answers depends on one.
        match step["clock"].as_i64() {
            Some(clock) => service.store().pin_clock(Some(clock)),
            None => service.store().pin_clock(None),
        }
        let mut builder = Request::builder().method(Method::POST).uri("/").header(
            header::CONTENT_TYPE,
            step["requestType"].as_str().expect("requestType"),
        );
        if step["shard"].as_bool().expect("shard") {
            // The header the oracle sends, whose presence is all the pin reads
            // (BaseHttpServer.cs 1460).
            builder = builder.header("X-SecondLife-Shard", "fixture");
        }
        let request = builder
            .body(Body::from(
                step["body"].as_str().expect("body").as_bytes().to_vec(),
            ))
            .expect("request");
        let response = app
            .clone()
            .layer(axum::extract::connect_info::MockConnectInfo(peer))
            .oneshot(request)
            .await
            .expect("service");
        let context = format!("{label}: ");
        assert_eq!(
            response.status().as_u16(),
            step["status"].as_u64().expect("status") as u16,
            "{context}status"
        );
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        assert_eq!(
            content_type,
            step["contentType"].as_str().expect("contentType"),
            "{context}content type"
        );
        let body = to_bytes(response.into_body(), 4 * 1024 * 1024)
            .await
            .expect("body");
        assert_eq!(
            hex(&body),
            step["reply"].as_str().expect("reply"),
            "{context}reply"
        );
        checked += 1;
    }
    assert_eq!(checked, steps.len(), "every step of the capture ran");

    accounts_closer.close().await;
    closer.close().await;
    dir.assert_removed();
}

/// `UserProfilesConnector.cs` 67-69: a configuration with no
/// `[UserProfilesService]` section is the pin's exception — the connector
/// never starts, and the open refuses the name.
#[tokio::test]
async fn a_config_without_the_section_is_the_pins_exception() {
    let error = ProfilesHttp::open(&Config::default())
        .await
        .err()
        .expect("the open refuses a config with no section");
    assert_eq!(
        error.to_string(),
        "No section UserProfilesService in config file"
    );
}

/// 81-84 through `ServerUtils.LoadPlugin<IUserProfilesService>`: the section
/// names a plugin this build does not serve. The pin's type check refuses the
/// name and answers null, but the connector stores that null and Robust starts
/// with the eighteen names registered, each answering `-32604` from the
/// handler's null dereference; the open here refuses instead. That is a
/// divergence and not parity, and
/// `D-Q34e-a-module-name-this-build-does-not-serve` records it, the pin's lines
/// and what measuring the per-call answer would take.
#[tokio::test]
async fn a_module_name_that_is_not_served_is_refused() {
    let mut config = Config::default();
    config.set("UserProfilesService", "Enabled", "true");
    config.set(
        "UserProfilesService",
        "LocalServiceModule",
        "OpenSim.Services.InventoryService.dll:InventoryService",
    );
    let error = ProfilesHttp::open(&config)
        .await
        .err()
        .expect("the open refuses a module it does not serve");
    assert!(
        matches!(
            error,
            ProfilesError::Config(
                "only OpenSim.Services.UserProfilesService.dll:UserProfilesService is served"
            )
        ),
        "unexpected error: {error}"
    );
}

/// 71-75: not enabled, and nothing is loaded and nothing registered — and the
/// return comes before the plugin load, so a disabled section is the pin's
/// silent disable even when its module name is one this build would refuse.
///
/// The answer the empty registry gives is the pin's own, measured rather than
/// asserted. The recording posts one body twice to a single loopback
/// `BaseHttpServer`: once before any connector touches it, so its JSON-RPC
/// handler table is empty, and once after the connector these settings build,
/// whose constructor returns at 71-75. Both answers are the same 200 with
/// `-32600` "No handler defined for picks_update", which is the fact the
/// first-pass review's check 7 questioned: `POST /` is the server's route and
/// not the connector's — `BaseHttpServer.cs` 639-667 reaches
/// `HandleJsonRpcRequests` for every request whose path is `/` whatever the
/// handler table holds, and 1479-1483 is the no-handler arm that answers
/// `-32600` — so a disabled section leaves the server answering the envelope an
/// empty table gives, and not the 404 the review predicted. The review's 404 is
/// reachable on the pin only through the other arm of that switch, a content
/// type that is not `application/json-rpc`, which the capture's two typed steps
/// record. Ferroan mounts the same route for a disabled section and answers the
/// recorded bytes here.
#[tokio::test]
async fn a_disabled_section_registers_nothing() {
    let capture = trust_capture();
    let empty = recorded_step(&capture, "empty handler table");
    let disabled = recorded_step(&capture, "disabled section");
    // The pin's two measurements: the connector's disabled state changes nothing
    // the server answers, which is what makes the empty registry the right seat
    // for it.
    assert_eq!(empty["status"], disabled["status"]);
    assert_eq!(
        empty["reply"], disabled["reply"],
        "the pin answers the empty table and the disabled section alike"
    );
    assert_eq!(disabled["status"].as_u64(), Some(200));
    assert_eq!(
        disabled["requestType"].as_str(),
        Some("application/json-rpc"),
        "the step is the JSON-RPC arm of the switch"
    );

    let mut config = Config::default();
    config.set("UserProfilesService", "Enabled", "false");
    config.set(
        "UserProfilesService",
        "LocalServiceModule",
        "OpenSim.Services.InventoryService.dll:InventoryService",
    );
    let http = ProfilesHttp::open(&config).await.unwrap();
    assert!(http.service().is_none(), "a disabled section loads nothing");
    assert!(http.closer().is_none(), "a disabled section opens no pool");
    assert!(http.accounts_closer().is_none());
    let peer = SocketAddr::from(([127, 0, 0, 1], 8080));
    let (status, content_type, body) = call(
        &http.into_router(),
        peer,
        disabled["body"].as_str().expect("body"),
    )
    .await;
    let context = format!("{}: ", disabled["label"].as_str().expect("label"));
    assert_eq!(
        status,
        disabled["status"].as_u64().expect("status") as u16,
        "{context}status"
    );
    assert_eq!(
        content_type,
        disabled["contentType"].as_str().expect("contentType"),
        "{context}content type"
    );
    assert_eq!(
        hex(&body),
        disabled["reply"].as_str().expect("reply"),
        "{context}reply"
    );
}

/// `AuthorizeJsonRpc` (ControlPlaneAccess.cs 119-131) over a caller outside
/// the trust list. The capture's four shard steps witness the refusal for the
/// marker; its callers are all the loopback, so the address arm is witnessed
/// here — in detail for one name on each side, and then across all eighteen
/// registered names. The eleven handlers that authorize answer the `-32601`
/// the shard steps record from the untrusted caller and reach their own
/// handler from the loopback; the seven that do not — `UserProfilesHandlers`
/// registers them without the call — answer both peers alike, and
/// `avatarpicksrequest` answers the empty array the capture's "avatarpicks-
/// request other" step records. The loopback control is what tells the two
/// wrong implementations apart: one that authorizes nothing fails the eleven's
/// exact-bytes check, one that authorizes every handler fails the seven's
/// byte-equality check.
#[tokio::test]
async fn an_untrusted_caller_is_refused_from_the_eleven_and_reaches_the_seven() {
    let (dir, http) = fresh("ferroan-profiles-untrusted").await;
    let closer = http.closer().expect("the profiles pool");
    let accounts_closer = http.accounts_closer().expect("the account pool");
    let app = http.into_router();
    let untrusted = SocketAddr::from(([10, 1, 2, 3], 51234));
    let loopback = SocketAddr::from(([127, 0, 0, 1], 8080));
    // The capture's first `picks_update` body: a call that succeeds when the
    // gate lets it through.
    let write = r#"{"jsonrpc":"2.0","id":"1","method":"picks_update","params":{"PickId":"55555555-5555-4555-8555-555555555555","CreatorId":"11111111-1111-4111-8111-111111111111","TopPick":true,"Name":"Top pick","OriginalName":"orig","Desc":"description","ParcelId":"33333333-3333-4333-8333-333333333333","SnapshotId":"44444444-4444-4444-8444-444444444444","ParcelName":"parcel","SimName":"sim","GlobalPos":"<1,2,3>","Gatekeeper":"","SortOrder":3,"Enabled":true}}"#;
    let (status, _content_type, body) = call(&app, untrusted, write).await;
    assert_eq!(status, 200);
    assert_eq!(
        std::str::from_utf8(&body).expect("text"),
        r#"{"id":"1","jsonrpc":"2.0","error":{"code":-32601,"message":"Method not found"}}"#,
        "an authorizing handler from outside the trust list"
    );
    // The same call from the loopback the trust policy answers without a
    // settings entry passes the same gate.
    let (status, _content_type, body) = call(&app, loopback, write).await;
    assert_eq!(status, 200);
    let reply: Value = serde_json::from_slice(&body).expect("the reply is JSON");
    assert!(
        reply.get("error").is_none(),
        "the loopback call must pass the gate: {reply}"
    );
    assert_eq!(reply["result"]["Name"], json!("Top pick"));
    // One of the seven, from the same untrusted caller: the store is reached,
    // and the empty table answers the empty array.
    let (status, _content_type, body) = call(
        &app,
        untrusted,
        r#"{"jsonrpc":"2.0","id":"1","method":"avatarpicksrequest","params":{"creatorId":"22222222-2222-4222-8222-222222222222"}}"#,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        std::str::from_utf8(&body).expect("text"),
        r#"{"id":"1","jsonrpc":"2.0","result":[]}"#,
        "a handler that does not authorize reaches the store"
    );
    // The boundary for all eighteen, not the two above: every name the
    // connector registers, from both peers. An empty `params` map reaches each
    // handler's own params check, so what the loop tells apart is only the
    // gate in front of it — the eleven answer the gate's refusal from outside
    // and their handler's answer from the loopback, and the seven answer
    // their handler from both.
    let authorizing = [
        "classified_update",
        "classified_delete",
        "picks_update",
        "picks_delete",
        "avatarnotesrequest",
        "avatar_notes_update",
        "avatar_properties_update",
        "avatar_interests_update",
        "user_preferences_request",
        "user_preferences_update",
        "user_data_update",
    ];
    let reaching = [
        "avatarclassifiedsrequest",
        "classifieds_info_query",
        "avatarpicksrequest",
        "pickinforequest",
        "avatar_properties_request",
        "image_assets_request",
        "user_data_request",
    ];
    for name in authorizing {
        let request = format!(r#"{{"jsonrpc":"2.0","id":"1","method":"{name}","params":{{}}}}"#);
        let (status, _content_type, body) = call(&app, untrusted, &request).await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(
            std::str::from_utf8(&body).expect("text"),
            r#"{"id":"1","jsonrpc":"2.0","error":{"code":-32601,"message":"Method not found"}}"#,
            "{name} from outside the trust list"
        );
        let (status, _content_type, body) = call(&app, loopback, &request).await;
        assert_eq!(status, 200, "{name}");
        let reply: Value = serde_json::from_slice(&body).expect("the reply is JSON");
        assert_ne!(
            reply["error"]["code"].as_i64(),
            Some(-32601),
            "{name} from the loopback must reach its handler: {reply}"
        );
    }
    for name in reaching {
        let request = format!(r#"{{"jsonrpc":"2.0","id":"1","method":"{name}","params":{{}}}}"#);
        let (status, _content_type, from_outside) = call(&app, untrusted, &request).await;
        assert_eq!(status, 200, "{name}");
        let reply: Value = serde_json::from_slice(&from_outside).expect("the reply is JSON");
        assert_ne!(
            reply["error"]["code"].as_i64(),
            Some(-32601),
            "{name} does not authorize, so no gate can refuse it: {reply}"
        );
        let (status, _content_type, from_loopback) = call(&app, loopback, &request).await;
        assert_eq!(status, 200, "{name}");
        assert_eq!(
            from_outside, from_loopback,
            "{name} answers both peers alike: no trust gate stands in front"
        );
    }
    accounts_closer.close().await;
    closer.close().await;
    dir.assert_removed();
}

/// The two caller keys the dispatch places are **replaced**, not added to: a
/// body that carries `__opensim_remote_address` or `__opensim_llhttprequest`
/// itself does not get to answer with the value it carried. The first-pass
/// review's check 4 named the gap — every witness before this round built a body
/// omitting both keys, so nothing proved the dispatch's `insert`
/// (`wire/rpc.rs` 316-317, where `BaseHttpServer.cs` 1459-1460 places them)
/// overwrote a client-supplied entry rather than leaving a second one a `get`
/// would answer. An appending ordered map would have let any caller forge the
/// address and pass all eleven gates, so the three bodies below are the ones
/// that tell the two apart.
///
/// The recording measures the replacement at the pin, from the loopback the
/// trust list answers without a settings entry, and each body's two possible
/// answers differ:
///
/// * a body carrying `__opensim_llhttprequest: true` with **no** shard header
///   reaches its handler — the dispatch's `false` (1460) won, where the body's
///   `true` would have answered `-32601` as the capture's four shard steps record;
/// * a body carrying `__opensim_remote_address: "10.1.2.3"` reaches its handler —
///   the dispatch's `127.0.0.1` (1459, `request.RemoteIPEndPoint.Address`) won,
///   where the body's untrusted address would have answered `-32601`;
/// * a body carrying a loopback address **and** `__opensim_llhttprequest: false`,
///   posted with the shard header, is refused — the header's `true` won.
///
/// The untrusted half posts the same three bodies from `10.1.2.3`, the third
/// without its header so the refusal comes from the address arm. The pin cannot
/// be reached from a non-loopback peer by a recording that stays the same on
/// every machine — its trust list answers loopback whatever the settings hold
/// (`ControlPlaneAccess.cs` 139) — so those three answers rest on what the
/// recording measured plus the two lines that produce the value: 1459-1460 read
/// the socket's remote endpoint and the shard header and never the body, and the
/// refusal of an address outside the list is measured by the capture's own shard
/// steps and by the eighteen-name loop above. The sharp case is the third body
/// from outside: it claims `127.0.0.1` in its own params and is refused, because
/// the address the gate reads is the peer's.
#[tokio::test]
async fn a_forged_caller_key_is_replaced_by_the_dispatch() {
    let (dir, http) = fresh("ferroan-profiles-forged").await;
    let closer = http.closer().expect("the profiles pool");
    let accounts_closer = http.accounts_closer().expect("the account pool");
    let app = http.into_router();
    let loopback = SocketAddr::from(([127, 0, 0, 1], 8080));
    let untrusted = SocketAddr::from(([10, 1, 2, 3], 51234));
    let capture = trust_capture();
    for label in [
        "forged shard marker, no shard header",
        "forged untrusted address",
        "forged loopback address and false marker",
    ] {
        let step = recorded_step(&capture, label);
        let body = step["body"].as_str().expect("body");
        // The body really does carry the key it is named for, so the comparison
        // below cannot pass on a body the gate never had to judge.
        match label {
            "forged shard marker, no shard header" => {
                assert!(body.contains(r#""__opensim_llhttprequest":true"#), "{body}");
                assert!(!body.contains("__opensim_remote_address"), "{body}");
            }
            "forged untrusted address" => {
                assert!(
                    body.contains(r#""__opensim_remote_address":"10.1.2.3""#),
                    "{body}"
                );
                assert!(!body.contains("__opensim_llhttprequest"), "{body}");
            }
            "forged loopback address and false marker" => {
                assert!(
                    body.contains(r#""__opensim_remote_address":"127.0.0.1""#),
                    "{body}"
                );
                assert!(
                    body.contains(r#""__opensim_llhttprequest":false"#),
                    "{body}"
                );
            }
            other => panic!("the loop names a step this test does not describe: {other}"),
        }
        let (status, content_type, reply) = call_shard(
            &app,
            loopback,
            body,
            step["shard"].as_bool().expect("shard"),
        )
        .await;
        let context = format!("{label}: ");
        assert_eq!(
            status,
            step["status"].as_u64().expect("status") as u16,
            "{context}status"
        );
        assert_eq!(
            content_type,
            step["contentType"].as_str().expect("contentType"),
            "{context}content type"
        );
        assert_eq!(
            hex(&reply),
            step["reply"].as_str().expect("reply"),
            "{context}reply"
        );
        // The same body from outside the trust list: the gate reads the peer's
        // address, which the list does not answer, however the body describes
        // the caller.
        let (status, _content_type, reply) = call_shard(&app, untrusted, body, false).await;
        assert_eq!(status, 200, "{context}status from outside");
        assert_eq!(
            std::str::from_utf8(&reply).expect("text"),
            r#"{"id":"1","jsonrpc":"2.0","error":{"code":-32601,"message":"Method not found"}}"#,
            "{context}a body's own caller keys do not answer from outside the trust list"
        );
    }
    accounts_closer.close().await;
    closer.close().await;
    dir.assert_removed();
}

/// The five strict-constructor sites' refusals, recorded at the pin: each site
/// reads its key with `new UUID(request["<key>"].AsString())`
/// (`UserProfilesHandlers.cs` 88, 145, 199, 277 and 499 at Pin10), an absent
/// member reads as the empty string `AsString` gives and the constructor
/// refuses it with its own `Invalid UUID` message — the `uuid_text` array's
/// `""` and `"not-a-uuid"` rows of `fixtures/profiles/scalars.json` record
/// that verdict — and the server's catch (`BaseHttpServer.cs` 1471-1477) wraps
/// the throw in the `-32604` envelope. The trust recording carries the whole
/// envelope the pin answers, and the replay below compares it byte for byte,
/// so a handler wired with the `TryGetValue` form (an absent key would reach
/// the store instead of being refused), one refusing with another code or
/// text, and the `-32600` the params check answers all fail here. What the key
/// each site reads is, and what a valid key answers, are the capture's own:
/// its steps drive all five with their key present and are replayed byte for
/// byte by the test above, which is what tells a wrong key apart from this
/// one — a site reading another key answers `-32604` on a body the recording
/// carries a success for.
#[tokio::test]
async fn a_strict_uuid_site_answers_the_recorded_refusal() {
    let (dir, http) = fresh("ferroan-profiles-strict-uuid").await;
    let closer = http.closer().expect("the profiles pool");
    let accounts_closer = http.accounts_closer().expect("the account pool");
    let app = http.into_router();
    let peer = SocketAddr::from(([127, 0, 0, 1], 8080));
    let capture = trust_capture();
    let mut driven = 0;
    for (label, key, absent) in [
        (
            "strict uuid avatarclassifiedsrequest creatorId missing",
            "creatorId",
            true,
        ),
        (
            "strict uuid classified_delete classifiedId missing",
            "classifiedId",
            true,
        ),
        (
            "strict uuid avatarpicksrequest creatorId missing",
            "creatorId",
            true,
        ),
        ("strict uuid picks_delete pickId missing", "pickId", true),
        (
            "strict uuid image_assets_request avatarId missing",
            "avatarId",
            true,
        ),
        (
            "strict uuid avatarclassifiedsrequest creatorId not a uuid",
            "creatorId",
            false,
        ),
    ] {
        let step = recorded_step(&capture, label);
        let body = step["body"].as_str().expect("body");
        // The body really does carry the shape its label names — an empty
        // params map for the absent cases and the text for the invalid one —
        // so the comparison below cannot pass on a body the site never judged.
        let request: Value = serde_json::from_str(body).expect("the body is JSON");
        let params = request["params"].as_object().expect("params is a map");
        if absent {
            assert!(params.is_empty(), "{label}: the body is not absent: {body}");
        } else {
            assert_eq!(
                params.get(key),
                Some(&json!("not-a-uuid")),
                "{label}: the body does not carry the text: {body}"
            );
        }
        let (status, content_type, reply) = call(&app, peer, body).await;
        let context = format!("{label}: ");
        assert_eq!(
            status,
            step["status"].as_u64().expect("status") as u16,
            "{context}status"
        );
        assert_eq!(
            content_type,
            step["contentType"].as_str().expect("contentType"),
            "{context}content type"
        );
        assert_eq!(
            hex(&reply),
            step["reply"].as_str().expect("reply"),
            "{context}reply"
        );
        driven += 1;
    }
    assert_eq!(driven, 6, "every recorded strict-uuid step was driven");
    accounts_closer.close().await;
    closer.close().await;
    dir.assert_removed();
}

/// The cast form end-to-end: a `params` that is present but not a map reaches
/// the ten `ContainsKey` handlers' hard cast, and the reply is the whole
/// `-32604` envelope the pin's own server answers — `fixtures/profiles/trust.json`
/// records each of the six `cast_errors` bodies (`fixtures/profiles/scalars.json`,
/// the same literals) posted to `classified_delete` through the enabled
/// connector, and this test replays the recorded steps byte for byte: status,
/// content type and reply exact. The wrapper's wording and its composition are
/// therefore the pin's, not a string this test formats from its own reading of
/// `BaseHttpServer.cs` 1471-1477, and each recorded reply is also checked to
/// carry the `InvalidCastException` text the scalars record measured, so the
/// two records cannot drift apart. The UUID form and the accepted map are not
/// bodies; the arm loop in `handlers.rs` drives those two. The TryGetValue
/// form beside it answers the ParseError the capture's step 18 records, so the
/// two params-check forms are witnessed side by side.
#[tokio::test]
async fn a_non_map_params_answers_the_cast_text_the_record_carries() {
    let (dir, http) = fresh("ferroan-profiles-cast").await;
    let closer = http.closer().expect("the profiles pool");
    let accounts_closer = http.accounts_closer().expect("the account pool");
    let app = http.into_router();
    let peer = SocketAddr::from(([127, 0, 0, 1], 8080));
    let scalars = scalars();
    let trust = trust_capture();
    let rows = scalars["cast_errors"]
        .as_array()
        .expect("cast_errors is an array");
    let mut driven = 0;
    for row in rows {
        let label = row["label"].as_str().expect("label");
        // The rows without a literal are the UUID form and the accepted map.
        let Some(literal) = row["params_literal"].as_str() else {
            continue;
        };
        // The trust recording carries this same body — the row's own literal
        // inside the envelope, posted to the pin's real server — and the whole
        // `-32604` reply the pin's server answered it.
        let step = recorded_step(&trust, &format!("cast params {label}"));
        let body = step["body"].as_str().expect("body");
        // The body really does carry the row's literal as its `params`, so the
        // comparison below cannot pass on a body the cast never saw.
        assert!(
            body.contains(&format!(r#""params":{literal}"#)),
            "{label}: the recorded body does not carry the scalars literal: {body}"
        );
        let (status, content_type, reply) = call(&app, peer, body).await;
        let context = format!("{label}: ");
        assert_eq!(
            status,
            step["status"].as_u64().expect("status") as u16,
            "{context}status"
        );
        assert_eq!(
            content_type,
            step["contentType"].as_str().expect("contentType"),
            "{context}content type"
        );
        assert_eq!(
            hex(&reply),
            step["reply"].as_str().expect("reply"),
            "{context}reply"
        );
        // The pin's reply carries the cast text the scalars record measured,
        // so the two records cannot drift apart.
        let text = std::str::from_utf8(&reply).expect("text");
        assert!(
            text.contains(row["message"].as_str().expect("message")),
            "{label}: the recorded reply does not carry the cast text: {text}"
        );
        driven += 1;
    }
    assert_eq!(driven, 6, "every body the record carries was driven");
    // The TryGetValue form: the capture's own step, replayed through the same
    // router, replies byte for byte as recorded.
    let fixture = capture();
    let step = fixture["steps"]
        .as_array()
        .expect("steps is an array")
        .iter()
        .find(|step| step["label"].as_str() == Some("picks_update params array"))
        .expect("the capture carries the step");
    let (status, _content_type, body) =
        call(&app, peer, step["body"].as_str().expect("body")).await;
    assert_eq!(status, 200);
    assert_eq!(
        hex(&body),
        step["reply"].as_str().expect("reply"),
        "the TryGetValue form answers the ParseError the capture records"
    );
    accounts_closer.close().await;
    closer.close().await;
    dir.assert_removed();
}

/// A provider this build does not open degrades the way the pin's null account
/// service degrades (UserProfilesService.cs 162-189): the connector opens, the
/// methods that never touch the account service answer as they always do, and
/// the preference methods answer the settings-error string the pin's type
/// check answers — false with no result, which the handler answers `-32604`.
/// The pin opens working MySQL and PostgreSQL stores here; P1.A1 (#59) owns
/// them and docs/found/Q34e.md records the divergence.
#[tokio::test]
async fn a_mysql_account_provider_degrades_to_the_settings_error() {
    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-mysql");
    let profiles_db = dir.path().join("UserProfiles.db");
    std::fs::copy(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/db/sqlite/UserProfiles.db"),
        &profiles_db,
    )
    .unwrap();
    // The account file is never created: the provider is not SQLite, so the
    // open stops before it reads a connection string.
    let config = config_with_accounts(
        &profiles_db,
        &dir.path().join("UserAccount.db"),
        "OpenSim.Data.MySQL.dll:MySqlUserAccountData",
    );
    let http = ProfilesHttp::open(&config)
        .await
        .expect("the connector opens");
    assert!(
        http.accounts_closer().is_none(),
        "no account pool is opened"
    );
    let closer = http.closer().expect("the profiles pool");
    let app = http.into_router();
    let peer = SocketAddr::from(([127, 0, 0, 1], 8080));
    let (status, _content_type, body) = call(
        &app,
        peer,
        r#"{"jsonrpc":"2.0","id":"1","method":"avatarpicksrequest","params":{"creatorId":"22222222-2222-4222-8222-222222222222"}}"#,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        std::str::from_utf8(&body).expect("text"),
        r#"{"id":"1","jsonrpc":"2.0","result":[]}"#,
        "a method that never touches the account service still answers"
    );
    let (status, _content_type, body) = call(
        &app,
        peer,
        r#"{"jsonrpc":"2.0","id":"1","method":"user_preferences_update","params":{}}"#,
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        std::str::from_utf8(&body).expect("text"),
        r#"{"id":"1","jsonrpc":"2.0","error":{"code":-32604,"message":"UserAccountService settings error in UserProfileService!"}}"#,
        "the preference method answers the pin's settings-error string"
    );
    closer.close().await;
    dir.assert_removed();
}

/// The route's own bound: a body past the wire layer's cap stops the read, and
/// the refusal the layer answers for an over-cap body is the 500 with no body
/// and the pin's default content type — the shape the capture's two 500 steps
/// record. The second half witnesses the read's error split: a body whose
/// stream fails before the cap is reached — the shape an aborted client
/// leaves — gets the same 500 with no body but reports no limit hit, because
/// the bound was never crossed, and the readout stays true to the bound it
/// guards. The two halves share this test so the counter deltas are read in
/// one window, and no other test in this binary posts a body that can trip
/// the bound; under the conflation this fix removed, the aborted stream
/// reported a hit here and this test fails.
#[tokio::test]
async fn a_body_past_the_cap_is_refused_with_the_500() {
    let (dir, http) = fresh("ferroan-profiles-oversize").await;
    let closer = http.closer().expect("the profiles pool");
    let accounts_closer = http.accounts_closer().expect("the account pool");
    let app = http.into_router();
    let peer = SocketAddr::from(([127, 0, 0, 1], 8080));
    let before = refuse_count(ferroan_diag::PROFILES_RPC_BYTES);
    let (status, content_type, body) = call(&app, peer, &"x".repeat(MAX_RPC_BODY_BYTES + 1)).await;
    assert_eq!(status, 500);
    assert_eq!(content_type, "text/html; charset=UTF-8");
    assert!(body.is_empty(), "the 500 carries no body");
    assert_eq!(
        refuse_count(ferroan_diag::PROFILES_RPC_BYTES),
        before + 1,
        "the capped read reports the hit once through ferroan-diag"
    );
    let (status, content_type, body) = call_body(&app, peer, aborted_body(), false).await;
    assert_eq!(status, 500);
    assert_eq!(content_type, "text/html; charset=UTF-8");
    assert!(body.is_empty(), "the 500 carries no body");
    assert_eq!(
        refuse_count(ferroan_diag::PROFILES_RPC_BYTES),
        before + 1,
        "a transport error reports no limit hit: the bound was never crossed"
    );
    accounts_closer.close().await;
    closer.close().await;
    dir.assert_removed();
}

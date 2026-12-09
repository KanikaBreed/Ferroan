// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Cross-read `AgentPrefs` with the pinned plugins.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use ferroan_db::{Backend, Pool};
use uuid::Uuid;

use super::model::AgentPrefs;
use super::store::AgentPrefsStore;

static MYSQL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static POSTGRES: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const ALICE: &str = "44444444-4444-4444-8444-444444444444";
const BOB: &str = "55555555-5555-4555-8555-555555555555";

#[test]
fn realm_is_one_identifier() {
    assert!(crate::sql_ident("AgentPrefs"));
    assert!(!crate::sql_ident("Agent Prefs"));
    assert!(!crate::sql_ident(""));
    assert!(!crate::sql_ident(&"A".repeat(65)));
}

#[tokio::test]
async fn agentprefs_plugins_cross_read() {
    let Ok(oracle) = std::env::var("FERROAN_AGENTPREFS_ORACLE") else {
        eprintln!("FERROAN_AGENTPREFS_ORACLE is unset; agent preferences cross-read was not run");
        return;
    };
    if oracle.is_empty() || std::env::var("FERROAN_AGENTPREFS_CROSS").ok().as_deref() != Some("1") {
        eprintln!("FERROAN_AGENTPREFS_CROSS is unset; agent preferences cross-read was not run");
        return;
    }
    let (_dir, store, path) = open_sqlite().await;
    let ado = format!("Data Source={};Version=3;Pooling=False;", path.display());
    cross_one(store, &oracle, "sqlite", &ado, Some(path)).await;

    if let Ok(ado) = std::env::var("FERROAN_AGENTPREFS_ADO_MYSQL") {
        if let Some(store) = open_url("FERROAN_MYSQL_URL", Backend::Mysql, "MySQL").await {
            let _guard = MYSQL.lock().await;
            cross_one(store, &oracle, "mysql", &ado, None).await;
        }
    } else {
        eprintln!("FERROAN_AGENTPREFS_ADO_MYSQL is unset; MySQL cross-read was not run");
    }
    if let Ok(ado) = std::env::var("FERROAN_AGENTPREFS_ADO_POSTGRES") {
        if let Some(store) = open_url("FERROAN_POSTGRES_URL", Backend::Postgres, "PostgreSQL").await
        {
            let _guard = POSTGRES.lock().await;
            cross_one(store, &oracle, "postgres", &ado, None).await;
        }
    } else {
        eprintln!("FERROAN_AGENTPREFS_ADO_POSTGRES is unset; PostgreSQL cross-read was not run");
    }
}

async fn cross_one(
    store: AgentPrefsStore,
    oracle: &str,
    backend: &str,
    ado: &str,
    sqlite_path: Option<std::path::PathBuf>,
) {
    store.delete_principal(ALICE).await.unwrap();
    store.delete_principal(BOB).await.unwrap();
    let written = sample(ALICE, "1");
    assert!(store.store(&written).await.unwrap());
    let backend_kind = store.backend();
    store.close().await;
    let from_csharp = csharp_get(oracle, backend, ado, ALICE);
    let store = if let Some(path) = sqlite_path.as_deref() {
        open_sqlite_at(path).await
    } else {
        open_url(
            match backend_kind {
                Backend::Mysql => "FERROAN_MYSQL_URL",
                Backend::Postgres => "FERROAN_POSTGRES_URL",
                Backend::Sqlite => unreachable!(),
            },
            backend_kind,
            backend,
        )
        .await
        .unwrap()
    };
    let rust = store.get_prefs(ALICE).await.unwrap().unwrap();
    assert_eq!(rust, from_csharp, "{backend} rust write");
    assert_eq!(rust, expect_after_one(backend, ALICE));
    let missing = csharp_get_found(oracle, backend, ado, BOB);
    assert!(!missing);
    // MySQL rejects the text "true" for a TINYINT boolean. SQLite stores it
    // as text and reads True. PostgreSQL stores it only when the text is
    // exactly "true".
    if backend == "mysql" {
        let rejected = csharp(
            oracle,
            backend,
            ado,
            "store",
            sample_json(&sample(BOB, "true")),
        );
        assert_eq!(rejected["stored"], false, "mysql rejects true");
    }
    let flag = if backend == "mysql" { "0" } else { "true" };
    csharp_store(oracle, backend, ado, &sample(BOB, flag));
    let rust_bob = store.get_prefs(BOB).await.unwrap().unwrap();
    let csharp_bob = csharp_get(oracle, backend, ado, BOB);
    assert_eq!(rust_bob, csharp_bob, "{backend} csharp write");
    assert_eq!(rust_bob, expect_after_plugin_write(backend, BOB));
    store.delete_principal(ALICE).await.unwrap();
    store.delete_principal(BOB).await.unwrap();
    store.close().await;
}

fn sample(principal: &str, visible: &str) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("PrincipalID".to_string(), principal.to_string()),
        ("AccessPrefs".to_string(), "A".to_string()),
        ("HoverHeight".to_string(), "1.25".to_string()),
        ("Language".to_string(), "fr".to_string()),
        ("LanguageIsPublic".to_string(), visible.to_string()),
        ("PermEveryone".to_string(), "7".to_string()),
        ("PermGroup".to_string(), "2".to_string()),
        ("PermNextOwner".to_string(), "4".to_string()),
    ])
}

fn expect_after_one(backend: &str, principal: &str) -> BTreeMap<String, String> {
    let (access, language, visible) = match backend {
        "postgres" => ("A ", "fr   ", "False"),
        _ => ("A", "fr", "True"),
    };
    row(principal, access, "1.25", language, visible)
}

fn expect_after_plugin_write(backend: &str, principal: &str) -> BTreeMap<String, String> {
    let (access, language, visible) = match backend {
        "postgres" => ("A ", "fr   ", "True"),
        "mysql" => ("A", "fr", "False"),
        _ => ("A", "fr", "True"),
    };
    row(principal, access, "1.25", language, visible)
}

fn sample_json(data: &BTreeMap<String, String>) -> serde_json::Value {
    serde_json::json!({
        "PrincipalID": data["PrincipalID"],
        "AccessPrefs": data["AccessPrefs"],
        "HoverHeight": data["HoverHeight"],
        "Language": data["Language"],
        "LanguageIsPublic": data["LanguageIsPublic"],
        "PermEveryone": data["PermEveryone"],
        "PermGroup": data["PermGroup"],
        "PermNextOwner": data["PermNextOwner"],
    })
}

fn row(
    principal: &str,
    access: &str,
    hover: &str,
    language: &str,
    visible: &str,
) -> BTreeMap<String, String> {
    BTreeMap::from([
        ("AccessPrefs".to_string(), access.to_string()),
        ("HoverHeight".to_string(), hover.to_string()),
        ("Language".to_string(), language.to_string()),
        ("LanguageIsPublic".to_string(), visible.to_string()),
        ("PermEveryone".to_string(), "7".to_string()),
        ("PermGroup".to_string(), "2".to_string()),
        ("PermNextOwner".to_string(), "4".to_string()),
        ("PrincipalID".to_string(), principal.to_string()),
    ])
}

// The guard is the first element of the tuple: tests destructure it first,
// and locals drop in reverse declaration order, so the guard outlives the
// store and its connection pool and removes the folder only after the
// database handles are closed.
async fn open_sqlite() -> (
    ferroan_testkit::TempDir,
    AgentPrefsStore,
    std::path::PathBuf,
) {
    let dir = ferroan_testkit::TempDir::new("ferroan-agentprefs-cross");
    let path = dir.path().join("AgentPrefs.db");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/AgentPrefs.db");
    std::fs::copy(&source, &path).unwrap();
    let store = open_sqlite_at(&path).await;
    (dir, store, path)
}

async fn open_sqlite_at(path: &std::path::Path) -> AgentPrefsStore {
    let pool = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3;", path.display()),
        &["AgentPrefs"],
    )
    .await
    .unwrap();
    AgentPrefsStore::new(pool, "AgentPrefs").unwrap()
}

async fn open_url(var: &str, _backend: Backend, label: &str) -> Option<AgentPrefsStore> {
    let Ok(url) = std::env::var(var) else {
        eprintln!("{var} is unset; {label} agent preferences store was not run");
        return None;
    };
    let pool = Pool::connect_sqlx_url(&url).await.unwrap();
    pool.require_stores(&["AgentPrefs"]).await.unwrap();
    Some(AgentPrefsStore::new(pool, "AgentPrefs").unwrap())
}

fn csharp_get(oracle: &str, backend: &str, ado: &str, principal: &str) -> BTreeMap<String, String> {
    let value = csharp(
        oracle,
        backend,
        ado,
        "get",
        serde_json::json!({ "principal": principal }),
    );
    assert_eq!(value["found"], true, "{backend} {principal}");
    value["data"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, item)| (key.clone(), item.as_str().unwrap().to_string()))
        .collect()
}

fn csharp_get_found(oracle: &str, backend: &str, ado: &str, principal: &str) -> bool {
    let value = csharp(
        oracle,
        backend,
        ado,
        "get",
        serde_json::json!({ "principal": principal }),
    );
    value["found"].as_bool().unwrap()
}

fn csharp_store(oracle: &str, backend: &str, ado: &str, data: &BTreeMap<String, String>) {
    let value = csharp(oracle, backend, ado, "store", sample_json(data));
    assert_eq!(value["stored"], true, "{backend}");
}

fn csharp(
    oracle: &str,
    backend: &str,
    ado: &str,
    op: &str,
    body: serde_json::Value,
) -> serde_json::Value {
    let mut child = std::process::Command::new("dotnet")
        .arg(oracle)
        .arg(op)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("MSBUILDDISABLENODEREUSE", "1")
        .env("FERROAN_AGENTPREFS_BACKEND", backend)
        .env("FERROAN_AGENTPREFS_ADO", ado)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    serde_json::to_writer(child.stdin.take().unwrap(), &body).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{op} {backend}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8_lossy(&output.stdout);
    let line = text
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap();
    serde_json::from_str(line).unwrap()
}

#[test]
fn service_strings_round_trip_in_memory() {
    let id = Uuid::parse_str(ALICE).unwrap();
    let mut prefs = AgentPrefs::new(id);
    prefs.access_prefs = "A".to_string();
    prefs.hover_height = 1.25;
    prefs.language = "fr".to_string();
    prefs.language_is_public = true;
    prefs.perm_everyone = 7;
    prefs.perm_group = 2;
    prefs.perm_next_owner = 4;
    let stored = prefs.to_stored();
    assert_eq!(stored["LanguageIsPublic"], "1");
    assert_eq!(stored["HoverHeight"], "1.25");
    let parsed = AgentPrefs::from_data(&BTreeMap::from([
        ("PrincipalID".to_string(), id.to_string()),
        ("AccessPrefs".to_string(), "A".to_string()),
        ("HoverHeight".to_string(), "1.25".to_string()),
        ("Language".to_string(), "fr".to_string()),
        ("LanguageIsPublic".to_string(), "True".to_string()),
        ("PermEveryone".to_string(), "7".to_string()),
        ("PermGroup".to_string(), "2".to_string()),
        ("PermNextOwner".to_string(), "4".to_string()),
    ]))
    .unwrap();
    assert_eq!(parsed.to_pairs()[4].1, "True");
    assert!(parsed.language_is_public);
}

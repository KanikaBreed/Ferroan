// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The MySQL half of the inventory store: the two-way cross-read against the
//! pinned `MySQLXInventoryData`, and the answers that differ from SQLite or
//! from the store's own SQLite tests.
//!
//! `cargo xtask inventory cross mysql` runs this against the shared MySQL
//! server the other cross-reads use, with `FERROAN_INVENTORY_ORACLE` and
//! `FERROAN_INVENTORY_MYSQL_CROSS=1` set; it skips with a printed reason when
//! that command has not run it. The rows are scoped to the test's own agents:
//! the cleanup deletes exactly those rows before and after the phases, and
//! the run compares both tables' counts around itself, so it neither leaves
//! its rows behind nor touches a row another writer owns, and the shared
//! server is provably left as found. The expectations are the ones
//! `Source/OpenSim.Data.MySQL/MySQLXInventoryData.cs` and
//! `Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs` produce at Pin10
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`, plus the probes recorded in
//! `docs/found/Q28b.md`: the bit test on `flags`, the `bit_or` aggregate's
//! answers, the matched-row move, the swallowed write error, and the uuid
//! spellings the fixture schema's `varchar(36)` and `char(36)` columns can
//! hold.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use uuid::Uuid;

use super::BOUNDS_SERIAL;
use super::model::{Folder, Item};
use super::store::{InventoryStore, StoreError};

const AGENT: &str = "11111111-1111-4111-8111-111111111111";
const OTHER: &str = "22222222-2222-4222-8222-222222222222";
const ROOT: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const CHILD: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const MISSING: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const ZERO: &str = "00000000-0000-0000-0000-000000000000";
const ASSET: &str = "2a4880b6-b7a3-690a-2049-bfbe38eafb9f";
const OTHER_ASSET: &str = "99999999-9999-4999-8999-999999999999";
/// The gesture with `flags` 1, active on both backends.
const GESTURE: &str = "11111111-2222-4222-8222-222222222201";
/// The gesture with `flags` 3: `flags & 1` answers it on MySQL, `flags = 1`
/// does not on SQLite. This is the bit test's one observable row.
const GESTURE_ODD: &str = "11111111-2222-4222-8222-222222222202";
/// The gesture with `flags` 2: no test on either backend answers it.
const GESTURE_EVEN: &str = "11111111-2222-4222-8222-222222222203";
const ITEM_ONE: &str = "11111111-2222-4222-8222-222222222204";
const ITEM_TWO: &str = "11111111-2222-4222-8222-222222222205";
const PIN_ROOT: &str = "deadbeef-dead-4ead-8ead-deadbeefdead";
const PIN_CHILD: &str = "feedface-feed-4ead-8ead-feedfaceface";
const PIN_ITEM: &str = "0badc0de-0bad-4c0d-8c0d-0badc0dec0de";
/// The folder move and delete phase's own subtree. Every row belongs to
/// `AGENT`, no other phase asserts a version on these ids, and the family
/// carries hex letters so the upper-case move spelling is a real one.
const FOLD_SRC: &str = "d3333333-3333-4333-8333-333333333301";
const FOLD_DST: &str = "d3333333-3333-4333-8333-333333333302";
const FOLD_MOV: &str = "d3333333-3333-4333-8333-333333333303";
const FOLD_PINDEL: &str = "d3333333-3333-4333-8333-333333333304";
const FOLD_ARR1: &str = "d3333333-3333-4333-8333-333333333305";
const FOLD_ARR2: &str = "d3333333-3333-4333-8333-333333333306";
/// The agents of the raw rows the phases below seed: no store operation writes
/// a NULL cell, an oversized `new_parent` or a spelling the schema refuses, so
/// each phase's rows stay inside their own agent.
const SPELLING_AGENT: &str = "97979797-4444-4444-8444-444444444444";
const SPELLING_PARENT: &str = "97979797-6666-4666-8666-979797979797";
const PERM_AGENT: &str = "88888888-6666-4666-8666-888888888888";
const PERM_PARENT: &str = "88888888-6666-4666-8666-888888888889";
const NULL_AGENT: &str = "aaaaaaaa-8888-4888-8888-aaaaaaaaaaaa";
const NULL_ITEM: &str = "aaaaaaaa-8888-4888-8888-000000000001";
/// The NULL-integer phase's agent: a raw row whose
/// `inventoryNextPermissions` cell is NULL and every other cell a value the
/// store writes.
const NULL_INT_AGENT: &str = "66666666-9999-4999-8999-666666666666";
const NULL_INT_ITEM: &str = "66666666-9999-4999-8999-666666666601";
/// The char(36) phase's agent: its items hang from this `avatarID` like every
/// other phase's, and its rows carry the `char(36)` uuid cells the connector's
/// two Guid modes answer differently.
const CHAR36_AGENT: &str = "dddddddd-4444-4444-8444-dddddddddddd";
/// A valid dashed `char(36)` parent the phase's control rows carry, and the
/// phase's folder row, found by `agentID`.
const CHAR36_PARENT: &str = "dddddddd-7777-4777-8777-dddddddddddd";
const CHAR36_FOLDER: &str = "dddddddd-5555-4555-8555-dddddddddddd";
/// A valid, non-zero `experienceID`, so the decode's answer is not the zero
/// UUID by default and a wrong decode cannot pass by answering the default.
const CHAR36_EXPERIENCE: &str = "dddddddd-9999-4999-8999-dddddddddddd";
/// The compact 32-hex spelling of `ASSET`, which `omv_uuid` parses and the
/// connector's Guid mode throws on.
const CHAR36_COMPACT: &str = "2a4880b6b7a3690a2049bfbe38eafb9f";
/// The phase's five item rows, by their `inventoryID`s: an invalid `parentFolderID`,
/// an empty `experienceID`, the compact `parentFolderID`, an invalid
/// 36-character `inventoryID`, and the all-valid control.
const CHAR36_ITEMS: [&str; 5] = [
    "dddddddd-6666-4666-8666-000000000001",
    "dddddddd-6666-4666-8666-000000000002",
    "dddddddd-6666-4666-8666-000000000003",
    "zzzzzzzz-zzzz-4zzz-8zzz-zzzzzzzzzzzz",
    "dddddddd-6666-4666-8666-000000000005",
];
/// The agent the row bound's rows hang from, and the shape of those rows: the
/// fixture schema's widest legal text, which is what carries the running total
/// past 64 MiB under the 100,000-row cap. 50 batches of 900 rows are 45,000
/// rows of 1,557 measured bytes — 64 characters of U+4E2D in the name, 128 in
/// the description and 255 in `creatorID`, which are 192, 384 and 765 bytes,
/// with the six uuid columns at 36 each — and 70,065,000 bytes in total, so
/// the read refuses at the 43,102nd row. A measurement of characters rather
/// than bytes would total 663 per row — 29,835,000 across the seed, under the
/// bound — and answer every row.
const BOUND_AGENT: &str = "55555555-4444-4444-8444-444444444444";
const BOUND_BATCHES: i64 = 50;
const BOUND_ROWS_PER_BATCH: i64 = 900;
/// U+4E2D spelled the way the seed spells it: three bytes in UTF-8.
/// `CHAR(20013 USING utf8mb4)` does not spell it here — it answers two
/// characters — and a bare literal would depend on the client connection's
/// charset, so the seed spells the bytes.
const BOUND_FILLER: &str = "CONVERT(UNHEX('E4B8AD') USING utf8mb4)";

// The cross-read and the row bound below take this module's `BOUNDS_SERIAL`,
// whose doc is in `mod.rs`: the cross-read compares both tables' counts around
// itself, and the bound test's 45,000 rows landing between those two reads
// would fail it for a reason that has nothing to do with what it tests. The
// bound test also reports the counters the SQLite bound tests report, so the
// one mutex covers all three.

/// The refusals one limit id has reported, read from the diagnostics counters.
/// `tests.rs` carries the same reader for the SQLite bound tests: the two are
/// sibling `#[cfg(test)]` modules and the metrics line is the only readout
/// `ferroan_diag` offers, so this mirrors it rather than reaching across.
fn limit_hits(id: &str) -> u64 {
    ferroan_diag::metrics()
        .lines()
        .find(|line| {
            line.contains(&format!("limit=\"{id}\"")) && line.contains("action=\"refuse\"")
        })
        .and_then(|line| line.rsplit_once(' '))
        .and_then(|(_, count)| count.parse().ok())
        .unwrap_or(0)
}
/// The agents every row this run writes carries — a folder's `agentID` or an
/// item's `avatarID` — the pin's rows included, which the oracle writes with
/// `AGENT`, the folder Rust replaces, which carries `OTHER`, the char(36)
/// phase's rows, which carry `CHAR36_AGENT`, and the bound test's 45,000 rows,
/// which carry `BOUND_AGENT`. The cleanup
/// deletes exactly these rows before and after the phases, so a run neither
/// leaves its rows behind nor touches a row another writer owns.
const OWNED_AGENTS: [&str; 8] = [
    AGENT,
    OTHER,
    SPELLING_AGENT,
    PERM_AGENT,
    NULL_AGENT,
    NULL_INT_AGENT,
    CHAR36_AGENT,
    BOUND_AGENT,
];

/// A character outside the BMP, two UTF-16 code units.
const STAR: char = '\u{1F600}';
/// What the pin stores for the high half of a pair its cut split (TB82).
const REPLACEMENT: char = '\u{FFFD}';

fn filled(ch: char, units: usize) -> String {
    (0..units).map(|_| ch).collect()
}

fn uuid(text: &str) -> Uuid {
    Uuid::parse_str(text).expect("a uuid")
}

fn folder(id: &str, name: &str, version: i32, parent: &str) -> Folder {
    Folder {
        folder_name: name.to_string(),
        kind: 8,
        version,
        folder_id: uuid(id),
        agent_id: uuid(AGENT),
        parent_folder_id: uuid(parent),
    }
}

fn item(id: &str, parent: &str) -> Item {
    Item {
        asset_id: uuid(ASSET),
        asset_type: 1,
        inventory_name: "item".to_string(),
        inventory_description: "description".to_string(),
        inventory_next_permissions: 0,
        inventory_current_permissions: 0,
        inv_type: 0,
        creator_id: "creator".to_string(),
        inventory_base_permissions: 0,
        inventory_everyone_permissions: 0,
        sale_price: 99,
        sale_type: 0,
        creation_date: 2000,
        group_id: uuid(ZERO),
        group_owned: 0,
        flags: 0,
        inventory_id: uuid(id),
        parent_folder_id: uuid(parent),
        avatar_id: uuid(AGENT),
        inventory_group_permissions: 0,
        experience_id: uuid(ZERO),
    }
}

/// One folder row, or a panic naming how many came back.
async fn one_folder(store: &InventoryStore, field: &str, val: &str) -> Folder {
    let rows = store
        .get_folders(&[field], &[val])
        .await
        .expect("get folders");
    assert_eq!(rows.len(), 1, "{field} = {val} matched {}", rows.len());
    rows.into_iter().next().expect("one row")
}

async fn one_item(store: &InventoryStore, field: &str, val: &str) -> Item {
    let rows = store.get_items(&[field], &[val]).await.expect("get items");
    assert_eq!(rows.len(), 1, "{field} = {val} matched {}", rows.len());
    rows.into_iter().next().expect("one row")
}

async fn version(store: &InventoryStore, id: &str) -> i32 {
    let rows = store
        .get_folders(&["folderID"], &[id])
        .await
        .expect("version");
    match rows.first() {
        Some(row) => row.version,
        None => -1,
    }
}

fn folder_json(row: &Folder) -> Value {
    json!({
        "folderName": row.folder_name,
        "type": row.kind,
        "version": row.version,
        "folderID": row.folder_id.to_string(),
        "agentID": row.agent_id.to_string(),
        "parentFolderID": row.parent_folder_id.to_string(),
    })
}

fn item_json(row: &Item) -> Value {
    json!({
        "assetID": row.asset_id.to_string(),
        "assetType": row.asset_type,
        "inventoryName": row.inventory_name,
        "inventoryDescription": row.inventory_description,
        "inventoryNextPermissions": row.inventory_next_permissions,
        "inventoryCurrentPermissions": row.inventory_current_permissions,
        "invType": row.inv_type,
        "creatorID": row.creator_id,
        "inventoryBasePermissions": row.inventory_base_permissions,
        "inventoryEveryOnePermissions": row.inventory_everyone_permissions,
        "salePrice": row.sale_price,
        "saleType": row.sale_type,
        "creationDate": row.creation_date,
        "groupID": row.group_id.to_string(),
        "groupOwned": row.group_owned,
        "flags": row.flags,
        "inventoryID": row.inventory_id.to_string(),
        "avatarID": row.avatar_id.to_string(),
        "parentFolderID": row.parent_folder_id.to_string(),
        "inventoryGroupPermissions": row.inventory_group_permissions,
        "experienceID": row.experience_id.to_string(),
    })
}

/// Compare the pin's rows with Rust's as sets, keyed by `key`: neither engine
/// promises an order, and the SQLite cross-read's order agreement is its own
/// observation, not a guarantee either side keeps.
fn assert_same_rows<T>(pin: &Value, expected: &[T], json_of: fn(&T) -> Value, key: &str) {
    let rows = pin["rows"].as_array().expect("rows");
    assert_eq!(pin["count"], json!(expected.len()), "the row count");
    assert_eq!(rows.len(), expected.len(), "the rows");
    let by_id = rows_by(pin, key);
    for want in expected {
        let want = json_of(want);
        let id = want[key].as_str().expect("the id").to_string();
        let row = by_id
            .get(&id)
            .unwrap_or_else(|| panic!("the pin read no row for {id}"));
        assert_eq!(row, &want, "one row, whichever order each read it in");
    }
}

fn rows_by(reply: &Value, key: &str) -> BTreeMap<String, Value> {
    let mut map = BTreeMap::new();
    for row in reply["rows"].as_array().expect("rows") {
        let id = row[key]
            .as_str()
            .unwrap_or_else(|| panic!("a row without {key}"))
            .to_string();
        let previous = map.insert(id.clone(), row.clone());
        assert!(previous.is_none(), "the pin returned {id} twice");
    }
    map
}

/// A second connection, for the rows the store cannot write: NULL cells, a
/// spelling the column holds, a permission past int32.
async fn raw_pool() -> sqlx::mysql::MySqlPool {
    let url =
        std::env::var("FERROAN_MYSQL_URL").unwrap_or_else(|_| panic!("FERROAN_MYSQL_URL is unset"));
    let pool = ferroan_db::Pool::connect_sqlx_url(&url)
        .await
        .unwrap_or_else(|error| panic!("MySQL connect: {error}"));
    pool.require_stores(&["InventoryStore"])
        .await
        .unwrap_or_else(|error| panic!("MySQL InventoryStore schema: {error}"));
    pool.mysql().cloned().expect("a mysql pool")
}

async fn open_store() -> InventoryStore {
    let url =
        std::env::var("FERROAN_MYSQL_URL").unwrap_or_else(|_| panic!("FERROAN_MYSQL_URL is unset"));
    let pool = ferroan_db::Pool::connect_sqlx_url(&url)
        .await
        .unwrap_or_else(|error| panic!("MySQL connect: {error}"));
    pool.require_stores(&["InventoryStore"])
        .await
        .unwrap_or_else(|error| panic!("MySQL InventoryStore schema: {error}"));
    InventoryStore::open(pool).expect("store")
}

/// Delete the rows this run owns, in both ownership columns. It runs before
/// and after the phases: a crashed earlier run's leftovers of these agents go
/// with it, the run's own rows go with it, and a row another writer owns
/// survives — the shared server the other cross-reads use keeps its data.
async fn cleanup(pool: &sqlx::mysql::MySqlPool) {
    let marks = vec!["?"; OWNED_AGENTS.len()].join(", ");
    let folders_sql = format!("DELETE FROM inventoryfolders WHERE agentID IN ({marks})");
    let mut folders = sqlx::query(&folders_sql);
    for agent in OWNED_AGENTS {
        folders = folders.bind(agent);
    }
    folders.execute(pool).await.expect("cleanup folders");
    let items_sql = format!("DELETE FROM inventoryitems WHERE avatarID IN ({marks})");
    let mut items = sqlx::query(&items_sql);
    for agent in OWNED_AGENTS {
        items = items.bind(agent);
    }
    items.execute(pool).await.expect("cleanup items");
}

/// The row counts of both inventory tables and the counts of the rows this
/// run owns: the run compares them around itself, so the shared server is
/// provably left as found.
async fn counts(pool: &sqlx::mysql::MySqlPool) -> (i64, i64, i64, i64) {
    let marks = vec!["?"; OWNED_AGENTS.len()].join(", ");
    let folders_total = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM inventoryfolders")
        .fetch_one(pool)
        .await
        .expect("count folders");
    let items_total = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM inventoryitems")
        .fetch_one(pool)
        .await
        .expect("count items");
    let owned_sql = format!("SELECT COUNT(*) FROM inventoryfolders WHERE agentID IN ({marks})");
    let mut owned = sqlx::query_scalar::<_, i64>(&owned_sql);
    for agent in OWNED_AGENTS {
        owned = owned.bind(agent);
    }
    let owned_folders = owned.fetch_one(pool).await.expect("owned folders");
    let owned_items_sql =
        format!("SELECT COUNT(*) FROM inventoryitems WHERE avatarID IN ({marks})");
    let mut owned = sqlx::query_scalar::<_, i64>(&owned_items_sql);
    for agent in OWNED_AGENTS {
        owned = owned.bind(agent);
    }
    let owned_items = owned.fetch_one(pool).await.expect("owned items");
    (folders_total, items_total, owned_folders, owned_items)
}

/// One raw item row whose `assetID` and `groupID` cells are text or NULL, for
/// the spelling phase. Everything else is a value the store writes too.
async fn seed_spelling_row(
    raw: &sqlx::mysql::MySqlPool,
    id: &str,
    asset_id: Option<&str>,
    group_id: Option<&str>,
) {
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
         creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
         inventoryGroupPermissions, experienceID) \
         VALUES (?, 1, 'n', 'd', 0, 0, 0, 'c', 0, 0, 99, 0, 2000, ?, 0, 0, ?, ?, ?, 0, ?)",
    )
    .bind(asset_id)
    .bind(group_id)
    .bind(id)
    .bind(SPELLING_PARENT)
    .bind(SPELLING_AGENT)
    .bind(ZERO)
    .execute(raw)
    .await
    .expect("seed a raw spelling row");
}

/// One raw item row whose `inventoryCurrentPermissions` is text or NULL, for
/// the `bit_or` phase.
async fn seed_perm_row(raw: &sqlx::mysql::MySqlPool, id: &str, asset_id: &str, perms: Option<i64>) {
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
         creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
         inventoryGroupPermissions, experienceID) \
         VALUES (?, 1, 'n', 'd', 0, ?, 0, 'c', 0, 0, 99, 0, 2000, ?, 0, 0, ?, ?, ?, 0, ?)",
    )
    .bind(asset_id)
    .bind(perms)
    .bind(ZERO)
    .bind(id)
    .bind(PERM_PARENT)
    .bind(PERM_AGENT)
    .bind(ZERO)
    .execute(raw)
    .await
    .expect("seed a raw permission row");
}

/// One raw item row whose `inventoryNextPermissions` cell is NULL and every
/// other cell a value the store writes, for the NULL-integer answer. The NULL-cell row
/// cannot carry this comparison: its NULL text refuses the decode before any
/// integer's answer is observed, so only a row whose text is valid holds the
/// store's own NULL-integer conversion to an answer.
async fn seed_null_int_row(raw: &sqlx::mysql::MySqlPool, id: &str) {
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
         creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
         inventoryGroupPermissions, experienceID) \
         VALUES (?, 1, 'n', 'd', NULL, 0, 0, 'c', 0, 0, 99, 0, 2000, ?, 0, 0, ?, ?, ?, 0, ?)",
    )
    .bind(ASSET)
    .bind(ZERO)
    .bind(id)
    .bind(ROOT)
    .bind(NULL_INT_AGENT)
    .bind(ZERO)
    .execute(raw)
    .await
    .expect("seed the NULL-integer row");
}

/// One raw item row whose `char(36)` uuid cells carry the spellings the
/// char(36) phase varies, for the connector's two Guid modes. `avatarID` — the
/// query's own field — stays the probe agent's valid dashed spelling so both
/// readers find the row, and every column the phase does not vary holds a
/// value the store writes too.
async fn seed_char36_item_row(
    raw: &sqlx::mysql::MySqlPool,
    id: &str,
    parent_folder_id: &str,
    experience_id: &str,
) {
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
         creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
         inventoryGroupPermissions, experienceID) \
         VALUES (?, 1, 'n', 'd', 0, 0, 0, 'c', 0, 0, 99, 0, 2000, ?, 0, 0, ?, ?, ?, 0, ?)",
    )
    .bind(ASSET)
    .bind(ZERO)
    .bind(id)
    .bind(parent_folder_id)
    .bind(CHAR36_AGENT)
    .bind(experience_id)
    .execute(raw)
    .await
    .expect("seed a raw char(36) item row");
}

/// The char(36) phase's folder row, whose `parentFolderID` is the invalid
/// spelling; the pin's folder handler reads the same `char(36)` columns
/// through the same converter.
async fn seed_char36_folder_row(raw: &sqlx::mysql::MySqlPool) {
    sqlx::query(
        "INSERT INTO inventoryfolders (folderName, type, version, folderID, agentID, \
         parentFolderID) VALUES ('char36 probe', 1, 7, ?, ?, 'not-a-uuid')",
    )
    .bind(CHAR36_FOLDER)
    .bind(CHAR36_AGENT)
    .execute(raw)
    .await
    .expect("seed the raw char(36) folder row");
}

/// `cargo xtask inventory cross mysql` runs this. Rust writes rows and the
/// pinned plugin reads them, then the plugin writes and Rust reads, then each
/// reads what the other changed underneath it, and the phases below pin the
/// answers the MySQL backend differs on: the `flags & 1` bit test, the
/// `bit_or` aggregate's NULL and overflow answers, the case-insensitive
/// lookup, the matched-row no-op move, the swallowed write error, the empty
/// field list, and the uuid spellings the columns can hold.
#[tokio::test]
async fn inventory_mysql_plugins_cross_read() {
    let Ok(oracle) = std::env::var("FERROAN_INVENTORY_ORACLE") else {
        eprintln!("FERROAN_INVENTORY_ORACLE is unset; the MySQL inventory cross-read was not run");
        return;
    };
    if oracle.is_empty()
        || std::env::var("FERROAN_INVENTORY_MYSQL_CROSS")
            .ok()
            .as_deref()
            != Some("1")
    {
        eprintln!(
            "FERROAN_INVENTORY_MYSQL_CROSS is unset; the MySQL inventory cross-read was not run"
        );
        return;
    }
    let Ok(ado) = std::env::var("FERROAN_INVENTORY_ADO_MYSQL") else {
        eprintln!(
            "FERROAN_INVENTORY_ADO_MYSQL is unset; the MySQL inventory cross-read was not run"
        );
        return;
    };

    // The bound test below seeds 45,000 rows on the same server, and this run
    // compares both tables' counts around itself, so the two never run at once.
    let _serial = BOUNDS_SERIAL.lock().await;
    let raw = raw_pool().await;
    let (before_folders, before_items, before_owned_folders, before_owned_items) =
        counts(&raw).await;
    cleanup(&raw).await;

    // Rust writes, the pin reads. The version arithmetic: ROOT gains one per
    // store under it (the child folder and the three gestures) and CHILD one
    // per item stored under it.
    let store = open_store().await;
    assert!(
        store
            .store_folder(&folder(ROOT, "Rust Root", 0, MISSING))
            .await
            .expect("the rust root")
    );
    assert!(
        store
            .store_folder(&folder(
                CHILD,
                &format!("{}{STAR}", filled('x', 63)),
                0,
                ROOT
            ))
            .await
            .expect("the rust child")
    );
    let mut gesture = item(GESTURE, ROOT);
    gesture.asset_type = 21;
    gesture.flags = 1;
    gesture.inventory_current_permissions = 4;
    gesture.inventory_name = format!("{}{STAR}", filled('n', 63));
    assert!(store.store_item(&gesture).await.expect("the rust gesture"));
    let mut odd = item(GESTURE_ODD, ROOT);
    odd.asset_type = 21;
    odd.flags = 3;
    assert!(store.store_item(&odd).await.expect("the flags-3 gesture"));
    let mut even = item(GESTURE_EVEN, ROOT);
    even.asset_type = 21;
    even.flags = 2;
    assert!(store.store_item(&even).await.expect("the flags-2 gesture"));
    let mut one = item(ITEM_ONE, CHILD);
    one.inventory_current_permissions = 16;
    assert!(store.store_item(&one).await.expect("the rust item"));
    let mut two = item(ITEM_TWO, CHILD);
    two.asset_id = uuid(OTHER_ASSET);
    assert!(store.store_item(&two).await.expect("the other-asset item"));
    assert_eq!(version(&store, ROOT).await, 4, "ROOT after four stores");
    assert_eq!(version(&store, CHILD).await, 2, "CHILD after two items");

    let rust_folders = store
        .get_folders(&["agentID"], &[AGENT])
        .await
        .expect("rust folders");
    let rust_items = store
        .get_items(&["avatarID"], &[AGENT])
        .await
        .expect("rust items");
    let rust_gestures = store
        .get_active_gestures(uuid(AGENT))
        .await
        .expect("rust gestures");
    let rust_permissions = store
        .get_asset_permissions(uuid(AGENT), uuid(ASSET))
        .await
        .expect("rust permissions");
    store.close().await;

    let pin_folders = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["agentID"], "vals": [AGENT]}),
    );
    let pin_items = csharp(
        &oracle,
        &ado,
        "get-items",
        &json!({"fields": ["avatarID"], "vals": [AGENT]}),
    );
    let pin_gestures = csharp(
        &oracle,
        &ado,
        "get-active-gestures",
        &json!({"principal_id": AGENT}),
    );
    let pin_permissions = csharp(
        &oracle,
        &ado,
        "get-asset-permissions",
        &json!({"principal_id": AGENT, "asset_id": ASSET}),
    );
    assert_same_rows(&pin_folders, &rust_folders, folder_json, "folderID");
    assert_same_rows(&pin_items, &rust_items, item_json, "inventoryID");
    assert_same_rows(&pin_gestures, &rust_gestures, item_json, "inventoryID");
    assert_eq!(pin_permissions["permissions"], json!(rust_permissions));
    assert_eq!(rust_permissions, 20, "the bit test's OR: 4 | 16");
    // The bit test itself: `flags & 1` answers the flags-3 gesture and not
    // the flags-2 one, on both readers, and the SQLite backend's `flags = 1`
    // would drop the middle one.
    let gesture_ids: BTreeSet<String> = rust_gestures
        .iter()
        .map(|row| row.inventory_id.to_string())
        .collect();
    assert_eq!(
        gesture_ids,
        BTreeSet::from([GESTURE.to_string(), GESTURE_ODD.to_string()]),
        "the active gestures are the odd-`flags` ones"
    );
    assert_eq!(
        rows_by(&pin_gestures, "inventoryID")
            .keys()
            .cloned()
            .collect::<BTreeSet<String>>(),
        gesture_ids,
        "the pin's bit test answers the same two"
    );
    // The cut Rust made is the cut the pin makes: the same bytes reach the
    // database either way, and the pin reads them back as text.
    assert_eq!(
        rows_by(&pin_folders, "folderID")[CHILD]["folderName"],
        json!(format!("{}{REPLACEMENT}", filled('x', 63))),
        "a folder name past the 64-unit cut"
    );
    assert_eq!(
        rows_by(&pin_items, "inventoryID")[GESTURE]["inventoryName"],
        json!(filled('n', 63)),
        "an item name past the 64-unit cut"
    );
    // The table's collation matches a lookup without case: an uppercase
    // identifier finds the row here, where SQLite's byte comparison finds
    // nothing (the SQLite cross-read asserts the 0).
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-folders",
            &json!({"fields": ["folderID"], "vals": [ROOT.to_uppercase()]})
        )["count"],
        json!(1),
        "the collation matches the uppercase identifier"
    );
    let store = open_store().await;
    let upper = ROOT.to_uppercase();
    assert_eq!(
        store
            .get_folders(&["folderID"], &[upper.as_str()])
            .await
            .expect("the uppercase lookup")
            .len(),
        1,
        "Rust's lookup matches the uppercase identifier too"
    );
    store.close().await;
    // An empty field list answers an empty result on MySQL, whose `Get` and
    // `Delete` return before building a statement, where SQLite's statement is
    // a syntax error and the store refuses the call.
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": [], "vals": []})
        )["count"],
        json!(0),
        "the pin answers an empty field list with no rows"
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "delete-items",
            &json!({"fields": [], "vals": []})
        )["deleted"],
        json!(false),
        "the pin's empty delete answers false"
    );
    let store = open_store().await;
    assert!(
        store
            .get_items(&[], &[])
            .await
            .expect("an empty field list")
            .is_empty(),
        "Rust answers the empty read with no rows"
    );
    assert!(
        !store.delete_items(&[], &[]).await.expect("an empty delete"),
        "Rust answers the empty delete with false"
    );
    store.close().await;

    // The pin writes on top of Rust's rows, then reads them itself.
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "store-folder",
            &json!({"folder": {
                "folderName": format!("{}{STAR}tail", filled('x', 63)),
                "type": 8, "version": 3, "folderID": PIN_ROOT,
                "agentID": AGENT, "parentFolderID": MISSING
            }})
        )["folderName_utf8_hex"],
        json!(format!("{}EFBFBD", hex(&filled('x', 63)))),
        "the pin cut the folder name to 64 units, ending in U+FFFD"
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "store-folder",
            &json!({"folder": {
                "folderName": "Pin Child", "type": 8, "version": 0,
                "folderID": PIN_CHILD, "agentID": AGENT, "parentFolderID": PIN_ROOT
            }})
        )["stored"],
        json!(true)
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "store-item",
            &json!({"item": {
                "assetID": OTHER_ASSET, "assetType": 21,
                "inventoryName": format!("{}{STAR}", filled('n', 63)),
                "inventoryDescription": format!("{}{STAR}", filled('d', 127)),
                "inventoryNextPermissions": 0, "inventoryCurrentPermissions": 16,
                "invType": 0, "creatorID": "pin", "inventoryBasePermissions": 0,
                "inventoryEveryOnePermissions": 0, "salePrice": 7, "saleType": 0,
                "creationDate": 1234, "groupID": ZERO, "groupOwned": 0, "flags": 1,
                "inventoryID": PIN_ITEM, "parentFolderID": PIN_CHILD, "avatarID": AGENT,
                "inventoryGroupPermissions": 0, "experienceID": ZERO
            }})
        )["inventoryDescription_units"],
        json!(127),
        "the pin cut the description to 127 units"
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "move-item",
            &json!({"id": ITEM_ONE, "new_parent": PIN_CHILD})
        )["moved"],
        json!(true),
        "the pin moves an item Rust wrote"
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "move-folder",
            &json!({"id": PIN_CHILD, "new_parent": ROOT})
        )["moved"],
        json!(true)
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "delete-items",
            &json!({"fields": ["avatarID"], "vals": [OTHER]})
        )["deleted"],
        json!(false),
        "the other principal has no items"
    );

    let pin_folders = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["agentID"], "vals": [AGENT]}),
    );
    let pin_items = csharp(
        &oracle,
        &ado,
        "get-items",
        &json!({"fields": ["avatarID"], "vals": [AGENT]}),
    );
    let pin_gestures = csharp(
        &oracle,
        &ado,
        "get-active-gestures",
        &json!({"principal_id": AGENT}),
    );
    let pin_permissions = csharp(
        &oracle,
        &ado,
        "get-asset-permissions",
        &json!({"principal_id": AGENT, "asset_id": OTHER_ASSET}),
    );

    // Rust reads what the pin wrote.
    let store = open_store().await;
    let rust_folders = store
        .get_folders(&["agentID"], &[AGENT])
        .await
        .expect("rust folders");
    let rust_items = store
        .get_items(&["avatarID"], &[AGENT])
        .await
        .expect("rust items");
    let rust_gestures = store
        .get_active_gestures(uuid(AGENT))
        .await
        .expect("rust gestures");
    let rust_permissions = store
        .get_asset_permissions(uuid(AGENT), uuid(OTHER_ASSET))
        .await
        .expect("rust permissions");
    let moved = one_item(&store, "inventoryID", ITEM_ONE).await;
    let pin_root = one_folder(&store, "folderID", PIN_ROOT).await;
    let pin_item = one_item(&store, "inventoryID", PIN_ITEM).await;
    let child_version = version(&store, CHILD).await;
    let root_version = version(&store, ROOT).await;
    let pin_child_version = version(&store, PIN_CHILD).await;
    store.close().await;

    assert_same_rows(&pin_folders, &rust_folders, folder_json, "folderID");
    assert_same_rows(&pin_items, &rust_items, item_json, "inventoryID");
    assert_same_rows(&pin_gestures, &rust_gestures, item_json, "inventoryID");
    assert_eq!(pin_permissions["permissions"], json!(rust_permissions));
    assert_eq!(
        moved.parent_folder_id,
        uuid(PIN_CHILD),
        "the pin's move is stored"
    );
    assert_eq!(
        pin_root.folder_name,
        format!("{}{REPLACEMENT}", filled('x', 63))
    );
    assert_eq!(
        pin_root.version, 5,
        "stored at 3, its parent absent, then the child stored under it and \
         the folder moved out of it"
    );
    assert_eq!(pin_item.inventory_name, filled('n', 63));
    assert_eq!(pin_item.inventory_description, filled('d', 127));
    assert_eq!(pin_item.sale_price, 7);
    assert_eq!(pin_item.creation_date, 1234);
    assert_eq!(pin_item.creator_id, "pin");
    assert_eq!(
        child_version, 3,
        "the two items stored under it and the pin's item move in"
    );
    assert_eq!(
        root_version, 5,
        "Rust's four stores, the pin's move-folder in, and its two no-op \
         moves still to come"
    );
    assert_eq!(
        pin_child_version, 2,
        "the pin's item stored under it and Rust's item move in"
    );

    // Each reads what the other changed underneath it.
    let store = open_store().await;
    let mut replaced = folder(PIN_ROOT, "Rust replaces the pin", 9, MISSING);
    replaced.agent_id = uuid(OTHER);
    assert!(
        store
            .store_folder(&replaced)
            .await
            .expect("replace the pin folder")
    );
    // The one-field delete adds one to the folder's version exactly once:
    // the pin's commented-out call would have counted it twice
    // (`MySQLXInventoryData.cs` 142-143), and the row's claim that the
    // one-field delete leaves the version alone contradicts the delegation
    // both backends make (`MySQLGenericTableHandler.cs` 341-344).
    assert!(
        store
            .delete_item("inventoryID", PIN_ITEM)
            .await
            .expect("Rust deletes the pin's item")
    );
    store.close().await;

    let replaced = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [PIN_ROOT]}),
    );
    assert_eq!(replaced["count"], json!(1));
    assert_eq!(
        replaced["rows"][0]["folderName"],
        json!("Rust replaces the pin")
    );
    assert_eq!(replaced["rows"][0]["version"], json!(9));
    assert_eq!(replaced["rows"][0]["agentID"], json!(OTHER));
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": ["inventoryID"], "vals": [PIN_ITEM]})
        )["count"],
        json!(0),
        "the pin reads the row Rust deleted"
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-asset-permissions",
            &json!({"principal_id": AGENT, "asset_id": OTHER_ASSET})
        )["permissions"],
        json!(0)
    );
    let store = open_store().await;
    assert_eq!(
        version(&store, PIN_CHILD).await,
        3,
        "the one-field delete added exactly one"
    );
    store.close().await;

    // The no-op move: a move to the folder the row is already in reports the
    // matched row on both drivers, answers true, and adds one to that folder's
    // version twice, once for the old parent and once for the new.
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "move-item",
            &json!({"id": GESTURE, "new_parent": ROOT})
        )["moved"],
        json!(true),
        "the pin's no-op move reports the matched row"
    );
    let store = open_store().await;
    assert!(
        store
            .move_item(GESTURE_ODD, ROOT)
            .await
            .expect("Rust's no-op move"),
        "Rust's no-op move reports the matched row"
    );
    assert_eq!(
        version(&store, ROOT).await,
        9,
        "five, then the pin's no-op move and Rust's no-op move, two each"
    );
    store.close().await;

    // The folder move and delete phase. `move_folder`'s MySQL arm reads the
    // row and takes its old parent before `apply_move`, and `delete_folders`'s
    // MySQL arm is the whole of a folder delete — folder deletes add no
    // version, the increment override being the items' — so neither had a
    // Rust call site here, and dropping either arm would have left the suite
    // green. The pin answers the same operations through the oracle, and each
    // side reads what the other changed.
    let store = open_store().await;
    assert!(
        store
            .store_folder(&folder(FOLD_SRC, "Move source", 0, MISSING))
            .await
            .expect("the move source")
    );
    assert!(
        store
            .store_folder(&folder(FOLD_DST, "Move destination", 0, MISSING))
            .await
            .expect("the move destination")
    );
    assert!(
        store
            .store_folder(&folder(FOLD_MOV, "Moved folder", 0, FOLD_SRC))
            .await
            .expect("the moved folder")
    );
    assert!(
        store
            .store_folder(&folder(FOLD_PINDEL, "Pin deletes", 0, FOLD_DST))
            .await
            .expect("the pin-delete folder")
    );
    assert!(
        store
            .store_folder(&folder(FOLD_ARR1, "Array delete one", 0, FOLD_DST))
            .await
            .expect("the first array-delete folder")
    );
    assert!(
        store
            .store_folder(&folder(FOLD_ARR2, "Array delete two", 0, FOLD_DST))
            .await
            .expect("the second array-delete folder")
    );
    assert_eq!(
        store
            .get_folder("folderID", FOLD_DST)
            .await
            .expect("the one-field folder read")
            .len(),
        1,
        "the one-field read delegates to the field-list read"
    );
    assert_eq!(
        version(&store, FOLD_SRC).await,
        1,
        "the store under it added one; the absent parents added nothing"
    );
    assert_eq!(version(&store, FOLD_DST).await, 3, "DST after three stores");
    // Rust moves the folder by the upper-case spelling the columns' collation
    // matches, from SRC to DST: one to the old parent and one to the new.
    let mov_upper = FOLD_MOV.to_uppercase();
    assert!(
        store
            .move_folder(&mov_upper, FOLD_DST)
            .await
            .expect("Rust's folder move"),
        "the move reports the matched row"
    );
    store.close().await;

    // The pin reads what Rust moved: the row's new parent, and both parents'
    // versions.
    let moved = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [FOLD_MOV]}),
    );
    assert_eq!(moved["count"], json!(1));
    assert_eq!(
        moved["rows"][0]["parentFolderID"],
        json!(FOLD_DST),
        "the pin reads the folder Rust moved"
    );
    let src = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [FOLD_SRC]}),
    );
    assert_eq!(
        src["rows"][0]["version"],
        json!(2),
        "Rust's move added one to the old parent"
    );
    let dst = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [FOLD_DST]}),
    );
    assert_eq!(
        dst["rows"][0]["version"],
        json!(4),
        "Rust's move added one to the new parent"
    );

    // The pin moves the same folder back, and Rust reads the pin's move: the
    // row's parent, and both parents' versions again.
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "move-folder",
            &json!({"id": FOLD_MOV, "new_parent": FOLD_SRC})
        )["moved"],
        json!(true),
        "the pin's folder move reports the matched row"
    );
    let store = open_store().await;
    assert_eq!(
        one_folder(&store, "folderID", FOLD_MOV)
            .await
            .parent_folder_id,
        uuid(FOLD_SRC),
        "Rust reads the pin's folder move"
    );
    assert_eq!(
        version(&store, FOLD_SRC).await,
        3,
        "the pin's move added one to the new parent"
    );
    assert_eq!(
        version(&store, FOLD_DST).await,
        5,
        "the pin's move added one to the old parent"
    );

    // Rust deletes the folder by one field, and the pin reads it gone with no
    // version added anywhere — folder deletes do not touch versions.
    assert!(
        store
            .delete_folder("folderID", FOLD_MOV)
            .await
            .expect("Rust's folder delete"),
        "the folder delete reports the matched row"
    );
    store.close().await;
    let gone = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [FOLD_MOV]}),
    );
    assert_eq!(
        gone["count"],
        json!(0),
        "the pin reads the folder Rust deleted"
    );
    let src = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [FOLD_SRC]}),
    );
    assert_eq!(
        src["rows"][0]["version"],
        json!(3),
        "the folder delete added no version"
    );

    // The pin deletes a folder Rust wrote, and Rust reads the pin's delete:
    // gone, and the parent's version untouched.
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "delete-folder",
            &json!({"field": "folderID", "val": FOLD_PINDEL})
        )["deleted"],
        json!(true),
        "the pin's folder delete reports the matched row"
    );
    let store = open_store().await;
    assert!(
        store
            .get_folders(&["folderID"], &[FOLD_PINDEL])
            .await
            .expect("read the pin's delete")
            .is_empty(),
        "Rust reads the folder the pin deleted"
    );
    assert_eq!(
        version(&store, FOLD_DST).await,
        5,
        "the pin's folder delete added no version"
    );

    // The array form deletes both folders under DST at once, and the empty
    // field list answers false here as the pin's handler does, before it
    // builds a statement.
    assert!(
        store
            .delete_folders(&["agentID", "parentFolderID"], &[AGENT, FOLD_DST])
            .await
            .expect("Rust's array delete"),
        "the array delete reports the matched rows"
    );
    assert!(
        !store
            .delete_folders(&[], &[])
            .await
            .expect("an empty folder delete"),
        "Rust answers the empty folder delete with false"
    );
    store.close().await;
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "delete-folders",
            &json!({"fields": [], "vals": []})
        )["deleted"],
        json!(false),
        "the pin answers the empty folder delete with false"
    );
    let one = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [FOLD_ARR1]}),
    );
    assert_eq!(
        one["count"],
        json!(0),
        "the pin reads the first array-delete folder gone"
    );
    let two = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [FOLD_ARR2]}),
    );
    assert_eq!(
        two["count"],
        json!(0),
        "the pin reads the second array-delete folder gone"
    );
    let dst = csharp(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderID"], "vals": [FOLD_DST]}),
    );
    assert_eq!(
        dst["rows"][0]["version"],
        json!(5),
        "no folder delete added a version"
    );

    // The uuid spellings the columns can hold. The braced, `urn:uuid:` and
    // tab-padded cells the SQLite cross-read seeds are 37 to 47 characters
    // and `STRICT_TRANS_TABLES` refuses them at the seed itself; what fits
    // here is what a mixed grid can actually hold in these columns. Each row's
    // `groupID` is checked against the pin's own parse, so the comparison
    // above is bound to the spelling's semantics and not only to the two
    // readers agreeing.
    let spellings = [
        (
            "77777777-5555-4555-8555-000000000000",
            Some(ASSET),
            Some("2a4880b6b7a3690a2049bfbe38eafb9f"),
            ASSET,
        ),
        (
            "77777777-5555-4555-8555-000000000001",
            Some(ASSET),
            Some("2A4880B6-B7A3-690A-2049-BFBE38EAFB9F"),
            ASSET,
        ),
        (
            "77777777-5555-4555-8555-000000000002",
            Some(ASSET),
            Some("not-a-uuid"),
            ZERO,
        ),
        (
            "77777777-5555-4555-8555-000000000003",
            Some(ASSET),
            Some(""),
            ZERO,
        ),
        (
            "77777777-5555-4555-8555-000000000004",
            Some(ASSET),
            Some("   "),
            ZERO,
        ),
        (
            "77777777-5555-4555-8555-000000000005",
            Some(ASSET),
            Some(" 2a4880b6b7a3690a2049bfbe38eafb9f "),
            ASSET,
        ),
        // The NULL uuid cell, on `assetID`, which the schema leaves nullable.
        (
            "77777777-5555-4555-8555-000000000006",
            None,
            Some(ASSET),
            ASSET,
        ),
        (
            "77777777-5555-4555-8555-000000000007",
            Some(ASSET),
            Some(ASSET),
            ASSET,
        ),
        (
            "77777777-5555-4555-8555-000000000008",
            Some(ASSET),
            Some("zzzzzzzz-zzzz-4zzz-8zzz-zzzzzzzzzzzz"),
            ZERO,
        ),
    ];
    for (id, asset_id, group_id, _) in &spellings {
        seed_spelling_row(&raw, id, *asset_id, *group_id).await;
    }
    let store = open_store().await;
    let rust_spellings = store
        .get_items(&["avatarID"], &[SPELLING_AGENT])
        .await
        .expect("the rust spelling rows");
    store.close().await;
    let pin_spellings = csharp(
        &oracle,
        &ado,
        "get-items",
        &json!({"fields": ["avatarID"], "vals": [SPELLING_AGENT]}),
    );
    assert_same_rows(&pin_spellings, &rust_spellings, item_json, "inventoryID");
    let by_id = rows_by(&pin_spellings, "inventoryID");
    for (id, _, _, expected) in &spellings {
        assert_eq!(
            by_id[*id]["groupID"],
            json!(expected),
            "the pin's own parse of the raw spelling of {id}"
        );
        assert_eq!(
            by_id[*id]["assetID"],
            json!(if id.ends_with("000006") { ZERO } else { ASSET }),
            "the NULL assetID cell reads as the zero uuid"
        );
    }

    // The char(36) uuid columns and the connector's two Guid modes. The phase
    // above seeds the two `varchar(36)` columns, whose text the connector reads
    // as text under either mode; the seven `char(36)` columns — the item's
    // `inventoryID`, `avatarID`, `parentFolderID` and `experienceID`, the
    // folder's `folderID`, `agentID` and `parentFolderID` — are mapped to
    // `Guid` under MySqlConnector's default GuidFormat (`Old Guids` unset),
    // which throws on text that is not dashed hex and fails the whole read,
    // and come back as text under `Old Guids=true`, where the pin answers what
    // this store answers. The store reads every uuid column as text in either
    // mode, so this phase records both pin answers against the same rows: the
    // default mode's failure and the text mode's parse. The divergence from
    // the default mode is recorded in the module doc and left to the manager
    // (`docs/found/Q28b.md`).
    let ado_lower = ado.to_lowercase();
    assert!(
        !ado_lower.contains("old guid") && !ado_lower.contains("oldguids"),
        "the char(36) phase needs the connector's default Guid mode; FERROAN_INVENTORY_ADO_MYSQL carries an Old Guids key, which must be absent for the phase's first leg"
    );
    let ado_text = format!("{ado};Old Guids=true");
    for (id, parent, experience) in [
        (CHAR36_ITEMS[0], "not-a-uuid", ZERO),
        (CHAR36_ITEMS[1], CHAR36_PARENT, ""),
        (CHAR36_ITEMS[2], CHAR36_COMPACT, ZERO),
        (CHAR36_ITEMS[3], CHAR36_PARENT, ZERO),
        (CHAR36_ITEMS[4], CHAR36_PARENT, CHAR36_EXPERIENCE),
    ] {
        seed_char36_item_row(&raw, id, parent, experience).await;
    }
    seed_char36_folder_row(&raw).await;
    let store = open_store().await;
    let rust_char36_items = store
        .get_items(&["avatarID"], &[CHAR36_AGENT])
        .await
        .expect("the rust char(36) items");
    let rust_char36_folders = store
        .get_folders(&["agentID"], &[CHAR36_AGENT])
        .await
        .expect("the rust char(36) folders");
    store.close().await;
    assert_eq!(
        rust_char36_items.len(),
        CHAR36_ITEMS.len(),
        "the store reads all five char(36) rows"
    );
    assert_eq!(
        rust_char36_folders.len(),
        1,
        "the store reads the folder row"
    );
    let mut rust_by_id: BTreeMap<String, &Item> = BTreeMap::new();
    for row in &rust_char36_items {
        let previous = rust_by_id.insert(row.inventory_id.to_string(), row);
        assert!(
            previous.is_none(),
            "the store read two rows under one inventoryID"
        );
    }
    assert_eq!(
        rust_by_id[CHAR36_ITEMS[0]].parent_folder_id,
        uuid(ZERO),
        "the store reads the invalid char(36) parentFolderID as the zero UUID"
    );
    assert_eq!(
        rust_by_id[CHAR36_ITEMS[1]].experience_id,
        uuid(ZERO),
        "the store reads the empty char(36) experienceID as the zero UUID"
    );
    assert_eq!(
        rust_by_id[CHAR36_ITEMS[2]].parent_folder_id,
        uuid(ASSET),
        "the store parses the compact char(36) parentFolderID"
    );
    assert_eq!(
        rust_by_id[ZERO].parent_folder_id,
        uuid(CHAR36_PARENT),
        "the row whose invalid 36-character char(36) inventoryID read as the zero UUID keeps its other cells"
    );
    assert_eq!(
        rust_by_id[CHAR36_ITEMS[4]].experience_id,
        uuid(CHAR36_EXPERIENCE),
        "the store keeps the valid non-zero char(36) experienceID"
    );
    assert_eq!(
        rust_char36_folders[0].parent_folder_id,
        uuid(ZERO),
        "the store reads the folder's invalid char(36) parentFolderID as the zero UUID"
    );
    // The pin under the connector's default: the whole read fails on the first
    // `char(36)` cell that is not dashed hex, in either table — the probe's
    // exact exception, which names the offending text.
    let char36_items = csharp_status(
        &oracle,
        &ado,
        "get-items",
        &json!({"fields": ["avatarID"], "vals": [CHAR36_AGENT]}),
    );
    assert!(
        !char36_items.status.success(),
        "the pin's default Guid mode fails the whole item read: {}",
        scrub(&char36_items.stdout)
    );
    assert!(
        scrub(&char36_items.stderr).contains("Could not parse CHAR(36) value as Guid"),
        "the pin threw the connector's CHAR(36) FormatException: {}",
        scrub(&char36_items.stderr)
    );
    let char36_folders = csharp_status(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["agentID"], "vals": [CHAR36_AGENT]}),
    );
    assert!(
        !char36_folders.status.success(),
        "the pin's default Guid mode fails the whole folder read: {}",
        scrub(&char36_folders.stdout)
    );
    assert!(
        scrub(&char36_folders.stderr).contains("Could not parse CHAR(36) value as Guid"),
        "the pin threw the connector's CHAR(36) FormatException on the folder read: {}",
        scrub(&char36_folders.stderr)
    );
    // The pin under `Old Guids=true`: the column comes back as text, `FromDB`'s
    // `UUID.TryParse` branch runs, and the pin answers what the store answered
    // — each cell held to the pin's own parse, as the phase above holds the
    // `varchar(36)` cells to theirs.
    let pin_text_items = csharp(
        &oracle,
        &ado_text,
        "get-items",
        &json!({"fields": ["avatarID"], "vals": [CHAR36_AGENT]}),
    );
    assert_same_rows(
        &pin_text_items,
        &rust_char36_items,
        item_json,
        "inventoryID",
    );
    let pin_by_id = rows_by(&pin_text_items, "inventoryID");
    assert_eq!(
        pin_by_id[CHAR36_ITEMS[0]]["parentFolderID"],
        json!(ZERO),
        "the pin's text mode reads the invalid char(36) parentFolderID as the zero UUID"
    );
    assert_eq!(
        pin_by_id[CHAR36_ITEMS[1]]["experienceID"],
        json!(ZERO),
        "the pin's text mode reads the empty char(36) experienceID as the zero UUID"
    );
    assert_eq!(
        pin_by_id[CHAR36_ITEMS[2]]["parentFolderID"],
        json!(ASSET),
        "the pin's text mode parses the compact char(36) parentFolderID"
    );
    assert_eq!(
        pin_by_id[ZERO]["parentFolderID"],
        json!(CHAR36_PARENT),
        "the pin's text mode keeps the other cells of the row whose invalid char(36) inventoryID read as the zero UUID"
    );
    assert_eq!(
        pin_by_id[CHAR36_ITEMS[4]]["experienceID"],
        json!(CHAR36_EXPERIENCE),
        "the pin's text mode keeps the valid non-zero char(36) experienceID"
    );
    let pin_text_folders = csharp(
        &oracle,
        &ado_text,
        "get-folders",
        &json!({"fields": ["agentID"], "vals": [CHAR36_AGENT]}),
    );
    assert_same_rows(
        &pin_text_folders,
        &rust_char36_folders,
        folder_json,
        "folderID",
    );
    assert_eq!(
        pin_text_folders["rows"][0]["parentFolderID"],
        json!(ZERO),
        "the pin's text mode reads the folder's invalid char(36) parentFolderID as the zero UUID"
    );

    // The `bit_or` aggregate's four answers: two rows OR, a value past int32
    // the pin's `Convert.ToInt32` throws on, a group whose cells are partly
    // NULL, and a group whose every cell is NULL — which MySQL 8.4's `bit_or`
    // answers 0 for rather than NULL, so neither reader throws.
    seed_perm_row(
        &raw,
        "88888888-6666-4666-8666-000000000001",
        "aa000001-0000-4000-8000-000000000001",
        Some(4),
    )
    .await;
    seed_perm_row(
        &raw,
        "88888888-6666-4666-8666-000000000002",
        "aa000001-0000-4000-8000-000000000001",
        Some(16),
    )
    .await;
    seed_perm_row(
        &raw,
        "88888888-6666-4666-8666-000000000003",
        "aa000002-0000-4000-8000-000000000002",
        Some(2147483648),
    )
    .await;
    seed_perm_row(
        &raw,
        "88888888-6666-4666-8666-000000000004",
        "aa000003-0000-4000-8000-000000000003",
        None,
    )
    .await;
    seed_perm_row(
        &raw,
        "88888888-6666-4666-8666-000000000005",
        "aa000003-0000-4000-8000-000000000003",
        Some(4),
    )
    .await;
    seed_perm_row(
        &raw,
        "88888888-6666-4666-8666-000000000006",
        "aa000004-0000-4000-8000-000000000004",
        None,
    )
    .await;
    for (asset, expected) in [
        ("aa000001-0000-4000-8000-000000000001", 20),
        ("aa000003-0000-4000-8000-000000000003", 4),
        ("aa000004-0000-4000-8000-000000000004", 0),
        ("aa999999-0000-4000-8000-000000000009", 0),
    ] {
        let store = open_store().await;
        let rust = store
            .get_asset_permissions(uuid(PERM_AGENT), uuid(asset))
            .await
            .expect("the rust permissions");
        store.close().await;
        let pin = csharp(
            &oracle,
            &ado,
            "get-asset-permissions",
            &json!({"principal_id": PERM_AGENT, "asset_id": asset}),
        );
        assert_eq!(
            pin["permissions"],
            json!(rust),
            "the pin ORs what Rust ORed"
        );
        assert_eq!(rust, expected, "the aggregate of {asset}");
    }
    // The aggregate past int32: the pin's `Convert.ToInt32` throws, and the
    // store refuses the row rather than answering a truncated permission.
    let store = open_store().await;
    assert!(
        matches!(
            store
                .get_asset_permissions(
                    uuid(PERM_AGENT),
                    uuid("aa000002-0000-4000-8000-000000000002")
                )
                .await,
            Err(StoreError::Row(_))
        ),
        "the store refuses the aggregate past int32"
    );
    store.close().await;
    let overflow = csharp_status(
        &oracle,
        &ado,
        "get-asset-permissions",
        &json!({"principal_id": PERM_AGENT, "asset_id": "aa000002-0000-4000-8000-000000000002"}),
    );
    assert!(
        !overflow.status.success(),
        "the pin's Convert.ToInt32 throws on the aggregate past int32"
    );
    assert!(
        scrub(&overflow.stderr).contains("OverflowException"),
        "the pin threw an OverflowException: {}",
        scrub(&overflow.stderr)
    );

    // The NULL cells: MySQL's converter skips a NULL before the field keeps
    // its default, so every integer reads 0 on both sides, and the pin answers
    // a JSON null for a NULL text cell — which this model's `String` cannot
    // carry, so the store refuses the row instead. The divergence is the
    // model's, not a read difference: no store operation can write a NULL text
    // cell, and the pin's own `Store` refuses a null field before it binds.
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
         creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
         inventoryGroupPermissions, experienceID) \
         VALUES (?, NULL, NULL, NULL, NULL, NULL, NULL, 'c', 0, 0, 99, 0, 2000, ?, 0, 0, ?, ?, ?, 0, ?)",
    )
    .bind(ASSET)
    .bind(ZERO)
    .bind(NULL_ITEM)
    .bind(NULL_AGENT)
    .bind(NULL_AGENT)
    .bind(ZERO)
    .execute(&raw)
    .await
    .expect("seed the NULL-cell row");
    let pin_nulls = csharp(
        &oracle,
        &ado,
        "get-items",
        &json!({"fields": ["inventoryID"], "vals": [NULL_ITEM]}),
    );
    assert_eq!(pin_nulls["count"], json!(1));
    assert_eq!(pin_nulls["rows"][0]["inventoryName"], Value::Null);
    assert_eq!(pin_nulls["rows"][0]["inventoryDescription"], Value::Null);
    assert_eq!(pin_nulls["rows"][0]["assetType"], json!(0));
    assert_eq!(pin_nulls["rows"][0]["invType"], json!(0));
    assert_eq!(
        pin_nulls["rows"][0]["inventoryCurrentPermissions"],
        json!(0)
    );
    let store = open_store().await;
    assert!(
        matches!(
            store.get_items(&["avatarID"], &[NULL_AGENT]).await,
            Err(StoreError::Row(_))
        ),
        "the store refuses the NULL text cell"
    );
    store.close().await;

    // A NULL integer cell with valid text: the pin's converter skips the cell
    // and the field keeps its default 0, and this store's `cell_int_mysql`
    // answers the same 0. The comparison is on the store's own read, which
    // the NULL-cell row above cannot be: its NULL text refuses the decode
    // before any integer's answer is observed, so a wrong NULL-integer answer
    // there would go unseen.
    seed_null_int_row(&raw, NULL_INT_ITEM).await;
    let store = open_store().await;
    assert_eq!(
        one_item(&store, "inventoryID", NULL_INT_ITEM)
            .await
            .inventory_next_permissions,
        0,
        "Rust reads the NULL permissions cell as 0"
    );
    store.close().await;
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": ["inventoryID"], "vals": [NULL_INT_ITEM]})
        )["rows"][0]["inventoryNextPermissions"],
        json!(0),
        "the pin reads the same row's NULL permissions cell as 0"
    );

    // The oversized `new_parent`: `STRICT_TRANS_TABLES` refuses the
    // `char(36)` column under both readers, and the answers differ in shape —
    // the pin's `ExecuteNonQuery` swallows the statement error and answers
    // false (`MySQLFramework.cs` 89-107), while this propagates the database
    // error. The row is unchanged either way.
    let braced = format!("{{{ASSET}}}");
    let store = open_store().await;
    assert!(
        matches!(
            store.move_item(GESTURE_EVEN, &braced).await,
            Err(StoreError::Db(_))
        ),
        "the store propagates the refused move"
    );
    store.close().await;
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "move-item",
            &json!({"id": GESTURE_EVEN, "new_parent": braced})
        )["moved"],
        json!(false),
        "the pin's swallowed statement error answers false"
    );
    let store = open_store().await;
    assert_eq!(
        one_item(&store, "inventoryID", GESTURE_EVEN)
            .await
            .parent_folder_id,
        uuid(ROOT),
        "the refused move changed nothing"
    );
    store.close().await;

    cleanup(&raw).await;
    let (after_folders, after_items, after_owned_folders, after_owned_items) = counts(&raw).await;
    assert_eq!(
        after_owned_folders, 0,
        "the run left none of its own folder rows"
    );
    assert_eq!(
        after_owned_items, 0,
        "the run left none of its own item rows"
    );
    assert_eq!(
        after_folders,
        before_folders - before_owned_folders,
        "the run left the server as it found it, folders included"
    );
    assert_eq!(
        after_items,
        before_items - before_owned_items,
        "the run left the server as it found it, items included"
    );
}

/// The UTF-8 bytes of `text` in upper-case hex, the spelling the oracle
/// reports with `Convert.ToHexString`.
fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02X}")).collect()
}

/// One call against the pinned plugin. The connection string stays in the
/// environment and the reply is one JSON object on stdout.
fn csharp(oracle: &str, ado: &str, op: &str, body: &Value) -> Value {
    let output = csharp_status(oracle, ado, op, body);
    assert!(
        output.status.success(),
        "csharp {op} failed: {}",
        scrub(&output.stderr)
    );
    parse_json(&output.stdout)
}

struct CommandOutput {
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
}

fn csharp_status(oracle: &str, ado: &str, op: &str, body: &Value) -> CommandOutput {
    let mut child = std::process::Command::new("dotnet")
        .arg(oracle)
        .arg(op)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("MSBUILDDISABLENODEREUSE", "1")
        .env("FERROAN_INVENTORY_BACKEND", "mysql")
        .env("FERROAN_INVENTORY_ADO", ado)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("dotnet");
    serde_json::to_writer(child.stdin.as_mut().expect("stdin"), body).expect("json");
    let output = child.wait_with_output().expect("wait");
    CommandOutput {
        status: output.status,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn parse_json(stdout: &str) -> Value {
    let line = stdout
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    serde_json::from_str(line).unwrap_or_else(|error| panic!("json {error}: {}", scrub(stdout)))
}

/// Redact every spelling a connection string can carry a credential in before
/// any of it reaches a panic message: the four keywords MySqlConnector and
/// the URL builders accept — `password`, `pwd`, `user id`, `uid` — in the
/// `key=value` and the `"key": "value"` forms, and the URL's `user:pass@`
/// form. The repository's capture redactor is fixture-shaped and no
/// dependency carries a general one, so this scans by hand; over-redacting a
/// log line is acceptable here, a missing credential is not.
fn scrub(text: &str) -> String {
    const KEYWORDS: [&str; 4] = ["password", "pwd", "user id", "uid"];
    let mut result = String::new();
    let mut rest = text;
    loop {
        // The URL form. A `host:port` or a bare `user@host` authority carries
        // no credential and stays as written.
        if let Some((head, tail)) = url_credential(rest) {
            result.push_str(head);
            result.push_str("redacted");
            rest = tail;
            continue;
        }
        // The keyword form: the earliest keyword wins, and at one position the
        // longest, so `uid` never cuts a `user id` apart.
        let lower = rest.to_ascii_lowercase();
        let mut found: Option<(usize, &str)> = None;
        for keyword in KEYWORDS {
            let mut from = 0;
            while let Some(offset) = lower[from..].find(keyword) {
                let at = from + offset;
                let better = match found {
                    None => true,
                    Some((seen_at, seen)) => {
                        at < seen_at || (at == seen_at && keyword.len() > seen.len())
                    }
                };
                if better {
                    found = Some((at, keyword));
                }
                from = at + 1;
            }
        }
        let Some((at, keyword)) = found else {
            result.push_str(rest);
            break;
        };
        result.push_str(&rest[..at + keyword.len()]);
        rest = &rest[at + keyword.len()..];
        // Optional whitespace, then the quote closing a `"key"` form's key.
        let trimmed = rest.trim_start();
        result.push_str(&rest[..rest.len() - trimmed.len()]);
        rest = trimmed;
        let without_quote = rest.strip_prefix('"').unwrap_or(rest);
        result.push_str(&rest[..rest.len() - without_quote.len()]);
        rest = without_quote;
        // Optional whitespace, then the `:` or `=` separator. A keyword with
        // no separator is prose, not a credential, and stays as written.
        let trimmed = rest.trim_start();
        result.push_str(&rest[..rest.len() - trimmed.len()]);
        rest = trimmed;
        if !rest.starts_with([':', '=']) {
            continue;
        }
        result.push_str(&rest[..1]);
        rest = &rest[1..];
        // Optional whitespace, then the value's opening quote.
        let trimmed = rest.trim_start();
        result.push_str(&rest[..rest.len() - trimmed.len()]);
        rest = trimmed;
        let quoted = rest.starts_with('"');
        if let Some(inner) = rest.strip_prefix('"') {
            result.push('"');
            rest = inner;
        }
        // A quoted value runs to the quote that closes it, a quote it escapes
        // being part of the value. An unquoted one runs to `;` or whitespace,
        // where a quote is a character of the credential rather than the end of
        // it: cutting there would leave the rest of a password that carries one
        // in the message.
        let end = if quoted {
            let mut end = rest.len();
            let mut chars = rest.char_indices().peekable();
            while let Some((at, ch)) = chars.next() {
                if ch == '\\' {
                    chars.next();
                    continue;
                }
                if ch == '"' || ch == '\'' {
                    end = at;
                    break;
                }
            }
            end
        } else {
            rest.find(|ch: char| ch == ';' || ch.is_whitespace())
                .unwrap_or(rest.len())
        };
        result.push_str("redacted");
        rest = &rest[end..];
    }
    result
}

/// The head and tail of a `scheme://user:pass@` credential: the head ends
/// with the `:` that starts the password, the tail with the `@` that ends
/// the authority. `None` when the text carries no such credential.
///
/// The authority ends at the first `/`, `?` or `#` and the userinfo at the
/// last `@` inside it, the way RFC 3986 3.2.1 splits userinfo from host, so a
/// password carrying an `@` of its own is cut whole and cutting at the first
/// one would leave the rest of it — and with it the host — in the message.
/// Two spellings that rule leaves behind are credentials all the same: an
/// empty user, where the `@` is there and the user is not, and a password
/// carrying an unescaped `/`, which pushes the `@` out of the authority and
/// into the path. For the second, the last `@` of the URL's own token ends the
/// credential; the token is bounded by the first whitespace, so the scan
/// cannot reach into the prose that follows it. A `host:port` authority
/// carries no `@` in either place and stays as written.
///
/// A `:` at or after the authority's end is not a userinfo separator — the
/// URL's own path or the prose the first whitespace ended carries it — so
/// that occurrence holds no credential, and slicing to it would run backwards.
/// The scan goes on to the next `://`, so a credential a later URL in the same
/// line carries is still cut.
fn url_credential(text: &str) -> Option<(&str, &str)> {
    let mut from = 0;
    while let Some(offset) = text[from..].find("://") {
        let scheme = from + offset;
        let after = &text[scheme + 3..];
        let token = after.find(char::is_whitespace).unwrap_or(after.len());
        let end = after
            .find(['/', '?', '#'])
            .unwrap_or(after.len())
            .min(token);
        // The colon must sit inside the authority, or the slices below run
        // backwards: `end` is at or below `token`, so this one test keeps both
        // of them inside the authority and the token.
        if let Some(colon) = after.find(':').filter(|colon| *colon < end) {
            let authority = &after[colon + 1..end];
            let mark = authority
                .rfind('@')
                .or_else(|| after[colon + 1..token].rfind('@'))
                .map(|mark| colon + 1 + mark);
            if let Some(mark) = mark {
                let pass = &after[colon + 1..mark];
                if !pass.is_empty() {
                    return Some((&text[..scheme + 3 + colon + 1], &after[mark..]));
                }
            }
        }
        from = scheme + 3;
    }
    None
}

/// The scrubber keeps a credential out of every panic message the oracle's
/// output feeds, in each spelling a connection string or a URL can carry it.
#[test]
fn scrub_redacts_every_credential_spelling() {
    const SECRET: &str = "hunter2";
    for line in [
        format!("Password={SECRET};Pooling=false"),
        format!("password = {SECRET}"),
        format!("Pwd={SECRET};"),
        format!("pwd={SECRET};User ID=ferroan"),
        format!("User ID={SECRET};Uid={SECRET}"),
        format!("\"Password\":\"{SECRET}\""),
        format!("\"pwd\" : \"{SECRET}\" ; tail"),
        format!("mysql://ferroan:{SECRET}@127.0.0.1:13306/ferroan"),
        format!("Server=127.0.0.1;Password={SECRET};Port=23326"),
    ] {
        let scrubbed = scrub(&format!("connector failed: {line} (tail)"));
        assert!(
            !scrubbed.contains(SECRET),
            "the scrubber left a credential: {scrubbed}"
        );
    }
    // Text with no credential passes through unchanged, so a log line stays
    // readable, and a scrubbed line scrubs again without change.
    let plain = "MySqlException: Authentication failed against 127.0.0.1:23326";
    assert_eq!(scrub(plain), plain);
    let once = scrub("Password=hunter2;Uid=ferroan");
    assert_eq!(scrub(&once), once);

    // A secret is not only what a whole-value cut leaves out. A password may
    // carry an `@` of its own, as RFC 3986 3.2.1 allows, and a quote inside an
    // unquoted value is part of the credential rather than the end of it; a
    // cut at the first of either leaves the rest of the secret in the message.
    // Each case therefore asserts on the remainder, and on the host or the
    // following field the cut must not take with it.
    let at_secret = "hu@nter2";
    let at_line = format!(
        "connector failed: mysql://ferroan:{at_secret}@127.0.0.1:13306/ferroan?pool=1 (tail)"
    );
    let at_scrubbed = scrub(&at_line);
    assert!(
        !at_scrubbed.contains(at_secret),
        "the scrubber left a credential: {at_scrubbed}"
    );
    assert!(
        !at_scrubbed.contains("nter2"),
        "the scrubber left the rest of a password that carries an @: {at_scrubbed}"
    );
    assert!(
        at_scrubbed.contains("@127.0.0.1:13306/ferroan"),
        "the scrubber took the host with the password: {at_scrubbed}"
    );
    assert_eq!(
        scrub(&at_scrubbed),
        at_scrubbed,
        "a scrubbed line scrubs again without change"
    );

    let quote_line = "connector failed: Password=hu\"nter2;Uid=ferroan (tail)";
    let quote_scrubbed = scrub(quote_line);
    assert!(
        !quote_scrubbed.contains("nter2"),
        "the scrubber left the rest of a password that carries a quote: {quote_scrubbed}"
    );
    assert!(
        quote_scrubbed.contains("Uid=redacted"),
        "the scrubber stopped at the quote and left the rest of the line: {quote_scrubbed}"
    );
    assert_eq!(
        scrub(&quote_scrubbed),
        quote_scrubbed,
        "a scrubbed line scrubs again without change"
    );

    // A quoted value still ends at its own closing quote, and an escaped quote
    // inside it is part of the value rather than the end of it.
    let json_line = "connector failed: {\"Password\":\"hu\\\"nter2\",\"Pwd\":\"x\"} (tail)";
    let json_scrubbed = scrub(json_line);
    assert!(
        !json_scrubbed.contains("nter2"),
        "the scrubber left the rest of a quoted password: {json_scrubbed}"
    );
    assert!(
        json_scrubbed.contains("\"Pwd\":\"redacted\""),
        "the scrubber did not reach the field after the quoted one: {json_scrubbed}"
    );

    // Two spellings the authority's own separator rules leave behind, and both
    // credentials: an empty user, where the `@` is there and the user is not,
    // and a password carrying an unescaped `/`, which pushes the `@` out of the
    // authority into the path. A `host:port` authority carries no credential in
    // either place and stays as written, which is the line the fallback must
    // not cross.
    for line in [
        "connector failed: mysql://:hunter2@127.0.0.1:13306/ferroan (tail)".to_string(),
        "connector failed: mysql://ferroan:hunter2/nter2@127.0.0.1:13306/ferroan?pool=1 (tail)"
            .to_string(),
    ] {
        let scrubbed = scrub(&line);
        assert!(
            !scrubbed.contains("hunter2") && !scrubbed.contains("nter2"),
            "the scrubber left a credential: {scrubbed}"
        );
        assert!(
            scrubbed.contains("@127.0.0.1:13306"),
            "the scrubber took the host with the credential: {scrubbed}"
        );
        assert_eq!(
            scrub(&scrubbed),
            scrubbed,
            "a scrubbed line scrubs again without change"
        );
    }
    let bare = "connector failed: mysql://127.0.0.1:13306/ferroan?pool=1 (tail)";
    assert_eq!(
        scrub(bare),
        bare,
        "a host:port authority carries no credential and stays as written"
    );

    // A `:` at or after the authority's end — the URL's own path, or prose the
    // first whitespace ended — is not a userinfo separator. Slicing to it runs
    // backwards, so such a `://` holds no credential and stays as written; and
    // because the scan goes on to the next `://`, a credential a later URL in
    // the same line carries is still cut.
    for line in [
        "connector failed: mysql://a/b:c (tail)".to_string(),
        "connector failed: foo:// bar:baz (tail)".to_string(),
    ] {
        assert_eq!(
            scrub(&line),
            line,
            "a :// whose colon sits past the authority's end stays as written"
        );
    }
    let later = "connector failed: mysql://a/b:c then mysql://ferroan:hunter2@127.0.0.1:13306/ferroan (tail)";
    let later_scrubbed = scrub(later);
    assert!(
        !later_scrubbed.contains("hunter2"),
        "the scrubber left a credential a later URL carries: {later_scrubbed}"
    );
    assert!(
        later_scrubbed.contains("mysql://a/b:c"),
        "the scrubber cut at the first URL's path colon: {later_scrubbed}"
    );
}

/// The MySQL half of the row bound, which the fixture schema is the only
/// reason the SQLite bound test cannot reach on this backend: every text cell
/// is bounded by its declared type, so no single row carries `MAX_ROW_BYTES`
/// and the per-row refusal is unreachable here. The running total across the
/// rows of one read is the half MySQL can reach, and what it measures has to
/// be bytes rather than characters: the seed's cells are three-byte
/// characters, so a character measurement would total a third of the bytes and
/// the read would answer every row.
///
/// The refusal reports through `inventory.row-bytes` and `inventory.rows` does
/// not move — 45,000 rows are under the 100,000-row cap, so the cap is not
/// what refused. `cargo xtask inventory cross mysql`'s harness runs this with
/// `FERROAN_INVENTORY_MYSQL_CROSS=1`; it skips with a printed reason when that
/// is unset, as CI's checks job leaves it.
#[tokio::test]
async fn inventory_mysql_row_bound_refuses_a_running_total_of_measured_bytes() {
    if std::env::var("FERROAN_INVENTORY_MYSQL_CROSS")
        .ok()
        .as_deref()
        != Some("1")
    {
        eprintln!("FERROAN_INVENTORY_MYSQL_CROSS is unset; the MySQL row bound was not run");
        return;
    }
    if std::env::var("FERROAN_MYSQL_URL").is_err() {
        eprintln!("FERROAN_MYSQL_URL is unset; the MySQL row bound was not run");
        return;
    }
    // The cross-read compares both tables' counts around itself and the SQLite
    // bound tests report the same two counter ids, so all three take the one
    // mutex (see BOUNDS_SERIAL in mod.rs).
    let _serial = BOUNDS_SERIAL.lock().await;
    let raw = raw_pool().await;
    cleanup(&raw).await;
    let before = counts(&raw).await;

    // The schema's widest legal text, in batches under the default recursive
    // CTE depth. Every cell is a value the store's own decoder reads, so the
    // refusal below is the bound's and not a decode failure.
    for batch in 0..BOUND_BATCHES {
        let offset = batch * BOUND_ROWS_PER_BATCH;
        let seed = format!(
            "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
             inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
             inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
             creationDate, groupID, groupOwned, flags, inventoryID, avatarID, parentFolderID, \
             inventoryGroupPermissions, experienceID) \
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n \
              WHERE i < {BOUND_ROWS_PER_BATCH}) \
             SELECT ?, 1, REPEAT({BOUND_FILLER}, 64), REPEAT({BOUND_FILLER}, 128), 0, 4, 0, \
                    REPEAT({BOUND_FILLER}, 255), 0, 0, 0, 0, 0, ?, 0, 0, \
                    CONCAT('ffffffff-ffff-4fff-8fff-', LPAD(? + i, 12, '0')), ?, ?, 0, ? \
             FROM n"
        );
        sqlx::query(&seed)
            .bind(ASSET)
            .bind(ROOT)
            .bind(offset)
            .bind(BOUND_AGENT)
            .bind(ROOT)
            .bind(ZERO)
            .execute(&raw)
            .await
            .expect("seed the bound rows");
    }
    let seeded =
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM inventoryitems WHERE avatarID = ?")
            .bind(BOUND_AGENT)
            .fetch_one(&raw)
            .await
            .expect("count the seeded rows");
    assert_eq!(
        seeded,
        BOUND_BATCHES * BOUND_ROWS_PER_BATCH,
        "the seed did not write every row"
    );

    let store = open_store().await;
    let bytes_before = limit_hits(ferroan_diag::INVENTORY_ROW_BYTES);
    let rows_before = limit_hits(ferroan_diag::INVENTORY_ROWS);
    let refused = store.get_items(&["avatarID"], &[BOUND_AGENT]).await;
    // The message names the shape, never the rows: a refusal that did not
    // happen would otherwise dump 45,000 decoded items into the log.
    assert!(
        matches!(refused, Err(StoreError::Limit)),
        "a running total of measured bytes past 64 MiB was not refused: {}",
        match &refused {
            Err(error) => format!("{error:?}"),
            Ok(items) => format!("Ok with {} items", items.len()),
        }
    );
    assert!(
        limit_hits(ferroan_diag::INVENTORY_ROW_BYTES) > bytes_before,
        "the refusal did not report through inventory.row-bytes"
    );
    assert_eq!(
        limit_hits(ferroan_diag::INVENTORY_ROWS),
        rows_before,
        "the row cap reported instead of the byte bound"
    );

    cleanup(&raw).await;
    assert_eq!(
        counts(&raw).await,
        before,
        "the bound test left rows behind"
    );
}

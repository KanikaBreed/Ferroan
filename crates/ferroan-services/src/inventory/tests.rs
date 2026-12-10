// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Behaviour of the SQLite inventory store, and the two-way cross-read against
//! the pinned `SQLiteXInventoryData`.
//!
//! Every test runs on a copy of `fixtures/db/sqlite/XInventoryStore.db`, the
//! `XInventoryStore` version 3 schema the pin migrates to, which holds no rows.
//! The expectations are the ones `Source/OpenSim.Data.SQLite/SQLiteXInventoryData.cs`
//! and `Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs` produce at
//! Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`.
//! `inventory_plugins_cross_read` checks the same rows against the compiled pin
//! through `tools/inventory-oracle`, which `cargo xtask inventory cross sqlite`
//! builds and runs; it skips with a printed reason when that tool is not built.

use std::path::PathBuf;

use serde_json::{Value, json};
use sqlx::Row;
use uuid::Uuid;

use super::model::{Folder, Item};
use super::store::{
    GESTURE_ASSET_TYPE, InventoryStore, MAX_FIELDS, MAX_ROW_BYTES, MAX_ROWS, StoreError,
};

const AGENT: &str = "11111111-1111-4111-8111-111111111111";
/// An identifier with letters in it, so case is observable.
const CASED: &str = "aabbccdd-eeff-4a1b-8c2d-3e4f50617283";
const OTHER: &str = "22222222-2222-4222-8222-222222222222";
const ROOT: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const CHILD: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
const MISSING: &str = "cccccccc-cccc-4ccc-8ccc-cccccccccccc";
const ZERO: &str = "00000000-0000-0000-0000-000000000000";
const ASSET: &str = "2a4880b6-b7a3-690a-2049-bfbe38eafb9f";
/// `ASSET` written without the dashes, which the pin's uuid parse accepts.
const ASSET_HEX: &str = "2a4880b6b7a3690a2049bfbe38eafb9f";
const OTHER_ASSET: &str = "99999999-9999-4999-8999-999999999999";
const ITEM_ONE: &str = "11111111-2222-4222-8222-222222222201";
const ITEM_TWO: &str = "11111111-2222-4222-8222-222222222202";
const ITEM_THREE: &str = "11111111-2222-4222-8222-222222222203";
const ITEM_FOUR: &str = "11111111-2222-4222-8222-222222222204";
const GESTURE: &str = "33333333-4444-4333-8333-333333333333";
const PIN_ROOT: &str = "deadbeef-dead-4ead-8ead-deadbeefdead";
const PIN_CHILD: &str = "feedface-feed-4ead-8ead-feedfaceface";
const PIN_ITEM: &str = "0badc0de-0bad-4c0d-8c0d-0badc0dec0de";
/// The agent of the raw uuid spelling rows the cross-read seeds, which no
/// other phase of it writes.
const SPELLING_AGENT: &str = "97979797-4444-4444-8444-444444444444";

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

/// A copy of the shipped schema, with the guard first so it outlives the
/// database handles.
struct Fixture {
    _dir: ferroan_testkit::TempDir,
    path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let dir = ferroan_testkit::TempDir::new("ferroan-inventory");
        let path = dir.path().join("XInventoryStore.db");
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/db/sqlite/XInventoryStore.db");
        std::fs::copy(&source, &path).expect("copy fixture");
        Self { _dir: dir, path }
    }

    async fn store(&self) -> InventoryStore {
        let pool = ferroan_db::open_sqlite_file(&self.path, &["XInventoryStore"])
            .await
            .expect("open sqlite");
        InventoryStore::open(pool).expect("store")
    }

    /// A second connection, for the rows the store cannot write: an identifier
    /// column holding text that is not a uuid.
    async fn raw(&self) -> sqlx::sqlite::SqlitePool {
        let pool = ferroan_db::open_sqlite_file(&self.path, &["XInventoryStore"])
            .await
            .expect("open sqlite for the mangled row");
        pool.sqlite().cloned().expect("a sqlite pool")
    }
}

async fn wipe(pool: &sqlx::sqlite::SqlitePool) {
    sqlx::query("DELETE FROM inventoryfolders")
        .execute(pool)
        .await
        .expect("wipe folders");
    sqlx::query("DELETE FROM inventoryitems")
        .execute(pool)
        .await
        .expect("wipe items");
}

/// An item whose `groupID` holds text that is not a uuid and whose
/// `parentFolderID` and `experienceID` hold the 32-hex spelling.
async fn insert_mangled(pool: &sqlx::sqlite::SqlitePool, item_id: &str) {
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
         creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
         inventoryGroupPermissions, experienceID) \
         VALUES (?, 1, 'n', 'd', 0, 0, 0, 'c', 0, 0, 99, 0, 2000, 'not-a-uuid', 0, 0, ?, ?, ?, 0, ?)",
    )
    .bind(ASSET)
    .bind(item_id)
    .bind(ASSET_HEX)
    .bind(AGENT)
    .bind(ASSET_HEX)
    .execute(pool)
    .await
    .expect("insert the mangled item");
}

/// The store refuses a field list the pin cannot run, and a field that is not
/// one of the table's columns.
#[tokio::test]
async fn inventory_store_refuses_what_the_pin_cannot_run() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    wipe(&fixture.raw().await).await;

    assert!(matches!(
        store.get_folders(&[], &[]).await,
        Err(StoreError::NoFields)
    ));
    assert!(matches!(
        store.get_items(&[], &[]).await,
        Err(StoreError::NoFields)
    ));
    assert!(matches!(
        store.delete_folder("", ROOT).await,
        Err(StoreError::Field)
    ));
    // `folderName` is not a column of `inventoryitems`, and a name with a
    // statement in it is refused before it can reach one.
    assert!(matches!(
        store.get_items(&["folderName"], &[ROOT]).await,
        Err(StoreError::Field)
    ));
    assert!(matches!(
        store
            .get_items(&["inventoryID;drop table inventoryitems"], &[ROOT])
            .await,
        Err(StoreError::Field)
    ));

    // Unequal lengths match nothing rather than failing, as the pin's `Get`
    // returns an empty array and its `Delete` returns false.
    assert!(
        store
            .get_folders(&["folderID", "agentID"], &[ROOT])
            .await
            .expect("mismatched")
            .is_empty()
    );
    assert!(
        !store
            .delete_folders(&["folderID", "agentID"], &[ROOT])
            .await
            .expect("mismatched delete")
    );
    assert!(
        !store
            .delete_items(&["inventoryID"], &[ITEM_ONE, ITEM_TWO])
            .await
            .expect("mismatched item delete")
    );

    // A column the pin spells with a different case still matches, because
    // SQLite matches column names without case. `GetActiveGestures` itself asks
    // for `avatarId` at SQLiteXInventoryData.cs 210.
    let mut cased = item(ITEM_ONE, ROOT);
    cased.avatar_id = uuid(CASED);
    assert!(store.store_item(&cased).await.expect("store"));
    assert_eq!(
        store
            .get_items(&["avatarid", "ASSETTYPE"], &[CASED, "1"])
            .await
            .expect("cased columns")
            .len(),
        1,
        "a column name is matched without case"
    );
    let upper = CASED.to_uppercase();
    let mixed: String = CASED
        .chars()
        .enumerate()
        .map(|(index, ch)| {
            if index % 3 == 0 {
                ch.to_ascii_uppercase()
            } else {
                ch.to_ascii_lowercase()
            }
        })
        .collect();
    assert_ne!(upper, CASED, "the upper spelling really differs");
    assert_ne!(mixed, CASED, "the mixed spelling really differs");
    for spelling in [upper.as_str(), mixed.as_str()] {
        assert!(
            store
                .get_items(&["avatarID"], &[spelling])
                .await
                .expect("cased value")
                .is_empty(),
            "a stored identifier is matched as text, so {spelling} finds nothing"
        );
    }
    assert_eq!(
        store
            .get_items(&["avatarID"], &[CASED])
            .await
            .expect("the stored spelling")
            .len(),
        1
    );
}

/// The two cuts the pin makes before a write, at and past each boundary, with a
/// character outside the BMP straddling the cut. The folder name is cut with
/// `Substring`, which keeps the high half of a split pair and stores it as
/// U+FFFD; an item name and description are cut with `Util.TruncateUtf16`,
/// which leaves out a character that would not fit.
#[tokio::test]
async fn inventory_store_cuts_a_name_past_each_cut() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    wipe(&fixture.raw().await).await;

    let split = format!("{}{STAR}tail", filled('x', 63));
    assert!(
        store
            .store_folder(&folder(ROOT, &split, 0, MISSING))
            .await
            .expect("store the split folder name")
    );
    assert_eq!(
        one_folder(&store, "folderID", ROOT).await.folder_name,
        format!("{}{REPLACEMENT}", filled('x', 63)),
        "a cut inside a pair stores the replacement"
    );

    // Exactly 64 units is not past the cut, so it is stored as it is.
    let exact = format!("{}{STAR}", filled('x', 62));
    assert!(
        store
            .store_folder(&folder(CHILD, &exact, 0, ROOT))
            .await
            .expect("store the exact folder name")
    );
    assert_eq!(
        one_folder(&store, "folderID", CHILD).await.folder_name,
        exact,
        "a name at the cut is stored as it is"
    );

    // A cut past a whole pair keeps the pair and takes the text after it.
    let past = format!("{}{STAR}tail", filled('x', 60));
    let other = "dddddddd-dddd-4ddd-8ddd-dddddddddddd";
    assert!(
        store
            .store_folder(&folder(other, &past, 0, ROOT))
            .await
            .expect("store the past folder name")
    );
    assert_eq!(
        one_folder(&store, "folderID", other).await.folder_name,
        format!("{}{STAR}ta", filled('x', 60)),
        "the cut takes the tail and keeps the pair"
    );

    // `Util.TruncateUtf16` (Util.cs 2338-2346) cuts at `maxLength` and steps
    // back one unit only when the unit before the cut is a high surrogate, so
    // a pair that straddles the cut disappears and a pair that starts on it
    // simply falls past the cut.
    let names = [
        (format!("{}{STAR}", filled('x', 63)), filled('x', 63)),
        (format!("{}{STAR}", filled('x', 64)), filled('x', 64)),
        (format!("{}{STAR}", filled('x', 80)), filled('x', 64)),
        (filled('x', 64), filled('x', 64)),
    ];
    for (index, (name, expected)) in names.iter().enumerate() {
        let id = format!("44444444-4444-4444-8444-{:012}", index);
        let mut row = item(&id, ROOT);
        row.inventory_name = name.clone();
        assert!(store.store_item(&row).await.expect("store the item"));
        assert_eq!(
            one_item(&store, "inventoryID", &id).await.inventory_name,
            *expected,
            "the item name cut"
        );
    }

    let descriptions = [
        (
            format!("{}{STAR}", filled('d', 126)),
            format!("{}{STAR}", filled('d', 126)),
        ),
        (format!("{}{STAR}", filled('d', 127)), filled('d', 127)),
        (format!("{}{STAR}", filled('d', 129)), filled('d', 128)),
    ];
    for (index, (description, expected)) in descriptions.iter().enumerate() {
        let id = format!("55555555-4444-4444-8444-{:012}", index);
        let mut row = item(&id, ROOT);
        row.inventory_description = description.clone();
        assert!(store.store_item(&row).await.expect("store the item"));
        assert_eq!(
            one_item(&store, "inventoryID", &id)
                .await
                .inventory_description,
            *expected,
            "the item description cut"
        );
    }
}

/// The whole of `IXInventoryData` on one database: what each operation writes,
/// which folders each one adds a version to, and which rows each read returns.
#[tokio::test]
async fn inventory_store_matches_the_pin() {
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let raw = fixture.raw().await;
    wipe(&raw).await;

    // A folder whose parent is not there: the write succeeds and the version
    // increment matches nothing, because the pin ignores that statement's result
    // (SQLiteXInventoryData.cs 299-314).
    assert!(
        store
            .store_folder(&folder(ROOT, "Root", 0, MISSING))
            .await
            .expect("store the root")
    );
    let root = one_folder(&store, "folderID", ROOT).await;
    assert_eq!(root.version, 0, "a missing parent takes no version");
    assert_eq!(root.folder_name, "Root");
    assert_eq!(root.kind, 8);
    assert_eq!(root.agent_id, uuid(AGENT));
    assert_eq!(root.parent_folder_id, uuid(MISSING));

    // `Store` is a `REPLACE` of every column, so a second store of the same id
    // puts back the whole row (SQLiteGenericTableHandler.cs 248-285).
    assert!(
        store
            .store_folder(&folder(ROOT, "Renamed", 5, MISSING))
            .await
            .expect("replace the root")
    );
    assert_eq!(version(&store, ROOT).await, 5);

    // Storing a child adds one to the parent folder (253-261).
    assert!(
        store
            .store_folder(&folder(CHILD, "Child", 0, ROOT))
            .await
            .expect("store the child")
    );
    assert_eq!(version(&store, ROOT).await, 6);
    assert_eq!(version(&store, CHILD).await, 0);

    // Storing an item adds one to its folder (138-146).
    assert!(
        store
            .store_item(&item(ITEM_ONE, ROOT))
            .await
            .expect("store the item")
    );
    assert_eq!(version(&store, ROOT).await, 7);

    // Active gestures are asset type 21 with flags = 1, and only for the
    // principal asked for (206-217).
    let mut gesture = item(GESTURE, ROOT);
    gesture.asset_type = 21;
    gesture.flags = 1;
    gesture.inventory_current_permissions = 4;
    assert!(store.store_item(&gesture).await.expect("store the gesture"));
    let mut unflagged = item(ITEM_TWO, ROOT);
    unflagged.asset_type = 21;
    assert!(
        store
            .store_item(&unflagged)
            .await
            .expect("store the unflagged")
    );
    let mut not_gesture = item(ITEM_THREE, ROOT);
    not_gesture.flags = 1;
    assert!(
        store
            .store_item(&not_gesture)
            .await
            .expect("store the not gesture")
    );
    let mut foreign = item("66666666-4444-4444-8444-444444444444", ROOT);
    foreign.asset_type = 21;
    foreign.flags = 1;
    foreign.avatar_id = uuid(OTHER);
    assert!(
        store
            .store_item(&foreign)
            .await
            .expect("store the foreign gesture")
    );

    assert_eq!(
        ids(&store
            .get_active_gestures(uuid(AGENT))
            .await
            .expect("active gestures")),
        vec![GESTURE.to_string()],
        "only this principal's flagged gesture of asset type 21"
    );
    assert_eq!(
        ids(&store
            .get_active_gestures(uuid(OTHER))
            .await
            .expect("the other principal's gestures")),
        vec!["66666666-4444-4444-8444-444444444444".to_string()],
        "the other principal sees only its own"
    );

    // Asset permissions are the OR of `inventoryCurrentPermissions` over the
    // principal's items with that asset (219-243).
    let mut second = item("77777777-4444-4444-8444-444444444444", ROOT);
    second.inventory_current_permissions = 8;
    assert!(store.store_item(&second).await.expect("store the second"));
    assert_eq!(
        store
            .get_asset_permissions(uuid(AGENT), uuid(ASSET))
            .await
            .expect("permissions"),
        4 | 8,
        "both of the principal's rows with that asset, ORed"
    );
    assert_eq!(
        store
            .get_asset_permissions(uuid(OTHER), uuid(ASSET))
            .await
            .expect("the other principal"),
        0,
        "another principal's rows are not this principal's"
    );
    assert_eq!(
        store
            .get_asset_permissions(uuid(AGENT), uuid(OTHER_ASSET))
            .await
            .expect("a missing asset"),
        0,
        "no row with that asset answers 0"
    );

    // A move adds one to the old parent and to the new (182-204, 263-286).
    assert!(
        store
            .move_item(ITEM_ONE, CHILD)
            .await
            .expect("move the item")
    );
    assert_eq!(
        version(&store, ROOT).await,
        13,
        "the replace at 5, the child, the six items, then the move out of it"
    );
    assert_eq!(version(&store, CHILD).await, 1);
    assert_eq!(
        one_item(&store, "inventoryID", ITEM_ONE)
            .await
            .parent_folder_id,
        uuid(CHILD)
    );
    assert!(
        !store
            .move_item("88888888-4444-4444-8444-444444444444", CHILD)
            .await
            .expect("move a missing item")
    );
    assert_eq!(
        version(&store, CHILD).await,
        1,
        "a missing item moves nothing"
    );

    assert!(
        store
            .move_folder(CHILD, MISSING)
            .await
            .expect("move the folder")
    );
    assert_eq!(
        version(&store, ROOT).await,
        14,
        "the folder move adds one to the old parent too (282-283)"
    );
    assert_eq!(
        version(&store, MISSING).await,
        -1,
        "the new parent is not there"
    );
    assert!(
        !store
            .move_folder(MISSING, ROOT)
            .await
            .expect("move a missing folder")
    );

    // Deleting items by a field list adds one to each folder they were in, and
    // to a folder that held two of them only once (163-180).
    assert!(
        store
            .store_item(&item("99999999-4444-4444-8444-444444444444", ROOT))
            .await
            .expect("store the pair")
    );
    let before = version(&store, ROOT).await;
    assert!(
        store
            .delete_items(&["parentFolderID"], &[ROOT])
            .await
            .expect("delete the items")
    );
    assert_eq!(
        version(&store, ROOT).await,
        before + 1,
        "three items in one folder take that folder's version once"
    );
    assert!(
        store
            .get_items(&["parentFolderID"], &[ROOT])
            .await
            .expect("the rest")
            .is_empty()
    );

    // Deleting items by one field takes the same path and takes the same
    // versions. The pin's comment at 157-158 says the one-field call goes on to
    // the field-list call, whose override is the one that increments.
    let lone = item("aaaaaaaa-4444-4444-8444-444444444444", CHILD);
    assert!(store.store_item(&lone).await.expect("store the lone item"));
    let child_before = version(&store, CHILD).await;
    assert!(
        store
            .delete_item("inventoryID", &lone.inventory_id.to_string())
            .await
            .expect("delete the item")
    );
    assert_eq!(version(&store, CHILD).await, child_before + 1);

    // Nothing matching deletes nothing and answers false, on both paths.
    assert!(
        !store
            .delete_item("inventoryID", "bbbbbbbb-4444-4444-8444-444444444444")
            .await
            .expect("delete a missing item")
    );
    assert!(
        !store
            .delete_items(&["parentFolderID"], &[MISSING])
            .await
            .expect("delete missing items")
    );

    // Deleting folders takes no version at all: the folder handler does not
    // override `Delete` (246-288).
    let root_version = version(&store, ROOT).await;
    assert!(
        store
            .delete_folder("folderID", CHILD)
            .await
            .expect("delete the folder")
    );
    assert_eq!(
        version(&store, ROOT).await,
        root_version,
        "a folder delete adds no version"
    );
    assert!(
        store
            .get_folders(&["folderID"], &[CHILD])
            .await
            .expect("gone")
            .is_empty()
    );
    assert!(
        store
            .delete_folders(&["agentID"], &[AGENT])
            .await
            .expect("delete the folders")
    );
    assert!(
        store
            .get_folders(&["agentID"], &[AGENT])
            .await
            .expect("all gone")
            .is_empty()
    );

    // A read returns the rows in the order the engine returns them, with no
    // `ORDER BY` to sort them, and a field list matches every term.
    wipe(&raw).await;
    let ordered = [
        ("cccccccc-4444-4444-8444-444444444444", AGENT),
        ("dddddddd-4444-4444-8444-444444444444", OTHER),
        ("eeeeeeee-4444-4444-8444-444444444444", AGENT),
    ];
    for (id, agent) in ordered {
        let mut row = item(id, ROOT);
        row.avatar_id = uuid(agent);
        assert!(
            store
                .store_item(&row)
                .await
                .expect("store the ordered item")
        );
    }
    assert_eq!(
        ids(&store
            .get_items(&["avatarID"], &[AGENT])
            .await
            .expect("ordered")),
        vec![
            "cccccccc-4444-4444-8444-444444444444".to_string(),
            "eeeeeeee-4444-4444-8444-444444444444".to_string()
        ],
        "insertion order, not sorted by id"
    );
    assert_eq!(
        store
            .get_items(&["avatarID", "assetID"], &[AGENT, ASSET])
            .await
            .expect("two terms")
            .len(),
        2
    );
    assert!(
        store
            .get_items(&["avatarID", "assetID"], &[AGENT, OTHER_ASSET])
            .await
            .expect("two terms, no match")
            .is_empty()
    );

    // A cell that is not uuid text leaves the zero uuid, and the 32-hex
    // spelling parses, because the pin turns whatever the cell holds into text
    // and parses that (SQLiteGenericTableHandler.cs 194-200).
    wipe(&raw).await;
    insert_mangled(&raw, ITEM_ONE).await;
    let mangled = one_item(&store, "inventoryID", ITEM_ONE).await;
    assert_eq!(mangled.group_id, uuid(ZERO), "a cell that is not a uuid");
    assert_eq!(
        mangled.parent_folder_id,
        uuid(ASSET),
        "the 32-hex spelling parses"
    );
    assert_eq!(mangled.experience_id, uuid(ASSET));

    // The pinned parse trims ASCII space padding and reads without case: the
    // probe of the plugin read a padded lower-case cell and an upper-case
    // dashed one both as the identifier, so the store does the same, with
    // `omv_uuid`, the probed port of that parse.
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, inventoryID, parentFolderID, \
         avatarID, experienceID) \
         VALUES (?, 1, 'n', 'd', 0, 0, 0, 'c', 0, 0, ?, ?, ?, ?)",
    )
    .bind(ASSET)
    .bind(ITEM_THREE)
    .bind(format!(" {ASSET} "))
    .bind(AGENT)
    .bind(ASSET.to_uppercase())
    .execute(&raw)
    .await
    .expect("insert the padded row");
    let padded = one_item(&store, "inventoryID", ITEM_THREE).await;
    assert_eq!(
        padded.parent_folder_id,
        uuid(ASSET),
        "a padded uuid cell parses, as the pin's does"
    );
    assert_eq!(
        padded.experience_id,
        uuid(ASSET),
        "an upper-case uuid cell parses, as the pin's does"
    );

    // Braces, `urn:uuid:` and a leading tab are not UUID text to the pinned
    // parse, which reads them as the zero UUID; `Uuid::parse_str` of a
    // `trim()`-ed cell would read all three as the identifier. The probe of
    // the plugin's `UUID.TryParse` recorded the three (the table Q33a keeps,
    // which `omv_uuid` is the port of), and `inventory_plugins_cross_read`
    // reads these spellings through the pin itself.
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
         creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
         inventoryGroupPermissions, experienceID) \
         VALUES (?, 1, 'n', 'd', 0, 0, 0, 'c', 0, 0, 99, 0, 2000, ?, 0, 0, ?, ?, ?, 0, ?)",
    )
    .bind(ASSET)
    .bind(format!("{{{ASSET}}}"))
    .bind(ITEM_FOUR)
    .bind(format!("urn:uuid:{ASSET}"))
    .bind(AGENT)
    .bind(format!("\t{ASSET}"))
    .execute(&raw)
    .await
    .expect("insert the braced, urn and tab row");
    let spelled = one_item(&store, "inventoryID", ITEM_FOUR).await;
    assert_eq!(
        spelled.group_id,
        uuid(ZERO),
        "a braced uuid cell reads as the zero uuid, as the pin's does"
    );
    assert_eq!(
        spelled.parent_folder_id,
        uuid(ZERO),
        "a urn:uuid: cell reads as the zero uuid, as the pin's does"
    );
    assert_eq!(
        spelled.experience_id,
        uuid(ZERO),
        "a tab-padded uuid cell reads as the zero uuid, as the pin's does"
    );
}

fn ids(rows: &[Item]) -> Vec<String> {
    rows.iter()
        .map(|row| row.inventory_id.to_string())
        .collect()
}

/// How many times a limit id has refused, read from the diagnostics counters.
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

/// The diagnostics counters are process-global and libtest runs `#[tokio::test]`
/// bodies in parallel, so the three bound tests below share this mutex: a refusal
/// from one test landing between the other's `before` snapshot and its re-read
/// would pass the `> before` assertion even when that test's own call never
/// reported through the limit id. Each bound test holds the guard for its whole
/// body, so every counter delta below is a delta of that test's own calls. No
/// other test in this crate moves an `inventory.` counter: the fixture holds no
/// rows, and only these tests seed rows or field lists past the bounds.
static BOUNDS_SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// The three tests that read a PostgreSQL database share this mutex: the
/// cross-read and the two store tests below it, each of which wipes both
/// inventory tables at its start, so running any two together would leave one
/// asserting against the other's rows. The cross-read reaches its database
/// through `FERROAN_INVENTORY_POSTGRES_URL` and the store tests through
/// `FERROAN_POSTGRES_URL`, but `cargo xtask inventory cross postgres` points both
/// at the one container it starts, so the two variable names are not a separation
/// and the mutex is. The store tests take it after [`BOUNDS_SERIAL`] and never in
/// the other order, and the cross-read takes it alone, so no test can wait on a
/// guard another holds while holding one it waits on. No other test in this crate
/// touches `inventoryfolders` or `inventoryitems` on a PostgreSQL database.
static PG_SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// The three bounds a caller or a table can reach, each reporting through its
/// own limit id: a field list past `MAX_FIELDS`, a read past `MAX_ROWS`, and a
/// read past `MAX_ROW_BYTES` of measured text. The pin has no matching cap for
/// any of them, so each is a Ferroan-side refusal listed in `docs/LIMITS.md`.
/// The test below pins the uuid cells to the same bound.
#[tokio::test]
async fn inventory_store_bounds_a_field_list_a_row_count_and_a_row() {
    // Serialised against the other bound test; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let raw = fixture.raw().await;
    wipe(&raw).await;

    // inventory.fields counts names before any of them is matched against the
    // table, so the cap refuses a list whose lengths do not match too.
    let over = ["assetType"; MAX_FIELDS + 1];
    let before = limit_hits(ferroan_diag::INVENTORY_FIELDS);
    assert!(matches!(
        store.get_items(&over, &[]).await,
        Err(StoreError::FieldList)
    ));
    assert!(matches!(
        store.get_folders(&over, &[]).await,
        Err(StoreError::FieldList)
    ));
    assert!(matches!(
        store.delete_items(&over, &[]).await,
        Err(StoreError::FieldList)
    ));
    assert!(
        limit_hits(ferroan_diag::INVENTORY_FIELDS) > before,
        "the field-list bound reports through inventory.fields"
    );
    // The cap itself is not past it.
    assert!(
        store
            .get_items(&["assetType"; MAX_FIELDS], &["1"; MAX_FIELDS])
            .await
            .expect("a field list at the cap is allowed")
            .is_empty()
    );

    // inventory.rows counts the rows a read keeps, and guards the permission
    // OR the same way, which keeps no rows at all.
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, inventoryID, parentFolderID, \
         avatarID) \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?) \
         SELECT ?, 1, 'row', 'desc', 0, 4, 0, 'creator', 0, 0, \
                printf('%08x-0000-4000-8000-000000000001', i), ?, ? \
         FROM n",
    )
    .bind((MAX_ROWS + 1) as i64)
    .bind(ASSET)
    .bind(ROOT)
    .bind(AGENT)
    .execute(&raw)
    .await
    .expect("seed one row past the count");
    let before = limit_hits(ferroan_diag::INVENTORY_ROWS);
    assert!(matches!(
        store.get_items(&["avatarID"], &[AGENT]).await,
        Err(StoreError::Limit)
    ));
    assert!(matches!(
        store.get_asset_permissions(uuid(AGENT), uuid(ASSET)).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::INVENTORY_ROWS) > before,
        "the row bound reports through inventory.rows"
    );
    wipe(&raw).await;

    // inventory.row-bytes counts the text a read keeps, so one row past it
    // refuses on its own.
    let wide = Fixture::new();
    let wide_store = wide.store().await;
    let wide_raw = wide.raw().await;
    wipe(&wide_raw).await;
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, inventoryID, parentFolderID, \
         avatarID) \
         VALUES (?, 1, ?, 'desc', 0, 4, 0, 'creator', 0, 0, ?, ?, ?)",
    )
    .bind(ASSET)
    .bind("x".repeat(MAX_ROW_BYTES + 1))
    .bind(PIN_ITEM)
    .bind(ROOT)
    .bind(AGENT)
    .execute(&wide_raw)
    .await
    .expect("seed one wide row");
    let before = limit_hits(ferroan_diag::INVENTORY_ROW_BYTES);
    assert!(matches!(
        wide_store.get_items(&["avatarID"], &[AGENT]).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::INVENTORY_ROW_BYTES) > before,
        "the text bound reports through inventory.row-bytes"
    );
}

/// The uuid columns are text of unbounded length in SQLite: the schema's
/// `varchar(36)` and `char(36)` do not bound a cell, and the pin's own
/// `MoveItem` binds the caller's text into `parentFolderID` without a cut
/// (`SQLiteXInventoryData.cs` 182-203). The row bound measures those cells
/// with the rest of the row's text and refuses the read, per row and across
/// the rows of one read, on both tables. Which of the two checks refuses is
/// not observable through the API — both answer `StoreError::Limit` and both
/// report `inventory.row-bytes` — so the half-bound pair below is what pins
/// the running total to the uuid cells specifically.
#[tokio::test]
async fn inventory_store_bounds_the_uuid_cells_of_both_tables() {
    // Serialised against the other bound test; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let fixture = Fixture::new();
    let store = fixture.store().await;
    let raw = fixture.raw().await;
    wipe(&raw).await;
    let huge = "x".repeat(MAX_ROW_BYTES + 1);

    // One item whose `avatarID` holds more text than the whole bound, read
    // through a field the huge cell is not.
    sqlx::query(
        "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
         inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
         inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
         creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
         inventoryGroupPermissions, experienceID) \
         VALUES (?, 1, 'n', 'd', 0, 0, 0, 'creator', 0, 0, 99, 0, 2000, ?, 0, 0, ?, ?, ?, 0, ?)",
    )
    .bind(ASSET)
    .bind(ZERO)
    .bind(PIN_ITEM)
    .bind(ROOT)
    .bind(&huge)
    .bind(ZERO)
    .execute(&raw)
    .await
    .expect("insert the uuid-wide item");
    let before = limit_hits(ferroan_diag::INVENTORY_ROW_BYTES);
    assert!(matches!(
        store.get_items(&["creatorID"], &["creator"]).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::INVENTORY_ROW_BYTES) > before,
        "an item uuid cell past the bound reports through inventory.row-bytes"
    );
    wipe(&raw).await;

    // The folder table measures its three uuid columns the same way.
    sqlx::query(
        "INSERT INTO inventoryfolders (folderName, type, version, folderID, agentID, \
         parentFolderID) VALUES ('Root', 0, 0, ?, ?, ?)",
    )
    .bind(ROOT)
    .bind(AGENT)
    .bind(&huge)
    .execute(&raw)
    .await
    .expect("insert the uuid-wide folder");
    let before = limit_hits(ferroan_diag::INVENTORY_ROW_BYTES);
    assert!(matches!(
        store.get_folders(&["folderID"], &[ROOT]).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::INVENTORY_ROW_BYTES) > before,
        "a folder uuid cell past the bound reports through inventory.row-bytes"
    );
    wipe(&raw).await;

    // Two rows whose uuid cells each stay under the bound: every row passes
    // on its own, and the read that keeps both refuses on the running total.
    let half = "x".repeat(MAX_ROW_BYTES / 2 + 1);
    for id in [ITEM_ONE, ITEM_TWO] {
        sqlx::query(
            "INSERT INTO inventoryitems (assetID, assetType, inventoryName, \
             inventoryDescription, inventoryNextPermissions, \
             inventoryCurrentPermissions, invType, creatorID, \
             inventoryBasePermissions, inventoryEveryOnePermissions, inventoryID, \
             parentFolderID, avatarID) \
             VALUES (?, 1, 'n', 'd', 0, 0, 0, 'creator', 0, 0, ?, ?, ?)",
        )
        .bind(ASSET)
        .bind(id)
        .bind(ROOT)
        .bind(&half)
        .execute(&raw)
        .await
        .expect("insert a uuid-half item");
    }
    let before = limit_hits(ferroan_diag::INVENTORY_ROW_BYTES);
    assert!(matches!(
        store.get_items(&["creatorID"], &["creator"]).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::INVENTORY_ROW_BYTES) > before,
        "uuid cells across two rows report through inventory.row-bytes"
    );
}

/// `cargo xtask inventory cross sqlite` runs this with `FERROAN_INVENTORY_ORACLE`
/// and `FERROAN_INVENTORY_CROSS=1` set. Rust writes rows and the pinned plugin
/// reads them, then the plugin writes and Rust reads, then each reads what the
/// other changed underneath it, and the two finally read raw uuid spellings
/// the pin's `UUID.TryParse` and Rust's `cell_uuid` must answer alike.
#[tokio::test]
async fn inventory_plugins_cross_read() {
    let Ok(oracle) = std::env::var("FERROAN_INVENTORY_ORACLE") else {
        eprintln!("FERROAN_INVENTORY_ORACLE is unset; inventory cross-read was not run");
        return;
    };
    if oracle.is_empty() || std::env::var("FERROAN_INVENTORY_CROSS").ok().as_deref() != Some("1") {
        eprintln!("FERROAN_INVENTORY_CROSS is unset; inventory cross-read was not run");
        return;
    }

    let fixture = Fixture::new();
    let ado = format!(
        "Data Source={};Version=3;Pooling=False;",
        fixture.path.display()
    );

    // Rust writes, the pin reads.
    let store = fixture.store().await;
    wipe(&fixture.raw().await).await;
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
    assert!(
        store
            .store_item(&item(ITEM_ONE, CHILD))
            .await
            .expect("the rust item")
    );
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

    assert_rows(
        &csharp(
            &oracle,
            &ado,
            "get-folders",
            &json!({"fields": ["agentID"], "vals": [AGENT]}),
        ),
        &rust_folders,
        folder_json,
    );
    assert_rows(
        &csharp(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": ["avatarID"], "vals": [AGENT]}),
        ),
        &rust_items,
        item_json,
    );
    assert_rows(
        &csharp(
            &oracle,
            &ado,
            "get-active-gestures",
            &json!({"principal_id": AGENT}),
        ),
        &rust_gestures,
        item_json,
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-asset-permissions",
            &json!({"principal_id": AGENT, "asset_id": ASSET})
        )["permissions"],
        json!(rust_permissions),
        "the pin ORs the same permissions Rust read"
    );
    // The cut Rust made is the cut the pin makes: the same bytes reach the
    // database either way, and the pin reads them back as text.
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-folders",
            &json!({"fields": ["folderID"], "vals": [CHILD]})
        )["rows"][0]["folderName"],
        json!(format!("{}{REPLACEMENT}", filled('x', 63))),
        "a folder name past the 64-unit cut"
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": ["inventoryID"], "vals": [GESTURE]})
        )["rows"][0]["inventoryName"],
        json!(filled('n', 63)),
        "an item name past the 64-unit cut"
    );
    // The stored text is what the pin looks up, so an uppercase identifier
    // finds nothing and the lowercase one finds the row.
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "get-folders",
            &json!({"fields": ["folderID"], "vals": [ROOT.to_uppercase()]})
        )["count"],
        json!(0)
    );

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
    let store = fixture.store().await;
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
    store.close().await;

    assert_rows(&pin_folders, &rust_folders, folder_json);
    assert_rows(&pin_items, &rust_items, item_json);
    assert_rows(&pin_gestures, &rust_gestures, item_json);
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
    // The three version bumps the row names: the pin's two stores and its two
    // moves, on the folders Rust and the pin each wrote.
    assert_eq!(
        child_version, 2,
        "the item stored under it and the pin's item move out of it"
    );
    assert_eq!(
        root_version, 3,
        "Rust's two stores and the pin's move-folder in"
    );

    // Each reads what the other changed underneath it.
    let store = fixture.store().await;
    let mut replaced = folder(PIN_ROOT, "Rust replaces the pin", 9, MISSING);
    replaced.agent_id = uuid(OTHER);
    assert!(
        store
            .store_folder(&replaced)
            .await
            .expect("replace the pin folder")
    );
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

    // The two cuts and the gesture constant, bound to the plugin itself rather
    // than to the test that names them: Rust stores the text the plugin cuts
    // and reports, and both reach the database with the same bytes.
    assert_eq!(
        csharp(&oracle, &ado, "gesture-asset-type", &json!({}))["asset_type"],
        json!(GESTURE_ASSET_TYPE),
        "the asset type the gesture query binds is the pin's own enum"
    );
    let cut_store = fixture.store().await;
    let cut_folder = "77777777-4444-4444-8444-444444444444";
    let split = format!("{}{STAR}tail", filled('x', 63));
    assert!(
        cut_store
            .store_folder(&folder(cut_folder, &split, 0, MISSING))
            .await
            .expect("store the folder Rust cuts")
    );
    assert_eq!(
        csharp(
            &oracle,
            &ado,
            "cut",
            &json!({"text": split, "kind": "substring-64"})
        )["cut_utf8_hex"],
        json!(hex(&one_folder(&cut_store, "folderID", cut_folder)
            .await
            .folder_name)),
        "the pin's Substring and Rust's folder cut store the same bytes"
    );

    let cut_item = "88888888-4444-4444-8444-444444444444";
    let mut cut_row = item(cut_item, ROOT);
    cut_row.inventory_name = format!("{}{STAR}", filled('n', 63));
    cut_row.inventory_description = format!("{}{STAR}", filled('d', 127));
    assert!(
        cut_store
            .store_item(&cut_row)
            .await
            .expect("store the item Rust cuts")
    );
    let cut = one_item(&cut_store, "inventoryID", cut_item).await;
    for (kind, text, stored, units) in [
        (
            "truncate-64",
            cut_row.inventory_name.clone(),
            cut.inventory_name.clone(),
            63,
        ),
        (
            "truncate-128",
            cut_row.inventory_description,
            cut.inventory_description,
            127,
        ),
    ] {
        assert_eq!(
            stored.encode_utf16().count(),
            units,
            "the {kind} cut leaves {units} units"
        );
        assert_eq!(
            csharp(&oracle, &ado, "cut", &json!({"text": text, "kind": kind}))["cut_utf8_hex"],
            json!(hex(&stored)),
            "the pin's {kind} and Rust's item cut store the same bytes"
        );
    }
    cut_store.close().await;

    // The raw uuid spellings a mixed grid can hold, seeded as rows no store
    // writes and read through both readers on the one file: the pin's
    // `UUID.TryParse` (`SQLiteGenericTableHandler.cs` 194-200) reads the
    // space padding, the 32-hex spelling and the upper case as the identifier
    // and reads the braces, the `urn:uuid:` and the leading tab as the zero
    // UUID. Rust's `cell_uuid` must answer the same for every one, or it reads
    // a real id where the pin reads zero and `delete_items` increments a
    // different folder's version than the pin's does.
    let raw = fixture.raw().await;
    let spelling_id = |index: usize| format!("97979797-5555-4555-8555-{:012}", index);
    let spellings = [
        (format!("{{{ASSET}}}"), ZERO),
        (format!("urn:uuid:{ASSET}"), ZERO),
        (format!("\t{ASSET}"), ZERO),
        (format!(" {ASSET} "), ASSET),
        (ASSET_HEX.to_string(), ASSET),
        (ASSET.to_uppercase(), ASSET),
        ("not-a-uuid".to_string(), ZERO),
    ];
    for (index, (spelling, _)) in spellings.iter().enumerate() {
        sqlx::query(
            "INSERT INTO inventoryitems (assetID, assetType, inventoryName, inventoryDescription, \
             inventoryNextPermissions, inventoryCurrentPermissions, invType, creatorID, \
             inventoryBasePermissions, inventoryEveryOnePermissions, salePrice, saleType, \
             creationDate, groupID, groupOwned, flags, inventoryID, parentFolderID, avatarID, \
             inventoryGroupPermissions, experienceID) \
             VALUES (?, 1, 'n', 'd', 0, 0, 0, 'c', 0, 0, 99, 0, 2000, ?, 0, 0, ?, ?, ?, 0, ?)",
        )
        .bind(ASSET)
        .bind(spelling)
        .bind(spelling_id(index))
        .bind(ROOT)
        .bind(SPELLING_AGENT)
        .bind(ZERO)
        .execute(&raw)
        .await
        .expect("insert a raw spelling row");
    }
    let spelling_store = fixture.store().await;
    let rust_spellings = spelling_store
        .get_items(&["avatarID"], &[SPELLING_AGENT])
        .await
        .expect("the rust spelling rows");
    spelling_store.close().await;
    let pin_spellings = csharp(
        &oracle,
        &ado,
        "get-items",
        &json!({"fields": ["avatarID"], "vals": [SPELLING_AGENT]}),
    );
    assert_rows(&pin_spellings, &rust_spellings, item_json);
    // The parse the pin itself answers for each raw row, so the comparison
    // above is bound to the spelling's semantics and not only to the two
    // readers agreeing.
    for (index, (_, expected)) in spellings.iter().enumerate() {
        let id = spelling_id(index);
        let row = pin_spellings["rows"]
            .as_array()
            .expect("the spelling rows")
            .iter()
            .find(|row| row["inventoryID"] == json!(id))
            .unwrap_or_else(|| panic!("the pin read no row for {id}"));
        assert_eq!(
            row["groupID"],
            json!(expected),
            "the pin's own parse of the raw spelling of row {index}"
        );
    }
}

/// The UTF-8 bytes of `text` in upper-case hex, the spelling the oracle
/// reports with `Convert.ToHexString`.
fn hex(text: &str) -> String {
    text.bytes().map(|byte| format!("{byte:02X}")).collect()
}

fn assert_rows<T>(reply: &Value, expected: &[T], json_of: fn(&T) -> Value) {
    let rows = reply["rows"].as_array().expect("rows");
    assert_eq!(reply["count"], json!(expected.len()), "the row count");
    assert_eq!(rows.len(), expected.len(), "the rows");
    for (row, want) in rows.iter().zip(expected) {
        assert_eq!(row, &json_of(want), "one row, in the order both read it");
    }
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

fn scrub(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    loop {
        let lower = rest.to_ascii_lowercase();
        let Some(at) = lower.find("password") else {
            result.push_str(rest);
            break;
        };
        result.push_str(&rest[..at + "password".len()]);
        rest = &rest[at + "password".len()..];
        let trimmed = rest.trim_start();
        result.push_str(&rest[..rest.len() - trimmed.len()]);
        rest = trimmed;
        if let Some(stripped) = rest.strip_prefix('=') {
            result.push_str("=redacted");
            let end = stripped
                .find(|ch: char| ch == ';' || ch.is_whitespace())
                .unwrap_or(stripped.len());
            rest = &stripped[end..];
        }
    }
    result
}

// ---------------------------------------------------------------------------
// PostgreSQL (P1.5c, Q28c)
// ---------------------------------------------------------------------------

/// Extra identifiers this phase seeds, each one a row a wrong filter would keep
/// or drop. `GESTURE_OFF` is a gesture that is not flagged, `NOT_GESTURE` is a
/// flagged item that is not a gesture, `OTHER_AGENT_GESTURE` is a flagged
/// gesture of another principal, and the three `PERM_*` rows differ in the
/// permissions they OR and the asset or principal they belong to.
const GESTURE_OFF: &str = "44444444-4444-4444-8444-444444444441";
const NOT_GESTURE: &str = "44444444-4444-4444-8444-444444444442";
const OTHER_AGENT_GESTURE: &str = "44444444-4444-4444-8444-444444444443";
const PERM_TWO: &str = "44444444-4444-4444-8444-444444444444";
const PERM_OTHER: &str = "44444444-4444-4444-8444-444444444445";
const GROUP_ITEM: &str = "44444444-4444-4444-8444-444444444446";

/// `cargo xtask inventory cross postgres` runs this with `FERROAN_INVENTORY_ORACLE`,
/// `FERROAN_INVENTORY_CROSS=1`, `FERROAN_INVENTORY_ADO` (the pin's Npgsql string)
/// and `FERROAN_INVENTORY_POSTGRES_URL` (this store's) set, on a throwaway
/// PostgreSQL 16 database loaded from `fixtures/db/postgres/schema.sql`. It
/// skips with a printed reason when that command has not built it.
///
/// Four things are compared here, not only the rows.
///
/// The four statements TB274 records are the pin's refusals, so each one is
/// asserted on its own text and SQL state beside the rows Ferroan answers for
/// it: an implementation that matched the pin would answer the refusal, and an
/// implementation that fixed the wrong statement would leave another refused.
///
/// The folder versions are the evidence for `IncrementFolderVersion`. The pin's
/// own store leaves a parent at 0, because its statement is refused and its
/// `catch` swallows that; Ferroan's adds one. Both sides then read the same
/// cells, so the version a row carries is compared and not only counted.
///
/// `groupOwned` is the pin's lost flag: `CreateParameterValue` compares an
/// `int`'s text with `"true"`, so an item stored with 1 is stored false. Both
/// sides read 0 and the raw cell is checked to be false, which is what makes
/// the match a comparison and not an absence.
///
/// And the gesture and permission filters are seeded so a wrong filter, order
/// or principal fails: four rows that must not be in the gesture list and three
/// whose permissions must OR to a value only the right three reach.
#[tokio::test]
async fn inventory_plugins_cross_read_postgres() {
    let Some((oracle, ado, url)) = pg_gate() else {
        return;
    };
    // This test wipes and mutates the same two tables the two store tests assert
    // against, and `cargo xtask inventory cross postgres` points
    // FERROAN_POSTGRES_URL at the same database it gives
    // FERROAN_INVENTORY_POSTGRES_URL, so it takes the same mutex rather than
    // relying on the single-test-thread invocation. See [`PG_SERIAL`].
    let _serial = PG_SERIAL.lock().await;
    let raw = pg_raw(&url).await;
    wipe_pg(&raw).await;

    // Rust writes, the pin reads.
    let store = pg_store(&url).await;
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
    assert!(
        store
            .store_item(&item(ITEM_ONE, CHILD))
            .await
            .expect("the rust item")
    );

    // The three rows a wrong gesture filter would keep or drop, beside the
    // gesture above: an unflagged gesture, a flagged non-gesture and another
    // principal's gesture. A filter on the asset type alone keeps the first and
    // the third, one on the flag alone keeps the second and the third, and one
    // on the principal alone keeps all three.
    let mut off = item(GESTURE_OFF, ROOT);
    off.asset_type = 21;
    off.flags = 0;
    assert!(store.store_item(&off).await.expect("the unflagged gesture"));
    let mut not = item(NOT_GESTURE, ROOT);
    not.asset_type = 1;
    not.flags = 1;
    assert!(
        store
            .store_item(&not)
            .await
            .expect("the flagged non-gesture")
    );
    let mut elsewhere = item(OTHER_AGENT_GESTURE, ROOT);
    elsewhere.asset_type = 21;
    elsewhere.flags = 1;
    elsewhere.avatar_id = uuid(OTHER);
    elsewhere.inventory_current_permissions = 8;
    assert!(
        store
            .store_item(&elsewhere)
            .await
            .expect("the other principal's gesture")
    );

    // The rows the permission read has to separate. Four match (AGENT, ASSET):
    // the gesture at 4, this one at 16, the group-owned item at 4 again and
    // ITEM_ONE at 0. The OR of those four is 20 and the sum of the same four
    // cells is 24, so the bits the gesture row and the group-owned row share are
    // what tells `bit_or` apart from an addition. The other asset's 32 and the
    // other principal's 8 match neither term of this read.
    let mut two = item(PERM_TWO, ROOT);
    two.inventory_current_permissions = 16;
    assert!(
        store
            .store_item(&two)
            .await
            .expect("the second permissions row")
    );
    let mut other_asset = item(PERM_OTHER, ROOT);
    other_asset.asset_id = uuid(OTHER_ASSET);
    other_asset.inventory_current_permissions = 32;
    assert!(
        store
            .store_item(&other_asset)
            .await
            .expect("the other asset's row")
    );
    let mut group = item(GROUP_ITEM, ROOT);
    group.group_owned = 1;
    // The gesture row's own bits, so the four matching cells OR to 20 and add to
    // 24. This row is TB275's, and giving it the same bits is what makes the
    // assertion below tell `bit_or` apart from a sum.
    group.inventory_current_permissions = 4;
    assert!(
        store
            .store_item(&group)
            .await
            .expect("the group-owned item")
    );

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
    let rust_other_permissions = store
        .get_asset_permissions(uuid(AGENT), uuid(OTHER_ASSET))
        .await
        .expect("rust other permissions");
    let rust_elsewhere_permissions = store
        .get_asset_permissions(uuid(OTHER), uuid(ASSET))
        .await
        .expect("rust other principal permissions");
    store.close().await;

    // Every row both sides read, field by field and in neither side's order.
    let pin_folders = pg_call(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["agentID"], "vals": [AGENT]}),
    );
    assert_folders(&pin_folders, &rust_folders);
    let pin_items = pg_call(
        &oracle,
        &ado,
        "get-items",
        &json!({"fields": ["avatarID"], "vals": [AGENT]}),
    );
    assert_items(&pin_items, &rust_items);

    // The gesture filter: one row of the six, and it is the flagged gesture of
    // this principal. The pin refuses the statement, so what its caller gets is
    // the refusal, and Ferroan answers the row.
    assert_eq!(
        rust_gestures.len(),
        1,
        "one active gesture of the eight items seeded: {:?}",
        rust_gestures
            .iter()
            .map(|row| row.inventory_id.to_string())
            .collect::<Vec<_>>()
    );
    assert_eq!(rust_gestures[0].inventory_id, uuid(GESTURE));
    assert_eq!(rust_gestures[0].flags, 1);
    assert_eq!(rust_gestures[0].asset_type, GESTURE_ASSET_TYPE);
    let refused = pg_guarded(
        &oracle,
        &ado,
        "get-active-gestures",
        &json!({"principal_id": AGENT}),
    );
    assert_refused(
        &refused,
        "get-active-gestures",
        "column \"avatarid\" does not exist",
        "the pin's GetActiveGestures names avatarID without quotes",
    );

    // The permission OR: 4 over the gesture and 16 over the second row, and
    // neither the other asset's 32 nor the other principal's rows.
    assert_eq!(
        rust_permissions, 20,
        "4 OR 16, and not the other principal's 8"
    );
    assert_eq!(rust_other_permissions, 32);
    assert_eq!(
        rust_elsewhere_permissions, 8,
        "the other principal's own row is 8 and is not in this principal's OR"
    );
    let refused = pg_guarded(
        &oracle,
        &ado,
        "get-asset-permissions",
        &json!({"principal_id": AGENT, "asset_id": ASSET}),
    );
    assert_refused(
        &refused,
        "get-asset-permissions",
        "column \"inventorycurrentpermissions\" does not exist",
        "the pin's GetAssetPermissions names inventoryCurrentPermissions without quotes",
    );

    // The cut Rust made is the cut the pin makes, and PostgreSQL's own
    // `character varying(64)` counts the 64 characters the cut leaves.
    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "get-folders",
            &json!({"fields": ["folderID"], "vals": [CHILD]})
        )["rows"][0]["folderName"],
        json!(format!("{}{REPLACEMENT}", filled('x', 63))),
        "a folder name past the 64-unit cut"
    );
    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "cut",
            &json!({
                "text": format!("{}{STAR}", filled('x', 63)), "kind": "substring-64"
            })
        )["cut_utf8_hex"],
        json!(hex(&format!("{}{REPLACEMENT}", filled('x', 63)))),
        "the pin's own Substring answers the bytes Rust stored"
    );
    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": ["inventoryID"], "vals": [GESTURE]})
        )["rows"][0]["inventoryName"],
        json!(filled('n', 63)),
        "an item name past the 64-unit cut"
    );

    // `groupOwned`: stored with 1, stored false, and read as 0 by both.
    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": ["inventoryID"], "vals": [GROUP_ITEM]})
        )["rows"][0]["groupOwned"],
        json!(0),
        "the pin reads the flag it stored as false"
    );
    assert_eq!(
        rust_items
            .iter()
            .find(|row| row.inventory_id.to_string() == GROUP_ITEM)
            .expect("the group-owned item")
            .group_owned,
        0,
        "Rust reads the same false"
    );
    let cell: (bool,) =
        sqlx::query_as("SELECT \"groupOwned\" FROM inventoryitems WHERE \"inventoryID\" = $1")
            .bind(Uuid::parse_str(GROUP_ITEM).expect("the identifier"))
            .fetch_one(&raw)
            .await
            .expect("the stored cell");
    assert!(
        !cell.0,
        "the pin stored false for an item stored with 1 (TB275)"
    );

    // The versions Ferroan's stores added, which the pin's own store would not
    // have added, read the same on both sides.
    // Eight stores went into ROOT: the child folder, the gesture, the three
    // gesture-filter rows, the two permission rows and the group-owned item.
    assert_eq!(pg_version(&raw, ROOT).await, 8, "the stored folder row");
    assert_eq!(
        pin_folders["rows"]
            .as_array()
            .expect("the folder rows")
            .iter()
            .find(|row| row["folderID"] == json!(ROOT))
            .expect("the root row")["version"],
        json!(8),
        "the pin reads the version Ferroan's stores added"
    );
    assert_eq!(pg_version(&raw, CHILD).await, 1);

    // The pin writes on top of Rust's rows, then reads them itself.
    // The pin stores a folder name past the 64-unit cut. The name is 70 `x`
    // and not the split surrogate this file uses elsewhere, because the pin's
    // `Substring` cut of a name ending inside a pair leaves a lone high
    // surrogate and Npgsql cannot encode one: on SQLite the pin stores it as
    // U+FFFD (TB272), and on PostgreSQL the store throws
    // `EncoderFallbackException` before a byte reaches the table. The cut
    // itself is still compared below, through the oracle's `cut` operation and
    // through the row Rust stored and the pin read.
    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "store-folder",
            &json!({"folder": {
                "folderName": filled('x', 70),
                "type": 8, "version": 3, "folderID": PIN_ROOT,
                "agentID": AGENT, "parentFolderID": MISSING
            }})
        )["stored"],
        json!(true),
        "the pin stores a folder"
    );
    let split = pg_guarded(
        &oracle,
        &ado,
        "store-folder",
        &json!({"folder": {
            "folderName": format!("{}{STAR}tail", filled('x', 63)),
            "type": 8, "version": 3, "folderID": "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee",
            "agentID": AGENT, "parentFolderID": MISSING
        }}),
    );
    assert_eq!(split["ok"], json!(false));
    assert!(
        split["error"]
            .as_str()
            .unwrap_or_default()
            .contains("EncoderFallbackException"),
        "the pin's Substring cut of a split pair cannot be encoded by Npgsql, \
         which is TB272's folder half on this backend: {split}"
    );
    assert_eq!(
        pg_call(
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
        pg_call(
            &oracle,
            &ado,
            "store-item",
            &json!({"item": {
                "assetID": OTHER_ASSET, "assetType": 21,
                "inventoryName": format!("{}{STAR}", filled('n', 63)),
                "inventoryDescription": format!("{}{STAR}", filled('d', 127)),
                "inventoryNextPermissions": 0, "inventoryCurrentPermissions": 64,
                "invType": 0, "creatorID": "pin", "inventoryBasePermissions": 0,
                "inventoryEveryOnePermissions": 0, "salePrice": 7, "saleType": 0,
                "creationDate": 1234, "groupID": ZERO, "groupOwned": 1, "flags": 1,
                "inventoryID": PIN_ITEM, "parentFolderID": PIN_CHILD, "avatarID": AGENT,
                "inventoryGroupPermissions": 0, "experienceID": ZERO
            }})
        )["inventoryDescription_units"],
        json!(127),
        "the pin cut the description to 127 units"
    );

    // The pin's own store leaves a parent's version alone: `IncrementFolderVersion`
    // names `folderID` without quotes, PostgreSQL refuses it and its `catch`
    // answers false, which both callers ignore. PIN_CHILD was just stored under
    // PIN_ROOT, so PIN_ROOT is still at the version its own row carried.
    assert_eq!(
        pg_version(&raw, PIN_ROOT).await,
        3,
        "the pin stored a folder under PIN_ROOT and its version did not move (TB274)"
    );
    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "get-folders",
            &json!({"fields": ["folderID"], "vals": [PIN_ROOT]})
        )["rows"][0]["version"],
        json!(3),
        "the pin reads the version its own store left alone"
    );

    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "move-item",
            &json!({"id": ITEM_ONE, "new_parent": PIN_CHILD})
        )["moved"],
        json!(true),
        "the pin moves an item Rust wrote"
    );

    // `MoveFolder` is the third refused statement, and it throws rather than
    // answering false, so the pin's caller gets the exception. Ferroan quotes
    // the two column names and moves the folder.
    let refused = pg_guarded(
        &oracle,
        &ado,
        "move-folder",
        &json!({"id": PIN_CHILD, "new_parent": ROOT}),
    );
    assert_refused(
        &refused,
        "move-folder",
        "column \"folderid\" does not exist",
        "the pin's MoveFolder names folderID without quotes",
    );
    let store = pg_store(&url).await;
    assert!(
        store
            .move_folder(PIN_CHILD, ROOT)
            .await
            .expect("Rust moves the folder the pin cannot")
    );
    assert_eq!(
        one_folder_pg(&store, "folderID", PIN_CHILD)
            .await
            .parent_folder_id,
        uuid(ROOT),
        "the move Ferroan made is stored"
    );
    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "get-folders",
            &json!({"fields": ["folderID"], "vals": [PIN_CHILD]})
        )["rows"][0]["parentFolderID"],
        json!(ROOT),
        "and the pin reads the parent Ferroan moved it to"
    );

    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "delete-items",
            &json!({"fields": ["avatarID"], "vals": [OTHER]})
        )["deleted"],
        json!(true),
        "the pin deletes the other principal's items"
    );
    // ROOT was 8 after the ten stores of phase 1 and Ferroan's `move_folder`
    // added one to it as the new parent. The delete the pin just ran added
    // none: `PGSQLItemHandler` does not override `Delete`, so the field-list
    // override the SQLite item handler runs, which collects the parents and
    // adds one to each, never runs here.
    assert_eq!(
        pg_version(&raw, ROOT).await,
        9,
        "the pin's delete of the other principal's items added no version"
    );

    // Rust reads what the pin wrote.
    let rust_folders = store
        .get_folders(&["agentID"], &[AGENT])
        .await
        .expect("rust folders");
    let rust_items = store
        .get_items(&["avatarID"], &[AGENT])
        .await
        .expect("rust items");
    let pin_folders = pg_call(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["agentID"], "vals": [AGENT]}),
    );
    let pin_items = pg_call(
        &oracle,
        &ado,
        "get-items",
        &json!({"fields": ["avatarID"], "vals": [AGENT]}),
    );
    assert_folders(&pin_folders, &rust_folders);
    assert_items(&pin_items, &rust_items);
    let pin_root = one_folder_pg(&store, "folderID", PIN_ROOT).await;
    assert_eq!(
        pin_root.folder_name,
        filled('x', 64),
        "the pin's own Substring cut, stored and read back"
    );
    let pin_item = one_item_pg(&store, "inventoryID", PIN_ITEM).await;
    assert_eq!(pin_item.inventory_name, filled('n', 63));
    assert_eq!(pin_item.inventory_description, filled('d', 127));
    assert_eq!(pin_item.sale_price, 7);
    assert_eq!(pin_item.creation_date, 1234);
    assert_eq!(pin_item.creator_id, "pin");
    assert_eq!(pin_item.group_owned, 0, "the pin's lost flag, read back");
    let moved = one_item_pg(&store, "inventoryID", ITEM_ONE).await;
    assert_eq!(
        moved.parent_folder_id,
        uuid(PIN_CHILD),
        "the pin's move is stored"
    );
    store.close().await;

    // Each reads what the other changed underneath it.
    let store = pg_store(&url).await;
    let mut replaced = folder(PIN_ROOT, "Rust replaces the pin", 9, MISSING);
    replaced.agent_id = uuid(OTHER);
    assert!(
        store
            .store_folder(&replaced)
            .await
            .expect("replace the pin folder")
    );
    assert!(
        store
            .delete_item("inventoryID", PIN_ITEM)
            .await
            .expect("Rust deletes the pin's item")
    );
    store.close().await;

    let replaced = pg_call(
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
        pg_call(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": ["inventoryID"], "vals": [PIN_ITEM]})
        )["count"],
        json!(0),
        "the pin reads the row Rust deleted"
    );

    // The gesture constant, bound to the plugin rather than to the test that
    // names it, and the two item cuts, which reach a PostgreSQL
    // `character varying` the same bytes.
    assert_eq!(
        pg_call(&oracle, &ado, "gesture-asset-type", &json!({}))["asset_type"],
        json!(GESTURE_ASSET_TYPE),
        "the asset type the gesture query binds is the pin's own enum"
    );
    let cut_store = pg_store(&url).await;
    let cut_folder = "77777777-4444-4444-8444-444444444444";
    let split = format!("{}{STAR}tail", filled('x', 63));
    assert!(
        cut_store
            .store_folder(&folder(cut_folder, &split, 0, MISSING))
            .await
            .expect("store the folder Rust cuts")
    );
    assert_eq!(
        pg_call(
            &oracle,
            &ado,
            "cut",
            &json!({"text": split, "kind": "substring-64"})
        )["cut_utf8_hex"],
        json!(hex(&one_folder_pg(&cut_store, "folderID", cut_folder)
            .await
            .folder_name)),
        "the pin's Substring and Rust's folder cut store the same bytes"
    );
    let cut_item = "88888888-4444-4444-8444-444444444444";
    let mut cut_row = item(cut_item, ROOT);
    cut_row.inventory_name = format!("{}{STAR}", filled('n', 63));
    cut_row.inventory_description = format!("{}{STAR}", filled('d', 127));
    assert!(
        cut_store
            .store_item(&cut_row)
            .await
            .expect("store the item Rust cuts")
    );
    let cut = one_item_pg(&cut_store, "inventoryID", cut_item).await;
    for (kind, text, stored, units) in [
        (
            "truncate-64",
            cut_row.inventory_name.clone(),
            cut.inventory_name.clone(),
            63,
        ),
        (
            "truncate-128",
            cut_row.inventory_description,
            cut.inventory_description,
            127,
        ),
    ] {
        assert_eq!(
            stored.encode_utf16().count(),
            units,
            "the {kind} cut leaves {units} units"
        );
        assert_eq!(
            pg_call(&oracle, &ado, "cut", &json!({"text": text, "kind": kind}))["cut_utf8_hex"],
            json!(hex(&stored)),
            "the pin's {kind} and Rust's item cut store the same bytes"
        );
    }
    cut_store.close().await;

    // The integer parse both sides apply to a field-list value, end to end
    // through the pin's own `GetItems` rather than through a table of
    // expectations. `CreateParameterValue` runs `int.TryParse` on the text and
    // binds 0 when it is not a number (`PGSQLManager.cs` 214), so a
    // space-padded number finds the rows and the other two, which the pin does
    // not read as numbers, find none. Both sides answer the same rows for all
    // three, and the middle one is the case a Rust `trim` would get wrong: the
    // pin does not skip a non-breaking space.
    let parse_store = pg_store(&url).await;
    let parse_item = "77777777-4444-4444-8444-444444444449";
    let mut parse_row = item(parse_item, ROOT);
    parse_row.asset_type = GESTURE_ASSET_TYPE;
    assert!(
        parse_store
            .store_item(&parse_row)
            .await
            .expect("the parse row stores")
    );
    for (value, found) in [(" 21 ", true), ("\u{a0}21", false), ("21x", false)] {
        let reply = pg_call(
            &oracle,
            &ado,
            "get-items",
            &json!({"fields": ["assetType"], "vals": [value]}),
        );
        let rows = parse_store
            .get_items(&["assetType"], &[value])
            .await
            .expect("the field list parses");
        assert_eq!(
            reply["count"],
            json!(rows.len()),
            "the pin's own GetItems and this store answer the same rows for {value:?}"
        );
        assert_items(&reply, &rows);
        assert_eq!(
            rows.is_empty(),
            !found,
            "{value:?} is {} a number to both sides",
            if found { "" } else { "not " }
        );
    }
    // Every input of the always-on table, against the runtime itself and not
    // against a record of it. The oracle's `parse` operation runs the same two
    // `TryParse` calls `CreateParameterValue` makes, so an expectation in
    // `PARSE_INT` or `PARSE_SHORT` that the runtime does not answer is red here
    // and not only in the table test, and the hex column lets a reader see which
    // bytes ran.
    let texts: Vec<&str> = PARSE_INT
        .iter()
        .map(|(text, _)| *text)
        .chain(PARSE_SHORT.iter().map(|(text, _)| *text))
        .collect();
    let parsed_reply = pg_call(&oracle, &ado, "parse", &json!({"texts": texts}));
    let parsed_rows = parsed_reply["rows"].as_array().expect("the parsed rows");
    assert_eq!(
        parsed_rows.len(),
        texts.len(),
        "the oracle answered every input it was given"
    );
    for (index, text) in texts.iter().enumerate() {
        let row = &parsed_rows[index];
        assert_eq!(row["text"], json!(*text), "the reply is in the order asked");
        assert_eq!(
            row["int"].as_i64(),
            Some(i64::from(super::pgsql::parsed(text))),
            "int.TryParse of {text:?}, answered by the runtime"
        );
        assert_eq!(
            row["short"].as_i64(),
            Some(i64::from(super::pgsql::narrow(super::pgsql::parsed(text)))),
            "short.TryParse of {text:?}, answered by the runtime"
        );
    }
    // A field name that differs from the column only in case. The pin's
    // dictionary resolves it without case, but its `Get` puts the caller's own
    // spelling inside the quoted identifier (191, 221 and 245) and PostgreSQL
    // compares a quoted identifier case-sensitively, so the pin's caller gets
    // 42703. This store resolves a name on an exact-case match
    // (`plan_exact`), so it refuses the same spelling as `StoreError::Field`;
    // both halves are recorded here rather than left as a comment's claim.
    let case_folder = "88888888-4444-4444-8444-444444444458";
    assert!(
        parse_store
            .store_folder(&folder(case_folder, "Case Spelling", 0, ROOT))
            .await
            .expect("the case folder stores")
    );
    let case_reply = pg_guarded(
        &oracle,
        &ado,
        "get-folders",
        &json!({"fields": ["folderid"], "vals": [case_folder]}),
    );
    assert_refused(
        &case_reply,
        "get-folders",
        "folderid",
        "the pin's Get quotes the caller's own spelling, so a case variant is refused",
    );
    assert!(
        matches!(
            parse_store.get_folder("folderid", case_folder).await,
            Err(StoreError::Field)
        ),
        "and this store refuses the spelling the pin's quoted identifier refuses"
    );
    parse_store.close().await;

    // A move whose id is not UUID text answers false and writes nothing, as the
    // pin's `UUID.TryParse` does before either write (`PGSQLXInventoryData.cs`
    // 132-135 and 247-251). The braced spelling is the case that tells the
    // pinned parse apart from `Uuid::parse_str`: a brace makes it 38 characters,
    // which the pinned parse refuses and `Uuid::parse_str` accepts, so a store
    // that parsed with the latter would move the row here.
    let guard_store = pg_store(&url).await;
    let guard_item = "55555555-4444-4444-8444-444444444447";
    let guard_folder = "66666666-4444-4444-8444-444444444448";
    assert!(
        guard_store
            .store_item(&item(guard_item, ROOT))
            .await
            .expect("store the guarded item")
    );
    assert!(
        guard_store
            .store_folder(&folder(guard_folder, "Guarded", 0, ROOT))
            .await
            .expect("store the guarded folder")
    );
    let braced_item = format!("{{{guard_item}}}");
    let braced_folder = format!("{{{guard_folder}}}");
    assert!(
        !guard_store
            .move_item(guard_item, &braced_item)
            .await
            .expect("the braced new parent answers")
    );
    assert!(
        !guard_store
            .move_item(&braced_item, ROOT)
            .await
            .expect("the braced id answers")
    );
    assert!(
        !guard_store
            .move_folder(guard_folder, &braced_folder)
            .await
            .expect("the braced folder parent answers")
    );
    assert!(
        !guard_store
            .move_folder(&braced_folder, ROOT)
            .await
            .expect("the braced folder id answers")
    );
    assert!(
        !guard_store
            .move_item("not-a-uuid", ROOT)
            .await
            .expect("the unparseable id answers")
    );
    // Nothing moved: the first refusal above would have set the item's parent to
    // the item's own identifier had the braced spelling parsed, so both rows
    // still sitting under ROOT is what the pinned parse leaves behind.
    assert_eq!(
        one_item_pg(&guard_store, "inventoryID", guard_item)
            .await
            .parent_folder_id,
        uuid(ROOT)
    );
    assert_eq!(
        one_folder_pg(&guard_store, "folderID", guard_folder)
            .await
            .parent_folder_id,
        uuid(ROOT)
    );
    guard_store.close().await;
}

/// The three values the PostgreSQL cross-read needs, or `None` with the reason
/// printed when the command that supplies them has not run.
fn pg_gate() -> Option<(String, String, String)> {
    let oracle = std::env::var("FERROAN_INVENTORY_ORACLE").unwrap_or_default();
    if oracle.is_empty() {
        eprintln!("FERROAN_INVENTORY_ORACLE is unset; PostgreSQL inventory cross-read was not run");
        return None;
    }
    if std::env::var("FERROAN_INVENTORY_CROSS").ok().as_deref() != Some("1") {
        eprintln!("FERROAN_INVENTORY_CROSS is unset; PostgreSQL inventory cross-read was not run");
        return None;
    }
    let ado = std::env::var("FERROAN_INVENTORY_ADO").unwrap_or_default();
    let url = std::env::var("FERROAN_INVENTORY_POSTGRES_URL").unwrap_or_default();
    if ado.is_empty() || url.is_empty() {
        eprintln!(
            "FERROAN_INVENTORY_ADO or FERROAN_INVENTORY_POSTGRES_URL is unset; PostgreSQL inventory cross-read was not run"
        );
        return None;
    }
    Some((oracle, ado, url))
}

/// The store over the command's URL, which `cargo xtask inventory cross
/// postgres` publishes as `FERROAN_INVENTORY_POSTGRES_URL`. The pool is opened
/// the way `agentprefs` opens its PostgreSQL store, and `require_stores` is
/// what makes the `InventoryStore` version 11 the schema has to carry.
async fn pg_pool(url: &str) -> ferroan_db::Pool {
    let pool = ferroan_db::Pool::connect_sqlx_url(url)
        .await
        .expect("connect postgres");
    pool.require_stores(&["InventoryStore"])
        .await
        .expect("InventoryStore version");
    pool
}

async fn pg_store(url: &str) -> super::pgsql::PostgresInventoryStore {
    super::pgsql::PostgresInventoryStore::open(pg_pool(url).await).expect("store")
}

async fn pg_raw(url: &str) -> sqlx::postgres::PgPool {
    pg_pool(url)
        .await
        .postgres()
        .cloned()
        .expect("a postgres pool")
}

async fn wipe_pg(pool: &sqlx::postgres::PgPool) {
    sqlx::query("DELETE FROM inventoryitems")
        .execute(pool)
        .await
        .expect("wipe items");
    sqlx::query("DELETE FROM inventoryfolders")
        .execute(pool)
        .await
        .expect("wipe folders");
}

/// One folder row, or a panic naming how many came back.
async fn one_folder_pg(
    store: &super::pgsql::PostgresInventoryStore,
    field: &str,
    val: &str,
) -> Folder {
    let rows = store
        .get_folders(&[field], &[val])
        .await
        .expect("get folders");
    assert_eq!(rows.len(), 1, "{field} = {val} matched {}", rows.len());
    rows.into_iter().next().expect("one row")
}

async fn one_item_pg(store: &super::pgsql::PostgresInventoryStore, field: &str, val: &str) -> Item {
    let rows = store.get_items(&[field], &[val]).await.expect("get items");
    assert_eq!(rows.len(), 1, "{field} = {val} matched {}", rows.len());
    rows.into_iter().next().expect("one row")
}

/// The stored `version` of one folder, read behind both stores.
async fn pg_version(pool: &sqlx::postgres::PgPool, folder_id: &str) -> i32 {
    let row = sqlx::query("SELECT version FROM inventoryfolders WHERE \"folderID\" = $1")
        .bind(Uuid::parse_str(folder_id).expect("the folder identifier"))
        .fetch_one(pool)
        .await
        .expect("the folder");
    row.get(0)
}

/// One call against the pinned PostgreSQL plugin. The connection string stays
/// in the environment and the reply is one JSON object on stdout.
fn pg_call(oracle: &str, ado: &str, op: &str, body: &Value) -> Value {
    let output = pg_status(oracle, ado, op, body);
    assert!(
        output.status.success(),
        "csharp {op} failed: {}",
        scrub(&output.stderr)
    );
    parse_json(&output.stdout)
}

/// One call whose exception becomes the reply, so a refused statement is
/// recorded as data instead of ending the test.
fn pg_guarded(oracle: &str, ado: &str, op: &str, body: &Value) -> Value {
    let mut guarded = body.as_object().expect("a json object").clone();
    guarded.insert("guard".to_owned(), json!(true));
    pg_call(oracle, ado, op, &Value::Object(guarded))
}

fn pg_status(oracle: &str, ado: &str, op: &str, body: &Value) -> CommandOutput {
    let mut child = std::process::Command::new("dotnet")
        .arg(oracle)
        .arg(op)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("MSBUILDDISABLENODEREUSE", "1")
        .env("FERROAN_INVENTORY_BACKEND", "postgres")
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

/// A refusal the pin's caller gets, asserted on its own text: the SQL state
/// PostgreSQL gives an undefined column, and the folded lower-case name the
/// statement actually asked for. An implementation that fixed a different
/// statement, or one that matched the pin, would not carry all three.
fn assert_refused(reply: &Value, op: &str, message: &str, why: &str) {
    assert_eq!(reply["ok"], json!(false), "{why}");
    assert_eq!(reply["operation"], json!(op));
    assert_eq!(reply["sqlstate"], json!("42703"), "{why}: {reply}");
    let error = reply["error"]
        .as_str()
        .unwrap_or_else(|| panic!("no error in {reply}"));
    assert!(
        error.contains(message),
        "{why}: the pin's {op} answered {error}, which does not name {message}"
    );
}

/// Compare two row lists with neither side's order. Both this store and the
/// pin read with no `ORDER BY`, so the rows come back in whatever order
/// PostgreSQL returns them; the comparison is still field by field on every
/// row, and the count is still compared.
fn assert_rows_sorted(reply: &Value, expected: Vec<Value>, key: &str) {
    let mut mine = reply["rows"].as_array().expect("rows").clone();
    let mut want = expected;
    let by_key = |value: &Value| value[key].as_str().unwrap_or_default().to_owned();
    mine.sort_by_key(by_key);
    want.sort_by_key(by_key);
    assert_eq!(reply["count"], json!(want.len()), "the row count");
    assert_eq!(mine.len(), want.len(), "the rows");
    for (row, want) in mine.iter().zip(&want) {
        assert_eq!(row, want, "one row, by {key}");
    }
}

fn assert_folders(reply: &Value, rows: &[Folder]) {
    assert_rows_sorted(reply, rows.iter().map(folder_json).collect(), "folderID");
}

fn assert_items(reply: &Value, rows: &[Item]) {
    assert_rows_sorted(reply, rows.iter().map(item_json).collect(), "inventoryID");
}

/// One item row written behind the store, so a case can put a NULL where the
/// decode refuses and read it back. The four columns the fixture declares
/// `NOT NULL` with a `DEFAULT` are left out of the column list and take their
/// default, which is the shape a deployment that wrote outside the store leaves.
async fn seed_item_pg(
    pool: &sqlx::postgres::PgPool,
    id: &str,
    asset_id: Option<Uuid>,
    name: Option<&str>,
    asset_type: Option<i32>,
    sale_type: Option<i16>,
    group_owned: Option<bool>,
) {
    sqlx::query(
        "INSERT INTO inventoryitems (\"inventoryID\", \"assetID\", \"assetType\", \
         \"parentFolderID\", \"avatarID\", \"inventoryName\", \"inventoryDescription\", \
         \"inventoryNextPermissions\", \"inventoryCurrentPermissions\", \"invType\", \
         \"creatorID\", \"salePrice\", \"saleType\", \"creationDate\", \"groupID\", \
         \"groupOwned\", \"flags\") \
         VALUES ($1, $2, $3, $4, $5, $6, 'description', 0, 0, 1, 'creator', 0, $7, 0, \
         $8, $9, 0)",
    )
    .bind(Uuid::parse_str(id).expect("the item identifier"))
    .bind(asset_id)
    .bind(asset_type)
    .bind(uuid(ROOT))
    .bind(uuid(AGENT))
    .bind(name)
    .bind(sale_type)
    .bind(Uuid::nil())
    .bind(group_owned)
    .execute(pool)
    .await
    .expect("seed one raw item row");
}

/// One raw row read back by its own identifier, and the refusal it must answer
/// naming the column that is NULL. Each NULL is on a row of its own, because the
/// decode stops at the first refusal and a row carrying four would prove only
/// the first of them.
async fn assert_null_refuses(store: &super::pgsql::PostgresInventoryStore, id: &str, column: &str) {
    match store.get_items(&["inventoryID"], &[id]).await {
        Err(StoreError::Row(text)) => assert!(
            text.contains(column),
            "the refusal names {column}, and answered {text:?}"
        ),
        answered => panic!("{id} answered {answered:?}, where a NULL {column} refuses the row"),
    }
}

/// The PostgreSQL paths the cross-read cannot reach. It reads back what the
/// store wrote and what the pin wrote, so it never sees a row this store itself
/// cannot decode, a delete's version behaviour, or a move that succeeds.
///
/// This runs on the database `FERROAN_POSTGRES_URL` names, which
/// `.github/workflows/ci.yml` 59-60 sets and whose "Load Tranquillity schemas"
/// step fills from `fixtures/db/postgres/schema.sql`, so ordinary CI runs it
/// without building the oracle. It skips with a printed reason when the variable
/// is unset, and the skip is printed rather than read as a pass.
#[tokio::test]
async fn inventory_postgres_store_nulls_moves_and_deletes() {
    let Ok(url) = std::env::var("FERROAN_POSTGRES_URL") else {
        eprintln!(
            "FERROAN_POSTGRES_URL is unset; the PostgreSQL inventory paths the cross-read cannot \
             reach were not run"
        );
        return;
    };
    let _serial = PG_SERIAL.lock().await;
    let raw = pg_raw(&url).await;
    wipe_pg(&raw).await;
    let store = pg_store(&url).await;

    const TEXT_NULL: &str = "77777777-4444-4444-8444-444444444450";
    const TYPE_NULL: &str = "77777777-4444-4444-8444-444444444451";
    const SALE_NULL: &str = "77777777-4444-4444-8444-444444444452";
    const FLAG_NULL: &str = "77777777-4444-4444-8444-444444444453";
    const UUID_NULL: &str = "77777777-4444-4444-8444-444444444454";

    // The four columns whose NULL refuses the row, text, integer, smallint and
    // boolean, each on a row of its own so the refusal names the column and no
    // second NULL hides behind the first.
    seed_item_pg(
        &raw,
        TEXT_NULL,
        Some(uuid(ASSET)),
        None,
        Some(1),
        Some(0),
        Some(false),
    )
    .await;
    assert_null_refuses(&store, TEXT_NULL, "inventoryName").await;
    seed_item_pg(
        &raw,
        TYPE_NULL,
        Some(uuid(ASSET)),
        Some("row"),
        None,
        Some(0),
        Some(false),
    )
    .await;
    assert_null_refuses(&store, TYPE_NULL, "assetType").await;
    seed_item_pg(
        &raw,
        SALE_NULL,
        Some(uuid(ASSET)),
        Some("row"),
        Some(1),
        None,
        Some(false),
    )
    .await;
    assert_null_refuses(&store, SALE_NULL, "saleType").await;
    seed_item_pg(
        &raw,
        FLAG_NULL,
        Some(uuid(ASSET)),
        Some("row"),
        Some(1),
        Some(0),
        None,
    )
    .await;
    assert_null_refuses(&store, FLAG_NULL, "groupOwned").await;

    // A NULL uuid cell is not a refusal. `DoQuery`
    // (`PGSQLGenericTableHandler.cs` 289-295) takes `reader[name].ToString()`
    // and runs `UUID.TryParse` on it, which reads a `DBNull` as the zero
    // identifier, so this row decodes and the cell is nil.
    seed_item_pg(
        &raw,
        UUID_NULL,
        None,
        Some("row"),
        Some(1),
        Some(0),
        Some(false),
    )
    .await;
    let nilled = one_item_pg(&store, "inventoryID", UUID_NULL).await;
    assert_eq!(
        nilled.asset_id,
        Uuid::nil(),
        "a NULL assetID is the zero identifier, not a refusal"
    );
    assert_eq!(
        nilled.inventory_name, "row",
        "the same row decodes around the NULL"
    );
    assert_eq!(
        nilled.group_owned, 0,
        "and its groupOwned is the false it was stored as"
    );

    // Neither handler overrides Delete on this backend, so no delete adds a
    // version to a parent. The SQLite store's `DeleteItems` does, because its
    // item handler overrides; that is why each delete below is asserted against
    // the version read behind the store and not only against a count.
    const DELETED: &str = "99999999-4444-4444-8444-444444444455";
    assert!(
        store
            .store_folder(&folder(ROOT, "Null Root", 0, MISSING))
            .await
            .expect("the root stores")
    );
    assert!(
        store
            .store_folder(&folder(CHILD, "Null Child", 0, ROOT))
            .await
            .expect("the child stores")
    );
    assert!(
        store
            .store_item(&item(DELETED, ROOT))
            .await
            .expect("the item stores")
    );
    let root_before = pg_version(&raw, ROOT).await;
    assert!(
        root_before >= 2,
        "storing the child and the item each added one, got {root_before}"
    );
    assert!(
        store
            .delete_item("inventoryID", DELETED)
            .await
            .expect("the item delete answers")
    );
    assert!(
        store
            .get_items(&["inventoryID"], &[DELETED])
            .await
            .expect("the read after the item delete")
            .is_empty(),
        "the item is gone"
    );
    assert_eq!(
        pg_version(&raw, ROOT).await,
        root_before,
        "DeleteItems adds no version on this backend"
    );
    assert!(
        store
            .delete_folder("folderID", CHILD)
            .await
            .expect("the folder delete answers")
    );
    assert!(
        store
            .get_folders(&["folderID"], &[CHILD])
            .await
            .expect("the read after the folder delete")
            .is_empty(),
        "the folder is gone"
    );
    assert_eq!(
        pg_version(&raw, ROOT).await,
        root_before,
        "DeleteFolders adds no version on this backend either"
    );
    assert!(
        !store
            .delete_folders(&["folderID"], &[MISSING])
            .await
            .expect("the unmatched delete answers"),
        "nothing matching answers false"
    );
    assert_eq!(
        pg_version(&raw, ROOT).await,
        root_before,
        "and an unmatched delete changes no version"
    );

    // A move that succeeds. The cross-read reaches `move_item` only through the
    // ids the pinned parse refuses, so this is the only place its write and its
    // two increments are observed.
    const TARGET: &str = "99999999-4444-4444-8444-444444444456";
    const MOVER: &str = "99999999-4444-4444-8444-444444444457";
    assert!(
        store
            .store_folder(&folder(TARGET, "Move Target", 0, ROOT))
            .await
            .expect("the target stores")
    );
    assert!(
        store
            .store_item(&item(MOVER, ROOT))
            .await
            .expect("the moving item stores")
    );
    let old_before = pg_version(&raw, ROOT).await;
    let new_before = pg_version(&raw, TARGET).await;
    assert!(
        store
            .move_item(MOVER, TARGET)
            .await
            .expect("the move answers")
    );
    assert_eq!(
        one_item_pg(&store, "inventoryID", MOVER)
            .await
            .parent_folder_id,
        uuid(TARGET),
        "the item sits in the new parent"
    );
    assert_eq!(
        pg_version(&raw, ROOT).await,
        old_before + 1,
        "the old parent gains one"
    );
    assert_eq!(
        pg_version(&raw, TARGET).await,
        new_before + 1,
        "and the new parent gains one"
    );

    // `GetFolder` is the single-field form of `GetFolders`, and a field name
    // resolves on an exact-case match: PostgreSQL compares a quoted identifier
    // case-sensitively and the pin quotes the caller's own spelling
    // (`PGSQLGenericTableHandler.cs` 191), so the lower-case name is `42703`
    // on the pin and `StoreError::Field` here.
    assert_eq!(
        store
            .get_folder("folderID", TARGET)
            .await
            .expect("the single-field read")
            .len(),
        1,
        "GetFolder reads the one folder"
    );
    assert!(
        matches!(
            store.get_folder("folderid", TARGET).await,
            Err(StoreError::Field)
        ),
        "the lower-case field name is refused, as the pin's quoted identifier refuses it"
    );
    assert!(
        store
            .get_folders(&["folderName"], &[])
            .await
            .expect("unequal lengths answer an empty list")
            .is_empty(),
        "the pin's Get returns an empty array there"
    );
    assert!(matches!(
        store.get_items(&[], &[]).await,
        Err(StoreError::NoFields)
    ));
    assert!(matches!(
        store.get_items(&["notAColumn"], &["1"]).await,
        Err(StoreError::Field)
    ));
    assert!(matches!(
        store.get_folders(&["notAColumn"], &["1"]).await,
        Err(StoreError::Field)
    ));

    wipe_pg(&raw).await;
    store.close().await;
}

/// The three bounds a PostgreSQL read can reach, each reporting through its own
/// limit id: a field list past `MAX_FIELDS`, a read past `MAX_ROWS`, and a read
/// past `MAX_ROW_BYTES` of measured text in its running total. The name mirrors
/// the SQLite store's, which reaches the same three.
///
/// The per-row half of `MAX_ROW_BYTES` is the one branch here with no test, and
/// the reason is the declared widths: PostgreSQL enforces them, so no single row
/// can carry more than the 1,788 bytes the widest cells allow at four bytes a
/// character, and that branch needs a column width a deployment has altered. The
/// SQLite store reaches the bound with one row because `varchar(36)` does not
/// bind a cell there. `docs/found/Q28c.md` records the gap rather than claiming
/// the branch is covered.
#[tokio::test]
async fn inventory_postgres_store_bounds_a_field_list_a_row_count_and_a_row() {
    let Ok(url) = std::env::var("FERROAN_POSTGRES_URL") else {
        eprintln!("FERROAN_POSTGRES_URL is unset; the PostgreSQL inventory bounds were not run");
        return;
    };
    let _bounds = BOUNDS_SERIAL.lock().await;
    let _serial = PG_SERIAL.lock().await;
    let raw = pg_raw(&url).await;
    wipe_pg(&raw).await;
    let store = pg_store(&url).await;

    // inventory.fields counts names before any of them is matched against the
    // table, so the cap refuses a list whose lengths do not match too.
    let over = ["assetType"; MAX_FIELDS + 1];
    let before = limit_hits(ferroan_diag::INVENTORY_FIELDS);
    assert!(matches!(
        store.get_items(&over, &[]).await,
        Err(StoreError::FieldList)
    ));
    assert!(matches!(
        store.get_folders(&over, &[]).await,
        Err(StoreError::FieldList)
    ));
    assert!(matches!(
        store.delete_items(&over, &[]).await,
        Err(StoreError::FieldList)
    ));
    assert!(
        limit_hits(ferroan_diag::INVENTORY_FIELDS) > before,
        "the field-list bound reports through inventory.fields"
    );
    assert!(
        store
            .get_items(&["assetType"; MAX_FIELDS], &["1"; MAX_FIELDS])
            .await
            .expect("a field list at the cap is allowed")
            .is_empty()
    );

    // inventory.rows counts the rows a read keeps. The seed is one statement, as
    // the SQLite test's recursive CTE is, and `drain` refuses before it decodes
    // the row past the cap — which is only reached if every row before it
    // decodes, so the seed fills every column the decode reads and has no NULL
    // in one. The first version of this seed left `inventoryNextPermissions`,
    // `invType`, `salePrice`, `saleType`, `creationDate` and `groupOwned` to
    // their NULL default and the read refused on the first row with
    // `StoreError::Row`, never reaching the count.
    sqlx::query(
        "INSERT INTO inventoryitems (\"inventoryID\", \"assetID\", \"assetType\", \
         \"parentFolderID\", \"avatarID\", \"inventoryName\", \"inventoryDescription\", \
         \"inventoryNextPermissions\", \"inventoryCurrentPermissions\", \"invType\", \
         \"creatorID\", \"salePrice\", \"saleType\", \"creationDate\", \"groupID\", \
         \"groupOwned\", \"flags\") \
         SELECT ('00000000-0000-4000-8000-' || lpad(i::text, 12, '0'))::uuid, \
                $1, 1, $2, $3, 'row', 'desc', 0, 0, 1, 'creator', 0, 0, 0, NULL, \
                false, 0 \
         FROM generate_series(1, $4) AS i",
    )
    .bind(uuid(ASSET))
    .bind(uuid(ROOT))
    .bind(uuid(AGENT))
    .bind((MAX_ROWS + 1) as i64)
    .execute(&raw)
    .await
    .expect("seed one row past the count");
    let seeded = sqlx::query("SELECT count(*) FROM inventoryitems")
        .fetch_one(&raw)
        .await
        .expect("the seeded count");
    assert_eq!(
        seeded.get::<i64, _>(0),
        (MAX_ROWS + 1) as i64,
        "the seed landed, so a refusal below is the bound's and not an empty table's"
    );
    let before = limit_hits(ferroan_diag::INVENTORY_ROWS);
    match store.get_items(&["avatarID"], &[AGENT]).await {
        Err(StoreError::Limit) => {}
        Err(other) => panic!("the read past the count refused as {other:?}"),
        Ok(rows) => panic!(
            "the read past the count kept {} rows, where {MAX_ROWS} is the cap",
            rows.len()
        ),
    }
    assert!(
        limit_hits(ferroan_diag::INVENTORY_ROWS) > before,
        "the row bound reports through inventory.rows"
    );

    // The permission OR is the one read that does not refuse here. This backend
    // aggregates with `bit_or` and `GROUP BY` in the database and fetches one
    // row, where the SQLite store counts rows first and refuses at the same
    // table. Asserting the difference is what keeps the two stores from being
    // read as interchangeable.
    assert_eq!(
        store
            .get_asset_permissions(uuid(AGENT), uuid(ASSET))
            .await
            .expect("the aggregate reads one row"),
        0,
        "bit_or of 100,001 zeros is zero, and no row is kept to bound"
    );
    wipe_pg(&raw).await;

    // The running total, which is the half of `inventory.row-bytes` this backend
    // can reach. PostgreSQL enforces the declared widths, so no single row can
    // pass the bound on its own and the per-row check needs a width a deployment
    // has altered; the total needs neither. These are the widest rows the
    // declared widths allow — 64, 128 and 255 characters at four bytes each,
    // measured at 1,788 bytes a row by `octet_length` — so 37,532 of them pass
    // 64 MiB and the seed is 38,000 for margin. It is one statement as the row
    // bound's is, it takes about 12 s and leaves 76 MB, and the read refuses
    // before it decodes the row past the total.
    const WIDE: &str = "\u{1F600}";
    const WIDE_ROWS: i64 = 38_000;
    let before = limit_hits(ferroan_diag::INVENTORY_ROW_BYTES);
    sqlx::query(
        "INSERT INTO inventoryitems (\"inventoryID\", \"assetID\", \"assetType\", \
         \"parentFolderID\", \"avatarID\", \"inventoryName\", \"inventoryDescription\", \
         \"inventoryNextPermissions\", \"inventoryCurrentPermissions\", \"invType\", \
         \"creatorID\", \"salePrice\", \"saleType\", \"creationDate\", \"groupID\", \
         \"groupOwned\", \"flags\") \
         SELECT ('11111111-1111-4111-8111-' || lpad(i::text, 12, '0'))::uuid, \
                $1, 1, $2, $3, repeat($4, 64), repeat($4, 128), 0, 0, 1, repeat($4, 255), \
                0, 0, 0, NULL, false, 0 \
         FROM generate_series(1, $5) AS i",
    )
    .bind(uuid(ASSET))
    .bind(uuid(ROOT))
    .bind(uuid(AGENT))
    .bind(WIDE)
    .bind(WIDE_ROWS)
    .execute(&raw)
    .await
    .expect("seed the wide rows");
    match store.get_items(&["avatarID"], &[AGENT]).await {
        Err(StoreError::Limit) => {}
        Err(other) => panic!("the read past the byte bound refused as {other:?}"),
        Ok(rows) => panic!(
            "the read past the byte bound kept {} rows of 1,788 bytes each",
            rows.len()
        ),
    }
    assert!(
        limit_hits(ferroan_diag::INVENTORY_ROW_BYTES) > before,
        "the text bound reports through inventory.row-bytes"
    );

    wipe_pg(&raw).await;
    store.close().await;
}

/// The inputs an integer field-list value can carry, and what `int.TryParse`
/// answers for each on the pinned runtime.
///
/// Every expectation is one the probe recorded in `docs/found/Q28c.md` got by
/// running the two calls `PGSQLManager.CreateParameterValue` makes at 210 and
/// 215, both with the default `NumberStyles.Integer`, over the input. The record
/// carries that probe's output input by input with the hex of each, and
/// `inventory_plugins_cross_read_postgres` compares every one of these against
/// the oracle's `parse` operation, which runs the same two calls on the same
/// runtime — so the table is not evidence only of itself.
const PARSE_INT: &[(&str, i32)] = &[
    ("21", 21),
    (" 21 ", 21),
    ("\t21\n", 21),
    ("\u{b}21\u{c}", 21),
    ("\r21", 21),
    ("+21", 21),
    ("-21", -21),
    ("0", 0),
    ("21x", 0),
    ("", 0),
    ("   ", 0),
    ("21.0", 0),
    ("21.", 0),
    (".5", 0),
    ("0x15", 0),
    ("12,345", 0),
    ("1 2", 0),
    ("1_2", 0),
    ("true", 0),
    // The white the pin does not skip and a Rust `trim` does: `Char.IsWhiteSpace`
    // is true for every one of these and the probe got FAIL for all of them.
    ("\u{85}21", 0),
    ("21\u{85}", 0),
    ("\u{a0}21", 0),
    ("21\u{a0}", 0),
    ("\u{1680}21", 0),
    ("\u{2000}21", 0),
    ("\u{2007}21", 0),
    ("21\u{2007}", 0),
    ("\u{2028}21", 0),
    ("\u{202f}21", 0),
    ("\u{205f}21", 0),
    ("\u{3000}21", 0),
    // The digits the pin refuses, which a Rust `parse` refuses too. The two
    // agree here, and the comment this table replaced claimed the opposite.
    ("\u{ff11}\u{ff12}\u{ff13}", 0),
    ("\u{0661}\u{0662}\u{0663}", 0),
    ("\u{0967}\u{0968}\u{0969}", 0),
    // The NUL the pin skips at the back of the text only, and the tail rule
    // around it: the runtime skips trailing white first and requires everything
    // left to be NUL, so white-then-NUL parses in any count and a NUL before
    // white refuses the whole parse. The probe of the runtime recorded every
    // one of these, and the cross-read compares them against it again.
    ("21\u{0}", 21),
    ("21\u{0}\u{0}", 21),
    ("21 \u{0}", 21),
    ("21\u{0} ", 0),
    ("21\u{0}\t", 0),
    ("21 \u{0} ", 0),
    ("\u{0}21", 0),
    ("2\u{0}1", 0),
    ("\u{0}", 0),
    // The width, past which the parse answers 0 rather than failing.
    ("2147483647", 2147483647),
    ("-2147483648", -2147483648),
    ("2147483648", 0),
    ("-2147483649", 0),
    ("99999999999", 0),
    ("-99999999999", 0),
];

/// The inputs a smallint field-list value can carry, and what `short.TryParse`
/// answers for each. `narrow` applied to `parsed` of the same text is the answer
/// this store binds, and the two agree at both ends of the width. The answers are
/// `i16` because that is the width the parse answers.
const PARSE_SHORT: &[(&str, i16)] = &[
    ("21", 21),
    (" 21 ", 21),
    ("32767", 32767),
    ("-32768", -32768),
    ("32768", 0),
    ("-32769", 0),
    ("2147483647", 0),
    ("\u{a0}21", 0),
    ("21x", 0),
    // The same four tail spellings as `PARSE_INT`, at the narrow width.
    ("21 \u{0}", 21),
    ("21\u{0} ", 0),
    ("21\u{0}\t", 0),
    ("21 \u{0} ", 0),
];

/// The parse the pin applies to an integer or smallint field-list value, as a
/// table rather than through a database, so it runs in every build. The inputs
/// and their answers are [`PARSE_INT`] and [`PARSE_SHORT`], which
/// `inventory_plugins_cross_read_postgres` compares against the oracle's own
/// `parse` operation as well, so the expectations are not evidence only of
/// themselves.
#[test]
fn inventory_postgres_field_values_parse_as_the_pin_parses_them() {
    for (text, expected) in PARSE_INT {
        assert_eq!(
            super::pgsql::parsed(text),
            *expected,
            "int.TryParse of {text:?}, as the probe recorded it"
        );
    }
    for (text, expected) in PARSE_SHORT {
        assert_eq!(
            super::pgsql::narrow(super::pgsql::parsed(text)),
            *expected,
            "short.TryParse of {text:?}, as the probe recorded it"
        );
    }
}

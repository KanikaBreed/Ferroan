// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Cross-read of the SQLite profiles store with the pinned plugin.
//!
//! `cargo xtask profiles cross sqlite` builds `tools/profiles-oracle` and runs
//! this test with `FERROAN_PROFILES_ORACLE` and `FERROAN_PROFILES_CROSS=1`.
//! Without them the test says so and passes, as the other stores' cross-reads
//! do.
//!
//! Every value compared here was recorded by the C# side. The pinned
//! `SQLiteUserProfilesData` plugin writes and reads, and `System.Data.SQLite` —
//! the driver that plugin opens, not sqlx — dumps the six `UserProfiles` tables
//! with each value's SQLite storage class and the CLR type it is materialised
//! as. Rust never records its own answer and compares it with itself, and no
//! assertion here is taken from a reading of the C# source.
//!
//! The comparison leaves out `member`, which is `OSD.SerializeMembers`' text:
//! that wire form belongs to P1.11d and P1.11e, and
//! `fixtures/profiles/service.json` already records it. What is compared is the
//! complete `fields` record of every model, the `found` and `result` of every
//! read, and every row of every table.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write;
use std::path::{Path, PathBuf};

use ferroan_db::{Backend, Pool};
use serde_json::{Value, json};
use uuid::Uuid;

use super::model::{
    UserAppData, UserClassifiedAdd, UserProfileNotes, UserProfilePick, UserProfileProperties,
    UserPreferences,
};
use super::store::ProfilesStore;

const CREATOR: &str = "11111111-1111-4111-8111-111111111111";
const TARGET: &str = "22222222-2222-4222-8222-222222222222";
const TARGET_TWO: &str = "33333333-3333-4333-8333-333333333333";
const AD_ONE: &str = "66666666-6666-4666-8666-666666666666";
const AD_TWO: &str = "66666667-6666-4666-8666-666666666667";
const PICK_ONE: &str = "55555555-5555-4555-8555-555555555555";
const PICK_TWO: &str = "55555556-5555-4555-8555-555555555555";
const PARCEL: &str = "77777777-7777-4777-8777-777777777777";
const SNAPSHOT: &str = "88888888-8888-4888-8888-888888888888";
const OTHER_SNAPSHOT: &str = "99999999-9999-4999-8999-999999999999";
const IMAGE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

/// `classifieds.creationdate` and `expirationdate` are wall clock, so the two
/// sides cannot write the same number and those two columns are checked against
/// the clock instead of against each other.
const CLOCK_COLUMNS: [&str; 2] = ["creationdate", "expirationdate"];

/// `UpdateClassifiedRecord` 173-186: `Flags == 2` expires in seven days and
/// anything else in 365.
const SEVEN_DAYS: i64 = 7 * 86_400;
const THREE_HUNDRED_SIXTY_FIVE_DAYS: i64 = 365 * 86_400;

/// How far apart two clock readings may be and still count as the same one.
const CLOCK_SLACK: i64 = 600;

/// The write script both sides run. One place describes it, so the C# body and
/// the Rust calls cannot drift apart.
struct Script;

impl Script {
    /// The `store` body `tools/profiles-oracle` takes.
    fn body() -> Value {
        json!({
            "classified": ad_one(),
            "classified_two": ad_two(),
            "pick": pick_one_json(),
            "pick_two": pick_two_json(),
            "note": note_json(TARGET, Some("remembered")),
            "note_two": note_json(TARGET_TWO, None),
            "properties": properties_json(),
            "interests": interests_json(),
            "preferences": preferences_json(),
            "set_app_data": app_data_json(),
            "delete_classified": AD_TWO,
            "delete_pick": PICK_TWO,
        })
    }

    /// The same script through the Rust store, in the order `Store.Write` runs
    /// its own statements.
    async fn apply(store: &ProfilesStore) {
        store
            .update_classified_record(&mut ad_one_model())
            .await
            .unwrap();
        store
            .update_classified_record(&mut ad_two_model())
            .await
            .unwrap();
        store.update_picks_record(&pick_one()).await.unwrap();
        store.update_picks_record(&pick_two()).await.unwrap();
        store
            .update_avatar_notes(&note_model(TARGET, Some("remembered")))
            .await
            .unwrap();
        store
            .update_avatar_notes(&note_model(TARGET_TWO, None))
            .await
            .unwrap();
        store
            .update_avatar_properties(&properties())
            .await
            .unwrap();
        store.update_avatar_interests(&interests()).await.unwrap();
        store
            .update_user_preferences(&preferences())
            .await
            .unwrap();
        store.set_user_app_data(&app_data()).await.unwrap();
        // 223 against 230: the classified delete names `:ClasifiedId` in the
        // statement and binds `:ClassifiedId`, so the driver throws before it
        // runs anything, the pin catches it and answers false. The row stays.
        assert!(
            !store.delete_classified_record(uuid(AD_TWO)).await.unwrap(),
            "the classified delete the pin cannot bind must answer false"
        );
        assert!(
            store.delete_picks_record(uuid(PICK_TWO)).await.unwrap(),
            "the pick delete the pin does bind must answer true"
        );
    }

    /// The `get` body both sides read with.
    fn read_body() -> Value {
        json!({
            "creator": CREATOR,
            "user": CREATOR,
            "target": TARGET,
            "target_two": TARGET_TWO,
            "pick": PICK_ONE,
            "tag": "tag-one",
            "classified_info": AD_ONE,
            "classified_info_two": AD_TWO,
        })
    }
}

#[tokio::test]
async fn profiles_sqlite_cross_read() {
    let Ok(oracle) = std::env::var("FERROAN_PROFILES_ORACLE") else {
        eprintln!("FERROAN_PROFILES_ORACLE is unset; the profiles cross-read was not run");
        return;
    };
    if oracle.is_empty() || std::env::var("FERROAN_PROFILES_CROSS").ok().as_deref() != Some("1") {
        eprintln!("FERROAN_PROFILES_CROSS is unset; the profiles cross-read was not run");
        return;
    }

    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-cross");

    // Write parity. The pinned plugin writes one database, the Rust store
    // another, and the pinned driver dumps both.
    let w_cs = copy_fixture(dir.path(), "w-cs");
    let w_rs = copy_fixture(dir.path(), "w-rs");
    let ado_cs = ado(&w_cs);
    let ado_rs = ado(&w_rs);
    probe(&oracle, &ado_cs, "store", &Script::body());
    let store = open(&w_rs).await;
    Script::apply(&store).await;
    store.close().await;
    let dump_cs = probe(&oracle, &ado_cs, "dump", &Value::Null);
    let dump_rs = probe(&oracle, &ado_rs, "dump", &Value::Null);
    assert_same_dump(&dump_cs, &dump_rs, "the write script");
    assert_clocks(&dump_cs, "the plugin's write");
    assert_clocks(&dump_rs, "the rust write");

    // Direction one: the plugin writes and reads, then the Rust store reads the
    // same file. The first plugin read takes the miss path and inserts the
    // profile row, so the Rust read is compared with the plugin's second.
    let r_cs = copy_fixture(dir.path(), "r-cs");
    let ado_r_cs = ado(&r_cs);
    probe(&oracle, &ado_r_cs, "store", &Script::body());
    let miss = probe(&oracle, &ado_r_cs, "get", &Script::read_body());
    assert_eq!(
        miss["properties"]["found"],
        json!(true),
        "the profile miss path answers true"
    );
    assert_eq!(
        miss["preferences"]["found"],
        json!(false),
        "the preference read the parameter mismatch breaks answers false"
    );
    assert_eq!(
        miss["preferences"]["result"],
        json!("unknown error\nInsufficient parameters supplied to the command"),
        "the preference read's own message"
    );
    let dump_after_plugin_miss = probe(&oracle, &ado_r_cs, "dump", &Value::Null);
    let hit = probe(&oracle, &ado_r_cs, "get", &Script::read_body());
    let rust_view = {
        let store = open(&r_cs).await;
        let view = read_all(&store, &Script::read_body()).await;
        store.close().await;
        view
    };
    assert_same_view(&hit, &rust_view, "rust reads what the plugin wrote");

    // Direction two: the Rust store writes and reads, then the plugin reads the
    // same file. Its first read is the miss path, so the plugin's read is
    // compared with the Rust store's second.
    let r_rs = copy_fixture(dir.path(), "r-rs");
    let ado_r_rs = ado(&r_rs);
    let store = open(&r_rs).await;
    Script::apply(&store).await;
    let rust_miss = read_all(&store, &Script::read_body()).await;
    let rust_hit = read_all(&store, &Script::read_body()).await;
    store.close().await;
    assert_eq!(
        rust_miss["properties"], rust_hit["properties"],
        "the miss path inserts the row the hit path reads back"
    );
    let dump_after_rust_miss = probe(&oracle, &ado_r_rs, "dump", &Value::Null);
    assert_same_dump(
        &dump_after_plugin_miss,
        &dump_after_rust_miss,
        "the profile row the two miss paths insert",
    );
    let plugin_hit = probe(&oracle, &ado_r_rs, "get", &Script::read_body());
    assert_same_view(&plugin_hit, &rust_hit, "the plugin reads what rust wrote");

    dir.assert_removed();
}

// ------------------------------------------------------------------- plumbing

fn uuid(text: &str) -> Uuid {
    text.parse().unwrap_or_else(|error| panic!("{text}: {error}"))
}

fn fixture_db() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/db/sqlite/UserProfiles.db")
}

fn copy_fixture(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(format!("{name}.db"));
    std::fs::copy(fixture_db(), &path)
        .unwrap_or_else(|error| panic!("copy the fixture database: {error}"));
    path
}

fn ado(path: &Path) -> String {
    format!("Data Source={};Version=3;Pooling=False;", path.display())
}

async fn open(path: &Path) -> ProfilesStore {
    let pool = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3;", path.display()),
        &["UserProfiles"],
    )
    .await
    .unwrap_or_else(|error| panic!("open {}: {error}", path.display()));
    ProfilesStore::new(pool).unwrap_or_else(|error| panic!("profiles store: {error}"))
}

/// One pinned-plugin call. stdout is one JSON object; the connection string
/// stays in the environment and is never printed.
fn probe(oracle: &str, ado_string: &str, op: &str, body: &Value) -> Value {
    let mut child = std::process::Command::new("dotnet")
        .arg(oracle)
        .arg(op)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("MSBUILDDISABLENODEREUSE", "1")
        .env("FERROAN_PROFILES_BACKEND", "sqlite")
        .env("FERROAN_PROFILES_ADO", ado_string)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("run the profiles oracle: {error}"));
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{op}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let line = String::from_utf8_lossy(&output.stdout)
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or_else(|| panic!("{op} wrote nothing"))
        .to_string();
    serde_json::from_str(&line).unwrap_or_else(|error| panic!("{op} output: {error}"))
}

// ------------------------------------------------------------- write script

/// Flags 2, so the expiry is seven days out, and a price that fits an `i16`.
fn ad_one() -> Value {
    json!({
        "ClassifiedId": AD_ONE,
        "CreatorId": CREATOR,
        "Category": 3,
        "Name": "My ad",
        "Description": "buy me",
        "ParcelId": PARCEL,
        "ParentEstate": 9,
        "SnapshotId": SNAPSHOT,
        "SimName": "simname",
        "GlobalPos": "<4,5,6>",
        "ParcelName": "parcelname",
        "Flags": 2,
        "Price": 250,
    })
}

/// Flags 0, so the expiry is 365 days out, an empty description and parcel name
/// so the pin's two defaults apply, and a price past `i16::MAX`, so
/// `GetClassifiedInfo` overflows at 271 and the fill stops there.
fn ad_two() -> Value {
    json!({
        "ClassifiedId": AD_TWO,
        "CreatorId": CREATOR,
        "Category": 1,
        "Name": "ad two",
        "Description": "",
        "ParcelId": PARCEL,
        "ParentEstate": 0,
        "SnapshotId": OTHER_SNAPSHOT,
        "SimName": "s",
        "GlobalPos": "<0,0,0>",
        "ParcelName": "",
        "Flags": 0,
        "Price": 40000,
    })
}

/// `TopPick` and `Enabled` are both true, and 415-418 writes 0 for either, so
/// the dump is what shows the defect and the read-back is always false.
fn pick_one_json() -> Value {
    json!({
        "PickId": PICK_ONE,
        "CreatorId": CREATOR,
        "TopPick": true,
        "Enabled": true,
        "Name": "Top pick",
        "OriginalName": "orig",
        "Desc": "description",
        "ParcelId": PARCEL,
        "SnapshotId": SNAPSHOT,
        "ParcelName": "parcel",
        "SimName": "sim",
        "GlobalPos": "<1,2,3>",
        "Gatekeeper": "gate",
        "SortOrder": 3,
    })
}

/// The pick the script deletes, so `delete_picks_record` is exercised without
/// losing the one `pick_info` reads.
fn pick_two_json() -> Value {
    json!({
        "PickId": PICK_TWO,
        "CreatorId": CREATOR,
        "Name": "second",
        "SortOrder": 1,
    })
}

fn note_json(target: &str, notes: Option<&str>) -> Value {
    json!({
        "UserId": CREATOR,
        "TargetId": target,
        "Notes": notes,
    })
}

/// `UpdateAvatarProperties` and `UpdateAvatarInterests` are both UPDATEs, and no
/// read has created the `userprofile` row yet, so neither stores anything. The
/// miss path later in the test is what puts the row there.
fn properties_json() -> Value {
    json!({
        "UserId": CREATOR,
        "WebUrl": "http://example.invalid",
        "ImageId": IMAGE,
        "AboutText": "about",
        "FirstLifeImageId": SNAPSHOT,
        "FirstLifeText": "first life",
    })
}

fn interests_json() -> Value {
    json!({
        "UserId": CREATOR,
        "WantToMask": 7,
        "WantToText": "want",
        "SkillsMask": 3,
        "SkillsText": "skills",
        "Language": "en",
    })
}

/// SQLite does not lower-case the stored email; the MySQL and PostgreSQL plugins
/// do. P1.11b and P1.11c carry that difference.
fn preferences_json() -> Value {
    json!({
        "UserId": CREATOR,
        "IMViaEmail": true,
        "Visible": false,
        "EMail": "SomeOne@Example.COM",
    })
}

/// `userdata` holds no row, so `SetUserAppData` is an UPDATE that matches
/// nothing.
fn app_data_json() -> Value {
    json!({
        "UserId": CREATOR,
        "TagId": "tag-one",
        "DataKey": "key-one",
        "DataVal": "value-one",
    })
}

fn ad_one_model() -> UserClassifiedAdd {
    UserClassifiedAdd {
        classified_id: uuid(AD_ONE),
        creator_id: uuid(CREATOR),
        category: 3,
        name: "My ad".to_string(),
        description: "buy me".to_string(),
        parcel_id: uuid(PARCEL),
        parent_estate: 9,
        snapshot_id: uuid(SNAPSHOT),
        sim_name: "simname".to_string(),
        global_pos: "<4,5,6>".to_string(),
        parcel_name: "parcelname".to_string(),
        flags: 2,
        price: 250,
        ..UserClassifiedAdd::new()
    }
}

fn ad_two_model() -> UserClassifiedAdd {
    UserClassifiedAdd {
        classified_id: uuid(AD_TWO),
        creator_id: uuid(CREATOR),
        category: 1,
        // Both text fields are empty, so the pin's two defaults apply.
        name: "ad two".to_string(),
        parcel_id: uuid(PARCEL),
        snapshot_id: uuid(OTHER_SNAPSHOT),
        sim_name: "s".to_string(),
        global_pos: "<0,0,0>".to_string(),
        flags: 0,
        price: 40000,
        ..UserClassifiedAdd::new()
    }
}

fn pick_one() -> UserProfilePick {
    UserProfilePick {
        pick_id: uuid(PICK_ONE),
        creator_id: uuid(CREATOR),
        // Both flags are written 0 whatever these say.
        top_pick: true,
        enabled: true,
        name: "Top pick".to_string(),
        original_name: "orig".to_string(),
        desc: "description".to_string(),
        parcel_id: uuid(PARCEL),
        snapshot_id: uuid(SNAPSHOT),
        // 428 binds the parcel name into the `user` column.
        parcel_name: "parcel".to_string(),
        sim_name: "sim".to_string(),
        global_pos: "<1,2,3>".to_string(),
        gatekeeper: "gate".to_string(),
        sort_order: 3,
        ..UserProfilePick::new()
    }
}

fn pick_two() -> UserProfilePick {
    UserProfilePick {
        pick_id: uuid(PICK_TWO),
        creator_id: uuid(CREATOR),
        name: "second".to_string(),
        sort_order: 1,
        ..UserProfilePick::new()
    }
}

fn note_model(target: &str, notes: Option<&str>) -> UserProfileNotes {
    UserProfileNotes {
        user_id: uuid(CREATOR),
        target_id: uuid(target),
        notes: notes.map(str::to_string),
    }
}

fn properties() -> UserProfileProperties {
    UserProfileProperties {
        user_id: uuid(CREATOR),
        web_url: "http://example.invalid".to_string(),
        image_id: uuid(IMAGE),
        about_text: "about".to_string(),
        first_life_image_id: uuid(SNAPSHOT),
        first_life_text: "first life".to_string(),
        ..UserProfileProperties::new()
    }
}

fn interests() -> UserProfileProperties {
    UserProfileProperties {
        user_id: uuid(CREATOR),
        want_to_mask: 7,
        want_to_text: "want".to_string(),
        skills_mask: 3,
        skills_text: "skills".to_string(),
        language: "en".to_string(),
        ..UserProfileProperties::new()
    }
}

fn preferences() -> UserPreferences {
    UserPreferences {
        user_id: uuid(CREATOR),
        im_via_email: true,
        visible: false,
        email: "SomeOne@Example.COM".to_string(),
        ..UserPreferences::new()
    }
}

fn app_data() -> UserAppData {
    UserAppData {
        user_id: CREATOR.to_string(),
        tag_id: "tag-one".to_string(),
        data_key: "key-one".to_string(),
        data_val: "value-one".to_string(),
        ..UserAppData::new()
    }
}

// ------------------------------------------------------------------ reading

/// Every read `Store.Read` performs, in its order, through the Rust store, and
/// every field of every model it fills, spelled with the C# field names.
async fn read_all(store: &ProfilesStore, body: &Value) -> Value {
    let creator = uuid(body["creator"].as_str().unwrap());
    let user = uuid(body["user"].as_str().unwrap());
    let target = uuid(body["target"].as_str().unwrap());
    let target_two = uuid(body["target_two"].as_str().unwrap());
    let pick = uuid(body["pick"].as_str().unwrap());
    let tag = body["tag"].as_str().unwrap();

    let mut out = serde_json::Map::new();

    let records = store.get_classified_records(creator).await.unwrap();
    out.insert(
        "classifieds".to_string(),
        json!({ "rows": records
            .iter()
            .map(|record| json!({
                "classifieduuid": record.classified_uuid.to_string(),
                "name": record.name,
            }))
            .collect::<Vec<_>>() }),
    );

    let picks = store.get_avatar_picks(creator).await.unwrap();
    out.insert(
        "picks".to_string(),
        json!({ "rows": picks
            .iter()
            .map(|pick| json!({ "pickuuid": pick.pick_uuid, "name": pick.name }))
            .collect::<Vec<_>>() }),
    );

    // The three queries of `GetUserImageAssets` run before the profile row
    // exists on the first pass, so only the classified and the pick snapshots
    // are there.
    let mut assets = Vec::new();
    for asset in store.get_user_image_assets(creator).await.unwrap() {
        assets.push(Value::String(asset));
    }
    out.insert("image_assets".to_string(), json!({ "rows": assets }));

    let mut props = UserProfileProperties {
        user_id: user,
        ..UserProfileProperties::new()
    };
    let found = store.get_avatar_properties(&mut props).await.unwrap();
    out.insert(
        "properties".to_string(),
        json!({ "found": found, "result": "", "fields": property_fields(&props) }),
    );

    let mut prefs = UserPreferences {
        user_id: user,
        ..UserPreferences::new()
    };
    // The pin writes its own message here and nothing else.
    let mut result = String::new();
    let found = store.get_user_preferences(&mut prefs, &mut result).await.unwrap();
    out.insert(
        "preferences".to_string(),
        json!({
            "found": found,
            "result": result,
            "fields": preference_fields(&prefs),
        }),
    );

    for (name, who) in [("notes", target), ("notes_two", target_two)] {
        let mut notes = UserProfileNotes::new(user, who);
        let found = store.get_avatar_notes(&mut notes).await.unwrap();
        out.insert(
            name.to_string(),
            json!({ "found": found, "fields": note_fields(&notes) }),
        );
    }

    let info = store.get_pick_info(creator, pick).await.unwrap();
    out.insert(
        "pick_info".to_string(),
        json!({ "found": true, "fields": pick_fields(&info) }),
    );

    let mut app = UserAppData {
        user_id: user.to_string(),
        tag_id: tag.to_string(),
        ..UserAppData::new()
    };
    let mut result = String::new();
    let found = store.get_user_app_data(&mut app, &mut result).await.unwrap();
    out.insert(
        "app_data".to_string(),
        json!({
            "found": found,
            "result": result,
            "fields": app_data_fields(&app),
        }),
    );

    for key in ["classified_info", "classified_info_two"] {
        let mut ad = UserClassifiedAdd {
            classified_id: uuid(body[key].as_str().unwrap()),
            ..UserClassifiedAdd::new()
        };
        let found = store.get_classified_info(&mut ad).await.unwrap();
        out.insert(
            key.to_string(),
            json!({ "found": found, "result": "", "fields": classified_fields(&ad) }),
        );
    }

    Value::Object(out)
}

// ------------------------------------------------------------ comparisons

/// The pinned driver's dump of both databases, minus the two wall-clock columns.
fn strip_clock(dump: &Value) -> Value {
    let mut copy = dump.clone();
    let Some(object) = copy.as_object_mut() else {
        return copy;
    };
    for table in object.values_mut() {
        for row in table["rows"].as_array_mut().into_iter().flatten() {
            if let Some(row) = row.as_object_mut() {
                for column in CLOCK_COLUMNS {
                    row.remove(column);
                }
            }
        }
    }
    copy
}

fn assert_same_dump(expected: &Value, actual: &Value, what: &str) {
    assert_eq!(
        strip_clock(expected),
        strip_clock(actual),
        "{what}: the rows the pinned driver reads differ"
    );
}

/// The plugin's `get` and the Rust mirror, compared key by key. `member` is the
/// OSD wire text, which P1.11d and P1.11e own, and `type` appears only when a
/// read answers something other than an array, which none of these do.
fn assert_same_view(expected: &Value, actual: &Value, what: &str) {
    let mut expected = expected.clone();
    let mut actual = actual.clone();
    let object = expected
        .as_object_mut()
        .unwrap_or_else(|| panic!("the plugin answered an object"));
    // The three list reads answer an OSD array whose entries are themselves JSON
    // text, so each entry is parsed before it is compared.
    for key in ["classifieds", "picks", "image_assets"] {
        let Some(rows) = object[key]["rows"].as_array() else {
            continue;
        };
        let parsed: Vec<Value> = rows
            .iter()
            .map(|row| {
                let text = row
                    .as_str()
                    .unwrap_or_else(|| panic!("{key} row is not a JSON string: {row}"));
                serde_json::from_str(text)
                    .unwrap_or_else(|error| panic!("{key} row {text}: {error}"))
            })
            .collect();
        object[key]["rows"] = Value::Array(parsed);
    }
    drop_member(&mut expected);
    drop_member(&mut actual);
    sort_keys(&mut expected);
    sort_keys(&mut actual);
    assert_eq!(expected, actual, "{what}");
}

fn drop_member(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("member");
            map.remove("type");
            let keys: Vec<String> = map.keys().cloned().collect();
            for key in keys {
                if let Some(inner) = map.get_mut(&key) {
                    drop_member(inner);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                drop_member(item);
            }
        }
        _ => {}
    }
}

/// Sort every object's keys, so the comparison does not depend on whether this
/// build of serde_json kept insertion order.
fn sort_keys(value: &mut Value) {
    match value {
        Value::Object(map) => {
            let mut sorted: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
            sorted.sort_by(|left, right| left.0.cmp(&right.0));
            *map = sorted.into_iter().collect();
            let keys: Vec<String> = map.keys().cloned().collect();
            for key in keys {
                if let Some(inner) = map.get_mut(&key) {
                    sort_keys(inner);
                }
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                sort_keys(item);
            }
        }
        _ => {}
    }
}

/// The two classified timestamps, checked against the local clock. The machine
/// is not on UTC, so a store that computed UTC seconds fails here and would pass
/// on a UTC host.
fn assert_clocks(dump: &Value, what: &str) {
    let epoch = chrono::NaiveDate::from_ymd_opt(1970, 1, 1)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .unwrap();
    let local = (chrono::Local::now().naive_local() - epoch).num_seconds();
    let utc = (chrono::Utc::now().naive_utc() - epoch).num_seconds();
    let rows = dump["classifieds"]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("{what}: the classifieds rows"));
    assert_eq!(rows.len(), 2, "{what}: both ads are stored");
    for row in rows {
        let id = row["classifieduuid"].as_str().unwrap();
        let created = row["creationdate"].as_i64().unwrap();
        let expires = row["expirationdate"].as_i64().unwrap();
        assert!(
            (created - local).abs() < CLOCK_SLACK,
            "{what}: {id} creationdate {created} is not the local clock ({local})"
        );
        // 173-186: Flags 2 expires in seven days, anything else in 365.
        let span = if id == AD_ONE {
            SEVEN_DAYS
        } else if id == AD_TWO {
            THREE_HUNDRED_SIXTY_FIVE_DAYS
        } else {
            panic!("{what}: unexpected classified {id}");
        };
        assert_eq!(expires - created, span, "{what}: {id} expiry");
        if (local - utc).abs() > CLOCK_SLACK {
            assert!(
                (created - utc).abs() > CLOCK_SLACK,
                "{what}: {id} creationdate {created} matches UTC, not the local clock"
            );
        }
    }
}

// ---------------------------------------------------------- field records

fn property_fields(props: &UserProfileProperties) -> Value {
    json!({
        "UserId": props.user_id.to_string(),
        "PartnerId": props.partner_id.to_string(),
        "PublishProfile": props.publish_profile,
        "PublishMature": props.publish_mature,
        "WebUrl": props.web_url,
        "WantToMask": props.want_to_mask,
        "WantToText": props.want_to_text,
        "SkillsMask": props.skills_mask,
        "SkillsText": props.skills_text,
        "Language": props.language,
        "ImageId": props.image_id.to_string(),
        "AboutText": props.about_text,
        "FirstLifeImageId": props.first_life_image_id.to_string(),
        "FirstLifeText": props.first_life_text,
    })
}

fn preference_fields(prefs: &UserPreferences) -> Value {
    json!({
        "UserId": prefs.user_id.to_string(),
        "IMViaEmail": prefs.im_via_email,
        "Visible": prefs.visible,
        "EMail": prefs.email,
    })
}

fn note_fields(notes: &UserProfileNotes) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("UserId".to_string(), json!(notes.user_id.to_string()));
    map.insert("TargetId".to_string(), json!(notes.target_id.to_string()));
    // The C# field has no initializer, so a miss leaves it null and the pinned
    // member form leaves the key out. A stored note is always text.
    if let Some(text) = &notes.notes {
        map.insert("Notes".to_string(), json!(text));
    }
    Value::Object(map)
}

fn pick_fields(pick: &UserProfilePick) -> Value {
    json!({
        "PickId": pick.pick_id.to_string(),
        "CreatorId": pick.creator_id.to_string(),
        "TopPick": pick.top_pick,
        "Name": pick.name,
        "OriginalName": pick.original_name,
        "Desc": pick.desc,
        "ParcelId": pick.parcel_id.to_string(),
        "SnapshotId": pick.snapshot_id.to_string(),
        "ParcelName": pick.parcel_name,
        "SimName": pick.sim_name,
        "GlobalPos": pick.global_pos,
        "Gatekeeper": pick.gatekeeper,
        "SortOrder": pick.sort_order,
        "Enabled": pick.enabled,
    })
}

fn classified_fields(ad: &UserClassifiedAdd) -> Value {
    json!({
        "ClassifiedId": ad.classified_id.to_string(),
        "CreatorId": ad.creator_id.to_string(),
        "CreationDate": ad.creation_date,
        "ExpirationDate": ad.expiration_date,
        "Category": ad.category,
        "Name": ad.name,
        "Description": ad.description,
        "ParcelId": ad.parcel_id.to_string(),
        "ParentEstate": ad.parent_estate,
        "SnapshotId": ad.snapshot_id.to_string(),
        "SimName": ad.sim_name,
        "GlobalPos": ad.global_pos,
        "ParcelName": ad.parcel_name,
        "Flags": ad.flags,
        "Price": ad.price,
    })
}

fn app_data_fields(app: &UserAppData) -> Value {
    json!({
        "TagId": app.tag_id,
        "DataKey": app.data_key,
        "UserId": app.user_id,
        "DataVal": app.data_val,
    })
}
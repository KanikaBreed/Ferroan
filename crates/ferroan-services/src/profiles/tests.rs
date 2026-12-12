// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Cross-read of the SQLite profiles store with the pinned plugin.
//!
//! `cargo xtask profiles cross sqlite` builds `tools/profiles-oracle` and runs
//! this test with `FERROAN_PROFILES_ORACLE` and `FERROAN_PROFILES_CROSS=1`.
//! Without the gate the test says so and passes, as the other stores'
//! cross-reads do; with it, an oracle path that is unset, empty or not a file
//! fails the test rather than skipping, because the task that set the gate built
//! the oracle first and reads a zero exit as the cross-read having run.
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
use tokio::sync::{Mutex, MutexGuard};
use uuid::Uuid;

use super::model::{
    UserAppData, UserClassifiedAdd, UserPreferences, UserProfileNotes, UserProfilePick,
    UserProfileProperties,
};
use super::store::{MAX_LIST_BYTES, MAX_LIST_ROWS, MAX_ROW_TEXT_BYTES, ProfilesStore, StoreError};

const CREATOR: &str = "11111111-1111-4111-8111-111111111111";
const TARGET: &str = "22222222-2222-4222-8222-222222222222";
const TARGET_TWO: &str = "33333333-3333-4333-8333-333333333333";
const AD_ONE: &str = "66666666-6666-4666-8666-666666666666";
const AD_TWO: &str = "66666667-6666-4666-8666-666666666667";
const PICK_ONE: &str = "55555555-5555-4555-8555-555555555555";
const PICK_TWO: &str = "55555556-5555-4555-8555-555555555555";
pub(super) const PARCEL: &str = "77777777-7777-4777-8777-777777777777";
pub(super) const SNAPSHOT: &str = "88888888-8888-4888-8888-888888888888";
pub(super) const OTHER_SNAPSHOT: &str = "99999999-9999-4999-8999-999999999999";
pub(super) const IMAGE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

/// `classifieds.creationdate` and `expirationdate` are wall clock, so the two
/// sides cannot write the same number and those two columns are checked against
/// the clock instead of against each other.
const CLOCK_COLUMNS: [&str; 2] = ["creationdate", "expirationdate"];

/// `UpdateClassifiedRecord` 173-186: `Flags == 2` expires in seven days and
/// anything else in 365.
pub(super) const SEVEN_DAYS: i64 = 7 * 86_400;
pub(super) const THREE_HUNDRED_SIXTY_FIVE_DAYS: i64 = 365 * 86_400;

/// How far apart two clock readings may be and still count as the same one.
pub(super) const CLOCK_SLACK: i64 = 600;

/// The two list bounds as `docs/LIMITS.md` records them, written out here and
/// deliberately **not** taken from `store.rs`.
///
/// A test that sizes its input from the constant it is checking cannot see the
/// constant move: raise `MAX_LIST_BYTES` and the seed row grows with it, so the
/// read still refuses and the test still passes with the bound lifted. That is
/// how the byte bound's mutation stayed green. These are the published numbers,
/// the test asserts the store's constants equal them, and the seed is built from
/// them, so a bound that moves in either direction fails here.
pub(super) const DOCUMENTED_MAX_LIST_ROWS: usize = 4096;
pub(super) const DOCUMENTED_MAX_LIST_BYTES: usize = 1024 * 1024;

/// How many characters `seed_classifieds` writes into `classifieduuid`. The byte
/// bound is charged over both text columns of a row, so a name that is meant to
/// land exactly on the bound is that much shorter than the bound.
const SEEDED_UUID_LEN: usize = 36;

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
    async fn apply(store: &ProfilesStore) -> Value {
        let classified_updated = store
            .update_classified_record(&mut ad_one_model())
            .await
            .unwrap();
        let classified_two_updated = store
            .update_classified_record(&mut ad_two_model())
            .await
            .unwrap();
        let pick_updated = store.update_picks_record(&pick_one()).await.unwrap();
        let pick_two_updated = store.update_picks_record(&pick_two()).await.unwrap();
        let note_updated = store
            .update_avatar_notes(&note_model(TARGET, Some("remembered")))
            .await
            .unwrap();
        let note_two_updated = store
            .update_avatar_notes(&note_model(TARGET_TWO, None))
            .await
            .unwrap();
        let properties_updated = store.update_avatar_properties(&properties()).await.unwrap();
        let interests_updated = store.update_avatar_interests(&interests()).await.unwrap();
        let preferences_updated = store.update_user_preferences(&preferences()).await.unwrap();
        let app_data_set = store.set_user_app_data(&app_data()).await.unwrap();
        // 223 against 230: the classified delete names `:ClasifiedId` in the
        // statement and binds `:ClassifiedId`, so the driver throws before it
        // runs anything, the pin catches it and answers false. The row stays.
        let classified_deleted = store.delete_classified_record(uuid(AD_TWO)).await.unwrap();
        // 447-470 is the one delete whose statement and bind agree.
        let pick_deleted = store.delete_picks_record(uuid(PICK_TWO)).await.unwrap();
        json!({
            "classified_updated": classified_updated,
            "classified_two_updated": classified_two_updated,
            "pick_updated": pick_updated,
            "pick_two_updated": pick_two_updated,
            "note_updated": note_updated,
            "note_two_updated": note_two_updated,
            "properties_updated": properties_updated,
            "interests_updated": interests_updated,
            "preferences_updated": preferences_updated,
            "app_data_set": app_data_set,
            "classified_deleted": classified_deleted,
            "pick_deleted": pick_deleted,
        })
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
    // Two ways to reach this test and they are not the same. With the gate unset —
    // a plain `cargo test`, CI, and every leg of `cargo xtask check` — the pinned
    // plugin has not been built, so the read is not run and says so on stderr, as
    // the other stores' cross-reads do. With the gate set, `cargo xtask profiles
    // cross sqlite` asked for it and has already built the oracle before it ran
    // cargo, so a missing, empty or non-file path is a mis-set variable and not a
    // reason to skip: the task maps a zero exit to success and would report a
    // cross-read that read nothing.
    let oracle = std::env::var("FERROAN_PROFILES_ORACLE").unwrap_or_default();
    if std::env::var("FERROAN_PROFILES_CROSS").ok().as_deref() != Some("1") {
        eprintln!("FERROAN_PROFILES_CROSS is unset; the profiles cross-read was not run");
        return;
    }
    assert!(
        !oracle.is_empty(),
        "FERROAN_PROFILES_CROSS=1 but FERROAN_PROFILES_ORACLE is unset or empty"
    );
    assert!(
        Path::new(&oracle).is_file(),
        "FERROAN_PROFILES_CROSS=1 but the oracle at {oracle} is not a file"
    );

    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-cross");

    // Write parity. The pinned plugin writes one database, the Rust store
    // another, and the pinned driver dumps both.
    let w_cs = copy_fixture(dir.path(), "w-cs");
    let w_rs = copy_fixture(dir.path(), "w-rs");
    let ado_cs = ado(&w_cs);
    let ado_rs = ado(&w_rs);
    let written_cs = probe(&oracle, &ado_cs, "store", &Script::body());
    let store = open(&w_rs).await;
    let written_rs = Script::apply(&store).await;
    store.close().await;
    assert_same_answers(&written_cs, &written_rs, "the write script");
    let dump_cs = probe(&oracle, &ado_cs, "dump", &Value::Null);
    let dump_rs = probe(&oracle, &ado_rs, "dump", &Value::Null);
    assert_same_dump(&dump_cs, &dump_rs, "the write script");
    assert_clocks(&dump_cs, "the plugin's write");
    assert_clocks(&dump_rs, "the rust write");

    // The second write, which is the only thing that tells `INSERT OR REPLACE`
    // from `INSERT`. The script above writes each key into tables the fixture
    // leaves empty, so a store that used a plain `INSERT` would answer the same
    // twelve and land the same rows. `classifieds` and `userpicks` both carry a
    // primary key, so the second write of the same key is a constraint failure
    // for `INSERT` — the pin's catch answers false over the driver's message
    // (`SQLiteUserProfilesData.cs` 122-217) — while `REPLACE` overwrites and
    // answers true. `usernotes` has no unique key, so its second write adds a
    // row on both sides and `GetAvatarNotes`' `SingleRow` still reads the first.
    let written_cs_again = probe(&oracle, &ado_cs, "store", &Script::body());
    let store = open(&w_rs).await;
    let written_rs_again = Script::apply(&store).await;
    store.close().await;
    assert_same_answers(
        &written_cs_again,
        &written_rs_again,
        "the write script, a second time",
    );
    let dump_cs_again = probe(&oracle, &ado_cs, "dump", &Value::Null);
    let dump_rs_again = probe(&oracle, &ado_rs, "dump", &Value::Null);
    assert_same_dump(
        &dump_cs_again,
        &dump_rs_again,
        "the write script, a second time",
    );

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
    let _written_rs = Script::apply(&store).await;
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

    // The one defect the write script above cannot show. `userdata` can never
    // acquire a row through the plugin — the read's insert fallback throws and
    // `SetUserAppData` is an UPDATE — so the update's `DataVal` bind is
    // unreachable and the app-data hit path is never taken. A row put in by hand
    // makes both observable, and it is the only place either is compared.
    let u_cs = copy_fixture(dir.path(), "u-cs");
    let u_rs = copy_fixture(dir.path(), "u-rs");
    let ado_u_cs = ado(&u_cs);
    let ado_u_rs = ado(&u_rs);
    seed_app_data(&u_cs).await;
    seed_app_data(&u_rs).await;
    let written_u_cs = probe(
        &oracle,
        &ado_u_cs,
        "store",
        &json!({ "set_app_data": app_data_json() }),
    );
    let store = open(&u_rs).await;
    let app_data_set = store.set_user_app_data(&app_data()).await.unwrap();
    store.close().await;
    assert_eq!(
        written_u_cs["app_data_set"],
        json!(app_data_set),
        "the app-data update answered differently from the plugin"
    );
    let dump_u_cs = probe(&oracle, &ado_u_cs, "dump", &Value::Null);
    let dump_u_rs = probe(&oracle, &ado_u_rs, "dump", &Value::Null);
    assert_same_dump(&dump_u_cs, &dump_u_rs, "the app-data row both sides wrote");
    let plugin_app = probe(&oracle, &ado_u_cs, "get", &APP_DATA_READ);
    let store = open(&u_rs).await;
    let rust_app = app_data_view(&store, CREATOR, "tag-one").await;
    store.close().await;
    // The body names `user` as well as `tag`, so `Store.Read` also answers
    // `properties` and `preferences` for it; both are compared in the two
    // directions above against a file the write script populated, and here
    // only the app-data entry is, because this phase seeds nothing else.
    assert_same_view(
        &plugin_app["app_data"],
        &rust_app["app_data"],
        "the app-data row both sides read",
    );

    // The declared-type rows, read by both sides from **one** file. Before this
    // phase the three tests below checked the `int` columns, the BLOBs and the
    // two NULL `userdata` values against numbers quoted in the tree, and none of
    // them called `probe(…, "get", …)`. Here the pinned plugin answers from the
    // same database this store reads, so a store that stopped decoding a BLOB,
    // or that read an `int` column without the pin's own conversion, fails the
    // cross-read and not only its own test.
    let declared = copy_fixture(dir.path(), "x-declared");
    seed_declared_type_rows(&declared).await;
    let ado_declared = ado(&declared);
    let plugin_declared = probe(&oracle, &ado_declared, "get", &declared_read_body());
    let store = open(&declared).await;
    let rust_declared = read_all(&store, &declared_read_body()).await;
    store.close().await;
    assert_same_view(
        &plugin_declared,
        &rust_declared,
        "the pin and this store read the declared-type rows",
    );

    // The two NULL `userdata` rows are two reads of two tags. One read answers
    // one row — the pin's `CommandBehavior.SingleRow` and this store's
    // `fetch_optional` both take the first — so two NULLs under one tag would
    // compare only one of them and the second would never be read by either.
    for (tag, what) in [
        (X_TAG_KEY_NULL, "the row whose DataKey is NULL"),
        (X_TAG_VAL_NULL, "the row whose DataVal is NULL"),
    ] {
        let body = json!({ "user": BLOB_CREATOR, "tag": tag });
        let plugin_null = probe(&oracle, &ado_declared, "get", &body);
        let store = open(&declared).await;
        let rust_null = app_data_view(&store, BLOB_CREATOR, tag).await;
        store.close().await;
        assert_same_view(&plugin_null["app_data"], &rust_null["app_data"], what);
    }

    dir.assert_removed();
}

/// The `get` body that reads the one app-data row the phase above seeds.
static APP_DATA_READ: std::sync::LazyLock<Value> =
    std::sync::LazyLock::new(|| json!({ "user": CREATOR, "tag": "tag-one" }));

/// Put one `userdata` row in by hand. Nothing in the pin's SQLite store can:
/// `GetUserAppData`'s insert fallback never assigns a `CommandText` (TB315) and
/// `SetUserAppData` is an UPDATE, so the table stays empty and `DataVal` is
/// never written by anything the plugin does.
async fn seed_app_data(path: &Path) {
    let pool = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3;", path.display()),
        &["UserProfiles"],
    )
    .await
    .unwrap();
    sqlx::query("INSERT INTO userdata (UserId, TagId, DataKey, DataVal) VALUES (?, ?, ?, ?)")
        .bind(CREATOR)
        .bind("tag-one")
        .bind("seed-key")
        .bind("seed-val")
        .execute(pool.sqlite().unwrap())
        .await
        .unwrap();
    pool.close().await;
}

/// `GetUserAppData` on a key the table holds, which the cross-read above only
/// ever sees on a miss.
pub(super) async fn app_data_view(store: &ProfilesStore, user: &str, tag: &str) -> Value {
    let mut app = UserAppData {
        user_id: user.to_string(),
        tag_id: tag.to_string(),
        ..UserAppData::new()
    };
    let mut result = String::new();
    let found = store
        .get_user_app_data(&mut app, &mut result)
        .await
        .unwrap();
    json!({
        "app_data": {
            "found": found,
            "result": result,
            "fields": app_data_fields(&app),
        }
    })
}

/// The two list bounds, each driven from both sides.
///
/// The pin has no `LIMIT`, no `OFFSET` and no `COUNT` anywhere in this layer, so
/// both of these are Ferroan's bounds and both refuse rather than truncate: a
/// short list would answer as though the creator had fewer ads. Each refusal
/// reports its limit id through `ferroan-diag`, which is what `docs/LIMITS.md`
/// promises and what the metrics render shows.
///
/// Both bounds are checked against the numbers the document publishes and then
/// driven one step inside and one step past, so a bound that moves, or a guard
/// that is off by one in either direction, fails here. Sizing the seed from the
/// store's own constant would not: the seed would move with it and the read
/// would still refuse.
#[tokio::test]
async fn the_profiles_list_bounds_refuse_instead_of_truncating() {
    // The whole body, so the two deltas below are this test's own: the
    // single-row bounds test refuses the same `profiles.row-bytes` id.
    let _bounds = bounds().await;
    assert_eq!(
        MAX_LIST_ROWS, DOCUMENTED_MAX_LIST_ROWS,
        "docs/LIMITS.md records {DOCUMENTED_MAX_LIST_ROWS} rows for profiles.rows"
    );
    assert_eq!(
        MAX_LIST_BYTES, DOCUMENTED_MAX_LIST_BYTES,
        "docs/LIMITS.md records {DOCUMENTED_MAX_LIST_BYTES} bytes for profiles.row-bytes"
    );

    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-bounds");

    // The row bound: 4,096 rows are kept and the 4,097th is refused.
    let at_rows = dir.path().join("rows-at.db");
    std::fs::copy(fixture_db(), &at_rows).unwrap();
    seed_classifieds(&at_rows, DOCUMENTED_MAX_LIST_ROWS, "ad").await;
    let store = open(&at_rows).await;
    let records = store
        .get_classified_records(uuid(CREATOR))
        .await
        .expect("a list at the row bound is kept");
    assert_eq!(records.len(), DOCUMENTED_MAX_LIST_ROWS);
    store.close().await;

    let rows = dir.path().join("rows.db");
    std::fs::copy(fixture_db(), &rows).unwrap();
    seed_classifieds(&rows, DOCUMENTED_MAX_LIST_ROWS + 1, "ad").await;
    let store = open(&rows).await;
    let before = refuse_count("profiles.rows");
    let error = store
        .get_classified_records(uuid(CREATOR))
        .await
        .expect_err("one row past the bound must be refused");
    assert!(matches!(error, StoreError::Rows), "{error:?}");
    store.close().await;
    // A delta over this test's own window, not a search of the whole metric text:
    // the line is process-global and another test's refusals put it there too.
    assert_eq!(
        refuse_count("profiles.rows"),
        before + 1,
        "the row bound must report itself once through ferroan-diag"
    );

    // The byte bound, which is charged across every query of one read together
    // and so is the sum of the two text columns of each row. `seed_classifieds`
    // writes a 36-character `classifieduuid`, so a name of the bound less that
    // lands exactly on it and one byte more passes it.
    let at_bound = DOCUMENTED_MAX_LIST_BYTES - SEEDED_UUID_LEN;
    let at_bytes = dir.path().join("bytes-at.db");
    std::fs::copy(fixture_db(), &at_bytes).unwrap();
    seed_classifieds(&at_bytes, 1, &"x".repeat(at_bound)).await;
    let store = open(&at_bytes).await;
    let records = store
        .get_classified_records(uuid(CREATOR))
        .await
        .expect("a row at the byte bound is kept");
    assert_eq!(records.len(), 1);
    store.close().await;

    let bytes = dir.path().join("bytes.db");
    std::fs::copy(fixture_db(), &bytes).unwrap();
    seed_classifieds(&bytes, 1, &"x".repeat(at_bound + 1)).await;
    let store = open(&bytes).await;
    let before = refuse_count("profiles.row-bytes");
    let error = store
        .get_classified_records(uuid(CREATOR))
        .await
        .expect_err("a row past the byte bound must be refused");
    assert!(matches!(error, StoreError::RowBytes), "{error:?}");
    store.close().await;
    assert_eq!(
        refuse_count("profiles.row-bytes"),
        before + 1,
        "the byte bound must report itself once through ferroan-diag"
    );

    dir.assert_removed();
}

/// Seed `count` classifieds for one creator. The table has fifteen `NOT NULL`
/// columns, so the rows are built as one statement: 4,097 of them one at a time
/// would be slower than the read under test.
async fn seed_classifieds(path: &Path, count: usize, name: &str) {
    // The bounds test works out how long a name has to be to land on the byte
    // bound from this, so the two cannot drift apart silently.
    assert_eq!(
        format!("{:08x}-0000-4000-8000-000000000000", 0).len(),
        SEEDED_UUID_LEN
    );
    let pool = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3;", path.display()),
        &["UserProfiles"],
    )
    .await
    .unwrap();
    let mut sql = String::from(
        "INSERT INTO classifieds (classifieduuid, creatoruuid, creationdate, \
         expirationdate, category, name, description, parceluuid, parentestate, \
         snapshotuuid, simname, posglobal, parcelname, classifiedflags, \
         priceforlisting) VALUES ",
    );
    for index in 0..count {
        if index > 0 {
            sql.push(',');
        }
        sql.push_str(" (?, ?, 0, 0, '0', ?, '', ?, 0, ?, '', '<0,0,0>', '', 0, 0)");
    }
    let mut query = sqlx::query(&sql);
    for index in 0..count {
        query = query
            .bind(format!("{index:08x}-0000-4000-8000-000000000000"))
            .bind(CREATOR)
            .bind(name)
            .bind(PARCEL)
            .bind(SNAPSHOT);
    }
    query.execute(pool.sqlite().unwrap()).await.unwrap();
    pool.close().await;
}

// ------------------------------------------------------ single-row text bound

/// The ids the single-row bound test seeds one oversized row under. They are
/// distinct from the cross-read's so the five reads under test do not meet.
const NOTE_USER: &str = "a1111111-1111-4111-8111-111111111111";
const NOTE_TARGET: &str = "a2222222-2222-4222-8222-222222222222";
const APP_USER: &str = "a3333333-3333-4333-8333-333333333333";
const APP_TAG: &str = "sr-tag";
const PROFILE_USER: &str = "a4444444-4444-4444-8444-444444444444";
const PICK_CREATOR: &str = "a5555555-5555-4555-8555-555555555555";
const PICK_ID: &str = "a6666666-6666-4666-8666-666666666666";
/// `seed_classifieds` writes index 0's `classifieduuid` as this and the test
/// seeds one classified, so this is the id `GetClassifiedInfo` reads.
const OVERSIZE_AD: &str = "00000000-0000-4000-8000-000000000000";

/// The five single-row reads refuse a row whose text is past `profiles.row-bytes`
/// before they decode a column, and report the limit id.
///
/// The pin reads every column at whatever size the table holds
/// (`SQLiteUserProfilesData.cs` 348 `(string)reader["description"]`, 494
/// `OSD.FromString((string)reader["notes"])`), so this is a Ferroan refusal the
/// pin does not have — the same divergence the two list bounds are — and it is
/// charged over the columns each read materialises as an owned string, computed
/// from the stored length so a megabyte column is refused before one byte of it
/// is copied. Each of the five is driven, so removing the bound or the `CASE`
/// flag from any one of them fails here, and a notes row exactly at the bound is
/// kept so the bound is not off by one in the refusing direction.
#[tokio::test]
async fn the_profiles_single_row_bounds_refuse_before_decoding() {
    // The whole body, so the delta below is this test's own: the list-bounds test
    // refuses the same `profiles.row-bytes` id.
    let _bounds = bounds().await;
    // The single-row text bound is the number LIMITS.md publishes for
    // profiles.row-bytes and the same one a list read is charged against. This
    // is written out and asserted equal rather than taken from the store, for
    // the reason the list-bounds test gives: a seed sized from the constant it
    // checks cannot see the constant move.
    assert_eq!(
        MAX_ROW_TEXT_BYTES, DOCUMENTED_MAX_LIST_BYTES,
        "docs/LIMITS.md records {DOCUMENTED_MAX_LIST_BYTES} bytes for profiles.row-bytes"
    );

    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-single-row-bounds");
    let db = dir.path().join("single-row.db");
    std::fs::copy(fixture_db(), &db).unwrap();

    // One row past the bound in each of the five tables a single-row read reads,
    // each under its own key. `over` is one byte past the bound, so the column
    // each read charges crosses it.
    let over = "x".repeat(DOCUMENTED_MAX_LIST_BYTES + 1);
    seed_notes(&db, NOTE_USER, NOTE_TARGET, &over).await;
    seed_userdata(&db, APP_USER, APP_TAG, "sr-key", &over).await;
    seed_profile(&db, PROFILE_USER, &over).await;
    seed_pick(&db, PICK_CREATOR, PICK_ID, PARCEL, &over).await;
    // classifieds has fifteen NOT NULL columns; seed_classifieds already builds
    // one and puts the oversized value in `name`, which the read charges.
    seed_classifieds(&db, 1, &over).await;

    let store = open(&db).await;
    let before = refuse_count("profiles.row-bytes");

    // GetAvatarNotes: the refused notes are never decoded, so the caller's null
    // stands — the bound fires before `text_cell` copies the column.
    let mut notes = UserProfileNotes::new(uuid(NOTE_USER), uuid(NOTE_TARGET));
    let error = store
        .get_avatar_notes(&mut notes)
        .await
        .expect_err("notes past the bound must be refused");
    assert!(matches!(error, StoreError::RowBytes), "{error:?}");
    assert!(
        notes.notes.is_none(),
        "the refused notes must not be decoded"
    );

    // GetAvatarProperties: six `text_cell` fields and three `uuid_cell` fields,
    // the about-text one of them.
    let mut props = UserProfileProperties::new();
    props.user_id = uuid(PROFILE_USER);
    let error = store
        .get_avatar_properties(&mut props)
        .await
        .expect_err("about-text past the bound must be refused");
    assert!(matches!(error, StoreError::RowBytes), "{error:?}");
    assert!(
        props.about_text.is_empty(),
        "the refused about-text must not be decoded"
    );

    // GetClassifiedInfo: the oversized `name` crosses the bound charged over the
    // nine text columns the fill materialises.
    let mut ad = UserClassifiedAdd::new();
    ad.classified_id = uuid(OVERSIZE_AD);
    let error = store
        .get_classified_info(&mut ad)
        .await
        .expect_err("a classified past the bound must be refused");
    assert!(matches!(error, StoreError::RowBytes), "{error:?}");

    // GetPickInfo: the oversized `description` crosses the bound.
    let error = store
        .get_pick_info(uuid(PICK_CREATOR), uuid(PICK_ID))
        .await
        .expect_err("a pick past the bound must be refused");
    assert!(matches!(error, StoreError::RowBytes), "{error:?}");

    // GetUserAppData: the oversized `DataVal`, one of the two nullable columns.
    let mut app = UserAppData::new();
    app.user_id = APP_USER.to_string();
    app.tag_id = APP_TAG.to_string();
    let mut result = String::new();
    let error = store
        .get_user_app_data(&mut app, &mut result)
        .await
        .expect_err("app-data past the bound must be refused");
    assert!(matches!(error, StoreError::RowBytes), "{error:?}");

    store.close().await;

    // Every refusal reports profiles.row-bytes through ferroan-diag, and the
    // guard above makes this test's window its own, so the exact five are
    // assertable rather than a floor another test's refusals could meet.
    let after = refuse_count("profiles.row-bytes");
    assert_eq!(
        after,
        before + 5,
        "five single-row refusals must each report: {before} -> {after}"
    );

    // A notes row exactly at the bound is kept and decoded in full, so the bound
    // is not off by one in the refusing direction.
    let at = dir.path().join("notes-at.db");
    std::fs::copy(fixture_db(), &at).unwrap();
    let at_bound = "x".repeat(DOCUMENTED_MAX_LIST_BYTES);
    seed_notes(&at, NOTE_USER, NOTE_TARGET, &at_bound).await;
    let store = open(&at).await;
    let mut notes = UserProfileNotes::new(uuid(NOTE_USER), uuid(NOTE_TARGET));
    store
        .get_avatar_notes(&mut notes)
        .await
        .expect("a notes row at the bound is kept");
    assert_eq!(
        notes.notes.as_deref().map(str::len),
        Some(DOCUMENTED_MAX_LIST_BYTES),
        "the kept notes are decoded in full at the bound"
    );
    store.close().await;

    dir.assert_removed();
}

/// The ids this test seeds its two oversized rows under, distinct from the
/// single-row bound test's so the reads under test do not meet.
const RENDERED_PICK_CREATOR: &str = "c1111111-1111-4111-8111-111111111111";
const RENDERED_PICK_ID: &str = "c2222222-2222-4222-8222-222222222222";
const RENDERED_AD: &str = "c3333333-3333-4000-8000-000000000000";
const RENDERED_CREATOR: &str = "c4444444-4444-4111-8111-111111111111";

/// A bound charged only over the columns the pin materialises as text leaves
/// every column a read decodes into owned text uncharged, and those are
/// reachable: SQLite gives a declared length no effect, so a `varchar` or `text`
/// column can hold a megabyte in a database written by anything other than the
/// pin, and `text_cell` and `any_cell` copy all of it before anything refuses.
/// The `int`-declared columns are **not** among them and must not be charged:
/// every read that reaches one casts it in its own SELECT, so what arrives is an
/// integer whatever class the column stores and there is no text to copy. This
/// is the test that says both halves — an ordinary text column past the bound is
/// refused and reports the limit, an `int` column past the same bound is not
/// refused and reads as the number SQLite's own conversion gives — and the same
/// two reads on ordinary rows still answer, so neither half turned every row
/// into a refusal.
#[tokio::test]
async fn the_profiles_bounds_charge_the_text_columns_and_only_those() {
    let _bounds = bounds().await;
    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-rendered-columns");
    let db = dir.path().join("rendered.db");
    std::fs::copy(fixture_db(), &db).unwrap();

    // One byte past the bound, in a text column and in an `int` column.
    let over = "x".repeat(DOCUMENTED_MAX_LIST_BYTES + 1);
    seed_row(
        &db,
        "INSERT INTO userpicks (pickuuid, creatoruuid, toppick, parceluuid, name, \
         description, snapshotuuid, user, originalname, simname, posglobal, sortorder, \
         enabled) VALUES (?, ?, 0, ?, ?, '', '', '', '', '', '<0,0,0>', 0, 0)",
        &[RENDERED_PICK_ID, RENDERED_PICK_CREATOR, PARCEL, &over],
    )
    .await;
    seed_row(
        &db,
        "INSERT INTO classifieds (classifieduuid, creatoruuid, creationdate, \
         expirationdate, category, name, description, parceluuid, parentestate, \
         snapshotuuid, simname, posglobal, parcelname, classifiedflags, \
         priceforlisting) VALUES (?, ?, ?, 0, '0', '', '', ?, 0, ?, '', '<0,0,0>', '', 0, 0)",
        &[RENDERED_AD, RENDERED_CREATOR, &over, PARCEL, SNAPSHOT],
    )
    .await;

    let store = open(&db).await;
    let before = refuse_count("profiles.row-bytes");

    // The text column: refused before a byte of it is decoded.
    let error = store
        .get_pick_info(uuid(RENDERED_PICK_CREATOR), uuid(RENDERED_PICK_ID))
        .await
        .expect_err("a name past the bound must be refused");
    assert!(matches!(error, StoreError::RowBytes), "{error:?}");

    // The `int` column: cast in the SELECT, so nothing is copied and nothing is
    // refused. SQLite's own conversion of text that is not a number is 0, which
    // is what the pin's driver reads there too.
    let mut ad = UserClassifiedAdd::new();
    ad.classified_id = uuid(RENDERED_AD);
    assert!(
        store
            .get_classified_info(&mut ad)
            .await
            .expect("an int column is cast in the SELECT and charges nothing"),
        "the read answers rather than refusing"
    );
    assert_eq!(
        ad.creation_date, 0,
        "a megabyte of 'x' converts to 0, as it does through the pin's driver"
    );

    store.close().await;

    let after = refuse_count("profiles.row-bytes");
    assert_eq!(
        after,
        before + 1,
        "only the text column reports: {before} -> {after}"
    );

    // The same two reads on rows with ordinary values still answer.
    let plain = dir.path().join("plain.db");
    std::fs::copy(fixture_db(), &plain).unwrap();
    seed_pick(&plain, PICK_CREATOR, PICK_ID, PARCEL, "a plain description").await;
    seed_classifieds(&plain, 1, "a plain name").await;
    let store = open(&plain).await;
    let pick = store
        .get_pick_info(uuid(PICK_CREATOR), uuid(PICK_ID))
        .await
        .expect("an ordinary pick is read");
    assert_eq!(pick.desc, "a plain description");
    let mut ordinary = UserClassifiedAdd::new();
    ordinary.classified_id = uuid(OVERSIZE_AD);
    assert!(
        store
            .get_classified_info(&mut ordinary)
            .await
            .expect("an ordinary classified is read"),
        "the seeded classified must be found"
    );
    store.close().await;

    dir.assert_removed();
}

/// Run one INSERT against a copy of the fixture database and close the pool.
async fn seed_row(path: &Path, sql: &str, binds: &[&str]) {
    let pool = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3;", path.display()),
        &["UserProfiles"],
    )
    .await
    .unwrap();
    let mut query = sqlx::query(sql);
    for bind in binds {
        query = query.bind(bind);
    }
    query.execute(pool.sqlite().unwrap()).await.unwrap();
    pool.close().await;
}

async fn seed_notes(path: &Path, user: &str, target: &str, notes: &str) {
    seed_row(
        path,
        "INSERT INTO usernotes (useruuid, targetuuid, notes) VALUES (?, ?, ?)",
        &[user, target, notes],
    )
    .await;
}

async fn seed_userdata(path: &Path, user: &str, tag: &str, key: &str, val: &str) {
    seed_row(
        path,
        "INSERT INTO userdata (UserId, TagId, DataKey, DataVal) VALUES (?, ?, ?, ?)",
        &[user, tag, key, val],
    )
    .await;
}

async fn seed_profile(path: &Path, user: &str, about: &str) {
    seed_row(
        path,
        "INSERT INTO userprofile (useruuid, profilePartner, profileAllowPublish, \
         profileMaturePublish, profileURL, profileWantToMask, profileWantToText, \
         profileSkillsMask, profileSkillsText, profileLanguages, profileImage, \
         profileAboutText, profileFirstImage, profileFirstText) \
         VALUES (?, '', 0, 0, '', 0, '', 0, '', '', '', ?, '', '')",
        &[user, about],
    )
    .await;
}

async fn seed_pick(path: &Path, creator: &str, pick: &str, parcel: &str, description: &str) {
    seed_row(
        path,
        "INSERT INTO userpicks (pickuuid, creatoruuid, toppick, parceluuid, name, \
         description, snapshotuuid, user, originalname, simname, posglobal, sortorder, \
         enabled) VALUES (?, ?, 0, ?, '', ?, '', '', '', '', '<0,0,0>', 0, 0)",
        &[pick, creator, parcel, description],
    )
    .await;
}

/// The number of `refuse` hits `ferroan-diag` has counted for one limit id, or
/// zero when it has not been hit. The counter is process-global, so a test that
/// caused refusals asserts a delta over a window it holds to itself — [`bounds`]
/// — rather than a value another test can move.
pub(super) fn refuse_count(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// `ferroan-diag`'s refuse counters are process-global and cargo runs the tests
/// of one binary in parallel threads, so a count measured without this guard can
/// be added to by another test's refusals. The two bounds tests share
/// `profiles.row-bytes`, and the list test used to assert that the whole metric
/// text *contains* the limit's line — not a report of its own, but of whichever
/// test happened to leave it there.
///
/// Measured with `ListGuard::oversize`'s `refuse` deleted, that assertion went
/// red in three runs of three, because the single-row test's five refusals had
/// not landed yet; it goes green in any run where they have. So it proved neither
/// the reporting nor its absence, and the fix is not that it was reliably masked
/// but that it could not attribute a report at all. Each bounds test now holds
/// this guard for the whole of its body and asserts the exact delta its own read
/// caused, which deleting either `refuse` call turns red.
///
/// The mutex is `tokio`'s and not `std`'s, because the guard is held across the
/// reads it measures and clippy denies a `std` guard across an await point. Each
/// `#[tokio::test]` runs on its own thread, so the holder always makes progress.
static BOUNDS: Mutex<()> = Mutex::const_new(());

pub(super) async fn bounds() -> MutexGuard<'static, ()> {
    BOUNDS.lock().await
}

// ------------------------------------------------------------------- plumbing

pub(super) fn uuid(text: &str) -> Uuid {
    text.parse()
        .unwrap_or_else(|error| panic!("{text}: {error}"))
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
    probe_backend(oracle, ado_string, "sqlite", op, body)
}

/// [`probe`] with the backend named: the MySQL cross-read runs the same oracle
/// through `MySqlConnector` on the shared server, with the connection string
/// `cargo xtask profiles cross mysql` put in `FERROAN_PROFILES_ADO_MYSQL`.
/// The oracle takes the same two environment variables either way and picks
/// the ADO provider from the backend name.
pub(super) fn probe_backend(
    oracle: &str,
    ado_string: &str,
    backend: &str,
    op: &str,
    body: &Value,
) -> Value {
    let mut child = std::process::Command::new("dotnet")
        .arg(oracle)
        .arg(op)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("MSBUILDDISABLENODEREUSE", "1")
        .env("FERROAN_PROFILES_BACKEND", backend)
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
    }
}

fn app_data() -> UserAppData {
    UserAppData {
        user_id: CREATOR.to_string(),
        tag_id: "tag-one".to_string(),
        data_key: "key-one".to_string(),
        data_val: "value-one".to_string(),
    }
}

// ------------------------------------------------------------------ reading

/// Every read `Store.Read` performs, in its order, through the Rust store, and
/// every field of every model it fills, spelled with the C# field names.
pub(super) async fn read_all(store: &ProfilesStore, body: &Value) -> Value {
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
    let found = store
        .get_user_preferences(&mut prefs, &mut result)
        .await
        .unwrap();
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

    out.insert(
        "app_data".to_string(),
        app_data_view(store, &user.to_string(), tag).await["app_data"].clone(),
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

/// The two single-row reads over a row that is not there. The fixture carries the
/// six `UserProfiles` tables and no rows, so neither can exist, and neither
/// branch is reached by the cross-read: every `get` body it sends names a pick and
/// two classifieds the write script or [`seed_declared_type_rows`] has already
/// written, and no other test reads a model back over an empty table. What the pin
/// answers for these two reads is not measured, so what is pinned here is this
/// store's, and the gap is named in
/// [docs/found/Q34a.md](../../../../docs/found/Q34a.md) rather than closed.
#[tokio::test]
async fn a_pick_and_an_ad_that_are_not_there_answer_the_fresh_models() {
    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-absent");
    let db = copy_fixture(dir.path(), "absent");
    let store = open(&db).await;
    // A UUID no fixture row, seed or write script uses.
    let absent = uuid("dddddddd-dddd-4ddd-8ddd-dddddddddddd");
    // Every field spelled out from the C# field initialisers, `UserProfiles.cs`
    // 33-49 for the ad and 105-124 for the pick, the way
    // `defaults_match_the_csharp_field_initializers` lists them: every text field
    // empty except `GlobalPos`, every id nil, every number and flag zero. Neither
    // expectation is taken from `UserProfilePick::new()` or
    // `UserClassifiedAdd::new()`, which is what the branches under test call, nor
    // from their derived `Default`, which is the ported type and would move with
    // it. An expectation built by either moves with the code it checks and cannot
    // fail when that code moves, and what these two reads answer over no row is
    // the whole of the assertion.
    let fresh_pick = UserProfilePick {
        pick_id: Uuid::nil(),
        creator_id: Uuid::nil(),
        top_pick: false,
        name: String::new(),
        original_name: String::new(),
        desc: String::new(),
        parcel_id: Uuid::nil(),
        snapshot_id: Uuid::nil(),
        parcel_name: String::new(),
        sim_name: String::new(),
        global_pos: "<0,0,0>".to_string(),
        gatekeeper: String::new(),
        sort_order: 0,
        enabled: false,
    };
    let fresh_ad = UserClassifiedAdd {
        classified_id: absent,
        creator_id: Uuid::nil(),
        creation_date: 0,
        expiration_date: 0,
        category: 0,
        name: String::new(),
        description: String::new(),
        parcel_id: Uuid::nil(),
        parent_estate: 0,
        snapshot_id: Uuid::nil(),
        sim_name: String::new(),
        global_pos: "<0,0,0>".to_string(),
        parcel_name: String::new(),
        flags: 0,
        price: 0,
    };

    // GetPickInfo 348-365: `while (reader.Read())` over no row leaves the model
    // the caller built, and the read answers it rather than refusing.
    let pick = store
        .get_pick_info(absent, absent)
        .await
        .expect("a read over a row that is not there is not an error");
    assert_eq!(
        pick, fresh_pick,
        "the no-row branch answers the model the field initialisers leave"
    );

    // GetClassifiedInfo 251-286: the method answers true and leaves the caller's
    // model at the values it was given, which is the shape the capture shows for
    // an ad whose price overflows at 271.
    let mut ad = fresh_ad.clone();
    let found = store
        .get_classified_info(&mut ad)
        .await
        .expect("GetClassifiedInfo answers true over a row that is not there");
    assert!(found, "the method always answers true");
    assert_eq!(ad, fresh_ad, "and leaves the caller's model untouched");

    store.close().await;
    dir.assert_removed();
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

/// The answer each of the twelve writes gave. The plugin's `store` operation
/// records one bool per write and this store's methods return the same twelve,
/// so a write that answers true over a row that never landed — the shape TB312
/// and TB315 have — cannot pass by matching the rows alone.
pub(super) fn assert_same_answers(plugin: &Value, rust: &Value, what: &str) {
    let keys = rust
        .as_object()
        .unwrap_or_else(|| panic!("the rust write answers an object"));
    assert_eq!(keys.len(), 12, "{what}: the script has twelve writes");
    for (key, answer) in keys {
        // `get`, not an index: a key the plugin never recorded is a mismatch
        // like any other, and indexing it would panic with the driver's own
        // "no entry found for key" instead of naming the write.
        assert_eq!(
            plugin.get(key),
            Some(answer),
            "{what}: {key} answered differently from the plugin"
        );
    }
}

pub(super) fn assert_same_dump(expected: &Value, actual: &Value, what: &str) {
    assert_eq!(
        strip_clock(expected),
        strip_clock(actual),
        "{what}: the rows the pinned driver reads differ"
    );
}

/// The plugin's `get` and the Rust mirror, compared key by key. `member` is the
/// OSD wire text, which P1.11d and P1.11e own, and `type` appears only when a
/// read answers something other than an array, which none of these do.
pub(super) fn assert_same_view(expected: &Value, actual: &Value, what: &str) {
    let mut expected = expected.clone();
    let mut actual = actual.clone();
    let object = expected
        .as_object_mut()
        .unwrap_or_else(|| panic!("the plugin answered an object"));
    // The three list reads answer an OSD array whose entries are themselves JSON
    // text, so each entry is parsed before it is compared.
    for key in ["classifieds", "picks", "image_assets"] {
        // A reply carries only the reads its body asked for, so the app-data
        // view has no `classifieds` key at all and this has to skip it rather
        // than index it.
        let Some(rows) = object
            .get(key)
            .and_then(|entry| entry.get("rows"))
            .and_then(Value::as_array)
        else {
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

pub(super) fn property_fields(props: &UserProfileProperties) -> Value {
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

pub(super) fn preference_fields(prefs: &UserPreferences) -> Value {
    json!({
        "UserId": prefs.user_id.to_string(),
        "IMViaEmail": prefs.im_via_email,
        "Visible": prefs.visible,
        "EMail": prefs.email,
    })
}

pub(super) fn note_fields(notes: &UserProfileNotes) -> Value {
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

pub(super) fn pick_fields(pick: &UserProfilePick) -> Value {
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

pub(super) fn classified_fields(ad: &UserClassifiedAdd) -> Value {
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

pub(super) fn app_data_fields(app: &UserAppData) -> Value {
    json!({
        "TagId": app.tag_id,
        "DataKey": app.data_key,
        "UserId": app.user_id,
        "DataVal": app.data_val,
    })
}

// ------------------------------------------------------------- blob columns

/// The ids the blob test seeds. They are distinct from every other test's, so
/// the reads under test do not meet.
const BLOB_CREATOR: &str = "b1111111-1111-4111-8111-111111111111";
const BLOB_PICK_ONE: &str = "b2222222-2222-4222-8222-222222222222";
const BLOB_PICK_TWO: &str = "b3333333-3333-4333-8333-333333333333";
const BLOB_PICK_THREE: &str = "b4444444-4444-4444-8444-444444444444";
const BLOB_PARCEL: &str = "b5555555-5555-4555-8555-555555555555";
const BLOB_NOTE_USER: &str = "b6666666-6666-4666-8666-666666666666";
const BLOB_NOTE_TARGET: &str = "b7777777-7777-4777-8777-777777777777";
const BLOB_AD: &str = "b8888888-8888-4888-8888-888888888888";
const BLOB_ASSET_CREATOR: &str = "b9999999-9999-4999-8999-999999999999";
const BLOB_ASSET_AD: &str = "baaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
const BLOB_SNAPSHOT: &str = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";

/// Run one INSERT written as SQL rather than as bound text.
///
/// [`seed_row`] binds `&str`, and a text-affinity column stores what it is given
/// except for numbers, which SQLite converts to text: a BLOB is never converted,
/// so a blob literal in the statement is the only way to put the one storage
/// class the reads below turn on into a `varchar`, `char` or `text` column.
async fn seed_sql(path: &Path, sql: &str) {
    let pool = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3;", path.display()),
        &["UserProfiles"],
    )
    .await
    .unwrap();
    sqlx::query(sql)
        .execute(pool.sqlite().unwrap())
        .await
        .unwrap();
    pool.close().await;
}

/// One `userpicks` row whose `name` is the SQL expression `name`, for the three
/// picks of [`the_profiles_reads_end_where_a_column_holds_a_blob`].
fn pick_sql(pick: &str, creator: &str, name: &str) -> String {
    format!(
        "INSERT INTO userpicks (pickuuid, creatoruuid, toppick, parceluuid, name, \
         description, snapshotuuid, user, originalname, simname, posglobal, sortorder, \
         enabled) VALUES ('{pick}', '{creator}', 0, '{BLOB_PARCEL}', {name}, '', '', '', '', \
         '', '<0,0,0>', 0, 0)"
    )
}

/// One `classifieds` row whose `snapshotuuid` is the SQL expression `snapshot`.
fn classified_sql(id: &str, creator: &str, snapshot: &str) -> String {
    format!(
        "INSERT INTO classifieds (classifieduuid, creatoruuid, creationdate, expirationdate, \
         category, name, description, parceluuid, parentestate, snapshotuuid, simname, \
         posglobal, parcelname, classifiedflags, priceforlisting) VALUES ('{id}', '{creator}', \
         0, 0, '0', '', '', '{BLOB_PARCEL}', 0, {snapshot}, '', '<0,0,0>', '', 0, 0)"
    )
}

/// One `userprofile` row whose `profileImage` is the SQL expression `image`.
fn profile_image_sql(user: &str, image: &str) -> String {
    format!(
        "INSERT INTO userprofile (useruuid, profilePartner, profileAllowPublish, \
         profileMaturePublish, profileURL, profileWantToMask, profileWantToText, \
         profileSkillsMask, profileSkillsText, profileLanguages, profileImage, \
         profileAboutText, profileFirstImage, profileFirstText) \
         VALUES ('{user}', '', 0, 0, '', 0, '', 0, '', '', {image}, '', '', '')"
    )
}

/// A BLOB in a `char`, `varchar` or `text` column reads as the text the pin's
/// driver materialises for it, and the read carries on.
///
/// **This is the pin's measured behaviour, not this store's reading of it.**
/// `System.Data.SQLite` picks the CLR type from the *declared* column type, so a
/// blob in one of these columns is materialised as `System.String`: the oracle's
/// dump at Pin10 `7dbaf74dd6` reports `typeof() = blob` beside `$clr =
/// System.String`, with `x'c3a9'` as `"é"`, `x'41c3a9'` as `"Aé"` and `x'ff'` as
/// U+FFFD. `(string)reader[...]` therefore cannot throw, the `catch` is never
/// reached, `GetAvatarPicks` answers every row it was given, `GetAvatarNotes`
/// assigns the blob's text and `GetUserImageAssets` answers all of its strings.
/// `docs/found/Q34a.md` divergence 5 carries the record.
///
/// Nothing the pin writes can put a blob there — every value goes in through
/// `AddWithValue(name, value.ToString())` or an `int`, and SQLite converts
/// numeric data to text in a text-affinity column but never a blob — so this is
/// outside input like any other row, from a database written by something else.
#[tokio::test]
async fn a_blob_in_a_text_column_reads_as_the_pins_lossy_text() {
    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-blob");

    // GetAvatarPicks: a row before, then two blobs, so a read that stopped is
    // told apart from one that decoded. `x'616263'` is "abc" and `x'c3a9'` is
    // "é", both the oracle's own measurements.
    let picks = dir.path().join("picks.db");
    std::fs::copy(fixture_db(), &picks).unwrap();
    seed_sql(
        &picks,
        &pick_sql(BLOB_PICK_ONE, BLOB_CREATOR, "'pick-before'"),
    )
    .await;
    seed_sql(&picks, &pick_sql(BLOB_PICK_TWO, BLOB_CREATOR, "x'616263'")).await;
    seed_sql(&picks, &pick_sql(BLOB_PICK_THREE, BLOB_CREATOR, "x'c3a9'")).await;
    let store = open(&picks).await;
    let records = store
        .get_avatar_picks(uuid(BLOB_CREATOR))
        .await
        .expect("a blob in a text column is text to the pin and to this store");
    let seen: Vec<(String, String)> = records
        .into_iter()
        .map(|record| (record.pick_uuid, record.name))
        .collect();
    assert_eq!(
        seen,
        vec![
            (BLOB_PICK_ONE.to_string(), "pick-before".to_string()),
            (BLOB_PICK_TWO.to_string(), "abc".to_string()),
            (BLOB_PICK_THREE.to_string(), "é".to_string()),
        ],
        "every row the pin answers, with each blob decoded as its UTF-8 text"
    );
    store.close().await;

    // GetAvatarNotes 472-505: the catch leaves the caller's value standing and
    // still answers true. `x'ff'` is not valid UTF-8, so the replacement
    // character is the whole of this answer.
    let notes = dir.path().join("notes.db");
    std::fs::copy(fixture_db(), &notes).unwrap();
    seed_sql(
        &notes,
        &format!(
            "INSERT INTO usernotes (useruuid, targetuuid, notes) VALUES ('{BLOB_NOTE_USER}', \
             '{BLOB_NOTE_TARGET}', x'ff')"
        ),
    )
    .await;
    let store = open(&notes).await;
    let mut note = UserProfileNotes::new(uuid(BLOB_NOTE_USER), uuid(BLOB_NOTE_TARGET));
    assert!(
        store
            .get_avatar_notes(&mut note)
            .await
            .expect("a blob in a text column is text to the pin and to this store"),
        "GetAvatarNotes answers true whatever the row holds"
    );
    assert_eq!(
        note.notes.as_deref(),
        Some("\u{FFFD}"),
        "the invalid byte is replaced the way the pin's UTF-8 decode replaces it"
    );
    store.close().await;

    // GetUserImageAssets 907-969: the blob is in the first query's column and
    // the two queries behind it still answer, which is what the pin's single
    // `try` gives once nothing inside it throws.
    let assets = dir.path().join("assets.db");
    std::fs::copy(fixture_db(), &assets).unwrap();
    seed_sql(&assets, &classified_sql(BLOB_AD, BLOB_CREATOR, "x'ff'")).await;
    seed_sql(&assets, &profile_image_sql(BLOB_CREATOR, "'image'")).await;
    let store = open(&assets).await;
    assert_eq!(
        store
            .get_user_image_assets(uuid(BLOB_CREATOR))
            .await
            .expect("a blob in a text column is text to the pin and to this store"),
        vec!["\u{FFFD}".to_string(), "image".to_string(), String::new()],
        "the snapshot the first query reads, then the profile's two images"
    );
    store.close().await;

    // The same read with the blob in the *third* query's column and a valid
    // snapshot in the first, so the order of the answers is the proof.
    let kept = dir.path().join("assets-kept.db");
    std::fs::copy(fixture_db(), &kept).unwrap();
    seed_sql(
        &kept,
        &classified_sql(
            BLOB_ASSET_AD,
            BLOB_ASSET_CREATOR,
            &format!("'{BLOB_SNAPSHOT}'"),
        ),
    )
    .await;
    seed_sql(&kept, &profile_image_sql(BLOB_ASSET_CREATOR, "x'0304'")).await;
    let store = open(&kept).await;
    assert_eq!(
        store
            .get_user_image_assets(uuid(BLOB_ASSET_CREATOR))
            .await
            .expect("a blob in a text column is text to the pin and to this store"),
        vec![
            BLOB_SNAPSHOT.to_string(),
            "\u{3}\u{4}".to_string(),
            String::new()
        ],
        "the first query's snapshot, then the third query's two images"
    );
    store.close().await;

    dir.assert_removed();
}

/// An `int`-declared column reads the way the pin's driver reads one: SQLite's
/// own integer conversion of whatever class the column stores, cut to 32 bits.
///
/// **Measured at Pin10 `7dbaf74dd6` through the compiled
/// `SQLiteUserProfilesData` by the independent review of this row's commits of
/// 10 December 2026,** not read out of either source. They are re-derivable on
/// this host, and [`profiles_sqlite_cross_read`] now does it: its
/// declared-type phase seeds these same five cases into one file and compares
/// the pinned plugin's answers with this store's. Two of them land on different
/// columns there. The ad whose `snapshotuuid` is a BLOB ends its fill at 264, two
/// statements before `creationdate` at 266, so a mutation of that column's cast
/// is invisible on it; the cross-read therefore carries the text case on the
/// second ad's `creationdate` and the 33-bit case on that same row's
/// `expirationdate`, and both ads hold `'abc'` in `creationdate`. The review's reason for
/// putting them outside the cross-read was that the read-only Pin10 checkout is
/// a shallow clone the oracle cannot build from; the checkout is a depth-1
/// clone (`.git/shallow` present, `git rev-list --count HEAD` answers 1,
/// measured 11 December 2026), but `cargo xtask profiles cross sqlite` checks
/// the pin out in a task-owned clone under `.scratch/oracle-sources` and builds
/// the oracle from that, so the shallowness of the shared checkout is not what
/// stops it. [docs/found/Q34a.md](../../../../docs/found/Q34a.md) carries the
/// SQLite half of the measurement, checked against SQLite itself. The driver
/// materialises an `int` column as `System.Int32` through `sqlite3_column_int`,
/// whatever class the column stores, so `'True'` and `'abc'` read as 0, a value
/// past 32 bits keeps its low 32 bits, and nothing but a SQL NULL can make the
/// pin's `(int)` cast, its `Convert.ToInt32` or its `bool.TryParse` meet a
/// non-number. The five rows below are the five the review answered:
///
/// | Read | Seeded row | Pin10 |
/// | --- | --- | --- |
/// | `GetPickInfo` 358-359 | `toppick = 'True'`, `enabled = 'true'` | `TopPick` false, `Enabled` false |
/// | `GetPickInfo` 365 | `sortorder = 4294967301` | `SortOrder` 5 |
/// | `GetClassifiedInfo` 266 | `creationdate = 'abc'` | `CreationDate` 0, every later field filled |
/// | `GetClassifiedInfo` 266 | `creationdate = 4294967301` | `CreationDate` 5, every later field filled |
/// | `GetAvatarProperties` 584 | `profileWantToMask = 'zz'` | true, `WantToMask` 0, every later field read |
///
/// SQLite's text affinity keeps text that is not numeric as text, so a database
/// written by anything other than the pin can hold one of these in an `int`
/// column, and the pin reads it as a number all the same.
#[tokio::test]
async fn the_int_declared_columns_read_the_way_the_driver_reads_them() {
    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-int-columns");

    // GetPickInfo: `toppick` and `enabled` go through `bool_cell`, which renders
    // the driver's `Int32` and parses it, and `sortorder` through `int_cell`.
    let picks = dir.path().join("picks.db");
    std::fs::copy(fixture_db(), &picks).unwrap();
    seed_sql(
        &picks,
        &format!(
            "INSERT INTO userpicks (pickuuid, creatoruuid, toppick, parceluuid, name, \
             description, snapshotuuid, user, originalname, simname, posglobal, sortorder, \
             enabled) VALUES ('{BLOB_PICK_ONE}', '{BLOB_CREATOR}', 'True', '{BLOB_PARCEL}', \
             'pick', '', '', '', '', '', '<0,0,0>', 4294967301, 'true')"
        ),
    )
    .await;
    let store = open(&picks).await;
    let pick = store
        .get_pick_info(uuid(BLOB_CREATOR), uuid(BLOB_PICK_ONE))
        .await
        .expect("the driver converts every class an int column can store");
    assert!(
        !pick.top_pick && !pick.enabled,
        "'True' and 'true' read as the integer 0, and bool.TryParse refuses \"0\""
    );
    assert_eq!(
        pick.sort_order, 5,
        "4294967301 keeps its low 32 bits, which is what the driver's Int32 holds"
    );
    store.close().await;

    // GetClassifiedInfo 266: `creationdate` goes through `Convert.ToInt32` of
    // the driver's `Int32`, and the fill carries on past it.
    let ad_sql = |id: &str, creation: &str| {
        format!(
            "INSERT INTO classifieds (classifieduuid, creatoruuid, creationdate, \
             expirationdate, category, name, description, parceluuid, parentestate, \
             snapshotuuid, simname, posglobal, parcelname, classifiedflags, \
             priceforlisting) VALUES ('{id}', '{BLOB_CREATOR}', {creation}, 0, '0', \
             'name3', '', '{BLOB_PARCEL}', 0, '{BLOB_SNAPSHOT}', '', '<0,0,0>', '', 0, 5)"
        )
    };
    let text_date = dir.path().join("text-date.db");
    std::fs::copy(fixture_db(), &text_date).unwrap();
    seed_sql(&text_date, &ad_sql(BLOB_AD, "'abc'")).await;
    let store = open(&text_date).await;
    let mut ad = UserClassifiedAdd::new();
    ad.classified_id = uuid(BLOB_AD);
    assert!(
        store
            .get_classified_info(&mut ad)
            .await
            .expect("the driver converts every class an int column can store"),
        "GetClassifiedInfo always answers true"
    );
    assert_eq!(ad.creation_date, 0, "'abc' reads as the integer 0");
    assert_eq!(ad.name, "name3", "the fill carries on past it");
    assert_eq!(ad.price, 5, "and reaches the last column the read fills");
    store.close().await;

    let wide_date = dir.path().join("wide-date.db");
    std::fs::copy(fixture_db(), &wide_date).unwrap();
    seed_sql(&wide_date, &ad_sql(BLOB_AD, "4294967301")).await;
    let store = open(&wide_date).await;
    let mut ad = UserClassifiedAdd::new();
    ad.classified_id = uuid(BLOB_AD);
    assert!(
        store
            .get_classified_info(&mut ad)
            .await
            .expect("the driver converts every class an int column can store"),
        "GetClassifiedInfo always answers true"
    );
    assert_eq!(
        ad.creation_date, 5,
        "4294967301 keeps its low 32 bits, as the driver's Int32 does"
    );
    assert_eq!(ad.name, "name3");
    store.close().await;

    // GetAvatarProperties 584: `profileWantToMask` is an `int` column and the
    // eleven fields after it are read.
    let props = dir.path().join("props.db");
    std::fs::copy(fixture_db(), &props).unwrap();
    seed_sql(
        &props,
        &format!(
            "INSERT INTO userprofile (useruuid, profilePartner, profileAllowPublish, \
             profileMaturePublish, profileURL, profileWantToMask, profileWantToText, \
             profileSkillsMask, profileSkillsText, profileLanguages, profileImage, \
             profileAboutText, profileFirstImage, profileFirstText) VALUES ('{BLOB_CREATOR}', \
             '{BLOB_PARCEL}', 0, 0, 'http://example.invalid/p', 'zz', 'want-text', 7, \
             'skills-text', 'en', '{BLOB_SNAPSHOT}', 'about-text', '{BLOB_ASSET_AD}', \
             'first-text')"
        ),
    )
    .await;
    let store = open(&props).await;
    let mut read = UserProfileProperties::new();
    read.user_id = uuid(BLOB_CREATOR);
    assert!(
        store
            .get_avatar_properties(&mut read)
            .await
            .expect("the driver converts every class an int column can store"),
        "a row the table holds answers true"
    );
    assert_eq!(read.want_to_mask, 0, "'zz' reads as the integer 0");
    assert_eq!(read.skills_mask, 7, "the other mask is a plain integer");
    assert_eq!(read.want_to_text, "want-text");
    assert_eq!(read.language, "en");
    assert_eq!(read.about_text, "about-text");
    assert_eq!(
        read.first_life_text, "first-text",
        "every field after the mask is read, which is the pin's answer"
    );
    store.close().await;

    dir.assert_removed();
}

/// `GetUserAppData` answers false with the runtime's own cast message when the
/// row it found holds a SQL NULL in either nullable column, and keeps the field
/// the cast at 842 already assigned.
///
/// **Measured at Pin10 `7dbaf74dd6`.** The method's whole body sits in a `try`
/// (830-871), the `(string)` cast of `DBNull` at 842 throws
/// `InvalidCastException`, the catch at 866-871 copies its message into `result`
/// and answers false, and a row the table does not hold is a different refusal
/// with a different message (TB315). `DataKey` and `DataVal` are the only
/// nullable columns in the six tables, so a NULL is the one value these two
/// casts can refuse.
#[tokio::test]
async fn a_null_in_either_app_data_column_answers_false_with_the_pins_message() {
    const NULL_CAST: &str =
        "Unable to cast object of type 'System.DBNull' to type 'System.String'.";
    let dir = ferroan_testkit::TempDir::new("ferroan-profiles-app-data-null");

    let app_data_sql = |key: &str, value: &str| {
        format!(
            "INSERT INTO userdata (UserId, TagId, DataKey, DataVal) VALUES ('{CREATOR}', \
             'tag-one', {key}, {value})"
        )
    };

    // DataKey NULL: 842 throws, so neither field is assigned.
    let key_null = dir.path().join("key-null.db");
    std::fs::copy(fixture_db(), &key_null).unwrap();
    seed_sql(&key_null, &app_data_sql("NULL", "'seed-val'")).await;
    let store = open(&key_null).await;
    let mut app = UserAppData {
        user_id: CREATOR.to_string(),
        tag_id: "tag-one".to_string(),
        ..UserAppData::new()
    };
    let mut result = String::new();
    assert!(
        !store
            .get_user_app_data(&mut app, &mut result)
            .await
            .expect("a NULL is the pin's refusal, not a database failure"),
        "the pin answers false rather than throwing out of the method"
    );
    assert_eq!(result, NULL_CAST, "the runtime's own cast message");
    assert!(
        app.data_key.is_empty() && app.data_val.is_empty(),
        "842 threw before it assigned anything"
    );
    store.close().await;

    // DataVal NULL: 842 assigns and 843 throws, so `data_key` keeps the row's.
    let value_null = dir.path().join("value-null.db");
    std::fs::copy(fixture_db(), &value_null).unwrap();
    seed_sql(&value_null, &app_data_sql("'seed-key'", "NULL")).await;
    let store = open(&value_null).await;
    let mut app = UserAppData {
        user_id: CREATOR.to_string(),
        tag_id: "tag-one".to_string(),
        ..UserAppData::new()
    };
    let mut result = String::new();
    assert!(
        !store
            .get_user_app_data(&mut app, &mut result)
            .await
            .expect("a NULL is the pin's refusal, not a database failure"),
        "the pin answers false rather than throwing out of the method"
    );
    assert_eq!(result, NULL_CAST, "the runtime's own cast message");
    assert_eq!(
        app.data_key, "seed-key",
        "842 assigned it before 843 threw, and the pin keeps that"
    );
    assert!(app.data_val.is_empty(), "843 threw before it assigned");
    store.close().await;

    dir.assert_removed();
}

// ------------------------------------------------------- declared-type rows

/// The three `userdata` tags of the declared-type phase. One read answers one
/// row, so the ordinary row and the two NULLs take a tag each.
const X_TAG: &str = "tag-declared";
const X_TAG_KEY_NULL: &str = "tag-null-key";
const X_TAG_VAL_NULL: &str = "tag-null-val";

/// The `get` body of the declared-type phase: one identity whose rows carry the
/// five `int` values, the three BLOBs and the three `userdata` rows, and a
/// second target with no note row, so the miss path is read as well.
fn declared_read_body() -> Value {
    json!({
        "creator": BLOB_CREATOR,
        "user": BLOB_CREATOR,
        "target": BLOB_NOTE_TARGET,
        "target_two": BLOB_ASSET_CREATOR,
        "pick": BLOB_PICK_ONE,
        "tag": X_TAG,
        "classified_info": BLOB_AD,
        "classified_info_two": BLOB_ASSET_AD,
    })
}

/// One `userdata` row written as SQL, so either column can hold a NULL.
fn app_data_sql(tag: &str, key: &str, value: &str) -> String {
    format!(
        "INSERT INTO userdata (UserId, TagId, DataKey, DataVal) VALUES ('{BLOB_CREATOR}', \
         '{tag}', {key}, {value})"
    )
}

/// Every declared-type row of the cross-read phase, seeded into one database
/// file that the pinned plugin and this store both read.
///
/// Each value is one the pin's driver materialises by the column's *declared*
/// type rather than by the class SQLite stores: three `int` columns holding
/// text or a 33-bit integer, three text columns holding BLOBs, and the two
/// nullable `userdata` columns holding SQL NULL. Nothing the pin writes can put
/// any of them there — every value goes in through
/// `AddWithValue(name, value.ToString())` or an `int`, and SQLite's text
/// affinity converts numeric data to text but never a blob — so they are
/// outside input like any other row, from a database written by something else.
///
/// The values are the ones the three tests above assert. What is new here is
/// who answers them: the plugin reads this same file, so the comparison is
/// against the pin's own answers and not against the numbers this file quotes,
/// and a later pin move that changed any of them turns this phase red.
async fn seed_declared_type_rows(path: &Path) {
    // GetPickInfo 358-365: `toppick` and `enabled` are `int` columns holding
    // text and `sortorder` holds 4294967301, which is 5 in 32 bits. The driver
    // reads all three as an `Int32`, so `bool.TryParse` refuses "0" twice and
    // `SortOrder` is 5.
    seed_sql(
        path,
        &format!(
            "INSERT INTO userpicks (pickuuid, creatoruuid, toppick, parceluuid, name, \
             description, snapshotuuid, user, originalname, simname, posglobal, sortorder, \
             enabled) VALUES ('{BLOB_PICK_ONE}', '{BLOB_CREATOR}', 'True', '{BLOB_PARCEL}', \
             'pick-before', '', '', '', '', '', '<0,0,0>', 4294967301, 'true')"
        ),
    )
    .await;
    // GetAvatarPicks 289-324: two rows whose `name` is a BLOB in a `varchar`,
    // "abc" and "é", behind a row whose name is text, so a read that stopped at
    // the first BLOB is told apart from one that decoded it.
    seed_sql(path, &pick_sql(BLOB_PICK_TWO, BLOB_CREATOR, "x'616263'")).await;
    seed_sql(path, &pick_sql(BLOB_PICK_THREE, BLOB_CREATOR, "x'c3a9'")).await;
    // GetAvatarNotes 472-505: a BLOB that is not valid UTF-8, which the pin's
    // own decode replaces with U+FFFD and still answers true over.
    seed_sql(
        path,
        &format!(
            "INSERT INTO usernotes (useruuid, targetuuid, notes) VALUES ('{BLOB_CREATOR}', \
             '{BLOB_NOTE_TARGET}', x'ff')"
        ),
    )
    .await;
    // GetClassifiedInfo 263-276: `creationdate` is an `int` column and both ads
    // hold the text 'abc' in it. The first one's `snapshotuuid` is also a BLOB,
    // which is the column GetUserImageAssets 907-969 reads, so one row covers two
    // of the three reads. That BLOB is also what ends the first row's fill, at
    // 264, two statements before `creationdate` at 266, so the second row is the
    // one whose 266 and 267 are reached at all; it therefore carries the other
    // two `int` cases there as well. `creationdate = 'abc'` is the row that tells
    // a store which stopped casting apart from the pin, because without the cast
    // sqlx refuses the text, the decode error ends the fill and `Name` and `Price`
    // stay at the caller's defaults while the pin's `Int32` is 0 and it reads on.
    // `expirationdate = 4294967301` is the case past 32 bits, which keeps its low
    // 32 on both sides. SQLite's integer affinity stores the second one as an
    // integer and keeps the first as text, which is why the text has to be a
    // value no numeric conversion would accept.
    seed_sql(
        path,
        &format!(
            "INSERT INTO classifieds (classifieduuid, creatoruuid, creationdate, \
             expirationdate, category, name, description, parceluuid, parentestate, \
             snapshotuuid, simname, posglobal, parcelname, classifiedflags, \
             priceforlisting) VALUES ('{BLOB_AD}', '{BLOB_CREATOR}', 'abc', 0, '0', \
             'name3', '', '{BLOB_PARCEL}', 0, x'ff', '', '<0,0,0>', '', 0, 5)"
        ),
    )
    .await;
    seed_sql(
        path,
        &format!(
            "INSERT INTO classifieds (classifieduuid, creatoruuid, creationdate, \
             expirationdate, category, name, description, parceluuid, parentestate, \
             snapshotuuid, simname, posglobal, parcelname, classifiedflags, \
             priceforlisting) VALUES ('{BLOB_ASSET_AD}', '{BLOB_CREATOR}', 'abc', 4294967301, \
             '0', 'name4', '', '{BLOB_PARCEL}', 0, '{BLOB_SNAPSHOT}', '', '<0,0,0>', '', \
             0, 5)"
        ),
    )
    .await;
    // GetAvatarProperties 584-588: `profileWantToMask` is an `int` column
    // holding 'zz', and the eleven fields after it are read all the same.
    seed_sql(
        path,
        &format!(
            "INSERT INTO userprofile (useruuid, profilePartner, profileAllowPublish, \
             profileMaturePublish, profileURL, profileWantToMask, profileWantToText, \
             profileSkillsMask, profileSkillsText, profileLanguages, profileImage, \
             profileAboutText, profileFirstImage, profileFirstText) VALUES \
             ('{BLOB_CREATOR}', '{BLOB_PARCEL}', 0, 0, 'http://example.invalid/p', 'zz', \
             'want-text', 7, 'skills-text', 'en', '{BLOB_SNAPSHOT}', 'about-text', \
             '{BLOB_ASSET_AD}', 'first-text')"
        ),
    )
    .await;
    // GetUserAppData 830-871: an ordinary row and the two NULLs, one tag each.
    seed_sql(path, &app_data_sql(X_TAG, "'seed-key'", "'seed-val'")).await;
    seed_sql(path, &app_data_sql(X_TAG_KEY_NULL, "NULL", "'seed-val'")).await;
    seed_sql(path, &app_data_sql(X_TAG_VAL_NULL, "'seed-key'", "NULL")).await;
}

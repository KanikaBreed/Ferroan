// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The MySQL half of the profiles tests: the two-way cross-read against the
//! pinned `MySQLUserProfilesData`, and the answers that differ from SQLite.
//!
//! `cargo xtask profiles cross mysql` runs this against the shared MySQL
//! server the other cross-reads use, with `FERROAN_PROFILES_ORACLE` and
//! `FERROAN_PROFILES_MYSQL_CROSS=1` set; it skips with a printed reason when
//! that command has not run it. The rows are scoped to the ids the runs own —
//! every one in the `34b00000-` family except the bounds test's `534b0000-` —
//! and the cleanup deletes exactly those rows before and after the phases, so
//! the run neither leaves its rows behind nor touches a row another writer
//! owns; each test compares the six tables' counts around itself, and the
//! shared server is provably left as found.
//!
//! The expectations are the ones
//! `Source/OpenSim.Data.MySQL/MySQLUserProfilesData.cs` produces at Pin10
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a` over `UserProfiles.migrations`
//! version 5, plus the probes recorded in `docs/found/Q34b.md`: the four
//! behaviours the task row names (the lower-cased stored email, the notes miss
//! that clears the note, the picks upsert's five omitted columns and the
//! `pickuuid` that reaches the wire unparsed), the `char(36)` Guid rule the
//! connector applies in its default mode — which the run's connection string
//! must not carry an `Old Guids` key for, the phase refuses otherwise — the
//! typed getters that stop a fill, the app-data miss that cannot insert
//! (TB324) and the `SetUserAppData` twin of TB316 (TB325).
//!
//! The bounds test drives the two list bounds on this backend too. The
//! per-row oversize flag and the single-row byte bound the SQLite tests drive
//! do not exist here: every column the six tables hold is declared, the
//! widest name `varchar(255)` allows, so no row the reads answer approaches
//! `profiles.row-bytes` one row at a time and the byte bound is reachable only
//! as a running total. `docs/LIMITS.md` carries the divergence.
//!
//! Both tests hold [`bounds`], the SQLite tests' mutex: the refuse counters
//! are process-global and this module's bound test asserts exact deltas over
//! its own window.

use serde_json::{Value, json};

use chrono::{Local, NaiveDate, Utc};
use ferroan_db::Pool;

use super::convert::{APP_DATA_CONNECTION_REUSE_FAILURE, APP_DATA_NULL_CAST_FAILURE};
use super::model::{
    UserAppData, UserClassifiedAdd, UserPreferences, UserProfileNotes, UserProfilePick,
    UserProfileProperties,
};
use super::store::{MAX_LIST_BYTES, MAX_LIST_ROWS, ProfilesStore, StoreError};
use super::tests::{
    CLOCK_SLACK, DOCUMENTED_MAX_LIST_BYTES, DOCUMENTED_MAX_LIST_ROWS, IMAGE, OTHER_SNAPSHOT,
    PARCEL, SEVEN_DAYS, SNAPSHOT, THREE_HUNDRED_SIXTY_FIVE_DAYS, app_data_view,
    assert_same_answers, assert_same_dump, assert_same_view, bounds, probe_backend, read_all,
    refuse_count, uuid,
};

/// The zero UUID as every model's uuid field initialises and as a record the
/// per-row catch leaves behind when the `char(36)` read threw.
const ZERO_UUID: &str = "00000000-0000-0000-0000-000000000000";

// ------------------------------------------------------------ owned ids
//
// Every id the runs create lives in one of the two families below, and the
// cleanup deletes by family prefix on the scope column, so a crashed earlier
// run's leftovers go with it and no row another writer owns survives. The
// bounds family is separate because its 4,000-plus rows would otherwise meet
// the cross-read's dumps, which cap at 64 rows a table.

/// The write-parity phase's creator, the user its script writes for, and the
/// id every one of its rows hangs from.
const W_CREATOR: &str = "34b00000-0000-4000-8000-000000000001";
/// The id the second write's bodies name for `creatoruuid`. It is an omitted
/// column on both upserts, so a row that keeps `W_CREATOR` proves the omission
/// and a row that carries this one proves a wrong implementation updated it.
const W_CREATOR_ALT: &str = "34b00000-0000-4000-8000-000000000008";
const W_AD_ONE: &str = "34b00000-0000-4000-8000-000000000002";
const W_AD_TWO: &str = "34b00000-0000-4000-8000-000000000003";
const W_PICK_ONE: &str = "34b00000-0000-4000-8000-000000000004";
const W_PICK_TWO: &str = "34b00000-0000-4000-8000-000000000005";
const W_NOTE_ONE: &str = "34b00000-0000-4000-8000-000000000006";
const W_NOTE_TWO: &str = "34b00000-0000-4000-8000-000000000007";

/// Value-only ids the second write binds into the columns the upserts move.
/// They are never a scope column of an assertion.
const W_VALUE_PARCEL_TWO: &str = "34b00000-0000-4000-8000-0000000000a1";
const W_VALUE_SNAPSHOT_TWO: &str = "34b00000-0000-4000-8000-0000000000a2";

/// The app-data phase's user and its four tags.
const U_USER: &str = "34b00000-0000-4000-8000-000000000010";
const U_TAG_ONE: &str = "tag-one";
const U_TAG_NULL_KEY: &str = "tag-null-key";
const U_TAG_NULL_VAL: &str = "tag-null-val";
const U_TAG_MISSING: &str = "tag-missing";

/// The declared-type phase's creators. `X_CREATOR` carries the rows whose
/// cells stop fills; `X_CREATOR_TWO` carries the control rows whose assets and
/// settings the phase also reads; `X_CREATOR_THREE` carries the one row whose
/// `classifieduuid` the connector refuses, so the records list answers the
/// empty OSD map for it.
const X_CREATOR: &str = "34b00000-0000-4000-8000-000000000020";
const X_CREATOR_TWO: &str = "34b00000-0000-4000-8000-000000000021";
const X_CREATOR_THREE: &str = "34b00000-0000-4000-8000-000000000034";
const X_USER: &str = "34b00000-0000-4000-8000-000000000032";
const X_USER_TWO: &str = "34b00000-0000-4000-8000-000000000033";
const X_NOTE_TARGET: &str = "34b00000-0000-4000-8000-000000000030";
const X_NOTE_MISSING: &str = "34b00000-0000-4000-8000-000000000031";
const X_TAG: &str = "tag-x";

/// The phase's nine classifieds rows, by `classifieduuid`. `X_AD_ASSET_BAD`
/// sorts first in the primary key (`0000` before `34b`), which is what makes
/// it the row `GetUserImageAssets` meets first and its malformed snapshot
/// empties the whole answer (P9).
const X_AD_ASSET_BAD: &str = "00000000-0000-4000-8000-0000000000aa";
const X_AD_PRICE: &str = "34b00000-0000-4000-8000-000000000022";
const X_AD_FLAGS: &str = "34b00000-0000-4000-8000-000000000023";
const X_AD_CATEGORY: &str = "34b00000-0000-4000-8000-000000000024";
const X_AD_CREATOR_BAD: &str = "34b00000-0000-4000-8000-000000000025";
const X_AD_UPPER: &str = "34b00000-0000-4000-8000-000000000026";
const X_AD_COMPACT: &str = "34b00000-0000-4000-8000-000000000027";
const X_AD_INVALID_ID: &str = "zzzzzzzz-zzzz-4zzz-8zzz-zzzzzzzzzzzz";
const X_ASSET_AD: &str = "34b00000-0000-4000-8000-00000000002b";

/// The phase's three picks, by `pickuuid`. `X_PICK_BAD`'s `pickuuid` is text
/// that is not a UUID: the `varchar(36)` column holds it and the listing
/// answers it as itself, the row's fourth named behaviour.
const X_PICK_NULL_GATE: &str = "34b00000-0000-4000-8000-000000000028";
const X_PICK_BAD: &str = "not-a-pick";
const X_PICK_COMPACT_SNAP: &str = "34b00000-0000-4000-8000-000000000029";

/// The `char(36)` cells the phase seeds: an upper-case spelling of
/// `W_CREATOR`, which the connector's Guid reader answers as the lower-case
/// canonical form; the compact 32-hex spelling, which the Guid reader throws
/// on where the `varchar(36)` columns' `UUID.TryParse` accepts it; and text
/// that is neither, which `char(36)` pads to 36 characters and still refuses.
const X_UPPER_CREATOR: &str = "34B00000-0000-4000-8000-000000000001";
const X_COMPACT: &str = "2a4880b6b7a3690a2049bfbe38eafb9f";
const X_BAD_CREATOR: &str = "not-a-uuid";
const X_BAD_SNAPSHOT: &str = "not-a-snap";

/// The email the phase seeds for `X_USER`, which a read answers as it stands.
const X_EMAIL: &str = "Mixed@ExampleInvalid.COM";

/// The lower-casing phase's two users and its ad.
const L_USER: &str = "34b00000-0000-4000-8000-000000000040";
const L_USER_TWO: &str = "34b00000-0000-4000-8000-000000000041";
const L_AD: &str = "34b00000-0000-4000-8000-000000000042";
/// The mixed-case, non-ASCII email the update binds and the stored row must
/// not keep. The À measures the non-ASCII lower-casing through both sides:
/// every culture the pin can run (en-US at production, invariant at the
/// oracle) and Rust's `to_lowercase` agree on it; the two inputs where .NET's
/// `ToLower()` and Rust's disagree are recorded in `docs/found/Q34b.md`.
const L_EMAIL: &str = "Ànother@MiXeD.NET";
const L_STORED: &str = "ànother@mixed.net";
/// The email the read-side user holds, which neither side lower-cases.
const L_USER_TWO_EMAIL: &str = "Keep@Case.COM";

/// The bounds test's two creators.
const B_ROWS_CREATOR: &str = "534b0000-0000-4000-8000-0000000000b1";
const B_BYTES_CREATOR: &str = "534b0000-0000-4000-8000-0000000000b2";

/// The widest name the schema holds: `classifieds.name` is `varchar(255)`, so
/// the byte bound is unreachable one row at a time and reachable only as the
/// running total of 291-byte rows.
const BOUND_NAME_LEN: usize = 255;
/// What one seeded row charges `profiles.row-bytes`: the 36-character
/// canonical `classifieduuid` rendering plus the name, which is what
/// `get_classified_records` charges per row.
const BOUND_ROW_BYTES: usize = 36 + BOUND_NAME_LEN;

/// The six tables, in the dump's order.
const TABLES: [&str; 6] = [
    "classifieds",
    "userdata",
    "usernotes",
    "userpicks",
    "userprofile",
    "usersettings",
];

// ---------------------------------------------------------------- helpers

/// The value a script field carries: the first write's, or the second write's
/// when `second`. The JSON body and the Rust model each read their values
/// through this, so the two sides of a write cannot disagree about which run
/// they describe; if they ever did, the dump comparison below fails on it.
fn alt<T>(second: bool, first: T, then: T) -> T {
    if second { then } else { first }
}

/// One OSD row the pin answers: the list reads' entries are JSON text, so the
/// comparison parses them before it compares.
fn parsed(row: &Value) -> Value {
    let text = row
        .as_str()
        .unwrap_or_else(|| panic!("a list row is a JSON string: {row}"));
    serde_json::from_str(text).unwrap_or_else(|error| panic!("the row {text}: {error}"))
}

/// The text of one dumped cell: a plain JSON string for the `varchar`, `text`
/// and `enum` columns, and the `{"$type", "$text"}` wrapper for the cells the
/// driver materialises as neither string, number nor blob — the `char(36)`
/// columns, which the connector's default Guid mode hands the reader as boxed
/// `System.Guid`s whose canonical form is the text they spell.
fn cell_text(cell: &Value) -> Option<&str> {
    cell.as_str().or_else(|| cell["$text"].as_str())
}

/// The one dumped row whose `column` holds `value`.
fn dump_row<'a>(dump: &'a Value, table: &str, column: &str, value: &str) -> &'a Value {
    dump[table]["rows"]
        .as_array()
        .unwrap_or_else(|| panic!("the {table} rows"))
        .iter()
        .find(|row| cell_text(&row[column]) == Some(value))
        .unwrap_or_else(|| panic!("no {table} row with {column} {value}"))
}

/// The plugin's `app_data` entry and this store's, compared on the three keys
/// the wire form leaves out: `member` belongs to P1.11d and P1.11e.
fn assert_app_data(pin: &Value, rust: &Value, what: &str) {
    assert_eq!(pin["found"], rust["found"], "{what}: found");
    assert_eq!(pin["result"], rust["result"], "{what}: the result message");
    assert_eq!(pin["fields"], rust["fields"], "{what}: the fields");
}

/// The keys the plugin's `store` response carries besides the twelve answers:
/// the `result` text every branch that takes one writes, and the wire form of
/// the model three branches keep after the write.
const PLUGIN_EXTRA_KEYS: [&str; 4] = [
    "result",
    "note_after",
    "note_two_after",
    "preferences_after",
];

/// The twelve answers a write script gives, all of them true on this backend —
/// including the classified delete, whose statement and bind agree here
/// (242 and 253 both spell `?recordId`) where SQLite's do not.
fn assert_all_true(answers: &Value, what: &str) {
    let object = answers
        .as_object()
        .unwrap_or_else(|| panic!("the write answers an object"));
    let counted = object
        .iter()
        .filter(|(key, _)| !PLUGIN_EXTRA_KEYS.contains(&key.as_str()))
        .count();
    assert_eq!(counted, 12, "{what}: the script has twelve writes");
    for (key, answer) in object {
        if PLUGIN_EXTRA_KEYS.contains(&key.as_str()) {
            continue;
        }
        assert_eq!(answer, &json!(true), "{what}: {key}");
    }
}

/// The `SetUserAppData` twin of TB316 (1010 binds `?DataVal` from
/// `props.DataKey`), visible in the dump: the row the script set now holds its
/// own key in both columns, and the two seeded NULL cells are still NULL.
fn assert_tb325(dump: &Value, side: &str) {
    let row = dump_row(dump, "userdata", "TagId", U_TAG_ONE);
    assert_eq!(row["DataKey"], json!("key-one"), "{side}: the key");
    assert_eq!(
        row["DataVal"],
        json!("key-one"),
        "{side}: 1010 must bind the key into the value column — the seeded 'value-one' is lost"
    );
    let null_key = dump_row(dump, "userdata", "TagId", U_TAG_NULL_KEY);
    assert_eq!(
        null_key["DataKey"],
        json!({"$null": true}),
        "{side}: the seeded NULL DataKey"
    );
    assert_eq!(
        null_key["DataVal"],
        json!("value-two"),
        "{side}: the seeded value"
    );
    let null_val = dump_row(dump, "userdata", "TagId", U_TAG_NULL_VAL);
    assert_eq!(
        null_val["DataKey"],
        json!("key-two"),
        "{side}: the seeded key"
    );
    assert_eq!(
        null_val["DataVal"],
        json!({"$null": true}),
        "{side}: the seeded NULL DataVal"
    );
}

/// The picks upsert's five omitted columns (424-433 names nine and `creatoruuid`,
/// `toppick`, `originalname`, `sortorder` and `enabled` are not among them) and
/// the nine it moves, after a second write that changed every one of them.
fn assert_pick_omissions(dump: &Value, side: &str) {
    let row = dump_row(dump, "userpicks", "pickuuid", W_PICK_ONE);
    assert_eq!(
        row["creatoruuid"],
        json!(W_CREATOR),
        "{side}: the second write must keep creatoruuid — the body bound the alternate id"
    );
    assert_eq!(
        row["toppick"],
        json!("true"),
        "{side}: the second write must keep toppick — the body bound false, and the enum column answers its lower-case member"
    );
    assert_eq!(
        row["originalname"],
        json!("orig"),
        "{side}: the second write must keep originalname"
    );
    assert_eq!(
        row["sortorder"],
        json!(3),
        "{side}: the second write must keep sortorder — the body bound 9"
    );
    assert_eq!(
        row["enabled"],
        json!("true"),
        "{side}: the second write must keep enabled — the body bound false"
    );
    assert_eq!(
        row["name"],
        json!("Top pick second"),
        "{side}: the moved columns take the second write's values"
    );
    assert_eq!(
        row["description"],
        json!("description second"),
        "{side}: description moves"
    );
    assert_eq!(
        row["parceluuid"],
        json!(W_VALUE_PARCEL_TWO),
        "{side}: parceluuid moves"
    );
    assert_eq!(row["user"], json!("parcel second"), "{side}: user moves");
    assert_eq!(row["simname"], json!("sim second"), "{side}: simname moves");
    assert_eq!(
        row["snapshotuuid"],
        json!(W_VALUE_SNAPSHOT_TWO),
        "{side}: snapshotuuid moves"
    );
    assert_eq!(
        row["posglobal"],
        json!("<7,8,9>"),
        "{side}: posglobal moves"
    );
    assert_eq!(
        row["gatekeeper"],
        json!("gate second"),
        "{side}: gatekeeper moves"
    );
}

/// The classifieds upsert's four omitted columns (163-173 names ten and
/// `creatoruuid`, `creationdate`, `parceluuid` and `simname` are not among
/// them) and the ten it moves, after a second write that changed every one of
/// them. `first_creation` is the first write's stored `creationdate`, which
/// the omitted column must still hold.
fn assert_classified_omissions(dump: &Value, side: &str, first_creation: i64) {
    let row = dump_row(dump, "classifieds", "classifieduuid", W_AD_ONE);
    // The three uuid cells are `char(36)`, so the dump records them as the
    // boxed Guid the connector materialised, with the canonical text as its
    // `$text` — the compare goes through `cell_text` for exactly that.
    assert_eq!(
        cell_text(&row["creatoruuid"]),
        Some(W_CREATOR),
        "{side}: the second write must keep creatoruuid — the body bound the alternate id"
    );
    assert_eq!(
        row["creationdate"],
        json!(first_creation),
        "{side}: the second write must keep creationdate"
    );
    assert_eq!(
        cell_text(&row["parceluuid"]),
        Some(PARCEL),
        "{side}: the second write must keep parceluuid — the body bound the alternate value"
    );
    assert_eq!(
        row["simname"],
        json!("simname"),
        "{side}: the second write must keep simname"
    );
    // `category` is a `varchar(20)`, so the dump records its text.
    assert_eq!(
        row["category"],
        json!("4"),
        "{side}: the moved columns take the second write's values"
    );
    assert_eq!(row["name"], json!("My ad second"), "{side}: name moves");
    assert_eq!(
        row["description"],
        json!("buy me again"),
        "{side}: description moves"
    );
    assert_eq!(row["parentestate"], json!(10), "{side}: parentestate moves");
    assert_eq!(
        row["posglobal"],
        json!("<7,8,9>"),
        "{side}: posglobal moves"
    );
    assert_eq!(
        row["parcelname"],
        json!("parcelname second"),
        "{side}: parcelname moves"
    );
    assert_eq!(
        row["classifiedflags"],
        json!(2),
        "{side}: classifiedflags moves (and both runs bind 2)"
    );
    assert_eq!(
        row["priceforlisting"],
        json!(251),
        "{side}: priceforlisting moves"
    );
    assert_eq!(
        cell_text(&row["snapshotuuid"]),
        Some(W_VALUE_SNAPSHOT_TWO),
        "{side}: snapshotuuid moves"
    );
}

/// The clock columns of a row one write stored, against the clock: `created`
/// is this machine's local epoch (181-201 reads `DateTime.Now`, not UTC) and
/// `expires - created` is the span 188-199 chose. The SQLite suite's
/// `assert_clocks` is specialised to its two ad ids; this one takes the id and
/// the span, which is all this backend's dumps need.
fn assert_clock_row(dump: &Value, id: &str, span: i64, what: &str) {
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .unwrap();
    let local = (Local::now().naive_local() - epoch).num_seconds();
    let utc = (Utc::now().naive_utc() - epoch).num_seconds();
    let row = dump_row(dump, "classifieds", "classifieduuid", id);
    let created = row["creationdate"].as_i64().unwrap();
    let expires = row["expirationdate"].as_i64().unwrap();
    assert!(
        (created - local).abs() < CLOCK_SLACK,
        "{what}: {id} creationdate {created} is not the local clock ({local})"
    );
    assert_eq!(expires - created, span, "{what}: {id} expiry");
    if (local - utc).abs() > CLOCK_SLACK {
        assert!(
            (created - utc).abs() > CLOCK_SLACK,
            "{what}: {id} creationdate {created} matches UTC, not the local clock"
        );
    }
}

/// The clock columns of a row a **second** write left: `creationdate` is the
/// omitted column and must still hold the first write's number exactly, while
/// `expirationdate` moved with this write's clock, so its span from the old
/// creation is the second write's expiry minus the first write's clock — the
/// two writes ran moments apart, inside the slack.
fn assert_omitted_clock(dump: &Value, id: &str, first_creation: i64, span: i64, what: &str) {
    let epoch = NaiveDate::from_ymd_opt(1970, 1, 1)
        .and_then(|date| date.and_hms_opt(0, 0, 0))
        .unwrap();
    let local = (Local::now().naive_local() - epoch).num_seconds();
    let row = dump_row(dump, "classifieds", "classifieduuid", id);
    let created = row["creationdate"].as_i64().unwrap();
    let expires = row["expirationdate"].as_i64().unwrap();
    assert_eq!(
        created, first_creation,
        "{what}: the second write must keep creationdate"
    );
    assert!(
        (expires - (local + span)).abs() < CLOCK_SLACK,
        "{what}: {id} expirationdate {expires} is not this write's clock plus {span}"
    );
}

/// The preferences row the lower-casing write must have stored: the email in
/// its lower-case member (929), the two enums as their lower-case members.
fn assert_email_stored(dump: &Value, user: &str, what: &str) {
    let row = dump_row(dump, "usersettings", "useruuid", user);
    assert_eq!(
        row["email"],
        json!(L_STORED),
        "{what}: 929 must store the lower-cased email, not the bound {L_EMAIL}"
    );
    assert_eq!(row["imviaemail"], json!("true"), "{what}: the enum member");
    assert_eq!(row["visible"], json!("false"), "{what}: the enum member");
}

// -------------------------------------------------------------- plumbing

/// A second connection, for the rows the store cannot write: the NULL cells,
/// the `char(36)` spellings the connector refuses and the bounds seeds.
async fn raw_pool() -> sqlx::mysql::MySqlPool {
    let url =
        std::env::var("FERROAN_MYSQL_URL").unwrap_or_else(|_| panic!("FERROAN_MYSQL_URL is unset"));
    let pool = ferroan_db::Pool::connect_sqlx_url(&url)
        .await
        .unwrap_or_else(|error| panic!("MySQL connect: {error}"));
    pool.require_stores(&["UserProfiles"])
        .await
        .unwrap_or_else(|error| panic!("MySQL UserProfiles schema: {error}"));
    pool.mysql().cloned().expect("a mysql pool")
}

/// The store under test. The run's `FERROAN_MYSQL_URL` is a sqlx URL, which
/// `Pool::open`'s ADO-style key parser does not take — the same URL-shaped
/// open the inventory and regions MySQL tests use: connect, then require the
/// store's schema versions.
async fn open_store() -> ProfilesStore {
    let url =
        std::env::var("FERROAN_MYSQL_URL").unwrap_or_else(|_| panic!("FERROAN_MYSQL_URL is unset"));
    let pool = Pool::connect_sqlx_url(&url)
        .await
        .unwrap_or_else(|error| panic!("open the MySQL profiles pool: {error}"));
    pool.require_stores(&["UserProfiles"])
        .await
        .unwrap_or_else(|error| panic!("MySQL UserProfiles schema: {error}"));
    ProfilesStore::new(pool).unwrap_or_else(|error| panic!("profiles store: {error}"))
}

/// Delete the rows both tests own, in the scope column and — for the two
/// tables whose id column also carries an owned id — in the id column, which
/// is what catches the rows whose *other* uuid column is foreign text (the
/// compact `creatoruuid`, the `zzzz` `classifieduuid`). It runs before and
/// after the phases: a crashed earlier run's leftovers of these families go
/// with it, the run's own rows go with it, and a row another writer owns
/// survives — the shared server the other cross-reads use keeps its data.
async fn cleanup(raw: &sqlx::mysql::MySqlPool) {
    for (table, columns) in [
        ("classifieds", &["creatoruuid", "classifieduuid"][..]),
        ("userdata", &["UserId"][..]),
        ("usernotes", &["useruuid"][..]),
        ("userpicks", &["creatoruuid", "pickuuid"][..]),
        ("userprofile", &["useruuid"][..]),
        ("usersettings", &["useruuid"][..]),
    ] {
        for column in columns {
            let sql = format!(
                "DELETE FROM {table} WHERE {column} LIKE '34b00000-%' OR {column} LIKE '534b0000-%'"
            );
            sqlx::query(&sql)
                .execute(raw)
                .await
                .unwrap_or_else(|error| panic!("cleanup {table}.{column}: {error}"));
        }
    }
}

/// The row counts of all six tables: the tests compare them around themselves,
/// so the shared server is provably left as found. No other lane writes these
/// tables — P1.11b is the first store over them — so the totals move only for
/// this module's own rows, which the mutex keeps inside one test at a time.
async fn counts(raw: &sqlx::mysql::MySqlPool) -> [i64; TABLES.len()] {
    let mut totals = [0; TABLES.len()];
    for (index, table) in TABLES.iter().enumerate() {
        totals[index] = sqlx::query_scalar::<_, i64>(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(raw)
            .await
            .unwrap_or_else(|error| panic!("count {table}: {error}"));
    }
    totals
}

/// One raw seed statement. Every value in every seed below is a constant this
/// module owns; nothing external reaches the statement text.
async fn seed(raw: &sqlx::mysql::MySqlPool, sql: &str) {
    sqlx::query(sql)
        .execute(raw)
        .await
        .unwrap_or_else(|error| panic!("seed: {error}\n{sql}"));
}

/// One raw `classifieds` row with a fixed clock: the declared-type rows are
/// about fill order, not about the clock the write path computes.
fn classified_row(
    id: &str,
    creator: &str,
    category: &str,
    name: &str,
    snapshot: &str,
    flags: i64,
    price: i64,
) -> String {
    format!(
        "INSERT INTO classifieds (classifieduuid, creatoruuid, creationdate, \
         expirationdate, category, name, description, parceluuid, parentestate, \
         snapshotuuid, simname, posglobal, parcelname, classifiedflags, \
         priceforlisting) \
         VALUES ('{id}', '{creator}', 1700000000, 1700604800, '{category}', '{name}', \
         'seeded', '{PARCEL}', 0, '{snapshot}', 'seedsim', '<0,0,0>', 'Unknown', \
         {flags}, {price})"
    )
}

/// One raw `userpicks` row. `gatekeeper` NULL is the one cell the plugin's own
/// writes never leave (the model's initialiser is the empty string), so it is
/// a row an outside writer seeded.
fn pick_row(
    pick: &str,
    creator: &str,
    name: &str,
    snapshot: &str,
    gatekeeper: Option<&str>,
) -> String {
    let gate = match gatekeeper {
        Some(text) => format!("'{text}'"),
        None => "NULL".to_string(),
    };
    format!(
        "INSERT INTO userpicks (pickuuid, creatoruuid, toppick, parceluuid, name, \
         description, snapshotuuid, user, originalname, simname, posglobal, sortorder, \
         enabled, gatekeeper) \
         VALUES ('{pick}', '{creator}', 'true', '{PARCEL}', '{name}', 'seeded', \
         '{snapshot}', 'parcel', 'orig', 'sim', '<0,0,0>', 3, 'true', {gate})"
    )
}

/// One raw `userprofile` row: the control profile the assets phase reads.
fn profile_row(user: &str, image: &str, first: &str) -> String {
    format!(
        "INSERT INTO userprofile (useruuid, profilePartner, profileAllowPublish, \
         profileMaturePublish, profileURL, profileWantToMask, profileWantToText, \
         profileSkillsMask, profileSkillsText, profileLanguages, profileImage, \
         profileAboutText, profileFirstImage, profileFirstText) \
         VALUES ('{user}', '{ZERO_UUID}', '0', '0', '', 0, '', 0, '', '', '{image}', \
         '', '{first}', '')"
    )
}

fn settings_row(user: &str, im: &str, visible: &str, email: &str) -> String {
    format!(
        "INSERT INTO usersettings (useruuid, imviaemail, visible, email) \
         VALUES ('{user}', '{im}', '{visible}', '{email}')"
    )
}

fn notes_row(user: &str, target: &str, notes: &str) -> String {
    format!(
        "INSERT INTO usernotes (useruuid, targetuuid, notes) \
         VALUES ('{user}', '{target}', '{notes}')"
    )
}

/// One raw `userdata` row; the two NULL cells are the only NULLs the six
/// tables' schemas allow.
fn userdata_row(user: &str, tag: &str, key: Option<&str>, val: Option<&str>) -> String {
    let cell = |text: Option<&str>| match text {
        Some(value) => format!("'{value}'"),
        None => "NULL".to_string(),
    };
    format!(
        "INSERT INTO userdata (UserId, TagId, DataKey, DataVal) \
         VALUES ('{user}', '{tag}', {}, {})",
        cell(key),
        cell(val)
    )
}

/// Seed `count` bounds rows for one creator from `start`, in batches of a
/// thousand rows — 15,000 placeholders a statement, well under the 65,535 the
/// prepared-statement protocol allows and far under `max_allowed_packet`. The
/// ids are the bounds family's own, so the cleanup takes them all.
async fn seed_bound_rows(
    raw: &sqlx::mysql::MySqlPool,
    creator: &str,
    start: usize,
    count: usize,
    name: &str,
) {
    assert_eq!(
        format!("534b0000-0000-4000-8000-{start:012x}").len(),
        36,
        "the bounds rows carry 36-character ids, which is what the byte charge assumes"
    );
    const BATCH: usize = 1000;
    let mut done = 0;
    while done < count {
        let batch = (count - done).min(BATCH);
        let mut sql = String::from(
            "INSERT INTO classifieds (classifieduuid, creatoruuid, creationdate, \
             expirationdate, category, name, description, parceluuid, parentestate, \
             snapshotuuid, simname, posglobal, parcelname, classifiedflags, \
             priceforlisting) VALUES ",
        );
        for index in 0..batch {
            if index > 0 {
                sql.push(',');
            }
            sql.push_str("(?, ?, 0, 0, '0', ?, '', ?, 0, ?, '', '<0,0,0>', '', 0, 0)");
        }
        let mut query = sqlx::query(&sql);
        for index in 0..batch {
            query = query
                .bind(format!(
                    "534b0000-0000-4000-8000-{:012x}",
                    start + done + index
                ))
                .bind(creator)
                .bind(name)
                .bind(PARCEL)
                .bind(SNAPSHOT);
        }
        query
            .execute(raw)
            .await
            .unwrap_or_else(|error| panic!("seed the bound rows: {error}"));
        done += batch;
    }
}

// ------------------------------------------------------------- write script

/// The `store` body both sides run, the SQLite suite's `Script::body` over the
/// owned ids — with one difference the second write exists to show: the second
/// run changes every field of the two rows that survive it, so the upserts'
/// omitted columns (`creatoruuid`, `creationdate`, `parceluuid`, `simname` on
/// the classified; `creatoruuid`, `toppick`, `originalname`, `sortorder`,
/// `enabled` on the pick) keep the first run's values while the named columns
/// move. `W_CREATOR_ALT` and the two `W_VALUE_*` ids are what a wrong
/// implementation would leave in those columns.
fn script_body(second: bool) -> Value {
    json!({
        "classified": {
            "ClassifiedId": W_AD_ONE,
            "CreatorId": alt(second, W_CREATOR, W_CREATOR_ALT),
            "Category": alt(second, 3, 4),
            "Name": alt(second, "My ad", "My ad second"),
            "Description": alt(second, "buy me", "buy me again"),
            "ParcelId": alt(second, PARCEL, W_VALUE_PARCEL_TWO),
            "ParentEstate": alt(second, 9, 10),
            "SnapshotId": alt(second, SNAPSHOT, W_VALUE_SNAPSHOT_TWO),
            "SimName": alt(second, "simname", "simname second"),
            "GlobalPos": alt(second, "<4,5,6>", "<7,8,9>"),
            "ParcelName": alt(second, "parcelname", "parcelname second"),
            "Flags": 2,
            "Price": alt(second, 250, 251),
        },
        // Flags 0, so the expiry would be 365 days out if the row survived —
        // the script deletes it, and on this backend the delete works. The
        // empty description and parcel name are the two defaults (176-179).
        "classified_two": {
            "ClassifiedId": W_AD_TWO,
            "CreatorId": W_CREATOR,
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
        },
        // `TopPick` and `Enabled` are both true on the first write and false on
        // the second, and both are omitted columns: the row must keep 'true'
        // through the second write on either side.
        "pick": {
            "PickId": W_PICK_ONE,
            "CreatorId": alt(second, W_CREATOR, W_CREATOR_ALT),
            "TopPick": alt(second, true, false),
            "Enabled": alt(second, true, false),
            "Name": alt(second, "Top pick", "Top pick second"),
            "OriginalName": alt(second, "orig", "orig second"),
            "Desc": alt(second, "description", "description second"),
            "ParcelId": alt(second, PARCEL, W_VALUE_PARCEL_TWO),
            "SnapshotId": alt(second, SNAPSHOT, W_VALUE_SNAPSHOT_TWO),
            "ParcelName": alt(second, "parcel", "parcel second"),
            "SimName": alt(second, "sim", "sim second"),
            "GlobalPos": alt(second, "<1,2,3>", "<7,8,9>"),
            "Gatekeeper": alt(second, "gate", "gate second"),
            "SortOrder": alt(second, 3, 9),
        },
        // The pick the script deletes, so `delete_picks_record` — the delete
        // that works on both plugins — is exercised without losing the one
        // `pick_info` reads.
        "pick_two": {
            "PickId": W_PICK_TWO,
            "CreatorId": W_CREATOR,
            "Name": "second",
            "SortOrder": 1,
        },
        "note": {
            "UserId": W_CREATOR,
            "TargetId": W_NOTE_ONE,
            "Notes": alt(second, "remembered", "remembered second"),
        },
        // The note that takes the delete path (542): null, so no row.
        "note_two": {
            "UserId": W_CREATOR,
            "TargetId": W_NOTE_TWO,
            "Notes": Value::Null,
        },
        // Both UPDATEs match no row: the script never creates the profile row,
        // and the read's miss does, later in the directions.
        "properties": {
            "UserId": W_CREATOR,
            "WebUrl": "http://example.invalid",
            "ImageId": IMAGE,
            "AboutText": "about",
            "FirstLifeImageId": SNAPSHOT,
            "FirstLifeText": "first life",
        },
        "interests": {
            "UserId": W_CREATOR,
            "WantToMask": 7,
            "WantToText": "want",
            "SkillsMask": 3,
            "SkillsText": "skills",
            "Language": "en",
        },
        "preferences": {
            "UserId": W_CREATOR,
            "IMViaEmail": true,
            "Visible": false,
            "EMail": "SomeOne@Example.COM",
        },
        // `userdata` holds no row yet, so `SetUserAppData` is an UPDATE that
        // matches nothing.
        "set_app_data": {
            "UserId": W_CREATOR,
            "TagId": U_TAG_ONE,
            "DataKey": "key-one",
            "DataVal": "value-one",
        },
        "delete_classified": W_AD_TWO,
        "delete_pick": W_PICK_TWO,
    })
}

/// The same script through the Rust store, in the order `Store.Write` runs its
/// own statements. Every answer is true on this backend: the two UPDATEs over
/// rows that do not exist answer true over zero rows (the pin's
/// `ExecuteNonQuery` does not look), the null note answers true over the
/// delete path, and both deletes work — 242 and 253 agree on `?recordId`, so
/// SQLite's TB312 is this plugin's alone.
async fn script_apply(store: &ProfilesStore, second: bool) -> Value {
    let classified_updated = store
        .update_classified_record(&mut ad_one_model(second))
        .await
        .unwrap();
    let classified_two_updated = store
        .update_classified_record(&mut ad_two_model())
        .await
        .unwrap();
    let pick_updated = store
        .update_picks_record(&pick_one_model(second))
        .await
        .unwrap();
    let pick_two_updated = store.update_picks_record(&pick_two_model()).await.unwrap();
    let note_updated = store
        .update_avatar_notes(&note_model(second))
        .await
        .unwrap();
    let note_two_updated = store.update_avatar_notes(&note_model_two()).await.unwrap();
    let properties_updated = store
        .update_avatar_properties(&properties_model())
        .await
        .unwrap();
    let interests_updated = store
        .update_avatar_interests(&interests_model())
        .await
        .unwrap();
    let preferences_updated = store
        .update_user_preferences(&preferences_model())
        .await
        .unwrap();
    let app_data_set = store.set_user_app_data(&app_data_model()).await.unwrap();
    let classified_deleted = store
        .delete_classified_record(uuid(W_AD_TWO))
        .await
        .unwrap();
    let pick_deleted = store.delete_picks_record(uuid(W_PICK_TWO)).await.unwrap();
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

fn ad_one_model(second: bool) -> UserClassifiedAdd {
    UserClassifiedAdd {
        classified_id: uuid(W_AD_ONE),
        creator_id: uuid(alt(second, W_CREATOR, W_CREATOR_ALT)),
        category: alt(second, 3, 4),
        name: alt(second, "My ad", "My ad second").to_string(),
        description: alt(second, "buy me", "buy me again").to_string(),
        parcel_id: uuid(alt(second, PARCEL, W_VALUE_PARCEL_TWO)),
        parent_estate: alt(second, 9, 10),
        snapshot_id: uuid(alt(second, SNAPSHOT, W_VALUE_SNAPSHOT_TWO)),
        sim_name: alt(second, "simname", "simname second").to_string(),
        global_pos: alt(second, "<4,5,6>", "<7,8,9>").to_string(),
        parcel_name: alt(second, "parcelname", "parcelname second").to_string(),
        flags: 2,
        price: alt(second, 250, 251),
        ..UserClassifiedAdd::new()
    }
}

fn ad_two_model() -> UserClassifiedAdd {
    UserClassifiedAdd {
        classified_id: uuid(W_AD_TWO),
        creator_id: uuid(W_CREATOR),
        category: 1,
        // Both text fields are empty, so the two defaults apply (176-179).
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

fn pick_one_model(second: bool) -> UserProfilePick {
    UserProfilePick {
        pick_id: uuid(W_PICK_ONE),
        creator_id: uuid(alt(second, W_CREATOR, W_CREATOR_ALT)),
        top_pick: alt(second, true, false),
        enabled: alt(second, true, false),
        name: alt(second, "Top pick", "Top pick second").to_string(),
        original_name: alt(second, "orig", "orig second").to_string(),
        desc: alt(second, "description", "description second").to_string(),
        parcel_id: uuid(alt(second, PARCEL, W_VALUE_PARCEL_TWO)),
        snapshot_id: uuid(alt(second, SNAPSHOT, W_VALUE_SNAPSHOT_TWO)),
        // 450 binds the parcel name into the `user` column.
        parcel_name: alt(second, "parcel", "parcel second").to_string(),
        sim_name: alt(second, "sim", "sim second").to_string(),
        global_pos: alt(second, "<1,2,3>", "<7,8,9>").to_string(),
        gatekeeper: alt(second, "gate", "gate second").to_string(),
        sort_order: alt(second, 3, 9),
    }
}

fn pick_two_model() -> UserProfilePick {
    UserProfilePick {
        pick_id: uuid(W_PICK_TWO),
        creator_id: uuid(W_CREATOR),
        name: "second".to_string(),
        sort_order: 1,
        ..UserProfilePick::new()
    }
}

fn note_model(second: bool) -> UserProfileNotes {
    UserProfileNotes {
        user_id: uuid(W_CREATOR),
        target_id: uuid(W_NOTE_ONE),
        notes: Some(alt(second, "remembered", "remembered second").to_string()),
    }
}

fn note_model_two() -> UserProfileNotes {
    UserProfileNotes {
        user_id: uuid(W_CREATOR),
        target_id: uuid(W_NOTE_TWO),
        notes: None,
    }
}

fn properties_model() -> UserProfileProperties {
    UserProfileProperties {
        user_id: uuid(W_CREATOR),
        web_url: "http://example.invalid".to_string(),
        image_id: uuid(IMAGE),
        about_text: "about".to_string(),
        first_life_image_id: uuid(SNAPSHOT),
        first_life_text: "first life".to_string(),
        ..UserProfileProperties::new()
    }
}

fn interests_model() -> UserProfileProperties {
    UserProfileProperties {
        user_id: uuid(W_CREATOR),
        want_to_mask: 7,
        want_to_text: "want".to_string(),
        skills_mask: 3,
        skills_text: "skills".to_string(),
        language: "en".to_string(),
        ..UserProfileProperties::new()
    }
}

fn preferences_model() -> UserPreferences {
    UserPreferences {
        user_id: uuid(W_CREATOR),
        im_via_email: true,
        visible: false,
        email: "SomeOne@Example.COM".to_string(),
    }
}

fn app_data_model() -> UserAppData {
    UserAppData {
        user_id: W_CREATOR.to_string(),
        tag_id: U_TAG_ONE.to_string(),
        data_key: "key-one".to_string(),
        data_val: "value-one".to_string(),
    }
}

/// The `get` body both directions read with: the script's own ids, so every
/// read meets the rows the write left — including the note the script wrote
/// and the one it deleted, and the two classifieds, one of which the deletes
/// took.
fn read_body() -> Value {
    json!({
        "creator": W_CREATOR,
        "user": W_CREATOR,
        "target": W_NOTE_ONE,
        "target_two": W_NOTE_TWO,
        "pick": W_PICK_ONE,
        "tag": U_TAG_ONE,
        "classified_info": W_AD_ONE,
        "classified_info_two": W_AD_TWO,
    })
}

/// The ids the scoped dump reads: every creator and user the phases hang rows
/// from. The bounds family is not in it, so the dumps never meet those 4,000
/// rows.
fn owned_body() -> Value {
    json!({
        "owned": [
            W_CREATOR,
            U_USER,
            X_CREATOR,
            X_CREATOR_TWO,
            X_USER,
            X_USER_TWO,
            L_USER,
            L_USER_TWO,
        ],
    })
}

/// The scoped dump for the declared-type phase's settings assert. The full
/// owned list would put `X_CREATOR`'s classifieds rows in scope, and the dump
/// selects every column — including the malformed `char(36)` snapshot this
/// phase is about — through the connector's Guid reader, which throws on that
/// cell exactly as the plugin's reads do (`Could not parse CHAR(36) value as
/// Guid`). Scoping to the one user whose `usersettings` row the assert names
/// leaves the malformed rows out of the dump's scope.
fn x_dump_body() -> Value {
    json!({ "owned": [X_USER_TWO] })
}

/// One declared-type `get` body: the full key set `read_all` needs, with the
/// creator, user, pick and the two classifieds the phase varies.
fn x_body(creator: &str, user: &str, pick: &str, info: &str, info_two: &str) -> Value {
    json!({
        "creator": creator,
        "user": user,
        "target": X_NOTE_TARGET,
        "target_two": X_NOTE_MISSING,
        "pick": pick,
        "tag": X_TAG,
        "classified_info": info,
        "classified_info_two": info_two,
    })
}

// ------------------------------------------------------------ oracle calls

fn pin_store(oracle: &str, ado: &str, body: &Value) -> Value {
    probe_backend(oracle, ado, "mysql", "store", body)
}

fn pin_get(oracle: &str, ado: &str, body: &Value) -> Value {
    probe_backend(oracle, ado, "mysql", "get", body)
}

fn pin_dump(oracle: &str, ado: &str, body: &Value) -> Value {
    probe_backend(oracle, ado, "mysql", "dump", body)
}

/// The app-data model for the U phase's user, the script's for its own.
fn app_data_model_for(user: &str) -> UserAppData {
    UserAppData {
        user_id: user.to_string(),
        tag_id: U_TAG_ONE.to_string(),
        data_key: "key-one".to_string(),
        data_val: "value-one".to_string(),
    }
}

/// Seed the declared-type rows. The nine classifieds, three picks, one
/// profile, one settings row and one note, each with the cell the phase is
/// about and schema-shaped values everywhere else.
async fn seed_declared_type_rows(raw: &sqlx::mysql::MySqlPool) {
    // The first row in the primary key, so the assets read meets it first and
    // its malformed `char(36)` snapshot empties the whole answer (P9).
    seed(
        raw,
        &classified_row(
            X_AD_ASSET_BAD,
            X_CREATOR,
            "3",
            "bad asset",
            X_BAD_SNAPSHOT,
            0,
            100,
        ),
    )
    .await;
    seed(
        raw,
        &classified_row(
            X_AD_PRICE,
            X_CREATOR,
            "3",
            "price overflow",
            SNAPSHOT,
            0,
            40000,
        ),
    )
    .await;
    seed(
        raw,
        &classified_row(
            X_AD_FLAGS,
            X_CREATOR,
            "3",
            "flags negative",
            SNAPSHOT,
            -1,
            100,
        ),
    )
    .await;
    seed(
        raw,
        &classified_row(
            X_AD_CATEGORY,
            X_CREATOR,
            "abc",
            "category text",
            SNAPSHOT,
            0,
            100,
        ),
    )
    .await;
    seed(
        raw,
        &classified_row(
            X_AD_CREATOR_BAD,
            X_BAD_CREATOR,
            "3",
            "creator invalid",
            SNAPSHOT,
            0,
            100,
        ),
    )
    .await;
    seed(
        raw,
        &classified_row(
            X_AD_UPPER,
            X_UPPER_CREATOR,
            "3",
            "creator upper",
            SNAPSHOT,
            0,
            100,
        ),
    )
    .await;
    seed(
        raw,
        &classified_row(
            X_AD_COMPACT,
            X_COMPACT,
            "3",
            "creator compact",
            SNAPSHOT,
            0,
            100,
        ),
    )
    .await;
    seed(
        raw,
        &classified_row(
            X_AD_INVALID_ID,
            X_CREATOR_THREE,
            "3",
            "invalid id",
            SNAPSHOT,
            0,
            100,
        ),
    )
    .await;
    seed(
        raw,
        &classified_row(X_ASSET_AD, X_CREATOR_TWO, "3", "asset ad", SNAPSHOT, 0, 100),
    )
    .await;
    // The three picks: the NULL gatekeeper the plugin's own writes never leave,
    // the `pickuuid` that is not a UUID, and the `varchar(36)` snapshot in the
    // compact spelling.
    seed(
        raw,
        &pick_row(X_PICK_NULL_GATE, X_CREATOR, "null gate", SNAPSHOT, None),
    )
    .await;
    seed(
        raw,
        &pick_row(X_PICK_BAD, X_CREATOR, "unparsed", SNAPSHOT, Some("gate")),
    )
    .await;
    seed(
        raw,
        &pick_row(
            X_PICK_COMPACT_SNAP,
            X_CREATOR_TWO,
            "compact snap",
            X_COMPACT,
            Some("gate"),
        ),
    )
    .await;
    seed(raw, &profile_row(X_CREATOR_TWO, IMAGE, OTHER_SNAPSHOT)).await;
    seed(raw, &settings_row(X_USER, "true", "false", X_EMAIL)).await;
    seed(raw, &notes_row(X_USER, X_NOTE_TARGET, "kept")).await;
}

// ------------------------------------------------------------ cross-read

/// The two-way cross-read, in phases. Each phase owns its state: the cleanup
/// before it deletes the families the earlier phases left, and the phases run
/// in an order where a read's miss path (the profile and settings inserts) is
/// part of what the next phase meets.
#[tokio::test]
async fn profiles_mysql_cross_read() {
    let Ok(oracle) = std::env::var("FERROAN_PROFILES_ORACLE") else {
        eprintln!("FERROAN_PROFILES_ORACLE is unset; the MySQL profiles cross-read was not run");
        return;
    };
    if oracle.is_empty()
        || std::env::var("FERROAN_PROFILES_MYSQL_CROSS")
            .ok()
            .as_deref()
            != Some("1")
    {
        eprintln!(
            "FERROAN_PROFILES_MYSQL_CROSS is unset; the MySQL profiles cross-read was not run"
        );
        return;
    }
    let Ok(ado) = std::env::var("FERROAN_PROFILES_ADO_MYSQL") else {
        eprintln!("FERROAN_PROFILES_ADO_MYSQL is unset; the MySQL profiles cross-read was not run");
        return;
    };
    if std::env::var("FERROAN_MYSQL_URL").is_err() {
        eprintln!("FERROAN_MYSQL_URL is unset; the MySQL profiles cross-read was not run");
        return;
    }

    // The whole run measures the connector's default Guid mode: `char(36)`
    // cells arrive as boxed `Guid`s, dashed hex in either case reads and any
    // other text throws in the reader (the P8 findings, Q28b's rule). An
    // `Old Guids` key would switch every `char(36)` leg of the cross-read to
    // the text mode this store does not answer, so the run refuses the
    // connection string rather than record answers for a mode it does not
    // measure. The shipped `cargo xtask profiles cross mysql` string carries
    // no such key.
    let ado_lower = ado.to_lowercase();
    assert!(
        !ado_lower.contains("old guid") && !ado_lower.contains("oldguids"),
        "the cross-read needs the connector's default Guid mode; FERROAN_PROFILES_ADO_MYSQL carries an Old Guids key"
    );

    // The bounds test's counters are this module's own window, and its 4,000
    // rows must not land between this test's before-and-after counts. The
    // initial cleanup runs before the baseline is taken: a crashed earlier
    // run of this module leaves rows of these families behind, and they are
    // repaired here rather than counted as the server's state — no other
    // writer touches the six tables (P1.11b is the first store over them), and
    // the final comparison still proves this run left nothing.
    let _serial = bounds().await;
    let raw = raw_pool().await;
    cleanup(&raw).await;
    let before = counts(&raw).await;
    let store = open_store().await;

    // ------------------------------------------------- phase W: the script
    //
    // Each side runs the whole chain over its own rows: the plugin writes, the
    // dump records, the second write runs over the first write's rows and the
    // dump records again; then the cleanup takes everything and the Rust store
    // writes the same ids through the same two writes. The chains stay separate
    // on purpose: a second write that lands on the **other** side's already
    // moved rows cannot show its own side's omissions, because a column the
    // mutated write should have kept already holds the moved value — the
    // census's m3 was masked exactly that way. The clock columns are the two
    // the comparison strips; the asserts check them against the clock instead,
    // each against its own chain's first write.
    let plugin_run1 = pin_store(&oracle, &ado, &script_body(false));
    assert_all_true(&plugin_run1, "the plugin's first write");
    let dump1 = pin_dump(&oracle, &ado, &owned_body());
    // The script's shape after the deletes: one classified, one pick, one note
    // survive, and the three tables the UPDATE-only writes touch hold nothing —
    // both deletes took their rows, because 242 and 253 agree on `?recordId`.
    assert_eq!(
        dump1["classifieds"]["rows"].as_array().unwrap().len(),
        1,
        "the first write: W_AD_TWO's delete took its row"
    );
    assert_eq!(
        dump1["userpicks"]["rows"].as_array().unwrap().len(),
        1,
        "the first write: W_PICK_TWO's delete took its row"
    );
    assert_eq!(
        dump1["usernotes"]["rows"].as_array().unwrap().len(),
        1,
        "the first write: the null note took the delete path and left no row"
    );
    assert_eq!(
        dump1["userdata"]["rows"].as_array().unwrap().len(),
        0,
        "the first write: SetUserAppData is an UPDATE over an empty table"
    );
    assert_eq!(
        dump1["userprofile"]["rows"].as_array().unwrap().len(),
        0,
        "the first write: the two profile UPDATEs match no row"
    );
    assert_eq!(
        dump1["usersettings"]["rows"].as_array().unwrap().len(),
        0,
        "the first write: the preferences UPDATE matches no row"
    );
    // Flags 2 expires in seven days (188-199), and the clock is the local one.
    assert_clock_row(&dump1, W_AD_ONE, SEVEN_DAYS, "the plugin's first write");
    let plugin_creation =
        dump_row(&dump1, "classifieds", "classifieduuid", W_AD_ONE)["creationdate"]
            .as_i64()
            .unwrap();

    // The second run changes every field of the two surviving rows and binds
    // the alternate ids into the omitted columns. It runs over the rows the
    // plugin's own first write left, so `creationdate` — omitted on the upsert
    // — still holds the first write's number in this dump.
    let plugin_run2 = pin_store(&oracle, &ado, &script_body(true));
    assert_all_true(&plugin_run2, "the plugin's second write");
    let dump3 = pin_dump(&oracle, &ado, &owned_body());
    assert_pick_omissions(&dump3, "the plugin's second write");
    assert_classified_omissions(&dump3, "the plugin's second write", plugin_creation);
    assert_omitted_clock(
        &dump3,
        W_AD_ONE,
        plugin_creation,
        SEVEN_DAYS,
        "the plugin's second write",
    );

    // ------------------------------------------------- phase W2: the same two
    // writes, Rust side
    //
    // The cleanup takes the plugin's rows and the Rust store writes the same
    // ids through the same two writes; each side's second write lands on its
    // own first write, and the kept `creationdate` is compared against its own
    // chain's number.
    cleanup(&raw).await;
    let rust_run1 = script_apply(&store, false).await;
    assert_all_true(&rust_run1, "the rust first write");
    assert_same_answers(&plugin_run1, &rust_run1, "the first write");
    let dump2 = pin_dump(&oracle, &ado, &owned_body());
    assert_clock_row(&dump2, W_AD_ONE, SEVEN_DAYS, "the rust first write");
    assert_same_dump(&dump1, &dump2, "the first write's rows");
    let rust_creation = dump_row(&dump2, "classifieds", "classifieduuid", W_AD_ONE)["creationdate"]
        .as_i64()
        .unwrap();

    let rust_run2 = script_apply(&store, true).await;
    assert_all_true(&rust_run2, "the rust second write");
    assert_same_answers(&plugin_run2, &rust_run2, "the second write");
    let dump4 = pin_dump(&oracle, &ado, &owned_body());
    // The named omissions and clock asserts run over the Rust chain's dump
    // **before** the two chains' dumps are compared: a mutated write must fail
    // on the assert that names the behaviour, not on a comparator that names
    // none. The comparison still runs — it is what catches a difference no
    // named assert covers.
    assert_pick_omissions(&dump4, "the rust second write");
    assert_classified_omissions(&dump4, "the rust second write", rust_creation);
    assert_omitted_clock(
        &dump4,
        W_AD_ONE,
        rust_creation,
        SEVEN_DAYS,
        "the rust second write",
    );
    assert_same_dump(&dump3, &dump4, "the second write's rows");

    // ------------------------------------------------- phase D1: direction 1
    //
    // The plugin writes, reads twice and the Rust store reads once. The first
    // plugin read is the miss pass: it inserts the profile and settings rows
    // (620-692 and 883-898) and clears the deleted note (521-524); the second
    // read is the hit pass, and that is the one the Rust store's view must
    // equal.
    cleanup(&raw).await;
    let _state = pin_store(&oracle, &ado, &script_body(false));
    let pin_get1 = pin_get(&oracle, &ado, &read_body());
    let pin_get2 = pin_get(&oracle, &ado, &read_body());
    let rust_view = read_all(&store, &read_body()).await;
    // The second named behaviour, asserted by name **before** the view
    // comparator below: the note the script deleted is a miss, and this
    // plugin's miss assigns the empty string where SQLite's leaves the
    // caller's value standing. A mutation of this behaviour must fail on these
    // asserts, not on the generic view comparison — the comparator names no
    // behaviour, and the dump comparison of the two miss inserts further down
    // is what proves the rows.
    assert_eq!(
        pin_get2["notes_two"]["fields"]["Notes"],
        json!(""),
        "direction 1: the plugin's deleted note reads as the cleared empty string"
    );
    assert_eq!(
        rust_view["notes_two"]["fields"]["Notes"],
        json!(""),
        "direction 1: the store's deleted note reads as the cleared empty string"
    );
    assert_eq!(
        pin_get2["notes"]["fields"]["Notes"],
        json!("remembered"),
        "direction 1: the written note reads back"
    );
    // This body's app-data entry is a miss, and TB324's message is the one the
    // store must carry. The check compares the **plugin's measured answer**
    // with the constant — not the store's own answer, which the constant
    // defines and so could never contradict it — and it runs before the view
    // comparison below, which names no behaviour and runs before the U phase
    // names the miss.
    assert_eq!(
        pin_get2["app_data"]["result"],
        json!(APP_DATA_CONNECTION_REUSE_FAILURE),
        "direction 1: the store's app-data miss carries the connector's own refusal"
    );
    assert_same_view(&pin_get2, &rust_view, "direction 1");
    // The miss inserted the row its own hit reads back: the miss model resets
    // every field (620-692) and the hit reads the reset values, so the two
    // plugin reads answer the same fields.
    assert_eq!(
        pin_get1["properties"]["fields"], pin_get2["properties"]["fields"],
        "the properties miss inserted what its hit reads back"
    );
    assert_eq!(
        pin_get1["preferences"]["fields"], pin_get2["preferences"]["fields"],
        "the preferences miss inserted what its hit reads back"
    );
    // The four assets: the classified's snapshot through the connector's Guid
    // in its canonical form, the pick's snapshot raw as its `varchar` holds it,
    // and the two profile images the miss inserted — the reset zero UUIDs, not
    // the script's values, which matched no row.
    let assets: Vec<Value> = pin_get2["image_assets"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(parsed)
        .collect();
    assert_eq!(
        assets,
        vec![
            json!(SNAPSHOT),
            json!(SNAPSHOT),
            json!(ZERO_UUID),
            json!(ZERO_UUID),
        ],
        "direction 1: the assets are the script's snapshot twice and the miss-inserted profile defaults"
    );
    // The rows the two miss paths insert, from the plugin side: the profile's
    // two publish flags as the driver stores a C# `bool` (the byte `0x30`,
    // P1's `HEX()` measurement) and the settings' three columns.
    let dump_d1 = pin_dump(&oracle, &ado, &owned_body());
    let profile = dump_row(&dump_d1, "userprofile", "useruuid", W_CREATOR);
    assert_eq!(
        profile["profileAllowPublish"],
        json!({"$blob": "MA=="}),
        "the properties miss stores the C# bool as the byte 0x30 (P1)"
    );
    assert_eq!(
        profile["profileMaturePublish"],
        json!({"$blob": "MA=="}),
        "the properties miss stores the C# bool as the byte 0x30 (P1)"
    );
    let settings = dump_row(&dump_d1, "usersettings", "useruuid", W_CREATOR);
    assert_eq!(
        settings["imviaemail"],
        json!("false"),
        "the settings miss inserts the two enum literals (883-898)"
    );
    assert_eq!(
        settings["visible"],
        json!("false"),
        "the settings miss inserts the two enum literals (883-898)"
    );
    assert_eq!(
        settings["email"],
        json!(""),
        "the settings miss inserts the caller's email, which the oracle's model leaves empty"
    );

    // ------------------------------------------------- phase D2: direction 2
    //
    // The Rust store writes and reads, the plugin reads. The dump after the
    // Rust miss pass must equal the dump after the plugin's: the two miss
    // paths insert the same rows, which is the direction-1 dump's mirror and
    // the SQLite suite's `dump_after_plugin_miss` versus `dump_after_rust_miss`
    // on one shared server.
    cleanup(&raw).await;
    let _state = script_apply(&store, false).await;
    let rust_read1 = read_all(&store, &read_body()).await;
    assert_eq!(
        rust_read1["notes_two"]["fields"]["Notes"],
        json!(""),
        "direction 2: the store's deleted note reads as the cleared empty string"
    );
    let dump_d2 = pin_dump(&oracle, &ado, &owned_body());
    assert_same_dump(&dump_d1, &dump_d2, "the two miss paths' inserted rows");
    let rust_read2 = read_all(&store, &read_body()).await;
    let pin_dir2 = pin_get(&oracle, &ado, &read_body());
    assert_same_view(&pin_dir2, &rust_read2, "direction 2");

    // ------------------------------------------------- phase U: userdata
    //
    // The three rows the store cannot write, seeded raw: the one the script's
    // UPDATE would have set had the table held it, and the two NULL cells the
    // schemas allow nowhere else. `SetUserAppData` is TB325 — 1010 binds
    // `?DataVal` from `props.DataKey`, the twin of TB316 — and the dump is
    // where the loss is visible.
    cleanup(&raw).await;
    seed(
        &raw,
        &userdata_row(U_USER, U_TAG_ONE, Some("key-one"), Some("value-one")),
    )
    .await;
    seed(
        &raw,
        &userdata_row(U_USER, U_TAG_NULL_KEY, None, Some("value-two")),
    )
    .await;
    seed(
        &raw,
        &userdata_row(U_USER, U_TAG_NULL_VAL, Some("key-two"), None),
    )
    .await;

    let plugin_set = pin_store(
        &oracle,
        &ado,
        &json!({
            "set_app_data": {
                "UserId": U_USER,
                "TagId": U_TAG_ONE,
                "DataKey": "key-one",
                "DataVal": "value-one",
            },
        }),
    );
    assert_eq!(
        plugin_set["app_data_set"],
        json!(true),
        "the plugin's set answers true over the row it just lost the value of"
    );
    let dump_u = pin_dump(&oracle, &ado, &owned_body());
    assert_tb325(&dump_u, "the plugin's set");

    cleanup(&raw).await;
    seed(
        &raw,
        &userdata_row(U_USER, U_TAG_ONE, Some("key-one"), Some("value-one")),
    )
    .await;
    seed(
        &raw,
        &userdata_row(U_USER, U_TAG_NULL_KEY, None, Some("value-two")),
    )
    .await;
    seed(
        &raw,
        &userdata_row(U_USER, U_TAG_NULL_VAL, Some("key-two"), None),
    )
    .await;
    assert!(
        store
            .set_user_app_data(&app_data_model_for(U_USER))
            .await
            .unwrap(),
        "the store's set answers true over the row"
    );
    let dump_u_rust = pin_dump(&oracle, &ado, &owned_body());
    assert_tb325(&dump_u_rust, "the rust set");
    assert_same_dump(&dump_u, &dump_u_rust, "the app-data write");

    // The two NULL casts (966-967): the hard cast throws, the catch answers
    // false with the driver's message, and the model keeps the fields it had —
    // `DataKey` keeps what 966 gave it when 967 is the one that throws. The
    // message is the one the SQLite plugin produces for the same rows (P4
    // measured it identical on this connector).
    for (tag, want_key, want_val) in [(U_TAG_NULL_KEY, "", ""), (U_TAG_NULL_VAL, "key-two", "")] {
        let pin_app =
            pin_get(&oracle, &ado, &json!({ "user": U_USER, "tag": tag }))["app_data"].clone();
        let rust_app = app_data_view(&store, U_USER, tag).await["app_data"].clone();
        assert_app_data(&pin_app, &rust_app, &format!("the NULL row under {tag}"));
        assert_eq!(pin_app["found"], json!(false), "the NULL row under {tag}");
        assert_eq!(
            pin_app["result"],
            json!(APP_DATA_NULL_CAST_FAILURE),
            "the NULL row under {tag}: the cast message"
        );
        assert_eq!(
            pin_app["fields"]["DataKey"],
            json!(want_key),
            "the NULL row under {tag}: the field the read kept"
        );
        assert_eq!(
            pin_app["fields"]["DataVal"],
            json!(want_val),
            "the NULL row under {tag}: the field the read kept"
        );
    }

    // TB324: the miss runs its INSERT inside the reader's `using` block without
    // closing the connection, the connector throws, and the answer is the
    // conn-reuse refusal — with nothing written, which is the dump's assert.
    let pin_miss = pin_get(
        &oracle,
        &ado,
        &json!({ "user": U_USER, "tag": U_TAG_MISSING }),
    )["app_data"]
        .clone();
    let rust_miss = app_data_view(&store, U_USER, U_TAG_MISSING).await["app_data"].clone();
    // The miss's own answers are asserted by name before the view comparison
    // below, which names no behaviour.
    assert_eq!(pin_miss["found"], json!(false), "the miss answers false");
    assert_eq!(
        pin_miss["result"],
        json!(APP_DATA_CONNECTION_REUSE_FAILURE),
        "the miss answers the connector's own refusal"
    );
    assert_app_data(&pin_miss, &rust_miss, "the app-data miss");
    let dump_miss = pin_dump(&oracle, &ado, &owned_body());
    assert_eq!(
        dump_miss["userdata"]["rows"].as_array().unwrap().len(),
        3,
        "TB324: the miss's INSERT never ran, so the table still holds the three seeded rows"
    );

    // ------------------------------------------------- phase X: declared types
    //
    // The rows an outside writer leaves, seeded by `seed_declared_type_rows`:
    // cells the `char(36)` Guid reader throws on, an `int` the typed getters
    // refuse, `varchar` text `Convert.ToInt32` refuses, a NULL `gatekeeper`,
    // and a `classifieduuid` that is not a UUID at all. Every read below meets
    // the same rows from both sides, and every assert names the position a fill
    // stops at: the fields before it carry the seeded values and every field
    // after it keeps its initialiser.
    cleanup(&raw).await;
    seed_declared_type_rows(&raw).await;

    // Body A: the primary-key-order records list, the price stop, the
    // malformed-creator stop, the gatekeeper stop, the raw `pickuuid`, the
    // empty assets and the two note answers.
    let body_a = x_body(
        X_CREATOR,
        X_USER,
        X_PICK_NULL_GATE,
        X_AD_PRICE,
        X_AD_CREATOR_BAD,
    );
    let pin_a = pin_get(&oracle, &ado, &body_a);
    let rust_a = read_all(&store, &body_a).await;
    // The picks list — the fourth named behaviour — is asserted by name on
    // both sides **before** the view comparison below, which names no
    // behaviour: a mutated read must fail on the assert that names it. The
    // two rows whose `creatoruuid` is this creator, in primary-key order, and
    // the second one's `pickuuid` is the text it is (336-337's hard cast, P9's
    // listing).
    let picks: Vec<Value> = pin_a["picks"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(parsed)
        .collect();
    assert_eq!(
        picks,
        vec![
            json!({"pickuuid": X_PICK_NULL_GATE, "name": "null gate"}),
            json!({"pickuuid": X_PICK_BAD, "name": "unparsed"}),
        ],
        "the picks list answers the raw pickuuid as itself"
    );
    // The store's side of the same list: its rows are the JSON objects the
    // comparison below parses the plugin's JSON-text rows into.
    let picks_rust: Vec<Value> = rust_a["picks"]["rows"].as_array().unwrap().clone();
    assert_eq!(
        picks_rust,
        vec![
            json!({"pickuuid": X_PICK_NULL_GATE, "name": "null gate"}),
            json!({"pickuuid": X_PICK_BAD, "name": "unparsed"}),
        ],
        "the picks list answers the raw pickuuid as itself, on the store's side too"
    );
    assert_same_view(&pin_a, &rust_a, "the declared-type rows");
    // The records list in primary-key order: `0000` before `34b`, and the ids
    // in the order the seed named them. The three rows whose edge **is** the
    // `creatoruuid` — the malformed, the upper-case and the compact spelling —
    // are not this creator's rows at all: the records query is scoped by
    // `creatoruuid`, so only `GetClassifiedInfo`, which selects by
    // `classifieduuid`, meets them, and bodies A, B and D do.
    let records: Vec<Value> = pin_a["classifieds"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(parsed)
        .collect();
    assert_eq!(
        records,
        vec![
            json!({"classifieduuid": X_AD_ASSET_BAD, "name": "bad asset"}),
            json!({"classifieduuid": X_AD_PRICE, "name": "price overflow"}),
            json!({"classifieduuid": X_AD_FLAGS, "name": "flags negative"}),
            json!({"classifieduuid": X_AD_CATEGORY, "name": "category text"}),
        ],
        "the records list answers this creator's rows in primary-key order"
    );
    // The assets: the first classifieds row in the key order carries the
    // malformed `char(36)` snapshot, the connector throws inside the first
    // query, and the outer catch answers what was collected — nothing, with
    // the other two queries never run (P9).
    assert_eq!(
        pin_a["image_assets"]["rows"].as_array().unwrap().len(),
        0,
        "the assets are empty: the malformed first snapshot ended all three queries"
    );
    // The price stop (292, `GetInt16`): everything before `Price` is filled —
    // creator, parcel, snapshot, the two clock columns, parent estate, flags,
    // category — and everything after keeps its initialiser.
    let price = &pin_a["classified_info"]["fields"];
    assert_eq!(
        price["CreatorId"],
        json!(X_CREATOR),
        "the price stop: filled before it"
    );
    assert_eq!(
        price["CreationDate"],
        json!(1700000000),
        "the price stop: filled before it"
    );
    assert_eq!(
        price["Category"],
        json!(3),
        "the price stop: filled before it"
    );
    assert_eq!(price["Price"], json!(0), "the price stop: untouched");
    assert_eq!(price["Name"], json!(""), "the price stop: untouched");
    assert_eq!(price["Description"], json!(""), "the price stop: untouched");
    // The malformed-creator stop (284): the fill dies at its first assignment,
    // so every field keeps its initialiser and `ClassifiedId` — which the pin
    // never reassigns — stays the caller's.
    let bad_creator = &pin_a["classified_info_two"]["fields"];
    assert_eq!(
        bad_creator["ClassifiedId"],
        json!(X_AD_CREATOR_BAD),
        "the creator stop: the caller's id stays"
    );
    assert_eq!(
        bad_creator["CreatorId"],
        json!(ZERO_UUID),
        "the creator stop: untouched"
    );
    assert_eq!(
        bad_creator["Name"],
        json!(""),
        "the creator stop: untouched"
    );
    assert_eq!(
        bad_creator["Price"],
        json!(0),
        "the creator stop: untouched"
    );
    // The gatekeeper stop (384): the NULL the plugin's own writes never leave,
    // so the hard cast throws and the fill keeps the five fields before it.
    let gate = &pin_a["pick_info"]["fields"];
    assert_eq!(
        gate["PickId"],
        json!(X_PICK_NULL_GATE),
        "the gatekeeper stop: filled before it"
    );
    assert_eq!(
        gate["GlobalPos"],
        json!("<0,0,0>"),
        "the gatekeeper stop: filled before it"
    );
    assert_eq!(
        gate["Gatekeeper"],
        json!(""),
        "the gatekeeper stop: the initialiser, not NULL and not text"
    );
    assert_eq!(gate["Name"], json!(""), "the gatekeeper stop: untouched");
    assert_eq!(gate["Desc"], json!(""), "the gatekeeper stop: untouched");
    assert_eq!(
        gate["SortOrder"],
        json!(0),
        "the gatekeeper stop: untouched"
    );
    assert_eq!(
        gate["Enabled"],
        json!(false),
        "the gatekeeper stop: untouched"
    );
    // The seeded settings row, read as it stands: the read never lower-cases
    // (929 is the write alone), and the two enums answer their stored members.
    assert_eq!(
        pin_a["preferences"]["fields"]["EMail"],
        json!(X_EMAIL),
        "the preferences read answers the stored email as it stands"
    );
    assert_eq!(
        pin_a["preferences"]["fields"]["IMViaEmail"],
        json!(true),
        "the seeded enum member"
    );
    assert_eq!(
        pin_a["preferences"]["fields"]["Visible"],
        json!(false),
        "the seeded enum member"
    );
    // The two note answers: the written note reads back, and the missing one
    // reads as the cleared empty string — the second named behaviour, on the
    // same rows both sides meet.
    assert_eq!(
        pin_a["notes"]["fields"]["Notes"],
        json!("kept"),
        "the written note reads back"
    );
    assert_eq!(
        pin_a["notes_two"]["fields"]["Notes"],
        json!(""),
        "the missing note reads as the cleared empty string"
    );

    // Body B: the row whose `classifieduuid` is not a UUID. The records read
    // wraps only the `classifieduuid` read in its per-row `try` (106-112): the
    // connector throws before `Convert.ToString` runs, the catch logs, and the
    // row is still added with the zero UUID and the name it never read — whose
    // wire form is the empty OSD map (P9 measured `{}`, and the member form
    // leaves a null name and a zero UUID out). This is the one list the view
    // comparator cannot take, because the Rust record cannot be the pin's null
    // name, so the phase asserts it directly: the pin's raw row text against
    // the store's zero-and-empty record.
    let body_b = x_body(
        X_CREATOR_THREE,
        X_USER,
        X_PICK_COMPACT_SNAP,
        X_AD_UPPER,
        X_AD_ASSET_BAD,
    );
    let pin_b = pin_get(&oracle, &ado, &body_b);
    let rust_b = read_all(&store, &body_b).await;
    let raw_rows = pin_b["classifieds"]["rows"].as_array().unwrap();
    assert_eq!(raw_rows.len(), 1, "the records list holds the one row");
    assert_eq!(
        raw_rows[0].as_str().unwrap(),
        "{}",
        "the refused classifieduuid answers the empty OSD map on the wire (P9)"
    );
    assert_eq!(
        rust_b["classifieds"]["rows"][0],
        json!({"classifieduuid": ZERO_UUID, "name": ""}),
        "the store's record for the refused row carries the zero UUID and the empty string"
    );
    // The upper-case `char(36)`: the connector's Guid reader accepts it and
    // renders the canonical lower-case form, so the fill answers
    // `W_CREATOR` — the same UUID `W_CREATOR`'s row answers, spelled one way.
    let upper = &pin_b["classified_info"]["fields"];
    assert_eq!(
        upper["CreatorId"],
        json!(W_CREATOR),
        "the upper-case char(36) reads as the lower-case canonical form"
    );
    assert_eq!(
        upper["ClassifiedId"],
        json!(X_AD_UPPER),
        "the upper-case row's own fill"
    );
    assert_eq!(
        upper["Name"],
        json!("creator upper"),
        "the upper-case row fills completely"
    );
    // The malformed snapshot stop (286): creator and parcel are filled, the
    // snapshot read throws, and everything after keeps its initialiser.
    let bad_snapshot = &pin_b["classified_info_two"]["fields"];
    assert_eq!(
        bad_snapshot["CreatorId"],
        json!(X_CREATOR),
        "the snapshot stop: filled before it"
    );
    assert_eq!(
        bad_snapshot["ParcelId"],
        json!(PARCEL),
        "the snapshot stop: filled before it"
    );
    assert_eq!(
        bad_snapshot["SnapshotId"],
        json!(ZERO_UUID),
        "the snapshot stop: untouched"
    );
    assert_eq!(
        bad_snapshot["CreationDate"],
        json!(0),
        "the snapshot stop: untouched"
    );
    assert_eq!(
        bad_snapshot["Name"],
        json!(""),
        "the snapshot stop: untouched"
    );
    // Body B's own picks and assets: this creator holds neither, and its one
    // classified row's snapshot is valid, so the single asset is that snapshot.
    assert_eq!(
        pin_b["picks"]["rows"].as_array().unwrap().len(),
        0,
        "the creator with no picks answers the empty list"
    );
    let assets_b: Vec<Value> = pin_b["image_assets"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(parsed)
        .collect();
    assert_eq!(
        assets_b,
        vec![json!(SNAPSHOT)],
        "the valid snapshot reads through the Guid in its canonical form"
    );

    // Body C: the control creator — a classified with a valid snapshot, a pick
    // whose `varchar` snapshot is the compact spelling, and the profile row.
    // The assets are the three queries in the pin's order: the classified's
    // snapshot through the Guid, the pick's snapshot **raw** (824's
    // `.ToString()`, no parse — the compact text passes through as itself),
    // and the profile's two images raw (845-846).
    let body_c = x_body(
        X_CREATOR_TWO,
        X_USER_TWO,
        X_PICK_COMPACT_SNAP,
        X_AD_CATEGORY,
        X_AD_FLAGS,
    );
    let pin_c = pin_get(&oracle, &ado, &body_c);
    let rust_c = read_all(&store, &body_c).await;
    assert_same_view(&pin_c, &rust_c, "the control creator's rows");
    let assets_c: Vec<Value> = pin_c["image_assets"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(parsed)
        .collect();
    assert_eq!(
        assets_c,
        vec![
            json!(SNAPSHOT),
            json!(X_COMPACT),
            json!(IMAGE),
            json!(OTHER_SNAPSHOT),
        ],
        "the pick's snapshot reaches the asset list raw — the compact spelling and all"
    );
    // The compact `varchar(36)` snapshot through `UUID.TryParse` (381): the
    // OpenMetaverse grammar takes the 32-hex spelling, so the field answers the
    // dashed form — the grammar the `char(36)` columns refuse, on the column
    // class that accepts it.
    assert_eq!(
        pin_c["pick_info"]["fields"]["SnapshotId"],
        json!("2a4880b6-b7a3-690a-2049-bfbe38eafb9f"),
        "the varchar snapshot parses the compact spelling into the dashed form"
    );
    // The category stop (291, `Convert.ToInt32` of the `varchar` text): the
    // fields before it are filled and the rest keep their initialisers.
    let category = &pin_c["classified_info"]["fields"];
    assert_eq!(
        category["CreatorId"],
        json!(X_CREATOR),
        "the category stop: filled before it"
    );
    assert_eq!(
        category["Flags"],
        json!(0),
        "the category stop: filled before it"
    );
    assert_eq!(
        category["Category"],
        json!(0),
        "the category stop: the refused text never lands"
    );
    assert_eq!(category["Price"], json!(0), "the category stop: untouched");
    assert_eq!(category["Name"], json!(""), "the category stop: untouched");
    // The negative `classifiedflags` stop (290, `GetUInt32`): the six fields
    // before it are filled and the rest keep their initialisers.
    let flags = &pin_c["classified_info_two"]["fields"];
    assert_eq!(
        flags["CreatorId"],
        json!(X_CREATOR),
        "the flags stop: filled before it"
    );
    assert_eq!(
        flags["CreationDate"],
        json!(1700000000),
        "the flags stop: filled before it"
    );
    assert_eq!(flags["Flags"], json!(0), "the flags stop: untouched");
    assert_eq!(flags["Category"], json!(0), "the flags stop: untouched");
    assert_eq!(flags["Name"], json!(""), "the flags stop: untouched");
    // The settings miss for the second user: the read inserts the row with the
    // two enum literals and the caller's empty email, and leaves the model at
    // the caller's values (883-898).
    assert_eq!(
        pin_c["preferences"]["fields"]["EMail"],
        json!(""),
        "the settings miss leaves the model at the caller's values"
    );
    let dump_c = pin_dump(&oracle, &ado, &x_dump_body());
    let missed = dump_row(&dump_c, "usersettings", "useruuid", X_USER_TWO);
    assert_eq!(
        missed["imviaemail"],
        json!("false"),
        "the settings miss inserted the two enum literals"
    );
    assert_eq!(
        missed["visible"],
        json!("false"),
        "the settings miss inserted the two enum literals"
    );
    assert_eq!(
        missed["email"],
        json!(""),
        "the settings miss inserted the caller's email"
    );

    // Body D: the compact `char(36)` creator. The connector's Guid reader
    // throws on the 32-hex spelling — `char(36)` pads it to 36 characters with
    // spaces and it is still not dashed hex — so the fill dies at its first
    // assignment and every field keeps its initialiser. The same text in a
    // `varchar(36)` column parses (body C's snapshot): the two column classes
    // answer the spelling differently, and both differences are this phase's.
    let body_d = x_body(
        X_CREATOR,
        X_USER,
        X_PICK_NULL_GATE,
        X_AD_COMPACT,
        X_AD_PRICE,
    );
    let pin_d = pin_get(&oracle, &ado, &body_d);
    let rust_d = read_all(&store, &body_d).await;
    // The fill stop is asserted by name on both sides **before** the view
    // comparison below, which names no behaviour: the connector's Guid reader
    // throws on the 32-hex spelling in a `char(36)` column, so the fill dies
    // at its first assignment and the store's answer must show the same stop.
    assert_eq!(
        pin_d["classified_info"]["fields"]["CreatorId"],
        json!(ZERO_UUID),
        "the compact char(36) creator stops the fill at its first assignment"
    );
    assert_eq!(
        rust_d["classified_info"]["fields"]["CreatorId"],
        json!(ZERO_UUID),
        "the compact char(36) creator stops the fill at its first assignment, on the store's side too"
    );
    assert_same_view(&pin_d, &rust_d, "the compact char(36) row");
    let compact = &pin_d["classified_info"]["fields"];
    assert_eq!(
        compact["ClassifiedId"],
        json!(X_AD_COMPACT),
        "the compact creator's row: the caller's id stays"
    );
    assert_eq!(compact["Name"], json!(""), "the compact creator: untouched");
    assert_eq!(compact["Price"], json!(0), "the compact creator: untouched");

    // ------------------------------------------------- phase L: lower-casing
    //
    // The first named behaviour: the write lower-cases the stored email (929)
    // while the model keeps the caller's casing, and the read answers the
    // stored text as it stands. The 365-day expiry branch (188-199) rides
    // along, because the seven-day branch is the W phase's row and this phase
    // has its own classified anyway.
    cleanup(&raw).await;
    let mut plain = UserClassifiedAdd {
        classified_id: uuid(L_AD),
        creator_id: uuid(L_USER),
        name: "plain ad".to_string(),
        ..UserClassifiedAdd::new()
    };
    assert!(
        store.update_classified_record(&mut plain).await.unwrap(),
        "the 365-day branch's write"
    );
    let dump_plain = pin_dump(&oracle, &ado, &owned_body());
    assert_clock_row(
        &dump_plain,
        L_AD,
        THREE_HUNDRED_SIXTY_FIVE_DAYS,
        "the 365-day branch",
    );

    // The settings rows the update must match — the W script's matched none,
    // which is why its `preferences_updated` was true over an empty table.
    cleanup(&raw).await;
    seed(
        &raw,
        &settings_row(L_USER, "false", "true", "Mixed@Case.COM"),
    )
    .await;
    seed(
        &raw,
        &settings_row(L_USER_TWO, "true", "false", L_USER_TWO_EMAIL),
    )
    .await;

    // `update_user_preferences` takes the model by reference, so the caller's
    // casing cannot be lost on this side — the assert below still names the
    // behaviour, because the pin's `ref` parameter is where a wrong port would
    // lowercase the field itself.
    let pref = UserPreferences {
        user_id: uuid(L_USER),
        im_via_email: true,
        visible: false,
        email: L_EMAIL.to_string(),
    };
    assert!(
        store.update_user_preferences(&pref).await.unwrap(),
        "the rust preferences write"
    );
    assert_eq!(
        pref.email, L_EMAIL,
        "the model keeps the caller's casing — 929 lower-cases the bind, not the field"
    );
    let dump_rust = pin_dump(&oracle, &ado, &owned_body());
    assert_email_stored(&dump_rust, L_USER, "the rust preferences write");

    // The plugin's write over the same seeded row stores the same rows.
    cleanup(&raw).await;
    seed(
        &raw,
        &settings_row(L_USER, "false", "true", "Mixed@Case.COM"),
    )
    .await;
    seed(
        &raw,
        &settings_row(L_USER_TWO, "true", "false", L_USER_TWO_EMAIL),
    )
    .await;
    let plugin_pref = pin_store(
        &oracle,
        &ado,
        &json!({
            "preferences": {
                "UserId": L_USER,
                "IMViaEmail": true,
                "Visible": false,
                "EMail": L_EMAIL,
            },
        }),
    );
    assert_eq!(
        plugin_pref["preferences_updated"],
        json!(true),
        "the plugin's preferences write"
    );
    // The plugin's model keeps the caller's casing too: `preferences_after` is
    // the wire form of the model the write took, so it must still carry the
    // mixed case and must not carry the lower-cased one — 929 lower-cases the
    // bind, not the field, on either side. Both halves of the casing check
    // read the ASCII stretch of the address: `preferences_after` is the OSD
    // text, and the measured `OSDParser.SerializeJsonString` escapes every
    // non-ASCII character inside it (`docs/found/Q34b.md`, the review
    // round), so a literal non-ASCII form — the bound one or the stored one —
    // never appears in the wire text, and an assert over it could not fail.
    // The lower-cased stretch is what a port that lower-cased the field would
    // put on the wire (as the escaped full form, whose ASCII tail this
    // matches), and what the pin's caller-casing model does not. The dump
    // asserts below carry the full address, the non-ASCII one included, on
    // both sides.
    let after = plugin_pref["preferences_after"]
        .as_str()
        .unwrap_or_else(|| panic!("the preferences write answers the model it took"));
    assert!(
        after.contains("nother@MiXeD.NET"),
        "the plugin's model keeps the caller's casing: {after}"
    );
    assert!(
        !after.contains("nother@mixed.net"),
        "the plugin's model must not carry the lower-cased email: {after}"
    );
    let dump_plugin = pin_dump(&oracle, &ado, &owned_body());
    assert_same_dump(&dump_rust, &dump_plugin, "the preferences write");
    assert_email_stored(&dump_plugin, L_USER, "the plugin's preferences write");

    // The read side: the seeded user's email answers with its casing intact on
    // both sides — no lower-casing happens on the way out.
    let mut rust_prefs = UserPreferences {
        user_id: uuid(L_USER_TWO),
        ..UserPreferences::new()
    };
    let mut result = String::new();
    assert!(
        store
            .get_user_preferences(&mut rust_prefs, &mut result)
            .await
            .unwrap(),
        "the preferences read"
    );
    assert_eq!(
        rust_prefs.email, L_USER_TWO_EMAIL,
        "the read answers the stored email as it stands"
    );
    assert!(rust_prefs.im_via_email, "the seeded enum member");
    assert!(!rust_prefs.visible, "the seeded enum member");
    let pin_prefs = pin_get(&oracle, &ado, &json!({ "user": L_USER_TWO }))["preferences"].clone();
    assert_eq!(
        pin_prefs["fields"]["EMail"],
        json!(L_USER_TWO_EMAIL),
        "the plugin's read answers the stored email as it stands"
    );

    cleanup(&raw).await;
    assert_eq!(
        counts(&raw).await,
        before,
        "the shared server is left as found"
    );
}

// ---------------------------------------------------------------- bounds

/// The two list bounds on this backend, each driven one step inside and one
/// step past, sized from the numbers `docs/LIMITS.md` publishes and not from
/// the store's constants — the SQLite suite's argument, unchanged.
///
/// The row bound is the same code path either backend takes: `ListGuard::row`
/// refuses the 4,097th. The byte bound is reachable here only as the running
/// total, because `varchar(255)` caps the name: the widest row this read
/// charges is 36 bytes of canonical UUID plus 255 of name, so 3,603 rows land
/// on 1,048,473 bytes — inside the bound — and the 3,604th passes it. The
/// single-huge-cell shape the SQLite byte bound drives is impossible under the
/// schema, and the per-row oversize flag that shape needed does not exist on
/// this backend (`store_mysql`'s doc and `docs/LIMITS.md` name the omission).
#[tokio::test]
async fn profiles_mysql_list_bounds_refuse_instead_of_truncating() {
    if std::env::var("FERROAN_PROFILES_MYSQL_CROSS")
        .ok()
        .as_deref()
        != Some("1")
    {
        eprintln!("FERROAN_PROFILES_MYSQL_CROSS is unset; the MySQL profiles bounds were not run");
        return;
    }
    if std::env::var("FERROAN_MYSQL_URL").is_err() {
        eprintln!("FERROAN_MYSQL_URL is unset; the MySQL profiles bounds were not run");
        return;
    }

    // The refuse counters are process-global and the cross-read above compares
    // six tables' counts around itself, so the two never run at once.
    let _serial = bounds().await;
    assert_eq!(
        MAX_LIST_ROWS, DOCUMENTED_MAX_LIST_ROWS,
        "docs/LIMITS.md records {DOCUMENTED_MAX_LIST_ROWS} rows for profiles.rows"
    );
    assert_eq!(
        MAX_LIST_BYTES, DOCUMENTED_MAX_LIST_BYTES,
        "docs/LIMITS.md records {DOCUMENTED_MAX_LIST_BYTES} bytes for profiles.row-bytes"
    );

    // As in the cross-read: the initial cleanup repairs a crashed earlier
    // run's leftovers of these families before the baseline is taken, so the
    // final comparison is about this run alone.
    let raw = raw_pool().await;
    cleanup(&raw).await;
    let before = counts(&raw).await;
    let store = open_store().await;

    // The row bound: 4,096 rows are kept and the 4,097th is refused. The names
    // are short, so the byte total stays far under its bound and the refusal
    // can only be the row counter's.
    seed_bound_rows(&raw, B_ROWS_CREATOR, 0, DOCUMENTED_MAX_LIST_ROWS, "ad").await;
    let records = store
        .get_classified_records(uuid(B_ROWS_CREATOR))
        .await
        .expect("a list at the row bound is kept");
    assert_eq!(records.len(), DOCUMENTED_MAX_LIST_ROWS);
    seed_bound_rows(&raw, B_ROWS_CREATOR, DOCUMENTED_MAX_LIST_ROWS, 1, "ad").await;
    let before_rows = refuse_count("profiles.rows");
    let error = store
        .get_classified_records(uuid(B_ROWS_CREATOR))
        .await
        .expect_err("one row past the bound must be refused");
    assert!(matches!(error, StoreError::Rows), "{error:?}");
    assert_eq!(
        refuse_count("profiles.rows"),
        before_rows + 1,
        "the row bound must report itself once through ferroan-diag"
    );

    // The byte bound: the widest rows the schema holds, driven from the row
    // count the bound arithmetic allows.
    let at_rows = DOCUMENTED_MAX_LIST_BYTES / BOUND_ROW_BYTES;
    assert!(
        at_rows * BOUND_ROW_BYTES <= DOCUMENTED_MAX_LIST_BYTES,
        "the at-bound seed must land inside the byte bound"
    );
    assert!(
        (at_rows + 1) * BOUND_ROW_BYTES > DOCUMENTED_MAX_LIST_BYTES,
        "one row more must pass the byte bound"
    );
    assert_eq!(at_rows, 3603, "the documented bound over 291-byte rows");
    cleanup(&raw).await;
    let name = "x".repeat(BOUND_NAME_LEN);
    seed_bound_rows(&raw, B_BYTES_CREATOR, 0, at_rows, &name).await;
    let records = store
        .get_classified_records(uuid(B_BYTES_CREATOR))
        .await
        .expect("a list at the byte bound is kept");
    assert_eq!(records.len(), at_rows);
    seed_bound_rows(&raw, B_BYTES_CREATOR, at_rows, 1, &name).await;
    let before_bytes = refuse_count("profiles.row-bytes");
    let error = store
        .get_classified_records(uuid(B_BYTES_CREATOR))
        .await
        .expect_err("one row past the byte bound must be refused");
    assert!(matches!(error, StoreError::RowBytes), "{error:?}");
    assert_eq!(
        refuse_count("profiles.row-bytes"),
        before_bytes + 1,
        "the byte bound must report itself once through ferroan-diag"
    );

    cleanup(&raw).await;
    assert_eq!(
        counts(&raw).await,
        before,
        "the shared server is left as found"
    );
}

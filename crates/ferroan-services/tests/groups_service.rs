// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Replay the Pin10 `POST /groups` observations from `fixtures/groups`
//! (written by `cargo xtask groups service-generate` from the pinned
//! `GroupsServiceRobustConnector` over SQLite).
//!
//! Both sides seed the same two databases through their own production write
//! path: this file writes `fixtures/groups/seed.json` through `GroupsStore` and
//! `GridUserStore`, and the oracle writes the same rows through `IGroupsData`
//! and `IGridUserData`. Q33a's cross-read is what makes those two agree, so
//! the comparison below is between the connector's replies and not between two
//! hand-fed numbers.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use axum::body::{Body, to_bytes};
use axum::http::{Request, header};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_services::griduser::{GridUser, GridUserStore};
use ferroan_services::groups::{
    BanData, GroupData, GroupsHttp, GroupsStore, MembershipData, NoticeData, PrincipalData,
    RoleData, RoleMembershipData,
};
use serde_json::Value;
use tower::ServiceExt;
use uuid::Uuid;

const FIXTURE: &str = include_str!("../../../fixtures/groups/service.json");
const SEED: &str = include_str!("../../../fixtures/groups/seed.json");

/// The three caps `docs/LIMITS.md` names for the Groups service, as literals
/// rather than as the constants `ferroan_services::groups` exports.
///
/// Every bound test below sends a size derived from one of these and the
/// product compares its own constant against it, so a cap moved by one turns
/// the refusal red on an accepted reply or the acceptance red on a refused
/// one. Deriving both sides from the one exported constant would move them
/// together: a cap of 4,095 rows would satisfy a test that sends 4,095 and one
/// that sends 4,096, and neither would notice that the document promises
/// 4,096. The literals are what makes the promise checked.
const REQUEST_BYTES: usize = 1024 * 1024;
const QUERY_BYTES: usize = 8192;
const REPLY_ROWS: i64 = 4096;

/// How many bans `group` already holds, so a test that needs the list to reach
/// an exact size can say how many to add. The seeded fixture holds two for the
/// group the row-bound tests use, and reading the count keeps those tests at
/// their target if the fixture changes.
async fn ban_count(pool: &Pool, group: &str) -> i64 {
    sqlx::query_scalar("select count(*) from os_groups_bans where GroupID = ?")
        .bind(group)
        .fetch_one(pool.sqlite().expect("a SQLite pool"))
        .await
        .expect("the ban count")
}

fn temp_dir(name: &str) -> ferroan_testkit::TempDir {
    ferroan_testkit::TempDir::new(name)
}

fn connection(path: &Path) -> String {
    format!("Data Source={};Version=3;", path.display())
}

fn config(groups_db: &Path, user_db: &Path) -> Config {
    let mut config = Config::default();
    config.set("Groups", "StorageProvider", "OpenSim.Data.SQLite.dll");
    config.set("Groups", "ConnectionString", &connection(groups_db));
    config.set("Groups", "Realm", "os_groups");
    config.set(
        "GridUserService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );
    config.set("GridUserService", "ConnectionString", &connection(user_db));
    config.set("GridUserService", "Realm", "GridUser");
    config
}

fn uuid(text: &Value) -> Uuid {
    Uuid::parse_str(text.as_str().expect("a uuid string")).expect("a uuid")
}

fn dict(node: &Value) -> BTreeMap<String, String> {
    let mut data = BTreeMap::new();
    if let Some(fields) = node.as_object() {
        for (key, value) in fields {
            data.insert(
                key.clone(),
                value.as_str().expect("a string value").to_string(),
            );
        }
    }
    data
}

fn rows<'a>(seed: &'a Value, name: &str) -> Vec<&'a Value> {
    seed[name]
        .as_array()
        .unwrap_or_else(|| panic!("seed.json has no {name} array"))
        .iter()
        .collect()
}

/// Write the seed through the two stores, exactly as the oracle writes it
/// through the two plugins.
async fn seed(groups_db: &Path, user_db: &Path) {
    let seed: Value = serde_json::from_str(SEED).expect("seed.json");

    let pool = Pool::open(
        Backend::Sqlite,
        &connection(groups_db),
        &["os_groups_Store"],
    )
    .await
    .expect("groups pool");
    let store = GroupsStore::open(pool).expect("groups store");
    for row in rows(&seed, "groups") {
        store
            .store_group(&GroupData {
                group_id: uuid(&row["group_id"]),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_group");
    }
    for row in rows(&seed, "roles") {
        store
            .store_role(&RoleData {
                group_id: uuid(&row["group_id"]),
                role_id: uuid(&row["role_id"]),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_role");
    }
    for row in rows(&seed, "membership") {
        store
            .store_member(&MembershipData {
                group_id: uuid(&row["group_id"]),
                principal_id: row["principal_id"]
                    .as_str()
                    .expect("a principal")
                    .to_string(),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_member");
    }
    for row in rows(&seed, "rolemembership") {
        store
            .store_role_member(&RoleMembershipData {
                group_id: uuid(&row["group_id"]),
                role_id: uuid(&row["role_id"]),
                principal_id: row["principal_id"]
                    .as_str()
                    .expect("a principal")
                    .to_string(),
            })
            .await
            .expect("store_role_member");
    }
    for row in rows(&seed, "principals") {
        store
            .store_principal(&PrincipalData {
                principal_id: row["principal_id"]
                    .as_str()
                    .expect("a principal")
                    .to_string(),
                active_group_id: uuid(&row["active_group_id"]),
            })
            .await
            .expect("store_principal");
    }
    for row in rows(&seed, "notices") {
        store
            .store_notice(&NoticeData {
                group_id: uuid(&row["group_id"]),
                notice_id: uuid(&row["notice_id"]),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_notice");
    }
    for row in rows(&seed, "bans") {
        store
            .store_ban(&BanData {
                group_id: uuid(&row["group_id"]),
                principal_id: row["principal_id"]
                    .as_str()
                    .expect("a principal")
                    .to_string(),
                data: dict(&row["data"]),
            })
            .await
            .expect("store_ban");
    }
    store.close().await;

    let pool = Pool::open(Backend::Sqlite, &connection(user_db), &["GridUserStore"])
        .await
        .expect("grid user pool");
    let store = GridUserStore::open(pool).expect("grid user store");
    for row in rows(&seed, "griduser") {
        store
            .store(&GridUser {
                user_id: row["user_id"].as_str().expect("a user id").to_string(),
                data: dict(&row["data"]),
            })
            .await
            .expect("store grid user");
    }
    store.close().await;
}

/// Send every recorded exchange to the Rust router and compare the status, the
/// content type and the reply bytes.
async fn replay(http: &GroupsHttp, fixture: &str) -> usize {
    let fixture: Value = serde_json::from_str(fixture).expect("fixture");
    assert_eq!(
        fixture["pin"],
        ferroan_http::REFERENCE_TRANQUILLITY_REVISION,
        "the fixture was not recorded at the pin in docs/REFERENCES.md"
    );
    assert_eq!(fixture["backend"], "sqlite");
    let router = http.clone().into_router();
    let mut replayed = 0;
    for step in fixture["steps"].as_array().expect("steps") {
        let label = step["label"].as_str().expect("a label");
        let request = Request::builder()
            .method(step["method"].as_str().expect("a method"))
            .uri(step["target"].as_str().expect("a target"));
        let body = step["body"].as_str().unwrap_or("").to_owned();
        let response = router
            .clone()
            .oneshot(request.body(Body::from(body)).expect("a body"))
            .await
            .expect("a response");
        assert_eq!(
            response.status().as_u16() as u64,
            step["status"].as_u64().expect("a status"),
            "{label}"
        );
        assert_eq!(
            response.headers()[header::CONTENT_TYPE],
            step["contentType"].as_str().expect("a content type"),
            "{label}"
        );
        let bytes = to_bytes(response.into_body(), 1 << 20)
            .await
            .expect("a body");
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(hex, step["reply"].as_str().expect("a reply"), "{label}");
        replayed += 1;
    }
    replayed
}

/// The two databases the oracle opens, seeded here and opened again by
/// `GroupsHttp::open` from the configuration.
struct Sealed {
    dir: ferroan_testkit::TempDir,
    groups_db: PathBuf,
    user_db: PathBuf,
}

fn sealed(name: &str) -> Sealed {
    let dir = temp_dir(name);
    let groups_db = dir.path().join("os_groups_Store.db");
    let user_db = dir.path().join("GridUserStore.db");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/db/sqlite");
    std::fs::copy(fixtures.join("os_groups_Store.db"), &groups_db).expect("copy groups fixture");
    std::fs::copy(fixtures.join("GridUserStore.db"), &user_db).expect("copy grid user fixture");
    Sealed {
        dir,
        groups_db,
        user_db,
    }
}

#[tokio::test]
async fn sqlite_groups_http_matches_pin10() {
    let sealed = sealed("ferroan-groups-service");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let replayed = replay(&http, FIXTURE).await;
    // A fixture whose steps silently stopped matching would still pass.
    assert!(replayed >= 50, "only {replayed} steps replayed");
    http.close().await;
    sealed.dir.assert_removed();
}

/// The reply bytes the pinned connector answered for one labelled step of
/// `fixtures/groups/service.json`, as lower-case hex.
fn recorded(label: &str) -> String {
    let fixture: Value = serde_json::from_str(FIXTURE).expect("fixture");
    for step in fixture["steps"].as_array().expect("steps") {
        if step["label"].as_str() == Some(label) {
            return step["reply"].as_str().expect("a reply").to_string();
        }
    }
    panic!("the fixture holds no step labelled {label:?}");
}

/// Send one body and answer its bytes as lower-case hex, the form the fixture
/// stores.
async fn post(http: &GroupsHttp, body: &str) -> String {
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(body.to_owned()))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200, "the reply to {body}");
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A stored id column the pin reads with OpenMetaverse's `UUID(string)`
/// constructor answers the same record when its text carries a valid id
/// followed by more: `GroupsService.cs` 800 reads `FounderID`, 789 reads
/// `SelectedRoleID` and 1209 reads `AttachmentItemID` with it, and the
/// constructor ignores the tail. Each column below is put to a value no write
/// path produces — the pin's own columns hold `UUID.ToString()` output — with
/// the one statement that changes that column, and the reply is then compared
/// byte for byte with the step of the fixture that recorded the same request
/// against the clean value. Before the constructor mirror existed the first of
/// the three answered the 212-byte failure document and the comparison was red
/// on all three.
///
/// `rules::owner_role_of` is the one id the pin reads with `UUID.TryParse`
/// (`GroupRules.cs` 155), and `omv_uuid_ctor_matches_the_probed_constructor_
/// spellings` holds that the two mirrors do not collapse into one.
#[tokio::test]
async fn a_stored_id_with_a_tail_answers_the_recorded_record() {
    let sealed = sealed("ferroan-groups-id-tail");
    seed(&sealed.groups_db, &sealed.user_db).await;

    const EAST: &str = "00000000-0000-4000-8000-00000000000a";
    const NOBODY: &str = "00000000-0000-4000-8000-ffffffffffff";
    const MEMBER: &str = "00000000-0000-4000-8000-000000000001";
    const NOTICE: &str = "00000000-0000-4000-8000-0000000000a2";
    /// One stored column, the odd text put in it, the row it belongs to, the
    /// request that reads it and the fixture step that recorded it.
    struct Tail {
        statement: &'static str,
        value: &'static str,
        row: [&'static str; 2],
        body: String,
        label: &'static str,
    }
    let tails = [
        Tail {
            statement: "update os_groups_groups set FounderID = ? where GroupID = ?",
            value: "00000000-0000-4000-8000-000000000002x",
            row: [EAST, ""],
            body: format!("METHOD=GETGROUP&RequestingAgentID={NOBODY}&GroupID={EAST}"),
            label: "getgroup by id",
        },
        Tail {
            statement: "update os_groups_membership set SelectedRoleID = ? \
                        where GroupID = ? and PrincipalID = ?",
            value: "00000000-0000-0000-0000-000000000000x",
            row: [EAST, MEMBER],
            body: format!(
                "METHOD=GETMEMBERSHIP&RequestingAgentID={NOBODY}&AgentID={MEMBER}&GroupID={EAST}"
            ),
            label: "membership one",
        },
        Tail {
            statement: "update os_groups_notices set AttachmentItemID = ? where NoticeID = ?",
            value: "00000000-0000-4000-8000-0000000000b2x",
            row: [NOTICE, ""],
            body: format!("METHOD=GETNOTICES&RequestingAgentID={NOBODY}&NoticeID={NOTICE}"),
            label: "notices one with attachment",
        },
    ];

    let pool = Pool::connect(Backend::Sqlite, &connection(&sealed.groups_db))
        .await
        .expect("a groups pool");
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    for tail in &tails {
        let mut query = sqlx::query(tail.statement).bind(tail.value);
        for key in tail.row {
            if !key.is_empty() {
                query = query.bind(key);
            }
        }
        query
            .execute(pool.sqlite().expect("a SQLite pool"))
            .await
            .expect("the column");
        assert_eq!(
            post(&http, &tail.body).await,
            recorded(tail.label),
            "the {} step's record must not change when a stored id carries a tail",
            tail.label
        );
    }
    pool.close().await;
    http.close().await;
    sealed.dir.assert_removed();
}

/// The block of one member of a `GETGROUPMEMBERS` reply, located by the
/// `AgentID` the reply emits. The reply is a numbered list, so the block runs
/// from the `<m-N` that opens it to the `</m-N` that closes it, and its fields
/// are alphabetical — which is what makes the `IsOwner` and `OnlineStatus`
/// after an `AgentID` belong to that member and not to its neighbour.
fn member_block(reply: &str, principal: &str) -> String {
    let needle = format!("<AgentID>{principal}</AgentID>");
    let at = reply
        .find(&needle)
        .unwrap_or_else(|| panic!("the reply holds no {needle}"));
    let open = reply[..at]
        .rfind("<m-")
        .expect("a block opens before the id");
    let close = reply[at..]
        .find("</m-")
        .map(|offset| at + offset)
        .expect("a block closes after the id");
    reply[open..close].to_string()
}

/// One column, one case rule, four lookups. `group_members` folds the
/// principal-id column with `id_key` at the two sites that build its lookups and
/// at the two that read them (`service.rs` 384 and 392, 398 and 433), and the
/// rule is the ASCII fold rather than Rust's Unicode `to_lowercase` because the
/// pin's `StringComparer.OrdinalIgnoreCase` answers false for (`k`, U+212A) —
/// measured under .NET 10.0.114 and recorded in `docs/found/Q33d.md`.
///
/// `one_case_rule_folds_the_comparison_and_both_lookup_keys` pins that rule as a
/// free function, and its own doc names the gap this closes: a site restored to
/// `to_lowercase` leaves it green, and so does the whole recorded replay,
/// because all 102,580 bytes of `fixtures/groups/service.json` are ASCII. So each
/// of the four sites is turned on from both sides here, with two principals one
/// character apart — the ASCII `k` and U+212A KELVIN SIGN, 36 characters each —
/// both made members of the group, and one role membership and one grid user
/// written under the Kelvin spelling alone.
///
/// The member written under the ASCII `k` must hold **no** role and find **no**
/// grid user, because the only rows that hold them are written under the Kelvin
/// sign; a site that *builds* a lookup with `to_lowercase` merges the two
/// spellings into one key and this turns red on `IsOwner` or `OnlineStatus`. The
/// member written under the Kelvin sign must hold **both**, since its own rows
/// key to themselves under either rule; a site that *reads* one with
/// `to_lowercase` folds the key it looks up and not the one stored, finds
/// nothing, and turns the same two fields red. Between the two members all four
/// sites are caught from the side that catches them: a build site merges the two
/// spellings into one key, which gives the ASCII member a role it does not hold
/// and takes the Kelvin member's, so both members turn red; a read site
/// folds only the key it looks up, which takes the Kelvin member's and leaves
/// the ASCII member's alone, so one turns red.
///
/// The third member is the seed's own owner, asserted `IsOwner` true so the two
/// answers above cannot both be satisfied by a reply that found no owner at all.
#[tokio::test]
async fn group_members_folds_one_column_by_one_rule_at_every_lookup() {
    const EAST: &str = "00000000-0000-4000-8000-00000000000a";
    const NOBODY: &str = "00000000-0000-4000-8000-ffffffffffff";
    const OWNER: &str = "00000000-0000-4000-8000-000000000002";
    const NIL: &str = "00000000-0000-0000-0000-000000000000";
    /// The two spellings of one principal. `to_lowercase` folds the last
    /// character of each onto the other; the pin's comparer does not.
    const ASCII_K: &str = "00000000-0000-4000-8000-ff000000000k";
    const KELVIN_K: &str = "00000000-0000-4000-8000-ff000000000\u{212a}";

    let sealed = sealed("ferroan-groups-fold");
    seed(&sealed.groups_db, &sealed.user_db).await;

    // The owners role the group names, read rather than written here: the role
    // membership below must parse to the id `owner_role_of` answers, and
    // `is_owner` compares the two.
    let groups = Pool::connect(Backend::Sqlite, &connection(&sealed.groups_db))
        .await
        .expect("a groups pool");
    let owner_role: String =
        sqlx::query_scalar("select OwnerRoleID from os_groups_groups where GroupID = ?")
            .bind(EAST)
            .fetch_one(groups.sqlite().expect("a SQLite pool"))
            .await
            .expect("the owners role");
    assert!(
        !owner_role.is_empty(),
        "the seeded group names no owners role"
    );

    // Two members, one character apart. Both are members of the group; the role
    // membership and the grid user are written once each, under the Kelvin
    // spelling, so the ASCII member can only reach them through a fold that
    // merges the two and the Kelvin member reaches them under either.
    for member in [ASCII_K, KELVIN_K] {
        sqlx::query(
            "insert into os_groups_membership (GroupID, PrincipalID, SelectedRoleID, \
             Contribution, ListInProfile, AcceptNotices, AccessToken) \
             values (?, ?, ?, 0, 1, 1, '')",
        )
        .bind(EAST)
        .bind(member)
        .bind(NIL)
        .execute(groups.sqlite().expect("a SQLite pool"))
        .await
        .expect("the membership");
    }
    sqlx::query(
        "insert into os_groups_rolemembership (GroupID, RoleID, PrincipalID) \
         values (?, ?, ?)",
    )
    .bind(EAST)
    .bind(&owner_role)
    .bind(KELVIN_K)
    .execute(groups.sqlite().expect("a SQLite pool"))
    .await
    .expect("the role membership");
    groups.close().await;

    // The grid user, through the store the seed writes with: `Online` is what
    // `online_status` answers from, and the user id is bound as text, which is
    // the column both lookup sites key on.
    let users = Pool::open(
        Backend::Sqlite,
        &connection(&sealed.user_db),
        &["GridUserStore"],
    )
    .await
    .expect("a grid user pool");
    let store = GridUserStore::open(users).expect("a grid user store");
    store
        .store(&GridUser {
            user_id: KELVIN_K.to_owned(),
            data: BTreeMap::from([("Online".to_string(), "True".to_string())]),
        })
        .await
        .expect("store the grid user");
    store.close().await;

    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=GETGROUPMEMBERS&RequestingAgentID={NOBODY}&GroupID={EAST}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200, "the reply to the members read");
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let reply = std::str::from_utf8(&bytes).expect("utf-8").to_string();

    let ascii = member_block(&reply, ASCII_K);
    let kelvin = member_block(&reply, KELVIN_K);
    let owner = member_block(&reply, OWNER);
    // Collected rather than asserted one at a time, so a revert reports every
    // field it moves and not only the first one: a build site moves both members'
    // answers and a read site the Kelvin member's.
    let mut wrong: Vec<String> = Vec::new();
    for (block, field, want, why) in [
        (
            &ascii,
            "IsOwner",
            "False",
            "the member written under the ASCII k holds the owners role, and \
             the only row that holds it is written under the Kelvin sign",
        ),
        (
            &ascii,
            "OnlineStatus",
            "",
            "the member written under the ASCII k found a grid user, and the \
             only one is written under the Kelvin sign",
        ),
        (
            &kelvin,
            "IsOwner",
            "True",
            "the member written under the Kelvin sign holds no role, though the \
             row that holds the owners role is written under its own spelling",
        ),
        (
            &kelvin,
            "OnlineStatus",
            "Online",
            "the member written under the Kelvin sign found no grid user, and the \
             only one is written under its own spelling",
        ),
        (
            &owner,
            "IsOwner",
            "True",
            "the seeded owner is not an owner, so the four answers above would \
             not be evidence of anything",
        ),
    ] {
        let tag = format!("<{field}>{want}</{field}>");
        if !block.contains(&tag) {
            wrong.push(format!("{block} holds no {tag}: {why}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "the four lookups over the principal-id column do not fold by one rule: \
         {wrong:#?}"
    );

    http.close().await;
    sealed.dir.assert_removed();
}

/// The grid user's `Online` and `Login` cells, end to end: `bool.Parse` and
/// `int.Parse` of the pinned runtime take spellings Rust's `str::trim`
/// answers differently, and these are the two columns whose stored text
/// reaches the service unnormalized on every backend — the groups tables'
/// integer columns are cast by the store's read, as the pin's plugin integer
/// reads are, so the four integer sites are pinned at the unit level
/// (`the_six_cell_reads_take_the_probed_runtime_text`) and over the raw-text
/// reads the PostgreSQL store answers.
///
/// Every spelling is one the .NET 10.0.15 probe answers (`docs/found/Q33d.md`
/// records the run): `Online` `True\0` and `\0True` are `bool.Parse` true —
/// a trailing NUL after the word, and a leading NUL, neither of which the
/// integer rule takes and `str::trim` keeps — and `False\u{a0}` with
/// `Login` `\t1700000000\0` answers the date, the whitespace character
/// outside the six trimming and the NUL after the tab trimming. The refuse
/// group's `Online` `\u{1c}True` is outside `White_Space`, so `bool.Parse`
/// throws, `Dispatch`'s catch answers the failure document, and the whole
/// read is refused — a fix that trimmed every control character, or the
/// integer rule applied to the boolean, answers one of the four differently.
///
/// Under `str::trim` the accept group's three members all fail to parse and
/// the first read answers the failure document instead, so `member_block`
/// panics on the missing `<AgentID>`; under the integer rule applied to
/// `Online` the trailing-NUL cell survives while the leading-NUL and NBSP
/// cells are refused — a leading NUL sits outside that rule's trailing-only
/// position and the NBSP outside its six whitespace characters — so those
/// reads answer failure documents and `member_block` panics there too; under
/// a trim of every control character, the refuse group answers a member
/// block instead of the failure document.
#[tokio::test]
async fn the_online_and_login_cells_answer_the_probed_spellings_over_http() {
    const ACCEPT: &str = "00000000-0000-4000-8000-00000000ff01";
    const REJECT: &str = "00000000-0000-4000-8000-00000000ff02";
    const NOBODY: &str = "00000000-0000-4000-8000-ffffffffffff";
    const NIL: &str = "00000000-0000-4000-8000-000000000000";
    const M_ONLINE_NUL: &str = "00000000-0000-4000-8000-00000000ff11";
    const M_LEADING_NUL: &str = "00000000-0000-4000-8000-00000000ff12";
    const M_TRIM_BOTH: &str = "00000000-0000-4000-8000-00000000ff13";
    const M_CONTROL: &str = "00000000-0000-4000-8000-00000000ff21";

    let sealed = sealed("ferroan-groups-cell-edges");
    seed(&sealed.groups_db, &sealed.user_db).await;

    let groups = Pool::connect(Backend::Sqlite, &connection(&sealed.groups_db))
        .await
        .expect("a groups pool");
    for (group, name) in [(ACCEPT, "cell-edge accept"), (REJECT, "cell-edge reject")] {
        sqlx::query("insert into os_groups_groups (GroupID, Name, MembershipFee) values (?, ?, 0)")
            .bind(group)
            .bind(name)
            .execute(groups.sqlite().expect("a SQLite pool"))
            .await
            .expect("the group");
    }
    for (member, group) in [
        (M_ONLINE_NUL, ACCEPT),
        (M_LEADING_NUL, ACCEPT),
        (M_TRIM_BOTH, ACCEPT),
        (M_CONTROL, REJECT),
    ] {
        sqlx::query(
            "insert into os_groups_membership (GroupID, PrincipalID, SelectedRoleID, \
             Contribution, ListInProfile, AcceptNotices, AccessToken) \
             values (?, ?, ?, 0, 1, 1, '')",
        )
        .bind(group)
        .bind(member)
        .bind(NIL)
        .execute(groups.sqlite().expect("a SQLite pool"))
        .await
        .expect("the membership");
    }
    groups.close().await;

    // The grid users, through the store the seed writes with: every `Online`
    // spelling below is one the probe answers, and the `Login` text the
    // probe's `int.Parse` takes.
    let users = Pool::open(
        Backend::Sqlite,
        &connection(&sealed.user_db),
        &["GridUserStore"],
    )
    .await
    .expect("a grid user pool");
    let store = GridUserStore::open(users).expect("a grid user store");
    for (user_id, online, login) in [
        (M_ONLINE_NUL, "True\0", None),
        (M_LEADING_NUL, "\0True", None),
        (M_TRIM_BOTH, "False\u{a0}", Some("\t1700000000\0")),
        (M_CONTROL, "\u{1c}True", None),
    ] {
        let mut data = BTreeMap::from([("Online".to_string(), online.to_string())]);
        if let Some(login) = login {
            data.insert("Login".to_string(), login.to_string());
        }
        store
            .store(&GridUser {
                user_id: user_id.to_owned(),
                data,
            })
            .await
            .expect("store the grid user");
    }
    store.close().await;

    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=GETGROUPMEMBERS&RequestingAgentID={NOBODY}&GroupID={ACCEPT}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200, "the reply to the members read");
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let reply = std::str::from_utf8(&bytes).expect("utf-8").to_string();

    let mut wrong: Vec<String> = Vec::new();
    for (member, field, want, why) in [
        (
            M_ONLINE_NUL,
            "OnlineStatus",
            "Online",
            "the trailing NUL the probe's bool.Parse answers true",
        ),
        (
            M_LEADING_NUL,
            "OnlineStatus",
            "Online",
            "the leading NUL the probe's bool.Parse answers true",
        ),
        (
            M_TRIM_BOTH,
            "OnlineStatus",
            "11/14/2023",
            "the NBSP-trimmed False and the tab-and-NUL Login the probe's int.Parse takes",
        ),
    ] {
        let block = member_block(&reply, member);
        let tag = format!("<{field}>{want}</{field}>");
        if !block.contains(&tag) {
            wrong.push(format!("{block} holds no {tag}: {why}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "the Online and Login cells do not take the probed text: {wrong:#?}"
    );

    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=GETGROUPMEMBERS&RequestingAgentID={NOBODY}&GroupID={REJECT}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8").to_string();
    assert!(
        text.contains("<RESULT>NULL</RESULT>") && text.contains("<REASON>Unknown method</REASON>"),
        "the refused Online cell answers the failure document, got {text}"
    );

    http.close().await;
    sealed.dir.assert_removed();
}

/// Whether the process reported a refusal of `id`. Every bound in this file
/// promises a readout through `docs/LIMITS.md`, and a refusal that reports
/// nothing is the same defect as no refusal at all once a grid is running: the
/// status and the reply alone stay green when the `refuse` call is dropped.
fn refused(id: &str) -> bool {
    ferroan_diag::metrics().contains(&format!(
        "ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}}"
    ))
}

/// The body bound answers 413 before the body is copied, and reports it. The
/// two assertions cover two defects: with no cap the body is read and the
/// parser answers the failure document with a 200, and with the cap and no
/// refusal the status is 413 while no limit id reports.
#[tokio::test]
async fn groups_refuses_a_body_past_the_request_limit() {
    let sealed = sealed("ferroan-groups-limit");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let body = "x".repeat(REQUEST_BYTES + 1);
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(body))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 413);
    assert!(
        refused(ferroan_diag::GROUPS_REQUEST_BYTES),
        "groups.request-bytes reported the refusal"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// The `FINDGROUPS` `Query` bound refuses past its cap and answers the failure
/// document, because the pin never sees the text to throw on. The readout is
/// the second half of that promise, as in the body bound above.
#[tokio::test]
async fn groups_refuses_a_query_past_the_search_limit() {
    let sealed = sealed("ferroan-groups-query");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let query = "E".repeat(QUERY_BYTES + 1);
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=FINDGROUPS&RequestingAgentID=00000000-0000-0000-0000-000000000000&Query={query}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(
        text.contains("<REASON>Unknown method</REASON>"),
        "the refusal answers the failure document, got {text}"
    );
    assert!(
        refused(ferroan_diag::GROUPS_QUERY_BYTES),
        "groups.query-bytes reported the refusal"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// `http.fields`, the one bound the shared form parser applies that this
/// connector answers rather than propagates, and so the only body that reaches
/// the parser's failure arm at `http.rs` 143.
///
/// No oracle step can carry it, which is why this is a Rust test and not a
/// fixture step. The pin's `ServerUtils.ParseQueryString` (`ServerUtils.cs`
/// 293-353) splits on `&`, decodes each half with `HttpUtility.UrlDecode`,
/// which does not throw on a bad escape, and keeps every name it is given: it
/// has no field cap, no list cap and no path that throws, so a body the two
/// sides answer alike never reaches the arm, and `fixtures/groups/service.json`
/// records only steps whose replies the two compare byte for byte. A body past
/// this cap is one the pin answers in full and Ferroan refuses, which is a
/// divergence the fixture cannot hold and `docs/found/Q33d.md` records.
///
/// The cap is a literal, `ferroan_http::MAX_FIELDS`, for the reason the three
/// Groups caps above are literals: the parser refuses on the name past the cap,
/// so the body carries 4,097 of them and the assertion is about the answer a
/// cap of 4,096 gives. Raising the cap past the body's 4,099 names parses the
/// form, `GETGROUP` runs and answers `Group not found`, and this turns red on
/// the reason.
#[tokio::test]
async fn groups_answers_the_failure_document_past_the_field_limit() {
    let sealed = sealed("ferroan-groups-fields");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let mut body =
        String::from("METHOD=GETGROUP&RequestingAgentID=00000000-0000-0000-0000-000000000000");
    for index in 0..=4096 {
        body.push('&');
        body.push('f');
        body.push_str(&index.to_string());
        body.push_str("=1");
    }
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(body))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(
        text.contains("<RESULT>NULL</RESULT>") && text.contains("<REASON>Unknown method</REASON>"),
        "a body past the field cap answers the failure document, got {text}"
    );
    assert!(
        refused(ferroan_diag::HTTP_FIELDS),
        "http.fields reported the refusal"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// `groups.reply-rows`: one row past the bound on the lightest of the seven
/// numbered reads. The store's own bounds (Q577) count rows and text per
/// read and never fire here, so the rows are written straight into
/// `os_groups_bans` in one transaction until the group's list is exactly the
/// cap plus one, which is the fixture's two bans plus 4,095. Raising or
/// removing the cap turns this red on the reply, and so does a read wired to a
/// handler that never checks it: the reply is this test's own evidence for both.
/// The readout is not. `ferroan_diag`'s counters are process wide, these tests
/// share a process, and the seven-read test below raises the same id, so
/// `refused(GROUPS_REPLY_ROWS)` asks whether the process reported a refusal of
/// the id and not whether this request did. Dropping this read's `refuse` call
/// alone turns this red only while no sibling has raised the id first; the
/// seven-read test below does, so once it has run this test stays green on a
/// handler that never reports, its reply being the failure document either way.
/// Dropping the call everywhere is the mutation that turns this red on the
/// readout without depending on order. The acceptance tests below give the same
/// reason for asserting no `!refused(..)`, and this test sends the cap's own
/// one row past it, so with the acceptance test the two together pin the cap at
/// 4,096 rather than at whatever the constant says.
#[tokio::test]
async fn groups_refuses_a_reply_past_the_row_bound() {
    let sealed = sealed("ferroan-groups-rows");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let group = "00000000-0000-4000-8000-00000000000a";
    let pool = Pool::connect(Backend::Sqlite, &connection(&sealed.groups_db))
        .await
        .expect("a groups pool");
    let seeded = ban_count(&pool, group).await;
    let insert = REPLY_ROWS + 1 - seeded;
    assert!(
        insert > 0,
        "the fixture holds {seeded} bans, at or past the cap"
    );
    {
        let mut tx = pool
            .sqlite()
            .expect("a SQLite pool")
            .begin()
            .await
            .expect("a transaction");
        for index in 0..insert {
            sqlx::query(
                "insert into os_groups_bans (GroupID, PrincipalID, BanTime) \
                 values (?, ?, '0')",
            )
            .bind(group)
            .bind(format!("00000000-0000-4000-8000-f0000000{index:04x}"))
            .execute(&mut *tx)
            .await
            .expect("insert a ban");
        }
        tx.commit().await.expect("the commit");
    }
    pool.close().await;

    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=GETBANS&RequestingAgentID=00000000-0000-4000-8000-000000000002&GroupID={group}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(
        text.contains("<REASON>Unknown method</REASON>"),
        "the refusal answers the failure document, got {text}"
    );
    assert!(
        !text.contains("<BANS"),
        "the refusal must not carry a list, got {text}"
    );
    assert!(
        refused(ferroan_diag::GROUPS_REPLY_ROWS),
        "groups.reply-rows reported the refusal"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// An id for a flood row. The seed's ids end `00000000000a`, `000000000001` and
/// the like, and the ban tests' end `f0000000xxxx`, so an `ff` prefix collides
/// with neither and the rows the flood writes are the only ones it writes.
fn flood_id(index: i64) -> String {
    format!("00000000-0000-4000-8000-ff{index:010x}")
}

/// One row past the cap in every table a numbered read selects from, so each of
/// the seven reads `groups_refuses_a_reply_past_the_row_bound` does not cover
/// has rows of its own to refuse. Every count is read before the transaction
/// opens and its insert sized against it, as `ban_count` does, so a fixture that
/// grows a row leaves the table at the cap plus one rather than at two caps plus
/// one.
///
/// The rows are ones a record can be built from, so a read whose bound is gone
/// answers a list instead of failing on a column the flood left empty: the
/// memberships for `agent` name the flooded groups, the role memberships for
/// `agent` name the flooded roles, and a flooded group carries a nil id in the
/// three columns `MembershipOf` parses (`service.rs` 645 and 649 read
/// `FounderID` and `InsigniaID`, 630 `SelectedRoleID`), because an empty text
/// there is a refusal of its own and would answer the failure document the
/// bound answers too — which is what made the membership case pass for the
/// wrong reason until the mutation run named it.
///
/// `GETROLEMEMBERS` reads the group's role memberships by `GroupID` alone, so
/// its count is sized on the `GroupID` and `PrincipalID` pair: the group holds
/// at least as many rows as that pair does, which leaves both reads past the cap
/// and the pair's exactly at it.
async fn flood_every_read(pool: &Pool, group: &str, agent: &str) {
    let nil = "00000000-0000-0000-0000-000000000000";

    // The counts are read before the transaction opens, on the pool's other
    // connections. This SQLite is in its rollback-journal mode, so a read that
    // arrives while the transaction holds the write lock waits out
    // `busy_timeout` and then answers `database is locked`, which is what a
    // count taken between two of the insert loops did.
    let listed: i64 = sqlx::query_scalar(
        "select count(*) from os_groups_groups where ShowInList = 1 \
         and lower(Name) like '%flood%'",
    )
    .fetch_one(pool.sqlite().expect("a SQLite pool"))
    .await
    .expect("the listed group count");
    let members: i64 =
        sqlx::query_scalar("select count(*) from os_groups_membership where GroupID = ?")
            .bind(group)
            .fetch_one(pool.sqlite().expect("a SQLite pool"))
            .await
            .expect("the member count");
    let memberships: i64 =
        sqlx::query_scalar("select count(*) from os_groups_membership where PrincipalID = ?")
            .bind(agent)
            .fetch_one(pool.sqlite().expect("a SQLite pool"))
            .await
            .expect("the membership count");
    let roles: i64 = sqlx::query_scalar("select count(*) from os_groups_roles where GroupID = ?")
        .bind(group)
        .fetch_one(pool.sqlite().expect("a SQLite pool"))
        .await
        .expect("the role count");
    let role_memberships: i64 = sqlx::query_scalar(
        "select count(*) from os_groups_rolemembership \
         where GroupID = ? and PrincipalID = ?",
    )
    .bind(group)
    .bind(agent)
    .fetch_one(pool.sqlite().expect("a SQLite pool"))
    .await
    .expect("the role membership count");
    let notices: i64 =
        sqlx::query_scalar("select count(*) from os_groups_notices where GroupID = ?")
            .bind(group)
            .fetch_one(pool.sqlite().expect("a SQLite pool"))
            .await
            .expect("the notice count");

    let group_insert = REPLY_ROWS + 1 - listed;
    let member_insert = REPLY_ROWS + 1 - members;
    let membership_insert = REPLY_ROWS + 1 - memberships;
    let role_insert = REPLY_ROWS + 1 - roles;
    let role_member_insert = REPLY_ROWS + 1 - role_memberships;
    let notice_insert = REPLY_ROWS + 1 - notices;
    assert!(
        group_insert > 0,
        "the seed lists {listed} groups matching the flood, at or past the cap"
    );
    assert!(
        member_insert > 0,
        "the seed holds {members} members of the group, at or past the cap"
    );
    assert!(
        membership_insert > 0,
        "the seed holds {memberships} memberships of the agent, at or past the cap"
    );
    assert!(
        role_insert > 0,
        "the seed holds {roles} roles of the group, at or past the cap"
    );
    assert!(
        role_member_insert > 0,
        "the seed holds {role_memberships} of the agent's roles in the group, at or past the cap"
    );
    assert!(
        notice_insert > 0,
        "the seed holds {notices} notices of the group, at or past the cap"
    );

    let mut tx = pool
        .sqlite()
        .expect("a SQLite pool")
        .begin()
        .await
        .expect("a transaction");
    flood_rows(
        &mut tx,
        "insert into os_groups_groups (GroupID, Location, Name, Charter, \
         InsigniaID, FounderID, MembershipFee, OpenEnrollment, ShowInList, \
         AllowPublish, MaturePublish, OwnerRoleID) values ",
        "(?, '', ?, '', ?, ?, 0, '', 1, 0, 0, ?)",
        &(0..group_insert)
            .map(|index| {
                vec![
                    flood_id(index),
                    format!("flood-{index}"),
                    nil.to_owned(),
                    nil.to_owned(),
                    nil.to_owned(),
                ]
            })
            .collect::<Vec<Vec<String>>>(),
    )
    .await;
    flood_rows(
        &mut tx,
        "insert into os_groups_membership (GroupID, PrincipalID, SelectedRoleID, \
         Contribution, ListInProfile, AcceptNotices, AccessToken) values ",
        "(?, ?, ?, 0, 1, 1, ?)",
        &(0..member_insert)
            .map(|index| {
                vec![
                    group.to_owned(),
                    flood_id(index),
                    nil.to_owned(),
                    nil.to_owned(),
                ]
            })
            .collect::<Vec<Vec<String>>>(),
    )
    .await;
    flood_rows(
        &mut tx,
        "insert into os_groups_membership (GroupID, PrincipalID, SelectedRoleID, \
         Contribution, ListInProfile, AcceptNotices, AccessToken) values ",
        "(?, ?, ?, 0, 1, 1, ?)",
        &(0..membership_insert)
            .map(|index| {
                vec![
                    flood_id(index),
                    agent.to_owned(),
                    nil.to_owned(),
                    nil.to_owned(),
                ]
            })
            .collect::<Vec<Vec<String>>>(),
    )
    .await;
    flood_rows(
        &mut tx,
        "insert into os_groups_roles (GroupID, RoleID, Name, Description, Title, Powers) \
         values ",
        "(?, ?, ?, '', ?, 0)",
        &(0..role_insert)
            .map(|index| {
                vec![
                    group.to_owned(),
                    flood_id(index),
                    format!("flood-{index}"),
                    format!("title-{index}"),
                ]
            })
            .collect::<Vec<Vec<String>>>(),
    )
    .await;
    flood_rows(
        &mut tx,
        "insert into os_groups_rolemembership (GroupID, RoleID, PrincipalID) values ",
        "(?, ?, ?)",
        &(0..role_member_insert)
            .map(|index| vec![group.to_owned(), flood_id(index), agent.to_owned()])
            .collect::<Vec<Vec<String>>>(),
    )
    .await;
    flood_rows(
        &mut tx,
        "insert into os_groups_notices (GroupID, NoticeID, TMStamp, FromName, Subject, \
         Message, HasAttachment, AttachmentType, AttachmentName, AttachmentItemID, \
         AttachmentOwnerID) values ",
        "(?, ?, 1700000000, 'flood', 'flood', 'flood', 0, 0, '', ?, '')",
        &(0..notice_insert)
            .map(|index| vec![group.to_owned(), flood_id(index), nil.to_owned()])
            .collect::<Vec<Vec<String>>>(),
    )
    .await;
    tx.commit().await.expect("the commit");
}

/// Rows per statement in the flood. The six placeholder lists `flood_every_read`
/// passes bind five, four, four, four, three and three values, the widest being
/// `os_groups_groups`' `(?, '', ?, '', ?, ?, 0, '', 1, 0, 0, ?)`, so 64 rows of
/// it is 320 parameters. That leaves the batch far under the limit the SQLite
/// this crate builds takes: `libsqlite3-sys` 0.30.1 vendors 3.46.0, whose
/// default `SQLITE_MAX_VARIABLE_NUMBER` is 32766 and which nothing in this
/// repository overrides. One statement per row is 4,097 prepares and round trips
/// per table — minutes of the first table alone on a machine other lanes are
/// building on.
const FLOOD_BATCH: usize = 64;

/// Insert `rows` in batches, one statement per batch: `head` names the table and
/// its columns and ends at `values `, `per_row` is one row's placeholder list,
/// and each row is the values for that list in order.
async fn flood_rows(
    tx: &mut sqlx::sqlite::SqliteTransaction<'_>,
    head: &str,
    per_row: &str,
    rows: &[Vec<String>],
) {
    for chunk in rows.chunks(FLOOD_BATCH) {
        let mut sql = String::from(head);
        for position in 0..chunk.len() {
            if position > 0 {
                sql.push(',');
            }
            sql.push_str(per_row);
        }
        let mut query = sqlx::query(&sql);
        for row in chunk {
            for value in row {
                query = query.bind(value.as_str());
            }
        }
        query.execute(&mut **tx).await.expect("the flood rows");
    }
}

/// `groups.reply-rows` at the other seven reads the limit's row in
/// `docs/LIMITS.md` names. The test above pushes `GETBANS` past the cap; the
/// same cap bounds `GETGROUPMEMBERS`, `GETGROUPROLES`, `GETROLEMEMBERS`,
/// `GETAGENTROLES`, `GETNOTICES`, `FINDGROUPS` and the membership list
/// `GETMEMBERSHIP` with `ALL`, and a read wired to a handler that never calls
/// `bound` or `bound_rows` would leave those seven answering in full with every
/// other test in this file green.
///
/// What each case proves is its own reply: the failure document, and a
/// `<RESULT>` carrying no value, which a list never does. The readout is
/// asserted once for the whole test rather than per case, for the reason the
/// acceptance tests give at their own head — `ferroan_diag`'s counters are
/// process wide and these tests share a process, so a per-case `refused(..)`
/// would be satisfied by a sibling. The cases are collected rather than asserted
/// one at a time so that the assertion names every read that answered a list,
/// not only the first, which is what makes one mutation of `bound_rows` prove
/// all seven.
#[tokio::test]
async fn groups_refuses_a_reply_past_the_row_bound_at_every_read() {
    let sealed = sealed("ferroan-groups-rows-every");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let group = "00000000-0000-4000-8000-00000000000a";
    let agent = "00000000-0000-4000-8000-000000000001";
    let pool = Pool::connect(Backend::Sqlite, &connection(&sealed.groups_db))
        .await
        .expect("a groups pool");
    flood_every_read(&pool, group, agent).await;
    pool.close().await;

    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let cases = [
        (
            "FINDGROUPS",
            format!("METHOD=FINDGROUPS&RequestingAgentID={agent}&Query=flood"),
        ),
        (
            "GETGROUPMEMBERS",
            format!("METHOD=GETGROUPMEMBERS&RequestingAgentID={agent}&GroupID={group}"),
        ),
        (
            "GETGROUPROLES",
            format!("METHOD=GETGROUPROLES&RequestingAgentID={agent}&GroupID={group}"),
        ),
        (
            "GETROLEMEMBERS",
            format!("METHOD=GETROLEMEMBERS&RequestingAgentID={agent}&GroupID={group}"),
        ),
        (
            "GETAGENTROLES",
            format!(
                "METHOD=GETAGENTROLES&RequestingAgentID={agent}&GroupID={group}&AgentID={agent}"
            ),
        ),
        (
            "GETNOTICES",
            format!("METHOD=GETNOTICES&RequestingAgentID={agent}&GroupID={group}"),
        ),
        (
            "GETMEMBERSHIP",
            format!("METHOD=GETMEMBERSHIP&RequestingAgentID={agent}&AgentID={agent}&ALL=true"),
        ),
    ];
    let mut answered: Vec<(&str, String)> = Vec::new();
    for (method, body) in &cases {
        let response = http
            .clone()
            .into_router()
            .oneshot(
                Request::post("/groups")
                    .body(Body::from(body.clone()))
                    .expect("a body"),
            )
            .await
            .expect("a response");
        assert_eq!(
            response.status(),
            200,
            "{method}: a refused read is answered, not an HTTP error"
        );
        let bytes = to_bytes(response.into_body(), 8 << 20)
            .await
            .expect("a body");
        let text = std::str::from_utf8(&bytes).expect("utf-8");
        // A read that answered in full carries 4,097 numbered records, and a
        // failure message the size of one of those is unreadable.
        if !text.contains("<RESULT>NULL</RESULT>")
            || !text.contains("<REASON>Unknown method</REASON>")
        {
            answered.push((*method, text.chars().take(200).collect()));
        }
    }
    assert!(
        answered.is_empty(),
        "these reads answered a list past the cap instead of the failure document: {answered:#?}"
    );
    assert!(
        refused(ferroan_diag::GROUPS_REPLY_ROWS),
        "groups.reply-rows reported the refusals"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// The three bounds each accept exactly at their limit, which no refusal test
/// above can show: a cap of 4,095 rows, an 8,191-byte `Query` or a body one
/// byte under 1 MiB would refuse the limit value and still pass every refusal
/// test, because each of those sends one row, one byte or one body past its cap
/// rather than the cap itself. Each test below sends the cap and asserts the
/// reply the cap is meant to allow, so the three bounds are pinned to their
/// `docs/LIMITS.md` values from both sides.
///
/// None of them asserts that the readout stayed quiet. `ferroan_diag`'s
/// counters are process wide and these tests share a process with the three
/// refusal tests above, so a `!refused(..)` assertion would race them; the
/// reply each one asserts is the evidence that no refusal happened.
///
/// `groups.request-bytes` and `groups.query-bytes` are the same limit twice:
/// `ferroan_http::MAX_QUERY_BYTES` is 1 MiB too, and `parse_query_string`
/// refuses past it with its own id, so a body one byte over would answer the
/// HTTP bound's refusal rather than this one's. The first test below stays at
/// the limit, where both accept, and its `GETGROUP` names a
/// `RequestingAgentID` because `HandleGetGroup` answers `Bad network data`
/// without one (the pin's 301-302) — a reply that would read as a bound
/// failure and is not.
#[tokio::test]
async fn groups_accepts_a_body_at_the_request_limit() {
    let sealed = sealed("ferroan-groups-limit-accept");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let prefix = "METHOD=GETGROUP&RequestingAgentID=00000000-0000-4000-8000-ffffffffffff&GroupID=00000000-0000-4000-8000-00000000000a&p=";
    let body = format!("{prefix}{}", "x".repeat(REQUEST_BYTES - prefix.len()));
    assert_eq!(
        body.len(),
        REQUEST_BYTES,
        "the body is the limit, not a byte under or over it"
    );
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(body))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(
        response.status(),
        200,
        "a body at the limit is read, not answered with a 413"
    );
    let bytes = to_bytes(response.into_body(), 4 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(
        text.contains("<GroupName>East</GroupName>"),
        "the whole body was parsed and reached the handler, got {text}"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// `groups.query-bytes`: a `Query` of exactly the limit is searched, and the
/// answer is the no-hits document the pin gives a search that matches nothing,
/// which a refused query never reaches. The text is longer than every group
/// name the seed holds, so the search cannot match whatever the seed says.
#[tokio::test]
async fn groups_accepts_a_query_at_the_search_limit() {
    let sealed = sealed("ferroan-groups-query-accept");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let query = "z".repeat(QUERY_BYTES);
    assert_eq!(query.len(), QUERY_BYTES);
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=FINDGROUPS&RequestingAgentID=00000000-0000-4000-8000-ffffffffffff&Query={query}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 1 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(
        text.contains("<REASON>No hits</REASON>"),
        "the query at the limit was searched, got {text}"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

/// `groups.reply-rows`: exactly the cap is answered in full. The count of `b-`
/// elements is the cap, so a cap of 4,095 turns this red on the count and a cap
/// of 4,097 turns `groups_refuses_a_reply_past_the_row_bound` red on its reply.
/// The number of rows to add is read from the store rather than written as a
/// constant, so the test stays at the cap if the fixture's own bans change.
#[tokio::test]
async fn groups_accepts_a_reply_at_the_row_bound() {
    let sealed = sealed("ferroan-groups-rows-accept");
    seed(&sealed.groups_db, &sealed.user_db).await;
    let group = "00000000-0000-4000-8000-00000000000a";
    let pool = Pool::connect(Backend::Sqlite, &connection(&sealed.groups_db))
        .await
        .expect("a groups pool");
    let seeded = ban_count(&pool, group).await;
    let insert = REPLY_ROWS - seeded;
    assert!(
        insert > 0,
        "the fixture holds {seeded} bans, at or past the cap"
    );
    {
        let mut tx = pool
            .sqlite()
            .expect("a SQLite pool")
            .begin()
            .await
            .expect("a transaction");
        for index in 0..insert {
            sqlx::query(
                "insert into os_groups_bans (GroupID, PrincipalID, BanTime) \
                 values (?, ?, '0')",
            )
            .bind(group)
            .bind(format!("00000000-0000-4000-8000-f0000000{index:04x}"))
            .execute(&mut *tx)
            .await
            .expect("insert a ban");
        }
        tx.commit().await.expect("the commit");
    }
    pool.close().await;

    let http = GroupsHttp::open(&config(&sealed.groups_db, &sealed.user_db))
        .await
        .expect("open the groups connector");
    let response = http
        .clone()
        .into_router()
        .oneshot(
            Request::post("/groups")
                .body(Body::from(format!(
                    "METHOD=GETBANS&RequestingAgentID=00000000-0000-4000-8000-000000000002&GroupID={group}"
                )))
                .expect("a body"),
        )
        .await
        .expect("a response");
    assert_eq!(response.status(), 200);
    let bytes = to_bytes(response.into_body(), 4 << 20)
        .await
        .expect("a body");
    let text = std::str::from_utf8(&bytes).expect("utf-8");
    assert!(
        text.contains("<BANS type=\"List\">"),
        "a list at the cap is still a list, got {}",
        &text[..text.floor_char_boundary(200)]
    );
    assert_eq!(
        text.matches("<b-").count(),
        REPLY_ROWS as usize,
        "every row at the cap is answered, not the first few and not one short"
    );
    http.close().await;
    sealed.dir.assert_removed();
}

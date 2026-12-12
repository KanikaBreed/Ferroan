// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Behaviour of `MySQLGroupsData` and of its port.
//!
//! The MySQL tests run when `FERROAN_MYSQL_URL` names a database the
//! `os_groups_Store` version 5 migration has produced. When the variable is
//! unset or empty each prints the reason and passes; when it names a database
//! that will not open, is not MySQL or is not at version 5, the test fails, as
//! the sibling stores' helpers do and as `docs/TESTING.md` says the CI run
//! does. The cross-read runs when
//! `cargo xtask groups cross mysql` sets `FERROAN_GROUPS_CROSS`,
//! `FERROAN_GROUPS_ORACLE`, `FERROAN_GROUPS_ADO_MYSQL` and `FERROAN_MYSQL_URL`;
//! the pinned plugin reads the rows this store wrote, then writes rows this
//! store reads. With `FERROAN_GROUPS_CROSS` set, one of those missing or a
//! database that is not at version 5 fails the test instead of skipping it,
//! because `cargo test <filter>` exits 0 when no test matches and a skip would
//! let the task report SUCCESS without comparing a row. Every literal below is
//! the pin's, probed through `tools/groups-oracle` at Pin10 `7dbaf74dd6`.
//!
//! The round trip, the cross-read and the three bound probes empty the eight
//! `os_groups_*` tables of whatever database `FERROAN_MYSQL_URL` names before
//! they write, as the avatar, griduser and xasset MySQL tests do, so the
//! database must be one the run owns: CI's is its own `mysql:8.4` service and
//! `cargo xtask groups cross mysql` starts and removes its own container. The
//! five that write serialise on `MYSQL`, which `cargo test`'s parallel threads
//! would otherwise let empty those tables at once when all four variables are
//! set. The three bound probes take that lock and then
//! `groups::tests::BOUNDS_SERIAL`, because the diagnostics counters are
//! process-global and the seven SQLite bound probes there refuse under the same
//! two `groups.store-` ids.

use std::collections::BTreeMap;
use std::path::Path;

use chrono::NaiveDateTime;
use ferroan_db::{Backend, Pool};
use serde_json::{Value, json};
use uuid::Uuid;

use super::model::{
    BATCH_SIZE, BanData, GroupData, InvitationData, MembershipData, NoticeData, PrincipalData,
    RoleData, RoleMembershipData,
};
use super::mysql::MysqlGroupsStore;
use super::store::{MAX_STORE_ROW_BYTES, MAX_STORE_ROWS, StoreError};

/// The MySQL tests that write serialise on this, as the avatar and griduser
/// tests do: each empties the eight `os_groups_*` tables first, and `cargo test`
/// runs its tests in parallel threads by default.
static MYSQL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const G1: &str = "00000000-0000-4000-8000-000000000001";
const G2: &str = "00000000-0000-4000-8000-000000000002";
const G3: &str = "00000000-0000-4000-8000-000000000003";
const G4: &str = "00000000-0000-4000-8000-000000000004";
/// The unlisted group `cross_search` stores, so the `ShowInList = 1` clause of
/// `SearchListed` has a row to exclude.
const G5: &str = "00000000-0000-4000-8000-000000000005";
const MISSING: &str = "00000000-0000-4000-8000-000000009999";
const SIGNIA: &str = "11111111-1111-4111-8111-111111111111";
const FOUNDER: &str = "22222222-2222-4222-8222-222222222222";
const OWNER_ROLE: &str = "33333333-3333-4333-8333-333333333333";
const SELECTED: &str = "44444444-4444-4444-8444-444444444444";
const ACCESS: &str = "55555555-5555-4555-8555-555555555555";
const R1: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaa0001";
const R2: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaa0002";
const R3: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaa0003";
const INV1: &str = "00000000-0000-4000-8000-000000003001";
const INV2: &str = "00000000-0000-4000-8000-000000003002";
const INV3: &str = "00000000-0000-4000-8000-000000003003";
const INV4: &str = "00000000-0000-4000-8000-000000003004";
/// Phase 6's own old invite. `cross_deletes` removes `INV1`, so the plugin's
/// window needs a row of its own to remove or its removal is never proved.
const INV5: &str = "00000000-0000-4000-8000-000000003005";
const NOT1: &str = "00000000-0000-4000-8000-000000005001";
const NOT2: &str = "00000000-0000-4000-8000-000000005002";
const NOT3: &str = "00000000-0000-4000-8000-000000005003";
const NOT4: &str = "00000000-0000-4000-8000-000000005004";
/// Phase 6's own old notice, for the same reason as `INV5`.
const NOT5: &str = "00000000-0000-4000-8000-000000005005";
const AGENT: &str = "agent@grid.test";
const OTHER: &str = "other@grid.test";
const BANNED: &str = "banned@grid.test";
const BANNED2: &str = "banned2@grid.test";

fn uuid(text: &str) -> Uuid {
    Uuid::parse_str(text).expect("a literal id")
}

fn data_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect()
}

/// A group whose every `char(36)` column holds a dashed guid. That is the only
/// shape the pinned reader can answer: MySqlConnector reads a `char(36)` as a
/// `Guid` and throws `System.FormatException` on anything else, which takes the
/// whole row set with it (`docs/found/Q33b.md`).
fn group(group_id: &str, name: &str, show_in_list: &str) -> GroupData {
    GroupData {
        group_id: uuid(group_id),
        data: data_map(&[
            ("Location", ""),
            ("Name", name),
            ("Charter", "the charter"),
            ("InsigniaID", SIGNIA),
            ("FounderID", FOUNDER),
            ("MembershipFee", "300"),
            ("OpenEnrollment", ""),
            ("ShowInList", show_in_list),
            ("AllowPublish", "0"),
            ("MaturePublish", "0"),
            ("OwnerRoleID", OWNER_ROLE),
        ]),
    }
}

fn member(group_id: &str, principal_id: &str) -> MembershipData {
    MembershipData {
        group_id: uuid(group_id),
        principal_id: principal_id.to_string(),
        data: data_map(&[
            ("SelectedRoleID", SELECTED),
            ("Contribution", "0"),
            ("ListInProfile", "1"),
            ("AcceptNotices", "1"),
            ("AccessToken", ACCESS),
        ]),
    }
}

fn role(group_id: &str, role_id: &str, powers: &str) -> RoleData {
    RoleData {
        group_id: uuid(group_id),
        role_id: uuid(role_id),
        data: data_map(&[
            ("Name", "the role"),
            ("Description", "d"),
            ("Title", "t"),
            ("Powers", powers),
        ]),
    }
}

fn role_member(group_id: &str, role_id: &str, principal_id: &str) -> RoleMembershipData {
    RoleMembershipData {
        group_id: uuid(group_id),
        role_id: uuid(role_id),
        principal_id: principal_id.to_string(),
    }
}

fn invitation(invite_id: &str, group_id: &str, stamp: &str) -> InvitationData {
    let mut data = data_map(&[("TMStamp", stamp)]);
    if stamp.is_empty() {
        // An invite whose `Data` carries no `TMStamp` leaves the column's
        // `CURRENT_TIMESTAMP` default in place (migration version 3).
        data = BTreeMap::new();
    }
    InvitationData {
        invite_id: uuid(invite_id),
        group_id: uuid(group_id),
        role_id: uuid(OWNER_ROLE),
        principal_id: OTHER.to_string(),
        data,
    }
}

fn notice(group_id: &str, notice_id: &str, tmstamp: &str) -> NoticeData {
    NoticeData {
        group_id: uuid(group_id),
        notice_id: uuid(notice_id),
        data: data_map(&[
            ("TMStamp", tmstamp),
            ("FromName", "from"),
            ("Subject", "subject"),
            ("Message", "message"),
            ("HasAttachment", "0"),
            ("AttachmentType", "0"),
            ("AttachmentName", ""),
            ("AttachmentItemID", SIGNIA),
            ("AttachmentOwnerID", "owner"),
        ]),
    }
}

/// How old phase 6's fresh notice is, in days: it is stamped this many days
/// before the clock the test runs on.
///
/// Both delete-old windows remove what is *older* than two weeks — `TMStamp <
/// NOW() - INTERVAL 2 WEEK` for the invites and `TMStamp < now - 14 * 24 * 60 *
/// 60` for the notices — so this number has to stay under 14. One day leaves 13
/// days of margin, and no run of the phase takes 13 days.
const FRESH_NOTICE_AGE_DAYS: u64 = 1;

/// Phase 6's fresh notice stamp: `FRESH_NOTICE_AGE_DAYS` before the clock this
/// test runs on, as the unsigned seconds the `int unsigned` column holds.
///
/// An absolute literal is fresh only while the wall clock stays inside the range
/// it assumed. `2000000000` is 2033-05-18, so from early June 2033 that row is
/// older than the two-week window and the phase's surviving-row assertions start
/// failing seven years after the row was written, with no change to the pin and
/// nothing in the tree to notice. Deriving the stamp is also what the assertions
/// mean: the plugin's invites window is `NOW() - INTERVAL 2 WEEK` in the
/// server's clock, its notices window binds `(uint)Util.UnixTimeSinceEpoch()`
/// minus the same interval, and this store's binds `SystemTime::now()` minus it,
/// all three on this host's clock. The old rows' literals (`2020-01-01
/// 00:00:00`, `2019-06-01 00:00:00`, `1700000000`, `1600000000`) need no such
/// care, because a clock that moves forward only makes them older.
fn fresh_notice_stamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the system clock is before the Unix epoch");
    now.as_secs()
        .saturating_sub(FRESH_NOTICE_AGE_DAYS.saturating_mul(24 * 60 * 60))
        .to_string()
}

fn ban(group_id: &str, principal_id: &str, ban_time: &str) -> BanData {
    BanData {
        group_id: uuid(group_id),
        principal_id: principal_id.to_string(),
        data: data_map(&[("BanTime", ban_time)]),
    }
}

/// A MySQL store, or `None` when `FERROAN_MYSQL_URL` is unset or empty, with
/// the reason printed.
///
/// Once the variable names a database, every way of not getting one fails the
/// test instead of printing a reason and passing. The sibling stores' helpers
/// do the same (`asset/xasset_tests.rs` 616-632 panics on a connect failure and
/// on a schema it does not have), and `docs/TESTING.md` says these run in
/// ordinary CI when the variable is set, so a CI database that is stopped, is
/// not MySQL or is not at `os_groups_Store` version 5 has to turn the round
/// trip red rather than let it report a store it never opened. The URL itself
/// is never printed: it carries credentials.
async fn open_mysql() -> Option<MysqlGroupsStore> {
    let Ok(url) = std::env::var("FERROAN_MYSQL_URL") else {
        eprintln!("FERROAN_MYSQL_URL is unset; the MySQL groups store was not run");
        return None;
    };
    if url.is_empty() {
        eprintln!("FERROAN_MYSQL_URL is empty; the MySQL groups store was not run");
        return None;
    }
    let pool = Pool::connect_sqlx_url(&url)
        .await
        .unwrap_or_else(|error| panic!("FERROAN_MYSQL_URL did not open: {error}"));
    if pool.backend() != Backend::Mysql {
        panic!("FERROAN_MYSQL_URL does not name a MySQL database");
    }
    if let Err(error) = pool.require_stores(&["os_groups_Store"]).await {
        panic!("the database is not at os_groups_Store version 5: {error}");
    }
    match MysqlGroupsStore::open(pool) {
        Ok(store) => Some(store),
        Err(error) => panic!("the MySQL groups store did not open: {error}"),
    }
}

/// The eight tables round trip: what this store writes, it reads back with the
/// renderings the pinned plugin answers. Each assertion names the column and
/// the literal, so a rendering that drifts fails here.
#[tokio::test]
async fn mysql_groups_store_round_trip() {
    let Some(store) = open_mysql().await else {
        return;
    };
    let _mysql = MYSQL.lock().await;
    store.wipe().await.expect("wipe");

    assert!(
        store
            .store_group(&group(G1, "Round Trip", "1"))
            .await
            .expect("store group")
    );
    let read = store
        .retrieve_group(uuid(G1))
        .await
        .expect("read")
        .expect("row");
    assert_eq!(read, group(G1, "Round Trip", "1"));

    // `Name` is utf8mb3_general_ci, so the lookup is case-insensitive where
    // the SQLite store's BINARY comparison is not.
    let cased = store
        .retrieve_group_by_name("rOuNd TrIp")
        .await
        .expect("cased name")
        .expect("cased row");
    assert_eq!(cased.group_id, uuid(G1), "a cased name answered");

    assert!(
        store
            .store_group(&group(G2, "Hidden", "0"))
            .await
            .expect("store group 2")
    );
    // `Location = ''` counts the listed and the unlisted alike.
    assert_eq!(store.groups_count().await.expect("count"), 2);

    let found = store.retrieve_groups("round").await.expect("search");
    assert_eq!(found.len(), 1, "search answered {found:?}");
    assert_eq!(found[0].group_id, uuid(G1));
    let none = store.retrieve_groups("hidden").await.expect("search 2");
    assert!(none.is_empty(), "an unlisted group answered {none:?}");
    // The empty pattern is `Get("ShowInList=1")`, so it answers the listed
    // groups only: `G2` is unlisted and `groups_count` counts it, but the
    // search does not. The two statements answer different sets, and the
    // cross-read compares each of them against the plugin.
    let every = store.retrieve_groups("").await.expect("search 3");
    assert_eq!(
        every.iter().map(|row| row.group_id).collect::<Vec<_>>(),
        vec![uuid(G1)],
        "an empty pattern answered {every:?}"
    );

    assert!(
        store
            .store_member(&member(G1, AGENT))
            .await
            .expect("store member")
    );
    assert_eq!(
        store
            .retrieve_member(uuid(G1), AGENT)
            .await
            .expect("member")
            .expect("row"),
        member(G1, AGENT)
    );
    assert_eq!(store.member_count(uuid(G1)).await.expect("member count"), 1);
    // `PrincipalID` is varchar, so its comparison is case-insensitive too, and
    // the value it answers keeps the stored spelling.
    let cased_member = store
        .retrieve_member(uuid(G1), "AGENT@GRID.TEST")
        .await
        .expect("cased principal")
        .expect("cased member");
    assert_eq!(cased_member.principal_id, AGENT);
    // `RetrieveMemberships` (118-121) is the same table read by principal, and
    // the membership written above is its whole answer. The cross-read compares
    // the plugin's `RetrieveMemberships` with what Rust wrote; this is the
    // port's own statement, whose column list and bind order nothing else
    // reads.
    assert_eq!(
        store
            .retrieve_memberships(AGENT)
            .await
            .expect("memberships"),
        vec![member(G1, AGENT)]
    );
    // `RetrieveMembers` (103-106) is the same table read by group. It is asked
    // here as well as after the deletes below, where the table is empty: an
    // assertion on an emptied table passes for a statement that bound the wrong
    // column, read the wrong table or always answered none.
    assert_eq!(
        store.retrieve_members(uuid(G1)).await.expect("members"),
        vec![member(G1, AGENT)]
    );

    assert!(
        store
            .store_role(&role(G1, R1, "18446744073709551615"))
            .await
            .expect("store role")
    );
    let read_role = store
        .retrieve_role(uuid(G1), uuid(R1))
        .await
        .expect("role")
        .expect("row");
    // `bigint unsigned` answers its own decimal; the SQLite store's saturating
    // `Int64` read answers 9223372036854775807 for the same value.
    assert_eq!(read_role.data["Powers"], "18446744073709551615");

    assert!(
        store
            .store_role_member(&role_member(G1, R1, AGENT))
            .await
            .expect("store role member")
    );
    assert_eq!(store.role_count(uuid(G1)).await.expect("role count"), 1);
    assert_eq!(
        store
            .retrieve_roles_members(uuid(G1))
            .await
            .expect("role members")
            .len(),
        1
    );
    assert_eq!(
        store
            .role_member_count(uuid(G1), uuid(R1))
            .await
            .expect("role member count"),
        1
    );
    // `RetrieveRoleMembers` (185-191) and `RetrieveMemberRoles` (193-199) are
    // the table's two filtered reads, and the role member written above is each
    // one's whole answer. Each binds two columns in one statement, so a swapped
    // pair, a wrong column or a wrong table answers none.
    assert_eq!(
        store
            .retrieve_role_members(uuid(G1), uuid(R1))
            .await
            .expect("role members"),
        vec![role_member(G1, R1, AGENT)]
    );
    assert_eq!(
        store
            .retrieve_member_roles(uuid(G1), AGENT)
            .await
            .expect("member roles"),
        vec![role_member(G1, R1, AGENT)]
    );
    // `RetrieveRoles` (157-161) is the role table read by group, and the role
    // written above is its whole answer — asked here for the reason the
    // memberships above give, and kept empty after the deletes below.
    assert_eq!(
        store.retrieve_roles(uuid(G1)).await.expect("roles"),
        vec![role(G1, R1, "18446744073709551615")]
    );

    let principal = PrincipalData {
        principal_id: AGENT.to_string(),
        active_group_id: uuid(G1),
    };
    assert!(
        store
            .store_principal(&principal)
            .await
            .expect("store principal")
    );
    assert_eq!(
        store
            .retrieve_principal(AGENT)
            .await
            .expect("principal")
            .expect("row"),
        principal
    );

    assert!(
        store
            .store_invitation(&invitation(INV1, G2, "2020-01-01 00:00:00"))
            .await
            .expect("store invitation")
    );
    let read_invite = store
        .retrieve_invitation(uuid(INV1))
        .await
        .expect("invitation")
        .expect("row");
    // The plugin answers this column through the current culture; the store
    // answers the stored text and the cross-read compares the instants.
    assert_eq!(read_invite.data["TMStamp"], "2020-01-01 00:00:00");
    // `RetrieveInvitation(groupID, principalID)` (275-284) is the pair lookup,
    // and the table's `UNIQUE (GroupID, PrincipalID)` keeps it to the row
    // written above. The same group with another principal answers none, which
    // is what proves the second column is bound: a statement that took the
    // group alone would answer this row for any principal.
    assert_eq!(
        store
            .retrieve_invitation_of(uuid(G2), OTHER)
            .await
            .expect("invitation of")
            .expect("row"),
        invitation(INV1, G2, "2020-01-01 00:00:00")
    );
    assert!(
        store
            .retrieve_invitation_of(uuid(G2), AGENT)
            .await
            .expect("other principal")
            .is_none(),
        "the pair lookup answered another principal's invite"
    );

    assert!(
        store
            .store_notice(&notice(G1, NOT1, "4294967295"))
            .await
            .expect("store notice")
    );
    let read_notice = store
        .retrieve_notice(uuid(NOT1))
        .await
        .expect("notice")
        .expect("row");
    // `int unsigned` answers its own decimal, up to 4294967295.
    assert_eq!(read_notice.data["TMStamp"], "4294967295");
    // `RetrieveNotices` (315-320) is the table read by group, and its answer
    // carries all eleven columns the row above was written with. The cross-read
    // compares the plugin's `RetrieveNotices` with what Rust wrote; this is the
    // port's own statement.
    assert_eq!(
        store.retrieve_notices(uuid(G1)).await.expect("notices"),
        vec![notice(G1, NOT1, "4294967295")]
    );

    assert!(
        store
            .store_ban(&ban(G1, BANNED, "2147483647"))
            .await
            .expect("store ban")
    );
    assert_eq!(
        store
            .retrieve_ban(uuid(G1), BANNED)
            .await
            .expect("ban")
            .expect("row"),
        ban(G1, BANNED, "2147483647")
    );
    // `RetrieveBans` (347) is the table read by group, and the ban written
    // above is its whole answer — asked here, before the deletes below remove
    // it. The cross-read compares the plugin's `RetrieveBans` with what Rust
    // wrote; this is the port's own statement.
    assert_eq!(
        store.retrieve_bans(uuid(G1)).await.expect("bans"),
        vec![ban(G1, BANNED, "2147483647")]
    );

    // The two combination lookups answer null, as the plugin's `TODO` does.
    assert!(
        store
            .retrieve_principal_group_membership(AGENT, uuid(G1))
            .await
            .expect("pgm")
            .is_none()
    );
    assert!(
        store
            .retrieve_principal_group_memberships(AGENT)
            .await
            .expect("pgms")
            .is_none()
    );

    // A missing id answers none, and a batch of none answers an empty array
    // without a statement.
    assert!(
        store
            .retrieve_group(uuid(MISSING))
            .await
            .expect("missing")
            .is_none()
    );
    assert!(
        store
            .retrieve_groups_by_id(&[])
            .await
            .expect("empty batch")
            .is_empty()
    );
    let batch = store
        .retrieve_groups_by_id(&[uuid(G1), uuid(G1), uuid(MISSING), uuid(G2)])
        .await
        .expect("batch");
    assert_eq!(batch.len(), 2, "batch answered {batch:?}");

    // Every delete answers whether the statement removed a row
    // (`MySQLGenericTableHandler.cs` 372, `ExecuteNonQuery(cmd) > 0`), so a
    // second delete of the same row and a delete of a row that is not there
    // both answer false. Each method is asked twice for this.
    assert!(
        store
            .delete_ban(uuid(G1), BANNED)
            .await
            .expect("delete ban")
    );
    assert!(
        !store
            .delete_ban(uuid(G1), BANNED)
            .await
            .expect("delete ban again"),
        "a second ban delete answered true"
    );
    assert!(
        !store
            .delete_ban(uuid(MISSING), BANNED)
            .await
            .expect("delete a missing ban"),
        "a delete of a missing row answered true"
    );
    assert!(
        store
            .delete_notice(uuid(NOT1))
            .await
            .expect("delete notice")
    );
    assert!(
        !store
            .delete_notice(uuid(NOT1))
            .await
            .expect("delete notice again"),
        "a second notice delete answered true"
    );
    assert!(
        store
            .delete_invite(uuid(INV1))
            .await
            .expect("delete invite")
    );
    assert!(
        !store
            .delete_invite(uuid(INV1))
            .await
            .expect("delete invite again"),
        "a second invite delete answered true"
    );
    assert!(
        store
            .delete_principal(AGENT)
            .await
            .expect("delete principal")
    );
    assert!(
        !store
            .delete_principal(AGENT)
            .await
            .expect("delete principal again"),
        "a second principal delete answered true"
    );
    // A second membership of the same group, so `DeleteMemberAllRoles` has a
    // row of its own to remove.
    assert!(
        store
            .store_role_member(&role_member(G1, R1, OTHER))
            .await
            .expect("store a second role member")
    );
    assert!(
        store
            .delete_member_all_roles(uuid(G1), OTHER)
            .await
            .expect("delete member all roles")
    );
    assert!(
        !store
            .delete_member_all_roles(uuid(G1), OTHER)
            .await
            .expect("delete member all roles again"),
        "a second member-all-roles delete answered true"
    );
    assert!(
        store
            .delete_role_member(&role_member(G1, R1, AGENT))
            .await
            .expect("delete role member")
    );
    assert!(
        !store
            .delete_role_member(&role_member(G1, R1, AGENT))
            .await
            .expect("delete role member again"),
        "a second role-member delete answered true"
    );
    assert!(
        store
            .delete_role(uuid(G1), uuid(R1))
            .await
            .expect("delete role")
    );
    assert!(
        !store
            .delete_role(uuid(G1), uuid(R1))
            .await
            .expect("delete role again"),
        "a second role delete answered true"
    );
    assert!(
        store
            .delete_member(uuid(G1), AGENT)
            .await
            .expect("delete member")
    );
    assert!(
        !store
            .delete_member(uuid(G1), AGENT)
            .await
            .expect("delete member again"),
        "a second member delete answered true"
    );
    assert!(store.delete_group(uuid(G2)).await.expect("delete group"));
    assert!(
        !store
            .delete_group(uuid(G2))
            .await
            .expect("delete group again"),
        "a second group delete answered true"
    );
    assert!(
        !store
            .delete_group(uuid(MISSING))
            .await
            .expect("delete a missing group"),
        "a delete of a missing group answered true"
    );
    // What is left is the one group and nothing else.
    assert_eq!(store.groups_count().await.expect("count"), 1);
    assert!(
        store
            .retrieve_members(uuid(G1))
            .await
            .expect("members")
            .is_empty()
    );
    assert!(
        store
            .retrieve_roles(uuid(G1))
            .await
            .expect("roles")
            .is_empty()
    );

    store.wipe().await.expect("wipe");
    store.close().await;
}

/// A realm that is not one identifier is refused before the pool is looked
/// at, and a pool that is not MySQL is refused: `MySQLGroupsData` speaks
/// MySQL only, and the SQLite store of `store.rs` is P1.10a's. Both refusals
/// run on a SQLite pool, so they need no database.
#[tokio::test]
async fn mysql_groups_store_refuses_a_bad_realm_and_a_other_backend() {
    let dir = ferroan_testkit::TempDir::new("ferroan-groups-mysql");
    for realm in ["", "os groups", "a;b", "a`b", "os--groups", &"A".repeat(65)] {
        let error = match MysqlGroupsStore::new(sqlite_pool(&dir).await, realm) {
            Ok(_) => panic!("realm {realm:?} was accepted"),
            Err(error) => error,
        };
        assert!(
            matches!(error, StoreError::Realm),
            "realm {realm:?} answered {error:?}"
        );
    }
    let error = match MysqlGroupsStore::new(sqlite_pool(&dir).await, "os_groups") {
        Ok(_) => panic!("a sqlite pool was accepted"),
        Err(error) => error,
    };
    assert!(
        matches!(error, StoreError::Backend("mysql")),
        "a sqlite pool answered {error:?}"
    );
}

// ------------------------------------------------------------ the read bounds

/// How many times a limit id has refused, read from the diagnostics counters.
/// The counters are process-global: `groups::tests`' private copy of this reads
/// the seven SQLite bound probes' refusals and these three read this store's,
/// against a database of their own. Those ten are the only tests in this binary
/// that move either id, and all ten hold `groups::tests::BOUNDS_SERIAL`, which
/// is why the three below take it after `MYSQL`. `tests/groups_fuzz.rs` is a
/// separate binary with its own counters and its own `PG_SERIAL`.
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

/// The bound probes' ids: `a33b` where `groups::tests`' own probes use `a577`,
/// and disjoint from every literal at the top of this file.
fn bound_id(n: u32) -> Uuid {
    uuid(&format!("00000000-0000-4000-8000-a33b{n:08x}"))
}

/// A derived table answering one row per `n` in `1..=10^places`, drawn from
/// five ten-row digit tables. MySQL's recursive CTE would need
/// `cte_max_recursion_depth` raised past its default of 1000, which is a
/// session setting the pool would have to apply to the connection that runs the
/// insert, and a probe that depends on one connection is a probe that depends
/// on the pool's scheduling.
fn sequence(places: usize) -> String {
    assert!(
        (1..=5).contains(&places),
        "five digit tables cover five places"
    );
    let mut tables = Vec::new();
    let mut terms = Vec::new();
    for (index, alias) in ['a', 'b', 'c', 'd', 'e']
        .into_iter()
        .take(places)
        .enumerate()
    {
        tables.push(format!(
            "(SELECT 0 d UNION ALL SELECT 1 UNION ALL SELECT 2 UNION ALL SELECT 3 UNION ALL \
             SELECT 4 UNION ALL SELECT 5 UNION ALL SELECT 6 UNION ALL SELECT 7 UNION ALL \
             SELECT 8 UNION ALL SELECT 9) {alias}"
        ));
        terms.push(format!(
            "{alias}.d * {}",
            10usize.pow(places as u32 - 1 - index as u32)
        ));
    }
    format!(
        "(SELECT {} + 1 AS n FROM {})",
        terms.join(" + "),
        tables.join(", ")
    )
}

/// A seeding pool over the database `FERROAN_MYSQL_URL` names, for the probes'
/// engine-side inserts: a hundred thousand separately bound inserts would cost
/// seconds of their own on every run, and a wide cell is the server's `REPEAT`
/// and not the client's string.
async fn seed_pool() -> sqlx::MySqlPool {
    let url = std::env::var("FERROAN_MYSQL_URL").expect("open_mysql already read it");
    let pool = Pool::connect_sqlx_url(&url)
        .await
        .expect("the seeding pool opens the database open_mysql opened");
    pool.mysql()
        .expect("the URL names a MySQL database")
        .clone()
}

/// The row bound on one read. The pin's
/// `MySQLGenericTableHandler.DoQueryWithConnection` (212-280 at Pin10
/// `7dbaf74dd6`) builds a `List<T>` at 214, loops `while (reader.Read())` at
/// 225 and `result.Add(row)` at 275, keeping every row a `select` matches with
/// every cell decoded, so a corrupt, foreign or restored `os_groups_Store`
/// database decides how much one read materialises. This store streams, admits
/// exactly `MAX_STORE_ROWS` rows and refuses the next on `groups.store-rows`.
///
/// It needs a database the run owns and may empty, and it empties and refills
/// the eight tables like its siblings: CI's own `mysql:8.4` service
/// (`.github/workflows/ci.yml` 95-99, the schema loaded at 151 and
/// `cargo xtask check` run at 155), or the throwaway container
/// `cargo xtask groups cross mysql` starts and removes, as `docs/TESTING.md`
/// says the MySQL groups tests do. It skips with a printed reason when
/// `FERROAN_MYSQL_URL` is unset, as this file's other MySQL tests do.
#[tokio::test]
async fn the_mysql_groups_store_refuses_a_read_past_the_row_bound() {
    let Some(store) = open_mysql().await else {
        return;
    };
    let _mysql = MYSQL.lock().await;
    // Then the counter mutex, which the seven SQLite bound probes in
    // `groups::tests` hold against the same two limit ids. See `BOUNDS_SERIAL`.
    let _bounds = super::tests::BOUNDS_SERIAL.lock().await;
    store.wipe().await.expect("wipe");
    let seed = seed_pool().await;
    let group = bound_id(1);
    sqlx::query(&format!(
        "INSERT INTO os_groups_membership (GroupID, PrincipalID, SelectedRoleID) \
         SELECT ?, CONCAT('q33b-row-', LPAD(n, 6, '0')), '' FROM {} seq",
        sequence(5)
    ))
    .bind(group.to_string())
    .execute(&seed)
    .await
    .expect("seed the cap memberships");

    // The admitted half: a read of exactly the cap answers and reports nothing,
    // which is the half of `docs/LIMITS.md`'s `groups.store-rows` no other
    // probe pins and the half that keeps the refusal below from coming from
    // inside the first row.
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    let rows = store
        .retrieve_members(group)
        .await
        .expect("a read at the cap is allowed");
    assert_eq!(rows.len(), MAX_STORE_ROWS);
    assert_eq!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS),
        before,
        "a read at the cap reports no refusal"
    );
    drop(rows);

    // One row past the cap: the read refuses, and the refusal is reported.
    sqlx::query(
        "INSERT INTO os_groups_membership (GroupID, PrincipalID, SelectedRoleID) \
         VALUES (?, 'q33b-row-overflow', '')",
    )
    .bind(group.to_string())
    .execute(&seed)
    .await
    .expect("seed the overflow member");
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    assert!(
        matches!(store.retrieve_members(group).await, Err(StoreError::Limit)),
        "a read one row past the cap refuses"
    );
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS) > before,
        "the row bound reports through groups.store-rows"
    );
    sqlx::query("DELETE FROM os_groups_membership")
        .execute(&seed)
        .await
        .expect("clear the probe's memberships");
}

/// The row bound across a batch read's *chunks*, which is the shape the finding
/// named: `RetrieveRolesOfGroups` cuts the deduplicated group ids at
/// `GroupsBatch.Size` (500) keys per statement
/// (`IGroupsData.cs` 182-188), so one logical read keeps more rows than any
/// single statement answers. Chunk one here keeps exactly `MAX_STORE_ROWS`
/// roles, 500 groups of 200, and the crossing chunk carries three more under
/// the 501st group. Without the carry into the chunk reads that chunk counts
/// only its own three rows and the read answers 100,003 of them.
///
/// The crossing chunk's rows are ordinary here, where the SQLite probe's carry a
/// character past the byte bound: MySQL's version 5 schema declares every role
/// text column a `varchar(255)`, so no role row can be a byte past the bound on
/// its own, and the refusal is the row bound alone.
#[tokio::test]
async fn the_mysql_groups_store_refuses_a_cross_chunk_batch_on_the_row_bound() {
    let Some(store) = open_mysql().await else {
        return;
    };
    let _mysql = MYSQL.lock().await;
    // Then the counter mutex, which the seven SQLite bound probes in
    // `groups::tests` hold against the same two limit ids. See `BOUNDS_SERIAL`.
    let _bounds = super::tests::BOUNDS_SERIAL.lock().await;
    store.wipe().await.expect("wipe");
    let seed = seed_pool().await;
    sqlx::query(&format!(
        "INSERT INTO os_groups_roles (GroupID, RoleID, Name, Description, Powers) \
         SELECT CONCAT('00000000-0000-4000-8000-a33b', LPAD(LOWER(HEX(FLOOR((n - 1) / 200) + 1)), 8, '0')), \
                CONCAT('00000000-0000-4000-8000-a33b', LPAD(n, 8, '0')), \
                CONCAT('q33b-xrow-', LPAD(n, 8, '0')), '', '8' \
         FROM {} seq",
        sequence(5)
    ))
    .execute(&seed)
    .await
    .expect("seed the cap roles");
    sqlx::query(
        "INSERT INTO os_groups_roles (GroupID, RoleID, Name, Description, Powers) \
         VALUES ('00000000-0000-4000-8000-a33b000001f5', '00000000-0000-4000-8000-a33b00900001', 'q33b-xrow-a', '', '8'), \
                ('00000000-0000-4000-8000-a33b000001f5', '00000000-0000-4000-8000-a33b00900002', 'q33b-xrow-b', '', '8'), \
                ('00000000-0000-4000-8000-a33b000001f5', '00000000-0000-4000-8000-a33b00900003', 'q33b-xrow-c', '', '8')",
    )
    .execute(&seed)
    .await
    .expect("seed the crossing roles");
    let ids: Vec<Uuid> = (1..=501u32).map(bound_id).collect();

    // The admitted half: the first 500 ids are exactly one chunk keeping the
    // cap's worth of rows.
    let rows_before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    let bytes_before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    let admitted = store
        .retrieve_roles_of_groups(&ids[..BATCH_SIZE])
        .await
        .expect("a batch keeping exactly the cap is admitted");
    assert_eq!(admitted.len(), MAX_STORE_ROWS);
    assert_eq!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS),
        rows_before,
        "a batch at the cap reports no row refusal"
    );
    assert_eq!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES),
        bytes_before,
        "a batch at the cap reports no byte refusal"
    );
    drop(admitted);

    // The refusal half: the 501st id adds the crossing chunk, whose first row
    // is past the cap across the chunks before it.
    let rows_before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    assert!(
        matches!(
            store.retrieve_roles_of_groups(&ids).await,
            Err(StoreError::Limit)
        ),
        "the batch's carried row count refuses the crossing chunk"
    );
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS) > rows_before,
        "the carried row count reports through groups.store-rows"
    );
    sqlx::query("DELETE FROM os_groups_roles")
        .execute(&seed)
        .await
        .expect("clear the probe's roles");
}

/// The byte bound, on the shape MySQL's own schema makes reachable. Every text
/// cell of the version 5 tables is bounded by its declaration — a `varchar(255)`
/// or a `text`, the last at 65,535 bytes — so no single row can carry a cell
/// past `MAX_STORE_ROW_BYTES` through a statement the server accepts:
/// `REPEAT('0', 67108865)` answers NULL and the insert answers error 1301,
/// "Result of repeat() was larger than max_allowed_packet (67108864)", measured
/// on a `mysql:8.4` container at the schema `fixtures/db/mysql/schema.sql`
/// loads. The reachable refusal is the running total, which this probe drives
/// with 1,030 groups each carrying a `Charter` at the column's maximum.
///
/// The admitted half comes first for the same reason as the row probe's: one
/// whole chunk of 500 keeps 32,775,000 bytes and answers, so the refusal below
/// cannot come from inside the first chunk. The full read then carries that
/// total into the second chunk, which stays under it at 65,550,000, and into the
/// third, whose rows pass it — so the refusal is the carry and not one chunk's
/// own text. A row under the bound keeps its own cell, which is what the
/// projection's `CASE WHEN` guard must not do to a kept row.
#[tokio::test]
async fn the_mysql_groups_store_refuses_a_read_past_the_byte_bound() {
    let Some(store) = open_mysql().await else {
        return;
    };
    let _mysql = MYSQL.lock().await;
    // Then the counter mutex, which the seven SQLite bound probes in
    // `groups::tests` hold against the same two limit ids. See `BOUNDS_SERIAL`.
    let _bounds = super::tests::BOUNDS_SERIAL.lock().await;
    store.wipe().await.expect("wipe");
    let seed = seed_pool().await;
    // The arithmetic the probe rests on, stated rather than assumed. The `text`
    // column holds 65,535 bytes at most and the name adds the fifteen of
    // `q33b-wide-00000`, so a row's own measured text is far under the bound —
    // no refusal below can come from a row on its own — while `ROWS` of them are
    // over it, so one must come from the total. Both halves are assertions and
    // not comments, because a seed sized from a constant that no longer matches
    // the bound would otherwise report a refusal for the wrong reason.
    const CELL: i64 = 65_535;
    const ROWS: i64 = 1_030;
    let per_row = CELL + "q33b-wide-00000".len() as i64;
    assert!(
        per_row < MAX_STORE_ROW_BYTES as i64,
        "one row's own text is {per_row} bytes and must be under the bound"
    );
    assert!(
        ROWS * per_row > MAX_STORE_ROW_BYTES as i64,
        "{ROWS} rows of {per_row} bytes must be over the bound"
    );
    assert!(
        BATCH_SIZE as i64 * per_row < MAX_STORE_ROW_BYTES as i64,
        "one whole chunk must be under the bound"
    );
    assert!(
        2 * BATCH_SIZE as i64 * per_row < MAX_STORE_ROW_BYTES as i64,
        "two whole chunks must be under the bound, so the crossing chunk is the third"
    );
    sqlx::query(&format!(
        "INSERT INTO os_groups_groups (GroupID, Location, Name, Charter, ShowInList) \
         SELECT CONCAT('00000000-0000-4000-8000-a33b', LPAD(LOWER(HEX(n)), 8, '0')), '', \
                CONCAT('q33b-wide-', LPAD(n, 5, '0')), REPEAT('0', {CELL}), 1 \
         FROM (SELECT n FROM {} seq WHERE n <= {ROWS}) picked",
        sequence(4)
    ))
    .execute(&seed)
    .await
    .expect("seed the wide groups");

    // A row under the bound keeps its own cell.
    let plain = bound_id(2000);
    sqlx::query(
        "INSERT INTO os_groups_groups (GroupID, Location, Name, Charter, ShowInList) \
         VALUES (?, '', 'q33b-plain', 'the charter', 1)",
    )
    .bind(plain.to_string())
    .execute(&seed)
    .await
    .expect("seed the plain group");
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    let kept = store
        .retrieve_group(plain)
        .await
        .expect("a row under the bound reads")
        .expect("the row is found");
    assert_eq!(
        kept.data.get("Charter").map(String::len),
        Some("the charter".len()),
        "the row under the bound keeps its own cell"
    );
    assert_eq!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES),
        before,
        "a row under the bound reports no refusal"
    );

    // The running total of one read.
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(
        matches!(
            store.retrieve_groups("q33b-wide").await,
            Err(StoreError::Limit)
        ),
        "the running total refuses the read"
    );
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "the running total reports through groups.store-row-bytes"
    );

    // The carried total across a batch read's chunks.
    let ids: Vec<Uuid> = (1..=ROWS as u32).map(bound_id).collect();
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    let admitted = store
        .retrieve_groups_by_id(&ids[..BATCH_SIZE])
        .await
        .expect("one chunk under the byte bound is admitted");
    assert_eq!(admitted.len(), BATCH_SIZE);
    assert_eq!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES),
        before,
        "a chunk under the byte bound reports no refusal"
    );
    drop(admitted);
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(
        matches!(
            store.retrieve_groups_by_id(&ids).await,
            Err(StoreError::Limit)
        ),
        "the batch's carried text total refuses past the byte bound"
    );
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "the carried total reports through groups.store-row-bytes"
    );
    sqlx::query("DELETE FROM os_groups_groups")
        .execute(&seed)
        .await
        .expect("clear the probe's groups");
}

/// A pool over a copy of `fixtures/db/sqlite/os_groups_Store.db`. The refusals
/// above never reach a statement, so the version-2 fixture only has to open;
/// `open_sqlite_file` checks it against `expected.rs`, which is the point.
async fn sqlite_pool(dir: &ferroan_testkit::TempDir) -> Pool {
    let path = dir.path().join("os_groups_Store.db");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/db/sqlite/os_groups_Store.db"),
        &path,
    )
    .expect("copy fixture");
    ferroan_db::open_sqlite_file(&path, &["os_groups_Store"])
        .await
        .expect("sqlite pool")
}

// ------------------------------------------------------------------ the cross-read

/// The pinned `MySQLGroupsData` reads the rows this store wrote, then writes
/// rows this store reads, over all eight `os_groups_*` tables.
#[tokio::test]
async fn mysql_groups_plugins_cross_read() {
    // `FERROAN_GROUPS_CROSS=1` is `cargo xtask groups cross mysql`'s, and that
    // task sets the other three as well. Once it is set, a missing oracle,
    // connection string or database is a failure and not a skip: `cargo test
    // <filter>` exits 0 when no test matches the filter, and this test returns
    // 0 when it skips, so a skip here would let the task report SUCCESS
    // without comparing one row against the pinned `MySQLGroupsData`. Without
    // the variable the cross-read is not being asked for and skips as before.
    let cross = std::env::var("FERROAN_GROUPS_CROSS").ok().as_deref() == Some("1");
    let oracle = match std::env::var("FERROAN_GROUPS_ORACLE") {
        Ok(value) if !value.is_empty() => value,
        _ if cross => {
            panic!("FERROAN_GROUPS_CROSS is set but FERROAN_GROUPS_ORACLE is not")
        }
        _ => {
            eprintln!("FERROAN_GROUPS_ORACLE is unset; the MySQL groups cross-read was not run");
            return;
        }
    };
    let ado = match std::env::var("FERROAN_GROUPS_ADO_MYSQL") {
        Ok(value) if !value.is_empty() => value,
        _ if cross => {
            panic!("FERROAN_GROUPS_CROSS is set but FERROAN_GROUPS_ADO_MYSQL is not")
        }
        _ => {
            eprintln!("FERROAN_GROUPS_ADO_MYSQL is unset; the MySQL groups cross-read was not run");
            return;
        }
    };
    let Some(store) = open_mysql().await else {
        if cross {
            panic!(
                "FERROAN_GROUPS_CROSS is set but FERROAN_MYSQL_URL names no database; a \
                 database that will not open fails in `open_mysql` instead"
            );
        }
        eprintln!("FERROAN_MYSQL_URL names no database; the MySQL groups cross-read was not run");
        return;
    };

    let _mysql = MYSQL.lock().await;
    store.wipe().await.expect("wipe");
    let base = write_base(&store).await;

    // Phase 1: the pinned plugin reads every table's rows this store wrote.
    store.close().await;
    cross_csharp_reads_rust(&oracle, &ado, &base);

    // Phase 2: the plugin writes; this store reads what it wrote.
    let store = open_mysql().await.expect("reopen");
    cross_csharp_writes(&oracle, &ado, &store).await;

    // Phase 3: the search answers the same rows on both sides, over the
    // characters TB52's fix bound and escaped.
    cross_search(&oracle, &ado, &store).await;

    // Phase 4: the batch boundary at GroupsBatch.Size, both directions.
    cross_batch(&oracle, &ado, &store).await;

    // Phase 5: deletes on both sides leave the same rows.
    cross_deletes(&oracle, &ado, &store).await;

    // Phase 6: both delete-old windows, run on both sides.
    cross_delete_old(&oracle, &ado, &store).await;

    // Phase 7: the integer columns answer the plugin's own decimals.
    cross_integer_columns(&oracle, &ado, &store).await;

    // Phase 8: where the plugin throws or swallows a refusal, this store
    // refuses, and the row is untouched afterwards.
    cross_refusals(&oracle, &ado, &store).await;

    store.wipe().await.expect("wipe");
    store.close().await;
}

/// What Rust wrote in phase 1.
struct Base {
    groups: Vec<GroupData>,
    members: Vec<MembershipData>,
    roles: Vec<RoleData>,
    role_members: Vec<RoleMembershipData>,
    principals: Vec<PrincipalData>,
    invitations: Vec<InvitationData>,
    notices: Vec<NoticeData>,
    bans: Vec<BanData>,
}

async fn write_base(store: &MysqlGroupsStore) -> Base {
    // The names carry the characters the search has to escape, the case and
    // accent folds the collation makes, and a backslash the `!` escape leaves
    // literal.
    let groups = vec![
        group(G1, "50%_off deal", "1"),
        group(G2, "Bang! Here", "1"),
        group(G3, "CAFÉ group", "1"),
        group(G4, "back\\slash", "1"),
    ];
    for item in &groups {
        assert!(store.store_group(item).await.expect("store group"));
    }
    let members = vec![member(G1, AGENT)];
    for item in &members {
        assert!(store.store_member(item).await.expect("store member"));
    }

    let roles = vec![
        role(G1, R1, "0"),
        role(G1, R2, "9223372036854775808"),
        role(G2, R3, "18446744073709551615"),
    ];
    for item in &roles {
        assert!(store.store_role(item).await.expect("store role"));
    }

    let role_members = vec![
        role_member(G1, R1, AGENT),
        role_member(G1, R2, OTHER),
        role_member(G2, R3, OTHER),
    ];
    for item in &role_members {
        assert!(
            store
                .store_role_member(item)
                .await
                .expect("store role member")
        );
    }

    let principals = vec![
        PrincipalData {
            principal_id: AGENT.to_string(),
            active_group_id: uuid(G1),
        },
        PrincipalData {
            principal_id: OTHER.to_string(),
            active_group_id: uuid(G2),
        },
    ];
    for item in &principals {
        assert!(store.store_principal(item).await.expect("store principal"));
    }

    // One invite stamped in 2020 and one left to the column's default, so
    // `DeleteOldInvites` keeps only the second.
    let mut invitations = vec![
        invitation(INV1, G3, "2020-01-01 00:00:00"),
        invitation(INV2, G4, ""),
    ];
    for item in &invitations {
        assert!(
            store
                .store_invitation(item)
                .await
                .expect("store invitation")
        );
    }
    // The second invite's stamp is the column's `CURRENT_TIMESTAMP` default, so
    // the value in the row is the server's and the test does not know it. Carry
    // what the store reads back, while the store is still open, so phase 1 has a
    // stored instant to compare the plugin's rendering with instead of stopping
    // at "answered something".
    let stored_invite = store
        .retrieve_invitation(uuid(INV2))
        .await
        .expect("stored invite")
        .expect("stored row");
    invitations[1].data = stored_invite.data;

    let notices = vec![
        notice(G1, NOT1, "1700000000"),
        notice(G2, NOT2, "2000000000"),
    ];
    for item in &notices {
        assert!(store.store_notice(item).await.expect("store notice"));
    }

    let bans = vec![ban(G1, BANNED, "2147483647"), ban(G2, BANNED2, "0")];
    for item in &bans {
        assert!(store.store_ban(item).await.expect("store ban"));
    }

    Base {
        groups,
        members,
        roles,
        role_members,
        principals,
        invitations,
        notices,
        bans,
    }
}

/// Phase 1: the plugin reads the rows Rust wrote.
fn cross_csharp_reads_rust(oracle: &str, ado: &str, base: &Base) {
    for expected in &base.groups {
        let got = csharp(
            oracle,
            ado,
            "retrieve-group",
            json!({"group_id": expected.group_id.to_string()}),
        );
        assert_eq!(parse_group(&got, "group"), Some(expected.clone()));
    }
    let got = csharp(oracle, ado, "retrieve-group", json!({"group_id": MISSING}));
    assert!(got["group"].is_null(), "a missing group answered {got}");

    // The name lookup folds case and accents, because `Name` is
    // utf8mb3_general_ci. The SQLite store's BINARY comparison answers none of
    // these but the exact spelling.
    for name in [
        "50%_OFF DEAL",
        "50%_off deal",
        "bANG! hERE",
        "café GROUP",
        "CAFE group",
        "BACK\\SLASH",
    ] {
        let got = csharp(oracle, ado, "retrieve-group-name", json!({"name": name}));
        assert!(
            parse_group(&got, "group").is_some(),
            "the name {name:?} answered {got}"
        );
    }
    let got = csharp(
        oracle,
        ado,
        "retrieve-group-name",
        json!({"name": "no such group"}),
    );
    assert!(got["group"].is_null(), "an absent name answered {got}");

    let got = csharp(oracle, ado, "groups-count", json!({}));
    assert_eq!(got["count"], 4, "groups-count answered {got}");

    for expected in &base.members {
        let got = csharp(
            oracle,
            ado,
            "retrieve-member",
            json!({
                "group_id": expected.group_id.to_string(),
                "principal_id": expected.principal_id
            }),
        );
        assert_eq!(parse_member(&got, "member"), Some(expected.clone()));
    }
    // `PrincipalID` is varchar in latin1, so its comparison folds case too.
    let got = csharp(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G1, "principal_id": "AGENT@GRID.TEST"}),
    );
    assert!(!got["member"].is_null(), "a cased principal answered {got}");
    let got = csharp(oracle, ado, "retrieve-members", json!({"group_id": G1}));
    assert_eq!(parse_members(&got, "members"), base.members);
    let got = csharp(
        oracle,
        ado,
        "retrieve-memberships",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(parse_members(&got, "memberships"), base.members);
    let got = csharp(oracle, ado, "member-count", json!({"group_id": G1}));
    assert_eq!(got["count"], 1, "member-count answered {got}");

    for expected in &base.roles {
        let got = csharp(
            oracle,
            ado,
            "retrieve-role",
            json!({
                "group_id": expected.group_id.to_string(),
                "role_id": expected.role_id.to_string()
            }),
        );
        assert_eq!(parse_role(&got, "role"), Some(expected.clone()));
    }
    let got = csharp(oracle, ado, "retrieve-roles", json!({"group_id": G1}));
    assert_eq!(
        parse_roles(&got, "roles"),
        vec![base.roles[0].clone(), base.roles[1].clone()]
    );
    let got = csharp(oracle, ado, "role-count", json!({"group_id": G1}));
    assert_eq!(got["count"], 2, "role-count answered {got}");

    let got = csharp(
        oracle,
        ado,
        "retrieve-roles-members",
        json!({"group_id": G1}),
    );
    assert_eq!(
        parse_role_members(&got, "roles"),
        vec![base.role_members[0].clone(), base.role_members[1].clone()]
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-role-members",
        json!({"group_id": G2, "role_id": R3.to_string()}),
    );
    assert_eq!(
        parse_role_members(&got, "roles"),
        vec![base.role_members[2].clone()]
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-member-roles",
        json!({"group_id": G1, "principal_id": AGENT}),
    );
    assert_eq!(
        parse_role_members(&got, "roles"),
        vec![base.role_members[0].clone()]
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-role-member",
        json!({"group_id": G1, "role_id": R1.to_string(), "principal_id": AGENT}),
    );
    assert_eq!(
        parse_role_member(&got, "role"),
        Some(base.role_members[0].clone())
    );
    let got = csharp(
        oracle,
        ado,
        "role-member-count",
        json!({"group_id": G1, "role_id": R1.to_string()}),
    );
    assert_eq!(got["count"], 1, "role-member-count answered {got}");

    for expected in &base.principals {
        let got = csharp(
            oracle,
            ado,
            "retrieve-principal",
            json!({"principal_id": expected.principal_id}),
        );
        assert_eq!(parse_principal(&got, "principal"), Some(expected.clone()));
    }

    for expected in &base.invitations {
        let got = csharp(
            oracle,
            ado,
            "retrieve-invitation",
            json!({"invite_id": expected.invite_id.to_string()}),
        );
        let found = parse_invitation(&got, "invitation")
            .unwrap_or_else(|| panic!("the invite {} answered {got}", expected.invite_id));
        assert_eq!(found.invite_id, expected.invite_id);
        assert_eq!(found.group_id, expected.group_id);
        assert_eq!(found.role_id, expected.role_id);
        assert_eq!(found.principal_id, expected.principal_id);
        if expected.data.is_empty() {
            // An invite whose stored stamp the base does not carry. There is no
            // instant to compare with below and indexing the empty map would
            // panic, so all this branch can say is that the column's default
            // reached the plugin's rendering. The base's default-stamped invite
            // carries the stamp `write_base` read back, so it is compared below
            // like any other.
            assert!(
                !found.data["TMStamp"].is_empty(),
                "the default stamp answered nothing"
            );
            continue;
        }
        // `instant` answers `None` for a rendering it cannot parse, so
        // comparing two of them would pass when both sides were unparsable
        // and the comparison would prove nothing about the stamp. The
        // expected side is the stamp this test wrote, so requiring it to
        // parse first adds nothing the data does not already satisfy, and
        // it turns a `None` on the found side into a failure.
        let expected_instant = instant(&expected.data["TMStamp"]);
        assert!(
            expected_instant.is_some(),
            "the stamp this test wrote does not parse: {}",
            expected.data["TMStamp"]
        );
        assert_eq!(
            instant(&found.data["TMStamp"]),
            expected_instant,
            "the invite stamp answered {} and {}",
            found.data["TMStamp"],
            expected.data["TMStamp"]
        );
    }
    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation-of",
        json!({"group_id": G3, "principal_id": OTHER}),
    );
    assert!(
        !got["invitation"].is_null(),
        "the group and principal invite answered {got}"
    );

    for expected in &base.notices {
        let got = csharp(
            oracle,
            ado,
            "retrieve-notice",
            json!({"notice_id": expected.notice_id.to_string()}),
        );
        assert_eq!(parse_notice(&got, "notice"), Some(expected.clone()));
    }
    let got = csharp(oracle, ado, "retrieve-notices", json!({"group_id": G1}));
    assert_eq!(
        parse_notices(&got, "notices"),
        vec![base.notices[0].clone()]
    );

    for expected in &base.bans {
        let got = csharp(
            oracle,
            ado,
            "retrieve-bans",
            json!({"group_id": expected.group_id.to_string()}),
        );
        assert!(
            parse_bans(&got, "bans").contains(expected),
            "the ban {expected:?} answered {got}"
        );
        let got = csharp(
            oracle,
            ado,
            "retrieve-ban",
            json!({
                "group_id": expected.group_id.to_string(),
                "principal_id": expected.principal_id
            }),
        );
        assert_eq!(parse_ban(&got, "ban"), Some(expected.clone()));
    }

    // The two combination lookups answer null, as the plugin's `TODO` does.
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal-group-membership",
        json!({"principal_id": AGENT, "group_id": G1}),
    );
    assert!(got["membership"].is_null(), "the membership answered {got}");
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal-group-memberships",
        json!({"principal_id": AGENT}),
    );
    assert!(
        got["memberships"].is_null(),
        "the memberships answered {got}"
    );
}

/// Phase 2: the plugin writes; this store reads what it wrote. Each row the
/// plugin stores is compared field by field, so a value the plugin normalises
/// and this store does not fails here.
async fn cross_csharp_writes(oracle: &str, ado: &str, store: &MysqlGroupsStore) {
    let written = group("00000000-0000-4000-8000-000000004001", "Plugin Group", "1");
    let stored = csharp(
        oracle,
        ado,
        "store-group",
        json!({"group_id": written.group_id.to_string(), "data": written.data}),
    );
    assert_eq!(stored["stored"], true, "store-group answered {stored}");
    assert_eq!(
        store
            .retrieve_group(uuid("00000000-0000-4000-8000-000000004001"))
            .await
            .expect("read"),
        Some(written)
    );

    // The plugin writes `UUID.ToString()`, so an uppercase id in the request is
    // stored lowercase and both sides answer the same id. The `char(36)` `Data`
    // columns answer the lowercase dashed form of the `Guid` too.
    let upper = csharp(
        oracle,
        ado,
        "store-group",
        json!({
            "group_id": "AAAAAAAA-BBBB-4CCC-8DDD-EEEEFFFF0002",
            "data": {
                "Location": "", "Name": "Upper Spelling", "Charter": "c",
                "InsigniaID": "AAAAAAAA-BBBB-4CCC-8DDD-EEEEFFFF0011",
                "FounderID": FOUNDER, "MembershipFee": "1", "OpenEnrollment": "",
                "ShowInList": "1", "AllowPublish": "0", "MaturePublish": "0",
                "OwnerRoleID": "AAAAAAAA-BBBB-4CCC-8DDD-EEEEFFFF0012"
            }
        }),
    );
    assert_eq!(upper["stored"], true, "store-group answered {upper}");
    let read = store
        .retrieve_group(uuid("aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0002"))
        .await
        .expect("read upper")
        .expect("the upper row");
    assert_eq!(read.group_id, uuid("aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0002"));
    assert_eq!(
        read.data["InsigniaID"],
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0011"
    );
    assert_eq!(
        read.data["OwnerRoleID"],
        "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0012"
    );
    let plugin = csharp(
        oracle,
        ado,
        "retrieve-group",
        json!({"group_id": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0002"}),
    );
    assert_eq!(parse_group(&plugin, "group"), Some(read));

    let member = member("00000000-0000-4000-8000-000000004001", "plugin@grid.test");
    let stored = csharp(
        oracle,
        ado,
        "store-member",
        json!({
            "group_id": member.group_id.to_string(),
            "principal_id": member.principal_id,
            "data": member.data
        }),
    );
    assert_eq!(stored["stored"], true, "store-member answered {stored}");
    assert_eq!(
        store
            .retrieve_member(member.group_id, "plugin@grid.test")
            .await
            .expect("read member"),
        Some(member)
    );

    let role = role(
        "00000000-0000-4000-8000-000000004001",
        R2,
        "9223372036854775807",
    );
    let stored = csharp(
        oracle,
        ado,
        "store-role",
        json!({
            "group_id": role.group_id.to_string(),
            "role_id": role.role_id.to_string(),
            "data": role.data
        }),
    );
    assert_eq!(stored["stored"], true, "store-role answered {stored}");
    assert_eq!(
        store
            .retrieve_role(role.group_id, role.role_id)
            .await
            .expect("read role"),
        Some(role)
    );

    let role_member = role_member(
        "00000000-0000-4000-8000-000000004001",
        R2,
        "plugin@grid.test",
    );
    let stored = csharp(
        oracle,
        ado,
        "store-role-member",
        json!({
            "group_id": role_member.group_id.to_string(),
            "role_id": role_member.role_id.to_string(),
            "principal_id": role_member.principal_id
        }),
    );
    assert_eq!(
        stored["stored"], true,
        "store-role-member answered {stored}"
    );
    assert_eq!(
        store
            .retrieve_role_member(
                role_member.group_id,
                role_member.role_id,
                "plugin@grid.test"
            )
            .await
            .expect("read role member"),
        Some(role_member)
    );

    let principal = PrincipalData {
        principal_id: "plugin@grid.test".to_string(),
        active_group_id: uuid("00000000-0000-4000-8000-000000004001"),
    };
    let stored = csharp(
        oracle,
        ado,
        "store-principal",
        json!({"principal_id": principal.principal_id, "active_group_id": principal.active_group_id.to_string()}),
    );
    assert_eq!(stored["stored"], true, "store-principal answered {stored}");
    assert_eq!(
        store
            .retrieve_principal("plugin@grid.test")
            .await
            .expect("read principal"),
        Some(principal)
    );

    let notice = notice("00000000-0000-4000-8000-000000004001", R1, "1800000000");
    let stored = csharp(
        oracle,
        ado,
        "store-notice",
        json!({
            "group_id": notice.group_id.to_string(),
            "notice_id": notice.notice_id.to_string(),
            "data": notice.data
        }),
    );
    assert_eq!(stored["stored"], true, "store-notice answered {stored}");
    assert_eq!(
        store
            .retrieve_notice(notice.notice_id)
            .await
            .expect("read notice"),
        Some(notice)
    );

    let ban = ban(
        "00000000-0000-4000-8000-000000004001",
        "pluginban@grid.test",
        "1700000000",
    );
    let stored = csharp(
        oracle,
        ado,
        "store-ban",
        json!({
            "group_id": ban.group_id.to_string(),
            "principal_id": ban.principal_id,
            "data": ban.data
        }),
    );
    assert_eq!(stored["stored"], true, "store-ban answered {stored}");
    assert_eq!(
        store
            .retrieve_ban(ban.group_id, "pluginban@grid.test")
            .await
            .expect("read ban"),
        Some(ban)
    );
}

/// Phase 3: the search answers the same rows on both sides. The patterns are
/// the characters TB52's fix bound and escaped (`SqlLike.Escape` is `!`, where
/// the SQLite and PostgreSQL stores use `\`), the case and accent folds the
/// `utf8mb3_general_ci` collation makes, and a text that would end a statement
/// if it reached the SQL text.
async fn cross_search(oracle: &str, ado: &str, store: &MysqlGroupsStore) {
    // An unlisted group whose name five of the patterns below match.
    // `SearchListed` says `ShowInList=1 AND Name LIKE ?pattern ESCAPE '!'` and
    // the empty pattern is `Get("ShowInList=1")`, so a store that dropped the
    // clause answers it on both paths while the plugin does not. Every other
    // group this cross-read stores is listed, so without this row the clause is
    // never exercised and a store that dropped it would still match the plugin
    // on all 24 patterns. The comparison below is what excludes it: `""`, `%`,
    // `%%`, `off`, `OFF` and `Off` all match its name, and `""` takes the
    // `Get("ShowInList=1")` path rather than the `LIKE` one.
    let hidden = group(G5, "unlisted off", "0");
    assert!(
        store
            .store_group(&hidden)
            .await
            .expect("store unlisted group")
    );
    const PATTERNS: [&str; 24] = [
        "",
        "%",
        "_",
        "!",
        "\\",
        "50%",
        "50%_off",
        "off",
        "OFF",
        "Off",
        "bang!",
        "bang",
        "CAFÉ",
        "cafe",
        "café",
        "CAFE",
        "back\\slash",
        "back\\\\slash",
        "slash",
        "%_!\\",
        "x' OR '1'='1",
        "' OR '1'='1",
        "nope",
        "%%",
    ];
    for pattern in PATTERNS {
        let expected = store
            .retrieve_groups(pattern)
            .await
            .unwrap_or_else(|error| panic!("the search for {pattern:?} failed: {error}"));
        let got = csharp(oracle, ado, "retrieve-groups", json!({"pattern": pattern}));
        let plugin = parse_groups(&got, "groups");
        assert_eq!(
            plugin, expected,
            "the search for {pattern:?} answered {plugin:?} and {:?}",
            expected
        );
    }
    // The bound text never reaches the statement. A pattern that is a whole
    // `WHERE` clause answers nothing on either side, and the unlisted group
    // stays out of every one of them; an implementation that put the text in
    // the statement would answer every listed row here.
    for pattern in ["' OR '1'='1", "x' OR '1'='1", "%' OR 1=1 -- "] {
        let expected = store
            .retrieve_groups(pattern)
            .await
            .unwrap_or_else(|error| panic!("the search for {pattern:?} failed: {error}"));
        assert!(
            expected.is_empty(),
            "the search for {pattern:?} answered {expected:?}"
        );
        let got = csharp(oracle, ado, "retrieve-groups", json!({"pattern": pattern}));
        assert!(
            parse_groups(&got, "groups").is_empty(),
            "the plugin answered the injected search {pattern:?}: {got}"
        );
    }
}

/// Phase 4: the batch boundary at `GroupsBatch.Size`, both directions, with a
/// duplicate so the deduplication is observable.
async fn cross_batch(oracle: &str, ado: &str, store: &MysqlGroupsStore) {
    // 504 entries, 503 distinct: 498 ids that exist nowhere, then the missing
    // one, then the four stored groups and a repeat of the first. The ids are
    // in first-occurrence order, so `Distinct` keeps that order and
    // `Chunk(GroupsBatch.Size)` (500) splits it into 500 and 3: `G1` is the
    // first chunk's last id and `G2`, `G3` and `G4` are the second chunk's.
    // The phase proves the deduplication and the chunking, and not the
    // statement count. The four stored groups sit past the first 500 keys, so
    // an implementation that reads only the first chunk, or that takes the
    // first `BATCH_SIZE` ids and drops the rest, answers `[G1]`; and the
    // repeated `G1` is the 504th key, so one that drops `Distinct` answers `G1`
    // twice out of the second chunk. Mutating `chunks(BATCH_SIZE)` to
    // `chunks(BATCH_SIZE).take(1)`, and pushing every id past the `HashSet`,
    // are each red here on "the batch answered different groups". What is not
    // observable, and is not claimed, is that the lookup issued two statements
    // rather than one: `IN` over 503 disjoint keys answers the same four rows
    // either way, and nothing a query can see counts statements. The order
    // `Distinct` keeps is not compared either, because both sides are sorted by
    // group id below, so first-occurrence order is the pin's and is not proved
    // here. `docs/found/Q33b.md` records this.
    let mut batch: Vec<Uuid> = Vec::with_capacity(504);
    for index in 0..498u32 {
        batch.push(uuid(&format!("00000000-0000-4000-9000-{:012}", index)));
    }
    batch.push(uuid(MISSING));
    batch.push(uuid(G1));
    batch.push(uuid(G2));
    batch.push(uuid(G3));
    batch.push(uuid(G4));
    batch.push(uuid(G1));
    assert_eq!(batch.len(), 504);
    let distinct: std::collections::BTreeSet<Uuid> = batch.iter().copied().collect();
    assert_eq!(distinct.len(), 503, "the batch was not distinct as planned");

    let expected = store
        .retrieve_groups_by_id(&batch)
        .await
        .expect("the rust batch");
    let got = csharp(
        oracle,
        ado,
        "retrieve-groups-by-id",
        json!({"group_ids": batch.iter().map(Uuid::to_string).collect::<Vec<_>>()}),
    );
    let mut plugin = parse_groups(&got, "groups");
    let mut rust = expected;
    plugin.sort_by_key(|row| row.group_id);
    rust.sort_by_key(|row| row.group_id);
    assert_eq!(plugin, rust, "the batch answered different groups");
    let found: Vec<Uuid> = rust.iter().map(|row| row.group_id).collect();
    assert_eq!(
        found,
        vec![uuid(G1), uuid(G2), uuid(G3), uuid(G4)],
        "the batch answered {found:?}"
    );

    let expected_roles = store
        .retrieve_roles_of_groups(&batch)
        .await
        .expect("the rust roles");
    let got = csharp(
        oracle,
        ado,
        "retrieve-roles-of-groups",
        json!({"group_ids": batch.iter().map(Uuid::to_string).collect::<Vec<_>>()}),
    );
    let mut plugin_roles = parse_roles(&got, "roles");
    let mut rust_roles = expected_roles;
    for rows in [&mut plugin_roles, &mut rust_roles] {
        rows.sort_by_key(|row| (row.group_id, row.role_id));
    }
    assert_eq!(plugin_roles, rust_roles, "the role batch differed");
    assert_eq!(
        rust_roles.len(),
        3,
        "the role batch answered {rust_roles:?}"
    );

    let empty = csharp(
        oracle,
        ado,
        "retrieve-groups-by-id",
        json!({"group_ids": []}),
    );
    assert_eq!(
        empty["groups"],
        json!([]),
        "an empty batch answered {empty}"
    );
    assert!(
        store
            .retrieve_groups_by_id(&[])
            .await
            .expect("the empty rust batch")
            .is_empty()
    );

    // `RetrievePrincipalRoles` reads one table, so both sides answer it whole.
    let expected = store
        .retrieve_principal_roles(OTHER)
        .await
        .expect("the rust principal roles");
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal-roles",
        json!({"principal_id": OTHER}),
    );
    let mut plugin = parse_role_members(&got, "roles");
    let mut rust = expected;
    for rows in [&mut plugin, &mut rust] {
        rows.sort_by_key(|row| (row.group_id, row.role_id));
    }
    assert_eq!(plugin, rust, "the principal roles differed");
}

/// Phase 5: deletes on both sides leave the same rows.
async fn cross_deletes(oracle: &str, ado: &str, store: &MysqlGroupsStore) {
    // The plugin deletes what Rust wrote.
    let deleted = csharp(
        oracle,
        ado,
        "delete-group",
        json!({"group_id": G4.to_string()}),
    );
    assert_eq!(deleted["deleted"], true, "delete-group answered {deleted}");
    assert!(
        store
            .retrieve_group(uuid(G4))
            .await
            .expect("read")
            .is_none(),
        "the deleted group is still there"
    );
    let again = csharp(
        oracle,
        ado,
        "delete-group",
        json!({"group_id": G4.to_string()}),
    );
    assert_eq!(again["deleted"], false, "a second delete answered {again}");

    // Rust deletes what the plugin wrote.
    assert!(
        store
            .delete_member(uuid(G1), AGENT)
            .await
            .expect("delete member")
    );
    let got = csharp(oracle, ado, "retrieve-members", json!({"group_id": G1}));
    assert_eq!(parse_members(&got, "members"), Vec::<MembershipData>::new());

    assert!(
        store
            .delete_role_member(&role_member(G1, R2, OTHER))
            .await
            .expect("delete role member")
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-member-roles",
        json!({"group_id": G1, "principal_id": OTHER}),
    );
    assert_eq!(
        parse_role_members(&got, "roles"),
        Vec::<RoleMembershipData>::new()
    );

    assert!(
        store
            .delete_role(uuid(G1), uuid(R1))
            .await
            .expect("delete role")
    );
    assert!(
        store
            .delete_principal(OTHER)
            .await
            .expect("delete principal")
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal",
        json!({"principal_id": OTHER}),
    );
    assert!(
        got["principal"].is_null(),
        "the deleted principal answered {got}"
    );

    assert!(
        store
            .delete_member_all_roles(uuid(G2), OTHER)
            .await
            .expect("delete member all roles")
    );
    assert!(
        store
            .delete_ban(uuid(G2), BANNED2)
            .await
            .expect("delete ban")
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-bans",
        json!({"group_id": G2.to_string()}),
    );
    assert_eq!(parse_bans(&got, "bans"), Vec::<BanData>::new());

    assert!(
        store
            .delete_invite(uuid(INV1))
            .await
            .expect("delete invite")
    );
    assert!(
        store
            .delete_notice(uuid(NOT1))
            .await
            .expect("delete notice")
    );

    // What is left answers the same on both sides.
    let got = csharp(oracle, ado, "groups-count", json!({}));
    let rust = store.groups_count().await.expect("count");
    assert_eq!(got["count"].as_i64(), Some(rust), "groups-count differed");
}

/// Phase 6: both delete-old windows, run on both sides. The invite's `TMStamp`
/// is a `timestamp`, which the plugin answers through the current culture, so
/// the comparison is of the instants.
async fn cross_delete_old(oracle: &str, ado: &str, store: &MysqlGroupsStore) {
    // Phase 5 deleted `INV1` and `NOT1`, so this phase stores old rows of its
    // own and proves they are there first. Without them the two `is_none()`
    // asserts below the plugin's window hold whether or not the window removed
    // anything, and only its "keeps the fresh rows" half would be proved.
    let old_invite = invitation(INV5, G3, "2020-01-01 00:00:00");
    assert!(
        store
            .store_invitation(&old_invite)
            .await
            .expect("store old invite")
    );
    let old_notice = notice(G3, NOT5, "1700000000");
    assert!(
        store
            .store_notice(&old_notice)
            .await
            .expect("store old notice")
    );
    assert!(
        store
            .retrieve_invitation(old_invite.invite_id)
            .await
            .expect("read old invite")
            .is_some(),
        "the old invite was not stored"
    );
    assert!(
        store
            .retrieve_notice(old_notice.notice_id)
            .await
            .expect("read old notice")
            .is_some(),
        "the old notice was not stored"
    );

    let fresh_invite = invitation(INV3, G1, "");
    assert!(
        store
            .store_invitation(&fresh_invite)
            .await
            .expect("store fresh invite")
    );
    let fresh_notice = notice(G1, NOT3, &fresh_notice_stamp());
    assert!(
        store
            .store_notice(&fresh_notice)
            .await
            .expect("store fresh notice")
    );

    // The plugin's window first: it removes the two old rows this phase
    // stored and keeps the two fresh rows.
    csharp(oracle, ado, "delete-old-invites", json!({}));
    csharp(oracle, ado, "delete-old-notices", json!({}));
    assert!(
        store
            .retrieve_invitation(fresh_invite.invite_id)
            .await
            .expect("read invite")
            .is_some(),
        "the fresh invite did not survive the plugin's window"
    );
    assert!(
        store
            .retrieve_invitation(old_invite.invite_id)
            .await
            .expect("read old invite")
            .is_none(),
        "the old invite survived the plugin's window"
    );
    assert!(
        store
            .retrieve_notice(old_notice.notice_id)
            .await
            .expect("read old notice")
            .is_none(),
        "the old notice survived the plugin's window"
    );
    assert!(
        store
            .retrieve_notice(fresh_notice.notice_id)
            .await
            .expect("read fresh notice")
            .is_some(),
        "the fresh notice did not survive the plugin's window"
    );

    // Then Rust's own window over rows the plugin wrote.
    let plugin_invite = invitation(INV4, G2, "2019-06-01 00:00:00");
    let stored = csharp(
        oracle,
        ado,
        "store-invitation",
        json!({
            "invite_id": plugin_invite.invite_id.to_string(),
            "group_id": plugin_invite.group_id.to_string(),
            "role_id": plugin_invite.role_id.to_string(),
            "principal_id": plugin_invite.principal_id,
            "data": plugin_invite.data
        }),
    );
    assert_eq!(stored["stored"], true, "store-invitation answered {stored}");
    let plugin_notice = notice(G2, NOT4, "1600000000");
    let stored = csharp(
        oracle,
        ado,
        "store-notice",
        json!({
            "group_id": plugin_notice.group_id.to_string(),
            "notice_id": plugin_notice.notice_id.to_string(),
            "data": plugin_notice.data
        }),
    );
    assert_eq!(stored["stored"], true, "store-notice answered {stored}");

    store
        .delete_old_invites()
        .await
        .expect("rust delete old invites");
    store
        .delete_old_notices()
        .await
        .expect("rust delete old notices");
    assert!(
        store
            .retrieve_invitation(plugin_invite.invite_id)
            .await
            .expect("read")
            .is_none(),
        "the plugin's old invite survived Rust's window"
    );
    assert!(
        store
            .retrieve_notice(plugin_notice.notice_id)
            .await
            .expect("read")
            .is_none(),
        "the plugin's old notice survived Rust's window"
    );
    // The fresh rows are still there after both windows. The fresh invite
    // carries the column's `CURRENT_TIMESTAMP` default, so it is stamped by the
    // server at the moment this phase stores it and is inside neither window
    // whatever the clock reads.
    assert!(
        store
            .retrieve_invitation(fresh_invite.invite_id)
            .await
            .expect("read the fresh invite")
            .is_some(),
        "the fresh invite did not survive Rust's window"
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-notice",
        json!({"notice_id": fresh_notice.notice_id.to_string()}),
    );
    assert!(
        !got["notice"].is_null(),
        "the plugin's fresh notice is gone: {got}"
    );
}

/// Phase 7: the integer columns answer the plugin's own decimals. The literals
/// are the pin's, probed through `tools/groups-oracle`: a MySQL column bounds
/// its own type, so the `Int32` wrap and the `Int64` saturation the SQLite
/// store answers cannot arise here, and text that is not a number is refused
/// rather than read as its numeric prefix.
async fn cross_integer_columns(oracle: &str, ado: &str, store: &MysqlGroupsStore) {
    // `Powers`, a `bigint unsigned`: the SQLite store's saturating `Int64`
    // read answers 9223372036854775807 for the last two.
    const POWERS: [(&str, &str); 4] = [
        ("0", "0"),
        ("9223372036854775807", "9223372036854775807"),
        ("9223372036854775808", "9223372036854775808"),
        ("18446744073709551615", "18446744073709551615"),
    ];
    for (index, (written, expected)) in POWERS.iter().enumerate() {
        let group_id = format!("00000000-0000-4000-8000-00000000800{index}");
        let role_id = format!("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaa00800{index}");
        let row = role(&group_id, &role_id, written);
        assert!(
            store
                .store_role(&row)
                .await
                .unwrap_or_else(|error| panic!("Powers {written} was refused: {error}")),
            "Powers {written} was not stored"
        );
        let read = store
            .retrieve_role(uuid(&group_id), uuid(&role_id))
            .await
            .expect("read role")
            .expect("the role");
        assert_eq!(read.data["Powers"], *expected, "Powers {written}");
        let got = csharp(
            oracle,
            ado,
            "retrieve-role",
            json!({"group_id": group_id, "role_id": role_id}),
        );
        let plugin = parse_role(&got, "role").expect("the plugin's role");
        assert_eq!(
            plugin.data["Powers"], *expected,
            "the plugin's Powers {written}"
        );
    }

    // `MembershipFee`, an `int`: MySQL rounds a decimal half away from zero,
    // where the SQLite store's integer read truncated toward zero.
    const FEES: [(&str, &str); 6] = [
        ("300", "300"),
        ("-1", "-1"),
        ("2147483647", "2147483647"),
        ("-21483648", "-21483648"),
        ("1.5", "2"),
        ("-1.5", "-2"),
    ];
    for (index, (written, expected)) in FEES.iter().enumerate() {
        let group_id = format!("00000000-0000-4000-8000-00000000810{index}");
        let mut row = group(&group_id, &format!("fee{index}"), "1");
        row.data
            .insert("MembershipFee".to_string(), written.to_string());
        assert!(
            store
                .store_group(&row)
                .await
                .unwrap_or_else(|error| panic!("MembershipFee {written} was refused: {error}")),
            "MembershipFee {written} was not stored"
        );
        let read = store
            .retrieve_group(uuid(&group_id))
            .await
            .expect("read")
            .expect("row");
        assert_eq!(
            read.data["MembershipFee"], *expected,
            "MembershipFee {written}"
        );
        let got = csharp(oracle, ado, "retrieve-group", json!({"group_id": group_id}));
        let plugin = parse_group(&got, "group").expect("the plugin's group");
        assert_eq!(
            plugin.data["MembershipFee"], *expected,
            "the plugin's MembershipFee {written}"
        );
    }

    // A notice `TMStamp` is `int unsigned`, so it answers up to 4294967295.
    const STAMPS: [(&str, &str); 2] = [("0", "0"), ("4294967295", "4294967295")];
    for (index, (written, expected)) in STAMPS.iter().enumerate() {
        let notice_id = format!("00000000-0000-4000-8000-00000000820{index}");
        let row = notice(G1, &notice_id, written);
        assert!(
            store
                .store_notice(&row)
                .await
                .unwrap_or_else(|error| panic!("TMStamp {written} was refused: {error}")),
            "TMStamp {written} was not stored"
        );
        let read = store
            .retrieve_notice(uuid(&notice_id))
            .await
            .expect("read")
            .expect("row");
        assert_eq!(read.data["TMStamp"], *expected, "TMStamp {written}");
        let got = csharp(
            oracle,
            ado,
            "retrieve-notice",
            json!({"notice_id": notice_id}),
        );
        let plugin = parse_notice(&got, "notice").expect("the plugin's notice");
        assert_eq!(
            plugin.data["TMStamp"], *expected,
            "the plugin's TMStamp {written}"
        );
    }
}

/// Phase 8: where the plugin throws or swallows a refusal, this store refuses,
/// and the row is untouched afterwards. Each case names the C# answer and the
/// Rust one, because the two differ by design
/// (`docs/found/Q33b.md`, `docs/TRANQUILLITY_BUGS.md`).
async fn cross_refusals(oracle: &str, ado: &str, store: &MysqlGroupsStore) {
    // A `Data` key that is not a column of the table. The plugin's statement
    // names an unknown column, `ExecuteNonQuery` swallows the error and answers
    // false; this store refuses before the statement.
    let mut unknown = group(G1, "50%_off deal", "1");
    unknown.data.insert("Bogus".to_string(), "1".to_string());
    let plugin = csharp(
        oracle,
        ado,
        "store-group",
        json!({"group_id": unknown.group_id.to_string(), "data": unknown.data}),
    );
    assert_eq!(plugin["stored"], false, "the unknown key answered {plugin}");
    let error = match store.store_group(&unknown).await {
        Ok(stored) => panic!("the unknown key was stored: {stored}"),
        Err(error) => error,
    };
    assert!(
        matches!(error, StoreError::Column(ref key) if key == "Bogus"),
        "the unknown key answered {error:?}"
    );

    // A `Data` key naming a declared column. `GroupID` is the one declared
    // field of `GroupData`, so the plugin adds the parameter name twice and
    // MySqlConnector throws `ArgumentException`, which escapes the call; this
    // store refuses it as a column outside `data_columns`.
    let plugin = csharp_status(
        oracle,
        ado,
        "store-group",
        json!({
            "group_id": G1,
            "data": {
                "Charter": "c",
                "GroupID": "99999999-9999-4999-8999-999999999999"
            }
        }),
    );
    assert!(
        !plugin.status.success(),
        "the declared-column key was accepted: {}",
        plugin.stdout
    );
    assert!(
        plugin.stderr.contains("already been defined"),
        "the declared-column key failed differently: {}",
        scrub(&plugin.stderr)
    );
    let mut declared = group(G1, "50%_off deal", "1");
    declared.data.insert(
        "GroupID".to_string(),
        "99999999-9999-4999-8999-999999999999".to_string(),
    );
    let error = match store.store_group(&declared).await {
        Ok(stored) => panic!("the declared-column key was stored: {stored}"),
        Err(error) => error,
    };
    assert!(
        matches!(error, StoreError::Column(ref key) if key == "GroupID"),
        "the declared-column key answered {error:?}"
    );
    // The addressed row is untouched on both sides.
    let intact = store
        .retrieve_group(uuid(G1))
        .await
        .expect("read")
        .expect("row");
    assert_eq!(intact.data["Name"], "50%_off deal");
    let plugin = csharp(oracle, ado, "retrieve-group", json!({"group_id": G1}));
    assert_eq!(
        parse_group(&plugin, "group").expect("row").data["Name"],
        "50%_off deal"
    );

    // Two `Data` keys that differ only in case. MySqlConnector compares
    // parameter names case-insensitively, so the plugin throws the same
    // `ArgumentException` as the declared-column key; this store's `data_columns`
    // match exactly, so `NAME` is a column outside them and is refused as one.
    let mut cased = group(G3, "CAFÉ group", "1");
    cased.data.insert("NAME".to_string(), "upper".to_string());
    let plugin = csharp_status(
        oracle,
        ado,
        "store-group",
        json!({"group_id": G3, "data": {"Name": "casekey", "NAME": "upper"}}),
    );
    assert!(
        !plugin.status.success(),
        "the cased keys were accepted: {}",
        plugin.stdout
    );
    assert!(
        plugin.stderr.contains("already been defined"),
        "the cased keys failed differently: {}",
        scrub(&plugin.stderr)
    );
    let error = match store.store_group(&cased).await {
        Ok(stored) => panic!("the cased keys were stored: {stored}"),
        Err(error) => error,
    };
    assert!(
        matches!(error, StoreError::Column(ref key) if key == "NAME"),
        "the cased keys answered {error:?}"
    );

    // `Charter` and `Message` are `text NOT NULL` with no default, so a write
    // that omits them is refused by MySQL. The plugin swallows that and answers
    // false; this store reports it.
    let mut bare = group(G3, "CAFÉ group", "1");
    bare.data.remove("Charter");
    let plugin = csharp(
        oracle,
        ado,
        "store-group",
        json!({"group_id": bare.group_id.to_string(), "data": bare.data}),
    );
    assert_eq!(
        plugin["stored"], false,
        "the missing Charter answered {plugin}"
    );
    let error = match store.store_group(&bare).await {
        Ok(stored) => panic!("the missing Charter was stored: {stored}"),
        Err(error) => error,
    };
    assert!(
        matches!(error, StoreError::Db(_)),
        "the missing Charter answered {error:?}"
    );

    // A value the column's own type cannot hold. MySQL refuses it in strict
    // mode; the plugin swallows that and answers false.
    let mut over = group(G3, "CAFÉ group", "1");
    over.data
        .insert("MembershipFee".to_string(), "3000000000".to_string());
    let plugin = csharp(
        oracle,
        ado,
        "store-group",
        json!({"group_id": over.group_id.to_string(), "data": over.data}),
    );
    assert_eq!(
        plugin["stored"], false,
        "the out-of-range fee answered {plugin}"
    );
    let error = match store.store_group(&over).await {
        Ok(stored) => panic!("the out-of-range fee was stored: {stored}"),
        Err(error) => error,
    };
    assert!(
        matches!(error, StoreError::Db(_)),
        "the out-of-range fee answered {error:?}"
    );
    // Text that is not a number at all: MySQL refuses it, where the SQLite
    // store's reader answered the numeric prefix `12`.
    let mut text = group(G3, "CAFÉ group", "1");
    text.data
        .insert("MembershipFee".to_string(), "12abc".to_string());
    let plugin = csharp(
        oracle,
        ado,
        "store-group",
        json!({"group_id": text.group_id.to_string(), "data": text.data}),
    );
    assert_eq!(plugin["stored"], false, "12abc answered {plugin}");
    assert!(matches!(
        store.store_group(&text).await,
        Err(StoreError::Db(_))
    ));
    // A negative `Powers` cannot reach a `bigint unsigned` column.
    let negative = role(G3, R3, "-1");
    let plugin = csharp(
        oracle,
        ado,
        "store-role",
        json!({
            "group_id": negative.group_id.to_string(),
            "role_id": negative.role_id.to_string(),
            "data": negative.data
        }),
    );
    assert_eq!(
        plugin["stored"], false,
        "the negative Powers answered {plugin}"
    );
    assert!(matches!(
        store.store_role(&negative).await,
        Err(StoreError::Db(_))
    ));

    // A `char(36)` column that is not a `Guid`. The plugin's reader throws
    // `FormatException` and the whole read fails; this store answers the text.
    let mut empty = group(G3, "CAFÉ group", "1");
    empty.data.insert("InsigniaID".to_string(), String::new());
    assert!(
        store
            .store_group(&empty)
            .await
            .expect("store the empty insignia")
    );
    let plugin = csharp_status(oracle, ado, "retrieve-group", json!({"group_id": G3}));
    assert!(
        !plugin.status.success(),
        "an empty char(36) was read: {}",
        plugin.stdout
    );
    assert!(
        plugin
            .stderr
            .contains("Could not parse CHAR(36) value as Guid"),
        "an empty char(36) failed differently: {}",
        scrub(&plugin.stderr)
    );
    let read = store
        .retrieve_group(uuid(G3))
        .await
        .expect("read")
        .expect("row");
    assert_eq!(read.data["InsigniaID"], "");

    // A compact 32-hex id in a `char(36)` column is not a `Guid` either.
    let mut compact = group(G3, "CAFÉ group", "1");
    compact.data.insert(
        "InsigniaID".to_string(),
        "11111111111141118111111111111111".to_string(),
    );
    assert!(
        store
            .store_group(&compact)
            .await
            .expect("store the compact insignia")
    );
    let plugin = csharp_status(oracle, ado, "retrieve-group", json!({"group_id": G3}));
    assert!(
        !plugin.status.success(),
        "a compact char(36) was read: {}",
        plugin.stdout
    );
    let read = store
        .retrieve_group(uuid(G3))
        .await
        .expect("read")
        .expect("row");
    assert_eq!(read.data["InsigniaID"], "11111111111141118111111111111111");

    // A *declared* `char(36)` key column that is not a `Guid`. The two rows
    // above are `Data` columns, so this store answers their text; `GroupID` is
    // a declared field and every id this store binds goes through
    // `Uuid::to_string()`, so only a raw statement can put one there. The
    // plugin's reader throws and loses the whole row set either way, and this
    // store answers the zero id through `omv_uuid`, the parser the SQLite store
    // uses, so the two Ferroan stores read the row alike. `declared_uuid` is the
    // one function every declared id column of the eight tables goes through,
    // so this case pins it for `RoleID`, `InviteID`, `NoticeID` and the rest
    // too. `docs/found/Q33b.md` records the choice.
    const BAD_ID: &str = "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz";
    assert_eq!(BAD_ID.len(), 36, "a `char(36)` column holds 36 characters");
    let url = std::env::var("FERROAN_MYSQL_URL").expect("the cross-read has a url");
    let raw = Pool::connect_sqlx_url(&url)
        .await
        .expect("open a second pool for the raw row");
    let mysql = raw.mysql().expect("a MySQL pool").clone();
    sqlx::query(
        "INSERT INTO `os_groups_groups` (`GroupID`, `Name`, `Charter`, `ShowInList`) \
         VALUES (?, 'bad id row', 'c', 1)",
    )
    .bind(BAD_ID)
    .execute(&mysql)
    .await
    .expect("insert the bad id");

    let plugin = csharp_status(oracle, ado, "retrieve-groups", json!({"pattern": "bad id"}));
    assert!(
        !plugin.status.success(),
        "the plugin read a declared char(36) that is not a Guid: {}",
        plugin.stdout
    );
    assert!(
        plugin
            .stderr
            .contains("Could not parse CHAR(36) value as Guid"),
        "the bad declared id failed differently: {}",
        scrub(&plugin.stderr)
    );
    let found = store
        .retrieve_groups("bad id")
        .await
        .expect("the store read the bad id");
    assert_eq!(
        found.iter().map(|row| row.group_id).collect::<Vec<_>>(),
        vec![Uuid::nil()],
        "the bad declared id answered {found:?}"
    );
    // The zero id the store answered is not a handle on the row: addressing it
    // finds nothing, so the fallback cannot turn an unreadable row into a
    // group some other call then acts on.
    assert!(
        store
            .retrieve_group(Uuid::nil())
            .await
            .expect("read the zero id")
            .is_none(),
        "the zero id addressed a row"
    );

    sqlx::query("DELETE FROM `os_groups_groups` WHERE `GroupID` = ?")
        .bind(BAD_ID)
        .execute(&mysql)
        .await
        .expect("delete the bad id");
    let found = store
        .retrieve_groups("bad id")
        .await
        .expect("read after the delete");
    assert!(found.is_empty(), "the bad id row survived: {found:?}");
    raw.close().await;

    // A four-byte character cannot reach a utf8mb3 column. The plugin swallows
    // MySQL's refusal and answers false; this store reports it.
    let wide = group(G4, "emoji \u{1F98A}", "1");
    let plugin = csharp(
        oracle,
        ado,
        "store-group",
        json!({"group_id": wide.group_id.to_string(), "data": wide.data}),
    );
    assert_eq!(
        plugin["stored"], false,
        "the four-byte name answered {plugin}"
    );
    let error = match store.store_group(&wide).await {
        Ok(stored) => panic!("the four-byte name was stored: {stored}"),
        Err(error) => error,
    };
    assert!(
        matches!(error, StoreError::Db(_)),
        "the four-byte name answered {error:?}"
    );
}

// ------------------------------------------------------------- oracle plumbing

struct CommandOutput {
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
}

fn csharp(oracle: &str, ado: &str, op: &str, body: Value) -> Value {
    let output = csharp_status(oracle, ado, op, body);
    assert!(
        output.status.success(),
        "csharp {op} failed: {}",
        scrub(&output.stderr)
    );
    parse_json(&output.stdout)
}

fn csharp_status(oracle: &str, ado: &str, op: &str, body: Value) -> CommandOutput {
    let mut child = std::process::Command::new("dotnet")
        .arg(oracle)
        .arg(op)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("MSBUILDDISABLENODEREUSE", "1")
        // The invite's `TMStamp` renders through the current culture; the
        // invariant culture keeps the comparison deterministic anywhere.
        .env("DOTNET_SYSTEM_GLOBALIZATION_INVARIANT", "1")
        // The oracle drives `MySQLGroupsData`, not the SQLite store it
        // defaults to.
        .env("FERROAN_GROUPS_BACKEND", "mysql")
        .env("FERROAN_GROUPS_ADO", ado)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("dotnet");
    serde_json::to_writer(child.stdin.as_mut().expect("stdin"), &body).expect("json");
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

/// The connection string's password never reaches a log line.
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

/// The invite's `TMStamp`: the plugin answers it through the current culture
/// (`01/01/2020 00:00:00` on the invariant culture) and this store answers the
/// stored `2020-01-01 00:00:00`. Both name the same instant.
fn instant(text: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(text.trim(), "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(text.trim(), "%m/%d/%Y %H:%M:%S"))
        .ok()
}

fn parse_data(node: &Value) -> BTreeMap<String, String> {
    node.as_object()
        .unwrap_or_else(|| panic!("data is an object: {node}"))
        .iter()
        .map(|(key, value)| {
            (
                key.clone(),
                value
                    .as_str()
                    .unwrap_or_else(|| panic!("data value {key} is text: {value}"))
                    .to_string(),
            )
        })
        .collect()
}

fn group_of(row: &Value) -> Option<GroupData> {
    if row.is_null() {
        return None;
    }
    Some(GroupData {
        group_id: uuid(row["group_id"].as_str().expect("group_id")),
        data: parse_data(&row["data"]),
    })
}

fn parse_group(node: &Value, key: &str) -> Option<GroupData> {
    group_of(&node[key])
}

fn parse_groups(value: &Value, key: &str) -> Vec<GroupData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .filter_map(group_of)
        .collect()
}

fn member_of(row: &Value) -> Option<MembershipData> {
    if row.is_null() {
        return None;
    }
    Some(MembershipData {
        group_id: uuid(row["group_id"].as_str().expect("group_id")),
        principal_id: row["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
        data: parse_data(&row["data"]),
    })
}

fn parse_member(node: &Value, key: &str) -> Option<MembershipData> {
    member_of(&node[key])
}

fn parse_members(value: &Value, key: &str) -> Vec<MembershipData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .filter_map(member_of)
        .collect()
}

fn ban_of(row: &Value) -> Option<BanData> {
    if row.is_null() {
        return None;
    }
    Some(BanData {
        group_id: uuid(row["group_id"].as_str().expect("group_id")),
        principal_id: row["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
        data: parse_data(&row["data"]),
    })
}

fn parse_ban(node: &Value, key: &str) -> Option<BanData> {
    ban_of(&node[key])
}

fn parse_bans(value: &Value, key: &str) -> Vec<BanData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .filter_map(ban_of)
        .collect()
}

fn role_of(row: &Value) -> Option<RoleData> {
    if row.is_null() {
        return None;
    }
    Some(RoleData {
        group_id: uuid(row["group_id"].as_str().expect("group_id")),
        role_id: uuid(row["role_id"].as_str().expect("role_id")),
        data: parse_data(&row["data"]),
    })
}

fn parse_role(node: &Value, key: &str) -> Option<RoleData> {
    role_of(&node[key])
}

fn parse_roles(value: &Value, key: &str) -> Vec<RoleData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .filter_map(role_of)
        .collect()
}

fn role_member_of(row: &Value) -> Option<RoleMembershipData> {
    if row.is_null() {
        return None;
    }
    Some(role_member(
        row["group_id"].as_str().expect("group_id"),
        row["role_id"].as_str().expect("role_id"),
        row["principal_id"].as_str().expect("principal_id"),
    ))
}

fn parse_role_member(node: &Value, key: &str) -> Option<RoleMembershipData> {
    role_member_of(&node[key])
}

fn parse_role_members(value: &Value, key: &str) -> Vec<RoleMembershipData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .filter_map(role_member_of)
        .collect()
}

fn parse_principal(node: &Value, key: &str) -> Option<PrincipalData> {
    let row = &node[key];
    if row.is_null() {
        return None;
    }
    Some(PrincipalData {
        principal_id: row["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
        active_group_id: uuid(row["active_group_id"].as_str().expect("active_group_id")),
    })
}

fn parse_invitation(node: &Value, key: &str) -> Option<InvitationData> {
    let row = &node[key];
    if row.is_null() {
        return None;
    }
    Some(InvitationData {
        invite_id: uuid(row["invite_id"].as_str().expect("invite_id")),
        group_id: uuid(row["group_id"].as_str().expect("group_id")),
        role_id: uuid(row["role_id"].as_str().expect("role_id")),
        principal_id: row["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
        data: parse_data(&row["data"]),
    })
}

fn notice_of(row: &Value) -> Option<NoticeData> {
    if row.is_null() {
        return None;
    }
    Some(NoticeData {
        group_id: uuid(row["group_id"].as_str().expect("group_id")),
        notice_id: uuid(row["notice_id"].as_str().expect("notice_id")),
        data: parse_data(&row["data"]),
    })
}

fn parse_notice(node: &Value, key: &str) -> Option<NoticeData> {
    notice_of(&node[key])
}

fn parse_notices(value: &Value, key: &str) -> Vec<NoticeData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .filter_map(notice_of)
        .collect()
}

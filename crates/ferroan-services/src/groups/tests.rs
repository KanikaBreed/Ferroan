// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Behaviour of `SQLiteGroupsData` and of its port.
//!
//! SQLite always runs, on a copy of `fixtures/db/sqlite/os_groups_Store.db`.
//! The cross-read runs when `cargo xtask groups cross sqlite` sets
//! `FERROAN_GROUPS_CROSS` and `FERROAN_GROUPS_ORACLE`; otherwise it prints
//! the reason and passes. The cross-read has the pinned plugin read the rows
//! this store wrote, then write rows this store reads, over all eight
//! `os_groups_*` tables, including search texts with `%`, `_` and a quote,
//! the batch boundary at `GroupsBatch.Size`, both delete-old windows, and
//! raw rows whose declared integer columns hold REAL, out-of-range, empty
//! and non-numeric text.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{NaiveDateTime, Timelike, Utc};
use ferroan_db::{Backend, Pool};
use serde_json::{Value, json};
use uuid::Uuid;

use super::model::{
    BATCH_SIZE, BanData, GroupData, InvitationData, MembershipData, NoticeData, PrincipalData,
    RoleData, RoleMembershipData, TABLES, escape_like, omv_uuid, omv_uuid_ctor, search_pattern,
};
use super::postgres::PgGroupsStore;
use super::store::{GroupsStore, MAX_STORE_ROW_BYTES, MAX_STORE_ROWS, StoreError};

// The id spaces are disjoint: base groups `0000000000NN`, odd spellings
// `...20NN` and the `aaaa`/`3333` families, bulk groups `000000001NNN` up,
// invites `...30NN`, notices `...50NN`, oracle-written groups `...40NN`,
// bulk roles `...70NN`, oracle role `...60NN`, the integer-rendering
// probes `...80NN`, the PostgreSQL probes `...90NN` and the bound probes
// `a577NNNNNNNN` below.
const G1: &str = "00000000-0000-4000-8000-000000000001";
const G2: &str = "00000000-0000-4000-8000-000000000002";
const G3: &str = "00000000-0000-4000-8000-000000000003";
const G4: &str = "00000000-0000-4000-8000-000000000004";
const G5: &str = "00000000-0000-4000-8000-000000000005";
const G6: &str = "00000000-0000-4000-8000-000000000006";
const G7: &str = "00000000-0000-4000-8000-000000000007";
const G8: &str = "00000000-0000-4000-8000-000000000008";
const G9: &str = "00000000-0000-4000-8000-000000000009";
const G10: &str = "00000000-0000-4000-8000-000000000010";
const G11: &str = "00000000-0000-4000-8000-000000000011";
const H1: &str = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeffff0001";
const H1_UPPER: &str = "AAAAAAAA-BBBB-4CCC-8DDD-EEEEFFFF0001";
const H2: &str = "00000000-0000-4000-8000-000000004002";
const MISSING: &str = "00000000-0000-4000-8000-000000009999";
const R1: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaa0001";
const R2: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaa0002";
const R3: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaa0003";
const R9: &str = "00000000-0000-4000-8000-000000006002";
const R4: &str = "00000000-0000-4000-8000-000000006001";
const INV1: &str = "00000000-0000-4000-8000-000000003001";
const INV2: &str = "00000000-0000-4000-8000-000000003002";
const INV3: &str = "00000000-0000-4000-8000-000000003003";
const INV4: &str = "00000000-0000-4000-8000-000000003004";
const INV5: &str = "00000000-0000-4000-8000-000000003005";
const INV6: &str = "00000000-0000-4000-8000-000000003006";
const INV7: &str = "00000000-0000-4000-8000-000000003007";
const INV8: &str = "00000000-0000-4000-8000-000000003008";
const INV9: &str = "00000000-0000-4000-8000-000000003009";
/// The invite whose `TMStamp` text is not a date: the plugin's reader throws
/// on it and the store answers the stored text.
const GARBAGE_INVITE: &str = "00000000-0000-4000-8000-00000000300a";
/// The throwaway invite the plugin deletes itself in phase 5.
const INV10: &str = "00000000-0000-4000-8000-00000000300b";
const NOT1: &str = "00000000-0000-4000-8000-000000005001";
const NOT2: &str = "00000000-0000-4000-8000-000000005002";
const NOT3: &str = "00000000-0000-4000-8000-000000005003";
const NOT4: &str = "00000000-0000-4000-8000-000000005004";
const NOT5: &str = "00000000-0000-4000-8000-000000005005";
const NOT6: &str = "00000000-0000-4000-8000-000000005006";
const NOT7: &str = "00000000-0000-4000-8000-000000005007";
const NOT8: &str = "00000000-0000-4000-8000-000000005008";
/// The throwaway notice the plugin deletes itself in phase 5.
const NOT9: &str = "00000000-0000-4000-8000-000000005009";

/// The integer-rendering probes: `(id, the raw text the column holds, the
/// pinned plugin's answer)`. The plugin's answers were probed through
/// `tools/groups-oracle` at Pin10 and over the same rows: `cross_integer_columns`
/// compares both sides on every cross-read run, and
/// `groups_integer_columns_render_like_the_plugin` pins the store to these
/// literals always on. The raw texts cover a REAL, values past the
/// declared width, the empty text and non-numeric text; SQLite's column
/// affinity decides what is stored (REAL, INTEGER or TEXT), which is what
/// the plugin's integer read answers.
const FEE_PROBES: [(&str, &str, &str); 8] = [
    (
        "00000000-0000-4000-8000-000000008001",
        "3000000000",
        "-1294967296",
    ),
    ("00000000-0000-4000-8000-000000008002", "1.5", "1"),
    ("00000000-0000-4000-8000-000000008003", "", "0"),
    ("00000000-0000-4000-8000-000000008004", "abc", "0"),
    ("00000000-0000-4000-8000-000000008005", "12abc", "12"),
    ("00000000-0000-4000-8000-000000008006", "-1.5", "-1"),
    (
        "00000000-0000-4000-8000-000000008007",
        "-3000000000",
        "1294967296",
    ),
    (
        "00000000-0000-4000-8000-000000008008",
        "9223372036854775808",
        "-1",
    ),
];
const POWERS_PROBES: [(&str, &str, &str); 7] = [
    (
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaa00008001",
        "9223372036854775808",
        "9223372036854775807",
    ),
    (
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaa00008002",
        "18446744073709551615",
        "9223372036854775807",
    ),
    (
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaa00008003",
        "-9223372036854775809",
        "-9223372036854775808",
    ),
    (
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaa00008004",
        "3000000000",
        "3000000000",
    ),
    ("aaaaaaaa-aaaa-4aaa-8aaa-aaaa00008005", "abc", "0"),
    ("aaaaaaaa-aaaa-4aaa-8aaa-aaaa00008006", "12abc", "12"),
    ("aaaaaaaa-aaaa-4aaa-8aaa-aaaa00008007", "", "0"),
];
const CONTRIBUTION_PROBES: [(&str, &str, &str); 4] = [
    ("contribution-empty@grid.test", "", "0"),
    ("contribution-1.5@grid.test", "1.5", "1"),
    ("contribution-abc@grid.test", "abc", "0"),
    ("contribution-12abc@grid.test", "12abc", "12"),
];
const BAN_PROBES: [(&str, &str, &str); 2] = [
    ("ban-2pow32@grid.test", "4294967296", "0"),
    ("ban-2pow31@grid.test", "2147483648", "-2147483648"),
];
/// The group the role, membership, ban and notice probes hang from, and the
/// notice's id.
const PROBE_GROUP: &str = "00000000-0000-4000-8000-000000008009";
const PROBE_NOTICE: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaa0000800a";

const AGENT: &str = "agent@grid.test";
const OTHER: &str = "other@grid.test";
const TEMP: &str = "temp@grid.test";
const TEMP2: &str = "temp2@grid.test";
const INVITEE: &str = "invitee@grid.test";
const SECOND: &str = "second@grid.test";
const FOURTH: &str = "fourth@grid.test";
const ORACLE_AGENT: &str = "oracle@grid.test";
const ORACLE_INVITEE: &str = "oraclee@grid.test";
const BANNED: &str = "banned@grid.test";
const BANNED2: &str = "banned2@grid.test";
const ORBAN: &str = "orban@grid.test";
const OLD_AGENT: &str = "old@grid.test";
/// The principal phase 5 stores and the plugin deletes itself, one table at
/// a time.
const DEL_PRINCIPAL: &str = "delete-me@grid.test";

/// The odd `GroupID` spellings, inserted as raw text so the plugins'
/// `UUID.TryParse` read path is what answers. The probe of the pin's
/// `UtopiaSkye.OpenMetaverse` 1.2.9 on .NET 10 answers as below: uppercase,
/// compact hex, leading and trailing ASCII spaces parse; braces,
/// parentheses, a tab, a misplaced dash, a bad hex digit and the empty text
/// are nil.
const ODD_ROWS: [(&str, &str, &str); 8] = [
    (
        "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAA2001",
        "oddcase-1",
        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaa2001",
    ),
    (
        "33333333333343338333333333332002",
        "oddcase-2",
        "33333333-3333-4333-8333-333333332002",
    ),
    (
        " 00000000-0000-4000-8000-000000002003",
        "oddcase-3",
        "00000000-0000-4000-8000-000000002003",
    ),
    (
        "00000000-0000-4000-8000-000000002004  ",
        "oddcase-4",
        "00000000-0000-4000-8000-000000002004",
    ),
    (
        "{00000000-0000-4000-8000-000000002005}",
        "oddcase-5",
        "00000000-0000-0000-0000-000000000000",
    ),
    (
        "(00000000-0000-4000-8000-000000002006)",
        "oddcase-6",
        "00000000-0000-0000-0000-000000000000",
    ),
    (
        "not-a-uuid",
        "oddcase-7",
        "00000000-0000-0000-0000-000000000000",
    ),
    ("", "oddcase-8", "00000000-0000-0000-0000-000000000000"),
];

/// Search texts whose escaped and unescaped readings differ, or that carry
/// a `%`, `_`, a quote or a backslash. The row names this list.
const SEARCH_PATTERNS: [&str; 24] = [
    "",
    "off",
    "OFF",
    "50%_off",
    "under_score",
    "underXscore",
    "'",
    "\\",
    "back\\slash",
    "CAFÉ",
    "café",
    "GROUP",
    "O'CLOCK",
    "o'clock",
    "%",
    "_",
    "deal",
    "oddcase-",
    "oracle group",
    "limits",
    "elsewhere",
    "%%",
    "__",
    "\\%",
];

fn uuid(text: &str) -> Uuid {
    Uuid::parse_str(text).expect("a test id is a uuid")
}

fn data_map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect()
}

fn group_data(group_id: Uuid, name: &str, overrides: &[(&str, &str)]) -> GroupData {
    let mut data = data_map(&[
        ("Location", ""),
        ("Name", name),
        ("Charter", ""),
        ("InsigniaID", ""),
        ("FounderID", ""),
        ("MembershipFee", "0"),
        ("OpenEnrollment", ""),
        ("ShowInList", "0"),
        ("AllowPublish", "0"),
        ("MaturePublish", "0"),
        ("OwnerRoleID", ""),
    ]);
    for (key, value) in overrides {
        data.insert((*key).to_string(), (*value).to_string());
    }
    GroupData { group_id, data }
}

fn membership_data(
    group_id: Uuid,
    principal_id: &str,
    overrides: &[(&str, &str)],
) -> MembershipData {
    let mut data = data_map(&[
        ("SelectedRoleID", ""),
        ("Contribution", "0"),
        ("ListInProfile", "1"),
        ("AcceptNotices", "1"),
        ("AccessToken", ""),
    ]);
    for (key, value) in overrides {
        data.insert((*key).to_string(), (*value).to_string());
    }
    MembershipData {
        group_id,
        principal_id: principal_id.to_string(),
        data,
    }
}

fn ban_data(group_id: Uuid, principal_id: &str, overrides: &[(&str, &str)]) -> BanData {
    let mut data = data_map(&[("BanTime", "0")]);
    for (key, value) in overrides {
        data.insert((*key).to_string(), (*value).to_string());
    }
    BanData {
        group_id,
        principal_id: principal_id.to_string(),
        data,
    }
}

fn role_membership(group_id: Uuid, role_id: Uuid, principal_id: &str) -> RoleMembershipData {
    RoleMembershipData {
        group_id,
        role_id,
        principal_id: principal_id.to_string(),
    }
}

fn invitation_data(
    invite_id: Uuid,
    group_id: Uuid,
    role_id: Uuid,
    principal_id: &str,
    tmstamp: Option<&str>,
) -> InvitationData {
    let mut data = BTreeMap::new();
    if let Some(stamp) = tmstamp {
        data.insert("TMStamp".to_string(), stamp.to_string());
    }
    InvitationData {
        invite_id,
        group_id,
        role_id,
        principal_id: principal_id.to_string(),
        data,
    }
}

fn notice_data(group_id: Uuid, notice_id: Uuid, from_name: &str, tmstamp: &str) -> NoticeData {
    NoticeData {
        group_id,
        notice_id,
        data: data_map(&[
            ("TMStamp", tmstamp),
            ("FromName", from_name),
            ("Subject", "subject %text"),
            ("Message", "body with 'quotes'"),
            ("HasAttachment", "0"),
            ("AttachmentType", "0"),
            ("AttachmentName", ""),
            ("AttachmentItemID", ""),
            ("AttachmentOwnerID", ""),
        ]),
    }
}

fn stamps() -> Stamps {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_secs();
    Stamps {
        hour_ago: (now - 3600).to_string(),
        day_ago: (now - 86400).to_string(),
        twenty_days: (now - 20 * 86400).to_string(),
    }
}

struct Stamps {
    hour_ago: String,
    day_ago: String,
    twenty_days: String,
}

/// What `write_base_rows` stored, as the DTOs a read must answer: the exact
/// rows for the literal columns, and a `TMStamp` window for the invites that
/// left the column's `CURRENT_TIMESTAMP` default in place.
struct Base {
    groups: Vec<GroupData>,
    members: Vec<MembershipData>,
    roles: Vec<RoleData>,
    memberships: Vec<RoleMembershipData>,
    principal: PrincipalData,
    invites: Vec<InvitationData>,
    notices: Vec<NoticeData>,
    bans: Vec<BanData>,
}

fn role_data_with(group_id: Uuid, role_id: Uuid, pairs: &[(&str, &str)]) -> RoleData {
    let mut data = data_map(&[
        ("Name", ""),
        ("Description", ""),
        ("Title", ""),
        ("Powers", "0"),
    ]);
    for (key, value) in pairs {
        data.insert((*key).to_string(), (*value).to_string());
    }
    RoleData {
        group_id,
        role_id,
        data,
    }
}

/// The base rows every check reads: nine groups (one unlisted, one with a
/// `Location`), three roles, two members, three role memberships, one
/// principal, three invites (two on the engine's timestamp default), three
/// notices and two bans.
async fn write_base_rows(store: &GroupsStore) -> Base {
    let stamps = stamps();
    let g1 = uuid(G1);
    let g2 = uuid(G2);
    let g3 = uuid(G3);
    let g4 = uuid(G4);
    let g5 = uuid(G5);
    let g6 = uuid(G6);
    let g7 = uuid(G7);
    let g8 = uuid(G8);
    let g9 = uuid(G9);
    let r1 = uuid(R1);
    let r2 = uuid(R2);
    let r3 = uuid(R3);

    let groups = vec![
        group_data(
            g1,
            "50%_off deal",
            &[
                ("ShowInList", "1"),
                ("MembershipFee", "100"),
                ("OwnerRoleID", R1),
            ],
        ),
        group_data(g2, "50XZoff deal", &[("ShowInList", "1")]),
        group_data(g3, "under_score deal", &[("ShowInList", "1")]),
        group_data(g4, "underXscore deal", &[("ShowInList", "1")]),
        group_data(g5, "off limits", &[]),
        group_data(
            g6,
            "café group",
            &[
                ("ShowInList", "1"),
                ("Charter", "a charter with 'quotes' and %text"),
            ],
        ),
        group_data(g7, r"back\slash", &[("ShowInList", "1")]),
        group_data(g8, "O'Clock", &[("ShowInList", "1")]),
        group_data(
            g9,
            "listed elsewhere",
            &[("ShowInList", "1"), ("Location", "here")],
        ),
    ];
    for row in &groups {
        assert!(store.store_group(row).await.expect("store group"));
    }

    let roles = vec![
        role_data_with(
            g1,
            r1,
            &[
                ("Name", "Owner"),
                ("Description", "the owner"),
                ("Title", "Boss"),
                ("Powers", "1127"),
            ],
        ),
        role_data_with(g1, r2, &[("Name", "Member"), ("Powers", "7")]),
        role_data_with(g2, r3, &[("Name", "Guest"), ("Powers", "1")]),
    ];
    for row in &roles {
        assert!(store.store_role(row).await.expect("store role"));
    }

    let members = vec![
        membership_data(
            g1,
            AGENT,
            &[
                ("SelectedRoleID", R1),
                ("Contribution", "10"),
                ("AcceptNotices", "0"),
            ],
        ),
        membership_data(g1, OTHER, &[("SelectedRoleID", R2)]),
    ];
    for row in &members {
        assert!(store.store_member(row).await.expect("store member"));
    }

    let memberships = vec![
        role_membership(g1, r1, AGENT),
        role_membership(g1, r2, OTHER),
        role_membership(g2, r3, AGENT),
    ];
    for row in &memberships {
        assert!(
            store
                .store_role_member(row)
                .await
                .expect("store role member")
        );
    }

    let principal = PrincipalData {
        principal_id: AGENT.to_string(),
        active_group_id: g1,
    };
    assert!(
        store
            .store_principal(&principal)
            .await
            .expect("store principal")
    );

    let invites = vec![
        invitation_data(uuid(INV1), g1, r1, INVITEE, None),
        invitation_data(uuid(INV2), g1, r1, SECOND, Some("2020-01-01 00:00:00")),
        invitation_data(uuid(INV3), g2, r3, INVITEE, None),
    ];
    for row in &invites {
        assert!(store.store_invitation(row).await.expect("store invitation"));
    }

    let notices = vec![
        notice_data(g1, uuid(NOT1), "sender", &stamps.hour_ago),
        notice_data(g1, uuid(NOT2), "old", &stamps.twenty_days),
        notice_data(g1, uuid(NOT3), "recent", &stamps.day_ago),
    ];
    for row in &notices {
        assert!(store.store_notice(row).await.expect("store notice"));
    }

    let bans = vec![
        ban_data(g1, BANNED, &[("BanTime", "1700000000")]),
        ban_data(g1, BANNED2, &[]),
    ];
    for row in &bans {
        assert!(store.store_ban(row).await.expect("store ban"));
    }

    Base {
        groups,
        members,
        roles,
        memberships,
        principal,
        invites,
        notices,
        bans,
    }
}

fn bulk_id(i: usize) -> Uuid {
    uuid(&format!("00000000-0000-4000-8000-{:012x}", 0x1000 + i))
}

fn bulk_role_id(i: usize) -> Uuid {
    uuid(&format!("00000000-0000-4000-8000-{:012x}", 0x7000 + i))
}

/// Seed the bulk groups in one transaction: the chunked batch *read* is
/// what the boundary checks exercise, and 501 separately committed replaces
/// would cost minutes of fsync on every run.
async fn seed_bulk_groups(path: &Path, count: usize) {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .busy_timeout(Duration::from_secs(15));
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("bulk connect");
    let mut tx = pool.begin().await.expect("bulk begin");
    for i in 1..=count {
        sqlx::query("INSERT INTO os_groups_groups (GroupID, Name) VALUES (?, ?)")
            .bind(bulk_id(i).to_string())
            .bind(format!("bulk-{i}"))
            .execute(&mut *tx)
            .await
            .expect("bulk insert");
    }
    tx.commit().await.expect("bulk commit");
    pool.close().await;
}

/// The odd `GroupID` spellings, inserted as raw text so the read path of
/// both sides is the plugins' `UUID.TryParse`.
async fn insert_odd_rows(path: &Path) {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .busy_timeout(Duration::from_secs(15));
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("raw connect");
    for (id, name, _) in ODD_ROWS {
        sqlx::query("INSERT INTO os_groups_groups (GroupID, Name, ShowInList) VALUES (?, ?, 1)")
            .bind(id)
            .bind(name)
            .execute(&pool)
            .await
            .expect("raw insert");
    }
    pool.close().await;
}

/// The invite with the unparseable `TMStamp` text, inserted raw so neither
/// write path can refuse it.
async fn insert_garbage_stamp(path: &Path) {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .busy_timeout(Duration::from_secs(15));
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("stamp connect");
    sqlx::query(
        "INSERT INTO os_groups_invites (InviteID, GroupID, RoleID, PrincipalID, TMStamp) \
         VALUES (?, ?, ?, ?, 'not-a-date')",
    )
    .bind(GARBAGE_INVITE)
    .bind(G1)
    .bind(R1)
    .bind("garbage@grid.test")
    .execute(&pool)
    .await
    .expect("garbage stamp insert");
    pool.close().await;
}

/// The row `insert_garbage_stamp` writes, as a read must answer it: the
/// stored text, verbatim.
fn garbage_invite() -> InvitationData {
    InvitationData {
        invite_id: uuid(GARBAGE_INVITE),
        group_id: uuid(G1),
        role_id: uuid(R1),
        principal_id: "garbage@grid.test".to_string(),
        data: data_map(&[("TMStamp", "not-a-date")]),
    }
}

async fn raw_pool(path: &Path) -> sqlx::sqlite::SqlitePool {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .busy_timeout(Duration::from_secs(15));
    sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .expect("raw connect")
}

/// The integer-rendering probes, inserted with plain SQL so neither write
/// path converts or refuses the raw text first; the column's affinity then
/// decides the stored type, exactly as it does for the plugin's writes.
async fn insert_integer_probe_rows(path: &Path) {
    let pool = raw_pool(path).await;
    for (index, (id, raw, _)) in FEE_PROBES.iter().enumerate() {
        sqlx::query("INSERT INTO os_groups_groups (GroupID, Name, MembershipFee) VALUES (?, ?, ?)")
            .bind(*id)
            .bind(format!("fee-probe-{}", index + 1))
            .bind(*raw)
            .execute(&pool)
            .await
            .expect("fee probe insert");
    }
    for (role_id, raw, _) in &POWERS_PROBES {
        sqlx::query("INSERT INTO os_groups_roles (GroupID, RoleID, Powers) VALUES (?, ?, ?)")
            .bind(PROBE_GROUP)
            .bind(*role_id)
            .bind(*raw)
            .execute(&pool)
            .await
            .expect("powers probe insert");
    }
    for (principal_id, raw, _) in &CONTRIBUTION_PROBES {
        sqlx::query(
            "INSERT INTO os_groups_membership (GroupID, PrincipalID, Contribution) VALUES (?, ?, ?)",
        )
        .bind(PROBE_GROUP)
        .bind(*principal_id)
        .bind(*raw)
        .execute(&pool)
        .await
        .expect("contribution probe insert");
    }
    for (principal_id, raw, _) in &BAN_PROBES {
        sqlx::query("INSERT INTO os_groups_bans (GroupID, PrincipalID, BanTime) VALUES (?, ?, ?)")
            .bind(PROBE_GROUP)
            .bind(*principal_id)
            .bind(*raw)
            .execute(&pool)
            .await
            .expect("ban probe insert");
    }
    sqlx::query(
        "INSERT INTO os_groups_notices (GroupID, NoticeID, TMStamp, FromName, HasAttachment, AttachmentType) \
         VALUES (?, ?, '-5', 'probe', '1.9', '4294967296')",
    )
    .bind(PROBE_GROUP)
    .bind(PROBE_NOTICE)
    .execute(&pool)
    .await
    .expect("notice probe insert");
    pool.close().await;
}

/// The probe rows as reads must answer them: the third literal of every
/// probe tuple, over the columns' defaults.
fn probe_groups() -> Vec<GroupData> {
    FEE_PROBES
        .iter()
        .enumerate()
        .map(|(index, (id, _, answer))| {
            group_data(
                uuid(id),
                &format!("fee-probe-{}", index + 1),
                &[("MembershipFee", answer)],
            )
        })
        .collect()
}

fn probe_roles() -> Vec<RoleData> {
    POWERS_PROBES
        .iter()
        .map(|(role_id, _, answer)| {
            role_data_with(uuid(PROBE_GROUP), uuid(role_id), &[("Powers", answer)])
        })
        .collect()
}

fn probe_members() -> Vec<MembershipData> {
    CONTRIBUTION_PROBES
        .iter()
        .map(|(principal_id, _, answer)| {
            membership_data(uuid(PROBE_GROUP), principal_id, &[("Contribution", answer)])
        })
        .collect()
}

fn probe_bans() -> Vec<BanData> {
    BAN_PROBES
        .iter()
        .map(|(principal_id, _, answer)| {
            ban_data(uuid(PROBE_GROUP), principal_id, &[("BanTime", answer)])
        })
        .collect()
}

fn probe_notice() -> NoticeData {
    NoticeData {
        group_id: uuid(PROBE_GROUP),
        notice_id: uuid(PROBE_NOTICE),
        data: data_map(&[
            ("TMStamp", "-5"),
            ("FromName", "probe"),
            ("Subject", ""),
            ("Message", ""),
            ("HasAttachment", "1"),
            ("AttachmentType", "0"),
            ("AttachmentName", ""),
            ("AttachmentItemID", ""),
            ("AttachmentOwnerID", ""),
        ]),
    }
}

fn expected_odd_groups() -> Vec<GroupData> {
    ODD_ROWS
        .iter()
        .map(|(_, name, id)| group_data(uuid(id), name, &[("ShowInList", "1")]))
        .collect()
}

fn without_tmstamp(row: &InvitationData) -> InvitationData {
    let mut clone = row.clone();
    clone.data.remove("TMStamp");
    clone
}

/// The invite's `TMStamp` is the one `timestamp`-declared column: the
/// plugin's reader converts it through System.Data.SQLite to a `DateTime`
/// and `ToString()` renders the current culture, which the cross-read forces
/// to invariant (`MM/dd/yyyy HH:mm:ss`). The store answers the stored text.
/// Both spellings parse to the same instant here.
fn parse_stamp(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%m/%d/%Y %H:%M:%S"))
        .unwrap_or_else(|error| panic!("TMStamp {text:?} is not a timestamp: {error}"))
}

/// The invite's `TMStamp` is the column's `CURRENT_TIMESTAMP` default: UTC
/// within two minutes of now, in either spelling.
fn assert_current_stamp(text: &str) {
    let stamp = parse_stamp(text);
    let drift = (Utc::now() - stamp.and_utc()).num_seconds();
    assert!(
        (-120..=120).contains(&drift),
        "TMStamp {text} drifts {drift}s from now"
    );
}

fn ids_of(rows: &[Uuid]) -> BTreeSet<Uuid> {
    rows.iter().copied().collect()
}

async fn search_ids(store: &GroupsStore, pattern: &str) -> BTreeSet<Uuid> {
    store
        .retrieve_groups(pattern)
        .await
        .expect("search")
        .iter()
        .map(|row| row.group_id)
        .collect()
}

// The guard is the first element of the tuple: tests destructure it first,
// and locals drop in reverse declaration order, so the guard outlives the
// store and its connection pool and removes the folder only after the
// database handles are closed.
async fn open_sqlite() -> (ferroan_testkit::TempDir, GroupsStore, PathBuf) {
    let dir = ferroan_testkit::TempDir::new("ferroan-groups");
    let path = dir.path().join("os_groups_Store.db");
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/os_groups_Store.db");
    std::fs::copy(&source, &path).expect("copy fixture");
    let store = open_sqlite_at(&path).await;
    (dir, store, path)
}

async fn open_sqlite_at(path: &Path) -> GroupsStore {
    let pool = ferroan_db::open_sqlite_file(path, &["os_groups_Store"])
        .await
        .expect("open sqlite");
    GroupsStore::open(pool).expect("store")
}

#[test]
fn the_escape_and_pattern_builders_match_the_plugin() {
    // SQLiteGroupsData.EscapeLike (215) and the bound pattern (81).
    assert_eq!(escape_like(r"a\b"), r"a\\b");
    assert_eq!(escape_like("50%_off"), "50\\%\\_off");
    assert_eq!(escape_like("'\""), "'\"");
    assert_eq!(escape_like(""), "");
    assert_eq!(search_pattern("x"), "%x%");
    assert_eq!(search_pattern("50%_off'\\"), "%50\\%\\_off'\\\\%");
    assert_eq!(search_pattern(""), "%%");
}

#[test]
fn omv_uuid_matches_the_probed_tryparse_spellings() {
    // The .NET 10 probe of the pin's UtopiaSkye.OpenMetaverse 1.2.9
    // `UUID.TryParse`, which `SQLiteGenericTableHandler.DoQuery` applies to
    // every read id.
    let nil = "00000000-0000-0000-0000-000000000000";
    let cases = [
        (
            "00000000-0000-0000-0000-00000000000a",
            "00000000-0000-0000-0000-00000000000a",
        ),
        (
            "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA",
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
        ),
        (
            "0000000000000000000000000000000a",
            "00000000-0000-0000-0000-00000000000a",
        ),
        (
            " 00000000-0000-0000-0000-00000000000a",
            "00000000-0000-0000-0000-00000000000a",
        ),
        (
            "00000000-0000-0000-0000-00000000000a  ",
            "00000000-0000-0000-0000-00000000000a",
        ),
        (
            "00000000-0000-0000-0000-00000000000a     ",
            "00000000-0000-0000-0000-00000000000a",
        ),
        ("{00000000-0000-0000-0000-00000000000a}", nil),
        ("(00000000-0000-0000-0000-00000000000a)", nil),
        ("urn:uuid:00000000-0000-0000-0000-00000000000a", nil),
        ("not-a-uuid", nil),
        ("", nil),
        ("\t00000000-0000-0000-0000-00000000000a", nil),
        ("0000000-0000-0000-0000-000000000000a", nil),
        ("00000000-0000-0000-0000-00000000000g", nil),
        (
            " 0000000000000000000000000000000a ",
            "00000000-0000-0000-0000-00000000000a",
        ),
    ];
    for (input, expected) in cases {
        assert_eq!(omv_uuid(input).to_string(), expected, "omv_uuid({input:?})");
    }
}

/// OpenMetaverse's `UUID(string)` constructor, probed apart from
/// `UUID.TryParse` on the pin's `UtopiaSkye.OpenMetaverse.Types` 1.2.9
/// (`lib/net10.0`) under .NET 10.0.114. Every case below is one the probe
/// answers, and the two entry points are compared on each: where the probe has
/// the constructor accept and `TryParse` answer nil, this test holds both
/// halves, so unifying the two mirrors turns it red.
#[test]
fn omv_uuid_ctor_matches_the_probed_constructor_spellings() {
    const D: &str = "00000000-0000-4000-8000-00000000000a";
    const C: &str = "0000000000004000800000000000000a";
    const DASHED: &str = "00000000-0000-4000-8000-00000000000a";
    const NIL: &str = "00000000-0000-0000-0000-000000000000";
    const UPPER: &str = "ffffffff-ffff-4fff-bfff-ffffffffffff";

    // The tails the probe constructs from and `UUID.TryParse` answers nil for.
    // Each one is a text the pin's handlers accept and a strict parse refuses,
    // which is the whole of the divergence.
    let tails = [
        "x",
        "\n",
        "\r\n",
        "\t",
        "\0",
        "\0\0",
        "zzzz",
        ";http://grid/;Name",
        ";extra;more",
        ";http://grid/;Name and more",
        " ",
        "  ",
        " x",
        "-",
        "0000",
        "00000000",
    ];

    // (text, the constructor's answer). A refusal is the FormatException the
    // pin throws and `Dispatch` catches into the failure document.
    let mut accepted: Vec<(String, &str)> = vec![(D.to_string(), DASHED)];
    for tail in tails {
        accepted.push((format!("{D}{tail}"), DASHED));
        accepted.push((format!("{C}{tail}"), DASHED));
    }
    accepted.extend([
        // ASCII space padding on either side, any number of leading ones.
        (format!(" {D}"), DASHED),
        (format!("  {D}"), DASHED),
        (format!("   {D}"), DASHED),
        (format!(" {C}"), DASHED),
        (format!("  {C}"), DASHED),
        (format!(" {C}x"), DASHED),
        // A 40-character text whose first 36 are a dashed id, and 33 hex
        // digits whose first 32 are the id. Both answer the `4000-8000` id, not
        // the zero one: the tail is dropped, not read.
        (
            "00000000-0000-4000-8000-0000000000000000".to_string(),
            "00000000-0000-4000-8000-000000000000",
        ),
        (
            "00000000000040008000000000000000a".to_string(),
            "00000000-0000-4000-8000-000000000000",
        ),
        // Either case, dashed and compact.
        ("FFFFFFFF-FFFF-4FFF-BFFF-FFFFFFFFFFFF".to_string(), UPPER),
        ("FFFFFFFFFFFF4FFFBFFFFFFFFFFFFFFF".to_string(), UPPER),
        ("FfffFfff-FFFF-4fff-BFFF-FfffffffFfff".to_string(), UPPER),
        // The zero id, which `IsZero` compares by bytes.
        (NIL.to_string(), NIL),
        ("00000000000000000000000000000000".to_string(), NIL),
        ("00000000000000000000000000000000x".to_string(), NIL),
        (C.to_string(), DASHED),
        // A tail of any length at all.
        (format!("{D}{}", "z".repeat(1000)), DASHED),
        (format!("{C}{}", "z".repeat(1000)), DASHED),
    ]);
    for (input, expected) in &accepted {
        assert_eq!(
            omv_uuid_ctor(input).map(|id| id.to_string()),
            Ok(expected.to_string()),
            "omv_uuid_ctor({input:?})"
        );
    }

    // Only U+0020 is skipped. Every other space character throws, and so does
    // a whitespace character Rust's `trim_start` would take.
    for lead in [
        "\t", "\n", "\r", "\u{b}", "\u{c}", "\u{a0}", "\u{2003}", "\u{3000}",
    ] {
        let text = format!("{lead}{D}");
        assert!(omv_uuid_ctor(&text).is_err(), "omv_uuid_ctor({text:?})");
    }
    // The forms and the near misses both entry points refuse.
    let other: Vec<String> = [
        format!("{{{D}}}"),
        format!("({D})"),
        format!("urn:uuid:{D}"),
        "not-a-uuid".to_string(),
        String::new(),
        "   ".to_string(),
        " - ".to_string(),
        format!("+{D}"),
        format!("+{C}"),
        // 31 to 35 characters: too short for either branch.
        D[..35].to_string(),
        D[..34].to_string(),
        D[..33].to_string(),
        D[..32].to_string(),
        D[..31].to_string(),
        C[..31].to_string(),
        // A non-hex digit inside the first 36, and a dash at the wrong place.
        "00000000-0000-4000-8000-00000000000z".to_string(),
        "z0000000-0000-4000-8000-00000000000a".to_string(),
        "000000000-000-4000-8000-00000000000a".to_string(),
        "000000000000-4000800000000000000a".to_string(),
        "00000000-000\t-4000-8000-00000000000a".to_string(),
    ]
    .into_iter()
    .collect();
    for input in &other {
        assert!(
            omv_uuid_ctor(input).is_err(),
            "omv_uuid_ctor({input:?}) must refuse"
        );
    }

    // The two mirrors are not the same rule, and the difference is the whole of
    // this fix: every text below constructs in the pin and answers nil from
    // `TryParse`, so a sent or stored id with a tail reaches the record here and
    // the failure document there. Unifying the two mirrors turns this red.
    for tail in ["x", "\n", "\r\n", "\t", "zzzz", ";http://grid/;Name"] {
        for base in [D, C] {
            let input = format!("{base}{tail}");
            assert!(
                omv_uuid_ctor(&input).is_ok(),
                "omv_uuid_ctor({input:?}) must construct"
            );
            assert_eq!(
                omv_uuid(&input),
                uuid::Uuid::nil(),
                "omv_uuid({input:?}) must stay nil, or the two mirrors were unified"
            );
        }
    }
}

#[tokio::test]
async fn groups_plugins_match_the_pin() {
    let (_dir, store, path) = open_sqlite().await;
    store.wipe().await.expect("wipe");

    // A realm is one identifier; the pool must be SQLite.
    for bad in ["", "os groups", "os_groups;drop", &"A".repeat(65)] {
        let pool = ferroan_db::open_sqlite_file(&path, &["os_groups_Store"])
            .await
            .expect("realm pool");
        assert!(
            matches!(GroupsStore::new(pool, bad), Err(StoreError::Realm)),
            "realm {bad:?} was accepted"
        );
    }

    // The odd spellings, read through the store's TryParse path.
    insert_odd_rows(&path).await;
    let odd = store.retrieve_groups("oddcase-").await.expect("odd search");
    assert_eq!(odd, expected_odd_groups());

    let base = write_base_rows(&store).await;
    let g = |i: usize| base.groups[i].group_id;

    // Groups: by id, missing, by name (case-sensitive, as BINARY `=`).
    assert_eq!(
        store.retrieve_group(g(0)).await.expect("group"),
        Some(base.groups[0].clone())
    );
    assert!(
        store
            .retrieve_group(uuid(MISSING))
            .await
            .expect("missing group")
            .is_none()
    );
    assert_eq!(
        store
            .retrieve_group_by_name("50%_off deal")
            .await
            .expect("name")
            .map(|row| row.group_id),
        Some(g(0))
    );
    assert!(
        store
            .retrieve_group_by_name("50%_OFF DEAL")
            .await
            .expect("cased name")
            .is_none()
    );

    // Search: the escaped literal readings, the case folding, the unlisted
    // exclusion and the count's `Location = ''`.
    let listed: BTreeSet<Uuid> = [1, 2, 3, 4, 6, 7, 8, 9]
        .iter()
        .map(|n| uuid(&format!("00000000-0000-4000-8000-00000000000{n}")))
        .chain((1..=8).map(|n| uuid(ODD_ROWS[n - 1].2)))
        .collect();
    let cases: [(&str, &[&str]); 18] = [
        ("", &[]),
        ("off", &[G1, G2]),
        ("OFF", &[G1, G2]),
        ("50%_off", &[G1]),
        ("under_score", &[G3]),
        ("underXscore", &[G4]),
        ("'", &[G8]),
        ("\\", &[G7]),
        ("back\\slash", &[G7]),
        ("CAFÉ", &[]),
        ("café", &[G6]),
        ("GROUP", &[G6]),
        ("O'CLOCK", &[G8]),
        ("%", &[G1]),
        // The literal `_` matches G1's name too: "50%_off deal" holds one.
        ("_", &[G1, G3]),
        ("deal", &[G1, G2, G3, G4]),
        ("limits", &[]),
        ("elsewhere", &[G9]),
    ];
    for (pattern, expected) in cases {
        let expected: BTreeSet<Uuid> = expected.iter().map(|id| uuid(id)).collect();
        let expected = if pattern.is_empty() {
            listed.clone()
        } else {
            expected
        };
        assert_eq!(
            search_ids(&store, pattern).await,
            expected,
            "search {pattern:?} diverged"
        );
    }
    // The empty pattern answers in engine order: the odd rows were inserted
    // first, then the base groups.
    let all = store.retrieve_groups("").await.expect("all listed");
    let order: Vec<Uuid> = all.iter().map(|row| row.group_id).collect();
    assert_eq!(order.len(), 16);
    assert_eq!(
        order[..8],
        (1..=8).map(|n| uuid(ODD_ROWS[n - 1].2)).collect::<Vec<_>>()
    );

    assert_eq!(store.groups_count().await.expect("count"), 16);

    // Membership.
    assert_eq!(
        store.retrieve_member(g(0), AGENT).await.expect("member"),
        Some(base.members[0].clone())
    );
    assert!(
        store
            .retrieve_member(g(0), "AGENT@grid.test")
            .await
            .expect("cased member")
            .is_none()
    );
    let members = store.retrieve_members(g(0)).await.expect("members");
    assert_eq!(members.len(), 2);
    assert!(members.iter().all(|row| row.group_id == g(0)));
    assert!(members.contains(&base.members[0]) && members.contains(&base.members[1]));
    assert_eq!(
        store
            .retrieve_memberships(AGENT)
            .await
            .expect("memberships"),
        vec![base.members[0].clone()]
    );
    assert_eq!(store.member_count(g(0)).await.expect("member count"), 2);
    assert!(
        store
            .store_member(&membership_data(g(0), TEMP, &[]))
            .await
            .expect("store temp member")
    );
    assert_eq!(store.member_count(g(0)).await.expect("temp count"), 3);
    assert!(store.delete_member(g(0), TEMP).await.expect("delete temp"));
    assert!(
        !store
            .delete_member(g(0), TEMP)
            .await
            .expect("second temp delete")
    );
    assert_eq!(store.member_count(g(0)).await.expect("count after"), 2);

    // Roles.
    assert_eq!(
        store.retrieve_role(g(0), uuid(R1)).await.expect("role"),
        Some(base.roles[0].clone())
    );
    assert!(
        store
            .retrieve_role(g(0), uuid(R9))
            .await
            .expect("absent role")
            .is_none()
    );
    let roles = store.retrieve_roles(g(0)).await.expect("roles");
    assert_eq!(roles.len(), 2);
    assert!(roles.contains(&base.roles[0]) && roles.contains(&base.roles[1]));
    assert_eq!(store.role_count(g(0)).await.expect("role count"), 2);
    assert!(
        store
            .store_role(&role_data_with(g(0), uuid(R9), &[("Name", "Throwaway")]))
            .await
            .expect("store throwaway role")
    );
    assert_eq!(store.role_count(g(0)).await.expect("throwaway count"), 3);
    assert!(
        store
            .delete_role(g(0), uuid(R9))
            .await
            .expect("delete role")
    );
    assert!(
        !store
            .delete_role(g(0), uuid(R9))
            .await
            .expect("second role delete")
    );
    assert_eq!(store.role_count(g(0)).await.expect("count after roles"), 2);

    // Role memberships.
    let all_rm = store
        .retrieve_roles_members(g(0))
        .await
        .expect("all role members");
    assert_eq!(all_rm.len(), 2);
    assert!(all_rm.contains(&base.memberships[0]) && all_rm.contains(&base.memberships[1]));
    assert_eq!(
        store
            .retrieve_role_members(g(0), uuid(R1))
            .await
            .expect("role members"),
        vec![base.memberships[0].clone()]
    );
    assert_eq!(
        store
            .retrieve_member_roles(g(0), AGENT)
            .await
            .expect("member roles"),
        vec![base.memberships[0].clone()]
    );
    assert_eq!(
        store
            .retrieve_role_member(g(0), uuid(R1), AGENT)
            .await
            .expect("one role member"),
        Some(base.memberships[0].clone())
    );
    assert!(
        store
            .retrieve_role_member(g(0), uuid(R1), OTHER)
            .await
            .expect("wrong principal")
            .is_none()
    );
    assert_eq!(
        store
            .role_member_count(g(0), uuid(R1))
            .await
            .expect("rm count"),
        1
    );
    assert!(
        store
            .delete_role_member(&base.memberships[2])
            .await
            .expect("delete role member")
    );
    assert!(
        !store
            .delete_role_member(&base.memberships[2])
            .await
            .expect("second role member delete")
    );
    assert!(
        store
            .delete_member_all_roles(g(0), OTHER)
            .await
            .expect("delete all roles")
    );
    assert_eq!(
        store.retrieve_roles_members(g(0)).await.expect("remaining"),
        vec![base.memberships[0].clone()]
    );

    // Principals.
    assert_eq!(
        store.retrieve_principal(AGENT).await.expect("principal"),
        Some(base.principal.clone())
    );
    assert!(
        store
            .retrieve_principal("missing@grid.test")
            .await
            .expect("absent")
            .is_none()
    );
    assert!(
        store
            .store_principal(&PrincipalData {
                principal_id: TEMP2.to_string(),
                active_group_id: g(0),
            })
            .await
            .expect("store temp principal")
    );
    assert!(
        store
            .delete_principal(TEMP2)
            .await
            .expect("delete principal")
    );
    assert!(
        !store
            .delete_principal(TEMP2)
            .await
            .expect("second principal delete")
    );

    // Invites.
    let inv1 = store.retrieve_invitation(uuid(INV1)).await.expect("inv1");
    let inv1 = inv1.expect("the row exists");
    assert_current_stamp(inv1.data.get("TMStamp").expect("TMStamp default"));
    assert_eq!(without_tmstamp(&inv1), without_tmstamp(&base.invites[0]));
    let inv2 = store
        .retrieve_invitation(uuid(INV2))
        .await
        .expect("inv2")
        .expect("row");
    assert_eq!(inv2.data["TMStamp"], "2020-01-01 00:00:00");
    let of_group = store
        .retrieve_invitation_of(g(0), INVITEE)
        .await
        .expect("of group")
        .expect("row");
    assert_current_stamp(of_group.data.get("TMStamp").expect("TMStamp"));
    assert_eq!(
        without_tmstamp(&of_group),
        without_tmstamp(&base.invites[0])
    );
    assert!(
        store
            .retrieve_invitation_of(uuid(G9), INVITEE)
            .await
            .expect("no invite")
            .is_none()
    );
    assert!(
        store
            .store_invitation(&invitation_data(uuid(INV4), g(0), uuid(R1), FOURTH, None))
            .await
            .expect("store inv4")
    );
    assert!(
        store
            .delete_invite(uuid(INV4))
            .await
            .expect("delete invite")
    );
    assert!(
        !store
            .delete_invite(uuid(INV4))
            .await
            .expect("second invite delete")
    );
    store
        .delete_old_invites()
        .await
        .expect("delete old invites");
    assert!(
        store
            .retrieve_invitation(uuid(INV2))
            .await
            .expect("old invite gone")
            .is_none()
    );
    assert!(
        store
            .retrieve_invitation(uuid(INV1))
            .await
            .expect("new invite stays")
            .is_some()
    );
    assert!(
        store
            .retrieve_invitation(uuid(INV3))
            .await
            .expect("inv3 stays")
            .is_some()
    );

    // Notices.
    assert_eq!(
        store.retrieve_notice(uuid(NOT1)).await.expect("notice"),
        Some(base.notices[0].clone())
    );
    assert!(
        store
            .retrieve_notice(uuid("00000000-0000-4000-8000-000000009998"))
            .await
            .expect("absent notice")
            .is_none()
    );
    let notices = store.retrieve_notices(g(0)).await.expect("notices");
    assert_eq!(notices.len(), 3);
    store
        .delete_old_notices()
        .await
        .expect("delete old notices");
    let notices = store.retrieve_notices(g(0)).await.expect("notices after");
    assert_eq!(notices.len(), 2);
    assert!(notices.contains(&base.notices[0]) && notices.contains(&base.notices[2]));
    assert!(
        store
            .delete_notice(uuid(NOT3))
            .await
            .expect("delete notice")
    );
    assert!(
        !store
            .delete_notice(uuid(NOT3))
            .await
            .expect("second notice delete")
    );
    assert_eq!(
        store
            .retrieve_notices(g(0))
            .await
            .expect("one notice")
            .len(),
        1
    );

    // Bans.
    let bans = store.retrieve_bans(g(0)).await.expect("bans");
    assert_eq!(bans.len(), 2);
    assert!(bans.contains(&base.bans[0]) && bans.contains(&base.bans[1]));
    assert_eq!(
        store.retrieve_ban(g(0), BANNED).await.expect("one ban"),
        Some(base.bans[0].clone())
    );
    assert!(
        store
            .retrieve_ban(g(0), "nobody@grid.test")
            .await
            .expect("no ban")
            .is_none()
    );
    assert!(store.delete_ban(g(0), BANNED2).await.expect("delete ban"));
    assert!(
        !store
            .delete_ban(g(0), BANNED2)
            .await
            .expect("second ban delete")
    );
    assert_eq!(
        store.retrieve_bans(g(0)).await.expect("bans after").len(),
        1
    );

    // The combinations the SQLite plugin answers null.
    assert!(
        store
            .retrieve_principal_group_membership(AGENT, g(0))
            .await
            .expect("combo")
            .is_none()
    );
    assert!(
        store
            .retrieve_principal_group_memberships(AGENT)
            .await
            .expect("combos")
            .is_none()
    );

    // REPLACE semantics: the second store omits the columns, and the row
    // answers the defaults again.
    let first = group_data(
        uuid(G10),
        "Defaults test",
        &[
            ("ShowInList", "1"),
            ("MembershipFee", "100"),
            ("Charter", "c"),
        ],
    );
    assert!(store.store_group(&first).await.expect("store defaults"));
    assert_eq!(
        store
            .retrieve_group(uuid(G10))
            .await
            .expect("read defaults"),
        Some(first.clone())
    );
    let second = group_data(uuid(G10), "Defaults test", &[]);
    assert!(store.store_group(&second).await.expect("replace defaults"));
    assert_eq!(
        store
            .retrieve_group(uuid(G10))
            .await
            .expect("read replaced"),
        Some(second)
    );

    // A `Data` key outside the table's columns is refused before the
    // statement; the plugin's statement fails in SQLite instead.
    let mut bogus = base.groups[0].clone();
    bogus.data.insert("Bogus".to_string(), "1".to_string());
    assert!(matches!(
        store.store_group(&bogus).await,
        Err(StoreError::Column(name)) if name == "Bogus"
    ));
    let mut declared = base.groups[0].clone();
    declared
        .data
        .insert("GroupID".to_string(), MISSING.to_string());
    assert!(matches!(
        store.store_group(&declared).await,
        Err(StoreError::Column(name)) if name == "GroupID"
    ));
    let mut bogus_member = base.members[0].clone();
    bogus_member
        .data
        .insert("NoSuch".to_string(), "1".to_string());
    assert!(matches!(
        store.store_member(&bogus_member).await,
        Err(StoreError::Column(_))
    ));
    assert_eq!(
        store.retrieve_group(g(0)).await.expect("intact"),
        Some(base.groups[0].clone())
    );

    // The batch lookups: duplicates asked once, absent ids left out.
    let batch = store
        .retrieve_groups_by_id(&[g(0), g(0), g(1), uuid(MISSING)])
        .await
        .expect("batch");
    assert_eq!(batch.len(), 2);
    assert!(batch.contains(&base.groups[0]) && batch.contains(&base.groups[1]));
    let roles_batch = store
        .retrieve_roles_of_groups(&[g(0), g(0), g(1)])
        .await
        .expect("roles batch");
    assert_eq!(roles_batch.len(), 3);
    assert_eq!(
        store
            .retrieve_principal_roles(AGENT)
            .await
            .expect("principal roles"),
        vec![base.memberships[0].clone()]
    );

    // More than one `GroupsBatch.Size`: 501 groups come back whole, with
    // their duplicates collapsed, and unlisted bulk groups stay out of the
    // search.
    seed_bulk_groups(&path, 501).await;
    let mut asked = vec![uuid(MISSING)];
    for i in 1..=501 {
        asked.push(bulk_id(i));
        asked.push(bulk_id(i));
    }
    let found = store
        .retrieve_groups_by_id(&asked)
        .await
        .expect("bulk batch");
    assert_eq!(found.len(), 501);
    assert_eq!(
        ids_of(&found.iter().map(|row| row.group_id).collect::<Vec<_>>()),
        (1..=501).map(bulk_id).collect()
    );
    assert!(
        store
            .retrieve_groups("bulk-")
            .await
            .expect("unlisted bulk")
            .is_empty()
    );
    for i in 1..=3 {
        assert!(
            store
                .store_role(&role_data_with(
                    bulk_id(i),
                    bulk_role_id(i),
                    &[("Name", "Bulk"), ("Powers", "1")]
                ))
                .await
                .expect("bulk role")
        );
    }
    let bulk_roles = store
        .retrieve_roles_of_groups(&asked)
        .await
        .expect("bulk roles batch");
    assert_eq!(bulk_roles.len(), 3);
    assert_eq!(
        ids_of(&bulk_roles.iter().map(|row| row.role_id).collect::<Vec<_>>()),
        (1..=3).map(bulk_role_id).collect()
    );

    // Deleting a group removes its row and answers false the second time.
    assert!(
        store
            .store_group(&group_data(uuid(G11), "temp group", &[]))
            .await
            .expect("store temp group")
    );
    assert!(store.delete_group(uuid(G11)).await.expect("delete group"));
    assert!(
        !store
            .delete_group(uuid(G11))
            .await
            .expect("second group delete")
    );
    assert!(
        store
            .retrieve_group(uuid(G11))
            .await
            .expect("gone")
            .is_none()
    );

    // The store answers an unparseable invite `TMStamp` as the stored text;
    // the plugin's reader throws on it, which the cross-read covers.
    insert_garbage_stamp(&path).await;
    assert_eq!(
        store
            .retrieve_invitation(uuid(GARBAGE_INVITE))
            .await
            .expect("garbage stamp"),
        Some(garbage_invite())
    );

    store.wipe().await.expect("wipe");
    store.close().await;
}

/// The declared integer columns answer the way the plugin's reader converts
/// them: an `int(N)` column as the `Int32` value it wraps to, `Powers` as
/// the `Int64` that saturates in both directions, and the numeric prefix,
/// truncation toward zero and the empty and non-numeric texts as the
/// integer read of the stored value answers. The literals are the pinned
/// plugin's, probed through `tools/groups-oracle` at Pin10;
/// `cross_integer_columns` compares both sides over these same rows on
/// every cross-read run, so a rendering that drifts from the plugin fails
/// there and this test fails here.
#[tokio::test]
async fn groups_integer_columns_render_like_the_plugin() {
    let (_dir, store, path) = open_sqlite().await;
    store.wipe().await.expect("wipe");
    insert_integer_probe_rows(&path).await;

    for expected in probe_groups() {
        let answer = expected.data["MembershipFee"].clone();
        assert_eq!(
            store
                .retrieve_group(expected.group_id)
                .await
                .expect("fee probe"),
            Some(expected),
            "MembershipFee {answer} rendered differently"
        );
    }
    for expected in probe_roles() {
        let answer = expected.data["Powers"].clone();
        assert_eq!(
            store
                .retrieve_role(expected.group_id, expected.role_id)
                .await
                .expect("powers probe"),
            Some(expected),
            "Powers {answer} rendered differently"
        );
    }
    for expected in probe_members() {
        let answer = expected.data["Contribution"].clone();
        assert_eq!(
            store
                .retrieve_member(expected.group_id, &expected.principal_id)
                .await
                .expect("contribution probe"),
            Some(expected),
            "Contribution {answer} rendered differently"
        );
    }
    // The ban list answers in engine order, not insertion order.
    let bans = store
        .retrieve_bans(uuid(PROBE_GROUP))
        .await
        .expect("ban probes");
    let expected_bans = probe_bans();
    assert_eq!(bans.len(), expected_bans.len());
    for expected in &expected_bans {
        assert!(bans.contains(expected), "ban probe {expected:?}");
    }
    assert_eq!(
        store
            .retrieve_notice(uuid(PROBE_NOTICE))
            .await
            .expect("notice probe"),
        Some(probe_notice())
    );

    store.wipe().await.expect("wipe");
    store.close().await;
}

const H1_NAME: &str = "oracle group %_\\'quote";
const H2_NAME: &str = "oracle second group";

#[tokio::test]
async fn groups_plugins_cross_read() {
    let Ok(oracle) = std::env::var("FERROAN_GROUPS_ORACLE") else {
        eprintln!("FERROAN_GROUPS_ORACLE is unset; groups cross-read was not run");
        return;
    };
    if oracle.is_empty() || std::env::var("FERROAN_GROUPS_CROSS").ok().as_deref() != Some("1") {
        eprintln!("FERROAN_GROUPS_CROSS is unset; groups cross-read was not run");
        return;
    }
    let (_dir, store, path) = open_sqlite().await;
    let ado = format!("Data Source={};Version=3;Pooling=False;", path.display());
    store.wipe().await.expect("wipe");
    insert_odd_rows(&path).await;
    let base = write_base_rows(&store).await;

    // The pinned plugin reads every table's rows this store wrote.
    store.close().await;
    cross_csharp_reads_rust(&oracle, &ado, &base);

    // The plugin writes; this store reads what it wrote.
    let store = open_sqlite_at(&path).await;
    cross_csharp_writes(&oracle, &ado, &store).await;

    // The search answers the same rows, in the same order, on both sides.
    cross_search_equivalence(&oracle, &ado, &store).await;

    // The batch boundary at GroupsBatch.Size, both directions.
    cross_batch(&oracle, &ado, &store, &path).await;

    // Deletes on both sides leave the same rows.
    cross_deletes(&oracle, &ado, &store).await;

    // Both delete-old windows, run on both sides.
    cross_delete_old(&oracle, &ado, &store).await;

    // A `Data` key outside the schema is refused on both sides, and the row
    // is untouched; the plugin also cannot read an unparseable `TMStamp`.
    cross_refusal(&oracle, &ado, &store, &base, &path).await;

    // The raw integer rows: REAL, out-of-range, empty and non-numeric text
    // in the declared integer columns answer the same strings on both
    // sides, and those strings are the plugin's probed answers.
    cross_integer_columns(&oracle, &ado, &store, &path).await;

    store.wipe().await.expect("wipe");
    store.close().await;
}

/// Phase 1: the plugin reads the rows Rust wrote, over all eight tables.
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
    assert!(got["group"].is_null(), "a missing group answered {}", got);

    let got = csharp(
        oracle,
        ado,
        "retrieve-group-name",
        json!({"name": "50%_off deal"}),
    );
    assert_eq!(parse_group(&got, "group"), Some(base.groups[0].clone()));
    let got = csharp(
        oracle,
        ado,
        "retrieve-group-name",
        json!({"name": "50%_OFF DEAL"}),
    );
    assert!(got["group"].is_null(), "a cased name answered {}", got);

    // The odd spellings: the plugin's own `UUID.TryParse` answers the same
    // ids the store does, in the same engine order.
    let got = csharp(
        oracle,
        ado,
        "retrieve-groups",
        json!({"pattern": "oddcase-"}),
    );
    assert_eq!(parse_groups(&got, "groups"), expected_odd_groups());

    let got = csharp(oracle, ado, "groups-count", json!({}));
    assert_eq!(got["count"], 16, "groups-count answered {got}");

    let got = csharp(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G1, "principal_id": AGENT}),
    );
    assert_eq!(parse_member(&got, "member"), Some(base.members[0].clone()));
    let got = csharp(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G1, "principal_id": "AGENT@grid.test"}),
    );
    assert!(
        got["member"].is_null(),
        "a cased principal answered {}",
        got
    );
    let got = csharp(oracle, ado, "retrieve-members", json!({"group_id": G1}));
    let members = parse_members(&got, "members");
    assert_eq!(members.len(), 2);
    assert!(members.contains(&base.members[0]) && members.contains(&base.members[1]));
    let got = csharp(
        oracle,
        ado,
        "retrieve-memberships",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(
        parse_members(&got, "memberships"),
        vec![base.members[0].clone()]
    );
    let got = csharp(oracle, ado, "member-count", json!({"group_id": G1}));
    assert_eq!(got["count"], 2, "member-count answered {got}");

    let got = csharp(
        oracle,
        ado,
        "retrieve-role",
        json!({"group_id": G1, "role_id": R1}),
    );
    assert_eq!(parse_role(&got, "role"), Some(base.roles[0].clone()));
    let got = csharp(oracle, ado, "retrieve-roles", json!({"group_id": G1}));
    let roles = parse_roles(&got, "roles");
    assert_eq!(roles.len(), 2);
    assert!(roles.contains(&base.roles[0]) && roles.contains(&base.roles[1]));
    let got = csharp(oracle, ado, "role-count", json!({"group_id": G1}));
    assert_eq!(got["count"], 2, "role-count answered {got}");

    let got = csharp(
        oracle,
        ado,
        "retrieve-roles-members",
        json!({"group_id": G1}),
    );
    let memberships = parse_role_members(&got, "roles");
    assert_eq!(memberships.len(), 2);
    assert!(
        memberships.contains(&base.memberships[0]) && memberships.contains(&base.memberships[1])
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-role-members",
        json!({"group_id": G1, "role_id": R1}),
    );
    assert_eq!(
        parse_role_members(&got, "roles"),
        vec![base.memberships[0].clone()]
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-member-roles",
        json!({"group_id": G1, "principal_id": AGENT}),
    );
    assert_eq!(
        parse_role_members(&got, "roles"),
        vec![base.memberships[0].clone()]
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-role-member",
        json!({"group_id": G1, "role_id": R1, "principal_id": AGENT}),
    );
    assert_eq!(
        parse_role_member(&got, "role"),
        Some(base.memberships[0].clone())
    );
    let got = csharp(
        oracle,
        ado,
        "role-member-count",
        json!({"group_id": G1, "role_id": R1}),
    );
    assert_eq!(got["count"], 1, "role-member-count answered {got}");

    let got = csharp(
        oracle,
        ado,
        "retrieve-principal",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(
        parse_principal(&got, "principal"),
        Some(base.principal.clone())
    );

    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV1}),
    );
    let inv1 = parse_invitation(&got, "invitation").expect("inv1");
    assert_current_stamp(inv1.data.get("TMStamp").expect("TMStamp default"));
    assert_eq!(without_tmstamp(&inv1), without_tmstamp(&base.invites[0]));
    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV2}),
    );
    let inv2 = parse_invitation(&got, "invitation").expect("inv2");
    // The explicit stamp comes back in the plugin's culture rendering; the
    // instant is the one the store wrote.
    assert_eq!(
        parse_stamp(inv2.data.get("TMStamp").expect("TMStamp explicit")),
        NaiveDateTime::parse_from_str("2020-01-01 00:00:00", "%Y-%m-%d %H:%M:%S")
            .expect("the fixed stamp"),
        "INV2 answered {inv2:?}"
    );
    assert_eq!(without_tmstamp(&inv2), without_tmstamp(&base.invites[1]));
    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation-of",
        json!({"group_id": G1, "principal_id": INVITEE}),
    );
    let of_group = parse_invitation(&got, "invitation").expect("of group");
    assert_current_stamp(of_group.data.get("TMStamp").expect("TMStamp"));
    assert_eq!(
        without_tmstamp(&of_group),
        without_tmstamp(&base.invites[0])
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation-of",
        json!({"group_id": G2, "principal_id": INVITEE}),
    );
    let inv3 = parse_invitation(&got, "invitation").expect("inv3");
    assert_current_stamp(inv3.data.get("TMStamp").expect("TMStamp default"));
    assert_eq!(without_tmstamp(&inv3), without_tmstamp(&base.invites[2]));

    let got = csharp(oracle, ado, "retrieve-notice", json!({"notice_id": NOT1}));
    assert_eq!(parse_notice(&got, "notice"), Some(base.notices[0].clone()));
    let got = csharp(oracle, ado, "retrieve-notices", json!({"group_id": G1}));
    let notices = parse_notices(&got, "notices");
    assert_eq!(notices.len(), 3);
    assert!(
        notices.contains(&base.notices[0])
            && notices.contains(&base.notices[1])
            && notices.contains(&base.notices[2])
    );

    let got = csharp(oracle, ado, "retrieve-bans", json!({"group_id": G1}));
    let bans = parse_bans(&got, "bans");
    assert_eq!(bans.len(), 2);
    assert!(bans.contains(&base.bans[0]) && bans.contains(&base.bans[1]));
    let got = csharp(
        oracle,
        ado,
        "retrieve-ban",
        json!({"group_id": G1, "principal_id": BANNED}),
    );
    assert_eq!(parse_ban(&got, "ban"), Some(base.bans[0].clone()));

    // The batch lookups answer the same rows; the exact engine order is
    // compared in the batch phase.
    let got = csharp(
        oracle,
        ado,
        "retrieve-groups-by-id",
        json!({"group_ids": [G1, G1, G2, MISSING]}),
    );
    let batch = parse_groups(&got, "groups");
    assert_eq!(batch.len(), 2);
    assert!(batch.contains(&base.groups[0]) && batch.contains(&base.groups[1]));
    let got = csharp(
        oracle,
        ado,
        "retrieve-roles-of-groups",
        json!({"group_ids": [G1, G1, G2]}),
    );
    let roles_batch = parse_roles(&got, "roles");
    assert_eq!(roles_batch.len(), 3);
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal-roles",
        json!({"principal_id": AGENT}),
    );
    let principal_roles = parse_role_members(&got, "roles");
    assert_eq!(principal_roles.len(), 2);
    assert!(
        principal_roles.contains(&base.memberships[0])
            && principal_roles.contains(&base.memberships[2])
    );

    // The combinations the SQLite plugin answers null.
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal-group-membership",
        json!({"principal_id": AGENT, "group_id": G1}),
    );
    assert!(got["membership"].is_null(), "{got}");
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal-group-memberships",
        json!({"principal_id": AGENT}),
    );
    assert!(got["memberships"].is_null(), "{got}");
}

/// Phase 2: the plugin writes over all eight tables; Rust reads the rows
/// back, including the id the plugin normalized to lowercase text.
async fn cross_csharp_writes(oracle: &str, ado: &str, store: &GroupsStore) {
    let h1 = uuid(H1);
    let h2 = uuid(H2);
    let g2 = uuid(G2);
    let r4 = uuid(R4);

    for body in [
        json!({"group_id": H1_UPPER, "data": {"Name": H1_NAME, "ShowInList": "1"}}),
        json!({"group_id": H2, "data": {"Name": H2_NAME, "ShowInList": "1"}}),
    ] {
        let stored = csharp(oracle, ado, "store-group", body);
        assert_eq!(stored["stored"], true, "store-group answered {stored}");
    }
    let stored = csharp(
        oracle,
        ado,
        "store-role",
        json!({"group_id": G2, "role_id": R4, "data": {"Name": "Oracle", "Powers": "3"}}),
    );
    assert_eq!(stored["stored"], true);
    let stored = csharp(
        oracle,
        ado,
        "store-member",
        json!({"group_id": G2, "principal_id": ORACLE_AGENT, "data": {"SelectedRoleID": R4}}),
    );
    assert_eq!(stored["stored"], true);
    let stored = csharp(
        oracle,
        ado,
        "store-role-member",
        json!({"group_id": G2, "role_id": R4, "principal_id": ORACLE_AGENT}),
    );
    assert_eq!(stored["stored"], true);
    let stored = csharp(
        oracle,
        ado,
        "store-principal",
        json!({"principal_id": ORACLE_AGENT, "active_group_id": H1}),
    );
    assert_eq!(stored["stored"], true);
    let stored = csharp(
        oracle,
        ado,
        "store-invitation",
        json!({"invite_id": INV5, "group_id": H2, "role_id": R4, "principal_id": ORACLE_INVITEE, "data": {"TMStamp": "2021-06-01 00:00:00"}}),
    );
    assert_eq!(stored["stored"], true);
    let stored = csharp(
        oracle,
        ado,
        "store-notice",
        json!({"group_id": H2, "notice_id": NOT4, "data": {"TMStamp": "1700000000", "FromName": "oracle"}}),
    );
    assert_eq!(stored["stored"], true);
    let stored = csharp(
        oracle,
        ado,
        "store-ban",
        json!({"group_id": H2, "principal_id": ORBAN, "data": {"BanTime": "1700000001"}}),
    );
    assert_eq!(stored["stored"], true);

    // The uppercase id in the request is stored as `UUID.ToString()` text:
    // lowercase. Rust reads the same rows.
    assert_eq!(
        store.retrieve_group(h1).await.expect("h1"),
        Some(group_data(h1, H1_NAME, &[("ShowInList", "1")]))
    );
    assert_eq!(
        store.retrieve_group(h2).await.expect("h2"),
        Some(group_data(h2, H2_NAME, &[("ShowInList", "1")]))
    );
    assert_eq!(
        store.retrieve_role(g2, r4).await.expect("r4"),
        Some(role_data_with(
            g2,
            r4,
            &[("Name", "Oracle"), ("Powers", "3")]
        ))
    );
    assert_eq!(
        store
            .retrieve_member(g2, ORACLE_AGENT)
            .await
            .expect("oracle member"),
        Some(membership_data(g2, ORACLE_AGENT, &[("SelectedRoleID", R4)]))
    );
    assert_eq!(
        store
            .retrieve_role_member(g2, r4, ORACLE_AGENT)
            .await
            .expect("oracle rm"),
        Some(role_membership(g2, r4, ORACLE_AGENT))
    );
    assert_eq!(
        store
            .retrieve_principal(ORACLE_AGENT)
            .await
            .expect("oracle principal"),
        Some(PrincipalData {
            principal_id: ORACLE_AGENT.to_string(),
            active_group_id: h1,
        })
    );
    let inv5 = store
        .retrieve_invitation(uuid(INV5))
        .await
        .expect("inv5")
        .expect("row");
    assert_eq!(inv5.data["TMStamp"], "2021-06-01 00:00:00");
    assert_eq!(inv5.group_id, h2);
    assert_eq!(inv5.role_id, r4);
    assert_eq!(inv5.principal_id, ORACLE_INVITEE);
    let not4 = store
        .retrieve_notice(uuid(NOT4))
        .await
        .expect("not4")
        .expect("row");
    assert_eq!(not4.group_id, h2);
    assert_eq!(not4.data["TMStamp"], "1700000000");
    assert_eq!(not4.data["FromName"], "oracle");
    assert_eq!(
        not4.data["Subject"], "",
        "an omitted column takes its default"
    );
    assert_eq!(
        store.retrieve_ban(h2, ORBAN).await.expect("ban3"),
        Some(ban_data(h2, ORBAN, &[("BanTime", "1700000001")]))
    );
    assert_eq!(store.member_count(g2).await.expect("g2 members"), 1);
    assert_eq!(store.role_count(g2).await.expect("g2 roles"), 2);
}

/// Phase 3: for every search text, the plugin and the store answer the same
/// rows in the same order.
async fn cross_search_equivalence(oracle: &str, ado: &str, store: &GroupsStore) {
    let patterns = SEARCH_PATTERNS.iter().copied().chain([
        "oracle",
        "oracle group",
        "quoted",
        "guest",
        "owner",
        "bulk-",
        "2020",
        "%\\_",
        "\\\\",
        "''",
        "é",
        "É",
    ]);
    for pattern in patterns {
        let rust_rows = store.retrieve_groups(pattern).await.expect("rust search");
        let got = csharp(oracle, ado, "retrieve-groups", json!({"pattern": pattern}));
        let csharp_rows = parse_groups(&got, "groups");
        assert_eq!(rust_rows, csharp_rows, "search {pattern:?} diverged");
    }
    // The odd rows are in the equivalence too: the plugin's TryParse ids
    // equal the store's.
    let rust_rows = store.retrieve_groups("oddcase-").await.expect("odd search");
    assert_eq!(rust_rows, expected_odd_groups());
}

/// Phase 4: 501 ids span two `GroupsBatch.Size` statements; both sides
/// answer the same rows in the same order, duplicates collapsed once.
async fn cross_batch(oracle: &str, ado: &str, store: &GroupsStore, path: &Path) {
    let bulk_count = BATCH_SIZE + 1;
    seed_bulk_groups(path, bulk_count).await;
    for i in 1..=3 {
        assert!(
            store
                .store_role(&role_data_with(
                    bulk_id(i),
                    bulk_role_id(i),
                    &[("Name", "Bulk"), ("Powers", "1")]
                ))
                .await
                .expect("bulk role")
        );
    }
    let mut asked: Vec<String> = vec![MISSING.to_string()];
    let mut asked_ids = vec![uuid(MISSING)];
    for i in 1..=bulk_count {
        asked.push(bulk_id(i).to_string());
        asked.push(bulk_id(i).to_string());
        asked_ids.push(bulk_id(i));
        asked_ids.push(bulk_id(i));
    }
    let rust_rows = store
        .retrieve_groups_by_id(&asked_ids)
        .await
        .expect("rust batch");
    let got = csharp(
        oracle,
        ado,
        "retrieve-groups-by-id",
        json!({"group_ids": asked}),
    );
    let csharp_rows = parse_groups(&got, "groups");
    assert_eq!(rust_rows, csharp_rows, "the 501-id batch diverged");
    // One more key than `GroupsBatch.Size`: two statements, every id found.
    assert_eq!(csharp_rows.len(), BATCH_SIZE + 1);

    let mut role_asked = asked.clone();
    let mut role_ids = asked_ids.clone();
    for extra in [G1, G2, H1, H2] {
        role_asked.push(extra.to_string());
        role_ids.push(uuid(extra));
    }
    let rust_roles = store
        .retrieve_roles_of_groups(&role_ids)
        .await
        .expect("rust roles batch");
    let got = csharp(
        oracle,
        ado,
        "retrieve-roles-of-groups",
        json!({"group_ids": role_asked}),
    );
    let csharp_roles = parse_roles(&got, "roles");
    assert_eq!(rust_roles, csharp_roles, "the roles batch diverged");
    assert_eq!(csharp_roles.len(), 7);

    let rust_principal = store
        .retrieve_principal_roles(AGENT)
        .await
        .expect("principal roles");
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal-roles",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(parse_role_members(&got, "roles"), rust_principal);
}

/// Phase 5: deletes on both sides leave the same rows behind.
async fn cross_deletes(oracle: &str, ado: &str, store: &GroupsStore) {
    let deleted = csharp(oracle, ado, "delete-group", json!({"group_id": G8}));
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp(oracle, ado, "delete-group", json!({"group_id": G8}));
    assert_eq!(deleted["deleted"], false);
    assert!(
        store
            .retrieve_group(uuid(G8))
            .await
            .expect("g8 gone")
            .is_none()
    );
    let got = csharp(oracle, ado, "retrieve-group", json!({"group_id": G8}));
    assert!(got["group"].is_null());

    assert!(store.delete_group(uuid(H2)).await.expect("rust deletes h2"));
    let got = csharp(oracle, ado, "retrieve-group", json!({"group_id": H2}));
    assert!(got["group"].is_null());

    assert!(
        store
            .delete_member(uuid(G2), ORACLE_AGENT)
            .await
            .expect("rust deletes member")
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G2, "principal_id": ORACLE_AGENT}),
    );
    assert!(got["member"].is_null());
    let got = csharp(oracle, ado, "member-count", json!({"group_id": G2}));
    assert_eq!(got["count"], 0);
    assert_eq!(store.member_count(uuid(G2)).await.expect("rust count"), 0);

    let deleted = csharp(
        oracle,
        ado,
        "delete-role",
        json!({"group_id": G1, "role_id": R2}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(
        store
            .retrieve_role(uuid(G1), uuid(R2))
            .await
            .expect("r2 gone")
            .is_none()
    );
    let got = csharp(oracle, ado, "role-count", json!({"group_id": G1}));
    assert_eq!(got["count"], 1);
    assert_eq!(store.role_count(uuid(G1)).await.expect("rust count"), 1);

    assert!(
        store
            .delete_ban(uuid(G1), BANNED)
            .await
            .expect("rust deletes ban")
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-ban",
        json!({"group_id": G1, "principal_id": BANNED}),
    );
    assert!(got["ban"].is_null());
    let got = csharp(oracle, ado, "retrieve-bans", json!({"group_id": G1}));
    let bans = parse_bans(&got, "bans");
    assert_eq!(bans, vec![ban_data(uuid(G1), BANNED2, &[])]);
    assert_eq!(
        store.retrieve_bans(uuid(G1)).await.expect("rust bans"),
        bans
    );

    assert!(
        store
            .delete_principal(ORACLE_AGENT)
            .await
            .expect("rust deletes principal")
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal",
        json!({"principal_id": ORACLE_AGENT}),
    );
    assert!(got["principal"].is_null());

    assert!(
        store
            .delete_invite(uuid(INV5))
            .await
            .expect("rust deletes invite")
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV5}),
    );
    assert!(got["invitation"].is_null());

    assert!(
        store
            .delete_notice(uuid(NOT4))
            .await
            .expect("rust deletes notice")
    );
    let got = csharp(oracle, ado, "retrieve-notice", json!({"notice_id": NOT4}));
    assert!(got["notice"].is_null());

    let deleted = csharp(
        oracle,
        ado,
        "delete-role-member",
        json!({"group_id": G2, "role_id": R4, "principal_id": ORACLE_AGENT}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(
        store
            .retrieve_role_member(uuid(G2), uuid(R4), ORACLE_AGENT)
            .await
            .expect("rm gone")
            .is_none()
    );
    let deleted = csharp(
        oracle,
        ado,
        "delete-role-member",
        json!({"group_id": G1, "role_id": R1, "principal_id": AGENT}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(
        store
            .delete_member_all_roles(uuid(G1), OTHER)
            .await
            .expect("rust deletes all roles")
    );
    let rust_rm = store
        .retrieve_roles_members(uuid(G1))
        .await
        .expect("rust rm");
    assert!(rust_rm.is_empty());
    let got = csharp(
        oracle,
        ado,
        "retrieve-roles-members",
        json!({"group_id": G1}),
    );
    assert!(parse_role_members(&got, "roles").is_empty());
    // The base fixture's AGENT membership in G2 survives the deletes above:
    // the principal roles answer exactly that row, and the plugin agrees.
    let rust_principal = store
        .retrieve_principal_roles(AGENT)
        .await
        .expect("principal roles");
    assert_eq!(
        rust_principal,
        vec![role_membership(uuid(G2), uuid(R3), AGENT)]
    );
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal-roles",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(parse_role_members(&got, "roles"), rust_principal);

    // The six deletes the plugin runs on its own side only: each removes a
    // throwaway row the plugin stored, answers true, answers false once the
    // row is gone (the handler's `Delete` is `ExecuteNonQuery > 0`), and
    // Rust reads the same absence.
    let stored = csharp(
        oracle,
        ado,
        "store-member",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL, "data": {}}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp(
        oracle,
        ado,
        "delete-member",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp(
        oracle,
        ado,
        "delete-member",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], false);
    let got = csharp(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert!(got["member"].is_null());
    assert!(
        store
            .retrieve_member(uuid(G1), DEL_PRINCIPAL)
            .await
            .expect("del member gone")
            .is_none()
    );

    let stored = csharp(
        oracle,
        ado,
        "store-role-member",
        json!({"group_id": G1, "role_id": R1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp(
        oracle,
        ado,
        "delete-member-all-roles",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp(
        oracle,
        ado,
        "delete-member-all-roles",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], false);
    assert!(
        store
            .retrieve_role_member(uuid(G1), uuid(R1), DEL_PRINCIPAL)
            .await
            .expect("del role member gone")
            .is_none()
    );

    let stored = csharp(
        oracle,
        ado,
        "store-principal",
        json!({"principal_id": DEL_PRINCIPAL, "active_group_id": G1}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp(
        oracle,
        ado,
        "delete-principal",
        json!({"principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp(
        oracle,
        ado,
        "delete-principal",
        json!({"principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], false);
    let got = csharp(
        oracle,
        ado,
        "retrieve-principal",
        json!({"principal_id": DEL_PRINCIPAL}),
    );
    assert!(got["principal"].is_null());
    assert!(
        store
            .retrieve_principal(DEL_PRINCIPAL)
            .await
            .expect("del principal gone")
            .is_none()
    );

    let stored = csharp(
        oracle,
        ado,
        "store-invitation",
        json!({"invite_id": INV10, "group_id": G1, "role_id": R1, "principal_id": DEL_PRINCIPAL, "data": {"TMStamp": "2026-12-01 00:00:00"}}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp(oracle, ado, "delete-invite", json!({"invite_id": INV10}));
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp(oracle, ado, "delete-invite", json!({"invite_id": INV10}));
    assert_eq!(deleted["deleted"], false);
    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV10}),
    );
    assert!(got["invitation"].is_null());
    assert!(
        store
            .retrieve_invitation(uuid(INV10))
            .await
            .expect("inv10 gone")
            .is_none()
    );

    let stored = csharp(
        oracle,
        ado,
        "store-notice",
        json!({"group_id": G1, "notice_id": NOT9, "data": {"TMStamp": "1700000000"}}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp(oracle, ado, "delete-notice", json!({"notice_id": NOT9}));
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp(oracle, ado, "delete-notice", json!({"notice_id": NOT9}));
    assert_eq!(deleted["deleted"], false);
    let got = csharp(oracle, ado, "retrieve-notice", json!({"notice_id": NOT9}));
    assert!(got["notice"].is_null());
    assert!(
        store
            .retrieve_notice(uuid(NOT9))
            .await
            .expect("not9 gone")
            .is_none()
    );

    let stored = csharp(
        oracle,
        ado,
        "store-ban",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL, "data": {"BanTime": "1700000001"}}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp(
        oracle,
        ado,
        "delete-ban",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp(
        oracle,
        ado,
        "delete-ban",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], false);
    let got = csharp(
        oracle,
        ado,
        "retrieve-ban",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert!(got["ban"].is_null());
    assert!(
        store
            .retrieve_ban(uuid(G1), DEL_PRINCIPAL)
            .await
            .expect("del ban gone")
            .is_none()
    );
}

/// Phase 6: both delete-old windows run on both sides over rows each side
/// wrote.
async fn cross_delete_old(oracle: &str, ado: &str, store: &GroupsStore) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("the clock is after 1970")
        .as_secs() as i64;

    assert!(
        store
            .store_invitation(&invitation_data(
                uuid(INV6),
                uuid(G1),
                uuid(R1),
                OLD_AGENT,
                Some("2019-01-01 00:00:00")
            ))
            .await
            .expect("inv6")
    );
    assert!(
        store
            .store_invitation(&invitation_data(
                uuid(INV7),
                uuid(G1),
                uuid(R1),
                "new@grid.test",
                None
            ))
            .await
            .expect("inv7")
    );
    assert!(
        store
            .store_notice(&notice_data(
                uuid(G1),
                uuid(NOT5),
                "old",
                &(now - 20 * 86400).to_string()
            ))
            .await
            .expect("not5")
    );
    assert!(
        store
            .store_notice(&notice_data(
                uuid(G1),
                uuid(NOT6),
                "recent",
                &(now - 86400).to_string()
            ))
            .await
            .expect("not6")
    );

    let done = csharp(oracle, ado, "delete-old-invites", json!({}));
    assert_eq!(done["done"], true);
    assert!(
        store
            .retrieve_invitation(uuid(INV6))
            .await
            .expect("inv6 gone")
            .is_none()
    );
    assert!(
        store
            .retrieve_invitation(uuid(INV7))
            .await
            .expect("inv7 stays")
            .is_some()
    );
    let done = csharp(oracle, ado, "delete-old-notices", json!({}));
    assert_eq!(done["done"], true);
    assert!(
        store
            .retrieve_notice(uuid(NOT5))
            .await
            .expect("not5 gone")
            .is_none()
    );
    assert!(
        store
            .retrieve_notice(uuid(NOT6))
            .await
            .expect("not6 stays")
            .is_some()
    );

    let stored = csharp(
        oracle,
        ado,
        "store-invitation",
        json!({"invite_id": INV8, "group_id": G1, "role_id": R1, "principal_id": "old2@grid.test", "data": {"TMStamp": "2018-01-01 00:00:00"}}),
    );
    assert_eq!(stored["stored"], true);
    let stored = csharp(
        oracle,
        ado,
        "store-invitation",
        json!({"invite_id": INV9, "group_id": G1, "role_id": R1, "principal_id": "new2@grid.test", "data": {}}),
    );
    assert_eq!(stored["stored"], true);
    store
        .delete_old_invites()
        .await
        .expect("rust delete old invites");
    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV8}),
    );
    assert!(got["invitation"].is_null());
    let got = csharp(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV9}),
    );
    assert!(!got["invitation"].is_null());

    let stored = csharp(
        oracle,
        ado,
        "store-notice",
        json!({"group_id": G1, "notice_id": NOT7, "data": {"TMStamp": (now - 40 * 86400).to_string()}}),
    );
    assert_eq!(stored["stored"], true);
    let stored = csharp(
        oracle,
        ado,
        "store-notice",
        json!({"group_id": G1, "notice_id": NOT8, "data": {"TMStamp": (now - 2 * 86400).to_string()}}),
    );
    assert_eq!(stored["stored"], true);
    store
        .delete_old_notices()
        .await
        .expect("rust delete old notices");
    let got = csharp(oracle, ado, "retrieve-notice", json!({"notice_id": NOT7}));
    assert!(got["notice"].is_null());
    let got = csharp(oracle, ado, "retrieve-notice", json!({"notice_id": NOT8}));
    assert!(!got["notice"].is_null());
}

/// Phase 7: a `Data` key outside the schema is refused on both sides, and
/// the refused row is untouched.
async fn cross_refusal(oracle: &str, ado: &str, store: &GroupsStore, base: &Base, path: &Path) {
    csharp_refused(
        oracle,
        ado,
        "store-group",
        json!({"group_id": G1, "data": {"Bogus": "1"}}),
    );
    csharp_refused(
        oracle,
        ado,
        "store-member",
        json!({"group_id": G1, "principal_id": AGENT, "data": {"NoSuch": "1"}}),
    );

    let mut bogus = base.groups[0].clone();
    bogus.data.insert("Bogus".to_string(), "1".to_string());
    assert!(matches!(
        store.store_group(&bogus).await,
        Err(StoreError::Column(name)) if name == "Bogus"
    ));
    let mut declared = base.groups[0].clone();
    declared
        .data
        .insert("GroupID".to_string(), MISSING.to_string());
    assert!(matches!(
        store.store_group(&declared).await,
        Err(StoreError::Column(name)) if name == "GroupID"
    ));
    let mut bogus_member = base.members[0].clone();
    bogus_member
        .data
        .insert("NoSuch".to_string(), "1".to_string());
    assert!(matches!(
        store.store_member(&bogus_member).await,
        Err(StoreError::Column(_))
    ));

    // A `Data` key naming a declared column is the divergence: the plugin's
    // `Store` lists the column twice and adds one parameter name twice, so
    // SQLite runs the `REPLACE` and the `Data` value wins the binding — a
    // row keyed by the `Data` value is stored, and the addressed row is not
    // touched. The store refuses the key earlier, with `StoreError::Column`.
    let stored = csharp(
        oracle,
        ado,
        "store-group",
        json!({"group_id": G1, "data": {"GroupID": MISSING}}),
    );
    assert_eq!(stored["stored"], true);
    assert!(
        store
            .retrieve_group(uuid(MISSING))
            .await
            .expect("the plugin's row reads")
            .is_some()
    );
    let deleted = csharp(oracle, ado, "delete-group", json!({"group_id": MISSING}));
    assert_eq!(deleted["deleted"], true);
    assert!(
        store
            .retrieve_group(uuid(MISSING))
            .await
            .expect("the plugin's row gone")
            .is_none()
    );

    // The refused rows are untouched on both sides.
    assert_eq!(
        store
            .retrieve_group(base.groups[0].group_id)
            .await
            .expect("intact"),
        Some(base.groups[0].clone())
    );
    let got = csharp(oracle, ado, "retrieve-group", json!({"group_id": G1}));
    assert_eq!(parse_group(&got, "group"), Some(base.groups[0].clone()));

    // The invite with the unparseable `TMStamp`: the plugin's reader
    // converts the `timestamp`-declared column and throws, so the whole read
    // fails; the store answers the stored text. The service never reads this
    // text — only the SQL-side `DeleteOldInvites` touches the column — so
    // the divergence is recorded, not ported.
    insert_garbage_stamp(path).await;
    csharp_refused(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": GARBAGE_INVITE}),
    );
    assert_eq!(
        store
            .retrieve_invitation(uuid(GARBAGE_INVITE))
            .await
            .expect("garbage stamp"),
        Some(garbage_invite())
    );
}

/// Phase 8: the integer-rendering probes, inserted raw, answer the same
/// strings through the pinned plugin and through the store, and those
/// strings are the literals the plugin probed at Pin10. A REAL, an
/// out-of-range value, the empty text and non-numeric text each sit in an
/// `int(N)` column (`MembershipFee`, `Contribution`, `BanTime`, the notice's
/// `TMStamp`, `HasAttachment` and `AttachmentType`) and in `Powers`, the
/// `bigint(20)` column, so a rendering that wraps `Powers`, floors instead
/// of truncating, or keeps the stored text fails here.
async fn cross_integer_columns(oracle: &str, ado: &str, store: &GroupsStore, path: &Path) {
    insert_integer_probe_rows(path).await;

    for expected in probe_groups() {
        let got = csharp(
            oracle,
            ado,
            "retrieve-group",
            json!({"group_id": expected.group_id.to_string()}),
        );
        assert_eq!(
            parse_group(&got, "group"),
            Some(expected.clone()),
            "the plugin diverged on the raw MembershipFee"
        );
        assert_eq!(
            store
                .retrieve_group(expected.group_id)
                .await
                .expect("store fee probe"),
            Some(expected),
            "the store diverged on the raw MembershipFee"
        );
    }
    for expected in probe_roles() {
        let got = csharp(
            oracle,
            ado,
            "retrieve-role",
            json!({"group_id": expected.group_id.to_string(), "role_id": expected.role_id.to_string()}),
        );
        assert_eq!(
            parse_role(&got, "role"),
            Some(expected.clone()),
            "the plugin diverged on the raw Powers"
        );
        assert_eq!(
            store
                .retrieve_role(expected.group_id, expected.role_id)
                .await
                .expect("store powers probe"),
            Some(expected),
            "the store diverged on the raw Powers"
        );
    }
    for expected in probe_members() {
        let got = csharp(
            oracle,
            ado,
            "retrieve-member",
            json!({"group_id": expected.group_id.to_string(), "principal_id": expected.principal_id}),
        );
        assert_eq!(
            parse_member(&got, "member"),
            Some(expected.clone()),
            "the plugin diverged on the raw Contribution"
        );
        assert_eq!(
            store
                .retrieve_member(expected.group_id, &expected.principal_id)
                .await
                .expect("store contribution probe"),
            Some(expected),
            "the store diverged on the raw Contribution"
        );
    }
    // The ban list answers in engine order, which the two engines need not
    // share, so the rows compare by membership, not position.
    let expected_bans = probe_bans();
    let got = csharp(
        oracle,
        ado,
        "retrieve-bans",
        json!({"group_id": PROBE_GROUP}),
    );
    let plugin_bans = parse_bans(&got, "bans");
    assert_eq!(
        plugin_bans.len(),
        expected_bans.len(),
        "the plugin diverged on the raw BanTime"
    );
    for expected in &expected_bans {
        assert!(
            plugin_bans.contains(expected),
            "the plugin diverged on the raw BanTime: {expected:?}"
        );
    }
    let store_bans = store
        .retrieve_bans(uuid(PROBE_GROUP))
        .await
        .expect("store ban probes");
    assert_eq!(
        store_bans.len(),
        plugin_bans.len(),
        "the store diverged on the raw BanTime"
    );
    for ban in &plugin_bans {
        assert!(
            store_bans.contains(ban),
            "the store diverged on the raw BanTime: {ban:?}"
        );
    }

    let expected_notice = probe_notice();
    let got = csharp(
        oracle,
        ado,
        "retrieve-notice",
        json!({"notice_id": PROBE_NOTICE}),
    );
    assert_eq!(
        parse_notice(&got, "notice"),
        Some(expected_notice.clone()),
        "the plugin diverged on the raw notice columns"
    );
    assert_eq!(
        store
            .retrieve_notice(uuid(PROBE_NOTICE))
            .await
            .expect("store notice probe"),
        Some(expected_notice),
        "the store diverged on the raw notice columns"
    );
}

// ---------------------------------------------------------------- the oracle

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

fn csharp_refused(oracle: &str, ado: &str, op: &str, body: Value) {
    let output = csharp_status(oracle, ado, op, body);
    assert!(
        !output.status.success(),
        "csharp {op} was expected to fail but answered {}",
        output.stdout
    );
}

fn csharp_status(oracle: &str, ado: &str, op: &str, body: Value) -> CommandOutput {
    csharp_status_with_backend(oracle, ado, "sqlite", None, op, body)
}

/// One oracle process against the named plugin (Q33c): `sqlite` drives
/// `SQLiteGroupsData`, `postgres` the pinned `PGSQLGroupsData`. `realm` is
/// the oracle's `FERROAN_GROUPS_REALM`, which the plugin passes to its
/// constructor as `[Groups] Realm`; `None` leaves the oracle's `os_groups`
/// default in place.
fn csharp_status_with_backend(
    oracle: &str,
    ado: &str,
    backend: &str,
    realm: Option<&str>,
    op: &str,
    body: Value,
) -> CommandOutput {
    let mut command = std::process::Command::new("dotnet");
    command
        .arg(oracle)
        .arg(op)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("MSBUILDDISABLENODEREUSE", "1")
        // The invite's `TMStamp` renders through the current culture; the
        // invariant culture keeps the comparison deterministic anywhere.
        .env("DOTNET_SYSTEM_GLOBALIZATION_INVARIANT", "1")
        .env("FERROAN_GROUPS_BACKEND", backend)
        .env("FERROAN_GROUPS_ADO", ado)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // Set only when the phase names one: a phase that does not goes on
    // reading the oracle's own `os_groups` default rather than inheriting a
    // realm this test invented.
    if let Some(realm) = realm {
        command.env("FERROAN_GROUPS_REALM", realm);
    }
    let mut child = command.spawn().expect("dotnet");
    serde_json::to_writer(child.stdin.as_mut().expect("stdin"), &body).expect("json");
    let output = child.wait_with_output().expect("wait");
    CommandOutput {
        status: output.status,
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

/// The PostgreSQL phase's oracle call, asserting success (Q33c).
fn csharp_pg(oracle: &str, ado: &str, op: &str, body: Value) -> Value {
    csharp_pg_with_realm(oracle, ado, None, op, body)
}

/// The same call under an explicit `[Groups] Realm` (Q33c): the oracle hands
/// it to `PGSQLGroupsData`'s constructor, which spells every table name from
/// it unquoted.
fn csharp_pg_with_realm(
    oracle: &str,
    ado: &str,
    realm: Option<&str>,
    op: &str,
    body: Value,
) -> Value {
    let output = csharp_status_with_backend(oracle, ado, "postgres", realm, op, body);
    assert!(
        output.status.success(),
        "csharp-pg {op} failed: {}",
        scrub(&output.stderr)
    );
    parse_json(&output.stdout)
}

/// The PostgreSQL phase's oracle call, asserting the plugin refused, and
/// returning the scrubbed stderr for the message check (Q33c).
fn csharp_pg_refused(oracle: &str, ado: &str, op: &str, body: Value) -> String {
    let output = csharp_status_with_backend(oracle, ado, "postgres", None, op, body);
    assert!(
        !output.status.success(),
        "csharp-pg {op} was expected to fail but answered {}",
        output.stdout
    );
    scrub(&output.stderr)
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

fn parse_group(node: &Value, key: &str) -> Option<GroupData> {
    if node[key].is_null() {
        return None;
    }
    Some(GroupData {
        group_id: uuid(node[key]["group_id"].as_str().expect("group_id")),
        data: parse_data(&node[key]["data"]),
    })
}

fn parse_groups(value: &Value, key: &str) -> Vec<GroupData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .map(|row| GroupData {
            group_id: uuid(row["group_id"].as_str().expect("group_id")),
            data: parse_data(&row["data"]),
        })
        .collect()
}

fn parse_member(node: &Value, key: &str) -> Option<MembershipData> {
    if node[key].is_null() {
        return None;
    }
    Some(MembershipData {
        group_id: uuid(node[key]["group_id"].as_str().expect("group_id")),
        principal_id: node[key]["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
        data: parse_data(&node[key]["data"]),
    })
}

fn parse_members(value: &Value, key: &str) -> Vec<MembershipData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .map(|row| MembershipData {
            group_id: uuid(row["group_id"].as_str().expect("group_id")),
            principal_id: row["principal_id"]
                .as_str()
                .expect("principal_id")
                .to_string(),
            data: parse_data(&row["data"]),
        })
        .collect()
}

fn parse_ban(node: &Value, key: &str) -> Option<BanData> {
    if node[key].is_null() {
        return None;
    }
    Some(BanData {
        group_id: uuid(node[key]["group_id"].as_str().expect("group_id")),
        principal_id: node[key]["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
        data: parse_data(&node[key]["data"]),
    })
}

fn parse_bans(value: &Value, key: &str) -> Vec<BanData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .map(|row| BanData {
            group_id: uuid(row["group_id"].as_str().expect("group_id")),
            principal_id: row["principal_id"]
                .as_str()
                .expect("principal_id")
                .to_string(),
            data: parse_data(&row["data"]),
        })
        .collect()
}

fn parse_role(node: &Value, key: &str) -> Option<RoleData> {
    if node[key].is_null() {
        return None;
    }
    Some(RoleData {
        group_id: uuid(node[key]["group_id"].as_str().expect("group_id")),
        role_id: uuid(node[key]["role_id"].as_str().expect("role_id")),
        data: parse_data(&node[key]["data"]),
    })
}

fn parse_roles(value: &Value, key: &str) -> Vec<RoleData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .map(|row| RoleData {
            group_id: uuid(row["group_id"].as_str().expect("group_id")),
            role_id: uuid(row["role_id"].as_str().expect("role_id")),
            data: parse_data(&row["data"]),
        })
        .collect()
}

fn parse_role_member(node: &Value, key: &str) -> Option<RoleMembershipData> {
    if node[key].is_null() {
        return None;
    }
    Some(RoleMembershipData {
        group_id: uuid(node[key]["group_id"].as_str().expect("group_id")),
        role_id: uuid(node[key]["role_id"].as_str().expect("role_id")),
        principal_id: node[key]["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
    })
}

fn parse_role_members(value: &Value, key: &str) -> Vec<RoleMembershipData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .map(|row| RoleMembershipData {
            group_id: uuid(row["group_id"].as_str().expect("group_id")),
            role_id: uuid(row["role_id"].as_str().expect("role_id")),
            principal_id: row["principal_id"]
                .as_str()
                .expect("principal_id")
                .to_string(),
        })
        .collect()
}

fn parse_principal(node: &Value, key: &str) -> Option<PrincipalData> {
    if node[key].is_null() {
        return None;
    }
    Some(PrincipalData {
        principal_id: node[key]["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
        active_group_id: uuid(
            node[key]["active_group_id"]
                .as_str()
                .expect("active_group_id"),
        ),
    })
}

fn parse_invitation(node: &Value, key: &str) -> Option<InvitationData> {
    if node[key].is_null() {
        return None;
    }
    Some(InvitationData {
        invite_id: uuid(node[key]["invite_id"].as_str().expect("invite_id")),
        group_id: uuid(node[key]["group_id"].as_str().expect("group_id")),
        role_id: uuid(node[key]["role_id"].as_str().expect("role_id")),
        principal_id: node[key]["principal_id"]
            .as_str()
            .expect("principal_id")
            .to_string(),
        data: parse_data(&node[key]["data"]),
    })
}

fn parse_notice(node: &Value, key: &str) -> Option<NoticeData> {
    if node[key].is_null() {
        return None;
    }
    Some(NoticeData {
        group_id: uuid(node[key]["group_id"].as_str().expect("group_id")),
        notice_id: uuid(node[key]["notice_id"].as_str().expect("notice_id")),
        data: parse_data(&node[key]["data"]),
    })
}

fn parse_notices(value: &Value, key: &str) -> Vec<NoticeData> {
    value[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} is an array: {value}"))
        .iter()
        .map(|row| NoticeData {
            group_id: uuid(row["group_id"].as_str().expect("group_id")),
            notice_id: uuid(row["notice_id"].as_str().expect("notice_id")),
            data: parse_data(&row["data"]),
        })
        .collect()
}

// ------------------------------------------- the PostgreSQL cross-read (Q33c)

/// The nil rendering of a `uuid` column: the plugin's reader answers the
/// stored `Guid`, and PostgreSQL's own text of nil is the all-zeros uuid.
/// A uuid column can never hold the empty text the SQLite store keeps.
const PG_NIL: &str = "00000000-0000-0000-0000-000000000000";

/// The 2019 invite, seeded raw: the plugin's `Store` cannot write the
/// invites' `TMStamp` from text at all (`PGSQLManager.cs` 227-234 throws on
/// the cast), so the delete-old window needs a row neither write path can
/// produce.
const INV_OLD: &str = "00000000-0000-4000-8000-00000000300c";

fn pg_probe_id(n: u16) -> Uuid {
    uuid(&format!("00000000-0000-4000-8000-00000000{:04x}", n))
}

fn apply_overrides(data: &mut BTreeMap<String, String>, overrides: &[(&str, &str)]) {
    for (key, value) in overrides {
        data.insert((*key).to_string(), (*value).to_string());
    }
}

/// What a read must answer for a group: every column rendered through its
/// declared type — the uuid columns canonically, the integers as digits,
/// the text as stored.
fn pg_group_data(group_id: Uuid, name: &str, overrides: &[(&str, &str)]) -> GroupData {
    let mut data = data_map(&[
        ("Location", ""),
        ("Name", name),
        ("Charter", ""),
        ("InsigniaID", PG_NIL),
        ("FounderID", PG_NIL),
        ("MembershipFee", "0"),
        ("OpenEnrollment", ""),
        ("ShowInList", "0"),
        ("AllowPublish", "0"),
        ("MaturePublish", "0"),
        ("OwnerRoleID", PG_NIL),
    ]);
    apply_overrides(&mut data, overrides);
    GroupData { group_id, data }
}

/// What a caller hands `store_group`: the raw texts, converted per column
/// by the store exactly as `PGSQLManager.CreateParameterValue` converts
/// them for the plugin.
fn pg_group_row(group_id: Uuid, writes: &[(&str, &str)]) -> GroupData {
    pg_group_data(group_id, "", writes)
}

fn pg_membership_data(
    group_id: Uuid,
    principal_id: &str,
    overrides: &[(&str, &str)],
) -> MembershipData {
    let mut data = data_map(&[
        ("SelectedRoleID", PG_NIL),
        ("Contribution", "0"),
        ("ListInProfile", "1"),
        ("AcceptNotices", "1"),
        ("AccessToken", PG_NIL),
    ]);
    apply_overrides(&mut data, overrides);
    MembershipData {
        group_id,
        principal_id: principal_id.to_string(),
        data,
    }
}

/// What a read must answer for a role: `Powers` is the version 6
/// `varchar(36)` column, text through, and its default is the empty text
/// where the SQLite store's `bigint` answers `0`.
fn pg_role_data(group_id: Uuid, role_id: Uuid, pairs: &[(&str, &str)]) -> RoleData {
    let mut data = data_map(&[
        ("Name", ""),
        ("Description", ""),
        ("Title", ""),
        ("Powers", ""),
    ]);
    apply_overrides(&mut data, pairs);
    RoleData {
        group_id,
        role_id,
        data,
    }
}

fn pg_role_row(group_id: Uuid, role_id: Uuid, writes: &[(&str, &str)]) -> RoleData {
    pg_role_data(group_id, role_id, writes)
}

fn pg_ban_data(group_id: Uuid, principal_id: &str, overrides: &[(&str, &str)]) -> BanData {
    let mut data = data_map(&[("BanTime", "0")]);
    apply_overrides(&mut data, overrides);
    BanData {
        group_id,
        principal_id: principal_id.to_string(),
        data,
    }
}

fn pg_notice_data(group_id: Uuid, notice_id: Uuid, from_name: &str, tmstamp: &str) -> NoticeData {
    NoticeData {
        group_id,
        notice_id,
        data: data_map(&[
            ("TMStamp", tmstamp),
            ("FromName", from_name),
            ("Subject", "subject %text"),
            ("Message", "body with 'quotes'"),
            ("HasAttachment", "0"),
            ("AttachmentType", "0"),
            ("AttachmentName", ""),
            ("AttachmentItemID", PG_NIL),
            ("AttachmentOwnerID", ""),
        ]),
    }
}

/// An invite as the store writes it: no `TMStamp`, the column's `now()`
/// default, because neither write path can carry the text (the plugin
/// throws on the cast, the store refuses the key).
fn pg_invitation_data(
    invite_id: Uuid,
    group_id: Uuid,
    role_id: Uuid,
    principal_id: &str,
) -> InvitationData {
    InvitationData {
        invite_id,
        group_id,
        role_id,
        principal_id: principal_id.to_string(),
        data: BTreeMap::new(),
    }
}

/// What the base rows hold, as the reads must answer: the exact rows for
/// the literal columns, and a `TMStamp` window for the invites that left
/// the column's `now()` default in place.
struct PgBase {
    groups: Vec<GroupData>,
    members: Vec<MembershipData>,
    roles: Vec<RoleData>,
    memberships: Vec<RoleMembershipData>,
    principal: PrincipalData,
    invites: Vec<InvitationData>,
    invite_window: (NaiveDateTime, NaiveDateTime),
    notices: Vec<NoticeData>,
    bans: Vec<BanData>,
}

/// PostgreSQL's own text of the invites' `TMStamp`, fractional seconds
/// included; the plugin answers the invariant culture rendering without
/// them. Both spellings parse to the same instant.
fn parse_pg_stamp(text: &str) -> NaiveDateTime {
    NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f")
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S"))
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%m/%d/%Y %H:%M:%S"))
        .unwrap_or_else(|error| panic!("TMStamp {text:?} is not a timestamp: {error}"))
}

/// The plugin's rendering and the store's text are the same instant: the
/// culture rendering truncates the fraction, the store's text keeps it.
fn assert_same_instant(csharp_text: &str, rust_text: &str, label: &str) {
    let plugin = parse_stamp(csharp_text);
    let store = parse_pg_stamp(rust_text);
    let truncated = store.with_nanosecond(0).unwrap_or(store);
    assert_eq!(
        truncated, plugin,
        "{label}: the plugin answered {csharp_text:?} and the store {rust_text:?}"
    );
}

/// The version 6 schema gives `Charter`, `InsigniaID`, `FounderID` and
/// `OwnerRoleID` no default, so a first group insert carries them; the
/// merge never overrides a value the body already set.
fn with_required(mut body: Value) -> Value {
    let required = json!({
        "Charter": "c",
        "InsigniaID": PG_NIL,
        "FounderID": PG_NIL,
        "OwnerRoleID": PG_NIL,
    });
    if let (Some(fields), Some(required)) = (
        body.get_mut("data").and_then(Value::as_object_mut),
        required.as_object(),
    ) {
        for (key, value) in required {
            fields.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    body
}

/// The base rows every PostgreSQL check reads, stored through the store:
/// the nine groups of the SQLite base under the same names, three roles,
/// two members, three role memberships, one principal, three invites on
/// the engine's `now()` default, three notices and two bans.
async fn pg_write_base_rows(store: &PgGroupsStore) -> PgBase {
    let stamps = stamps();
    let g1 = uuid(G1);
    let g2 = uuid(G2);
    let g3 = uuid(G3);
    let g4 = uuid(G4);
    let g5 = uuid(G5);
    let g6 = uuid(G6);
    let g7 = uuid(G7);
    let g8 = uuid(G8);
    let g9 = uuid(G9);
    let r1 = uuid(R1);
    let r2 = uuid(R2);
    let r3 = uuid(R3);

    let groups = vec![
        pg_group_data(
            g1,
            "50%_off deal",
            &[
                ("ShowInList", "1"),
                ("MembershipFee", "100"),
                ("OwnerRoleID", R1),
            ],
        ),
        pg_group_data(g2, "50XZoff deal", &[("ShowInList", "1")]),
        pg_group_data(g3, "under_score deal", &[("ShowInList", "1")]),
        pg_group_data(g4, "underXscore deal", &[("ShowInList", "1")]),
        pg_group_data(g5, "off limits", &[]),
        pg_group_data(
            g6,
            "café group",
            &[
                ("ShowInList", "1"),
                ("Charter", "a charter with 'quotes' and %text"),
            ],
        ),
        pg_group_data(g7, r"back\slash", &[("ShowInList", "1")]),
        pg_group_data(g8, "O'Clock", &[("ShowInList", "1")]),
        pg_group_data(
            g9,
            "listed elsewhere",
            &[("ShowInList", "1"), ("Location", "here")],
        ),
    ];
    for row in &groups {
        assert!(store.store_group(row).await.expect("store group"));
    }

    let roles = vec![
        pg_role_data(
            g1,
            r1,
            &[
                ("Name", "Owner"),
                ("Description", "the owner"),
                ("Title", "Boss"),
                ("Powers", "1127"),
            ],
        ),
        pg_role_data(g1, r2, &[("Name", "Member"), ("Powers", "7")]),
        pg_role_data(g2, r3, &[("Name", "Guest"), ("Powers", "1")]),
    ];
    for row in &roles {
        assert!(store.store_role(row).await.expect("store role"));
    }

    let members = vec![
        pg_membership_data(
            g1,
            AGENT,
            &[
                ("SelectedRoleID", R1),
                ("Contribution", "10"),
                ("AcceptNotices", "0"),
            ],
        ),
        pg_membership_data(g1, OTHER, &[("SelectedRoleID", R2)]),
    ];
    for row in &members {
        assert!(store.store_member(row).await.expect("store member"));
    }

    let memberships = vec![
        role_membership(g1, r1, AGENT),
        role_membership(g1, r2, OTHER),
        role_membership(g2, r3, AGENT),
    ];
    for row in &memberships {
        assert!(
            store
                .store_role_member(row)
                .await
                .expect("store role member")
        );
    }

    let principal = PrincipalData {
        principal_id: AGENT.to_string(),
        active_group_id: g1,
    };
    assert!(
        store
            .store_principal(&principal)
            .await
            .expect("store principal")
    );

    let invite_window = {
        let start = Utc::now().naive_utc() - chrono::Duration::seconds(2);
        let invites = vec![
            pg_invitation_data(uuid(INV1), g1, r1, INVITEE),
            pg_invitation_data(uuid(INV2), g1, r1, SECOND),
            pg_invitation_data(uuid(INV3), g2, r3, INVITEE),
        ];
        for row in &invites {
            assert!(store.store_invitation(row).await.expect("store invitation"));
        }
        let end = Utc::now().naive_utc() + chrono::Duration::seconds(2);
        (invites, (start, end))
    };

    let notices = vec![
        pg_notice_data(g1, uuid(NOT1), "sender", &stamps.hour_ago),
        pg_notice_data(g1, uuid(NOT2), "old", &stamps.twenty_days),
        pg_notice_data(g1, uuid(NOT3), "recent", &stamps.day_ago),
    ];
    for row in &notices {
        assert!(store.store_notice(row).await.expect("store notice"));
    }

    let bans = vec![
        pg_ban_data(g1, BANNED, &[("BanTime", "1700000000")]),
        pg_ban_data(g1, BANNED2, &[]),
    ];
    for row in &bans {
        assert!(store.store_ban(row).await.expect("store ban"));
    }

    PgBase {
        groups,
        members,
        roles,
        memberships,
        principal,
        invites: invite_window.0,
        invite_window: invite_window.1,
        notices,
        bans,
    }
}

/// The rows neither write path can produce: the 2019 invite for the
/// delete-old window, inserted directly.
async fn pg_seed_raw_rows(store: &PgGroupsStore) {
    let pool = store.pool().postgres().expect("postgres pool");
    sqlx::query(
        r#"INSERT INTO os_groups_invites ("InviteID", "GroupID", "RoleID", "PrincipalID", "TMStamp")
           VALUES ($1, $2, $3, $4, '2019-01-01 00:00:00'::timestamp)"#,
    )
    .bind(uuid(INV_OLD))
    .bind(uuid(G1))
    .bind(uuid(R1))
    .bind(OLD_AGENT)
    .execute(pool)
    .await
    .expect("old invite seed");
}

/// The bulk groups in one transaction: the chunked batch *read* is what the
/// boundary checks exercise, and the version 6 schema gives the four uuid
/// columns and `Charter` no default, so every insert carries them.
async fn pg_seed_bulk_groups(store: &PgGroupsStore, count: usize) {
    let pool = store.pool().postgres().expect("postgres pool");
    let mut tx = pool.begin().await.expect("bulk begin");
    for i in 1..=count {
        sqlx::query(
            r#"INSERT INTO os_groups_groups ("GroupID", "Name", "Charter", "InsigniaID", "FounderID", "OwnerRoleID")
               VALUES ($1, $2, '', $3, $3, $3)"#,
        )
        .bind(bulk_id(i))
        .bind(format!("bulk-{i}"))
        .bind(Uuid::nil())
        .execute(&mut *tx)
        .await
        .expect("bulk insert");
    }
    tx.commit().await.expect("bulk commit");
}

/// The two-way PostgreSQL cross-read (Q33c): `cargo xtask groups cross
/// postgres` builds `tools/groups-oracle` at the pin, sets
/// `FERROAN_GROUPS_PG_CROSS` and the oracle path, and the operator points
/// `FERROAN_GROUPS_ADO_POSTGRES` at a disposable PostgreSQL database — the
/// pinned plugin's constructor runs the `os_groups_Store` migration, so a
/// fresh database is migrated by the first call. The database is
/// single-run: the test wipes the eight tables at both ends.
#[tokio::test]
async fn postgres_groups_plugins_cross_read() {
    if std::env::var_os("FERROAN_GROUPS_PG_CROSS").is_none() {
        eprintln!(
            "FERROAN_GROUPS_PG_CROSS is unset; run cargo xtask groups cross postgres for the Pin10 comparison"
        );
        return;
    }
    let oracle =
        std::env::var("FERROAN_GROUPS_ORACLE").expect("the xtask entry sets the oracle path");
    if oracle.is_empty() {
        eprintln!("FERROAN_GROUPS_ORACLE is empty; groups PostgreSQL cross-read was not run");
        return;
    }
    let ado = std::env::var("FERROAN_GROUPS_ADO_POSTGRES")
        .expect("set FERROAN_GROUPS_ADO_POSTGRES for a disposable PostgreSQL database");
    // The oracle's first construction runs `Migration.Update()` for
    // `os_groups_Store` (`PGSQLGenericTableHandler.cs` 67-76; only the
    // groups handler passes a non-empty store name), so this first call
    // migrates a fresh database and proves it answers null for a group that
    // is not there. The operator needs only an empty PostgreSQL 16; loading
    // `fixtures/db/postgres/schema.sql` as the Linux CI job does also works.
    // The ADO string carries no `Pooling` key, because Ferroan runs its own
    // pool and `Pool::connect` refuses one.
    let first = csharp_pg(
        &oracle,
        &ado,
        "retrieve-group",
        json!({"group_id": MISSING}),
    );
    assert!(first["group"].is_null(), "the first call answered {first}");
    let pool = Pool::connect(Backend::Postgres, &ado)
        .await
        .expect("connect");
    pool.require_stores(&["os_groups_Store"])
        .await
        .expect("the migrated store version");
    let store = PgGroupsStore::open(pool).expect("store");
    store.wipe().await.expect("wipe");
    let base = pg_write_base_rows(&store).await;
    pg_seed_raw_rows(&store).await;

    // The pinned plugin reads every table's rows this store wrote.
    pg_csharp_reads_rust(&oracle, &ado, &store, &base).await;
    // The plugin writes; this store reads what it wrote.
    pg_csharp_writes(&oracle, &ado, &store).await;
    // The batch boundary at GroupsBatch.Size, both directions.
    pg_batch(&oracle, &ado, &store).await;
    // The search answers the same rows, in the same order, on both sides.
    pg_search_equivalence(&oracle, &ado, &store).await;
    // Deletes on both sides leave the same rows.
    pg_deletes(&oracle, &ado, &store).await;
    // The refusals the pin makes and the failures it swallows.
    pg_refusals(&oracle, &ado, &store, &base).await;
    // The write-side conversions, per column type, in both directions.
    pg_write_conversions(&oracle, &ado, &store).await;
    // The UPDATE-then-INSERT store keeps what a later write omits.
    pg_update_keeps(&oracle, &ado, &store).await;
    // A `[Groups] Realm` written in capitals, both directions, on the same
    // migrated database.
    pg_mixed_case_realm(&oracle, &ado, &store).await;

    store.wipe().await.expect("wipe");
    store.close().await;
}

/// A `[Groups] Realm` written in capitals (Q33c, the review fix for the
/// quoted table name).
///
/// The plugin interpolates `m_Realm` into every statement unquoted
/// (`PGSQLGenericTableHandler.cs` 191, 221, 250, 335, 424, 456, 501, 537,
/// 552; `PGSQLGroupsData.cs` 461, 487) and lowercases it explicitly in its
/// two catalog reads (`LoadFieldTypes` 105, `GetConstraints` 162), so
/// PostgreSQL folds the name onto the lowercase table
/// `Resources/os_groups_Store.migrations` creates. A store that quoted the
/// name would ask for `"OS_Groups_groups"`, a relation nothing made, and fail
/// with "relation does not exist" on a configuration file that works on a C#
/// grid.
///
/// Both sides run against the database the earlier phases migrated, under
/// `OS_Groups`, and compare whole rows in both directions, so the phase fails
/// on a quoted name instead of passing on the lowercase default realm alone.
/// The last check is the one that names the fold: a store opened on `os_groups`
/// reads what the capitals realm wrote.
async fn pg_mixed_case_realm(oracle: &str, ado: &str, default_store: &PgGroupsStore) {
    const MIXED: &str = "OS_Groups";
    let pool = Pool::connect(Backend::Postgres, ado)
        .await
        .expect("connect for the capitals realm");
    let store = PgGroupsStore::new(pool, MIXED).expect("store under a capitals realm");

    // Rust writes under the capitals realm and the plugin reads the row.
    let gid = pg_probe_id(0x9c11);
    assert!(
        store
            .store_group(&pg_group_row(
                gid,
                &[("Name", "capitals realm"), ("ShowInList", "1")]
            ))
            .await
            .expect("store under the capitals realm"),
        "the store answered no row under {MIXED}"
    );
    let got = csharp_pg_with_realm(
        oracle,
        ado,
        Some(MIXED),
        "retrieve-group",
        json!({"group_id": gid.to_string()}),
    );
    assert_eq!(
        parse_group(&got, "group"),
        Some(pg_group_data(gid, "capitals realm", &[("ShowInList", "1")])),
        "the plugin did not read the row Rust wrote under {MIXED}: {got}"
    );

    // The plugin writes under the capitals realm and the store reads it.
    let oid = pg_probe_id(0x9c12);
    let stored = csharp_pg_with_realm(
        oracle,
        ado,
        Some(MIXED),
        "store-group",
        with_required(json!({
            "group_id": oid.to_string(),
            "data": {"Name": "plugin row", "ShowInList": "1"}
        })),
    );
    assert_eq!(stored["stored"], true, "store-group answered {stored}");
    assert_eq!(
        store
            .retrieve_group(oid)
            .await
            .expect("read the plugin's capitals-realm row"),
        Some(pg_group_data(
            oid,
            "plugin row",
            &[("ShowInList", "1"), ("Charter", "c")]
        )),
        "the store did not read the row the plugin wrote under {MIXED}"
    );

    // The fold: the default realm's store reads the capitals realm's row, so
    // both sides reached the one migrated table.
    assert_eq!(
        default_store
            .retrieve_group(gid)
            .await
            .expect("default-realm read of the capitals-realm row"),
        Some(pg_group_data(gid, "capitals realm", &[("ShowInList", "1")])),
        "{MIXED} did not fold onto the migrated table"
    );

    // The probe rows go, so the caller's final wipe starts from the state the
    // earlier phases left.
    assert!(
        store.delete_group(gid).await.expect("delete the probe row"),
        "the probe row was not there to delete"
    );
    let deleted = csharp_pg_with_realm(
        oracle,
        ado,
        Some(MIXED),
        "delete-group",
        json!({"group_id": oid.to_string()}),
    );
    assert_eq!(deleted["deleted"], true, "delete-group answered {deleted}");
    store.close().await;
}

/// The plugin reads the rows Rust wrote, over all eight tables.
async fn pg_csharp_reads_rust(oracle: &str, ado: &str, store: &PgGroupsStore, base: &PgBase) {
    for expected in &base.groups {
        let got = csharp_pg(
            oracle,
            ado,
            "retrieve-group",
            json!({"group_id": expected.group_id.to_string()}),
        );
        assert_eq!(parse_group(&got, "group"), Some(expected.clone()));
    }
    let got = csharp_pg(oracle, ado, "retrieve-group", json!({"group_id": MISSING}));
    assert!(got["group"].is_null(), "a missing group answered {got}");

    // The exact name lookup, case-sensitive as PostgreSQL's `=` on varchar.
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-group-name",
        json!({"name": "50%_off deal"}),
    );
    assert_eq!(parse_group(&got, "group"), Some(base.groups[0].clone()));
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-group-name",
        json!({"name": "50%_OFF DEAL"}),
    );
    assert!(got["group"].is_null(), "a cased name answered {got}");

    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G1, "principal_id": AGENT}),
    );
    assert_eq!(parse_member(&got, "member"), Some(base.members[0].clone()));
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G1, "principal_id": "AGENT@grid.test"}),
    );
    assert!(got["member"].is_null(), "a cased principal answered {got}");
    let got = csharp_pg(oracle, ado, "retrieve-members", json!({"group_id": G1}));
    let members = parse_members(&got, "members");
    assert_eq!(members.len(), 2);
    assert!(members.contains(&base.members[0]) && members.contains(&base.members[1]));
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-memberships",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(
        parse_members(&got, "memberships"),
        vec![base.members[0].clone()]
    );
    let got = csharp_pg(oracle, ado, "member-count", json!({"group_id": G1}));
    assert_eq!(got["count"], 2, "member-count answered {got}");
    assert_eq!(store.member_count(uuid(G1)).await.expect("rust count"), 2);

    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-role",
        json!({"group_id": G1, "role_id": R1}),
    );
    assert_eq!(parse_role(&got, "role"), Some(base.roles[0].clone()));
    let got = csharp_pg(oracle, ado, "retrieve-roles", json!({"group_id": G1}));
    let roles = parse_roles(&got, "roles");
    assert_eq!(roles.len(), 2);
    assert!(roles.contains(&base.roles[0]) && roles.contains(&base.roles[1]));
    let got = csharp_pg(oracle, ado, "role-count", json!({"group_id": G1}));
    assert_eq!(got["count"], 2, "role-count answered {got}");
    assert_eq!(store.role_count(uuid(G1)).await.expect("rust count"), 2);

    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-roles-members",
        json!({"group_id": G1}),
    );
    let memberships = parse_role_members(&got, "roles");
    assert_eq!(memberships.len(), 2);
    assert!(
        memberships.contains(&base.memberships[0]) && memberships.contains(&base.memberships[1])
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-role-members",
        json!({"group_id": G1, "role_id": R1}),
    );
    assert_eq!(
        parse_role_members(&got, "roles"),
        vec![base.memberships[0].clone()]
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-member-roles",
        json!({"group_id": G1, "principal_id": AGENT}),
    );
    assert_eq!(
        parse_role_members(&got, "roles"),
        vec![base.memberships[0].clone()]
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-role-member",
        json!({"group_id": G1, "role_id": R1, "principal_id": AGENT}),
    );
    assert_eq!(
        parse_role_member(&got, "role"),
        Some(base.memberships[0].clone())
    );
    let got = csharp_pg(
        oracle,
        ado,
        "role-member-count",
        json!({"group_id": G1, "role_id": R1}),
    );
    assert_eq!(got["count"], 1, "role-member-count answered {got}");

    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-principal",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(
        parse_principal(&got, "principal"),
        Some(base.principal.clone())
    );

    // The invites: the plugin renders the `now()` default through the
    // invariant culture, the store answers PostgreSQL's text; both are the
    // seeded instant.
    for (id, expected) in [INV1, INV2, INV3].into_iter().zip(&base.invites) {
        let got = csharp_pg(oracle, ado, "retrieve-invitation", json!({"invite_id": id}));
        let plugin = parse_invitation(&got, "invitation").expect(id);
        let plugin_stamp = parse_stamp(plugin.data.get("TMStamp").expect("TMStamp"));
        assert!(
            (base.invite_window.0..=base.invite_window.1).contains(&plugin_stamp),
            "{id}: the plugin's {plugin_stamp} is outside the seed window"
        );
        assert_eq!(without_tmstamp(&plugin), expected.clone());
        let rust = store
            .retrieve_invitation(uuid(id))
            .await
            .expect("rust invite")
            .expect("row");
        let rust_stamp = parse_pg_stamp(rust.data.get("TMStamp").expect("TMStamp"));
        assert!(
            (base.invite_window.0..=base.invite_window.1).contains(&rust_stamp),
            "{id}: the store's {rust_stamp} is outside the seed window"
        );
        assert_same_instant(
            plugin.data.get("TMStamp").expect("TMStamp"),
            rust.data.get("TMStamp").expect("TMStamp"),
            id,
        );
        assert_eq!(without_tmstamp(&rust), expected.clone());
    }

    // The 2019 invite the raw seed left: the plugin renders it as a
    // current-culture DateTime, the store as PostgreSQL's text.
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV_OLD}),
    );
    let old = parse_invitation(&got, "invitation").expect("old invite");
    assert_eq!(
        parse_stamp(old.data.get("TMStamp").expect("TMStamp")),
        NaiveDateTime::parse_from_str("2019-01-01 00:00:00", "%Y-%m-%d %H:%M:%S")
            .expect("the fixed stamp")
    );
    let rust_old = store
        .retrieve_invitation(uuid(INV_OLD))
        .await
        .expect("rust old invite")
        .expect("row");
    assert_eq!(rust_old.data["TMStamp"], "2019-01-01 00:00:00");
    assert_eq!(without_tmstamp(&rust_old), without_tmstamp(&old));
    assert_eq!(rust_old.principal_id, OLD_AGENT);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-invitation-of",
        json!({"group_id": G1, "principal_id": OLD_AGENT}),
    );
    let of_group = parse_invitation(&got, "invitation").expect("of group");
    assert_eq!(of_group.invite_id, uuid(INV_OLD));

    let got = csharp_pg(oracle, ado, "retrieve-notice", json!({"notice_id": NOT1}));
    assert_eq!(parse_notice(&got, "notice"), Some(base.notices[0].clone()));
    let got = csharp_pg(oracle, ado, "retrieve-notices", json!({"group_id": G1}));
    let notices = parse_notices(&got, "notices");
    assert_eq!(notices.len(), 3);
    assert!(
        notices.contains(&base.notices[0])
            && notices.contains(&base.notices[1])
            && notices.contains(&base.notices[2])
    );

    let got = csharp_pg(oracle, ado, "retrieve-bans", json!({"group_id": G1}));
    let bans = parse_bans(&got, "bans");
    assert_eq!(bans.len(), 2);
    assert!(bans.contains(&base.bans[0]) && bans.contains(&base.bans[1]));
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-ban",
        json!({"group_id": G1, "principal_id": BANNED}),
    );
    assert_eq!(parse_ban(&got, "ban"), Some(base.bans[0].clone()));

    // The batch lookups answer the same rows; the exact engine order is
    // compared in the batch phase.
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-groups-by-id",
        json!({"group_ids": [G1, G1, G2, MISSING]}),
    );
    let batch = parse_groups(&got, "groups");
    assert_eq!(batch.len(), 2);
    assert!(batch.contains(&base.groups[0]) && batch.contains(&base.groups[1]));
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-roles-of-groups",
        json!({"group_ids": [G1, G1, G2]}),
    );
    let roles_batch = parse_roles(&got, "roles");
    assert_eq!(roles_batch.len(), 3);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-principal-roles",
        json!({"principal_id": AGENT}),
    );
    let principal_roles = parse_role_members(&got, "roles");
    assert_eq!(principal_roles.len(), 2);
    assert!(
        principal_roles.contains(&base.memberships[0])
            && principal_roles.contains(&base.memberships[2])
    );

    // The combinations the PostgreSQL plugin answers null (its TODO).
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-principal-group-membership",
        json!({"principal_id": AGENT, "group_id": G1}),
    );
    assert!(got["membership"].is_null(), "{got}");
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-principal-group-memberships",
        json!({"principal_id": AGENT}),
    );
    assert!(got["memberships"].is_null(), "{got}");
    assert!(
        store
            .retrieve_principal_group_membership(AGENT, uuid(G1))
            .await
            .expect("combination")
            .is_none()
    );
    assert!(
        store
            .retrieve_principal_group_memberships(AGENT)
            .await
            .expect("combinations")
            .is_none()
    );
}

/// The plugin writes over all eight tables; Rust reads the rows back,
/// including the uppercase id the `uuid` column normalizes.
async fn pg_csharp_writes(oracle: &str, ado: &str, store: &PgGroupsStore) {
    let h1 = uuid(H1);
    let h2 = uuid(H2);
    let g2 = uuid(G2);
    let r4 = uuid(R4);

    // The uppercase id in the request is stored as a uuid: both sides read
    // the lowercase canonical text back.
    let stored = csharp_pg(
        oracle,
        ado,
        "store-group",
        with_required(json!({"group_id": H1_UPPER, "data": {"Name": H1_NAME, "ShowInList": "1"}})),
    );
    assert_eq!(stored["stored"], true, "store-group answered {stored}");
    let stored = csharp_pg(
        oracle,
        ado,
        "store-group",
        with_required(json!({"group_id": H2, "data": {"Name": H2_NAME, "ShowInList": "1"}})),
    );
    assert_eq!(stored["stored"], true);
    assert_eq!(
        store.retrieve_group(h1).await.expect("h1"),
        Some(pg_group_data(
            h1,
            H1_NAME,
            &[("ShowInList", "1"), ("Charter", "c")]
        ))
    );
    assert_eq!(
        store.retrieve_group(h2).await.expect("h2"),
        Some(pg_group_data(
            h2,
            H2_NAME,
            &[("ShowInList", "1"), ("Charter", "c")]
        ))
    );
    let stored = csharp_pg(
        oracle,
        ado,
        "store-role",
        json!({"group_id": G2, "role_id": R4, "data": {"Name": "Oracle", "Powers": "3"}}),
    );
    assert_eq!(stored["stored"], true);
    assert_eq!(
        store.retrieve_role(g2, r4).await.expect("r4"),
        Some(pg_role_data(g2, r4, &[("Name", "Oracle"), ("Powers", "3")]))
    );
    let stored = csharp_pg(
        oracle,
        ado,
        "store-member",
        json!({"group_id": G2, "principal_id": ORACLE_AGENT, "data": {"SelectedRoleID": R4, "AccessToken": PG_NIL}}),
    );
    assert_eq!(stored["stored"], true);
    assert_eq!(
        store
            .retrieve_member(g2, ORACLE_AGENT)
            .await
            .expect("oracle member"),
        Some(pg_membership_data(
            g2,
            ORACLE_AGENT,
            &[("SelectedRoleID", R4)]
        ))
    );
    let stored = csharp_pg(
        oracle,
        ado,
        "store-role-member",
        json!({"group_id": G2, "role_id": R4, "principal_id": ORACLE_AGENT}),
    );
    assert_eq!(stored["stored"], true);
    assert_eq!(
        store
            .retrieve_role_member(g2, r4, ORACLE_AGENT)
            .await
            .expect("oracle rm"),
        Some(role_membership(g2, r4, ORACLE_AGENT))
    );
    let stored = csharp_pg(
        oracle,
        ado,
        "store-principal",
        json!({"principal_id": ORACLE_AGENT, "active_group_id": H1}),
    );
    assert_eq!(stored["stored"], true);
    assert_eq!(
        store
            .retrieve_principal(ORACLE_AGENT)
            .await
            .expect("oracle principal"),
        Some(PrincipalData {
            principal_id: ORACLE_AGENT.to_string(),
            active_group_id: h1,
        })
    );

    // The invite carries no `TMStamp`: the plugin cannot write the column
    // from text, and the row takes the `now()` default both sides read as
    // the same instant.
    let start = Utc::now().naive_utc();
    let stored = csharp_pg(
        oracle,
        ado,
        "store-invitation",
        json!({"invite_id": INV5, "group_id": H2, "role_id": R4, "principal_id": ORACLE_INVITEE, "data": {}}),
    );
    assert_eq!(stored["stored"], true);
    let end = Utc::now().naive_utc() + chrono::Duration::seconds(2);
    let inv5 = store
        .retrieve_invitation(uuid(INV5))
        .await
        .expect("inv5")
        .expect("row");
    let rust_stamp = parse_pg_stamp(inv5.data.get("TMStamp").expect("TMStamp"));
    assert!(
        ((start - chrono::Duration::seconds(2))..=end).contains(&rust_stamp),
        "INV5's {} is outside the write window",
        inv5.data["TMStamp"]
    );
    assert_eq!(inv5.group_id, h2);
    assert_eq!(inv5.role_id, r4);
    assert_eq!(inv5.principal_id, ORACLE_INVITEE);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV5}),
    );
    let plugin_inv5 = parse_invitation(&got, "invitation").expect("plugin inv5");
    assert_same_instant(
        plugin_inv5.data.get("TMStamp").expect("TMStamp"),
        inv5.data.get("TMStamp").expect("TMStamp"),
        INV5,
    );

    // The notice: `Message` is the NOT NULL column the schema gives no
    // default, and the integer `TMStamp` is Unix seconds through.
    let stored = csharp_pg(
        oracle,
        ado,
        "store-notice",
        json!({"group_id": H2, "notice_id": NOT4, "data": {"Message": "m", "TMStamp": "1700000000", "FromName": "oracle"}}),
    );
    assert_eq!(stored["stored"], true);
    let not4 = store
        .retrieve_notice(uuid(NOT4))
        .await
        .expect("not4")
        .expect("row");
    assert_eq!(not4.group_id, h2);
    assert_eq!(not4.data["TMStamp"], "1700000000");
    assert_eq!(not4.data["FromName"], "oracle");
    assert_eq!(not4.data["Message"], "m");
    assert_eq!(
        not4.data["Subject"], "",
        "an omitted column takes its default"
    );
    assert_eq!(not4.data["AttachmentItemID"], PG_NIL);
    assert_eq!(
        store.retrieve_ban(h2, ORBAN).await.expect("ban3"),
        None,
        "the ban below is stored next"
    );
    let stored = csharp_pg(
        oracle,
        ado,
        "store-ban",
        json!({"group_id": H2, "principal_id": ORBAN, "data": {"BanTime": "1700000001"}}),
    );
    assert_eq!(stored["stored"], true);
    assert_eq!(
        store.retrieve_ban(h2, ORBAN).await.expect("ban3"),
        Some(pg_ban_data(h2, ORBAN, &[("BanTime", "1700000001")]))
    );
    assert_eq!(store.member_count(g2).await.expect("g2 members"), 1);
    assert_eq!(store.role_count(g2).await.expect("g2 roles"), 2);
    let got = csharp_pg(oracle, ado, "member-count", json!({"group_id": G2}));
    assert_eq!(got["count"], 1, "member-count answered {got}");
    let got = csharp_pg(oracle, ado, "role-count", json!({"group_id": G2}));
    assert_eq!(got["count"], 2, "role-count answered {got}");
}

/// A multi-row read answers in the engine's order, which is not either side's
/// promise: neither `PGSQLGenericTableHandler.Get`'s statement
/// (`SELECT * FROM {realm} WHERE {field} IN (...)`, 221) nor the port's
/// `fetch`/`fetch_mapped` carries an `ORDER BY`, so PostgreSQL returns the
/// rows in the order its plan produces and the oracle process and the Rust
/// pool need not share that — their projections differ, the Rust side casting
/// every column to text. The rest of this phase already compares by length
/// and membership for exactly that reason ("The ban list answers in engine
/// order, which the two reads need not share"), and `docs/TESTING.md` sorts
/// the friends replay on PostgreSQL for the same reason.
///
/// These three comparisons therefore sort both sides on the table's primary
/// key, which is unique per row, so the result is still an exact comparison
/// of the same rows — a missing, extra or altered row fails — without
/// asserting an order neither side promises. The length assertions that pin
/// the batch boundary stay where they were.
fn sorted_groups(mut rows: Vec<GroupData>) -> Vec<GroupData> {
    rows.sort_by_key(|row| row.group_id);
    rows
}

fn sorted_roles(mut rows: Vec<RoleData>) -> Vec<RoleData> {
    rows.sort_by(|a, b| {
        a.group_id
            .cmp(&b.group_id)
            .then_with(|| a.role_id.cmp(&b.role_id))
    });
    rows
}

fn sorted_role_memberships(mut rows: Vec<RoleMembershipData>) -> Vec<RoleMembershipData> {
    rows.sort_by(|a, b| {
        a.group_id
            .cmp(&b.group_id)
            .then_with(|| a.role_id.cmp(&b.role_id))
            .then_with(|| a.principal_id.cmp(&b.principal_id))
    });
    rows
}

/// 501 ids span two `GroupsBatch.Size` statements; both sides answer the
/// same rows, duplicates collapsed once.
async fn pg_batch(oracle: &str, ado: &str, store: &PgGroupsStore) {
    let bulk_count = BATCH_SIZE + 1;
    pg_seed_bulk_groups(store, bulk_count).await;
    for i in 1..=3 {
        assert!(
            store
                .store_role(&pg_role_row(
                    bulk_id(i),
                    bulk_role_id(i),
                    &[("Name", "Bulk"), ("Powers", "1")]
                ))
                .await
                .expect("bulk role")
        );
    }
    let mut asked: Vec<String> = vec![MISSING.to_string()];
    let mut asked_ids = vec![uuid(MISSING)];
    for i in 1..=bulk_count {
        asked.push(bulk_id(i).to_string());
        asked.push(bulk_id(i).to_string());
        asked_ids.push(bulk_id(i));
        asked_ids.push(bulk_id(i));
    }
    let rust_rows = store
        .retrieve_groups_by_id(&asked_ids)
        .await
        .expect("rust batch");
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-groups-by-id",
        json!({"group_ids": asked}),
    );
    let csharp_rows = parse_groups(&got, "groups");
    // One more key than `GroupsBatch.Size`: two statements, every id found.
    assert_eq!(csharp_rows.len(), BATCH_SIZE + 1);
    assert_eq!(
        sorted_groups(rust_rows),
        sorted_groups(csharp_rows),
        "the 501-id batch diverged"
    );

    let mut role_asked = asked.clone();
    let mut role_ids = asked_ids.clone();
    for extra in [G1, G2, H1, H2] {
        role_asked.push(extra.to_string());
        role_ids.push(uuid(extra));
    }
    let rust_roles = store
        .retrieve_roles_of_groups(&role_ids)
        .await
        .expect("rust roles batch");
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-roles-of-groups",
        json!({"group_ids": role_asked}),
    );
    let csharp_roles = parse_roles(&got, "roles");
    // The three bulk roles, R1 and R2 of G1, R3 and R4 of G2.
    assert_eq!(csharp_roles.len(), 7);
    assert_eq!(
        sorted_roles(rust_roles),
        sorted_roles(csharp_roles),
        "the roles batch diverged"
    );

    let rust_principal = store
        .retrieve_principal_roles(AGENT)
        .await
        .expect("principal roles");
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-principal-roles",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(
        sorted_role_memberships(parse_role_members(&got, "roles")),
        sorted_role_memberships(rust_principal)
    );
}

/// For every search text, the plugin and the store answer the same rows.
/// Their order is the engine's and not a promise of either, so both sides
/// compare sorted; PostgreSQL's `lower()` folds beyond ASCII, so `CAFÉ`
/// matches `café` here where the SQLite store's ASCII-only `lower()` does
/// not — the engine answers, on both sides alike.
async fn pg_search_equivalence(oracle: &str, ado: &str, store: &PgGroupsStore) {
    let patterns = SEARCH_PATTERNS.iter().copied().chain([
        "oracle",
        "oracle group",
        "bulk-",
        "50",
        "DEAL",
        "listed",
        "slash",
        "second group",
        "%\\_",
        "\\\\",
        "''",
    ]);
    for pattern in patterns {
        let rust_rows = store.retrieve_groups(pattern).await.expect("rust search");
        let got = csharp_pg(oracle, ado, "retrieve-groups", json!({"pattern": pattern}));
        let csharp_rows = parse_groups(&got, "groups");
        assert_eq!(
            sorted_groups(rust_rows),
            sorted_groups(csharp_rows),
            "search {pattern:?} diverged"
        );
    }
    // The empty pattern answers every listed group: the nine minus the
    // unlisted, plus the two the plugin wrote, the bulk rows unlisted.
    let rust_rows = store.retrieve_groups("").await.expect("empty search");
    assert_eq!(
        rust_rows.len(),
        10,
        "the empty pattern answered {}",
        rust_rows.len()
    );
}

/// Deletes on both sides leave the same rows behind.
async fn pg_deletes(oracle: &str, ado: &str, store: &PgGroupsStore) {
    let deleted = csharp_pg(oracle, ado, "delete-group", json!({"group_id": G8}));
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp_pg(oracle, ado, "delete-group", json!({"group_id": G8}));
    assert_eq!(deleted["deleted"], false);
    assert!(
        store
            .retrieve_group(uuid(G8))
            .await
            .expect("g8 gone")
            .is_none()
    );
    let got = csharp_pg(oracle, ado, "retrieve-group", json!({"group_id": G8}));
    assert!(got["group"].is_null());

    assert!(store.delete_group(uuid(H2)).await.expect("rust deletes h2"));
    let got = csharp_pg(oracle, ado, "retrieve-group", json!({"group_id": H2}));
    assert!(got["group"].is_null());

    assert!(
        store
            .delete_member(uuid(G2), ORACLE_AGENT)
            .await
            .expect("rust deletes member")
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G2, "principal_id": ORACLE_AGENT}),
    );
    assert!(got["member"].is_null());
    let got = csharp_pg(oracle, ado, "member-count", json!({"group_id": G2}));
    assert_eq!(got["count"], 0);
    assert_eq!(store.member_count(uuid(G2)).await.expect("rust count"), 0);

    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-role",
        json!({"group_id": G1, "role_id": R2}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(
        store
            .retrieve_role(uuid(G1), uuid(R2))
            .await
            .expect("r2 gone")
            .is_none()
    );
    let got = csharp_pg(oracle, ado, "role-count", json!({"group_id": G1}));
    assert_eq!(got["count"], 1);
    assert_eq!(store.role_count(uuid(G1)).await.expect("rust count"), 1);

    assert!(
        store
            .delete_ban(uuid(G1), BANNED)
            .await
            .expect("rust deletes ban")
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-ban",
        json!({"group_id": G1, "principal_id": BANNED}),
    );
    assert!(got["ban"].is_null());
    let got = csharp_pg(oracle, ado, "retrieve-bans", json!({"group_id": G1}));
    let bans = parse_bans(&got, "bans");
    // The ban list answers in engine order, which the two reads need not
    // share, so the rows compare by membership, not position.
    assert_eq!(bans, vec![pg_ban_data(uuid(G1), BANNED2, &[])]);
    assert_eq!(
        store.retrieve_bans(uuid(G1)).await.expect("rust bans"),
        bans
    );

    assert!(
        store
            .delete_principal(ORACLE_AGENT)
            .await
            .expect("rust deletes principal")
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-principal",
        json!({"principal_id": ORACLE_AGENT}),
    );
    assert!(got["principal"].is_null());

    assert!(
        store
            .delete_invite(uuid(INV5))
            .await
            .expect("rust deletes invite")
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV5}),
    );
    assert!(got["invitation"].is_null());

    assert!(
        store
            .delete_notice(uuid(NOT4))
            .await
            .expect("rust deletes notice")
    );
    let got = csharp_pg(oracle, ado, "retrieve-notice", json!({"notice_id": NOT4}));
    assert!(got["notice"].is_null());

    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-role-member",
        json!({"group_id": G2, "role_id": R4, "principal_id": ORACLE_AGENT}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(
        store
            .retrieve_role_member(uuid(G2), uuid(R4), ORACLE_AGENT)
            .await
            .expect("rm gone")
            .is_none()
    );
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-role-member",
        json!({"group_id": G1, "role_id": R1, "principal_id": AGENT}),
    );
    assert_eq!(deleted["deleted"], true);
    assert!(
        store
            .delete_member_all_roles(uuid(G1), OTHER)
            .await
            .expect("rust deletes all roles")
    );
    let rust_rm = store
        .retrieve_roles_members(uuid(G1))
        .await
        .expect("rust rm");
    assert!(
        rust_rm.is_empty(),
        "G1 keeps no role member after AGENT's Owner row and all of OTHER's roles are deleted"
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-roles-members",
        json!({"group_id": G1}),
    );
    assert_eq!(parse_role_members(&got, "roles"), rust_rm);
    // The base fixture's AGENT membership in G2 survives the deletes above:
    // the principal roles answer exactly that row, and the plugin agrees.
    let rust_principal = store
        .retrieve_principal_roles(AGENT)
        .await
        .expect("principal roles");
    assert_eq!(
        rust_principal,
        vec![role_membership(uuid(G2), uuid(R3), AGENT)]
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-principal-roles",
        json!({"principal_id": AGENT}),
    );
    assert_eq!(parse_role_members(&got, "roles"), rust_principal);

    // The six deletes the plugin runs on its own side only: each removes a
    // throwaway row the plugin stored, answers true, answers false once the
    // row is gone, and Rust reads the same absence. The member and the ban
    // carry the columns the version 6 schema gives no default.
    let stored = csharp_pg(
        oracle,
        ado,
        "store-member",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL, "data": {"SelectedRoleID": PG_NIL, "AccessToken": PG_NIL}}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-member",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-member",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], false);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert!(got["member"].is_null());
    assert!(
        store
            .retrieve_member(uuid(G1), DEL_PRINCIPAL)
            .await
            .expect("del member gone")
            .is_none()
    );

    let stored = csharp_pg(
        oracle,
        ado,
        "store-role-member",
        json!({"group_id": G1, "role_id": R1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-member-all-roles",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-member-all-roles",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], false);
    assert!(
        store
            .retrieve_role_member(uuid(G1), uuid(R1), DEL_PRINCIPAL)
            .await
            .expect("del role member gone")
            .is_none()
    );

    let stored = csharp_pg(
        oracle,
        ado,
        "store-principal",
        json!({"principal_id": DEL_PRINCIPAL, "active_group_id": G1}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-principal",
        json!({"principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-principal",
        json!({"principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], false);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-principal",
        json!({"principal_id": DEL_PRINCIPAL}),
    );
    assert!(got["principal"].is_null());
    assert!(
        store
            .retrieve_principal(DEL_PRINCIPAL)
            .await
            .expect("del principal gone")
            .is_none()
    );

    let stored = csharp_pg(
        oracle,
        ado,
        "store-invitation",
        json!({"invite_id": INV10, "group_id": G1, "role_id": R1, "principal_id": DEL_PRINCIPAL, "data": {}}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp_pg(oracle, ado, "delete-invite", json!({"invite_id": INV10}));
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp_pg(oracle, ado, "delete-invite", json!({"invite_id": INV10}));
    assert_eq!(deleted["deleted"], false);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-invitation",
        json!({"invite_id": INV10}),
    );
    assert!(got["invitation"].is_null());
    assert!(
        store
            .retrieve_invitation(uuid(INV10))
            .await
            .expect("inv10 gone")
            .is_none()
    );

    let stored = csharp_pg(
        oracle,
        ado,
        "store-notice",
        json!({"group_id": G1, "notice_id": NOT9, "data": {"Message": "m", "TMStamp": "1700000000"}}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp_pg(oracle, ado, "delete-notice", json!({"notice_id": NOT9}));
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp_pg(oracle, ado, "delete-notice", json!({"notice_id": NOT9}));
    assert_eq!(deleted["deleted"], false);
    let got = csharp_pg(oracle, ado, "retrieve-notice", json!({"notice_id": NOT9}));
    assert!(got["notice"].is_null());
    assert!(
        store
            .retrieve_notice(uuid(NOT9))
            .await
            .expect("not9 gone")
            .is_none()
    );

    let stored = csharp_pg(
        oracle,
        ado,
        "store-ban",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL, "data": {"BanTime": "1700000001"}}),
    );
    assert_eq!(stored["stored"], true);
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-ban",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], true);
    let deleted = csharp_pg(
        oracle,
        ado,
        "delete-ban",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert_eq!(deleted["deleted"], false);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-ban",
        json!({"group_id": G1, "principal_id": DEL_PRINCIPAL}),
    );
    assert!(got["ban"].is_null());
    assert!(
        store
            .retrieve_ban(uuid(G1), DEL_PRINCIPAL)
            .await
            .expect("del ban gone")
            .is_none()
    );
}

/// The refusals the pin makes and the failures it swallows, plus the empty
/// pair no groups caller passes: `PGSQLGenericTableHandler.Get` tests only
/// that the field and key counts are equal, so an empty pair builds
/// `WHERE ` with nothing after it and PostgreSQL rejects the statement;
/// the store refuses the pair before the statement (`StoreError::EmptyPair`
/// is pinned by the unit test on `pair`, which no public method can reach
/// with an empty list).
async fn pg_refusals(oracle: &str, ado: &str, store: &PgGroupsStore, base: &PgBase) {
    // A `Data` key outside the schema: the plugin's UPDATE names a column
    // the table does not carry; the store refuses the key before the
    // statement.
    csharp_pg_refused(
        oracle,
        ado,
        "store-group",
        json!({"group_id": G1, "data": {"Bogus": "1"}}),
    );
    csharp_pg_refused(
        oracle,
        ado,
        "store-member",
        json!({"group_id": G1, "principal_id": AGENT, "data": {"NoSuch": "1"}}),
    );
    let mut bogus = base.groups[0].clone();
    bogus.data.insert("Bogus".to_string(), "1".to_string());
    assert!(matches!(
        store.store_group(&bogus).await,
        Err(StoreError::Column(name)) if name == "Bogus"
    ));
    let mut bogus_member = base.members[0].clone();
    bogus_member
        .data
        .insert("NoSuch".to_string(), "1".to_string());
    assert!(matches!(
        store.store_member(&bogus_member).await,
        Err(StoreError::Column(_))
    ));

    // A `Data` key naming a declared column: on PostgreSQL the plugin's
    // UPDATE assigns the column twice and the statement fails, where the
    // SQLite store's REPLACE runs and stores a row keyed by the `Data`
    // value (docs/found/Q33a.md). The store refuses the key earlier here,
    // so both sides refuse and the row stays untouched.
    csharp_pg_refused(
        oracle,
        ado,
        "store-group",
        with_required(json!({"group_id": G1, "data": {"GroupID": MISSING}})),
    );
    let mut declared = base.groups[0].clone();
    declared
        .data
        .insert("GroupID".to_string(), MISSING.to_string());
    assert!(matches!(
        store.store_group(&declared).await,
        Err(StoreError::Column(name)) if name == "GroupID"
    ));

    // The refused rows are untouched on both sides.
    assert_eq!(
        store
            .retrieve_group(base.groups[0].group_id)
            .await
            .expect("intact"),
        Some(base.groups[0].clone())
    );
    let got = csharp_pg(oracle, ado, "retrieve-group", json!({"group_id": G1}));
    assert_eq!(parse_group(&got, "group"), Some(base.groups[0].clone()));

    // The invites' `TMStamp`: the plugin casts the text to a `DateTime`
    // and throws; the store refuses the key with `StoreError::Stamp`.
    csharp_pg_refused(
        oracle,
        ado,
        "store-invitation",
        json!({"invite_id": INV10, "group_id": G1, "role_id": R1, "principal_id": DEL_PRINCIPAL, "data": {"TMStamp": "2021-06-01 00:00:00"}}),
    );
    let mut stamped = pg_invitation_data(uuid(INV10), uuid(G1), uuid(R1), DEL_PRINCIPAL);
    stamped
        .data
        .insert("TMStamp".to_string(), "2021-06-01 00:00:00".to_string());
    assert!(matches!(
        store.store_invitation(&stamped).await,
        Err(StoreError::Stamp(key)) if key == "TMStamp"
    ));

    // A first insert without the NOT NULL columns the version 6 schema
    // gives no default: PostgreSQL refuses on both sides and no row
    // appears.
    let no_charter = pg_probe_id(0x9201);
    csharp_pg_refused(
        oracle,
        ado,
        "store-group",
        json!({"group_id": no_charter.to_string(), "data": {"Name": "no charter"}}),
    );
    let mut missing = pg_group_row(no_charter, &[("Name", "no charter")]);
    missing.data.remove("Charter");
    assert!(matches!(
        store.store_group(&missing).await,
        Err(StoreError::Db(_))
    ));
    assert!(
        store
            .retrieve_group(no_charter)
            .await
            .expect("refused insert")
            .is_none()
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-group",
        json!({"group_id": no_charter.to_string()}),
    );
    assert!(got["group"].is_null());

    // `Powers` longer than the version 6 `varchar(36)`: PostgreSQL refuses
    // on both sides and the stored role is intact.
    let overlong = "1234567890123456789012345678901234567";
    csharp_pg_refused(
        oracle,
        ado,
        "store-role",
        json!({"group_id": G1, "role_id": R1, "data": {"Name": "Owner", "Description": "the owner", "Title": "Boss", "Powers": overlong}}),
    );
    let mut long = base.roles[0].clone();
    long.data.insert("Powers".to_string(), overlong.to_string());
    assert!(matches!(
        store.store_role(&long).await,
        Err(StoreError::Db(_))
    ));
    assert_eq!(
        store
            .retrieve_role(uuid(G1), uuid(R1))
            .await
            .expect("intact"),
        Some(base.roles[0].clone())
    );

    // `GroupsCount`: the plugin's `"Location" = ""` is a zero-length
    // delimited identifier on every PostgreSQL, and the statement fails on
    // both sides (TB row in docs/TRANQUILLITY_BUGS.md). The store issues
    // the plugin's statement unchanged, so the refusal is the engine's.
    let stderr = csharp_pg_refused(oracle, ado, "groups-count", json!({}));
    assert!(
        stderr.contains("zero-length delimited identifier"),
        "groups-count refused with {stderr}"
    );
    let count = store.groups_count().await;
    assert!(
        matches!(count, Err(StoreError::Db(_))),
        "the store answered {count:?}"
    );
    if let Err(StoreError::Db(error)) = count {
        assert!(
            error
                .to_string()
                .contains("zero-length delimited identifier"),
            "the store's refusal was {error}"
        );
    }

    // The delete-old statements: PostgreSQL 16 removed `abstime`, the
    // plugin's framework swallows the statement's failure and answers
    // success having removed nothing, and the port reproduces the split —
    // a statement error is swallowed, a connection error propagates.
    // Whatever the engine does, both sides do the same.
    let done = csharp_pg(oracle, ado, "delete-old-invites", json!({}));
    assert_eq!(
        done["done"], true,
        "the plugin's failure still answers done"
    );
    let csharp_left_old = store
        .retrieve_invitation(uuid(INV_OLD))
        .await
        .expect("old invite read")
        .is_some();
    store
        .delete_old_invites()
        .await
        .expect("rust delete old invites");
    let rust_left_old = store
        .retrieve_invitation(uuid(INV_OLD))
        .await
        .expect("old invite read")
        .is_some();
    assert_eq!(
        csharp_left_old, rust_left_old,
        "the two delete-old runs disagree on the 2019 invite"
    );

    let done = csharp_pg(oracle, ado, "delete-old-notices", json!({}));
    assert_eq!(done["done"], true);
    let csharp_left = store
        .retrieve_notice(uuid(NOT2))
        .await
        .expect("old notice read")
        .is_some();
    store
        .delete_old_notices()
        .await
        .expect("rust delete old notices");
    let rust_left = store
        .retrieve_notice(uuid(NOT2))
        .await
        .expect("old notice read")
        .is_some();
    assert_eq!(
        csharp_left, rust_left,
        "the two delete-old runs disagree on the 20-day notice"
    );
    // The recent notice survives either way.
    assert!(
        store
            .retrieve_notice(uuid(NOT3))
            .await
            .expect("recent notice")
            .is_some()
    );

    // An empty batch: neither side runs a statement.
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-groups-by-id",
        json!({"group_ids": []}),
    );
    assert_eq!(parse_groups(&got, "groups"), Vec::new());
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-roles-of-groups",
        json!({"group_ids": []}),
    );
    assert_eq!(parse_roles(&got, "roles"), Vec::new());
    assert_eq!(
        store.retrieve_groups_by_id(&[]).await.expect("empty batch"),
        Vec::new()
    );
    assert_eq!(
        store
            .retrieve_roles_of_groups(&[])
            .await
            .expect("empty roles batch"),
        Vec::new()
    );
}

/// A `(label, write body, expected data overrides)` write-conversion case.
/// The alias keeps the case arrays in `pg_write_conversions` under
/// clippy's type-complexity bound, as the sibling stores' test helpers do.
type ConversionCase = (&'static str, Value, &'static [(&'static str, &'static str)]);

/// The write-side conversions `PGSQLManager.CreateParameterValue`
/// (`PGSQLManager.cs` 200-243) makes per column type, probed through the
/// pinned oracle and compared on both sides in both directions: an
/// `integer` column takes `int.TryParse` and 0 when the text does not
/// parse — no wrap, no numeric prefix, no truncation, where the SQLite
/// store's integer read answers differently on every one of these — a
/// `uuid` column takes `UUID.TryParse` and nil when the text does not
/// parse, and a text column takes the string itself.
async fn pg_write_conversions(oracle: &str, ado: &str, store: &PgGroupsStore) {
    let integer_cases: [ConversionCase; 9] = [
        (
            "abc",
            json!({"MembershipFee": "abc"}),
            &[("MembershipFee", "0")],
        ),
        (
            "out of range",
            json!({"MembershipFee": "3000000000"}),
            &[("MembershipFee", "0")],
        ),
        (
            "numeric prefix",
            json!({"MembershipFee": "12abc"}),
            &[("MembershipFee", "0")],
        ),
        (
            "decimal",
            json!({"MembershipFee": "1.5"}),
            &[("MembershipFee", "0")],
        ),
        (
            "truncation",
            json!({"MembershipFee": "2.9"}),
            &[("MembershipFee", "0")],
        ),
        (
            "padded",
            json!({"MembershipFee": " 42 "}),
            &[("MembershipFee", "42")],
        ),
        (
            "signed",
            json!({"MembershipFee": "+7"}),
            &[("MembershipFee", "7")],
        ),
        (
            "empty",
            json!({"MembershipFee": ""}),
            &[("MembershipFee", "0")],
        ),
        (
            "unicode digits",
            json!({"MembershipFee": "١٢٣"}),
            &[("MembershipFee", "0")],
        ),
    ];
    for (n, (label, extra, expected)) in integer_cases.iter().enumerate() {
        let id = pg_probe_id(0x9001 + n as u16);
        let mut body = json!({"group_id": id.to_string(), "data": {}});
        merge_data(&mut body, extra);
        let body = with_required(body);
        let stored = csharp_pg(oracle, ado, "store-group", body);
        assert_eq!(stored["stored"], true, "{label}: {stored}");
        let mut exp: Vec<(&str, &str)> = (*expected).to_vec();
        exp.push(("Charter", "c"));
        let expected_row = pg_group_data(id, "", &exp);
        let got = csharp_pg(
            oracle,
            ado,
            "retrieve-group",
            json!({"group_id": id.to_string()}),
        );
        assert_eq!(
            parse_group(&got, "group"),
            Some(expected_row.clone()),
            "the plugin diverged on the integer text {label:?}"
        );
        let rust_row = store.retrieve_group(id).await.expect("rust read");
        assert_eq!(
            rust_row,
            Some(expected_row),
            "the store diverged on {label:?}"
        );
    }

    let uuid_cases: [ConversionCase; 3] = [
        (
            "garbage",
            json!({"InsigniaID": "garbage"}),
            &[("InsigniaID", PG_NIL)],
        ),
        (
            "compact upper",
            json!({"InsigniaID": "AABBCCDDEEFF00112233445566778899"}),
            &[("InsigniaID", "aabbccdd-eeff-0011-2233-445566778899")],
        ),
        (
            "space padded",
            json!({"FounderID": " 00000000-0000-4000-8000-00000000000a "}),
            &[("FounderID", "00000000-0000-4000-8000-00000000000a")],
        ),
    ];
    for (n, (label, extra, expected)) in uuid_cases.iter().enumerate() {
        let id = pg_probe_id(0x9020 + n as u16);
        let mut body = json!({"group_id": id.to_string(), "data": {}});
        merge_data(&mut body, extra);
        let body = with_required(body);
        let stored = csharp_pg(oracle, ado, "store-group", body);
        assert_eq!(stored["stored"], true, "{label}: {stored}");
        let mut exp: Vec<(&str, &str)> = (*expected).to_vec();
        exp.push(("Charter", "c"));
        let expected_row = pg_group_data(id, "", &exp);
        let got = csharp_pg(
            oracle,
            ado,
            "retrieve-group",
            json!({"group_id": id.to_string()}),
        );
        assert_eq!(
            parse_group(&got, "group"),
            Some(expected_row.clone()),
            "the plugin diverged on the uuid text {label:?}"
        );
        let rust_row = store.retrieve_group(id).await.expect("rust read");
        assert_eq!(
            rust_row,
            Some(expected_row),
            "the store diverged on {label:?}"
        );
    }

    // `Powers` is text: the value passes through, where the SQLite store's
    // `bigint` read saturates.
    let role_case = pg_probe_id(0x9030);
    let stored = csharp_pg(
        oracle,
        ado,
        "store-role",
        json!({"group_id": role_case.to_string(), "role_id": role_case.to_string(), "data": {"Name": "r", "Powers": "9223372036854775808"}}),
    );
    assert_eq!(stored["stored"], true);
    let expected_role = pg_role_data(
        role_case,
        role_case,
        &[("Name", "r"), ("Powers", "9223372036854775808")],
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-role",
        json!({"group_id": role_case.to_string(), "role_id": role_case.to_string()}),
    );
    assert_eq!(parse_role(&got, "role"), Some(expected_role.clone()));
    assert_eq!(
        store
            .retrieve_role(role_case, role_case)
            .await
            .expect("role read"),
        Some(expected_role)
    );

    // The ban's integer `BanTime` and the member's `Contribution` take the
    // same rule, and the notice's integer `TMStamp` too.
    let ban_case = pg_probe_id(0x9040);
    let stored = csharp_pg(
        oracle,
        ado,
        "store-ban",
        json!({"group_id": ban_case.to_string(), "principal_id": "conv-ban@grid.test", "data": {"BanTime": "99999999999999"}}),
    );
    assert_eq!(stored["stored"], true);
    let expected_ban = pg_ban_data(ban_case, "conv-ban@grid.test", &[("BanTime", "0")]);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-ban",
        json!({"group_id": ban_case.to_string(), "principal_id": "conv-ban@grid.test"}),
    );
    assert_eq!(parse_ban(&got, "ban"), Some(expected_ban.clone()));
    assert_eq!(
        store
            .retrieve_ban(ban_case, "conv-ban@grid.test")
            .await
            .expect("ban read"),
        Some(expected_ban)
    );

    let member_case = pg_probe_id(0x9041);
    let stored = csharp_pg(
        oracle,
        ado,
        "store-member",
        json!({"group_id": member_case.to_string(), "principal_id": "conv-member@grid.test", "data": {"SelectedRoleID": PG_NIL, "AccessToken": PG_NIL, "Contribution": "2.9"}}),
    );
    assert_eq!(stored["stored"], true);
    let expected_member = pg_membership_data(
        member_case,
        "conv-member@grid.test",
        &[("Contribution", "0")],
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-member",
        json!({"group_id": member_case.to_string(), "principal_id": "conv-member@grid.test"}),
    );
    assert_eq!(parse_member(&got, "member"), Some(expected_member.clone()));
    assert_eq!(
        store
            .retrieve_member(member_case, "conv-member@grid.test")
            .await
            .expect("member read"),
        Some(expected_member)
    );

    let notice_case = pg_probe_id(0x9042);
    let stored = csharp_pg(
        oracle,
        ado,
        "store-notice",
        json!({"group_id": notice_case.to_string(), "notice_id": notice_case.to_string(), "data": {"Message": "m", "TMStamp": "abc"}}),
    );
    assert_eq!(stored["stored"], true);
    let expected_notice = {
        let mut row = pg_notice_data(notice_case, notice_case, "", "0");
        row.data.insert("Message".to_string(), "m".to_string());
        row.data.insert("Subject".to_string(), "".to_string());
        row
    };
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-notice",
        json!({"notice_id": notice_case.to_string()}),
    );
    assert_eq!(parse_notice(&got, "notice"), Some(expected_notice.clone()));
    assert_eq!(
        store
            .retrieve_notice(notice_case)
            .await
            .expect("notice read"),
        Some(expected_notice)
    );

    // The same conversions through the store: Rust writes the raw texts,
    // the plugin reads the normalized answers.
    let rust_case = pg_probe_id(0x9050);
    assert!(
        store
            .store_group(&pg_group_row(
                rust_case,
                &[("MembershipFee", " 42 "), ("InsigniaID", "garbage")]
            ))
            .await
            .expect("rust store")
    );
    let expected_rust = pg_group_data(
        rust_case,
        "",
        &[("MembershipFee", "42"), ("InsigniaID", PG_NIL)],
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-group",
        json!({"group_id": rust_case.to_string()}),
    );
    assert_eq!(
        parse_group(&got, "group"),
        Some(expected_rust.clone()),
        "the plugin read a different row than the store wrote"
    );
    assert_eq!(
        store.retrieve_group(rust_case).await.expect("rust read"),
        Some(expected_rust)
    );

    let rust_role = pg_probe_id(0x9051);
    assert!(
        store
            .store_role(&pg_role_row(
                rust_role,
                rust_role,
                &[("Powers", "9223372036854775808")]
            ))
            .await
            .expect("rust role store")
    );
    let expected_rust_role =
        pg_role_data(rust_role, rust_role, &[("Powers", "9223372036854775808")]);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-role",
        json!({"group_id": rust_role.to_string(), "role_id": rust_role.to_string()}),
    );
    assert_eq!(
        parse_role(&got, "role"),
        Some(expected_rust_role.clone()),
        "the plugin read a different role than the store wrote"
    );
}

/// `Store` is an `UPDATE ... WHERE` the primary key, then an `INSERT`
/// (`PGSQLGenericTableHandler.cs` 366-470), not the SQLite store's
/// `REPLACE`: the columns a `Data` omits keep their stored values on the
/// update path, and a re-store of identical values still answers true
/// because PostgreSQL counts the rows the `UPDATE` matched.
async fn pg_update_keeps(oracle: &str, ado: &str, store: &PgGroupsStore) {
    let gid = pg_probe_id(0x9101);
    assert!(
        store
            .store_group(&pg_group_row(
                gid,
                &[("Name", "v1"), ("ShowInList", "1"), ("Location", "loc1")]
            ))
            .await
            .expect("first store")
    );
    // The second store's `Data` names only `Name`: the plugin's `UPDATE`
    // assigns just that column and the row's other columns keep their
    // stored values, where the SQLite store's `REPLACE` would reset every
    // column the `Data` omits to its default.
    let keep = GroupData {
        group_id: gid,
        data: data_map(&[("Name", "v2")]),
    };
    assert!(
        store.store_group(&keep).await.expect("sparse re-store"),
        "the update path answers true"
    );
    let row = store.retrieve_group(gid).await.expect("read").expect("row");
    assert_eq!(row.data["Name"], "v2");
    assert_eq!(
        row.data["ShowInList"], "1",
        "the UPDATE path keeps the column the sparse Data omits"
    );
    assert_eq!(row.data["Location"], "loc1");
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-group",
        json!({"group_id": gid.to_string()}),
    );
    assert_eq!(parse_group(&got, "group"), Some(row.clone()));

    // The plugin's own sparse re-store keeps too, and the store reads the
    // same row back.
    let stored = csharp_pg(
        oracle,
        ado,
        "store-group",
        json!({"group_id": gid.to_string(), "data": {"Name": "v3"}}),
    );
    assert_eq!(stored["stored"], true);
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-group",
        json!({"group_id": gid.to_string()}),
    );
    let plugin_row = parse_group(&got, "group").expect("row");
    assert_eq!(plugin_row.data["Name"], "v3");
    assert_eq!(plugin_row.data["ShowInList"], "1");
    let rust_row = store
        .retrieve_group(gid)
        .await
        .expect("rust read")
        .expect("row");
    assert_eq!(rust_row, plugin_row);

    // An identical re-store still answers true.
    let again = pg_probe_id(0x9104);
    let row_a = pg_group_row(again, &[("Name", "same")]);
    assert!(store.store_group(&row_a).await.expect("store once"));
    assert!(
        store.store_group(&row_a).await.expect("re-store"),
        "an identical re-store still answers true"
    );

    // A role keeps its `Powers` when a later store omits them.
    let rgid = pg_probe_id(0x9102);
    let rid = pg_probe_id(0x9103);
    assert!(
        store
            .store_role(&pg_role_row(rgid, rid, &[("Name", "n1"), ("Powers", "7")]))
            .await
            .expect("role store")
    );
    let keep_role = RoleData {
        group_id: rgid,
        role_id: rid,
        data: data_map(&[("Name", "n2")]),
    };
    assert!(
        store
            .store_role(&keep_role)
            .await
            .expect("role sparse re-store")
    );
    let role = store
        .retrieve_role(rgid, rid)
        .await
        .expect("role read")
        .expect("row");
    assert_eq!(role.data["Name"], "n2");
    assert_eq!(
        role.data["Powers"], "7",
        "the UPDATE path keeps the Powers the sparse Data omits"
    );
    let got = csharp_pg(
        oracle,
        ado,
        "retrieve-role",
        json!({"group_id": rgid.to_string(), "role_id": rid.to_string()}),
    );
    assert_eq!(parse_role(&got, "role"), Some(role));
}

/// Merge one JSON object of `Data` keys into a store-group body.
fn merge_data(body: &mut Value, extra: &Value) {
    if let (Some(fields), Some(extra)) = (
        body.get_mut("data").and_then(Value::as_object_mut),
        extra.as_object(),
    ) {
        for (key, value) in extra {
            fields.insert(key.clone(), value.clone());
        }
    }
}

// ------------------------------------------------------------- the bounds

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
/// bodies in parallel, so every probe that moves a `groups.store-` counter
/// shares this mutex: a refusal from one landing between another's `before`
/// snapshot and its re-read would pass the `> before` assertion even when that
/// probe's own call never reported through its limit id, and would fail the
/// `== before` half of a probe that read at the cap and expects no refusal.
/// Each probe holds the guard for its whole body. The seven SQLite probes
/// below and the three MySQL ones in `groups::mysql_tests` are the only tests
/// in this binary that move these two ids, so all ten take this lock; a MySQL
/// probe takes `MYSQL` first and this second, which is the one order either
/// file takes, so neither can hold one lock while waiting on the other.
/// `crates/ferroan-services/tests/groups_fuzz.rs` is a separate test binary
/// with its own counters and its own `PG_SERIAL`, so it is in this crate and
/// outside this race.
pub(super) static BOUNDS_SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// The bound probes' ids, disjoint from every family the comment at the top of
/// this file lists.
fn bound_id(n: u32) -> Uuid {
    uuid(&format!("00000000-0000-4000-8000-a577{n:08x}"))
}

/// A seeding pool whose commits skip the journal's fsync. The bound probes
/// seed cells of up to `MAX_STORE_ROW_BYTES`, and at the default setting one
/// such commit costs ~22 s on this host (the journal and the database each get
/// written and fsynced). No answer a probe reads depends on the durability:
/// the rows live in the scratch copy only, and the reading pool sees every
/// committed page. The services fuzz seeding pool sets the same two pragmas
/// for the same reason.
async fn seed_pool(path: &Path) -> sqlx::sqlite::SqlitePool {
    let pool = raw_pool(path).await;
    sqlx::query("PRAGMA synchronous = OFF")
        .execute(&pool)
        .await
        .expect("the seeding pool skips the fsync");
    sqlx::query("PRAGMA journal_mode = MEMORY")
        .execute(&pool)
        .await
        .expect("the seeding pool keeps the journal in memory");
    pool
}

/// Seed `count` membership rows under one group in one statement, a distinct
/// principal each. The row bound counts what a read keeps, so the probe needs
/// the rows, and a hundred thousand separately bound inserts would cost
/// seconds of their own on every run.
async fn seed_bound_members(path: &Path, group: &str, count: usize) {
    let pool = seed_pool(path).await;
    sqlx::query(
        "INSERT INTO os_groups_membership (GroupID, PrincipalID, SelectedRoleID) \
         SELECT ?, printf('q577-bound-%08d', n), '' \
         FROM (WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < ?) \
               SELECT n FROM seq)",
    )
    .bind(group)
    .bind(count as i64)
    .execute(&pool)
    .await
    .expect("seed the bound members");
    pool.close().await;
}

/// The two bounds are documented values and not tuning knobs. Every probe below,
/// and every one of the crate's fuzz bound probes, takes its seed size and its
/// expectation from these two constants, so a change to either would keep the
/// whole suite green while `docs/LIMITS.md`'s `groups.store-rows` and
/// `groups.store-row-bytes` rows, the crate's README and `docs/TESTING.md` all
/// went stale. The region's own bound probe pins literals instead —
/// `the_column_byte_bound_admits_1024_and_refuses_1025` — and this is the same
/// check for the stores' pair: the numbers the documents name, written here as
/// literals so that only a document change can make the two disagree.
#[test]
fn the_store_bounds_are_the_values_the_limits_row_documents() {
    assert_eq!(MAX_STORE_ROWS, 100_000);
    assert_eq!(MAX_STORE_ROW_BYTES, 64 * 1024 * 1024);
}

/// The row bound on one read: the pin's `DoQuery`
/// (`SQLiteGenericTableHandler.cs` 173-233, `result.Add` at 227 inside
/// `while (reader.Read())` at 183) keeps every row a `select` matches, so a
/// corrupt, foreign or restored `os_groups_Store` file decides how much one
/// read materializes. The store refuses past `MAX_STORE_ROWS` and reports
/// `groups.store-rows`; the cap itself admits exactly that many rows.
#[tokio::test]
async fn the_groups_store_refuses_a_read_past_the_row_bound() {
    // Serialised against the other bound probe; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    let group = bound_id(1);
    seed_bound_members(&path, &group.to_string(), MAX_STORE_ROWS).await;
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
    // One row past the cap: the read refuses, and the refusal is reported.
    sqlx::query(
        "INSERT INTO os_groups_membership (GroupID, PrincipalID, SelectedRoleID) \
         VALUES (?, 'q577-bound-overflow', '')",
    )
    .bind(group.to_string())
    .execute(&raw)
    .await
    .expect("seed the overflow member");
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    assert!(matches!(
        store.retrieve_members(group).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS) > before,
        "the row bound reports through groups.store-rows"
    );
    raw.close().await;
}

/// The row bound across a batch read: `RetrieveGroupsByID` deduplicates the
/// ids and chunks them at `BATCH_SIZE` keys per statement
/// (`IGroupsData.cs` 182-188), so one logical read can keep more rows than any
/// single statement answers. The bound covers the batch's kept rows across its
/// chunks, not only what one chunk's `select` returns.
#[tokio::test]
async fn the_groups_store_refuses_a_batch_past_the_row_bound() {
    // Serialised against the other bound probe; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    let count = MAX_STORE_ROWS + 1;
    sqlx::query(
        "INSERT INTO os_groups_groups (GroupID, Location, Name, ShowInList) \
         SELECT printf('00000000-0000-4000-8000-a577%08x', n), '', \
                printf('q577-batch-%08d', n), 0 \
         FROM (WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < ?) \
               SELECT n FROM seq)",
    )
    .bind(count as i64)
    .execute(&raw)
    .await
    .expect("seed the batch groups");
    let ids: Vec<Uuid> = (1..=count).map(|n| bound_id(n as u32)).collect();
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    assert!(matches!(
        store.retrieve_groups_by_id(&ids).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS) > before,
        "the batch's kept rows report through groups.store-rows"
    );
    raw.close().await;
}

/// The row bound across a batch read's *chunks*, in the order
/// `docs/LIMITS.md`'s `groups.store-rows` documents: the chunk reads carry the
/// count the batch has kept, so the crossing chunk's first row is refused on
/// the row bound — before that row's oversized cell is measured — and the
/// readout's value is one more than the cap. Chunk one here keeps exactly
/// `MAX_STORE_ROWS` roles (500 groups of 200, every row's measured text a
/// 36-character `GroupID`, a 36-character `RoleID` and an 18-character `Name`,
/// so the chunk sits near 9 MB, far under the 64 MiB bound, and the row bound
/// is what it reaches), and the crossing chunk carries three roles under one
/// `GroupID` —
/// more rows past the cap than one — whose first `Description` is a character
/// past the byte bound. Without the carry into the chunk reads, that chunk
/// counts only its own rows, reaches the oversized cell and reports
/// `groups.store-row-bytes`; the refusal the limit row documents is the row
/// one, and a single read past the same two bounds answers them in that order.
///
/// The admitted half first: a batch keeping exactly the cap answers `Ok` and
/// reports nothing, which pins the "the cap admits exactly 100,000 rows" half
/// of the limit row on the batch shape — no other probe does — and keeps the
/// refusal below from coming from inside the first chunk.
#[tokio::test]
async fn the_groups_store_refuses_a_cross_chunk_batch_on_the_row_bound() {
    // Serialised against the other bound probe; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    // 500 groups of 200 roles, seeded engine-side so the seeder allocates
    // nothing but the statement: one chunk of `BATCH_SIZE` ids keeps exactly
    // `MAX_STORE_ROWS` of them.
    sqlx::query(
        "INSERT INTO os_groups_roles (GroupID, RoleID, Name, Description, Powers) \
         SELECT printf('00000000-0000-4000-8000-a577%08x', (n - 1) / 200 + 1), \
                printf('00000000-0000-4000-8000-a577%08d', n), \
                printf('q577-xrow-%08d', n), '', '8' \
         FROM (WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < ?) \
               SELECT n FROM seq)",
    )
    .bind(MAX_STORE_ROWS as i64)
    .execute(&raw)
    .await
    .expect("seed the cap roles");
    // The crossing chunk: three roles under the 501st group, the first with a
    // `Description` a character past the byte bound. `hex(zeroblob(n))` answers
    // `2n` ASCII `0` characters, so `MAX_STORE_ROW_BYTES / 2 + 1` is one past
    // the bound, and the cell is text SQLite measures with no blob conversion.
    sqlx::query(
        "INSERT INTO os_groups_roles (GroupID, RoleID, Name, Description, Powers) \
         VALUES (printf('00000000-0000-4000-8000-a577%08x', 501), \
                 printf('00000000-0000-4000-8000-a577%08d', 900001), \
                 'q577-xrow-huge', hex(zeroblob(?)), '8'), \
                (printf('00000000-0000-4000-8000-a577%08x', 501), \
                 printf('00000000-0000-4000-8000-a577%08d', 900002), \
                 'q577-xrow-b', '', '8'), \
                (printf('00000000-0000-4000-8000-a577%08x', 501), \
                 printf('00000000-0000-4000-8000-a577%08d', 900003), \
                 'q577-xrow-c', '', '8')",
    )
    .bind((MAX_STORE_ROW_BYTES / 2 + 1) as i64)
    .execute(&raw)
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
    // The refusal half: the 501st id adds the crossing chunk, and the carried
    // count refuses its first row on the row bound before that row's oversized
    // cell is measured.
    let rows_before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    let bytes_before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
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
    assert_eq!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES),
        bytes_before,
        "the row bound refuses the crossing chunk's first row before the \
         oversized cell reports through groups.store-row-bytes"
    );
    raw.close().await;
}

/// The row bound inside one batch chunk, on the fan-out shape:
/// `RetrieveRolesOfGroups` puts up to `BATCH_SIZE` keys in a single `IN`, so one
/// statement can match every role of one group, and a corrupt or restored store
/// file can carry a hundred thousand of them under one `GroupID`. The chunk goes
/// through the same bounded stream as every other read (`get_in` into
/// `read_bounded`), so the refusal comes from inside the chunk, before the
/// batch's cross-chunk total is consulted at all.
#[tokio::test]
async fn the_groups_store_refuses_a_batch_chunk_past_the_row_bound() {
    // Serialised against the other bound probe; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    let group = bound_id(5);
    sqlx::query(
        "INSERT INTO os_groups_roles (GroupID, RoleID, Name, Powers) \
         SELECT ?, printf('00000000-0000-4000-8000-a577%08d', n), \
                printf('q577-fan-%08d', n), '8' \
         FROM (WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < ?) \
               SELECT n FROM seq)",
    )
    .bind(group.to_string())
    .bind((MAX_STORE_ROWS + 1) as i64)
    .execute(&raw)
    .await
    .expect("seed the fan-out roles");
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    assert!(
        matches!(
            store.retrieve_roles_of_groups(&[group]).await,
            Err(StoreError::Limit)
        ),
        "one group's hundred thousand roles refuse inside the chunk"
    );
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS) > before,
        "the chunk's kept rows report through groups.store-rows"
    );
    raw.close().await;
}

/// The byte bound on a batch path: one role of one group carrying a cell past
/// `MAX_STORE_ROW_BYTES`. The batch reads take the same measured projection as
/// the single reads, so a fan-out cannot smuggle an oversized cell past the
/// bound this record claims for them, and the refusal reports the byte id rather
/// than the row one.
#[tokio::test]
async fn the_groups_store_refuses_a_batch_past_the_byte_bound() {
    // Serialised against the other bound probe; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    let group = bound_id(6);
    let wide = "x".repeat(MAX_STORE_ROW_BYTES + 1);
    sqlx::query(
        "INSERT INTO os_groups_roles (GroupID, RoleID, Name, Description, Powers) \
         VALUES (?, ?, 'q577-wide-batch', ?, '8')",
    )
    .bind(group.to_string())
    .bind(bound_id(7).to_string())
    .bind(&wide)
    .execute(&raw)
    .await
    .expect("seed the wide role");
    drop(wide);
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(
        matches!(
            store.retrieve_roles_of_groups(&[group]).await,
            Err(StoreError::Limit)
        ),
        "a batch whose row is past the byte bound refuses"
    );
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "the oversized cell reports through groups.store-row-bytes"
    );
    raw.close().await;
}

/// The byte bound across a batch read's *chunks*: `RetrieveGroupsByID` dedupes
/// the ids and cuts them at `BATCH_SIZE` keys per statement
/// (`IGroupsData.cs` 182-188), so one logical read keeps several chunks' rows,
/// and the bound covers the read's total and not one statement's. The first
/// `BATCH_SIZE` rows here measure 130,056 bytes each — a 36-character `GroupID`,
/// a 20-character `Name` and a 130,000-character `Charter` — so the chunk
/// carries 65,028,000 of them, admitted whole under the 67,108,864 bound, and
/// the row past the boundary adds 5,000,056 to push the carried total over it.
/// Before the total was carried from one chunk to the next every chunk started
/// at zero, this read would have answered 501 rows, and no bound would have
/// refused it: the row bound is a hundred thousand rows away.
#[tokio::test]
async fn the_groups_store_refuses_a_batch_across_chunks_past_the_byte_bound() {
    // Serialised against the other bound probe; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    // `hex(zeroblob(n))` answers `2n` ASCII `0` characters, so every seeded cell
    // is text SQLite measures in bytes with no blob-to-text conversion, and the
    // seeder allocates nothing but the statement.
    let chunk_cell = 65_000;
    let last_cell = 2_500_000;
    let count = (BATCH_SIZE + 1) as i64;
    sqlx::query(
        "INSERT INTO os_groups_groups (GroupID, Location, Name, Charter) \
         SELECT printf('00000000-0000-4000-8000-a577%08x', n), '', \
                printf('q577-xchunk-%08d', n), \
                CASE WHEN n <= ? THEN hex(zeroblob(?)) ELSE hex(zeroblob(?)) END \
         FROM (WITH RECURSIVE seq(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM seq WHERE n < ?) \
               SELECT n FROM seq)",
    )
    .bind(BATCH_SIZE as i64)
    .bind(chunk_cell as i64)
    .bind(last_cell as i64)
    .bind(count)
    .execute(&raw)
    .await
    .expect("seed the cross-chunk groups");
    let ids: Vec<Uuid> = (1..=count).map(|n| bound_id(n as u32)).collect();
    // The admitted half first: one whole chunk is under the bound, so the read
    // answers and reports nothing. Without it the refusal below could come from
    // inside the first chunk and prove nothing about the carried total.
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
    // The row past the boundary: the first chunk's total is already carried into
    // the second chunk's read, so its first row refuses.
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
    raw.close().await;
}

/// The byte bound on three paths: one cell past the bound, the running total
/// of rows each under it, and an id cell past it. The pin decodes every cell of
/// every row it keeps (`SQLiteGenericTableHandler.cs` 173-233), so one corrupt
/// cell or one read of many large cells decides how much materializes. The
/// store measures each row's text cells in SQL, answers NULL for the cells of
/// a row past `MAX_STORE_ROW_BYTES` so they reach neither the driver nor a Rust
/// `String`, refuses the row and the read's running total, and reports
/// `groups.store-row-bytes`. The measurement covers the id columns too: a
/// `char(36)` column bounds no length in SQLite.
#[tokio::test]
async fn the_groups_store_refuses_a_read_past_the_byte_bound() {
    // Serialised against the other bound probe; see BOUNDS_SERIAL.
    let _bounds = BOUNDS_SERIAL.lock().await;
    let huge = "x".repeat(MAX_STORE_ROW_BYTES + 1);
    let half = "x".repeat(MAX_STORE_ROW_BYTES / 2 + 1);

    // One cell past the bound: the row refuses on its own.
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    let group = bound_id(2);
    sqlx::query(
        "INSERT INTO os_groups_groups (GroupID, Location, Name, Charter, ShowInList) \
         VALUES (?, '', 'q577-huge-charter', ?, 1)",
    )
    .bind(group.to_string())
    .bind(&huge)
    .execute(&raw)
    .await
    .expect("seed the wide group");
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(matches!(
        store.retrieve_group(group).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "one cell past the bound reports through groups.store-row-bytes"
    );
    raw.close().await;

    // Two rows each under the bound: every row reads on its own, and the read
    // that keeps both refuses on the running total.
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    for (id, name) in [(bound_id(3), "q577-half-a"), (bound_id(4), "q577-half-b")] {
        sqlx::query(
            "INSERT INTO os_groups_groups (GroupID, Location, Name, Charter, ShowInList) \
             VALUES (?, '', ?, ?, 1)",
        )
        .bind(id.to_string())
        .bind(name)
        .bind(&half)
        .execute(&raw)
        .await
        .expect("seed the half-wide group");
        let row = store
            .retrieve_group(id)
            .await
            .expect("a row under the bound reads")
            .expect("the row is found");
        assert_eq!(
            row.data.get("Charter").map(String::len),
            Some(half.len()),
            "the row under the bound keeps its own cell"
        );
    }
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(matches!(
        store.retrieve_groups("q577-half").await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "the running total reports through groups.store-row-bytes"
    );
    raw.close().await;

    // An id cell past the bound, read through a read that does not filter on
    // the id: the `char(36)` column holds more text than the whole bound.
    let (_dir, store, path) = open_sqlite().await;
    let raw = seed_pool(&path).await;
    sqlx::query(
        "INSERT INTO os_groups_groups (GroupID, Location, Name, ShowInList) \
         VALUES (?, '', 'q577-wide-id', 1)",
    )
    .bind(&huge)
    .execute(&raw)
    .await
    .expect("seed the wide-id group");
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(matches!(
        store.retrieve_groups("q577-wide-id").await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "an id cell past the bound reports through groups.store-row-bytes"
    );
    raw.close().await;
}

/// The bounds' extra column never reaches a decoded row. Every projection read
/// carries the row's own measured text bytes as one column beyond the table's
/// (`TEXT_BYTES`), and a DTO's `Data` is built from the table's declared
/// `data_columns`, not from the row's column list, so a decoded row answers
/// exactly the columns the pin's DTO carries. The two tables whose DTOs carry
/// no `Data` answer their literal fields and no map. A read-modify-write of a
/// decoded row is therefore accepted: a `Data` key outside `data_columns` is
/// what `Store` refuses with `StoreError::Column`, and the measured column is
/// not one.
#[tokio::test]
async fn a_decoded_row_carries_exactly_the_tables_data_columns() {
    let (_dir, store, _path) = open_sqlite().await;
    let base = write_base_rows(&store).await;
    let spec = |suffix: &str| {
        TABLES
            .iter()
            .find(|table| table.suffix == suffix)
            .expect("the table the model lists")
    };
    let same_keys = |data: &BTreeMap<String, String>, suffix: &str| {
        let want: BTreeSet<&str> = spec(suffix).data_columns.iter().copied().collect();
        let got: BTreeSet<&str> = data.keys().map(String::as_str).collect();
        assert_eq!(
            got, want,
            "the {suffix} row's Data carries the table's own columns and none \
             the read measures"
        );
    };

    let group_id = base.groups[0].group_id;
    let group = store
        .retrieve_group(group_id)
        .await
        .expect("the group reads")
        .expect("the group row is found");
    same_keys(&group.data, "_groups");
    // The decoded row goes back through `Store` without a refusal.
    store
        .store_group(&group)
        .await
        .expect("the read-modify-write of a decoded row is accepted");

    let member = &base.members[0];
    same_keys(
        &store
            .retrieve_member(member.group_id, &member.principal_id)
            .await
            .expect("the member reads")
            .expect("the member row is found")
            .data,
        "_membership",
    );

    let role = &base.roles[0];
    same_keys(
        &store
            .retrieve_role(role.group_id, role.role_id)
            .await
            .expect("the role reads")
            .expect("the role row is found")
            .data,
        "_roles",
    );

    let invite = &base.invites[0];
    same_keys(
        &store
            .retrieve_invitation(invite.invite_id)
            .await
            .expect("the invite reads")
            .expect("the invite row is found")
            .data,
        "_invites",
    );

    let notice = &base.notices[0];
    same_keys(
        &store
            .retrieve_notice(notice.notice_id)
            .await
            .expect("the notice reads")
            .expect("the notice row is found")
            .data,
        "_notices",
    );

    let ban = &base.bans[0];
    same_keys(
        &store
            .retrieve_ban(ban.group_id, &ban.principal_id)
            .await
            .expect("the ban reads")
            .expect("the ban row is found")
            .data,
        "_bans",
    );

    // The two tables whose DTOs carry no `Data` answer their literal fields.
    let held = &base.memberships[0];
    assert!(
        store
            .retrieve_role_member(held.group_id, held.role_id, &held.principal_id)
            .await
            .expect("the held role reads")
            .is_some(),
        "the rolemembership row reads"
    );
    let principal = &base.principal;
    assert!(
        store
            .retrieve_principal(&principal.principal_id)
            .await
            .expect("the principal reads")
            .is_some(),
        "the principals row reads"
    );
}

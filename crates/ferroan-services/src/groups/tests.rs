// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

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

use chrono::{NaiveDateTime, Utc};
use serde_json::{Value, json};
use uuid::Uuid;

use super::model::{
    BATCH_SIZE, BanData, GroupData, InvitationData, MembershipData, NoticeData, PrincipalData,
    RoleData, RoleMembershipData, escape_like, omv_uuid, search_pattern,
};
use super::store::{GroupsStore, StoreError};

// The id spaces are disjoint: base groups `0000000000NN`, odd spellings
// `...20NN` and the `aaaa`/`3333` families, bulk groups `000000001NNN` up,
// invites `...30NN`, notices `...50NN`, oracle-written groups `...40NN`,
// bulk roles `...70NN`, oracle role `...60NN`, the integer-rendering
// probes `...80NN`.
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
    let mut child = std::process::Command::new("dotnet")
        .arg(oracle)
        .arg(op)
        .env("DOTNET_NOLOGO", "1")
        .env("DOTNET_CLI_TELEMETRY_OPTOUT", "1")
        .env("MSBUILDDISABLENODEREUSE", "1")
        // The invite's `TMStamp` renders through the current culture; the
        // invariant culture keeps the comparison deterministic anywhere.
        .env("DOTNET_SYSTEM_GLOBALIZATION_INVARIANT", "1")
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

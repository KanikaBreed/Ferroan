// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Deterministic, bounded fuzz of the Groups V2 stores' row decoding (Q577).
//!
//! The threat model is the database file: the stores read the eight
//! `os_groups_*` tables of a SQLite (Q33a) or PostgreSQL (Q33c)
//! `os_groups_Store` database that another process, a restored archive or a
//! corrupt write may have filled with arbitrary cell text. AGENTS.md section 6
//! lists database rows beside packets and HTTP bodies as outside input: every
//! read must answer a structured result, never panic or hang.
//!
//! The fuzz is deterministic and bounded: a fixed splitmix64 seed, a fixed
//! round count, an edge-case corpus plus seeded random values, no network and
//! no oracle. The SQLite rounds always run, on a copy of
//! `fixtures/db/sqlite/os_groups_Store.db`. The PostgreSQL rounds run when
//! `FERROAN_POSTGRES_URL` names a database carrying the version 6 schema and
//! otherwise print the reason and pass, as the sibling store tests do.
//!
//! Each round seeds all eight tables and runs the whole read matrix against
//! the round's ids, then deletes its rows. The rounds come in three modes:
//!
//! - **clean** seeds the values its assertions judge — the exact id spellings,
//!   the empty `Location` `groups_count` filters on, the fixed `300`, `1` and
//!   `8` the integer columns carry, and a literal `Charter` — and asserts the
//!   reads answer `Ok` with those cells rendered the way `docs/found/Q33a.md`'s
//!   plugin probes answer them, so a broken fixture or a dead pool fails the
//!   round instead of passing silently. The content columns it does not judge
//!   still take the junk draw, so the mode is not a pin-shaped fixture
//!   throughout;
//! - **junk** seeds valid-UTF-8 junk — every `UUID.TryParse` failure spelling,
//!   integer text an `int(N)` column wraps or saturates on, `LIKE`
//!   metacharacters, Unicode — and asserts every read answers `Ok`. The pin's
//!   readers never refuse a text cell: a failed `UUID.TryParse` is the nil id
//!   (`SQLiteGenericTableHandler.cs` 194-200), and an `int(N)` column answers
//!   the `Int32` it wraps to. This is the non-vacuity guard: the fuzz cannot
//!   pass by erroring on everything.
//! - **hostile** seeds invalid-UTF-8 blobs into SQLite content columns, which
//!   SQLite stores without conversion and `CAST(... AS TEXT)` keeps
//!   byte-for-byte (probed: `cast(x'fffe' as text)` is two bytes, hex
//!   `FFFE`); the driver's UTF-8 decode refuses them, so every read must
//!   answer `Ok` or a `StoreError::Row`/`Db` refusal, never panic.
//!
//! The id and key columns stay text so a round's rows are unique and its
//! cleanup deletes by text. The bound probes — a read past the row count, a
//! batch past it, one cell past the byte bound, and a read whose rows are each
//! under it but whose running total is past it — are not part of the corpus:
//! the SQLite probes live with the store's own tests in `src/groups/tests.rs`,
//! and the PostgreSQL probes are at the end of this file, because a fuzz corpus
//! cannot seed past a bound that does not exist yet.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

use ferroan_db::Pool;
use ferroan_services::groups::{
    BATCH_SIZE, GroupsStore, MAX_STORE_ROW_BYTES, MAX_STORE_ROWS, PgGroupsStore, StoreError,
    TABLES, escape_like, omv_uuid, search_pattern,
};
use uuid::Uuid;

/// The fixed fuzz seed. Every round is reproducible from this one constant.
const SEED: u64 = 0x0577_5EED_C0DE_2026;

/// The number of seeded database rounds per backend.
const ROUNDS: usize = 96;

/// The number of PostgreSQL rounds; the engine's own types make every SQLite
/// junk shape unreachable there, so fewer rounds cover the same corpus.
const PG_ROUNDS: usize = 24;

/// The number of iterations for the pure-function fuzz.
const PURE_ROUNDS: usize = 4096;

/// The oversized cell of the fat-cell round: 8 MiB of `x` in a `Charter`,
/// under every bound the stores carry, so the read must still answer `Ok`
/// with all the bytes.
const FAT_CELLS: usize = 8 * 1024 * 1024;

/// The Ok reads the whole corpus must produce: the clean and junk rounds alone
/// offer `ROUNDS * 2 / 3 * 26`, so this floor fails a store that refuses or
/// reads nothing.
const MIN_OK_READS: usize = 1000;

/// The clean round's `Charter`. A literal rather than a corpus draw, because
/// `assert_clean` judges its exact text: a guard that drew from `text_corpus()`
/// would hold only while the seed never drew that corpus's empty first entry,
/// and a corpus edit would then turn a non-vacuity guard red with a message
/// that blames the store. The round's rows are keyed and deleted by id and
/// `Name`, so a literal here is safe for the cleanup.
const CLEAN_CHARTER: &str = "q577-clean-charter";

// --------------------------------------------------------------------- RNG

/// splitmix64: one state word, no allocation per draw, the same generator
/// shape the pinned probes use.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn pick<'a>(&mut self, slice: &'a [&'a str]) -> &'a str {
        slice[(self.next() as usize) % slice.len()]
    }

    fn uuid(&mut self) -> Uuid {
        let hi = self.next();
        let lo = self.next();
        // Version 4 and the variant bits, as `Uuid::new_v4` sets them, so a
        // seeded id is a real id the keyed reads can address.
        let mut bytes = [0u8; 16];
        bytes[0..8].copy_from_slice(&hi.to_be_bytes());
        bytes[8..16].copy_from_slice(&lo.to_be_bytes());
        bytes[6] = (bytes[6] & 0x0f) | 0x40;
        bytes[8] = (bytes[8] & 0x3f) | 0x80;
        Uuid::from_bytes(bytes)
    }
}

// ----------------------------------------------------------------- corpora

/// The edge-case text corpus. The first entries are the spellings the pin's
/// probes already pin (`SQLiteGenericTableHandler.cs` 194-200 and the integer
/// renders of `docs/found/Q33a.md`); the rest are shapes a corrupt or foreign
/// write can leave in a cell.
fn text_corpus() -> &'static [&'static str] {
    &[
        "",
        " ",
        "\t",
        "  padded  ",
        "00000000-0000-0000-0000-000000000000",
        "{00000000-0000-0000-0000-00000000000a}",
        "urn:uuid:00000000-0000-0000-0000-00000000000a",
        "\t00000000-0000-0000-0000-00000000000a",
        " 00000000-0000-0000-0000-00000000000a",
        "0000000000000000000000000000000a",
        "00000000-0000-0000-0000-00000000000A",
        "00000000-0000-000-0000-00000000000a",
        "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz",
        "not-a-uuid",
        "0",
        "-1",
        "+7",
        "1.5",
        "-1.5",
        "12abc",
        "abc",
        "3000000000",
        "-3000000000",
        "2147483648",
        "9223372036854775808",
        "-9223372036854775809",
        "1e5",
        "0x10",
        " 42 ",
        "١٢٣",
        "0000000000000000000009",
        "99999999999999999999999999",
        "%",
        "_",
        "\\",
        "a%b_c\\d",
        "'",
        "\"",
        "%\\%",
        "café",
        "CAFÉ",
        "𝄞 clef",
        "é",
        "a\rb",
        "line\nbreak",
        "NULL",
        "null",
        "True",
        "0001-01-01 00:00:00",
        "2026-12-10",
        "CURRENT_TIMESTAMP",
        "00000000-0000-0000-0000-00000000000a extra",
        "  ",
        "\u{7}",
    ]
}

/// The integer-column corpus: text an `int(N)` or `bigint(20)` column's
/// affinity and the plugin's integer read can answer.
fn int_corpus() -> &'static [&'static str] {
    &[
        "0",
        "-1",
        "+7",
        "1",
        "42",
        "2147483647",
        "-2147483648",
        "3000000000",
        "9223372036854775807",
        "-9223372036854775808",
        "12abc",
        "1.5",
        "",
        "abc",
    ]
}

/// A junk id text for the round's `Uuid`: one spelling per call, derived from
/// the id or the round so the ids stay unique. `mode` 0 answers the exact
/// lowercase text the keyed reads bind; the other modes answer spellings
/// `UUID.TryParse` refuses or reads as the nil id, as the pin's fifteen
/// spellings answer (`docs/found/Q33a.md`).
fn id_text(rng: &mut Rng, id: Uuid, mode: u64, round: usize) -> String {
    let dashed = id.to_string();
    match mode {
        0 => dashed,
        1 => dashed.to_ascii_uppercase(),
        2 => id.as_simple().to_string(),
        3 => format!(" {dashed}"),
        4 => format!("{dashed} "),
        5 => format!("  {dashed}  "),
        6 => format!("{{{dashed}}}"),
        7 => format!("urn:uuid:{dashed}"),
        8 => format!("\t{dashed}"),
        9 => {
            // A misplaced dash: still 36 characters, five dashes in it.
            format!("{}-{}", &dashed[..20], &dashed[21..])
        }
        10 => {
            // Bad hex in the tail.
            let mut chars: Vec<char> = dashed.chars().collect();
            let at = 20 + round % (chars.len() - 20);
            chars[at] = 'z';
            chars.into_iter().collect()
        }
        _ => format!("{}-q577-{:04}", rng.pick(text_corpus()), round),
    }
}

/// Seeded random valid-UTF-8 junk: a corpus entry, or random characters
/// including the control and Unicode shapes a foreign write leaves behind.
/// Never contains a NUL: PostgreSQL text refuses one.
fn junk_text(rng: &mut Rng) -> String {
    match rng.below(4) {
        0..=2 => rng.pick(text_corpus()).to_string(),
        _ => {
            let mut text = String::new();
            let len = 1 + rng.below(40);
            for _ in 0..len {
                let ch = match rng.below(6) {
                    0 => char::from_u32(0x20 + rng.below(0x60) as u32).unwrap_or('a'),
                    1 => char::from_u32(0xA0 + rng.below(0x2000) as u32).unwrap_or('é'),
                    2 => char::from_u32(0x1F300 + rng.below(0x400) as u32).unwrap_or('x'),
                    3 => char::from_u32(1 + rng.below(0x1F) as u32).unwrap_or('?'),
                    4 => ['%', '_', '\\', '\'', '"', '+', '[', ']'][(rng.next() as usize) % 8],
                    _ => (b'a' + (rng.next() as u8 % 26)) as char,
                };
                text.push(ch);
            }
            text
        }
    }
}

/// An invalid-UTF-8 blob for the hostile rounds: bytes SQLite stores in a TEXT
/// column without conversion. The round-unique tail keeps a keyed column from
/// colliding, although the hostile rounds keep blobs out of the key columns.
fn hostile_blob(rng: &mut Rng, round: usize) -> Vec<u8> {
    let mut bytes = vec![0xFFu8, 0xFE, 0x80, 0xC0];
    let len = rng.below(64);
    for _ in 0..len {
        bytes.push(rng.next() as u8);
    }
    bytes.extend_from_slice(format!("-q577-{round:04}").as_bytes());
    bytes
}

// ------------------------------------------------------------------ binds

/// One bound value of a seed statement: text, or bytes for the hostile rounds.
enum Bind {
    Text(String),
    Blob(Vec<u8>),
}

/// Run one seed statement with its binds, in order.
async fn seed(raw: &sqlx::sqlite::SqlitePool, sql: &str, binds: &[Bind]) {
    let mut query = sqlx::query(sql);
    for bind in binds {
        query = match bind {
            Bind::Text(text) => query.bind(text.as_str()),
            Bind::Blob(bytes) => query.bind(bytes.as_slice()),
        };
    }
    query.execute(raw).await.expect("seed the round");
}

/// Run one cleanup statement with its binds.
async fn remove(raw: &sqlx::sqlite::SqlitePool, table: &str, terms: &str, values: &[&str]) {
    let sql = format!("DELETE FROM {table} WHERE {terms}");
    let mut query = sqlx::query(&sql);
    for value in values {
        query = query.bind(*value);
    }
    query.execute(raw).await.expect("unseed the round");
}

// ------------------------------------------------------------------ rounds

/// What one round seeded, for the read matrix, the clean assertions and the
/// cleanup.
struct Round {
    group: Uuid,
    role: Uuid,
    notice: Uuid,
    invite: Uuid,
    group_text: String,
    role_text: String,
    notice_text: String,
    invite_text: String,
    principal: String,
    name: String,
    pattern: String,
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Clean,
    Junk,
    Hostile,
}

/// The round's mode: every third round of each kind, deterministic from the
/// round index so the corpus covers all three.
fn mode_of(round: usize) -> Mode {
    match round % 3 {
        0 => Mode::Clean,
        1 => Mode::Junk,
        _ => Mode::Hostile,
    }
}

/// A content cell of one round: junk text, or an invalid-UTF-8 blob in the
/// hostile mode. The key columns never take a blob, so the round's rows stay
/// unique and its cleanup deletes by text.
fn content_cell(rng: &mut Rng, round: usize, mode: Mode) -> Bind {
    if mode == Mode::Hostile && rng.below(3) == 0 {
        Bind::Blob(hostile_blob(rng, round))
    } else {
        Bind::Text(junk_text(rng))
    }
}

fn int_cell(rng: &mut Rng, mode: Mode) -> Bind {
    if mode == Mode::Clean {
        Bind::Text("300".to_string())
    } else {
        Bind::Text(rng.pick(int_corpus()).to_string())
    }
}

/// Seed all eight tables for one round.
async fn seed_round(raw: &sqlx::sqlite::SqlitePool, rng: &mut Rng, round: usize) -> Round {
    let mode = mode_of(round);
    let group = rng.uuid();
    let role = rng.uuid();
    let notice = rng.uuid();
    let invite = rng.uuid();
    // The clean round's keyed reads bind the exact lowercase text, so its id
    // columns take the exact spelling; the other modes draw a spelling.
    let id_mode = if mode == Mode::Clean {
        0
    } else {
        rng.below(12)
    };
    let group_text = id_text(rng, group, id_mode, round);
    let role_text = id_text(rng, role, id_mode, round);
    let notice_text = id_text(rng, notice, id_mode, round);
    let invite_text = id_text(rng, invite, id_mode, round);
    // The principals table is keyed on the principal alone, so every mode
    // keeps it unique per round.
    let principal = if mode == Mode::Clean {
        format!("agent-{:04}@grid.test", round)
    } else {
        format!("{}-q577-{:04}", junk_text(rng), round)
    };
    let name = format!(
        "q577-{}-{:04}",
        format!("{mode:?}").to_ascii_lowercase(),
        round
    );
    let pattern = if mode == Mode::Clean {
        name.clone()
    } else {
        search_pattern(&junk_text(rng))
    };
    let nil = Uuid::nil().to_string();
    let id_or_nil = |rng: &mut Rng, mode: Mode| -> Bind {
        if mode == Mode::Clean {
            Bind::Text(nil.clone())
        } else {
            content_cell(rng, round, mode)
        }
    };

    // The groups table. `ShowInList` stays 1 so the scan reads decode this
    // round's rows, and the clean round's empty `Location` is what
    // `groups_count` counts; the other integer columns carry the fuzz.
    seed(
        raw,
        "INSERT INTO os_groups_groups (GroupID, Location, Name, Charter, InsigniaID, FounderID, \
         MembershipFee, OpenEnrollment, ShowInList, AllowPublish, MaturePublish, OwnerRoleID) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, 1, ?, ?, ?)",
        &[
            Bind::Text(group_text.clone()),
            if mode == Mode::Clean {
                Bind::Text(String::new())
            } else {
                content_cell(rng, round, mode)
            },
            Bind::Text(name.clone()),
            if mode == Mode::Clean {
                Bind::Text(CLEAN_CHARTER.to_string())
            } else {
                content_cell(rng, round, mode)
            },
            id_or_nil(rng, mode),
            id_or_nil(rng, mode),
            int_cell(rng, mode),
            content_cell(rng, round, mode),
            int_cell(rng, mode),
            int_cell(rng, mode),
            Bind::Text(role_text.clone()),
        ],
    )
    .await;

    seed(
        raw,
        "INSERT INTO os_groups_membership (GroupID, PrincipalID, SelectedRoleID, Contribution, \
         ListInProfile, AcceptNotices, AccessToken) VALUES (?, ?, ?, ?, 1, 1, ?)",
        &[
            Bind::Text(group_text.clone()),
            Bind::Text(principal.clone()),
            Bind::Text(role_text.clone()),
            int_cell(rng, mode),
            id_or_nil(rng, mode),
        ],
    )
    .await;

    let powers = if mode == Mode::Clean {
        "8".to_string()
    } else {
        rng.pick(text_corpus()).to_string()
    };
    seed(
        raw,
        "INSERT INTO os_groups_roles (GroupID, RoleID, Name, Description, Title, Powers) \
         VALUES (?, ?, ?, ?, ?, ?)",
        &[
            Bind::Text(group_text.clone()),
            Bind::Text(role_text.clone()),
            content_cell(rng, round, mode),
            content_cell(rng, round, mode),
            content_cell(rng, round, mode),
            Bind::Text(powers),
        ],
    )
    .await;

    seed(
        raw,
        "INSERT INTO os_groups_rolemembership (GroupID, RoleID, PrincipalID) VALUES (?, ?, ?)",
        &[
            Bind::Text(group_text.clone()),
            Bind::Text(role_text.clone()),
            Bind::Text(principal.clone()),
        ],
    )
    .await;

    seed(
        raw,
        "INSERT INTO os_groups_invites (InviteID, GroupID, RoleID, PrincipalID, TMStamp) \
         VALUES (?, ?, ?, ?, ?)",
        &[
            Bind::Text(invite_text.clone()),
            Bind::Text(group_text.clone()),
            Bind::Text(role_text.clone()),
            Bind::Text(principal.clone()),
            content_cell(rng, round, mode),
        ],
    )
    .await;

    seed(
        raw,
        "INSERT INTO os_groups_notices (GroupID, NoticeID, TMStamp, FromName, Subject, Message, \
         HasAttachment, AttachmentType, AttachmentName, AttachmentItemID, AttachmentOwnerID) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        &[
            Bind::Text(group_text.clone()),
            Bind::Text(notice_text.clone()),
            int_cell(rng, mode),
            content_cell(rng, round, mode),
            content_cell(rng, round, mode),
            content_cell(rng, round, mode),
            int_cell(rng, mode),
            int_cell(rng, mode),
            content_cell(rng, round, mode),
            id_or_nil(rng, mode),
            content_cell(rng, round, mode),
        ],
    )
    .await;

    seed(
        raw,
        "INSERT INTO os_groups_principals (PrincipalID, ActiveGroupID) VALUES (?, ?)",
        &[
            Bind::Text(principal.clone()),
            Bind::Text(group_text.clone()),
        ],
    )
    .await;

    seed(
        raw,
        "INSERT INTO os_groups_bans (GroupID, PrincipalID, BanTime) VALUES (?, ?, ?)",
        &[
            Bind::Text(group_text.clone()),
            Bind::Text(principal.clone()),
            int_cell(rng, mode),
        ],
    )
    .await;

    Round {
        group,
        role,
        notice,
        invite,
        group_text,
        role_text,
        notice_text,
        invite_text,
        principal,
        name,
        pattern,
        mode,
    }
}

/// Delete one round's rows from all eight tables, by the texts it seeded, so
/// the rounds stay small and a later round's scan reads see only their own
/// rows.
async fn unseed(raw: &sqlx::sqlite::SqlitePool, round: &Round) {
    remove(
        raw,
        "os_groups_groups",
        "GroupID = ? OR Name = ?",
        &[round.group_text.as_str(), round.name.as_str()],
    )
    .await;
    remove(
        raw,
        "os_groups_membership",
        "GroupID = ? OR PrincipalID = ?",
        &[round.group_text.as_str(), round.principal.as_str()],
    )
    .await;
    remove(
        raw,
        "os_groups_roles",
        "GroupID = ? OR RoleID = ?",
        &[round.group_text.as_str(), round.role_text.as_str()],
    )
    .await;
    remove(
        raw,
        "os_groups_rolemembership",
        "GroupID = ? OR RoleID = ? OR PrincipalID = ?",
        &[
            round.group_text.as_str(),
            round.role_text.as_str(),
            round.principal.as_str(),
        ],
    )
    .await;
    remove(
        raw,
        "os_groups_invites",
        "InviteID = ? OR GroupID = ?",
        &[round.invite_text.as_str(), round.group_text.as_str()],
    )
    .await;
    remove(
        raw,
        "os_groups_notices",
        "NoticeID = ? OR GroupID = ?",
        &[round.notice_text.as_str(), round.group_text.as_str()],
    )
    .await;
    remove(
        raw,
        "os_groups_principals",
        "PrincipalID = ?",
        &[round.principal.as_str()],
    )
    .await;
    remove(
        raw,
        "os_groups_bans",
        "GroupID = ? OR PrincipalID = ?",
        &[round.group_text.as_str(), round.principal.as_str()],
    )
    .await;
}

/// The read tally of one round: how many reads answered `Ok`, and the refusals
/// themselves.
struct Tally {
    ok: usize,
    refusals: Vec<StoreError>,
}

impl Tally {
    fn new() -> Self {
        Self {
            ok: 0,
            refusals: Vec::new(),
        }
    }

    fn push<T: std::fmt::Debug>(&mut self, result: Result<T, StoreError>) {
        match result {
            Ok(_) => self.ok += 1,
            Err(error) => self.refusals.push(error),
        }
    }

    fn push_i64(&mut self, result: Result<i64, StoreError>) {
        self.push(result.map(|value| value.to_string()));
    }

    fn refusal_text(&self) -> Vec<String> {
        self.refusals.iter().map(ToString::to_string).collect()
    }
}

/// Run the whole read matrix for one round.
async fn read_matrix(store: &GroupsStore, round: &Round, tally: &mut Tally) {
    // Keyed reads. With a non-exact `GroupID` spelling they answer no row,
    // which is the pin's answer for the same bound text.
    tally.push(store.retrieve_group(round.group).await);
    tally.push(store.retrieve_group_by_name(&round.name).await);
    tally.push(store.retrieve_groups(&round.pattern).await);
    tally.push(store.retrieve_groups("").await);
    tally.push(
        store
            .retrieve_groups_by_id(&[round.group, Uuid::nil(), Uuid::from_u128(u128::MAX)])
            .await,
    );
    tally.push_i64(store.groups_count().await);
    tally.push(store.retrieve_member(round.group, &round.principal).await);
    tally.push(store.retrieve_members(round.group).await);
    tally.push(store.retrieve_memberships(&round.principal).await);
    tally.push_i64(store.member_count(round.group).await);
    tally.push(store.retrieve_role(round.group, round.role).await);
    tally.push(store.retrieve_roles(round.group).await);
    tally.push_i64(store.role_count(round.group).await);
    tally.push(store.retrieve_roles_members(round.group).await);
    tally.push(store.retrieve_role_members(round.group, round.role).await);
    tally.push(
        store
            .retrieve_member_roles(round.group, &round.principal)
            .await,
    );
    tally.push(
        store
            .retrieve_role_member(round.group, round.role, &round.principal)
            .await,
    );
    tally.push_i64(store.role_member_count(round.group, round.role).await);
    tally.push(store.retrieve_principal(&round.principal).await);
    tally.push(store.retrieve_invitation(round.invite).await);
    tally.push(
        store
            .retrieve_invitation_of(round.group, &round.principal)
            .await,
    );
    tally.push(store.retrieve_notice(round.notice).await);
    tally.push(store.retrieve_notices(round.group).await);
    tally.push(store.retrieve_bans(round.group).await);
    tally.push(store.retrieve_ban(round.group, &round.principal).await);
    tally.push(store.retrieve_principal_roles(&round.principal).await);
}

/// The clean round's value assertions: the seeded cells come back rendered the
/// way the pin's readers answer them. The values are the round's own literals
/// and the renderings `docs/found/Q33a.md`'s plugin probes pin (`"300"` stays
/// `300` through the `Int32` wrap, `"8"` through the `Int64` read, text as
/// stored).
async fn assert_clean(store: &GroupsStore, round: &Round) {
    let cell = |data: &BTreeMap<String, String>, key: &str| data.get(key).cloned();

    let group = store
        .retrieve_group(round.group)
        .await
        .expect("the clean group reads")
        .expect("the clean group row is found");
    assert_eq!(group.group_id, round.group);
    assert_eq!(
        cell(&group.data, "Name").as_deref(),
        Some(round.name.as_str())
    );
    assert_eq!(cell(&group.data, "MembershipFee").as_deref(), Some("300"));
    assert_eq!(cell(&group.data, "ShowInList").as_deref(), Some("1"));
    assert_eq!(
        cell(&group.data, "OwnerRoleID").as_deref(),
        Some(round.role_text.as_str())
    );
    assert_eq!(
        cell(&group.data, "Charter").as_deref(),
        Some(CLEAN_CHARTER),
        "the clean round's charter comes back exactly as seeded"
    );

    let by_name = store
        .retrieve_group_by_name(&round.name)
        .await
        .expect("the clean name lookup reads")
        .expect("the clean name lookup finds the row");
    assert_eq!(by_name.group_id, round.group);

    let scanned = store
        .retrieve_groups(&round.name)
        .await
        .expect("the clean scan reads");
    assert!(
        scanned.iter().any(|found| found.group_id == round.group),
        "the clean scan finds the round's group"
    );

    let member = store
        .retrieve_member(round.group, &round.principal)
        .await
        .expect("the clean member reads")
        .expect("the clean member row is found");
    assert_eq!(member.principal_id, round.principal);
    assert_eq!(
        cell(&member.data, "SelectedRoleID").as_deref(),
        Some(round.role_text.as_str())
    );
    assert_eq!(cell(&member.data, "Contribution").as_deref(), Some("300"));

    let memberships = store
        .retrieve_memberships(&round.principal)
        .await
        .expect("the clean memberships read");
    assert_eq!(memberships.len(), 1);
    assert_eq!(memberships[0].group_id, round.group);

    let role = store
        .retrieve_role(round.group, round.role)
        .await
        .expect("the clean role reads")
        .expect("the clean role row is found");
    assert_eq!(role.role_id, round.role);
    assert_eq!(cell(&role.data, "Powers").as_deref(), Some("8"));

    let roles = store
        .retrieve_roles(round.group)
        .await
        .expect("the clean roles read");
    assert_eq!(roles.len(), 1);

    let batches = store
        .retrieve_groups_by_id(&[round.group, Uuid::nil()])
        .await
        .expect("the clean batch reads");
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].group_id, round.group);

    let principal = store
        .retrieve_principal(&round.principal)
        .await
        .expect("the clean principal reads")
        .expect("the clean principal row is found");
    assert_eq!(principal.active_group_id, round.group);

    let invitation = store
        .retrieve_invitation(round.invite)
        .await
        .expect("the clean invitation reads")
        .expect("the clean invitation row is found");
    assert_eq!(invitation.invite_id, round.invite);
    assert_eq!(invitation.group_id, round.group);

    let notice = store
        .retrieve_notice(round.notice)
        .await
        .expect("the clean notice reads")
        .expect("the clean notice row is found");
    assert_eq!(notice.notice_id, round.notice);
    assert!(cell(&notice.data, "Message").is_some());

    let bans = store
        .retrieve_bans(round.group)
        .await
        .expect("the clean bans read");
    assert_eq!(bans.len(), 1);
    assert_eq!(bans[0].principal_id, round.principal);

    let held = store
        .retrieve_principal_roles(&round.principal)
        .await
        .expect("the clean held roles read");
    assert_eq!(held.len(), 1);
    assert_eq!(held[0].role_id, round.role);

    let counts = (
        store.groups_count().await.expect("the clean groups count"),
        store
            .member_count(round.group)
            .await
            .expect("the clean member count"),
        store
            .role_count(round.group)
            .await
            .expect("the clean role count"),
    );
    assert_eq!(counts, (1, 1, 1));
}

// ------------------------------------------------------------ SQLite rounds

/// The fixture database copy every SQLite round seeds.
struct Fixture {
    // The guard: it outlives the pool and the store, which drop first, so the
    // folder goes only after the database handles are closed.
    _dir: ferroan_testkit::TempDir,
    path: PathBuf,
}

impl Fixture {
    fn new(tag: &str) -> Self {
        let dir = ferroan_testkit::TempDir::new(tag);
        let path = dir.path().join("os_groups_Store.db");
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/db/sqlite/os_groups_Store.db");
        std::fs::copy(&source, &path).expect("copy the fixture");
        Self { _dir: dir, path }
    }

    async fn raw(&self) -> sqlx::sqlite::SqlitePool {
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(&self.path)
            .busy_timeout(Duration::from_secs(15));
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("raw connect");
        // The seeding pool writes a disposable fixture copy on a host whose
        // fsync can cost 300 ms a commit (probed: 200 committed inserts took
        // 64 s at the default synchronous setting, 9 ms at OFF with the
        // journal in memory). The fuzz's budget is seconds, so the rounds do
        // not pay for durability the copy does not need. One connection, so
        // one pair of PRAGMAs covers every statement.
        sqlx::query("PRAGMA synchronous = OFF")
            .execute(&pool)
            .await
            .expect("synchronous pragma");
        sqlx::query("PRAGMA journal_mode = MEMORY")
            .execute(&pool)
            .await
            .expect("journal pragma");
        pool
    }

    async fn store(&self) -> GroupsStore {
        let pool = ferroan_db::open_sqlite_file(&self.path, &["os_groups_Store"])
            .await
            .expect("open the fixture");
        GroupsStore::open(pool).expect("the store")
    }
}

/// The seeded corpus fuzz: `ROUNDS` rounds over all eight tables and the whole
/// read matrix, deterministic from `SEED`.
#[tokio::test]
async fn the_seeded_rounds_never_panic_and_answer_structured() {
    let fixture = Fixture::new("ferroan-q577-fuzz");
    let raw = fixture.raw().await;
    let store = fixture.store().await;
    let mut rng = Rng(SEED);
    let mut seen = [0usize; 3];
    let mut ok_total = 0usize;
    for round in 0..ROUNDS {
        let seeded = seed_round(&raw, &mut rng, round).await;
        seen[match seeded.mode {
            Mode::Clean => 0,
            Mode::Junk => 1,
            Mode::Hostile => 2,
        }] += 1;
        let mut tally = Tally::new();
        read_matrix(&store, &seeded, &mut tally).await;
        ok_total += tally.ok;
        match seeded.mode {
            Mode::Clean => assert_clean(&store, &seeded).await,
            Mode::Junk => assert!(
                tally.refusals.is_empty(),
                "the junk round {round} refused a text cell: {:?}",
                tally.refusal_text()
            ),
            Mode::Hostile => {
                for refusal in &tally.refusals {
                    assert!(
                        matches!(refusal, StoreError::Row(_) | StoreError::Db(_)),
                        "the hostile round {round} answered an unexpected refusal: {refusal:?}"
                    );
                }
            }
        }
        unseed(&raw, &seeded).await;
    }
    // The corpus covers all three modes, and the reads answered far more than
    // nothing: the fuzz cannot pass on a store that refuses everything.
    assert!(seen.iter().all(|count| *count > 0));
    assert!(
        ok_total >= MIN_OK_READS,
        "the rounds answered only {ok_total} Ok reads"
    );
    ferroan_db::close_sqlx_pool(&raw).await;
    store.close().await;
}

/// A `NULL` in a cell: the fixture's `NOT NULL` constraints stop a plain
/// insert, so this round rebuilds one table the way the region's tests do and
/// seeds `NULL`s. The pin's reader renders a `DBNull` cell through the
/// column's declared type before `ToString()`
/// (`SQLiteGenericTableHandler.cs` 219), and the store records the empty text
/// for it; the read must answer a structured result either way.
#[tokio::test]
async fn null_cells_answer_structured() {
    let fixture = Fixture::new("ferroan-q577-nulls");
    let raw = fixture.raw().await;
    sqlx::query(
        "CREATE TABLE os_groups_roles_open AS SELECT * FROM os_groups_roles;
         DROP TABLE os_groups_roles;
         ALTER TABLE os_groups_roles_open RENAME TO os_groups_roles;",
    )
    .execute(&raw)
    .await
    .expect("rebuild the roles table");
    let store = fixture.store().await;
    let group = Uuid::from_u128(0x577_0001);
    let role = Uuid::from_u128(0x577_0002);
    sqlx::query(
        "INSERT INTO os_groups_roles (GroupID, RoleID, Name, Description, Title, Powers) \
         VALUES (?, ?, NULL, NULL, NULL, NULL)",
    )
    .bind(group.to_string())
    .bind(role.to_string())
    .execute(&raw)
    .await
    .expect("seed the NULL row");
    let found = store
        .retrieve_role(group, role)
        .await
        .expect("the NULL row reads structured")
        .expect("the NULL row is found");
    assert_eq!(found.role_id, role);
    let all = store
        .retrieve_roles(group)
        .await
        .expect("the NULL roles read structured");
    assert_eq!(all.len(), 1);
    ferroan_db::close_sqlx_pool(&raw).await;
    store.close().await;
}

/// One oversized cell, under every bound the stores carry: an 8 MiB `Charter`
/// must still read back byte-for-byte, so the corpus fuzz and the bound probes
/// meet in the middle.
#[tokio::test]
async fn a_fat_cell_reads_back() {
    let fixture = Fixture::new("ferroan-q577-fat");
    let raw = fixture.raw().await;
    let store = fixture.store().await;
    let group = Uuid::from_u128(0x577_0003);
    let fat = "x".repeat(FAT_CELLS);
    sqlx::query(
        "INSERT INTO os_groups_groups (GroupID, Name, Charter, ShowInList) VALUES (?, ?, ?, 1)",
    )
    .bind(group.to_string())
    .bind("q577-fat")
    .bind(fat.as_str())
    .execute(&raw)
    .await
    .expect("seed the fat group");
    let read = store
        .retrieve_group(group)
        .await
        .expect("the fat group reads structured")
        .expect("the fat group is found");
    assert_eq!(
        read.data.get("Charter").map(String::len),
        Some(FAT_CELLS),
        "the fat charter keeps its bytes"
    );
    ferroan_db::close_sqlx_pool(&raw).await;
    store.close().await;
}

// ------------------------------------------------------- pure-function fuzz

/// The exported pure functions the stores call on outside text: `omv_uuid`,
/// `escape_like` and `search_pattern`. None may panic. `omv_uuid` must answer
/// exactly the pin's `UUID.TryParse` rule the Q33a probes recorded — dashed or
/// compact hex of an accepted length after ASCII-space trimming, the nil id
/// otherwise — which this checks against the `uuid` crate and a hex filter
/// rather than against the function itself. `escape_like`
/// (`SQLiteGroupsData.cs` 215) doubles `\` and takes a backslash before `%`
/// and `_`, so its output is exactly one byte longer per special character;
/// `search_pattern` (81) wraps the escaped text in `%`.
#[test]
fn the_pure_functions_never_panic_on_seeded_text() {
    let mut rng = Rng(SEED ^ 0x9E37_79B9_7F4A_7C15);
    for _ in 0..PURE_ROUNDS {
        let text = junk_text(&mut rng);
        let id = omv_uuid(&text);
        let trimmed = text.trim_matches(' ');
        let hex_shape = (trimmed.len() == 32 || trimmed.len() == 36)
            && trimmed
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b'-');
        if hex_shape {
            if let Ok(parsed) = Uuid::parse_str(trimmed) {
                assert_eq!(id, parsed, "omv_uuid({text:?})");
            }
        } else {
            assert!(id.is_nil(), "omv_uuid({text:?}) answered {id}");
        }
        let escaped = escape_like(&text);
        let specials = text
            .chars()
            .filter(|ch| matches!(ch, '\\' | '%' | '_'))
            .count();
        assert_eq!(escaped.len(), text.len() + specials);
        let pattern = search_pattern(&text);
        assert_eq!(pattern.len(), escaped.len() + 2);
        assert!(pattern.starts_with('%') && pattern.ends_with('%'));
        // A parsed id renders as its own lowercase dashed text and re-parses.
        assert_eq!(omv_uuid(&id.to_string()), id);
    }
    // The corpus itself, spelled every way the pin's probes recorded.
    for entry in text_corpus() {
        let _ = omv_uuid(entry);
        let _ = escape_like(entry);
        let _ = search_pattern(entry);
    }
}

// ------------------------------------------------------------- PostgreSQL

/// The two PostgreSQL tests below share one database, and the bound probe leaves
/// rows past both bounds in it for the length of its body — a
/// `MAX_STORE_ROW_BYTES + 1` `Charter` and two at half the bound, all
/// `ShowInList = 1` — which the rounds test's unfiltered `retrieve_groups("")`
/// scan would then refuse with `StoreError::Limit`, and its `expect` on that
/// read would panic. libtest runs the two tests in parallel, so both hold this
/// mutex for their whole body, as the crate's own SQLite bound probes hold
/// `BOUNDS_SERIAL`. The counter deltas need no serialisation of their own: no
/// other test in this binary moves a `groups.store-` counter.
static PG_SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// The PostgreSQL rounds over the same corpus shape, when
/// `FERROAN_POSTGRES_URL` names a database carrying the version 6 schema. The
/// engine's own types bound the id and integer columns there — a `uuid` column
/// stores no junk text and an `integer` column no junk digits — so the fuzz
/// feeds the junk to the text columns the plugin reads as text, and asserts
/// every read answers `Ok` with the round's cells, except `groups_count`,
/// whose `"Location" = ""` statement PostgreSQL 16 refuses on both sides (the
/// recorded Q33c TB row). Seeded rows are deleted by their ids; the round
/// never wipes a table, so the database can be shared with the bound probe
/// below, which holds `PG_SERIAL` across the rows it leaves past a bound.
#[tokio::test]
async fn the_postgres_rounds_answer_structured() {
    let Ok(url) = std::env::var("FERROAN_POSTGRES_URL") else {
        eprintln!("FERROAN_POSTGRES_URL is unset; groups PostgreSQL fuzz was not run");
        return;
    };
    if url.is_empty() {
        eprintln!("FERROAN_POSTGRES_URL is empty; groups PostgreSQL fuzz was not run");
        return;
    }
    // Serialised against the sibling PostgreSQL test; see PG_SERIAL.
    let _pg = PG_SERIAL.lock().await;
    let pool = Pool::connect_sqlx_url(&url)
        .await
        .expect("connect the PostgreSQL database");
    pool.require_stores(&["os_groups_Store"])
        .await
        .expect("the os_groups_Store version");
    // Rows a run interrupted inside the bound probe left in the shared database
    // behind it: this test's unfiltered scan would refuse on them and so fail on
    // somebody else's leftovers. See `pg_clear_probe_leftovers`.
    pg_clear_probe_leftovers(&url).await;
    let store = PgGroupsStore::open(pool).expect("the PG store");
    let mut rng = Rng(SEED ^ 0x577);
    // One run-unique prefix, so a round's `Name` cannot collide with a row an
    // interrupted earlier run left behind.
    let run = rng.uuid().as_simple().to_string();
    for round in 0..PG_ROUNDS {
        let seeded = pg_seed_round(&url, &mut rng, &run, round).await;
        pg_read_matrix(&store, &seeded).await;
        pg_unseed(&url, &seeded).await;
    }
    store.close().await;
}

/// The ids and texts one PostgreSQL round seeds, for the reads and the
/// cleanup.
struct PgRound {
    group: Uuid,
    role: Uuid,
    notice: Uuid,
    invite: Uuid,
    principal: String,
    name: String,
    powers: String,
    charter: String,
    message: String,
    subject: String,
}

/// Seed one round through a dedicated connection. Every `uuid` and `integer`
/// column gets an engine-valid value; the text columns get the corpus junk,
/// cut to the column's declared length where the schema declares one.
async fn pg_seed_round(url: &str, rng: &mut Rng, run: &str, round: usize) -> PgRound {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .expect("connect for the seed");
    // The seed's commits need not put the WAL on disk: this host's fsync is
    // ~300 ms, and 24 rounds of eight inserts would otherwise spend the whole
    // test waiting on it (the SQLite seeding pool sets the same pragmas for
    // the same reason). The rows are deleted again by `pg_unseed`.
    sqlx::query("SET synchronous_commit = OFF")
        .execute(&pool)
        .await
        .expect("the seed's commits skip the WAL flush");
    let group = rng.uuid();
    let role = rng.uuid();
    let notice = rng.uuid();
    let invite = rng.uuid();
    // The prefix keeps this round's principal distinct from every other test's
    // in this binary. The rng seed is fixed, so the ids repeat on every run and
    // the prefix protects against nothing an earlier run left behind; the
    // statement below clears those ids before the inserts instead.
    let mut principal = format!("{}-q577-{run}", junk_text(rng));
    principal.retain(|ch| ch != '\0');
    let principal: String = principal.chars().take(200).collect();
    let name = format!("q577-pg-{run}-{round:04}");
    // Clear this round's ids first (Q577's self-review): a round an interrupted
    // earlier run seeded and never deleted would collide on the primary keys,
    // and a row it left past a bound would refuse this round's reads.
    pg_delete_round(&pool, group, &principal).await;
    let mut powers = junk_text(rng);
    powers.retain(|ch| ch != '\0');
    let powers: String = powers.chars().take(36).collect();
    let mut charter = junk_text(rng);
    charter.retain(|ch| ch != '\0');
    let mut message = junk_text(rng);
    message.retain(|ch| ch != '\0');
    let mut subject = junk_text(rng);
    subject.retain(|ch| ch != '\0');
    let subject: String = subject.chars().take(255).collect();

    sqlx::query(
        r#"INSERT INTO os_groups_groups ("GroupID", "Location", "Name", "Charter", "InsigniaID", "FounderID", "MembershipFee", "OpenEnrollment", "ShowInList", "AllowPublish", "MaturePublish", "OwnerRoleID") VALUES ($1, '', $2, $3, $4, $4, 300, '', 1, 0, 0, $4)"#,
    )
    .bind(group)
    .bind(&name)
    .bind(&charter)
    .bind(Uuid::nil())
    .execute(&pool)
    .await
    .expect("seed the PG group");
    sqlx::query(
        r#"INSERT INTO os_groups_membership ("GroupID", "PrincipalID", "SelectedRoleID", "Contribution", "ListInProfile", "AcceptNotices", "AccessToken") VALUES ($1, $2, $3, 7, 1, 1, $4)"#,
    )
    .bind(group)
    .bind(&principal)
    .bind(role)
    .bind(Uuid::nil())
    .execute(&pool)
    .await
    .expect("seed the PG member");
    sqlx::query(
        r#"INSERT INTO os_groups_roles ("GroupID", "RoleID", "Name", "Description", "Title", "Powers") VALUES ($1, $2, $3, '', '', $4)"#,
    )
    .bind(group)
    .bind(role)
    .bind(&name)
    .bind(&powers)
    .execute(&pool)
    .await
    .expect("seed the PG role");
    sqlx::query(
        r#"INSERT INTO os_groups_rolemembership ("GroupID", "RoleID", "PrincipalID") VALUES ($1, $2, $3)"#,
    )
    .bind(group)
    .bind(role)
    .bind(&principal)
    .execute(&pool)
    .await
    .expect("seed the PG role membership");
    sqlx::query(
        r#"INSERT INTO os_groups_invites ("InviteID", "GroupID", "RoleID", "PrincipalID") VALUES ($1, $2, $3, $4)"#,
    )
    .bind(invite)
    .bind(group)
    .bind(role)
    .bind(&principal)
    .execute(&pool)
    .await
    .expect("seed the PG invite");
    sqlx::query(
        r#"INSERT INTO os_groups_notices ("GroupID", "NoticeID", "TMStamp", "FromName", "Subject", "Message", "HasAttachment", "AttachmentType", "AttachmentName", "AttachmentItemID", "AttachmentOwnerID") VALUES ($1, $2, 1700000000, '', $3, $4, 0, 0, '', $5, '')"#,
    )
    .bind(group)
    .bind(notice)
    .bind(&subject)
    .bind(&message)
    .bind(Uuid::nil())
    .execute(&pool)
    .await
    .expect("seed the PG notice");
    sqlx::query(
        r#"INSERT INTO os_groups_principals ("PrincipalID", "ActiveGroupID") VALUES ($1, $2)"#,
    )
    .bind(&principal)
    .bind(group)
    .execute(&pool)
    .await
    .expect("seed the PG principal");
    sqlx::query(
        r#"INSERT INTO os_groups_bans ("GroupID", "PrincipalID", "BanTime") VALUES ($1, $2, 0)"#,
    )
    .bind(group)
    .bind(&principal)
    .execute(&pool)
    .await
    .expect("seed the PG ban");
    ferroan_db::close_sqlx_pool(&pool).await;
    PgRound {
        group,
        role,
        notice,
        invite,
        principal,
        name,
        powers,
        charter,
        message,
        subject,
    }
}

/// Run the read matrix on the PostgreSQL store and assert the answers: every
/// read `Ok` with the round's own cells, and `groups_count` answering exactly
/// the engine's refusal of the pin's `"Location" = ""` statement, which every
/// PostgreSQL rejects (the TB row in `docs/TRANQUILLITY_BUGS.md`).
async fn pg_read_matrix(store: &PgGroupsStore, round: &PgRound) {
    let group = store
        .retrieve_group(round.group)
        .await
        .expect("the PG group reads")
        .expect("the PG group is found");
    assert_eq!(group.group_id, round.group);
    assert_eq!(
        group.data.get("Charter").map(String::as_str),
        Some(round.charter.as_str())
    );
    assert_eq!(
        group.data.get("Name").map(String::as_str),
        Some(round.name.as_str())
    );

    let by_name = store
        .retrieve_group_by_name(&round.name)
        .await
        .expect("the PG name lookup reads")
        .expect("the PG name lookup finds the row");
    assert_eq!(by_name.group_id, round.group);

    let scanned = store.retrieve_groups("").await.expect("the PG scan reads");
    assert!(
        scanned.iter().any(|found| found.group_id == round.group),
        "the PG scan finds the round's group"
    );

    let batches = store
        .retrieve_groups_by_id(&[round.group, Uuid::nil()])
        .await
        .expect("the PG batch reads");
    assert_eq!(batches.len(), 1);

    // The engine's own refusal is the pinned answer, asserted exactly: the
    // pin's statement carries a zero-length delimited identifier that
    // PostgreSQL rejects wherever it runs (the TB row in
    // `docs/TRANQUILLITY_BUGS.md`), the driver renders it as
    // `StoreError::Db`, and the cross-read compares that both sides refuse
    // with the same message. `Ok` would mean the statement stopped failing —
    // the question the TB row leaves open — and must redden here first.
    match store.groups_count().await {
        Err(StoreError::Db(_)) => {}
        other => panic!("the PG groups count answered {other:?}"),
    }

    let member = store
        .retrieve_member(round.group, &round.principal)
        .await
        .expect("the PG member reads")
        .expect("the PG member row is found");
    assert_eq!(member.principal_id, round.principal);
    assert_eq!(
        member.data.get("Contribution").map(String::as_str),
        Some("7")
    );

    let memberships = store
        .retrieve_memberships(&round.principal)
        .await
        .expect("the PG memberships read");
    assert_eq!(memberships.len(), 1);

    let role = store
        .retrieve_role(round.group, round.role)
        .await
        .expect("the PG role reads")
        .expect("the PG role row is found");
    assert_eq!(
        role.data.get("Powers").map(String::as_str),
        Some(round.powers.as_str())
    );

    assert_eq!(
        store
            .retrieve_roles(round.group)
            .await
            .expect("the PG roles read")
            .len(),
        1
    );
    assert_eq!(
        store
            .retrieve_roles_members(round.group)
            .await
            .expect("the PG role members read")
            .len(),
        1
    );
    assert_eq!(
        store
            .retrieve_role_members(round.group, round.role)
            .await
            .expect("the PG role member rows read")
            .len(),
        1
    );
    assert_eq!(
        store
            .retrieve_member_roles(round.group, &round.principal)
            .await
            .expect("the PG member roles read")
            .len(),
        1
    );
    assert!(
        store
            .retrieve_role_member(round.group, round.role, &round.principal)
            .await
            .expect("the PG role member reads")
            .is_some()
    );
    assert_eq!(
        store
            .member_count(round.group)
            .await
            .expect("the PG member count"),
        1
    );
    assert_eq!(
        store
            .role_count(round.group)
            .await
            .expect("the PG role count"),
        1
    );
    assert_eq!(
        store
            .role_member_count(round.group, round.role)
            .await
            .expect("the PG role member count"),
        1
    );

    let principal = store
        .retrieve_principal(&round.principal)
        .await
        .expect("the PG principal reads")
        .expect("the PG principal row is found");
    assert_eq!(principal.active_group_id, round.group);

    let invitation = store
        .retrieve_invitation(round.invite)
        .await
        .expect("the PG invitation reads")
        .expect("the PG invitation row is found");
    assert_eq!(invitation.invite_id, round.invite);
    assert!(
        store
            .retrieve_invitation_of(round.group, &round.principal)
            .await
            .expect("the PG invitation lookup reads")
            .is_some()
    );

    let notice = store
        .retrieve_notice(round.notice)
        .await
        .expect("the PG notice reads")
        .expect("the PG notice row is found");
    assert_eq!(notice.notice_id, round.notice);
    assert_eq!(
        notice.data.get("Message").map(String::as_str),
        Some(round.message.as_str())
    );
    assert_eq!(
        notice.data.get("Subject").map(String::as_str),
        Some(round.subject.as_str())
    );
    assert_eq!(
        store
            .retrieve_notices(round.group)
            .await
            .expect("the PG notices read")
            .len(),
        1
    );

    let bans = store
        .retrieve_bans(round.group)
        .await
        .expect("the PG bans read");
    assert_eq!(bans.len(), 1);
    assert!(
        store
            .retrieve_ban(round.group, &round.principal)
            .await
            .expect("the PG ban reads")
            .is_some()
    );

    assert_eq!(
        store
            .retrieve_principal_roles(&round.principal)
            .await
            .expect("the PG held roles read")
            .len(),
        1
    );
    assert_eq!(
        store
            .retrieve_members(round.group)
            .await
            .expect("the PG members read")
            .len(),
        1
    );
}

/// Delete one round's rows by its ids: the seven tables keyed on the group, and
/// the principals table, which is keyed on the principal alone. Both the seed
/// and the cleanup call it, because the ids come from a fixed seed and so
/// repeat on every run: a round an earlier run seeded and never deleted — a
/// crash, a timeout, an assertion that failed before the cleanup — would
/// otherwise collide with the next run's primary keys, and a row left past a
/// bound would refuse the next run's reads (Q577's self-review). Deleting an id
/// that has no rows is a no-op.
async fn pg_delete_round(pool: &sqlx::postgres::PgPool, group: Uuid, principal: &str) {
    for table in [
        "os_groups_groups",
        "os_groups_membership",
        "os_groups_roles",
        "os_groups_rolemembership",
        "os_groups_invites",
        "os_groups_notices",
        "os_groups_bans",
    ] {
        sqlx::query(&format!("DELETE FROM {table} WHERE \"GroupID\" = $1"))
            .bind(group)
            .execute(pool)
            .await
            .expect("delete the PG round's rows");
    }
    sqlx::query("DELETE FROM os_groups_principals WHERE \"PrincipalID\" = $1")
        .bind(principal)
        .execute(pool)
        .await
        .expect("delete the PG round's principal");
}

/// Delete one PG round's rows by its ids.
async fn pg_unseed(url: &str, round: &PgRound) {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .expect("connect for the cleanup");
    // As in the seed: the deletes need not flush the WAL (Q577).
    sqlx::query("SET synchronous_commit = OFF")
        .execute(&pool)
        .await
        .expect("the cleanup's commits skip the WAL flush");
    pg_delete_round(&pool, round.group, &round.principal).await;
    ferroan_db::close_sqlx_pool(&pool).await;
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

/// The bound probes' ids: the `a577` family the SQLite probes use, as `Uuid`s
/// the seed statement and the queried list agree on. The family is disjoint
/// from every id the schema's own rows and the other tests use, so a probe may
/// clear it by range before it seeds and delete it again after.
fn bound_id(n: u32) -> Uuid {
    Uuid::from_u128(0x0000_0000_0000_4000_8000_a577_0000_0000 | u128::from(n))
}

/// Delete one id's membership and group rows. The bound probes call it before
/// they seed and again after they assert, because their ids come from a fixed
/// seed and are therefore the same on every run: an interrupted run's rows
/// would collide with the next one's on the primary key, and a leftover row
/// past a bound — a hundred thousand members, a 64 MiB `Charter` — would refuse
/// the next run's reads, its own and a sibling test's. Deleting an id that has
/// no rows is a no-op, so both ends use the one statement.
async fn pg_clear_bound_ids(seed: &sqlx::postgres::PgPool, group: Uuid) {
    sqlx::query(r#"DELETE FROM os_groups_membership WHERE "GroupID" = $1"#)
        .bind(group)
        .execute(seed)
        .await
        .expect("clear the membership rows of a bound probe id");
    sqlx::query(r#"DELETE FROM os_groups_groups WHERE "GroupID" = $1"#)
        .bind(group)
        .execute(seed)
        .await
        .expect("clear the group row of a bound probe id");
}

/// The five name prefixes the bound probes give their group rows. None of them
/// can be a round's own name. A round's is `q577-pg-{run}-{round:04}` with `run`
/// exactly thirty-two hexadecimal characters, so its ninth to its fortieth
/// character are all hexadecimal and its forty-first is `-`. Each prefix puts a
/// non-hexadecimal character inside that window: `h` at the ninth in `huge` and in
/// `half`, `x` at the ninth in `xchunk` and in `xrow`, and `t` at the eleventh in
/// `batch`, whose `b` and `a` are hexadecimal and would not separate the two on
/// their own.
const PROBE_NAME_PREFIXES: [&str; 5] = [
    "q577-pg-huge-",
    "q577-pg-half-",
    "q577-pg-batch-",
    "q577-pg-xchunk-",
    "q577-pg-xrow-",
];

/// Delete the group rows the bound probes leave in the shared database when a
/// run fails an assertion or is killed inside one. `PG_SERIAL` serialises the
/// two PostgreSQL tests against each other but does not order them, and each
/// probe case clears its own ids after it asserts, so a run that stops between
/// the seed and that clear leaves a row past the byte bound — a 64 MiB
/// `Charter`, or two at half of it — behind. The rounds test's unfiltered scan
/// would then keep one and refuse on a row it never seeded, and fail on someone
/// else's leftovers.
///
/// Only `os_groups_groups` is cleaned. The one family that seeds membership
/// rows, the row bomb, seeds no group row and so carries no name to match, and
/// the scan reads no membership table; the probe clears those ids itself before
/// it seeds them again.
async fn pg_clear_probe_leftovers(url: &str) {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .expect("connect to clear the bound probes' leftovers");
    sqlx::query("SET synchronous_commit = OFF")
        .execute(&pool)
        .await
        .expect("the cleanup skips the WAL flush");
    let predicate = PROBE_NAME_PREFIXES
        .iter()
        .map(|prefix| format!(r#""Name" LIKE '{prefix}%'"#))
        .collect::<Vec<_>>()
        .join(" OR ");
    sqlx::query(&format!("DELETE FROM os_groups_groups WHERE {predicate}"))
        .execute(&pool)
        .await
        .expect("clear the bound probes' leftover group rows");
    // Every helper in this file that owns a pool closes it, `pg_unseed` and the
    // bound probe's own seeding pool among them. This one is called before the
    // rounds test's first assertion, so an unclosed pool would outlive the call
    // and, on a failure inside the test, the test.
    ferroan_db::close_sqlx_pool(&pool).await;
}

/// The PostgreSQL bound probes, when `FERROAN_POSTGRES_URL` names a database
/// carrying the version 6 schema: one read past the row count, a batch read
/// past it, one cell past the byte bound, a read whose rows are each under the
/// byte bound but whose running total is past it, a batch read whose
/// carried text total across its chunks is past it, and a batch read whose
/// crossing chunk is refused on the row bound before that chunk's oversized
/// cell is measured. The pin's `Get` keeps
/// every row a `select` matches and decodes every cell
/// (`PGSQLGenericTableHandler.cs` 227-258, whose `DoQuery` 260-327 keeps
/// them), so each of
/// these is a Ferroan-side refusal listed in `docs/LIMITS.md`. The seeds run on
/// their own connection with the commits skipping the WAL flush, as in
/// `pg_seed_round`, and every row is deleted again by its own id. The rows this
/// probe leaves in the database while it runs — a cell past the byte bound and
/// two at half of it, all `ShowInList = 1` — would refuse a sibling's
/// unfiltered scan, so both PostgreSQL tests hold `PG_SERIAL` for their whole
/// body; the counter deltas need no serialisation of their own, because no
/// other test in this binary moves a `groups.store-` counter.
#[tokio::test]
async fn the_postgres_reads_refuse_past_the_bounds() {
    let Ok(url) = std::env::var("FERROAN_POSTGRES_URL") else {
        eprintln!("FERROAN_POSTGRES_URL is unset; groups PostgreSQL bound probes were not run");
        return;
    };
    if url.is_empty() {
        eprintln!("FERROAN_POSTGRES_URL is empty; groups PostgreSQL bound probes were not run");
        return;
    }
    // Serialised against the sibling PostgreSQL test; see PG_SERIAL.
    let _pg = PG_SERIAL.lock().await;
    let pool = Pool::connect_sqlx_url(&url)
        .await
        .expect("connect the PostgreSQL database");
    pool.require_stores(&["os_groups_Store"])
        .await
        .expect("the os_groups_Store version");
    let store = PgGroupsStore::open(pool).expect("the PG store");
    let seed = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect(&url)
        .await
        .expect("connect for the bound seeds");
    sqlx::query("SET synchronous_commit = OFF")
        .execute(&seed)
        .await
        .expect("the bound seeds skip the WAL flush");
    let mut rng = Rng(SEED ^ 0x8000_0000_0000_0577);
    // One prefix for this probe's names, distinct from every other test's in
    // this binary. The ids are drawn from the same fixed seed and so repeat on
    // every run, which is why each case clears its own ids before it seeds.
    let run = rng.uuid().as_simple().to_string();

    // The row bound on one read: a hundred thousand member rows under one
    // group, seeded engine-side so the seeder allocates nothing.
    let group = rng.uuid();
    pg_clear_bound_ids(&seed, group).await;
    sqlx::query(
        r#"INSERT INTO os_groups_membership ("GroupID", "PrincipalID", "SelectedRoleID", "Contribution", "ListInProfile", "AcceptNotices", "AccessToken")
           SELECT $1, 'q577-pg-bound-' || n, '00000000-0000-0000-0000-000000000000', 7, 1, 1,
                  '00000000-0000-0000-0000-000000000000'
           FROM generate_series(1, $2) n"#,
    )
    .bind(group)
    .bind((MAX_STORE_ROWS + 1) as i32)
    .execute(&seed)
    .await
    .expect("seed the row bomb");
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    assert!(matches!(
        store.retrieve_members(group).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS) > before,
        "the row bound reports through groups.store-rows"
    );
    pg_clear_bound_ids(&seed, group).await;

    // One cell past the byte bound: the row refuses on its own. The projection
    // has already answered NULL for its cells, so the oversized text reaches
    // neither the driver nor a Rust `String`.
    let group = rng.uuid();
    pg_clear_bound_ids(&seed, group).await;
    sqlx::query(
        r#"INSERT INTO os_groups_groups ("GroupID", "Location", "Name", "Charter", "InsigniaID", "FounderID", "ShowInList", "OwnerRoleID")
           VALUES ($1, '', $2, repeat('x', $3), '00000000-0000-0000-0000-000000000000',
                   '00000000-0000-0000-0000-000000000000', 1,
                   '00000000-0000-0000-0000-000000000000')"#,
    )
    .bind(group)
    .bind(format!("q577-pg-huge-{run}"))
    .bind((MAX_STORE_ROW_BYTES + 1) as i32)
    .execute(&seed)
    .await
    .expect("seed the cell bomb");
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(matches!(
        store.retrieve_group(group).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "one cell past the bound reports through groups.store-row-bytes"
    );
    pg_clear_bound_ids(&seed, group).await;

    // Two rows each under the byte bound: every row reads on its own, and the
    // read that keeps both refuses on the running total. Both ids are drawn
    // before either is seeded, so a run interrupted between the two clears
    // them too.
    let half_a = rng.uuid();
    let half_b = rng.uuid();
    pg_clear_bound_ids(&seed, half_a).await;
    pg_clear_bound_ids(&seed, half_b).await;
    let mut halves = Vec::new();
    for (group, suffix) in [(half_a, "a"), (half_b, "b")] {
        sqlx::query(
            r#"INSERT INTO os_groups_groups ("GroupID", "Location", "Name", "Charter", "InsigniaID", "FounderID", "ShowInList", "OwnerRoleID")
               VALUES ($1, '', $2, repeat('x', $3), '00000000-0000-0000-0000-000000000000',
                       '00000000-0000-0000-0000-000000000000', 1,
                       '00000000-0000-0000-0000-000000000000')"#,
        )
        .bind(group)
        .bind(format!("q577-pg-half-{run}-{suffix}"))
        .bind((MAX_STORE_ROW_BYTES / 2 + 1) as i32)
        .execute(&seed)
        .await
        .expect("seed the half-wide group");
        let row = store
            .retrieve_group(group)
            .await
            .expect("a row under the bound reads")
            .expect("the row is found");
        assert_eq!(
            row.data.get("Charter").map(String::len),
            Some(MAX_STORE_ROW_BYTES / 2 + 1),
            "the row under the bound keeps its own cell"
        );
        // The bound's measured-bytes column never reaches a decoded row's
        // `Data`: the map carries the table's own columns and no other, so a
        // read-modify-write of it is not refused with `StoreError::Column`.
        let want: BTreeSet<&str> = TABLES
            .iter()
            .find(|table| table.suffix == "_groups")
            .expect("the groups table")
            .data_columns
            .iter()
            .copied()
            .collect();
        let got: BTreeSet<&str> = row.data.keys().map(String::as_str).collect();
        assert_eq!(got, want, "the decoded row carries the table's columns");
        halves.push(group);
    }
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(matches!(
        store.retrieve_groups(&format!("q577-pg-half-{run}")).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "the running total reports through groups.store-row-bytes"
    );
    for group in halves {
        pg_clear_bound_ids(&seed, group).await;
    }

    // The row bound across a batch read: `RetrieveGroupsByID` chunks the ids at
    // `BATCH_SIZE` keys per statement, so one logical read keeps more rows than
    // any single statement answers. The family is cleared first: an
    // interrupted run would otherwise collide on the primary key.
    let seeded = MAX_STORE_ROWS + 1;
    let first = bound_id(0);
    let last = bound_id(seeded as u32);
    sqlx::query(r#"DELETE FROM os_groups_groups WHERE "GroupID" BETWEEN $1 AND $2"#)
        .bind(first)
        .bind(last)
        .execute(&seed)
        .await
        .expect("clear the batch family");
    sqlx::query(
        r#"INSERT INTO os_groups_groups ("GroupID", "Location", "Name", "Charter", "InsigniaID", "FounderID", "ShowInList", "OwnerRoleID")
           SELECT ('00000000-0000-4000-8000-a577' || lpad(to_hex(n), 8, '0'))::uuid, '',
                  'q577-pg-batch-' || n, '', '00000000-0000-0000-0000-000000000000',
                  '00000000-0000-0000-0000-000000000000', 0,
                  '00000000-0000-0000-0000-000000000000'
           FROM generate_series(1, $1) n"#,
    )
    .bind(seeded as i32)
    .execute(&seed)
    .await
    .expect("seed the batch groups");
    let ids: Vec<Uuid> = (1..=seeded).map(|n| bound_id(n as u32)).collect();
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    assert!(matches!(
        store.retrieve_groups_by_id(&ids).await,
        Err(StoreError::Limit)
    ));
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROWS) > before,
        "the batch's kept rows report through groups.store-rows"
    );
    sqlx::query(r#"DELETE FROM os_groups_groups WHERE "GroupID" BETWEEN $1 AND $2"#)
        .bind(first)
        .bind(last)
        .execute(&seed)
        .await
        .expect("unseed the batch family");

    // The byte bound across a batch read's *chunks*: the ids are cut at
    // `BATCH_SIZE` keys per statement, so one logical read keeps several
    // chunks' rows, and the bound covers the read's total and not one
    // statement's. The first `BATCH_SIZE` rows each carry a 130,000-byte
    // `Charter`, so the chunk keeps 65,000,000 bytes of them plus each row's
    // empty `Location` and thirteen-to-fifteen-character `Name` — the `uuid`
    // and `integer` cells are not measured at all, PostgreSQL bounding them by
    // their type — which sits about 2 MiB under the 67,108,864 bound and the
    // read below proves by answering it, while the row past the boundary adds
    // 5,000,000 to push the carried total over. Before the total was carried
    // from one chunk to the next every chunk started at zero, this read would
    // have answered 501 rows and no bound would have refused it.
    let chunk_first = bound_id(200_000);
    let chunk_last = bound_id(200_000 + BATCH_SIZE as u32);
    sqlx::query(r#"DELETE FROM os_groups_groups WHERE "GroupID" BETWEEN $1 AND $2"#)
        .bind(chunk_first)
        .bind(chunk_last)
        .execute(&seed)
        .await
        .expect("clear the cross-chunk family");
    let chunk_rows = (BATCH_SIZE + 1) as i32;
    sqlx::query(
        r#"INSERT INTO os_groups_groups ("GroupID", "Location", "Name", "Charter", "InsigniaID", "FounderID", "ShowInList", "OwnerRoleID")
           SELECT ('00000000-0000-4000-8000-a577' || lpad(to_hex(n + $2), 8, '0'))::uuid, '',
                  'q577-pg-xchunk-' || n,
                  CASE WHEN n < $3 THEN repeat('x', $4) ELSE repeat('x', $5) END,
                  '00000000-0000-0000-0000-000000000000',
                  '00000000-0000-0000-0000-000000000000', 0,
                  '00000000-0000-0000-0000-000000000000'
           FROM generate_series(0, $1 - 1) n"#,
    )
    .bind(chunk_rows)
    .bind(200_000i32)
    .bind(BATCH_SIZE as i32)
    .bind(130_000i32)
    .bind(5_000_000i32)
    .execute(&seed)
    .await
    .expect("seed the cross-chunk groups");
    let chunk_ids: Vec<Uuid> = (200_000..200_000 + chunk_rows as u32)
        .map(bound_id)
        .collect();
    // The admitted half first: one whole chunk is under the bound, so the read
    // answers and reports nothing. Without it the refusal below could come from
    // inside the first chunk and prove nothing about the carried total.
    let before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    let admitted = store
        .retrieve_groups_by_id(&chunk_ids[..BATCH_SIZE])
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
            store.retrieve_groups_by_id(&chunk_ids).await,
            Err(StoreError::Limit)
        ),
        "the batch's carried text total refuses past the byte bound"
    );
    assert!(
        limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES) > before,
        "the carried total reports through groups.store-row-bytes"
    );
    sqlx::query(r#"DELETE FROM os_groups_groups WHERE "GroupID" BETWEEN $1 AND $2"#)
        .bind(chunk_first)
        .bind(chunk_last)
        .execute(&seed)
        .await
        .expect("unseed the cross-chunk family");

    // The row bound across a batch read's *chunks*, in the order
    // `docs/LIMITS.md`'s `groups.store-rows` documents: the chunk reads carry
    // the count the batch has kept, so the crossing chunk's first row is
    // refused on the row bound — before that row's oversized cell is measured
    // — and the readout's value is one more than the cap. `RetrieveGroupsByID`
    // keeps at most one row per id, so the crossing takes `MAX_STORE_ROWS + 1`
    // ids: 200 whole chunks keep the cap's worth of small groups, and the
    // 201st chunk's single group carries a `Charter` a byte past the byte
    // bound. Without the carry into the chunk reads, that chunk counts only
    // its own rows, reaches the oversized cell and reports
    // `groups.store-row-bytes`; the sibling's row-bomb case above answers the
    // same `StoreError::Limit` either way, and only this case tells the two
    // ids apart.
    let xrow_first = bound_id(300_000);
    let xrow_last = bound_id(300_000 + (MAX_STORE_ROWS + 1) as u32);
    sqlx::query(r#"DELETE FROM os_groups_groups WHERE "GroupID" BETWEEN $1 AND $2"#)
        .bind(xrow_first)
        .bind(xrow_last)
        .execute(&seed)
        .await
        .expect("clear the cross-row family");
    let xrow_count = (MAX_STORE_ROWS + 1) as i32;
    sqlx::query(
        r#"INSERT INTO os_groups_groups ("GroupID", "Location", "Name", "Charter", "InsigniaID", "FounderID", "ShowInList", "OwnerRoleID")
           SELECT ('00000000-0000-4000-8000-a577' || lpad(to_hex(n + $2), 8, '0'))::uuid, '',
                  'q577-pg-xrow-' || n,
                  CASE WHEN n < $1 THEN '' ELSE repeat('x', $3) END,
                  '00000000-0000-0000-0000-000000000000',
                  '00000000-0000-0000-0000-000000000000', 0,
                  '00000000-0000-0000-0000-000000000000'
           FROM generate_series(1, $1) n"#,
    )
    .bind(xrow_count)
    .bind(300_000i32)
    .bind((MAX_STORE_ROW_BYTES + 1) as i32)
    .execute(&seed)
    .await
    .expect("seed the cross-row groups");
    let xrow_ids: Vec<Uuid> = (1..=xrow_count)
        .map(|n| bound_id(300_000 + n as u32))
        .collect();
    let rows_before = limit_hits(ferroan_diag::GROUPS_STORE_ROWS);
    let bytes_before = limit_hits(ferroan_diag::GROUPS_STORE_ROW_BYTES);
    assert!(
        matches!(
            store.retrieve_groups_by_id(&xrow_ids).await,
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
    sqlx::query(r#"DELETE FROM os_groups_groups WHERE "GroupID" BETWEEN $1 AND $2"#)
        .bind(xrow_first)
        .bind(xrow_last)
        .execute(&seed)
        .await
        .expect("unseed the cross-row family");
    ferroan_db::close_sqlx_pool(&seed).await;
    store.close().await;
}

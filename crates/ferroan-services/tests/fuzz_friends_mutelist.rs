// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Deterministic, bounded fuzz of the friends and mute-list HTTP paths (Q579).
//!
//! The two routes take a form body from any client that can reach Robust, and
//! the databases behind them are rows no Rust code wrote. This file drives both
//! handlers in process — `tower::ServiceExt::oneshot` over the real router, a
//! SQLite store copied from the committed fixture — with a seeded generator's
//! bodies and a seeded corpus of database rows: random text, .NET parse edge
//! cases, percent-encoding torture, repeated keys, list keys, field counts and
//! byte counts past every bound, oversized cells, and the one byte over the
//! body limit. Fixed iteration counts, no network, no threads started per call;
//! the whole file runs in seconds under `cargo test`.
//!
//! The assertion on every request is the contract the handlers promise: a
//! structured answer (the Failure, Success or `friend<i>`/`result` document,
//! never a panic, never a hang, never an unbounded reply) and, past the body
//! limit, a 413. Expected reply documents are the ones the pin's handlers
//! answer, recorded by `tools/friends-oracle` and replayed by
//! `friends_service.rs`; this file adds no expectation of its own about what a
//! body means, only that the answer is one of the documents and stays inside
//! the reply bound. The one exception, and it is a refusal rather than a
//! meaning: the two oversized-cell corpus bodies carry a pinned Failure
//! document each (`FRIENDS_REFUSALS`, `MUTELIST_REFUSALS`), because the
//! generic invariants cannot tell a refusal from a served list and a Success
//! document of the 1.5 MB cell stays under the reply ceiling — without the
//! pins, dropping the row-byte bound would keep this file green.
//!
//! Findings this file was written for are recorded in
//! [docs/found/Q579.md](../../../docs/found/Q579.md).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use ferroan_config::Config;
use ferroan_db::{Backend, Pool};
use ferroan_services::account::Clock;
use ferroan_services::{FriendsHttp, MuteListHttp};
use tower::ServiceExt;
use uuid::Uuid;

/// Fixed iteration counts: the generator is deterministic, so the run is the
/// same every time and a finding names its iteration.
const FRIENDS_ITERATIONS: usize = 600;
const MUTELIST_ITERATIONS: usize = 600;

/// A reply past this size is a finding even though every read bound is under
/// it: 1 MiB of row text, base64 at four thirds, XML escaping at worst
/// 6×, plus the document. Nothing in the paths answers more.
const REPLY_CEILING: usize = 16 * 1024 * 1024;

/// The pinned end-to-end refusals: the exact corpus body that reads an
/// oversized seeded cell, and the fragment of the handler's Failure document
/// that read must answer — friends' `Result` spelling
/// (`crates/ferroan-services/src/friends/http.rs` 62–64) and mutelist's
/// lowercase `result` spelling (`crates/ferroan-services/src/griduser/wire.rs`
/// 50–51). The bound's mechanism — firing on the SQL-measured total before
/// any cell copies — is asserted at the store level in `friends_service.rs`
/// and `mutelist_service.rs` and observed by the `fuzz_store_cells.rs` probe
/// through `VmHWM`; these pins are what the route itself must answer.
const FRIENDS_REFUSALS: &[(&[u8], &str)] = &[(
    b"METHOD=getfriends&PRINCIPALID=77777777-7777-4777-8777-777777777777",
    "<Result>Failure</Result>",
)];

const MUTELIST_REFUSALS: &[(&[u8], &str)] = &[(
    b"METHOD=get&agentid=cccccccc-cccc-4ccc-8ccc-cccccccccccc&mutecrc=0",
    "<result>Failure</result>",
)];

/// One request may not take longer than this. A fuzzed body that hangs the
/// handler is a finding, and this turns the hang into a located failure
/// instead of a stalled suite.
const REQUEST_BUDGET: Duration = Duration::from_secs(30);

/// The whole file's budget, a loose watchdog for the suite on a loaded host.
const FILE_BUDGET: Duration = Duration::from_secs(300);

/// splitmix64: the same generator the protocol fuzz rounds use, seeded once
/// per test so every run replays the same bodies.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    /// Random text from a pool of the characters the two handlers' parsers
    /// disagree about: structure, percent, NUL, invalid UTF-8 lead bytes,
    /// overlong and surrogate encodings, and ordinary letters.
    fn text(&mut self, max: usize) -> String {
        let len = self.below(max + 1);
        let mut bytes = Vec::with_capacity(len);
        for _ in 0..len {
            bytes.push(match self.below(10) {
                0 => b'%',
                1 => b'u',
                2 => b'+',
                3 => b'=',
                4 => b'&',
                5 => self.next() as u8,
                6 => *self.pick(b"0123456789abcdefABCDEF "),
                7 => *self.pick(b"0123456789abcdefABCDEF-{}:.;/\\|@#~*$!_"),
                8 => *self.pick(&[0xc3u8, 0xa9, 0xe4, 0xb8, 0xad, 0xf0, 0x9f, 0xa6, 0x8a]),
                _ => self.next() as u8,
            });
        }
        String::from_utf8_lossy(&bytes).into_owned()
    }

    /// A UUID spelling: canonical, compact, braced, spaced or junk.
    fn uuid_text(&mut self) -> String {
        let id = Uuid::from_u128(u128::from(self.next()));
        match self.below(6) {
            0 => id.to_string(),
            1 => id.simple().to_string(),
            2 => format!("{{{id}}}"),
            3 => format!("  {id}  "),
            4 => self.text(40),
            _ => "00000000-0000-0000-0000-000000000000".to_string(),
        }
    }

    /// An integer spelling .NET's parsers reach: in range, at the edges,
    /// overflowing, signed, or junk.
    fn int_text(&mut self) -> String {
        match self.below(8) {
            0 => "0".to_string(),
            1 => "1".to_string(),
            2 => "-1".to_string(),
            3 => "2147483647".to_string(),
            4 => "2147483648".to_string(),
            5 => "-2147483648".to_string(),
            6 => "4294967296".to_string(),
            _ => self.text(12),
        }
    }
}

/// The characters and shapes the fixed edge corpus is made of.
fn edge_corpus() -> Vec<Vec<u8>> {
    let mut out: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"=".to_vec(),
        b"&".to_vec(),
        b"&&&".to_vec(),
        b"METHOD".to_vec(),
        b"METHOD=".to_vec(),
        b"%".to_vec(),
        b"%u".to_vec(),
        b"%zz".to_vec(),
        b"%25".to_vec(),
        b"\x00".to_vec(),
        b"\xff\xfe".to_vec(),
        b"\xc3".to_vec(),
        b"\xed\xa0\x80".to_vec(),
        b"METHOD=getfriends".to_vec(),
        b"METHOD=getfriends&".to_vec(),
        b"METHOD=getfriends&PRINCIPALID=".to_vec(),
        b"METHOD=getfriends&PRINCIPALID=%2000000000-0000-0000-0000-000000000000%20".to_vec(),
        b"METHOD=getfriends&PRINCIPALID=%7b00000000-0000-0000-0000-000000000000%7d".to_vec(),
        b"METHOD=getfriends&PRINCIPALID=00000000000000000000000000000000".to_vec(),
        // The oversized principal `seed_friends` stores its 1.5 MB cell
        // under. `FRIENDS_REFUSALS` pins the Failure document this read must
        // answer; the bound beneath that answer — firing on the SQL-measured
        // total before any cell copies — is the store-level and probe
        // evidence, not something the route's generic invariants observe.
        b"METHOD=getfriends&PRINCIPALID=77777777-7777-4777-8777-777777777777".to_vec(),
        b"METHOD=getfriends&PRINCIPALID[]=x&PRINCIPALID[]=y".to_vec(),
        b"METHOD=getfriends&PRINCIPALID=&PRINCIPALID=x".to_vec(),
        b"\xef\xbb\xbfMETHOD=getfriends".to_vec(),
        b"METHOD=getfriends&PRINCIPALID="
            .iter()
            .chain("0".repeat(4000).as_bytes())
            .copied()
            .collect(),
        b"METHOD=getfriends_string&PRINCIPALID=uuid;http://x/;name".to_vec(),
        b"METHOD=storefriend&PrincipalID=&Friend=&MyFlags=9999999999999999999999".to_vec(),
        b"METHOD=deletefriend&PRINCIPALID=&FRIEND=".to_vec(),
        b"METHOD=deletefriend_string&PRINCIPALID=&FRIEND=".to_vec(),
        b"METHOD=get&agentid=00000000-0000-0000-0000-000000000000&mutecrc=0".to_vec(),
        // The oversized agent `seed_mutelist` stores its 1.5 MB name under.
        // `MUTELIST_REFUSALS` pins the Failure document this read must
        // answer; the bound beneath that answer is the store-level and
        // probe evidence, not something the route's generic invariants
        // observe.
        b"METHOD=get&agentid=cccccccc-cccc-4ccc-8ccc-cccccccccccc&mutecrc=0".to_vec(),
        b"METHOD=get&agentid=00000000-0000-0000-0000-000000000000&mutecrc=4294967295".to_vec(),
        b"METHOD=get&agentid=%20%20&mutecrc=%201%20".to_vec(),
        b"METHOD=update&agentid=00000000-0000-0000-0000-000000000000&muteid=11111111-1111-4111-8111-111111111111&mutename=n&mutetype=1&muteflags=0".to_vec(),
        b"METHOD=update&agentid=00000000-0000-0000-0000-000000000000&muteid=11111111-1111-4111-8111-111111111111&mutetype=notanint&muteflags=0".to_vec(),
        b"METHOD=update&agentid=00000000-0000-0000-0000-000000000000&muteid=11111111-1111-4111-8111-111111111111&mutename=".iter().chain("n".repeat(70_000).as_bytes()).copied().collect(),
        b"METHOD=delete&agentid=00000000-0000-0000-0000-000000000000&muteid=11111111-1111-4111-8111-111111111111&mutename=".to_vec(),
    ];
    // A body one byte past the limit: the handler answers 413 before the
    // parser ever sees it.
    out.push(vec![b'x'; ferroan_http::MAX_QUERY_BYTES + 1]);
    out
}

/// One generated body, as the two routes spell their keys.
struct Shapes<'a> {
    methods: &'a [&'a str],
    keys: &'a [&'a str],
}

const FRIENDS_SHAPES: Shapes = Shapes {
    methods: &[
        "getfriends",
        "getfriends_string",
        "storefriend",
        "deletefriend",
        "deletefriend_string",
        "GETFRIENDS",
        "getfriends ",
        "",
        "getfriendsx",
    ],
    keys: &[
        "METHOD",
        "PRINCIPALID",
        "FRIEND",
        "PrincipalID",
        "Friend",
        "MyFlags",
        "method",
        "X",
    ],
};

const MUTELIST_SHAPES: Shapes = Shapes {
    methods: &["get", "update", "delete", "GET", "update ", "", "updatex"],
    keys: &[
        "METHOD",
        "agentid",
        "muteid",
        "mutename",
        "mutetype",
        "muteflags",
        "mutestamp",
        "mutecrc",
        "Method",
        "X",
    ],
};

/// A form body: `METHOD` plus zero to six generated pairs, keys from the
/// route's own pool, values from the uuid, integer and random-text pools.
fn form_body(rng: &mut Rng, shapes: &Shapes) -> Vec<u8> {
    let mut body = format!("METHOD={}", rng.pick(shapes.methods));
    let pairs = rng.below(7);
    for _ in 0..pairs {
        let key = rng.pick(shapes.keys);
        let value = match rng.below(3) {
            0 => rng.uuid_text(),
            1 => rng.int_text(),
            _ => rng.text(64),
        };
        body.push('&');
        body.push_str(key);
        body.push('=');
        // The value is percent-encoded the way a viewer encodes it, so the
        // parser decodes rather than sees the raw pool characters.
        for byte in value.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                    body.push(byte as char)
                }
                _ => body.push_str(&format!("%{byte:02x}")),
            }
        }
    }
    body.into_bytes()
}

/// A torture body built from one character class only.
fn torture_body(rng: &mut Rng) -> Vec<u8> {
    let len = 1 + rng.below(4096);
    let class = rng.below(5);
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        out.push(match class {
            0 => b'%',
            1 => b'&',
            2 => b'=',
            3 => b'+',
            _ => *rng.pick(b"0123456789abcdefABCDEFu "),
        });
    }
    out
}

/// A body with a field count or a list past the parser's bounds, so the
/// refusal path runs: `http.fields` or `http.list-items`.
fn many_body(rng: &mut Rng) -> Vec<u8> {
    let count = 200 + rng.below(6000);
    let list = rng.below(2) == 0;
    let mut body = String::with_capacity(count * 8);
    body.push_str("METHOD=getfriends");
    for index in 0..count {
        body.push('&');
        if list {
            body.push_str("x[]=");
        } else {
            body.push_str(&format!("k{index}="));
        }
        body.push_str(&rng.text(8));
    }
    body.into_bytes()
}

/// One generated body for one iteration.
fn fuzz_body(rng: &mut Rng, shapes: &Shapes, iteration: usize) -> Vec<u8> {
    match iteration % 10 {
        0..=3 => form_body(rng, shapes),
        4..=5 => torture_body(rng),
        6..=7 => {
            let len = 1 + rng.below(2048);
            rng.text(len).into_bytes()
        }
        8 => many_body(rng),
        _ => {
            // A long single value, under the body limit: the parser decodes
            // it and the handler answers without the store seeing it.
            let mut body = b"METHOD=getfriends&PRINCIPALID=".to_vec();
            body.extend(rng.text(300_000).into_bytes());
            body
        }
    }
}

/// Drive one router with the seeded bodies and the fixed edge corpus.
/// `refusals` pins, per exact body, the Failure-document fragment the seeded
/// oversized cells must answer; every pinned body must be sent during the
/// run, and the route must answer the pin — a served list instead of a
/// refusal fails here.
async fn fuzz_route(
    router: axum::Router,
    path: &'static str,
    shapes: Shapes<'static>,
    seed: u64,
    iterations: usize,
    refusals: &[(&[u8], &str)],
) {
    let mut rng = Rng::new(seed);
    let edges = edge_corpus();
    let mut fired = vec![false; refusals.len()];
    let start = Instant::now();
    for iteration in 0..iterations {
        let body = if iteration < edges.len() {
            edges[iteration].clone()
        } else {
            fuzz_body(&mut rng, &shapes, iteration)
        };
        let request = Request::post(path)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(body.clone()))
            .unwrap();
        let response = tokio::time::timeout(REQUEST_BUDGET, router.clone().oneshot(request))
            .await
            .unwrap_or_else(|_| {
                panic!("iteration {iteration}: {path} did not answer within {REQUEST_BUDGET:?}")
            })
            .unwrap_or_else(|never| match never {});
        let status = response.status();
        let content_type = response
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let reply = to_bytes(response.into_body(), REPLY_CEILING + 1)
            .await
            .expect("a reply within the ceiling");
        assert!(
            reply.len() <= REPLY_CEILING,
            "iteration {iteration}: {path} answered {} bytes",
            reply.len()
        );
        if status == StatusCode::PAYLOAD_TOO_LARGE {
            // Only the one-byte-over body may answer this, and it answers
            // with no document.
            assert!(
                reply.is_empty(),
                "iteration {iteration}: 413 carried {} bytes",
                reply.len()
            );
            continue;
        }
        assert_eq!(
            status,
            StatusCode::OK,
            "iteration {iteration}: {path} answered {status} for a body within the limit"
        );
        assert_eq!(
            content_type, "application/xml",
            "iteration {iteration}: {path} answered content-type {content_type}"
        );
        assert!(
            reply.starts_with(b"<?xml"),
            "iteration {iteration}: {path} answered a non-XML body: {:?}",
            &reply[..reply.len().min(64)]
        );
        for (index, (pinned, fragment)) in refusals.iter().enumerate() {
            if body.as_slice() == *pinned {
                fired[index] = true;
                let text = String::from_utf8_lossy(&reply);
                assert!(
                    text.contains(fragment),
                    "iteration {iteration}: the oversized-cell body answered without its pinned refusal {fragment:?}: {}",
                    text.chars().take(200).collect::<String>()
                );
            }
        }
    }
    for (index, (pinned, _)) in refusals.iter().enumerate() {
        assert!(
            fired[index],
            "the pinned refusal body at index {index} was never sent: {}",
            String::from_utf8_lossy(pinned)
        );
    }
    assert!(
        start.elapsed() < FILE_BUDGET,
        "{path} fuzz took {:?} for {iterations} iterations",
        start.elapsed()
    );
}

/// Seed the friends table with the shapes a read must survive: junk
/// principals, non-numeric flags, a reciprocal pair, a row whose `TheirFlags`
/// arrives as the SQLite integer `-1`, and one oversized cell under its own
/// principal so the byte bound fires on a read that reaches it.
async fn seed_friends(pool: &Pool) {
    let sqlite = pool.sqlite().expect("a SQLite pool");
    let huge = "x".repeat(1_500_000);
    let rows: [(&str, &str, &str, &str); 5] = [
        (
            "00000000-0000-0000-0000-000000000000",
            "not-a-uuid",
            "abc",
            "0",
        ),
        (
            "00000000-0000-0000-0000-000000000000",
            "11111111-1111-4111-8111-111111111111",
            "3",
            "0",
        ),
        (
            "11111111-1111-4111-8111-111111111111",
            "00000000-0000-0000-0000-000000000000",
            "5",
            "0",
        ),
        ("junk", "22222222-2222-4222-8222-222222222222", "1", "0"),
        ("77777777-7777-4777-8777-777777777777", &huge, "1", "0"),
    ];
    for (principal, friend, flags, offered) in rows {
        sqlx::query(
            "insert or replace into Friends (PrincipalID, Friend, Flags, Offered) \
             values (?, ?, ?, ?)",
        )
        .bind(principal)
        .bind(friend)
        .bind(flags)
        .bind(offered)
        .execute(sqlite)
        .await
        .unwrap();
    }
}

/// Seed the mute-list table the same way: one row per agent on SQLite (the
/// committed table keys on `AgentID` alone), junk integers, an overflowing
/// stamp and one oversized name.
async fn seed_mutelist(pool: &Pool) {
    let sqlite = pool.sqlite().expect("a SQLite pool");
    let huge = "m".repeat(1_500_000);
    let rows: [(&str, &str, &str, &str, &str, &str); 5] = [
        (
            "00000000-0000-0000-0000-000000000000",
            "11111111-1111-4111-8111-111111111111",
            "nil-name",
            "2",
            "0",
            "12345",
        ),
        (
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            "not-a-uuid",
            "junk-id",
            "not-an-int",
            "0",
            "0",
        ),
        (
            "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
            "22222222-2222-4222-8222-222222222222",
            "overflow",
            "1",
            "99999999999",
            "0",
        ),
        (
            "cccccccc-cccc-4ccc-8ccc-cccccccccccc",
            "33333333-3333-4333-8333-333333333333",
            &huge,
            "1",
            "0",
            "0",
        ),
        (
            "dddddddd-dddd-4ddd-8ddd-dddddddddddd",
            "44444444-4444-4444-8444-444444444444",
            "spaced",
            " 3 ",
            " 4 ",
            " 5 ",
        ),
    ];
    for (agent, mute, name, mtype, flags, stamp) in rows {
        sqlx::query(
            "insert or replace into MuteList (AgentID, MuteID, MuteName, MuteType, MuteFlags, Stamp) \
             values (?, ?, ?, ?, ?, ?)",
        )
        .bind(agent)
        .bind(mute)
        .bind(name)
        .bind(mtype)
        .bind(flags)
        .bind(stamp)
        .execute(sqlite)
        .await
        .unwrap();
    }
}

struct StepClock(std::sync::atomic::AtomicI32);

impl Clock for StepClock {
    fn unix_time(&self) -> i32 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

fn friends_config(connection: &str) -> Config {
    let mut config = Config::default();
    config.set(
        "FriendsService",
        "LocalServiceModule",
        "OpenSim.Services.FriendsService.dll:FriendsService",
    );
    config.set(
        "FriendsService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );
    config.set("FriendsService", "ConnectionString", connection);
    config.set("FriendsService", "Realm", "Friends");
    config
}

fn mutelist_config(connection: &str) -> Config {
    let mut config = Config::default();
    config.set(
        "MuteListService",
        "LocalServiceModule",
        "OpenSim.Services.MuteListService.dll:MuteListService",
    );
    config.set(
        "DatabaseService",
        "StorageProvider",
        "OpenSim.Data.SQLite.dll",
    );
    config.set("DatabaseService", "ConnectionString", connection);
    config
}

fn fixture_db(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite")
        .join(name)
}

#[tokio::test]
async fn the_friends_route_answers_every_fuzzed_body() {
    let dir = ferroan_testkit::TempDir::new("ferroan-friends-fuzz");
    let path = dir.path().join("FriendsStore.db");
    std::fs::copy(fixture_db("FriendsStore.db"), &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let seed_pool = Pool::connect(Backend::Sqlite, &connection).await.unwrap();
    seed_friends(&seed_pool).await;
    seed_pool.close().await;
    let http = FriendsHttp::open(&friends_config(&connection))
        .await
        .unwrap();
    fuzz_route(
        http.clone().into_router(),
        "/friends",
        FRIENDS_SHAPES,
        0x0579_0000_0000_0001,
        FRIENDS_ITERATIONS,
        FRIENDS_REFUSALS,
    )
    .await;
    http.closer().close().await;
    dir.assert_removed();
}

#[tokio::test]
async fn the_mutelist_route_answers_every_fuzzed_body() {
    let dir = ferroan_testkit::TempDir::new("ferroan-mutelist-fuzz");
    let path = dir.path().join("MuteListStore.db");
    std::fs::copy(fixture_db("MuteListStore.db"), &path).unwrap();
    let connection = format!("Data Source={};Version=3;", path.display());
    let seed_pool = Pool::connect(Backend::Sqlite, &connection).await.unwrap();
    seed_mutelist(&seed_pool).await;
    seed_pool.close().await;
    let clock = Arc::new(StepClock(std::sync::atomic::AtomicI32::new(0)));
    let http = MuteListHttp::open_with_clock(
        &mutelist_config(&connection),
        Arc::clone(&clock) as Arc<dyn Clock>,
    )
    .await
    .unwrap();
    fuzz_route(
        http.clone().into_router(),
        "/mutelist",
        MUTELIST_SHAPES,
        0x0579_0000_0000_0002,
        MUTELIST_ITERATIONS,
        MUTELIST_REFUSALS,
    )
    .await;
    http.closer().close().await;
    dir.assert_removed();
}

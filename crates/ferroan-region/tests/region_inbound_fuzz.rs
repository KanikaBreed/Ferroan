// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Deterministic, bounded fuzz over the region's inbound surfaces (Q585).
//!
//! The targets are the merged code the fuzz-hardening brief names: what other
//! regions and outside HTTP send this region.
//!
//! | Target | Surface |
//! | --- | --- |
//! | `src/simulation.rs` | the `/agent/{*path}` router: `QUERYACCESS`, `POST`, `PUT` and `DELETE` over fuzzed methods, paths, query strings, headers and plain or gzip bodies |
//! | `src/simulation_client.rs` | the neighbour calls a region makes — `QueryAccess`, `CreateAgent`, `UpdateAgent`, `CreateObject` and `CloseAgent` — against a loopback neighbour that answers with a fuzzed status and body, plus `wire_handle` and `seated_bake` over fuzzed appearances |
//! | `src/lsl_http.rs` | `UrlModule`: grants, inbound `/lslhttp/` and `/lslhttps/` requests, `llHTTPResponse`, the content type, header reads, event polls, releases and removals |
//! | `src/script_http.rs` | `ScriptHttp`: `CheckAllowed`, `Connect`, `StartHttpRequest`, assembly, `apply_response`, redirects, throttles, and the published address parsers |
//! | `src/email.rs` | `EmailModule`: mailboxes, queued mail, `SendEmail` over both routes, `GetNextEmail`, and the two mailbox parsers |
//! | `src/names.rs` | `GridHome::name_from` and `creator_user` over fuzzed universal identifiers, home URLs and creator strings |
//!
//! Every input comes from a fixed seed and a pool of edge cases, every
//! iteration count is a constant, and the whole file runs in `cargo test` in
//! seconds. The contract each loop holds is the one the brief sets: no input
//! panics, hangs, or grows an allocation or a loop past its bound. A result
//! past a published bound fails the test as an unbounded growth; anything else
//! must be a structured refusal naming one of the module's own `Bound`
//! variants, which are the published ones.
//!
//! A hang is bounded in the three loops that drive a listener — the router, the
//! post ceiling and the neighbour connector — where every operation is awaited
//! under [`OP_TIMEOUT`] and one that does not answer fails the test as a hang.
//! It is **not** bounded in the seven synchronous loops, and the distinction is
//! not a small one: a call that never returns cannot be interrupted from
//! outside, so [`tick`] fails an iteration that *finished* past the bound and
//! reports a hang only as a run that stops. See the note on [`tick`] for why
//! those seven are not run on a thread of their own.
//!
//! Nothing leaves the machine. The three listeners this file opens — the
//! router's, the seed read's and the neighbour's — bind `127.0.0.1:0` and are
//! dropped when the test ends; no DNS name, no grid and
//! no external service is contacted. The region's own service URIs point at
//! that listener, so the presence and grid replies the router reads are the
//! listener's fixed answer, not a network one.
//!
//! The reference is Tranquillity at the pin in `docs/REFERENCES.md`,
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`. The bounds these loops assert
//! are the ones `docs/LIMITS.md` publishes for `lsl-http.*`, `script-http.*`
//! and `email.*`: `the_published_figures_are_the_modules_own_caps` writes all
//! 24 out as literals and asserts each equals the module's own constant, so
//! raising a cap fails it. The other two are not that kind of figure.
//! `http.post-body` is bound the same way but not by a constant:
//! `the_create_body_at_the_post_ceiling_is_answered` requires the body at
//! [`POST_BODY`] to be read and answered 200 and one byte past it to be refused
//! with 413, which ties the literal to the cap the region enforces in both
//! directions. [`CROSS_POST_BYTES`] is bound in
//! `the_published_figures_are_the_modules_own_caps` against the connector's own
//! `simulation_client::MAX_OBJECT_POST`, which is what a raised cap fails; the
//! connector's estimate function is private, so the loop bounds its own draws.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ferroan_client::CapsRegistry;
use ferroan_config::Config;
use ferroan_region::config::RegionConfig;
use ferroan_region::email::{
    Bound as EmailBound, Email, EmailConfig, EmailModule, SendRequest, inter_object_id,
    mailbox_loose, mailbox_strict,
};
use ferroan_region::lsl_http::{
    AllowXss, BODY_BYTE_CAP, Bound as LslBound, HEADER_COUNT_CAP, HOST_BYTE_CAP, Inbound,
    InboundOutcome, PartView, Poll, Respond, URL_BYTE_CAP, URL_CAP, UrlAsk, UrlConfig, UrlModule,
    UrlOutcome, VALUE_BYTE_CAP, format_fixed6, html_encode,
};
use ferroan_region::names::{GridHome, creator_user};
use ferroan_region::script_http::{
    Apply, Bound as ScriptHttpBound, Connect, Dns, FILTER_ENTRY_CAP,
    HOST_BYTE_CAP as SCRIPT_HOST_CAP, HttpConfig, IpAnswer, PARAMETER_CAP, PENDING_CAP, ScriptHttp,
    StartError, StartWho, URL_BYTE_CAP as SCRIPT_URL_CAP, cidr_contains, explain_list, format_v4,
    mime_valid, parse_ip_answer, parse_v4, read_body,
};
use ferroan_region::simulation::{SimulationState, dispatch_queue};
use ferroan_region::simulation_client::{
    AccessQuery, AgentData, Appearance, Attachment, BakedCache, ChildSeed, Circuit, ObjectPost,
    RegionEnd, SimulationClient, TransferContext, WearableItem, seated_bake, wire_handle,
};
use uuid::Uuid;

/// One operation's wall-clock bound. Every target here parses a string or a
/// short JSON document in memory; ten seconds is a hang, not a slow path.
const OP_TIMEOUT: Duration = Duration::from_secs(10);

/// Fixed iteration counts, so a run is reproducible and short.
const LSL_HTTP_ITERATIONS: usize = 400;
const SCRIPT_HTTP_ITERATIONS: usize = 400;
const EMAIL_ITERATIONS: usize = 400;
const NAMES_ITERATIONS: usize = 600;
const PARSER_ITERATIONS: usize = 1_000;
const SIMULATION_ITERATIONS: usize = 200;
const CLIENT_ITERATIONS: usize = 120;

/// `http.post-body` (`docs/LIMITS.md`), the inbound body ceiling of both the
/// region router and the neighbour connector.
const POST_BODY: usize = 1024 * 1024;
/// `region.cross-post-bytes` (`docs/LIMITS.md`).
const CROSS_POST_BYTES: usize = 50_000_000;
/// The largest reply a loop reads. A reply is bounded by what the fuzz wrote
/// into it, so anything past this is a finding, not a slow path.
const MAX_REPLY_BYTES: usize = 8 * 1024 * 1024;

// ---------------------------------------------------------------------------
// The generator
// ---------------------------------------------------------------------------

/// xorshift64*, seeded once per test. Deterministic across runs and platforms.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A value in `0..n`; `n` must not be zero.
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// True one draw in `denominator`.
    fn chance(&mut self, denominator: u64) -> bool {
        denominator > 1 && self.next().is_multiple_of(denominator)
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        &items[self.below(items.len())]
    }

    /// A `usize` in `0..=span`, weighted toward the small end.
    fn small(&mut self, span: usize) -> usize {
        let draw = self.next() % 64;
        let weight: u64 = if draw < 40 {
            draw
        } else if draw < 58 {
            40 + (draw - 40) * 4
        } else {
            span as u64
        };
        usize::try_from(weight.min(span as u64)).unwrap_or(0)
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| (self.next() >> 24) as u8).collect()
    }

    fn f32(&mut self) -> f32 {
        f32::from_bits(self.next() as u32)
    }

    fn u32(&mut self) -> u32 {
        self.next() as u32
    }

    fn i32(&mut self) -> i32 {
        self.next() as i32
    }
}

/// One element of a pool of strings.
fn pick_str<'a>(rng: &mut Rng, items: &[&'a str]) -> &'a str {
    rng.pick(items)
}

/// One element of a pool of owned values, copied out.
fn pick_copy<T: Copy>(rng: &mut Rng, items: &[T]) -> T {
    *rng.pick(items)
}

/// One element of a pool of strings, owned.
fn pick_owned(rng: &mut Rng, items: &[&str]) -> String {
    pick_str(rng, items).to_owned()
}

/// Text the parsers see in the wild and the ones that break a naive reader:
/// the percent escapes `url_decode` reads, the IPv4 spellings `System.Uri`
/// accepts and refuses, the culture-fold names, the astral characters a
/// UTF-16 offset lands inside, the universal identifier shapes, and the
/// control characters a header or an address must not carry.
const TEXTS: &[&str] = &[
    "",
    " ",
    "\t",
    "a",
    "AB",
    "abc",
    "%",
    "%4",
    "%41",
    "%zz",
    "%C3%A9",
    "%E0%A4%A",
    "+",
    "a+b",
    "a%2Bb",
    "a=b=c",
    "=value",
    "name=",
    "&",
    "&&&",
    "a&&b",
    "?a=1&b=2&c=3",
    "a=1,2,3",
    "0.0.0.0",
    "255.255.255.255",
    "127.0.0.1",
    "0177.0.0.1",
    "0x7f.0.0.1",
    "10.0.0",
    "1.2.3.4.5",
    "0x100000000",
    "-1",
    "8.8.8.8:80",
    "[::1]",
    "[::ffff:1.2.3.4]",
    "::1",
    "1::",
    ":1",
    "1:2:3:4:5:6:7:8:9",
    "[]",
    "[::]",
    "http://",
    "http:///path",
    "https://user:pass@host:443/x",
    "http://host\\path",
    "http://a@b@c/",
    "http://host:0/",
    "http://host:65536/",
    "http://host:99999999999999/",
    "HTTP://HOST/",
    "ftp://host/",
    "host",
    "Host.Name",
    "host.name.",
    "..",
    "a..b",
    "-host",
    "under_score",
    "Ünïcödé",
    "İstanbul",
    "Étage",
    "日本語のテキスト",
    "\u{1f98a}",
    "a\u{301}b",
    "first last",
    "first  last",
    " first ",
    "00000000-0000-0000-0000-000000000000",
    "00000000000000000000000000000000",
    "{00000000-0000-0000-0000-000000000000}",
    "urn:uuid:00000000-0000-0000-0000-000000000000",
    "not-a-uuid",
    "0",
    "-0",
    "+0",
    "007",
    "2147483647",
    "2147483648",
    "-2147483648",
    "-2147483649",
    "9999999999",
    "1e10",
    "NaN",
    "inf",
    "-inf",
    "true",
    "false",
    "True",
    "False",
    "null",
    "[]",
    "{}",
    "<script>",
    "&amp;&lt;&gt;",
    "\"quoted\"",
    "a;b;c",
    "text/plain",
    "text/plain;charset=utf-8",
    "text/plain;",
    "text/",
    "/plain",
    "text/plain ;",
    "lslhttp",
    "lslhttps",
    "/lslhttp/",
    "x",
];

/// Header names the two HTTP modules see, including the ones the URL map
/// overwrites and an empty name.
const HEADER_NAMES: &[&str] = &[
    "Content-Type",
    "content-type",
    "User-Agent",
    "user-agent",
    "X-Query-String",
    "x-query-string",
    "X-Remote-Ip",
    "X-Path-Info",
    "X-Script-Url",
    "X-SecondLife-Shard",
    "Content-Length",
    "Transfer-Encoding",
    "Accept-CH",
    "",
    "bad header",
    "Ünïcödé",
];

/// Networks and shapes around them for the range test, including the ones
/// `parse_cidr` refuses.
const NETWORKS: &[&str] = &[
    "0.0.0.0/0",
    "10.0.0.0/8",
    "127.0.0.1/32",
    "192.168.0.0/24",
    "255.255.255.255/32",
    "8.8.8.8/33",
    "10.0.0.0/",
    "/8",
    "10.0.0.0/x",
    "0177.0.0.1/8",
    "0x0a000000/8",
    "1.2.3.4/008",
    "::1/128",
];

const METHODS: &[&str] = &[
    "GET",
    "POST",
    "PUT",
    "DELETE",
    "QUERYACCESS",
    "queryaccess",
    "",
    "PATCH",
    "HEAD",
    "OPTIONS",
    "TRACE",
    "get",
    "PoSt",
];

/// Paths that reach the URL map's mark, one short of it and one past it, and
/// the region's own routes.
const PATHS: &[&str] = &[
    "/lslhttp/",
    "/lslhttp/x",
    "/lslhttp//",
    "/lslhttps/",
    "/lslhttp/00000000-0000-0000-0000-000000000000/",
    "/lslhttp/00000000-0000-0000-0000-000000000000//",
    "/lslhttp/00000000-0000-0000-0000-000000000000/../../etc/passwd",
    "/lslhttp/00000000-0000-0000-0000-000000000000/%2e%2e/",
    "/agent/",
    "/agent/00000000-0000-0000-0000-000000000000/",
    "/object/00000000-0000-0000-0000-000000000000/",
    "/",
    "//",
    "/../",
    "/%2e%2e/%2e%2e/",
    "/lslhttp/a\u{301}b/",
];

/// A string of at most `len` bytes drawn from [`TEXTS`] plus random printable
/// filler, so the loops see multibyte text and long runs. The result stays
/// valid UTF-8; the byte surfaces get raw bytes from [`Rng::bytes`] instead.
fn chaos_text(rng: &mut Rng, len: usize) -> String {
    let mut out = String::new();
    while out.len() < len {
        let piece = if rng.chance(3) {
            pick_owned(rng, TEXTS)
        } else {
            let byte = (rng.next() >> 24) as u8;
            String::from(if byte.is_ascii_graphic() || byte == b' ' {
                char::from(byte)
            } else {
                '.'
            })
        };
        if out.len() + piece.len() > len {
            break;
        }
        out.push_str(&piece);
    }
    out
}

/// Fuzzed text of a fuzzed length. One borrow of the generator, so a call
/// site never nests two.
fn chaos(rng: &mut Rng, span: usize) -> String {
    let len = rng.small(span);
    chaos_text(rng, len)
}

/// Fuzzed bytes of a fuzzed length.
fn blob(rng: &mut Rng, span: usize) -> Vec<u8> {
    let len = rng.small(span);
    rng.bytes(len)
}

/// A fuzzed universal identifier, and every branch of it draws from the
/// generator. That is the point of the function rather than a detail of it:
/// this file's header, the crate README and `docs/found/Q585.md` all say every
/// input comes from a fixed seed, and the branch this replaced took two of the
/// five draws to `Uuid::new_v4()`, which draws from the operating system. A
/// loop that reported a defect through one of those fields then named a seed
/// that did not reproduce the input which tripped it.
///
/// The version and variant bits a real version-4 UUID carries are not what
/// these loops assert — no test in this file reads either, and the nil branch
/// below already answers a value with neither set — so the three shapes here
/// are the nil, a full 128-bit value from two draws, and one whose high half is
/// zero from a single draw. The loops feed the result to the region as a value
/// and to the parsers as its `to_string()` form, which is the canonical
/// 8-4-4-4-12 spelling whatever the version nibble holds.
fn fuzz_uuid(rng: &mut Rng) -> Uuid {
    match rng.below(3) {
        0 => Uuid::nil(),
        1 => {
            let high = u128::from(rng.next());
            let low = u128::from(rng.next());
            Uuid::from_u128((high << 64) | low)
        }
        _ => Uuid::from_u128(u128::from(rng.next())),
    }
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// Run one future and fail the test as a hang when it does not answer.
async fn timeout<F>(future: F) -> F::Output
where
    F: std::future::Future,
{
    match tokio::time::timeout(OP_TIMEOUT, future).await {
        Ok(output) => output,
        Err(_) => panic!("an operation did not answer within {OP_TIMEOUT:?}"),
    }
}

/// Time one iteration of a loop. A parser that walks a whole document once
/// per entry turns a bounded input into a quadratic one; this fails the test
/// with the iteration that did it, which a quadratic read would otherwise show
/// only as a leg that takes minutes and names no input.
///
/// It cannot fail a **hang**, and the header says so rather than leaving this
/// doc to imply otherwise: `tick` runs after the iteration has returned, so an
/// operation that never returns is never timed. Bounding one would mean running
/// it on a thread of its own and abandoning it at the bound, and an abandoned
/// thread keeps running and keeps whatever it held — a lock the next test in the
/// same binary needs, among other things — which trades a stalled run for a
/// deadlocked one. The three loops that drive a listener can afford the real
/// bound because their operations are futures awaited under [`OP_TIMEOUT`], and
/// the seven synchronous ones are left with the iteration-level bound above.
fn tick(started: Instant, iteration: usize, target: &str) {
    let spent = started.elapsed();
    assert!(
        spent < OP_TIMEOUT,
        "{target} iteration {iteration} took {spent:?}, past {OP_TIMEOUT:?}"
    );
}

// ---------------------------------------------------------------------------
// lsl_http
// ---------------------------------------------------------------------------

fn url_config(rng: &mut Rng) -> UrlConfig {
    UrlConfig {
        enabled: !rng.chance(8),
        error: chaos(rng, 64),
        host: if rng.chance(16) {
            chaos(rng, HOST_BYTE_CAP + 8)
        } else {
            pick_owned(rng, &["region.test", "Region.Test", "", "Ünïcödé"])
        },
        http_port: pick_copy(rng, &[9_000_u32, 0, 80, 65_535]),
        https_port: pick_copy(rng, &[9_001_u32, 0, 443]),
        total_urls: pick_copy(rng, &[15_000_i32, 0, -1, 3, 1, 15_001]),
        shard: if rng.chance(4) {
            chaos(rng, VALUE_BYTE_CAP + 8)
        } else {
            String::new()
        },
        user_agent: if rng.chance(4) {
            chaos(rng, VALUE_BYTE_CAP + 8)
        } else {
            String::new()
        },
    }
}

fn fuzz_inbound(rng: &mut Rng, prefix: &str) -> Inbound {
    let mut url = String::from(prefix);
    for _ in 0..1 + rng.small(3) {
        url.push_str(pick_str(rng, TEXTS));
        if rng.chance(2) {
            url.push('/');
        }
    }
    if rng.chance(6) {
        url = format!("http://region.test:9000{url}");
    }
    let headers = (0..rng.small(6))
        .map(|_| (pick_owned(rng, HEADER_NAMES), chaos(rng, 128)))
        .collect();
    let body = match rng.below(5) {
        0 => Vec::new(),
        1 => blob(rng, 256),
        2 => chaos(rng, BODY_BYTE_CAP + 8).into_bytes(),
        3 => vec![0xff, 0xfe, 0xfd],
        _ => b"llHTTPResponse body".to_vec(),
    };
    Inbound {
        url,
        method: pick_owned(rng, METHODS),
        remote: pick_owned(
            rng,
            &["127.0.0.1", "10.0.0.1", "", "not-an-ip", "8.8.8.8:80"],
        ),
        headers,
        body,
        request: fuzz_uuid(rng),
        tick: rng.i32(),
        length_fault: rng.chance(8),
    }
}

fn part_view(rng: &mut Rng) -> PartView {
    PartView {
        name: chaos(rng, 64),
        id: fuzz_uuid(rng),
        owner: fuzz_uuid(rng),
        region: chaos(rng, 32),
        world_x: rng.u32(),
        world_y: rng.u32(),
        position: [rng.f32(), rng.f32(), rng.f32()],
        velocity: [rng.f32(), rng.f32(), rng.f32()],
        rotation: [rng.f32(), rng.f32(), rng.f32(), rng.f32()],
    }
}

/// The whole URL map under fuzzed grants, inbound requests, responses, header
/// reads, event polls, releases and removals.
///
/// One module per iteration and several requests per module: a grant is stored
/// on the module that made it, so a handler carried across iterations names a
/// URL this module does not hold and every inbound would answer 404.
#[test]
fn the_url_module_survives_fuzzed_requests() {
    let mut rng = Rng::new(0x0585_0000_0000_0001);
    let mut stored = 0usize;
    let mut refused = 0usize;
    let mut denied = 0usize;
    let mut answered = 0usize;
    let mut granted_total = 0usize;

    for iteration in 0..LSL_HTTP_ITERATIONS {
        let started = Instant::now();
        let mut module = match UrlModule::new(url_config(&mut rng)) {
            Ok(module) => module,
            Err(bound) => {
                // `new` refuses only the published sizes: the host, the shard
                // and the user agent, and a configured total above the pin's.
                assert!(
                    matches!(bound, LslBound::Host | LslBound::Value | LslBound::Urls),
                    "iteration {iteration}: UrlModule::new refused {bound:?}, which is not published"
                );
                refused += 1;
                continue;
            }
        };
        let mut granted: Vec<String> = Vec::new();
        let mut live: Vec<Uuid> = Vec::new();
        for _ in 0..1 + rng.small(3) {
            let ask = UrlAsk {
                code: fuzz_uuid(&mut rng),
                item: fuzz_uuid(&mut rng),
                host: fuzz_uuid(&mut rng),
                group: fuzz_uuid(&mut rng),
                scene: rng.chance(2),
                xss: match rng.below(3) {
                    0 => AllowXss::Absent,
                    1 => AllowXss::Null,
                    _ => AllowXss::Set,
                },
            };
            let outcome = if rng.chance(2) {
                module.request_url(ask)
            } else {
                module.request_secure_url(ask)
            };
            match &outcome {
                UrlOutcome::Granted(issued) => {
                    granted_total += 1;
                    granted.push(issued.handler.clone());
                    assert!(
                        granted.len() <= URL_CAP as usize,
                        "iteration {iteration}: the map granted {} URLs past lsl-http.urls",
                        granted.len()
                    );
                }
                UrlOutcome::Denied { .. } => denied += 1,
            }
        }
        for _ in 0..1 + rng.small(3) {
            // A granted URL is keyed by the module's own host and port, so the
            // prefix that can match one is built from what `new` accepted.
            let prefix = if granted.is_empty() || rng.chance(3) {
                pick_owned(&mut rng, PATHS)
            } else {
                let handler = rng.pick(&granted).clone();
                let port = if handler.starts_with("/lslhttps/") {
                    module.https_port()
                } else {
                    module.http_port()
                };
                format!("http://{}:{port}{handler}", module.host())
            };
            let call = fuzz_inbound(&mut rng, &prefix);
            let request = call.request;
            match module.inbound(call) {
                Ok(InboundOutcome::Status(status)) => {
                    answered += 1;
                    assert!(
                        status.code == 400 || status.code == 404,
                        "iteration {iteration}: an inbound status of {}",
                        status.code
                    );
                    assert!(status.raw.len() <= URL_BYTE_CAP);
                    assert!(status.key.len() <= URL_BYTE_CAP);
                }
                Ok(InboundOutcome::Accepted(request_stored)) => {
                    stored += 1;
                    live.push(request_stored.request);
                    assert!(request_stored.raw.len() <= URL_BYTE_CAP);
                    assert!(request_stored.path_info.len() <= VALUE_BYTE_CAP);
                    assert!(request_stored.query.len() <= VALUE_BYTE_CAP);
                    assert!(request_stored.script_url.len() <= URL_BYTE_CAP);
                    assert!(request_stored.body.len() <= BODY_BYTE_CAP);
                    assert!(request_stored.headers.len() <= HEADER_COUNT_CAP);
                    for (name, value) in &request_stored.headers {
                        assert!(name.len() <= VALUE_BYTE_CAP && value.len() <= VALUE_BYTE_CAP);
                    }
                }
                Err(bound) => {
                    refused += 1;
                    assert!(
                        matches!(
                            bound,
                            LslBound::Host
                                | LslBound::Urls
                                | LslBound::Requests
                                | LslBound::HeaderCount
                                | LslBound::Value
                                | LslBound::Body
                                | LslBound::Url
                                | LslBound::Query
                        ),
                        "iteration {iteration}: inbound refused {bound:?}, which is not published"
                    );
                }
            }
            // The read side of the same request, whatever it stored.
            let _ = module.http_header(request, &chaos(&mut rng, 64));
            if rng.chance(2) {
                let body = chaos(&mut rng, BODY_BYTE_CAP + 4);
                match module.http_response(request, rng.i32(), &body) {
                    Ok(Respond::Sent { body: sent }) => {
                        answered += 1;
                        // The wrapped form is the HTML encoding of the body
                        // inside `<html>` and `</html>`, thirteen bytes
                        // (`lsl_http.rs` 946-949), and the encoding never
                        // exceeds six bytes per input byte.
                        assert!(
                            sent.len() <= BODY_BYTE_CAP * 6 + 64,
                            "iteration {iteration}: a response body of {} bytes is past the wrap bound",
                            sent.len()
                        );
                    }
                    Ok(Respond::Missing) | Ok(Respond::Ignored) => {}
                    Err(bound) => {
                        refused += 1;
                        assert!(matches!(bound, LslBound::Body));
                    }
                }
                let _ = module.http_content_type(request, &chaos(&mut rng, 64));
            }
            let now = (rng.next() % 60_000) as i32;
            let part = if rng.chance(2) {
                Some(part_view(&mut rng))
            } else {
                None
            };
            match module.get_events(request, now, part.as_ref()) {
                Ok(Poll::Ready(ready)) => {
                    answered += 1;
                    assert!(ready.body.len() <= BODY_BYTE_CAP * 6 + 64);
                    assert!(ready.headers.len() <= HEADER_COUNT_CAP + 8);
                }
                Ok(Poll::Empty) | Ok(Poll::Timeout) => {}
                Err(bound) => {
                    refused += 1;
                    assert!(matches!(bound, LslBound::Value));
                }
            }
            let _ = module.has_events(request, now);
            match module.no_events(request, now) {
                Poll::Empty | Poll::Timeout => {}
                Poll::Ready(_) => panic!("iteration {iteration}: no_events answered a body"),
            }
            if rng.chance(4) && !live.is_empty() {
                let dropped = *rng.pick(&live);
                module.drop_request(dropped);
                live.retain(|kept| *kept != dropped);
            }
        }
        if rng.chance(8) {
            let _ = module.release_url(&chaos(&mut rng, URL_BYTE_CAP + 4));
        }
        if rng.chance(8) {
            let _ = module.script_removed(fuzz_uuid(&mut rng));
            let _ = module.object_removed(fuzz_uuid(&mut rng));
        }
        // A negative configured total is kept, so `free_urls` goes negative
        // there and no grant is stored; what must hold is that the map never
        // passes the pin's cap, which the grant loop above already asserts.
        assert!(module.total_urls() <= URL_CAP);
        assert!(module.free_urls() <= URL_CAP);
        tick(started, iteration, "lsl_http");
    }
    println!(
        "the URL loop met stored={stored} refused={refused} denied={denied} \
         answered={answered} granted={granted_total} over {LSL_HTTP_ITERATIONS} iterations"
    );
    assert!(
        stored > 0 && refused > 0 && answered > 0 && granted_total > 0,
        "the URL loop met only one branch: stored={stored} refused={refused} \
         denied={denied} answered={answered} granted={granted_total}"
    );
}

/// The 32-bit float patterns the renderer has to answer exactly, which a
/// random draw reaches only rarely: both NaN signs quiet and signalling, both
/// infinities, both zeroes with their sign, the smallest and largest subnormal,
/// the smallest normal, the largest finite value and its negative, and the
/// values either side of the sixth decimal's rounding boundary, including the
/// one that carries into the integer part.
const FIXED6_EDGES: [f32; 18] = [
    f32::from_bits(0x007f_ffff),
    f32::from_bits(0x0080_0000),
    f32::from_bits(0x0000_0000),
    f32::from_bits(0x0000_0001),
    f32::from_bits(0x7f7f_ffff),
    f32::from_bits(0x7f80_0000),
    f32::from_bits(0x7f80_0001),
    f32::from_bits(0x7fc0_0000),
    f32::from_bits(0x8000_0000),
    f32::from_bits(0xff7f_ffff),
    f32::from_bits(0xff80_0000),
    f32::from_bits(0xff80_0001),
    f32::from_bits(0xffc0_0000),
    0.000_000_5,
    0.000_000_499_999,
    0.000_001_5,
    // 123456.789 and its negative, as the f32 patterns of them: a large integer
    // part with a fraction, which is the shape that writes thirty-odd zeros.
    f32::from_bits(0x47f1_2065),
    f32::from_bits(0xc7f1_2065),
];

/// The characters `HttpUtility.HtmlEncode` replaces and the ones it leaves
/// alone: an already-encoded entity, the astral character a UTF-16 offset would
/// land inside, and the empty string.
const HTML_EDGES: [&str; 8] = ["", "<", ">", "&", "\"", "'", "&amp;", "\u{1F600}a\u{1F600}"];

/// The fixed-point renderer and the HTML encoder on their own, over every bit
/// pattern of a 32-bit float including the non-finite ones.
#[test]
fn the_lsl_http_formatters_survive_fuzzed_numbers() {
    let mut rng = Rng::new(0x0585_0000_0000_000a);
    let mut non_finite = 0usize;
    for iteration in 0..PARSER_ITERATIONS {
        let started = Instant::now();
        let value = rng.f32();
        non_finite += usize::from(!value.is_finite());
        let rendered = format_fixed6(value);
        assert!(
            rendered.len() <= 64,
            "format_fixed6 wrote {} bytes",
            rendered.len()
        );
        // The bound the edges below assert, over a thousand inputs more than
        // they are. Six bytes per input byte is the encoder's exact ceiling,
        // and the response assertions above turn a capped body into a capped
        // allocation with that same factor, so it is measured on the encoder
        // here rather than assumed by them.
        let input = chaos(&mut rng, 256);
        let encoded = html_encode(&input);
        assert!(
            encoded.len() <= input.len() * 6,
            "html_encode wrote {} bytes for a {}-byte input",
            encoded.len(),
            input.len()
        );
        tick(started, iteration, "lsl_http formatters");
    }
    // The published edge patterns, each under the same bound and each answered
    // rather than refused: a formatter that panics on a NaN or grows without
    // bound on the largest finite value is the defect this loop is for.
    let mut edges = 0usize;
    for value in FIXED6_EDGES {
        let started = Instant::now();
        let rendered = format_fixed6(value);
        assert!(
            rendered.len() <= 64,
            "format_fixed6({:08x}) wrote {} bytes",
            value.to_bits(),
            rendered.len()
        );
        assert!(
            !rendered.is_empty(),
            "format_fixed6({:08x}) wrote nothing",
            value.to_bits()
        );
        edges += 1;
        tick(started, edges, "lsl_http formatter edges");
    }
    for text in HTML_EDGES {
        let started = Instant::now();
        let encoded = html_encode(text);
        // Six bytes per input byte with no slack, because that is the
        // encoder's exact ceiling and not an estimate of it: `&quot;` is the
        // widest replacement at six bytes for one, the `&#nnn;` branch is five
        // for the two a Latin-1 character takes in UTF-8, and every other
        // character is pushed as itself. These edges are one to nine bytes, so
        // a slack term would be most of the bound and the assertion could not
        // fail; with none, the one-byte quote sits exactly on it and any wider
        // entity fails.
        assert!(
            encoded.len() <= text.len() * 6,
            "html_encode({text:?}) wrote {} bytes",
            encoded.len()
        );
        edges += 1;
        tick(started, edges, "lsl_http html edges");
    }
    println!(
        "the lsl_http formatters loop rendered {PARSER_ITERATIONS} floats, \
         {non_finite} of them non-finite, and {edges} published edge patterns"
    );
}

// ---------------------------------------------------------------------------
// script_http
// ---------------------------------------------------------------------------

fn dns_with(rng: &mut Rng) -> Dns {
    let mut dns = Dns::default();
    for _ in 0..rng.small(4) {
        let answers = match rng.below(4) {
            0 => vec![IpAnswer::V4(rng.u32())],
            1 => vec![IpAnswer::Mapped(rng.u32())],
            2 => vec![IpAnswer::V6],
            _ => vec![
                IpAnswer::V4(rng.u32()),
                IpAnswer::V6,
                IpAnswer::Mapped(rng.u32()),
            ],
        };
        dns.insert(chaos(rng, 24), answers);
    }
    dns
}

fn fuzz_url(rng: &mut Rng) -> String {
    let mut url = String::new();
    if !rng.chance(6) {
        url.push_str(pick_str(
            rng,
            &["http://", "https://", "HTTP://", "ftp://", "://", "http:/"],
        ));
    }
    if rng.chance(4) {
        url.push_str(pick_str(rng, TEXTS));
    }
    url.push_str(pick_str(
        rng,
        &[
            "region.test",
            "127.0.0.1",
            "10.0.0.1",
            "8.8.8.8",
            "0.0.0.0",
            "[::1]",
            "[::ffff:127.0.0.1]",
            "a@b",
            "",
        ],
    ));
    for _ in 0..rng.small(3) {
        url.push_str(pick_str(rng, TEXTS));
    }
    url
}

fn fuzz_parameters(rng: &mut Rng) -> Vec<String> {
    let mut out = Vec::new();
    for _ in 0..rng.small(PARAMETER_CAP + 4) {
        out.push(match rng.below(6) {
            0 => pick_owned(rng, &["0", "1", "2", "3", "4", "5", "6", "7", "8", "99"]),
            1 => pick_owned(rng, &["GET", "POST", "PUT", "", "get", "bad method"]),
            2 => pick_owned(
                rng,
                &["text/plain", "application/json", "", "text/", "a/b;c=d"],
            ),
            3 => chaos(rng, 64),
            _ => (rng.next() % 100_000).to_string(),
        });
    }
    out
}

#[test]
fn the_script_http_module_survives_fuzzed_requests() {
    let mut rng = Rng::new(0x0585_0000_0000_0002);
    let now = 1_800_000_000_i64;
    let mut dns = dns_with(&mut rng);
    let mut config = HttpConfig::pin_defaults(now);
    // Directed, and deliberately one entry past a published bound. The filter
    // list is `|`-separated, so a drawn list would have to emit 257 separators
    // inside 256 bytes to reach `script-http.filter-entries`, and `chaos` never
    // does: with a drawn list the refusal arm below is dead on every seed, and
    // the loop is never shown to survive one.
    config.blacklist = (0..=FILTER_ENTRY_CAP)
        .map(|entry| format!("host{entry}.test"))
        .collect::<Vec<_>>()
        .join("|");
    config.except = chaos(&mut rng, 128);
    config.body_max = pick_copy(&mut rng, &[16_384_i32, 0, -1, i32::MAX, 64]);
    config.prim_per_sec = rng.f32().abs();
    config.prim_burst = rng.f32().abs();
    config.owner_per_sec = rng.f32().abs();
    config.owner_burst = rng.f32().abs();
    config.refresh_minutes = pick_copy(&mut rng, &[30_i32, 0, -5, i32::MAX]);
    // A refusal from `new` is a published bound on the filter list, and the list
    // above reaches one on purpose — but returning here would pass the test
    // having run no iteration and no anti-vacuity assertion. Assert the bound,
    // count it, and draw the two filter fields again short enough to construct:
    // 64 bytes cannot carry 257 `|`-separated entries, and a host of at most 64
    // bytes cannot carry more than `script-http.host-bytes`. A refusal that will
    // not clear in eight draws is a defect in this generator, not a bound.
    let mut refused_construction = 0usize;
    let mut built = None;
    for _ in 0..8 {
        match ScriptHttp::new(config.clone(), &dns) {
            Ok(http) => {
                built = Some(http);
                break;
            }
            Err(bound) => {
                assert!(
                    matches!(
                        bound,
                        ScriptHttpBound::Value
                            | ScriptHttpBound::FilterEntries
                            | ScriptHttpBound::Host
                    ),
                    "ScriptHttp::new refused {bound:?}, which is not published"
                );
                refused_construction += 1;
                config.blacklist = chaos(&mut rng, 64);
                config.except = chaos(&mut rng, 64);
            }
        }
    }
    let mut http = match built {
        Some(http) => http,
        None => panic!(
            "ScriptHttp::new refused eight fuzzed filter lists in a row, \
             {refused_construction} draws in, the last refusal published"
        ),
    };
    // The directed list must have reached its bound. Without this the arm above
    // is dead again the moment something else stops drawing it, and the loop is
    // back to proving nothing about a refusal — the failure this test first had.
    assert!(
        refused_construction > 0,
        "ScriptHttp::new accepted a filter list one entry past \
         script-http.filter-entries, so the refusal arm never ran"
    );
    let mut started_count = 0usize;
    let mut assembled_count = 0usize;
    let mut completed_count = 0usize;
    let mut refused_count = 0usize;
    let mut redirect_count = 0usize;
    let mut proxy_count = 0usize;
    let mut live: Vec<Uuid> = Vec::new();

    for iteration in 0..SCRIPT_HTTP_ITERATIONS {
        let tick_started = Instant::now();
        // A host the map gains between two calls is what `Filter::refresh`
        // re-resolves, so the loop mutates the map as well as reading it.
        if rng.chance(2) {
            dns.insert(chaos(&mut rng, 16), vec![IpAnswer::V4(rng.u32())]);
        }
        let url = fuzz_url(&mut rng);
        let _ = http.check_allowed(&url, &dns);
        let via_host = if rng.chance(3) {
            Some(pick_str(&mut rng, &["region.test", "127.0.0.1", ""]))
        } else {
            None
        };
        let via_port = if rng.chance(2) {
            Some(rng.u32() as u16)
        } else {
            None
        };
        if let Some(Connect::Proxy) = http.connect(&url, via_host, via_port, &dns) {
            proxy_count += 1;
        }
        let who = StartWho {
            id: fuzz_uuid(&mut rng),
            local: rng.u32(),
            item: fuzz_uuid(&mut rng),
        };
        let parameters = fuzz_parameters(&mut rng);
        let headers = (0..rng.small(HEADER_COUNT_CAP + 2))
            .map(|_| (pick_owned(&mut rng, HEADER_NAMES), chaos(&mut rng, 64)))
            .collect::<Vec<_>>();
        let body = chaos(&mut rng, 2048);
        match http.start(who, &url, &parameters, &headers, &body) {
            Ok(_) => {
                started_count += 1;
                live.push(who.id);
                assert!(
                    http.pending_len() <= PENDING_CAP,
                    "iteration {iteration}: {} pending past script-http.pending",
                    http.pending_len()
                );
                if let Some(assembled) = http.assemble(who.id) {
                    assembled_count += 1;
                    // `Assembled`'s two fields are `Vec<(String, String)>`, so
                    // these compare header counts and not byte lengths:
                    // `assemble_request` adds at most four of its own to the
                    // drawn headers — Pragma, Connection, Content-Type and
                    // Content-Length — and eight is the room that leaves.
                    assert!(assembled.request.len() <= headers.len() + 8);
                    assert!(assembled.content.len() <= headers.len() + 8);
                }
                let _ = http.inflight(who.id);
            }
            Err(StartError::Bound(bound)) => {
                refused_count += 1;
                assert!(
                    matches!(
                        bound,
                        ScriptHttpBound::Url
                            | ScriptHttpBound::Request
                            | ScriptHttpBound::HeaderCount
                            | ScriptHttpBound::Value
                            | ScriptHttpBound::Parameters
                            | ScriptHttpBound::Pending
                    ),
                    "iteration {iteration}: start refused {bound:?}, which is not published"
                );
            }
            // `Throw` is the parameter walk's parse failure and `Mime` the
            // media type's; both are the pin's own refusals.
            Err(StartError::Throw) | Err(StartError::Mime) => {}
        }
        if !live.is_empty() {
            let id = *rng.pick(&live);
            let status = pick_copy(
                &mut rng,
                &[0_i32, 200, 201, 301, 302, 303, 307, 404, 499, 500],
            );
            let location = if rng.chance(2) {
                Some(fuzz_url(&mut rng))
            } else {
                None
            };
            let reply = chaos(&mut rng, 4096);
            let length = match rng.below(4) {
                0 => None,
                1 => Some(i64::try_from(reply.len()).unwrap_or(0)),
                2 => Some(rng.next() as i64),
                _ => Some(i64::MAX),
            };
            match http.apply_response(id, status, location.as_deref(), &reply, length, &dns) {
                Some(Apply::Done { body, .. }) => {
                    completed_count += 1;
                    assert!(
                        body.len() <= reply.len().max(64),
                        "iteration {iteration}: a reply of {} bytes is past the request body",
                        body.len()
                    );
                }
                Some(Apply::Redirect { url: next, .. }) => {
                    redirect_count += 1;
                    assert!(next.len() <= SCRIPT_URL_CAP * 4);
                }
                Some(Apply::Ignored) | None => {}
            }
            while let Some(done) = http.next_completed() {
                completed_count += 1;
                assert!(done.status <= 599);
            }
            if rng.chance(4) {
                live.retain(|kept| *kept != id);
                let _ = http.stop(rng.u32(), fuzz_uuid(&mut rng), rng.next() as f64);
            }
        }
        match http.check_throttle(rng.u32(), fuzz_uuid(&mut rng), rng.next() as f64) {
            Ok(_) => {}
            Err(ScriptHttpBound::ThrottleKeys) => refused_count += 1,
            Err(other) => panic!("iteration {iteration}: the throttle refused {other:?}"),
        }
        let _ = http.prim_control(rng.u32());
        let _ = http.owner_control(fuzz_uuid(&mut rng));
        http.set_now(now + (rng.next() % 100_000) as i64);
        tick(tick_started, iteration, "script_http");
    }
    println!(
        "the script HTTP loop met started={started_count} assembled={assembled_count} \
         completed={completed_count} refused={refused_count} redirect={redirect_count} \
         proxy={proxy_count} over {SCRIPT_HTTP_ITERATIONS} iterations, \
         {refused_construction} of them refused construction"
    );
    assert!(
        started_count > 0 && completed_count > 0 && refused_count > 0,
        "the script HTTP loop met only one branch: started={started_count} completed={completed_count} refused={refused_count}"
    );
    // `start` stores the id it answers `Ok` for, and nothing between the two
    // calls removes it, so every started request assembles. The equality is the
    // counter's point: an `assemble` that answers `None` for a stored id shows
    // here instead of passing as an arm the loop never took.
    assert_eq!(
        assembled_count, started_count,
        "{assembled_count} of {started_count} started requests did not assemble"
    );
    // The proxy branch is the one this loop meets. The redirect branch is not,
    // and the Coverage table in `docs/found/Q585.md` records the redirect figure
    // as 0 rather than an assertion claiming a branch these draws never reach.
    // This replaces an assertion that summed `started_count` into the same test:
    // the loop's anti-vacuity assertion above already requires
    // `started_count > 0`, so that sum could never be zero and the assertion
    // could never fail, while its message read "the script HTTP loop never
    // started a request" about a sum that included the count of requests
    // started.
    assert!(
        proxy_count > 0,
        "the script HTTP loop never proxied a request over {SCRIPT_HTTP_ITERATIONS} iterations"
    );
}

/// The published address parsers, the filter list and the response reader on
/// their own, at a higher iteration count than the module loop.
#[test]
fn the_script_http_parsers_survive_fuzzed_text() {
    let mut rng = Rng::new(0x0585_0000_0000_0003);
    let dns = Dns::default();
    let mut accepted_v4 = 0usize;
    let mut accepted_cidr = 0usize;
    let mut accepted_mime = 0usize;
    let mut accepted_list = 0usize;
    let mut accepted_ip = 0usize;
    for iteration in 0..PARSER_ITERATIONS {
        let started = Instant::now();
        let text = if rng.chance(2) {
            pick_owned(&mut rng, TEXTS)
        } else {
            chaos(&mut rng, 64)
        };
        if let Some(ip) = parse_v4(&text) {
            accepted_v4 += 1;
            // `format_v4` round-trips every address the parser accepts.
            assert_eq!(parse_v4(&format_v4(ip)), Some(ip));
        }
        let network = if rng.chance(2) {
            pick_owned(&mut rng, NETWORKS)
        } else {
            text.clone()
        };
        // The address side of the pair has to parse as a v4 for `cidr_contains`
        // to answer at all, and random text almost never does, so it draws from
        // the same pools the network side does two times in three.
        let other = match rng.below(3) {
            0 => pick_owned(&mut rng, TEXTS),
            1 => pick_owned(&mut rng, NETWORKS),
            _ => chaos(&mut rng, 64),
        };
        if let Some((shown, _)) = cidr_contains(&network, &other) {
            accepted_cidr += 1;
            assert!(shown.len() <= 32);
        }
        if parse_ip_answer(&text).is_some() {
            accepted_ip += 1;
        }
        if mime_valid(&text) {
            accepted_mime += 1;
            // No bound to state: a predicate, and no length cap at the pin.
        }
        let bytes = blob(&mut rng, 512);
        let length = match rng.below(4) {
            0 => None,
            1 => Some(i64::try_from(bytes.len()).unwrap_or(0)),
            2 => Some(rng.next() as i64),
            _ => Some(-1),
        };
        let max = pick_copy(&mut rng, &[0_i32, 64, 2048, i32::MAX, -1]);
        let body = read_body(&bytes, length, max);
        // The lossy conversion replaces each invalid run with U+FFFD, which is
        // three bytes, so the text can be wider than the bytes it came from.
        assert!(body.len() <= bytes.len() * 3 + 64);
        if rng.chance(4) {
            let list = chaos(&mut rng, 128);
            match explain_list(&list, rng.chance(2), &dns) {
                Ok(parsed) => {
                    accepted_list += 1;
                    assert!(parsed.networks.len() <= FILTER_ENTRY_CAP);
                    assert!(parsed.endpoints.len() <= FILTER_ENTRY_CAP);
                    assert!(parsed.hosts.len() <= FILTER_ENTRY_CAP);
                    for entry in &parsed.hosts {
                        assert!(entry.len() <= SCRIPT_HOST_CAP + 12);
                    }
                }
                Err(bound) => assert!(
                    matches!(
                        bound,
                        ScriptHttpBound::Value
                            | ScriptHttpBound::FilterEntries
                            | ScriptHttpBound::Host
                    ),
                    "explain_list refused {bound:?}, which is not published"
                ),
            }
        }
        tick(started, iteration, "script_http parsers");
    }
    println!(
        "the parser loop met v4={accepted_v4} cidr={accepted_cidr} mime={accepted_mime} \
         list={accepted_list} ip={accepted_ip} over {PARSER_ITERATIONS} iterations"
    );
    assert!(
        accepted_v4 > 0
            && accepted_cidr > 0
            && accepted_mime > 0
            && accepted_list > 0
            && accepted_ip > 0,
        "the parser loop met only one branch: v4={accepted_v4} cidr={accepted_cidr} \
         mime={accepted_mime} list={accepted_list} ip={accepted_ip}"
    );
}

// ---------------------------------------------------------------------------
// email
// ---------------------------------------------------------------------------

fn email_config(rng: &mut Rng, now: f64) -> EmailConfig {
    EmailConfig {
        enabled: !rng.chance(8),
        host_name: if rng.chance(16) {
            chaos(rng, 300)
        } else {
            pick_owned(rng, &["region.test", "localhost", ""])
        },
        inter_object_host: pick_owned(
            rng,
            &["lsl.secondlife.com", "grid.test", "", "LSL.SECOND LIFE.COM"],
        ),
        external_objects: rng.chance(2),
        smtp: rng.chance(2),
        owner_per_hour: pick_copy(rng, &[25_i32, 0, -1, i32::MAX]),
        prim_per_hour: pick_copy(rng, &[1_i32, 0, -5, i32::MAX]),
        smtp_per_day: pick_copy(rng, &[100_i32, 0, -1, i32::MAX]),
        smtp_addr_per_hour: pick_copy(rng, &[10_i32, 0, -1]),
        smtp_addr_rate_per_hour: pick_copy(rng, &[5_i32, 0, -1]),
        max_email_size: pick_copy(rng, &[4_096_i32, 0, -1, i32::MAX, 256]),
        max_queue: pick_copy(rng, &[50_i32, 0, -1, i32::MAX]),
        queue_timeout: pick_copy(rng, &[300_f64, 0.0, -1.0, f64::MAX]),
        smtp_from: if rng.chance(3) {
            Some(pick_owned(rng, TEXTS))
        } else {
            None
        },
        start: now,
    }
}

/// One queued mail, the shape the loop inserts.
fn queued_mail(rng: &mut Rng) -> Email {
    Email {
        time: (rng.next() % 100_000).to_string(),
        sender: chaos(rng, 48),
        subject: chaos(rng, 48),
        message: chaos(rng, 256),
        num_left: rng.i32(),
    }
}

fn fuzz_address(rng: &mut Rng) -> String {
    let mut out = if rng.chance(6) {
        format!("\"{}\"", chaos(rng, 24))
    } else {
        chaos(rng, 24)
    };
    out.push('@');
    out.push_str(pick_str(
        rng,
        &[
            "00000000-0000-0000-0000-000000000000",
            "00000000000000000000000000000000",
            "lsl.secondlife.com",
            "grid.test",
            "example.com",
        ],
    ));
    if rng.chance(2) {
        out.push_str(pick_str(rng, TEXTS));
    }
    if rng.chance(6) {
        out = format!("{} <{out}>", chaos(rng, 16));
    }
    if rng.chance(16) {
        out.push_str(pick_str(rng, TEXTS));
    }
    out
}

#[test]
fn the_email_module_survives_fuzzed_addresses_and_mail() {
    let mut rng = Rng::new(0x0585_0000_0000_0004);
    let now = 1_800_000_000.0_f64;
    let local: std::collections::BTreeSet<Uuid> = (0..4).map(|_| fuzz_uuid(&mut rng)).collect();
    let objects: Vec<Uuid> = local.iter().copied().collect();
    let mut queued = 0usize;
    let mut refused = 0usize;
    let mut delivered = 0usize;
    let mut parsed = 0usize;
    let mut taken = 0usize;
    let mut longest_queue = 0usize;

    for iteration in 0..EMAIL_ITERATIONS {
        let started = Instant::now();
        let config = email_config(&mut rng, now);
        // The bound this module's queue is actually under. `EmailConfig` reads a
        // negative queue length as no queue at all, so the published
        // `email.queue` figure for this iteration is the drawn value read as a
        // `usize`, and the config is drawn per iteration, so the bound moves
        // with it.
        let queue_bound = usize::try_from(config.max_queue).unwrap_or(0);
        let mut mail = match EmailModule::new(config) {
            Some(mail) => mail,
            None => {
                // `smtp_from` is the only refusal, and it is MimeKit's strict
                // parse of the configured address.
                refused += 1;
                tick(started, iteration, "email");
                continue;
            }
        };
        let object = *rng.pick(&objects);
        let _ = mail.add_mailbox(object);
        if rng.chance(8) {
            mail.remove_mailbox(fuzz_uuid(&mut rng));
        }
        let address = fuzz_address(&mut rng);
        if mailbox_loose(&address).is_some() || mailbox_strict(&address).is_some() {
            parsed += 1;
        }
        let _ = inter_object_id(&address);
        let subject = chaos(&mut rng, 64);
        let body = chaos(&mut rng, 256);
        let name = chaos(&mut rng, 32);
        let position = chaos(&mut rng, 16);
        let region = chaos(&mut rng, 16);
        let request = SendRequest {
            object_id: object,
            owner_id: fuzz_uuid(&mut rng),
            address: &address,
            subject: &subject,
            body: &body,
            name: &name,
            position: &position,
            region: &region,
            present: rng.chance(2),
            now: now + (rng.next() % 100_000) as f64,
            unix_time: rng.next() as i64,
            local: &local,
        };
        match mail.send(request) {
            Ok(outcome) => {
                delivered += 1;
                assert!(
                    !outcome.is_empty(),
                    "iteration {iteration}: send answered an empty outcome"
                );
            }
            Err(bound) => {
                refused += 1;
                assert!(
                    matches!(
                        bound,
                        EmailBound::Address | EmailBound::Message | EmailBound::ThrottleKeys
                    ),
                    "iteration {iteration}: send refused {bound:?}, which is not published"
                );
            }
        }
        let incoming = Email {
            time: (rng.next() % 100_000).to_string(),
            sender: chaos(&mut rng, 48),
            subject: chaos(&mut rng, 48),
            message: chaos(&mut rng, 256),
            num_left: rng.i32(),
        };
        match mail.insert_email(object, incoming, now) {
            Ok(true) => queued += 1,
            Ok(false) => {}
            Err(bound) => {
                refused += 1;
                assert!(
                    matches!(bound, EmailBound::Queue | EmailBound::Mailboxes),
                    "iteration {iteration}: insert refused {bound:?}, which is not published"
                );
            }
        }
        if let ferroan_region::email::QueueState::Count(count) = mail.queue(object) {
            // The pin stores one email into a null queue without reading
            // `m_MaxQueueSize` (`EmailModule.cs` 298-303 at Pin10) and reads it
            // only on the list path (306-307), so a queue configured for none
            // still holds one and the bound is the larger of the two.
            assert!(
                count <= queue_bound.max(1),
                "iteration {iteration}: the queue held {count} past the configured {}",
                queue_bound.max(1)
            );
            longest_queue = longest_queue.max(count);
        }
        let _ = mail.last_present(object);
        if mail
            .get_next(
                object,
                &chaos(&mut rng, 24),
                &chaos(&mut rng, 24),
                now + (rng.next() % 200_000) as f64,
            )
            .is_some()
        {
            taken += 1;
        }
        let _ = mail.owner_bits(fuzz_uuid(&mut rng));
        let _ = mail.smtp_bits();
        let _ = mail.prim_bits(&address);
        let _ = mail.smtp_addr_bits(&address);
        let _ = mail.last_smtp();
        tick(started, iteration, "email");
    }
    println!(
        "the email loop met queued={queued} refused={refused} delivered={delivered} \
         parsed={parsed} taken={taken} over {EMAIL_ITERATIONS} iterations, longest \
         queue {longest_queue}"
    );
    assert!(
        queued > 0 && refused > 0 && delivered > 0 && parsed > 0,
        "the email loop met only one branch: queued={queued} refused={refused} \
         delivered={delivered} parsed={parsed}"
    );
    assert!(taken > 0, "the email loop never took a queued message");

    // `email.queue` at its published boundary, which the loop cannot reach: it
    // draws the configuration per iteration and inserts one mail into a fresh
    // module, so no queue it builds approaches the configured length, and the
    // assertion above only ever compares a count of one. The pin's default is 50
    // (`EmailModule.cs` 72 at Pin10, and `QUEUE_DEFAULT`), the null-queue path
    // stores the first mail without reading it, and every insert after that is
    // refused at 50 with the published bound.
    let drawn = email_config(&mut rng, now);
    let mut pinned = match EmailModule::new(EmailConfig {
        enabled: true,
        max_queue: ferroan_region::email::QUEUE_DEFAULT,
        max_email_size: ferroan_region::email::MESSAGE_CHAR_MAX,
        smtp_from: None,
        ..drawn
    }) {
        Some(mail) => mail,
        None => panic!("the pinned email configuration did not construct"),
    };
    let pinned_object = *rng.pick(&objects);
    match pinned.add_mailbox(pinned_object) {
        Ok(()) => {}
        Err(bound) => panic!("add_mailbox refused with {bound:?}"),
    }
    let queue = ferroan_region::email::QUEUE_DEFAULT;
    for slot in 0..queue {
        match pinned.insert_email(pinned_object, queued_mail(&mut rng), now) {
            Ok(true) => {}
            other => {
                panic!("insert {slot} of {queue} was answered {other:?}")
            }
        }
    }
    let held = ferroan_region::email::QueueState::Count(queue as usize);
    assert_eq!(
        pinned.queue(pinned_object),
        held,
        "the queue did not hold exactly the configured length"
    );
    match pinned.insert_email(pinned_object, queued_mail(&mut rng), now) {
        Err(EmailBound::Queue) => {}
        other => panic!("the insert past email.queue was answered {other:?}"),
    }
    assert_eq!(
        pinned.queue(pinned_object),
        held,
        "the refused insert changed the queue"
    );
    println!(
        "the queue bound held {queue} mails and refused the insert past it \
         with email.queue"
    );
}

// ---------------------------------------------------------------------------
// names
// ---------------------------------------------------------------------------

fn universal_id(rng: &mut Rng, url: &str) -> String {
    let mut out = format!("{};", fuzz_uuid(rng));
    out.push_str(url);
    out.push(';');
    out.push_str(&chaos(rng, 16));
    if rng.chance(2) {
        out.push(';');
        out.push_str(&chaos(rng, 8));
    }
    out
}

/// Keep a fuzzed value on one ini line so the document still parses; the
/// values themselves reach `HttpHost::parse` unchanged.
fn ini_safe(text: &str) -> String {
    text.replace(['\n', '\r', '\0'], " ")
}

#[test]
fn the_grid_names_survive_fuzzed_identifiers() {
    let mut rng = Rng::new(0x0585_0000_0000_0005);
    let mut homes: Vec<GridHome> = Vec::new();
    let mut named = 0usize;
    let mut creators = 0usize;
    for iteration in 0..NAMES_ITERATIONS {
        let started = Instant::now();
        let gatekeeper = pick_owned(&mut rng, TEXTS);
        let aliases = (0..rng.small(4))
            .map(|_| pick_owned(&mut rng, TEXTS))
            .collect::<Vec<_>>()
            .join(",");
        let server_uri = pick_owned(&mut rng, TEXTS);
        let config = Config::parse(&format!(
            "[Const]\nGatekeeperURI = {}\n[Hypergrid]\nGatekeeperURI = {}\n\
             GatekeeperURIAlias = {}\n[GatekeeperService]\nExternalName = {}\n",
            ini_safe(&gatekeeper),
            ini_safe(&gatekeeper),
            ini_safe(&aliases),
            ini_safe(&server_uri),
        ));
        let home = match config {
            Ok(config) => GridHome::from_config(&config, &server_uri),
            // The ini document itself is not a target here; a refused one
            // leaves the default home, which the loop still drives.
            Err(_) => GridHome::from_config(&Config::parse("[Const]\n").unwrap(), &server_uri),
        };
        if homes.len() < 8 {
            homes.push(home.clone());
        }
        let identifier = match rng.below(4) {
            0 => universal_id(&mut rng, &gatekeeper),
            1 => {
                let url = pick_owned(&mut rng, TEXTS);
                universal_id(&mut rng, &url)
            }
            2 => chaos(&mut rng, 80),
            _ => universal_id(&mut rng, &server_uri),
        };
        if home.name_from(&identifier).is_some() {
            named += 1;
        }
        let first = chaos(&mut rng, 8);
        let last = chaos(&mut rng, 8);
        let creator = match rng.below(3) {
            0 => {
                let home_url = pick_owned(&mut rng, TEXTS);
                format!("{home_url};{first} {last}")
            }
            1 => {
                let home_url = pick_owned(&mut rng, TEXTS);
                format!("{home_url};{}", chaos(&mut rng, 32))
            }
            _ => chaos(&mut rng, 64),
        };
        let target = if homes.is_empty() {
            &home
        } else {
            rng.pick(&homes)
        };
        if creator_user(target, &creator).is_some() {
            creators += 1;
        }
        tick(started, iteration, "names");
    }
    println!(
        "the names loop met named={named} creators={creators} over {NAMES_ITERATIONS} iterations"
    );
    assert!(
        named > 0 && creators > 0,
        "the names loop met only one branch: named={named} creators={creators}"
    );
}

// ---------------------------------------------------------------------------
// The pure formatters and the appearance reader
// ---------------------------------------------------------------------------

#[test]
fn the_pure_formatters_survive_fuzzed_numbers_and_appearances() {
    let mut rng = Rng::new(0x0585_0000_0000_0006);
    let mut handles = 0usize;
    let mut non_finite = 0usize;
    for iteration in 0..PARSER_ITERATIONS {
        let started = Instant::now();
        let handle = wire_handle(rng.u32(), rng.u32());
        handles += usize::from(handle != 0);
        // Drawn into locals so the counter can see them; the draw order, and so
        // the rest of this iteration, is unchanged.
        let height = rng.f32();
        let aphz = rng.f32();
        non_finite += usize::from(!height.is_finite()) + usize::from(!aphz.is_finite());
        let appearance = Appearance {
            serial: rng.i32(),
            height,
            aphz,
            has_texture: rng.chance(2),
            wearables: (0..rng.small(24))
                .map(|_| {
                    (0..rng.small(8))
                        .map(|_| WearableItem {
                            item: fuzz_uuid(&mut rng),
                            asset: fuzz_uuid(&mut rng),
                        })
                        .collect()
                })
                .collect(),
            te8: blob(&mut rng, 64),
            textures: (0..rng.small(24)).map(|_| fuzz_uuid(&mut rng)).collect(),
            baked: (0..rng.small(24))
                .map(|_| BakedCache {
                    texture_index: rng.u32(),
                    cache_id: fuzz_uuid(&mut rng),
                    texture_id: fuzz_uuid(&mut rng),
                })
                .collect(),
            visual_params: blob(&mut rng, 64),
            attachments: (0..rng.small(12))
                .map(|_| Attachment {
                    point: rng.i32(),
                    item: fuzz_uuid(&mut rng),
                    asset: fuzz_uuid(&mut rng),
                })
                .collect(),
        };
        let bake = seated_bake(&appearance);
        assert!(bake.slots.iter().all(|slot| slot.len() <= 5));
        if let Some(cache) = &bake.cache {
            assert!(cache.len() <= ferroan_client::TEXTURE_COUNT);
        }
        tick(started, iteration, "pure formatters");
    }
    println!(
        "the pure formatters loop rendered {PARSER_ITERATIONS} appearances and \
         {handles} non-zero handles, over {non_finite} non-finite floats"
    );
    assert!(handles > 0, "wire_handle never produced a handle");
}

// ---------------------------------------------------------------------------
// The region router and the neighbour connector
// ---------------------------------------------------------------------------

fn region_config(base: &str, region: Uuid) -> RegionConfig {
    let server = Config::parse(&format!(
        "[Network]\nbind_ip_address=127.0.0.1\nhttp_listener_port=9000\n\
         [GridService]\nGridServerURI={base}\n[PresenceService]\nPresenceServerURI={base}\n\
         [GridUserService]\nGridUserServerURI={base}\n[Map]\nGenerateMaptiles=false\n"
    ))
    .unwrap();
    let regions = Config::parse(&format!(
        "[Fixture Region]\nRegionUUID={region}\nLocation=1000,1000\n\
         InternalAddress=127.0.0.1\nInternalPort=9000\nExternalHostName=127.0.0.1\n"
    ))
    .unwrap();
    RegionConfig::from_configs(&server, &regions).unwrap()
}

/// A well-formed `CreateAgent` document with every field the parse requires,
/// so the loop reaches past the refusals into the admission path.
fn create_document(rng: &mut Rng, agent: Uuid, region: Uuid) -> serde_json::Value {
    use serde_json::{Map, json};
    let mut map = Map::new();
    map.insert("agent_id".into(), json!(agent.to_string()));
    map.insert("destination_uuid".into(), json!(region.to_string()));
    map.insert("destination_name".into(), json!(chaos(rng, 24)));
    map.insert("session_id".into(), json!(fuzz_uuid(rng).to_string()));
    map.insert(
        "secure_session_id".into(),
        json!(fuzz_uuid(rng).to_string()),
    );
    map.insert(
        "circuit_code".into(),
        json!((rng.next() % 1000).to_string()),
    );
    map.insert(
        "teleport_flags".into(),
        json!((1_u32 << 7 | rng.u32() & 0x7f).to_string()),
    );
    map.insert("child".into(), json!(rng.chance(2)));
    map.insert(
        "caps_path".into(),
        json!(pick_owned(
            rng,
            &[
                "a1",
                "0",
                "abc-def",
                "",
                "bad path",
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            ]
        )),
    );
    map.insert(
        "start_pos".into(),
        json!(pick_str(
            rng,
            &[
                "<0, 0, 0>",
                "<1, 2, 3>",
                "<-1, -1, -1>",
                "1,2,3",
                "<>",
                "<a,b,c>",
                "<1,2>"
            ]
        )),
    );
    map.insert("first_name".into(), json!(chaos(rng, 16)));
    map.insert("last_name".into(), json!(chaos(rng, 16)));
    map.insert("client_ip".into(), json!(pick_str(rng, TEXTS)));
    map.insert("viewer".into(), json!(chaos(rng, 16)));
    map.insert("channel".into(), json!(rng.next().to_string()));
    map.insert("mac".into(), json!(chaos(rng, 16)));
    map.insert("id0".into(), json!(rng.next().to_string()));
    map.insert("far".into(), json!(rng.f32()));
    map.insert("my_version".into(), json!("SIMULATION/0.6"));
    map.insert("serviceurls".into(), json!({"Grid": "http://127.0.0.1:9/"}));
    map.insert("children_seeds".into(), fuzz_seeds(rng));
    serde_json::Value::Object(map)
}

/// A `children_seeds` array of the shapes both readers meet: a handle and a
/// seed, a handle with no seed, a handle sent as a number, a seed sent as a
/// number, an unparseable handle, a duplicate handle, an entry that is not a
/// map, and an empty array.
fn fuzz_seeds(rng: &mut Rng) -> serde_json::Value {
    use serde_json::json;
    let mut entries: Vec<serde_json::Value> = Vec::new();
    for _ in 0..rng.small(8) {
        entries.push(match rng.below(8) {
            0 => json!({"handle": (rng.next() % 1000).to_string(), "seed": "/CAPS/x/"}),
            1 => json!({"handle": (rng.next() % 1000).to_string()}),
            2 => json!({"handle": rng.next() % 1000, "seed": "/CAPS/y/"}),
            3 => json!({"handle": "3", "seed": rng.next() % 100}),
            4 => json!({"handle": "not-a-number", "seed": "/CAPS/z/"}),
            5 => json!({"handle": "1", "seed": "duplicate"}),
            6 => json!("not a map"),
            _ => json!({"handle": "1", "seed": "/CAPS/w/"}),
        });
    }
    json!(entries)
}

/// An `AgentData` or `AgentPosition` body, the two a neighbour puts on the
/// `PUT /agent/{id}/` route.
fn child_update_document(rng: &mut Rng, agent: Uuid, session: Uuid) -> serde_json::Value {
    use serde_json::{Map, json};
    let mut map = Map::new();
    map.insert(
        "message_type".into(),
        json!(pick_str(rng, &["AgentData", "AgentPosition"])),
    );
    map.insert("agent_uuid".into(), json!(agent.to_string()));
    map.insert("session_uuid".into(), json!(session.to_string()));
    map.insert("region_id".into(), json!(fuzz_uuid(rng).to_string()));
    map.insert(
        "position".into(),
        json!(pick_str(
            rng,
            &["<1, 2, 3>", "<0, 0, 0>", "nope", "<1, 2>", "<a, b, c>"]
        )),
    );
    map.insert(
        "center".into(),
        json!(pick_str(rng, &["<4, 5, 6>", "nope"])),
    );
    map.insert(
        "at_axis".into(),
        json!(pick_str(rng, &["<0, 0, 1>", "nope"])),
    );
    map.insert(
        "velocity".into(),
        json!(pick_str(rng, &["<1, 0, 0>", "nope"])),
    );
    map.insert("far".into(), json!(rng.f32()));
    map.insert(
        "region_handle".into(),
        json!((rng.next() % 1000).to_string()),
    );
    map.insert(
        "cb_uri".into(),
        json!(if rng.chance(2) {
            fuzz_url(rng)
        } else {
            String::new()
        }),
    );
    map.insert("throttles".into(), json!(blob(rng, 40)));
    map.insert("children_seeds".into(), fuzz_seeds(rng));
    map.insert("wait_for_root".into(), json!(rng.chance(2)));
    map.insert(
        "animations".into(),
        json!([{"animation": "x", "object_id": "y", "seq_num": 1}, "not a map"]),
    );
    map.insert("motion_state".into(), json!(rng.next()));
    serde_json::Value::Object(map)
}

/// A fuzzed body: the well-formed document with one field replaced, or a
/// shape the JSON reader must refuse.
fn fuzz_document(rng: &mut Rng, agent: Uuid, region: Uuid) -> Vec<u8> {
    use serde_json::json;
    match rng.below(9) {
        8 => {
            let session = fuzz_uuid(rng);
            serde_json::to_vec(&child_update_document(rng, agent, session)).unwrap()
        }
        0 => serde_json::to_vec(&create_document(rng, agent, region)).unwrap(),
        1 => b"{".to_vec(),
        2 => b"[]".to_vec(),
        3 => b"null".to_vec(),
        4 => b"\"text\"".to_vec(),
        5 => vec![b'['; 4_096],
        6 => vec![b' '; 64],
        _ => {
            let mut document = create_document(rng, agent, region);
            let object = document.as_object_mut().unwrap();
            let key = pick_str(
                rng,
                &[
                    "agent_id",
                    "session_id",
                    "circuit_code",
                    "teleport_flags",
                    "caps_path",
                    "start_pos",
                    "first_name",
                    "children_seeds",
                    "message_type",
                ],
            );
            match rng.below(6) {
                0 => {
                    object.remove(key);
                }
                1 => {
                    object.insert((*key).to_string(), json!(null));
                }
                2 => {
                    object.insert((*key).to_string(), json!(rng.next()));
                }
                3 => {
                    object.insert((*key).to_string(), json!(chaos(rng, 64)));
                }
                4 => {
                    object.insert((*key).to_string(), json!(rng.f32()));
                }
                _ => {
                    object.insert((*key).to_string(), json!(rng.chance(2)));
                }
            }
            serde_json::to_vec(&document).unwrap()
        }
    }
}

fn gzip_of(bytes: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

/// The region's `/agent` router under fuzzed methods, paths, query strings,
/// headers and bodies, plain and compressed.
#[tokio::test]
async fn the_region_router_survives_fuzzed_posts() {
    let mut rng = Rng::new(0x0585_0000_0000_0007);
    let region_id = Uuid::parse_str("11111111-1111-1111-1111-111111111111").unwrap();
    let (sender, mut receiver) = dispatch_queue();
    let caps = CapsRegistry::new("http://127.0.0.1:9").unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let config = region_config(&base, region_id);
    let state = SimulationState::new(&config, caps, sender);
    let app = state.router();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .ok();
    });
    let client = reqwest::Client::builder()
        .timeout(OP_TIMEOUT)
        .build()
        .unwrap();
    let mut accepted = 0usize;
    let mut refused = 0usize;
    let mut answered = 0usize;

    for iteration in 0..SIMULATION_ITERATIONS {
        let started = Instant::now();
        let agent = if rng.chance(8) {
            region_id
        } else {
            fuzz_uuid(&mut rng)
        };
        let region = if rng.chance(4) {
            region_id
        } else {
            fuzz_uuid(&mut rng)
        };
        let mut path = format!("/agent/{agent}");
        if !rng.chance(6) {
            path.push_str(&format!("/{region}"));
        }
        if rng.chance(4) {
            path.push_str(pick_str(
                &mut rng,
                &["/", "/release", "//", "/../", "/%2e%2e/"],
            ));
        }
        if rng.chance(4) {
            path.push('?');
            path.push_str(&chaos(&mut rng, 32));
        }
        let body = fuzz_document(&mut rng, agent, region_id);
        let body = match rng.below(7) {
            0 => body,
            1 => gzip_of(&body),
            2 => body.iter().copied().cycle().take(POST_BODY + 16).collect(),
            3 => Vec::new(),
            // A body that decodes past `http.post-body`: the reader takes at
            // most one byte more than the cap. The method this loop draws decides
            // whether the body is read at all — one that does not route to a
            // handler answers 405 first — so the ceiling itself is pinned by
            // `the_create_body_at_the_post_ceiling_is_answered`, not here.
            4 => gzip_of(&vec![b' '; POST_BODY * 4]),
            _ => body,
        };
        let method = pick_owned(&mut rng, METHODS);
        let mut request = client
            .request(
                reqwest::Method::from_bytes(method.as_bytes()).unwrap_or(reqwest::Method::GET),
                format!("{base}{path}"),
            )
            .body(body);
        if rng.chance(3) {
            request = request.header("Content-Type", "application/x-gzip");
        }
        if rng.chance(3) {
            request = request.header("X-SecondLife-Shard", chaos(&mut rng, 16));
        }
        let response = match timeout(request.send()).await {
            Ok(response) => response,
            Err(error) => {
                refused += 1;
                // A malformed request line or an unsupported method is the
                // listener's refusal, not a crash.
                assert!(
                    error.is_request() || error.is_decode() || error.is_body(),
                    "iteration {iteration}: the router failed the request with {error}"
                );
                continue;
            }
        };
        answered += 1;
        let status = response.status();
        assert!(
            !status.is_server_error(),
            "iteration {iteration}: the router answered {status}"
        );
        let bytes = response.bytes().await.unwrap();
        assert!(bytes.len() <= MAX_REPLY_BYTES);
        if status == StatusCode::OK {
            accepted += 1;
        } else {
            refused += 1;
        }
        // Drain whatever the admission queued so the channel does not fill.
        while receiver.try_recv().is_ok() {}
        tick(started, iteration, "region router");
    }
    println!(
        "the router loop met answered={answered} refused={refused} accepted={accepted} \
         over {SIMULATION_ITERATIONS} requests"
    );
    assert!(
        answered > 0 && refused > 0,
        "the router loop met only one branch: answered={answered} refused={refused}"
    );
    // The third branch has to be met too. `answered > 0 && refused > 0` passes on
    // a router that refuses everything, which is the regression this loop is here
    // to see, and the assertion that stood in its place,
    // `accepted <= SIMULATION_ITERATIONS`, could not fail at all: `accepted` is
    // incremented at most once per iteration, so it is true by construction, as
    // is `accepted + refused == answered`. This one is not true by construction.
    // It fails when the draws stop reaching a method and a document the POST
    // handler answers, which is the shape the other loops' assertions use.
    assert!(
        accepted > 0,
        "the router loop met only refusals: accepted={accepted} of {SIMULATION_ITERATIONS}"
    );
    server.abort();
}

/// The most `children_seeds` entries that fit under `http.post-body` with the
/// smallest shape the reader stores: a handle that parses as a `u64` and an
/// empty seed string, 24 bytes plus the handle's digits each.
const SEED_ENTRIES: usize = 34_000;

/// A create body carrying `SEED_ENTRIES` seed entries, and the size of it.
fn seed_heavy_body(agent: Uuid, region: Uuid, session: Uuid) -> Vec<u8> {
    let mut seeds = String::from("[");
    for handle in 0..SEED_ENTRIES {
        if handle > 0 {
            seeds.push(',');
        }
        seeds.push_str(&format!("{{\"handle\":\"{handle}\",\"seed\":\"\"}}"));
    }
    seeds.push(']');
    format!(
        "{{\"agent_id\":\"{agent}\",\"destination_uuid\":\"{region}\",\"destination_name\":\"n\",\
         \"session_id\":\"{session}\",\"secure_session_id\":\"{session}\",\"circuit_code\":\"1\",\
         \"teleport_flags\":\"128\",\"child\":false,\"caps_path\":\"a1\",\
         \"start_pos\":\"<0, 0, 0>\",\"first_name\":\"F\",\"last_name\":\"L\",\
         \"children_seeds\":{seeds}}}"
    )
    .into_bytes()
}

/// The directed block the loop's odds are too thin to reach: a create body at
/// the `http.post-body` ceiling whose `children_seeds` array is full of
/// distinct handles.
///
/// `AgentCircuitData.UnpackAgentCircuitData` at Pin10 reads that array into a
/// `Dictionary<ulong, string>` and tests each handle with `ContainsKey`
/// (`AgentCircuitData.cs` 275-303), so the pin's read is one hash lookup per
/// entry. A 200 answered here proves the document parsed and the fields were
/// read — a refusal before that answers 400 — and the elapsed time is printed
/// for the record.
///
/// It does not prove the read is linear, and its name does not claim to: a whole
/// request inside the ten-second `OP_TIMEOUT` passes with the scan that this
/// item removed, which took 2.44 s on the same body. The linearity guard is
/// `the_seed_read_is_one_pass_over_the_array` in `src/simulation.rs`, which times
/// the read alone and holds it to a ratio of two sizes of the same array rather
/// than to an absolute time. A count of the duplicate tests the read makes used
/// to sit in front of it and was called the guard; it measured the shape of the
/// code rather than its work, and `docs/found/Q585.md` carries the two mutation
/// runs that showed it.
#[tokio::test]
async fn the_create_body_at_the_post_ceiling_is_answered() {
    let agent = Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0001);
    let region = Uuid::parse_str("11111111-1111-1111-1111-111111111111").unwrap();
    let session = Uuid::from_u128(2);
    let body = seed_heavy_body(agent, region, session);
    assert!(
        body.len() <= POST_BODY,
        "the seed body is {} bytes, past http.post-body",
        body.len()
    );
    let (sender, mut receiver) = dispatch_queue();
    let caps = CapsRegistry::new("http://127.0.0.1:9").unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let config = region_config(&base, region);
    let state = SimulationState::new(&config, caps, sender);
    let app = state.router();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .ok();
    });
    let client = reqwest::Client::builder()
        .timeout(OP_TIMEOUT)
        .build()
        .unwrap();
    let started = Instant::now();
    let response = timeout(
        client
            .post(format!("{base}/agent/{agent}/{region}/"))
            .body(body)
            .send(),
    )
    .await
    .unwrap();
    let elapsed = started.elapsed();
    let status = response.status();
    let text = response.text().await.unwrap();
    assert!(
        status == StatusCode::OK,
        "the create answered {status} with {text:?}, so the fields were not read"
    );
    println!("seed read of {SEED_ENTRIES} entries took {elapsed:?}");
    assert!(
        elapsed < OP_TIMEOUT,
        "reading {SEED_ENTRIES} seed entries took {elapsed:?}"
    );

    // One byte past the ceiling, on the same route and the same client. Above,
    // this test requires the body at the ceiling to be read and answered 200;
    // here the region refuses it with 413. The two together tie `POST_BODY` to
    // the cap the region enforces in both directions — a raised cap answers
    // something other than 413 here, a lowered one something other than 200
    // above — which the loops' own draws cannot do, because the method drawn
    // decides whether a body is read at all.
    let response = timeout(
        client
            .post(format!("{base}/agent/{agent}/{region}/"))
            .body(vec![b'x'; POST_BODY + 1])
            .send(),
    )
    .await
    .unwrap();
    assert_eq!(
        response.status(),
        StatusCode::PAYLOAD_TOO_LARGE,
        "a body one byte past http.post-body was not refused with 413"
    );
    while receiver.try_recv().is_ok() {}
    server.abort();
}

/// The neighbour connector against a loopback region that answers with a
/// fuzzed status and body, over every call a region makes to another.
#[tokio::test]
async fn the_neighbour_connector_survives_fuzzed_replies() {
    use std::sync::Mutex;
    struct Neighbour {
        rng: Mutex<Rng>,
    }
    impl Neighbour {
        fn answer(&self) -> Response {
            let mut rng = self.rng.lock().unwrap_or_else(|poison| poison.into_inner());
            let status = pick_copy(&mut rng, &[200_u16, 201, 204, 301, 400, 403, 404, 499, 500]);
            let body: Vec<u8> = match rng.below(6) {
                0 => b"true".to_vec(),
                1 => b"false".to_vec(),
                2 => br#"{"success":true,"reason":"","version":"SIMULATION/0.6"}"#.to_vec(),
                3 => br#"{"success":false,"reason":"no","service_session_id":"x"}"#.to_vec(),
                4 => chaos(&mut rng, 512).into_bytes(),
                _ => blob(&mut rng, 1024),
            };
            let code = StatusCode::from_u16(status).unwrap_or(StatusCode::OK);
            (code, body).into_response()
        }
    }

    let mut rng = Rng::new(0x0585_0000_0000_0008);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let neighbour = Arc::new(Neighbour {
        rng: Mutex::new(Rng::new(0x0585_0000_0000_0009)),
    });
    let serving = Arc::clone(&neighbour);
    let server = tokio::spawn(async move {
        let app = Router::new().fallback(move || {
            let serving = Arc::clone(&serving);
            async move { serving.answer() }
        });
        axum::serve(listener, app).await.ok();
    });
    let client = SimulationClient::new().unwrap();
    let destination = RegionEnd {
        server_uri: base.clone(),
        region_id: fuzz_uuid(&mut rng),
        name: chaos(&mut rng, 24),
        loc_x: rng.u32(),
        loc_y: rng.u32(),
    };
    let mut answered = 0usize;
    let mut refused = 0usize;

    for iteration in 0..CLIENT_ITERATIONS {
        let started = Instant::now();
        let query = AccessQuery {
            agent_id: fuzz_uuid(&mut rng),
            agent_home_uri: if rng.chance(2) {
                Some(fuzz_url(&mut rng))
            } else {
                None
            },
            via_teleport: rng.chance(2),
            position: [rng.f32(), rng.f32(), rng.f32()],
            features: (0..rng.small(8)).map(|_| fuzz_uuid(&mut rng)).collect(),
            context: TransferContext {
                inbound: rng.f32().abs(),
                outbound: rng.f32().abs(),
                wearables_count: rng.i32(),
            },
        };
        match timeout(client.query_access(&destination, &query)).await {
            Ok(outcome) => {
                answered += 1;
                assert!(outcome.reason.len() <= MAX_REPLY_BYTES);
                // `wearables_for` answers the legacy count, one more, or -1
                // for "every wearable"; nothing else. Until the answer
                // succeeds the outcome keeps the caller's own count.
                assert!(
                    !outcome.success
                        || outcome.wearables_count == -1
                        || outcome.wearables_count > 0
                );
            }
            Err(_) => refused += 1,
        }

        let mut circuit = Circuit {
            agent_id: fuzz_uuid(&mut rng),
            base_folder: fuzz_uuid(&mut rng),
            caps_path: chaos(&mut rng, 24),
            children_seeds: (0..rng.small(8))
                .map(|_| ChildSeed {
                    handle: rng.next(),
                    seed: chaos(&mut rng, 32),
                })
                .collect(),
            child: rng.chance(2),
            circuit_code: rng.u32(),
            first_name: chaos(&mut rng, 16),
            last_name: chaos(&mut rng, 16),
            inventory_folder: fuzz_uuid(&mut rng),
            secure_session_id: fuzz_uuid(&mut rng),
            session_id: fuzz_uuid(&mut rng),
            service_session_id: chaos(&mut rng, 16),
            start_pos: [rng.f32(), rng.f32(), rng.f32()],
            client_ip: chaos(&mut rng, 16),
            viewer: chaos(&mut rng, 16),
            channel: chaos(&mut rng, 16),
            mac: chaos(&mut rng, 16),
            id0: chaos(&mut rng, 16),
            far: rng.f32(),
            appearance: None,
            service_urls: vec![("Grid".to_string(), base.clone())],
        };
        let context = TransferContext::negotiated();
        match timeout(client.create_agent(
            None,
            Some(&destination),
            &mut circuit,
            rng.u32(),
            &context,
        ))
        .await
        {
            Ok(_) => answered += 1,
            Err(_) => refused += 1,
        }

        let data = AgentData {
            region_id: destination.region_id,
            circuit_code: rng.u32(),
            agent_id: circuit.agent_id,
            session_id: circuit.session_id,
            position: [rng.f32(), rng.f32(), rng.f32()],
            velocity: [rng.f32(), rng.f32(), rng.f32()],
            center: [rng.f32(), rng.f32(), rng.f32()],
            size: [rng.f32(), rng.f32(), rng.f32()],
            at_axis: [rng.f32(), rng.f32(), rng.f32()],
            left_axis: [rng.f32(), rng.f32(), rng.f32()],
            up_axis: [rng.f32(), rng.f32(), rng.f32()],
            wait_for_root: rng.chance(2),
            far: rng.f32(),
            throttles: blob(&mut rng, 64),
            locomotion_state: rng.u32(),
            head_rotation: [rng.f32(); 4],
            body_rotation: [rng.f32(); 4],
            control_flags: rng.u32(),
            viewer_ui_is_god: if rng.chance(2) {
                Some(rng.chance(2))
            } else {
                None
            },
            always_run: rng.chance(2),
            active_group_id: fuzz_uuid(&mut rng),
            active_group_name: chaos(&mut rng, 24),
            active_group_title: if rng.chance(2) {
                Some(chaos(&mut rng, 24))
            } else {
                None
            },
            animations: Vec::new(),
            agent_access: rng.u32(),
            default_animation: None,
            animation_state: None,
            motion_state: rng.i32(),
            appearance: None,
            sit_offset: [rng.f32(), rng.f32(), rng.f32()],
            children_seeds: Vec::new(),
            callback: if rng.chance(2) {
                Some(fuzz_url(&mut rng))
            } else {
                None
            },
        };
        match timeout(client.update_agent(&destination, &data, &context)).await {
            Ok(_) => answered += 1,
            Err(_) => refused += 1,
        }

        let post = ObjectPost {
            xml2: chaos(&mut rng, 256),
            extra: chaos(&mut rng, 128),
            modified: rng.chance(2),
            new_position: [rng.f32(), rng.f32(), rng.f32()],
            state: chaos(&mut rng, 64),
        };
        if timeout(client.create_object(&destination, fuzz_uuid(&mut rng), &post)).await {
            answered += 1;
        } else {
            refused += 1;
        }

        match timeout(client.close_agent(&destination, circuit.agent_id, &chaos(&mut rng, 32)))
            .await
        {
            Ok(()) => answered += 1,
            Err(_) => refused += 1,
        }
        // The three fields cannot exceed the spans they were drawn with, and that
        // is the bound this loop can state: the connector's estimate function is
        // private, so `region.cross-post-bytes` itself is tied by the published
        // figures below and not here. A post near that ceiling would make a
        // `false` answer the connector's refusal rather than the neighbour's, and
        // these draws stay under a thousand bytes against it.
        let drawn = post.xml2.len() + post.extra.len() + post.state.len();
        assert!(drawn <= 256 + 128 + 64, "the drawn post was {drawn} bytes");
        tick(started, iteration, "neighbour connector");
    }
    println!(
        "the connector loop met answered={answered} refused={refused} \
         over {CLIENT_ITERATIONS} rounds"
    );
    assert!(
        answered > 0 && refused > 0,
        "the connector loop met only one branch: answered={answered} refused={refused}"
    );
    server.abort();
}

/// Every UUID the loops draw comes from the generator, so a run is reproducible
/// from the seed it prints.
///
/// Two generators on one seed must answer the same UUIDs in the same order. A
/// single draw from the operating system among them breaks that equality with
/// probability 1 − 2⁻¹²² per pair, and one branch of [`fuzz_uuid`] took exactly
/// such a draw until this test existed: the loop still reported its bound, and
/// the seed the file named no longer reproduced the input that tripped it. The
/// other two assertions are what stop the first from passing on a function that
/// answers a constant — the draws must be varied, and the nil the first branch
/// answers must appear among them.
#[test]
fn every_fuzz_uuid_draws_come_from_the_seed() {
    const DRAWS: usize = 1_000;
    let seed = 0x0585_0000_0000_000bu64;
    let mut first = Rng::new(seed);
    let mut second = Rng::new(seed);
    let a: Vec<Uuid> = (0..DRAWS).map(|_| fuzz_uuid(&mut first)).collect();
    let b: Vec<Uuid> = (0..DRAWS).map(|_| fuzz_uuid(&mut second)).collect();
    assert_eq!(
        a, b,
        "two generators on one seed answered different UUIDs, so at least one \
         branch of fuzz_uuid draws from somewhere the seed does not reach"
    );
    let distinct: std::collections::BTreeSet<Uuid> = a.iter().copied().collect();
    assert!(
        distinct.len() * 2 > DRAWS,
        "the {DRAWS} draws produced only {} distinct UUIDs, so fuzz_uuid is near \
         constant and the equality above proves little",
        distinct.len()
    );
    assert!(
        a.contains(&Uuid::nil()),
        "not one of the {DRAWS} draws was the nil the first branch of fuzz_uuid \
         answers, so that branch is not being exercised"
    );
}

/// The figures `docs/LIMITS.md` publishes for the three modules these loops
/// fuzz, and the connector's object-post cap, written out here rather than read
/// from the modules under test. An import moves with a raised cap and the loop
/// that asserts it keeps passing; these do not, so raising a cap fails here as
/// well as in the loop that asserts it. `region.cross-post-bytes` is one of them,
/// against [`CROSS_POST_BYTES`]; `http.post-body` is not asserted here, because
/// the region's own cap is private and the router loop ties [`POST_BODY`] to it
/// behaviourally, requiring the body at the ceiling to be answered 200 and one
/// byte past it to be 413.
#[test]
fn the_published_figures_are_the_modules_own_caps() {
    use ferroan_region::{email, lsl_http, script_http, simulation_client};
    // `lsl-http.*`
    assert_eq!(15_000, lsl_http::URL_CAP, "lsl-http.urls");
    assert_eq!(4_096, lsl_http::REQUEST_CAP, "lsl-http.requests");
    assert_eq!(64, lsl_http::HEADER_COUNT_CAP, "lsl-http.header-count");
    assert_eq!(8_192, lsl_http::VALUE_BYTE_CAP, "lsl-http.value-bytes");
    assert_eq!(16_384, lsl_http::BODY_BYTE_CAP, "lsl-http.body-bytes");
    assert_eq!(253, lsl_http::HOST_BYTE_CAP, "lsl-http.host-bytes");
    assert_eq!(8_192, lsl_http::URL_BYTE_CAP, "lsl-http.url-bytes");
    assert_eq!(8_192, lsl_http::QUERY_BYTE_CAP, "lsl-http.query-bytes");
    // `script-http.*`
    assert_eq!(
        16_384,
        script_http::REQUEST_BYTE_DEFAULT,
        "script-http.request-bytes"
    );
    assert_eq!(8_192, script_http::URL_BYTE_CAP, "script-http.url-bytes");
    assert_eq!(
        64,
        script_http::HEADER_COUNT_CAP,
        "script-http.header-count"
    );
    assert_eq!(
        8_192,
        script_http::VALUE_BYTE_CAP,
        "script-http.value-bytes"
    );
    assert_eq!(64, script_http::PARAMETER_CAP, "script-http.parameters");
    assert_eq!(4_096, script_http::PENDING_CAP, "script-http.pending");
    assert_eq!(
        4_096,
        script_http::THROTTLE_KEY_CAP,
        "script-http.throttle-keys"
    );
    assert_eq!(
        256,
        script_http::FILTER_ENTRY_CAP,
        "script-http.filter-entries"
    );
    assert_eq!(253, script_http::HOST_BYTE_CAP, "script-http.host-bytes");
    // `email.*`
    assert_eq!(320, email::ADDRESS_CHAR_CAP, "email.address-chars");
    assert_eq!(
        4_096,
        email::MESSAGE_CHAR_DEFAULT,
        "email.message-chars default"
    );
    assert_eq!(256, email::MESSAGE_CHAR_MIN, "email.message-chars floor");
    assert_eq!(
        1_000_000,
        email::MESSAGE_CHAR_MAX,
        "email.message-chars ceiling"
    );
    assert_eq!(50, email::QUEUE_DEFAULT, "email.queue");
    assert_eq!(4_096, email::THROTTLE_KEY_CAP, "email.throttle-keys");
    assert_eq!(100_000, email::MAILBOX_CAP, "email.mailboxes");
    // `region.cross-post-bytes`, the one figure the loops do not reach: the
    // connector's estimate is private, so the cap it estimates against is the
    // public side of the same row and this ties the two.
    assert_eq!(
        CROSS_POST_BYTES,
        simulation_client::MAX_OBJECT_POST,
        "region.cross-post-bytes"
    );
}

// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Deterministic, bounded fuzz over the grid and estate targets (Q578).
//!
//! The targets are the merged Robust-facing code the fuzz-hardening brief
//! names: the regions store and its Null provider (`src/regions/`, Q29a) and
//! the estate and Experience connectors over Robust (`src/estate/`,
//! `src/experience/`, Q35). `POST /grid` (the GridService HTTP handler) is not
//! merged at this revision, so it is not a target here.
//!
//! Every input comes from a fixed seed and a pool of edge cases, the iteration
//! count is a constant, no test opens a network connection, and the whole file
//! runs in `cargo test` in seconds. The contract each loop holds is the one the
//! brief sets: no input panics, hangs, or grows an allocation or a loop past
//! its bound. An operation that goes through a store or the router and does not
//! answer within [`OP_TIMEOUT`] fails the test as a hang; a result past a
//! published bound fails it as an unbounded growth; anything else must be a
//! structured refusal. The two parser loops are synchronous and no async
//! timeout can interrupt one, so they carry the bound assertions and not the
//! wall-clock one.
//!
//! The database-backed paths run where the pin's store allows one without a
//! server: the estate connector on a copy of the committed SQLite
//! `EstateStore` fixture, and the Experience connector on an empty SQLite file
//! whose every store call refuses (the pin has an Experience store for MySQL
//! only, `ExperienceServerConnector` at Pin10), so the Experience loop
//! exercises the handler's parsing and dispatch and its failure document, not
//! the SQL. The regions loop runs the Null provider, which holds no database.
//! The MySQL regions and Experience stores are covered by the
//! environment-gated fixture replays (`regions_null.rs`,
//! `experience_service.rs`), not here.
//!
//! The reference is Tranquillity at the pin in `docs/REFERENCES.md`,
//! `7dbaf74dd6d4c520d31875b7e37a31fade29323a`. Five bounds are the ones these
//! loops hold: `regions.fields`, `regions.row-bytes`, `estate.list-rows`,
//! `estate.text-bytes` and `http.query-bytes`, each written out as a constant
//! here and crossed by a fuzzed input one row or one byte past the cap.
//! `http.query-bytes` is the one bound the product also publishes as a constant,
//! `MAX_QUERY_BYTES`, so the bodies are sized from the published figure and one
//! comparison asserts the two agree: a cap raised in the product fails that
//! comparison instead of moving the input with it. Three published bounds are
//! not crossed, and the record says so in each one's own row:
//! `regions.results` and `regions.null-regions`, which no fuzzed input grows to
//! 1,024 rows or 4,096 distinct ids and which `regions_null_bounds.rs` 66–78
//! and `src/regions/tests.rs` 679–703 refuse one past, and
//! `experience.list-rows`, which this file's pool refuses every store call
//! before it can reach.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use ferroan_db::{Backend, Pool};
use ferroan_http::{Field, FieldMap, MAX_QUERY_BYTES, build_xml_response};
use ferroan_services::estate::{EstateDataService, EstateSettings, EstateStore};
use ferroan_services::experience::{ExperienceInfo, ExperienceService, ExperienceStore};
use ferroan_services::regions::{
    NullRegionData, RegionData, RegionFlag, RegionStore, RegionStoreError,
};
use ferroan_services::{EstateHttp, ExperienceHttp};
use tower::ServiceExt;
use uuid::Uuid;

/// One operation's wall-clock bound. A SQLite read or an in-memory list walk
/// answers in microseconds; ten seconds is a hang, not a slow path.
const OP_TIMEOUT: Duration = Duration::from_secs(10);

/// Fixed iteration counts, so a run is reproducible and short.
const REGIONS_ITERATIONS: usize = 300;
const ESTATE_ITERATIONS: usize = 150;
const EXPERIENCE_ITERATIONS: usize = 300;
const FORM_ITERATIONS: usize = 1_000;

/// `regions.results` (`docs/LIMITS.md`), written out because the constant that
/// fills it is not public.
const REGIONS_RESULTS: usize = 1_024;
/// `regions.fields` (`docs/LIMITS.md`).
const REGIONS_FIELDS: usize = 64;
/// `regions.row-bytes` (`docs/LIMITS.md`).
const REGIONS_ROW_BYTES: usize = 16 * 1024;
/// `estate.list-rows` (`docs/LIMITS.md`); the estate module's own constant is
/// not reachable from here.
const ESTATE_LIST_ROWS: usize = 4_096;
/// `estate.text-bytes` (`docs/LIMITS.md`), the settings-cell cap; the two cases
/// below build one byte past it.
const ESTATE_TEXT_BYTES: usize = 255;
/// `http.query-bytes` (`docs/LIMITS.md`), 1 MiB. This bound does have a public
/// constant, `ferroan_http::MAX_QUERY_BYTES`, so the bodies below are built from
/// the published figure and a test compares the two: a cap raised in the product
/// moves the handler and not the input, and the comparison fails.
const QUERY_BYTES_PUBLISHED: usize = 1_048_576;

/// The largest reply the loops read. A reply is bounded by the data the store
/// holds, and the store holds what the write bounds allow; eight MiB is far
/// past any reply the fixture-sized databases in this file can produce, so a
/// reply that reaches it is a finding, not a slow path.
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
        if self.chance(2) {
            self.below(span.min(8) + 1)
        } else {
            self.below(span + 1)
        }
    }
}

/// Region names: the shapes the pin's searches and the column width make
/// interesting — empty, case and culture folds, LIKE metacharacters and
/// backslashes. The long names come from the random branch of `fuzz_name`,
/// which also builds the names at and across the 128 UTF-16 unit cut.
const NAMES: [&str; 18] = [
    "",
    "a",
    "Alpha Region",
    "alpha region",
    "ALPHA REGION",
    "İstanbul",
    "Étage",
    "🦊 Region",
    "%",
    "%%%",
    "_",
    "a\\b",
    "\\",
    " lead",
    "trail ",
    "Region Name",
    "0",
    "⁒",
];

/// LIKE patterns for `get_by_name`, including the odd-backslash and trailing
/// wildcard shapes `like_matcher` reads.
const PATTERNS: [&str; 16] = [
    "%",
    "%%",
    "%a%",
    "\\%",
    "\\\\",
    "%🦊%",
    "alpha%",
    "%REGION",
    "Alpha Region",
    "",
    "% %",
    "\\a\\b",
    "%\\",
    "a%b%c%d",
    "%_%",
    "%ı%",
];

/// `flags` cell values: the forms `flagged` reads and the ones the pin's
/// `Convert.ToInt32` throws on (TB268 / D161).
const FLAGS: [&str; 12] = [
    "0",
    "1",
    "2",
    "4",
    "8",
    "1024",
    "-1",
    " 4 ",
    "4 ",
    "abc",
    "",
    "99999999999999999999999",
];

/// Field keys: the nine reserved ones `MySQLRegionData.Store` removes, the
/// `flags` cell, identifiers SQLite and MySQL accept, and shapes they refuse.
const FIELD_KEYS: [&str; 18] = [
    "uuid",
    "ScopeID",
    "regionName",
    "posX",
    "posY",
    "sizeX",
    "sizeY",
    "locX",
    "locY",
    "flags",
    "serverURI",
    "regionDataURI",
    "access",
    "bad key",
    "semi;colon",
    "--",
    "",
    "ünïcode",
];

/// Estate form keys: the property names `EstateSettings(Dictionary)` sets,
/// plus `EstateBans` and `OP`.
const ESTATE_KEYS: [&str; 36] = [
    "EstateID",
    "EstateName",
    "AllowLandmark",
    "AllowParcelChanges",
    "AllowSetHome",
    "ParentEstateID",
    "BillableFactor",
    "PricePerMeter",
    "RedirectGridX",
    "RedirectGridY",
    "UseGlobalTime",
    "FixedSun",
    "SunPosition",
    "AllowVoice",
    "AllowDirectTeleport",
    "DenyAnonymous",
    "DenyIdentified",
    "DenyTransacted",
    "AbuseEmailToEstateOwner",
    "BlockDwell",
    "EstateSkipScripts",
    "ResetHomeOnTeleport",
    "TaxFree",
    "PublicAccess",
    "AbuseEmail",
    "EstateOwner",
    "DenyMinors",
    "AllowEnvironmentOverride",
    "EstateManagers",
    "EstateAccess",
    "EstateGroups",
    "AllowedExperiences",
    "KeyExperiences",
    "BlockedExperiences",
    "EstateBans",
    "OP",
];

/// Experience form keys.
const EXPERIENCE_KEYS: [&str; 25] = [
    "METHOD",
    "agent_id",
    "experience",
    "permission",
    "AGENT",
    "GROUP",
    "SEARCH",
    "public_id",
    "owner_id",
    "group_id",
    "name",
    "description",
    "logo",
    "marketplace",
    "slurl",
    "properties",
    "maturity",
    "EXPERIENCE",
    "ACTION",
    "KEY",
    "VALUE",
    "CHECK",
    "ORIGINAL",
    "START",
    "COUNT",
];

/// Experience method names, including one the handler does not know.
const EXPERIENCE_METHODS: [&str; 10] = [
    "getpermissions",
    "updatepermission",
    "getexperienceinfos",
    "getagentexperiences",
    "updateexperienceinfo",
    "findexperiences",
    "getgroupexperiences",
    "getexperiencesforgroups",
    "accesskvdatabase",
    "bogus",
];

/// `accesskvdatabase` actions, including one the handler answers empty.
const EXPERIENCE_ACTIONS: [&str; 9] = [
    "GET", "CREATE", "UPDATE", "DELETE", "COUNT", "GETKEYS", "SIZE", "bogus", "",
];

/// Text values for the string fields: the shapes the parsers and the XML
/// writer meet.
const TEXTS: [&str; 18] = [
    "",
    "x",
    "True",
    "FALSE",
    " true\u{0}",
    "+101",
    "-2147483648",
    "2147483648",
    "4294967295",
    "4294967296",
    "1e3",
    "0x10",
    "  ",
    "a,b,c",
    "66666666-6666-4666-8666-666666666666",
    "{66666666-6666-4666-8666-666666666666}",
    "urn:uuid:66666666-6666-4666-8666-666666666666",
    "🦊 & <>&",
];

/// UUID spellings: the ones OpenMetaverse `UUID.TryParse` accepts and the ones
/// it refuses (the pin's rules, as `parse_uuid` ports them).
const UUID_TEXTS: [&str; 12] = [
    "66666666-6666-4666-8666-666666666666",
    "00000000-0000-0000-0000-000000000000",
    "ffffffff-ffff-ffff-ffff-ffffffffffff",
    "66666666666646668666666666666666",
    " 66666666-6666-4666-8666-666666666666",
    "{66666666-6666-4666-8666-666666666666}",
    "urn:uuid:66666666-6666-4666-8666-666666666666",
    "66666666-6666-4666-8666-66666666666",
    "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz",
    "",
    "not a uuid",
    "66666666-6666-4666-8666-666666666666 ",
];

/// LitJson texts for `EstateBans`: the shapes `bans_from_json` reads.
const BANS_JSON: [&str; 10] = [
    "null",
    "",
    " ",
    "{}",
    "[]",
    "\"x\"",
    "{\"ban0\":{\"EstateID\":1,\"BannedUserID\":\"66666666-6666-4666-8666-666666666666\"}}",
    "{\"ban0\":{\"BanTime\":99999999999999999999}}",
    "{\"ban0\":{\"BannedUserID\":\"zz\"}}",
    "{\"ban0\":[],\"ban1\":null}",
];

/// Raw percent-escape texts for the chaos terms, which `url_decode` reads:
/// `%uXXXX` units, invalid escapes and a lone percent.
const CHAOS_ESCAPES: [&str; 10] = [
    "%u0041", "%u00e9", "%uZZZZ", "%uDEAD", "%uzzzz", "%25", "%", "%2", "%c4%a1", "%%u0041",
];

fn fuzz_uuid(rng: &mut Rng) -> Uuid {
    match rng.below(10) {
        0 => Uuid::nil(),
        1 => Uuid::from_u128(u128::MAX),
        2 => Uuid::from_u128(1),
        _ => Uuid::from_u128(u128::from(rng.next())),
    }
}

fn fuzz_name(rng: &mut Rng) -> String {
    if rng.chance(3) {
        return rng.pick(&NAMES).to_string();
    }
    // Random ASCII with the odd metacharacter, and a name at or across the
    // 128 UTF-16 unit cut now and then.
    let len = match rng.below(10) {
        0 => 127 + rng.small(3),
        _ => rng.small(200),
    };
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let byte = rng.next() as u8;
        out.push(match byte % 16 {
            0 => '%',
            1 => '_',
            2 => '\\',
            3 => ' ',
            4..=9 => (b'a' + byte % 26) as char,
            _ => (b'A' + byte % 26) as char,
        });
    }
    out
}

fn fuzz_pattern(rng: &mut Rng) -> String {
    if rng.chance(3) {
        return rng.pick(&PATTERNS).to_string();
    }
    let mut out = String::new();
    for _ in 0..rng.small(40) {
        out.push(match rng.next() % 8 {
            0 => '%',
            1 => '\\',
            2 => '_',
            _ => (b'a' + (rng.next() % 26) as u8) as char,
        });
    }
    out
}

/// A row's field map: reserved keys, `flags`, identifiers and refused shapes,
/// with values that cross the field-count and row-byte bounds often enough to
/// meet them. The fixed pool holds 18 keys, so distinct generated keys join it
/// now and then: without them the map can never pass the 64-field bound.
fn fuzz_fields(rng: &mut Rng) -> BTreeMap<String, Option<String>> {
    let mut data = BTreeMap::new();
    if rng.chance(4) {
        // One past the bound, so the branch always refuses: a map at exactly
        // the cap is inside it.
        let extra = REGIONS_FIELDS + 1 + rng.small(20);
        for index in 0..extra {
            let value = if rng.chance(8) {
                None
            } else {
                Some("v".repeat(1 + rng.small(8)))
            };
            data.insert(format!("field_{index}"), value);
        }
    }
    let count = if rng.chance(6) {
        rng.small(REGIONS_FIELDS + 8)
    } else {
        rng.small(12)
    };
    for _ in 0..count {
        let key = rng.pick(&FIELD_KEYS).to_string();
        let value = match rng.below(10) {
            0 => None,
            1 => Some(rng.pick(&FLAGS).to_string()),
            2 => Some(fuzz_name(rng)),
            3 if rng.chance(4) => {
                // A value past the row-byte bound on its own.
                Some("v".repeat(REGIONS_ROW_BYTES + rng.small(64)))
            }
            _ => Some(TEXTS[rng.below(TEXTS.len())].to_string()),
        };
        data.insert(key, value);
    }
    data
}

fn fuzz_row(rng: &mut Rng) -> Arc<RegionData> {
    let id = fuzz_uuid(rng);
    let scope = if rng.chance(2) {
        Uuid::nil()
    } else {
        fuzz_uuid(rng)
    };
    let name = fuzz_name(rng);
    let coords = match rng.below(8) {
        0 => (0, 0, 256, 256),
        1 => (i32::MIN, i32::MIN, i32::MIN, i32::MIN),
        2 => (i32::MAX, i32::MAX, i32::MAX, i32::MAX),
        3 => (4096, 4096, 256, 256),
        4 => (-1, -1, 0, 0),
        5 => (i32::MIN, i32::MAX, 1, 1),
        _ => (
            rng.next() as i32,
            rng.next() as i32,
            rng.next() as i32,
            rng.next() as i32,
        ),
    };
    Arc::new(RegionData::new(
        id,
        scope,
        name,
        coords.0,
        coords.1,
        coords.2,
        coords.3,
        fuzz_fields(rng),
    ))
}

/// Percent-encode every byte outside the unreserved set, so a generated value
/// survives `url_decode` as itself. `%` is encoded too, so no accidental
/// escape is born; the chaos paths emit raw bytes instead.
fn encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(text.len());
    for &byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

/// A random string over the byte range, which a lossy decode turns into
/// U+FFFD where the bytes are not UTF-8.
fn chaos_text(rng: &mut Rng, len: usize) -> String {
    let mut bytes = vec![0u8; len];
    for byte in &mut bytes {
        *byte = rng.next() as u8;
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// A form value for one key: type-appropriate most of the time, chaos the
/// rest.
fn fuzz_value(rng: &mut Rng, key: &str) -> String {
    if rng.chance(8) {
        let len = rng.small(64);
        return chaos_text(rng, len);
    }
    match key {
        "EstateID" | "ParentEstateID" => {
            if rng.chance(2) {
                rng.pick(&["1", "0", "101", "4294967295", "4294967296", "-1", ""])
                    .to_string()
            } else {
                rng.next().to_string()
            }
        }
        "PricePerMeter" | "RedirectGridX" | "RedirectGridY" | "properties" | "maturity" => {
            TEXTS[rng.below(TEXTS.len())].to_string()
        }
        "BillableFactor" | "SunPosition" => {
            if rng.chance(2) {
                rng.pick(&["0", "1.5", "-2.25", "1e40", "nan", "inf"])
                    .to_string()
            } else {
                format!("{}", rng.next() as f64 / 1000.0)
            }
        }
        "AllowLandmark"
        | "AllowParcelChanges"
        | "AllowSetHome"
        | "UseGlobalTime"
        | "FixedSun"
        | "AllowVoice"
        | "AllowDirectTeleport"
        | "DenyAnonymous"
        | "DenyIdentified"
        | "DenyTransacted"
        | "AbuseEmailToEstateOwner"
        | "BlockDwell"
        | "EstateSkipScripts"
        | "ResetHomeOnTeleport"
        | "TaxFree"
        | "PublicAccess"
        | "DenyMinors"
        | "AllowEnvironmentOverride"
        | "permission"
        | "CHECK" => {
            if rng.chance(2) {
                rng.pick(&[
                    "True", "False", "true", "false", "TRUE", "FALSE", "yes", "1", "",
                ])
                .to_string()
            } else {
                TEXTS[rng.below(TEXTS.len())].to_string()
            }
        }
        "EstateOwner" | "agent_id" | "experience" | "EXPERIENCE" | "AGENT" | "GROUP"
        | "public_id" | "owner_id" | "group_id" | "logo" => {
            if rng.chance(2) {
                rng.pick(&UUID_TEXTS).to_string()
            } else {
                fuzz_uuid(rng).to_string()
            }
        }
        "EstateManagers" | "EstateAccess" | "EstateGroups" | "AllowedExperiences"
        | "KeyExperiences" | "BlockedExperiences" => {
            // Id lists, at and past the 4,096 element bound.
            let count = if rng.chance(8) {
                ESTATE_LIST_ROWS + rng.small(4)
            } else {
                rng.small(6)
            };
            (0..count)
                .map(|_| rng.pick(&UUID_TEXTS).to_string())
                .collect::<Vec<_>>()
                .join(",")
        }
        "EstateBans" => {
            if rng.chance(2) {
                rng.pick(&BANS_JSON).to_string()
            } else {
                // A bans document at and past the bound.
                let count = if rng.chance(8) {
                    ESTATE_LIST_ROWS + 1
                } else {
                    rng.small(4)
                };
                let mut out = String::from("{");
                for index in 0..count {
                    if index > 0 {
                        out.push(',');
                    }
                    out.push_str(&format!(
                        "\"ban{index}\":{{\"EstateID\":1,\"BanTime\":{},\"BannedUserID\":\"66666666-6666-4666-8666-666666666666\"}}",
                        rng.next() % 1000
                    ));
                }
                out.push('}');
                out
            }
        }
        "EstateName" | "AbuseEmail" | "name" | "description" | "marketplace" | "slurl"
        | "SEARCH" | "KEY" | "VALUE" | "ORIGINAL" => {
            if rng.chance(6) {
                // Past the 255 byte settings-cell bound, or near it.
                let len = if rng.chance(4) {
                    254 + rng.small(8)
                } else {
                    rng.small(120)
                };
                chaos_text(rng, len)
            } else {
                TEXTS[rng.below(TEXTS.len())].to_string()
            }
        }
        "START" | "COUNT" => {
            if rng.chance(2) {
                rng.pick(&[
                    "0",
                    "1",
                    "-1",
                    "2147483647",
                    "-2147483648",
                    "2147483648",
                    "abc",
                    "",
                ])
                .to_string()
            } else {
                (rng.next() % 5_000_000).to_string()
            }
        }
        "OP" => rng.pick(&["STORE", "LINK", "store", ""]).to_string(),
        "METHOD" => rng.pick(&EXPERIENCE_METHODS).to_string(),
        "ACTION" => rng.pick(&EXPERIENCE_ACTIONS).to_string(),
        _ => TEXTS[rng.below(TEXTS.len())].to_string(),
    }
}

/// A `key=value` form term, percent-encoded, or a raw chaos term.
fn fuzz_term(rng: &mut Rng, key: &str) -> String {
    let value = fuzz_value(rng, key);
    if rng.chance(10) {
        // Chaos: raw bytes, a missing '=', an empty name, a stray '&', and the
        // raw percent escapes `url_decode` reads.
        match rng.below(6) {
            0 => {
                let left = rng.small(16);
                let right = rng.small(16);
                format!("{}={}", chaos_text(rng, left), chaos_text(rng, right))
            }
            1 => format!("={}{}", chaos_text(rng, 4), chaos_text(rng, 4)),
            2 => encode(key),
            3 => {
                let len = rng.small(8);
                format!("{}{}", encode(key), chaos_text(rng, len))
            }
            4 => format!("{}={}", encode(key), rng.pick(&CHAOS_ESCAPES)),
            _ => format!("{}&={}", encode(key), encode(&value)),
        }
    } else {
        format!("{}={}", encode(key), encode(&value))
    }
}

/// An estate or Experience POST body.
fn fuzz_body(rng: &mut Rng, keys: &[&str]) -> Vec<u8> {
    let mut out = String::new();
    if rng.chance(16) {
        // A UTF-8 byte order mark, which the handlers strip.
        out.push('\u{feff}');
    }
    let count = if rng.chance(8) {
        rng.small(40)
    } else {
        rng.small(10)
    };
    for _ in 0..count {
        if !out.is_empty() {
            out.push('&');
        }
        let key = *rng.pick(keys);
        out.push_str(&fuzz_term(rng, key));
    }
    if rng.chance(20) {
        // A body at or past the 1 MiB query bound, built from a few large
        // terms: the parser decodes every term it walks, so a fill of small
        // terms pays its allocations tens of thousands of times over for the
        // same bytes.
        let filler = "f".repeat(96 * 1024);
        let target = if rng.chance(2) {
            QUERY_BYTES_PUBLISHED + rng.small(512)
        } else {
            QUERY_BYTES_PUBLISHED - 128 * 1024 - rng.small(128 * 1024)
        };
        while out.len() < target {
            if !out.is_empty() {
                out.push('&');
            }
            let key = *rng.pick(keys);
            out.push_str(&encode(key));
            out.push('=');
            out.push_str(&filler);
        }
    }
    out.into_bytes()
}

/// A GET query string over a URI-safe alphabet with short values: the chaos
/// bytes live in the POST bodies, where no URI parser sees them, and a real
/// request line is bounded by the server's own URI cap.
fn fuzz_query(rng: &mut Rng, keys: &[&str]) -> String {
    let mut out = String::new();
    let count = rng.small(6);
    for _ in 0..count {
        if !out.is_empty() {
            out.push('&');
        }
        let key = rng.pick(keys);
        let value = match rng.below(4) {
            0 => rng.pick(&UUID_TEXTS).to_string(),
            1 => TEXTS[rng.below(TEXTS.len())].to_string(),
            2 => (rng.next() % 100_000).to_string(),
            _ => rng.pick(&EXPERIENCE_METHODS).to_string(),
        };
        out.push_str(&encode(key));
        out.push('=');
        out.push_str(&encode(&value));
    }
    if rng.chance(10) {
        // A repeated name, a flag without '=', and an empty value.
        out.push_str("&name=&name=x&flag");
    }
    out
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

/// The bound an operation must land on: a structured limit refusal naming a
/// published id, or a result inside the bound.
fn assert_regions_result<T>(
    result: Result<T, RegionStoreError>,
    id_allow: &[&'static str],
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(RegionStoreError::Limit(limit)) => {
            assert!(
                id_allow.contains(&limit.id),
                "a limit refusal named {}: the published ids are {:?}",
                limit.id,
                id_allow
            );
            assert!(
                limit.observed > limit.maximum,
                "a limit refusal reported observed {} past maximum {}",
                limit.observed,
                limit.maximum
            );
            None
        }
        Err(other) => {
            panic!("the regions store answered {other:?}, which is not a result or a limit")
        }
    }
}

// ---------------------------------------------------------------------------
// The regions store and the Null provider
// ---------------------------------------------------------------------------

/// The Null provider under fuzzed rows and patterns. One function on purpose:
/// the flag lists read the process-wide `Instance`, so the local-instance pass
/// (which must see no process instance) and the shared pass cannot share a
/// test with anything else that touches the provider in this binary.
#[tokio::test]
async fn the_null_regions_provider_survives_fuzzed_rows_and_patterns() {
    let mut rng = Rng::new(0x0578_0000_0000_0123);
    let store = NullRegionData::local();
    let mut live: Vec<Arc<RegionData>> = Vec::new();
    // What the loop actually reached, so a pass that only ever met one branch
    // does not read as coverage of both.
    let mut stores_ok = 0;
    let mut field_refusals = 0;
    let mut byte_refusals = 0;
    let mut name_matches = 0;
    let mut specific_hits = 0;
    let mut deletes = 0;

    for _ in 0..REGIONS_ITERATIONS {
        let row = fuzz_row(&mut rng);
        let result = timeout(store.store(Arc::clone(&row))).await;
        match &result {
            Ok(true) => stores_ok += 1,
            Err(RegionStoreError::Limit(limit)) if limit.id == "regions.fields" => {
                field_refusals += 1
            }
            Err(RegionStoreError::Limit(limit)) if limit.id == "regions.row-bytes" => {
                byte_refusals += 1
            }
            other => panic!("an unexpected store answer: {other:?}"),
        }
        let stored = assert_regions_result(result, &["regions.fields", "regions.row-bytes"]);
        if stored == Some(true) {
            // The row is retrievable under its id, with the name it was stored
            // under: the Null provider keeps the caller's object.
            let found = assert_regions_result(
                timeout(store.get_by_id(row.region_id(), row.scope_id())).await,
                &[],
            );
            match found {
                Some(Some(found)) => {
                    assert_eq!(found.region_id(), row.region_id());
                    assert_eq!(found.region_name(), row.region_name());
                    live.push(Arc::clone(&found));
                }
                other => panic!("a stored row is not retrievable by its id: {other:?}"),
            }
        }

        // A name search: the pattern is bounded, the answer counts matches.
        let pattern = fuzz_pattern(&mut rng);
        if let Some(Some(matches)) = assert_regions_result(
            timeout(store.get_by_name(&pattern, Uuid::nil())).await,
            &["regions.row-bytes", "regions.results"],
        ) {
            assert!(
                matches.len() <= REGIONS_RESULTS,
                "a name search answered {} rows past regions.results",
                matches.len()
            );
            name_matches += 1;
        }

        // The equality search and the two position searches.
        let name = fuzz_name(&mut rng);
        let specific = assert_regions_result(
            timeout(store.get_specific(&name, Uuid::nil())).await,
            &["regions.row-bytes"],
        );
        if let Some(Some(row)) = specific {
            assert_eq!(row.region_name().to_lowercase(), name.to_lowercase());
            specific_hits += 1;
        }
        let (x, y) = (rng.next() as i32, rng.next() as i32);
        let _ = assert_regions_result(timeout(store.get_at(x, y, Uuid::nil())).await, &[]);
        let (start_x, start_y, end_x, end_y) = (
            rng.next() as i32,
            rng.next() as i32,
            rng.next() as i32,
            rng.next() as i32,
        );
        let range = assert_regions_result(
            timeout(store.get_range(start_x, start_y, end_x, end_y, Uuid::nil())).await,
            &["regions.results"],
        );
        if let Some(range) = range {
            assert!(
                range.len() <= REGIONS_RESULTS,
                "a box search answered {} rows past regions.results",
                range.len()
            );
        }

        // A local instance hands its flag lists to the process instance, and
        // there is none yet in this pass: the pin's NullReferenceException.
        assert!(matches!(
            timeout(store.get_flagged(RegionFlag::RegionOnline, Uuid::nil())).await,
            Err(RegionStoreError::NoNullInstance)
        ));

        // Delete: a row that was there answers true and is gone.
        if rng.chance(2) && !live.is_empty() {
            let victim = live.remove(rng.below(live.len()));
            let deleted = timeout(store.delete(victim.region_id()))
                .await
                .unwrap_or(true);
            if deleted {
                deletes += 1;
                let after = timeout(store.get_by_id(victim.region_id(), Uuid::nil())).await;
                assert!(
                    after.unwrap().is_none(),
                    "a deleted region is still retrievable"
                );
            }
        }
    }
    assert!(stores_ok > 0, "no fuzzed row was ever stored");
    assert!(
        field_refusals > 0,
        "no row ever passed the regions.fields bound"
    );
    assert!(
        byte_refusals > 0,
        "no row ever passed the regions.row-bytes bound"
    );
    assert!(name_matches > 0, "no name search ever matched");
    assert!(specific_hits > 0, "no equality search ever matched");
    assert!(deletes > 0, "no delete ever removed a row");

    // The name-pattern bound, directed: the loop's patterns are short, and the
    // bound is on the pattern itself, one byte each side of the cap. The at-cap
    // pattern must answer, and a refusal there would be an off-by-one that
    // refuses the cap itself; the Null provider answers null when nothing
    // matches, which is the pin's answer at `NullRegionData.cs` 131–134.
    let exact = "p".repeat(REGIONS_ROW_BYTES);
    match timeout(store.get_by_name(&exact, Uuid::nil())).await {
        Ok(Some(matches)) => assert!(
            matches.len() <= REGIONS_RESULTS,
            "a pattern at the bound answered {} rows past regions.results",
            matches.len()
        ),
        Ok(None) => {}
        Err(other) => panic!("a pattern at the bound was refused: {other:?}"),
    }
    let over = "p".repeat(REGIONS_ROW_BYTES + 1);
    match timeout(store.get_by_name(&over, Uuid::nil())).await {
        Err(RegionStoreError::Limit(limit)) => {
            assert_eq!(limit.id, "regions.row-bytes");
            assert_eq!(limit.maximum, REGIONS_ROW_BYTES);
            assert_eq!(limit.observed, REGIONS_ROW_BYTES + 1);
        }
        other => panic!("a pattern one byte past the bound was not refused: {other:?}"),
    }

    // The shared pass: the process instance, the five flag lists, and the
    // searches over rows the same loop stored.
    let shared = NullRegionData::shared();
    let mut shared_stores_ok = 0;
    let mut flag_matches = 0;
    for _ in 0..REGIONS_ITERATIONS {
        let row = fuzz_row(&mut rng);
        // Half the rows carry a `flags` cell in one of the forms the lists read.
        if rng.chance(2) {
            row.fields()
                .data
                .insert("flags".to_owned(), Some(rng.pick(&FLAGS).to_string()));
        }
        let result = timeout(shared.store(Arc::clone(&row))).await;
        match &result {
            Ok(true) => shared_stores_ok += 1,
            Err(RegionStoreError::Limit(limit))
                if limit.id == "regions.fields" || limit.id == "regions.row-bytes" => {}
            other => panic!("an unexpected shared store answer: {other:?}"),
        }
        let _ = assert_regions_result(result, &["regions.fields", "regions.row-bytes"]);

        for flag in [
            RegionFlag::DefaultRegion,
            RegionFlag::FallbackRegion,
            RegionFlag::RegionOnline,
            RegionFlag::Hyperlink,
            RegionFlag::DefaultHgRegion,
        ] {
            if let Some(list) = assert_regions_result(
                timeout(shared.get_flagged(flag, Uuid::nil())).await,
                &["regions.results"],
            ) {
                assert!(
                    list.len() <= REGIONS_RESULTS,
                    "a flag list answered {} rows past regions.results",
                    list.len()
                );
                if !list.is_empty() {
                    flag_matches += 1;
                }
                for found in &list {
                    // Every answer really carries the flag, read the way
                    // `flagged` reads it.
                    let bits = found
                        .fields()
                        .data
                        .get("flags")
                        .and_then(|value| value.as_deref())
                        .and_then(|value| value.trim().parse::<i64>().ok())
                        .unwrap_or(0);
                    assert_ne!(bits & i64::from(flag.as_bits()), 0);
                }
            }
        }

        if let Some(Some(matches)) = assert_regions_result(
            timeout(shared.get_by_name(&fuzz_pattern(&mut rng), Uuid::nil())).await,
            &["regions.row-bytes", "regions.results"],
        ) {
            assert!(matches.len() <= REGIONS_RESULTS);
        }
        let range = assert_regions_result(
            timeout(shared.get_range(0, 0, i32::MAX, i32::MAX, Uuid::nil())).await,
            &["regions.results"],
        );
        if let Some(range) = range {
            assert!(range.len() <= REGIONS_RESULTS);
        }
    }
    assert!(shared_stores_ok > 0, "the shared pass never stored a row");
    assert!(
        flag_matches > 0,
        "no flag list ever matched in the shared pass"
    );
    eprintln!(
        "regions fuzz: {stores_ok} stored, {field_refusals} field refusals, \
         {byte_refusals} byte refusals, {name_matches} name matches, \
         {specific_hits} equality hits, {deletes} deletes; shared: \
         {shared_stores_ok} stored, {flag_matches} flag-list matches"
    );
}

// ---------------------------------------------------------------------------
// The estate connector over Robust
// ---------------------------------------------------------------------------

/// The estate tables the fuzz writes into, cleared for a deterministic start.
const ESTATE_TABLES: [&str; 9] = [
    "estate_settings",
    "estate_map",
    "estateban",
    "estate_managers",
    "estate_users",
    "estate_groups",
    "estate_allowed_experiences",
    "estate_key_experiences",
    "estate_blocked_experiences",
];

/// Open a copy of the committed SQLite `EstateStore` fixture, with the estate
/// tables cleared. The migrations row stays, which `Pool::open` requires.
async fn estate_pool() -> (Pool, ferroan_testkit::TempDir) {
    let dir = ferroan_testkit::TempDir::new("ferroan-q578-estate");
    let path = dir.path().join("EstateStore.db");
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite/EstateStore.db");
    std::fs::copy(&source, &path).unwrap();
    let pool = timeout(ferroan_db::open_sqlite_file(&path, &["EstateStore"]))
        .await
        .unwrap();
    for table in ESTATE_TABLES {
        timeout(sqlx::query(&format!("DELETE FROM {table}")).execute(pool.sqlite().unwrap()))
            .await
            .unwrap();
    }
    (pool, dir)
}

/// Send one request and require the answer the handlers can give: a status in
/// the set, a readable body within the reply bound, and the empty body the
/// thrown and payload-too-large paths answer with.
async fn check_estate_response(router: &Router, request: Request<Body>) -> StatusCode {
    // `timeout` fails the test as a hang when the request does not answer.
    let response = timeout(router.clone().oneshot(request)).await.unwrap();
    let status = response.status();
    assert!(
        [
            StatusCode::OK,
            StatusCode::NOT_FOUND,
            StatusCode::PAYLOAD_TOO_LARGE,
            StatusCode::INTERNAL_SERVER_ERROR
        ]
        .contains(&status),
        "an estate request answered {status}"
    );
    let bytes = timeout(to_bytes(response.into_body(), MAX_REPLY_BYTES))
        .await
        .unwrap_or_else(|error| panic!("an estate reply could not be read: {error}"));
    match status {
        StatusCode::OK | StatusCode::NOT_FOUND => {
            assert!(
                bytes.starts_with(b"<?xml"),
                "a {} estate reply does not start with the XML declaration: {:?}",
                status,
                &bytes[..bytes.len().min(64)]
            );
        }
        _ => assert!(
            bytes.is_empty(),
            "a {status} estate reply carried {} bytes",
            bytes.len()
        ),
    }
    status
}

/// The estate connector's `GET` and `POST /estates` under fuzzed paths,
/// queries and bodies, over the SQLite store.
#[tokio::test]
async fn the_estate_http_survives_fuzzed_requests() {
    let (pool, dir) = estate_pool().await;
    // A handle of the same pool for the one write the fuzz cannot make through
    // the service: the read-side text bound needs a cell past the cap.
    let direct = pool.sqlite().cloned().expect("a SQLite pool");
    let http = EstateHttp::new(EstateDataService::new(EstateStore::new(pool)), false);
    let router = http.clone().into_router();
    let mut rng = Rng::new(0x0578_0000_0000_0456);
    // The answer counts, so a loop that only ever refused would not pass as
    // coverage: the fuzz must reach the 200 and 404 answers too.
    let mut counts = [0usize; 4];

    for _ in 0..ESTATE_ITERATIONS {
        // The path picks the resource; the query and the body feed it.
        let path = match rng.below(8) {
            0 => String::from("/estates"),
            1 => String::from("/estates/"),
            2 => String::from("/estates/estate"),
            3 => String::from("/estates/regions"),
            4 => String::from("/estates/bogus"),
            _ => {
                let key = *rng.pick(&ESTATE_KEYS);
                let mut path = String::from("/estates/");
                path.push_str(&encode(key));
                path
            }
        };
        let query = fuzz_query(
            &mut rng,
            &["name", "owner", "eid", "region", "create", "OP"],
        );
        let uri = if query.is_empty() {
            path
        } else {
            format!("{path}?{query}")
        };
        let method = if rng.chance(2) { "GET" } else { "POST" };
        let body = if method == "POST" {
            fuzz_body(&mut rng, &ESTATE_KEYS)
        } else {
            Vec::new()
        };
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .body(Body::from(body))
            .unwrap();
        let status = check_estate_response(&router, request).await;
        let slot = match status {
            StatusCode::OK => 0,
            StatusCode::NOT_FOUND => 1,
            StatusCode::PAYLOAD_TOO_LARGE => 2,
            _ => 3,
        };
        counts[slot] += 1;
    }
    eprintln!(
        "estate fuzz: {} ok, {} not found, {} too large, {} thrown",
        counts[0], counts[1], counts[2], counts[3]
    );
    assert!(
        counts[0] > 0,
        "no fuzzed estate request reached the 200 answer; the loop proves nothing"
    );
    assert!(
        counts[1] > 0,
        "no fuzzed estate request reached the 404 answer; the loop proves nothing"
    );

    // The thrown path, directed: the loop's odds of a form the constructor
    // refuses are thin, and the 500 is an answer the fuzz must survive too.
    let long_name = "n".repeat(ESTATE_TEXT_BYTES + 1);
    let long_list = vec![UUID_TEXTS[0]; ESTATE_LIST_ROWS + 1].join(",");
    let thrown: [String; 6] = [
        "OP=STORE&AllowLandmark=yes".to_string(),
        "OP=STORE&EstateOwner=not-a-uuid".to_string(),
        "OP=STORE&EstateID=4294967296".to_string(),
        format!("OP=STORE&EstateName={long_name}"),
        format!("OP=STORE&EstateManagers={long_list}"),
        "OP=STORE&EstateBans=null".to_string(),
    ];
    for body in thrown {
        let request = Request::builder()
            .method("POST")
            .uri("/estates/estate")
            .body(Body::from(body))
            .unwrap();
        assert_eq!(
            check_estate_response(&router, request).await,
            StatusCode::INTERNAL_SERVER_ERROR,
            "a form the constructor refuses did not answer the thrown 500"
        );
    }
    // A bans document LitJson rejects leaves the bans empty and the rest of
    // the form set, which is the pin's constructor's answer and this one's.
    let request = Request::builder()
        .method("POST")
        .uri("/estates/estate")
        .body(Body::from("OP=STORE&EstateBans=[]"))
        .unwrap();
    assert_eq!(
        check_estate_response(&router, request).await,
        StatusCode::OK,
        "a rejected bans document refused the whole form"
    );

    // The body bound: one byte past a MiB is refused, one byte under is not.
    let under = vec![b'a'; QUERY_BYTES_PUBLISHED - 1];
    let request = Request::builder()
        .method("POST")
        .uri("/estates/estate")
        .body(Body::from(under))
        .unwrap();
    let status = check_estate_response(&router, request).await;
    assert_ne!(
        status,
        StatusCode::PAYLOAD_TOO_LARGE,
        "a body one byte under the bound was refused as too large"
    );
    let over = vec![b'a'; QUERY_BYTES_PUBLISHED + 1];
    let request = Request::builder()
        .method("POST")
        .uri("/estates/estate")
        .body(Body::from(over))
        .unwrap();
    assert_eq!(
        check_estate_response(&router, request).await,
        StatusCode::PAYLOAD_TOO_LARGE,
        "a body one byte past the bound was not refused"
    );

    // A store then a read-back: the round trip the loops only ever fuzz,
    // asserted once so the fuzz cannot pass against a handler that refuses
    // everything. SQLite's settings write updates a row, so the estate is
    // created the way the pin creates one, through a region load.
    let region = Uuid::from_u128(0x0578_0000_0000_00e0_0578);
    let mut es = timeout(http.service().load_by_region(region, true))
        .await
        .unwrap()
        .expect("a created estate");
    es.estate_name = "Fuzz Estate".to_string();
    timeout(http.service().store_settings(&es)).await.unwrap();
    let request = Request::builder()
        .method("GET")
        .uri("/estates/?name=Fuzz%20Estate")
        .body(Body::empty())
        .unwrap();
    let response = timeout(router.clone().oneshot(request)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let bytes = timeout(to_bytes(response.into_body(), MAX_REPLY_BYTES))
        .await
        .unwrap();
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains("<estate0>"),
        "the stored estate is not listed: {text}"
    );

    // A body carrying bytes that are not UTF-8. The fuzz asserts the
    // structural contract for one and nothing more: the handler answers 200,
    // the estate is stored, the write took effect, and both halves of the name
    // survive a read-back, so the body was neither refused, nor fatal, nor cut
    // at the bad byte. It does not claim which character replaced them, because
    // no committed capture can: the pin builds the body's text with a
    // `StreamReader` (`EstateDataRobustConnector.cs` 281-282), and no pin-built
    // oracle can post bytes that are not UTF-8 — `tools/estate-experience-oracle/Steps.cs`
    // 24 sends every body as a string in `Encoding.UTF8` — while D13 bars a C#
    // probe outside `tools/*-oracle`.
    // The fixture's bytes that are not UTF-8, built at runtime so the check
    // below reads the value and not a literal rustc can see through: 0xC3 0x28
    // is a truncated two-byte sequence, and neither 0xFF nor a bare 0x80 can
    // start a valid one. A literal passed straight to `str::from_utf8` would
    // warn `invalid_from_utf8`, and `-D warnings` turns that into a failure.
    let mut broken = b"Fuzz".to_vec();
    broken.extend_from_slice(&[0xc3, b'(', 0xff, 0x80]);
    broken.extend_from_slice(b"Estate");
    assert!(
        std::str::from_utf8(&broken).is_err(),
        "the fixture body carried no invalid UTF-8"
    );
    let mut body = format!("OP=STORE&EstateID={}&EstateName=", es.estate_id).into_bytes();
    body.extend_from_slice(&broken);
    let request = Request::builder()
        .method("POST")
        .uri("/estates/estate")
        .body(Body::from(body))
        .unwrap();
    assert_eq!(
        check_estate_response(&router, request).await,
        StatusCode::OK,
        "a body carrying bytes that are not UTF-8 was refused"
    );
    let request = Request::builder()
        .method("GET")
        .uri(format!("/estates/estate?eid={}", es.estate_id))
        .body(Body::empty())
        .unwrap();
    let response = timeout(router.clone().oneshot(request)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let read_back = timeout(to_bytes(response.into_body(), MAX_REPLY_BYTES))
        .await
        .unwrap();
    // The name element and not the whole document: every key of the estate's
    // map starts with "Estate", so a substring of the reply is there whatever
    // the stored name is, and proves nothing about it.
    let read_text = String::from_utf8_lossy(&read_back);
    let stored_name = read_text
        .split("<EstateName>")
        .nth(1)
        .and_then(|rest| rest.split("</EstateName>").next())
        .unwrap_or_default();
    assert!(
        stored_name.starts_with("Fuzz"),
        "the stored name does not start where the body did: {stored_name:?}"
    );
    assert!(
        stored_name.ends_with("Estate"),
        "the stored name does not end where the body did: {stored_name:?}"
    );
    assert_ne!(
        stored_name, "Fuzz Estate",
        "the write did not take effect and the round trip's name is stored"
    );

    // The settings-text bound on the read side, directed: every write the fuzz
    // makes is bounded, so a cell past the cap can only come from behind the
    // service's back, which is what the read's measure query is for.
    let oversize_name = "L".repeat(ESTATE_TEXT_BYTES + 1);
    timeout(
        sqlx::query("update estate_settings set EstateName = ?1 where EstateID = ?2")
            .bind(&oversize_name)
            .bind(es.estate_id.to_string())
            .execute(&direct),
    )
    .await
    .unwrap();
    let request = Request::builder()
        .method("GET")
        .uri(format!("/estates/estate?eid={}", es.estate_id))
        .body(Body::empty())
        .unwrap();
    assert_eq!(
        check_estate_response(&router, request).await,
        StatusCode::INTERNAL_SERVER_ERROR,
        "a settings cell past estate.text-bytes was read back"
    );

    // The direct handle and the service's pool both close before the folder
    // check, as docs/TESTING.md's scratch-space rules require.
    drop(direct);
    timeout(http.closer().close()).await;
    dir.assert_removed();
}

// ---------------------------------------------------------------------------
// The Experience connector over Robust
// ---------------------------------------------------------------------------

/// The Experience handler's failure document, which every store refusal
/// answers with. The pin builds it in `FailureResult()`
/// (`ExperienceServerPostHandler.cs` 428-445) and writes it with
/// `Util.DocToBytes` (`Util.cs` 791-799, indented formatting), the spelling
/// `fixtures/griduser/service.json` captured at that pin and the one this
/// crate's grid-user wire module publishes.
const EXPERIENCE_FAILURE: &[u8] =
    b"<?xml version=\"1.0\"?>\n<ServerResponse>\n  <result>Failure</result>\n</ServerResponse>";

/// The Experience connector's `POST /experience` under fuzzed bodies. The
/// store is MySQL only at the pin, so this runs the handler over a pool that
/// refuses every store call: the parsing, the dispatch and the failure
/// document, which is the whole of what the connector answers without a
/// MySQL server.
#[tokio::test]
async fn the_experience_http_survives_fuzzed_bodies() {
    let dir = ferroan_testkit::TempDir::new("ferroan-q578-experience");
    let path = dir.path().join("empty.db");
    // A zero-byte file is an empty SQLite database; the store never reaches
    // it, because `ExperienceStore` is MySQL only and refuses before any SQL.
    std::fs::write(&path, []).unwrap();
    let pool = timeout(Pool::connect(
        Backend::Sqlite,
        &format!("Data Source={};Version=3", path.display()),
    ))
    .await
    .unwrap();
    let http = ExperienceHttp::new(ExperienceService::new(ExperienceStore::new(pool)), false);
    let closer = http.closer();
    let router = http.into_router();
    let mut rng = Rng::new(0x0578_0000_0000_0789);
    let mut answered = 0;
    let mut refused = 0;

    for _ in 0..EXPERIENCE_ITERATIONS {
        let mut body = fuzz_body(&mut rng, &EXPERIENCE_KEYS);
        // Half the bodies name a method first; the rest leave it out or misspelt.
        if rng.chance(2) {
            let mut prefixed = format!("METHOD={}&", encode(rng.pick(&EXPERIENCE_METHODS)));
            prefixed.push_str(&String::from_utf8_lossy(&body));
            body = prefixed.into_bytes();
        }
        // The handler reads the body up to the query bound: a body past it is
        // the payload-too-large answer, and every other body is a 200 with the
        // failure document or a method's own document.
        let body_len = body.len();
        let expected = if body_len > MAX_QUERY_BYTES {
            refused += 1;
            StatusCode::PAYLOAD_TOO_LARGE
        } else {
            answered += 1;
            StatusCode::OK
        };
        let uri = match rng.below(4) {
            0 => "/experience",
            1 => "/experience/",
            2 => "/experience/accesskvdatabase",
            _ => "/experience/bogus",
        };
        let request = Request::builder()
            .method("POST")
            .uri(uri)
            .body(Body::from(body))
            .unwrap();
        // `timeout` fails the test as a hang when the request does not answer.
        let response = timeout(router.clone().oneshot(request)).await.unwrap();
        let status = response.status();
        assert_eq!(
            status,
            expected,
            "the Experience handler answered {status} for a {body_len}-byte body; it was expected to {}",
            if expected == StatusCode::OK {
                "catch every exception and answer 200"
            } else {
                "refuse a body past the query bound"
            }
        );
        if status != StatusCode::OK {
            continue;
        }
        assert_eq!(response.headers()[header::CONTENT_TYPE], "application/xml");
        let bytes = timeout(to_bytes(response.into_body(), MAX_REPLY_BYTES))
            .await
            .unwrap_or_else(|error| panic!("an experience reply could not be read: {error}"));
        assert!(
            bytes.starts_with(b"<?xml"),
            "an experience reply does not start with the XML declaration: {:?}",
            &bytes[..bytes.len().min(64)]
        );
    }
    eprintln!("experience fuzz: {answered} answered, {refused} refused past the bound");
    assert!(
        answered > 0,
        "no fuzzed Experience body was ever answered; the loop proves nothing"
    );
    assert!(
        refused > 0,
        "no fuzzed Experience body was ever refused past the bound; the loop proves nothing"
    );

    // The body bound, both sides. The published figure is the one the product
    // enforces; a raised cap moves the handler and fails the 413 below.
    assert_eq!(
        QUERY_BYTES_PUBLISHED, MAX_QUERY_BYTES,
        "the published query bound is not the one the product enforces"
    );
    let over = vec![b'a'; QUERY_BYTES_PUBLISHED + 1];
    let request = Request::builder()
        .method("POST")
        .uri("/experience")
        .body(Body::from(over))
        .unwrap();
    let response = timeout(router.clone().oneshot(request)).await.unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
    let under = vec![b'a'; QUERY_BYTES_PUBLISHED - 1];
    let request = Request::builder()
        .method("POST")
        .uri("/experience")
        .body(Body::from(under))
        .unwrap();
    let response = timeout(router.clone().oneshot(request)).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // The two documents the handler answers without a store call: an unknown
    // method is the failure document, and an unknown `accesskvdatabase` action
    // is an empty response.
    let request = Request::builder()
        .method("POST")
        .uri("/experience")
        .body(Body::from("METHOD=bogus"))
        .unwrap();
    let response = timeout(router.clone().oneshot(request)).await.unwrap();
    let bytes = timeout(to_bytes(response.into_body(), MAX_REPLY_BYTES))
        .await
        .unwrap();
    assert_eq!(&bytes, EXPERIENCE_FAILURE);

    // The bytes below are the pin's, not this crate's: `fixtures/experience/service-mysql.json`
    // step "kv unknown action" posts `METHOD=accesskvdatabase&EXPERIENCE=<the same id>&ACTION=PURGE`
    // at Pin10 on MySQL and recorded status 200, `application/xml` and exactly
    // these bytes.
    let request = Request::builder()
        .method("POST")
        .uri("/experience")
        .body(Body::from(format!(
            "METHOD=accesskvdatabase&EXPERIENCE={}&ACTION=bogus",
            UUID_TEXTS[0]
        )))
        .unwrap();
    let response = timeout(router.clone().oneshot(request)).await.unwrap();
    let bytes = timeout(to_bytes(response.into_body(), MAX_REPLY_BYTES))
        .await
        .unwrap();
    assert_eq!(
        bytes,
        b"<?xml version=\"1.0\"?><ServerResponse />".to_vec(),
        "an unknown action did not answer the empty response"
    );

    timeout(closer.close()).await;
    dir.assert_removed();
}

// ---------------------------------------------------------------------------
// The form parsers, without a router
// ---------------------------------------------------------------------------

/// `EstateSettings(Dictionary)` under fuzzed fields: every key of the property
/// set plus shapes the constructor ignores, and the `EstateBans` LitJson text.
/// The result must parse or refuse with a `FormError`, and its map must build.
#[test]
fn the_estate_form_parser_survives_fuzzed_fields() {
    let mut rng = Rng::new(0x0578_0000_0000_1abc);
    let mut parsed = 0;
    let mut refused = 0;
    for _ in 0..FORM_ITERATIONS {
        let mut form = FieldMap::new();
        let count = rng.small(ESTATE_KEYS.len());
        for _ in 0..count {
            let key = rng.pick(&ESTATE_KEYS).to_string();
            let value = match rng.below(6) {
                0 => Field::List(vec![TEXTS[rng.below(TEXTS.len())].to_string()]),
                1 => Field::Bool(rng.next().is_multiple_of(2)),
                2 => Field::Int(rng.next() as i32),
                3 => Field::Null,
                _ => Field::Str(fuzz_value(&mut rng, &key)),
            };
            form.insert(key, value);
        }
        match EstateSettings::from_form(&form) {
            Ok(es) => {
                parsed += 1;
                // The bounds the store enforces are the ones the map may hold.
                for list in [
                    &es.managers,
                    &es.access,
                    &es.groups,
                    &es.allowed_experiences,
                    &es.key_experiences,
                    &es.blocked_experiences,
                ] {
                    assert!(list.len() <= ESTATE_LIST_ROWS);
                }
                assert!(es.bans.len() <= ESTATE_LIST_ROWS);
                let map = es.to_map();
                // The reply path: the map builds or refuses with a structured
                // error, never a panic.
                let _ = build_xml_response(&map);
            }
            Err(error) => {
                refused += 1;
                // A refusal names the field it refused.
                assert!(!error.0.is_empty());
            }
        }
    }
    eprintln!("estate form fuzz: {parsed} parsed, {refused} refused");
    // Both branches must run, or one of the two paths above is untested.
    assert!(parsed > 0, "no fuzzed estate form ever parsed");
    assert!(refused > 0, "no fuzzed estate form was ever refused");
}

/// `ExperienceInfo(Dictionary)` under fuzzed fields, and the map it builds.
#[test]
fn the_experience_form_parser_survives_fuzzed_fields() {
    let mut rng = Rng::new(0x0578_0000_0000_def0);
    let mut parsed = 0;
    let mut refused = 0;
    for _ in 0..FORM_ITERATIONS {
        let mut form = FieldMap::new();
        let count = rng.small(EXPERIENCE_KEYS.len());
        for _ in 0..count {
            let key = rng.pick(&EXPERIENCE_KEYS).to_string();
            let value = match rng.below(6) {
                0 => Field::List(vec![TEXTS[rng.below(TEXTS.len())].to_string()]),
                1 => Field::Bool(rng.next().is_multiple_of(2)),
                2 => Field::Int(rng.next() as i32),
                3 => Field::Null,
                _ => Field::Str(fuzz_value(&mut rng, &key)),
            };
            form.insert(key, value);
        }
        match ExperienceInfo::from_form(&form) {
            Ok(info) => {
                parsed += 1;
                let _ = build_xml_response(&info.to_map());
            }
            Err(error) => {
                refused += 1;
                // A refusal names the field it refused.
                assert!(!error.0.is_empty());
            }
        }
    }
    eprintln!("experience form fuzz: {parsed} parsed, {refused} refused");
    // Both branches must run, or one of the two paths above is untested.
    assert!(parsed > 0, "no fuzzed Experience form ever parsed");
    assert!(refused > 0, "no fuzzed Experience form was ever refused");
}

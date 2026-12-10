// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The two `http.built-bytes` refusals of `query.rs` each leave a readout.
//!
//! A separate test binary, and one test inside it, both on purpose, for the
//! reason `xml_depth_readout.rs` gives: `ferroan_diag`'s counters are process
//! global, and cargo runs the tests of one binary in parallel threads. Three
//! tests in `robust_forms_fuzz.rs` drive a map past the cap — the list refusal,
//! the list boundary and the scalar boundary — so a delta measured in any of
//! them counts the others' hits as well. That is not a theoretical race: the
//! first `cargo xtask check` of this branch failed on it, with the campaign's
//! cap test reading two readouts for its one refusal while the boundary tests
//! ran beside it. Every run before that one passed `--test-threads=1` and so
//! could not see it.
//!
//! One test measuring both refusals in sequence gives each delta exactly one.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_http::{Field, FieldMap, HttpError, build_query_string};

/// `query.rs` keeps the built query inside two mebibytes and reports the
/// refusal. This test does not import the constant; it states the number the
/// crate documents and checks the refusal against it.
const BUILT_QUERY_BUDGET: usize = 2 * 1024 * 1024;

/// The refusal readouts of one limit id, counted from the diag metrics.
///
/// `ferroan_diag::refuse` increments the counter even when its log line is
/// suppressed by the rate limit, so the delta across one call is exact and a
/// cap that refuses without reporting reads as zero.
fn refuse_hits(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// One refusal past the cap: the structured error, the length it reports, and
/// exactly one readout of `http.built-bytes`.
fn assert_built_refusal(map: &FieldMap, what: &str, expected: usize) {
    let before = refuse_hits(ferroan_diag::HTTP_BUILT_BYTES);
    let result = build_query_string(map);
    let reported = refuse_hits(ferroan_diag::HTTP_BUILT_BYTES).saturating_sub(before);
    match result {
        Ok(text) => panic!("a {what} map past the cap built {} bytes", text.len()),
        Err(HttpError::Limit {
            what: refused,
            limit,
            got,
        }) => {
            assert_eq!(
                refused, "built query",
                "the {what} refusal said {refused:?}"
            );
            assert_eq!(limit, BUILT_QUERY_BUDGET);
            assert_eq!(
                got, expected,
                "the {what} refusal reported {got} bytes, not the {expected} at the term that crossed"
            );
        }
        Err(other) => panic!("the {what} refusal came back as {other:?}"),
    }
    assert_eq!(
        reported, 1,
        "the {what} refusal left {reported} readouts of `http.built-bytes`"
    );
}

/// Both cap refusals, one readout each, measured in sequence.
///
/// One test and not two: the counters are process global, so two tests here
/// running in parallel would each see the other's hit and neither delta would be
/// exactly one. In sequence each refusal is measured on its own.
#[test]
fn the_two_built_query_refusals_each_leave_one_readout() {
    // The list arm. `z` is url-safe, so an item encodes to itself and one term
    // costs its key, the `[]=`, the item and the `&` before every term but the
    // first. 16,384 items of 512 bytes is 8 MiB of terms under a 2 MiB cap, so
    // the crossing is many terms in and a field-level charge would report the
    // whole list instead.
    const KEY: &str = "uuids";
    const ITEM_LEN: usize = 512;
    const ITEMS: usize = 16 * 1024;
    const TERM: usize = KEY.len() + "[]=".len() + ITEM_LEN + 1;
    const FIRST: usize = TERM - 1;
    // The j-th term, counted from zero, projects to `FIRST + TERM * j`, so the
    // first one past the cap is at `j = (BUDGET - FIRST) / TERM + 1` and that is
    // the length the refusal reports.
    const CROSSING: usize = (BUILT_QUERY_BUDGET - FIRST) / TERM + 1;

    let item = "z".repeat(ITEM_LEN);
    let mut list = FieldMap::new();
    list.insert(
        KEY.to_string(),
        Field::List((0..ITEMS).map(|_| item.clone()).collect()),
    );
    assert_built_refusal(&list, "list", FIRST + TERM * CROSSING);

    // The scalar arm, on the boundary the campaign's own test pins: a url-safe
    // value of `BUDGET - KEY - 1` bytes fills the cap exactly, so one byte more
    // is a refusal reporting exactly one byte past it.
    const SCALAR_KEY: &str = "uuids";
    const VALUE_LEN: usize = BUILT_QUERY_BUDGET - SCALAR_KEY.len() - "=".len();
    let mut scalar = FieldMap::new();
    scalar.insert(
        SCALAR_KEY.to_string(),
        Field::Str("z".repeat(VALUE_LEN + 1)),
    );
    assert_built_refusal(
        &scalar,
        "scalar",
        VALUE_LEN + 1 + SCALAR_KEY.len() + "=".len(),
    );
}

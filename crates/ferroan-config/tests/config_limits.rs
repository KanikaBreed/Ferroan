// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Q587: three of the crate's configuration bounds, each on the smallest input
//! that reaches it and with its readout — `config.sections`, `config.keys` and
//! `config.ini-bytes`. The other six are not reached here: `config.expand-work`
//! and `config.expand-steps` are in `tests/expand_bounds.rs`,
//! `config.expand-bytes` in the `f034_expand_alloc` unit test in `src/expand.rs`,
//! `config.include-files` in `the_include_file_cap_reports` in `src/load.rs`,
//! and `config.glob-pattern` and `config.glob-matches` in the pattern and budget
//! unit tests in `src/glob.rs`.
//!
//! The merge caps are new. The parse and file caps were already in the reader
//! and returned a [`ConfigError::Limit`] with no readout, so AGENTS.md section
//! 6 was not met. The parse cap's two halves — the refusal and the counter —
//! are pinned here. The file cap's readout is not: it is pinned by
//! `the_file_byte_cap_reports` in `src/parse.rs`, which calls `read_bounded`
//! directly, because `Config::parse_file` falls through to `Config::parse` and
//! both report `config.ini-bytes`, so a counter assertion at the public entry
//! point is satisfied by the second site whether or not the first one reports.
//!
//! Four tests. Three raise a limit id, one apiece, and the fourth is the merge
//! control, which raises none, so no id is raised by two tests. `ferroan_diag`'s
//! counters are process-global and cargo runs the tests of one integration-test
//! binary in one process, in parallel, so a bound two tests both raise would let
//! each observe the other's increment and pass its readout half without its own
//! refusal reporting. The section and the key cap are therefore one test each,
//! holding the merge case and the parse case together, and `config.ini-bytes`
//! is raised only by the byte-cap test.
//!
//! Building a configuration at a cap costs about 0.4 s, because the section and
//! key lookups in `Config::parse`, `Config::merge` and `Config::set` are linear
//! scans. That is the measured residual Q587 records in
//! `docs/found/Q587.md`, and it is why these tests reach a cap by parsing one
//! file rather than by merging thousands of them: the whole file runs in
//! 0.88 s with its four tests in parallel.

use ferroan_config::{Config, ConfigError};

/// The section cap, on both readers that hold it: the merge Q587 bounded, and
/// the parse that already had the bound. Eight thousand one hundred and
/// ninety-two distinct sections is what one parsed file may hold; the merge
/// result may hold no more.
///
/// Both refusals are in one test because `ferroan_diag`'s counters are
/// process-global and cargo runs the tests of one binary in one process in
/// parallel. Split, the parse case could observe the merge case's increment and
/// pass its readout half without its own refusal reporting; together, `config.sections`
/// is raised only here, so the counter assertion can only be satisfied by these
/// two refusals.
#[test]
fn the_section_cap_reports_from_both_readers() {
    let mut base = Config::parse(&section_text(8_192)).expect("parse at the cap");
    assert_eq!(base.section_names().count(), 8_192);
    let extra = Config::parse("[one-too-many]\nk=v\n").expect("parse");
    let error = base.merge(&extra).expect_err("the merge section cap");
    assert_eq!(error, ConfigError::Limit { what: "sections" });
    assert_eq!(
        base.section_names().count(),
        8_192,
        "the refused section was stored"
    );

    let error = Config::parse(&section_text(8_193)).expect_err("the parse section cap");
    assert_eq!(error, ConfigError::Limit { what: "sections" });

    assert!(
        ferroan_diag::metrics()
            .contains("ferroan_limit_hits_total{limit=\"config.sections\",action=\"refuse\"}"),
        "the refusals were not reported through ferroan-diag"
    );
}

/// The key cap, on both readers. A section that already holds the cap refuses
/// the key past it, and keeps the keys it has. One test for the reason the
/// section cap's is: `config.keys` is raised nowhere else in this binary.
#[test]
fn the_key_cap_reports_from_both_readers() {
    let mut base = Config::parse(&key_text(8_192)).expect("parse at the cap");
    let extra = Config::parse("[sec]\nk8192=v\n").expect("parse");
    let error = base.merge(&extra).expect_err("the merge key cap");
    assert_eq!(error, ConfigError::Limit { what: "keys" });
    assert_eq!(
        base.keys("sec").count(),
        8_192,
        "the refused key was stored"
    );

    let error = Config::parse(&key_text(8_193)).expect_err("the parse key cap");
    assert_eq!(error, ConfigError::Limit { what: "keys" });

    assert!(
        ferroan_diag::metrics()
            .contains("ferroan_limit_hits_total{limit=\"config.keys\",action=\"refuse\"}"),
        "the refusals were not reported through ferroan-diag"
    );
}

/// A merge that updates keys already held is not refused by either cap, and
/// keeps the value it was given rather than the one it already held.
///
/// Two wrong merges would otherwise pass this control. One refuses everything,
/// which the two cap tests above would also pass. The other drops the update,
/// and for a long time so did this test: `section_text(64)` gives `s0` the key
/// `k` the value `v`, so an incoming `k=v` is indistinguishable from no update
/// at all, and the assertion held with the `clone_from` in `Config::merge`
/// deleted. The incoming key therefore carries `updated`, which is what the
/// value half now reads, and the two counts pin that it replaced the held key
/// instead of joining it — a merge that pushed a second `k` into `s0` would
/// hold 66 entries and two keys under that name.
#[test]
fn a_merge_that_updates_is_not_refused() {
    let mut base = Config::parse(&section_text(64)).expect("parse");
    let extra = Config::parse("[s0]\nk=updated\n[brand-new]\nk=v\n").expect("parse");
    base.merge(&extra)
        .expect("an update inside the caps was refused");
    assert_eq!(base.get("s0", "k"), Some("updated"));
    assert_eq!(
        base.keys("s0").count(),
        1,
        "the updated key was stored a second time"
    );
    assert_eq!(
        base.entries().len(),
        65,
        "the 64 held keys plus the new section's one"
    );
    assert_eq!(base.section_names().count(), 65);
}

/// The file byte cap now reports, on the text length before any character is
/// collected.
#[test]
fn the_parse_byte_cap_reports() {
    let text = "x".repeat(16 * 1024 * 1024 + 1);
    let error = Config::parse(&text).expect_err("the byte cap");
    assert_eq!(error, ConfigError::Limit { what: "ini bytes" });
    assert!(
        ferroan_diag::metrics()
            .contains("ferroan_limit_hits_total{limit=\"config.ini-bytes\",action=\"refuse\"}"),
        "the refusal was not reported through ferroan-diag"
    );
    // One byte under the cap is not this bound, so the reader gets as far as
    // its parser and answers a parse error instead.
    let short = "x".repeat(16 * 1024 * 1024 - 1);
    let error = Config::parse(&short).expect_err("a parse error, not the byte cap");
    assert_ne!(error, ConfigError::Limit { what: "ini bytes" });
}

/// `n` distinct sections, one key each.
fn section_text(count: usize) -> String {
    let mut text = String::with_capacity(count * 16);
    for index in 0..count {
        text.push_str(&format!("[s{index}]\nk=v\n"));
    }
    text
}

/// One section with `count` distinct keys.
fn key_text(count: usize) -> String {
    let mut text = String::with_capacity(count * 10);
    text.push_str("[sec]\n");
    for index in 0..count {
        text.push_str(&format!("k{index}=v\n"));
    }
    text
}

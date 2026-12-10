// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Q587: two of the three substitution bounds, each on the smallest input that
//! reaches it — `config.expand-work` and `config.expand-steps` — and the
//! negative control that proves the new one does not fire on a real
//! configuration. `config.expand-bytes` is the third and is not reached here.
//!
//! These are not part of `tests/fuzz.rs`. That harness generates short text so
//! the whole file runs in `cargo test` in seconds; a bound whose exhaust needs
//! a multi-megabyte value cannot live there. Each test here builds the smallest
//! input that reaches its bound and asserts the refusal is the documented one,
//! reported through `ferroan-diag`.
//!
//! The measurements the bounds replace are in `docs/found/Q587.md`. Both were
//! taken on the unfixed tree at `origin/main` `560e817882`, in the debug
//! profile, with the input generated the same way. `config.expand-bytes` keeps
//! its own regression in the `f034_expand_alloc` unit test in
//! `src/expand.rs`, on the 45-byte input Q396 recorded.

use std::time::{Duration, Instant};

use ferroan_config::{Config, ConfigError};

/// Builds the oscillating configuration: one key whose value is a large payload
/// followed by a token, and two sections whose keys replace each other's token.
/// No substitution ever closes, so the pass runs until a bound stops it, and
/// every step's result is the payload's length plus one token.
fn oscillating(payload_bytes: usize) -> Config {
    let payload = "x".repeat(payload_bytes);
    let text = format!("[Startup]\nkey={payload}${{T1|a}}\n[T1]\na=${{T2|a}}\n[T2]\na=${{T1|a}}\n");
    Config::parse(&text).expect("parse")
}

/// `config.expand-work`: a 64 KiB payload, so every step charges 65,550 bytes —
/// 65,543 for the value it scans and 7 for its replacement — and the 64 MiB
/// budget runs out on the 1,024th step, well inside the 4,096-step cap. The
/// step count was measured by instrumenting the pass, not computed from it: the
/// run reported a running total of 67,123,193 against the 67,108,864 limit,
/// 14,329 over, on the 2,047th charge, which is the value-length charge of
/// step 1,024.
///
/// On the unfixed tree the same shape at a 15 MiB payload ran 213 s and then
/// refused with the step cap's text. The step cap is still there and is still
/// the wrong bound: it counts steps, and a step's cost is the value's length.
#[test]
fn the_work_bound_stops_a_substitution_that_never_closes() {
    let mut config = oscillating(64 * 1024);
    let started = Instant::now();
    let error = config.expand().expect_err("the work bound");
    let elapsed = started.elapsed();
    assert_eq!(
        error,
        ConfigError::Limit {
            what: "expansion work"
        },
        "refused for the wrong reason: {error}"
    );
    assert!(
        elapsed < Duration::from_secs(20),
        "the refusal took {elapsed:?}; the step count alone does not bound the work"
    );
    assert!(
        ferroan_diag::metrics()
            .contains("ferroan_limit_hits_total{limit=\"config.expand-work\",action=\"refuse\"}"),
        "the refusal was not reported through ferroan-diag"
    );
}

/// `config.expand-steps`: a substitution that stays inside both byte bounds and
/// never closes is stopped by the 4,096-step cap. The two tokens are short and
/// alternate, so the value never grows, the byte bound never fires and the work
/// bound never fires; only the step count can stop it.
///
/// The readout is asserted here, and this binary raises `config.expand-steps`
/// nowhere else. The work-bound test is charged each step's bytes before the
/// 4,096 steps are spent, so it refuses on the work bound first, and the
/// control performs 512 substitutions over 1,536 charged steps and is not
/// refused at all. The counter assertion below can therefore only be satisfied
/// by this test's own refusal, and deleting the report in `expansion_steps`
/// turns it red rather than leaving the suite green.
#[test]
fn the_step_bound_stops_a_substitution_that_stays_small() {
    let text = "[Startup]\nkey=${T1|a}\n[T1]\na=${T2|a}\n[T2]\na=${T1|a}\n";
    let mut config = Config::parse(text).expect("parse");
    let started = Instant::now();
    let error = config.expand().expect_err("the step bound");
    let elapsed = started.elapsed();
    assert_eq!(
        error,
        ConfigError::Limit {
            what: "expansion steps"
        },
        "refused for the wrong reason: {error}"
    );
    assert!(
        elapsed < Duration::from_secs(20),
        "the refusal took {elapsed:?}"
    );
    assert!(
        ferroan_diag::metrics()
            .contains("ferroan_limit_hits_total{limit=\"config.expand-steps\",action=\"refuse\"}"),
        "the refusal was not reported through ferroan-diag"
    );
}

/// The negative control: a configuration that substitutes a great many times
/// and stays far inside every bound must expand, and must expand to the text
/// Nini's single pass produces. Without this, a bound that refused everything
/// would pass the two tests above.
///
/// Each of the 512 `[Chain]` keys holds one `${A|vN}` token and each of the
/// 512 `[A]` keys holds none, so the pass performs 512 substitutions. Those
/// figures are measured rather than read off the shape: the pass was
/// instrumented to count its own steps, substitutions and charges under a trap
/// that restores the source, and it reports 512 substitutions over 1,536
/// charged steps, 2,048 charges and 11,848 bytes against `config.expand-work`'s
/// 67,108,864 — a factor of 5,664. The expected text is what the same chain
/// produces when it is written out by hand, not a value read back from the
/// implementation.
#[test]
fn a_configuration_that_substitutes_a_lot_is_not_refused() {
    let mut text = String::from("[Chain]\n");
    for index in 0..512 {
        text.push_str(&format!("k{index}=${{A|v{index}}}\n"));
    }
    text.push_str("[A]\n");
    for index in 0..512 {
        text.push_str(&format!("v{index}=<{index}>\n"));
    }
    let mut config = Config::parse(&text).expect("parse");
    let started = Instant::now();
    config
        .expand()
        .expect("a legitimate configuration was refused");
    let elapsed = started.elapsed();
    for index in 0..512 {
        assert_eq!(
            config.get("Chain", &format!("k{index}")),
            Some(&format!("<{index}>")[..]),
            "key {index} did not expand to the text the chain names"
        );
    }
    assert!(
        elapsed < Duration::from_secs(20),
        "the legitimate expansion took {elapsed:?}"
    );
}

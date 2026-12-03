#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Wide patterns whose choices must stay O(1).
//!
//! .NET 10.0.14 finishes `(?:a|b)*` plus `\d\w` a thousand times on 50,000
//! `a`, and `(a?)` eight thousand times, in a few milliseconds. Copying the
//! pending nodes at every choice takes seconds and gigabytes. The script
//! timeout is 250 ms, so a release run has to finish inside that. `cargo test`
//! is unoptimized, and the same copy still cannot finish in two seconds.

use std::fs;
use std::time::{Duration, Instant};

use ferroan_regex::{captures, captures_timeout};

fn budget() -> Duration {
    if cfg!(debug_assertions) {
        Duration::from_secs(2)
    } else {
        Duration::from_millis(250)
    }
}

fn high_water_kb() -> u64 {
    let text = fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix("VmHWM:") else {
            continue;
        };
        return rest
            .split_whitespace()
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
    }
    0
}

fn within_bounds(pattern: &str, subject: &str) -> Vec<ferroan_regex::Capture> {
    let before = high_water_kb();
    let started = Instant::now();
    let found = captures(pattern, subject, 0).expect("match");
    let elapsed = started.elapsed();
    let grew = high_water_kb().saturating_sub(before);
    assert!(
        elapsed < budget(),
        "took {elapsed:?}, budget {:?}",
        budget()
    );
    // A whole-state copy of these patterns peaked at several gigabytes.
    assert!(grew < 64 * 1024, "high-water mark grew by {grew} KiB");
    found
}

#[test]
fn a_wide_alternation_matches_inside_the_script_budget() {
    let pattern = format!("(?:a|b)*{}", r"\d\w".repeat(1_000));
    let subject = format!("{}{}", "a".repeat(50_000), "1a".repeat(1_000));
    let found = within_bounds(&pattern, &subject);
    let whole = found.first().expect("group 0");
    assert_eq!(whole.index, 0);
    assert_eq!(whole.units.len(), subject.encode_utf16().count());
    assert_eq!(found.len(), 1);
}

#[test]
fn eight_thousand_optional_groups_match_inside_the_script_budget() {
    let pattern = "(a?)".repeat(8_000);
    let subject = "a".repeat(8_000);
    let found = within_bounds(&pattern, &subject);
    let whole = found.first().expect("group 0");
    assert_eq!(whole.index, 0);
    assert_eq!(whole.units.len(), 8_000);
    // Group 0 plus one capture per `(a?)`. `NextMatch` then finds the empty
    // match at the end, and each of those groups participated, so the list is
    // twice as long.
    assert_eq!(found.len(), 16_002);
    let last_taken = found.get(8_000).expect("last taken group");
    assert_eq!(last_taken.index, 7_999);
    assert_eq!(last_taken.units, vec![u16::from(b'a')]);
    let trailing = found.get(8_001).expect("empty match");
    assert_eq!(trailing.index, 8_000);
    assert!(trailing.units.is_empty());
}

#[test]
fn wide_patterns_finish_inside_the_match_timeout() {
    let alternation = format!("(?:a|b)*{}", r"\d\w".repeat(1_000));
    let subject = format!("{}{}", "a".repeat(50_000), "1a".repeat(1_000));
    let found = captures_timeout(&alternation, &subject, 0).expect("alternation");
    assert_eq!(found.first().expect("group 0").index, 0);

    let optional = "(a?)".repeat(8_000);
    let letters = "a".repeat(8_000);
    let found = captures_timeout(&optional, &letters, 0).expect("optional groups");
    assert_eq!(found.len(), 16_002);
}

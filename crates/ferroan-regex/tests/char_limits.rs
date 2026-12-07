#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Subject, replacement, capture and output caps. .NET does not refuse these
//! lengths, and it does not cap the number of stored capture records. The
//! boundaries are the Ferroan limits in `docs/LIMITS.md`.

use ferroan_regex::{
    CAPTURE_CHAR_LIMIT, CAPTURE_RECORD_LIMIT, MatchError, OUTPUT_CHAR_LIMIT,
    REPLACEMENT_CHAR_LIMIT, SUBJECT_CHAR_LIMIT, captures, is_match_timeout, replace,
};

fn limit_id(error: MatchError) -> &'static str {
    match error {
        MatchError::Limit { id } => id,
        other => panic!("expected a limit, got {other}"),
    }
}

fn hit(id: &str) -> bool {
    ferroan_diag::metrics().contains(&format!(
        "ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}}"
    ))
}

#[test]
fn the_caps_are_65536() {
    assert_eq!(SUBJECT_CHAR_LIMIT, 65_536);
    assert_eq!(REPLACEMENT_CHAR_LIMIT, 65_536);
    assert_eq!(CAPTURE_CHAR_LIMIT, 65_536);
    assert_eq!(CAPTURE_RECORD_LIMIT, 65_536);
    assert_eq!(OUTPUT_CHAR_LIMIT, 65_536);
}

#[test]
fn a_subject_at_the_cap_matches_and_the_next_unit_is_refused() {
    let cap = usize::try_from(SUBJECT_CHAR_LIMIT).expect("cap");
    let at = "a".repeat(cap);
    let over = "a".repeat(cap + 1);
    // `a+` is one group of the whole subject. `a*` is that same group, then
    // `NextMatch` records the empty match a `*` leaves at the end.
    let found = captures("a+", &at, 0).expect("at the cap");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].units.len(), cap);
    let starred = captures("a*", &at, 0).expect("star at the cap");
    assert_eq!(
        starred.iter().map(|item| item.units.len()).sum::<usize>(),
        cap
    );
    assert!(is_match_timeout("a", &at, 0).expect("is_match at the cap"));
    assert_eq!(
        limit_id(captures("a", &over, 0).expect_err("subject")),
        ferroan_diag::REGEX_SUBJECT_CHARS
    );
    assert_eq!(
        limit_id(is_match_timeout("a", &over, 0).expect_err("is_match subject")),
        ferroan_diag::REGEX_SUBJECT_CHARS
    );
    assert!(hit(ferroan_diag::REGEX_SUBJECT_CHARS));
}

#[test]
fn an_invalid_pattern_wins_over_a_long_subject() {
    let over = "a".repeat(usize::try_from(SUBJECT_CHAR_LIMIT).expect("cap") + 1);
    let error = captures("(", &over, 0).expect_err("parse");
    assert!(matches!(error, MatchError::Invalid { .. }), "{error}");
}

#[test]
fn two_copies_of_the_subject_trip_the_capture_cap() {
    let at = "a".repeat(usize::try_from(CAPTURE_CHAR_LIMIT).expect("cap"));
    let error = captures("(a*)", &at, 0).expect_err("captures");
    assert_eq!(limit_id(error), ferroan_diag::REGEX_CAPTURE_CHARS);
    assert!(hit(ferroan_diag::REGEX_CAPTURE_CHARS));
}

/// .NET 10.0.14 `Regex("a()")` on `"a"` returns the whole match and one empty
/// group. `Regex("()")` on `"a"` returns four empty groups, at indexes
/// 0, 0, 1, 1. Each `()` match is two successful groups, so a subject of
/// 32,767 `a` characters is 65,536 records and the next character is refused.
#[test]
fn empty_captures_stop_at_the_record_cap() {
    let one = captures("a()", "a", 0).expect("a()");
    assert_eq!(one.len(), 2);
    assert_eq!(one[0].index, 0);
    assert_eq!(one[0].units, vec![u16::from(b'a')]);
    assert_eq!(one[1].index, 1);
    assert!(one[1].units.is_empty());

    let empty = captures("()", "a", 0).expect("()");
    assert_eq!(empty.len(), 4);
    assert!(empty.iter().all(|item| item.units.is_empty()));
    assert_eq!(
        empty.iter().map(|item| item.index).collect::<Vec<_>>(),
        vec![0, 0, 1, 1]
    );

    let cap = usize::try_from(CAPTURE_RECORD_LIMIT).expect("cap");
    let at_len = cap / 2 - 1;
    let found = captures("()", &"a".repeat(at_len), 0).expect("at the record cap");
    assert_eq!(found.len(), cap);
    assert!(found.iter().all(|item| item.units.is_empty()));

    let error = captures("()", &"a".repeat(at_len + 1), 0).expect_err("records");
    assert_eq!(limit_id(error), ferroan_diag::REGEX_CAPTURE_RECORDS);
    assert!(hit(ferroan_diag::REGEX_CAPTURE_RECORDS));
}

#[test]
fn a_replacement_at_the_cap_is_kept_and_the_next_unit_is_refused() {
    let at = "x".repeat(usize::try_from(REPLACEMENT_CHAR_LIMIT).expect("cap"));
    let over = "x".repeat(usize::try_from(REPLACEMENT_CHAR_LIMIT).expect("cap") + 1);
    let built = replace("a", "a", &at, 1, 0).expect("output at the cap");
    assert_eq!(built, at);
    assert_eq!(
        limit_id(replace("a", "a", &over, 0, 0).expect_err("replacement")),
        ferroan_diag::REGEX_REPLACEMENT_CHARS
    );
    assert_eq!(
        limit_id(replace("a", "a", &over, -2, 0).expect_err("replacement before count")),
        ferroan_diag::REGEX_REPLACEMENT_CHARS
    );
    assert!(hit(ferroan_diag::REGEX_REPLACEMENT_CHARS));
    let subject = "a".repeat(usize::try_from(SUBJECT_CHAR_LIMIT).expect("cap") + 1);
    assert_eq!(
        limit_id(replace("a", &subject, "x", 0, 0).expect_err("count 0 subject")),
        ferroan_diag::REGEX_SUBJECT_CHARS
    );
    let kept = "a".repeat(usize::try_from(SUBJECT_CHAR_LIMIT).expect("cap"));
    assert_eq!(replace("a", &kept, "x", 0, 0).expect("count 0"), kept);
}

#[test]
fn a_bad_count_wins_over_a_long_subject() {
    let over = "a".repeat(usize::try_from(SUBJECT_CHAR_LIMIT).expect("cap") + 1);
    let error = replace("a", &over, "x", -2, 0).expect_err("count");
    assert!(matches!(error, MatchError::Argument { .. }), "{error}");
}

#[test]
fn repeated_replacement_stops_at_the_output_cap() {
    let half = "x".repeat(usize::try_from(OUTPUT_CHAR_LIMIT).expect("cap") / 2);
    let built = replace("a", "aa", &half, -1, 0).expect("exact output");
    assert_eq!(
        built.encode_utf16().count(),
        usize::try_from(OUTPUT_CHAR_LIMIT).expect("cap")
    );
    let wide = "x".repeat(40_000);
    assert_eq!(
        limit_id(replace("a", "aa", &wide, -1, 0).expect_err("output")),
        ferroan_diag::REGEX_OUTPUT_CHARS
    );
    assert!(hit(ferroan_diag::REGEX_OUTPUT_CHARS));
}

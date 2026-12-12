// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `Regex.Escape` and `Regex.Matches(input).Count` (Q347).
//!
//! The escape set is the one `RegexParser.IndexOfMetachar` scans at
//! dotnet/runtime v10.0.14: the characters at or below `|` whose `Category`
//! entry is nonzero, with `\n`, `\r`, `\t` and `\f` written as their
//! two-character forms. The eighteen were measured on the runtime as well
//! as read from the source: `Regex.Escape` over every ASCII character and
//! seventy non-ASCII ones changes exactly those, and leaves the vertical
//! tab, the null, the backspace, U+0085, U+2028, U+2029 and U+FEFF alone.
//! RECORDED below holds that measurement. The count is `MatchCollection`'s:
//! `RunSingleMatch` once per match, every run re-reading the 250 ms
//! deadline, the walk past an empty match one unit and a stop at the
//! subject's end — the same walk `captures` records for `Match` and
//! `NextMatch`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_regex::{MatchError, escape, match_count, parse};

/// The eighteen metacharacters .NET escapes, each with the form
/// `Regex.Escape` gives it. This is a recording and not a restatement of the
/// crate's table: `only_the_metacharacters_change` below puts every ASCII
/// character through it, so a character the port escapes that the recording
/// does not name is red on its own and not only on a count.
/// `docs/found/Q347.md` holds the probe, its seventy non-ASCII controls and
/// the runtime it ran on.
const RECORDED: [(char, &str); 18] = [
    ('\t', "\\t"),
    ('\n', "\\n"),
    ('\u{0c}', "\\f"),
    ('\r', "\\r"),
    (' ', "\\ "),
    ('#', "\\#"),
    ('$', "\\$"),
    ('(', "\\("),
    (')', "\\)"),
    ('*', "\\*"),
    ('+', "\\+"),
    ('.', "\\."),
    ('?', "\\?"),
    ('[', "\\["),
    ('\\', "\\\\"),
    ('^', "\\^"),
    ('{', "\\{"),
    ('|', "\\|"),
];

/// Every recorded metacharacter gains its backslash, in the recorded form.
#[test]
fn every_metacharacter_gains_its_backslash() {
    assert_eq!(RECORDED.len(), 18, "the runtime's set has eighteen");
    for (ch, escaped) in RECORDED {
        assert_eq!(escape(&ch.to_string()), escaped, "escape of {ch:?}");
    }
}

/// Nothing else is escaped: the characters next to the set, the ones above
/// `|`, and every non-ASCII character pass through as they stand.
#[test]
fn only_the_metacharacters_change() {
    for plain in [
        "",
        "a",
        "abc",
        "}",
        "]",
        "-",
        "/",
        "!",
        "\"",
        "%",
        "&",
        "'",
        ",",
        ":",
        ";",
        "<",
        "=",
        ">",
        "@",
        "_",
        "`",
        "~",
        "0",
        "Z",
        "é",
        "中",
        "\u{1f98a}",
        // The rest of the non-ASCII code points the probe covered: the
        // next-line control, the no-break space, the zero-width space, the
        // line and paragraph separators, the byte-order mark, the fullwidth
        // reverse solidus and the last code point of Unicode.
        "\u{0085}",
        "\u{00a0}",
        "\u{200b}",
        "\u{2028}",
        "\u{2029}",
        "\u{feff}",
        "\u{ff3c}",
        "\u{10ffff}",
    ] {
        assert_eq!(escape(plain), plain, "escape of {plain:?}");
    }
    // The whole ASCII range, each character against the recording: the
    // eighteen take the recorded form and the other hundred and ten pass
    // through as they stand. The expectation is RECORDED and not `escape`, so
    // a character the port escapes that the recording does not name is red
    // here and not merely in the count.
    let mut changed = Vec::new();
    for code in 0u32..128 {
        let Some(ch) = char::from_u32(code) else {
            continue;
        };
        let text = ch.to_string();
        match RECORDED.iter().find(|(recorded, _)| *recorded == ch) {
            Some((_, form)) => {
                assert_eq!(escape(&text), *form, "the recorded escape of {ch:?}");
                changed.push(ch);
            }
            None => assert_eq!(escape(&text), text, "{ch:?} is not a metacharacter"),
        }
    }
    assert_eq!(
        changed.len(),
        RECORDED.len(),
        "the characters that change: {changed:?}"
    );
}

/// A mixed pattern escapes character by character, and the result compiles
/// as the literal the input was (the `iwMatchString` type 3 walk).
#[test]
fn the_escaped_pattern_is_the_literal_input() {
    let pattern = "a.b(c)+d?e[f]g\\h^i{j}|k$l*m n\to\np\rq";
    let escaped = escape(pattern);
    let parsed = parse(&escaped).expect("the escaped pattern parses");
    assert_eq!(parsed.group_numbers(), [0], "no capture group survives");
    // The escaped text matches exactly the input, and nothing else.
    assert!(
        ferroan_regex::captures(&escaped, pattern, 0).is_ok_and(|found| found.first().is_some_and(
            |first| {
                first.index == 0 && first.units == pattern.encode_utf16().collect::<Vec<u16>>()
            }
        )),
        "the escaped pattern matches the input at 0"
    );
    assert!(
        ferroan_regex::captures(&escaped, "axbxc", 0).is_ok_and(|found| found.is_empty()),
        "the escaped pattern does not match other text"
    );
}

/// The count walks the matches in order: overlapping candidates are not
/// double counted, a literal pattern counts its text, and groups do not
/// change the count.
#[test]
fn the_count_walks_the_matches() {
    assert_eq!(match_count("a", "aaa").unwrap(), 3);
    assert_eq!(match_count("aa", "aaaa").unwrap(), 2, "no overlap");
    assert_eq!(match_count("(a)(b)", "abab").unwrap(), 2, "groups");
    assert_eq!(match_count("z", "abc").unwrap(), 0, "a miss");
    assert_eq!(match_count("a", "").unwrap(), 0, "an empty subject");
    let escaped = escape("a.c");
    assert_eq!(
        match_count(&escaped, "abc a.c xac").unwrap(),
        1,
        "the escaped literal"
    );
    assert_eq!(
        match_count(&escaped, "a.c").unwrap(),
        1,
        "the escaped literal against its own text"
    );
}

/// The empty-match walk matches the `captures` one: a search stops at the
/// subject's end, and each empty match advances one unit. `iwMatchString`
/// never reaches this shape (an empty pattern answers before the regex), and
/// the walk stays the recorded one.
#[test]
fn the_empty_match_walk_stops_at_the_end() {
    assert_eq!(match_count("a*", "bab").unwrap(), 4);
    assert_eq!(match_count("", "ab").unwrap(), 3);
}

/// A pattern that does not compile raises the parse error before the count,
/// and a subject past the cap raises the Ferroan bound, as the other calls
/// do.
#[test]
fn the_count_raises_what_the_other_calls_raise() {
    match match_count("(a", "abc") {
        Err(MatchError::Invalid { message }) => {
            assert!(message.contains("offset"), "the parse text: {message}");
        }
        other => panic!("expected the parse error, got {other:?}"),
    }
    let long =
        "x".repeat(usize::try_from(ferroan_regex::SUBJECT_CHAR_LIMIT).expect("a u32 cap") + 1);
    match match_count("a", &long) {
        Err(MatchError::Limit { id }) => assert_eq!(id, ferroan_diag::REGEX_SUBJECT_CHARS),
        other => panic!("expected the subject bound, got {other:?}"),
    }
}

/// One catastrophic search raises the timeout where it stands: the first
/// match of `(a+)+b` on a run of `a` characters with no `b` backtracks past
/// the 250 ms deadline, and the count is the error, not a number. The run is
/// 40 `a` characters, far past the 24 the `fixtures/regex-timeout` corpus
/// needed, so the deadline decides on every machine.
#[test]
fn one_slow_match_times_out_the_count() {
    let subject = "a".repeat(40);
    match match_count("(a+)+b", &subject) {
        Err(MatchError::Timeout { message }) => {
            assert!(
                message.starts_with("The Regex engine has timed out"),
                "{message}"
            );
        }
        other => panic!("expected the timeout, got {other:?}"),
    }
}

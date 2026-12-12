// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The two case mappings the pin's regex calls build with, and the one family
//! they answer differently on.
//!
//! `ScriptRegex.cs` 25–26 at Pin10 gives the script regex calls
//! `RegexOptions.None`, and `LinksetData.cs` 208, 257 and 280 give the three
//! linkset pattern methods `RegexOptions.CultureInvariant`. Both were measured
//! on this host's .NET 10 — SDK 10.0.114, `Environment.Version` 10.0.15, the
//! thread culture en-US — and the difference is the `i` family and nothing
//! else: a sweep of 2,381 ordered pairs, every unit whose casing under the
//! invariant, en-US or tr-TR culture or under `char.ToUpperInvariant`/
//! `ToLowerInvariant` gives it a partner, found one unordered pair answering
//! differently, U+0069 against U+0130. The grid below is that family in full,
//! and the folds outside it are the Unicode table, which is culture-independent.
//!
//! The recorded linkset case `case-invariant-i-family` holds the pin's own
//! answers for the same family through `FindLinksetDataKeys`,
//! `LinksetDataCountMatches` and `LinksetDataMultiDelete`; this file holds them
//! at the engine, where a wrong table is a wrong answer rather than a fixture
//! difference.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_regex::{CaseMapping, MatchBound, MatchClock, is_match_timeout, prepare_match_with};

/// U+0130, the capital I with a dot above, which the current culture folds into
/// the `i` family and the invariant one does not.
const DOTTED: &str = "\u{130}";
/// U+0131, the dotless i.
const DOTLESS: &str = "\u{131}";

/// `new Regex("(?i)" + pattern, options).IsMatch(subject)` for one mapping,
/// through the prepared pattern and a shared clock, which is the shape the
/// linkset methods use.
fn folds(pattern: &str, subject: &str, mapping: CaseMapping) -> bool {
    let prepared = prepare_match_with(pattern, mapping).expect("the pin accepts the pattern");
    let mut clock = MatchClock::new(MatchBound::DEFAULT);
    clock
        .is_match(&prepared, subject)
        .expect("the subject is inside the cap")
}

/// The sixteen pairs of the `i` family, as (pattern, subject, invariant,
/// current culture). The two answer columns differ on exactly four rows, and
/// every one of the four is a pattern or a subject that is U+0130.
const GRID: [(&str, &str, bool, bool); 16] = [
    ("(?i)i", "i", true, true),
    ("(?i)i", "I", true, true),
    ("(?i)i", DOTTED, false, true),
    ("(?i)i", DOTLESS, false, false),
    ("(?i)I", "i", true, true),
    ("(?i)I", "I", true, true),
    ("(?i)I", DOTTED, false, true),
    ("(?i)I", DOTLESS, false, false),
    ("(?i)\u{130}", "i", false, true),
    ("(?i)\u{130}", "I", false, true),
    ("(?i)\u{130}", DOTTED, true, true),
    ("(?i)\u{130}", DOTLESS, false, false),
    ("(?i)\u{131}", "i", false, false),
    ("(?i)\u{131}", "I", false, false),
    ("(?i)\u{131}", DOTTED, false, false),
    ("(?i)\u{131}", DOTLESS, true, true),
];

#[test]
fn the_invariant_mapping_folds_the_i_pair_only() {
    for (pattern, subject, invariant, current) in GRID {
        assert_eq!(
            folds(pattern, subject, CaseMapping::Invariant),
            invariant,
            "{pattern:?} against {subject:?} under RegexOptions.CultureInvariant"
        );
        assert_eq!(
            folds(pattern, subject, CaseMapping::CurrentCulture),
            current,
            "{pattern:?} against {subject:?} under RegexOptions.None"
        );
    }
}

/// The four rows the two mappings answer differently are exactly the rows that
/// carry U+0130 on one side. A mapping that folded U+0131 with the family, or
/// one that dropped U+0130 from the current culture's set, would move one of
/// these and leave the others.
#[test]
fn the_difference_between_the_mappings_is_the_dotted_capital_only() {
    let mut differing = 0usize;
    for (pattern, subject, invariant, current) in GRID {
        if invariant != current {
            differing += 1;
            assert!(
                pattern.contains(DOTTED) || subject.contains(DOTTED),
                "{pattern:?} against {subject:?} differs and carries no U+0130"
            );
        }
    }
    assert_eq!(
        differing, 4,
        "the measured grid disagrees on {differing} rows, not four"
    );
}

/// The folds outside the `i` family come from the Unicode casing table and are
/// the same under both options, measured the same way: U+212A against `k`,
/// U+2126 against `ω`, U+212B against `å`, U+1E9E against `ß` and `Å` against
/// `å` each answer true under both. The category patterns answer the same under
/// both, and `[\p{Lu}]` matching `i` is the fold at work inside a class rather
/// than a category read.
#[test]
fn the_unicode_table_folds_the_same_under_both_mappings() {
    const FOLDS: [(&str, &str); 5] = [
        ("(?i)\u{212A}", "k"),
        ("(?i)\u{2126}", "\u{3C9}"),
        ("(?i)\u{212B}", "\u{E5}"),
        ("(?i)\u{1E9E}", "\u{DF}"),
        ("(?i)\u{C5}", "\u{E5}"),
    ];
    for (pattern, subject) in FOLDS {
        for mapping in [CaseMapping::Invariant, CaseMapping::CurrentCulture] {
            assert!(
                folds(pattern, subject, mapping),
                "{pattern:?} against {subject:?} under {mapping:?}"
            );
        }
    }
    const CATEGORIES: [(&str, &str); 3] = [
        ("[\\p{Lu}]", DOTTED),
        ("[\\p{Ll}]", DOTLESS),
        ("[\\p{L}]", DOTTED),
    ];
    for (pattern, subject) in CATEGORIES {
        for mapping in [CaseMapping::Invariant, CaseMapping::CurrentCulture] {
            assert!(
                folds(&format!("(?i){pattern}"), subject, mapping),
                "{pattern:?} against {subject:?} under {mapping:?}"
            );
        }
    }
}

/// A backreference compares at run time, so the mapping has to travel with the
/// tree and not stop at the parse. `(?i)(U+0130)\1` captures U+0130 and compares
/// it with the unit after it: under the invariant mapping U+0130 folds only to
/// itself, so the comparison against `i` fails, and under the current culture it
/// folds to `i` and `I` and the match succeeds. Measured the same way, on the
/// same runtime.
#[test]
fn a_backreference_compares_under_the_mapping_its_pattern_folded_with() {
    const SUBJECT: &str = "\u{130}i";
    for pattern in ["(?i)(\u{130})\\1", "(?i)(i)\\1"] {
        assert!(
            !folds(pattern, SUBJECT, CaseMapping::Invariant),
            "{pattern:?} against {SUBJECT:?} must not match under the invariant mapping"
        );
        assert!(
            folds(pattern, SUBJECT, CaseMapping::CurrentCulture),
            "{pattern:?} against {SUBJECT:?} must match under the current culture"
        );
    }
    // The same pattern against a subject the two mappings fold alike answers
    // alike, so the difference above is the fold and not the backreference.
    for mapping in [CaseMapping::Invariant, CaseMapping::CurrentCulture] {
        assert!(
            folds("(?i)(i)\\1", "ii", mapping),
            "(?i)(i)\\1 against \"ii\" under {mapping:?}"
        );
        assert!(
            folds("(?i)(i)\\1", "Ii", mapping),
            "(?i)(i)\\1 against \"Ii\" under {mapping:?}"
        );
    }
}

/// The script regex calls keep the current culture mapping: `prepare_match`,
/// `is_match_timeout` and the capture and replacement calls take no mapping and
/// fold as they did before the linkset row named one. U+0130 matches `(?i)i`
/// here, which is the answer the invariant mapping does not give.
#[test]
fn the_script_path_keeps_the_current_culture_mapping() {
    assert!(
        is_match_timeout("(?i)i", DOTTED, 0).expect("the subject is inside the cap"),
        "the script path must fold U+0130 into the i family"
    );
    assert!(
        folds("(?i)i", DOTTED, CaseMapping::CurrentCulture),
        "the prepared current-culture pattern must agree with the script path"
    );
    assert!(
        !folds("(?i)i", DOTTED, CaseMapping::Invariant),
        "the invariant pattern must not"
    );
}

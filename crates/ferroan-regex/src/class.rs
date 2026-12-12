// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexCharClass.cs
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexCaseEquivalences.cs
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Character-class sets and case equivalences.
//!
//! `ToStringClass` is the set `RegexNode` stores. A singleton set is still
//! stored here as a set; the cover folds it the way `Reduce` folds it into
//! `One` or `Notone`. The Unicode equivalences below are the pin's own table
//! and are culture-independent; the `i` family is not, so [`equivalences`]
//! takes the [`CaseMapping`] the pattern was built with. The single-hole
//! category fold in `Canonicalize` is not ported: the parser does not build
//! that synthesized set.

use unicode_general_category::{GeneralCategory, get_general_category};

use crate::CaseMapping;
use crate::case_data::{CASING_FIRST, CASING_MAP, CASING_VALUES};
use crate::props::{PROP_RANGES, PROP_UNITS};

const LAST_CHAR: u16 = 0xFFFF;
const SET_START: usize = 3;

/// `\d`.
pub(crate) const DIGIT: &[u16] = &[0, 0, 1, 0x0009];
/// `\D`.
pub(crate) const NOT_DIGIT: &[u16] = &[0, 0, 1, 0xFFF7];
/// `\s`.
pub(crate) const SPACE: &[u16] = &[0, 0, 1, 0x0064];
/// `\S`.
pub(crate) const NOT_SPACE: &[u16] = &[0, 0, 1, 0xFF9C];
/// `\w`.
pub(crate) const WORD: &[u16] = &[0, 0, 0x000A, 0, 2, 4, 5, 3, 1, 6, 9, 0x0013, 0];
/// `\W`.
pub(crate) const NOT_WORD: &[u16] = &[
    0, 0, 0x000A, 0, 0xFFFE, 0xFFFC, 0xFFFB, 0xFFFD, 0xFFFF, 0xFFFA, 0xFFF7, 0xFFED, 0,
];
/// `(?s).`.
pub(crate) const ANY: &[u16] = &[0, 1, 0, 0];

const WORD_CATEGORIES: &[u16] = &[0, 2, 4, 5, 3, 1, 6, 9, 0x0013, 0];
const NOT_WORD_CATEGORIES: &[u16] = &[
    0, 0xFFFE, 0xFFFC, 0xFFFB, 0xFFFD, 0xFFFF, 0xFFFA, 0xFFF7, 0xFFED, 0,
];
const IGNORE_CASE_LETTERS: &[u16] = &[0, 2, 3, 1, 0];

/// One class being built, before `ToStringClass`.
#[derive(Clone, Debug)]
pub(crate) struct CharClass {
    negate: bool,
    ranges: Vec<(u16, u16)>,
    categories: Vec<u16>,
    subtractor: Option<Box<CharClass>>,
}

impl CharClass {
    pub(crate) fn new() -> Self {
        Self {
            negate: false,
            ranges: Vec::new(),
            categories: Vec::new(),
            subtractor: None,
        }
    }

    pub(crate) fn negate(&mut self) {
        self.negate = true;
    }

    pub(crate) fn add_char(&mut self, ch: u16) {
        self.ranges.push((ch, ch));
    }

    pub(crate) fn add_range(&mut self, first: u16, last: u16) {
        self.ranges.push((first, last));
    }

    pub(crate) fn add_subtraction(&mut self, sub: CharClass) {
        if self.subtractor.is_none() {
            self.subtractor = Some(Box::new(sub));
        }
    }

    pub(crate) fn add_digit(&mut self, negate: bool) {
        self.add_category_units(if negate { NOT_DIGIT } else { DIGIT }, 3);
    }

    pub(crate) fn add_space(&mut self, negate: bool) {
        self.categories.push(if negate { 0xFF9C } else { 0x0064 });
    }

    pub(crate) fn add_word(&mut self, negate: bool) {
        let units = if negate {
            NOT_WORD_CATEGORIES
        } else {
            WORD_CATEGORIES
        };
        self.categories.extend_from_slice(units);
    }

    /// `AddCategoryFromName`. `false` means the name is not a category or a block.
    pub(crate) fn add_category_from_name(
        &mut self,
        name: &str,
        invert: bool,
        case_insensitive: bool,
    ) -> bool {
        if let Some(units) = category_units(name) {
            let units = if case_insensitive && matches!(name, "Ll" | "Lu" | "Lt") {
                IGNORE_CASE_LETTERS
            } else {
                units
            };
            if invert {
                for unit in units {
                    self.categories.push(unit.wrapping_neg());
                }
            } else {
                self.categories.extend_from_slice(units);
            }
            return true;
        }
        self.add_property(name, invert)
    }

    pub(crate) fn add_case_equivalences(&mut self, mapping: CaseMapping) {
        // A repeated range is one span. Walking every copy is the same set
        // and costs a pass per copy. `canonical_units` merges again.
        merge_ranges(&mut self.ranges);
        let count = self.ranges.len();
        for index in 0..count {
            let Some((first, last)) = self.ranges.get(index).copied() else {
                return;
            };
            let mut ch = first;
            loop {
                if let Some(eq) = equivalences(ch, mapping) {
                    for unit in eq {
                        self.ranges.push((unit, unit));
                    }
                }
                if ch == last {
                    break;
                }
                ch = ch.saturating_add(1);
            }
        }
    }

    /// `ToStringClass`, including `Canonicalize`.
    pub(crate) fn canonical_units(&mut self) -> Vec<u16> {
        self.canonicalize();
        let mut out = Vec::new();
        out.push(u16::from(self.negate));
        out.push(0);
        let category_len = u16::try_from(self.categories.len()).unwrap_or(u16::MAX);
        out.push(category_len);
        let body_at = out.len();
        for &(first, last) in &self.ranges {
            out.push(first);
            if last != LAST_CHAR {
                out.push(last.wrapping_add(1));
            }
        }
        let body_len = out.len() - body_at;
        if let Ok(len) = u16::try_from(body_len) {
            out[1] = len;
        } else {
            out.truncate(SET_START);
            out[1] = 0;
        }
        out.extend_from_slice(&self.categories);
        if let Some(sub) = self.subtractor.as_mut() {
            out.extend(sub.canonical_units());
        }
        out
    }

    fn add_category_units(&mut self, units: &[u16], from: usize) {
        if let Some(rest) = units.get(from..) {
            self.categories.extend_from_slice(rest);
        }
    }

    fn add_property(&mut self, name: &str, invert: bool) -> bool {
        let Some(set) = property_units(name) else {
            return false;
        };
        if set.is_empty() {
            return false;
        }
        if !invert {
            add_ranges(&mut self.ranges, set);
            return true;
        }
        if set[0] == 0 {
            add_ranges(&mut self.ranges, &set[1..]);
        } else {
            let mut prefixed = Vec::with_capacity(set.len() + 1);
            prefixed.push(0);
            prefixed.extend_from_slice(set);
            add_ranges(&mut self.ranges, &prefixed);
        }
        true
    }

    fn canonicalize(&mut self) {
        merge_ranges(&mut self.ranges);
        if !self.negate && self.subtractor.is_none() && self.categories.is_empty() {
            invert_single_hole(&mut self.ranges, &mut self.negate);
        }
        if !self.negate
            && self.subtractor.is_none()
            && !self.categories.is_empty()
            && self.ranges.len() == 1
            && self.ranges[0] == (0, LAST_CHAR)
        {
            self.categories.clear();
        }
    }
}

fn invert_single_hole(ranges: &mut Vec<(u16, u16)>, negate: &mut bool) {
    if ranges.len() == 2 {
        let (first_start, first_end) = ranges[0];
        let (second_start, second_end) = ranges[1];
        if first_start == 0
            && second_end == LAST_CHAR
            && u32::from(first_end) < u32::from(second_start.wrapping_sub(1))
        {
            ranges.clear();
            ranges.push((first_end.wrapping_add(1), second_start.wrapping_sub(1)));
            *negate = true;
        }
        return;
    }
    if ranges.len() != 1 {
        return;
    }
    let (first, last) = ranges[0];
    if first == 0 && last == LAST_CHAR - 1 {
        ranges[0] = (LAST_CHAR, LAST_CHAR);
        *negate = true;
    } else if first == 1 && last == LAST_CHAR {
        ranges[0] = (0, 0);
        *negate = true;
    }
}

fn merge_ranges(ranges: &mut Vec<(u16, u16)>) {
    if ranges.len() <= 1 {
        return;
    }
    ranges.sort_by_key(|range| range.0);
    let mut j = 0usize;
    let mut i = 1usize;
    loop {
        let mut last = ranges[j].1;
        loop {
            if i == ranges.len() || last == LAST_CHAR {
                ranges[j].1 = last;
                j += 1;
                ranges.truncate(j);
                return;
            }
            let current = ranges[i];
            if u32::from(current.0) > u32::from(last) + 1 {
                break;
            }
            if last < current.1 {
                last = current.1;
            }
            i += 1;
        }
        ranges[j].1 = last;
        j += 1;
        if j < i {
            ranges[j] = ranges[i];
        }
        i += 1;
    }
}

fn add_ranges(ranges: &mut Vec<(u16, u16)>, set: &[u16]) {
    let mut index = 0;
    while index + 1 < set.len() {
        let first = set[index];
        let last = set[index + 1].wrapping_sub(1);
        ranges.push((first, last));
        index += 2;
    }
    if index < set.len() {
        ranges.push((set[index], LAST_CHAR));
    }
}

fn property_units(name: &str) -> Option<&'static [u16]> {
    let index = PROP_RANGES
        .binary_search_by(|row| row.name.cmp(name))
        .ok()?;
    let row = PROP_RANGES.get(index)?;
    let start = usize::from(row.start);
    let end = start.saturating_add(usize::from(row.len));
    PROP_UNITS.get(start..end)
}

fn category_units(name: &str) -> Option<&'static [u16]> {
    const ROWS: &[(&str, &[u16])] = &[
        ("C", &[0, 0x000F, 0x0010, 0x001E, 0x0012, 0x0011, 0]),
        ("Cc", &[0x000F]),
        ("Cf", &[0x0010]),
        ("Cn", &[0x001E]),
        ("Co", &[0x0012]),
        ("Cs", &[0x0011]),
        ("L", &[0, 2, 4, 5, 3, 1, 0]),
        ("Ll", &[0x0002]),
        ("Lm", &[0x0004]),
        ("Lo", &[0x0005]),
        ("Lt", &[0x0003]),
        ("Lu", &[0x0001]),
        ("M", &[0, 7, 8, 6, 0]),
        ("Mc", &[0x0007]),
        ("Me", &[0x0008]),
        ("Mn", &[0x0006]),
        ("N", &[0, 9, 0x000A, 0x000B, 0]),
        ("Nd", &[0x0009]),
        ("Nl", &[0x000A]),
        ("No", &[0x000B]),
        (
            "P",
            &[0, 0x0013, 0x0014, 0x0016, 0x0019, 0x0015, 0x0018, 0x0017, 0],
        ),
        ("Pc", &[0x0013]),
        ("Pd", &[0x0014]),
        ("Pe", &[0x0016]),
        ("Pf", &[0x0018]),
        ("Pi", &[0x0017]),
        ("Po", &[0x0019]),
        ("Ps", &[0x0015]),
        ("S", &[0, 0x001B, 0x001C, 0x001A, 0x001D, 0]),
        ("Sc", &[0x001B]),
        ("Sk", &[0x001C]),
        ("Sm", &[0x001A]),
        ("So", &[0x001D]),
        ("Z", &[0, 0x000D, 0x000E, 0x000C, 0]),
        ("Zl", &[0x000D]),
        ("Zp", &[0x000E]),
        ("Zs", &[0x000C]),
    ];
    let index = ROWS.binary_search_by(|(key, _)| (*key).cmp(name)).ok()?;
    ROWS.get(index).map(|(_, units)| *units)
}

/// The case equivalences `mapping` folds `ch` with, including the character
/// itself.
///
/// The Unicode table below is the pin's own and does not depend on a culture.
/// The `i` family does: the generated table stops at U+012F and picks up again
/// at U+0132, which leaves U+0130 and U+0131 to the caller's [`CaseMapping`].
/// Under [`CaseMapping::CurrentCulture`] the non-Turkish mapping folds U+0130
/// with `i` and `I`; under [`CaseMapping::Invariant`], which
/// `RegexOptions.CultureInvariant` selects, it folds with nothing, and `i` and
/// `I` fold only to each other. Measured on .NET 10, the two differ for that
/// one pair and for no other; see [`crate::CaseMapping`].
pub(crate) fn equivalences(ch: u16, mapping: CaseMapping) -> Option<Vec<u16>> {
    if (ch | 0x20) == u16::from(b'i') || (ch | 0x01) == 0x0131 {
        return match mapping {
            CaseMapping::CurrentCulture => {
                if ch == u16::from(b'i') || ch == u16::from(b'I') || ch == 0x0130 {
                    Some(vec![0x0049, 0x0069, 0x0130])
                } else {
                    None
                }
            }
            CaseMapping::Invariant => {
                if ch == u16::from(b'i') || ch == u16::from(b'I') {
                    Some(vec![0x0049, 0x0069])
                } else {
                    None
                }
            }
        };
    }
    let index = usize::from(ch) / 1024;
    let first = *CASING_FIRST.get(index)?;
    if first == LAST_CHAR {
        return None;
    }
    let index2 = usize::from(ch % 1024).saturating_add(usize::from(first));
    let mapping = *CASING_MAP.get(index2)?;
    if mapping == LAST_CHAR {
        return None;
    }
    let count = usize::from((mapping >> 13) & 7);
    let index3 = usize::from(mapping & 0x1FFF);
    let end = index3.saturating_add(count);
    let slice = CASING_VALUES.get(index3..end)?;
    if slice.len() != count || count == 0 {
        return None;
    }
    Some(slice.to_vec())
}

/// `CharsToStringClass`. Adjacent ranges stay unmerged.
pub(crate) fn set_from_chars(chars: &[u16]) -> Vec<u16> {
    let mut ordered = chars.to_vec();
    ordered.sort_unstable();
    ordered.dedup();
    if ordered.is_empty() {
        return vec![0, 0, 0];
    }
    let mut count = ordered.len().saturating_mul(2);
    if ordered.last().copied() == Some(LAST_CHAR) {
        count = count.saturating_sub(1);
    }
    let mut out = Vec::with_capacity(SET_START.saturating_add(count));
    out.push(0);
    out.push(u16::try_from(count).unwrap_or(0));
    out.push(0);
    for ch in ordered {
        out.push(ch);
        if ch != LAST_CHAR {
            out.push(ch.wrapping_add(1));
        }
    }
    out
}

/// `RegexCharClass.IsSingleton`.
pub(crate) fn is_singleton(set: &[u16]) -> bool {
    singleton_shape(set, false)
}

/// `RegexCharClass.IsSingletonInverse`.
pub(crate) fn is_singleton_inverse(set: &[u16]) -> bool {
    singleton_shape(set, true)
}

fn singleton_shape(set: &[u16], negated: bool) -> bool {
    if set.len() < 5 || set.get(2).copied() != Some(0) || set.get(1).copied() != Some(2) {
        return false;
    }
    let flags = set[0];
    if negated {
        if flags == 0 {
            return false;
        }
    } else if flags != 0 {
        return false;
    }
    if is_subtraction(set) {
        return false;
    }
    let first = set[SET_START];
    let second = set[SET_START + 1];
    first == LAST_CHAR || first.wrapping_add(1) == second
}

fn is_subtraction(set: &[u16]) -> bool {
    let Some(set_len) = set.get(1).copied() else {
        return false;
    };
    let Some(category_len) = set.get(2).copied() else {
        return false;
    };
    let end = SET_START
        .saturating_add(usize::from(set_len))
        .saturating_add(usize::from(category_len));
    set.len() > end
}

/// `ParticipatesInCaseConversion` for one UTF-16 unit. A surrogate participates.
pub(crate) fn participates(ch: u16) -> bool {
    let Some(scalar) = char::from_u32(u32::from(ch)) else {
        return true;
    };
    !matches!(
        get_general_category(scalar),
        GeneralCategory::ClosePunctuation
            | GeneralCategory::ConnectorPunctuation
            | GeneralCategory::Control
            | GeneralCategory::DashPunctuation
            | GeneralCategory::DecimalNumber
            | GeneralCategory::FinalPunctuation
            | GeneralCategory::InitialPunctuation
            | GeneralCategory::LineSeparator
            | GeneralCategory::OpenPunctuation
            | GeneralCategory::OtherNumber
            | GeneralCategory::OtherPunctuation
            | GeneralCategory::ParagraphSeparator
            | GeneralCategory::SpaceSeparator
    )
}

pub(crate) fn participates_span(units: &[u16]) -> bool {
    units.iter().any(|unit| participates(*unit))
}

const SPACE_CATEGORY: u16 = 0x0064;

/// `CharInClass`. A character is in the set when a range or a category says so,
/// the negate flag flips that, and a trailing subtraction removes its members.
pub(crate) fn contains(set: &[u16], ch: u16) -> bool {
    contains_at(set, 0, ch)
}

/// `\w`, including a category group. Used by `\b`.
pub(crate) fn is_word(ch: u16) -> bool {
    contains(WORD, ch)
}

fn contains_at(set: &[u16], start: usize, ch: u16) -> bool {
    let Some(&negate) = set.get(start) else {
        return false;
    };
    let Some(&set_len) = set.get(start.saturating_add(1)) else {
        return false;
    };
    let Some(&cat_len) = set.get(start.saturating_add(2)) else {
        return false;
    };
    let range_at = start.saturating_add(SET_START);
    let range_end = range_at.saturating_add(usize::from(set_len));
    let cat_end = range_end.saturating_add(usize::from(cat_len));
    if range_end > set.len() || cat_end > set.len() {
        return false;
    }
    let mut inside = set_len > 0 && range_has(ch, &set[range_at..range_end]);
    if !inside && cat_len > 0 {
        let Some(categories) = set.get(range_end..cat_end) else {
            return false;
        };
        inside = category_has(ch, categories);
    }
    if negate != 0 {
        inside = !inside;
    }
    if set.len() > cat_end {
        inside && !contains_at(set, cat_end, ch)
    } else {
        inside
    }
}

fn range_has(ch: u16, ranges: &[u16]) -> bool {
    let mut lo = 0;
    let mut hi = ranges.len();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let Some(&bound) = ranges.get(mid) else {
            break;
        };
        if bound <= ch {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    lo % 2 == 1
}

fn category_has(ch: u16, categories: &[u16]) -> bool {
    let code = category_code(ch);
    let mut index = 0;
    while index < categories.len() {
        let Some(&current) = categories.get(index) else {
            return false;
        };
        if current == 0 {
            let mut found = false;
            index += 1;
            while index < categories.len() {
                let Some(&member) = categories.get(index) else {
                    return false;
                };
                if member == 0 {
                    break;
                }
                if category_one(ch, code, member) {
                    found = true;
                }
                index += 1;
            }
            if !found {
                return false;
            }
            if index < categories.len() && categories.get(index).copied() == Some(0) {
                index += 1;
            }
        } else {
            if !category_one(ch, code, current) {
                return false;
            }
            index += 1;
        }
    }
    true
}

fn category_one(ch: u16, code: u16, category: u16) -> bool {
    let (negated, kind) = if category >= 0x8000 {
        (true, category.wrapping_neg())
    } else {
        (false, category)
    };
    let hit = if kind == SPACE_CATEGORY {
        is_space(ch)
    } else {
        code == kind
    };
    if negated { !hit } else { hit }
}

fn is_space(ch: u16) -> bool {
    matches!(ch, 0x0009 | 0x000A | 0x000B | 0x000C | 0x000D | 0x0085)
        || matches!(category_code(ch), 12..=14)
}

/// .NET `UnicodeCategory` plus one. A surrogate unit is `Cs`.
fn category_code(ch: u16) -> u16 {
    if (0xD800..=0xDFFF).contains(&ch) {
        return 17;
    }
    let Some(scalar) = char::from_u32(u32::from(ch)) else {
        return 17;
    };
    match get_general_category(scalar) {
        GeneralCategory::UppercaseLetter => 1,
        GeneralCategory::LowercaseLetter => 2,
        GeneralCategory::TitlecaseLetter => 3,
        GeneralCategory::ModifierLetter => 4,
        GeneralCategory::OtherLetter => 5,
        GeneralCategory::NonspacingMark => 6,
        GeneralCategory::SpacingMark => 7,
        GeneralCategory::EnclosingMark => 8,
        GeneralCategory::DecimalNumber => 9,
        GeneralCategory::LetterNumber => 10,
        GeneralCategory::OtherNumber => 11,
        GeneralCategory::SpaceSeparator => 12,
        GeneralCategory::LineSeparator => 13,
        GeneralCategory::ParagraphSeparator => 14,
        GeneralCategory::Control => 15,
        GeneralCategory::Format => 16,
        GeneralCategory::Surrogate => 17,
        GeneralCategory::PrivateUse => 18,
        GeneralCategory::ConnectorPunctuation => 19,
        GeneralCategory::DashPunctuation => 20,
        GeneralCategory::OpenPunctuation => 21,
        GeneralCategory::ClosePunctuation => 22,
        GeneralCategory::InitialPunctuation => 23,
        GeneralCategory::FinalPunctuation => 24,
        GeneralCategory::OtherPunctuation => 25,
        GeneralCategory::MathSymbol => 26,
        GeneralCategory::CurrencySymbol => 27,
        GeneralCategory::ModifierSymbol => 28,
        GeneralCategory::OtherSymbol => 29,
        GeneralCategory::Unassigned => 30,
        // The crate marks the enum non-exhaustive. An unknown category matches
        // no class. 0 is not a .NET category code.
        _ => 0,
    }
}

// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexParser.cs
//   src/libraries/System.Text.RegularExpressions/src/System/Text/RegularExpressions/RegexCharClass.cs
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Accept or reject a .NET regular-expression pattern, and record its tree.
//!
//! [`parse`] follows `RegexParser.Parse` for `RegexOptions.None` on the .NET
//! 10.0.14 runtime: a pattern that runtime accepts parses, and a pattern it
//! rejects produces the same `RegexParseException` text. The tree records
//! concatenation, alternation, quantifiers, capturing groups, character
//! classes, escapes, backreferences and lookaround. Declared slots are
//! `Regex.GetGroupNumbers` and `Regex.GetGroupNames`. The walk `Match.Groups`
//! enumerates is separate: its length is the slot count, and index `i` is a
//! hole unless `i` itself is a declared number, so a sparse number is never
//! visited. `osMatchString` keeps only the successful entries of that walk.
//! [`captures`] is that sequence for `Regex.Match` and `Match.NextMatch`. A
//! balancing group is refused. [`replace`] applies the `$` substitutions of
//! `Regex.Replace`. [`captures`] and [`captures_timeout`] stop each search at
//! 250 ms, and a timeout ends the match loop. [`is_match_timeout`] stops after
//! the first match. [`prepare_match`] parses a pattern once and [`MatchClock`]
//! runs many subjects under one deadline, the shape a linkset key search uses,
//! and [`prepare_match_with`] takes the [`CaseMapping`] the pin's two option
//! sets call for: `RegexOptions.None` for the script regex calls and
//! `RegexOptions.CultureInvariant` for the linkset pattern methods.
//! [`replace`] and [`replace_timeout`] share one 250 ms
//! across the whole replacement, and a timeout ends the replace loop. A
//! replacement, the copied captures and the replacement text each
//! stop at 65,536 UTF-16 code units before that text is stored, and a subject
//! stops at the cap its [`MatchBound`] carries — 65,536 by default, and a
//! caller whose subjects are bounded elsewhere raises that cap on its own
//! bound instead of refusing them. The gathered
//! capture records, including a successful group whose value is empty, stop
//! at 65,536 records. Those five bounds are Ferroan's. A null pattern is not
//! representable here; the script wrapper turns a null pattern into an empty
//! one before it compiles.

use std::fmt;

mod case_data;
mod class;
mod r#match;
mod names;
mod parse;
mod props;
mod replace;
mod tree;

use parse::Parser;

pub use r#match::{
    Capture, MatchBound, MatchClock, MatchError, PreparedMatch, captures, captures_timeout,
    is_match_bounded, is_match_timeout, prepare_match, prepare_match_with,
};
pub use replace::{replace, replace_timeout};
pub use tree::Node;

/// Most UTF-16 code units `parse` will read. .NET has no pattern-length cap.
pub const PATTERN_CHAR_LIMIT: u32 = 65_536;

/// Most nested class subtractions `parse` will walk. .NET recurses until the
/// stack runs out.
pub const CLASS_DEPTH_LIMIT: u32 = 64;

/// Most nodes on one path of the parse tree, counting the root and the leaf.
/// .NET nests until the stack runs out.
pub const TREE_DEPTH_LIMIT: u32 = 64;

/// Most UTF-16 code units in a match subject. .NET has no subject cap.
pub const SUBJECT_CHAR_LIMIT: u32 = 65_536;

/// Most UTF-16 code units in a replacement. .NET has no replacement cap.
pub const REPLACEMENT_CHAR_LIMIT: u32 = 65_536;

/// Most UTF-16 code units copied into successful captures. .NET copies every group.
pub const CAPTURE_CHAR_LIMIT: u32 = 65_536;

/// Most successful capture records stored, including an empty group.
/// .NET stores every successful group.
pub const CAPTURE_RECORD_LIMIT: u32 = 65_536;

/// Most UTF-16 code units in a replacement result. .NET has no result cap.
pub const OUTPUT_CHAR_LIMIT: u32 = 65_536;

/// The case mapping a pattern's `(?i)` folds with.
///
/// .NET has two, and the pin uses both: the script regex calls build with
/// `RegexOptions.None` (`ScriptRegex.cs` 25–26 at Pin10, whose default option
/// `osMatchString`, `osRegexIsMatch` and `iwMatchString` go through), and the
/// linkset pattern methods with `RegexOptions.CultureInvariant`
/// (`LinksetData.cs` 208, 257 and 280). A port has to keep the two apart,
/// because they answer differently.
///
/// Measured on this host's .NET 10 — SDK 10.0.114, `Environment.Version`
/// 10.0.15, the thread culture en-US — and recorded by the linkset cases
/// `case-invariant-i-family` and `case-invariant-backreference`, which hold the
/// pin's own answers. A sweep of 2,381 ordered pairs of characters, every unit
/// whose casing under the invariant, en-US or tr-TR culture, or under
/// `char.ToUpperInvariant`/`ToLowerInvariant`, gives it a partner, each pair
/// asked of the real engine under both options, found one unordered pair that
/// answers differently: U+0069 against U+0130. The current culture folds `i`,
/// `I` and U+0130 together and the invariant one folds `i` and `I` only,
/// leaving U+0130 to match itself, and the sixteen pairs of the family show the
/// same disagreement from the pattern side: `(?i)`U+0130 matches `i` and `I`
/// under the current culture and not under the invariant one, while `(?i)`U+0131
/// matches only itself under both. Setting the thread culture to the invariant
/// makes every one of those differences disappear, so the difference is the
/// option and not the host.
///
/// Every other fold the two share comes from the Unicode table in this crate's
/// `case_data` module, which is culture-independent: U+212A against `k`, U+2126
/// against U+03C9, U+212B against U+00E5, U+1E9E against `ß` and U+00C5 against
/// U+00E5 all fold under both options. The category patterns read no culture at
/// all: `\w`, `\W`, `\d`, `\s` and `[\p{L}]` hold 50,419, 15,117, 370, 25 and
/// 48,973 of the 65,536 units under en-US and under the invariant culture, with
/// no unit in one set and not the other, and none of the five answers
/// differently under the two options.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CaseMapping {
    /// `RegexOptions.None`: the current culture's mapping, which is the
    /// non-Turkish `i` mapping on the machine that wrote the atom fixture.
    #[default]
    CurrentCulture,
    /// `RegexOptions.CultureInvariant`: `i` and `I` fold only to each other and
    /// U+0130 folds to nothing.
    Invariant,
}

/// One index of `foreach (Group g in match.Groups)`.
///
/// The collection's `Count` is the number of declared slots. The enumerator
/// calls `GetGroup` with each index from zero up to that count. A missing
/// capture-map key is the empty group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnumeratedGroup {
    /// Index `number` is a declared slot. Whether it matched is a later row.
    ///
    /// `name` is the declared name from `GetGroupNames`. It is not `Group.Name`.
    /// When the capture map is sparse, `GroupCollection` labels the cached
    /// group by its implementation slot, and `Group.Name` can be empty even
    /// though this slot matched. `osMatchString` reads `Success`, `Value` and
    /// `Index`, not `Name`.
    Slot { number: i32, name: String },
    /// No declared group has this index. The entry is empty and unsuccessful,
    /// so `osMatchString` does not append it.
    Hole,
}

/// A pattern [`parse`] accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    utf16_units: usize,
    tree: Node,
    group_numbers: Vec<i32>,
    group_names: Vec<String>,
    enumerated: Vec<EnumeratedGroup>,
    case: CaseMapping,
}

impl Parsed {
    /// The case mapping this tree folded its `(?i)` with. A backreference
    /// compares at run time, so the mapping has to travel with the tree.
    pub(crate) fn case_mapping(&self) -> CaseMapping {
        self.case
    }

    /// UTF-16 code units in the pattern. Offsets in a parse error use the same
    /// index .NET uses, which is not a count of Unicode scalar values.
    #[must_use]
    pub fn utf16_units(&self) -> usize {
        self.utf16_units
    }

    /// Concatenation, alternation, quantifiers, captures and atoms.
    #[must_use]
    pub fn tree(&self) -> &Node {
        &self.tree
    }

    /// Declared slots in `Regex.GetGroupNumbers` order. Group 0 is the whole
    /// pattern. This is not the order `Match.Groups` enumerates: a number
    /// greater than or equal to [`Self::enumerated_groups`]'s length is never
    /// visited.
    #[must_use]
    pub fn group_numbers(&self) -> &[i32] {
        &self.group_numbers
    }

    /// Name for each [`Self::group_numbers`] entry. An unnamed group uses the
    /// decimal digits of its number, which is what `Regex.GetGroupNames` returns.
    #[must_use]
    pub fn group_names(&self) -> &[String] {
        &self.group_names
    }

    /// What `Match.Groups` enumerates, from index 0 through `Count - 1`.
    ///
    /// `Count` is the number of declared slots. An index that is not itself a
    /// declared number is a [`EnumeratedGroup::Hole`].
    #[must_use]
    pub fn enumerated_groups(&self) -> &[EnumeratedGroup] {
        &self.enumerated
    }
}

fn enumerate_groups(numbers: &[i32], names: &[String]) -> Result<Vec<EnumeratedGroup>, ParseError> {
    if numbers.len() != names.len() {
        return Err(ParseError::Internal);
    }
    let mut slots = std::collections::HashMap::<i32, usize>::with_capacity(numbers.len());
    for (pos, number) in numbers.iter().copied().enumerate() {
        slots.entry(number).or_insert(pos);
    }
    let mut enumerated = Vec::with_capacity(numbers.len());
    for index in 0..numbers.len() {
        let Ok(number) = i32::try_from(index) else {
            return Err(ParseError::Internal);
        };
        if let Some(pos) = slots.get(&number).copied() {
            let Some(name) = names.get(pos) else {
                return Err(ParseError::Internal);
            };
            enumerated.push(EnumeratedGroup::Slot {
                number,
                name: name.clone(),
            });
        } else {
            enumerated.push(EnumeratedGroup::Hole);
        }
    }
    Ok(enumerated)
}

/// Why [`parse`] refused a pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// The text `new Regex(pattern)` puts in `RegexParseException.Message`.
    Invalid { message: String },
    /// A Ferroan bound. This is not a .NET message.
    Limit { id: &'static str },
    /// The parser lost an invariant. A pattern the runtime accepts or rejects
    /// does not produce this.
    Internal,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ParseError::Invalid { message } => f.write_str(message),
            ParseError::Limit { id } => write!(f, "limit {id}"),
            ParseError::Internal => f.write_str("regex parser fault"),
        }
    }
}

impl std::error::Error for ParseError {}

/// Parse `pattern` the way `new Regex(pattern)` does under `RegexOptions.None`.
///
/// That is [`CaseMapping::CurrentCulture`]. [`parse_with`] takes the mapping a
/// caller names, which is what the linkset pattern methods need.
///
/// # Errors
///
/// Returns [`ParseError::Invalid`] with .NET's message, [`ParseError::Limit`]
/// when the pattern is longer than [`PATTERN_CHAR_LIMIT`] UTF-16 code units,
/// a class subtraction nests deeper than [`CLASS_DEPTH_LIMIT`], or the parse
/// tree would be deeper than [`TREE_DEPTH_LIMIT`], or [`ParseError::Internal`]
/// if the walk cannot continue.
pub fn parse(pattern: &str) -> Result<Parsed, ParseError> {
    parse_with(pattern, CaseMapping::CurrentCulture)
}

/// Parse `pattern` the way `new Regex(pattern, options)` does, where `mapping`
/// is the case mapping the pattern's `(?i)` folds with.
///
/// # Errors
///
/// The same as [`parse`]. The mapping is consulted where a `(?i)` folds a
/// literal or a class at parse time, and where a backreference that ignores case
/// compares at run time.
pub fn parse_with(pattern: &str, mapping: CaseMapping) -> Result<Parsed, ParseError> {
    let observed = u64::try_from(pattern.encode_utf16().count()).unwrap_or(u64::MAX);
    if observed > u64::from(PATTERN_CHAR_LIMIT) {
        ferroan_diag::refuse(
            ferroan_diag::REGEX_PATTERN_CHARS,
            ferroan_diag::Kind::Hard,
            u64::from(PATTERN_CHAR_LIMIT),
            observed,
            "regex.parse",
        );
        return Err(ParseError::Limit {
            id: ferroan_diag::REGEX_PATTERN_CHARS,
        });
    }
    let units: Vec<u16> = pattern.encode_utf16().collect();
    let mut parser = Parser::new(pattern, units, mapping);
    let tree = parser.parse()?;
    let group_numbers = parser.group_numbers();
    let group_names = parser.group_names();
    let enumerated = enumerate_groups(&group_numbers, &group_names)?;
    Ok(Parsed {
        utf16_units: parser.utf16_len(),
        tree,
        group_numbers,
        group_names,
        enumerated,
        case: mapping,
    })
}

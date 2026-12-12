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
//! the first match, and [`first_match_timeout`] returns that one match's
//! captures from a single search that never runs past it. [`match_count`]
//! counts `Regex.Matches`, each match inside its own 250 ms. [`escape`] writes
//! `Regex.Escape`: every metacharacter gains a backslash, and `\n`, `\r`, `\t`
//! and `\f` their two-character forms. [`replace`] and [`replace_timeout`]
//! share one 250 ms across the whole replacement, and a timeout ends the
//! replace loop. A subject, a replacement, the copied captures and the
//! replacement text each stop at 65,536 UTF-16 code units before that text is
//! stored. The gathered capture records, including a successful group whose
//! value is empty, stop at 65,536 records. Those five bounds are Ferroan's.
//! A null pattern is not representable here; the script wrapper turns a null
//! pattern into an empty one before it compiles.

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
    Capture, MatchError, captures, captures_timeout, first_match_timeout, is_match_timeout,
    match_count,
};
pub use parse::escape;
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
}

impl Parsed {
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
/// # Errors
///
/// Returns [`ParseError::Invalid`] with .NET's message, [`ParseError::Limit`]
/// when the pattern is longer than [`PATTERN_CHAR_LIMIT`] UTF-16 code units,
/// a class subtraction nests deeper than [`CLASS_DEPTH_LIMIT`], or the parse
/// tree would be deeper than [`TREE_DEPTH_LIMIT`], or [`ParseError::Internal`]
/// if the walk cannot continue.
pub fn parse(pattern: &str) -> Result<Parsed, ParseError> {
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
    let mut parser = Parser::new(pattern, units);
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
    })
}

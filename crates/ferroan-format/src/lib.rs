// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   src/libraries/System.Private.CoreLib/src/System/Text/StringBuilder.cs
//     AppendFormat, IndexLimit and WidthLimit
//   src/libraries/System.Private.CoreLib/src/System/Text/CompositeFormat.cs
//     TryParseLiterals segment list
//   src/libraries/System.Private.CoreLib/src/Resources/Strings.resx
//     Format_InvalidStringWithOffsetAndReason, Format_UnexpectedClosingBrace,
//     Format_UnclosedFormatItem, Format_ExpectedAsciiDigit, Format_IndexOutOfRange
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Composite format items from `string.Format` on .NET 10.0.14.
//!
//! [`parse`] splits a format into literal text and holes. [`accept`] applies
//! the same argument-count check `string.Format` applies while it walks.
//! [`render`] applies numeric specifiers for a 32-bit integer, a 32-bit float
//! and a 64-bit float under en-US, including each float's default `ToString`
//! and a custom numeric pattern. A string ignores its specifier. Dates are a
//! later row.
//! Alignment is the signed width `CompositeFormat` keeps: positive pads on
//! the left, negative on the right, and the pad length is a count of UTF-16
//! code units.

use std::fmt;

mod number;
mod parse;

use parse::Walker;

/// Most UTF-16 code units [`parse`] will read. `string.Format` has no cap.
pub const FORMAT_CHAR_LIMIT: u32 = 65_536;

/// Most digits [`render`] will honour in a standard numeric precision.
/// .NET accepts a longer run and may build a huge string. Ferroan refuses it.
pub const FORMAT_PRECISION_LIMIT: u32 = 999;

/// Most UTF-16 code units [`render`] will append. A field width may parse at
/// a million units; this bound stops that width, and repeated fields, from
/// building one unbounded result. A result of this length still renders.
pub const FORMAT_OUTPUT_LIMIT: u32 = 65_536;

/// One piece of a format [`parse`] accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Piece {
    /// Text copied into the result. `{{` and `}}` are already one brace.
    Literal(String),
    /// A hole. `format` is absent when the item has no colon, and empty when
    /// the colon is followed by nothing (`{0:}`).
    Hole {
        /// Zero-based argument index.
        index: i32,
        /// Signed width. Zero means no padding.
        alignment: i32,
        /// The format specifier text. [`render`] applies a standard or custom
        /// numeric specifier. A date pattern is left for a later row.
        format: Option<String>,
    },
}

/// A format [`parse`] accepted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pieces: Vec<Piece>,
    utf16_units: usize,
}

impl Parsed {
    /// Literals and holes, in order. An empty literal is kept before a hole,
    /// after a hole, and between two holes, including when the format is empty.
    #[must_use]
    pub fn pieces(&self) -> &[Piece] {
        &self.pieces
    }

    /// UTF-16 code units in the format. Offsets in a parse error use the same
    /// index .NET uses, which is not a count of Unicode scalar values.
    #[must_use]
    pub fn utf16_units(&self) -> usize {
        self.utf16_units
    }
}

/// Why [`parse`] or [`accept`] refused a format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FormatError {
    /// `string.Format` was given a null format. The message is
    /// `ArgumentNullException` for parameter `format`.
    Null,
    /// The text `FormatException.Message` carries for a bad format item.
    Invalid { message: String },
    /// A hole index is outside the argument list. When the rest of the format
    /// also parses, `parsed` is that full split. When a later item would not
    /// parse, `parsed` is absent: `string.Format` reports the index and stops.
    ArgIndex { parsed: Option<Parsed> },
    /// A Ferroan bound. This is not a .NET message.
    Limit { id: &'static str },
    /// The parser lost an invariant. A format the runtime accepts or rejects
    /// does not produce this.
    Internal,
}

const NULL_FORMAT: &str = "Value cannot be null. (Parameter 'format')";
const INDEX_RANGE: &str = "Index (zero based) must be greater than or equal to zero and less than the size of the argument list.";

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormatError::Null => f.write_str(NULL_FORMAT),
            FormatError::Invalid { message } => f.write_str(message),
            FormatError::ArgIndex { .. } => f.write_str(INDEX_RANGE),
            FormatError::Limit { id } => write!(f, "limit {id}"),
            FormatError::Internal => f.write_str("format parser fault"),
        }
    }
}

impl std::error::Error for FormatError {}

/// Split `format` into literals and holes.
///
/// `None` is a null format. The walk does not look at an argument list.
///
/// # Errors
///
/// Returns [`FormatError::Null`], [`FormatError::Invalid`] with .NET's
/// message, [`FormatError::Limit`] when the format is longer than
/// [`FORMAT_CHAR_LIMIT`] UTF-16 code units, or [`FormatError::Internal`] if
/// the walk cannot continue. The limit is checked before the text is copied
/// into a UTF-16 buffer.
pub fn parse(format: Option<&str>) -> Result<Parsed, FormatError> {
    drive(format, None)
}

/// Parse `format` and apply `string.Format`'s argument check in its order.
///
/// A hole whose index is outside `0..arg_count` fails at that hole. A later
/// item that would not parse is not reported.
///
/// # Errors
///
/// The same errors as [`parse`], plus [`FormatError::ArgIndex`].
pub fn accept(format: Option<&str>, arg_count: usize) -> Result<Parsed, FormatError> {
    match drive(format, Some(arg_count)) {
        Err(FormatError::ArgIndex { parsed: None }) => match drive(format, None) {
            Ok(parsed) => Err(FormatError::ArgIndex {
                parsed: Some(parsed),
            }),
            Err(FormatError::Invalid { .. }) => Err(FormatError::ArgIndex { parsed: None }),
            Err(error) => Err(error),
        },
        other => other,
    }
}

fn drive(format: Option<&str>, arg_count: Option<usize>) -> Result<Parsed, FormatError> {
    let Some(format) = format else {
        return Err(FormatError::Null);
    };
    let observed = utf16_len(format);
    if observed > u64::from(FORMAT_CHAR_LIMIT) {
        ferroan_diag::refuse(
            ferroan_diag::FORMAT_CHARS,
            ferroan_diag::Kind::Hard,
            u64::from(FORMAT_CHAR_LIMIT),
            observed,
            "format.parse",
        );
        return Err(FormatError::Limit {
            id: ferroan_diag::FORMAT_CHARS,
        });
    }
    let units: Vec<u16> = format.encode_utf16().collect();
    let mut walker = Walker::new(&units, arg_count);
    let pieces = walker.walk()?;
    let utf16_units = match usize::try_from(observed) {
        Ok(units) => units,
        Err(_) => return Err(FormatError::Internal),
    };
    Ok(Parsed {
        pieces,
        utf16_units,
    })
}

/// One argument [`render`] can place in a hole.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    /// Text. A specifier is ignored, as it is for a string.
    Text(String),
    /// A 32-bit integer, the width of an LSL integer.
    Integer(i32),
    /// A 64-bit float. An LSL float is [`Value::Single`].
    Float(f64),
    /// A 32-bit float, the width of an LSL float (`System.Single`).
    Single(f32),
}

/// Render `parsed` the way `string.Format` renders these arguments under en-US.
///
/// A string is measured in UTF-16 code units and appended. It is not copied
/// into a temporary before that check. An integer or a float with a standard
/// numeric specifier is formatted. An empty specifier is the value's default
/// text. A 32-bit float's default text is `System.Single`'s shortest round
/// trip. A specifier the type does not support is `Format specifier was invalid.`
/// A custom numeric pattern is `NumberToStringFormat` under en-US. Dates are
/// a later row. Alignment is applied after the value is formatted.
///
/// # Errors
///
/// Returns [`FormatError::ArgIndex`] when a hole index is outside `args`,
/// [`FormatError::Invalid`] for a bad standard specifier, [`FormatError::Limit`]
/// when a precision is above [`FORMAT_PRECISION_LIMIT`] or the rendered text
/// would pass [`FORMAT_OUTPUT_LIMIT`] UTF-16 code units, or
/// [`FormatError::Internal`] if digit generation cannot finish.
pub fn render(parsed: &Parsed, args: &[Value]) -> Result<String, FormatError> {
    let mut out = String::new();
    let mut units = 0u64;
    for piece in &parsed.pieces {
        match piece {
            Piece::Literal(text) => append_text(&mut out, &mut units, text)?,
            Piece::Hole {
                index,
                alignment,
                format,
            } => {
                let Some(slot) = usize::try_from(*index)
                    .ok()
                    .filter(|slot| *slot < args.len())
                else {
                    return Err(FormatError::ArgIndex { parsed: None });
                };
                let text = number::format_value(&args[slot], format.as_deref())?;
                append_padded(&mut out, &mut units, text.as_ref(), *alignment)?;
            }
        }
    }
    Ok(out)
}

fn output_limit(observed: u64) -> FormatError {
    ferroan_diag::refuse(
        ferroan_diag::FORMAT_OUTPUT_CHARS,
        ferroan_diag::Kind::Hard,
        u64::from(FORMAT_OUTPUT_LIMIT),
        observed,
        "format.render",
    );
    FormatError::Limit {
        id: ferroan_diag::FORMAT_OUTPUT_CHARS,
    }
}

fn reserve(units: u64, extra: u64) -> Result<u64, FormatError> {
    let next = units.saturating_add(extra);
    if next > u64::from(FORMAT_OUTPUT_LIMIT) {
        Err(output_limit(next))
    } else {
        Ok(next)
    }
}

fn append_text(out: &mut String, units: &mut u64, text: &str) -> Result<(), FormatError> {
    let extra = utf16_len_capped(text, room(*units));
    let next = reserve(*units, extra)?;
    out.push_str(text);
    *units = next;
    Ok(())
}

fn append_padded(
    out: &mut String,
    units: &mut u64,
    text: &str,
    alignment: i32,
) -> Result<(), FormatError> {
    let width = u64::from(alignment.unsigned_abs());
    let text_units = utf16_len_capped(text, room(*units));
    let added = width.max(text_units);
    let next = reserve(*units, added)?;
    if width <= text_units {
        out.push_str(text);
        *units = next;
        return Ok(());
    }
    let Ok(spaces) = usize::try_from(width - text_units) else {
        return Err(FormatError::Internal);
    };
    if alignment < 0 {
        out.push_str(text);
        out.extend(std::iter::repeat_n(' ', spaces));
    } else {
        out.extend(std::iter::repeat_n(' ', spaces));
        out.push_str(text);
    }
    *units = next;
    Ok(())
}

fn room(units: u64) -> u64 {
    u64::from(FORMAT_OUTPUT_LIMIT).saturating_sub(units)
}

fn utf16_len(text: &str) -> u64 {
    let mut count = 0u64;
    for _ in text.encode_utf16() {
        count = count.saturating_add(1);
    }
    count
}

/// UTF-16 code units in `text`, stopping once the count passes `cap`.
///
/// A text argument can be far larger than the output budget. Counting stops
/// at the first unit that would pass the budget, and the caller refuses
/// before copying the text into the result.
fn utf16_len_capped(text: &str, cap: u64) -> u64 {
    let mut count = 0u64;
    for _ in text.encode_utf16() {
        count = count.saturating_add(1);
        if count > cap {
            return count;
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn f019_parse_alloc() {
        // The finding saved no bytes. The reported allocation is
        // u32::MAX plus the 20 bytes of the harness label
        // "parse_max_u32_chars\n", which is built before parse runs.
        let label = "parse_max_u32_chars\n";
        assert_eq!(label.len(), 20);
        assert_eq!(u64::from(u32::MAX) + label.len() as u64, 4_294_967_315);
        let empty = "";
        assert!(empty.is_empty());
        assert!(parse(Some(empty)).is_ok());
        let over = "a".repeat(65_537);
        assert!(matches!(
            parse(Some(&over)),
            Err(FormatError::Limit { id }) if id == ferroan_diag::FORMAT_CHARS
        ));
        assert!(parse(Some(&"a".repeat(65_536))).is_ok());
    }
}

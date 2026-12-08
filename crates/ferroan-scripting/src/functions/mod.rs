// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
//
// Ported from LSL_Api.cs
// Massively adapted by InWorldz, LLC in March 2011
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite LSLSystemAPI.cs 1-6 and the 2015 notice at 8-37. The full Halcyon terms
// are also in licenses/Halcyon.txt; NOTICE.md records the Phlox.ScriptEngine
// Apache-2.0 origin, licenses/Phlox.txt.
//
// From HalcyonGrid/phlox (Source/Halcyon.Phlox/Types/LSLList.cs, commit e805a56).
// Licence: Apache License 2.0, see ThirdPartyLicenses/Phlox.txt and licenses/Phlox.txt.
// Modified 2026 by Legion Builds.
//
// Ported to Rust for Ferroan from
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs 16453-16612
//     (iwParseString2List, ParseString2ListApply, AutoCastString)
//   Source/InWorldz.Phlox/Types/LSLList.cs 414-434
//     (GetLSLIntegerItem, the args value read)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// This file was changed: it keeps the parse walk, the argument clamp, the
// apply step and the auto-cast of those sources. The culture-sensitive
// search, the .NET number rules and the OpenMetaverse parsers live in net.rs
// and omv.rs beside this file. Ferroan changes: Copyright (c) 2026 Ferroan
// contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Phlox's `iwParseString2List` (P4.F2.8, Q362) and the LSL value it moves.
//!
//! [`iw_parse_string2_list`] is the Halcyon extended parser: separators are
//! consumed, spacers are kept, and the `args` list clamps `keepnulls`,
//! `trimstrings`, `maxsplits`, `capitalize` and `autocast`. Two behaviours
//! the row names are reproduced as written: both delimiter lists empty
//! returns the empty list even for a non-empty source (16511-16513), and the
//! `maxsplits` break at 16558 leaves the delimiter in the tail. The
//! culture-sensitive calls those lines make are [`net::culture_index_of`],
//! [`net::try_parse_integer`], [`net::try_parse_float`] and the OpenMetaverse
//! parsers in [`omv`], each recording what the pin's .NET 10 does.
//!
//! The walk indexes characters. C# indexes UTF-16 code units, which is one
//! unit per character for every case the recording carries; docs/found/Q362.md
//! records the astral-plane difference.
//!
//! The recording is `fixtures/script-oracle/parsestring2list.txt`, written by
//! `tools/script-oracle` on the real Phlox engine at the pin
//! (`cargo xtask script-oracle generate`), and
//! [`the_parse_string2list_cases_match_the_phlox_recording`] compares every
//! case against it.

mod net;
mod omv;

/// One element of an LSL list, the way Phlox stores it: `LSLList.Data` is an
/// `object[]` of `int`, `float`, `string`, `Vector3` or `Quaternion`. An LSL
/// script cannot build a nested list, and a key is a string.
#[derive(Clone, Debug, PartialEq)]
pub enum LslValue {
    Int(i32),
    Float(f32),
    Str(String),
    Vector([f32; 3]),
    Rotation([f32; 4]),
}

/// What [`iw_parse_string2_list`] can throw the way Phlox throws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IwParseError {
    /// `Encoding.CastToInt` read a hex arg value whose leading spaces shift
    /// `Substring(2)` onto a non-hex character; the `FormatException` is not
    /// caught, so the scheduler stops the script (Encoding.cs 45-83, probed
    /// at Q362). The field is the substring .NET tried to parse.
    CastToIntFormat { parsed: String },
    /// The walk's `Substring(cindex + cdeli.Length)` (16574-16575) read past
    /// the end of the source. The culture-aware match can end before the
    /// delimiter's own characters when the delimiter carries completely
    /// ignorable characters the source never had to carry (probed at the Q362
    /// review: `"ab".IndexOf("a\u{200B}b")` is 0, and an all-ignorable
    /// delimiter matches vacuously even on the source the walk has emptied),
    /// so `cindex + cdeli.Length` can exceed `src.Length`. C# throws
    /// `ArgumentOutOfRangeException` there, nothing in the method catches it,
    /// and the engine stops the script — the same path as
    /// [`IwParseError::CastToIntFormat`], recorded as TB254. The fields are
    /// the start index the call asked for and the length of the source it
    /// read.
    SubstringOutOfRange { start_index: usize, length: usize },
}

impl std::fmt::Display for IwParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CastToIntFormat { parsed } => {
                write!(
                    f,
                    "The input string '{parsed}' was not in a correct format."
                )
            }
            Self::SubstringOutOfRange { .. } => {
                // The .NET 10 message the verbatim walk probe printed.
                write!(
                    f,
                    "startIndex cannot be larger than length of string. (Parameter 'startIndex')"
                )
            }
        }
    }
}

impl std::error::Error for IwParseError {}

/// Phlox's `iwParseString2List` (`LSLSystemAPI.cs` 16453-16585) at the pin.
///
/// `src` is the source string, `separators` and `spacers` the two delimiter
/// lists and `args` the option pairs. The result is the parsed list; the
/// throws are [`IwParseError::CastToIntFormat`] and
/// [`IwParseError::SubstringOutOfRange`].
pub fn iw_parse_string2_list(
    src: &str,
    separators: &[LslValue],
    spacers: &[LslValue],
    args: &[LslValue],
) -> Result<Vec<LslValue>, IwParseError> {
    // 16456: a null or empty source is the empty list.
    if src.is_empty() {
        return Ok(Vec::new());
    }
    let mut ret: Vec<LslValue> = Vec::new();
    // The kept spacers, in the source order the C# List<object> holds.
    let mut spacers_kept: Vec<&LslValue> = Vec::new();

    let mut keep_nulls = false;
    let mut trim_string = 0;
    let mut max_splits = 0;
    let mut total_splits = 0;
    let mut do_capitalize = 0;
    let mut auto_cast = 0;

    // 16467-16493: the args walk pairs. Only a string element is a name; its
    // value reads through GetLSLIntegerItem, which is where the
    // CastToIntFormat throw comes from. The last odd element has no value and
    // reads as 0.
    let mut index = 0;
    while index < args.len() {
        let name = match args.get(index) {
            Some(LslValue::Str(text)) => text.clone(),
            _ => {
                index += 2;
                continue;
            }
        };
        // 16472: ToLower() under the current culture. The ASCII names match
        // Rust's lowercase; the non-ASCII difference is docs/found/Q362.md.
        let arg_name = name.to_lowercase();
        let value = args.get(index + 1);
        match arg_name.as_str() {
            "keepnulls" => keep_nulls = lsl_integer_item(value)? == 1,
            "trimstrings" => {
                let mut mode = lsl_integer_item(value)?;
                if !(0..=3).contains(&mode) {
                    mode = 0;
                }
                trim_string = mode;
            }
            "maxsplits" => {
                let mut splits = lsl_integer_item(value)?;
                if splits < 0 {
                    splits = 0;
                }
                max_splits = splits;
            }
            "capitalize" => {
                let mut mode = lsl_integer_item(value)?;
                if !(0..=2).contains(&mode) {
                    mode = 0;
                }
                do_capitalize = mode;
            }
            "autocast" => {
                let mut mode = lsl_integer_item(value)?;
                if !(1..=2).contains(&mode) {
                    mode = 0;
                }
                auto_cast = mode;
            }
            _ => {}
        }
        index += 2;
    }

    // 16496-16514: the spacer list. A spacer equal to a separator is dropped;
    // both lists empty returns what the result holds so far, which is empty,
    // even when the source is not. That return is the behaviour the row names.
    if !spacers.is_empty() && !separators.is_empty() {
        for spacer in spacers {
            let found = separators.iter().any(|sep| display(sep) == display(spacer));
            if !found {
                spacers_kept.push(spacer);
            }
        }
    } else if !spacers.is_empty() {
        spacers_kept.extend(spacers.iter());
    } else if separators.is_empty() {
        return Ok(ret);
    }

    // 16516-16518: separators first, then the kept spacers.
    let delimiters: Vec<String> = separators
        .iter()
        .chain(spacers_kept.iter().copied())
        .map(display)
        .collect();

    // The walk works in chars, the C# walk works in UTF-16 code units.
    let mut source: Vec<char> = src.chars().collect();

    loop {
        let mut dfound = false;
        let mut cindex: Option<usize> = None;
        let mut cdeli = String::new();
        for ds in &delimiters {
            // 16529: an empty delimiter string is skipped.
            if ds.is_empty() {
                continue;
            }
            // 16530: the culture-sensitive IndexOf, which on the pin's .NET 10
            // with ICU skips the completely ignorable characters net.rs lists.
            let ds_chars: Vec<char> = ds.chars().collect();
            if let Some(found) = net::culture_index_of(&source, &ds_chars) {
                // 16533: an equal index keeps the first delimiter in the
                // combined array.
                let keep = match cindex {
                    None => true,
                    Some(current) => current > found,
                };
                if keep {
                    cindex = Some(found);
                    cdeli = ds.clone();
                }
                dfound = true;
            }
        }
        if let Some(cindex) = cindex {
            if cindex > 0 {
                let head: String = source[..cindex].iter().collect();
                let temp = apply(&head, trim_string, do_capitalize);
                if !temp.is_empty() || keep_nulls {
                    total_splits += 1;
                    ret.push(if auto_cast > 0 {
                        auto_cast_string(&temp)?
                    } else {
                        LslValue::Str(temp)
                    });
                }
            } else {
                // 16552-16557: cindex is 0 here, so the C# keepNulls arm of
                // the condition cannot be reached. A leading or doubled
                // separator always keeps the empty field; the comment cites
                // Halcyon.
                total_splits += 1;
                ret.push(LslValue::Str(String::new()));
            }
            if max_splits > 0 && total_splits >= max_splits {
                // 16558: this break leaves the delimiter in the tail
                // (Substring(cindex), not past it). The recording carries it.
                source = source[cindex..].to_vec();
                break;
            }

            // 16560-16573: a spacer delimiter is emitted after its field. The
            // emptiness test reads the applied text; the emitted element is
            // the raw spacer unless autocast is 2, which casts it.
            for spacer in &spacers_kept {
                if display(spacer) == cdeli {
                    let temp = apply(&cdeli, trim_string, do_capitalize);
                    if !temp.is_empty() || keep_nulls {
                        total_splits += 1;
                        ret.push(if auto_cast == 2 {
                            auto_cast_string(&cdeli)?
                        } else {
                            LslValue::Str(cdeli.clone())
                        });
                    }
                    break;
                }
            }
            let next = cindex + cdeli.chars().count();
            // 16574-16575: the Substring reads past the end when the match
            // ended before the delimiter's own characters — a delimiter
            // carrying ignorable characters, or an all-ignorable one on the
            // source the walk emptied (probed at the Q362 review, TB254).
            // C# throws ArgumentOutOfRangeException there and nothing catches
            // it, so the port surfaces the same stop instead of slicing. The
            // 16558 break above precedes the Substring and never needs this:
            // cindex is always within the source.
            if next > source.len() {
                return Err(IwParseError::SubstringOutOfRange {
                    start_index: next,
                    length: source.len(),
                });
            }
            if max_splits > 0 && total_splits >= max_splits {
                // 16574: this break consumes the delimiter.
                source = source[next..].to_vec();
                break;
            }
            // 16575.
            source = source[next..].to_vec();
            if max_splits > 0 && total_splits >= max_splits {
                // 16576: already consumed above.
                break;
            }
        }
        // 16578: while (dfound).
        if !dfound {
            break;
        }
    }

    // 16580-16582: the tail. autocast 1 leaves it a string; only 2 casts it.
    let tail: String = source.iter().collect();
    let tail = apply(&tail, trim_string, do_capitalize);
    if !tail.is_empty() || keep_nulls {
        ret.push(if auto_cast > 1 {
            auto_cast_string(&tail)?
        } else {
            LslValue::Str(tail)
        });
    }
    Ok(ret)
}

/// `ParseString2ListApply` (16588-16595): the trim, then the capitalization.
/// An empty string comes back as it is. `llStringTrim` (15807-15818) takes
/// mode 1 for the head, 2 for the tail and 3 for both; the arg walk clamps
/// the mode to 0..=3, so the `_` arm is the clamp's 0.
fn apply(text: &str, trim_string: i32, do_capitalize: i32) -> String {
    if text.is_empty() {
        return String::new();
    }
    let mut out = text.to_string();
    if trim_string != 0 {
        out = match trim_string {
            1 => out.trim_start().to_string(),
            2 => out.trim_end().to_string(),
            3 => out.trim().to_string(),
            _ => out,
        };
    }
    // 16592-16593: ToUpper/ToLower under the current culture. The ASCII text
    // the recording carries matches Rust's case mapping; the non-ASCII
    // difference (İ, ß, ﬁ) is docs/found/Q362.md.
    if do_capitalize == 1 {
        out = out.to_uppercase();
    } else if do_capitalize == 2 {
        out = out.to_lowercase();
    }
    out
}

/// `AutoCastString` (16598-16612): one dot tries a float, zero dots try an
/// int, angle brackets with two commas try a vector and with three a
/// rotation, and a 36-character string tries a UUID, which is stored back as
/// a string. A field that fails the parse stays a string.
fn auto_cast_string(text: &str) -> Result<LslValue, IwParseError> {
    if text.is_empty() {
        return Ok(LslValue::Str(text.to_string()));
    }
    let chars: Vec<char> = text.chars().collect();
    // 16601: the dot count is Length minus the length without the dots.
    let dot_count = chars.iter().filter(|c| **c == '.').count();
    if dot_count == 1 {
        // 16602: float.TryParse under the current culture, the default
        // NumberStyles (Float and AllowThousands).
        if let Some(value) = net::try_parse_float(text) {
            return Ok(LslValue::Float(value));
        }
    } else if dot_count == 0 {
        // 16603: int.TryParse, NumberStyles.Integer.
        if let Some(value) = net::try_parse_integer(text) {
            return Ok(LslValue::Int(value));
        }
    }
    if text.starts_with('<') && text.ends_with('>') {
        // 16604-16609: the component counts. The parsers are the pinned
        // OpenMetaverse walks, with their en-US NumberStyles.Float components.
        let commas = chars.iter().filter(|c| **c == ',').count();
        // A parse that fails falls through to the UUID check, as 16607-16609
        // does: the commas==2 arm never tries the rotation and the other way
        // round.
        if commas == 2
            && let Some(value) = omv::vector3_try_parse(text)
        {
            return Ok(LslValue::Vector(value));
        } else if commas == 3
            && let Some(value) = omv::quaternion_try_parse(text)
        {
            return Ok(LslValue::Rotation(value));
        }
    }
    if chars.len() == 36 {
        // 16610: UUID.TryParse, and the key is stored back as the dashed
        // lowercase text UUID.ToString() writes.
        if let Some(canonical) = omv::uuid_try_parse(text) {
            return Ok(LslValue::Str(canonical));
        }
    }
    Ok(LslValue::Str(text.to_string()))
}

/// `GetLSLIntegerItem` (`LSLList.cs` 414-434) for one args value: a missing
/// index or another type is 0, an int is itself, a float goes through
/// `LslConvert.FloatToInteger` and a string through `Encoding.CastToInt`,
/// which is this helper's one throw.
fn lsl_integer_item(item: Option<&LslValue>) -> Result<i32, IwParseError> {
    match item {
        None => Ok(0),
        Some(LslValue::Int(value)) => Ok(*value),
        Some(LslValue::Float(value)) => Ok(net::float_to_integer(*value)),
        Some(LslValue::Str(text)) => {
            net::cast_to_int(text).map_err(|parsed| IwParseError::CastToIntFormat { parsed })
        }
        _ => Ok(0),
    }
}

/// `object.ToString()` on a list element, the form the delimiter comparison
/// and the search read (16503, 16528, 16563). An int is its digits and a
/// string is itself. A Vector3 has no ToString override at the pin, so
/// `object.ToString()` writes its type name — two vector delimiters compare
/// equal there, as they do here. A rotation writes `Quaternion.ToString()`
/// (Quaternion.cs 1350-1363), the four components in the default float form.
/// A float or rotation delimiter is outside the recording; see [`float_text`].
fn display(value: &LslValue) -> String {
    match value {
        LslValue::Int(value) => value.to_string(),
        LslValue::Str(text) => text.clone(),
        LslValue::Float(value) => float_text(*value),
        LslValue::Vector(_) => "OpenMetaverse.Types.Vector3".to_string(),
        LslValue::Rotation(q) => format!(
            "<{}, {}, {}, {}>",
            float_text(q[0]),
            float_text(q[1]),
            float_text(q[2]),
            float_text(q[3])
        ),
    }
}

/// `float.ToString()` under the harness culture: the shortest round-trip
/// digits, and "NaN" / "Infinity" for the specials (probe2). Rust's Display
/// writes the specials "NaN" and "inf" and never switches to E notation, so
/// the specials are mapped here; the notation difference at extreme
/// magnitudes is documented in docs/found/Q362.md, and no delimiter in the
/// recording is a float.
fn float_text(value: f32) -> String {
    if value.is_nan() {
        "NaN".to_string()
    } else if value.is_infinite() {
        if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
    } else {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The element as the pin's `llGetListEntryType` and `llList2String`
    /// read it: the type code, then the text. A string that parses as a UUID
    /// reports TYPE_KEY (4); the float, vector and rotation texts are the
    /// six-digit forms (`Encoding.Fixed`, F6).
    fn render(value: &LslValue) -> (i32, String) {
        match value {
            LslValue::Int(i) => (1, i.to_string()),
            LslValue::Float(f) => (2, net::fixed_six(*f)),
            LslValue::Str(s) => {
                if omv::uuid_try_parse(s).is_some() {
                    (4, s.clone())
                } else {
                    (3, s.clone())
                }
            }
            LslValue::Vector(v) => (
                5,
                format!(
                    "<{}, {}, {}>",
                    net::fixed_six(v[0]),
                    net::fixed_six(v[1]),
                    net::fixed_six(v[2])
                ),
            ),
            LslValue::Rotation(q) => (
                6,
                format!(
                    "<{}, {}, {}, {}>",
                    net::fixed_six(q[0]),
                    net::fixed_six(q[1]),
                    net::fixed_six(q[2]),
                    net::fixed_six(q[3])
                ),
            ),
        }
    }

    #[test]
    fn an_empty_source_is_the_empty_list() {
        let out = iw_parse_string2_list(
            "",
            &[LslValue::Str("a".into())],
            &[LslValue::Str("b".into())],
            &[],
        )
        .expect("no throw");
        assert!(out.is_empty());
    }

    #[test]
    fn both_delimiter_lists_empty_return_the_empty_list_for_any_source() {
        // The row's behaviour: 16511-16513 returns before the walk.
        let out = iw_parse_string2_list("hello,world", &[], &[], &[]).expect("no throw");
        assert!(out.is_empty());
    }

    #[test]
    fn a_hex_arg_value_with_a_leading_space_throws() {
        // Encoding.CastToInt's uncaught FormatException (docs/found/Q362.md).
        let err = iw_parse_string2_list(
            "a",
            &[LslValue::Str(",".into())],
            &[],
            &[
                LslValue::Str("autocast".into()),
                LslValue::Str(" 0x1F".into()),
            ],
        )
        .expect_err("the throw");
        assert_eq!(
            err,
            IwParseError::CastToIntFormat {
                parsed: "x1F".to_string()
            }
        );
    }

    /// The Q362 review probe (TB254, docs/found/Q362.md): a delimiter whose
    /// ignorable characters run past the end of the source matches at 0, and
    /// the 16574-16575 Substring then reads out of range. The verbatim walk
    /// on .NET 10 under the harness culture threw
    /// `ArgumentOutOfRangeException` at that Substring for every shape
    /// below; the port surfaces the same stop instead of slicing.
    #[test]
    fn a_delimiter_past_the_end_of_the_source_throws() {
        // The source, the delimiter, the start index the C# Substring asked
        // for, and the source length at the throw.
        let cases: &[(&str, &str, usize, usize)] = &[
            ("ab", "a\u{200B}b", 3, 2),
            ("ab", "ab\u{200B}", 3, 2),
            ("ab", "ab\u{FEFF}", 3, 2),
            ("a", "\u{200B}\u{200B}", 2, 1),
            ("axb", "\u{200B}\u{200B}", 2, 1),
            ("axb", "\u{200B}", 1, 0),
        ];
        for (src, ds, start, len) in cases {
            let err = iw_parse_string2_list(src, &[LslValue::Str((*ds).into())], &[], &[])
                .expect_err("the throw");
            assert_eq!(
                err,
                IwParseError::SubstringOutOfRange {
                    start_index: *start,
                    length: *len
                },
                "src {src:?} ds {ds:?}"
            );
        }
    }

    /// The 16558 break precedes the throwing Substring: the verbatim walk
    /// completed with maxsplits 1 (the probe's ret was the empty field and
    /// "ab"), so the port returns that list instead of an error.
    #[test]
    fn the_maxsplits_break_completes_before_the_out_of_range_substring() {
        let out = iw_parse_string2_list(
            "ab",
            &[LslValue::Str("a\u{200B}b".into())],
            &[],
            &[LslValue::Str("maxsplits".into()), LslValue::Int(1)],
        )
        .expect("the break completes");
        assert_eq!(
            out,
            vec![
                LslValue::Str(String::new()),
                LslValue::Str("ab".to_string())
            ]
        );
    }

    #[test]
    fn a_spacer_that_equals_a_separator_is_dropped() {
        // 16496-16505: the equal spacer is not in the kept list, so it is not
        // emitted after the field; the other spacer is.
        let out = iw_parse_string2_list(
            "a,b|c",
            &[LslValue::Str(",".into())],
            &[LslValue::Str(",".into()), LslValue::Str("|".into())],
            &[],
        )
        .expect("no throw");
        let rendered: Vec<_> = out.iter().map(render).collect();
        assert_eq!(
            rendered,
            vec![
                (3, "a".to_string()),
                (3, "b".to_string()),
                (3, "|".to_string()),
                (3, "c".to_string()),
            ]
        );
    }

    /// The P4.F2.8 recording against the Phlox engine (Q362). Every `in` line
    /// is what the tool passed the engine; every `out` and `elem` line is
    /// what the engine said. The Rust walk must reproduce all of it.
    #[test]
    fn the_parse_string2list_cases_match_the_phlox_recording() {
        let text = include_str!("../../../../fixtures/script-oracle/parsestring2list.txt");
        let cases = parse_recording(text);
        assert_eq!(cases.len(), 11, "the recording carries eleven cases");
        for case in &cases {
            let separators = decode_items(&case.seps);
            let spacers = decode_items(&case.spacers);
            let args = decode_items(&case.args);
            let out = iw_parse_string2_list(&case.src, &separators, &spacers, &args)
                .unwrap_or_else(|e| panic!("case {} threw: {e}", case.n));
            let rendered: Vec<(i32, String)> = out.iter().map(render).collect();
            assert_eq!(
                rendered.len(),
                case.out,
                "case {} count: Phlox said {}, Ferroan returned {}",
                case.n,
                case.out,
                rendered.len()
            );
            for (index, (expected_type, expected_text)) in case.elems.iter().enumerate() {
                let (got_type, got_text) = &rendered[index];
                assert_eq!(
                    (*got_type, got_text.as_str()),
                    (*expected_type, expected_text.as_str()),
                    "case {} elem {}",
                    case.n,
                    index
                );
            }
        }
    }

    struct RecordedCase {
        n: i32,
        src: String,
        seps: Vec<String>,
        spacers: Vec<String>,
        args: Vec<String>,
        out: usize,
        elems: Vec<(i32, String)>,
    }

    fn parse_recording(text: &str) -> Vec<RecordedCase> {
        let mut cases: Vec<RecordedCase> = Vec::new();
        for line in text.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.first().copied() {
                None | Some("pin") | Some("engine") | Some("script") => {}
                Some("case") => {
                    let n: i32 = words
                        .get(1)
                        .copied()
                        .expect("the case number")
                        .parse()
                        .expect("the case number");
                    match words.get(2).copied() {
                        Some("in") => {
                            let case = last(&mut cases, n);
                            // src <t> seps <t> spacers <t> args <t>
                            let mut it = words[3..].iter();
                            while let Some(key) = it.next() {
                                let value = it
                                    .next()
                                    .unwrap_or_else(|| panic!("case {n} in line ends at {key}"));
                                match *key {
                                    "src" => case.src = decode_text(value),
                                    "seps" => case.seps = split_items(value),
                                    "spacers" => case.spacers = split_items(value),
                                    "args" => case.args = split_items(value),
                                    other => panic!("case {n} in has {other}"),
                                }
                            }
                        }
                        Some("out") => {
                            let k: &str = words.get(3).copied().expect("the count");
                            last(&mut cases, n).out = k.parse().expect("the count");
                        }
                        Some("elem") => {
                            let case = last(&mut cases, n);
                            let i: &str = words.get(3).copied().expect("the element number");
                            let index: usize = i.parse().expect("the element number");
                            assert_eq!(index, case.elems.len(), "case {n} elem lines are in order");
                            let t: &str = words.get(4).copied().expect("the type");
                            let value: &str = words.get(5).copied().expect("the element text");
                            case.elems
                                .push((t.parse().expect("the type"), decode_text(value)));
                        }
                        _ => cases.push(RecordedCase {
                            n,
                            src: String::new(),
                            seps: Vec::new(),
                            spacers: Vec::new(),
                            args: Vec::new(),
                            out: 0,
                            elems: Vec::new(),
                        }),
                    }
                }
                other => panic!("unread recording line: {other:?}"),
            }
        }
        cases
    }

    fn last(cases: &mut [RecordedCase], n: i32) -> &mut RecordedCase {
        cases
            .iter_mut()
            .find(|case| case.n == n)
            .unwrap_or_else(|| panic!("no case {n}"))
    }

    fn split_items(value: &str) -> Vec<String> {
        if value == "-" {
            return Vec::new();
        }
        value.split(',').map(str::to_string).collect()
    }

    fn decode_items(tokens: &[String]) -> Vec<LslValue> {
        tokens
            .iter()
            .map(|token| {
                let mut chars = token.chars();
                match (chars.next(), chars.as_str()) {
                    (Some('s'), text) => LslValue::Str(decode_text(text)),
                    (Some('i'), number) => LslValue::Int(number.parse().expect("the integer item")),
                    _ => panic!("an item is s<hex> or i<decimal>: {token}"),
                }
            })
            .collect()
    }

    fn decode_text(value: &str) -> String {
        if value == "-" {
            return String::new();
        }
        let bytes: Vec<u8> = (0..value.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&value[i..i + 2], 16).expect("hex bytes"))
            .collect();
        String::from_utf8(bytes).expect("the recorded text is UTF-8")
    }
}

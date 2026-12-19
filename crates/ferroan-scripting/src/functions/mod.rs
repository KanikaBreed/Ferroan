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
// SPDX-License-Identifier: MIT

//! Phlox's `iwParseString2List` (P4.F2.8, Q362) and the LSL value it moves.
//!
//! [`iw_parse_string2_list`] is the Halcyon extended parser: separators are
//! consumed, spacers are kept, and the `args` list clamps `keepnulls`,
//! `trimstrings`, `maxsplits`, `capitalize` and `autocast`. Two behaviours
//! the row names are reproduced as written: both delimiter lists empty
//! returns the empty list even for a non-empty source (16511-16513), and the
//! `maxsplits` break at 16558 leaves the delimiter in the tail. The
//! culture-sensitive calls those lines make are [`net::culture_search`] over
//! [`net::culture_target`], [`net::try_parse_integer`], [`net::try_parse_float`]
//! and the OpenMetaverse parsers in [`omv`], each recording what the pin's
//! .NET 10 does.
//!
//! The walk indexes UTF-16 code units, as the C# walk does: the match offset
//! and the `Substring` advance are unit counts, and the search
//! ([`net::culture_target`] and [`net::culture_search`]) compares code
//! points canonically decomposed against the 962 probed ignorable ones. A
//! decomposed match can consume fewer units than its delimiter spans, so the
//! advance can land inside a surrogate pair; C# keeps the orphaned unit in
//! the tail, and a Rust string has no orphan, so it reads back as U+FFFD
//! (docs/found/Q362.md records the probe and the divergence).
//!
//! The five bounds the row needs (docs/LIMITS.md, `script.parse-*`) are
//! Ferroan refusals: Phlox has no cap here, the four heap-derived bounds stop
//! the port before it allocates what the 1024 KiB script heap could not hold,
//! and `script.parse-search-steps` stops the delimiter search's work — the
//! scan the memory bounds leave open, which is about 2.7e11 comparisons for a
//! 524,288-unit source against a 524,287-unit delimiter — before it stalls
//! the script thread, which cannot preempt the synchronous function. Every
//! refusal reports through ferroan-diag with [`IwParseError::OverBudget`].
//!
//! The recording is `fixtures/script-oracle/parsestring2list.txt`, written by
//! `tools/script-oracle` on the real Phlox engine at the pin
//! (`cargo xtask script-oracle generate`), and
//! [`the_parse_string2list_cases_match_the_phlox_recording`] compares every
//! case against it.

mod collation_tables;
mod dotnet_sort;
mod dotnet_tables;
mod formatstrings;
mod list_sort;
mod lists;
mod local_time;
mod net;
mod numeric;
pub(crate) mod omv;
// The four `osAES` bodies of P4.F1.15 (Q353), beside the string bodies they
// read the engine's bytes through.
mod ossl_aes;
// P4.G16.1's eleven draw bodies (Q522): Q432d's four as its need 2 worked
// example — both `osDrawLine` forms and the two polygon calls, the pure
// path's first list-carrying bindings — and Q522's seven: `osMovePen`,
// `osDrawText`, the four sized shapes and `osDrawImage`.
mod ossl_draw;
// The three `osSetPenColor` bodies of P4.G16.2's worked example (Q523, via
// Q432d need 3): the colour-name, vector and vector-plus-alpha forms, the
// pure path's first float and vector arguments.
mod ossl_pen_color;
// The twelve plain string helpers of P4.F1.12 (Q346), and the collation
// tables their culture-aware `StartsWith` and `EndsWith` read.
mod ossl_strings;
// The six deprecated host calls of Q492 (P4.G10.6): the four particle bursts
// and the prim URL pair, all six stubs at the pin.
mod prim_url;
// The four regex calls of P4.F1.13 (Q347), against the `ferroan-regex`
// engine; the module doc carries the pin's bodies, the shouts and the stops.
mod regex;
// The two RSA bodies of P4.F1.10 (Q344), `llSignRSA` and `llVerifyRSA`.
mod rsa;
// The merge of origin/main into this branch met the two `functions` modules:
// Q341's `src/functions.rs` (the fifteen string bodies of P4.F1.7) and this
// branch's `src/functions/` directory, and rustc refuses both files for one
// module (E0761). The directory is the module root; Q341's file moved in
// unchanged as `strings.rs`, and its names are re-exported here so the
// `crate::functions::` paths keep resolving for the shim's C entry. Since
// Q432b that entry is generated from the markers in `src/bindings/`, and the
// list below is what the generated dispatch names: a binding row adds its
// body here and re-exports it, and nothing else.
mod strings;
// The Pacific wall clock of P4.G23.1 (Q546), the body behind the
// `osGetPSTWallclock` scene binding. It reads no scene state, so the frame
// relays it: the float answer has no pure-binding route (`Outcome` carries an
// integer or a text only) and the scene bridge is the one that carries a
// float (D181).
mod wallclock;

/// The walk's throttle sleep, re-exported for the binding's unit test (the
/// port's own tests name it directly).
#[cfg(test)]
pub(crate) use formatstrings::THROTTLE_SLEEP_MS;
pub use formatstrings::{
    IW_FORMAT_OVER_LIMIT_SHOUT, IwFormatOutcome, iw_format_string_with, os_format_string,
};
pub(crate) use formatstrings::{engine_now_ms, transcode_text};
/// The .NET `int.TryParse` integer grammar, re-exported for the state
/// document reader's `<Permissions>` mask (P4.13d, Q250), which parses it
/// the way `processXstate`'s case does (`XMRInstCtor.cs` 1064).
pub(crate) use net::try_parse_integer;
pub(crate) use numeric::{is_uuid, unix_time_to_timestamp, verify_type};
pub(crate) use ossl_aes::{
    ossl_aes_decrypt_entry, ossl_aes_decrypt_from_entry, ossl_aes_encrypt_entry,
    ossl_aes_encrypt_to_entry,
};
// The eleven draw bodies, re-exported for the generated dispatch as every
// binding row's body is.
pub(crate) use ossl_draw::{
    os_draw_ellipse, os_draw_filled_ellipse, os_draw_filled_polygon, os_draw_filled_rectangle,
    os_draw_image, os_draw_line, os_draw_line_to, os_draw_polygon, os_draw_rectangle, os_draw_text,
    os_move_pen,
};
// The three pen-colour bodies, re-exported for the generated dispatch as
// every binding row's body is.
pub(crate) use ossl_pen_color::{
    os_set_pen_color_alpha, os_set_pen_color_name, os_set_pen_color_vector,
};
// The twelve plain string bodies of P4.F1.12 (Q346), re-exported for the
// generated dispatch as every binding row's body is: the ten `*_entry` names
// and the two that answer a text and an integer directly.
pub(crate) use ossl_strings::{
    iw_replace_string_entry, iw_validate_url, os_string_ends_with_entry, os_string_index_of_entry,
    os_string_index_of_range_entry, os_string_last_index_of_entry,
    os_string_last_index_of_range_entry, os_string_remove, os_string_replace_entry,
    os_string_starts_with_entry, os_string_sub_string_entry, os_string_sub_string_len_entry,
};
// The six Q492 bodies, re-exported for the generated dispatch as every
// binding row's body is.
pub(crate) use prim_url::{
    make_explosion, make_fire, make_fountain, make_smoke, refresh_prim_url, set_prim_url,
};
pub(crate) use rsa::{sign_rsa, verify_rsa};
pub(crate) use strings::{
    base64_to_integer, base64_to_string, char_from_code_point, char_to_int, delete_sub_string,
    escape_url, get_sub_string, insert_string, int_to_char, integer_to_base64, ordinal_at,
    replace_sub_string_entry, reverse_string, string_length, string_to_base64, string_trim,
    sub_string_index, sub_string_index_iw_entry, to_lower, to_upper, unescape_url, xor_base64,
    xor_base64_strings_correct_entry, xor_base64_strings_entry,
};

pub use lists::{
    IwInt, IwList, IwListError, iw_list_includes_elements, iw_list_remove_duplicates,
    iw_list_remove_elements, iw_match_list, iw_reverse_list,
};

// The two parser ports the particle-system rules of Q506 reuse from the
// scene side: the NumberStyles.Float component parse and the UUID.TryParse
// walk, both checked against the pin's recordings in Q362.
pub use net::try_parse_float_component;
pub use omv::uuid_try_parse;

// The pin's osUTF8 byte cut (Q537): the notecard body's walk over the
// engine's bytes, the scene side's `OsslSaveNotecard` port reaching it the
// way Q506's rules reach the two parsers above.
pub use strings::string_to_bytes_no_term;

// The pin's UTF-8 encoder's answer for the string the engine holds (Q364):
// an unpaired UTF-16 unit leaves as U+FFFD's `EF BF BD` and a joined pair as
// its four UTF-8 bytes. The scene's chat path reaches it for `llWhisper` and
// `llShout`, the two calls whose message the frame reads as text; the shim's
// own `strict_utf8_text` is the same rule on the say's side of the boundary.
pub use strings::strict_utf8_text;

// The pin's `iwMatchString` (P4.F1.13, Q347) is public for the region frame's
// scene handler, the reason Q546's two long-date renderings and Q537's notecard
// parser are: Q558's three `iwSearch*` calls match every name the selection
// holds against the script's pattern *inside* the frame, because the names are
// the frame's (D39: the frame owns the scene state, D181: the frame answers
// scene calls). A second copy of the culture comparison, the anchored-regex
// wrap and the work bound would be a second behaviour to keep in step with
// this one, and the two would answer a script differently. The three `os*`
// bodies beside it stay crate-private: no scene handler reads them.
pub use regex::{RegexCall, RegexListEntry, RegexOutcome, Shout, iw_match_string};

pub(crate) use regex::{ROUTE, os_match_string, os_regex_is_match, os_replace_string};

// The three local-time bodies of P4.G27.11 (Q567), re-exported for the
// generated dispatch as every binding row's body is. The two long-date and
// long-time renderings beside them are Q546's: the region frame reads them for
// the creation stamps, which are region settings and not scene parts, so they
// are public rather than dispatch bodies.
pub use local_time::{dotnet_long_date, dotnet_long_time};
pub(crate) use local_time::{format_time, get_local_time, get_local_time_offset};
// The Pacific wall clock of P4.G23.1 (Q546), public for the same reason: the
// frame's scene handler relays it and this crate's own tests fix its instants.
pub use wallclock::{pst_wallclock_at, pst_wallclock_now};

// The list sort of P4.F2.4 (Q357), reached from the shim's two sort entries.
pub use list_sort::{
    ListSortError, ll_list_sort, ll_list_sort_strided, ll_sort_list_strided, sort_items_ok,
};

// The .NET value conversions the P4.F2.1 list accessors (Q354) read through
// the shim's named list-access entries: `executor.rs` exports these eight to
// `executor.cpp`'s handlers, which read one list element and push the answer,
// and the parse path (`iw_parse_string2_list`) reads `cast_to_int` and
// `float_to_integer` through this module's own bodies. The UUID test itself is
// main's `pub use omv::uuid_try_parse` above.
pub(crate) use net::{
    cast_to_float, cast_to_int, fixed_six, quaternion_fixed_six, try_parse_lsl_rotation,
    try_parse_lsl_vector, vector_fixed_six,
};
use std::collections::HashSet;

use ferroan_diag::{
    Kind, SCRIPT_PARSE_DELIMITER_UNITS, SCRIPT_PARSE_LIST_ENTRIES, SCRIPT_PARSE_RESULT_ITEMS,
    SCRIPT_PARSE_SEARCH_STEPS, SCRIPT_PARSE_SOURCE_UNITS, refuse,
};

/// The four heap-derived bounds (the docs/LIMITS.md rows `script.parse-*`).
/// The default script heap is 1024 KiB (`XMREngine.cs` 219) and a heap string
/// costs 2 bytes per UTF-16 unit (`XMRHeapTracker.cs` 300-303), so 524,288
/// units is the largest string the heap holds whole; a list entry costs 8
/// heap bytes (`LSL_Types.cs` 825), and 131,072 entries is the count the same
/// reasoning scales to (the `yengine.migrate-items` rationale).
const PARSE_SOURCE_UNITS: u64 = 524_288;
const PARSE_LIST_ENTRIES: u64 = 131_072;
const PARSE_DELIMITER_UNITS: u64 = 524_288;
const PARSE_RESULT_ITEMS: u64 = 131_072;

/// The search work bound (`script.parse-search-steps`): the code points the
/// delimiter searches decode or compare across one call, one shared total.
/// 2^26 is about five times the work the largest dense parse the
/// heap-derived bounds allow needs (131,072 result items against ten present
/// delimiters is about 1.3e7 steps), and about 4,000 times below the worst
/// shape those bounds leave open — a 524,288-unit source against a
/// 524,287-unit delimiter, about 2.7e11 comparisons, hours of scanning on
/// the script thread.
const PARSE_SEARCH_STEPS: u64 = 67_108_864;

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
    /// delimiter's own characters: a delimiter carrying completely ignorable
    /// characters the source never had to carry (`"ab".IndexOf("a\u{200B}b")`
    /// is 0, probed at the Q362 review), a decomposed match that consumes
    /// fewer units than the delimiter spans, and an all-ignorable delimiter
    /// matching vacuously even on the source the walk has emptied. So
    /// `cindex + cdeli.Length` can exceed the source length in units. C#
    /// throws `ArgumentOutOfRangeException` there, nothing in the method
    /// catches it, and the engine stops the script — the same path as
    /// [`IwParseError::CastToIntFormat`], recorded as TB255. The fields are
    /// the start index the call asked for and the source length it read,
    /// both in UTF-16 code units.
    SubstringOutOfRange { start_index: usize, length: usize },
    /// A Ferroan refusal, not a Phlox throw: Phlox has no cap here, the four
    /// heap-derived bounds stand in for the 1024 KiB script heap it would
    /// exhaust, and `script.parse-search-steps` stands in for the delimiter
    /// scan that would otherwise run for hours. The port stops at the bounds
    /// in docs/LIMITS.md before it allocates or scans further, and reports
    /// through ferroan-diag at the `script.parse` route. The fields are the
    /// limit id and the observed count.
    OverBudget { id: &'static str, observed: u64 },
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
            Self::OverBudget { id, observed } => {
                write!(f, "the call was refused: {id} observed {observed}")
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
/// [`IwParseError::SubstringOutOfRange`], and the Ferroan refusal is
/// [`IwParseError::OverBudget`].
pub fn iw_parse_string2_list(
    src: &str,
    separators: &[LslValue],
    spacers: &[LslValue],
    args: &[LslValue],
) -> Result<Vec<LslValue>, IwParseError> {
    // The source bound, before any copy: the count is the same single pass
    // tokenize.rs makes, and an over-budget source stops here.
    let mut source_units = 0u64;
    for _ in src.encode_utf16() {
        source_units += 1;
        if source_units > PARSE_SOURCE_UNITS {
            refuse(
                SCRIPT_PARSE_SOURCE_UNITS,
                Kind::Hard,
                PARSE_SOURCE_UNITS,
                source_units,
                "script.parse",
            );
            return Err(IwParseError::OverBudget {
                id: SCRIPT_PARSE_SOURCE_UNITS,
                observed: source_units,
            });
        }
    }
    // 16456: a null or empty source is the empty list.
    if src.is_empty() {
        return Ok(Vec::new());
    }
    // The three list arguments in total, bounded before any delimiter text is
    // built: each list already lives in the script heap at 8 bytes an entry
    // (LSL_Types.cs 825), and the walk allocates per entry from here on.
    let list_entries = separators.len() as u64 + spacers.len() as u64 + args.len() as u64;
    if list_entries > PARSE_LIST_ENTRIES {
        refuse(
            SCRIPT_PARSE_LIST_ENTRIES,
            Kind::Hard,
            PARSE_LIST_ENTRIES,
            list_entries,
            "script.parse",
        );
        return Err(IwParseError::OverBudget {
            id: SCRIPT_PARSE_LIST_ENTRIES,
            observed: list_entries,
        });
    }
    let mut ret: Vec<LslValue> = Vec::new();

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
        let text = match args.get(index) {
            Some(LslValue::Str(text)) => text,
            _ => {
                index += 2;
                continue;
            }
        };
        // 16472: ToLower() under the current culture — the recording's
        // harness sets the pin region's en-US (Culture.cs 84), so the
        // en-US column of net.rs's probed table applies: U+0130 lowercases
        // to a plain "i" and ß and ﬁ stay themselves (docs/found/Q362.md).
        // The comparison reads the element's mapped code points against
        // each already-lowercase name, so a long args string is never
        // copied only to be dropped; the C# ToLower's transient allocation
        // stores nothing on either side.
        let value = args.get(index + 1);
        if net::to_lower_is(text, "keepnulls") {
            keep_nulls = lsl_integer_item(value)? == 1;
        } else if net::to_lower_is(text, "trimstrings") {
            let mut mode = lsl_integer_item(value)?;
            if !(0..=3).contains(&mode) {
                mode = 0;
            }
            trim_string = mode;
        } else if net::to_lower_is(text, "maxsplits") {
            let mut splits = lsl_integer_item(value)?;
            if splits < 0 {
                splits = 0;
            }
            max_splits = splits;
        } else if net::to_lower_is(text, "capitalize") {
            let mut mode = lsl_integer_item(value)?;
            if !(0..=2).contains(&mode) {
                mode = 0;
            }
            do_capitalize = mode;
        } else if net::to_lower_is(text, "autocast") {
            let mut mode = lsl_integer_item(value)?;
            if !(1..=2).contains(&mode) {
                mode = 0;
            }
            auto_cast = mode;
        }
        index += 2;
    }

    // 16496-16514: the spacer list. A spacer equal to a separator's text is
    // dropped; both lists empty returns what the result holds so far, which
    // is empty, even when the source is not. That return is the behaviour the
    // row names. Each entry's text is formatted once, here rather than per
    // pair or per walk hit, and the delimiter budget is checked as each kept
    // entry's text is produced: a string entry's units are measured before it
    // is copied, and the other kinds format to a few dozen units their
    // grammars bound. A dropped duplicate is never counted, exactly as the
    // delimiter loop below never saw it.
    if separators.is_empty() && spacers.is_empty() {
        return Ok(ret);
    }
    let mut delimiter_units = 0u64;
    let mut sep_texts: Vec<String> = Vec::new();
    for sep in separators {
        sep_texts.push(delimiter_text(sep, &mut delimiter_units)?);
    }
    let sep_set: HashSet<&str> = sep_texts.iter().map(String::as_str).collect();
    let mut kept_texts: Vec<String> = Vec::new();
    for spacer in spacers {
        let text = match spacer {
            LslValue::Str(value) => {
                if sep_set.contains(value.as_str()) {
                    continue;
                }
                let observed = delimiter_units + value.encode_utf16().count() as u64;
                if observed > PARSE_DELIMITER_UNITS {
                    return Err(delimiter_refusal(observed));
                }
                delimiter_units = observed;
                value.clone()
            }
            other => {
                let text = display(other);
                if sep_set.contains(text.as_str()) {
                    continue;
                }
                let observed = delimiter_units + text.encode_utf16().count() as u64;
                if observed > PARSE_DELIMITER_UNITS {
                    return Err(delimiter_refusal(observed));
                }
                delimiter_units = observed;
                text
            }
        };
        kept_texts.push(text);
    }

    // 16516-16518: separators first, then the kept spacers — the order the
    // walk searches them in, where 16533's equal-index rule keeps the first.
    let sep_count = sep_texts.len();
    let mut delimiters = sep_texts;
    delimiters.extend(kept_texts);
    let kept_set: HashSet<String> = delimiters[sep_count..].iter().cloned().collect();

    // The walk works in UTF-16 code units, as the C# walk does: the match
    // offset (16530) and the Substring advance (16574) are unit counts.
    let mut source: Vec<u16> = src.encode_utf16().collect();

    // The C# builds the delimiter array once (16516-16518) and searches the
    // strings in place; the port builds each entry's search target once too —
    // decoded, ignorables dropped, every other code point canonically
    // decomposed — so a walk pass costs the scan alone. The build is bounded
    // by script.parse-delimiter-units, the bound that capped the texts.
    let targets: Vec<Vec<u32>> = delimiters
        .iter()
        .map(|ds| net::culture_target(&ds.encode_utf16().collect::<Vec<u16>>()))
        .collect();

    // The search work bound (script.parse-search-steps): one running total
    // across every delimiter and every pass. The scan is the part the four
    // memory bounds leave open — a 524,288-unit source against a
    // 524,287-unit delimiter is about 2.7e11 comparisons — and the script
    // thread cannot preempt the synchronous function, so the call is refused
    // at the bound instead.
    let mut search_steps = 0u64;

    loop {
        let mut dfound = false;
        let mut cindex: Option<usize> = None;
        let mut cdeli = String::new();
        for (ds, target) in delimiters.iter().zip(targets.iter()) {
            // 16529: an empty delimiter string is skipped.
            if ds.is_empty() {
                continue;
            }
            // 16530: the culture-sensitive IndexOf, which on the pin's .NET 10
            // with ICU skips the completely ignorable characters and compares
            // canonically decomposed code points (net.rs). The search answers
            // None both for "no match" and for the work bound stopping the
            // scan mid-way; the counter tells them apart, and the bound is
            // checked after every scan.
            let found = net::culture_search(&source, target, &mut search_steps, PARSE_SEARCH_STEPS);
            if search_steps > PARSE_SEARCH_STEPS {
                refuse(
                    SCRIPT_PARSE_SEARCH_STEPS,
                    Kind::Hard,
                    PARSE_SEARCH_STEPS,
                    search_steps,
                    "script.parse",
                );
                return Err(IwParseError::OverBudget {
                    id: SCRIPT_PARSE_SEARCH_STEPS,
                    observed: search_steps,
                });
            }
            if let Some(found) = found {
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
                let head = units_to_string(&source[..cindex]);
                let temp = apply(&head, trim_string, do_capitalize);
                if !temp.is_empty() || keep_nulls {
                    check_result_room(ret.len())?;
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
                check_result_room(ret.len())?;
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
            // the raw spacer text unless autocast is 2, which casts it. The
            // membership test reads the texts the delimiter build produced;
            // two spacers equal to each other are both kept above and the
            // emission still happens once, as the first-match break did.
            if kept_set.contains(&cdeli) {
                let temp = apply(&cdeli, trim_string, do_capitalize);
                if !temp.is_empty() || keep_nulls {
                    check_result_room(ret.len())?;
                    total_splits += 1;
                    ret.push(if auto_cast == 2 {
                        auto_cast_string(&cdeli)?
                    } else {
                        LslValue::Str(cdeli.clone())
                    });
                }
            }
            // The advance is the delimiter's own UTF-16 length, as 16574
            // counts it (cdeli.Length). A decomposed match consumes fewer
            // units than the delimiter spans, so this can land inside a
            // surrogate pair.
            let next = cindex + cdeli.encode_utf16().count();
            // 16574-16575: the Substring reads past the end when the match
            // ended before the delimiter's own characters — a delimiter
            // carrying ignorable characters, a decomposed match, or an
            // all-ignorable one on the source the walk emptied (probed at
            // the Q362 review, TB255). C# throws ArgumentOutOfRangeException
            // there and nothing catches it, so the port surfaces the same
            // stop instead of slicing. The 16558 break above precedes the
            // Substring and never needs this: cindex is always within the
            // source.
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
    let tail = units_to_string(&source);
    let tail = apply(&tail, trim_string, do_capitalize);
    if !tail.is_empty() || keep_nulls {
        check_result_room(ret.len())?;
        ret.push(if auto_cast > 1 {
            auto_cast_string(&tail)?
        } else {
            LslValue::Str(tail)
        });
    }
    Ok(ret)
}

/// The result bound (`script.parse-result-items`), checked before each of the
/// four push sites. The observed value is the entry that would have been
/// stored. Phlox's `List.Add` has no cap of its own; the heap exhausts
/// first, which is what the refusal stands in for.
fn check_result_room(len: usize) -> Result<(), IwParseError> {
    let observed = len as u64 + 1;
    if observed > PARSE_RESULT_ITEMS {
        refuse(
            SCRIPT_PARSE_RESULT_ITEMS,
            Kind::Hard,
            PARSE_RESULT_ITEMS,
            observed,
            "script.parse",
        );
        return Err(IwParseError::OverBudget {
            id: SCRIPT_PARSE_RESULT_ITEMS,
            observed,
        });
    }
    Ok(())
}

/// One delimiter entry's text, with the running delimiter-unit total updated.
/// A string entry's units are measured from the string itself before it is
/// copied, so the refusal precedes the copy; the other kinds format to a few
/// dozen units their grammars bound and are counted as formatted.
fn delimiter_text(value: &LslValue, delimiter_units: &mut u64) -> Result<String, IwParseError> {
    let text = match value {
        LslValue::Str(text) => {
            let observed = *delimiter_units + text.encode_utf16().count() as u64;
            if observed > PARSE_DELIMITER_UNITS {
                return Err(delimiter_refusal(observed));
            }
            *delimiter_units = observed;
            text.clone()
        }
        other => {
            let text = display(other);
            let observed = *delimiter_units + text.encode_utf16().count() as u64;
            if observed > PARSE_DELIMITER_UNITS {
                return Err(delimiter_refusal(observed));
            }
            *delimiter_units = observed;
            text
        }
    };
    Ok(text)
}

/// The delimiter-budget refusal: reports the hit and builds the error. The
/// observed value is the running total including the entry that would have
/// been appended.
fn delimiter_refusal(observed: u64) -> IwParseError {
    refuse(
        SCRIPT_PARSE_DELIMITER_UNITS,
        Kind::Hard,
        PARSE_DELIMITER_UNITS,
        observed,
        "script.parse",
    );
    IwParseError::OverBudget {
        id: SCRIPT_PARSE_DELIMITER_UNITS,
        observed,
    }
}

/// The source text from a unit offset. A well-formed slice reads back as the
/// string it came from; the 16574-16575 advance can split a surrogate pair
/// when the match consumed fewer units than the delimiter spans, and C#
/// keeps the orphaned unit in the tail (probe: `["", "\u{DE00}x"]`). A Rust
/// string has no orphan, so the lossy read writes U+FFFD there — the one
/// divergence docs/found/Q362.md records.
fn units_to_string(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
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
    // 16592-16593: ToUpper/ToLower under the current culture — the
    // recording's harness sets the pin region's en-US (Culture.cs 84), so
    // the en-US column of net.rs's probed tables applies: ß stays ß, ﬁ
    // stays ﬁ, İ stays İ under ToUpper and lowercases to a plain "i", and ı
    // stays ı under ToLower and uppercases to "I". Rust's full case mapping
    // expands ß to "SS" and maps İ and ﬁ differently (docs/found/Q362.md).
    if do_capitalize == 1 {
        out = net::to_upper(&out);
    } else if do_capitalize == 2 {
        out = net::to_lower(&out);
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
/// string is itself. A float delimiter writes `float.ToString()` under the
/// current culture — the recording's harness sets the pin region's en-US
/// (`Culture.cs` 84), so the specials read "∞" (U+221E). A Vector3 and a
/// Quaternion write their own overrides with `Utils.EnUsCulture` hardcoded
/// (Vector3.cs 1463-1474, Quaternion.cs 1350-1363), so every delimiter now
/// reads the en-US specials (probed at Q362; docs/found/Q362.md).
fn display(value: &LslValue) -> String {
    match value {
        LslValue::Int(value) => value.to_string(),
        LslValue::Str(text) => text.clone(),
        LslValue::Float(value) => single_text(*value, true),
        LslValue::Vector(v) => format!(
            "<{}, {}, {}>",
            single_text(v[0], true),
            single_text(v[1], true),
            single_text(v[2], true)
        ),
        LslValue::Rotation(q) => format!(
            "<{}, {}, {}, {}>",
            single_text(q[0], true),
            single_text(q[1], true),
            single_text(q[2], true),
            single_text(q[3], true)
        ),
    }
}

/// `float.ToString()` as the pinned .NET 10 writes it (probed at Q362:
/// docs/found/Q362.md records the grid). The digits are the shortest
/// round-trip ones, which Rust's Display (positional) and LowerExp
/// (scientific) already write identically; .NET switches to scientific
/// notation when the decimal exponent is at most -5 or at least 9, with a
/// signed two-digit exponent ("E+09"). The specials are "NaN" and "±∞"
/// (U+221E) under the en-US culture — the recording's harness culture and the
/// one the vector and rotation ToString hardcode — and "NaN" and "±Infinity"
/// under the invariant culture, whose column the grid probe carries and the
/// recording comparison no longer reads (the float delimiter, 16528, is
/// en-US). A negative zero is "-0".
///
/// `crate::json`'s setter reads the same text for a float specifier and for
/// the components of a vector and rotation specifier, because the pin keys
/// those members with `spec.ToString()` under the same culture
/// (`LSLSystemAPI.cs` 18066–18069, 18108, 18120).
pub fn single_text(value: f32, en_us: bool) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if en_us {
            if value > 0.0 {
                "∞".to_string()
            } else {
                "-∞".to_string()
            }
        } else if value > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    if value == 0.0 {
        return if value.is_sign_negative() {
            "-0".to_string()
        } else {
            "0".to_string()
        };
    }
    // LowerExp always prints one 'e' and the shortest digits around it.
    let exp_text = format!("{:e}", value.abs());
    let Some((mantissa, exponent_text)) = exp_text.split_once('e') else {
        return value.to_string();
    };
    let exponent: i32 = exponent_text.parse().unwrap_or(0);
    if (-4..=8).contains(&exponent) {
        return value.to_string();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    format!(
        "{sign}{mantissa}E{}{:02}",
        if exponent < 0 { '-' } else { '+' },
        exponent.abs()
    )
}

/// The element as the pin's `llGetListEntryType` and `llList2String`
/// read it: the type code, then the text. A string that parses as a UUID
/// reports TYPE_KEY (4); the float, vector and rotation texts are the
/// six-digit forms (`Encoding.Fixed`, F6). The pure-function rows' recordings
/// are written in this form, so each one compares against the engine's own
/// reading of the element.
#[cfg(test)]
pub(crate) fn render(value: &LslValue) -> (i32, String) {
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

#[cfg(test)]
mod tests {
    use super::*;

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

    /// The Q362 review probe (TB255, docs/found/Q362.md): a delimiter whose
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
            // The astral shape: the source "a😀" is 3 units, the delimiter
            // 4, and the match consumes the pair, so the advance reads
            // 4 units past a 3-unit source.
            ("a\u{1F600}", "a\u{1F600}\u{200B}", 4, 3),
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
        assert_eq!(cases.len(), 21, "the recording carries twenty-one cases");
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

    /// The review probe's walk cases (Part W, the Phlox engine at the pin):
    /// the decomposition match of case A and its reverse A2, the astral
    /// delimiter C, the typed delimiters D and E, the float delimiter that
    /// does not match the spelled-out form E2, and the typed spacer dedup F
    /// and F2 (docs/found/Q362.md).
    #[test]
    fn the_review_walk_cases_answer_the_same() {
        // A: "aé z".IndexOf("e◌́") is 1, the match consumes the é, the
        // advance lands on the end, and the empty tail is not pushed.
        let out = iw_parse_string2_list("a\u{E9}z", &[LslValue::Str("e\u{301}".into())], &[], &[])
            .expect("no throw");
        assert_eq!(out, vec![LslValue::Str("a".to_string())]);
        // A2: the decomposed source matches the precomposed delimiter at 1,
        // and the tail "◌́z" is pushed.
        let out = iw_parse_string2_list("ae\u{301}z", &[LslValue::Str("\u{E9}".into())], &[], &[])
            .expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str("a".to_string()),
                LslValue::Str("\u{301}z".to_string())
            ]
        );
        // C: the astral delimiter matches at unit 1 and advances 2 units.
        let out = iw_parse_string2_list(
            "a\u{1F600}b",
            &[LslValue::Str("\u{1F600}".into())],
            &[],
            &[],
        )
        .expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str("a".to_string()),
                LslValue::Str("b".to_string())
            ]
        );
        // D: the vector delimiter renders "<1, 2, 3>" and matches in the
        // source, the '>' included.
        let out = iw_parse_string2_list(
            "A<1, 2, 3>B",
            &[LslValue::Vector([1.0, 2.0, 3.0])],
            &[],
            &[],
        )
        .expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str("A".to_string()),
                LslValue::Str("B".to_string())
            ]
        );
        // E: the float delimiter renders "1E+10" under the recording's
        // en-US culture and matches.
        let out =
            iw_parse_string2_list("A1E+10B", &[LslValue::Float(1e10)], &[], &[]).expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str("A".to_string()),
                LslValue::Str("B".to_string())
            ]
        );
        // E2: the spelled-out form does not match the scientific delimiter.
        let out = iw_parse_string2_list("A10000000000B", &[LslValue::Float(1e10)], &[], &[])
            .expect("no throw");
        assert_eq!(out, vec![LslValue::Str("A10000000000B".to_string())]);
        // F: the spacer equal to the separator by typed text is dropped.
        let out = iw_parse_string2_list(
            "a<1, 2, 3>b",
            &[LslValue::Vector([1.0, 2.0, 3.0])],
            &[LslValue::Vector([1.0, 2.0, 3.0])],
            &[],
        )
        .expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str("a".to_string()),
                LslValue::Str("b".to_string())
            ]
        );
        // F2: the different vector spacer is kept and matches nothing.
        let out = iw_parse_string2_list(
            "a<1, 2, 3>b",
            &[LslValue::Vector([1.0, 2.0, 3.0])],
            &[LslValue::Vector([4.0, 5.0, 6.0])],
            &[],
        )
        .expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str("a".to_string()),
                LslValue::Str("b".to_string())
            ]
        );
    }

    /// The infinity delimiter case (the review's FIX 3, the recording's case
    /// 21): a float delimiter is written `float.ToString()` under the
    /// recording's en-US culture, so an infinite delimiter reads "∞" and
    /// "-∞" and the source splits at them. An implementation still reading
    /// the invariant "Infinity" keeps the whole source as one element, and
    /// one reading the word "Infinity" as a delimiter would not match the
    /// symbol either.
    #[test]
    fn the_infinity_float_delimiter_matches() {
        let out = iw_parse_string2_list("A\u{221E}B", &[LslValue::Float(f32::INFINITY)], &[], &[])
            .expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str("A".to_string()),
                LslValue::Str("B".to_string())
            ]
        );
        let out = iw_parse_string2_list(
            "A-\u{221E}B",
            &[LslValue::Float(f32::NEG_INFINITY)],
            &[],
            &[],
        )
        .expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str("A".to_string()),
                LslValue::Str("B".to_string())
            ]
        );
    }

    /// The review probe's capitalization cases (Part W G, H, J, K) under the
    /// recording's en-US culture: the mapping keeps ß itself (both cultures
    /// probe so), U+0130 lowercases to a plain "i" and U+0131 uppercases to
    /// "I" (docs/found/Q362.md).
    #[test]
    fn the_capitalize_cases_map_under_the_en_us_culture() {
        // G: capitalize 1 on "straße" keeps the sharp s; Rust's full
        // mapping would expand it to "SS".
        let out = iw_parse_string2_list(
            "stra\u{DF}e",
            &[LslValue::Str(",".into())],
            &[],
            &[LslValue::Str("capitalize".into()), LslValue::Int(1)],
        )
        .expect("no throw");
        assert_eq!(out, vec![LslValue::Str("STRA\u{DF}E".to_string())]);
        // H: capitalize 2 on "İstanbul" gives "istanbul" — the plain i, not
        // the combining-dot form and not U+0130 itself.
        let out = iw_parse_string2_list(
            "\u{130}stanbul",
            &[LslValue::Str(",".into())],
            &[],
            &[LslValue::Str("capitalize".into()), LslValue::Int(2)],
        )
        .expect("no throw");
        assert_eq!(out, vec![LslValue::Str("istanbul".to_string())]);
        // J: the lone U+0130 lowercases to a plain "i".
        let out = iw_parse_string2_list(
            "\u{130}",
            &[LslValue::Str(",".into())],
            &[],
            &[LslValue::Str("capitalize".into()), LslValue::Int(2)],
        )
        .expect("no throw");
        assert_eq!(out, vec![LslValue::Str("i".to_string())]);
        // K: the lone ß uppercases to itself.
        let out = iw_parse_string2_list(
            "\u{DF}",
            &[LslValue::Str(",".into())],
            &[],
            &[LslValue::Str("capitalize".into()), LslValue::Int(1)],
        )
        .expect("no throw");
        assert_eq!(out, vec![LslValue::Str("\u{DF}".to_string())]);
        // L: the lone U+0131 uppercases to "I" under en-US; the invariant
        // scan keeps it.
        let out = iw_parse_string2_list(
            "\u{131}",
            &[LslValue::Str(",".into())],
            &[],
            &[LslValue::Str("capitalize".into()), LslValue::Int(1)],
        )
        .expect("no throw");
        assert_eq!(out, vec![LslValue::Str("I".to_string())]);
    }

    /// The review's case B, confirmed (docs/found/Q362.md records the escape
    /// bug that first refuted it: \u{E001} is U+E001, a private-use point,
    /// not the tag letter). The delimiter's U+E0001 is ignorable, the match
    /// starts at 0, and the advance is the delimiter's full 4 units — the
    /// whole 4-unit source — so the empty tail is not pushed.
    #[test]
    fn the_tag_letter_delimiter_consumes_the_source() {
        let out = iw_parse_string2_list(
            "abZY",
            &[LslValue::Str("a\u{E0001}b".to_string())],
            &[],
            &[],
        )
        .expect("no throw");
        assert_eq!(out, vec![LslValue::Str(String::new())]);
    }

    /// The one recorded divergence (docs/found/Q362.md): the decomposed
    /// match consumes 2 units of the delimiter but 1 unit of the é, and the
    /// advance lands inside the astral pair. C# keeps the orphaned low
    /// surrogate in the tail (probe: ["", "\u{DE00}x"]); a Rust string has
    /// no orphan and the lossy read writes U+FFFD.
    #[test]
    fn the_mid_pair_advance_reads_the_orphan_as_replacement() {
        let out = iw_parse_string2_list(
            "\u{E9}\u{1F600}x",
            &[LslValue::Str("e\u{301}".into())],
            &[],
            &[],
        )
        .expect("no throw");
        assert_eq!(
            out,
            vec![
                LslValue::Str(String::new()),
                LslValue::Str("\u{FFFD}x".to_string())
            ]
        );
    }

    /// The delimiter texts render as the engines write them (review probe
    /// Parts N and W, the grid probe): every delimiter now reads under the
    /// en-US culture — the recording's harness culture for the float
    /// delimiter, `Utils.EnUsCulture` hardcoded for the vector and rotation
    /// forms (Vector3.cs 1463-1474, Quaternion.cs 1350-1363) — so the
    /// specials are the en-US symbols throughout.
    #[test]
    fn the_delimiter_texts_render_as_the_engines_write_them() {
        assert_eq!(display(&LslValue::Float(1e10)), "1E+10");
        assert_eq!(display(&LslValue::Float(-1e10)), "-1E+10");
        assert_eq!(display(&LslValue::Float(1.5)), "1.5");
        assert_eq!(display(&LslValue::Float(f32::NAN)), "NaN");
        assert_eq!(display(&LslValue::Float(f32::INFINITY)), "∞");
        assert_eq!(display(&LslValue::Float(f32::NEG_INFINITY)), "-∞");
        assert_eq!(display(&LslValue::Float(-0.0)), "-0");
        assert_eq!(display(&LslValue::Int(-7)), "-7");
        assert_eq!(display(&LslValue::Vector([1.0, 2.0, 3.0])), "<1, 2, 3>");
        assert_eq!(
            display(&LslValue::Vector([1.5, 2.25, 1e10])),
            "<1.5, 2.25, 1E+10>"
        );
        assert_eq!(
            display(&LslValue::Vector([0.1, 0.2, 0.3])),
            "<0.1, 0.2, 0.3>"
        );
        assert_eq!(
            display(&LslValue::Vector([f32::INFINITY, 0.0, 0.0])),
            "<∞, 0, 0>"
        );
        assert_eq!(
            display(&LslValue::Vector([f32::NEG_INFINITY, 0.0, 0.0])),
            "<-∞, 0, 0>"
        );
        assert_eq!(
            display(&LslValue::Rotation([1.0, 0.0, 0.0, 0.0])),
            "<1, 0, 0, 0>"
        );
        assert_eq!(
            display(&LslValue::Rotation([0.1, 0.2, 0.3, 1.0])),
            "<0.1, 0.2, 0.3, 1>"
        );
    }

    /// The four heap-derived bounds (docs/LIMITS.md rows `script.parse-*`):
    /// each accepts the cap and refuses one past it. Phlox has no cap here
    /// and would exhaust the 1024 KiB script heap; the refusal is Ferroan's
    /// and reports through ferroan-diag at the `script.parse` route. The
    /// search work bound has its own pair of tests below.
    #[test]
    fn the_source_bound_refuses_one_unit_past() {
        let src = "a".repeat(PARSE_SOURCE_UNITS as usize);
        let out = iw_parse_string2_list(&src, &[LslValue::Str(",".into())], &[], &[])
            .expect("the cap source parses");
        assert_eq!(out.len(), 1);
        // The count is UTF-16 units: the 262,145th astral character crosses
        // the cap at its first unit, and the count stops there as
        // tokenize.rs's does.
        let src = "\u{1F600}".repeat((PARSE_SOURCE_UNITS / 2 + 1) as usize);
        let err = iw_parse_string2_list(&src, &[LslValue::Str(",".into())], &[], &[])
            .expect_err("the refusal");
        assert_eq!(
            err,
            IwParseError::OverBudget {
                id: SCRIPT_PARSE_SOURCE_UNITS,
                observed: PARSE_SOURCE_UNITS + 1
            }
        );
    }

    #[test]
    fn the_entry_bound_refuses_one_past() {
        let seps: Vec<LslValue> = (0..PARSE_LIST_ENTRIES as usize)
            .map(|_| LslValue::Str(",".into()))
            .collect();
        let out = iw_parse_string2_list("a", &seps, &[], &[]).expect("the cap parses");
        assert_eq!(out.len(), 1);
        let mut over = seps.clone();
        over.push(LslValue::Str(",".into()));
        let err = iw_parse_string2_list("a", &over, &[], &[]).expect_err("the refusal");
        assert_eq!(
            err,
            IwParseError::OverBudget {
                id: SCRIPT_PARSE_LIST_ENTRIES,
                observed: PARSE_LIST_ENTRIES + 1
            }
        );
    }

    #[test]
    fn the_delimiter_bound_refuses_one_past() {
        // One separator at the cap parses; two past it refuse while the
        // second is built, the running total the observed value.
        let at = "x".repeat(PARSE_DELIMITER_UNITS as usize);
        let out =
            iw_parse_string2_list("a", &[LslValue::Str(at)], &[], &[]).expect("the cap parses");
        assert_eq!(out.len(), 1);
        let long = "x".repeat((PARSE_DELIMITER_UNITS / 2 + 1) as usize);
        let err = iw_parse_string2_list(
            "a",
            &[LslValue::Str(long.clone()), LslValue::Str(long)],
            &[],
            &[],
        )
        .expect_err("the refusal");
        assert_eq!(
            err,
            IwParseError::OverBudget {
                id: SCRIPT_PARSE_DELIMITER_UNITS,
                observed: PARSE_DELIMITER_UNITS + 2
            }
        );
    }

    #[test]
    fn the_result_bound_refuses_one_past() {
        // 131,072 leading separators push 131,072 empty fields, so the tail
        // would be the 131,073rd entry.
        let src = ",".repeat(PARSE_RESULT_ITEMS as usize - 1) + "a";
        let out = iw_parse_string2_list(&src, &[LslValue::Str(",".into())], &[], &[])
            .expect("the cap parses");
        assert_eq!(out.len(), PARSE_RESULT_ITEMS as usize);
        let src = ",".repeat(PARSE_RESULT_ITEMS as usize) + "a";
        let err = iw_parse_string2_list(&src, &[LslValue::Str(",".into())], &[], &[])
            .expect_err("the refusal");
        assert_eq!(
            err,
            IwParseError::OverBudget {
                id: SCRIPT_PARSE_RESULT_ITEMS,
                observed: PARSE_RESULT_ITEMS + 1
            }
        );
    }

    /// The search work bound (docs/LIMITS.md `script.parse-search-steps`):
    /// the scan is the part the four memory bounds leave open. The shape the
    /// review named — a 524,288-unit source of 'a' against a 524,287-unit
    /// separator of 'a'+'b', inside every memory bound — is about 2.7e11
    /// comparisons, hours on the script thread; the port stops at the bound
    /// and refuses, the observed value the step past it.
    #[test]
    fn the_search_bound_refuses_one_past() {
        let src = "a".repeat(PARSE_SOURCE_UNITS as usize);
        let ds = "a".repeat((PARSE_SOURCE_UNITS - 1) as usize) + "b";
        let err =
            iw_parse_string2_list(&src, &[LslValue::Str(ds)], &[], &[]).expect_err("the refusal");
        assert_eq!(
            err,
            IwParseError::OverBudget {
                id: SCRIPT_PARSE_SEARCH_STEPS,
                observed: PARSE_SEARCH_STEPS + 1
            }
        );
    }

    /// The bound must not refuse the work a real parse does: the largest
    /// result the heap-derived bounds allow — 131,072 items out of a
    /// 393,215-unit source — parses to its full list well inside the work
    /// bound, every field kept.
    #[test]
    fn the_search_bound_lets_the_largest_dense_parse_finish() {
        // 131,071 "xx," fields and a tail: 131,072 result items, the cap.
        let src = "xx,".repeat(PARSE_RESULT_ITEMS as usize - 1) + "yy";
        let out = iw_parse_string2_list(&src, &[LslValue::Str(",".into())], &[], &[])
            .expect("the parse finishes");
        assert_eq!(out.len(), PARSE_RESULT_ITEMS as usize);
        assert_eq!(out[0], LslValue::Str("xx".to_string()));
        assert_eq!(
            out[PARSE_RESULT_ITEMS as usize - 1],
            LslValue::Str("yy".to_string())
        );
    }

    /// The float formatting grid (the grid probe's 729 values across the f32
    /// spectrum; docs/found/Q362.md): every line is
    /// "input|.NET f32 bits|.NET invariant text|.NET en-US text". The port
    /// must answer both cultures for every recorded value — the digits, the
    /// scientific switch at E <= -5 and E >= 9, the two-digit signed
    /// exponent, "-0", and the specials "NaN"/"±Infinity" versus
    /// "NaN"/"±∞".
    #[test]
    fn the_single_tostring_grid_answers_the_same() {
        const GRID: &str = "1E-45|00000001|1E-45|1E-45
1E-44|00000007|1E-44|1E-44
1E-43|00000047|1E-43|1E-43
1E-42|000002CA|1E-42|1E-42
1E-41|00001BE0|1E-41|1E-41
1E-40|000116C2|1E-40|1E-40
1E-39|000AE398|1E-39|1E-39
1E-38|006CE3EE|1E-38|1E-38
1E-37|02081CEA|1E-37|1E-37
1E-36|03AA2425|1E-36|1E-36
1E-35|0554AD2E|1E-35|1E-35
1E-34|0704EC3D|1E-34|1E-34
1E-33|08A6274C|1E-33|1E-33
1E-32|0A4FB11F|1E-32|1E-32
1E-31|0C01CEB3|1E-31|1E-31
1E-30|0DA24260|1E-30|1E-30
1E-29|0F4AD2F8|1E-29|1E-29
1E-28|10FD87B6|1E-28|1E-28
1E-27|129E74D2|1E-27|1E-27
1E-26|14461206|1E-26|1E-26
1E-25|15F79688|1E-25|1E-25
1E-24|179ABE15|1E-24|1E-24
1E-23|19416D9A|1E-23|1E-23
1E-22|1AF1C901|1E-22|1E-22
1E-21|1C971DA0|1E-21|1E-21
1E-20|1E3CE508|1E-20|1E-20
1E-19|1FEC1E4A|1E-19|1E-19
1E-18|219392EF|1E-18|1E-18
1E-17|233877AA|1E-17|1E-17
1E-16|24E69595|1E-16|1E-16
1E-15|26901D7D|1E-15|1E-15
1E-14|283424DC|1E-14|1E-14
1E-13|29E12E13|1E-13|1E-13
1E-12|2B8CBCCC|1E-12|1E-12
1E-11|2D2FEBFF|1E-11|1E-11
1E-10|2EDBE6FF|1E-10|1E-10
1E-9|3089705F|1E-09|1E-09
1E-8|322BCC77|1E-08|1E-08
1E-7|33D6BF95|1E-07|1E-07
1E-6|358637BD|1E-06|1E-06
1E-5|3727C5AC|1E-05|1E-05
1E-4|38D1B717|0.0001|0.0001
1E-3|3A83126F|0.001|0.001
1E-2|3C23D70A|0.01|0.01
1E-1|3DCCCCCD|0.1|0.1
1E0|3F800000|1|1
1E1|41200000|10|10
1E2|42C80000|100|100
1E3|447A0000|1000|1000
1E4|461C4000|10000|10000
1E5|47C35000|100000|100000
1E6|49742400|1000000|1000000
1E7|4B189680|10000000|10000000
1E8|4CBEBC20|100000000|100000000
1E9|4E6E6B28|1E+09|1E+09
1E10|501502F9|1E+10|1E+10
1E11|51BA43B7|1E+11|1E+11
1E12|5368D4A5|1E+12|1E+12
1E13|551184E7|1E+13|1E+13
1E14|56B5E621|1E+14|1E+14
1E15|58635FA9|1E+15|1E+15
1E16|5A0E1BCA|1E+16|1E+16
1E17|5BB1A2BC|1E+17|1E+17
1E18|5D5E0B6B|1E+18|1E+18
1E19|5F0AC723|1E+19|1E+19
1E20|60AD78EC|1E+20|1E+20
1E21|6258D727|1E+21|1E+21
1E22|64078678|1E+22|1E+22
1E23|65A96816|1E+23|1E+23
1E24|6753C21C|1E+24|1E+24
1E25|69045951|1E+25|1E+25
1E26|6AA56FA6|1E+26|1E+26
1E27|6C4ECB8F|1E+27|1E+27
1E28|6E013F39|1E+28|1E+28
1E29|6FA18F08|1E+29|1E+29
1E30|7149F2CA|1E+30|1E+30
1E31|72FC6F7C|1E+31|1E+31
1E32|749DC5AE|1E+32|1E+32
1E33|76453719|1E+33|1E+33
1E34|77F684DF|1E+34|1E+34
1E35|799A130C|1E+35|1E+35
1E36|7B4097CE|1E+36|1E+36
1E37|7CF0BDC2|1E+37|1E+37
1E38|7E967699|1E+38|1E+38
1.5E-45|00000001|1E-45|1E-45
1.5E-44|0000000B|1.5E-44|1.5E-44
1.5E-43|0000006B|1.5E-43|1.5E-43
1.5E-42|0000042E|1.5E-42|1.5E-42
1.5E-41|000029D0|1.5E-41|1.5E-41
1.5E-40|0001A224|1.5E-40|1.5E-40
1.5E-39|00105564|1.5E-39|1.5E-39
1.5E-38|00A355E6|1.5E-38|1.5E-38
1.5E-37|024C2B5F|1.5E-37|1.5E-37
1.5E-36|03FF3637|1.5E-36|1.5E-36
1.5E-35|059F81E2|1.5E-35|1.5E-35
1.5E-34|0747625B|1.5E-34|1.5E-34
1.5E-33|08F93AF2|1.5E-33|1.5E-33
1.5E-32|0A9BC4D7|1.5E-32|1.5E-32
1.5E-31|0C42B60D|1.5E-31|1.5E-31
1.5E-30|0DF36390|1.5E-30|1.5E-30
1.5E-29|0F981E3A|1.5E-29|1.5E-29
1.5E-28|113E25C8|1.5E-28|1.5E-28
1.5E-27|12EDAF3B|1.5E-27|1.5E-27
1.5E-26|14948D85|1.5E-26|1.5E-26
1.5E-25|1639B0E6|1.5E-25|1.5E-25
1.5E-24|17E81D1F|1.5E-24|1.5E-24
1.5E-23|19911234|1.5E-23|1.5E-23
1.5E-22|1B3556C0|1.5E-22|1.5E-22
1.5E-21|1CE2AC70|1.5E-21|1.5E-21
1.5E-20|1E8DABC6|1.5E-20|1.5E-20
1.5E-19|203116B8|1.5E-19|1.5E-19
1.5E-18|21DD5C66|1.5E-18|1.5E-18
1.5E-17|238A59C0|1.5E-17|1.5E-17
1.5E-16|252CF030|1.5E-16|1.5E-16
1.5E-15|26D82C3B|1.5E-15|1.5E-15
1.5E-14|28871BA5|1.5E-14|1.5E-14
1.5E-13|2A28E28E|1.5E-13|1.5E-13
1.5E-12|2BD31B32|1.5E-12|1.5E-12
1.5E-11|2D83F0FF|1.5E-11|1.5E-11
1.5E-10|2F24ED3F|1.5E-10|1.5E-10
1.5E-9|30CE288F|1.5E-09|1.5E-09
1.5E-8|3280D959|1.5E-08|1.5E-08
1.5E-7|34210FB0|1.5E-07|1.5E-07
1.5E-6|35C9539C|1.5E-06|1.5E-06
1.5E-5|377BA882|1.5E-05|1.5E-05
1.5E-4|391D4952|0.00015|0.00015
1.5E-3|3AC49BA6|0.0015|0.0015
1.5E-2|3C75C28F|0.015|0.015
1.5E-1|3E19999A|0.15|0.15
1.5E0|3FC00000|1.5|1.5
1.5E1|41700000|15|15
1.5E2|43160000|150|150
1.5E3|44BB8000|1500|1500
1.5E4|466A6000|15000|15000
1.5E5|48127C00|150000|150000
1.5E6|49B71B00|1500000|1500000
1.5E7|4B64E1C0|15000000|15000000
1.5E8|4D0F0D18|150000000|150000000
1.5E9|4EB2D05E|1.5E+09|1.5E+09
1.5E10|505F8476|1.5E+10|1.5E+10
1.5E11|520BB2C9|1.5E+11|1.5E+11
1.5E12|53AE9F7C|1.5E+12|1.5E+12
1.5E13|555A475B|1.5E+13|1.5E+13
1.5E14|57086C99|1.5E+14|1.5E+14
1.5E15|58AA87BF|1.5E+15|1.5E+15
1.5E16|5A5529AF|1.5E+16|1.5E+16
1.5E17|5C053A0D|1.5E+17|1.5E+17
1.5E18|5DA68890|1.5E+18|1.5E+18
1.5E19|5F502AB5|1.5E+19|1.5E+19
1.5E20|61021AB1|1.5E+20|1.5E+20
1.5E21|62A2A15D|1.5E+21|1.5E+21
1.5E22|644B49B4|1.5E+22|1.5E+22
1.5E23|65FE1C21|1.5E+23|1.5E+23
1.5E24|679ED195|1.5E+24|1.5E+24
1.5E25|694685FA|1.5E+25|1.5E+25
1.5E26|6AF82779|1.5E+26|1.5E+26
1.5E27|6C9B18AB|1.5E+27|1.5E+27
1.5E28|6E41DED6|1.5E+28|1.5E+28
1.5E29|6FF2568C|1.5E+29|1.5E+29
1.5E30|71977617|1.5E+30|1.5E+30
1.5E31|733D539D|1.5E+31|1.5E+31
1.5E32|74ECA884|1.5E+32|1.5E+32
1.5E33|7693E953|1.5E+33|1.5E+33
1.5E34|7838E3A8|1.5E+34|1.5E+34
1.5E35|79E71C91|1.5E+35|1.5E+35
1.5E36|7B9071DB|1.5E+36|1.5E+36
1.5E37|7D348E52|1.5E+37|1.5E+37
1.5E38|7EE1B1E6|1.5E+38|1.5E+38
9.999999E-45|00000007|1E-44|1E-44
9.999999E-44|00000047|1E-43|1E-43
9.999999E-43|000002CA|1E-42|1E-42
9.999999E-42|00001BE0|1E-41|1E-41
9.999999E-41|000116C2|1E-40|1E-40
9.999999E-40|000AE398|1E-39|1E-39
9.999999E-39|006CE3EE|1E-38|1E-38
9.999999E-38|02081CE9|9.999999E-38|9.999999E-38
9.999999E-37|03AA2423|9.999999E-37|9.999999E-37
9.999999E-36|0554AD2C|9.999999E-36|9.999999E-36
9.999999E-35|0704EC3C|9.999999E-35|9.999999E-35
9.999999E-34|08A6274B|9.999999E-34|9.999999E-34
9.999999E-33|0A4FB11D|9.999999E-33|9.999999E-33
9.999999E-32|0C01CEB2|9.999999E-32|9.999999E-32
9.999999E-31|0DA2425F|9.999999E-31|9.999999E-31
9.999999E-30|0F4AD2F7|9.999999E-30|9.999999E-30
9.999999E-29|10FD87B4|9.999999E-29|9.999999E-29
9.999999E-28|129E74D1|9.999999E-28|9.999999E-28
9.999999E-27|14461205|9.999999E-27|9.999999E-27
9.999999E-26|15F79686|9.999999E-26|9.999999E-26
9.999999E-25|179ABE14|9.999999E-25|9.999999E-25
9.999999E-24|19416D99|9.999999E-24|9.999999E-24
9.999999E-23|1AF1C8FF|9.999999E-23|9.999999E-23
9.999999E-22|1C971D9F|9.999999E-22|9.999999E-22
9.999999E-21|1E3CE507|9.999999E-21|9.999999E-21
9.999999E-20|1FEC1E49|9.999999E-20|9.999999E-20
9.999999E-19|219392EE|9.999999E-19|9.999999E-19
9.999999E-18|233877A9|9.999999E-18|9.999999E-18
9.999999E-17|24E69593|9.999999E-17|9.999999E-17
9.999999E-16|26901D7C|9.999999E-16|9.999999E-16
9.999999E-15|283424DB|9.999999E-15|9.999999E-15
9.999999E-14|29E12E12|9.999999E-14|9.999999E-14
9.999999E-13|2B8CBCCB|9.999999E-13|9.999999E-13
9.999999E-12|2D2FEBFE|9.999999E-12|9.999999E-12
9.999999E-11|2EDBE6FD|9.999999E-11|9.999999E-11
9.999999E-10|3089705E|9.999999E-10|9.999999E-10
9.999999E-9|322BCC76|9.999999E-09|9.999999E-09
9.999999E-8|33D6BF93|9.999999E-08|9.999999E-08
9.999999E-7|358637BC|9.999999E-07|9.999999E-07
9.999999E-6|3727C5AB|9.999999E-06|9.999999E-06
9.999999E-5|38D1B716|9.999999E-05|9.999999E-05
9.999999E-4|3A83126E|0.0009999999|0.0009999999
9.999999E-3|3C23D709|0.009999999|0.009999999
9.999999E-2|3DCCCCCB|0.09999999|0.09999999
9.999999E-1|3F7FFFFE|0.9999999|0.9999999
9.999999E0|411FFFFF|9.999999|9.999999
9.999999E1|42C7FFFF|99.99999|99.99999
9.999999E2|4479FFFE|999.9999|999.9999
9.999999E3|461C3FFF|9999.999|9999.999
9.999999E4|47C34FFF|99999.99|99999.99
9.999999E5|497423FE|999999.9|999999.9
9.999999E6|4B18967F|9999999|9999999
9.999999E7|4CBEBC1F|99999990|99999990
9.999999E8|4E6E6B26|999999900|999999900
9.999999E9|501502F8|9.999999E+09|9.999999E+09
9.999999E10|51BA43B6|9.999999E+10|9.999999E+10
9.999999E11|5368D4A4|9.999999E+11|9.999999E+11
9.999999E12|551184E6|9.999999E+12|9.999999E+12
9.999999E13|56B5E620|9.999999E+13|9.999999E+13
9.999999E14|58635FA8|9.999999E+14|9.999999E+14
9.999999E15|5A0E1BC9|9.999999E+15|9.999999E+15
9.999999E16|5BB1A2BB|9.999999E+16|9.999999E+16
9.999999E17|5D5E0B6A|9.999999E+17|9.999999E+17
9.999999E18|5F0AC722|9.999999E+18|9.999999E+18
9.999999E19|60AD78EB|9.999999E+19|9.999999E+19
9.999999E20|6258D725|9.999999E+20|9.999999E+20
9.999999E21|64078677|9.999999E+21|9.999999E+21
9.999999E22|65A96815|9.999999E+22|9.999999E+22
9.999999E23|6753C21A|9.999999E+23|9.999999E+23
9.999999E24|69045951|1E+25|1E+25
9.999999E25|6AA56FA5|9.999999E+25|9.999999E+25
9.999999E26|6C4ECB8E|9.999999E+26|9.999999E+26
9.999999E27|6E013F39|1E+28|1E+28
9.999999E28|6FA18F07|9.999999E+28|9.999999E+28
9.999999E29|7149F2C8|9.999999E+29|9.999999E+29
9.999999E30|72FC6F7B|9.999999E+30|9.999999E+30
9.999999E31|749DC5AD|9.999999E+31|9.999999E+31
9.999999E32|76453718|9.999999E+32|9.999999E+32
9.999999E33|77F684DE|9.999999E+33|9.999999E+33
9.999999E34|799A130B|9.999999E+34|9.999999E+34
9.999999E35|7B4097CD|9.999999E+35|9.999999E+35
9.999999E36|7CF0BDC1|9.999999E+36|9.999999E+36
9.999999E37|7E967698|9.999999E+37|9.999999E+37
9.999999E38|7F800000|Infinity|∞
1.234567E-45|00000001|1E-45|1E-45
1.234567E-44|00000009|1.3E-44|1.3E-44
1.234567E-43|00000058|1.23E-43|1.23E-43
1.234567E-42|00000371|1.235E-42|1.235E-42
1.234567E-41|0000226A|1.2345E-41|1.2345E-41
1.234567E-40|00015826|1.23457E-40|1.23457E-40
1.234567E-39|000D7178|1.234566E-39|1.234566E-39
1.234567E-38|00866EB5|1.234567E-38|1.234567E-38
1.234567E-37|02280A62|1.234567E-37|1.234567E-37
1.234567E-36|03D20CFA|1.234567E-36|1.234567E-36
1.234567E-35|0583481C|1.234567E-35|1.234567E-35
1.234567E-34|07241A23|1.234567E-34|1.234567E-34
1.234567E-33|08CD20AC|1.234567E-33|1.234567E-33
1.234567E-32|0A80346C|1.234567E-32|1.234567E-32
1.234567E-31|0C204187|1.234567E-31|1.234567E-31
1.234567E-30|0DC851E8|1.234567E-30|1.234567E-30
1.234567E-29|0F7A6662|1.234567E-29|1.234567E-29
1.234567E-28|111C7FFD|1.234567E-28|1.234567E-28
1.234567E-27|12C39FFD|1.234567E-27|1.234567E-27
1.234567E-26|147487FC|1.234567E-26|1.234567E-26
1.234567E-25|1618D4FD|1.234567E-25|1.234567E-25
1.234567E-24|17BF0A3D|1.234567E-24|1.234567E-24
1.234567E-23|196ECCCC|1.234567E-23|1.234567E-23
1.234567E-22|1B153FFF|1.234567E-22|1.234567E-22
1.234567E-21|1CBA8FFF|1.234567E-21|1.234567E-21
1.234567E-20|1E6933FF|1.234567E-20|1.234567E-20
1.234567E-19|2011C080|1.234567E-19|1.234567E-19
1.234567E-18|21B6309F|1.234567E-18|1.234567E-18
1.234567E-17|2363BCC7|1.234567E-17|1.234567E-17
1.234567E-16|250E55FD|1.234567E-16|1.234567E-16
1.234567E-15|26B1EB7C|1.234567E-15|1.234567E-15
1.234567E-14|285E665B|1.234567E-14|1.234567E-14
1.234567E-13|2A0AFFF9|1.234567E-13|1.234567E-13
1.234567E-12|2BADBFF7|1.234567E-12|1.234567E-12
1.234567E-11|2D592FF4|1.234567E-11|1.234567E-11
1.234567E-10|2F07BDF9|1.234567E-10|1.234567E-10
1.234567E-9|30A9AD77|1.234567E-09|1.234567E-09
1.234567E-8|325418D5|1.234567E-08|1.234567E-08
1.234567E-7|34048F85|1.234567E-07|1.234567E-07
1.234567E-6|35A5B366|1.234567E-06|1.234567E-06
1.234567E-5|374F2040|1.234567E-05|1.234567E-05
1.234567E-4|39017428|0.0001234567|0.0001234567
1.234567E-3|3AA1D132|0.001234567|0.001234567
1.234567E-2|3C4A457E|0.01234567|0.01234567
1.234567E-1|3DFCD6DE|0.1234567|0.1234567
1.234567E0|3F9E064B|1.234567|1.234567
1.234567E1|414587DD|12.34567|12.34567
1.234567E2|42F6E9D5|123.4567|123.4567
1.234567E3|449A5225|1234.567|1234.567
1.234567E4|4640E6AE|12345.67|12345.67
1.234567E5|47F1205A|123456.7|123456.7
1.234567E6|4996B438|1234567|1234567
1.234567E7|4B3C6146|12345670|12345670
1.234567E8|4CEB7998|123456700|123456700
1.234567E9|4E932BFF|1.234567E+09|1.234567E+09
1.234567E10|5037F6FE|1.234567E+10|1.234567E+10
1.234567E11|51E5F4BE|1.234567E+11|1.234567E+11
1.234567E12|538FB8F7|1.234567E+12|1.234567E+12
1.234567E13|5533A734|1.234567E+13|1.234567E+13
1.234567E14|56E09101|1.234567E+14|1.234567E+14
1.234567E15|588C5AA1|1.234567E+15|1.234567E+15
1.234567E16|5A2F7149|1.234567E+16|1.234567E+16
1.234567E17|5BDB4D9B|1.234567E+17|1.234567E+17
1.234567E18|5D891081|1.234567E+18|1.234567E+18
1.234567E19|5F2B54A1|1.234567E+19|1.234567E+19
1.234567E20|60D629CA|1.234567E+20|1.234567E+20
1.234567E21|6285DA1E|1.234567E+21|1.234567E+21
1.234567E22|642750A6|1.234567E+22|1.234567E+22
1.234567E23|65D124CF|1.234567E+23|1.234567E+23
1.234567E24|6782B701|1.234567E+24|1.234567E+24
1.234567E25|692364C2|1.234567E+25|1.234567E+25
1.234567E26|6ACC3DF2|1.234567E+26|1.234567E+26
1.234567E27|6C7F4D6F|1.234567E+27|1.234567E+27
1.234567E28|6E1F9065|1.234567E+28|1.234567E+28
1.234567E29|6FC7747F|1.234567E+29|1.234567E+29
1.234567E30|7179519E|1.234567E+30|1.234567E+30
1.234567E31|731BD303|1.234567E+31|1.234567E+31
1.234567E32|74C2C7C4|1.234567E+32|1.234567E+32
1.234567E33|767379B4|1.234567E+33|1.234567E+33
1.234567E34|78182C11|1.234567E+34|1.234567E+34
1.234567E35|79BE3715|1.234567E+35|1.234567E+35
1.234567E36|7B6DC4DA|1.234567E+36|1.234567E+36
1.234567E37|7D149B08|1.234567E+37|1.234567E+37
1.234567E38|7EB9C1CB|1.234567E+38|1.234567E+38
8.9884657E-45|00000006|8E-45|8E-45
8.9884657E-44|00000040|9E-44|9E-44
8.9884657E-43|00000281|8.98E-43|8.98E-43
8.9884657E-42|0000190E|8.988E-42|8.988E-42
8.9884657E-41|0000FA90|8.9885E-41|8.9885E-41
8.9884657E-40|0009C99E|8.98846E-40|8.98846E-40
8.9884657E-39|0061E02F|8.988465E-39|8.988465E-39
8.9884657E-38|01F4B077|8.988466E-38|8.988466E-38
8.9884657E-37|0398EE4A|8.988466E-37|8.988466E-37
8.9884657E-36|053F29DD|8.988466E-36|8.988466E-36
8.9884657E-35|06EEF454|8.988466E-35|8.988466E-35
8.9884657E-34|089558B4|8.988465E-34|8.988465E-34
8.9884657E-33|0A3AAEE2|8.988466E-33|8.988466E-33
8.9884657E-32|0BE95A9A|8.988466E-32|8.988466E-32
8.9884657E-31|0D91D8A0|8.9884655E-31|8.9884655E-31
8.9884657E-30|0F364EC8|8.9884655E-30|8.9884655E-30
8.9884657E-29|10E3E27A|8.9884655E-29|8.9884655E-29
8.9884657E-28|128E6D8C|8.988465E-28|8.988465E-28
8.9884657E-27|143208F0|8.988466E-27|8.988466E-27
8.9884657E-26|15DE8B2B|8.9884654E-26|8.9884654E-26
8.9884657E-25|178B16FB|8.988466E-25|8.988466E-25
8.9884657E-24|192DDCBA|8.988466E-24|8.988466E-24
8.9884657E-23|1AD953E8|8.9884654E-23|8.9884654E-23
8.9884657E-22|1C87D471|8.988465E-22|8.988465E-22
8.9884657E-21|1E29C98E|8.988466E-21|8.988466E-21
8.9884657E-20|1FD43BF1|8.988466E-20|8.988466E-20
8.9884657E-19|2184A577|8.988466E-19|8.988466E-19
8.9884657E-18|2325CED4|8.9884655E-18|8.9884655E-18
8.9884657E-17|24CF4289|8.9884655E-17|8.9884655E-17
8.9884657E-16|26818996|8.988466E-16|8.988466E-16
8.9884657E-15|2821EBFB|8.9884655E-15|8.9884655E-15
8.9884657E-14|29CA66FA|8.9884656E-14|8.9884656E-14
8.9884657E-13|2B7D00B9|8.988466E-13|8.988466E-13
8.9884657E-12|2D1E2073|8.988465E-12|8.988465E-12
8.9884657E-11|2EC5A890|8.9884655E-11|8.9884655E-11
8.9884657E-10|307712B4|8.9884655E-10|8.9884655E-10
8.9884657E-9|321A6BB1|8.988466E-09|8.988466E-09
8.9884657E-8|33C1069D|8.988466E-08|8.988466E-08
8.9884657E-7|35714844|8.9884657E-07|8.9884657E-07
8.9884657E-6|3716CD2B|8.988466E-06|8.988466E-06
8.9884657E-5|38BC8075|8.9884656E-05|8.9884656E-05
8.9884657E-4|3A6BA092|0.00089884654|0.00089884654
8.9884657E-3|3C13445C|0.008988466|0.008988466
8.9884657E-2|3DB81572|0.08988465|0.08988465
8.9884657E-1|3F661ACF|0.89884657|0.89884657
8.9884657E0|410FD0C1|8.988465|8.988465
8.9884657E1|42B3C4F2|89.88466|89.88466
8.9884657E2|4460B62E|898.84656|898.84656
8.9884657E3|460C71DD|8988.466|8988.466
8.9884657E4|47AF8E54|89884.66|89884.66
8.9884657E5|495B71E9|898846.56|898846.56
8.9884657E6|4B092732|8988466|8988466
8.9884657E7|4CAB70FE|89884660|89884660
8.9884657E8|4E564D3E|898846600|898846600
8.9884657E9|5005F047|8.988466E+09|8.988466E+09
8.9884657E10|51A76C58|8.9884656E+10|8.9884656E+10
8.9884657E11|5351476E|8.9884656E+11|8.9884656E+11
8.9884657E12|5502CCA5|8.988466E+12|8.988466E+12
8.9884657E13|56A37FCE|8.988466E+13|8.988466E+13
8.9884657E14|584C5FC2|8.988466E+14|8.988466E+14
8.9884657E15|59FF77B2|8.9884657E+15|8.9884657E+15
8.9884657E16|5B9FAACF|8.9884655E+16|8.9884655E+16
8.9884657E17|5D479583|8.9884656E+17|8.9884656E+17
8.9884657E18|5EF97AE4|8.988466E+18|8.988466E+18
8.9884657E19|609BECCE|8.988465E+19|8.988465E+19
8.9884657E20|6242E802|8.988466E+20|8.988466E+20
8.9884657E21|63F3A203|8.988466E+21|8.988466E+21
8.9884657E22|65984542|8.988466E+22|8.988466E+22
8.9884657E23|673E5692|8.988466E+23|8.988466E+23
8.9884657E24|68EDEC36|8.9884654E+24|8.9884654E+24
8.9884657E25|6A94B3A2|8.988466E+25|8.988466E+25
8.9884657E26|6C39E08B|8.988466E+26|8.988466E+26
8.9884657E27|6DE858AD|8.9884656E+27|8.9884656E+27
8.9884657E28|6F91376C|8.988465E+28|8.988465E+28
8.9884657E29|71358547|8.9884655E+29|8.9884655E+29
8.9884657E30|72E2E699|8.9884656E+30|8.9884656E+30
8.9884657E31|748DD020|8.988466E+31|8.988466E+31
8.9884657E32|76314428|8.988466E+32|8.988466E+32
8.9884657E33|77DD9532|8.988466E+33|8.988466E+33
8.9884657E34|798A7D3F|8.988466E+34|8.988466E+34
8.9884657E35|7B2D1C8F|8.988466E+35|8.988466E+35
8.9884657E36|7CD863B2|8.9884655E+36|8.9884655E+36
8.9884657E37|7E873E4F|8.988465E+37|8.988465E+37
8.9884657E38|7F800000|Infinity|∞
3.1415927E-45|00000002|3E-45|3E-45
3.1415927E-44|00000016|3.1E-44|3.1E-44
3.1415927E-43|000000E0|3.14E-43|3.14E-43
3.1415927E-42|000008C2|3.142E-42|3.142E-42
3.1415927E-41|00005793|3.1416E-41|3.1416E-41
3.1415927E-40|00036BC0|3.1416E-40|3.1416E-40
3.1415927E-39|0022357B|3.141592E-39|3.141592E-39
3.1415927E-38|012B0B69|3.1415926E-38|3.1415926E-38
3.1415927E-37|02D5CE44|3.1415928E-37|3.1415928E-37
3.1415927E-36|0485A0EA|3.1415926E-36|3.1415926E-36
3.1415927E-35|06270925|3.1415927E-35|3.1415927E-35
3.1415927E-34|07D0CB6E|3.1415927E-34|3.1415927E-34
3.1415927E-33|09827F25|3.1415928E-33|3.1415928E-33
3.1415927E-32|0B231EEE|3.1415927E-32|3.1415927E-32
3.1415927E-31|0CCBE6A9|3.1415926E-31|3.1415926E-31
3.1415927E-30|0E7EE054|3.1415927E-30|3.1415927E-30
3.1415927E-29|101F4C34|3.1415926E-29|3.1415926E-29
3.1415927E-28|11C71F42|3.1415928E-28|3.1415928E-28
3.1415927E-27|1378E712|3.1415927E-27|3.1415927E-27
3.1415927E-26|151B906B|3.1415926E-26|3.1415926E-26
3.1415927E-25|16C27486|3.1415927E-25|3.1415927E-25
3.1415927E-24|187311A7|3.1415926E-24|3.1415926E-24
3.1415927E-23|1A17EB09|3.1415928E-23|3.1415928E-23
3.1415927E-22|1BBDE5CB|3.1415927E-22|3.1415927E-22
3.1415927E-21|1D6D5F3E|3.1415928E-21|3.1415928E-21
3.1415927E-20|1F145B86|3.1415925E-20|3.1415925E-20
3.1415927E-19|20B97268|3.1415927E-19|3.1415927E-19
3.1415927E-18|2267CF02|3.1415927E-18|3.1415927E-18
3.1415927E-17|2410E161|3.1415926E-17|3.1415926E-17
3.1415927E-16|25B519BA|3.1415928E-16|3.1415928E-16
3.1415927E-15|27626028|3.1415927E-15|3.1415927E-15
3.1415927E-14|290D7C19|3.1415927E-14|3.1415927E-14
3.1415927E-13|2AB0DB1F|3.1415926E-13|3.1415926E-13
3.1415927E-12|2C5D11E7|3.1415927E-12|3.1415927E-12
3.1415927E-11|2E0A2B30|3.1415925E-11|3.1415925E-11
3.1415927E-10|2FACB5FD|3.1415928E-10|3.1415928E-10
3.1415927E-9|3157E37C|3.1415928E-09|3.1415928E-09
3.1415927E-8|3306EE2D|3.1415926E-08|3.1415926E-08
3.1415927E-7|34A8A9B9|3.1415928E-07|3.1415928E-07
3.1415927E-6|3652D427|3.1415927E-06|3.1415927E-06
3.1415927E-5|3803C498|3.1415926E-05|3.1415926E-05
3.1415927E-4|39A4B5BE|0.00031415926|0.00031415926
3.1415927E-3|3B4DE32E|0.0031415927|0.0031415927
3.1415927E-2|3D00ADFD|0.03141593|0.03141593
3.1415927E-1|3EA0D97C|0.31415927|0.31415927
3.1415927E0|40490FDB|3.1415927|3.1415927
3.1415927E1|41FB53D2|31.415928|31.415928
3.1415927E2|439D1463|314.15927|314.15927
3.1415927E3|4544597C|3141.5928|3141.5928
3.1415927E4|46F56FDB|31415.928|31415.928
3.1415927E5|489965E9|314159.28|314159.28
3.1415927E6|4A3FBF63|3141592.8|3141592.8
3.1415927E7|4BEFAF3C|31415928|31415928
3.1415927E8|4D95CD85|314159260|314159260
3.1415927E9|4F3B40E6|3.1415926E+09|3.1415926E+09
3.1415927E10|50EA1120|3.1415927E+10|3.1415927E+10
3.1415927E11|52924AB4|3.1415927E+11|3.1415927E+11
3.1415927E12|5436DD61|3.1415927E+12|3.1415927E+12
3.1415927E13|55E494B9|3.1415926E+13|3.1415926E+13
3.1415927E14|578EDCF4|3.1415928E+14|3.1415928E+14
3.1415927E15|59329431|3.1415928E+15|3.1415928E+15
3.1415927E16|5ADF393D|3.1415927E+16|3.1415927E+16
3.1415927E17|5C8B83C6|3.1415927E+17|3.1415927E+17
3.1415927E18|5E2E64B8|3.1415928E+18|3.1415928E+18
3.1415927E19|5FD9FDE6|3.1415928E+19|3.1415928E+19
3.1415927E20|61883EAF|3.1415925E+20|3.1415925E+20
3.1415927E21|632A4E5B|3.1415926E+21|3.1415926E+21
3.1415927E22|64D4E1F2|3.1415927E+22|3.1415927E+22
3.1415927E23|66850D37|3.1415926E+23|3.1415926E+23
3.1415927E24|68265085|3.1415926E+24|3.1415926E+24
3.1415927E25|69CFE4A7|3.1415928E+25|3.1415928E+25
3.1415927E26|6B81EEE8|3.1415927E+26|3.1415927E+26
3.1415927E27|6D226AA2|3.1415927E+27|3.1415927E+27
3.1415927E28|6ECB054B|3.1415928E+28|3.1415928E+28
3.1415927E29|707DC69D|3.1415926E+29|3.1415926E+29
3.1415927E30|721E9C22|3.1415926E+30|3.1415926E+30
3.1415927E31|73C6432B|3.1415927E+31|3.1415927E+31
3.1415927E32|7577D3F6|3.1415928E+32|3.1415928E+32
3.1415927E33|771AE479|3.1415925E+33|3.1415925E+33
3.1415927E34|78C19D98|3.1415927E+34|3.1415927E+34
3.1415927E35|7A7204FE|3.1415927E+35|3.1415927E+35
3.1415927E36|7C17431F|3.1415928E+36|3.1415928E+36
3.1415927E37|7DBD13E6|3.1415926E+37|3.1415926E+37
3.1415927E38|7F6C58E0|3.1415927E+38|3.1415927E+38
2.7182817E-45|00000002|3E-45|3E-45
2.7182817E-44|00000013|2.7E-44|2.7E-44
2.7182817E-43|000000C2|2.72E-43|2.72E-43
2.7182817E-42|00000794|2.719E-42|2.719E-42
2.7182817E-41|00004BC6|2.7182E-41|2.7182E-41
2.7182817E-40|0002F5BF|2.71828E-40|2.71828E-40
2.7182817E-39|001D9977|2.718282E-39|2.718282E-39
2.7182817E-38|0113FF51|2.7182816E-38|2.7182816E-38
2.7182817E-37|02B8FF26|2.7182818E-37|2.7182818E-37
2.7182817E-36|04673EEF|2.7182817E-36|2.7182817E-36
2.7182817E-35|06108755|2.7182816E-35|2.7182816E-35
2.7182817E-34|07B4A92B|2.7182818E-34|2.7182818E-34
2.7182817E-33|0961D375|2.7182816E-33|2.7182816E-33
2.7182817E-32|0B0D2429|2.7182816E-32|2.7182816E-32
2.7182817E-31|0CB06D34|2.7182818E-31|2.7182818E-31
2.7182817E-30|0E5C8881|2.7182818E-30|2.7182818E-30
2.7182817E-29|1009D550|2.7182816E-29|2.7182816E-29
2.7182817E-28|11AC4AA4|2.7182816E-28|2.7182816E-28
2.7182817E-27|13575D4E|2.7182818E-27|2.7182818E-27
2.7182817E-26|15069A50|2.7182816E-26|2.7182816E-26
2.7182817E-25|16A840E5|2.7182818E-25|2.7182818E-25
2.7182817E-24|1852511E|2.7182818E-24|2.7182818E-24
2.7182817E-23|1A0372B3|2.7182818E-23|2.7182818E-23
2.7182817E-22|1BA44F5F|2.7182816E-22|2.7182816E-22
2.7182817E-21|1D4D6337|2.7182817E-21|2.7182817E-21
2.7182817E-20|1F005E02|2.7182816E-20|2.7182816E-20
2.7182817E-19|20A07583|2.7182817E-19|2.7182817E-19
2.7182817E-18|224892E4|2.7182818E-18|2.7182818E-18
2.7182817E-17|23FAB79D|2.7182818E-17|2.7182818E-17
2.7182817E-16|259CB2C2|2.7182817E-16|2.7182817E-16
2.7182817E-15|2743DF72|2.7182816E-15|2.7182816E-15
2.7182817E-14|28F4D74F|2.7182817E-14|2.7182817E-14
2.7182817E-13|2A990691|2.7182816E-13|2.7182816E-13
2.7182817E-12|2C3F4836|2.7182818E-12|2.7182818E-12
2.7182817E-11|2DEF1A43|2.7182817E-11|2.7182817E-11
2.7182817E-10|2F95706A|2.7182817E-10|2.7182817E-10
2.7182817E-9|313ACC84|2.7182816E-09|2.7182816E-09
2.7182817E-8|32E97FA6|2.7182818E-08|2.7182818E-08
2.7182817E-7|3491EFC7|2.7182816E-07|2.7182816E-07
2.7182817E-6|36366BB9|2.7182816E-06|2.7182816E-06
2.7182817E-5|37E406A8|2.7182818E-05|2.7182818E-05
2.7182817E-4|398E8429|0.00027182818|0.00027182818
2.7182817E-3|3B322533|0.0027182817|0.0027182817
2.7182817E-2|3CDEAE80|0.027182817|0.027182817
2.7182817E-1|3E8B2D10|0.27182817|0.27182817
2.7182817E0|402DF854|2.7182817|2.7182817
2.7182817E1|41D97669|27.182817|27.182817
2.7182817E2|4387EA01|271.82816|271.82816
2.7182817E3|4529E482|2718.2817|2718.2817
2.7182817E4|46D45DA2|27182.816|27182.816
2.7182817E5|4884BA85|271828.16|271828.16
2.7182817E6|4A25E927|2718281.8|2718281.8
2.7182817E7|4BCF6370|27182816|27182816
2.7182817E8|4D819E26|271828160|271828160
2.7182817E9|4F2205B0|2.7182817E+09|2.7182817E+09
2.7182817E10|50CA871C|2.7182817E+10|2.7182817E+10
2.7182817E11|527D28E3|2.7182817E+11|2.7182817E+11
2.7182817E12|541E398E|2.7182818E+12|2.7182818E+12
2.7182817E13|55C5C7F1|2.7182817E+13|2.7182817E+13
2.7182817E14|577739EE|2.7182818E+14|2.7182818E+14
2.7182817E15|591A8434|2.7182816E+15|2.7182816E+15
2.7182817E16|5AC12542|2.7182818E+16|2.7182818E+16
2.7182817E17|5C716E92|2.7182817E+17|2.7182817E+17
2.7182817E18|5E16E51B|2.7182816E+18|2.7182816E+18
2.7182817E19|5FBC9E62|2.7182817E+19|2.7182817E+19
2.7182817E20|616BC5FB|2.7182818E+20|2.7182818E+20
2.7182817E21|63135BBD|2.7182818E+21|2.7182818E+21
2.7182817E22|64B832AC|2.7182818E+22|2.7182818E+22
2.7182817E23|66663F57|2.7182818E+23|2.7182818E+23
2.7182817E24|680FE796|2.7182817E+24|2.7182817E+24
2.7182817E25|69B3E17C|2.7182818E+25|2.7182818E+25
2.7182817E26|6B60D9DB|2.7182818E+26|2.7182818E+26
2.7182817E27|6D0C8829|2.7182818E+27|2.7182818E+27
2.7182817E28|6EAFAA33|2.7182817E+28|2.7182817E+28
2.7182817E29|705B94BF|2.7182816E+29|2.7182816E+29
2.7182817E30|72093CF8|2.7182818E+30|2.7182818E+30
2.7182817E31|73AB8C36|2.7182818E+31|2.7182818E+31
2.7182817E32|75566F43|2.7182817E+32|2.7182817E+32
2.7182817E33|7706058A|2.7182817E+33|2.7182817E+33
2.7182817E34|78A786EC|2.7182816E+34|2.7182816E+34
2.7182817E35|7A5168A7|2.7182816E+35|2.7182816E+35
2.7182817E36|7C02E169|2.7182818E+36|2.7182818E+36
2.7182817E37|7DA399C3|2.7182817E+37|2.7182817E+37
2.7182817E38|7F4C8034|2.7182818E+38|2.7182818E+38
6.0221408E-45|00000004|6E-45|6E-45
6.0221408E-44|0000002B|6E-44|6E-44
6.0221408E-43|000001AE|6.03E-43|6.03E-43
6.0221408E-42|000010CA|6.023E-42|6.023E-42
6.0221408E-41|0000A7DF|6.0221E-41|6.0221E-41
6.0221408E-40|00068EBA|6.02214E-40|6.02214E-40
6.0221408E-39|00419347|6.02214E-39|6.02214E-39
6.0221408E-38|01A3F032|6.0221407E-38|6.0221407E-38
6.0221408E-37|034CEC3F|6.022141E-37|6.022141E-37
6.0221408E-36|050013A7|6.022141E-36|6.022141E-36
6.0221408E-35|06A01891|6.022141E-35|6.022141E-35
6.0221408E-34|08481EB5|6.0221407E-34|6.0221407E-34
6.0221408E-33|09FA2663|6.022141E-33|6.022141E-33
6.0221408E-32|0B9C57FE|6.022141E-32|6.022141E-32
6.0221408E-31|0D436DFD|6.022141E-31|6.022141E-31
6.0221408E-30|0EF4497C|6.0221407E-30|6.0221407E-30
6.0221408E-29|1098ADEE|6.022141E-29|6.022141E-29
6.0221408E-28|123ED969|6.0221408E-28|6.0221408E-28
6.0221408E-27|13EE8FC3|6.0221407E-27|6.0221407E-27
6.0221408E-26|159519DA|6.022141E-26|6.022141E-26
6.0221408E-25|173A6051|6.022141E-25|6.022141E-25
6.0221408E-24|18E8F865|6.022141E-24|6.022141E-24
6.0221408E-23|1A919B3F|6.022141E-23|6.022141E-23
6.0221408E-22|1C36020F|6.022141E-22|6.022141E-22
6.0221408E-21|1DE38292|6.0221406E-21|6.0221406E-21
6.0221408E-20|1F8E319C|6.022141E-20|6.022141E-20
6.0221408E-19|2131BE02|6.0221406E-19|6.0221406E-19
6.0221408E-18|22DE2D83|6.022141E-18|6.022141E-18
6.0221408E-17|248ADC72|6.022141E-17|6.022141E-17
6.0221408E-16|262D938E|6.0221406E-16|6.0221406E-16
6.0221408E-15|27D8F872|6.022141E-15|6.022141E-15
6.0221408E-14|29879B47|6.0221407E-14|6.0221407E-14
6.0221408E-13|2B298219|6.022141E-13|6.022141E-13
6.0221408E-12|2CD3E29F|6.0221407E-12|6.0221407E-12
6.0221408E-11|2E846DA4|6.022141E-11|6.022141E-11
6.0221408E-10|3025890C|6.0221406E-10|6.0221406E-10
6.0221408E-9|31CEEB50|6.022141E-09|6.022141E-09
6.0221408E-8|33815312|6.022141E-08|6.022141E-08
6.0221408E-7|3521A7D6|6.022141E-07|6.022141E-07
6.0221408E-6|36CA11CC|6.022141E-06|6.022141E-06
6.0221408E-5|387C963F|6.022141E-05|6.022141E-05
6.0221408E-4|3A1DDDE7|0.0006022141|0.0006022141
6.0221408E-3|3BC55561|0.006022141|0.006022141
6.0221408E-2|3D76AAB9|0.060221408|0.060221408
6.0221408E-1|3F1A2AB4|0.6022141|0.6022141
6.0221408E0|40C0B561|6.022141|6.022141
6.0221408E1|4270E2B9|60.22141|60.22141
6.0221408E2|44168DB3|602.21405|602.21405
6.0221408E3|45BC3120|6022.1406|6022.1406
6.0221408E4|476B3D68|60221.406|60221.406
6.0221408E5|49130661|602214.06|602214.06
6.0221408E6|4AB7C7FA|6022141|6022141
6.0221408E7|4C65B9F8|60221410|60221410
6.0221408E8|4E0F943B|602214100|602214100
6.0221408E9|4FB3794A|6.022141E+09|6.022141E+09
6.0221408E10|5160579C|6.0221407E+10|6.0221407E+10
6.0221408E11|530C36C2|6.022141E+11|6.022141E+11
6.0221408E12|54AF4472|6.022141E+12|6.022141E+12
6.0221408E13|565B158F|6.022141E+13|6.022141E+13
6.0221408E14|5808ED79|6.022141E+14|6.022141E+14
6.0221408E15|59AB28D7|6.0221406E+15|6.0221406E+15
6.0221408E16|5B55F30D|6.0221407E+16|6.0221407E+16
6.0221408E17|5D05B7E8|6.0221406E+17|6.0221406E+17
6.0221408E18|5EA725E2|6.0221406E+18|6.0221406E+18
6.0221408E19|6050EF5B|6.022141E+19|6.022141E+19
6.0221408E20|62029599|6.022141E+20|6.022141E+20
6.0221408E21|63A33AFF|6.022141E+21|6.022141E+21
6.0221408E22|654C09BF|6.022141E+22|6.022141E+22
6.0221408E23|66FF0C2E|6.0221406E+23|6.0221406E+23
6.0221408E24|689F679D|6.022141E+24|6.022141E+24
6.0221408E25|6A474184|6.0221407E+25|6.0221407E+25
6.0221408E26|6BF911E5|6.0221407E+26|6.0221407E+26
6.0221408E27|6D9BAB2F|6.0221406E+27|6.0221406E+27
6.0221408E28|6F4295FB|6.0221407E+28|6.0221407E+28
6.0221408E29|70F33B7A|6.0221408E+29|6.0221408E+29
6.0221408E30|7298052C|6.0221407E+30|6.0221407E+30
6.0221408E31|743E0677|6.0221407E+31|6.0221407E+31
6.0221408E32|75ED8815|6.0221408E+32|6.0221408E+32
6.0221408E33|7794750D|6.0221407E+33|6.0221407E+33
6.0221408E34|79399250|6.0221406E+34|6.0221406E+34
6.0221408E35|7AE7F6E5|6.022141E+35|6.022141E+35
6.0221408E36|7C90FA4F|6.022141E+36|6.022141E+36
6.0221408E37|7E3538E3|6.022141E+37|6.022141E+37
6.0221408E38|7F800000|Infinity|∞
0|00000000|0|0
-0|80000000|-0|-0
0.1|3DCCCCCD|0.1|0.1
0.3|3E99999A|0.3|0.3
0.5|3F000000|0.5|0.5
1.5|3FC00000|1.5|1.5
-2.25|C0100000|-2.25|-2.25
98765.43|47C0E6B7|98765.43|98765.43
123456.78|47F12064|123456.78|123456.78
100000|47C35000|100000|100000
1000000|49742400|1000000|1000000
1234567|4996B438|1234567|1234567
12345678|4B3C614E|12345678|12345678
99999999|4CBEBC20|100000000|100000000
10000000|4B189680|10000000|10000000
100000000|4CBEBC20|100000000|100000000
123456789|4CEB79A3|123456790|123456790
999999999|4E6E6B28|1E+09|1E+09
1000000000|4E6E6B28|1E+09|1E+09
1234567890|4E932C06|1.234568E+09|1.234568E+09
150000000|4D0F0D18|150000000|150000000
16777216|4B800000|16777216|16777216
16777218|4B800001|16777218|16777218
2147483647|4F000000|2.1474836E+09|2.1474836E+09
10000000000|501502F9|1E+10|1E+10
100000000000000|56B5E621|1E+14|1E+14
1000000000000000|58635FA9|1E+15|1E+15
0.0001|38D1B717|0.0001|0.0001
0.00012345|3901725B|0.00012345|0.00012345
0.00001|3727C5AC|1E-05|1E-05
0.000001|358637BD|1E-06|1E-06
0.0000001|33D6BF95|1E-07|1E-07
1E-38|006CE3EE|1E-38|1E-38
1.17549435E-38|00800000|1.1754944E-38|1.1754944E-38
1.1754942E-38|007FFFFF|1.1754942E-38|1.1754942E-38
1E-40|000116C2|1E-40|1E-40
1.4E-45|00000001|1E-45|1E-45
7E-46|00000000|0|0
1E-45|00000001|1E-45|1E-45
3.4028235E38|7F7FFFFF|3.4028235E+38|3.4028235E+38
3.402823E38|7F7FFFFD|3.402823E+38|3.402823E+38
1.0000001|3F800001|1.0000001|1.0000001
8388609|4B000001|8388609|8388609
1234567.8|4996B43E|1234567.8|1234567.8
-12345678|CB3C614E|-12345678|-12345678
NaN|FFC00000|NaN|NaN
Infinity|7F800000|Infinity|∞
-Infinity|FF800000|-Infinity|-∞
1e10|501502F9|1E+10|1E+10
1.0e10|501502F9|1E+10|1E+10
-1e10|D01502F9|-1E+10|-1E+10
0.5e1|40A00000|5|5
12345679|4B3C614F|12345679|12345679
123456790|4CEB79A3|123456790|123456790
99999994|4CBEBC1F|99999990|99999990
1.00000006E8|4CBEBC21|100000010|100000010
1.0000001E8|4CBEBC21|100000010|100000010";
        let mut lines = 0;
        for line in GRID.lines() {
            let mut fields = line.split('|');
            let input = fields.next().expect("the input");
            let bits = u32::from_str_radix(fields.next().expect("the bits"), 16).expect("hex bits");
            let inv = fields.next().expect("the invariant text");
            let en_us = fields.next().expect("the en-US text");
            assert!(fields.next().is_none(), "line {line:?} has extra fields");
            let value = f32::from_bits(bits);
            assert_eq!(single_text(value, false), inv, "invariant {input:?}");
            assert_eq!(single_text(value, true), en_us, "en-US {input:?}");
            lines += 1;
        }
        assert_eq!(lines, 729, "the grid carries 729 values");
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

    /// The fixture tokens the oracle writes: `s<hex UTF-8>`, `i<decimal>`,
    /// `f<8 hex digits of the f32 bits>` and `v<three such bit groups>`.
    fn decode_items(tokens: &[String]) -> Vec<LslValue> {
        tokens
            .iter()
            .map(|token| {
                let mut chars = token.chars();
                match (chars.next(), chars.as_str()) {
                    (Some('s'), text) => LslValue::Str(decode_text(text)),
                    (Some('i'), number) => LslValue::Int(number.parse().expect("the integer item")),
                    (Some('f'), bits) => LslValue::Float(f32::from_bits(bits_of(bits))),
                    (Some('v'), bits) => {
                        let words: Vec<f32> = bits
                            .as_bytes()
                            .chunks(8)
                            .map(|chunk| {
                                let hex = std::str::from_utf8(chunk).expect("the hex digits");
                                f32::from_bits(bits_of(hex))
                            })
                            .collect();
                        assert_eq!(words.len(), 3, "a vector item is three bit groups: {token}");
                        LslValue::Vector([words[0], words[1], words[2]])
                    }
                    _ => panic!("an item is s<hex>, i<decimal>, f<bits> or v<bits>: {token}"),
                }
            })
            .collect()
    }

    fn bits_of(text: &str) -> u32 {
        u32::from_str_radix(text, 16).expect("the recorded bits are hex")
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

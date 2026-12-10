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
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs 16617-16758
//     (listCompare, iwMatchList, iwListIncludesElements, iwReverseList,
//      iwListRemoveElements, iwListRemoveDuplicates)
//   Source/InWorldz.Phlox/Types/LSLList.cs 151-168, 252-343, 345-464
//     (Append and operator +, GetSublist, GetVector3Item, GetQuaternionItem,
//      GetLSLFloatItem, GetLSLIntegerItem, GetLSLStringItem)
//   Source/InWorldz.Phlox/Util/MemoryCalc.cs 19-56 (CalcSizeOf)
//   Source/InWorldz.Phlox/Types/LSLList.cs 75-96, 113-125 (the three
//     constructors that run it, CheckMemorySize, CalcMemSize)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// This file was changed: it keeps the six bodies above, the element reads they
// make and the size each result construction is checked against. The list
// equality the three edits use is the pinned runtime's boxed comparison, which
// is not the primitive comparison `listCompare` makes; both are here, and
// docs/found/Q363.md records the probes. Ferroan changes: Copyright (c) 2026
// Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Phlox's list match and edit (P4.F2.9, Q363): [`iw_match_list`],
//! [`iw_list_includes_elements`], [`iw_reverse_list`],
//! [`iw_list_remove_elements`] and [`iw_list_remove_duplicates`].
//!
//! The five bodies are `LSLSystemAPI.cs` 16617-16758 at the pin, read over an
//! [`LslValue`] list the way `LSLList.Data` holds it. Two of them answer with
//! an integer and three with a list, and three calls can shout: the text they
//! hand `ScriptShoutError` comes back in [`IwInt::shout`] and [`IwList::shout`],
//! and the value comes back either way, so the script keeps running. The engine speaks that text on
//! `DEBUG_CHANNEL` as `Script error: ` plus it, and then writes the 15 ms
//! `ChatSleep` (`LSLSystemAPI.cs` 269-272); the sleep is the engine's and
//! P4.23's, not this row's.
//!
//! The equality is not one rule. `listCompare` (16617-16632) reads two elements
//! through the typed getters and compares them as primitives, so a NaN float
//! never matches itself there. `iwListIncludesElements` and
//! `iwListRemoveElements` compare boxed objects with `object.Equals`
//! (16675, 16719, 16725, 16743), and the pinned .NET 10 answers that a boxed
//! NaN equals a boxed NaN while `-0.0` equals `0.0`. `iwListRemoveDuplicates`
//! runs `Distinct()` (16758), which compares a hash and then `Equals`, so it
//! collapses those same two pairs but keeps two NaN vectors apart, because a
//! `Vector3` compares its components as primitives. [`boxed_equals`] and
//! [`DistinctKey`] are those two rules, and the recording compares them.
//!
//! One bound, and it is the reference's own: every construction of a new
//! `LSLList` from elements runs `CheckMemorySize` (`LSLList.cs` 88-96), which
//! throws `CheckException("Out of memory")` once `MemoryCalc.CalcSizeOf` reads
//! more than `MAX_MEMORY` (0x20000) estimated bytes. Nothing catches it, so the
//! scheduler stops the script with that shout (PHASE4-FUNCTIONS-PURE.md
//! section 1). Ferroan refuses at the same size before it keeps the result, and
//! reports it through ferroan-diag at `script.listedit-heap-bytes`
//! ([`IwListError::OverHeap`]). The paths that return the list they were given
//! construct nothing and are not checked, as at the pin.

use std::collections::HashMap;

use ferroan_diag::{Kind, SCRIPT_LISTEDIT_HEAP_BYTES, refuse};

use super::LslValue;
use super::omv;

/// `LSLList.MAX_MEMORY` (`LSLList.cs` 91): the largest estimated size a new
/// list may hold before `CheckMemorySize` throws.
const MAX_MEMORY: u64 = 0x20000;

/// The answer of a call the pin answers with an integer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IwInt {
    /// The integer the call returns.
    pub value: i32,
    /// The text handed `ScriptShoutError`, when the call shouts.
    pub shout: Option<String>,
}

/// The answer of a call the pin answers with a list.
#[derive(Clone, Debug, PartialEq)]
pub struct IwList {
    /// The list the call returns. The paths that return their input hand back
    /// the same elements, as the pin hands back the same `LSLList`.
    pub value: Vec<LslValue>,
    /// The text handed `ScriptShoutError`, when the call shouts.
    pub shout: Option<String>,
}

/// What a list construction that the pin refuses returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IwListError {
    /// `LSLList.CheckMemorySize` (88-96) threw `CheckException("Out of
    /// memory")`: `MemoryCalc.CalcSizeOf` read more than `MAX_MEMORY` bytes for
    /// the elements this construction was about to store. Nothing in these six
    /// bodies catches it, so the engine stops the script and shouts
    /// `Script error: Script {asset} encountered a problem and was stopped:
    /// Out of memory`. The field is the estimated size that crossed the cap.
    OverHeap { size: u64 },
}

impl std::fmt::Display for IwListError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::OverHeap { size } => {
                write!(f, "Out of memory (the list would hold {size} bytes)")
            }
        }
    }
}

impl std::error::Error for IwListError {}

/// `MemoryCalc.CalcSizeOf` (`MemoryCalc.cs` 19-56) for one element: an integer
/// or a float is 4 bytes, a string is 4 plus two per UTF-16 unit, a vector 12
/// and a rotation 16. A nested list recurses, and an LSL script cannot build
/// one, so [`LslValue`] has no such case.
fn size_of_item(value: &LslValue) -> u64 {
    match value {
        LslValue::Int(_) | LslValue::Float(_) => 4,
        LslValue::Str(text) => 4 + 2 * text.encode_utf16().count() as u64,
        LslValue::Vector(_) => 12,
        LslValue::Rotation(_) => 16,
    }
}

/// `MemoryCalc.CalcSizeOf` over a run of elements, and the check
/// `LSLList.CheckMemorySize` makes of it. Every construction of a new list from
/// elements in these six bodies runs it, so the refusal stands where C# throws,
/// before the result is kept.
fn check_heap(items: &[LslValue]) -> Result<(), IwListError> {
    let mut size = 0u64;
    for item in items {
        size += size_of_item(item);
    }
    if size > MAX_MEMORY {
        refuse(
            SCRIPT_LISTEDIT_HEAP_BYTES,
            Kind::Hard,
            MAX_MEMORY,
            size,
            "script.listedit",
        );
        return Err(IwListError::OverHeap { size });
    }
    Ok(())
}

/// `llGetListEntryType` (`LSLSystemAPI.cs` 16119-16134) for one element of an
/// [`LslValue`] list: an integer is 1, a float 2, a string that `UUID.TryParse`
/// accepts 4 and any other string 3, a vector 5 and a rotation 6. The type 0
/// arm is a nested list, which an LSL script cannot build.
fn entry_type(value: &LslValue) -> i32 {
    match value {
        LslValue::Int(_) => 1,
        LslValue::Float(_) => 2,
        LslValue::Str(text) => {
            if omv::uuid_try_parse(text).is_some() {
                4
            } else {
                3
            }
        }
        LslValue::Vector(_) => 5,
        LslValue::Rotation(_) => 6,
    }
}

/// `listCompare` (`LSLSystemAPI.cs` 16617-16632): 1 when the two lists hold the
/// same length of the same types at the same values, 0 otherwise.
///
/// The types must be equal and non-zero, so each typed getter reads the one
/// kind both elements hold, and the comparison is the primitive one the line
/// writes: `!=` on two integers, on two floats, on two strings, on two vectors
/// and on two rotations. A float pair therefore compares as IEEE does, and a
/// NaN never matches itself here, which is the difference from
/// [`boxed_equals`]. Rust's `f32` inequality is that IEEE inequality, and its
/// array equality compares component by component, so both arms carry over
/// unchanged.
fn list_compare(list1: &[LslValue], list2: &[LslValue]) -> i32 {
    if list1.len() != list2.len() {
        return 0;
    }
    for (one, two) in list1.iter().zip(list2) {
        let t1 = entry_type(one);
        let t2 = entry_type(two);
        if t1 != t2 || (t1 == 0 && t2 == 0) {
            return 0;
        }
        let differs = match t1 {
            1 => matches!(
                (one, two),
                (LslValue::Int(a), LslValue::Int(b)) if a != b
            ),
            2 => matches!(
                (one, two),
                (LslValue::Float(a), LslValue::Float(b)) if a != b
            ),
            3 | 4 => matches!(
                (one, two),
                (LslValue::Str(a), LslValue::Str(b)) if a != b
            ),
            5 => matches!(
                (one, two),
                (LslValue::Vector(a), LslValue::Vector(b)) if a != b
            ),
            6 => matches!(
                (one, two),
                (LslValue::Rotation(a), LslValue::Rotation(b)) if a != b
            ),
            _ => false,
        };
        if differs {
            return 0;
        }
    }
    1
}

/// `LSLList.GetSublist` (`LSLList.cs` 252-343) for the ranges these six bodies
/// ask for. Both indices are normalised against the length once, as the C# does,
/// and a start past the end or an end still negative after that is the empty
/// list. The segmented case (start past end) is the prefix joined with the rest,
/// which is what `operator +` and `Append` do; no call in this row reaches it,
/// and it is here so the port is total over the indices C# can pass.
fn get_sublist(list: &[LslValue], start: i32, end: i32) -> Result<Vec<LslValue>, IwListError> {
    // An empty list has no sublist. C# answers the empty list for any indices,
    // and without this guard the clamps below raise `start` to 0 and drive `end`
    // to -1, so the inclusive slice at the foot of the first branch runs past
    // the end. This keeps the totality the doc above claims.
    if list.is_empty() {
        return Ok(Vec::new());
    }
    let len = list.len() as i32;
    let mut start = start;
    let mut end = end;
    if start < 0 {
        start += len;
    }
    if end < 0 {
        end += len;
    }
    if start <= end {
        if start >= len || end < 0 {
            return Ok(Vec::new());
        }
        let mut end = end;
        if end >= len {
            end = len - 1;
        }
        let mut start = start;
        if start < 0 {
            start = 0;
        }
        // The arithmetic above keeps 0 <= start <= end < len: `end` was
        // clamped down to len - 1 and `start` up to 0, and `start <= end`
        // held before either clamp. So this slice is in range.
        let piece = &list[start as usize..=end as usize];
        check_heap(piece)?;
        return Ok(piece.to_vec());
    }
    // The segmented case: the prefix [0, end], then the rest [start, len).
    let mut prefix = if end < 0 {
        if start < 0 {
            return Ok(list.to_vec());
        }
        Vec::new()
    } else {
        get_sublist(list, 0, end)?
    };
    if start >= len {
        return Ok(prefix);
    }
    // start is non-negative here — the end-still-negative branch returned
    // above when start was negative too, and otherwise start > end >= 0 —
    // and under len, so the slice is in range.
    let tail = &list[start as usize..];
    check_heap(tail)?;
    prefix.extend_from_slice(tail);
    check_heap(&prefix)?;
    Ok(prefix)
}

/// `src.Data[b].Equals(elements.Data[a])` (16675) and the same call the two
/// edits make (16719, 16725, 16743): the pinned .NET 10 boxed comparison.
///
/// Two elements of different kinds are never equal, so an integer 1 does not
/// match a float 1.0. Two strings compare ordinally, as `String.Equals` does.
/// Two floats compare as `Single.Equals` does, which the pinned runtime answers
/// for two NaNs as equal and for `-0.0` and `0.0` as equal, where the primitive
/// `!=` of [`list_compare`] says the opposite about a NaN. A vector and a
/// rotation compare their components as primitives, so two NaN vectors are not
/// equal here even though two NaN floats are.
fn boxed_equals(one: &LslValue, two: &LslValue) -> bool {
    match (one, two) {
        (LslValue::Int(a), LslValue::Int(b)) => a == b,
        (LslValue::Float(a), LslValue::Float(b)) => boxed_float_equals(*a, *b),
        (LslValue::Str(a), LslValue::Str(b)) => a == b,
        (LslValue::Vector(a), LslValue::Vector(b)) => a == b,
        (LslValue::Rotation(a), LslValue::Rotation(b)) => a == b,
        _ => false,
    }
}

/// `Single.Equals` on two boxed floats: `a == b`, or both NaN.
fn boxed_float_equals(a: f32, b: f32) -> bool {
    a == b || (a.is_nan() && b.is_nan())
}

/// The bucket `Enumerable.Distinct` (16758) puts an element in: its hash code,
/// in the shape the pinned runtime writes it. `Distinct` keeps an element only
/// when no element already kept shares its bucket and is `Equals` to it, so the
/// bucket is where two elements that could be equal meet, and
/// [`boxed_equals`] decides inside it.
///
/// A float's bucket is its bits with `-0.0` written as `0.0` and every NaN as
/// one NaN, because `Single.GetHashCode` gives `-0.0` and `0.0` the same hash
/// and gives every NaN the same one. A vector's and a rotation's is their
/// components' buckets, and there a NaN also folds to the one bucket: the
/// components' hashes fold the same way, yet their `Equals` compares components
/// as primitives, so two NaN vectors meet in one bucket and stay two elements
/// there. That is why the bucket alone does not decide.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum DistinctKey {
    Int(i32),
    Float(u32),
    Str(String),
    Vector([u32; 3]),
    Rotation([u32; 4]),
}

impl DistinctKey {
    fn of(value: &LslValue) -> Self {
        match value {
            LslValue::Int(value) => Self::Int(*value),
            LslValue::Float(value) => Self::Float(hash_key(*value)),
            LslValue::Str(text) => Self::Str(text.clone()),
            LslValue::Vector(components) => Self::Vector(hash_components(components)),
            LslValue::Rotation(components) => Self::Rotation(hash_components(components)),
        }
    }
}

/// One float's hash key: the bits, with `-0.0` as `0.0` and every NaN as one
/// NaN.
fn hash_key(value: f32) -> u32 {
    if value.is_nan() {
        return f32::from_bits(0x7FC0_0000).to_bits();
    }
    if value == 0.0 {
        return 0.0f32.to_bits();
    }
    value.to_bits()
}

/// The components' hash keys, in order.
fn hash_components<const N: usize>(components: &[f32]) -> [u32; N] {
    let mut key = [0u32; N];
    for (slot, value) in key.iter_mut().zip(components) {
        *slot = hash_key(*value);
    }
    key
}

/// `iwMatchList` (`LSLSystemAPI.cs` 16635-16665).
///
/// An empty list on either side answers before the switch: `match_type` at most
/// 1 gives 1 only when both are empty and 0 otherwise, and every other
/// `match_type` gives 0. `-1` (`IW_MATCH_EQUAL`) compares the whole lists and
/// needs equal lengths, `0` (`IW_MATCH_HEAD`) compares the head of `list1` the
/// length of `list2` and `1` (`IW_MATCH_TAIL`) its tail. Types 2, 3 and 4 shout
/// their "not implemented" text and answer 0, and the script keeps running.
/// Any other type falls out of the switch and answers 0 with no shout.
pub fn iw_match_list(
    list1: &[LslValue],
    list2: &[LslValue],
    match_type: i32,
) -> Result<IwInt, IwListError> {
    let len1 = list1.len() as i32;
    let len2 = list2.len() as i32;
    if len1 == 0 || len2 == 0 {
        if match_type <= 1 {
            return Ok(IwInt {
                value: if len1 == 0 && len2 == 0 { 1 } else { 0 },
                shout: None,
            });
        }
        return Ok(IwInt {
            value: 0,
            shout: None,
        });
    }
    let answer = match match_type {
        -1 => {
            if len1 != len2 {
                0
            } else {
                list_compare(list1, list2)
            }
        }
        0 => {
            if len1 < len2 {
                0
            } else {
                list_compare(&get_sublist(list1, 0, len2 - 1)?, list2)
            }
        }
        1 => {
            if len1 < len2 {
                0
            } else {
                list_compare(&get_sublist(list1, len1 - len2, len1 - 1)?, list2)
            }
        }
        2 => {
            return Ok(IwInt {
                value: 0,
                shout: Some("IW_MATCH_REGEX not implemented for iwMatchList.".to_string()),
            });
        }
        3 => {
            return Ok(IwInt {
                value: 0,
                shout: Some("IW_MATCH_COUNT not implemented for iwMatchList.".to_string()),
            });
        }
        4 => {
            return Ok(IwInt {
                value: 0,
                shout: Some("IW_MATCH_COUNT_REGEX not implemented for iwMatchList.".to_string()),
            });
        }
        _ => 0,
    };
    Ok(IwInt {
        value: answer,
        shout: None,
    })
}

/// `iwListIncludesElements` (`LSLSystemAPI.cs` 16667-16690).
///
/// An empty list on either side is 0. With `any` 1 the call answers 1 at the
/// first element of `elements` that `src` holds and 0 when none is; with any
/// other `any` it answers 0 at the first element `src` does not hold and 1 when
/// every element is there. The comparison is the boxed one ([`boxed_equals`]),
/// so an integer 1 does not match a float 1.0. Nothing here shouts.
pub fn iw_list_includes_elements(src: &[LslValue], elements: &[LslValue], any: i32) -> i32 {
    if elements.is_empty() || src.is_empty() {
        return 0;
    }
    for wanted in elements {
        let found = src.iter().any(|held| boxed_equals(held, wanted));
        if any == 1 {
            if found {
                return 1;
            }
        } else if !found {
            return 0;
        }
    }
    if any == 1 { 0 } else { 1 }
}

/// `iwReverseList` (`LSLSystemAPI.cs` 16692-16706).
///
/// A list of no more than one element comes back as it is. A stride under 1
/// reverses the whole list. A stride that does not divide the length shouts
/// `Error: stride argument is {n}, but source list length is not divisible by
/// {n}` and answers the empty list. Otherwise the blocks keep their own order
/// and run last to first, so `[1, 2, 3, 4]` with stride 2 is `[3, 4, 1, 2]`.
pub fn iw_reverse_list(src: &[LslValue], stride: i32) -> Result<IwList, IwListError> {
    if src.len() as i32 <= 1 {
        return Ok(IwList {
            value: src.to_vec(),
            shout: None,
        });
    }
    if stride < 1 {
        let mut value = src.to_vec();
        value.reverse();
        check_heap(&value)?;
        return Ok(IwList { value, shout: None });
    }
    let len = src.len() as i32;
    if len % stride != 0 {
        // string.Format writes the stride twice, once for each {0}, under the
        // current culture; a stride here is at least 1, so the text is the
        // plain digits.
        return Ok(IwList {
            value: Vec::new(),
            shout: Some(format!(
                "Error: stride argument is {stride}, but source list length is not divisible by {stride}"
            )),
        });
    }
    let stride = stride as usize;
    let mut value: Vec<LslValue> = Vec::new();
    let mut a = len - 1;
    while a >= 0 {
        let block = get_sublist(src, a - (stride as i32 - 1), a)?;
        value.extend_from_slice(&block);
        a -= stride as i32;
    }
    check_heap(&value)?;
    Ok(IwList { value, shout: None })
}

/// `iwListRemoveElements` (`LSLSystemAPI.cs` 16708-16753).
///
/// An empty list on either side comes back as it is, and a count of 0 becomes
/// -1, which means all. Mode 0 looks for a contiguous run equal to `elements`
/// with the boxed comparison and drops up to `count` of them; its scan stops at
/// `src.len() - elements.len()`, so a non-matching tail shorter than the
/// pattern is left out of the result, and once `count` runs have gone a later
/// match is kept like any other element. Any other mode keeps an element that
/// is not in `elements`, and only while the kept count is under `count`, so the
/// rest of the list is dropped once that count is reached.
pub fn iw_list_remove_elements(
    src: &[LslValue],
    elements: &[LslValue],
    count: i32,
    mode: i32,
) -> Result<IwList, IwListError> {
    if src.is_empty() || elements.is_empty() {
        return Ok(IwList {
            value: src.to_vec(),
            shout: None,
        });
    }
    let mut count = count;
    if count == 0 {
        count = -1;
    }
    let mut counted: i32 = 0;
    let mut value: Vec<LslValue> = Vec::new();
    if mode == 0 {
        let len = src.len() as i32 - elements.len() as i32 + 1;
        let mut i: i32 = 0;
        while i < len {
            let index = i as usize;
            // The C# nests the two tests (16719 and 16721); one condition here
            // is the same test, and the run check reads src[index + x] for
            // x < elements.len(), which i < len keeps under src.len().
            if boxed_equals(&src[index], &elements[0]) && (count == -1 || counted < count) {
                let mut x = 1usize;
                let mut matched = true;
                while x < elements.len() {
                    if !boxed_equals(&src[index + x], &elements[x]) {
                        matched = false;
                        break;
                    }
                    x += 1;
                }
                if matched {
                    counted += 1;
                    // 16730 adds elements.Length - 1 and the loop's own step
                    // adds the last, so a removed run moves the scan past it.
                    i += elements.len() as i32;
                    continue;
                }
            }
            value.push(src[index].clone());
            i += 1;
        }
    } else {
        for item in src {
            // The same two nested tests (16743 and 16745). Once the kept count
            // reaches `count`, the rest of the list is dropped too, matches and
            // non-matches alike.
            if !elements.iter().any(|held| boxed_equals(held, item))
                && (count == -1 || counted < count)
            {
                value.push(item.clone());
                counted += 1;
            }
        }
    }
    check_heap(&value)?;
    Ok(IwList { value, shout: None })
}

/// `iwListRemoveDuplicates` (`LSLSystemAPI.cs` 16755-16758).
///
/// A list of no more than one element comes back as it is. Otherwise
/// `Distinct()` runs, which keeps an element only when no element kept before
/// it shares its hash bucket and is `Equals` to it, and drops the rest.
/// [`DistinctKey`] is the bucket and [`boxed_equals`] the test inside it, which
/// is why two NaN vectors both survive and two NaN floats do not.
pub fn iw_list_remove_duplicates(src: &[LslValue]) -> Result<IwList, IwListError> {
    if src.len() <= 1 {
        return Ok(IwList {
            value: src.to_vec(),
            shout: None,
        });
    }
    let mut buckets: HashMap<DistinctKey, Vec<LslValue>> = HashMap::with_capacity(src.len());
    let mut value: Vec<LslValue> = Vec::new();
    for item in src {
        let bucket = buckets.entry(DistinctKey::of(item)).or_default();
        if !bucket.iter().any(|kept| boxed_equals(kept, item)) {
            bucket.push(item.clone());
            value.push(item.clone());
        }
    }
    check_heap(&value)?;
    Ok(IwList { value, shout: None })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::functions::render;

    /// One case of the recording: the call the tool passed the engine, the
    /// shout the engine made, and the answer it gave.
    struct Case {
        n: i32,
        name: String,
        kind: String,
        a: Vec<LslValue>,
        b: Vec<LslValue>,
        p: i32,
        q: i32,
        shout: Option<String>,
        out: i32,
        elems: Vec<(i32, i32, String)>,
        list: bool,
    }

    fn bytes_of(hex: &str) -> Vec<u8> {
        if hex == "-" {
            return Vec::new();
        }
        assert!(
            hex.len().is_multiple_of(2),
            "the recorded text is not hex: {hex}"
        );
        (0..hex.len() / 2)
            .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex digits"))
            .collect()
    }

    fn text_of(hex: &str) -> String {
        String::from_utf8(bytes_of(hex)).expect("the recorded text is UTF-8")
    }

    fn f32_bits(hex: &str) -> f32 {
        assert_eq!(
            hex.len(),
            8,
            "the recorded float is not eight digits: {hex}"
        );
        let bits = u32::from_str_radix(hex, 16).expect("hex digits");
        f32::from_bits(bits)
    }

    /// One item token: `i<decimal>`, `s<hex UTF-8>`, `f<eight digits of the
    /// f32 bits>`, `v<three groups>`, `q<four groups>`.
    fn decode_item(token: &str) -> LslValue {
        let (kind, rest) = token.split_at(1);
        match kind {
            "i" => LslValue::Int(rest.parse().expect("the recorded integer")),
            "f" => LslValue::Float(f32_bits(rest)),
            "v" => LslValue::Vector(groups(rest, 3).try_into().expect("three components")),
            "q" => LslValue::Rotation(groups(rest, 4).try_into().expect("four components")),
            "s" => LslValue::Str(text_of(rest)),
            other => panic!("the recording has an unknown item token '{other}'"),
        }
    }

    fn groups(rest: &str, count: usize) -> Vec<f32> {
        assert!(
            rest.len() == 8 * count,
            "the recorded components are not {count} groups"
        );
        (0..count)
            .map(|slot| f32_bits(&rest[8 * slot..8 * slot + 8]))
            .collect()
    }

    fn decode_items(text: &str) -> Vec<LslValue> {
        if text == "-" {
            return Vec::new();
        }
        text.split(',').map(decode_item).collect()
    }

    fn field(line: &str, at: usize) -> &str {
        line.split(' ')
            .nth(at)
            .unwrap_or_else(|| panic!("the line '{line}' has no field {at}"))
    }

    /// The recording `fixtures/script-oracle/listmatch.txt`, written by
    /// `tools/script-oracle` on the real Phlox engine at the pin and checked
    /// against the digest the tool writes beside it (`listmatch.sha256`,
    /// Q432), as every recording set's replay test checks its own.
    fn recording() -> &'static str {
        let text = include_str!("../../../../fixtures/script-oracle/listmatch.txt");
        let digest = include_str!("../../../../fixtures/script-oracle/listmatch.sha256");
        assert_eq!(
            sha256_hex(text.as_bytes()),
            digest.trim(),
            "listmatch.txt does not match listmatch.sha256"
        );
        text
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        Sha256::digest(bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The value cases, in the order the tool ran them.
    fn value_cases() -> Vec<Case> {
        let mut cases: Vec<Case> = Vec::new();
        let mut in_section = false;
        for line in recording().lines() {
            match line.strip_prefix("section ") {
                Some("values") => {
                    in_section = true;
                    continue;
                }
                Some(_) => {
                    in_section = false;
                    continue;
                }
                None => {}
            }
            if !in_section {
                continue;
            }
            let Some(rest) = line.strip_prefix("case ") else {
                continue;
            };
            let Some((head, tail)) = rest.split_once(' ') else {
                continue;
            };
            let n: i32 = head.parse().expect("the case number");
            // `case <n> <name>` opens a case; `case <n> in `, `shout `, `out `
            // and `elem ` fill one in.
            if !["in ", "shout ", "out ", "elem "]
                .iter()
                .any(|word| tail.starts_with(*word))
            {
                cases.push(Case {
                    n,
                    name: tail.to_string(),
                    kind: String::new(),
                    a: Vec::new(),
                    b: Vec::new(),
                    p: 0,
                    q: 0,
                    shout: None,
                    out: 0,
                    elems: Vec::new(),
                    list: false,
                });
            }
            let at = cases
                .iter()
                .rposition(|case| case.n == n)
                .expect("every case detail line follows its name line");
            let case = &mut cases[at];
            if let Some(rest) = line.strip_prefix(&format!("case {n} in ")) {
                case.kind = field(rest, 0).to_string();
                match case.kind.as_str() {
                    "match" | "includes" => {
                        case.a = decode_items(field(rest, 1));
                        case.b = decode_items(field(rest, 2));
                        case.p = field(rest, 3)[1..]
                            .parse()
                            .expect("the recorded match type");
                    }
                    "reverse" => {
                        case.a = decode_items(field(rest, 1));
                        case.p = field(rest, 2)[1..].parse().expect("the recorded stride");
                    }
                    "remove" => {
                        case.a = decode_items(field(rest, 1));
                        case.b = decode_items(field(rest, 2));
                        case.p = field(rest, 3)[1..].parse().expect("the recorded count");
                        case.q = field(rest, 4)[1..].parse().expect("the recorded mode");
                    }
                    "dupes" => {
                        case.a = decode_items(field(rest, 1));
                    }
                    other => panic!("the recording has an unknown case kind '{other}'"),
                }
                case.list = matches!(case.kind.as_str(), "reverse" | "remove" | "dupes");
            } else if let Some(rest) = line.strip_prefix(&format!("case {n} shout ")) {
                case.shout = if rest == "-" {
                    None
                } else {
                    Some(text_of(rest))
                };
            } else if let Some(rest) = line.strip_prefix(&format!("case {n} out ")) {
                case.out = rest.parse().expect("the recorded answer");
            } else if let Some(rest) = line.strip_prefix(&format!("case {n} elem ")) {
                // `elem <i> <type> <text>`: the index, the code
                // llGetListEntryType answered, and the llList2String text.
                case.elems.push((
                    field(rest, 0).parse().expect("the element index"),
                    field(rest, 1).parse().expect("the element type"),
                    text_of(field(rest, 2)),
                ));
            }
        }
        cases
    }

    /// The name line of every case, in order, so a case the recording names
    /// twice or drops is caught.
    fn case_names() -> Vec<String> {
        recording()
            .lines()
            .filter_map(|line| line.strip_prefix("case "))
            .filter(|line| {
                !matches!(
                    line.split(' ').nth(1),
                    Some("in" | "shout" | "out" | "elem")
                )
            })
            .map(|line| line.to_string())
            .collect()
    }

    /// The P4.F2.9 recording against the Phlox engine (Q363). Every `in` line
    /// is what the tool passed the engine; every `out`, `elem` and `shout` line
    /// is what the engine said. The five ports must reproduce all of it, the
    /// shout text included, since the engine speaks `Script error: ` plus the
    /// text the call hands `ScriptShoutError`.
    #[test]
    fn the_list_cases_match_the_phlox_recording() {
        let names = case_names();
        assert_eq!(names.len(), 76, "the recording names 76 cases");
        let cases = value_cases();
        assert_eq!(cases.len(), 76, "the recording carries 76 cases");
        for case in &cases {
            // The answer the port gives: the integer the call returns, the text
            // it hands ScriptShoutError, and, for the three list calls, the
            // elements the way the two list functions read them.
            let (value, shout, rendered) = match case.kind.as_str() {
                "match" => {
                    let answer = iw_match_list(&case.a, &case.b, case.p).expect("no refusal");
                    (answer.value, answer.shout, Vec::new())
                }
                "includes" => (
                    iw_list_includes_elements(&case.a, &case.b, case.p),
                    None,
                    Vec::new(),
                ),
                "reverse" => {
                    let answer = iw_reverse_list(&case.a, case.p).expect("no refusal");
                    let rendered = answer.value.iter().map(render).collect();
                    (answer.value.len() as i32, answer.shout, rendered)
                }
                "remove" => {
                    let answer = iw_list_remove_elements(&case.a, &case.b, case.p, case.q)
                        .expect("no refusal");
                    let rendered = answer.value.iter().map(render).collect();
                    (answer.value.len() as i32, answer.shout, rendered)
                }
                "dupes" => {
                    let answer = iw_list_remove_duplicates(&case.a).expect("no refusal");
                    let rendered = answer.value.iter().map(render).collect();
                    (answer.value.len() as i32, answer.shout, rendered)
                }
                other => panic!("unknown case kind '{other}'"),
            };
            assert_eq!(value, case.out, "case {} answer", case.n);
            let spoken = shout.map(|text| format!("Script error: {text}"));
            assert_eq!(
                spoken.as_ref(),
                case.shout.as_ref(),
                "case {} ({}) shout",
                case.n,
                case.name
            );
            if !case.list {
                assert!(
                    rendered.is_empty(),
                    "case {} ({}) is not a list but recorded elements",
                    case.n,
                    case.name
                );
                assert!(
                    case.elems.is_empty(),
                    "case {} ({}) recorded elements it is not",
                    case.n,
                    case.name
                );
                continue;
            }
            assert_eq!(
                rendered.len(),
                case.elems.len(),
                "case {} ({}) element count",
                case.n,
                case.name
            );
            for (index, (recorded_index, expected_type, expected_text)) in
                case.elems.iter().enumerate()
            {
                assert_eq!(
                    *recorded_index, index as i32,
                    "case {} ({}) elem {} is out of order",
                    case.n, case.name, index
                );
                let (got_type, got_text) = &rendered[index];
                assert_eq!(
                    (*got_type, got_text.as_str()),
                    (*expected_type, expected_text.as_str()),
                    "case {} ({}) elem {}",
                    case.n,
                    case.name,
                    index
                );
            }
        }
    }

    /// One named shout of the shout section, as the tool recorded it.
    struct ShoutRecord {
        name: String,
        text: String,
        wake: u64,
        runstate: String,
    }

    fn shout_records() -> (Vec<ShoutRecord>, bool) {
        let mut records: Vec<ShoutRecord> = Vec::new();
        let mut kept = false;
        let mut in_section = false;
        for line in recording().lines() {
            match line.strip_prefix("section ") {
                Some("shouts") => {
                    in_section = true;
                    continue;
                }
                Some(_) => {
                    in_section = false;
                    continue;
                }
                None => {}
            }
            if !in_section {
                continue;
            }
            if line == "shout script kept running yes" {
                kept = true;
                continue;
            }
            let Some(rest) = line.strip_prefix("shout ") else {
                continue;
            };
            let name = field(rest, 0).to_string();
            if rest.split(' ').count() < 2 {
                // The bare `shout <name>` line opens the record.
                continue;
            }
            let mut at = records.iter().position(|record| record.name == name);
            if at.is_none() {
                records.push(ShoutRecord {
                    name: name.clone(),
                    text: String::new(),
                    wake: 0,
                    runstate: String::new(),
                });
                at = Some(records.len() - 1);
            }
            let record = &mut records[at.expect("the position was just set")];
            match field(rest, 1) {
                "text" => record.text = text_of(field(rest, 2)),
                "wake" => record.wake = field(rest, 2).parse().expect("the recorded wake"),
                "runstate" => record.runstate = field(rest, 2).to_string(),
                other => panic!("the recording has an unknown shout field '{other}'"),
            }
        }
        (records, kept)
    }

    /// The four calls the shout run drives, in the tool's order. Each one says
    /// nothing in its handler, so the wake the tool recorded is the shout's own
    /// 15 ms and no say blots it (`ScriptShoutError`, `LSLSystemAPI.cs`
    /// 269-272, with `ChatThrottle` on). The port answers the same text, and
    /// the answer is a value rather than a stop, which is what "the script kept
    /// running" records.
    #[test]
    fn the_shouting_calls_match_the_phlox_recording() {
        let calls: &[(&str, &str, i32)] = &[
            ("match-regex", "match", 2),
            ("match-count", "match", 3),
            ("match-count-regex", "match", 4),
            ("reverse-stride", "reverse", 3),
        ];
        let (records, kept) = shout_records();
        assert!(kept, "the recording does not say the script kept running");
        assert_eq!(records.len(), calls.len(), "the recording has four shouts");
        for (index, (name, kind, first)) in calls.iter().enumerate() {
            let record = &records[index];
            assert_eq!(&record.name, name, "the recording's shout order");
            // The match calls answer the integer 0; the reverse call answers
            // the empty list. Either way the call returns and the script goes
            // on, which is what the recorded run state and the last line show.
            let (nothing, shout) = match *kind {
                "match" => {
                    let answer = iw_match_list(
                        &[LslValue::Int(1), LslValue::Int(2)],
                        &[LslValue::Int(1), LslValue::Int(2)],
                        *first,
                    )
                    .expect("no refusal");
                    (answer.value == 0, answer.shout)
                }
                _ => {
                    let answer = iw_reverse_list(&[1, 2, 3, 4].map(LslValue::Int), *first)
                        .expect("no refusal");
                    (answer.value.is_empty(), answer.shout)
                }
            };
            assert!(
                nothing,
                "{name} answers nothing and the script keeps running"
            );
            assert_eq!(
                shout.map(|text| format!("Script error: {text}")),
                Some(record.text.clone()),
                "{name} shouts the text the engine made"
            );
            assert_eq!(record.wake, 15, "{name} slept 15 ms at the pin");
            assert_eq!(record.runstate, "Sleeping", "{name} left the script asleep");
        }
    }

    /// The three equalities are three rules, and the recording holds all three.
    /// A NaN float does not match itself under `listCompare`'s primitive `!=`
    /// (16627), the same NaN matches itself under `object.Equals` (16675), and
    /// `Distinct` (16758) collapses two NaN floats while keeping two NaN
    /// vectors, because a `Vector3` compares its components as primitives.
    #[test]
    fn the_three_equalities_are_three_rules() {
        let nan = LslValue::Float(f32::NAN);
        assert_eq!(
            iw_match_list(std::slice::from_ref(&nan), std::slice::from_ref(&nan), -1)
                .expect("no refusal")
                .value,
            0,
            "listCompare's != leaves a NaN apart from itself"
        );
        assert_eq!(
            iw_list_includes_elements(
                &[nan.clone(), LslValue::Int(1)],
                std::slice::from_ref(&nan),
                1
            ),
            1,
            "object.Equals calls two boxed NaNs equal"
        );
        assert_eq!(
            iw_list_remove_elements(
                &[nan.clone(), LslValue::Int(1)],
                std::slice::from_ref(&nan),
                -1,
                1
            )
            .expect("no refusal")
            .value,
            vec![LslValue::Int(1)],
            "List.Contains drops the NaN element"
        );
        let floats = iw_list_remove_duplicates(&[nan.clone(), nan.clone(), LslValue::Int(1)])
            .expect("no refusal")
            .value;
        assert_eq!(floats.len(), 2, "Distinct collapses two NaN floats");
        let vectors = [
            LslValue::Vector([f32::NAN, 0.0, 0.0]),
            LslValue::Vector([f32::NAN, 0.0, 0.0]),
            LslValue::Int(1),
        ];
        let kept = iw_list_remove_duplicates(&vectors)
            .expect("no refusal")
            .value;
        assert_eq!(
            kept.len(),
            3,
            "Distinct keeps two NaN vectors apart, whose Equals is false"
        );
    }

    /// An integer 1 does not match a float 1.0 under `object.Equals` (16675),
    /// and `any` other than 1 takes the "every element" arm (16685-16690).
    #[test]
    fn an_integer_does_not_match_a_float_and_any_two_is_all() {
        let one = LslValue::Int(1);
        let whole = LslValue::Float(1.0);
        assert_eq!(
            iw_list_includes_elements(
                &[one.clone(), LslValue::Int(2)],
                std::slice::from_ref(&whole),
                1
            ),
            0
        );
        assert_eq!(
            iw_list_includes_elements(
                &[one.clone(), LslValue::Int(2)],
                &[one.clone(), LslValue::Int(2)],
                2
            ),
            1,
            "any 2 is not 1, so the call answers for every element"
        );
        assert_eq!(
            iw_list_includes_elements(std::slice::from_ref(&one), &[], 1),
            0,
            "an empty element list is 0 on both arms"
        );
    }

    /// `iwReverseList` (16692-16706): a stride under 1 reverses the whole list
    /// and never reaches the divisibility shout, and a stride that does not
    /// divide shouts and answers the empty list.
    #[test]
    fn the_stride_rules_of_iw_reverse_list() {
        let four = [1, 2, 3, 4].map(LslValue::Int);
        for stride in [0, -1, -7] {
            let answer = iw_reverse_list(&four, stride).expect("no refusal");
            assert_eq!(
                answer.value,
                vec![
                    LslValue::Int(4),
                    LslValue::Int(3),
                    LslValue::Int(2),
                    LslValue::Int(1)
                ],
                "stride {stride} reverses the whole list"
            );
            assert_eq!(answer.shout, None, "stride {stride} does not shout");
        }
        assert_eq!(
            iw_reverse_list(&four, 2).expect("no refusal").value,
            vec![
                LslValue::Int(3),
                LslValue::Int(4),
                LslValue::Int(1),
                LslValue::Int(2)
            ],
            "the blocks keep their order and run last to first"
        );
        let bad = iw_reverse_list(&four, 3).expect("no refusal");
        assert!(
            bad.value.is_empty(),
            "a stride that does not divide empties"
        );
        assert_eq!(
            bad.shout.as_deref(),
            Some("Error: stride argument is 3, but source list length is not divisible by 3"),
            "the shout names the stride twice, as string.Format does"
        );
        // A list of one element comes back before the stride is read, so a
        // stride that would not divide it does not shout.
        let one = iw_reverse_list(&[LslValue::Int(7)], 2).expect("no refusal");
        assert_eq!(one.value, vec![LslValue::Int(7)]);
        assert_eq!(one.shout, None);
    }

    /// `iwListRemoveElements` (16708-16753): the mode 0 scan stops at
    /// `src.len() - elements.len()`, so a tail shorter than the pattern is left
    /// out; once `count` runs or kept elements are gone the rest of the list is
    /// dropped too; and a count of 0 becomes -1, which means all.
    #[test]
    fn the_control_flow_of_iw_list_remove_elements() {
        let int = |values: &[i32]| -> Vec<LslValue> {
            values.iter().map(|v| LslValue::Int(*v)).collect()
        };
        // The scan stops at 4 - 3 + 1 = 2, so the [3, 4] tail is never looked at.
        assert_eq!(
            iw_list_remove_elements(&int(&[1, 2, 3, 4]), &int(&[3, 4, 5]), -1, 0)
                .expect("no refusal")
                .value,
            int(&[1, 2]),
            "the tail shorter than the pattern is left out"
        );
        // A pattern longer than the source leaves the scan bound at 0.
        assert!(
            iw_list_remove_elements(&int(&[1, 2, 3]), &int(&[1, 2, 3, 4]), -1, 0)
                .expect("no refusal")
                .value
                .is_empty()
        );
        // Mode 1 with count 1 keeps the first non-match and drops the rest.
        assert_eq!(
            iw_list_remove_elements(&int(&[1, 2, 3]), &int(&[2]), 1, 1)
                .expect("no refusal")
                .value,
            int(&[1]),
            "the kept count stops the scan"
        );
        // A count of 0 becomes -1, which means all, on both modes.
        assert_eq!(
            iw_list_remove_elements(&int(&[2, 3, 2, 3]), &int(&[2, 3]), 0, 0)
                .expect("no refusal")
                .value,
            Vec::<LslValue>::new()
        );
        assert_eq!(
            iw_list_remove_elements(&int(&[1, 2, 3]), &int(&[2]), 0, 1)
                .expect("no refusal")
                .value,
            int(&[1, 3])
        );
        // A count that is neither 0 nor -1 is compared as it is, so a negative
        // one other than -1 keeps nothing at all.
        assert!(
            iw_list_remove_elements(&int(&[1, 2, 3]), &int(&[9]), -2, 1)
                .expect("no refusal")
                .value
                .is_empty()
        );
        // An empty list on either side comes back as it is.
        assert_eq!(
            iw_list_remove_elements(&[], &int(&[1]), -1, 0)
                .expect("no refusal")
                .value,
            Vec::<LslValue>::new()
        );
        assert_eq!(
            iw_list_remove_elements(&int(&[1, 2]), &[], -1, 1)
                .expect("no refusal")
                .value,
            int(&[1, 2])
        );
    }

    /// The pin's own cap: every construction of a new list runs
    /// `CheckMemorySize`, which throws once `MemoryCalc.CalcSizeOf` reads more
    /// than `MAX_MEMORY` (0x20000). Ferroan refuses at the same size and
    /// reports it at `script.listedit-heap-bytes`. The paths that hand back the
    /// list they were given construct nothing, so they are not checked.
    #[test]
    fn the_heap_cap_is_the_pins_own() {
        // 32,768 integers are exactly MAX_MEMORY at 4 bytes each.
        let exact = vec![LslValue::Int(0); 32_768];
        assert_eq!(
            iw_reverse_list(&exact, 1)
                .expect("exactly the cap is allowed")
                .value
                .len(),
            32_768
        );
        let over = vec![LslValue::Int(0); 32_769];
        assert_eq!(
            iw_reverse_list(&over, 1),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "one entry past the cap is refused"
        );
        // The same cap reads a string at 4 plus two per UTF-16 unit, so a
        // shorter list of long strings crosses it sooner.
        let long = vec![
            LslValue::Str("x".repeat(65_532)),
            LslValue::Str("y".repeat(65_532)),
            LslValue::Str("z".repeat(65_532)),
        ];
        assert_eq!(
            iw_list_remove_duplicates(&long),
            Err(IwListError::OverHeap {
                size: 3 * (4 + 2 * 65_532)
            })
        );
        // The same site accepts exactly the cap and refuses one past it on
        // plain integers: 32,768 distinct integers build a result of the cap
        // itself, and one more is refused at its own size.
        let distinct = (0..32_768).map(LslValue::Int).collect::<Vec<_>>();
        assert_eq!(
            iw_list_remove_duplicates(&distinct)
                .expect("exactly the cap is allowed")
                .value,
            distinct
        );
        let one_past = (0..32_769).map(LslValue::Int).collect::<Vec<_>>();
        assert_eq!(
            iw_list_remove_duplicates(&one_past),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "one integer past the cap is refused here too"
        );
        // A list of one element comes back as it is and is not checked, even
        // when one element alone is over the cap.
        let one = vec![LslValue::Str("x".repeat(70_000))];
        assert_eq!(
            iw_list_remove_duplicates(&one)
                .expect("the input path is not checked")
                .value
                .len(),
            1
        );
        // Every construction of a new list runs the same check, so the other
        // three ports refuse at their own site too, and each of the seven
        // checked places is exercised at the cap and one past it.
        //
        // `iwReverseList` with a stride under 1 builds the reversed copy
        // (16695) and checks it, apart from the block walk below.
        assert_eq!(
            iw_reverse_list(&over, 0),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "the reversed copy is checked too"
        );
        assert_eq!(
            iw_reverse_list(&exact, -1)
                .expect("the copy is exactly the cap")
                .value
                .len(),
            32_768
        );
        // `iwListRemoveElements` checks the list it builds in both modes — the
        // one `return new LSLList(ret)` at 16753 serves both. Mode 0 keeps all
        // 32,769 entries when nothing matches; mode 1 drops the one match and
        // is refused on the 32,769 it keeps.
        let wide = vec![LslValue::Int(0); 32_769];
        assert_eq!(
            iw_list_remove_elements(&wide, &[LslValue::Int(1)], -1, 0),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "mode 0 keeps all 32,769 entries"
        );
        let with_match = std::iter::once(LslValue::Str("a".to_string()))
            .chain(std::iter::repeat_n(LslValue::Int(0), 32_769))
            .collect::<Vec<_>>();
        assert_eq!(
            iw_list_remove_elements(&with_match, &[LslValue::Str("a".to_string())], -1, 1),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "mode 1 drops the match and keeps 32,769 integers"
        );
        // Both modes accept exactly the cap: mode 0 keeps all 32,768 integers
        // when nothing matches, and mode 1 drops the one match and keeps the
        // 32,768 it has left.
        assert_eq!(
            iw_list_remove_elements(&exact, &[LslValue::Int(1)], -1, 0)
                .expect("mode 0 keeps exactly the cap")
                .value,
            exact
        );
        let kept = std::iter::once(LslValue::Str("a".to_string()))
            .chain(std::iter::repeat_n(LslValue::Int(0), 32_768))
            .collect::<Vec<_>>();
        assert_eq!(
            iw_list_remove_elements(&kept, &[LslValue::Str("a".to_string())], -1, 1)
                .expect("mode 1 keeps exactly the cap")
                .value,
            exact
        );
        // `iwMatchList` reaches the cap through `GetSublist` (16651, 16654): a
        // head or tail match builds the sublist the comparison reads, and the
        // helper checks it before the comparison runs.
        assert_eq!(
            iw_match_list(&wide, &wide, 0),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "a head match builds a 32,769 entry sublist"
        );
        assert_eq!(
            iw_match_list(&wide, &wide, 1),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "a tail match builds the same sublist"
        );
        assert_eq!(
            iw_match_list(&exact, &exact, 0)
                .expect("the sublist is exactly the cap")
                .value,
            1,
            "the cap itself is allowed"
        );
        // `GetSublist` checks the piece it returns, and in the segmented case
        // the list the `+` joins. None of the five call shapes above reaches
        // that case, because each asks for a contiguous range, so the helper is
        // checked here on its own terms (`LSLList.cs` 252-343).
        let small = vec![LslValue::Int(1), LslValue::Int(2), LslValue::Int(3)];
        assert_eq!(
            get_sublist(&small, 2, 0).expect("inside the cap"),
            vec![LslValue::Int(1), LslValue::Int(3)],
            "a segmented ask joins [0, end] to [start, end of list]"
        );
        assert_eq!(
            get_sublist(&vec![LslValue::Int(0); 40_000], 1, 0),
            Err(IwListError::OverHeap { size: 39_999 * 4 }),
            "the tail of a segmented ask crosses the cap on its own"
        );
        assert_eq!(
            get_sublist(&vec![LslValue::Int(0); 32_769], 1, 0),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "the tail is within the cap but the joined list is not"
        );
        // Each of the two segmented checks accepts exactly the cap as well.
        // The joined case: a 32,768-integer list asked from 1 joins a
        // one-entry prefix to a 32,767-entry tail, and the join lands on
        // 131,072 bytes and is the list it was given.
        assert_eq!(
            get_sublist(&exact, 1, 0).expect("the joined list is exactly the cap"),
            exact,
            "the segmented join at the cap is allowed"
        );
        // The tail at exactly the cap, with the empty prefix: an end still
        // negative after normalising makes the prefix empty (`LSLList.cs`
        // 315-327), so the tail is the whole list at the cap and the join is
        // the same cap again.
        assert_eq!(
            get_sublist(&exact, 0, -40_000).expect("the tail is exactly the cap"),
            exact
        );
        // One past at the tail's own site: a 32,770-integer list asked from 1
        // has a 32,769-entry tail, refused before the join is built.
        assert_eq!(
            get_sublist(&vec![LslValue::Int(0); 32_770], 1, 0),
            Err(IwListError::OverHeap { size: 32_769 * 4 }),
            "the tail one past the cap is refused"
        );
    }

    /// An empty list has no sublist for any pair of indices, which is what the
    /// pin does (`LSLList.cs` 252-343) and what the helper's doc claims. The
    /// clamps alone cannot say it: at `len` 0 a negative `start` with a
    /// non-negative `end` passes the `start >= len || end < 0` test at 284,
    /// then 290-292 drives `end` down to -1 and 296-298 raises `start` to 0,
    /// so the inclusive slice at the foot of the branch runs past the end. The
    /// helper answers before the clamps, and this pins it over the shape of
    /// every path the pin takes on an empty list. Of the five calls of this
    /// row only `iwMatchList` and `iwReverseList` reach the helper, and
    /// neither reaches it with an empty list: `iwMatchList` answers an empty
    /// side before its switch, and `iwReverseList` returns at a length of one
    /// or less before it asks for a block. `GetSublist` is the shared helper
    /// `llGetSubList` and `llDeleteSubList` call, so its totality is pinned
    /// here rather than left to those rows.
    #[test]
    fn get_sublist_answers_an_empty_list_for_any_indices() {
        let empty: [LslValue; 0] = [];
        // Each ask beside the C# path that answers it on an empty list.
        let asks = [
            (0, 5),               // beyond the length: 284-286
            (-5, -3),             // both still negative: 284-286
            (-1, 0),              // end clamps to -1, start to 0, copies none: 290-304
            (i32::MIN, i32::MAX), // the same at the extremes of the range
            (-1, -5),             // segmented, both negative: returns `this`, 316-324
            (2, -1),              // segmented, start beyond: the empty prefix, 316-337
            (5, 3),               // segmented, contiguous: the empty prefix, 328-337
        ];
        for (start, end) in asks {
            assert_eq!(
                get_sublist(&empty, start, end),
                Ok(Vec::new()),
                "an empty list has no sublist at ({start}, {end})"
            );
        }
    }

    /// `-0.0` and `0.0` are one element, the row's third equality and a rule
    /// the round probed on .NET 10 against the package the pin binds:
    /// `Single.GetHashCode` gives the pair the same hash code and
    /// `Single.Equals` calls them equal (`docs/found/Q363.md`). `hash_key`
    /// writes `-0.0` as `0.0` so the two land in one bucket, `Distinct` keeps
    /// the first with its own bits, and the two calls that compare boxed
    /// objects treat them as one. No recorded case carries a negative zero —
    /// `80000000` appears nowhere in `listmatch.txt` — so the fold is pinned
    /// here until the oracle grows a case for it.
    #[test]
    fn a_negative_zero_and_zero_are_one_element() {
        let neg = LslValue::Float(f32::from_bits(0x8000_0000));
        let pos = LslValue::Float(0.0);
        // The two hash to one bucket, which is what lets `Distinct` collapse
        // them: without the fold they are two keys and the pair survives.
        assert_eq!(
            hash_key(f32::from_bits(0x8000_0000)),
            hash_key(0.0),
            "`Single.GetHashCode` gives -0.0 and 0.0 the same code"
        );
        assert_eq!(
            iw_list_remove_duplicates(&[neg.clone(), pos.clone()])
                .expect("one element is inside the cap")
                .value,
            vec![neg.clone()],
            "`Distinct` keeps the first of the pair, with its own bits"
        );
        // The same pair is one element to the two calls that compare boxed
        // objects instead of hashing them.
        let just_pos = std::slice::from_ref(&pos);
        let just_neg = std::slice::from_ref(&neg);
        assert_eq!(
            iw_list_includes_elements(just_pos, just_neg, 1),
            1,
            "`object.Equals` calls -0.0 and 0.0 equal"
        );
        assert!(
            iw_list_remove_elements(&[neg.clone(), pos.clone()], just_pos, 0, 1)
                .expect("inside the cap")
                .value
                .is_empty(),
            "mode 1 drops an element equal to the pattern"
        );
    }
}

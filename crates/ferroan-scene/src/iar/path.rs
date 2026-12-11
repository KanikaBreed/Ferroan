// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.CoreModules/Avatar/Inventory/Archiver/InventoryArchiveUtils.cs
//     (FindFoldersByPath 140-218, SplitEscapedPath 363-386, UnescapePath 393-421,
//      UnescapeArchivePath 441-444)
//   Source/OpenSim.Framework.Serialization/ArchiveConstants.cs
//     (ExtractPlainPathFromIarPath 185-203)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The archive path operations of the IAR load: the escaped-path split and
//! unescape, the plain-path extraction merge resolution queries with, and
//! `FindFoldersByPath` over the inventory service.
//!
//! Every index here is a character index. The C# string operations count UTF-16
//! code units, and the two agree because every delimiter the path code searches
//! for (`/`, `\`, `__`) is ASCII, so a surrogate pair is never split and never
//! matched. The recursive `FindFoldersByPath` runs on an explicit stack: the
//! pin's recursion depth follows the path's component count, and the console
//! inventory path arrives unbounded, where the pin would overflow its stack.

use uuid::Uuid;

use super::{IarFolder, IarInventory, LoadError};

/// The character used for escaping the path delimiter (`\/`) and itself (`\\`).
const ESCAPE_CHARACTER: char = '\\';
/// The character used to separate inventory path components.
const PATH_DELIMITER: char = '/';
/// `INVENTORY_NODE_NAME_COMPONENT_SEPARATOR`.
const SEPARATOR: &str = "__";
/// `String.LastIndexOf(char, int)` with a negative start index.
const INDEX_OUT_OF_RANGE: &str = "Index was out of range. Must be non-negative and less than the size of the collection. (Parameter 'startIndex')";
/// `String.Remove(int)` with a negative start index.
const START_INDEX_NEGATIVE: &str = "StartIndex cannot be less than zero. (Parameter 'startIndex')";

/// `SplitEscapedPath`: the path up to the first unescaped `/`, and what follows
/// it. The components stay escaped apart from the removing delimiter.
pub(super) fn split_escaped_path(path: &str) -> (&str, Option<&str>) {
    let mut single_escape = false;
    for (index, ch) in path.char_indices() {
        if ch == ESCAPE_CHARACTER && !single_escape {
            single_escape = true;
        } else if ch == PATH_DELIMITER && !single_escape {
            return (&path[..index], Some(&path[index + ch.len_utf8()..]));
        } else {
            single_escape = false;
        }
    }
    (path, None)
}

/// `UnescapePath`: `\\` becomes `\`, `\/` becomes `/`, and any other escaped
/// character drops its backslash.
pub(super) fn unescape_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut single_escape = false;
    for ch in path.chars() {
        single_escape = ch == ESCAPE_CHARACTER && !single_escape;
        if single_escape {
            if ch == PATH_DELIMITER {
                out.push(PATH_DELIMITER);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// `UnescapeArchivePath`: `&#47;` becomes `/`, then `&amp;` becomes `&`, in
/// that order, exactly as the two `String.Replace` calls run.
pub(super) fn unescape_archive_path(path: &str) -> String {
    path.replace("&#47;", "/").replace("&amp;", "&")
}

/// `ExtractPlainPathFromIarPath`: each `/`-separated component without the
/// `__` suffix and everything after it, joined with `/`. A component the
/// separator does not appear in throws where the pin's `Remove(-1)` throws, so
/// a merge load of an archive with a plain component fails the whole load.
pub(super) fn extract_plain_path_from_iar_path(iar_path: &str) -> Result<String, LoadError> {
    let mut plain = Vec::new();
    for part in iar_path
        .split(PATH_DELIMITER)
        .filter(|part| !part.is_empty())
    {
        if !part.contains(SEPARATOR) {
            // The pin adds the plain component, then throws on `Remove(-1)`
            // before the join ever runs.
            return Err(LoadError::new(START_INDEX_NEGATIVE));
        }
        let index = char_last_index_of(part, SEPARATOR);
        plain.push(truncate_at(part, index));
    }
    Ok(plain.join("/"))
}

/// `FindFoldersByPath` from the folder the path starts at. An empty path, or
/// one that trims to `/`, is the start folder. Otherwise the first component
/// (unescaped) matches folder names in content order and the rest of the path
/// recurses; several matches all come back, in that order.
pub(super) fn find_folders_by_path(
    inventory: &mut impl IarInventory,
    start: IarFolder,
    path: &str,
) -> Vec<IarFolder> {
    let mut out = Vec::new();
    let Some(frame) = frame_for(inventory, &start, path) else {
        // The pin answers a raw-empty path, and one that trims to `/`, with
        // the start folder itself. A whitespace-only path fails the raw
        // length test, trims to empty, is not the delimiter, and falls
        // through to the component match against the empty name, which
        // finds nothing — `inv-path-whitespace` records that answer.
        out.push(start);
        return out;
    };
    let mut stack: Vec<Frame> = Vec::new();
    let mut frame = frame;
    loop {
        if frame.next < frame.candidates.len() {
            let candidate = frame.candidates[frame.next].clone();
            frame.next += 1;
            match frame_for(inventory, &candidate, &frame.rest) {
                // No further components: the candidate itself is the result of
                // this branch.
                None => frame.out.push(candidate),
                Some(child) => {
                    stack.push(frame);
                    frame = child;
                }
            }
            continue;
        }
        match stack.pop() {
            Some(mut parent) => {
                parent.out.extend(frame.out);
                frame = parent;
            }
            None => return frame.out,
        }
    }
}

/// One recursion level of [`find_folders_by_path`]: the folders of one parent
/// whose names match the next component, the path left after it, and the
/// results collected for this level so far. `None` is the pin's "return the
/// folder itself" case.
struct Frame {
    candidates: Vec<IarFolder>,
    rest: String,
    out: Vec<IarFolder>,
    next: usize,
}

fn frame_for(inventory: &mut impl IarInventory, folder: &IarFolder, path: &str) -> Option<Frame> {
    if path.is_empty() {
        return None;
    }
    let trimmed = path.trim();
    if trimmed == PATH_DELIMITER.to_string() {
        return None;
    }
    let trimmed = trimmed.trim_start_matches(PATH_DELIMITER);
    let (head, rest) = split_escaped_path(trimmed);
    let head = unescape_path(head);
    // `GetFolderContent(startFolder.Owner, startFolder.ID)`; the load path
    // reads only the folders of the collection.
    let candidates: Vec<IarFolder> = inventory
        .get_folder_content(folder.owner, folder.id)
        .into_iter()
        .filter(|found| found.name == head)
        .collect();
    Some(Frame {
        candidates,
        rest: rest.unwrap_or("").to_owned(),
        out: Vec::new(),
        next: 0,
    })
}

/// The user's root folder, then [`find_folders_by_path`] from it. No root
/// folder is an empty result.
pub(super) fn find_user_folders_by_path(
    inventory: &mut impl IarInventory,
    user: Uuid,
    path: &str,
) -> Vec<IarFolder> {
    match inventory.get_root_folder(user) {
        None => Vec::new(),
        Some(root) => find_folders_by_path(inventory, root, path),
    }
}

/// `String.LastIndexOf(char, startIndex)` with the pin's startIndex, which is
/// `length - 2` here. A negative start index throws, as the pin's does.
pub(super) fn last_index_of_from(
    s: &str,
    ch: char,
    start: isize,
) -> Result<Option<usize>, LoadError> {
    let chars: Vec<char> = s.chars().collect();
    if start < 0 || start > chars.len() as isize {
        return Err(LoadError::new(INDEX_OUT_OF_RANGE));
    }
    let start = start as usize;
    let mut index: Option<usize> = None;
    for (position, candidate) in chars.iter().enumerate() {
        if position <= start && *candidate == ch {
            index = Some(position);
        }
    }
    Ok(index)
}

/// The last character index of `needle`, as `String.LastIndexOf(string)`.
pub(super) fn char_last_index_of(s: &str, needle: &str) -> usize {
    let chars: Vec<char> = s.chars().collect();
    let needle: Vec<char> = needle.chars().collect();
    if needle.is_empty() || needle.len() > chars.len() {
        return usize::MAX;
    }
    let mut found = usize::MAX;
    for start in 0..=(chars.len() - needle.len()) {
        if chars[start..start + needle.len()] == needle[..] {
            found = start;
        }
    }
    found
}

/// `String.Remove(startIndex)` at a character index.
pub(super) fn truncate_at(s: &str, index: usize) -> String {
    if index == usize::MAX {
        // The pin's `Remove(-1)` throws; callers refuse before they get here.
        return String::new();
    }
    s.chars().take(index).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_escaped_path_splits_on_the_first_unescaped_slash() {
        assert_eq!(split_escaped_path("a/b"), ("a", Some("b")));
        assert_eq!(split_escaped_path("a\\/b"), ("a\\/b", None));
        assert_eq!(split_escaped_path("a\\\\/b"), ("a\\\\", Some("b")));
        assert_eq!(split_escaped_path("plain"), ("plain", None));
        assert_eq!(split_escaped_path("/x"), ("", Some("x")));
    }

    #[test]
    fn unescape_path_drops_the_backslash_and_keeps_the_escaped_delimiter() {
        assert_eq!(unescape_path("a\\/b"), "a/b");
        assert_eq!(unescape_path("a\\\\b"), "a\\b");
        assert_eq!(unescape_path("a\\nb"), "anb");
        assert_eq!(unescape_path("trailing\\"), "trailing");
    }

    #[test]
    fn unescape_archive_path_replaces_in_the_pins_order() {
        // `Replace("&#47;", "/").Replace("&amp;", "&")`: the double escape
        // survives the first pass and comes out as the single escape, not the
        // slash. The writer's own output unescapes cleanly.
        assert_eq!(unescape_archive_path("a&#47;b&amp;c"), "a/b&c");
        assert_eq!(unescape_archive_path("&amp;#47;"), "&#47;");
        assert_eq!(unescape_archive_path("&amp;&#47;"), "&/");
    }

    #[test]
    fn extract_plain_path_strips_the_uuid_suffix() {
        assert_eq!(
            extract_plain_path_from_iar_path("loot__1/deep__2/").unwrap(),
            "loot/deep"
        );
        assert_eq!(
            extract_plain_path_from_iar_path("plain__x").unwrap(),
            "plain"
        );
        // The component without the separator throws where `Remove(-1)` throws.
        let error = extract_plain_path_from_iar_path("loot__1/plain").unwrap_err();
        assert_eq!(error.message, START_INDEX_NEGATIVE);
        let error = extract_plain_path_from_iar_path("plain").unwrap_err();
        assert_eq!(error.message, START_INDEX_NEGATIVE);
    }

    #[test]
    fn last_index_of_from_matches_the_pin_until_the_negative_start() {
        // The runtime probe: the search space includes startIndex, so the
        // pin's `LastIndexOf("/", Length - 2)` finds the slash before the
        // last one; a start past the length throws as a negative one does.
        assert_eq!(last_index_of_from("abc/", '/', 2).unwrap(), None);
        assert_eq!(last_index_of_from("ab/", '/', 0).unwrap(), None);
        assert_eq!(last_index_of_from("ab/", '/', 2).unwrap(), Some(2));
        assert_eq!(last_index_of_from("x//", '/', 1).unwrap(), Some(1));
        assert_eq!(
            last_index_of_from("loot__1/deep__2/", '/', 14).unwrap(),
            Some(7)
        );
        assert_eq!(last_index_of_from("abc/", '/', 4).unwrap(), Some(3));
        assert_eq!(last_index_of_from("ab", '/', 0).unwrap(), None);
        let error = last_index_of_from("a", '/', -1).unwrap_err();
        assert_eq!(error.message, INDEX_OUT_OF_RANGE);
        let error = last_index_of_from("abc/", '/', 5).unwrap_err();
        assert_eq!(error.message, INDEX_OUT_OF_RANGE);
    }

    #[test]
    fn char_last_index_of_finds_the_final_occurrence() {
        assert_eq!(char_last_index_of("a__b__c", "__"), 4);
        assert_eq!(char_last_index_of("__x", "__"), 0);
        assert_eq!(char_last_index_of("nope", "__"), usize::MAX);
    }
}
